//! Stands the player's space in the world as the actor they play, and reads
//! the sticks that turn and teleport them. Their own steps and turns show at
//! once; what the game does to them comes from the simulation (`vr_player`).

use super::PlayerSpace;
use crate::engine::{ActorId, Engine, PendingEffects};
use crate::grab::HeldNow;
use crate::player_camera::BodyFacing;
use crate::queries::QueryAccess;
use crate::vr_player::{self, OwnSeat, VrStands, VrTrack, calls_of};
use bevy::math::Affine3A;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use blockloom_core::physics::query::{self, QueryFilter, QueryRequest, TriggerPolicy};
use blockloom_core::vr_player::{Aim, Aimer, Arc, Steer, Teleport, TurnMode, Turner, VrPlayerSpec};

/// A head that moves further than this in one frame was lost and found
/// again, or its room was recentred: nobody walked.
const LEAP: f32 = 0.5;

/// How the player stands in the actor they play.
#[derive(Resource, Default)]
pub struct Standing {
    /// The actor, while there is one. Without, the game's camera is their seat.
    pub actor: Option<String>,
    /// How their space is turned.
    yaw: f32,
    head: Option<Vec3>,
    /// How high a seated head is when it sits up, in their space.
    sat: f32,
    turner: Turner,
    aimer: Aimer,
    seated: bool,
    origin: Vec3,
    /// Where the body is drawn, under them.
    body: Vec3,
    /// How much of the view the vignette takes, 0 to 1.
    pub edge: f32,
    /// How dark the whole view is, 0 to 1.
    pub cover: f32,
    /// A teleport's blink, which clears by itself.
    blink: f32,
    aim: Option<Aim>,
    /// The curve they aim along.
    pub arc: Option<Arc>,
}

impl Standing {
    /// Turns the player on the spot, in radians to the left.
    fn turn(&mut self, by: f32) {
        self.yaw = (self.yaw + by).rem_euclid(std::f32::consts::TAU);
    }
}

pub fn yaw_of(rotation: Quat) -> f32 {
    super::level(&Transform::from_rotation(rotation))
        .rotation
        .to_euler(EulerRot::YXZ)
        .0
}

/// Runs in `PostUpdate`, once `PlayerSpace` has this frame's head.
pub fn register(app: &mut App) {
    app.init_resource::<Standing>()
        .init_resource::<VrTrack>()
        .add_systems(
            FixedUpdate,
            apply_verbs
                .after(crate::world::apply_common)
                .before(crate::world::clear_effects)
                .run_if(resource_exists::<PlayerSpace>)
                .in_set(crate::world::SimulationSet),
        )
        // A world with a server gets these with its ticks.
        .add_systems(
            FixedPostUpdate,
            (
                (|now: Res<VrStands>, mut track: ResMut<VrTrack>| {
                    if let Some(own) = now.0.get(&0) {
                        track.push(*own);
                    }
                })
                .run_if(crate::simulation::is_authority),
                |mut track: ResMut<VrTrack>| track.settle(),
            )
                .chain()
                .after(crate::dim3::record_poses),
        );
}

fn apply_verbs(
    effects: Res<PendingEffects>,
    own: Res<OwnSeat>,
    mut standing: ResMut<Standing>,
    mut player: ResMut<PlayerSpace>,
) {
    if standing.actor.is_none() {
        return;
    }
    for args in calls_of(&effects, "vr_turn", own.0) {
        let degrees = args.first().and_then(|a| a.as_f64()).unwrap_or(0.0) as f32;
        standing.turn(degrees.to_radians());
        player.jumps = player.jumps.wrapping_add(1);
    }
    if calls_of(&effects, "vr_recenter", own.0).next().is_some() {
        standing.sat = player.head.translation.y;
    }
    // Where to is the simulation's to say.
    if vr_player::aim_by_verbs(&effects, own.0, &mut standing.aim) {
        standing.aim = None;
    }
}

/// How high the player's floor is in their space, and what their eyes start
/// at over the actor's.
fn floor(spec: &VrPlayerSpec, floor: Option<f32>, sat: f32) -> f32 {
    if spec.seated {
        sat - spec.eye_height
    } else {
        // A headset that knows no floor starts at the eyes of someone standing.
        floor.unwrap_or(-spec.eye_height)
    }
}

