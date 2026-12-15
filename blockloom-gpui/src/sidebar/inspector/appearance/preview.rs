//! One cropped sheet or a small cache of separate frame files.
use super::{Inspector, Panel, Tab};
use crate::{
    assets::thumbnails::{Preview, read_image},
    workspace::tool,
};
use blockloom_core::animation::{AnimationClip, ClipFrame, LoopMode};
use blockstitch_gpui::controls::Kit;
use gpui::{prelude::*, *};
use std::{cell::Cell, collections::VecDeque, path::PathBuf, rc::Rc, time::Duration};

pub(super) struct Picture {
    root: PathBuf,
    kit: Rc<Kit>,
    clip: AnimationClip,
    still: bool,
    frame: usize,
    reverse: bool,
    clock: Option<Rc<Cell<bool>>>,
    images: VecDeque<(String, Result<Preview, &'static str>)>,
    loading: Option<Task<()>>,
}

impl Panel {
    fn preview_clip(&self) -> Option<AnimationClip> {
        match self.active? {
            Tab::Look if self.source()["shape"] == "Image" => {
                let mut clip = AnimationClip::new("");
                clip.frames.push(self.source()["path"].as_str()?.to_owned());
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
        {
            return;
        }
        let root = PathBuf::from(self.scope["folder"].as_str().unwrap_or_default());
        let kit = self.kit.clone();
        self.picture = Some(cx.new(|cx: &mut Context<Picture>| {
            cx.on_release(|p, cx| {
                for (_, result) in p.images.drain(..) {
                    if let Ok(image) = result {
                        cx.drop_image(image.pixels, None);
                    }
                }
            })
            .detach();
            let mut player = Picture {
                root,
                kit,
                clip,
                still: self.active == Some(Tab::Look),
                frame: 0,
                reverse: false,
                clock: None,
                images: VecDeque::new(),
                loading: None,
            };
            player.load(cx);
            player
        }));
    }
}

impl Picture {
    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(ClipFrame::File(path) | ClipFrame::Cell { image: path, .. }) =
            self.clip.frame(self.frame)
        else {
            return;
        };
        self.loading = None;
        if let Some(i) = self.images.iter().position(|(p, _)| p == path) {
            self.images.swap(0, i);
            return;
        }
        let relative = path.to_owned();
        let root = self.root.clone();
        let read = cx.background_executor().spawn(async move {
            let result = read_image(&root, &relative);
            (relative, result)
        });
        self.loading = Some(cx.spawn(async move |player, cx| {
            let entry = read.await;
            let _ = player.update(cx, |p, cx| {
                p.images.push_front(entry);
                if p.images.len() > 16
                    && let Some((_, Ok(image))) = p.images.pop_back()
                {
                    cx.drop_image(image.pixels, None);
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
            self.load(cx);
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
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap_2()
            .h(px(68.))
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
        let row = match self.images.front().filter(|_| self.loading.is_none()) {
            Some((_, Ok(image))) => {
                let w = image.width as f32 / columns as f32;
                let h = image.height as f32 / rows as f32;
                let scale = (96. / w).min(64. / h);
                dimensions = format!("{} × {}", image.width, image.height);
                let pixels = image.pixels.clone();
                let clock = self.clock.clone();
                let player = cx.weak_entity();
                row.child(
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
            Some((_, Err(error))) => {
                self.clock = None;
                row.child(div().flex_1().px_1().child(*error))
            }
            None => row.child("Loading…"),
        };
        if self.still {
            return row.child(dimensions);
        }
        let n = self.clip.frame_count();
        let step = |forward: bool| {
            let (name, icon) = if forward {
                ("Next frame", "chevron-right")
            } else {
                ("Previous frame", "chevron-left")
            };
            tool(&self.kit, name, icon, false, false).on_click(cx.listener(move |p, _, _, cx| {
                p.clock = None;
                p.reverse = false;
                p.frame = (p.frame + if forward { 1 } else { n - 1 }) % n;
                p.load(cx);
                cx.notify();
            }))
        };
        let (label, glyph) = if self.clock.is_some() {
            ("Pause clip", "pause")
        } else {
            ("Play clip", "play")
        };
        let play = tool(&self.kit, label, glyph, false, false).on_click(cx.listener(
            move |p, _, _, cx| {
                if p.clock.take().is_none() && n > 1 {
                    if p.clip.loop_mode == LoopMode::Once && p.frame + 1 == n {
                        p.frame = 0;
                        p.load(cx);
                    }
                    p.clock = Some(Rc::new(Cell::new(false)));
                }
                cx.notify();
            },
        ));
        let marker = self
            .clip
            .markers
            .iter()
            .find(|m| m.frame == self.frame)
            .map(|m| m.name.as_str())
            .unwrap_or_default();
        row.child(
            div()
                .flex()
                .w(px(100.))
                .flex_col()
                .items_center()
                .child(format!("Frame {} of {}", self.frame + 1, n))
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .text_center()
                        .child(format!("{seconds:.3} s {marker}")),
                )
                .child(
                    div()
                        .flex()
                        .child(step(false))
                        .when(n > 1, |s| s.child(play))
                        .child(step(true)),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::crop;
    use gpui::{Bounds, point, px, size};
    #[test]
    fn sheet_crop_follows_top_down_row_order_and_aspect() {
        let bounds = Bounds::new(point(px(100.), px(200.)), size(px(96.), px(48.)));
        let area = crop(bounds, 4, 3, 9);
        assert_eq!(area.origin, point(px(4.), px(104.)));
        assert_eq!(area.size, size(px(384.), px(144.)));
    }
}
