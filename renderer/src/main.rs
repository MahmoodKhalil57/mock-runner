use config_renderer::engine::{Input, Output, spawn};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;

fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    if let Ok(mut writer) = encoder.write_header() {
        let _ = writer.write_image_data(rgba);
    }
    bytes
}

fn main() {
    let mut args = std::env::args().skip(1);
    let project = PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    let serve = PathBuf::from(args.next().expect("the composer script (cli/serve.ts)"));
    let stdout = std::sync::Mutex::new(std::io::stdout());
    let engine = spawn(project, serve, move |output| {
        let mut out = stdout.lock().unwrap();
        let _ = match output {
            Output::Frames(frames) => {
                let list: Vec<Value> = frames
                    .iter()
                    .map(|f| json!({ "id": f.id, "x": f.x, "y": f.y, "width": f.width, "height": f.height, "label": f.label, "group": f.group }))
                    .collect();
                writeln!(out, "{}", json!({ "t": "frames", "frames": list }))
            }
            Output::Painted { id, width, height, rgba } => {
                let bytes = png(width, height, &rgba);
                writeln!(out, "{}", json!({ "t": "painted", "id": id, "w": width, "h": height, "bytes": bytes.len() }))
                    .and_then(|()| out.write_all(&bytes))
            }
            Output::Status(s) => writeln!(out, "{}", json!({ "t": "status", "text": s })),
        };
        let _ = out.flush();
    })
    .expect("could not start the composer");
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = message["id"].as_str().unwrap_or("").to_string();
        let num = |k: &str| message[k].as_f64().unwrap_or(0.0) as f32;
        let input = match message["t"].as_str().unwrap_or("") {
            "click" => Input::Click {
                id,
                x: num("x"),
                y: num("y"),
            },
            "scroll" => Input::Scroll {
                id,
                x: num("x"),
                y: num("y"),
                dx: num("dx"),
                dy: num("dy"),
            },
            "dark" => Input::Dark(message["dark"].as_bool().unwrap_or(true)),
            "key" => Input::Key {
                id,
                key: message["key"].as_str().unwrap_or("").to_string(),
                text: message["text"].as_str().unwrap_or("").to_string(),
            },
            "quit" => break,
            _ => continue,
        };
        if engine.send(input).is_err() {
            break;
        }
    }
    let _ = engine.send(Input::Quit);
}
