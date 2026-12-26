//! The preview and its strip share a bounded cache of decoded frames.
pub(super) mod collider;
mod strip;

use super::{Inspector, Panel, Tab};
use crate::{
    assets::thumbnails::{Preview, read_image, read_model},
    workspace::tool,
};
use blockloom_core::animation::{AnimationClip, ClipFrame, LoopMode};
use blockstitch_gpui::controls::Kit;
use gpui::{prelude::*, *};
use std::{cell::Cell, collections::VecDeque, path::PathBuf, rc::Rc, time::Duration};

const CACHE_SIZE: usize = 16;

type Decoded = Result<Preview, &'static str>;

struct EditRequested;
impl EventEmitter<EditRequested> for Picture {}

pub(super) struct Picture {
    overlay: collider::Overlay,
    strip: strip::Strip,
    root: PathBuf,
    kit: Rc<Kit>,
    clip: AnimationClip,
    still: bool,
    model: bool,
    frame: usize,
    reverse: bool,
    clock: Option<Rc<Cell<bool>>>,
    images: VecDeque<(String, Decoded)>,
    loading: Option<Task<()>>,
}

impl Panel {
    fn preview_clip(&self) -> Option<AnimationClip> {
        match self.active? {
            Tab::Look if self.source()["shape"] == "Image" || self.source()["shape"] == "Model" => {
                let mut clip = AnimationClip::new("");
                let path = self.source()["path"].as_str()?;
                if self.source()["shape"] == "Model" && !path.to_ascii_lowercase().ends_with(".glb")
                {
                    return None;
                }
                clip.frames.push(path.to_owned());
                Some(clip)
            }
            Tab::Clips => {
                serde_json::from_value(self.source()["clips"].get(self.index)?.clone()).ok()
            }
            _ => None,
        }
    }

    pub(super) fn refresh_preview(&mut self, cx: &mut Context<Inspector>) {
        let Some(mut clip) = self.preview_clip() else {
            self.picture = None;
            return;
        };
        clip.normalize();
        if clip.is_empty() {
            self.picture = None;
            return;
        }
        if let Some(p) = &self.picture
            && p.read(cx).clip == clip
            && p.read(cx).still == (self.active == Some(Tab::Look))
        {
            p.update(cx, |player, cx| {
                if player.overlay.sync(self.overlay) {
                    cx.notify();
                }
            });
            return;
        }
        let overlay = self.preview_overlay(cx);
        let root = PathBuf::from(self.scope["folder"].as_str().unwrap_or_default());
        let kit = self.kit.clone();
        let model = self.active == Some(Tab::Look) && self.source()["shape"] == "Model";
        let picture = cx.new(|cx: &mut Context<Picture>| {
            cx.on_release(|p, cx| {
                for (_, result) in p.images.drain(..) {
                    if let Ok(image) = result {
                        cx.drop_image(image.pixels, None);
                    }
                }
            })
            .detach();
            Picture {
                overlay,
                strip: Default::default(),
                root,
                kit,
                clip,
                still: self.active == Some(Tab::Look),
                model,
                frame: 0,
                reverse: false,
                clock: None,
                images: VecDeque::new(),
                loading: None,
            }
        });
        if self.active == Some(Tab::Look) {
            cx.subscribe(&picture, |inspector, view, _: &EditRequested, cx| {
                if let Some(panel) = &inspector.appearance
                    && panel.picture.as_ref() == Some(&view)
                    && panel.active == Some(Tab::Look)
                {
                    cx.emit(("_gpui_edit_art", serde_json::json!({
                        "scope":panel.scope, "path":panel.source()["path"], "model":view.read(cx).model
                    })));
                }
            }).detach();
        }
        self.picture = Some(picture);
    }
}

fn frame_path(clip: &AnimationClip, index: usize) -> Option<&str> {
    match clip.frame(index)? {
        ClipFrame::File(path) | ClipFrame::Cell { image: path, .. } => Some(path),
    }
}

// Pin the current image even when the strip scrolls away from it.
fn wanted(
    clip: &AnimationClip,
    current: usize,
    visible: std::ops::Range<usize>,
) -> impl Iterator<Item = &str> {
    std::iter::once(current)
        .chain(visible.filter(move |&i| i != current))
        .take(CACHE_SIZE)
        .filter_map(|i| frame_path(clip, i))
}

