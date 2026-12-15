use super::Panel;
use blockloom_core::cloud_layers::COVERAGE_SIZE;
use gpui::{prelude::*, *};
use image::{Frame, RgbaImage};
use std::sync::Arc;

impl Panel {
    pub(super) fn refresh_image(&mut self, window: &mut Window, cx: &mut App) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        if let Some(old) = self.image.take() {
            cx.drop_image(old, Some(window));
        }
        let Some(mask) = self.layers.get(self.index).and_then(|l| l.pixels.as_ref()) else {
            return;
        };
        let pixels = mask.iter().flat_map(|&v| [v, v, v, 255]).collect();
        let frame = RgbaImage::from_raw(COVERAGE_SIZE, COVERAGE_SIZE, pixels).unwrap();
        self.image = Some(Arc::new(RenderImage::new(vec![Frame::new(frame)])));
    }

    fn at(&self, pos: Point<Pixels>) -> Option<[f32; 2]> {
        let rect = self.bounds.get();
        if !rect.contains(&pos) || rect.size.width <= px(0.) || rect.size.height <= px(0.) {
            return None;
        }
        let p = pos - rect.origin;
        Some([p.x / rect.size.width, p.y / rect.size.height])
    }

    pub(super) fn tile(&self, cx: &Context<Self>) -> Stateful<Div> {
        let side = self.width.min(256.) as f32;
        let bounds = self.bounds.clone();
        let image = self.image.clone();
        let mut view = div()
            .id("cloud-tile")
            .size(px(side))
            .flex_none()
            .relative()
            .overflow_hidden()
            .rounded(px(5.))
            .bg(self.kit.c("field"))
            .cursor(CursorStyle::Crosshair);
        if image.is_none() {
            return view
                .flex()
                .items_center()
                .justify_center()
                .text_color(self.kit.c("textDim"))
                .child(if self.error.is_empty() {
                    "Loading coverage…"
                } else {
                    "Coverage unavailable"
                });
        }
        view = view.child(
            canvas(
                move |rect, _, _| bounds.set(rect),
                move |rect, _, window, _| {
                    if let Some(image) = image {
                        let _ = window.paint_image(rect, rect, px(5.).into(), image, 0, false);
                    }
                },
            )
            .size_full(),
        );
        if let Some([x, y]) = self.hover
            && let Ok(brush) = self.brush(cx)
        {
            let r = (brush.radius * side).max(2.);
            view = view.child(
                div()
                    .absolute()
                    .left(px(x * side - r))
                    .top(px(y * side - r))
                    .size(px(2. * r))
                    .rounded_full()
                    .border_1()
                    .border_color(white())
                    .child(
                        div()
                            .size_full()
                            .rounded_full()
                            .border_1()
                            .border_color(black()),
                    ),
            );
        }
        let release = |this: &mut Panel,
                       _: &MouseUpEvent,
                       _: &mut Window,
                       _: &mut Context<Panel>| this.dragging = false;
        view.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                if let Some(at) = this.at(ev.position) {
                    match this.brush(cx) {
                        Ok(brush) => {
                            this.error.clear();
                            this.layers[this.index].begin(brush, at);
                            this.dragging = true;
                            this.dirty = true;
                        }
                        Err(e) => this.error = e,
                    }
                    cx.stop_propagation();
                    cx.notify();
                }
            }),
        )
        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
            this.hover = this.at(ev.position);
            if this.dragging
                && ev.dragging()
                && let Some(at) = this.hover
            {
                this.layers[this.index].extend(at);
                this.dirty = true;
            }
            cx.notify();
        }))
        .on_hover(cx.listener(|this, hover: &bool, _, cx| {
            if !*hover {
                this.hover = None;
                this.dragging = false;
                cx.notify();
            }
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(release))
        .on_mouse_up_out(MouseButton::Left, cx.listener(release))
    }
}
