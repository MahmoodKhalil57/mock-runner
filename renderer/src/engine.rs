use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocumentConfig, NodeId};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};

const MARK: char = '\u{1}';
const ID: &str = "data-n";

#[derive(Deserialize, Clone, Debug)]
pub struct FrameInfo {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub label: String,
    #[serde(default)]
    pub group: String,
}

pub enum Input {
    Line(String),
    Closed,
    Scroll {
        id: String,
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    Click {
        id: String,
        x: f32,
        y: f32,
    },
    Key {
        id: String,
        key: String,
        text: String,
    },
    Dark(bool),
    Quit,
}

pub enum Output {
    Frames(Vec<FrameInfo>),
    Painted {
        id: String,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Status(String),
}

#[derive(Deserialize)]
struct Ask {
    ids: Vec<usize>,
    props: Vec<String>,
}

struct Page {
    doc: HtmlDocument,
    width: u32,
    height: u32,
    ids: HashMap<NodeId, usize>,
}

pub struct Engine {
    css: String,
    dark: bool,
    pages: HashMap<String, Page>,
    node: ChildStdin,
    child: Child,
    out: Box<dyn Fn(Output) + Send>,
}

pub fn spawn(
    project: PathBuf,
    serve: PathBuf,
    out: impl Fn(Output) + Send + 'static,
) -> std::io::Result<Sender<Input>> {
    let mut child = Command::new("node")
        .arg(serve)
        .current_dir(project)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let errors = child.stderr.take().expect("composer stderr");
    std::thread::spawn(move || {
        for line in BufReader::new(errors).lines() {
            let Ok(line) = line else { break };
            let _ = writeln!(std::io::stderr(), "{line}");
        }
    });
    let node = child.stdin.take().expect("composer stdin");
    let stdout = child.stdout.take().expect("composer stdout");
    let (tx, rx) = channel();
    let lines = tx.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Some(message) = line.strip_prefix(MARK) {
                if lines.send(Input::Line(message.to_string())).is_err() {
                    break;
                }
            } else if !line.trim().is_empty() {
                let _ = writeln!(std::io::stderr(), "{line}");
            }
        }
        let _ = lines.send(Input::Closed);
    });
    std::thread::spawn(move || {
        Engine {
            css: String::new(),
            dark: true,
            pages: HashMap::new(),
            node,
            child,
            out: Box::new(out),
        }
        .run(rx)
    });
    Ok(tx)
}

