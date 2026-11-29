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
    let passes = doc.resolve_settled(0.0);
    let resolved = started.elapsed();
    let mut renderer = VelloCpuImageRenderer::new(width, height);
    let mut pixels = Vec::new();
    renderer.render_to_vec(
        |scene| blitz_paint::paint_scene(scene, &mut doc, 1.0, width, height, 0, 0),
        &mut pixels,
    );
    let painted = started.elapsed();
    if let Ok(path) = std::env::var("BOXES") {
        let mut rows = Vec::new();
        for (id, node) in doc.tree().iter() {
            let Some(n) = node.attr(blitz_dom::LocalName::from("data-n")) else {
                continue;
            };
            let Some(r) = doc.get_client_bounding_rect(id) else {
                continue;
            };
            rows.push(format!("[{n},{},{},{},{}]", r.x, r.y, r.width, r.height));
        }
        std::fs::write(path, format!("[{}]", rows.join(","))).unwrap();
    }
    if let Ok(tag) = std::env::var("DUMP") {
        use style_traits::ToCss;
        for (id, node) in doc.tree().iter() {
            let Some(el) = node.element_data() else {
                continue;
            };
            let wanted = match tag.strip_prefix('#') {
                Some(id) => el.attr(blitz_dom::LocalName::from("id")) == Some(id),
                None if tag == "probe" => {
                    el.attr(blitz_dom::LocalName::from("data-probe")).is_some()
                }
                None => &*el.name.local == tag.as_str(),
            };
            if !wanted {
                continue;
            }
            let Some(rect) = doc.get_client_bounding_rect(id) else {
                continue;
            };
            let Some(styles) = node.primary_styles() else {
                continue;
            };
            let p = styles.get_position();
            if let Ok(props) = std::env::var("PROPS") {
                for prop in props.split(',') {
                    println!("  {prop}: {}", doc.resolved_style_value(id, prop));
                }
            }
            println!(
                "{} {:?} cols={} rows={} col={} / {} ct={:?} class={:?}",
                tag,
                (rect.x, rect.y, rect.width, rect.height),
                p.grid_template_columns.to_css_string(),
                p.grid_template_rows.to_css_string(),
                p.grid_column_start.to_css_string(),
                p.grid_column_end.to_css_string(),
                styles.get_box().get_container_type(),
                el.attr(blitz_dom::local_name!("class"))
                    .map(|c| &c[..c.len().min(60)])
            );
            for &child in node.children.iter() {
                let c = &doc.tree()[child];
                let Some(ce) = c.element_data() else { continue };
                let Some(r) = doc.get_client_bounding_rect(child) else {
                    continue;
                };
                let Some(cs) = c.primary_styles() else {
                    continue;
                };
                let cp = cs.get_position();
                println!(
                    "  {} {:?} col={} / {}",
                    &*ce.name.local,
                    (r.x, r.y, r.width, r.height),
                    cp.grid_column_start.to_css_string(),
                    cp.grid_column_end.to_css_string()
                );
            }
        }
    }
    let file = std::fs::File::create(out).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
    println!(
        "parsed {:?}, styled and laid out {:?} in {} passes, painted {:?}",
        parsed,
        resolved - parsed,
        passes,
        painted - resolved
    );
}
