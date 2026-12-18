//! Screen-space grips use the same post-layout transform as the painted widget.
use super::{Designer, UiEdit, UiLength, UiWidget, rotation};
use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

pub(super) fn anchor(widget: &UiWidget) -> [f32; 2] {
    if widget.layout.as_ref().is_some_and(|l| l.absolute) {
        [0., 0.]
    } else {
        widget.element.anchor.fractions()
    }
}

/// The size the grips work in: authored pixels where layout keeps them,
/// otherwise the size the widget was given, in reference units.
pub(super) fn authored_size(w: &UiWidget, rendered: [f32; 2]) -> [f32; 2] {
    let dimensions = w
        .layout
        .as_ref()
        .map_or([UiLength::Auto; 2], |l| [l.width, l.height]);
    std::array::from_fn(|i| match dimensions[i] {
        UiLength::Px(n) if n > 0. => n,
        UiLength::Auto if w.element.size[i] > 0. => w.element.size[i],
        _ => rendered[i].max(1.),
    })
}

#[derive(Clone, Copy)]
pub(super) struct Grip {
    pub direction: [f32; 2],
    pub size: [f32; 2],
    pub pose: TransformationMatrix,
    pub rotation: f32,
}

impl Grip {
    pub fn change(self, w: &UiWidget, motion: Point<Pixels>, scale: f32) -> Option<UiEdit> {
        let local = rotation::local_delta(self.pose, motion);
        let input = [f32::from(local.x), f32::from(local.y)];
        let mut size = self.size;
        let mut half = [0.; 2];
        for axis in 0..2 {
            if self.direction[axis] == 0. {
                continue;
            }
            let min = w.layout.as_ref().map_or(1., |l| l.min_size[axis].max(1.));
            let max = w.layout.as_ref().map_or(0., |l| l.max_size[axis]);
            let step = (input[axis] / scale).round() * self.direction[axis];
            size[axis] = (size[axis] + step).clamp(
                min,
                if max > 0. {
                    max.max(min)
                } else {
                    f32::INFINITY
                },
            );
            half[axis] = (size[axis] - self.size[axis]) * 0.5;
        }
        if half == [0.; 2] {
            return None;
        }
        // Translate the centre by half the actual size change along the
        // widget's rotated axes. Then recover the anchor-relative offset
        // in the parent's coordinate system. The opposite grip stays fixed.
        let [x, y] = [half[0] * self.direction[0], half[1] * self.direction[1]];
        let (sin, cos) = self.rotation.to_radians().sin_cos();
        let center = [cos * x - sin * y, sin * x + cos * y];
        let fractions = anchor(w);
        let offset = std::array::from_fn(|i| {
            w.element.offset[i] + center[i] + (2. * fractions[i] - 1.) * half[i]
        });
        Some(UiEdit::Resize {
            id: w.element.id.clone(),
            size,
            offset,
        })
    }

    fn cursor(self) -> CursorStyle {
        let [[a, b], [c, d]] = self.pose.rotation_scale;
        let [x, y] = self.direction;
        let angle = (c * x + d * y).atan2(a * x + b * y);
        match ((angle / std::f32::consts::FRAC_PI_4).round() as i32).rem_euclid(4) {
            0 => CursorStyle::ResizeLeftRight,
            1 => CursorStyle::ResizeUpLeftDownRight,
            2 => CursorStyle::ResizeUpDown,
            _ => CursorStyle::ResizeUpRightDownLeft,
        }
    }
}

#[derive(Clone, Copy)]
struct Selection {
    index: usize,
    center: Point<Pixels>,
    grip: Grip,
}

impl Selection {
    fn grips(self, scale: f32) -> impl Iterator<Item = (Grip, Point<Pixels>)> {
        let [w, h] = self.grip.size.map(|n| n * scale);
        [-1., 0., 1.].into_iter().flat_map(move |x| {
            [-1., 0., 1.].into_iter().filter_map(move |y| {
                // Avoid overlapping mid-edge grips at low zoom.
                if (x == 0. && (y == 0. || w < 32.)) || (y == 0. && h < 32.) {
                    return None;
                }
                let pos = self.center + point(px(x * w / 2.), px(y * h / 2.));
                Some((
                    Grip {
                        direction: [x, y],
                        ..self.grip
                    },
                    self.grip.pose.apply(pos),
                ))
            })
        })
    }
}

#[derive(Default, Clone)]
pub(super) struct Overlay(Rc<Cell<Option<Selection>>>);
impl Overlay {
    /// Places the grips on the selected widget: its centre in the window,
    /// its authored size, its whole turn about that centre, and its own turn.
    pub fn place(
        &self,
        index: usize,
        center: Point<Pixels>,
        size: [f32; 2],
        pose: TransformationMatrix,
        rotation: f32,
    ) {
        self.0.set(Some(Selection {
            index,
            center,
            grip: Grip {
                direction: [0.; 2],
                size,
                pose,
                rotation,
            },
        }));
    }

