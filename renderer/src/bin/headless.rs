use config_renderer::engine::{Output, spawn};
use std::path::PathBuf;
use std::sync::mpsc::channel;

fn main() {
    let mut args = std::env::args().skip(1);
    let project = PathBuf::from(args.next().expect("project dir"));
    let serve = PathBuf::from(args.next().expect("serve.ts"));
    let out = PathBuf::from(args.next().expect("out dir"));
    std::fs::create_dir_all(&out).unwrap();
    let (tx, rx) = channel();
    let _engine = spawn(project, serve, move |o| {
        let _ = tx.send(o);
    })
    .expect("composer");
    let started = std::time::Instant::now();
    let mut expected = usize::MAX;
    let mut painted = std::collections::HashSet::new();
    while let Ok(output) = rx.recv() {
        match output {
            Output::Frames(frames) => {
                expected = frames.len();
                println!("{} frames", frames.len());
            }
            Output::Painted {
                id,
                width,
                height,
                rgba,
            } => {
                let file = std::fs::File::create(out.join(format!("{id}.png"))).unwrap();
                let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                encoder
                    .write_header()
                    .unwrap()
                    .write_image_data(&rgba)
                    .unwrap();
                painted.insert(id.clone());
                println!("painted {id} at {:?}", started.elapsed());
                if painted.len() >= expected {
                    break;
                }
            }
            Output::Status(s) => println!("status: {s}"),
        }
    }
}
