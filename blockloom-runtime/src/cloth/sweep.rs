//! First skin entry of a material triangle and a rigid primitive in one frame.
//! Only Rapier applies impulses. This query can shorten a trial or admit a pair.
mod geometry;
mod lining;
pub(super) use lining::Fabric;
#[cfg(test)]
mod tests;

use self::geometry::Core;
use bevy::math::{DQuat, DVec3, Vec3};
use bevy_rapier3d::rapier::{math::Pose, parry::shape::Shape};

type Face = [DVec3; 3];

const CONTACT: f64 = 0.00005;
const WITNESS: f64 = 1e-8;
const BUDGET: usize = 192;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Outcome {
    Clear,
    Touching,
    Hit(f32),
    /// Retry a shorter trial. Its suggested duration is not a clearance proof.
    Refine(f32),
    Unsupported,
}

struct Obstacle {
    core: Core,
    skin: f64,
    padding: f64,
    initial: DQuat,
    spin: DVec3,
    radius: f64,
    bounds: DVec3,
}

impl Obstacle {
    fn new(shape: &dyn Shape, from: Pose, to: Pose, margin: f32) -> Option<Self> {
        if !margin.is_finite() || margin < 0. {
            return None;
        }
        for pose in [from, to] {
            if !pose.translation.is_finite()
                || !pose.rotation.is_finite()
                || (pose.rotation.length_squared() - 1.).abs() > 1e-3
            {
                return None;
            }
        }
        let (core, rounding) = if let Some(ball) = shape.as_ball() {
            (Core::Point, ball.radius)
        } else if let Some(cap) = shape.as_capsule() {
            let (a, b) = (cap.segment.a.as_dvec3(), cap.segment.b.as_dvec3());
            if !a.is_finite() || !b.is_finite() {
                return None;
            }
            (Core::Spine(a, b), cap.radius)
        } else {
            let half = shape.as_cuboid()?.half_extents.as_dvec3();
            if !half.is_finite() || half.min_element() <= 0. {
                return None;
            }
            (Core::Box(half), 0.)
        };
        if !rounding.is_finite() || (rounding <= 0. && !matches!(core, Core::Box(_))) {
            return None;
        }
        let skin = f64::from(margin) + f64::from(rounding);
        let radius = core.radius();
        let (initial, spin, bounds) = if radius == 0. {
            (DQuat::IDENTITY, DVec3::ZERO, DVec3::ZERO)
        } else {
            let initial = from.rotation.as_dquat().normalize();
            let last = to.rotation.as_dquat().normalize();
            let delta = last * initial.conjugate();
            let spin = if delta.w < 0. { -delta } else { delta }.to_scaled_axis();
            // Every projection lies within this much of its chord during the turn.
            let pad = radius * spin.length_squared() / 8.;
            let bounds = DVec3::from_array([DVec3::X, DVec3::Y, DVec3::Z].map(|n| {
                let extent = |q: DQuat| {
                    let axis = q.conjugate() * n;
                    core.support(axis).max(core.support(-axis))
                };
                (extent(initial).max(extent(last)) + pad).min(radius)
            }));
            (initial, spin, bounds)
        };
        Some(Self {
            core,
            skin,
            padding: 0.,
            initial,
            spin,
            radius,
            bounds: bounds + DVec3::splat(skin + CONTACT),
        })
    }
}

struct Sweep<'a> {
    obstacle: &'a Obstacle,
    start: Face,
    end: Face,
}

#[derive(Clone, Copy)]
struct Sample {
    t: f64,
    inverse: DQuat,
    normal: DVec3,
    gap: f64,
}

