//! Rasterize only the visible part of the artboard, even when zoomed in.
use super::{
    Drawing,
    document::{Background, Board, Kind, Pt, Shape, Style, color, constrain},
    edit::Tool,
};
use gpui::{prelude::*, *};
use image::{Frame, RgbaImage};
use std::{
    cell::Cell,
    rc::{Rc, Weak},
    sync::Arc,
};
use tiny_skia::{Pixmap, Transform};

#[derive(Default)]
pub(super) struct Stage {
    bounds: Rc<Cell<Bounds<Pixels>>>,
    zoom: i32,
    pan: Point<Pixels>,
    panning: Option<Point<Pixels>>,
    next: Option<Point<Pixels>>,
}

#[derive(Clone, Copy, PartialEq)]
struct View {
    rect: Bounds<Pixels>,
    scale: f32,
    clip: Bounds<Pixels>,
}

impl View {
    fn screen(&self, p: Pt) -> Point<Pixels> {
        self.rect.origin + point(px(p[0] * self.scale), px(p[1] * self.scale))
    }

    fn local(&self, p: Point<Pixels>) -> Pt {
        let local = p - self.rect.origin;
        [local.x / px(self.scale), local.y / px(self.scale)]
    }

    fn selection(&self, shape: &Shape, reshape: bool, accent: Hsla, window: &mut Window) {
        if reshape {
            let mut previous: Option<Point<Pixels>> = None;
            for &p in shape.vertices().iter() {
                let at = self.screen(p);
                if shape.kind == Kind::Brush
                    && previous.is_some_and(|last| {
                        f32::from(last.x - at.x).hypot(f32::from(last.y - at.y)) < 10.
                    })
                {
                    continue;
                }
                previous = Some(at);
                self.handle(p, false, accent, window);
            }
            return;
        }
        let [start, end] = shape.bounds();
        let origin = self.screen(start);
        let extent = self.screen(end) - origin;
        let rect = Bounds::new(origin, size(extent.x.max(px(1.)), extent.y.max(px(1.))));
        let rect = if shape.points.len() == 1 {
            rect.dilate(px(shape.style.width * self.scale * 0.5))
        } else {
            rect
        };
        window.paint_quad(outline(rect.dilate(px(2.)), white(), BorderStyle::Solid));
        window.paint_quad(outline(rect.dilate(px(1.)), accent, BorderStyle::Solid));
        for at in shape.handles() {
            self.handle(at, false, accent, window);
        }
    }

    fn handle(&self, at: Pt, first: bool, accent: Hsla, window: &mut Window) {
        let r = px(if first { 6. } else { 4. });
        let bounds = Bounds::new(self.screen(at) - point(r, r), size(r * 2., r * 2.));
        window.paint_quad(quad(
            bounds,
            px(1.),
            if first { accent } else { white() },
            px(1.),
            accent,
            BorderStyle::Solid,
        ));
    }

    fn polygon(
        &self,
        points: &[Pt],
        next: Option<Point<Pixels>>,
        style: &Style,
        accent: Hsla,
        window: &mut Window,
    ) {
        let next = next.filter(|p| self.rect.contains(p));
        let fill = style
            .fill
            .as_deref()
            .and_then(color)
            .map(|c| Hsla::from(rgb(c)).opacity(style.opacity));
        for (mut path, color) in [
            (PathBuilder::fill(), fill),
            (PathBuilder::stroke(px(1.5)), Some(accent)),
        ] {
            let Some(color) = color else { continue };
            path.move_to(self.screen(points[0]));
            for &p in &points[1..] {
                path.line_to(self.screen(p));
            }
            if let Some(p) = next {
                path.line_to(p);
            }
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        }
        for (i, &p) in points.iter().enumerate() {
            self.handle(p, i == 0, accent, window);
        }
    }

    fn image(
        &self,
        board: &Board,
        background: Option<&Background>,
        dpi: f32,
        dark: bool,
    ) -> Option<Arc<RenderImage>> {
        if self.clip.is_empty() {
            return None;
        }
        let width = f32::from(self.clip.size.width);
        let height = f32::from(self.clip.size.height);
        let density = dpi.min(2048. / width.max(height));
        let w = (width * density).ceil().max(1.) as u32;
        let h = (height * density).ceil().max(1.) as u32;
        let mut pixmap = Pixmap::new(w, h)?;
        let offset = self.rect.origin - self.clip.origin;
        let dx = f32::from(offset.x) * density;
        let dy = f32::from(offset.y) * density;
        let scale = self.scale * density;
        board.paint(
            &mut pixmap,
            background,
            Transform::from_row(scale, 0., 0., scale, dx, dy),
        );

        // Composite over checks and swap RGBA to the window's BGRA order.
        let tile = (10. * density).round().max(1.) as usize;
        let checks = if dark { [49u16, 60] } else { [251, 224] };
        let mut bytes = pixmap.take();
        for (y, row) in bytes.chunks_exact_mut(w as usize * 4).enumerate() {
            let y = (y + (-dy).round() as usize) / tile;
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = (x + (-dx).round() as usize) / tile;
                let check = checks[(x + y) % 2];
                let light = (check * u16::from(255 - pixel[3]) / 255) as u8;
                pixel.swap(0, 2);
                for value in &mut pixel[..3] {
                    *value = value.saturating_add(light);
                }
                pixel[3] = 255;
            }
        }
        let frame = Frame::new(RgbaImage::from_raw(w, h, bytes)?);
        Some(Arc::new(RenderImage::new(vec![frame])))
    }
}

