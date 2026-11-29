use crate::filters::{Image, Placement, evaluate, needs_cpu};
use anyrender::recording::Scene;
use anyrender::{
    AntiAliasing, BoxShadowKind, Filter, Glyph, ImageRenderer, MaskMode, NonUniformRoundedRect,
    NormalizedCoord, Paint, PaintRef, PaintScene, RenderContext,
};
use kurbo::{Affine, BezPath, Rect, Shape, Stroke, Vec2};
use peniko::{
    BlendMode, Blob, Color, Fill, FontData, ImageAlphaType, ImageBrush, ImageData, ImageFormat,
    StyleRef,
};
use std::sync::Arc;

/// Records a scene for vello_cpu, filling in the filters it cannot run.
///
/// `out` is what gets drawn, and `base` is everything drawn so far without any backdrop. At an
/// element with a `backdrop-filter`, `base` is rendered, the filter graph is evaluated on the CPU
/// over the element's box, and the result is drawn into `out`, clipped to the element, ahead of
/// its own content. A `filter` vello_cpu cannot run is applied the same way to the element's own
/// content, which is captured until its layer closes.
pub struct BackdropScene {
    pub out: Scene,
    base: Scene,
    base_depth: usize,
    kinds: Vec<Layer>,
    captures: Vec<Capture>,
    width: u32,
    height: u32,
}

enum Layer {
    Shared,
    Backdrop,
    Captured,
    Capture,
}

struct Capture {
    scene: Scene,
    fill: Fill,
    blend: BlendMode,
    alpha: f32,
    transform: Affine,
    clip: BezPath,
    filter: Arc<Filter>,
}

/// Device pixels of backdrop evaluated around the element, so blurs and displacements near its
/// edges read real content rather than the edge of the image.
const CONTEXT: f64 = 64.0;

impl BackdropScene {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            out: Scene::new(),
            base: Scene::new(),
            base_depth: 0,
            kinds: Vec::new(),
            captures: Vec::new(),
            width,
            height,
        }
    }

    fn sinks(&mut self) -> Vec<&mut Scene> {
        match self.captures.last_mut() {
            Some(capture) => vec![&mut capture.scene],
            None => vec![&mut self.out, &mut self.base],
        }
    }

    fn render(&self, scene: &Scene, open: usize) -> Vec<u8> {
        let mut renderer = anyrender_vello_cpu::VelloCpuImageRenderer::new(self.width, self.height);
        let mut pixels = Vec::new();
        renderer.render_to_vec(
            |painter| {
                scene.replay(painter, Affine::IDENTITY);
                for _ in 0..open {
                    painter.pop_layer();
                }
            },
            &mut pixels,
        );
        pixels
    }

    /// Run `filter` over the part of `pixels` around `element` (in device space), returning the
    /// result and the device rect it covers.
    fn filtered(
        &self,
        pixels: &[u8],
        element: Rect,
        transform: Affine,
        filter: &Filter,
    ) -> Option<(ImageData, Rect)> {
        let frame = Rect::new(0.0, 0.0, self.width as f64, self.height as f64);
        let area = element.inflate(CONTEXT, CONTEXT).intersect(frame).expand();
        if area.width() < 1.0 || area.height() < 1.0 {
            return None;
        }
        let (x0, y0) = (area.x0 as usize, area.y0 as usize);
        let (width, height) = (area.width() as usize, area.height() as usize);
        let mut source = Image {
            width,
            height,
            pixels: Vec::with_capacity(width * height),
        };
        for y in y0..y0 + height {
            for x in x0..x0 + width {
                let i = (y * self.width as usize + x) * 4;
                source
                    .pixels
                    .push(std::array::from_fn(|c| pixels[i + c] as f32 / 255.0));
            }
        }
        let [a, b, ..] = transform.as_coeffs();
        let scale = a.hypot(b) as f32;
        let place = Placement {
            origin: (x0 as f32, y0 as f32),
            local: (element.x0 as f32, element.y0 as f32),
            scale: if scale > 0.0 { scale } else { 1.0 },
        };
        let result = evaluate(filter, &source, &place);
        let image = ImageData {
            data: Blob::new(Arc::new(result.to_rgba8())),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::AlphaPremultiplied,
            width: width as u32,
            height: height as u32,
        };
        Some((image, area))
    }

    fn draw_image(scene: &mut Scene, image: &ImageData, area: Rect) {
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Paint::Image(ImageBrush::new(image.clone()).as_ref()),
            Some(Affine::translate((area.x0, area.y0))),
            &area,
            AntiAliasing::Enabled,
        );
    }

    fn backdrop(&mut self, transform: Affine, clip: &impl Shape, filter: &Filter) {
        let started = std::time::Instant::now();
        let pixels = self.render(&self.base, self.base_depth);
        if std::env::var("FILTER_TIMES").is_ok() {
            eprintln!("backdrop render {:?}", started.elapsed());
        }
        let element = transform.transform_rect_bbox(clip.bounding_box());
        let Some((image, area)) = self.filtered(&pixels, element, transform, filter) else {
            return;
        };
        self.out.push_clip_layer(Fill::NonZero, transform, clip);
        Self::draw_image(&mut self.out, &image, area);
        self.out.pop_layer();
    }

    fn finish_capture(&mut self, capture: Capture) {
        let pixels = self.render(&capture.scene, 0);
        let element = capture
            .transform
            .transform_rect_bbox(capture.clip.bounding_box());
        let Some((image, area)) =
            self.filtered(&pixels, element, capture.transform, &capture.filter)
        else {
            return;
        };
        let region = capture.filter.nodes().first().map(|node| node.region);
        for sink in self.sinks() {
            sink.push_layer(
                capture.fill,
                capture.blend,
                capture.alpha,
                capture.transform,
                &capture.clip,
                None,
                None,
            );
            if let Some(region) = region {
                sink.push_clip_layer(Fill::NonZero, capture.transform, &region);
            }
            Self::draw_image(sink, &image, area);
            if region.is_some() {
                sink.pop_layer();
            }
            sink.pop_layer();
        }
    }
}

