//! Closest features of one material triangle and a primitive's unrounded core.
use super::Face;
use bevy::math::DVec3;

#[derive(Clone, Copy)]
pub(super) enum Core {
    Point,
    Spine(DVec3, DVec3),
    Box(DVec3),
}

impl Core {
    pub(super) fn support(self, n: DVec3) -> f64 {
        match self {
            Self::Point => 0.,
            Self::Spine(a, b) => n.dot(a).max(n.dot(b)),
            Self::Box(half) => n.abs().dot(half),
        }
    }

    pub(super) fn radius(self) -> f64 {
        match self {
            Self::Point => 0.,
            Self::Spine(a, b) => a.length().max(b.length()),
            Self::Box(half) => half.length(),
        }
    }

    // Point on the cloth minus point on the rigid core, in the latter's frame.
    pub(super) fn closest(self, face: Face) -> DVec3 {
        match self {
            Self::Point => triangle(face),
            Self::Spine(a, b) => {
                let mut best = triangle(face.map(|v| v - a));
                keep(&mut best, triangle(face.map(|v| v - b)));
                for p in face {
                    keep(&mut best, segment(p - a, p - b));
                }
                edge_face(&mut best, a, b, face);
                best
            }
            Self::Box(half) => cuboid(face, half),
        }
    }
}

fn keep(best: &mut DVec3, candidate: DVec3) {
    if candidate.length_squared() < best.length_squared() {
        *best = candidate;
    }
}

// Closest point on the first face minus closest point on the second.
pub(super) fn between(a: Face, b: Face) -> DVec3 {
    let mut best = DVec3::splat(f64::INFINITY);
    for p in b {
        keep(&mut best, triangle(a.map(|x| x - p)));
    }
    for p in a {
        keep(&mut best, -triangle(b.map(|x| x - p)));
    }
    for (p, q) in edges(b) {
        edge_face(&mut best, p, q, a);
    }
    for (p, q) in edges(a) {
        // The reverse pass needs only intersections with the triangle interior.
        let d = q - p;
        let n = (b[1] - b[0]).cross(b[2] - b[0]);
        let t = (b[0] - p).dot(n) / d.dot(n);
        if (0.0..=1.).contains(&t) {
            keep(&mut best, -triangle(b.map(|v| v - p - t * d)));
        }
    }
    best
}

fn edges([a, b, c]: Face) -> [(DVec3, DVec3); 3] {
    [(a, b), (b, c), (c, a)]
}

fn segment(a: DVec3, b: DVec3) -> DVec3 {
    let d = b - a;
    let l2 = d.length_squared();
    if l2 == 0. {
        return a;
    }
    a + d * (-a.dot(d) / l2).clamp(0., 1.)
}

fn triangle([a, b, c]: Face) -> DVec3 {
    let (u, v) = (b - a, c - a);
    let n = u.cross(v);
    let l2 = n.length_squared();
    let s = (-a).cross(v).dot(n);
    let t = u.cross(-a).dot(n);
    if l2 > 0. && s >= 0. && t >= 0. && s + t <= l2 {
        return a + u * (s / l2) + v * (t / l2);
    }
    // A folded material face can pass through zero area.
    let mut best = segment(a, b);
    keep(&mut best, segment(b, c));
    keep(&mut best, segment(c, a));
    best
}

// Both sets of vertices have already been projected. Test the remaining interiors.
fn edge_face(best: &mut DVec3, a: DVec3, b: DVec3, face: Face) {
    let u = b - a;
    let plane = (face[1] - face[0]).cross(face[2] - face[0]);
    let denom = u.dot(plane);
    if denom != 0. {
        let t = (face[0] - a).dot(plane) / denom;
        if (0.0..=1.0).contains(&t) {
            let p = a + t * u;
            keep(best, triangle(face.map(|v| v - p)));
        }
    }
    for (p, q) in edges(face) {
        let v = q - p;
        let n = u.cross(v);
        let l2 = n.length_squared();
        if l2 == 0. {
            continue;
        }
        let d = p - a;
        let s = d.cross(v).dot(n);
        let t = d.cross(u).dot(n);
        if (0.0..=l2).contains(&s) && (0.0..=l2).contains(&t) {
            keep(best, d + v * (t / l2) - u * (s / l2));
        }
    }
}

fn cuts_box(a: DVec3, b: DVec3, half: DVec3) -> bool {
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    let d = b - a;
    for i in 0..3 {
        if d[i] == 0. {
            if a[i].abs() > half[i] {
                return false;
            }
        } else {
            let start = (-half[i] - a[i]) / d[i];
            let end = (half[i] - a[i]) / d[i];
            lo = lo.max(start.min(end));
            hi = hi.min(start.max(end));
        }
    }
    lo <= hi
}

fn cuboid(face: Face, half: DVec3) -> DVec3 {
    let mut best = DVec3::splat(f64::INFINITY);
    for (a, b) in edges(face) {
        let delta = a - a.clamp(-half, half);
        // Common for cloth over a broad floor. The nearest vertex supports the face.
        if face.iter().all(|&v| (v - a).dot(delta) >= 0.) {
            return delta;
        }
        if cuts_box(a, b, half) {
            return DVec3::ZERO;
        }
        keep(&mut best, delta);
    }
    // Each negative corner coordinate starts one of the box's twelve edges.
    for bits in 0..8 {
        let mut p = -half;
        for i in 0..3 {
            if bits & (1 << i) != 0 {
                p[i] = half[i];
            }
        }
        keep(&mut best, triangle(face.map(|v| v - p)));
        for i in 0..3 {
            if p[i] < 0. {
                let mut q = p;
                q[i] = half[i];
                edge_face(&mut best, p, q, face);
            }
        }
    }
    best
}
