//! Sample a complete prescribed leg even when the solver retries its final microsecond.
use super::*;
use bevy_rapier3d::rapier::dynamics::RigidBody;

pub(super) struct KinematicTarget {
    origin: Pose,
    finish: Pose,
    spin: Vec3,
    // Seconds since tick start and the pivot at each bend in the controller path.
    bends: Vec<(f32, Vec3)>,
    transfer: Option<(Pose, rp::Velocity, f32)>,
}

impl KinematicTarget {
    pub(super) fn new(b: &RigidBody, bends: Vec<(f32, Vec3)>, dt: f32) -> Self {
        let origin = *b.position();
        let finish = *b.next_position();
        let spin = short_spin(origin.rotation, finish.rotation) / dt;
        Self {
            origin,
            finish,
            spin,
            bends,
            transfer: None,
        }
    }

    fn leg(&self, elapsed: f32, dt: f32) -> [(f32, Vec3); 2] {
        let mut start = (0., self.origin.translation);
        for &knot in &self.bends {
            if knot.0 > elapsed + dt * f32::EPSILON {
                return [start, knot];
            }
            start = knot;
        }
        [start, (dt, self.finish.translation)]
    }

    pub(super) fn remaining(&self, elapsed: f32, dt: f32) -> f32 {
        let [_, (at, _)] = self.leg(elapsed, dt);
        at - elapsed
    }

    pub(super) fn drive(&self, body: &mut RigidBody, elapsed: f32, duration: f32, dt: f32) {
        let [(from, p), (until, q)] = self.leg(elapsed, dt);
        let time = (elapsed + duration).min(until);
        let mut v = (q - p) / (until - from);
        let mut w = self.spin;
        let pivot = if time == until {
            q
        } else {
            p + v * (time - from)
        };
        let orientation = if time == dt {
            self.finish.rotation
        } else {
            Quat::from_scaled_axis(w * time) * self.origin.rotation
        };
        let mut pose = Pose::from_parts(pivot, orientation);
        if let Some((lift, drift, at)) = self.transfer {
            let h = (time - at).max(0.);
            pose.translation = lift * pivot + drift.linear * h;
            v = lift.rotation * v + drift.linear;
            w = lift.rotation * w + drift.angular;
            // Integrate the sum of the mapped spin and the frame spin in the receiving room.
            let turn = Quat::from_scaled_axis(self.spin * at) * self.origin.rotation;
            pose.rotation = Quat::from_scaled_axis(w * h) * lift.rotation * turn;
        }
        let arm = *body.rotation() * body.local_center_of_mass();
        body.set_next_kinematic_position_with_velocity(pose, v + w.cross(arm), w);
    }

    pub(super) fn map(&mut self, lift: Pose, drift: rp::Velocity, time: f32) {
        self.transfer = Some((lift, drift, time));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_rapier3d::rapier::prelude::{MassProperties, RigidBodyBuilder};

    #[test]
    fn an_offset_kinematic_turn_keeps_the_full_legs_twist_on_both_sides() {
        let p = Vec3::new(21., 0.8, -0.1);
        let start = Pose::from_parts(p, Quat::from_rotation_x(0.45));
        let dt = 1. / 64.;
        let at = dt / 2.;
        let bend = p + Vec3::X * 4. * at;
        let v = Vec3::new(-5., 0.5, 0.);
        let w = Vec3::new(-1., 0., 0.25);
        let arm = Vec3::new(0.2, 0.3, -0.65);
        let twist = |t: f32| Quat::from_scaled_axis(t * w) * start.rotation;
        let mut body = RigidBodyBuilder::kinematic_position_based()
            .pose(start)
            .additional_mass_properties(MassProperties::new(arm, 1., Vec3::ONE))
            .build();
        body.recompute_mass_properties_from_colliders(&Default::default());
        body.set_next_kinematic_position(Pose::from_parts(bend + v * at, twist(dt)));
        let mut path = KinematicTarget::new(&body, vec![(at, bend)], dt);
        let crossing = 1.5 * at;
        let slice = 0.25e-6;
        let time = crossing - slice;
        let pivot = bend + v * (time - at);
        body.set_position(Pose::from_parts(pivot, twist(time)), true);
        path.drive(&mut body, time, slice, dt);
        assert!(body.velocity_at_point(pivot).distance(v) < 1e-4);
        assert!(body.angvel().distance(w) < 1e-4);
        assert!(body.linvel().distance(v + w.cross(twist(time) * arm)) < 1e-4);

        let lift = Pose::from_parts(-Vec3::Y * 15., Quat::from_rotation_z(0.64));
        let drift = rp::Velocity {
            linear: -Vec3::Y,
            angular: Vec3::X * 0.8,
        };
        path.map(lift, drift, crossing);
        let after = lift * *body.next_position();
        body.set_position(after, true);
        path.drive(&mut body, crossing, slice, dt);
        let outgoing = lift.rotation * v + drift.linear;
        let spin = lift.rotation * w + drift.angular;
        assert!(body.velocity_at_point(after.translation).distance(outgoing) < 1e-4);
        assert!(body.angvel().distance(spin) < 1e-4);
        path.drive(&mut body, crossing, dt - crossing, dt);
        let end = body.next_position();
        let expected = after.translation + (dt - crossing) * outgoing;
        assert!(end.translation.distance(expected) < 1e-5);
        let rotation = Quat::from_scaled_axis(spin * (dt - crossing)) * after.rotation;
        assert!(short_spin(rotation, end.rotation).length() < 1e-5);
    }
}
