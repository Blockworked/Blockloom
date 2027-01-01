//! Drives the world camera for an actor with a PlayerCamera: look input,
//! orbit, wall avoidance, zoom, dead zones and smoothing. Core owns the
//! arithmetic (`blockloom_core::player_camera`); this supplies input, the
//! target's pose and a swept ball.

use crate::doorways3::{camera::RoomViews, map_point, rotate};
use crate::engine::Engine;
use crate::queries::QueryAccess;
use bevy::prelude::*;
use blockloom_core::components::{CameraAttach, CameraView};
use blockloom_core::physics::query::{self, QueryFilter, QueryRequest, QueryShape, TriggerPolicy};
use blockloom_core::player_camera::{PlayerCameraSpec, smooth};
use std::collections::HashMap;

/// The yaw (radians) a camera wants its actor's body turned to, by actor.
/// Rewritten every frame; the motor driver applies it. Then the way this
/// world's player walks, when that isn't the way the camera looks.
#[derive(Resource, Default)]
pub struct BodyFacing(pub HashMap<String, f32>, pub Option<f32>);

/// What the camera remembers between frames.
#[derive(Default)]
pub struct RigState {
    actor: String,
    owner: Option<Entity>,
    /// Degrees about up, independent of the body.
    yaw: f32,
    /// Look input and pitch limits live in the transported camera frame.
    frame: Quat,
    /// Where the target stood last frame, for its velocity.
    last: Option<Vec3>,
    ahead: [f32; 2],
    eye: Option<Vec3>,
}

impl RigState {
    // Smooth in the actor's room. Never blend positions across the gap between rooms.
    fn cross(
        &mut self,
        rooms: &RoomViews,
        entity: Option<Entity>,
        to: Vec3,
        rig: &mut CameraAttach,
        spec: Option<&PlayerCameraSpec>,
    ) {
        let Some(from) = self.last.replace(to) else {
            return;
        };
        if let Some(map) = entity.and_then(|e| rooms.turn(e)) {
            self.eye = self.eye.map(|eye| map_point(map, eye));
            self.frame = (crate::doorways3::as_pose(map).rotation * self.frame).normalize();
            return;
        }
        let Some(map) = rooms.geometry.transition(from, to) else {
            return;
        };
        if rooms.continuous() {
            // A teleport with no receipt cannot authorize a turn.
            self.eye = None;
            return;
        }
        self.eye = self.eye.map(|eye| map_point(map, eye));
        if let Some(spec) = spec
            && spec.look
            && rig.view != CameraView::Follow
        {
            let sign = if rig.view == CameraView::ThirdPerson {
                -1.
            } else {
                1.
            };
            let facing = Quat::from_euler(
                EulerRot::YXZ,
                self.yaw.to_radians(),
                sign * rig.pitch.to_radians(),
                0.,
            );
            let direction = rotate(map, facing * Vec3::NEG_Z);
            if direction.xz().length_squared() > 1e-8 {
                self.yaw = (-direction.x).atan2(-direction.z).to_degrees();
            }
            rig.pitch = spec.clamp_pitch(sign * direction.y.clamp(-1., 1.).asin().to_degrees());
        }
    }

    /// Turns the view about up, degrees, as look input would.
    pub fn face(&mut self, yaw: f32) {
        self.yaw = yaw;
    }

    /// The basis look input lives in on a planet: the walker's own, which
    /// came with walking, or for anyone else this camera's, carried along.
    pub fn upright(
        &self,
        actor: &str,
        target: &Transform,
        planets: &crate::planet::Planets,
    ) -> Option<Quat> {
        if let Some(tilt) = blockloom_core::physics::motor::tilt_of(actor) {
            return Some(Quat::from_array(tilt));
        }
        let up = planets.up(target.translation)?;
        let was = if self.actor == actor {
            self.frame
        } else {
            target.rotation
        };
        Some((Quat::from_rotation_arc((was * Vec3::Y).normalize(), up) * was).normalize())
    }

    fn start(&mut self, actor: &str, yaw: f32) {
        *self = Self {
            actor: actor.to_string(),
            yaw,
            ..Self::default()
        };
    }
}

fn yaw_of(target: &Transform) -> f32 {
    target.rotation.to_euler(EulerRot::YXZ).0.to_degrees()
}

/// Whether a camera with look input should take the pointer when a run
/// starts: the first-person and third-person presets read a locked mouse.
/// The actor a seat plays: the first, by id, whose player-driven motor or
/// player camera names that seat.
pub fn seat_actor(engine: &Engine, seat: u8) -> Option<String> {
    use blockloom_core::physics::motor::MotorOwner;
    let mut ids: Vec<&String> = engine
        .entities
        .keys()
        .filter(|id| {
            engine.actor(id).is_some_and(|actor| {
                let c = &actor.components;
                c.character_motor()
                    .is_some_and(|m| m.enabled && m.owner == MotorOwner::Player && m.player == seat)
                    || c.player_camera()
                        .is_some_and(|p| p.enabled && p.player == seat)
            })
        })
        .collect();
    ids.sort();
    ids.first().map(|id| id.to_string())
}

