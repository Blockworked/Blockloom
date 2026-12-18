use super::{
    Panel,
    draft::{self, DIALS, Dial},
};
use blockloom_core::director::TimeKey;
use gpui::{prelude::*, *};

const PAD: f32 = 8.;
#[derive(Clone, Copy)]
struct Plot {
    bounds: Bounds<Pixels>,
    dial: &'static Dial,
}

impl Plot {
    fn at(self, hour: f32, value: f32) -> Point<Pixels> {
        let ratio = ((value - self.dial.low) / (self.dial.high - self.dial.low)).clamp(0., 1.);
        self.bounds.origin
            + point(
                px(PAD) + (self.bounds.size.width - px(2. * PAD)) * (hour / 24.),
                px(PAD) + (self.bounds.size.height - px(2. * PAD)) * (1. - ratio),
            )
    }

    fn key(self, p: Point<Pixels>) -> TimeKey {
        let local = p - self.bounds.origin;
        let ratio = |x: Pixels, width: Pixels| {
            ((f32::from(x) - PAD) / (f32::from(width) - 2. * PAD).max(1.)).clamp(0., 1.)
        };
        let time = (ratio(local.x, self.bounds.size.width) * 2400.)
            .round()
            .min(2399.)
            / 100.;
        let v = self.dial.high
            - ratio(local.y, self.bounds.size.height) * (self.dial.high - self.dial.low);
        TimeKey::at(time, (v * 10000.).round() / 10000.)
    }

    fn nearest(self, keys: &[TimeKey], point: Point<Pixels>) -> Option<usize> {
        keys.iter()
            .enumerate()
            .filter_map(|(i, k)| {
                let d = self.at(k.time, k.value) - point;
                let distance = f32::from(d.x).hypot(f32::from(d.y));
                (distance <= 10.).then_some((i, distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }
}

impl Panel {
    fn plot(&self) -> Plot {
        Plot {
            bounds: self.plot.get(),
            dial: &DIALS[self.dial],
        }
    }

    pub(super) fn remove_key(&mut self, i: usize, cx: &mut Context<Self>) {
        self.dragging = false;
        if i < self.track().keys.len() {
            self.track().keys.remove(i);
            self.select_key(None, cx);
        }
    }

    fn plot_press(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        if !self.commit_key(cx) {
            return;
        }
        let plot = self.plot();
        if let Some(i) = plot.nearest(&self.track().keys, e.position) {
            if e.click_count == 2 {
                self.remove_key(i, cx);
                return;
            }
            self.select_key(Some(i), cx);
        } else {
            let key = plot.key(e.position);
            match draft::write(self.track(), None, key) {
                Ok(i) => self.select_key(Some(i), cx),
                Err(e) => {
                    self.error = e;
                    cx.notify();
                    return;
                }
            }
        }
        self.dragging = true;
    }

    pub(super) fn curve(&mut self, cx: &Context<Self>) -> Div {
        let bounds_cell = self.plot.clone();
        let dial = &DIALS[self.dial];
        let selected = self.selected;
        let track = self.track().clone();
        let grid = self.kit.c("borderSoft");
        let edge = self.kit.c("border");
        let accent = self.kit.c("accent");
        let fg = self.kit.c("text");
        let release = |this: &mut Self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>| {
            this.dragging = false
        };
        let graph = div()
            .id("director-curve")
            .relative()
            .h(px(125.))
            .w_full()
            .flex_none()
            .rounded(px(6.))
            .border_1()
            .border_color(edge)
            .bg(self.kit.c("field"))
            .cursor(CursorStyle::Crosshair)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        bounds_cell.set(bounds);
                        let plot = Plot { bounds, dial };
                        for hour in [0., 6., 12., 18., 24.] {
                            let line = Bounds::new(
                                plot.at(hour, dial.high),
                                size(px(1.), bounds.size.height - px(2. * PAD)),
                            );
                            window.paint_quad(fill(line, grid));
                        }
                        if track.is_empty() {
                            return;
                        }
                        let mut path = PathBuilder::stroke(px(2.));
                        for i in 0..=192 {
                            let time = i as f32 / 8.;
                            let p = plot.at(time, track.sample(time).unwrap());
                            if i == 0 {
                                path.move_to(p);
                            } else {
                                path.line_to(p);
                            }
                        }
                        if let Ok(p) = path.build() {
                            window.paint_path(p, accent);
                        }
                        for (i, k) in track.keys.iter().enumerate() {
                            let radius = px(if Some(i) == selected { 5.5 } else { 4. });
                            let center = plot.at(k.time, k.value);
                            let rect = Bounds::new(
                                center - point(radius, radius),
                                size(radius * 2., radius * 2.),
                            );
                            window.paint_quad(quad(
                                rect,
                                radius,
                                accent,
                                px(if Some(i) == selected { 2. } else { 0. }),
                                fg,
                                BorderStyle::Solid,
                            ));
                        }
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| this.plot_press(e, cx)),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.dragging
                    && e.dragging()
                    && let Some(i) = this.selected
                {
                    let k = this.plot().key(e.position);
                    let old = this.track().keys[i];
                    let key = TimeKey {
                        time: k.time,
                        value: k.value,
                        ..old
                    };
                    if let Ok(index) = draft::write(this.track(), Some(i), key) {
                        this.select_key(Some(index), cx);
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .child(graph)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(11.))
                    .text_color(self.kit.c("textDim"))
                    .children(["0h", "6h", "12h", "18h", "24h"]),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, DIALS, Plot, point, px, size};

    #[test]
    fn curve_uses_embedded_bounds_and_never_stores_24_as_a_duplicate_midnight() {
        let plot = Plot {
            bounds: Bounds::new(point(px(360.), px(180.)), size(px(480.), px(135.))),
            dial: &DIALS[0],
        };
        let key = plot.key(plot.at(12., 45.));
        assert_eq!((key.time, key.value), (12., 45.));
        assert_eq!(plot.nearest(&[key], plot.at(12., 45.)), Some(0));
        assert_eq!(plot.key(plot.at(24., -90.)).time, 23.99);
    }
}
