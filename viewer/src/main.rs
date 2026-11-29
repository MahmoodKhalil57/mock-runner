#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gpui::{
    App, Application, Bounds, Context, Image, ImageFormat, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Render, ScrollWheelEvent,
    SharedString, Styled, Task, TitlebarOptions, Window, WindowBounds, WindowOptions, div, img,
    prelude::*, px, rgb, size,
};
use notify::{RecursiveMode, Watcher};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Deserialize, Clone)]
struct Shot {
    file: String,
    hash: String,
}

#[derive(Deserialize, Clone)]
struct Tiers {
    #[serde(rename = "2x")]
    sharp: Option<Shot>,
    #[serde(rename = "1x")]
    plain: Option<Shot>,
}

#[derive(Deserialize, Clone, Default)]
struct Schemes {
    light: Option<Tiers>,
    dark: Option<Tiers>,
}

#[derive(Deserialize, Clone)]
struct Frame {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    label: String,
    #[serde(default)]
    group: String,
    #[serde(default)]
    shots: Option<Schemes>,
}

#[derive(Deserialize, Clone)]
struct Manifest {
    #[serde(rename = "builtAt")]
    built_at: String,
    width: f32,
    height: f32,
    frames: Vec<Frame>,
}

impl Frame {
    fn shot(&self, dark: bool, sharp: bool) -> Option<&Shot> {
        let schemes = self.shots.as_ref()?;
        let tiers = if dark {
            schemes.dark.as_ref()
        } else {
            schemes.light.as_ref()
        }?;
        let (first, second) = if sharp {
            (&tiers.sharp, &tiers.plain)
        } else {
            (&tiers.plain, &tiers.sharp)
        };
        first.as_ref().or(second.as_ref())
    }
}

struct Loaded {
    manifest: Manifest,
    images: HashMap<String, Arc<Image>>,
}

fn load(base: &Path, previous: &HashMap<String, Arc<Image>>) -> Result<Loaded, String> {
    let text = std::fs::read_to_string(base.join("checkpoints.json")).map_err(|e| e.to_string())?;
    let manifest: Manifest = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut images = HashMap::new();
    for frame in &manifest.frames {
        for dark in [false, true] {
            for sharp in [false, true] {
                let Some(shot) = frame.shot(dark, sharp) else {
                    continue;
                };
                if images.contains_key(&shot.hash) {
                    continue;
                }
                let image = match previous.get(&shot.hash) {
                    Some(kept) => kept.clone(),
                    None => {
                        let bytes = std::fs::read(base.join("checkpoints").join(&shot.file))
                            .map_err(|e| e.to_string())?;
                        Arc::new(Image::from_bytes(ImageFormat::Webp, bytes))
                    }
                };
                images.insert(shot.hash.clone(), image);
            }
        }
    }
    Ok(Loaded { manifest, images })
}

struct Viewer {
    loaded: Option<Loaded>,
    problem: Option<String>,
    dark: bool,
    zoom: f32,
    x: f32,
    y: f32,
    drag: Option<(f32, f32)>,
    fit_pending: bool,
    moved: bool,
    seen: (f32, f32),
    _watcher: Option<notify::RecommendedWatcher>,
    _follow: Task<()>,
}

const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 4.0;