pub fn wants_lock(engine: &Engine) -> bool {
    engine.attached.any("PlayerCamera")
        && engine.project.actors.iter().any(|actor| {
            actor.components.contains("Camera")
                && actor
                    .components
                    .player_camera()
                    .is_some_and(|spec| spec.enabled && spec.look)
        })
}

/// How far a crouch has pulled the top of the controller down.
fn crouch_drop(engine: &Engine, actor: &str) -> f32 {
    let Some(standing) = engine
        .actor(actor)
        .and_then(|a| a.components.character_controller().map(|c| c.height))
    else {
        return 0.0;
    };
    blockloom_core::physics::controller::spec_of(actor)
        .map_or(0.0, |live| (standing - live.height).max(0.0))
}

/// The camera in a 2D project: dead zone, look-ahead and smoothing.
pub fn follow_2d(
    spec: &PlayerCameraSpec,
    state: &mut RigState,
    rig: &CameraAttach,
    target: &Transform,
    camera: &mut Transform,
    dt: f32,
    actor: &str,
) {
    if state.actor != actor {
        state.start(actor, 0.0);
    }
    let velocity = match state.last {
        Some(last) if dt > 0.0 => {
            let d = (target.translation - last) / dt;
            [d.x, d.y]
        }
        _ => [0.0; 2],
    };
    state.last = Some(target.translation);
    state.ahead = spec.lead(state.ahead, velocity, dt);
    let aim = [
        target.translation.x + rig.offset[0],
        target.translation.y + rig.offset[1],
    ];
    let at = spec.follow_2d(
        [camera.translation.x, camera.translation.y],
        aim,
        state.ahead,
        dt,
    );
    camera.translation.x = at[0];
    camera.translation.y = at[1];
}

/// The camera in a 3D project. With no PlayerCamera this is the Camera
/// component's own framing, unchanged.
#[allow(clippy::too_many_arguments)]
pub fn pose_3d(
    engine: &Engine,
    queries: &QueryAccess,
    rooms: Option<&RoomViews>,
    spec: Option<&PlayerCameraSpec>,
    state: &mut RigState,
    rig: &mut CameraAttach,
    target: &Transform,
    actor: &str,
    scroll: f32,
    dt: f32,
    camera: &mut Transform,
    facing: &mut BodyFacing,
    upright: Option<Quat>,
) {
    let offset = Vec3::from(rig.offset);
    // Both turn the frame that look input lives in: a doorway at once, a
    // planet bit by bit.
    let continuous = upright.is_some() || rooms.is_some_and(RoomViews::continuous);
    if spec.is_none() && !continuous {
        legacy_3d(engine, rig, target, offset, Quat::IDENTITY, camera);
        return;
    }
    let entity = engine.entities.get(actor).copied();
    if state.actor != actor || state.owner != entity {
        state.start(actor, yaw_of(target));
        state.owner = entity;
        if continuous {
            state.frame = upright
                .unwrap_or_else(|| Quat::from_rotation_arc(Vec3::Y, target.rotation * Vec3::Y));
            state.yaw = (state.frame.inverse() * target.rotation)
                .to_euler(EulerRot::YXZ)
                .0
                .to_degrees();
        }
    }
    if let Some(rooms) = rooms {
        state.cross(rooms, entity, target.translation, rig, spec);
    }
    if let Some(upright) = upright {
        state.frame = upright;
    }
    let live = engine.running && !engine.paused;
    if !engine.running {
        // The next run starts from where the body faces.
        state.actor.clear();
    }
    // Input goes to the settled body, even while drawing the pre-crossing segment.
    let settled_yaw = |look: Quat| {
        if !continuous || !live {
            return None;
        }
        let turn = entity
            .and_then(|e| rooms?.history.pending_turn(e))
            .map_or(Quat::IDENTITY, |map| {
                crate::doorways3::as_pose(map).rotation
            });
        // On a planet the walker's own basis came from walking, too.
        let base = upright
            .unwrap_or_else(|| Quat::from_rotation_arc(Vec3::Y, turn * state.frame * Vec3::Y));
        Some((base.inverse() * turn * look).to_euler(EulerRot::YXZ).0)
    };
    let Some(spec) = spec else {
        legacy_3d(engine, rig, target, offset, state.frame, camera);
        facing.1 = settled_yaw(camera.rotation);
        return;
    };
    if spec.look && live {
        let (mouse, stick) = blockloom_core::sense::read(|s| {
            let mouse = if s.mouse_locked {
                s.mouse_delta
            } else {
                [0.0; 2]
            };
            let axis = |name: &str| {
                let v = s.gamepad_axes.get(name).copied().unwrap_or(0.0);
                if v.abs() < 0.1 { 0.0 } else { v }
            };
            (mouse, [axis("rightstickx"), axis("rightsticky")])
        });
        let turn = spec.look_turn(mouse, stick, dt);
        let (yaw, pitch) = spec.turned(rig.view, state.yaw, rig.pitch, turn);
        state.yaw = yaw;
        rig.pitch = pitch;
    } else if !spec.look {
        state.yaw = (state.frame.inverse() * target.rotation)
            .to_euler(EulerRot::YXZ)
            .0
            .to_degrees();
    }
    if live {
        rig.distance = spec.zoomed(rig.distance, scroll);
    }
    let yaw = state.frame * Quat::from_rotation_y(state.yaw.to_radians());
    let drop = if rig.view == CameraView::FirstPerson && spec.eye_follows_stance {
        crouch_drop(engine, actor)
    } else {
        0.0
    };
    let pivot = target.translation + target.rotation * (offset - Vec3::Y * drop);
    let (eye, rotation) = match rig.view {
        CameraView::FirstPerson => (pivot, yaw * Quat::from_rotation_x(rig.pitch.to_radians())),
        CameraView::ThirdPerson => {
            let pitch = rig.pitch.to_radians();
            let heading = if spec.look { yaw } else { target.rotation };
            let back = heading * Vec3::new(0.0, pitch.sin(), pitch.cos());
            let wanted = rig.distance.max(0.01);
            let hit = spec
                .collision
                .then(|| {
                    queries.camera_scope(
                        engine.contact_ticks,
                        rooms.and_then(RoomViews::moving_geometry),
                        || first_contact(spec, actor, pivot, back, wanted),
                    )
                })
                .flatten();
            let distance = spec.clear_distance(wanted, hit);
            let eye = pivot + back * distance;
            let look = Transform::from_translation(eye).looking_at(pivot, state.frame * Vec3::Y);
            (eye, look.rotation)
        }
        CameraView::Follow => {
            let settings = &engine.project.world.camera;
            let boom = Vec3::from(settings.position) - Vec3::from(settings.look_at);
            let eye = target.translation + state.frame * boom;
            let look = Transform::from_translation(eye)
                .looking_at(target.translation, state.frame * Vec3::Y);
            (eye, look.rotation)
        }
    };
    facing.1 = settled_yaw(rotation);
    if rig.view == CameraView::FirstPerson && spec.turn_body && spec.look && live {
        facing.0.insert(
            actor.to_string(),
            facing.1.unwrap_or(state.yaw.to_radians()),
        );
    }
    // Smoothing trails the position; the view direction stays exact so
    // movement relative to it never lags the screen.
    let eye = match (state.eye, spec.smoothing > 0.0 && live) {
        (Some(last), true) => Vec3::new(
            smooth(last.x, eye.x, dt, spec.smoothing),
            smooth(last.y, eye.y, dt, spec.smoothing),
            smooth(last.z, eye.z, dt, spec.smoothing),
        ),
        _ => eye,
    };
    state.eye = Some(eye);
    camera.translation = eye;
    camera.rotation = rotation;
}

