//! Going over from one body's scene to another's in full flight.
//!
//! Each scene stands still on its own body, and the two go past each other.
//! Whoever comes along (actors with `Persist`) is put where they are in the
//! star system at one moment, turned and as fast as they go there, as the
//! other ground sees it. Nothing of this knows of a ship: blocks say when.

use super::{Planets, frame_of};
use crate::bridge;
use crate::engine::{ActorId, Engine, PendingEffects, PhysicsPose};
use crate::simulation::SimStep;
use crate::verbs::calls;
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_core::celestial::sense::Crossing;
use blockloom_core::physics::controller;
use blockloom_core::planet::kernel::place::Frame;
use blockloom_core::planet::{Stands, find, in_scene};
use blockloom_protocol::RuntimeMessage;
use std::collections::HashMap;

/// Somebody is on the way to another scene.
pub struct Handover {
    /// The scene, the body it stands on and where that is in it.
    scene: String,
    body: String,
    frame: Frame,
    /// Everybody as the other scene will have them, as of the last step.
    pub poses: HashMap<String, Carried>,
    /// Fixed steps the new scene has stood without their bodies.
    waited: u32,
}

/// Fixed steps to wait for physics to have everybody's body.
const BODIES_WITHIN: u32 = 30;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Carried {
    pub at: Vec3,
    pub turn: Quat,
    /// Along and round, for what physics moves.
    pub speed: Option<(Vec3, Vec3)>,
}

impl Handover {
    /// Where an actor comes out, in the new scene's document.
    pub fn place(&self, id: &str, actor: &mut blockloom_core::project::Actor) {
        if let Some(there) = self.poses.get(id) {
            let place = actor.components.placement_mut();
            place.position = there.at.to_array();
            let (x, y, z) = there.turn.to_euler(EulerRot::XYZ);
            place.rotation = [x, y, z].map(f32::to_degrees);
        }
    }
}

pub(super) fn register(app: &mut App) {
    let tells = |engine: NonSend<Engine>| engine.authority;
    app.add_systems(
        FixedUpdate,
        (
            land.in_set(SimStep::Timestep).run_if(tells),
            ask.after(SimStep::Verbs)
                .before(SimStep::Lifetimes)
                .in_set(crate::world::SimulationSet)
                .run_if(tells),
        ),
    )
    .add_systems(
        FixedPostUpdate,
        follow.after(crate::dim3::record_poses).run_if(tells),
    );
}

fn ask(planets: Res<Planets>, mut engine: NonSendMut<Engine>, mut effects: ResMut<PendingEffects>) {
    let asked: Vec<(String, String)> = (calls(&effects, "system_cross"))
        .map(|(actor, args)| {
            let scene = args.first().and_then(|a| a.as_str()).unwrap_or_default();
            (actor.to_string(), scene.to_string())
        })
        .collect();
    for (actor, wanted) in asked {
        if engine.crossing.is_some() || !engine.running {
            continue;
        }
        let begun = begin(&planets, &engine, &wanted);
        match begun {
            Ok(over) => {
                let mut errors = Vec::new();
                crate::world::request_scene_switch(
                    &mut engine,
                    &actor,
                    &wanted,
                    "none",
                    &mut errors,
                );
                let on_its_way = engine
                    .pending_scene
                    .as_ref()
                    .is_some_and(|(pending, _, _)| {
                        crate::world::resolve_scene(&engine, pending).as_deref()
                            == Some(&over.scene)
                    });
                effects.0.extend(errors);
                if on_its_way {
                    engine.crossing = Some(over);
                }
            }
            Err(message) => bridge::send(&RuntimeMessage::Error { actor, message }),
        }
    }
}