impl RenderContext for BackdropScene {}

impl PaintScene for BackdropScene {
    fn reset(&mut self) {
        self.out.reset();
        self.base.reset();
        self.base_depth = 0;
        self.kinds.clear();
        self.captures.clear();
    }

    fn push_layer(
        &mut self,
        fill: Fill,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
        filter: Option<Arc<Filter>>,
        backdrop_filter: Option<Arc<Filter>>,
    ) {
        let blend = blend.into();
        if let Some(backdrop) = backdrop_filter {
            if self.captures.is_empty() {
                self.backdrop(transform, clip, &backdrop);
            }
            self.kinds.push(Layer::Backdrop);
            return;
        }
        if let Some(filter) = filter.clone().filter(|f| needs_cpu(f)) {
            self.captures.push(Capture {
                scene: Scene::new(),
                fill,
                blend,
                alpha,
                transform,
                clip: clip.into_path(0.1),
                filter,
            });
            self.kinds.push(Layer::Capture);
            return;
        }
        let captured = !self.captures.is_empty();
        for sink in self.sinks() {
            sink.push_layer(fill, blend, alpha, transform, clip, filter.clone(), None);
        }
        if captured {
            self.kinds.push(Layer::Captured);
        } else {
            self.base_depth += 1;
            self.kinds.push(Layer::Shared);
        }
    }

    fn push_clip_layer(&mut self, fill: Fill, transform: Affine, clip: &impl Shape) {
        let captured = !self.captures.is_empty();
        for sink in self.sinks() {
            sink.push_clip_layer(fill, transform, clip);
        }
        if captured {
            self.kinds.push(Layer::Captured);
        } else {
            self.base_depth += 1;
            self.kinds.push(Layer::Shared);
        }
    }

    fn push_mask_layer(
        &mut self,
        fill: Fill,
        mode: MaskMode,
        transform: Affine,
        clip: &impl Shape,
    ) {
        let captured = !self.captures.is_empty();
        for sink in self.sinks() {
            sink.push_mask_layer(fill, mode, transform, clip);
        }
        if captured {
            self.kinds.push(Layer::Captured);
        } else {
            self.base_depth += 1;
            self.kinds.push(Layer::Shared);
        }
    }

    fn pop_layer(&mut self) {
        match self.kinds.pop() {
            Some(Layer::Backdrop) | None => {}
            Some(Layer::Capture) => {
                if let Some(capture) = self.captures.pop() {
                    self.finish_capture(capture);
                }
            }
            Some(Layer::Captured) => {
                if let Some(capture) = self.captures.last_mut() {
                    capture.scene.pop_layer();
                }
            }
            Some(Layer::Shared) => {
                self.out.pop_layer();
                self.base.pop_layer();
                self.base_depth -= 1;
            }
        }
    }

    fn stroke<'a>(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    ) {
        let brush = brush.into();
        for sink in self.sinks() {
            sink.stroke(
                style,
                transform,
                brush.clone(),
                brush_transform,
                shape,
                anti_aliasing,
            );
        }
    }

    fn fill<'a>(
        &mut self,
        style: Fill,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    ) {
        let brush = brush.into();
        for sink in self.sinks() {
            sink.fill(
                style,
                transform,
                brush.clone(),
                brush_transform,
                shape,
                anti_aliasing,
            );
        }
    }

    fn draw_glyphs<'a, 's: 'a>(
        &'s mut self,
        font: &'a FontData,
        font_size: f32,
        hint: bool,
        normalized_coords: &'a [NormalizedCoord],
        embolden: Vec2,
        style: impl Into<StyleRef<'a>>,
        brush: impl Into<PaintRef<'a>>,
        brush_alpha: f32,
        transform: Affine,
        glyph_transform: Option<Affine>,
        glyphs: impl Iterator<Item = Glyph> + Clone,
        anti_aliasing: AntiAliasing,
    ) {
        let style = style.into();
        let brush = brush.into();
        for sink in self.sinks() {
            sink.draw_glyphs(
                font,
                font_size,
                hint,
                normalized_coords,
                embolden,
                style,
                brush.clone(),
                brush_alpha,
                transform,
                glyph_transform,
                glyphs.clone(),
                anti_aliasing,
            );
        }
    }

    fn draw_box_shadow(
        &mut self,
        transform: Affine,
        box_shape: &NonUniformRoundedRect,
        offset: Vec2,
        spread: f64,
        std_dev: f64,
        color: Color,
        kind: BoxShadowKind,
    ) {
        for sink in self.sinks() {
            sink.draw_box_shadow(transform, box_shape, offset, spread, std_dev, color, kind);
        }
    }
}

/// Paint `doc` at `width` by `height`, with the filters vello_cpu cannot run applied on the CPU.
pub fn paint_rgba(doc: &mut blitz_dom::BaseDocument, width: u32, height: u32) -> Vec<u8> {
    let mut recorded = BackdropScene::new(width, height);
    blitz_paint::paint_scene(&mut recorded, doc, 1.0, width, height, 0, 0);
    let mut renderer = anyrender_vello_cpu::VelloCpuImageRenderer::new(width, height);
    let mut rgba = Vec::new();
    renderer.render_to_vec(
        |scene| recorded.out.replay(scene, Affine::IDENTITY),
        &mut rgba,
    );
    rgba
}
