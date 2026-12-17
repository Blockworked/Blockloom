//! Picking turned widgets: each box is kept unturned with the turn about
//! its centre, so a window point can be brought back into the box.
use gpui::*;
use std::{cell::RefCell, rc::Rc};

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

    /// Records a box, back to front, as the scene paints it.
    pub fn push(
        &self,
        index: usize,
        bounds: Bounds<Pixels>,
        pose: TransformationMatrix,
        parent: TransformationMatrix,
    ) {
        self.0.borrow_mut().push(Hit {
            index,
            bounds,
            pose,
            parent,
        });
    }

    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

pub(super) fn about(center: Point<Pixels>, degrees: f32) -> TransformationMatrix {
    TransformationMatrix::unit()
        .translate(center.scale(1.))
        .rotate(Radians(degrees.to_radians()))
        .translate(center.scale(-1.))
}

pub(super) fn escape(text: &str) -> String {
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
