//! Host-owned player seats on plugin members.
//!
//! VOXEL owns seat definitions, lease generations, sequenced input and joint
//! motor targets. This module keeps the seated actor's controller out of
//! physics, follows the committed member pose, and leaves through a swept
//! clear exit on dismount or seat loss.

use bevy::prelude::*;
use bevy_rapier3d::prelude::PhysicsSet;
use blockloom_core::physics::controller::{CharacterControllerSpec, ControllerProperty};
use blockloom_core::physics::query::{QueryFilter, QueryRequest, QueryShape, TriggerPolicy};
use blockloom_core::scene::Mode;
use blockloom_plugin_api::pilot::{PilotAction, PilotEffect};
use blockloom_protocol::RuntimeMessage;

use crate::bridge;
use crate::engine::Engine;
use crate::physics_install::PhysicsLayers;
use crate::plugin_meshes::PluginMeshes;
use crate::plugins::PilotOp;
use crate::queries::PhysicsAccess;

#[derive(Clone, Debug)]
struct ActivePilot {
    plugin: String,
    body: String,
    seat: String,
    actor: String,
    actor_entity: Entity,
    lease: u64,
    incarnation: u64,
    anchor: [f32; 3],
    exit: [f32; 3],
    restore_enabled: bool,
    last_body_position: Vec3,
    last_body_rotation: Quat,
}

/// The single host-owned player currently seated on a plugin member.
#[derive(Resource, Default)]
pub struct PluginPilots {
    active: Option<ActivePilot>,
}

impl PluginPilots {
    #[allow(dead_code)]
    pub fn active_actor(&self) -> Option<&str> {
        self.active.as_ref().map(|active| active.actor.as_str())
    }
}

fn report_error(message: String) {
    bridge::send(&RuntimeMessage::Error {
        actor: String::new(),
        message,
    });
}

fn tilt(up: [f32; 3]) -> Quat {
    let up = Vec3::from(up);
    if up.length_squared() < 1e-8 {
        Quat::IDENTITY
    } else {
        Quat::from_rotation_arc(Vec3::Y, up.normalize())
    }
}

fn capsule_shape(spec: &CharacterControllerSpec, mode: Mode) -> QueryShape {
    QueryShape::Capsule {
        radius: spec.radius,
        half_height: spec.half_segment(),
        rotation: tilt(spec.up_unit(mode)).to_array(),
    }
}

struct Obstruction {
    actor: String,
    collider: String,
}

fn cast_blocking(
    queries: &PhysicsAccess,
    tick: u64,
    actor: &str,
    spec: &CharacterControllerSpec,
    mode: Mode,
    from: Vec3,
    to: Vec3,
) -> Result<Option<Obstruction>, String> {
    let request = QueryRequest::Cast {
        shape: capsule_shape(spec, mode),
        from: from.to_array(),
        to: to.to_array(),
    };
    let filter = QueryFilter {
        as_actor: Some(actor.to_string()),
        triggers: TriggerPolicy::Ignore,
        ..QueryFilter::default()
    };
    let outcome = queries.scope(tick, || {
        blockloom_core::physics::query::dispatch(&request, &filter, 4)
    });
    if let Some(why) = outcome.error {
        return Err(why);
    }
    Ok(outcome.hits.first().map(|hit| Obstruction {
        actor: hit.actor.clone(),
        collider: hit.collider.to_string(),
    }))
}

fn clear_controller_and_motor(actor: &str, mode: Mode) -> Result<bool, String> {
    let was = blockloom_core::physics::controller::spec_of(actor)
        .ok_or_else(|| {
            "A pilot seat needs a CharacterController on its player: add one to the actor"
                .to_string()
        })?
        .enabled;
    let _ = blockloom_core::physics::motor::run_op(actor, "stop", [0.0; 3]);
    blockloom_core::physics::controller::set_property(
        actor,
        ControllerProperty::Enabled,
        0.0,
        mode,
    )?;
    Ok(was)
}

fn restore_controller(pilot: &ActivePilot, mode: Mode) {
    let _ = blockloom_core::physics::controller::set_property(
        &pilot.actor,
        ControllerProperty::Enabled,
        f64::from(pilot.restore_enabled as u8),
        mode,
    );
    let _ = blockloom_core::physics::motor::run_op(&pilot.actor, "stop", [0.0; 3]);
}

fn read_body_pose(transforms: &mut Query<&mut Transform>, entity: Entity) -> Option<(Vec3, Quat)> {
    let pose = transforms.get_mut(entity).ok()?;
    Some((pose.translation, pose.rotation.normalize()))
}

