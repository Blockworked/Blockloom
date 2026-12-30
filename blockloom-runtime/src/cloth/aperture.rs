//! Certify the one material mesh against its canonical mouth before accepting a trial.
mod rim;
#[cfg(test)]
mod tests;

use bevy::math::{DMat3, DQuat, DVec2, DVec3, Vec3};
use blockloom_core::{
    physics::{
        doorway::{PLANE_EPSILON, Side},
        doorway3::Doorway3,
    },
    tilemap::PortalMotion,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Outcome {
    Clear,
    Cross(f32, usize),
    Blocked(f32),
    /// A shorter trial must be checked again.
    Refine(f32),
}

const BAND: f64 = PLANE_EPSILON as f64;
const BUDGET: usize = 192;

struct Mouth {
    origin: DVec3,
    basis: DMat3,
    half: DVec2,
    linear: DVec3,
    angular: DVec3,
    profile: Option<PortalMotion>,
    time: f64,
    dt: f64,
    initial: f64,
    speed: f64,
    acceleration: f64,
}

#[derive(Clone, Copy)]
struct Sample {
    shift: DVec3,
    inverse: DQuat,
    rate: f64,
}

#[derive(Clone, Copy)]
struct Node<'a> {
    room: &'a Mouth,
    start: DVec3,
    step: DVec3,
    end: DVec3,
    travel: f64,
    bend: f64,
}

impl Node<'_> {
    fn at(self, t: f64) -> DVec3 {
        let frame = self.room.sample(t);
        frame.inverse * (self.start + t * self.step - frame.shift)
    }
}

impl Mouth {
    fn new(
        rest: Doorway3,
        motion: Option<PortalMotion>,
        side: Side,
        time: f64,
        dt: f64,
    ) -> Option<Self> {
        if !time.is_finite()
            || !dt.is_finite()
            || dt < 0.
            || motion.is_some_and(|m| !m.period.is_finite() || m.period <= 0.)
        {
            return None;
        }
        let lip = rest.sample(motion, time).door.openings[side as usize];
        let [origin, x, y, z] = [lip.centre, lip.right, lip.up, lip.normal]
            .map(|v| DVec3::from_array(v.to_array().map(f64::from)));
        let half = DVec2::from_array(lip.half.to_array().map(f64::from));
        if !origin.is_finite()
            || !half.is_finite()
            || half.min_element() <= 0.
            || ![x, y, z].iter().all(|v| v.is_normalized())
            || x.cross(y).distance(z) > 1e-5
            || x.dot(y).abs() > 1e-5
        {
            return None;
        }
        let normal = z.normalize();
        let right = y.cross(normal).normalize();
        let basis = DMat3::from_cols(right, normal.cross(right), normal).transpose();
        let mut mouth = Self {
            origin,
            basis,
            half,
            linear: DVec3::ZERO,
            angular: DVec3::ZERO,
            profile: motion,
            time,
            dt,
            initial: 0.,
            speed: 0.,
            acceleration: 0.,
        };
        if let Some(m) = motion {
            mouth.linear = basis * DVec3::from_array(m.linear(side).to_array().map(f64::from));
            mouth.angular = -(basis * DVec3::from_array(m.angular(side).to_array().map(f64::from)));
            if !mouth.linear.is_finite() || !mouth.angular.is_finite() {
                return None;
            }
            let segment = m.segment(time);
            mouth.initial = segment.displacement;
            // The shuttle rate is continuous even across acceleration changes.
            mouth.speed = dt;
            mouth.acceleration = dt
                * dt
                * if dt <= segment.duration {
                    segment.acceleration.abs()
                } else {
                    8. / f64::from(m.period)
                };
        }
        Some(mouth)
    }

    fn sample(&self, t: f64) -> Sample {
        let (offset, rate) = self.profile.map_or((0., 0.), |motion| {
            let now = motion.segment(self.time + t * self.dt);
            (now.displacement - self.initial, self.dt * now.rate)
        });
        Sample {
            shift: self.linear * offset,
            inverse: DQuat::from_scaled_axis(self.angular * offset),
            rate,
        }
    }

    // Both mouths use the source material axes, including the exit's half turn.
    fn opposite(mut self) -> Self {
        let flip = DVec3::new(-1., 1., -1.);
        self.linear *= flip;
        self.angular *= flip;
        self
    }