fn begin(planets: &Planets, engine: &Engine, wanted: &str) -> Result<Handover, String> {
    let project = &engine.project;
    let scene = crate::world::resolve_scene(engine, wanted)
        .ok_or_else(|| format!("there's no scene named \"{}\"", wanted.trim()))?;
    if scene == project.active_scene {
        return Err("This is that scene already: fly on in another one".into());
    }
    let Some(now) = planets
        .system
        .as_ref()
        .filter(|_| planets.sky.trouble().is_empty())
    else {
        return Err(
            "Flying on needs a star system that says where both planets are: turn one on in the Star system panel"
                .into(),
        );
    };
    if now.pace.speed != 1 || now.pace.paused || !now.pace.stopped.is_empty() {
        return Err(
            "The star system goes at another pace than the ship: run it 1 times as fast before flying on"
                .into(),
        );
    }
    let target = project.scene(&scene).ok_or("That scene is gone")?;
    let (actor, spec) = (in_scene(target))
        .find(|(_, p)| p.stands == Stands::Here)
        .ok_or_else(|| {
            format!(
                "{} stands on no planet: put one in it from the Planets panel",
                target.name
            )
        })?;
    let planet = find(project, &spec.body).ok_or("Its planet isn't in the project")?;
    let over = Handover {
        scene,
        body: spec.body.clone(),
        frame: frame_of(actor, planet.radius),
        poses: HashMap::new(),
        waited: 0,
    };
    (planets.crossing(&over.body, over.frame))
        .ok_or("Both scenes stand on the same body: switch the scene instead")?;
    Ok(over)
}

/// Keeps what the other scene will have in step with this one until it is
/// there.
fn follow(
    planets: Res<Planets>,
    mut engine: NonSendMut<Engine>,
    actors: Query<(
        &ActorId,
        &Transform,
        Option<&rp::Velocity>,
        Option<&rp::RigidBody>,
    )>,
) {
    if engine.pending_scene.is_none() || !engine.running {
        return;
    }
    let Some(over) = &engine.crossing else { return };
    let Some(crossing) = planets.crossing(&over.body, over.frame) else {
        return;
    };
    let keep = crate::world::collect_survivors(&engine);
    let poses = (actors.iter())
        .filter(|(id, ..)| keep.contains(&id.0))
        .map(|(id, at, speed, body)| {
            let loose = speed.filter(|_| body == Some(&rp::RigidBody::Dynamic));
            (id.0.clone(), carried(&crossing, at, loose))
        })
        .collect();
    if let Some(over) = &mut engine.crossing {
        over.poses = poses;
    }
}

fn carried(crossing: &Crossing, at: &Transform, speed: Option<&rp::Velocity>) -> Carried {
    let point = at.translation.as_dvec3();
    Carried {
        at: crossing.point(point).as_vec3(),
        turn: (crossing.turn * at.rotation.as_dquat())
            .normalize()
            .as_quat(),
        speed: speed.map(|v| {
            (
                crossing.speed(point, v.linear.as_dvec3()).as_vec3(),
                crossing.spin(v.angular.as_dvec3()).as_vec3(),
            )
        }),
    }
}

/// Gives everybody who came over their speed, once the new scene has them.
fn land(
    planets: Res<Planets>,
    mut engine: NonSendMut<Engine>,
    mut actors: Query<(
        &mut Transform,
        Option<&mut rp::Velocity>,
        Option<&mut PhysicsPose>,
    )>,
) {
    let waits = engine.pending_scene.is_some() || engine.rebuild;
    if engine.crossing.is_none() || waits && engine.running {
        return;
    }
    let Some(mut over) = engine.crossing.take() else {
        return;
    };
    // A speed has nowhere to go until there is a body.
    let missing = (over.poses.iter()).any(|(id, there)| {
        let entity = engine.entities.get(id);
        there.speed.is_some()
            && entity.is_some_and(|e| actors.get(*e).is_ok_and(|(_, speed, _)| speed.is_none()))
    });
    if missing && over.waited < BODIES_WITHIN {
        over.waited += 1;
        engine.crossing = Some(over);
        return;
    }
    if engine.project.active_scene != over.scene {
        return;
    }
    for (id, there) in &over.poses {
        let Some(entity) = engine.entities.get(id) else {
            continue;
        };
        let Ok((mut at, speed, pose)) = actors.get_mut(*entity) else {
            continue;
        };
        (at.translation, at.rotation) = (there.at, there.turn);
        if let Some(mut pose) = pose {
            pose.0 = *at;
        }
        if let (Some(mut speed), Some((linear, angular))) = (speed, there.speed) {
            (speed.linear, speed.angular) = (linear, angular);
        }
        // Who walks leans as the new ground wants it already.
        if controller::spec_of(id).is_some()
            && let Some(up) = planets.up(there.at)
        {
            controller::set_up(id, up.to_array());
        }
    }
}
