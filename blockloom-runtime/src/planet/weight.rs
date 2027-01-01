//! Weight on a planet, for everything physics moves.
//!
//! One owner: while a planet says which way is down, the scene's own
//! gravity is off for physics, and each loose body gets its weight as one
//! force for one step. People and other controllers ask for theirs in
//! [`crate::controller`]. Nobody is pulled twice.

use super::Planets;
use crate::engine::Engine;
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use bevy_rapier3d::rapier::prelude::RigidBodyHandle;
use blockloom_core::physics::controller;
use blockloom_core::planet::kernel::gravity::Fall;

/// What was added for this step, to take away after it.
#[derive(Resource, Default)]
struct Lent(Vec<(RigidBodyHandle, Vec3)>);

/// The scene's own gravity while a planet rules, and whether physics was
/// stopped because nobody knows which way is down.
#[derive(Resource, Default)]
struct Put {
    gravity: Option<Vec3>,
    held: bool,
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<Lent>()
        .init_resource::<Put>()
        .add_systems(
            FixedUpdate,
            pull.after(rp::PhysicsSet::SyncBackend)
                .before(rp::PhysicsSet::StepSimulation),
        )
        .add_systems(
            FixedUpdate,
            give_back
                .after(rp::PhysicsSet::StepSimulation)
                .before(rp::PhysicsSet::Writeback),
        )
        .add_systems(
            FixedUpdate,
            right
                .after(crate::simulation::SimStep::Lifetimes)
                .before(crate::simulation::SimStep::Common)
                .in_set(crate::world::SimulationSet),
        );
}

fn pull(
    engine: NonSend<Engine>,
    planets: Res<Planets>,
    mut context: rp::WriteRapierContext,
    mut config: Query<&mut rp::RapierConfiguration>,
    mut lent: ResMut<Lent>,
    mut put: ResMut<Put>,
) {
    let Ok(mut config) = config.single_mut() else {
        return;
    };
    if put.held {
        put.held = false;
        config.physics_pipeline_active = true;
    }
    if !engine.running || !planets.rules() {
        // Back as it was, unless someone set it since.
        if let Some(gravity) = put.gravity.take()
            && config.gravity == Vec3::ZERO
        {
            config.gravity = gravity;
        }
        return;
    }
    if engine.paused {
        return;
    }
    if config.gravity != Vec3::ZERO {
        put.gravity = Some(config.gravity);
        config.gravity = Vec3::ZERO;
    }
    let Ok(mut physics) = context.single_mut() else {
        return;
    };
    let bodies = &mut physics.rigidbody_set.bodies;
    let led = planets.led();
    let awake: Vec<(RigidBodyHandle, Vec3, Vec3, f32)> = (bodies.iter())
        .filter(|(_, b)| b.is_dynamic() && b.is_enabled() && !b.is_sleeping())
        .map(|(handle, b)| {
            let mass = b.gravity_scale() * b.mass();
            (handle, b.center_of_mass(), b.linvel(), mass)
        })
        .collect();
    for (handle, at, speed, mass) in awake {
        match planets.fall(at) {
            Some(Fall::Pulled(g)) => {
                let mut g = g.as_vec3();
                if led {
                    g += planets.adrift(at, speed);
                }
                let force = g * mass;
                if force != Vec3::ZERO
                    && let Some(body) = bodies.get_mut(handle)
                {
                    body.add_force(force, false);
                    lent.0.push((handle, force));
                }
            }
            Some(Fall::Unknown) => {
                // Held where it is, with its speed, until somebody knows.
                config.physics_pipeline_active = false;
                put.held = true;
                break;
            }
            _ => {}
        }
    }
}

fn give_back(mut context: rp::WriteRapierContext, mut lent: ResMut<Lent>) {
    if lent.0.is_empty() {
        return;
    }
    let Ok(mut physics) = context.single_mut() else {
        return;
    };
    for (handle, force) in lent.0.drain(..) {
        if let Some(body) = physics.rigidbody_set.bodies.get_mut(handle) {
            body.add_force(-force, false);
        }
    }
}

/// Keeps a controller without a motor upright: whatever blocks move it, its
/// capsule and its actor lean with the ground.
fn right(
    engine: NonSend<Engine>,
    planets: Res<Planets>,
    mut actors: Query<&mut Transform, With<crate::engine::ActorId>>,
) {
    if !engine.running || engine.paused || !planets.rules() {
        return;
    }
    for id in engine.attached.carriers("CharacterController") {
        if blockloom_core::physics::motor::has(id) {
            continue;
        }
        let Some((spec, entity)) = controller::spec_of(id).zip(engine.entities.get(id)) else {
            continue;
        };
        let Ok(mut at) = actors.get_mut(*entity) else {
            continue;
        };
        let Some(Fall::Pulled(g)) = planets.fall(at.translation) else {
            continue;
        };
        let up = -g.normalize();
        let was = Vec3::from(spec.up)
            .as_dvec3()
            .normalize_or(bevy::math::DVec3::Y);
        let Some(turn) = blockloom_core::planet::kernel::gravity::lean(was, up) else {
            continue;
        };
        if was.dot(up) < 1.0 - 1e-12 {
            at.rotation = (turn.as_quat() * at.rotation).normalize();
            controller::set_up(id, up.as_vec3().to_array());
        }
    }
}
