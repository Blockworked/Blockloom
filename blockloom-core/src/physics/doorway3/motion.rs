//! The aperture, its derivative and the collision sweep share one simulation clock.
use super::{Doorway3, Side};
use crate::tilemap::PortalMotion;
use glam::{DQuat, Vec3};

/// Scalar position and its derivatives until the next change in acceleration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShuttleSegment {
    pub displacement: f64,
    pub rate: f64,
    pub acceleration: f64,
    pub duration: f64,
}

impl PortalMotion {
    pub(crate) fn validate(self) -> Result<(), &'static str> {
        if !(0.5..=120.).contains(&self.period) {
            return Err("Invalid portal period: choose 0.5 to 120 seconds");
        }
        if [Side::A, Side::B].into_iter().any(|side| {
            !(0.0..=16.0 * 16.0).contains(&self.linear(side).as_dvec3().length_squared())
        }) {
            return Err("Invalid portal speed: keep each mouth at or below 16 m/s");
        }
        if [self.angular_velocity, self.to_angular_velocity]
            .into_iter()
            .any(|degrees| {
                !(0.0..=180.0 * 180.0).contains(&Vec3::from(degrees).as_dvec3().length_squared())
            })
        {
            return Err(
                "Invalid portal rotation rate: keep each mouth at or below 180 degrees per second",
            );
        }
        Ok(())
    }

    /// Signed world velocity at t = 0, before applying the shuttle rate.
    pub fn linear(self, side: Side) -> Vec3 {
        Vec3::from([self.velocity, self.to_velocity][side as usize])
    }

    /// World rotation vector in radians/s at the centre of the shuttle.
    pub fn angular(self, side: Side) -> Vec3 {
        let degrees = [self.angular_velocity, self.to_angular_velocity][side as usize];
        Vec3::from(degrees.map(f32::to_radians))
    }

    pub(crate) fn excursion(self) -> f64 {
        f64::from(self.period) * (3. / 16.)
    }

    /// Both mouths run the same bounded C1 shuttle. Straight legs span the half-cycle seams.
    pub fn segment(self, seconds: f64) -> ShuttleSegment {
        let quarter = f64::from(self.period) * 0.25;
        let time = seconds.rem_euclid(4. * quarter);
        let (t, sign) = if time < 2. * quarter {
            (time, 1.)
        } else {
            (time - 2. * quarter, -1.)
        };
        if t < 0.5 * quarter {
            ShuttleSegment {
                displacement: sign * t,
                rate: sign,
                acceleration: 0.,
                duration: 0.5 * quarter - t,
            }
        } else if t < 1.5 * quarter {
            let delta = t - quarter;
            ShuttleSegment {
                displacement: sign * (self.excursion() - delta * delta / quarter),
                rate: -2. * sign * delta / quarter,
                acceleration: -2. * sign / quarter,
                duration: 1.5 * quarter - t,
            }
        } else {
            ShuttleSegment {
                displacement: sign * (2. * quarter - t),
                rate: -sign,
                acceleration: 0.,
                duration: 2.5 * quarter - t,
            }
        }
    }
}

/// Both world-space mouth twists at one instant. Angular velocities use radians/s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DoorSample3 {
    pub door: Doorway3,
    pub linear: [Vec3; 2],
    pub angular: [Vec3; 2],
}

impl Doorway3 {
    /// Sample from the authored rest pose, never from a previous sample.
    pub fn sample(self, motion: Option<PortalMotion>, seconds: f64) -> DoorSample3 {
        let mut sample = DoorSample3 {
            door: self,
            linear: [Vec3::ZERO; 2],
            angular: [Vec3::ZERO; 2],
        };
        let Some(motion) = motion else { return sample };
        let segment = motion.segment(seconds);
        let distance = segment.displacement as f32;
        let rate = segment.rate as f32;
        for side in [Side::A, Side::B] {
            let i = side as usize;
            let opening = &mut sample.door.openings[i];
            let v = motion.linear(side);
            let w = motion.angular(side);
            opening.centre += v * distance;
            if w != Vec3::ZERO {
                let turn = DQuat::from_scaled_axis(w.as_dvec3() * segment.displacement);
                opening.right = (turn * opening.right.as_dvec3()).as_vec3();
                opening.up = (turn * opening.up.as_dvec3()).as_vec3();
                opening.normal = (turn * opening.normal.as_dvec3()).as_vec3();
            }
            sample.linear[i] = v * rate;
            sample.angular[i] = w * rate;
        }
        sample
    }
}

