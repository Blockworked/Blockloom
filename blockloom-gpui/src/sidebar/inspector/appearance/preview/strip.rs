//! Only the four visible frames borrow images from the preview cache.
use super::{Picture, crop};
use blockloom_core::animation::ClipFrame;
use gpui::{prelude::*, *};
use std::{cell::Cell, ops::Range, rc::Rc};

const SLOTS: usize = 4;
const SIDE: f32 = 50.;
const GAP: f32 = 2.;
const WIDTH: f32 = (SIDE + GAP) * SLOTS as f32 - GAP;

#[derive(Default)]
pub(super) struct Strip {
    first: usize,
    selected: Option<usize>,
    wheel: f32,
    origin: Rc<Cell<Pixels>>,
    grab: Option<f32>,
}

impl Strip {
    // The cache consults this before layout. Scrolling a paused clip doesn't seek.
    fn visible(&self, count: usize, frame: usize, playing: bool) -> Range<usize> {
        let mut first = self.first.min(count.saturating_sub(SLOTS));
        if playing || self.selected != Some(frame) {
            let current = frame.min(count.saturating_sub(1));
            first = first.min(current).max((current + 1).saturating_sub(SLOTS));
        }
        first..(first + SLOTS).min(count)
    }

    fn scroll(&mut self, count: usize, p: Point<Pixels>) -> bool {
        let limit = count.saturating_sub(SLOTS);
        let (x, y) = (f32::from(p.x), f32::from(p.y));
        let distance = -if x.abs() > y.abs() { x } else { y };
        if distance == 0.
            || (distance < 0. && self.first == 0)
            || (distance > 0. && self.first == limit)
        {
            self.wheel = 0.;
            return false;
        }
        if distance.signum() != self.wheel.signum() {
            self.wheel = 0.;
        }
        self.wheel += distance / (SIDE + GAP);
        let steps = self.wheel.trunc();
        self.wheel -= steps;
        self.first = self.first.saturating_add_signed(steps as isize).min(limit);
        true
    }
}

#[derive(Clone, Copy)]
struct Thumb {
    left: f32,
    width: f32,
    limit: usize,
}

impl Thumb {
    fn new(count: usize, first: usize) -> Self {
        let width = (WIDTH * SLOTS as f32 / count as f32).clamp(18., WIDTH);
        let limit = count.saturating_sub(SLOTS);
        let left = (WIDTH - width) * first as f32 / limit.max(1) as f32;
        Self { left, width, limit }
    }

    fn grab(self, x: f32) -> f32 {
        if (self.left..=self.left + self.width).contains(&x) {
            x - self.left
        } else {
            self.width / 2.
        }
    }

    fn offset(self, x: f32, grab: f32) -> usize {
        let fraction = ((x - grab) / (WIDTH - self.width).max(1.)).clamp(0., 1.);
        (fraction * self.limit as f32).round() as usize
    }
}

fn geometry(frame: ClipFrame<'_>, width: u32, height: u32) -> (u32, u32, u32, f32, f32) {
    let (cols, rows, index) = match frame {
        ClipFrame::Cell {
            columns,
            rows,
            index,
            ..
        } => (columns, rows, index),
        ClipFrame::File(_) => (1, 1, 0),
    };
    let (w, h) = (width as f32 / cols as f32, height as f32 / rows as f32);
    let scale = (SIDE - 6.) / w.max(h);
    (cols, rows, index, w * scale, h * scale)
}

impl Picture {
    pub(super) fn visible_frames(&self) -> Range<usize> {
        self.strip
            .visible(self.clip.frame_count(), self.frame, self.clock.is_some())
    }