impl Picture {
    fn image(&self, frame: usize) -> Option<&Decoded> {
        let path = frame_path(&self.clip, frame)?;
        self.images
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, result)| result)
    }

    fn select(&mut self, frame: usize, cx: &mut Context<Self>) {
        self.clock = None;
        self.reverse = false;
        self.frame = frame;
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.loading.is_some() {
            return;
        }
        let Some(path) = wanted(&self.clip, self.frame, self.visible_frames())
            .find(|path| !self.images.iter().any(|(p, _)| p == path))
        else {
            return;
        };
        let relative = path.to_owned();
        let root = self.root.clone();
        let model = self.model;
        let read = cx.background_executor().spawn(async move {
            let result = if model {
                read_model(&root, &relative)
            } else {
                read_image(&root, &relative)
            };
            (relative, result)
        });
        self.loading = Some(cx.spawn(async move |player, cx| {
            let entry = read.await;
            let _ = player.update(cx, |p, cx| {
                p.images.push_front(entry);
                if p.images.len() > CACHE_SIZE {
                    let visible = p.visible_frames();
                    let stale = p.images.iter().rposition(|(path, _)| {
                        !wanted(&p.clip, p.frame, visible.clone()).any(|v| v == path)
                    });
                    if let Some((_, Ok(image))) = stale.and_then(|i| p.images.remove(i)) {
                        cx.drop_image(image.pixels, None);
                    }
                }
                p.loading = None;
                cx.notify();
            });
        }));
    }

    fn advance(&mut self, cx: &mut Context<Self>) {
        let last = self.clip.frame_count() - 1;
        if self.frame == last && self.clip.loop_mode == LoopMode::Once {
            self.clock = None;
        } else {
            if self.clip.loop_mode == LoopMode::PingPong && (self.frame == last || self.frame == 0)
            {
                self.reverse = self.frame == last;
            }
            self.frame = if self.reverse {
                self.frame - 1
            } else {
                (self.frame + 1) % (last + 1)
            };
        }
        cx.notify();
    }
}

fn crop(bounds: Bounds<Pixels>, columns: u32, rows: u32, index: u32) -> Bounds<Pixels> {
    let w = bounds.size.width;
    let h = bounds.size.height;
    Bounds::new(
        bounds.origin - point(w * (index % columns) as f32, h * (index / columns) as f32),
        size(w * columns as f32, h * rows as f32),
    )
}