/// How far along `direction` from `pivot` a swept ball gets before touching
/// the world, ignoring the camera's own actor.
fn first_contact(
    spec: &PlayerCameraSpec,
    actor: &str,
    pivot: Vec3,
    direction: Vec3,
    wanted: f32,
) -> Option<f32> {
    let request = QueryRequest::Cast {
        shape: QueryShape::Ball {
            radius: spec.collision_radius.max(0.01),
        },
        from: pivot.to_array(),
        to: (pivot + direction * wanted).to_array(),
    };
    let filter = QueryFilter {
        triggers: TriggerPolicy::Ignore,
        exclude_actors: vec![actor.to_string()],
        ..QueryFilter::default()
    };
    let outcome = query::dispatch(&request, &filter, 1);
    if outcome.error.is_some() {
        return None;
    }
    outcome.hits.first().map(|hit| hit.distance)
}

/// What the Camera component alone does: the rig's own framing.
fn legacy_3d(
    engine: &Engine,
    rig: &CameraAttach,
    target: &Transform,
    offset: Vec3,
    frame: Quat,
    camera: &mut Transform,
) {
    // The offset is in the actor's own frame, so an eye stays on its head
    // however the actor is turned.
    let pivot = target.translation + target.rotation * offset;
    match rig.view {
        CameraView::FirstPerson => {
            camera.translation = pivot;
            // Yaw from the body, pitch from the rig: the FPS composition,
            // where turning the body never weakens looking up and down.
            camera.rotation = target.rotation * Quat::from_rotation_x(rig.pitch.to_radians());
        }
        CameraView::ThirdPerson => {
            let pitch = rig.pitch.to_radians();
            let back = -crate::world::forward_of(target, blockloom_core::scene::Mode::ThreeD)
                * rig.distance
                * pitch.cos();
            camera.translation = pivot + back + frame * Vec3::Y * rig.distance * pitch.sin();
            camera.look_at(pivot, frame * Vec3::Y);
        }
        CameraView::Follow => {
            let settings = &engine.project.world.camera;
            let boom = Vec3::from(settings.position) - Vec3::from(settings.look_at);
            camera.translation = target.translation + frame * boom;
            camera.look_at(target.translation, frame * Vec3::Y);
        }
    }
}