    fn thumbnail(&self, frame: usize, cx: &Context<Self>) -> Stateful<Div> {
        let selected = frame == self.frame;
        let marked = self.clip.markers.iter().any(|m| m.frame == frame);
        let accent = self.kit.c("accent");
        let hover = self.kit.c("hover");
        let mut cell = div()
            .id(("clip-frame", frame))
            .role(Role::ListBoxOption)
            .aria_position_in_set(frame + 1)
            .aria_size_of_set(self.clip.frame_count())
            .aria_selected(selected)
            .aria_label(format!(
                "Frame {}{}",
                frame + 1,
                if marked { ", marked" } else { "" }
            ))
            .relative()
            .flex_none()
            .size(px(SIDE))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .border_1()
            .border_color(self.kit.c("borderSoft"))
            .when(selected, |s| s.border_2().border_color(accent))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |player, _, _, cx| player.select(frame, cx)));
        match (self.clip.frame(frame), self.image(frame)) {
            (Some(source), Some(Ok(image))) => {
                let (cols, rows, index, w, h) = geometry(source, image.width, image.height);
                let pixels = image.pixels.clone();
                let overlay = self.overlay;
                cell = cell.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            if window.content_mask().bounds.intersects(&bounds) {
                                let _ = window.paint_image(
                                    bounds,
                                    crop(bounds, cols, rows, index),
                                    px(0.).into(),
                                    pixels,
                                    0,
                                    false,
                                );
                                overlay.paint(bounds, window);
                            }
                        },
                    )
                    .w(px(w))
                    .h(px(h))
                    .flex_none(),
                );
            }
            (_, Some(Err(message))) => {
                cell = cell.aria_description(*message).child(crate::frame::icon(
                    &self.kit,
                    "triangle-alert",
                    16.,
                    "warning",
                ));
            }
            _ => cell = cell.text_color(self.kit.c("textDim")).child("…"),
        }
        cell.when(marked, |s| {
            s.child(
                div()
                    .absolute()
                    .top(px(2.))
                    .right(px(2.))
                    .size(px(6.))
                    .rounded(px(3.))
                    .bg(accent),
            )
        })
    }

    fn move_thumb(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(grab) = self.strip.grab else { return };
        let thumb = Thumb::new(self.clip.frame_count(), self.strip.first);
        let next = thumb.offset(f32::from(x - self.strip.origin.get()), grab);
        if self.strip.first != next {
            self.strip.first = next;
            self.strip.wheel = 0.;
            self.select(self.frame, cx);
        }
    }

    fn scrollbar(&self, cx: &Context<Self>) -> Stateful<Div> {
        let thumb = Thumb::new(self.clip.frame_count(), self.strip.first);
        let origin = self.strip.origin.clone();
        div()
            .id("clip-scroll")
            .relative()
            .flex_none()
            .w(px(WIDTH))
            .h(px(14.))
            .role(Role::ScrollBar)
            .aria_orientation(Orientation::Horizontal)
            .aria_label("Visible clip frames")
            .aria_min_numeric_value(1.)
            .aria_max_numeric_value((thumb.limit + 1) as f64)
            .aria_numeric_value((self.strip.first + 1) as f64)
            .cursor_pointer()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, _, _| origin.set(bounds.origin.x),
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top(px(6.))
                    .w_full()
                    .h(px(2.))
                    .bg(self.kit.c("borderSoft")),
            )
            .child(
                div()
                    .absolute()
                    .left(px(thumb.left))
                    .top(px(4.))
                    .w(px(thumb.width))
                    .h(px(6.))
                    .rounded(px(3.))
                    .bg(self.kit.c("textDim")),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |p, e: &MouseDownEvent, _, cx| {
                    p.strip.grab = Some(thumb.grab(f32::from(e.position.x - p.strip.origin.get())));
                    p.move_thumb(e.position.x, cx);
                    cx.stop_propagation();
                }),
            )
    }

    pub(super) fn frame_strip(&mut self, cx: &mut Context<Self>) -> Div {
        let count = self.clip.frame_count();
        let range = self.visible_frames();
        if self.strip.selected != Some(self.frame) {
            self.strip.wheel = 0.;
        }
        self.strip.first = range.start;
        self.strip.selected = Some(self.frame);
        let frames = div()
            .id("clip-frames")
            .role(Role::ListBox)
            .aria_orientation(Orientation::Horizontal)
            .aria_label("Clip frames")
            .tab_index(0)
            .flex()
            .flex_none()
            .gap(px(GAP))
            .children(range.map(|frame| self.thumbnail(frame, cx)))
            .on_key_down(cx.listener(move |p, e: &KeyDownEvent, _, cx| {
                if e.keystroke.modifiers.modified() || count == 0 {
                    return;
                }
                let next = match e.keystroke.key.as_str() {
                    "left" => p.frame.saturating_sub(1),
                    "right" => (p.frame + 1).min(count - 1),
                    "home" => 0,
                    "end" => count - 1,
                    _ => return,
                };
                // Home and End also reveal an already selected frame after scrolling.
                p.strip.selected = None;
                p.select(next, cx);
                cx.stop_propagation();
            }));
        let view = div()
            .flex()
            .flex_none()
            .flex_col()
            .items_center()
            .child(frames);
        if count <= SLOTS {
            return view;
        }
        let end = |p: &mut Picture, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Picture>| {
            p.move_thumb(e.position.x, cx);
            p.strip.grab = None;
        };
        view.child(self.scrollbar(cx))
            .on_scroll(cx.listener(move |p, event: &ScrollEvent, _, cx| {
                let first = p.strip.first;
                let pixels = blockstitch_gpui::scroll::scroll_pixels_with_base(
                    event,
                    (SIDE + GAP) / 3.,
                    cx.compositor_name(),
                    blockstitch_gpui::scroll::LIST_TOUCHPAD_BASE,
                );
                if p.strip.scroll(count, pixels) {
                    if p.strip.first != first {
                        p.select(p.frame, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|p, e: &MouseMoveEvent, _, cx| {
                if e.dragging() {
                    p.move_thumb(e.position.x, cx);
                } else {
                    p.strip.grab = None;
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(end))
            .on_mouse_up_out(MouseButton::Left, cx.listener(end))
    }
}

#[cfg(test)]
mod tests {
    use super::{SLOTS, Strip, Thumb, WIDTH, geometry};
    use blockloom_core::animation::{AnimationClip, SheetRange};
    use gpui::{point, px};

    #[test]
    fn selection_and_playback_follow_the_visible_window_without_reverting_scroll() {
        let mut strip = Strip::default();
        assert_eq!(strip.visible(0, 0, false), 0..0);
        assert_eq!(strip.visible(2, 1, true), 0..2);
        assert_eq!(strip.visible(65_536, 3, false), 0..SLOTS);
        strip.first = 35;
        strip.selected = Some(3);
        // Scrolling while paused can leave the selected image offscreen.
        assert_eq!(strip.visible(65_536, 3, false), 35..39);
        assert_eq!(strip.visible(65_536, 3, true), 3..7);
        assert_eq!(strip.visible(65_536, 37, false), 35..39);
        assert_eq!(strip.visible(65_536, 39, true), 36..40);
        assert_eq!(strip.visible(65_536, 34, true), 34..38);
        assert_eq!(strip.visible(65_536, 65_535, false), 65_532..65_536);
        assert_eq!(strip.visible(5, 3, false), 1..5);
    }

    #[test]
    fn precise_wheel_accumulates_and_hands_off_to_the_inspector_at_each_end() {
        let mut strip = Strip::default();
        let pixels = |x, y| point(px(x), px(y));
        assert!(!strip.scroll(6, pixels(0., 52.)));
        assert!(strip.scroll(6, pixels(-30., 4.)));
        assert_eq!(strip.first, 0);
        assert!(strip.scroll(6, pixels(-26., 0.)));
        assert_eq!(strip.first, 1);
        assert!(strip.scroll(6, pixels(0., -52.)));
        assert_eq!(strip.first, 2);
        assert!(!strip.scroll(6, pixels(0., -52.)));
        assert!(strip.scroll(6, pixels(0., 500.)));
        assert_eq!(strip.first, 0);
        assert!(!strip.scroll(4, pixels(0., -12.)));
    }

    #[test]
    fn grabbing_the_thumb_does_not_jump_and_the_track_reaches_both_ends() {
        for (count, first) in [(5, 0), (10, 3), (65_536, 4712)] {
            let bar = Thumb::new(count, first);
            assert!(bar.width >= 18.);
            let pointer = bar.left + 6.;
            let anchor = bar.grab(pointer);
            assert_eq!(bar.offset(pointer, anchor), first);
            assert_eq!(bar.offset(-125., anchor), 0);
            assert_eq!(bar.offset(WIDTH + 125., anchor), count - SLOTS);
            assert_eq!(bar.offset(WIDTH, bar.grab(WIDTH)), count - SLOTS);
        }
    }

    #[test]
    fn sheet_strip_respects_first_and_file_strip_keeps_each_image_aspect() {
        let mut clip = AnimationClip::new("Walk");
        clip.frames = vec!["tall.png".into(), "wide.png".into()];
        assert_eq!(
            geometry(clip.frame(0).unwrap(), 50, 100),
            (1, 1, 0, 22., 44.)
        );
        assert_eq!(
            geometry(clip.frame(1).unwrap(), 100, 50),
            (1, 1, 0, 44., 22.)
        );
        clip.sheet = Some(SheetRange {
            image: "sheet.png".into(),
            first: 6,
            count: 5,
            columns: 4,
            rows: 3,
        });
        assert_eq!(
            geometry(clip.frame(3).unwrap(), 800, 300),
            (4, 3, 9, 44., 22.)
        );
    }
}