impl Viewer {
    fn new(base: PathBuf, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = async_channel::unbounded::<()>();
        let _ = std::fs::create_dir_all(&base);
        let signal = tx.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if let Ok(event) = event
                && event
                    .paths
                    .iter()
                    .any(|p| p.file_name().is_some_and(|n| n == "checkpoints.json"))
            {
                let _ = signal.send_blocking(());
            }
        })
        .and_then(|mut w| w.watch(&base, RecursiveMode::NonRecursive).map(|()| w));
        let problem = watcher.as_ref().err().map(|e| e.to_string());
        let _ = tx.send_blocking(());
        let follow = cx.spawn(async move |this, cx| {
            while rx.recv().await.is_ok() {
                while rx.try_recv().is_ok() {}
                let Ok(previous) = this.update(cx, |viewer, _| viewer.images()) else {
                    break;
                };
                let dir = base.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { load(&dir, &previous) })
                    .await;
                if this
                    .update(cx, |viewer, cx| viewer.apply(result, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            loaded: None,
            problem,
            dark: true,
            zoom: 0.25,
            x: 40.0,
            y: 80.0,
            drag: None,
            fit_pending: true,
            moved: false,
            seen: (0.0, 0.0),
            _watcher: watcher.ok(),
            _follow: follow,
        }
    }

    fn images(&self) -> HashMap<String, Arc<Image>> {
        self.loaded
            .as_ref()
            .map(|l| l.images.clone())
            .unwrap_or_default()
    }

    fn apply(&mut self, result: Result<Loaded, String>, cx: &mut Context<Self>) {
        match result {
            Ok(loaded) => {
                let resized = self.loaded.as_ref().is_none_or(|l| {
                    (l.manifest.width, l.manifest.height)
                        != (loaded.manifest.width, loaded.manifest.height)
                });
                if resized && !self.moved {
                    self.fit_pending = true;
                }
                self.problem = None;
                self.loaded = Some(loaded);
            }
            Err(problem) => {
                if self.loaded.is_none() {
                    self.problem = Some(problem);
                }
            }
        }
        cx.notify();
    }

    fn fit(&mut self, width: f32, height: f32, view_w: f32, view_h: f32) {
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
        if self.fit_pending
            && let Some(loaded) = &self.loaded
        {
            let (w, h) = (loaded.manifest.width, loaded.manifest.height);
            self.fit(w, h, view_w, view_h);
            self.fit_pending = false;
        }
        let colors = if self.dark { &DARK } else { &LIGHT };
        let sharp = self.zoom * window.scale_factor() > 1.0;
        let mut frames = Vec::new();
        if let Some(loaded) = &self.loaded {
            let mut groups: Vec<(&str, f32, f32, f32, f32)> = Vec::new();
            for frame in &loaded.manifest.frames {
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
                frames.push(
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
            for frame in &loaded.manifest.frames {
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
                if let Some(image) = frame
                    .shot(self.dark, sharp)
                    .and_then(|s| loaded.images.get(&s.hash))
                {
                    card = card.child(img(image.clone()).size_full());
                }
                frames.push(card.into_any_element());
                if self.zoom >= 0.2 {
                    frames.push(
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
        }
        let status: SharedString = match (&self.loaded, &self.problem) {
            (Some(l), _) => format!(
                "{} frames · captured {}",
                l.manifest.frames.len(),
                l.manifest.built_at
            )
            .into(),
            (None, Some(p)) if !p.contains("os error 2") => p.clone().into(),
            _ => "Waiting for frames: run mock:explode in this project.".into(),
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
                        cx.notify();
                    },
                )),
            )
            .child(
                button("dark", "Dark", self.dark, colors).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.dark = true;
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| {
                    this.drag = Some((f32::from(event.position.x), f32::from(event.position.y)));
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.drag = None),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    this.drag = None;
                    return;
                }
                let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                if let Some((from_x, from_y)) = this.drag {
                    this.x += x - from_x;
                    this.y += y - from_y;
                    this.moved = true;
                    cx.notify();
                }
                this.drag = Some((x, y));
            }))
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
                let delta = event.delta.pixel_delta(window.line_height());
                let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
                this.moved = true;
                if event.modifiers.control {
                    let factor = (1.0 + dy * 0.002).clamp(0.5, 2.0);
                    this.zoom_at(
                        factor,
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                    );
                } else {
                    this.x += dx;
                    this.y += dy;
                }
                cx.notify();
            }))
            .children(frames)
            .child(toolbar)
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("node_modules/.vite/mock-runner-explode/dev"));
    let name = args.next().unwrap_or_default();
    let base = dir.join("explode");
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1200.0), px(820.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(format!("Exploded view: {name}").into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let opened = cx.open_window(options, |_, cx| cx.new(|cx| Viewer::new(base.clone(), cx)));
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