impl Cast for Sweep<'_> {
    fn at(&self, t: f64) -> Sample {
        let obstacle = self.obstacle;
        let rotation = if obstacle.spin == DVec3::ZERO {
            obstacle.initial
        } else {
            DQuat::from_scaled_axis(t * obstacle.spin) * obstacle.initial
        };
        let inverse = rotation.conjugate();
        let relative = std::array::from_fn(|i| inverse * self.start[i].lerp(self.end[i], t));
        let delta = obstacle.core.closest(relative);
        Sample {
            t,
            inverse,
            normal: rotation * delta.normalize_or_zero(),
            gap: delta.length() - obstacle.skin,
        }
    }

    fn gap(&self, at: Sample, n: DVec3) -> f64 {
        let cloth = (0..3)
            .map(|i| self.start[i].lerp(self.end[i], at.t).dot(n))
            .fold(f64::INFINITY, f64::min);
        cloth - self.obstacle.core.support(at.inverse * n) - self.obstacle.skin
    }

    fn curvature(&self, n: DVec3) -> f64 {
        let w = self.obstacle.spin;
        self.obstacle.radius * w.cross(n).length() * w.length()
    }

    fn limits(&self) -> Limits {
        let travel = (0..3)
            .map(|i| self.start[i].distance(self.end[i]))
            .fold(0., f64::max)
            + self.obstacle.radius * self.obstacle.spin.length();
        let scale = self
            .start
            .iter()
            .map(|p| p.abs().max_element())
            .fold(1., f64::max);
        Limits {
            travel,
            scale: scale + self.obstacle.radius + self.obstacle.skin,
            padding: self.obstacle.padding,
            linear: self.obstacle.spin == DVec3::ZERO,
        }
    }
}

struct Limits {
    travel: f64,
    scale: f64,
    padding: f64,
    linear: bool,
}

trait Cast {
    fn at(&self, t: f64) -> Sample;
    fn gap(&self, at: Sample, n: DVec3) -> f64;
    fn limits(&self) -> Limits;
    fn curvature(&self, _: DVec3) -> f64 {
        0.
    }

    // Bound the projecting point's second derivative between the endpoint planes.
    fn separated(&self, a: Sample, b: Sample, n: DVec3, guard: f64) -> bool {
        let min = guard + self.curvature(n) * (b.t - a.t).powi(2) / 8.;
        self.gap(a, n) > min && self.gap(b, n) > min
    }

    fn first(&self, limit: f64, budget: usize) -> Outcome {
        let Limits {
            padding,
            travel,
            scale,
            linear,
        } = self.limits();
        let mut lo = self.at(0.);
        if lo.gap + padding <= CONTACT {
            return Outcome::Touching;
        }
        if lo.gap <= WITNESS {
            return Outcome::Refine(0.5);
        }
        let guard = WITNESS + 256. * f64::EPSILON * (scale + travel);
        if guard > CONTACT {
            return Outcome::Unsupported;
        }
        if travel == 0. {
            return if self.gap(lo, lo.normal) > guard {
                Outcome::Clear
            } else {
                Outcome::Unsupported
            };
        }
        let resolution = 1e-6_f64.min(2.5e-7 / travel);
        let mut hi = self.at(limit);
        // With a constant rigid orientation the support gap is concave. Its chord
        // gives an earliest possible time, often exact for the interior of a face.
        if linear {
            let a = self.gap(lo, lo.normal);
            let b = self.gap(hi, lo.normal);
            if a > guard && b > guard {
                return Outcome::Clear;
            }
            if a > guard && b <= guard {
                let first = limit * (a - guard) / (a - b);
                let t = (first + resolution * 0.5).min(limit);
                if self.at(t).gap <= WITNESS {
                    return Self::hit(t, travel);
                }
            }
        }
        // Search earlier intervals first. Exhaustion cannot authorize a later witness.
        let mut later = [hi; 40];
        let mut count = 0;
        for _ in 0..budget {
            let width = hi.t - lo.t;
            if hi.gap <= WITNESS && width <= resolution {
                return Self::hit(hi.t, travel);
            }
            if !self.separated(lo, hi, lo.normal, guard)
                && !self.separated(lo, hi, hi.normal, guard)
            {
                let mid = self.at(0.5 * (lo.t + hi.t));
                if mid.gap <= WITNESS {
                    count = 0;
                    hi = mid;
                    continue;
                }
                if !self.separated(lo, hi, mid.normal, guard) {
                    if count == later.len() || mid.t == hi.t || mid.t == lo.t {
                        break;
                    }
                    later[count] = hi;
                    count += 1;
                    hi = mid;
                    continue;
                }
            }
            if count == 0 {
                return Outcome::Clear;
            }
            count -= 1;
            lo = hi;
            hi = later[count];
        }
        Outcome::Refine(if lo.t > 0. { (lo.t * 0.99) as f32 } else { 0.5 })
    }

