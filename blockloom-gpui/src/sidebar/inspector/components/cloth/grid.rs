//! Edit material points, never a simulated vertex buffer.
use super::{Curtain, DeformableSurface, Inspector};
use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
pub(super) struct Brush {
    grid: [u32; 2],
    pins: Vec<u32>,
    stroke: Option<(u32, bool)>,
    cursor: Option<u32>,
}

impl Brush {
    pub(super) fn reset(&mut self, grid: [u32; 2], pins: Vec<u32>) {
        *self = Self {
            grid,
            pins,
            ..Self::default()
        };
    }

    pub(super) fn resize_hint(&self) -> String {
        let [cols, rows] = self.grid;
        format!(
            "Grid changed: choose Top edge or Free all, or restore {cols} × {rows} to keep your pins."
        )
    }

    // A custom layout cannot silently acquire new material IDs after a resize.
    pub(super) fn layout(&self, surface: &mut DeformableSurface) -> bool {
        if self.grid == surface.grid {
            surface.pins.clone_from(&self.pins);
            return true;
        }
        surface.pins.clear();
        if self.pins.is_empty() {
            return true;
        }
        if self.pins
            == (0..self.grid[0])
                .map(|i| i * self.grid[1])
                .collect::<Vec<_>>()
        {
            surface.pins = surface.top();
            return true;
        }
        false
    }

    fn set(&mut self, pin: u32, on: bool) {
        if on {
            if !self.pins.contains(&pin) {
                self.pins.push(pin);
                self.pins.sort_unstable();
            }
        } else {
            self.pins.retain(|&p| p != pin);
        }
    }

    fn start(&mut self, pin: u32) {
        let on = !self.pins.contains(&pin);
        self.stroke = Some((pin, on));
        self.cursor = None;
        self.set(pin, on);
    }

    // Interpolate fast drags so one stroke can't leave holes between pointer events.
    fn drag(&mut self, pin: u32) -> bool {
        let Some((last, on)) = self.stroke else {
            return false;
        };
        if pin == last {
            return false;
        }
        let rows = self.grid[1];
        let [x, y] = [last / rows, last % rows];
        let [u, v] = [pin / rows, pin % rows];
        let steps = x.abs_diff(u).max(y.abs_diff(v));
        for i in 1..=steps {
            let mix = |a, b| (a * (steps - i) + b * i + steps / 2) / steps;
            self.set(mix(x, u) * rows + mix(y, v), on);
        }
        self.stroke = Some((pin, on));
        true
    }

    fn key(&mut self, key: &str) -> bool {
        let [cols, rows] = self.grid;
        let pin = self.cursor.unwrap_or(0);
        let [x, y] = [pin / rows, pin % rows];
        self.cursor = Some(match key {
            "left" => x.saturating_sub(1) * rows + y,
            "right" => (x + 1).min(cols - 1) * rows + y,
            "up" => x * rows + y.saturating_sub(1),
            "down" => x * rows + (y + 1).min(rows - 1),
            "space" | "enter" => {
                self.set(pin, !self.pins.contains(&pin));
                pin
            }
            _ => return false,
        });
        true
    }
}

#[derive(Clone, Copy)]
struct Map {
    first: Point<Pixels>,
    pitch: [f32; 2],
    grid: [u32; 2],
}

impl Map {
    fn new(bounds: Bounds<Pixels>, s: &DeformableSurface) -> Self {
        let [cols, rows] = s.grid;
        let full = [f32::from(bounds.size.width), f32::from(bounds.size.height)];
        let [w, h] = full.map(|d| (d - 22.).max(1.));
        let [width, height] = s.size;
        let scale = (w / width).min(h / height);
        // Reserve space between points on very long or very narrow sheets.
        let span = |n: u32, limit: f32, d: f32| (d * scale).max((n - 1) as f32 * 10.).min(limit);
        let sw = span(cols, w, width);
        let sh = span(rows, h, height);
        Self {
            first: bounds.origin + point(px((full[0] - sw) * 0.5), px((full[1] - sh) * 0.5)),
            pitch: [sw / (cols - 1) as f32, sh / (rows - 1) as f32],
            grid: s.grid,
        }
    }

