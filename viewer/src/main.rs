#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gpui::{
    App, Application, Bounds, Context, FocusHandle, Image, ImageFormat, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Render,
    ScrollWheelEvent, SharedString, Styled, Task, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, img, prelude::*, px, rgb, size,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;

#[derive(Deserialize, Clone)]
struct FrameInfo {
    id: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    label: String,
    #[serde(default)]
    group: String,
}

struct Engine {
    child: Child,
    input: ChildStdin,
}

impl Engine {
    fn send(&mut self, message: Value) {
        let _ = writeln!(self.input, "{message}");
        let _ = self.input.flush();
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.send(json!({ "t": "quit" }));
        let _ = self.child.wait();
    }
}

fn start(
    engine: &PathBuf,
    project: &PathBuf,
    serve: &PathBuf,
    tx: async_channel::Sender<Update>,
) -> std::io::Result<Engine> {
    let mut child = Command::new(engine)
        .arg(project)
        .arg(serve)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let errors = child.stderr.take().expect("engine stderr");
    std::thread::spawn(move || {
        for line in BufReader::new(errors).lines() {
            let Ok(line) = line else { break };
            let _ = writeln!(std::io::stderr(), "{line}");
        }
    });
    let input = child.stdin.take().expect("engine stdin");
    let mut output = BufReader::new(child.stdout.take().expect("engine stdout"));
    std::thread::spawn(move || {
        let mut line = String::new();
        loop {
            line.clear();
            if output.read_line(&mut line).unwrap_or(0) == 0 {
                let _ = tx.send_blocking(Update::Status(
                    "The renderer stopped. Check the terminal for its error.".into(),
                ));
                break;
            }
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let update = match message["t"].as_str().unwrap_or("") {
                "frames" => Update::Frames(
                    serde_json::from_value(message["frames"].clone()).unwrap_or_default(),
                ),
                "painted" => {
                    let mut bytes = vec![0; message["bytes"].as_u64().unwrap_or(0) as usize];
                    if output.read_exact(&mut bytes).is_err() {
                        break;
                    }
                    Update::Painted(
                        message["id"].as_str().unwrap_or("").to_string(),
                        Arc::new(Image::from_bytes(ImageFormat::Png, bytes)),
                    )
                }
                "status" => Update::Status(message["text"].as_str().unwrap_or("").to_string()),
                _ => continue,
            };
            if tx.send_blocking(update).is_err() {
                break;
            }
        }
    });
    Ok(Engine { child, input })
}

const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 4.0;
const CLICK_SLOP: f32 = 4.0;

enum Update {
    Frames(Vec<FrameInfo>),
    Painted(String, Arc<Image>),
    Status(String),
}

struct Viewer {
    frames: Vec<FrameInfo>,
    images: HashMap<String, Arc<Image>>,
    status: Option<String>,
    engine: Option<Engine>,
    dark: bool,
    zoom: f32,
    x: f32,
    y: f32,
    press: Option<(f32, f32)>,
    last: Option<(f32, f32)>,
    dragged: bool,
    typing: Option<String>,
    focus: FocusHandle,
    fit_pending: bool,
    moved: bool,
    seen: (f32, f32),
    _follow: Task<()>,
}