fn scheme(dark: bool) -> ColorScheme {
    if dark {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}

fn index(doc: &BaseDocument) -> (HashMap<usize, NodeId>, HashMap<NodeId, usize>) {
    let mut by_n = HashMap::new();
    let mut by_node = HashMap::new();
    for (id, node) in doc.tree().iter() {
        let Some(n) = node
            .attr(blitz_dom::LocalName::from(ID))
            .and_then(|v| v.parse::<usize>().ok())
        else {
            continue;
        };
        by_n.insert(n, id);
        by_node.insert(id, n);
    }
    (by_n, by_node)
}

impl Engine {
    fn run(mut self, rx: Receiver<Input>) {
        while let Ok(input) = rx.recv() {
            match input {
                Input::Line(line) => match serde_json::from_str::<Value>(&line) {
                    Ok(message) => self.message(message),
                    Err(e) => (self.out)(Output::Status(format!(
                        "bad message from the composer: {e}"
                    ))),
                },
                Input::Closed => {
                    (self.out)(Output::Status(
                        "The composer stopped. Check the terminal for its error.".into(),
                    ));
                }
                Input::Scroll { id, x, y, dx, dy } => self.scroll(&id, x, y, dx, dy),
                Input::Click { id, x, y } => self.click(&id, x, y),
                Input::Key { id, key, text } => {
                    let _ = writeln!(
                        self.node,
                        "{}",
                        json!({ "t": "key", "id": id, "key": key, "text": text })
                    );
                    let _ = self.node.flush();
                }
                Input::Dark(dark) => {
                    self.dark = dark;
                    let ids: Vec<String> = self.pages.keys().cloned().collect();
                    for id in ids {
                        if let Some(page) = self.pages.get_mut(&id) {
                            page.doc.set_viewport(Viewport::new(
                                page.width,
                                page.height,
                                1.0,
                                scheme(dark),
                            ));
                            page.doc.resolve_settled(0.0);
                        }
                        self.paint(&id);
                    }
                }
                Input::Quit => break,
            }
        }
        let _ = self.node.write_all(b"{\"t\":\"quit\"}\n");
        let _ = self.child.kill();
    }

    fn document(&self, html: &str, width: u32, height: u32) -> HtmlDocument {
        let head = html
            .find("<head")
            .and_then(|at| html[at..].find('>').map(|end| at + end + 1));
        let styled = match head {
            Some(at) => format!("{}<style>{}</style>{}", &html[..at], self.css, &html[at..]),
            None => format!("<!doctype html><style>{}</style>{}", self.css, html),
        };
        let mut doc = HtmlDocument::from_html(
            &styled,
            DocumentConfig {
                viewport: Some(Viewport::new(width, height, 1.0, scheme(self.dark))),
                ..Default::default()
            },
        );
        doc.resolve_settled(0.0);
        doc
    }

    fn message(&mut self, message: Value) {
        let started = std::time::Instant::now();
        let kind = message["t"].as_str().unwrap_or("").to_string();
        self.handle(message);
        if std::env::var("RENDER_TIMES").is_ok() {
            let _ = writeln!(std::io::stderr(), "  engine {kind} {:?}", started.elapsed());
        }
    }

    fn handle(&mut self, message: Value) {
        match message["t"].as_str().unwrap_or("") {
            "css" => self.css = message["css"].as_str().unwrap_or("").to_string(),
            "frames" => {
                let frames: Vec<FrameInfo> =
                    serde_json::from_value(message["frames"].clone()).unwrap_or_default();
                self.pages
                    .retain(|id, _| frames.iter().any(|f| &f.id == id));
                (self.out)(Output::Frames(frames));
            }
            "measure" => {
                let reply = self.measure(&message);
                let _ = writeln!(self.node, "{reply}");
                let _ = self.node.flush();
            }
            "frame" => {
                let id = message["id"].as_str().unwrap_or("").to_string();
                let width = message["w"].as_u64().unwrap_or(1) as u32;
                let height = message["h"].as_u64().unwrap_or(1) as u32;
                let mut doc = self.document(message["html"].as_str().unwrap_or(""), width, height);
                let (by_n, by_node) = index(&doc);
                if let Some(previous) = self.pages.get(&id) {
                    let mut kept = Vec::new();
                    for (node_id, n) in &previous.ids {
                        if let Some(node) = previous.doc.get_node(*node_id) {
                            let offset = *node.scroll_offset();
                            if offset.x != 0.0 || offset.y != 0.0 {
                                kept.push((*n, offset));
                            }
                        }
                    }
                    for (n, offset) in kept {
                        if let Some(node) = by_n.get(&n).and_then(|id| doc.get_node_mut(*id)) {
                            *node.scroll_offset_mut() = offset;
                        }
                    }
                    let scroll = previous.doc.viewport_scroll();
                    doc.set_viewport_scroll(scroll);
                    doc.resolve(0.0);
                }
                self.pages.insert(
                    id.clone(),
                    Page {
                        doc,
                        width,
                        height,
                        ids: by_node,
                    },
                );
                self.paint(&id);
            }
            "error" => (self.out)(Output::Status(format!(
                "{}: {}",
                message["id"].as_str().unwrap_or("composer"),
                message["message"].as_str().unwrap_or("")
            ))),
            _ => {}
        }
    }

    fn measure(&self, message: &Value) -> Value {
        let width = message["w"].as_u64().unwrap_or(1) as u32;
        let height = message["h"].as_u64().unwrap_or(1) as u32;
        let doc = self.document(message["html"].as_str().unwrap_or(""), width, height);
        let ask: Ask = serde_json::from_value(message["ask"].clone()).unwrap_or(Ask {
            ids: vec![],
            props: vec![],
        });
        let (by_n, _) = index(&doc);
        let count = by_n.keys().max().map_or(0, |m| m + 1);
        let mut boxes = vec![Value::Array(vec![]); count];
        for (n, node_id) in &by_n {
            let Some(node) = doc.get_node(*node_id) else {
                continue;
            };
            let Some(rect) = doc.get_client_bounding_rect(*node_id) else {
                continue;
            };
            boxes[*n] = json!([
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                node.client_width(),
                node.client_height(),
                node.scroll_width(),
                node.scroll_height()
            ]);
        }
        let mut styles = serde_json::Map::new();
        for n in ask.ids {
            let Some(node_id) = by_n.get(&n) else {
                continue;
            };
            let values: serde_json::Map<String, Value> = ask
                .props
                .iter()
                .map(|p| {
                    (
                        p.clone(),
                        Value::String(doc.resolved_style_value(*node_id, p)),
                    )
                })
                .collect();
            styles.insert(n.to_string(), Value::Object(values));
        }
        json!({ "t": "boxes", "boxes": boxes, "styles": styles })
    }

    fn target(&self, id: &str, x: f32, y: f32) -> Option<NodeId> {
        let page = self.pages.get(id)?;
        let hit = page.doc.hit(x, y)?;
        let mut at = Some(hit.node_id);
        while let Some(node_id) = at {
            if page.ids.contains_key(&node_id) {
                return Some(node_id);
            }
            at = page.doc.get_node(node_id).and_then(|n| n.parent);
        }
        None
    }

    fn scroll(&mut self, id: &str, x: f32, y: f32, dx: f32, dy: f32) {
        let target = self.target(id, x, y);
        let Some(page) = self.pages.get_mut(id) else {
            return;
        };
        let moved = match target {
            Some(node_id) => page
                .doc
                .scroll_node_by_has_changed(node_id, dx as f64, dy as f64),
            None => page
                .doc
                .scroll_viewport_by_has_changed(dx as f64, dy as f64),
        };
        if moved {
            page.doc.resolve(0.0);
            self.paint(id);
        }
    }

    fn click(&mut self, id: &str, x: f32, y: f32) {
        let Some(node_id) = self.target(id, x, y) else {
            return;
        };
        let Some(n) = self
            .pages
            .get(id)
            .and_then(|p| p.ids.get(&node_id))
            .copied()
        else {
            return;
        };
        let _ = writeln!(self.node, "{}", json!({ "t": "click", "id": id, "n": n }));
        let _ = self.node.flush();
    }

    fn paint(&mut self, id: &str) {
        let Some(page) = self.pages.get_mut(id) else {
            return;
        };
        let (width, height) = (page.width, page.height);
        let mut renderer = VelloCpuImageRenderer::new(width, height);
        let mut rgba = Vec::new();
        renderer.render_to_vec(
            |scene| blitz_paint::paint_scene(scene, &mut page.doc, 1.0, width, height, 0, 0),
            &mut rgba,
        );
        (self.out)(Output::Painted {
            id: id.to_string(),
            width,
            height,
            rgba,
        });
    }
}
