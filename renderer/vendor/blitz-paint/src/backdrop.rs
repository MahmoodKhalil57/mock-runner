use std::collections::HashMap;

use anyrender::filters::blur::GaussianBlurFilter;
use anyrender::filters::color_transformation::ColorMatrix;
use anyrender::filters::composite::{ArithmeticCompositeOperator, CompositeOperator};
use anyrender::filters::convolution::ConvolutionKernel;
use anyrender::filters::displacement::{ColorChannel, DisplacementMapFilter};
use anyrender::filters::lighting::{
    DistantLightSource, LightSource, PointLightSource, SpecularLightingFilter,
};
use anyrender::filters::turbulence::{TurbulenceFilter, TurbulenceType};
use anyrender::filters::{
    EdgeMode, Filter, FilterColorSpace, FilterEffect, FilterId, FilterInput, FilterInputs, FilterSource,
};
use blitz_dom::{BaseDocument, LocalName, NodeId};
use kurbo::{Rect, Vec2};
use style::values::computed::url::ComputedUrl;

use crate::filters::{StyloFilter, convert_single_filter};

/// Whether a `filter` needs the full graph: only `url()` references do, the rest stays with
/// Blitz's own conversion.
pub(crate) fn uses_svg_filters(filters: &[StyloFilter]) -> bool {
    filters.iter().any(|filter| matches!(filter, StyloFilter::Url(_)))
}

/// A `filter` or `backdrop-filter` as one filter graph: CSS filter functions in order, with each
/// `url(#id)` expanded into the primitives of the `<filter>` element it names.
pub(crate) fn backdrop_filter(filters: &[StyloFilter], bounds: Rect, dom: &BaseDocument) -> Option<Filter> {
    let mut graph = Filter::new(bounds);
    let mut last: Option<FilterId> = None;
    for filter in filters {
        let input = last.map_or(FilterInput::Source(FilterSource::SourceGraphic), FilterInput::Result);
        match filter {
            StyloFilter::Url(url) => {
                let Some(node_id) = fragment(url).and_then(|id| dom.get_element_by_id(&id)) else {
                    continue;
                };
                if let Some(out) = svg_filter(&mut graph, dom, node_id, input) {
                    last = Some(out);
                }
            }
            other => {
                if let Some(effect) = convert_single_filter(other) {
                    last = Some(graph.add_with_color_space(effect, FilterInputs::single(input), FilterColorSpace::Srgb));
                }
            }
        }
    }
    last.map(|_| graph)
}

fn fragment(url: &ComputedUrl) -> Option<String> {
    let text = match url {
        ComputedUrl::Valid(url) => return url.fragment().map(str::to_string),
        ComputedUrl::Invalid(text) => text.as_str(),
    };
    text.rsplit_once('#').map(|(_, id)| id.to_string())
}

fn numbers(value: Option<&str>) -> Vec<f32> {
    value
        .unwrap_or("")
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(|part| part.parse().ok())
        .collect()
}

fn channel(value: Option<&str>) -> ColorChannel {
    match value {
        Some("R") => ColorChannel::Red,
        Some("G") => ColorChannel::Green,
        Some("B") => ColorChannel::Blue,
        _ => ColorChannel::Alpha,
    }
}

fn edge(value: Option<&str>, fallback: EdgeMode) -> EdgeMode {
    match value {
        Some("duplicate") => EdgeMode::Duplicate,
        Some("wrap") => EdgeMode::Wrap,
        Some("mirror") => EdgeMode::Mirror,
        Some("none") => EdgeMode::None,
        _ => fallback,
    }
}

