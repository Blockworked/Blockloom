//! Project the visible part of a doorway onto the opposite room.
use super::*;
use bevy::camera::{CameraProjection, SubCameraView};
use bevy::math::Vec3A;
use blockloom_core::physics::doorway3::Opening3;

// Keep a nonzero frustum when the eye is exactly on the face.
const MIN_DEPTH: f32 = 0.001;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Window {
    pub panel: Transform,
    pub eye: Transform,
    pub exit: Vec3,
    pub lens: Lens,
    pub size: UVec2,
    pub area: f32,
    pub near: f32,
}

// Coordinates on the opening, seen from inside the entry room.
pub(super) fn basis(face: Opening3) -> Mat3 {
    Mat3::from_cols(
        -Vec3::from_array(face.right.to_array()),
        Vec3::from_array(face.up.to_array()),
        -Vec3::from_array(face.normal.to_array()),
    )
}

// Clip in the plane of the opening, before perspective division. Corners can
// lie behind the viewer, or the opening can contain the entire viewport.
fn visible(half: Vec2, clip: Mat4, viewport: Vec2) -> Option<(Rect, Vec2, f32)> {
    let w = clip.row(3);
    let sides = [clip.row(0), -clip.row(0), clip.row(1), -clip.row(1)];
    let planes = sides.map(|side| w + side);
    if planes
        .iter()
        .any(|p| p.w + p.truncate().truncate().abs().dot(half) < 0.)
    {
        return None;
    }
    let mut polygon = vec![
        half,
        Vec2::new(-half.x, half.y),
        -half,
        Vec2::new(half.x, -half.y),
    ];
    let mut out = Vec::with_capacity(8);
    for plane in planes {
        let depth = |p: Vec2| plane.truncate().truncate().dot(p) + plane.w;
        let mut prev = *polygon.last()?;
        let mut a = depth(prev);
        for &p in &polygon {
            let b = depth(p);
            if (a < 0.) != (b < 0.) {
                out.push(prev.lerp(p, a / (a - b)));
            }
            if b >= 0. {
                out.push(p);
            }
            prev = p;
            a = b;
        }
        std::mem::swap(&mut polygon, &mut out);
        out.clear();
    }
    let mut bounds = Rect::EMPTY;
    let mut ndc = Rect::EMPTY;
    let mut density = Vec2::ZERO;
    let mut first = None;
    let mut prev = Vec2::ZERO;
    let mut area = 0.;
    for p in polygon {
        bounds = bounds.union_point(p);
        let q = clip * p.extend(0.).extend(1.);
        if q.w <= 0. {
            return None;
        }
        let screen = q.xy() / q.w;
        ndc = ndc.union_point(screen);
        // Measure the clipped polygon, since a grazing door can have a large bounding box.
        let edge = screen - *first.get_or_insert(screen);
        area += prev.perp_dot(edge);
        prev = edge;
        // Screen width and height swap when the viewer rolls a quarter turn.
        let pixels = |axis: Vec4| ((axis.xy() - screen * axis.w) * viewport).length() / (2. * q.w);
        density = density.max(Vec2::new(pixels(clip.x_axis), pixels(clip.y_axis)));
    }
    let area = area.abs() * viewport.x * viewport.y / 8.;
    if area < 1. || bounds.is_empty() || ndc.is_empty() {
        return None;
    }
    // Leave a guard band for filtering and temporal jitter at the screen edge.
    let guard = bounds.size() * 0.02;
    let crop = Rect::from_corners(bounds.min - guard, bounds.max + guard);
    let crop = crop.intersect(Rect::from_corners(-half, half));
    let span = (ndc.size() * 0.5).min(Vec2::ONE) * viewport;
    let pixels = (density * bounds.size()).min(Vec2::splat(span.length()));
    Some((crop, pixels.min(Vec2::splat(viewport.max_element())), area))
}