    pub fn clear(&self) {
        self.0.set(None);
    }

    pub fn layer(
        self,
        scale: f32,
        color: Hsla,
        view: WeakEntity<Designer>,
    ) -> impl IntoElement + use<> {
        canvas(
            move |_, window, _| {
                let Some(selection) = self.0.get() else {
                    return Vec::new();
                };
                selection
                    .grips(scale)
                    .map(|(grip, pos)| {
                        let bounds =
                            Bounds::new(pos - point(px(7.), px(7.)), size(px(14.), px(14.)));
                        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                        (selection.index, grip, pos, hitbox)
                    })
                    .collect::<Vec<_>>()
            },
            move |_, handles, window, _| {
                for (_, grip, pos, hitbox) in &handles {
                    window.set_cursor_style(grip.cursor(), hitbox);
                    let rect = Bounds::new(*pos - point(px(5.), px(5.)), size(px(10.), px(10.)));
                    window.paint_quad(quad(
                        rect,
                        px(2.),
                        color,
                        px(1.),
                        white(),
                        BorderStyle::Solid,
                    ));
                }
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                        return;
                    }
                    if let Some((index, grip, _, _)) = handles
                        .iter()
                        .filter(|(_, _, _, h)| h.is_hovered(window))
                        .min_by(|a, b| {
                            let distance = |p: Point<Pixels>| {
                                let d = p - ev.position;
                                f32::from(d.x).hypot(f32::from(d.y))
                            };
                            distance(a.2).total_cmp(&distance(b.2))
                        })
                    {
                        let _ = view.update(cx, |this, cx| {
                            this.begin_drag(*index, Some(*grip), scale, ev, window, cx)
                        });
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::{Grip, Selection, anchor};
    use blockloom_core::ui::{UiAnchor, UiEdit, UiLayout, UiWidget};
    use gpui::{Radians, TransformationMatrix, point, px};

    #[test]
    fn every_grip_pins_its_opposite_through_nested_rotations_and_all_anchors() {
        let mut w = UiWidget::default();
        w.element.id = "widget".into();
        w.element.offset = [17., -25.];
        w.element.size = [158., 84.];
        let scale = 0.67;
        let parent = TransformationMatrix::unit()
            .translate(point(px(83.), px(-33.)).scale(1.))
            .rotate(Radians(0.74));
        let rotation = 32_f32;
        let own = TransformationMatrix::unit().rotate(Radians(rotation.to_radians()));
        let pose = parent.compose(own);
        let selection = Selection {
            index: 0,
            center: point(px(372.), px(416.)),
            grip: Grip {
                direction: [0.; 2],
                size: w.element.size,
                pose,
                rotation,
            },
        };
        assert_eq!(selection.grips(scale).count(), 8);
        for i in 0..10 {
            w.element.anchor = UiAnchor::from_index(i % 9);
            w.layout = (i == 9).then(|| UiLayout {
                absolute: true,
                ..Default::default()
            });
            for (grip, _) in selection.grips(scale) {
                let direction = grip.direction;
                let fixed = |offset: [f32; 2], size: [f32; 2]| {
                    let a = anchor(&w);
                    let center = point(
                        px(offset[0] + (0.5 - a[0]) * size[0]),
                        px(offset[1] + (0.5 - a[1]) * size[1]),
                    );
                    let corner = point(
                        px(-direction[0] * size[0] / 2.),
                        px(-direction[1] * size[1] / 2.),
                    );
                    parent.apply((center + own.apply(corner)) * scale)
                };
                let prev = fixed(w.element.offset, w.element.size);
                let motion = pose.apply(point(px(12.), px(-18.)) * scale)
                    - pose.apply(point(px(0.), px(0.)));
                let Some(UiEdit::Resize { size, offset, .. }) = grip.change(&w, motion, scale)
                else {
                    panic!()
                };
                assert_eq!(size, [158. + 12. * direction[0], 84. - 18. * direction[1]]);
                let error = fixed(offset, size) - prev;
                assert!(f32::from(error.x).abs() < 0.001 && f32::from(error.y).abs() < 0.001);
            }
        }
    }

    #[test]
    fn minimum_and_maximum_apply_before_anchor_compensation() {
        let mut w = UiWidget::default();
        w.layout = Some(UiLayout {
            min_size: [25., 20.],
            max_size: [200., 120.],
            ..Default::default()
        });
        let grip = Grip {
            direction: [-1., 1.],
            size: [100., 60.],
            pose: Default::default(),
            rotation: 0.,
        };
        let Some(UiEdit::Resize { size, offset, .. }) =
            grip.change(&w, point(px(500.), px(500.)), 1.)
        else {
            panic!()
        };
        assert_eq!(size, [25., 120.]);
        assert_eq!(offset, [37.5, 30.]);
    }
}