/// The player's space, for a head that is `over` a spot in the world and
/// turned `yaw`.
fn space(head: Vec3, over: Vec2, ground: f32, floor: f32, yaw: f32) -> Transform {
    let turn = Quat::from_rotation_y(yaw);
    let offset = turn * head;
    Transform::from_xyz(over.x - offset.x, ground - floor, over.y - offset.z).with_rotation(turn)
}

#[allow(clippy::too_many_arguments)]
pub fn step(
    engine: NonSend<Engine>,
    time: Res<Time<Real>>,
    fixed: Res<Time<Fixed>>,
    queries: QueryAccess,
    held: Res<HeldNow>,
    own: Res<OwnSeat>,
    mut track: ResMut<VrTrack>,
    mut standing: ResMut<Standing>,
    mut player: ResMut<PlayerSpace>,
    mut facing: ResMut<BodyFacing>,
) {
    let dt = time.delta_secs();
    let rate = 1.0 / fixed.timestep().as_secs_f64();
    let shown = track.play(f64::from(dt) * rate, f64::from(dt));
    let playing = engine
        .running
        .then(|| vr_player::player_of(&engine, own.0))
        .flatten();
    let (Some(shown), Some((actor, play))) = (shown, playing) else {
        if standing.actor.is_some() {
            *standing = Standing::default();
        }
        player.height = 0.0;
        player.origin = None;
        return;
    };
    let (spec, sticks) = (play.player, play.sticks);
    let head = player.head;
    let started = shown.fresh || standing.actor.as_deref() != Some(actor.as_str());
    if started {
        *standing = Standing {
            // Their first look is the way the actor faces.
            yaw: shown.yaw - yaw_of(head.rotation),
            sat: standing.sat,
            seated: spec.seated,
            origin: shown.origin,
            actor: Some(actor.clone()),
            ..default()
        };
    }

    // Their own steps.
    if let Some(last) = standing.head.replace(head.translation) {
        let moved = Quat::from_rotation_y(standing.yaw) * (head.translation - last);
        if moved.length() < LEAP {
            player.walked[0] += moved.x;
            player.walked[1] += moved.z;
        } else {
            player.jumps = player.jumps.wrapping_add(1);
        }
    }

    // The sticks, if the game wants them.
    let mut smooth = false;
    if let Some(sticks) = sticks.filter(|_| !engine.paused) {
        let (stick, hand) = vr_player::free_stick(&player.sense(), &sticks);
        let asked = if sticks.teleport {
            standing.aimer.step(stick)
        } else {
            Teleport::Rest
        };
        match asked {
            Teleport::Aim => {
                standing.aim = Some(Aim {
                    hand,
                    reach: sticks.teleport_range,
                });
            }
            Teleport::Go | Teleport::Off => standing.aim = None,
            Teleport::Rest => {
                let by = standing.turner.step(&sticks, stick, dt);
                if by != 0.0 {
                    standing.turn(by);
                    // A smooth turn sweeps the hands at a speed they really have.
                    smooth = sticks.turn == TurnMode::Smooth;
                    if !smooth {
                        player.jumps = player.jumps.wrapping_add(1);
                    }
                }
            }
        }
    }
    if standing.seated != spec.seated {
        standing.seated = spec.seated;
        player.jumps = player.jumps.wrapping_add(1);
    }
    if shown.jumped || started {
        standing.blink = 1.0;
    }

    // Their space, with the head over where they have walked to.
    let over = Vec2::new(
        shown.origin.x + player.walked[0],
        shown.origin.z + player.walked[1],
    );
    let low = floor(&spec, player.floor, standing.sat);
    player.root = space(head.translation, over, shown.origin.y, low, standing.yaw);
    player.height = if spec.seated {
        0.0
    } else {
        (head.translation.y - low).max(0.0)
    };
    player.origin = Some(shown.origin);
    standing.body = shown.body;
    let eyes = player.root * head;

    // The body faces where they look, and walks where they steer.
    let look = yaw_of(eyes.rotation);
    facing.0.clear();
    facing.0.insert(actor.clone(), look);
    facing.1 = Some(match sticks.map(|sticks| sticks.steer) {
        Some(Steer::Hand) if player.left.tracked => {
            yaw_of(player.root.rotation * player.left.aim.rotation)
        }
        _ => look,
    });

    // Comfort: what the game does to them that their own ears don't feel.
    let speed = if shown.jumped || started {
        0.0
    } else {
        (shown.origin - standing.origin).length() / dt.max(1e-4)
    };
    standing.origin = shown.origin;
    let wanted = spec.vignette / 100.0 * if smooth { 1.0 } else { speed.min(1.0) };
    let ease =
        |from: f32, to: f32, seconds: f32| from + (to - from) * (1.0 - (-dt / seconds).exp());
    standing.edge = ease(
        standing.edge,
        wanted,
        if wanted > standing.edge { 0.08 } else { 0.2 },
    );
    let blocked = walled(&engine, &queries, &actor, shown.body, eyes.translation);
    standing.blink = (standing.blink - dt / 0.2).max(0.0);
    standing.cover = ease(standing.cover, blocked, 0.05).max(standing.blink);

    standing.arc = standing.aim.map(|aim| {
        let from = (actor.as_str(), shown.body);
        vr_player::aim(&engine, &queries, from, &player.sense(), &held, &aim)
    });
}

