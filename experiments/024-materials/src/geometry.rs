//! Oriented boxes and the exact distance between two of them.

use glam::Vec2;

/// A 2D box turned by `angle` radians about its centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Obb {
    pub center: Vec2,
    pub half: Vec2,
    pub angle: f32,
}

impl Obb {
    /// An unturned box from its min and max corners.
    pub fn from_corners(min: Vec2, max: Vec2) -> Self {
        Self {
            center: (min + max) * 0.5,
            half: (max - min) * 0.5,
            angle: 0.0,
        }
    }

    /// The box turned by `angle` about `pivot`.
    pub fn rotated_about(&self, pivot: Vec2, angle: f32) -> Self {
        let rot = Vec2::from_angle(angle);
        Self {
            center: pivot + rot.rotate(self.center - pivot),
            half: self.half,
            angle: self.angle + angle,
        }
    }

    pub fn translated(&self, by: Vec2) -> Self {
        Self {
            center: self.center + by,
            ..*self
        }
    }

    /// Corners in winding order.
    pub fn corners(&self) -> [Vec2; 4] {
        let rot = Vec2::from_angle(self.angle);
        let (hx, hy) = (self.half.x, self.half.y);
        [
            Vec2::new(-hx, -hy),
            Vec2::new(hx, -hy),
            Vec2::new(hx, hy),
            Vec2::new(-hx, hy),
        ]
        .map(|c| self.center + rot.rotate(c))
    }

    /// World-space bounds.
    pub fn aabb(&self) -> (Vec2, Vec2) {
        let c = self.corners();
        let min = c[0].min(c[1]).min(c[2]).min(c[3]);
        let max = c[0].max(c[1]).max(c[2]).max(c[3]);
        (min, max)
    }

    pub fn contains(&self, p: Vec2) -> bool {
        let local = Vec2::from_angle(-self.angle).rotate(p - self.center);
        local.x.abs() <= self.half.x && local.y.abs() <= self.half.y
    }

    pub fn area(&self) -> f32 {
        4.0 * self.half.x * self.half.y
    }
}

/// Gap between two boxes: 0 when they touch or overlap.
pub fn distance(a: &Obb, b: &Obb) -> f32 {
    let (ca, cb) = (a.corners(), b.corners());
    if overlaps(&ca, &cb) {
        return 0.0;
    }
    // Separated convex polygons are closest at a vertex against an edge.
    let mut best = f32::MAX;
    for (p, poly) in [(&ca, &cb), (&cb, &ca)] {
        for v in p {
            for i in 0..4 {
                best = best.min(point_segment(*v, poly[i], poly[(i + 1) % 4]));
            }
        }
    }
    best
}

/// Separating axis test over both boxes' edge normals.
fn overlaps(a: &[Vec2; 4], b: &[Vec2; 4]) -> bool {
    for poly in [a, b] {
        for i in 0..2 {
            let axis = (poly[i + 1] - poly[i]).perp();
            let (amin, amax) = project(a, axis);
            let (bmin, bmax) = project(b, axis);
            if amax < bmin || bmax < amin {
                return false;
            }
        }
    }
    true
}

fn project(poly: &[Vec2; 4], axis: Vec2) -> (f32, f32) {
    poly.iter()
        .map(|p| p.dot(axis))
        .fold((f32::MAX, f32::MIN), |(lo, hi), d| (lo.min(d), hi.max(d)))
}

fn point_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0);
    (a + ab * t).distance(p)
}

/// Gap between the two boxes' world bounds, the cheap test a naive contact
/// pass would use. Turned boxes bridge gaps under it.
pub fn aabb_distance(a: &Obb, b: &Obb) -> f32 {
    let (amin, amax) = a.aabb();
    let (bmin, bmax) = b.aabb();
    let gap = (bmin - amax).max(amin - bmax).max(Vec2::ZERO);
    gap.length()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touching_and_apart() {
        let a = Obb::from_corners(Vec2::ZERO, Vec2::new(1.0, 0.5));
        let b = Obb::from_corners(Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.5));
        assert_eq!(distance(&a, &b), 0.0);
        let c = b.translated(Vec2::new(0.25, 0.0));
        assert!((distance(&a, &c) - 0.25).abs() < 1e-5);
    }

    #[test]
    fn rotation_keeps_gap_but_not_bounds() {
        let a = Obb::from_corners(Vec2::ZERO, Vec2::new(1.0, 0.5));
        let b = Obb::from_corners(Vec2::new(1.25, 0.0), Vec2::new(2.25, 0.5));
        let pivot = Vec2::new(1.0, 0.25);
        let (ra, rb) = (
            a.rotated_about(pivot, 45f32.to_radians()),
            b.rotated_about(pivot, 45f32.to_radians()),
        );
        assert!((distance(&ra, &rb) - 0.25).abs() < 1e-4);
        assert!(aabb_distance(&ra, &rb) < 0.2);
    }
}