    fn at(self, s: &DeformableSurface, pin: u32) -> Point<Pixels> {
        let [x, y, _] = s.rest(pin);
        let [w, h] = s.size;
        self.first
            + point(
                px((x / w + 0.5) * (self.grid[0] - 1) as f32 * self.pitch[0]),
                px(-y / h * (self.grid[1] - 1) as f32 * self.pitch[1]),
            )
    }

    fn hit(self, point: Point<Pixels>) -> Option<u32> {
        let p = point - self.first;
        let x = (f32::from(p.x) / self.pitch[0]).round();
        let y = (f32::from(p.y) / self.pitch[1]).round();
        ((0.0..self.grid[0] as f32).contains(&x) && (0.0..self.grid[1] as f32).contains(&y))
            .then_some(x as u32 * self.grid[1] + y as u32)
    }

    fn paint(
        self,
        s: &DeformableSurface,
        cursor: Option<u32>,
        ink: Hsla,
        paper: Hsla,
        window: &mut Window,
    ) {
        let at = |pin| self.at(s, pin);
        let color = blockstitch_gpui::color(&s.color, 1.);
        let [cols, rows] = self.grid;
        let mut wires = PathBuilder::stroke(px(1.));
        for i in 0..cols - 1 {
            for j in 0..rows - 1 {
                let origin = at(i * rows + j);
                let extent = at((i + 1) * rows + j + 1) - origin;
                let dark = s.checker && (i + j) % 2 == 0;
                window.paint_quad(fill(
                    Bounds::new(origin, size(extent.x, extent.y)),
                    color.opacity(if dark { 0.39 } else { 0.18 }),
                ));
            }
        }
        for [a, b, c] in s.triangles() {
            wires.move_to(at(a));
            wires.line_to(at(b));
            wires.line_to(at(c));
            wires.close();
        }
        if let Ok(path) = wires.build() {
            window.paint_path(path, ink.opacity(0.2));
        }
        for pin in 0..cols * rows {
            let on = s.pins.contains(&pin);
            let radius = px(if on { 4.5 } else { 2. });
            let marker = |r| Bounds::new(at(pin) - point(r, r), size(r * 2., r * 2.));
            if cursor == Some(pin) {
                window.paint_quad(quad(
                    marker(px(6.)),
                    px(1.),
                    paper,
                    px(1.),
                    ink,
                    BorderStyle::Solid,
                ));
            }
            window.paint_quad(quad(
                marker(radius),
                radius,
                if on { ink } else { ink.opacity(0.55) },
                px(if on { 1.5 } else { 0. }),
                paper,
                BorderStyle::Solid,
            ));
        }
    }
}

