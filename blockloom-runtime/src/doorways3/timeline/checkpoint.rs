//! Only accepted Rapier state and messages can reach the fixed-step writeback.
use super::*;
use bevy_rapier3d::rapier::{
    dynamics::{CCDSolver, IntegrationParameters, IslandManager},
    geometry::{CollisionEventFlags, DefaultBroadPhase, NarrowPhase},
};

pub(super) struct Checkpoint {
    islands: IslandManager,
    broad_phase: DefaultBroadPhase,
    narrow_phase: NarrowPhase,
    ccd: CCDSolver,
    params: IntegrationParameters,
    pub(super) colliders: RapierContextColliders,
    joints: RapierContextJoints,
    pub(super) bodies: RapierRigidBodySet,
    collisions: Messages<rp::CollisionEvent>,
    forces: Messages<rp::ContactForceEvent>,
    quarantine: Messages<rp::PhysicsQuarantineEvent>,
}

fn isolate<T: Message>(world: &mut World) -> Messages<T> {
    std::mem::take(&mut *world.resource_mut::<Messages<T>>())
}

fn publish<T: Message>(world: &mut World, mut previous: Messages<T>, accepted: bool) {
    let mut events = world.resource_mut::<Messages<T>>();
    if accepted {
        previous.write_batch(events.drain());
    }
    *events = previous;
}

impl Checkpoint {
    pub(super) fn begin(world: &mut World, ctx: &mut QueryState<Context>) -> Self {
        let (sim, colliders, joints, bodies) = ctx.single(world).unwrap();
        Self {
            islands: sim.islands.clone(),
            broad_phase: sim.broad_phase.clone(),
            narrow_phase: sim.narrow_phase.clone(),
            ccd: sim.ccd_solver.clone(),
            params: sim.integration_parameters,
            colliders: colliders.clone(),
            joints: joints.clone(),
            bodies: bodies.clone(),
            collisions: isolate(world),
            forces: isolate(world),
            quarantine: isolate(world),
        }
    }

    pub(super) fn finish(
        mut self,
        world: &mut World,
        ctx: &mut QueryState<Context>,
        accepted: bool,
    ) {
        if !accepted {
            // A removal belongs to the preceding sync. Rapier consumes its handle map once.
            self.collisions.write_batch(
                world.resource_mut::<Messages<rp::CollisionEvent>>().drain()
                    .filter(|e| matches!(e, rp::CollisionEvent::Stopped(_, _, flags) if flags.contains(CollisionEventFlags::REMOVED)))
            );
            // The plugin mirrored this failed trial's quarantined entities via Commands.
            for report in isolate::<rp::PhysicsQuarantineEvent>(world).drain() {
                for body in report.bodies {
                    if let Ok(mut entity) = world.get_entity_mut(body) {
                        entity.remove::<rp::RigidBodyDisabled>();
                    }
                }
                for collider in report.colliders {
                    if let Ok(mut entity) = world.get_entity_mut(collider) {
                        entity.remove::<rp::ColliderDisabled>();
                    }
                }
            }
            let (mut sim, mut shapes, mut joints, mut bodies) = ctx.single_mut(world).unwrap();
            sim.islands = self.islands;
            sim.broad_phase = self.broad_phase;
            sim.narrow_phase = self.narrow_phase;
            sim.ccd_solver = self.ccd;
            sim.integration_parameters = self.params;
            *shapes = self.colliders;
            *joints = self.joints;
            *bodies = self.bodies;
        }
        publish(world, self.collisions, accepted);
        publish(world, self.forces, accepted);
        publish(world, self.quarantine, accepted);
    }
}
