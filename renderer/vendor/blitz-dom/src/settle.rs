use crate::BaseDocument;
use blitz_traits::node_id::NodeId;
use style::invalidation::element::restyle_hints::RestyleHint;
use style::values::computed::{GridLine, GridTemplateComponent, TrackSize};
use style::values::generics::grid::{RepeatCount, TrackListValue};
use style::values::generics::length::GenericLengthPercentageOrNormal as Gap;
use style::values::specified::box_::ContainerType;
use style::values::computed::Size;
use style::values::computed::length::MaxSize;
use style_traits::ToCss;
use taffy::{AvailableSpace, LayoutInput, LayoutPartialTree, Line, RequestedAxis, RunMode, SizingMode};

#[derive(Clone, Copy)]
enum Intrinsic {
    Min,
    Max,
}

fn min_keyword(size: &Size) -> Option<Intrinsic> {
    match size {
        Size::MinContent => Some(Intrinsic::Min),
        Size::MaxContent | Size::FitContent => Some(Intrinsic::Max),
        _ => None,
    }
}

fn max_keyword(size: &MaxSize) -> Option<Intrinsic> {
    match size {
        MaxSize::MinContent => Some(Intrinsic::Min),
        MaxSize::MaxContent | MaxSize::FitContent => Some(Intrinsic::Max),
        _ => None,
    }
}

type Sizes = Vec<(NodeId, u32, u32)>;

const MAX_PASSES: usize = 8;

impl BaseDocument {
    pub fn resolve_settled(&mut self, current_time_for_animations: f64) -> usize {
        self.resolve(current_time_for_animations);
        let mut used: Option<Sizes> = None;
        for pass in 1..=MAX_PASSES {
            let sizes = self.container_sizes();
            let fixed = self.fix_subgrids() | self.fix_intrinsic_sizes();
            let settled = !fixed && (sizes.is_empty() || used.as_ref() == Some(&sizes));
            // Ellipses cut text to the final widths, so they wait until everything else has settled
            if settled && !self.fix_ellipsis() {
                return pass;
            }
            if used.as_ref() != Some(&sizes) {
                if let Some(root) = self.try_root_element().map(|el| el.id) {
                    self.nodes[root].set_restyle_hint(RestyleHint::restyle_subtree());
                }
            }
            used = Some(sizes);
            self.resolve(current_time_for_animations);
        }
        MAX_PASSES
    }

    fn container_sizes(&self) -> Sizes {
        self.nodes
            .iter()
            .filter_map(|(id, node)| {
                let styles = node.primary_styles()?;
                let ty = *styles.get_box().get_container_type();
                if !ty.intersects(ContainerType::SIZE | ContainerType::INLINE_SIZE) {
                    return None;
                }
                let size = node.unrounded_layout().size;
                Some((id, (size.width * 64.0) as u32, (size.height * 64.0) as u32))
            })
            .collect()
    }