/// How much the view goes dark for a head pushed through a wall: 0 outside,
/// 1 from ten centimetres in.
fn walled(engine: &Engine, queries: &QueryAccess, actor: &str, body: Vec3, eyes: Vec3) -> f32 {
    let filter = QueryFilter {
        triggers: TriggerPolicy::Ignore,
        ..QueryFilter::as_actor(actor)
    };
    let request = QueryRequest::Ray {
        from: body.to_array(),
        to: eyes.to_array(),
        all: true,
    };
    let hits = queries.scope(engine.contact_ticks, || {
        query::dispatch(&request, &filter, 8).hits
    });
    // Something held up to the face isn't a wall.
    hits.iter()
        .find(|hit| {
            engine
                .actor(&hit.actor)
                .is_none_or(|a| a.components.grabbable().is_none())
        })
        .map_or(0.0, |hit| {
            ((body.distance(eyes) - hit.distance) / 0.1).clamp(0.0, 1.0)
        })
}

/// Draws the body the player is in under them, on the clock they are drawn on.
pub fn wear(
    engine: NonSend<Engine>,
    standing: Res<Standing>,
    mut bodies: Query<&mut Transform, With<ActorId>>,
) {
    let Some(actor) = &standing.actor else {
        return;
    };
    if let Some(&entity) = engine.entities.get(actor)
        && let Ok(mut at) = bodies.get_mut(entity)
        && at.translation != standing.body
    {
        let by = Affine3A::from_translation(standing.body - at.translation);
        at.translation = standing.body;
        let moved = HashMap::from_iter([(actor.as_str(), by)]);
        super::held::bring(&engine, &moved, &mut bodies);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_and_leaning_keep_the_head_over_its_own_steps() {
        let head = Vec3::new(0.4, 1.7, -0.3);
        for yaw in [0.0, 1.0, -2.5] {
            let root = space(head, Vec2::new(5.0, 6.0), 2.0, 0.0, yaw);
            let at = root * head;
            assert!(at.abs_diff_eq(Vec3::new(5.0, 3.7, 6.0), 1e-5), "{at}");
            assert!(root.up().abs_diff_eq(Vec3::Y, 1e-6));
        }
    }

    #[test]
    fn a_seated_players_eyes_are_at_the_eye_height() {
        let spec = VrPlayerSpec {
            seated: true,
            eye_height: 1.6,
            ..default()
        };
        // Sat up at 10 cm over where the headset started, and leaning down 20.
        let low = floor(&spec, Some(-1.1), 0.1);
        let at =
            space(Vec3::new(0.0, -0.1, 0.0), Vec2::ZERO, 3.0, low, 0.0) * Vec3::new(0.0, -0.1, 0.0);
        assert!((at.y - (3.0 + 1.4)).abs() < 1e-5, "{at}");
        // Standing, the real floor is the actor's.
        let spec = VrPlayerSpec::default();
        assert_eq!(floor(&spec, Some(-1.1), 0.1), -1.1);
        assert_eq!(floor(&spec, None, 0.0), -1.6);
    }
}
