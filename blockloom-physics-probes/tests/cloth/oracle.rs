//! Geometric clearance of a sphere against moving faces, independent of Rapier contacts.
use rapier3d::prelude::Vector;

const TOLERANCE: f32 = 0.0001;
type Triangle = [Vector; 3];

fn segment(a: Vector, b: Vector) -> f32 {
    let d = b - a;
    let t = (-a.dot(d) / d.length_squared().max(f32::MIN_POSITIVE)).clamp(0., 1.);
    (a + d * t).length()
}

// All points are expressed relative to the moving sphere centre.
fn distance([a, b, c]: Triangle) -> f32 {
    let n = (b - a).cross(c - a);
    if n.length_squared() > 1e-18
        && a.cross(b).dot(n) >= 0.
        && b.cross(c).dot(n) >= 0.
        && c.cross(a).dot(n) >= 0.
    {
        a.dot(n).abs() / n.length()
    } else {
        segment(a, b).min(segment(b, c)).min(segment(c, a))
    }
}

// Every barycentric point moves by at most the largest vertex displacement.
// Bound the minimum on the linear chord between successive physics samples.
fn lower_bound(a: Triangle, b: Triangle, da: f32, db: f32, travel: f32, cutoff: f32) -> f32 {
    let lower = ((da + db - travel) * 0.5).max(0.);
    if lower >= cutoff || da.min(db) - lower <= TOLERANCE {
        return lower;
    }
    let mid = std::array::from_fn(|i| (a[i] + b[i]) * 0.5);
    let dm = distance(mid);
    let left = lower_bound(a, mid, da, dm, travel * 0.5, cutoff.min(dm));
    left.min(lower_bound(mid, b, dm, db, travel * 0.5, cutoff.min(left)))
}

pub(super) fn penetration(
    triangles: &[[u32; 3]],
    before: &[Vector],
    after: &[Vector],
    radius: f32,
) -> f32 {
    let mut closest = radius;
    for face in triangles {
        let a = face.map(|i| before[i as usize]);
        let b = face.map(|i| after[i as usize]);
        let travel = (0..3).map(|i| a[i].distance(b[i])).fold(0., f32::max);
        let da = distance(a);
        if da - travel >= closest {
            continue;
        }
        closest = closest.min(lower_bound(a, b, da, distance(b), travel, closest));
    }
    radius - closest
}

#[test]
fn both_ends_and_every_swept_vertex_can_miss_a_face_crossing() {
    let a = [
        Vector::new(-1., -1., -0.2),
        Vector::new(1., -1., -0.2),
        Vector::new(0., 1., -0.2),
    ];
    let b = a.map(|v| v + Vector::Z * 0.4);
    assert!(distance(a) > 0.1 && distance(b) > 0.1);
    assert!((0..3).all(|i| segment(a[i], b[i]) > 0.1));
    assert_eq!(penetration(&[[0, 1, 2]], &a, &b, 0.1), 0.1);
    let end = a.map(|v| v + Vector::Z * 0.18);
    assert!((penetration(&[[0, 1, 2]], &a, &end, 0.1) - 0.08).abs() < TOLERANCE);
    assert!((distance([Vector::X, Vector::Y, Vector::ONE]) - 0.5f32.sqrt()).abs() < 1e-6);
}