struct Cached {
    board: Weak<Board>,
    view: View,
    dpi: f32,
    image: Arc<RenderImage>,
}

impl Stage {
    fn view(area: Bounds<Pixels>, board: &Board, pan: Point<Pixels>, zoom: i32) -> View {
        let width = board.width as f32;
        let height = board.height as f32;
        let fit = ((f32::from(area.size.width) - 40.).max(1.) / width)
            .min((f32::from(area.size.height) - 40.).max(1.) / height);
        let scale = (fit * 2f32.powf(zoom as f32 * 0.5)).min(1024.);
        let extent = size(px(width * scale), px(height * scale));
        let center = area.center() + pan;
        let origin = center - point(extent.width * 0.5, extent.height * 0.5);
        let rect = Bounds::new(origin, extent);
        View {
            rect,
            scale,
            clip: area.intersect(&rect),
        }
    }

    fn current(&self, board: &Board) -> View {
        Self::view(self.bounds.get(), board, self.pan, self.zoom)
    }

    fn limit_pan(&mut self, board: &Board) {
        let view = self.current(board);
        let area = self.bounds.get();
        let limit = |value: Pixels, total: Pixels| {
            let limit = (total * 0.5 - px(40.)).max(px(0.));
            value.clamp(-limit, limit)
        };
        self.pan.x = limit(self.pan.x, view.rect.size.width + area.size.width);
        self.pan.y = limit(self.pan.y, view.rect.size.height + area.size.height);
    }

    pub fn zoom(&mut self, board: &Board, steps: i32, at: Option<Point<Pixels>>) {
        let before = self.current(board);
        let point = at.unwrap_or_else(|| self.bounds.get().center());
        self.zoom = (self.zoom + steps).clamp(-4, 12);
        self.pan += point - self.current(board).screen(before.local(point));
        self.limit_pan(board);
    }

    pub fn fit(&mut self) {
        self.zoom = 0;
        self.pan = Point::default();
        self.panning = None;
    }

    pub fn label(&self, board: &Board) -> String {
        format!("{:.0}%", 100. * self.current(board).scale)
    }
}

