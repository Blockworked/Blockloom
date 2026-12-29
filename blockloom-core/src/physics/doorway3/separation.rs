//! Certify that the two finite mouths stay apart over the entire shuttle cycle.
use super::{Doorway3, Opening3, PLANE_EPSILON, Side};
use crate::tilemap::PortalMotion;
use glam::{DQuat, DVec3};

#[derive(Clone, Copy)]
struct Mouth {
    right: DVec3,
    up: DVec3,
    normal: DVec3,
    spin: DVec3,
    radius: f64,
}

impl Mouth {
    fn new(opening: Opening3, spin: DVec3) -> Self {
        let right = opening.right.as_dvec3() * f64::from(opening.half.x);
        let up = opening.up.as_dvec3() * f64::from(opening.half.y);
        Self {
            right,
            up,
            normal: opening.normal.as_dvec3(),
            spin,
            radius: (right + up).length().max((right - up).length()),
        }
    }

    fn at(self, displacement: f64) -> Self {
        let turn = DQuat::from_scaled_axis(self.spin * displacement);
        Self {
            right: turn * self.right,
            up: turn * self.up,
            normal: turn * self.normal,
            ..self
        }
    }

    // Project each corner arc on a fixed axis over the full displacement interval.
    // Opposite corners have the same absolute projection.
    fn projection(self, axis: DVec3, half_span: f64) -> f64 {
        let mut extent = self.right.dot(axis).abs() + self.up.dot(axis).abs();
        let speed = self.spin.length();
        if speed == 0. || half_span == 0. {
            return extent;
        }
        let pole = self.spin / speed;
        let (sin, cos) = (speed * half_span).min(std::f64::consts::PI).sin_cos();
        for corner in [self.right + self.up, self.right - self.up] {
            // The projection is c + a cos(theta) + b sin(theta). Check both
            // endpoints and include each extremum whose angle lies on the arc.
            let c = axis.dot(pole) * pole.dot(corner);
            let a = axis.dot(corner) - c;
            let b = axis.dot(pole.cross(corner));
            extent = extent.max((c + a * cos).abs() + (b * sin).abs());
            let amplitude = a.hypot(b);
            if a >= amplitude * cos {
                extent = extent.max(c + amplitude);
            }
            if -a >= amplitude * cos {
                extent = extent.max(-c + amplitude);
            }
        }
        extent
    }
}

struct Cycle {
    mouths: [Mouth; 2],
    offset: DVec3,
    relative: DVec3,
    margin: f64,
}

impl Cycle {
    fn separated(&self, mid: f64, half: f64) -> bool {
        let [a, b] = self.mouths.map(|mouth| mouth.at(mid));
        let offset = self.offset + self.relative * mid;
        let axes = [
            offset,
            a.normal,
            b.normal,
            a.right,
            a.up,
            b.right,
            b.up,
            a.right.cross(b.right),
            a.right.cross(b.up),
            a.up.cross(b.right),
            a.up.cross(b.up),
        ];
        // Keep only displacements that could overlap on every fixed projection.
        let (mut first, mut last) = (-half, half);
        for axis in axes.into_iter().filter_map(DVec3::try_normalize) {
            let extent = a.projection(axis, half) + b.projection(axis, half) + self.margin;
            let gap = axis.dot(offset);
            let slope = axis.dot(self.relative);
            if slope == 0. {
                if gap.abs() > extent {
                    return true;
                }
                continue;
            }
            let left = (-extent - gap) / slope;
            let right = (extent - gap) / slope;
            first = first.max(left.min(right));
            last = last.min(left.max(right));
            if first > last {
                return true;
            }
        }
        false
    }

    fn certify(&self, mid: f64, half: f64, remaining: &mut usize) -> bool {
        if *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        if self.separated(mid, half) {
            return true;
        }
        if half <= 1e-7 || !self.separated(mid, 0.) {
            return false;
        }
        let next = half * 0.5;
        self.certify(mid - next, next, remaining) && self.certify(mid + next, next, remaining)
    }
}

impl Doorway3 {
    pub(crate) fn openings_separate(self, motion: Option<PortalMotion>) -> bool {
        let excursion = motion.map_or(0., PortalMotion::excursion);
        let motion = motion.unwrap_or_default();
        let mut margin = f64::from(PLANE_EPSILON);
        let mouths = [Side::A, Side::B].map(|side| {
            let opening = self.openings[side as usize];
            let mouth = Mouth::new(opening, motion.angular(side).as_dvec3());
            // Include f32 rounding of the sampled centre and basis in the certificate.
            let speed = motion.linear(side).as_dvec3().length();
            if speed != 0. {
                margin += f64::from(f32::EPSILON)
                    * (opening.centre.as_dvec3().length() + 3. * speed * excursion);
            }
            if mouth.spin != DVec3::ZERO {
                margin += 2. * f64::from(f32::EPSILON) * mouth.radius;
            }
            mouth
        });
        let cycle = Cycle {
            mouths,
            offset: self.openings[1].centre.as_dvec3() - self.openings[0].centre.as_dvec3(),
            relative: motion.linear(Side::B).as_dvec3() - motion.linear(Side::A).as_dvec3(),
            margin,
        };
        if mouths.iter().all(|mouth| mouth.spin == DVec3::ZERO) {
            return cycle.separated(0., excursion);
        }
        let mut remaining = 2048;
        cycle.certify(0., excursion, &mut remaining)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Vec2, Vec3};

    #[test]
    fn wider_phase_intervals_bound_every_corner_and_never_shrink() {
        let mouth = Mouth::new(
            Opening3 {
                centre: Vec3::ZERO,
                right: Vec3::X,
                up: Vec3::Y,
                normal: Vec3::Z,
                half: Vec2::new(1.2, 0.8),
            },
            DVec3::new(0.4, -1.2, 1.7),
        );
        for axis in [
            DVec3::X,
            DVec3::Y,
            DVec3::Z,
            mouth.spin.normalize(),
            DVec3::new(1., -2., 3.).normalize(),
        ] {
            for mid in [-22., -0.63, 0., 0.13, 21.] {
                let mut previous = 0.;
                for half in [0., 1e-8, 1e-5, 0.01, 0.2, 0.8, 1.7, 5., 22.5] {
                    let bound = mouth.at(mid).projection(axis, half);
                    assert!(bound + 1e-12 >= previous && bound <= mouth.radius + 1e-12);
                    previous = bound;
                    for i in -32..=32 {
                        let sample = mouth.at(mid + half * f64::from(i) / 32.);
                        for corner in [sample.right + sample.up, sample.right - sample.up] {
                            assert!(corner.dot(axis).abs() <= bound + 1e-12);
                        }
                    }
                }
            }
        }
    }
}