impl Curtain {
    pub(super) fn grid(
        &self,
        surface: &DeformableSurface,
        editable: bool,
        inspector: &Inspector,
        cx: &Context<Inspector>,
    ) -> Stateful<Div> {
        let bounds = Rc::new(Cell::new(None::<Map>));
        let paint = bounds.clone();
        let start = bounds.clone();
        let cursor = self
            .brush
            .cursor
            .filter(|_| self.brush.grid == surface.grid && editable);
        let ink = inspector.kit.c("text");
        let paper = inspector.kit.c("panel");
        let focus = inspector.kit.c("accent");
        let s = surface.clone();
        let board = div()
            .id("cloth-pins")
            .flex_none()
            .w_full()
            .h(px(216.))
            .border_1()
            .rounded(px(6.))
            .bg(inspector.kit.c("field"))
            .border_color(inspector.kit.c("border"))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let map = Map::new(bounds, &s);
                        paint.set(Some(map));
                        map.paint(&s, cursor, ink, paper, window);
                    },
                )
                .size_full(),
            );
        if !editable {
            return board;
        }
        let release =
            |this: &mut Inspector, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Inspector>| {
                if let Some(c) = this.curtain_mut() {
                    c.brush.stroke = None;
                }
            };
        let at = cursor.unwrap_or(0);
        let [_, rows] = surface.grid;
        let keyboard = surface.clone();
        let mouse = surface.clone();
        board
            .cursor(CursorStyle::Crosshair)
            .role(Role::Button)
            .aria_label(format!(
                "Pins, column {}, row {}, {}. Arrow keys move, Space toggles a pin.",
                at / rows + 1,
                at % rows + 1,
                if surface.pins.contains(&at) {
                    "pinned"
                } else {
                    "free"
                }
            ))
            .tab_index(0)
            .focus_visible(move |s| s.border_color(focus))
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                if !e.keystroke.modifiers.modified()
                    && let Some(c) = this.curtain_mut()
                {
                    if c.brush.grid != keyboard.grid {
                        c.brush.reset(keyboard.grid, keyboard.pins.clone());
                    }
                    if c.brush.key(&e.keystroke.key) {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    if let Some(pin) = start.get().and_then(|m| m.hit(e.position))
                        && let Some(c) = this.curtain_mut()
                    {
                        if c.brush.grid != mouse.grid {
                            c.brush.reset(mouse.grid, mouse.pins.clone());
                        }
                        c.brush.start(pin);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if e.dragging()
                    && let Some(pin) = bounds.get().and_then(|m| m.hit(e.position))
                    && let Some(c) = this.curtain_mut()
                    && c.brush.drag(pin)
                {
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release))
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, Brush, DeformableSurface, Map, point, px, size};

    #[test]
    fn every_rest_point_is_selectable_on_wide_and_tall_sheets() {
        let bounds = Bounds::new(point(px(11.), px(37.)), size(px(176.), px(216.)));
        for grid in [[6, 14], [10, 10], [14, 6], [14, 14]] {
            for size in [[0.95; 2], [3., 0.1], [0.1, 3.]] {
                let s = DeformableSurface {
                    grid,
                    size,
                    ..Default::default()
                };
                let map = Map::new(bounds, &s);
                for id in 0..grid[0] * grid[1] {
                    assert_eq!(map.hit(map.at(&s, id)), Some(id));
                }
                assert!(map.hit(point(px(-100.), px(0.))).is_none());
            }
        }
    }

    #[test]
    fn brush_toggles_once_per_stroke_and_interpolates_fast_drags() {
        let mut brush = Brush::default();
        brush.reset([6, 7], vec![]);
        brush.start(0);
        assert!(brush.drag(35));
        assert_eq!(brush.pins, [0, 7, 14, 21, 28, 35]);
        assert!(brush.drag(0));
        assert_eq!(brush.pins, [0, 7, 14, 21, 28, 35]);
        brush.start(14);
        assert!(brush.drag(28));
        assert_eq!(brush.pins, [0, 7, 35]);
        brush.stroke = None;
        assert!(!brush.drag(35));
        assert!(brush.key("right"));
        assert!(brush.key("space"));
        assert_eq!(brush.pins, [0, 35]);
        assert!(brush.key("down"));
        assert!(brush.key("enter"));
        assert_eq!(brush.pins, [0, 8, 35]);
    }

    #[test]
    fn topology_changes_rebuild_edge_and_free_presets_but_never_alias_custom_pins() {
        let mut brush = Brush::default();
        let mut s = DeformableSurface::default();
        brush.reset(s.grid, s.top());
        s.grid = [13, 7];
        assert!(brush.layout(&mut s));
        assert_eq!(s.pins, s.top());
        brush.reset(s.grid, vec![]);
        s.grid = [6, 14];
        assert!(brush.layout(&mut s));
        assert!(s.pins.is_empty());
        brush.reset(s.grid, vec![1, 13, 22, 69]);
        s.grid = [14, 6];
        assert!(!brush.layout(&mut s));
        assert!(brush.resize_hint().contains("6 × 14"));
        assert!(s.pins.is_empty());
        s.grid = [6, 14];
        assert!(brush.layout(&mut s));
        assert_eq!(s.pins, [1, 13, 22, 69]);
        brush.reset(s.grid, (0..84).collect());
        assert!(brush.layout(&mut s));
        assert!(s.validate().is_err());
    }
}