    fn grid_parent(
        &self,
        mut at: Option<NodeId>,
    ) -> Option<impl std::ops::Deref<Target = style::servo_arc::Arc<style::properties::ComputedValues>> + '_> {
        while let Some(id) = at {
            let node = self.nodes.get(id)?;
            let styles = node.primary_styles()?;
            if !styles.get_box().display.is_contents() {
                return Some(styles);
            }
            at = node.parent;
        }
        None
    }

    /// Taffy has no sizing keywords in `min-width` and `max-width`, so Blitz reads them as `auto`.
    /// Measure the element's min- or max-content width and write it back as pixels.
    fn fix_intrinsic_sizes(&mut self) -> bool {
        let mut wanted: Vec<(NodeId, &'static str, Intrinsic)> = Vec::new();
        for (id, node) in self.nodes.iter() {
            let Some(styles) = node.primary_styles() else {
                continue;
            };
            let position = styles.get_position();
            if let Some(kind) = min_keyword(&position.min_width) {
                wanted.push((id, "min-width", kind));
            }
            if let Some(kind) = max_keyword(&position.max_width) {
                wanted.push((id, "max-width", kind));
            }
        }
        if wanted.is_empty() {
            return false;
        }
        let widths: Vec<(NodeId, &'static str, f32)> = {
            let mut state = crate::LayoutPassState::new(self);
            wanted
                .into_iter()
                .map(|(id, property, kind)| {
                    let space = match kind {
                        Intrinsic::Min => AvailableSpace::MinContent,
                        Intrinsic::Max => AvailableSpace::MaxContent,
                    };
                    let output = state.compute_child_layout(
                        crate::taffy_node_id(id),
                        LayoutInput {
                            run_mode: RunMode::ComputeSize,
                            sizing_mode: SizingMode::ContentSize,
                            axis: RequestedAxis::Horizontal,
                            known_dimensions: taffy::Size::NONE,
                            known_dimensions_are_definite: taffy::Size { width: true, height: true },
                            parent_size: taffy::Size::NONE,
                            available_space: taffy::Size { width: space, height: AvailableSpace::MaxContent },
                            vertical_margins_are_collapsible: Line::FALSE,
                        },
                    );
                    (id, property, output.size.width)
                })
                .collect()
        };
        for (id, property, width) in widths {
            self.set_style_property(id, property, &format!("{width}px"));
        }
        true
    }

    /// Blitz does not draw `text-overflow: ellipsis`. For a clipped box whose single text node
    /// overflows its line, cut the text after the last cluster that fits beside an ellipsis.
    fn fix_ellipsis(&mut self) -> bool {
        use style::values::computed::Overflow;
        use style::values::specified::text::TextOverflowSide;
        const ELLIPSIS: char = '\u{2026}';
        const ELLIPSIS_EM: f32 = 0.72;
        let mut cuts: Vec<(NodeId, String)> = Vec::new();
        for (_, node) in self.nodes.iter() {
            let Some(styles) = node.primary_styles() else {
                continue;
            };
            if !matches!(styles.get_text().text_overflow.second, TextOverflowSide::Ellipsis)
                || styles.get_box().overflow_x == Overflow::Visible
            {
                continue;
            }
            let Some(text_layout) = node.element_data().and_then(|el| el.inline_layout_data.as_ref()) else {
                continue;
            };
            let mut texts = Vec::new();
            let mut stack: Vec<NodeId> = node.children.iter().copied().collect();
            while let Some(child) = stack.pop() {
                let child_node = &self.nodes[child];
                if child_node.is_text_node() {
                    if !child_node.text_content().trim().is_empty() {
                        texts.push(child);
                    }
                } else {
                    stack.extend(child_node.children.iter().copied());
                }
            }
            let [text_node] = texts[..] else {
                continue;
            };
            let layout = node.unrounded_layout();
            let available = layout.size.width
                - layout.padding.left
                - layout.padding.right
                - layout.border.left
                - layout.border.right;
            if text_layout.layout.width() <= available + 0.5 || text_layout.text.ends_with(ELLIPSIS) {
                continue;
            }
            let font_size = styles.get_font().font_size.computed_size().px();
            let room = available - font_size * ELLIPSIS_EM;
            let mut x = 0.0;
            let mut cut = 0;
            'lines: for line in text_layout.layout.lines() {
                for item in line.items() {
                    let parley::PositionedLayoutItem::GlyphRun(run) = item else {
                        continue;
                    };
                    for cluster in run.run().clusters() {
                        if x + cluster.advance() > room {
                            break 'lines;
                        }
                        x += cluster.advance();
                        cut = cluster.text_range().end;
                    }
                }
                break;
            }
            let Some(kept) = text_layout.text.get(..cut) else {
                continue;
            };
            cuts.push((text_node, format!("{}{ELLIPSIS}", kept.trim_end())));
        }
        let changed = !cuts.is_empty();
        for (text_node, text) in cuts {
            self.mutate().set_node_text(text_node, &text);
        }
        changed
    }

    fn fix_subgrids(&mut self) -> bool {
        let mut fixes: Vec<(NodeId, &'static str, String)> = Vec::new();
        for (id, node) in self.nodes.iter() {
            let Some(styles) = node.primary_styles() else {
                continue;
            };
            let position = styles.get_position();
            let axes = [
                (
                    &position.grid_template_columns,
                    &position.grid_column_start,
                    &position.grid_column_end,
                    "grid-template-columns",
                    "column-gap",
                    true,
                ),
                (
                    &position.grid_template_rows,
                    &position.grid_row_start,
                    &position.grid_row_end,
                    "grid-template-rows",
                    "row-gap",
                    false,
                ),
            ];
            for (template, start, end, property, gap_property, columns) in axes {
                if !matches!(template, GridTemplateComponent::Subgrid(_)) {
                    continue;
                }
                let Some(parent_styles) = self.grid_parent(node.parent) else {
                    continue;
                };
                let parent_position = parent_styles.get_position();
                let parent_template = if columns {
                    &parent_position.grid_template_columns
                } else {
                    &parent_position.grid_template_rows
                };
                let Some(tracks) = expand(parent_template) else {
                    continue;
                };
                let Some((from, to)) = span(start, end, tracks.len()) else {
                    continue;
                };
                let list = tracks[from..to]
                    .iter()
                    .map(|t| t.to_css_string())
                    .collect::<Vec<_>>()
                    .join(" ");
                fixes.push((id, property, list));
                let (own_gap, parent_gap) = if columns {
                    (&position.column_gap, &parent_position.column_gap)
                } else {
                    (&position.row_gap, &parent_position.row_gap)
                };
                if matches!(own_gap, Gap::Normal) && !matches!(parent_gap, Gap::Normal) {
                    fixes.push((id, gap_property, parent_gap.to_css_string()));
                }
            }
        }
        let fixed = !fixes.is_empty();
        for (id, property, value) in fixes {
            self.set_style_property(id, property, &value);
        }
        fixed
    }
}

fn expand(template: &GridTemplateComponent) -> Option<Vec<TrackSize>> {
    let GridTemplateComponent::TrackList(list) = template else {
        return None;
    };
    let mut tracks = Vec::new();
    for value in list.values.iter() {
        match value {
            TrackListValue::TrackSize(size) => tracks.push(size.clone()),
            TrackListValue::TrackRepeat(repeat) => {
                let RepeatCount::Number(count) = repeat.count else {
                    return None;
                };
                for _ in 0..count.max(0) {
                    tracks.extend(repeat.track_sizes.iter().cloned());
                }
            }
        }
    }
    Some(tracks)
}

fn span(start: &GridLine, end: &GridLine, count: usize) -> Option<(usize, usize)> {
    let lines = count as i32 + 1;
    let line = |l: &GridLine| -> Option<i32> {
        if !l.ident.0.is_empty() || l.is_span || l.line_num == 0 {
            return None;
        }
        Some(if l.line_num > 0 {
            l.line_num
        } else {
            lines + 1 + l.line_num
        })
    };
    let from = line(start)?;
    let to = if end.is_span && end.ident.0.is_empty() {
        from + end.line_num.max(1)
    } else if end.line_num == 0 && end.ident.0.is_empty() && !end.is_span {
        from + 1
    } else {
        line(end)?
    };
    let (from, to) = (from.min(to), from.max(to));
    if from < 1 || to > lines {
        return None;
    }
    Some(((from - 1) as usize, (to - 1) as usize))
}
