//! The first enabled 2D collider, in the actor's local Look coordinates.
use super::{Panel, Picture};
use crate::workspace::tool;
use blockloom_core::{
    physics::{
        ColliderGeometry, ColliderSpec,
        geometry::{Solid2, solid2},
        shape_from_look,
    },
    scene::{Mode, Visual},
};
use gpui::{
    App, Bounds, ContentMask, Context, Div, InteractiveElement, PathBuilder, Pixels, Point,
    Stateful, StatefulInteractiveElement, Window, point, px, rgb,
};
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(in super::super) struct Overlay {
    outline: Option<Outline>,
    hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Outline {
    size: [f32; 2],
    center: [f32; 2],
    half: [f32; 2],
    radius: f32,
    rotation: (f32, f32),
}

impl Outline {
    fn read(components: &[Value]) -> Option<Self> {
        if !components.iter().any(|c| c["component"] == "Collider") {
            return None;
        }
        let visual = super::super::component(components, "Look")?;
        if !matches!(visual["shape"].as_str(), Some("Image" | "Rect" | "Circle")) {
            return None;
        }
        let look = Visual::deserialize(visual).ok()?;
        let size = match &look {
            Visual::Rect { size, .. } | Visual::Image { size, .. } => *size,
            Visual::Circle { radius, .. } => [2. * radius; 2],
            _ => return None,
        };
        if !size.into_iter().all(|v| v.is_finite() && v > 0.) {
            return None;
        }
        components.iter().find_map(|part| {
            if part["component"] != "Collider" || part["collider"]["enabled"] == false {
                return None;
            }
            // Skip polygon and chain arrays without allocating their points.
            let geometry = &part["collider"]["geometry"];
            if geometry["kind"] == "Shape"
                && !matches!(
                    geometry["shape"]["kind"].as_str(),
                    Some("Rect" | "Circle" | "Capsule2d")
                )
            {
                return None;
            }
            let c = ColliderSpec::deserialize(&part["collider"]).ok()?;
            let shape = match c.geometry {
                ColliderGeometry::FromLook => shape_from_look(&look, Mode::TwoD)?,
                ColliderGeometry::Shape { shape } => shape,
            };
            let (half, radius) = match solid2(&shape, [1.; 2])? {
                Solid2::Cuboid { half } => (half, 0.),
                Solid2::Ball { radius } => ([radius; 2], radius),
                Solid2::Capsule {
                    vertical,
                    half_segment,
                    radius,
                } => {
                    let mut half = [radius; 2];
                    half[usize::from(vertical)] += half_segment;
                    (half, radius)
                }
                _ => return None,
            };
            let center = [c.center[0], c.center[1]];
            let turn = c.rotation[2].to_radians();
            if !half.into_iter().all(|v| v.is_finite() && v > 0.)
                || !center.into_iter().all(f32::is_finite)
                || !turn.is_finite()
            {
                return None;
            }
            Some(Self {
                size,
                half,
                radius,
                center,
                rotation: turn.sin_cos(),
            })
        })
    }

    // The strip and the large preview can have different letterbox margins.
    // Rotate in world units first, then invert Y for the fitted frame.
    fn project(&self, frame: Bounds<Pixels>, x: f32, y: f32) -> Point<Pixels> {
        let (sin, cos) = self.rotation;
        let [cx, cy] = self.center;
        let [w, h] = self.size;
        frame.origin
            + point(
                frame.size.width * (0.5 + (cx + x * cos - y * sin) / w),
                frame.size.height * (0.5 - (cy + x * sin + y * cos) / h),
            )
    }

    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window) {
        let [w, h] = self.half;
        let r = self.radius;
        let p = |x, y| self.project(bounds, x, y);
        // Skip malformed sizes that would send non-finite points to the tessellator.
        if [p(-w, h), p(w, h), p(w, -h), p(-w, -h)]
            .iter()
            .any(|p| !f32::from(p.x).is_finite() || !f32::from(p.y).is_finite())
        {
            return;
        }
        let mut path = PathBuilder::stroke(px(1.5));
        path.move_to(p(-w + r, h));
        path.line_to(p(w - r, h));
        // Cubic quarter circles keep the caps round before aspect correction.
        let offset = r * (1. - 0.552_284_8);
        if r > 0. {
            path.cubic_bezier_to(p(w, h - r), p(w - offset, h), p(w, h - offset));
        }
        path.line_to(p(w, -h + r));
        if r > 0. {
            path.cubic_bezier_to(p(w - r, -h), p(w, -h + offset), p(w - offset, -h));
        }
        path.line_to(p(-w + r, -h));
        if r > 0. {
            path.cubic_bezier_to(p(-w, -h + r), p(-w + offset, -h), p(-w, -h + offset));
        }
        path.line_to(p(-w, h - r));
        if r > 0. {
            path.cubic_bezier_to(p(-w + r, h), p(-w, h - offset), p(-w + offset, h));
        }
        path.close();
        if let Ok(path) = path.build() {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                window.paint_path(path, rgb(0xff5a5a));
            });
        }
    }
}

impl Overlay {
    pub(in super::super) fn read(components: &[Value], three_d: bool) -> Self {
        Self {
            outline: if three_d {
                None
            } else {
                Outline::read(components)
            },
            hidden: false,
        }
    }