fn svg_filter(graph: &mut Filter, dom: &BaseDocument, filter: NodeId, source: FilterInput) -> Option<FilterId> {
    let filter_node = dom.get_node(filter)?;
    let mut named: HashMap<String, FilterId> = HashMap::new();
    let mut previous = source.clone();
    let mut last = None;
    for &child in filter_node.children.iter() {
        let Some(node) = dom.get_node(child) else { continue };
        let Some(element) = node.element_data() else { continue };
        let attr = |name: &str| node.attr(LocalName::from(name));
        let input_of = |name: &str| match attr(name) {
            None => previous.clone(),
            Some("SourceGraphic") => source.clone(),
            Some("SourceAlpha") => FilterInput::Source(FilterSource::SourceAlpha),
            Some(result) => named.get(result).map_or(previous.clone(), |id| FilterInput::Result(*id)),
        };
        let (effect, inputs) = match element.name.local.as_ref() {
            "feTurbulence" => {
                let frequency = numbers(attr("baseFrequency"));
                let x = frequency.first().copied().unwrap_or(0.0);
                (
                    FilterEffect::Turbulence(TurbulenceFilter {
                        base_frequency_x: x,
                        base_frequency_y: frequency.get(1).copied().unwrap_or(x),
                        num_octaves: numbers(attr("numOctaves")).first().map_or(1, |n| *n as u32),
                        seed: numbers(attr("seed")).first().copied().unwrap_or(0.0),
                        turbulence_type: if attr("type") == Some("fractalNoise") {
                            TurbulenceType::FractalNoise
                        } else {
                            TurbulenceType::Turbulence
                        },
                        stitch_tiles: attr("stitchTiles") == Some("stitch"),
                    }),
                    FilterInputs::NONE,
                )
            }
            "feGaussianBlur" => {
                let deviation = numbers(attr("stdDeviation"));
                let x = deviation.first().copied().unwrap_or(0.0);
                (
                    FilterEffect::GaussianBlur(GaussianBlurFilter {
                        std_deviation_x: x,
                        std_deviation_y: deviation.get(1).copied().unwrap_or(x),
                        edge_mode: edge(attr("edgeMode"), EdgeMode::None),
                    }),
                    FilterInputs::single(input_of("in")),
                )
            }
            "feDisplacementMap" => (
                FilterEffect::DisplacementMap(DisplacementMapFilter {
                    scale: numbers(attr("scale")).first().copied().unwrap_or(0.0),
                    x_channel: channel(attr("xChannelSelector")),
                    y_channel: channel(attr("yChannelSelector")),
                }),
                FilterInputs::dual(input_of("in"), input_of("in2")),
            ),
            "feFlood" => {
                let color = attr("flood-color")
                    .and_then(|c| peniko::color::parse_color(c).ok())
                    .map(|c| c.to_alpha_color::<peniko::color::Srgb>())
                    .unwrap_or(peniko::color::AlphaColor::BLACK);
                let opacity = numbers(attr("flood-opacity")).first().copied().unwrap_or(1.0);
                (FilterEffect::Flood(color.multiply_alpha(opacity)), FilterInputs::NONE)
            }
            "feColorMatrix" => {
                let values = numbers(attr("values"));
                let matrix = match attr("type").unwrap_or("matrix") {
                    "saturate" => ColorMatrix::saturate(values.first().copied().unwrap_or(1.0)),
                    "matrix" if values.len() == 20 => ColorMatrix(values.try_into().ok()?),
                    _ => continue,
                };
                (FilterEffect::ColorMatrix(matrix), FilterInputs::single(input_of("in")))
            }
            "feConvolveMatrix" => {
                let order = numbers(attr("order"));
                let columns = order.first().map_or(3, |n| *n as u32);
                let rows = order.get(1).map_or(columns, |n| *n as u32);
                let values = numbers(attr("kernelMatrix"));
                let sum: f32 = values.iter().sum();
                (
                    FilterEffect::ConvolveMatrix(ConvolutionKernel {
                        columns,
                        rows,
                        divisor: numbers(attr("divisor"))
                            .first()
                            .copied()
                            .unwrap_or(if sum == 0.0 { 1.0 } else { sum }),
                        bias: numbers(attr("bias")).first().copied().unwrap_or(0.0),
                        target_x: numbers(attr("targetX")).first().map_or(columns / 2, |n| *n as u32),
                        target_y: numbers(attr("targetY")).first().map_or(rows / 2, |n| *n as u32),
                        edge_mode: edge(attr("edgeMode"), EdgeMode::Duplicate),
                        preserve_alpha: attr("preserveAlpha") == Some("true"),
                        values,
                    }),
                    FilterInputs::single(input_of("in")),
                )
            }
            "feComposite" => {
                let k = |name: &str| numbers(attr(name)).first().copied().unwrap_or(0.0);
                let operator = match attr("operator").unwrap_or("over") {
                    "arithmetic" => CompositeOperator::Arithmetic(ArithmeticCompositeOperator {
                        k1: k("k1"),
                        k2: k("k2"),
                        k3: k("k3"),
                        k4: k("k4"),
                    }),
                    "in" => CompositeOperator::In,
                    "out" => CompositeOperator::Out,
                    "atop" => CompositeOperator::Atop,
                    "xor" => CompositeOperator::Xor,
                    _ => CompositeOperator::Over,
                };
                (
                    FilterEffect::Composite(operator),
                    FilterInputs::dual(input_of("in"), input_of("in2")),
                )
            }
            "feSpecularLighting" => {
                let number = |name: &str, fallback: f32| numbers(attr(name)).first().copied().unwrap_or(fallback);
                let light = node.children.iter().find_map(|&light| {
                    let light_node = dom.get_node(light)?;
                    let name = light_node.element_data()?.name.local.to_string();
                    let value = |attr: &str| {
                        numbers(light_node.attr(LocalName::from(attr))).first().copied().unwrap_or(0.0)
                    };
                    match name.as_str() {
                        "fePointLight" => Some(LightSource::Point(PointLightSource {
                            x: value("x"),
                            y: value("y"),
                            z: value("z"),
                        })),
                        "feDistantLight" => Some(LightSource::Distant(DistantLightSource {
                            azimuth: value("azimuth"),
                            elevation: value("elevation"),
                        })),
                        _ => None,
                    }
                });
                let Some(light_source) = light else { continue };
                let color = attr("lighting-color")
                    .and_then(|c| peniko::color::parse_color(c).ok())
                    .map(|c| c.to_alpha_color::<peniko::color::Srgb>())
                    .unwrap_or(peniko::color::AlphaColor::WHITE);
                (
                    FilterEffect::SpecularLighting(SpecularLightingFilter {
                        surface_scale: number("surfaceScale", 1.0),
                        specular_constant: number("specularConstant", 1.0),
                        specular_exponent: number("specularExponent", 1.0),
                        kernel_unit_length: 1.0,
                        light_source,
                        lighting_color: color,
                    }),
                    FilterInputs::single(input_of("in")),
                )
            }
            "feOffset" => {
                let d = |name: &str| numbers(attr(name)).first().copied().unwrap_or(0.0) as f64;
                (FilterEffect::Offset(Vec2::new(d("dx"), d("dy"))), FilterInputs::single(input_of("in")))
            }
            _ => continue,
        };
        let id = graph.add_with_color_space(effect, inputs, FilterColorSpace::Srgb);
        if let Some(result) = attr("result") {
            named.insert(result.to_string(), id);
        }
        previous = FilterInput::Result(id);
        last = Some(id);
    }
    last
}