    // Integrate the chord in this node's inertial room. Its endpoints are
    // already expressed in the material axes of the two sampled mouths.
    fn node(&self, start: DVec3, end: DVec3, finish: Sample) -> Node<'_> {
        let step = finish.shift + finish.inverse.conjugate() * end - start;
        let travel = step.length() + self.speed * self.linear.length();
        let distance = start.length() + travel;
        let spin = self.angular.length();
        let w = spin * self.speed;
        Node {
            room: self,
            start,
            step,
            end,
            travel: travel + w * distance,
            bend: 2. * w * travel + (self.acceleration * spin + w * w) * distance,
        }
    }

    // Project the second derivative onto a fixed direction in the moving lip frame.
    fn curvature(&self, bend: f64, direction: DVec3) -> f64 {
        if self.angular == DVec3::ZERO {
            return self.acceleration * self.linear.dot(direction).abs();
        }
        let axis = self.angular.normalize();
        let radial = axis.cross(direction).length();
        let shift = (self.linear.dot(axis) * axis.dot(direction)).abs()
            + self.linear.cross(axis).length() * radial;
        self.acceleration * shift + bend * radial
    }

    fn depth_rate(&self, p: Node<'_>, t: f64) -> f64 {
        let frame = self.sample(t);
        let x = p.start + p.step * t - frame.shift;
        let relative = p.step + frame.rate * (self.angular.cross(x) - self.linear);
        (frame.inverse * relative).z
    }

    // A particle already in the seam band must leave it before another split can fire.
    fn crossing(&self, p: Node<'_>) -> Result<Option<f64>, ()> {
        let bend = self.curvature(p.bend, DVec3::Z);
        if bend == 0. {
            let a = p.start.z;
            let b = p.end.z;
            return Ok((a.abs() > BAND && a * b <= 0.).then(|| a / (a - b)));
        }
        let noise = 128. * f64::EPSILON * (1. + p.start.length() + p.travel);
        let mut sign = 0.;
        let mut later = [(0., 0.); 48];
        let mut count = 0;
        let mut a = (0., p.start.z);
        let mut b = (1., p.end.z);
        for _ in 0..BUDGET {
            if sign == 0. && a.1.abs() > BAND {
                sign = a.1.signum();
            }
            let width = b.0 - a.0;
            let pad = bend * width * width / 8.;
            let change = (b.1 - a.1).abs();
            let skip = if sign == 0. {
                a.1.abs().max(b.1.abs()) + pad <= BAND
            } else {
                (a.1 * sign).min(b.1 * sign) > pad + noise
            };
            if !skip {
                // A derivative differs from the chord slope by at most bend * width / 2.
                if change > 4. * pad || change + pad <= noise {
                    if sign != 0.
                        && (b.1 * sign < -noise
                            || (b.1.abs() <= noise
                                && sign * self.depth_rate(p, b.0) < -(2. * bend * noise).sqrt()))
                    {
                        let (mut lo, mut hi) = (a.0, b.0);
                        for _ in 0..48 {
                            let mid = 0.5 * (lo + hi);
                            if p.at(mid).z * sign > 0. {
                                lo = mid;
                            } else {
                                hi = mid;
                            }
                        }
                        return Ok(Some(hi));
                    }
                } else {
                    let mid = 0.5 * (a.0 + b.0);
                    if count == later.len() || mid == a.0 || mid == b.0 {
                        return Err(());
                    }
                    later[count] = b;
                    count += 1;
                    b = (mid, p.at(mid).z);
                    continue;
                }
            }
            if count == 0 {
                return Ok(None);
            }
            count -= 1;
            a = b;
            b = later[count];
        }
        Err(())
    }
}

/// Particle indices and faces stay in the same lift on both sides of every split.
#[allow(clippy::too_many_arguments)]
pub(super) fn inspect(
    vertices: &[Vec3],
    next: &[Vec3],
    triangles: &[[u32; 3]],
    margin: f32,
    rest: Doorway3,
    motion: Option<PortalMotion>,
    side: Side,
    time: f64,
    dt: f32,
    split_particles: bool,
    in_exit: impl Fn(usize) -> bool,
) -> Outcome {
    let Some(mouth) = Mouth::new(rest, motion, side, time, f64::from(dt)) else {
        return Outcome::Blocked(0.);
    };
    if vertices.len() != next.len()
        || !margin.is_finite()
        || margin < 0.
        || triangles.is_empty()
        || vertices.iter().chain(next).any(|p| !p.is_finite())
        || triangles.iter().any(|&[a, b, c]| {
            a == b || b == c || a == c || a.max(b).max(c) as usize >= vertices.len()
        })
    {
        return Outcome::Blocked(0.);
    }
    let finish = mouth.sample(1.);
    let exit = if motion.is_some() {
        let Some(other) = Mouth::new(rest, motion, side.other(), time, f64::from(dt)) else {
            return Outcome::Blocked(0.);
        };
        let other = other.opposite();
        let last = other.sample(1.);
        Some((other, last))
    } else {
        None
    };
    let mut crossing = f64::INFINITY;
    let mut first = 0;
    let mut nodes = Vec::with_capacity(vertices.len());
    for (i, (&start, &end)) in vertices.iter().zip(next).enumerate() {
        let a = mouth.basis * (start.as_dvec3() - mouth.origin);
        let b = finish.inverse * (mouth.basis * (end.as_dvec3() - mouth.origin) - finish.shift);
        let p = match &exit {
            Some((other, last)) if in_exit(i) => other.node(a, b, *last),
            _ => mouth.node(a, b, finish),
        };
        if split_particles {
            match p.room.crossing(p) {
                Ok(Some(t)) => {
                    // If the change belongs to the endpoint, still sweep the entire
                    // remaining face against the jamb, including faster neighbours.
                    let tail = 1. - t;
                    let at_end = tail * p.room.dt <= 1e-6 && tail * p.travel <= 2.5e-7;
                    let time = if at_end { 1. } else { t };
                    if time < crossing {
                        first = i;
                        crossing = time;
                    }
                }
                Ok(None) => {}
                Err(()) => return Outcome::Refine(0.5),
            }
        }
        nodes.push(p);
    }
    // A material obstruction takes precedence over a simultaneous chart change.
    let mut blocked = f64::INFINITY;
    for face in triangles {
        let points = face.map(|i| nodes[i as usize]);
        let limit = blocked.min(crossing).min(1.);
        match rim::first(&mouth, points, f64::from(margin), limit) {
            Ok(Some(t)) => blocked = blocked.min(t),
            Ok(None) => {}
            Err(()) => return Outcome::Refine((0.5 * limit) as f32),
        }
        if blocked == 0. {
            return Outcome::Blocked(0.);
        }
    }
    // The face certificate ends at the root. Never round a duration past it.
    let earlier = |root: f64| {
        let t = root as f32;
        if f64::from(t) > root {
            t.next_down()
        } else {
            t
        }
    };
    if blocked.is_finite() {
        Outcome::Blocked(earlier(blocked))
    } else if crossing.is_finite() {
        Outcome::Cross(earlier(crossing), first)
    } else {
        Outcome::Clear
    }
}