/// Applies queued mount/dismount/eject requests at the fixed control boundary
/// before motors and the character controller move.
#[allow(clippy::too_many_arguments)]
pub fn apply_ops(
    mut engine: NonSendMut<Engine>,
    mut pilots: ResMut<PluginPilots>,
    meshes: Res<PluginMeshes>,
    layers: Option<Res<PhysicsLayers>>,
    queries: PhysicsAccess,
    mut transforms: Query<&mut Transform>,
) {
    let mode = layers
        .as_ref()
        .and_then(|layers| layers.mode)
        .unwrap_or(Mode::ThreeD);
    let tick = engine.contact_ticks;
    let queued = std::mem::take(&mut engine.plugins.pilots);

    for op in queued {
        match op {
            PilotOp::Clear => {
                if let Some(active) = pilots.active.take() {
                    restore_controller(&active, mode);
                }
            }
            PilotOp::Apply { plugin, effect } => match effect.action {
                PilotAction::Mount => {
                    match mount(
                        &plugin,
                        &effect,
                        &engine,
                        &mut pilots,
                        &meshes,
                        &mut transforms,
                        mode,
                    ) {
                        Ok(()) => {}
                        Err(message) => report_error(message),
                    }
                }
                PilotAction::Dismount => {
                    if let Err(message) = leave(
                        &plugin,
                        &effect,
                        &mut pilots,
                        &meshes,
                        &queries,
                        &mut transforms,
                        tick,
                        mode,
                        false,
                    ) {
                        report_error(message);
                    }
                }
                PilotAction::Eject => {
                    if let Err(message) = leave(
                        &plugin,
                        &effect,
                        &mut pilots,
                        &meshes,
                        &queries,
                        &mut transforms,
                        tick,
                        mode,
                        true,
                    ) {
                        report_error(message);
                    }
                }
            },
        }
    }

    // A member removed without a plugin Eject still cannot keep carrying a
    // player: release the controller and fall back to a swept clear exit.
    let actor_gone = pilots
        .active
        .as_ref()
        .is_some_and(|active| !transforms.contains(active.actor_entity));
    if actor_gone {
        pilots.active = None;
        return;
    }
    let lost = pilots.active.as_ref().is_some_and(|active| {
        let Some(member) = meshes
            .members
            .get(&(active.plugin.clone(), active.body.clone()))
        else {
            return true;
        };
        member.incarnation != active.incarnation || !transforms.contains(member.entity)
    });
    if lost {
        let Some(active) = pilots.active.clone() else {
            return;
        };
        let effect = PilotEffect {
            action: PilotAction::Eject,
            body: active.body.clone(),
            incarnation: active.incarnation,
            seat: active.seat.clone(),
            actor: active.actor.clone(),
            lease: active.lease,
            anchor: active.anchor,
            exit: active.exit,
        };
        if let Err(message) = leave(
            &active.plugin,
            &effect,
            &mut pilots,
            &meshes,
            &queries,
            &mut transforms,
            tick,
            mode,
            true,
        ) {
            report_error(message);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn mount(
    plugin: &str,
    effect: &PilotEffect,
    engine: &Engine,
    pilots: &mut PluginPilots,
    meshes: &PluginMeshes,
    transforms: &mut Query<&mut Transform>,
    mode: Mode,
) -> Result<(), String> {
    if pilots.active.is_some() {
        return Err(
            "A player is already seated on a pilot seat: dismount them before mounting another"
                .to_string(),
        );
    }
    if effect.incarnation == 0 {
        return Err("A pilot mount needs a member incarnation: use assembly_mount".to_string());
    }
    if engine.clones.contains_key(&effect.actor) {
        return Err(format!(
            "Pilot actor {} is a clone: seat the host-owned player",
            effect.actor
        ));
    }
    let Some(member) = meshes
        .members
        .get(&(plugin.to_string(), effect.body.clone()))
        .filter(|member| member.incarnation == effect.incarnation)
    else {
        return Err(format!(
            "{}: pilot member {} is not at incarnation {}: mount the current member or remount",
            plugin, effect.body, effect.incarnation
        ));
    };
    let body_translation_rotation = read_body_pose(transforms, member.entity).ok_or_else(|| {
        format!(
            "{}: pilot member {} has no transform: rebuild the member first",
            plugin, effect.body
        )
    })?;
    let (body_translation, body_rotation) = body_translation_rotation;
    let actor = &effect.actor;
    let actor_entity = engine.entities.get(actor).copied().ok_or_else(|| {
        format!("Pilot actor {actor} is not in this world: spawn it before seating them")
    })?;
    if !blockloom_core::physics::controller::has(actor) {
        return Err(format!(
            "Pilot actor {actor} has no CharacterController: add one before seating them"
        ));
    }
    if !transforms.contains(actor_entity) {
        return Err(format!(
            "Pilot actor {actor} has no transform in this world: spawn it before seating them"
        ));
    }
    let restore_enabled = clear_controller_and_motor(actor, mode)?;
    let seated = body_translation + body_rotation * Vec3::from(effect.anchor);
    if let Ok(mut pose) = transforms.get_mut(actor_entity) {
        pose.translation = seated;
        pose.rotation = body_rotation;
    }
    pilots.active = Some(ActivePilot {
        plugin: plugin.to_string(),
        body: effect.body.clone(),
        seat: effect.seat.clone(),
        actor: actor.clone(),
        actor_entity,
        lease: effect.lease,
        incarnation: effect.incarnation,
        anchor: effect.anchor,
        exit: effect.exit,
        restore_enabled,
        last_body_position: body_translation,
        last_body_rotation: body_rotation,
    });
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn leave(
    plugin: &str,
    effect: &PilotEffect,
    pilots: &mut PluginPilots,
    meshes: &PluginMeshes,
    queries: &PhysicsAccess,
    transforms: &mut Query<&mut Transform>,
    tick: u64,
    mode: Mode,
    forced: bool,
) -> Result<(), String> {
    let Some(active) = pilots.active.clone() else {
        return Err("No pilot is seated: mount a seat first".to_string());
    };
    if active.plugin != plugin
        || active.body != effect.body
        || active.seat != effect.seat
        || active.actor != effect.actor
        || (!forced && active.lease != effect.lease)
    {
        return Err(format!(
            "Stale pilot seat {plugin}/{} {} for {}: use the current lease or remount",
            effect.body, effect.seat, effect.actor
        ));
    }
    let body_pose = meshes
        .members
        .get(&(plugin.to_string(), active.body.clone()))
        .filter(|member| member.incarnation == active.incarnation)
        .and_then(|member| read_body_pose(transforms, member.entity))
        .unwrap_or((active.last_body_position, active.last_body_rotation));
    let (body_translation, body_rotation) = body_pose;
    let spec = blockloom_core::physics::controller::spec_of(&active.actor).unwrap_or_default();
    let center_offset = body_rotation * Vec3::from(spec.center);
    let from_origin = body_translation + body_rotation * Vec3::from(active.anchor);
    let from = from_origin + center_offset;
    let base = Vec3::from(active.anchor) + Vec3::from(active.exit);
    let mut offsets = vec![base];
    if forced {
        let up = body_rotation * Vec3::Y;
        offsets.push(base + up * 1.0);
        offsets.push(base + up * 2.0);
        offsets.push(Vec3::from(active.anchor) + up * 1.5);
        offsets.push(Vec3::from(active.anchor) + up * 2.5);
    }
    let mut chosen = None;
    let mut last_block = None;
    for offset in offsets {
        let to_origin = body_translation + body_rotation * offset;
        let to = to_origin + center_offset;
        match cast_blocking(queries, tick, &active.actor, &spec, mode, from, to) {
            Ok(None) => {
                chosen = Some(to_origin);
                break;
            }
            Ok(Some(hit)) => {
                last_block = Some((hit.actor, hit.collider, to_origin));
            }
            Err(why) => {
                if forced {
                    last_block = Some((why, String::new(), to_origin));
                    continue;
                }
                return Err(format!(
                    "Pilot exit could not be swept: {why}; move clear and try again"
                ));
            }
        }
    }
    let describe = |last: Option<(String, String, Vec3)>| {
        last.map(|(actor, collider, _)| {
            if collider.is_empty() {
                actor
            } else {
                format!("{actor} ({collider})")
            }
        })
        .unwrap_or_else(|| "geometry".to_string())
    };
    let Some(to) = chosen else {
        if forced {
            // No clear exit: keep the actor in the last valid seat pose and
            // give the normal controller back rather than clipping anywhere.
            if let Some(active) = pilots.active.take() {
                restore_controller(&active, mode);
            }
            return Err(format!(
                "Pilot seat was lost but no clear exit was found near {}: move clear before seating again",
                describe(last_block)
            ));
        }
        return Err(format!(
            "Pilot exit is blocked by {}: move clear or choose another seat",
            describe(last_block)
        ));
    };
    if let Ok(mut pose) = transforms.get_mut(active.actor_entity) {
        pose.translation = to;
        pose.rotation = body_rotation;
    }
    if let Some(active) = pilots.active.take() {
        restore_controller(&active, mode);
    }
    Ok(())
}

/// Keeps the seated actor on the member's committed pose after solver writeback.
pub fn follow(
    mut pilots: ResMut<PluginPilots>,
    meshes: Res<PluginMeshes>,
    mut transforms: Query<&mut Transform>,
) {
    let Some(active) = pilots.active.as_mut() else {
        return;
    };
    let Some(member) = meshes
        .members
        .get(&(active.plugin.clone(), active.body.clone()))
        .filter(|member| member.incarnation == active.incarnation)
    else {
        return;
    };
    let Some((body_position, body_rotation)) = read_body_pose(&mut transforms, member.entity)
    else {
        return;
    };
    active.last_body_position = body_position;
    active.last_body_rotation = body_rotation;
    let position = body_position + body_rotation * Vec3::from(active.anchor);
    if let Ok(mut pose) = transforms.get_mut(active.actor_entity) {
        pose.translation = position;
        pose.rotation = body_rotation;
    }
}

/// Registers the follow system after Rapier writeback and before pose recording.
pub fn register(app: &mut App) {
    app.add_systems(
        FixedPostUpdate,
        follow
            .after(PhysicsSet::Writeback)
            .before(crate::dim3::record_poses),
    );
}
