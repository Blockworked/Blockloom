//! The layout engine positions untransformed boxes. Apply each rotation about
//! the resulting centre, then its ancestors, just like runtime UiTransform.
use gpui::{prelude::*, *};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone, Default)]
pub(super) struct Pose {
    parent: Option<Rc<Cell<TransformationMatrix>>>,
    matrix: Rc<Cell<TransformationMatrix>>,
}

#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub index: usize,
    pub parent: TransformationMatrix,
    bounds: Bounds<Pixels>,
    pose: TransformationMatrix,
}

#[derive(Clone, Default)]
pub(super) struct Hits(Rc<RefCell<Vec<Hit>>>);

/// A rotation's transpose is its inverse. Input is a displacement, so the
/// matrix's translation (including the parent's pivot) does not affect it.
pub(super) fn local_delta(parent: TransformationMatrix, delta: Point<Pixels>) -> Point<Pixels> {
    let [[a, b], [c, d]] = parent.rotation_scale;
    point(delta.x * a + delta.y * c, delta.x * b + delta.y * d)
}

impl Hits {
    pub fn at(&self, p: Point<Pixels>) -> Option<Hit> {
        self.0
            .borrow()
            .iter()
            .rev()
            .find(|hit| {
                let [x, y] = hit.pose.translation;
                hit.bounds
                    .contains(&local_delta(hit.pose, p - point(px(x), px(y))))
            })
            .copied()
    }

    // In mixed scenes, record ordinary widgets as well, preserving paint order
    // when a rotated child covers its unrotated container or another sibling.
    pub fn ordinary(self, index: usize) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, _, _| {
                self.0.borrow_mut().push(Hit {
                    index,
                    bounds,
                    pose: Default::default(),
                    parent: Default::default(),
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

fn about(center: Point<Pixels>, degrees: f32) -> TransformationMatrix {
    TransformationMatrix::unit()
        .translate(center.scale(1.))
        .rotate(Radians(degrees.to_radians()))
        .translate(center.scale(-1.))
}

pub(super) struct Paint {
    pub index: usize,
    pub interactive: bool,
    pub rotation: f32,
    pub background: Hsla,
    pub stroke: Hsla,
    pub width: f32,
    pub radius: f32,
    pub label: String,
    pub font_size: f32,
    pub color: Hsla,
}

impl Pose {
    pub fn matrix(&self) -> TransformationMatrix {
        self.matrix.get()
    }
    pub fn child(&self) -> Self {
        Self {
            parent: Some(self.matrix.clone()),
            ..Default::default()
        }
    }
    pub fn layer(self, paint: Paint, hits: Hits) -> impl IntoElement {
        let degrees = paint.rotation;
        canvas(
            move |bounds, _, _| {
                let parent = self.parent.as_ref().map(|m| m.get()).unwrap_or_default();
                let pose = parent.compose(about(bounds.center(), degrees));
                self.matrix.set(pose);
                (pose, parent)
            },
            move |bounds, (matrix, parent), window, cx| {
                if paint.interactive {
                    hits.0.borrow_mut().push(Hit {
                        index: paint.index,
                        bounds,
                        pose: matrix,
                        parent,
                    });
                }
                paint.paint(bounds, matrix, window, cx);
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl Paint {
    fn paint(
        self,
        bounds: Bounds<Pixels>,
        mut matrix: TransformationMatrix,
        window: &mut Window,
        cx: &App,
    ) {
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        if w.min(h) <= 0. || !w.is_finite() || !h.is_finite() {
            return;
        }
        let r = self.radius.min(w.min(h) / 2.);
        let p = |x: f32, y: f32| matrix.apply(bounds.origin + point(px(x), px(y)));
        for (mut path, color) in [
            (PathBuilder::fill(), self.background),
            (PathBuilder::stroke(px(self.width)), self.stroke),
        ] {
            if color.a <= 0. {
                continue;
            }
            path.move_to(p(r, 0.));
            path.line_to(p(w - r, 0.));
            path.curve_to(p(w, r), p(w, 0.));
            path.line_to(p(w, h - r));
            path.curve_to(p(w - r, h), p(w, h));
            path.line_to(p(r, h));
            path.curve_to(p(0., h - r), p(0., h));
            path.line_to(p(0., r));
            path.curve_to(p(r, 0.), p(0., 0.));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        }
        if self.label.is_empty() {
            return;
        }
        // GPUI applies sprite transformations in device pixels. Keep the mask
        // independent of the angle so scrubbing reuses the same atlas tile.
        let dpi = window.scale_factor();
        let width = w.min(1024. / dpi).ceil();
        let height = h.min(1.6 * self.font_size).min(512. / dpi).ceil();
        let label = escape(&self.label);
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"><text x="50%" y="{}" text-anchor="middle" font-family="sans-serif" font-size="{}">{label}</text></svg>"#,
            height / 2. + self.font_size * 0.35,
            self.font_size
        );
        let size = size(px(width), px(height));
        let sprite = Bounds::new(
            bounds.center() - point(size.width / 2., size.height / 2.),
            size,
        );
        matrix.translation = matrix.translation.map(|t| t * dpi);
        let _ = window.paint_svg(
            sprite,
            svg.clone().into(),
            Some(svg.as_bytes()),
            matrix,
            self.color,
            cx,
        );
    }
}

fn escape(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(512)
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::{Hits, about, escape};
    use gpui::{Bounds, point, px, size};
    #[test]
    fn rotated_parent_moves_child_center_and_hit_target_together() {
        let parent = about(point(px(100.), px(100.)), 90.);
        let child = Bounds::new(point(px(120.), px(90.)), size(px(60.), px(20.)));
        let matrix = parent.compose(about(child.center(), -90.));
        let hits = Hits::default();
        hits.0.borrow_mut().push(super::Hit {
            index: 3,
            bounds: child,
            pose: matrix,
            parent,
        });
        let hit = hits.at(point(px(125.), px(150.))).unwrap();
        assert_eq!(hit.index, 3);
        let delta = super::local_delta(hit.parent, point(px(0.), px(20.)));
        assert!((f32::from(delta.x) - 20.).abs() < 0.001 && f32::from(delta.y).abs() < 0.001);
        assert!(hits.at(child.center()).is_none());
        assert!(hits.at(point(px(100.), px(175.))).is_none());
    }
    #[test]
    fn rotated_text_remains_literal() {
        assert_eq!(escape("A & <image/>\0"), "A &amp; &lt;image/&gt;");
    }
}