impl Window {
    pub(super) fn new(
        door: Doorway3,
        side: Side,
        viewer: Transform,
        camera: &PerspectiveProjection,
        viewport: UVec2,
    ) -> Option<Self> {
        let face = door.openings[side as usize];
        let axes = basis(face);
        let centre = Vec3::from_array(face.centre.to_array());
        let exit = Vec3::from_array(door.openings[side.other() as usize].centre.to_array());
        let offset = axes.transpose() * (viewer.translation - centre);
        // A turned opening can cut across its room bounds. Never push its back face past the eye.
        if !offset.is_finite() || offset.z < -PLANE_EPSILON {
            return None;
        }
        // Far from the origin a millimetre can round back onto the eye.
        let precision = centre.abs().max(exit.abs()).max_element() * f32::EPSILON * 4.;
        let push = (MIN_DEPTH.max(precision) - offset.z).max(0.);
        let centre = centre - axes.z_axis * push;
        let distance = axes.z_axis.dot(viewer.translation - centre);
        if !distance.is_finite() || distance <= 0. || distance >= camera.far {
            return None;
        }
        let panel = Transform {
            translation: centre,
            rotation: Quat::from_mat3(&axes).normalize(),
            ..default()
        };
        let inverse = viewer.rotation.inverse();
        let clip = camera.get_clip_from_view()
            * Mat4::from_rotation_translation(
                inverse * panel.rotation,
                inverse * (centre - viewer.translation),
            );
        let (crop, pixels, area) = visible(
            Vec2::from_array(face.half.to_array()),
            clip,
            viewport.as_vec2(),
        )?;
        if pixels.min_element() < 1. {
            return None;
        }
        let shift = crop.center();
        let extent = crop.size();
        let panel = Transform {
            translation: centre + axes * shift.extend(0.),
            scale: extent.extend(1.),
            ..panel
        };
        // Only the eye is mapped. Looking squarely through the exit lets
        // the near plane coincide exactly with its face, even at a slant.
        let map = door.map(side);
        let into_exit = Mat3::from_cols_array(&map.rotation.to_cols_array()) * axes;
        let eye = Transform {
            translation: exit + into_exit * offset.xy().extend(distance),
            rotation: Quat::from_mat3(&into_exit).normalize(),
            ..default()
        };
        let lens = Lens {
            centre: shift - offset.truncate(),
            half: extent * 0.5,
            depth: distance,
            clip_depth: distance,
            far: camera.far,
        };
        let size = (pixels.round() / SIZE_STEP as f32)
            .ceil()
            .clamp(Vec2::ONE, Vec2::splat(12.))
            .as_uvec2()
            * SIZE_STEP;
        let corner = (camera.fov * 0.5).tan();
        let slope = Vec3::new(corner * camera.aspect_ratio, corner, 1.).length();
        Some(Self {
            panel,
            eye,
            exit,
            lens,
            size,
            area,
            near: distance * 0.9 / slope,
        })
    }

    // A owns the flush face. Resolve its depth tie without moving a projected edge.
    pub(super) fn show_flush_face(&mut self, side: Side, eye: Vec3) {
        let bias = 2. * PLANE_EPSILON;
        if side == Side::A {
            // Slide the panel corners along their eye rays behind the material.
            let step = bias / self.lens.depth;
            self.panel.translation += (self.panel.translation - eye) * step;
            self.panel.scale *= Vec3::new(1. + step, 1. + step, 1.);
        } else {
            // Looking back from B, keep A's coplanar surface inside the exit frustum.
            self.lens.clip_depth -= bias;
        }
    }
}

/// A perspective frustum whose near rectangle need not be centred on the optical axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Lens {
    centre: Vec2,
    half: Vec2,
    depth: f32,
    clip_depth: f32,
    far: f32,
}

impl CameraProjection for Lens {
    fn get_clip_from_view(&self) -> Mat4 {
        let scale = self.depth / self.half;
        let shift = self.centre / self.half;
        Mat4::from_cols(
            Vec4::X * scale.x,
            Vec4::Y * scale.y,
            shift.extend(0.).extend(-1.),
            Vec4::Z * self.clip_depth,
        )
    }

    fn get_clip_from_view_for_sub(&self, sub: &SubCameraView) -> Mat4 {
        let full = sub.full_size.as_vec2();
        let span = sub.size.as_vec2() / full;
        let offset = (2. * sub.offset / full + span - Vec2::ONE) * Vec2::new(1., -1.);
        Self {
            centre: self.centre + offset * self.half,
            half: self.half * span,
            ..*self
        }
        .get_clip_from_view()
    }

    // The rectangle sets the aspect, independent of the texture resolution.
    fn update(&mut self, _: f32, _: f32) {}

    fn far(&self) -> f32 {
        self.far
    }

    fn get_frustum_corners(&self, near: f32, far: f32) -> [Vec3A; 8] {
        let x = self.half.x;
        let y = self.half.y;
        let corners = [Vec2::new(x, -y), self.half, Vec2::new(-x, y), -self.half];
        std::array::from_fn(|i| {
            let z = if i < 4 { near } else { far };
            ((self.centre + corners[i % 4]) * (-z / self.depth))
                .extend(z)
                .into()
        })
    }
}
