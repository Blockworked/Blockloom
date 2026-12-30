//! Keep both plugins installed for scene switches. A vacant background
//! context has no transforms, constraints or messages to advance.
use super::*;

pub(super) fn install(app: &mut App) {
    macro_rules! pipeline {
        ($backend:ident, $mode:ident, $set:ident) => {{
            use $backend::prelude as rp;
            #[derive(SystemSet, Clone, Copy, PartialEq, Eq, Hash, Debug)]
            struct $set;

            type Participant = Or<(
                With<rp::RigidBody>,
                With<rp::Collider>,
                With<rp::ImpulseJoint>,
                With<rp::MultibodyJoint>,
                With<rp::SoftBody>,
                With<rp::KinematicCharacterController>,
            )>;

            fn ready(
                dimension: Res<Dimension>,
                participants: Query<(), Participant>,
                context: Query<(&rp::RapierRigidBodySet, &rp::RapierContextColliders)>,
                mut prior: Local<bool>,
            ) -> bool {
                let busy = dimension.0 == Mode::$mode || !participants.is_empty();
                // Always run setup and the first removal pass after the last participant leaves.
                if std::mem::replace(&mut *prior, busy) || busy || dimension.is_changed() {
                    return true;
                }
                let Ok((bodies, shapes)) = context.single() else {
                    return true;
                };
                !bodies.bodies.is_empty()
                    || !bodies.soft_bodies.is_empty()
                    || !shapes.colliders.is_empty()
            }

            app.configure_sets(
                FixedUpdate,
                (
                    rp::PhysicsSet::SyncBackend,
                    rp::PhysicsSet::StepSimulation,
                    rp::PhysicsSet::Writeback,
                )
                    .in_set($set),
            )
            .configure_sets(FixedUpdate, $set.run_if(ready));
        }};
    }
    pipeline!(bevy_rapier2d, TwoD, Physics2D);
    pipeline!(bevy_rapier3d, ThreeD, Physics3D);
}