    pub(in super::super) fn sync(&mut self, source: Self) -> bool {
        let changed = self.outline != source.outline;
        self.outline = source.outline;
        changed
    }

    pub(super) fn paint(self, bounds: Bounds<Pixels>, window: &mut Window) {
        if let Some(outline) = self.outline
            && !self.hidden
        {
            outline.paint(bounds, window);
        }
    }
}

impl Panel {
    pub(in super::super) fn preview_overlay(&self, cx: &App) -> Overlay {
        let mut overlay = self.overlay;
        if let Some(previous) = &self.picture {
            overlay.hidden = previous.read(cx).overlay.hidden;
        }
        overlay
    }
}

impl Picture {
    pub(super) fn collider_toggle(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        self.overlay.outline?;
        let (label, glyph) = if self.overlay.hidden {
            ("Show collider", "eye-off")
        } else {
            ("Hide collider", "eye")
        };
        Some(
            tool(&self.kit, label, glyph, !self.overlay.hidden, false)
                .tab_index(0)
                .on_click(cx.listener(|player, _, _, cx| {
                    player.overlay.hidden = !player.overlay.hidden;
                    cx.notify();
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Outline, Overlay};
    use blockloom_core::physics::{ColliderShape, ColliderSpec};
    use gpui::{Bounds, Pixels, Point, point, px, size};
    use serde_json::{Value, json};

    fn look() -> Value {
        json!({"component":"Look","visual":{"shape":"Image","path":"assets/hero.png","size":[100,50]}})
    }

    fn part(c: ColliderSpec) -> Value {
        json!({"component":"Collider","collider":c})
    }

    fn close(actual: Point<Pixels>, x: f32, y: f32) {
        assert!(
            (f32::from(actual.x) - x).abs() < 1e-4 && (f32::from(actual.y) - y).abs() < 1e-4,
            "got {actual:?}, expected ({x}, {y})"
        );
    }

    #[test]
    fn first_enabled_matching_shape_wins_in_document_order() {
        let mut disabled = ColliderSpec::from_look();
        disabled.enabled = false;
        let mut parts = [
            look(),
            part(disabled),
            part(ColliderSpec::new(ColliderShape::Box { size: [1.; 3] })),
            part(ColliderSpec::new(ColliderShape::Circle { radius: 9. })),
            part(ColliderSpec::from_look()),
        ];
        let first = Overlay::read(&parts, false);
        let circle = first.outline.unwrap();
        assert_eq!(circle.half, [9.; 2]);
        assert_eq!(circle.radius, 9.);
        assert!(Overlay::read(&parts, true).outline.is_none());
        parts[3]["collider"]["enabled"] = false.into();
        let rect = Outline::read(&parts).unwrap();
        assert_eq!(rect.half, [50., 25.]);
        assert_eq!(rect.radius, 0.);
        parts[0]["visual"]["size"][1] = 0.into();
        assert!(Outline::read(&parts).is_none());
        assert!(Outline::read(&parts[1..]).is_none());
    }

    #[test]
    fn center_and_local_rotation_are_projected_into_each_fitted_frame() {
        let mut c = ColliderSpec::new(ColliderShape::Rect { size: [40., 10.] });
        c.center = [10., 5., 0.];
        c.rotation = [0., 0., 90.];
        let outline = Outline::read(&[part(c), look()]).unwrap();
        let full = Bounds::new(point(px(40.), px(20.)), size(px(80.), px(60.)));
        close(outline.project(full, 0., 0.), 88., 44.);
        close(outline.project(full, 20., 5.), 84., 20.);
        close(outline.project(full, -20., -5.), 92., 68.);
        let small = Bounds::new(point(px(10.), px(25.)), size(px(40.), px(20.)));
        close(outline.project(small, 0., 0.), 34., 33.);
        close(outline.project(small, 20., 5.), 32., 25.);
    }

    #[test]
    fn capsules_follow_the_physics_axis_and_collapsed_segment() {
        let capsule = |size, horizontal| {
            Outline::read(&[
                look(),
                part(ColliderSpec::new(ColliderShape::Capsule2d {
                    size,
                    horizontal,
                })),
            ])
            .unwrap()
        };
        let across = capsule([32., 12.], true);
        assert_eq!((across.half, across.radius), ([16., 6.], 6.));
        let up = capsule([12., 32.], false);
        assert_eq!((up.half, up.radius), ([6., 16.], 6.));
        let short = capsule([12., 8.], false);
        assert_eq!((short.half, short.radius), ([6., 6.], 6.));
    }

    #[test]
    fn geometry_refresh_and_removal_keep_eye_preference() {
        let mut parts = [look(), part(ColliderSpec::from_look())];
        let mut overlay = Overlay::read(&parts, false);
        assert!(!overlay.hidden);
        overlay.hidden = true;
        assert!(!overlay.sync(Overlay::read(&parts, false)));
        parts[1]["collider"]["center"][0] = 12.into();
        assert!(overlay.sync(Overlay::read(&parts, false)));
        assert_eq!(overlay.outline.unwrap().center, [12., 0.]);
        assert!(overlay.sync(Overlay::default()));
        assert!(overlay.outline.is_none());
        assert!(overlay.hidden);
    }
}
