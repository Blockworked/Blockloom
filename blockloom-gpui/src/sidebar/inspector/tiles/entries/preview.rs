//! One decoded sheet for the open draft, clipped to the current frame.
use super::{Panel, TileAnimation};
use crate::{
    assets::thumbnails::{Preview, read_image},
    workspace::tool,
};
use blockstitch_gpui::controls::Kit;
use gpui::{prelude::*, *};
use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

// Only wake a visible preview when its sheet cell could change.
struct Clock {
    start: Instant,
    pending: Cell<bool>,
}

impl Clock {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            start: Instant::now(),
            pending: Cell::new(false),
        })
    }

    fn schedule(self: &Rc<Self>, fps: f32, player: WeakEntity<Player>, cx: &App) {
        if self.pending.replace(true) {
            return;
        }
        let clock = Rc::downgrade(self);
        let delay = (1. - (self.start.elapsed().as_secs_f32() * fps).fract()) / fps;
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_secs_f32(delay))
                .await;
            if let Some(clock) = clock.upgrade() {
                clock.pending.set(false);
                let _ = player.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }
}

pub(super) struct Player {
    kit: Rc<Kit>,
    clip: TileAnimation,
    cols: i32,
    rows: i32,
    frame: usize,
    clock: Option<Rc<Clock>>,
    image: Option<Result<Preview, &'static str>>,
}

impl Player {
    pub(super) fn new(
        kit: Rc<Kit>,
        panel: &Panel,
        clip: TileAnimation,
        cx: &mut Context<Self>,
    ) -> Self {
        let path = panel.values["tileset"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let root = PathBuf::from(panel.scope["folder"].as_str().unwrap_or_default());
        let image = if path.is_empty() {
            Some(Err("Choose a tileset to preview the image."))
        } else {
            let read = cx
                .background_executor()
                .spawn(async move { read_image(&root, &path) });
            cx.spawn(async move |player, cx| {
                let image = read.await;
                let _ = player.update(cx, |p, cx| {
                    p.image = Some(image);
                    cx.notify();
                });
            })
            .detach();
            None
        };
        cx.on_release(|p, cx| {
            if let Some(Ok(image)) = p.image.take() {
                cx.drop_image(image.pixels, None);
            }
        })
        .detach();
        let extent = |key: &str| {
            panel.values[key]
                .as_u64()
                .unwrap_or(1)
                .clamp(1, i32::MAX as u64) as i32
        };
        Self {
            kit,
            clip,
            cols: extent("sheet_columns"),
            rows: extent("sheet_rows"),
            frame: 0,
            clock: None,
            image,
        }
    }

    pub(super) fn set(&mut self, clip: &TileAnimation, cx: &mut Context<Self>) {
        if self.clip != *clip {
            self.clip.clone_from(clip);
            self.frame = 0;
            self.clock = (self.clock.is_some() && clip.frames.len() > 1).then(Clock::new);
            cx.notify();
        }
    }
}

fn fit(bounds: Bounds<Pixels>, aspect: f32) -> Bounds<Pixels> {
    let w = bounds.size.width * aspect.min(1.);
    let h = bounds.size.height / aspect.max(1.);
    Bounds::new(
        bounds.origin + point((bounds.size.width - w) / 2., (bounds.size.height - h) / 2.),
        size(w, h),
    )
}

fn crop(bounds: Bounds<Pixels>, tile: i32, cols: i32, rows: i32) -> Bounds<Pixels> {
    let w = bounds.size.width;
    let h = bounds.size.height;
    Bounds::new(
        bounds.origin - point(w * (tile % cols) as f32, h * (tile / cols) as f32),
        size(w * cols as f32, h * rows as f32),
    )
}

impl Render for Player {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.clip.frames.len();
        let mut view = div().flex_none().flex().flex_col().gap_1();
        if n == 0 {
            return view;
        }
        let clock = self.clock.clone();
        let player = cx.weak_entity();
        let fps = self.clip.fps;
        let index = clock.as_ref().map_or(self.frame, |t| {
            (self.frame + self.clip.frame_index(t.start.elapsed().as_secs_f32())) % n
        });
        let tile = self.clip.frames[index];
        let playing = clock.is_some();
        let (cols, rows) = (self.cols, self.rows);
        let pixels = match &self.image {
            Some(Ok(image)) => {
                let extent = image.pixels.size(0);
                if extent.width.0 < cols || extent.height.0 < rows {
                    view = view.child(div().text_color(self.kit.c("textDim")).child(
                        "Tiles are too small for this preview. Check the animation in Game.",
                    ));
                    None
                } else {
                    let aspect =
                        (image.width as f32 / cols as f32) / (image.height as f32 / rows as f32);
                    Some((image.pixels.clone(), aspect))
                }
            }
            Some(Err(reason)) => {
                view = view.child(div().text_color(self.kit.c("textDim")).child(*reason));
                None
            }
            None => None,
        };
        let picture = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                if window.content_mask().bounds.intersects(&bounds) {
                    if let Some(clock) = clock
                        && window.is_window_active()
                    {
                        clock.schedule(fps, player, cx);
                    }
                    if let Some((image, aspect)) = pixels {
                        let bounds = fit(bounds, aspect);
                        let _ = window.paint_image(
                            bounds,
                            crop(bounds, tile, cols, rows),
                            px(3.).into(),
                            image,
                            0,
                            false,
                        );
                    }
                }
            },
        )
        .size(px(42.))
        .flex_none();
        let mut strip = div().flex().items_center().gap_1().child(picture).child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(format!("Tile {tile}")))
                .child(
                    div()
                        .text_color(self.kit.c("textDim"))
                        .truncate()
                        .child(format!("{} of {n}", index + 1)),
                ),
        );
        if n > 1 {
            let step = |name, glyph: &str, by| {
                tool(&self.kit, name, glyph, false, false).on_click(cx.listener(
                    move |p, _, _, cx| {
                        p.clock = None;
                        p.frame = (index + by) % n;
                        cx.notify();
                    },
                ))
            };
            let (label, icon) = if playing {
                ("Pause preview", "pause")
            } else {
                ("Play preview", "play")
            };
            strip = strip
                .child(step("Previous frame", "chevron-left", n - 1))
                .child(
                    tool(&self.kit, label, icon, playing, false).on_click(cx.listener(
                        move |p, _, _, cx| {
                            p.frame = index;
                            p.clock = (!playing).then(Clock::new);
                            cx.notify();
                        },
                    )),
                )
                .child(step("Next frame", "chevron-right", 1));
        }
        view.child(strip)
    }
}

#[cfg(test)]
mod tests {
    use super::{crop, fit};
    use gpui::{Bounds, point, px, size};
    #[test]
    fn preview_clips_to_top_down_sheet_rows() {
        let bounds = Bounds::new(point(px(16.), px(70.)), size(px(42.), px(42.)));
        assert_eq!(
            fit(bounds, 2.),
            Bounds::new(point(px(16.), px(80.5)), size(px(42.), px(21.)))
        );
        assert_eq!(
            fit(bounds, 0.5),
            Bounds::new(point(px(26.5), px(70.)), size(px(21.), px(42.)))
        );
        assert_eq!(crop(bounds, 0, 4, 2).origin, bounds.origin);
        assert_eq!(
            crop(bounds, 6, 4, 2),
            Bounds::new(point(px(-68.), px(28.)), size(px(168.), px(84.)))
        );
    }
}
