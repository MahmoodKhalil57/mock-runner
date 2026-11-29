use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::DocumentConfig;
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let html = std::fs::read_to_string(&args[1]).expect("snapshot");
    let width: u32 = args[2].parse().unwrap();
    let height: u32 = args[3].parse().unwrap();
    let out = &args[4];
    let scheme = if args.get(5).map(String::as_str) == Some("light") {
        ColorScheme::Light
    } else {
        ColorScheme::Dark
    };
    let started = Instant::now();
    let mut doc = HtmlDocument::from_html(
        &html,
        DocumentConfig {
            viewport: Some(Viewport::new(width, height, 1.0, scheme)),
            ..Default::default()
        },
    );
    let parsed = started.elapsed();
    doc.resolve(0.0);
    let resolved = started.elapsed();
    let mut renderer = VelloCpuImageRenderer::new(width, height);
    let mut pixels = Vec::new();
    renderer.render_to_vec(
        |scene| blitz_paint::paint_scene(scene, &mut doc, 1.0, width, height, 0, 0),
        &mut pixels,
    );
    let painted = started.elapsed();
    let file = std::fs::File::create(out).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
    println!(
        "parsed {:?}, styled and laid out {:?}, painted {:?}",
        parsed,
        resolved - parsed,
        painted - resolved
    );
}