impl Drawing {
    fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked() {
            return;
        }
        self.focus.focus(window, cx);
        self.error = None;
        let board = &self.edit.current.board;
        let view = self.stage.current(board);
        let at = view.local(e.position);
        if self.edit.tool == Tool::Pan {
            self.stage.panning = Some(e.position);
        } else if self.edit.tool == Tool::Sample {
            if view.rect.contains(&e.position) {
                let color = board.sample(at, self.background.as_deref());
                if color.is_some() {
                    self.apply_color(color, cx);
                    self.edit.choose(self.sample_from);
                    self.sync_style(cx);
                } else {
                    self.error = Some("Transparent pixel: sample a visible color.");
                }
            }
        } else if self.edit.tool == Tool::Reshape && e.modifiers.alt {
            self.error = self.edit.remove_vertex(at, view.scale).err();
            self.sync_style(cx);
        } else if self.edit.tool == Tool::Draw(Kind::Polygon) && view.rect.contains(&e.position) {
            self.stage.next = None;
            self.error = self
                .edit
                .add_corner(at, view.scale, e.modifiers.shift)
                .err();
            self.sync_style(cx);
        } else if view.rect.contains(&e.position)
            || matches!(self.edit.tool, Tool::Select | Tool::Reshape)
        {
            self.error = self.edit.begin(at, view.scale).err();
            self.sync_style(cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn motion(&mut self, p: Point<Pixels>, shift: bool, cx: &mut Context<Self>) {
        let board = &self.edit.current.board;
        if let Some(last) = self.stage.panning {
            self.stage.pan += p - last;
            self.stage.limit_pan(board);
            self.stage.panning = Some(p);
        } else if let Some(&last) = self.edit.corners.last() {
            let view = self.stage.current(board);
            self.stage.next = Some(if shift {
                view.screen(constrain(last, view.local(p), true))
            } else {
                p
            });
        } else if self.edit.dragging() {
            let view = self.stage.current(board);
            let mut at = view.local(p);
            if matches!(self.edit.tool, Tool::Draw(_)) {
                at[0] = at[0].clamp(0., board.width as f32);
                at[1] = at[1].clamp(0., board.height as f32);
            }
            if let Err(error) = self.edit.drag_to(at, view.scale, shift) {
                self.error = Some(error);
            }
        } else {
            return;
        }
        cx.notify();
    }

    fn up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.stage.panning.is_none() && !self.edit.dragging() {
            return;
        }
        if self.edit.tool != Tool::Erase {
            self.motion(e.position, e.modifiers.shift, cx);
        }
        self.stage.panning = None;
        self.edit.finish();
        self.sync_style(cx);
        cx.notify();
    }

    fn wheel(&mut self, e: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked() || self.edit.dragging() {
            return;
        }
        let delta = e.delta.pixel_delta(window.line_height());
        let board = &self.edit.current.board;
        if e.modifiers.control || e.modifiers.platform {
            self.stage
                .zoom(board, f32::from(delta.y).signum() as i32, Some(e.position));
        } else {
            self.stage.pan += delta;
            self.stage.limit_pan(board);
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn canvas(&self, cx: &Context<Self>) -> Stateful<Div> {
        let bounds = self.stage.bounds.clone();
        let weak = cx.weak_entity();
        let dark = self.kit.dark;
        let zoom = self.stage.zoom;
        let pan = self.stage.pan;
        let board = self.edit.current.board.clone();
        let background = self.background.clone();
        let accent = self.kit.c("accent");
        let pending = (!self.edit.corners.is_empty()).then(|| {
            (
                self.edit.corners.clone(),
                self.stage.next,
                self.edit.defaults.clone(),
            )
        });
        let reshape = self.edit.tool == Tool::Reshape;
        let selection = self
            .edit
            .selected()
            .filter(|_| self.edit.tool == Tool::Select || reshape)
            .cloned();
        let cursor = match self.edit.tool {
            Tool::Pan if self.stage.panning.is_some() => CursorStyle::ClosedHand,
            Tool::Pan => CursorStyle::OpenHand,
            Tool::Select => CursorStyle::Arrow,
            _ => CursorStyle::Crosshair,
        };
        div()
            .id("drawing-canvas")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(self.kit.c("canvas"))
            .cursor(cursor)
            .child(
                canvas(
                    move |area, window, cx| {
                        if bounds.replace(area).size != area.size {
                            window.on_next_frame(move |_, cx| {
                                let _ = weak.update(cx, |_, cx| cx.notify());
                            });
                        }
                        let view = Stage::view(area, &board, pan, zoom);
                        let dpi = window.scale_factor();
                        let cache = window.use_state::<Option<Cached>>(cx, |_, cx| {
                            cx.on_release(|item, cx| {
                                if let Some(old) = item.take() {
                                    cx.drop_image(old.image, None);
                                }
                            })
                            .detach();
                            None
                        });
                        let key = Rc::downgrade(&board);
                        if let Some(old) = cache.read(cx)
                            && old.board.ptr_eq(&key)
                            && old.view == view
                            && old.dpi == dpi
                        {
                            return (view, Some(old.image.clone()));
                        }
                        let image = view.image(&board, background.as_deref(), dpi, dark);
                        cache.update(cx, |old, cx| {
                            if let Some(cached) = old.take() {
                                cx.drop_image(cached.image, Some(window));
                            }
                            *old = image.clone().map(|image| Cached {
                                board: key,
                                view,
                                dpi,
                                image,
                            });
                        });
                        (view, image)
                    },
                    move |area, (view, image), window, _| {
                        if let Some(image) = image {
                            let _ = window.paint_image(
                                area,
                                view.clip,
                                Default::default(),
                                image,
                                0,
                                false,
                            );
                        }
                        if let Some(shape) = selection {
                            view.selection(&shape, reshape, accent, window);
                        }
                        if let Some((points, next, style)) = pending {
                            view.polygon(&points, next, &style, accent, window);
                        }
                    },
                )
                .size_full(),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if event.dragging() || !this.edit.corners.is_empty() {
                    this.motion(event.position, event.modifiers.shift, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::up))
            .on_scroll(cx.listener(Self::wheel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn zoom_anchors_the_pointer_and_fit_restores_the_full_artboard() {
        let board = Board::default();
        let area = Bounds::new(point(px(120.), px(48.)), size(px(640.), px(480.)));
        let mut stage = Stage::default();
        stage.bounds.set(area);
        let before = stage.current(&board);
        assert_eq!(before.rect, before.clip);
        let pointer = before.screen([180., 260.]);
        stage.zoom(&board, 4, Some(pointer));
        let zoomed = stage.current(&board);
        assert_eq!(zoomed.local(pointer), [180., 260.]);
        assert_eq!(zoomed.clip, area);
        stage.fit();
        assert_eq!(stage.current(&board).rect, before.rect);
    }
}
