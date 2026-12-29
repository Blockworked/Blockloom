//! Particle sockets retain their material index and body-local anchor through a handoff.
use super::*;
use bevy_rapier3d::rapier::dynamics::{RigidBodyHandle, SoftBody};

pub(super) struct Sockets {
    root: Entity,
    target: Option<Entity>,
    rigid: Option<RigidBodyHandle>,
    dynamic: bool,
    side: Option<Side>,
    from: Option<Pose>,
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
        let mut from = None;
        let mut to = Pose::IDENTITY;
        if let Some(entity) = owner.target {
            to = pose(*world.get::<Transform>(entity).ok_or(LOST)?);
            if let Some(p) = world.get::<crate::engine::PhysicsPose>(entity) {
                from = Some(pose(p.0));
            }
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

    pub(super) fn prescribed(&self) -> &[(usize, Vec3)] {
        if self.dynamic { &[] } else { &self.anchors }
    }

    pub(super) fn publish(&self, world: &mut World) {
        if let Some(mut owner) = world.get_mut::<Body>(self.root)
            && owner.target_side != self.side
        {
            owner.target_side = self.side;
        }
    }
}

impl Sheet {
    pub(super) fn sockets(&self, bodies: &mut Bodies, slice: Slice) -> Result<()> {
        let Slice {
            start,
            fraction,
            clock,
            duration,
            ..
        } = slice;
        let sockets = &self.sockets;
        let image = self
            .route
            .filter(|r| sockets.side == Some(r.binding.side.other()));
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
                None => sockets
                    .from
                    .map_or(sockets.to, |start| start.lerp(&sockets.to, fraction)),
            };
            let lift = image.map_or(Pose::IDENTITY, |r| r.frame(end).pose.inverse());
            let source = image.map_or(Pose::IDENTITY, |r| r.frame(start).pose);
            for &(i, local) in &sockets.anchors {
                let mut p = pose * local;
                if sockets.rigid.is_none() {
                    // A scripted move may overwrite the previous actor pose before this tick.
                    let before = sockets.from.unwrap_or(sockets.to) * local;
                    p += (source * self.start[i] - before) * (1. - fraction);
                }
                sb.set_particle_kinematic_target(i, lift * p);
            }
        }
        Ok(())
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