    fn hit(t: f64, travel: f64) -> Outcome {
        let fraction = t as f32;
        // A retried endpoint can move by one f32 ulp. Keep the right boundary
        // when the remaining motion is already below the witness resolution.
        if 1. - t < 1e-4 && (1. - t) * travel <= 2.5e-7 {
            Outcome::Hit(1.)
        } else if fraction > 0. && (t - f64::from(fraction)).abs() * travel <= CONTACT * 0.5 {
            Outcome::Hit(fraction)
        } else {
            Outcome::Refine(0.5)
        }
    }
}

// No impulse can free a hard pin from a prescribed wall.
pub(super) fn blocked(
    pins: &[(usize, Vec3)],
    current: &[Vec3],
    next: &[Vec3],
    margin: f32,
    shape: &dyn Shape,
    from: Pose,
    to: Pose,
) -> bool {
    let Some(obstacle) = Obstacle::new(shape, from, to, margin * 0.9) else {
        return true;
    };
    pins.iter().any(|&(id, _)| {
        let start = (current[id] - from.translation).as_dvec3();
        let end = (next[id] - to.translation).as_dvec3();
        if start.min(end).cmpgt(obstacle.bounds).any()
            || start.max(end).cmplt(-obstacle.bounds).any()
        {
            return false;
        }
        let path = Sweep {
            obstacle: &obstacle,
            start: [start; 3],
            end: [end; 3],
        };
        path.first(1., BUDGET) != Outcome::Clear
    })
}

/// Vertices move on their chords. The obstacle origin translates linearly and
/// its orientation follows the shortest arc between the supplied collider poses.
pub(super) fn inspect(
    vertices: &[Vec3],
    next: &[Vec3],
    triangles: &[[u32; 3]],
    margin: f32,
    obstacle: &dyn Shape,
    from: Pose,
    to: Pose,
) -> Outcome {
    padded(vertices, next, triangles, margin, obstacle, from, to, 0.)
}

pub(super) fn padded(
    vertices: &[Vec3],
    next: &[Vec3],
    triangles: &[[u32; 3]],
    margin: f32,
    obstacle: &dyn Shape,
    from: Pose,
    to: Pose,
    padding: f32,
) -> Outcome {
    let Some(mut obstacle) = Obstacle::new(obstacle, from, to, margin + padding) else {
        return Outcome::Unsupported;
    };
    obstacle.padding = f64::from(padding);
    if vertices.len() != next.len()
        || vertices.iter().chain(next).any(|v| !v.is_finite())
        || triangles.iter().any(|&[i, j, k]| {
            i == j || i == k || j == k || i.max(j).max(k) as usize >= vertices.len()
        })
    {
        return Outcome::Unsupported;
    }
    let mut hit = f32::INFINITY;
    let mut refine = f32::INFINITY;
    let origin = from.translation.as_dvec3();
    let finish = to.translation.as_dvec3();
    for indices in triangles {
        let start = indices.map(|i| vertices[i as usize].as_dvec3() - origin);
        let end = indices.map(|i| next[i as usize].as_dvec3() - finish);
        let lo = |[a, b, c]: Face| a.min(b).min(c);
        let hi = |[a, b, c]: Face| a.max(b).max(c);
        if lo(start).min(lo(end)).cmpgt(obstacle.bounds).any()
            || hi(start).max(hi(end)).cmplt(-obstacle.bounds).any()
        {
            continue;
        }
        let sweep = Sweep {
            obstacle: &obstacle,
            start,
            end,
        };
        match sweep.first(f64::from(hit.min(1.)), BUDGET) {
            Outcome::Hit(t) => hit = hit.min(t),
            Outcome::Refine(t) => refine = refine.min(t),
            Outcome::Clear => {}
            result => return result,
        }
    }
    if refine.is_finite() {
        Outcome::Refine(refine.min(hit))
    } else if hit.is_finite() {
        Outcome::Hit(hit)
    } else {
        Outcome::Clear
    }
}