impl Viewer {
    fn new(engine: PathBuf, project: PathBuf, serve: PathBuf, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = async_channel::unbounded::<Update>();
        let engine = start(&engine, &project, &serve, tx);
        let status = engine
            .as_ref()
            .err()
            .map(|e| format!("Could not start the renderer: {e}"));
        let follow = cx.spawn(async move |this, cx| {
            while let Ok(update) = rx.recv().await {
                if this
                    .update(cx, |viewer, cx| viewer.apply(update, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            frames: Vec::new(),
            images: HashMap::new(),
            status,
            engine: engine.ok(),
            dark: true,
            zoom: 0.25,
            x: 40.0,
            y: 80.0,
            press: None,
            last: None,
            dragged: false,
            typing: None,
            focus: cx.focus_handle(),
            fit_pending: true,
            moved: false,
            seen: (0.0, 0.0),
            _follow: follow,
        }
    }

    fn send(&mut self, message: Value) {
        if let Some(engine) = &mut self.engine {
            engine.send(message);
        }
    }

    fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::Frames(frames) => {
                let resized = self.bounds() != bounds_of(&frames);
                self.images
                    .retain(|id, _| frames.iter().any(|f| &f.id == id));
                self.frames = frames;
                if resized && !self.moved {
                    self.fit_pending = true;
                }
            }
            Update::Painted(id, image) => {
                self.images.insert(id, image);
            }
            Update::Status(s) => self.status = Some(s),
        }
        cx.notify();
    }

    fn bounds(&self) -> (f32, f32) {
        bounds_of(&self.frames)
    }

    fn fit(&mut self, view_w: f32, view_h: f32) {
        let (width, height) = self.bounds();
        let pad = 48.0;
        let top = 128.0;
        let zoom =
            ((view_w - pad * 2.0) / width.max(1.0)).min((view_h - top - pad) / height.max(1.0));
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.x = (view_w - width * self.zoom) / 2.0;
        self.y = top + ((view_h - top - pad) - height * self.zoom).max(0.0) / 2.0;
    }

    fn zoom_at(&mut self, factor: f32, at_x: f32, at_y: f32) {
        let next = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.x = at_x - (at_x - self.x) * next / self.zoom;
        self.y = at_y - (at_y - self.y) * next / self.zoom;
        self.zoom = next;
    }

    fn frame_at(&self, x: f32, y: f32) -> Option<(String, f32, f32)> {
        self.frames.iter().find_map(|f| {
            let (left, top) = (f.x * self.zoom + self.x, f.y * self.zoom + self.y);
            let (w, h) = (f.width * self.zoom, f.height * self.zoom);
            (x >= left && y >= top && x < left + w && y < top + h)
                .then(|| (f.id.clone(), (x - left) / self.zoom, (y - top) / self.zoom))
        })
    }
}

fn dom_key(event: &KeyDownEvent) -> Option<(String, String)> {
    let stroke = &event.keystroke;
    if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform {
        return None;
    }
    let named = match stroke.key.as_str() {
        "backspace" => "Backspace",
        "enter" => "Enter",
        "escape" => "Escape",
        "tab" => "Tab",
        "delete" => "Delete",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "home" => "Home",
        "end" => "End",
        "space" => " ",
        _ => "",
    };
    if !named.is_empty() {
        let text = if named == " " { " " } else { "" };
        return Some((named.to_string(), text.to_string()));
    }
    let text = stroke.key_char.clone()?;
    Some((text.clone(), text))
}

fn bounds_of(frames: &[FrameInfo]) -> (f32, f32) {
    frames.iter().fold((0.0_f32, 0.0_f32), |(w, h), f| {
        (w.max(f.x + f.width), h.max(f.y + f.height))
    })
}

struct Palette {
    group: u32,
    group_edge: u32,
    back: u32,
    card: u32,
    ink: u32,
    muted: u32,
    accent: u32,
}

const DARK: Palette = Palette {
    group: 0xffffff0a,
    group_edge: 0xffffff14,
    back: 0x111318,
    card: 0x1d2027,
    ink: 0xe6e8ee,
    muted: 0x9aa0ab,
    accent: 0x3b82f6,
};
const LIGHT: Palette = Palette {
    group: 0x0000000a,
    group_edge: 0x00000014,
    back: 0xeef0f4,
    card: 0xffffff,
    ink: 0x1b1e24,
    muted: 0x5d6370,
    accent: 0x2563eb,
};

fn button(
    id: &'static str,
    label: impl Into<SharedString>,
    on: bool,
    colors: &Palette,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .bg(rgb(if on { colors.accent } else { colors.back }))
        .text_color(rgb(if on { 0xffffff } else { colors.ink }))
        .child(label.into())
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = window.viewport_size();
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        if (view_w, view_h) != self.seen {
            self.seen = (view_w, view_h);
            if !self.moved {
                self.fit_pending = true;
            }
        }
        if self.fit_pending && !self.frames.is_empty() {
            self.fit(view_w, view_h);
            self.fit_pending = false;
        }
        let colors = if self.dark { &DARK } else { &LIGHT };
        let mut layers = Vec::new();
        let mut groups: Vec<(&str, f32, f32, f32, f32)> = Vec::new();
        for frame in &self.frames {
            let (r, b) = (frame.x + frame.width, frame.y + frame.height);
            match groups.iter_mut().find(|g| g.0 == frame.group) {
                Some(g) => {
                    *g = (
                        g.0,
                        g.1.min(frame.x),
                        g.2.min(frame.y),
                        g.3.max(r),
                        g.4.max(b),
                    )
                }
                None => groups.push((&frame.group, frame.x, frame.y, r, b)),
            }
        }
        for (name, x0, y0, x1, y1) in groups {
            if name.is_empty() {
                continue;
            }
            let pad = 48.0 * self.zoom;
            let head = 120.0 * self.zoom;
            let (left, top) = (
                x0 * self.zoom + self.x - pad,
                y0 * self.zoom + self.y - pad - head,
            );
            let (w, h) = (
                (x1 - x0) * self.zoom + pad * 2.0,
                (y1 - y0) * self.zoom + pad * 2.0 + head,
            );
            let titled = head >= 28.0;
            layers.push(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(w))
                    .h(px(h))
                    .rounded_xl()
                    .bg(gpui::rgba(colors.group))
                    .border_1()
                    .border_color(gpui::rgba(colors.group_edge))
                    .children(titled.then(|| {
                        div()
                            .absolute()
                            .left(px(16.0))
                            .top(px(10.0))
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(colors.ink))
                            .child(name.to_string())
                    }))
                    .into_any_element(),
            );
        }
        for frame in &self.frames {
            let (left, top) = (frame.x * self.zoom + self.x, frame.y * self.zoom + self.y);
            let (w, h) = (frame.width * self.zoom, frame.height * self.zoom);
            if left > view_w || top > view_h || left + w < 0.0 || top + h < 0.0 {
                continue;
            }
            let mut card = div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(w))
                .h(px(h))
                .bg(rgb(colors.card));
            if let Some(image) = self.images.get(&frame.id) {
                card = card.child(img(image.clone()).size_full());
            }
            layers.push(card.into_any_element());
            if self.zoom >= 0.2 {
                layers.push(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top - 20.0))
                        .text_xs()
                        .text_color(rgb(colors.muted))
                        .child(frame.label.clone())
                        .into_any_element(),
                );
            }
        }
        let painted = self
            .frames
            .iter()
            .filter(|f| self.images.contains_key(&f.id))
            .count();
        let typing = self
            .typing
            .as_ref()
            .and_then(|id| self.frames.iter().find(|f| &f.id == id))
            .map(|f| format!(" · typing into {}", f.label))
            .unwrap_or_default();
        let status: SharedString = match (&self.status, self.frames.len()) {
            (Some(s), _) => s.clone().into(),
            (None, 0) => "Composing the design system from this project's config...".into(),
            (None, n) => format!("{painted} of {n} frames rendered{typing}").into(),
        };
        let toolbar = div()
            .absolute()
            .top(px(12.0))
            .left(px(12.0))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_lg()
            .bg(rgb(colors.card))
            .text_sm()
            .text_color(rgb(colors.ink))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                button("light", "Light", !self.dark, colors).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.dark = false;
                        this.send(json!({ "t": "dark", "dark": false }));
                        cx.notify();
                    },
                )),
            )
            .child(
                button("dark", "Dark", self.dark, colors).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.dark = true;
                        this.send(json!({ "t": "dark", "dark": true }));
                        cx.notify();
                    },
                )),
            )
            .child(
                button("fit", "Fit", false, colors).on_click(cx.listener(|this, _, _, cx| {
                    this.fit_pending = true;
                    this.moved = false;
                    cx.notify();
                })),
            )
            .child(
                div()
                    .text_color(rgb(colors.muted))
                    .child(format!("{:.0}%", self.zoom * 100.0)),
            )
            .child(div().text_color(rgb(colors.muted)).child(status));
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(rgb(colors.back))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let Some(id) = this.typing.clone() else { return };
                let Some((key, text)) = dom_key(event) else { return };
                this.send(json!({ "t": "key", "id": id, "key": key, "text": text }));
                cx.stop_propagation();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, _| {
                    window.focus(&this.focus);
                    let at = (f32::from(event.position.x), f32::from(event.position.y));
                    this.press = Some(at);
                    this.last = Some(at);
                    this.dragged = false;
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, _| {
                    let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                    if this.press.is_some()
                        && !this.dragged
                        && let Some((id, fx, fy)) = this.frame_at(x, y)
                    {
                        this.typing = Some(id.clone());
                        this.send(json!({ "t": "click", "id": id, "x": fx, "y": fy }));
                    }
                    this.press = None;
                    this.last = None;
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    this.press = None;
                    this.last = None;
                    return;
                }
                let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                if let Some((px0, py0)) = this.press
                    && ((x - px0).abs() > CLICK_SLOP || (y - py0).abs() > CLICK_SLOP)
                {
                    this.dragged = true;
                }
                if this.dragged
                    && let Some((from_x, from_y)) = this.last
                {
                    this.x += x - from_x;
                    this.y += y - from_y;
                    this.moved = true;
                    cx.notify();
                }
                this.last = Some((x, y));
            }))
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
                let delta = event.delta.pixel_delta(window.line_height());
                let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
                let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                if event.modifiers.control {
                    this.moved = true;
                    this.zoom_at((1.0 + dy * 0.002).clamp(0.5, 2.0), x, y);
                } else if !event.modifiers.shift
                    && let Some((id, fx, fy)) = this.frame_at(x, y)
                {
                    let zoom = this.zoom;
                    this.send(json!({ "t": "scroll", "id": id, "x": fx, "y": fy, "dx": dx / zoom, "dy": dy / zoom }));
                } else {
                    this.moved = true;
                    this.x += dx;
                    this.y += dy;
                }
                cx.notify();
            }))
            .children(layers)
            .child(toolbar)
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let project = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let engine = PathBuf::from(args.next().expect("the renderer executable"));
    let serve = PathBuf::from(args.next().expect("the composer script (cli/serve.ts)"));
    let name = args.next().unwrap_or_default();
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1200.0), px(820.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(format!("Live preview: {name}").into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let (engine, project, serve) = (engine.clone(), project.clone(), serve.clone());
        let opened = cx.open_window(options, move |_, cx| {
            cx.new(|cx| Viewer::new(engine, project, serve, cx))
        });
        if opened.is_err() {
            cx.quit();
        }
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