impl Render for Picture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.load(cx);
        let overlay = self.overlay;
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap_2()
            .h(px(if self.still { 68. } else { 82. }))
            .rounded(px(5.))
            .bg(self.kit.c("field"))
            .text_color(self.kit.c("textDim"));
        let (columns, rows, index) = match self.clip.frame(self.frame) {
            Some(ClipFrame::Cell {
                columns,
                rows,
                index,
                ..
            }) => (columns, rows, index),
            _ => (1, 1, 0),
        };
        let mut dimensions = String::new();
        let seconds = self.clip.frame_duration(self.frame);
        let mut failure = None;
        let preview = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(if self.still { 96. } else { 76. }));
        let preview = match self.image(self.frame) {
            Some(Ok(image)) => {
                let w = image.width as f32 / columns as f32;
                let h = image.height as f32 / rows as f32;
                let scale = if self.still {
                    (96. / w).min(64. / h)
                } else {
                    (76. / w).min(76. / h)
                };
                dimensions = format!("{} × {}", image.width, image.height);
                let pixels = image.pixels.clone();
                let clock = self.clock.clone();
                let still = self.still;
                let player = cx.weak_entity();
                preview.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, cx| {
                            if !window.content_mask().bounds.intersects(&bounds) {
                                return;
                            }
                            let _ = window.paint_image(
                                bounds,
                                crop(bounds, columns, rows, index),
                                px(0.).into(),
                                pixels,
                                0,
                                false,
                            );
                            if !still {
                                overlay.paint(bounds, window);
                            }
                            // Hidden players never schedule a new tick. A paused player's clock expires.
                            if let Some(clock) = clock
                                && window.is_window_active()
                                && !clock.replace(true)
                            {
                                let clock = Rc::downgrade(&clock);
                                cx.spawn(async move |cx| {
                                    cx.background_executor()
                                        .timer(Duration::from_secs_f32(seconds.max(0.016)))
                                        .await;
                                    if let Some(clock) = clock.upgrade() {
                                        clock.set(false);
                                        let _ = player.update(cx, |p, cx| p.advance(cx));
                                    }
                                })
                                .detach();
                            }
                        },
                    )
                    .w(px(w * scale))
                    .h(px(h * scale))
                    .flex_none(),
                )
            }
            Some(Err(error)) => {
                failure = Some(*error);
                self.clock = None;
                preview.child(crate::frame::icon(
                    &self.kit,
                    "triangle-alert",
                    20.,
                    "warning",
                ))
            }
            None => preview.child("Loading…"),
        };
        if self.still {
            if self.model && !matches!(self.image(0), Some(Ok(_))) {
                return div();
            }
            return match failure {
                Some(error) => row.px_1().child(error),
                None => row.child(preview).child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .min_w_0()
                        .when(!self.model, |column| column.child(dimensions))
                        .child(
                            crate::frame::button(
                                &self.kit,
                                if self.model {
                                    "Edit model"
                                } else {
                                    "Edit drawing"
                                },
                                false,
                            )
                            .h(px(26.))
                            .px_1()
                            .text_size(px(12.))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(EditRequested))),
                        ),
                ),
            };
        }
        let row = row.child(preview);
        let n = self.clip.frame_count();
        let step = |forward: bool| {
            let (name, icon) = if forward {
                ("Next frame", "chevron-right")
            } else {
                ("Previous frame", "chevron-left")
            };
            tool(&self.kit, name, icon, false, false)
                .tab_index(0)
                .on_click(cx.listener(move |p, _, _, cx| {
                    p.select((p.frame + if forward { 1 } else { n - 1 }) % n, cx);
                }))
        };
        let (label, glyph) = if failure.is_some() {
            ("Retry frame", "refresh-cw")
        } else if self.clock.is_some() {
            ("Pause clip", "pause")
        } else {
            ("Play clip", "play")
        };
        let play = tool(&self.kit, label, glyph, false, false)
            .tab_index(0)
            .on_click(cx.listener(move |p, _, _, cx| {
                if let Some(Err(_)) = p.image(p.frame) {
                    let current = frame_path(&p.clip, p.frame);
                    p.images.retain(|(path, _)| Some(path.as_str()) != current);
                } else if p.clock.take().is_none() && n > 1 {
                    if p.clip.loop_mode == LoopMode::Once && p.frame + 1 == n {
                        p.frame = 0;
                    }
                    p.clock = Some(Rc::new(Cell::new(false)));
                }
                cx.notify();
            }));
        let controls = div()
            .flex()
            .child(step(false))
            .when(n > 1 || failure.is_some(), |s| s.child(play))
            .child(step(true))
            .children(self.collider_toggle(cx));
        let row = row.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(format!("Frame {} of {}", self.frame + 1, n))
                .child(format!("{seconds:.3} s"))
                .child(controls),
        );
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .child(row)
            .child(self.frame_strip(cx))
            .when_some(failure, |view, error| {
                view.child(div().text_color(self.kit.c("warning")).child(error))
            })
            .when(!self.clip.markers.is_empty(), |view| {
                let markers = self
                    .clip
                    .markers
                    .iter()
                    .filter(|m| m.frame == self.frame)
                    .map(|m| m.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                view.child(
                    div()
                        .text_color(self.kit.c("textDim"))
                        .min_h(px(16.))
                        .child(markers),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{CACHE_SIZE, crop, wanted};
    use blockloom_core::animation::{AnimationClip, SheetRange};
    use gpui::{Bounds, point, px, size};
    #[test]
    fn sheet_crop_follows_top_down_row_order_and_aspect() {
        let bounds = Bounds::new(point(px(100.), px(200.)), size(px(96.), px(48.)));
        let area = crop(bounds, 4, 3, 9);
        assert_eq!(area.origin, point(px(4.), px(104.)));
        assert_eq!(area.size, size(px(384.), px(144.)));
    }

    #[test]
    fn manual_scroll_keeps_current_file_first_and_only_loads_visible_neighbors() {
        let mut clip = AnimationClip::new("walk");
        clip.frames = (0..100).map(|i| format!("{i}.png")).collect();
        assert_eq!(
            wanted(&clip, 2, 54..58).collect::<Vec<_>>(),
            ["2.png", "54.png", "55.png", "56.png", "57.png"]
        );
        assert_eq!(
            wanted(&clip, 55, 54..58).collect::<Vec<_>>(),
            ["55.png", "54.png", "56.png", "57.png"]
        );
        assert_eq!(wanted(&clip, 0, 1..100).count(), CACHE_SIZE);
    }

    #[test]
    fn every_cell_in_a_sheet_shares_one_cache_entry() {
        let mut clip = AnimationClip::new("sheet");
        clip.sheet = Some(SheetRange {
            image: "sheet.png".into(),
            columns: 32,
            rows: 32,
            first: 52,
            count: 910,
        });
        let mut cached = std::collections::HashSet::new();
        for i in 0..clip.frame_count() {
            cached.extend(wanted(&clip, i, i..i + 4));
        }
        assert_eq!(cached, std::collections::HashSet::from(["sheet.png"]));
    }
}