/// Velocity of the map itself, expressed about the destination centre.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FrameMotion3 {
    pub origin: Vec3,
    pub linear: Vec3,
    pub angular: Vec3,
}

impl DoorSample3 {
    pub fn drift(self, side: Side) -> FrameMotion3 {
        let from = side as usize;
        let to = side.other() as usize;
        let turn = self.door.map(side).rotation;
        FrameMotion3 {
            origin: self.door.openings[to].centre,
            linear: self.linear[to] - turn * self.linear[from],
            angular: self.angular[to] - turn * self.angular[from],
        }
    }
}

impl FrameMotion3 {
    /// Add once to the rotated absolute velocity at this mapped point.
    pub fn at(self, mapped_point: Vec3) -> Vec3 {
        self.linear + self.angular.cross(mapped_point - self.origin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tilemap::{ContinuousPortal, RoomBounds, RoomDoorway3};

    #[test]
    fn shuttle_position_and_velocity_meet_at_every_change_of_acceleration() {
        let motion = PortalMotion::default();
        for (t, s, rate) in [
            (0., 0., 1.),
            (1., 1., 1.),
            (1.5, 1.375, 0.5),
            (2., 1.5, 0.),
            (2.5, 1.375, -0.5),
            (3., 1., -1.),
            (4., 0., -1.),
        ] {
            let segment = motion.segment(t);
            assert_eq!((segment.displacement, segment.rate), (s, rate));
            let other = motion.segment(t + 4.);
            assert_eq!((other.displacement, other.rate), (-s, -rate));
            assert_eq!(motion.segment(t - 8.), segment);
            assert_eq!(motion.segment(t + 8_000_000_000.), segment);
        }
        for period in [0.5, 8., 120.] {
            let motion = PortalMotion {
                period,
                ..Default::default()
            };
            for i in 0..32 {
                let t = f64::from(i) * f64::from(period) / 32.;
                let start = motion.segment(t);
                let dt = start.duration;
                let end = motion.segment(t + dt);
                assert!(dt > 0.);
                assert!(start.displacement.abs() <= motion.excursion() && start.rate.abs() <= 1.);
                assert_ne!(start.acceleration, end.acceleration);
                let position =
                    start.displacement + dt * (start.rate + 0.5 * start.acceleration * dt);
                assert!((position - end.displacement).abs() < 1e-12);
                assert!((start.rate + dt * start.acceleration - end.rate).abs() < 1e-12);
            }
        }
    }

    fn oblique_rest(motion: PortalMotion) -> Doorway3 {
        let bounds = |x: f32| RoomBounds {
            min: [x - 4., -3., -2.],
            max: [x + 4., 3., 2.],
        };
        let link = RoomDoorway3 {
            continuous: Some(ContinuousPortal {
                rotation: [7., -12., 61.],
                to_rotation: [-31., 14., 3.],
                motion: Some(motion),
                ..Default::default()
            }),
            ..Default::default()
        };
        Doorway3::new(bounds(-4.), bounds(12.), &link).unwrap()
    }

    #[test]
    fn translating_oblique_frames_match_point_derivatives_and_reverse_at_the_same_instant() {
        let motion = PortalMotion {
            velocity: [0.75, -2., 0.25],
            to_velocity: [1.25, 0.5, -0.75],
            ..Default::default()
        };
        let rest = oblique_rest(motion);
        assert_eq!(rest.sample(None, 2.).door, rest);
        let peak = rest.sample(Some(motion), 2.);
        assert_eq!(peak.linear, [Vec3::ZERO; 2]);
        for side in [Side::A, Side::B] {
            let i = side as usize;
            let mut opening = rest.openings[i];
            opening.centre += motion.linear(side) * 1.5;
            assert_eq!(peak.door.openings[i], opening);
            for time in [0., 1.5, 2., 3.5, 4.5, 6.75] {
                let sample = rest.sample(Some(motion), time);
                let map = sample.door.map(side);
                let point = sample.door.openings[i].centre + Vec3::new(0.7, -0.3, 0.4);
                let velocity = Vec3::new(2., 0.5, -3.);
                let mapped = map.point(point);
                let v = map.rotation * velocity + sample.drift(side).at(mapped);
                // Central differences are exact within each quadratic translation segment.
                let leg = |dt: f32| {
                    rest.sample(Some(motion), time + f64::from(dt))
                        .door
                        .map(side)
                        .point(point + dt * velocity)
                };
                let derivative = (leg(0.125) - leg(-0.125)) / 0.25;
                assert!(
                    v.distance(derivative) < 3e-5,
                    "{side:?} at {time}: {v} vs {derivative}"
                );
                let back = sample.door.map(side.other()).rotation * v
                    + sample.drift(side.other()).at(point);
                assert!(back.distance(velocity) < 1e-5);
            }
        }
    }

    #[test]
    fn rotating_frames_match_point_and_direction_derivatives_in_both_directions() {
        let motion = PortalMotion {
            velocity: [0.75, -2., 0.25],
            to_velocity: [1.25, 0.5, -0.75],
            angular_velocity: [27., -70., 16.],
            to_angular_velocity: [-25., 17., 85.],
            ..Default::default()
        };
        let rest = oblique_rest(motion);
        let velocity = Vec3::new(1.875, -0.5, 0.25);
        // Fourth-order differences resolve the derivative of the rotating map.
        let derivative = |f: &dyn Fn(f32) -> Vec3| {
            let h = 1. / 64.;
            (8. * (f(h) - f(-h)) - (f(2. * h) - f(-2. * h))) / (12. * h)
        };
        for side in [Side::A, Side::B] {
            let from = side as usize;
            let to = side.other() as usize;
            for time in [0., 0.5, 1.5, 2., 3.5, 4.5, 5.75, 7.5] {
                let sample = rest.sample(Some(motion), time);
                let map = sample.door.map(side);
                let drift = sample.drift(side);
                assert!((map.rotation.determinant() - 1.).abs() < 2e-6);
                let at = |dt: f32| {
                    rest.sample(Some(motion), time + f64::from(dt))
                        .door
                        .map(side)
                };
                let axis_rate = derivative(&|dt| at(dt).rotation * Vec3::X);
                assert!(axis_rate.distance(drift.angular.cross(map.rotation * Vec3::X)) < 1e-4);
                for offset in [Vec3::new(0.8, -0.2, 0.1), Vec3::new(-0.45, 0.6, -0.3)] {
                    let point = sample.door.openings[from].centre + offset;
                    let mapped = map.point(point);
                    let v = map.rotation * velocity + drift.at(mapped);
                    let measured = derivative(&|dt| at(dt).point(point + dt * velocity));
                    assert!(
                        v.distance(measured) < 3e-4,
                        "{side:?} at {time}: {v} vs {measured}"
                    );
                    let back = sample.door.map(side.other()).rotation * v
                        + sample.drift(side.other()).at(point);
                    assert!(back.distance(velocity) < 1e-5);

                    // A point moving with the source must move with the destination.
                    let u = sample.linear[from] + sample.angular[from].cross(offset);
                    let w = sample.linear[to] + sample.angular[to].cross(map.rotation * offset);
                    assert!((map.rotation * u + drift.at(mapped)).distance(w) < 1e-5);
                }
            }
        }
    }

    #[test]
    fn lifted_room_steps_match_endpoint_velocity_after_a_real_impulse_and_damping() {
        use crate::physics::doorway3::FrameStep3;
        let m = PortalMotion {
            velocity: [0.52, -0.4, 0.2],
            to_velocity: [-0.2, 0.7, 0.3],
            angular_velocity: [45., 31., -24.],
            to_angular_velocity: [-67., -12., 45.],
            period: 2.,
        };
        let rest = oblique_rest(m);
        let external = Vec3::new(0.72, -9.81, 0.13);
        let mut worst = 0_f32;
        for side in [Side::A, Side::B] {
            for t in [0., 0.18, 0.28, 0.5, 0.742, 0.83, 1.19, 1.65, 1.97] {
                let begin = rest.sample(Some(m), t);
                let start = begin.door.map(side);
                let p = begin.door.openings[side as usize].centre + Vec3::new(-0.32, 0.27, 0.65);
                let v = Vec3::new(0.6, 0.9, -0.87);
                let x = start.point(p);
                let world_v = start.rotation * v + begin.drift(side).at(x);
                for h in [1. / 30_f32, 1. / 60., 1. / 120., 0.00001] {
                    let step = FrameStep3::new(rest, m, side, t, h);
                    let end = rest.sample(Some(m), t + f64::from(h));
                    let finish = end.door.map(side);
                    for damping in [0., 2.4] {
                        let load = step.load(p, v, external, damping);
                        let scale = 1. + h * damping;
                        for j in [Vec3::ZERO, Vec3::new(0.3, -0.6, 0.21)] {
                            let u = v + h * load.acceleration + j;
                            let next = p + h * u;
                            let y = step.velocity(load, next, u / scale);
                            let velocity =
                                finish.rotation * y + end.drift(side).at(finish.point(next));
                            let want = world_v + h * external + start.rotation * j;
                            let err = velocity.distance(want / scale);
                            worst = worst.max(err);
                            assert!(err < 0.00001, "velocity error {err}");
                            if j == Vec3::ZERO {
                                assert!(finish.point(next).distance(x + h * want) < 0.00001);
                            } else {
                                // An impulse acts in the instantaneous start basis.
                                assert!(
                                    (finish.point(next) - h * finish.rotation * j)
                                        .distance(x + h * (world_v + h * external))
                                        < 0.00001
                                );
                            }
                        }
                    }
                }
            }
        }
        eprintln!("two moving mouths, worst velocity error {worst} m/s");
    }

    #[test]
    fn finite_transport_converges_to_inertial_acceleration_in_a_turn() {
        use crate::physics::doorway3::FrameStep3;
        let m = PortalMotion {
            velocity: [0.1, -0.7, 0.34],
            to_velocity: [0.43, 0.18, -0.2],
            angular_velocity: [11., -43., 24.],
            to_angular_velocity: [-7., 34., 75.],
            period: 2.,
        };
        let rest = oblique_rest(m);
        let external = Vec3::new(0.1, -4., 0.7);
        for (a, b, side) in [(0, 1, Side::A), (1, 0, Side::B)] {
            for time in [0.102, 0.41, 1.31] {
                let at = rest.sample(Some(m), time);
                let r = at.door.map(side).rotation;
                let w = at.drift(side).angular;
                let acc = m.segment(time).acceleration as f32;
                let alpha = (m.angular(side.other()) - r * m.angular(side)) * acc
                    - w.cross(r * at.angular[a]);
                let offset = Vec3::new(0.432, 0.76, -1.14);
                let p = at.door.openings[a].centre + offset;
                let u = Vec3::new(0.13, 0.08, 0.9);
                let correction = acc * (m.linear(side.other()) - r * m.linear(side))
                    + 2. * w.cross(r * (u - at.linear[a]))
                    + alpha.cross(r * offset)
                    + w.cross(w.cross(r * offset));
                let expected = r.transpose() * (external - correction);
                let mut prev = f32::MAX;
                for h in [1. / 30_f32, 1. / 60., 1. / 120., 1. / 240.] {
                    let f = FrameStep3::new(rest, m, side, time, h);
                    let l = f.load(p, u, external, 0.);
                    let v = u + h * l.acceleration;
                    let actual = (f.velocity(l, p + h * v, v) - u) / h;
                    let error = actual.distance(expected);
                    assert!(
                        error < prev * 0.65,
                        "a={a} b={b} time={time}, {error} vs {prev}"
                    );
                    prev = error;
                }
            }
        }
    }
}
