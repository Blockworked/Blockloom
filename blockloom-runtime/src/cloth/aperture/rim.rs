//! Each exterior half-plane projects to a ray along its outward coordinate.
use super::{BUDGET, Mouth, Node};
use bevy::math::{DVec2, DVec3};

const WITNESS: f64 = 1e-8;

// Drop the unrestricted coordinate of a half-plane. The remaining triangle
// can fold to a segment or point. A ray entering its interior must exit an edge.
fn closest(face: [DVec2; 3]) -> DVec2 {
    let residual = |p: DVec2| DVec2::new(p.x.min(0.), p.y);
    let mut best = residual(face[0]);
    for i in 0..3 {
        let a = face[i];
        let b = face[(i + 1) % 3];
        let d = b - a;
        if a.y * b.y <= 0. && d.y != 0. && a.x - d.x * (a.y / d.y) >= 0. {
            return DVec2::ZERO;
        }
        let point = residual(a);
        if point.length_squared() < best.length_squared() {
            best = point;
        }
        let length = d.length_squared();
        if length > 0. {
            let u = -a.dot(d) / length;
            if (0.0..1.0).contains(&u) {
                // Keep the normal perpendicular even a few nanometres from the edge.
                let normal = d.perp();
                let edge = residual(normal * (a.dot(normal) / length));
                if edge.length_squared() < best.length_squared() {
                    best = edge;
                }
            }
        }
    }
    best
}

#[derive(Clone, Copy)]
struct Sample {
    t: f64,
    face: [DVec2; 3],
    normal: DVec2,
    gap: f64,
}

struct Rim<'a> {
    mouth: &'a Mouth,
    points: [Node; 3],
    along: DVec3,
    width: f64,
    bend: f64,
    margin: f64,
    guard: f64,
}

impl Rim<'_> {
    fn at(&self, t: f64) -> Sample {
        let frame = self.mouth.sample(t);
        let face = self.points.map(|p| {
            let x = p.at(frame, t);
            DVec2::new(self.along.dot(x) - self.width, x.z)
        });
        let delta = closest(face);
        Sample {
            t,
            face,
            normal: delta.normalize_or_zero(),
            gap: delta.length() - self.margin,
        }
    }

    // A fixed normal with n.x <= 0 supports the ray at its tip. Enclose each
    // node's deviation from its chord and all material between them follows.
    fn separated(&self, a: Sample, b: Sample, n: DVec2) -> bool {
        let axis = self.along * n.x + DVec3::Z * n.y;
        let bend = self.mouth.curvature(self.bend, axis);
        let threshold = self.margin + self.guard + bend * (b.t - a.t).powi(2) / 8.;
        a.face.iter().chain(&b.face).all(|p| p.dot(n) > threshold)
    }

    fn hit(&self, limit: f64, resolution: f64) -> Result<Option<f64>, ()> {
        let mut lo = self.at(0.);
        if lo.gap <= WITNESS {
            return Ok(Some(0.));
        }
        let mut hi = self.at(limit);
        let mut later = [hi; 48];
        let mut count = 0;
        for _ in 0..BUDGET {
            if hi.gap <= WITNESS && hi.t - lo.t <= resolution {
                return Ok(Some(lo.t));
            }
            if !self.separated(lo, hi, lo.normal) && !self.separated(lo, hi, hi.normal) {
                let mid = self.at(0.5 * (lo.t + hi.t));
                if mid.gap <= WITNESS {
                    hi = mid;
                    count = 0;
                    continue;
                }
                if !self.separated(lo, hi, mid.normal) {
                    if count == later.len() || mid.t == lo.t || mid.t == hi.t {
                        break;
                    }
                    later[count] = hi;
                    count += 1;
                    hi = mid;
                    continue;
                }
            }
            if count == 0 {
                return Ok(None);
            }
            count -= 1;
            lo = hi;
            hi = later[count];
        }
        Err(())
    }
}

pub(super) fn first(
    mouth: &Mouth,
    points: [Node; 3],
    margin: f64,
    limit: f64,
) -> Result<Option<f64>, ()> {
    let bend = points.iter().map(|p| p.bend).fold(0., f64::max);
    let travel = points.iter().map(|p| p.travel).fold(0., f64::max);
    let scale = points.iter().map(|p| p.start.length()).fold(1., f64::max);
    let guard = WITNESS + 256. * f64::EPSILON * (scale + travel + margin + mouth.half.length());
    if !guard.is_finite() || guard > 1e-5 {
        return Err(());
    }
    let depth = margin + guard + mouth.curvature(bend, DVec3::Z) / 8.;
    if points.iter().all(|p| p.start.z.min(p.end.z) > depth)
        || points.iter().all(|p| p.start.z.max(p.end.z) < -depth)
    {
        return Ok(None);
    }

    let resolution = 1e-6_f64.min(2.5e-7 / travel);
    let mut blocked = None;
    for (along, width) in [
        (DVec3::X, mouth.half.x),
        (DVec3::NEG_X, mouth.half.x),
        (DVec3::Y, mouth.half.y),
        (DVec3::NEG_Y, mouth.half.y),
    ] {
        let inside = width - margin - guard - mouth.curvature(bend, along) / 8.;
        if points
            .iter()
            .all(|p| along.dot(p.start).max(along.dot(p.end)) < inside)
        {
            continue;
        }
        let rim = Rim {
            mouth,
            points,
            along,
            width,
            bend,
            margin,
            guard,
        };
        if let Some(t) = rim.hit(blocked.unwrap_or(limit), resolution)? {
            blocked = Some(t);
            if t == 0. {
                break;
            }
        }
    }
    Ok(blocked)
}
