//! Particle sockets retain their material index and body-local anchor through a handoff.
use super::*;
use bevy_rapier3d::rapier::dynamics::{RigidBodyHandle, SoftBody};

pub(super) struct Sockets {
    root: Entity,
    target: Option<Entity>,
    rigid: Option<RigidBodyHandle>,
    dynamic: bool,
    side: Option<Side>,
    from: Pose,
    to: Pose,
    anchors: Vec<(usize, Vec3)>,
}

fn pose(t: Transform) -> Pose {
    Pose::from_parts(t.translation, t.rotation)
}

impl Sockets {
    pub(super) fn begin(
        world: &World,
        root: Entity,
        owner: &Body,
        bodies: &Bodies,
        sb: &SoftBody,
    ) -> Result<Self> {
        let rigid = owner
            .target
            .and_then(|e| bodies.entity2body().get(&e).copied());
        let from = pose(owner.accepted_target);
        let mut to = Pose::IDENTITY;
        if let Some(entity) = owner.target {
            to = pose(*world.get::<Transform>(entity).ok_or(LOST)?);
            if owner.dynamic && rigid.is_none() {
                return Err(LOST);
            }
        }
        let mut anchors = Vec::with_capacity(owner.anchors.len());
        for (j, &(i, local)) in owner.anchors.iter().enumerate() {
            if !local.is_finite() || !(to * local).is_finite() {
                return Err(BAD_STATE);
            }
            if owner.dynamic {
                let pin = &sb.particle_attachments()[j];
                if Some(pin.body) != rigid || pin.particle != i {
                    return Err(LOST);
                }
            }
            anchors.push((i as usize, local));
        }
        Ok(Self {
            root,
            target: owner.target,
            rigid,
            dynamic: owner.dynamic,
            side: owner.target_side,
            from,
            to,
            anchors,
        })
    }

    pub(super) fn image(&self, route: Option<portal::Route>) -> Option<portal::Route> {
        route.filter(|r| self.side == Some(r.binding.side.other()))
    }

    pub(super) fn publish(&self, world: &mut World, fraction: f32) {
        if let Some(mut owner) = world.get_mut::<Body>(self.root) {
            if owner.target_side != self.side {
                owner.target_side = self.side;
            }
            if self.target.is_some() && self.rigid.is_none() {
                let pose = self.from.lerp(&self.to, fraction);
                owner.accepted_target.translation = pose.translation;
                owner.accepted_target.rotation = pose.rotation;
            }
        }
    }
}

impl Sheet {
    pub(super) fn sockets(&self, bodies: &mut Bodies, slice: Slice) -> Result<f32> {
        let Slice {
            start,
            fraction,
            clock,
            duration,
            tick_length,
            ..
        } = slice;
        let sockets = &self.sockets;
        let image = sockets.image(self.route);
        let mut bend = 0_f32;
        let sb = &mut bodies.soft_bodies[self.handle];
        if sockets.dynamic {
            let frame = image.map(|route| route.frame(clock));
            for (j, &(_, local)) in sockets.anchors.iter().enumerate() {
                if !sb.set_particle_socket(j, local, frame) {
                    return Err(LOST);
                }
            }
        } else {
            let end = clock + f64::from(duration);
            let pose = match sockets.rigid {
                Some(h) => *bodies.bodies[h].next_position(),
                None => sockets.from.lerp(&sockets.to, fraction),
            };
            let lift = image.map_or(Pose::IDENTITY, |r| r.frame(end).pose.inverse());
            let source = image.map_or(Pose::IDENTITY, |r| r.frame(start).pose);
            let current = image.map(|r| r.frame(clock));
            let initial = sockets.from;
            let t = (clock - start) as f32 / tick_length;
            let spin = crate::doorways3::short_spin(initial.rotation, sockets.to.rotation);
            let orientation = initial.rotation.slerp(sockets.to.rotation, t);
            let turn = match sockets.rigid {
                Some(h) => bodies.bodies[h].angvel() * duration,
                None => spin * (duration / tick_length),
            };
            let rotation = sockets
                .rigid
                .map_or(orientation, |h| *bodies.bodies[h].rotation());
            for &(i, local) in &sockets.anchors {
                // The pivot and correction translate linearly. Only the offset arm bends.
                let arm = rotation * local;
                bend = bend.max(turn.cross(turn.cross(arm)).length() / 8.);
                let mut p = pose * local;
                let mut v = if let Some(h) = sockets.rigid {
                    let body = &bodies.bodies[h];
                    body.velocity_at_point(*body.position() * local)
                } else {
                    // Keep the first point coincident after a map or resync.
                    let correction = source * self.start[i] - initial * local;
                    p += correction * (1. - fraction);
                    (sockets.to.translation - initial.translation - correction
                        + spin.cross(orientation * local))
                        / tick_length
                };
                if let Some(frame) = current {
                    let at = frame.pose * sb.particle_position(i);
                    v = frame.pose.rotation.inverse() * (v - frame.motion.velocity_at(at));
                }
                sb.set_particle_kinematic_target_with_velocity(i, lift * p, v);
            }
        }
        Ok(bend)
    }
}

impl Tick {
    pub(crate) fn handoff(&mut self, target: Entity, side: Side) {
        for sheet in &mut self.sheets {
            if sheet.sockets.target == Some(target) && sheet.route.is_some() {
                sheet.sockets.side = Some(side.other());
            }
        }
    }
}
