//! Study 092. Play one fixed-tick recording directly and through a seated LAN guest.
#[cfg(target_os = "linux")]
pub(super) mod desktop;
mod latency;
mod stress;

use super::{ClientOptions, RemoteServer, tests::open_host_with};
use crate::engine::{Engine, PhysicsPose};
use crate::server::Following;
use bevy::prelude::*;
use blockloom_core::input::ActionSense;
use blockloom_core::physics::ColliderSpec;
use blockloom_core::physics::controller::{CharacterControllerSpec, ControllerState};
use blockloom_core::physics::motor::{self, CharacterMotorSpec, MotorEvent, MoveSpace};
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::{Mode, Visual};
use blockloom_core::sense::{self, Sensors};
use blockloom_net::Impairment;
use std::time::{Duration, Instant};

const TICKS: usize = 20 * 60;
const WALK: usize = 30;
const RUN: usize = 360;

pub(super) fn course(mode: Mode, player: u8) -> (Project, String) {
    let u = mode.units_per_metre();
    let mut project = Project::starter("Prediction", mode);
    project.actors.clear();
    project.multiplayer.enabled = true;
    project.world.fixed_rate = 60.0;
    project.world.gravity = [0., -9.81 * u, 0.];
    project.settings.input.add_player_actions();
    project.physics.stamp();
    let materials = project.physics.materials.clone();
    let scene = project.active_scene_mut();
    let block = |name: &str, x, y, w, h| {
        let color = "#FFFFFF".into();
        let mut actor = Actor::new(
            name,
            match mode {
                Mode::TwoD => Visual::Rect {
                    color,
                    size: [w * u, h * u],
                },
                Mode::ThreeD => Visual::Cuboid {
                    color,
                    size: [w * u, h * u, 5. * u],
                },
            },
        );
        actor.components.placement_mut().position = [x * u, y * u, 0.];
        actor
    };
    for actor in [
        block("Ledge", -10., -0.5, 30., 1.),
        block("Floor", 35., -1.5, 60., 1.),
        block("Beam", 18., 0.9, 2., 1.),
    ] {
        let id = scene.add_actor(actor);
        scene
            .add_collider(&id, ColliderSpec::from_look(), &materials)
            .unwrap();
    }
    let id = scene.add_actor(block("Runner", 0., 1., 0.7, 1.8));
    scene
        .set_character_controller(
            &id,
            CharacterControllerSpec {
                radius: 0.35 * u,
                height: 1.8 * u,
                skin_width: 0.03 * u,
                step_offset: 0.,
                min_move_distance: 0.,
                ..CharacterControllerSpec::for_mode(mode)
            },
            &materials,
        )
        .unwrap();
    scene
        .set_character_motor(
            &id,
            CharacterMotorSpec {
                player,
                space: MoveSpace::World,
                turn_speed: 0.,
                walk_speed: 4. * u,
                crouch_speed: 2. * u,
                sprint_speed: 8. * u,
                ground_acceleration: 50. * u,
                ground_braking: 60. * u,
                air_acceleration: 15. * u,
                jump_height: 1.2 * u,
                crouch_height: u,
                ground_snap_distance: 0.1 * u,
                ..CharacterMotorSpec::for_mode(mode)
            },
            &materials,
        )
        .unwrap();
    (project, id)
}

// Leave the worker pool free for the other loopback pairs.
fn serial(app: &mut App) {
    use bevy::ecs::schedule::{Schedules, SingleThreadedExecutor};
    for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
        schedule.set_executor(SingleThreadedExecutor::new());
    }
}

pub(super) fn world(project: Project) -> App {
    blockloom_core::value::register_blockloom_operators();
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mode = project.world.mode;
    let mut engine = Engine::new(incoming, mode);
    engine.vm.load(&project);
    engine.project = project;
    let mut app = crate::simulation::headless(engine, mode, true);
    serial(&mut app);
    app
}

#[derive(Clone, Copy, Default)]
pub(super) struct Keys {
    pub(super) x: f32,
    pub(super) jump: bool,
    pub(super) crouch: bool,
}

impl Keys {
    pub(super) fn play(self, app: &mut App) {
        self.publish();
        app.update();
    }

    fn publish(self) {
        let mut sensors = Sensors::default();
        for (name, held, x) in [
            ("Move", self.x != 0., self.x),
            ("Jump", self.jump, 0.),
            ("Crouch", self.crouch, 0.),
        ] {
            if held {
                sensors.actions.insert(
                    name.into(),
                    ActionSense {
                        held,
                        value: 1.,
                        vector: [x, 0.],
                        ..Default::default()
                    },
                );
            }
        }
        sense::publish(sensors);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    position: Vec3,
    grounded: bool,
    jump: bool,
    crouch: bool,
}

fn pose(app: &App, id: &str) -> Pose {
    let w = app.world();
    let entity = w.non_send::<Engine>().entities[id];
    let state = motor::state_of(id).unwrap();
    sample(w.get::<PhysicsPose>(entity).unwrap().0.translation, state)
}

fn sample(position: Vec3, state: motor::MotorState) -> Pose {
    Pose {
        position,
        grounded: state.grounded,
        jump: state.last_events.contains(&MotorEvent::Jump),
        crouch: state.crouching,
    }
}

fn direct(mode: Mode) -> (App, String) {
    let (project, id) = course(mode, 0);
    let mut app = world(project);
    for _ in 0..60 {
        Keys::default().play(&mut app);
    }
    (app, id)
}

// Find the two edges on the direct world before inserting the buffered press.
fn recording(mode: Mode) -> Vec<Keys> {
    let (mut app, id) = direct(mode);
    let mut keys = vec![Keys::default(); TICKS];
    for (i, key) in keys.iter_mut().enumerate() {
        key.x = match i {
            WALK..150 => -1.,
            150..270 | RUN..1100 => 1.,
            _ => 0.,
        };
    }
    let mut left: Option<usize> = None;
    for i in 0..800 {
        keys[i].play(&mut app);
        let p = pose(&app, &id);
        if i < RUN {
            continue;
        }
        if let Some(edge) = left {
            if i > edge + 3 && p.grounded {
                for key in &mut keys[i - 4..i + 26] {
                    key.jump = true;
                }
                for key in &mut keys[edge + 153..edge + 225] {
                    key.crouch = true;
                }
                return keys;
            }
        } else if !p.grounded {
            left = Some(i);
            for key in &mut keys[i + 3..i + 33] {
                key.jump = true;
            }
        }
    }
    panic!("runner never landed");
}

fn reference(mode: Mode, keys: &[Keys]) -> Vec<Pose> {
    let (mut app, id) = direct(mode);
    let track: Vec<_> = keys
        .iter()
        .map(|key| {
            key.play(&mut app);
            pose(&app, &id)
        })
        .collect();
    assert!(track[149].position.x < track[WALK].position.x);
    assert!(track[269].position.x > track[149].position.x);
    assert_eq!(track[300].position.x, track[RUN - 1].position.x);
    let jumps: Vec<_> = (1..TICKS).filter(|&i| track[i].jump).collect();
    assert_eq!(jumps.len(), 2, "{mode:?} {jumps:?}");
    let [first, second] = jumps[..] else {
        unreachable!()
    };
    assert!(track[first - 4].grounded && !track[first - 3].grounded && keys[first].jump);
    assert!(track[second - 1].grounded && keys[second - 5].jump && !keys[second - 6].jump);
    let release = (1..TICKS)
        .find(|&i| keys[i - 1].crouch && !keys[i].crouch)
        .unwrap();
    let x = track[release].position.x / mode.units_per_metre();
    assert!(
        (17.0..19.).contains(&x) && track[release].crouch,
        "release at {x}"
    );
    assert!(
        track.last().unwrap().position.x > 20. * mode.units_per_metre()
            && !track.last().unwrap().crouch
    );
    track
}

#[test]
fn direct_prediction_course() {
    for mode in [Mode::TwoD, Mode::ThreeD] {
        reference(mode, &recording(mode));
    }
}

fn link(host: &App) -> &blockloom_net::game::LanHost {
    host.world().non_send::<Engine>().lan.host.as_ref().unwrap()
}

pub(super) fn prediction(guest: &App) -> &crate::predict::Prediction {
    &guest.world().resource::<Following>().prediction
}

fn drawn(guest: &App, id: &str) -> Vec3 {
    let w = guest.world();
    w.get::<Transform>(w.non_send::<Engine>().entities[id])
        .unwrap()
        .translation
}

// The host can apply two inputs in an update. Keep the intermediate pose too.
fn step_host(host: &mut App, id: &str, history: &mut Vec<(u64, Pose)>) {
    let before = link(host).input_tick(1);
    Keys::default().play(host);
    let tick = link(host).input_tick(1);
    if tick > before {
        let mut trace = host.world_mut().resource_mut::<crate::motor::SeatTrace>();
        let earlier = std::mem::take(&mut trace.0);
        let first = tick - earlier.len() as u64;
        for (n, (at, state)) in (first..tick).zip(earlier) {
            history.push((n, sample(at, state)));
        }
        history.push((tick, pose(host, id)));
    }
}

struct Frame {
    pose: Pose,
    drawn: Vec3,
    correction: Option<f32>,
}

pub(super) fn paired(
    project: Project,
    rtt: u64,
    loss: f64,
) -> (ControllerState, App, App, impl FnMut()) {
    // The two apps share a thread and clock, but have independent motors.
    let mut authority = ControllerState::default();
    let (mut host, _editor, target) =
        authority.scope(|| open_host_with(&project, Impairment::one_way(rtt, loss, 1)));
    serial(&mut host);
    let remote = RemoteServer::connect_with(
        &target,
        ClientOptions {
            impairment: Impairment::one_way(rtt, loss, 2),
            ..Default::default()
        },
    )
    .unwrap();
    let mut guest = world(project);
    crate::server::follow(&mut guest, remote);
    let mut next = Instant::now();
    let mut pace = move || {
        next += Duration::from_secs_f64(1. / 60.);
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        next = next.max(Instant::now());
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    while link(&host).input_tick(1) < 60 || prediction(&guest).correction.is_none() {
        assert!(Instant::now() < deadline, "guest never synchronized");
        pace();
        authority.scope(|| Keys::default().play(&mut host));
        Keys::default().play(&mut guest);
    }
    (authority, host, guest, pace)
}

/// A host and its guest on a perfect network.
pub(super) fn paired_with(project: Project) -> (ControllerState, App, App, impl FnMut()) {
    paired(project, 0, 0.0)
}

fn run(mode: Mode, keys: &[Keys], track: &[Pose], rtt: u64, loss: f64) {
    let (project, id) = course(mode, 1);
    let (mut authority, mut host, mut guest, mut pace) = paired(project, rtt, loss);
    host.init_resource::<crate::motor::SeatTrace>();
    let peer = link(&host).seats()[0].0;
    let before = link(&host).peer_stats(peer).unwrap();
    let start = prediction(&guest).latest_tick() + 1;
    let mut history = Vec::with_capacity(TICKS);
    let mut frames = Vec::with_capacity(TICKS);
    for (i, key) in keys.iter().enumerate() {
        pace();
        key.play(&mut guest);
        let p = prediction(&guest);
        assert_eq!(p.predicted(), Some(id.as_str()));
        assert_eq!(p.latest_tick(), start + i as u64);
        frames.push(Frame {
            pose: pose(&guest, &id),
            drawn: drawn(&guest, &id),
            correction: p.correction,
        });
        authority.scope(|| step_host(&mut host, &id, &mut history));
    }
    let after = link(&host).peer_stats(peer).unwrap();
    let end = start + TICKS as u64;
    for _ in 0..120 {
        if link(&host).input_tick(1) >= end - 1 {
            break;
        }
        pace();
        Keys::default().play(&mut guest);
        authority.scope(|| step_host(&mut host, &id, &mut history));
    }
    assert!(link(&host).input_tick(1) >= end - 1, "host fell behind");
    let up = (after.recv_bytes - before.recv_bytes) / 20;
    let down = (after.sent_bytes - before.sent_bytes) / 20;
    assert!(up > 0 && down > 0);
    let motion = (WALK..150)
        .find(|&i| frames[i].drawn.x < frames[i - 1].drawn.x)
        .expect("no motion after pressing left")
        - WALK
        + 1;
    let visual = frames
        .windows(2)
        .map(|f| f[1].drawn.distance(f[0].drawn))
        .fold(0., f32::max);
    let rewinds = frames.iter().filter(|f| f.correction.is_some()).count();
    assert!(rewinds >= 20, "only {rewinds} snapshots in 20 seconds");
    let corrections = |frames: &[Frame]| {
        let mut count = 0;
        let mut max = 0.0f32;
        for error in frames.iter().filter_map(|f| f.correction) {
            assert!(error.is_finite());
            if error > 0. {
                count += 1;
                max = max.max(error);
            }
        }
        (count, max)
    };
    let (count, max) = corrections(&frames);
    let (flat, peak) = corrections(&frames[WALK..270]);
    let jumps: Vec<_> = (0..TICKS).filter(|&i| frames[i].pose.jump).collect();
    eprintln!(
        "{mode:?} {rtt}ms loss={loss} motion={motion} frames, {rewinds} rewinds, {}/s corrections max={max}, flat={flat} max={peak}, visual={visual}, B/s up={up} down={down}, jumps={jumps:?}",
        count as f32 / 20.
    );
    if loss == 0. {
        history.retain(|(n, _)| (start..end).contains(n));
        assert_eq!(history.len(), TICKS);
        for (i, (tick, got)) in history.iter().enumerate() {
            assert_eq!(*tick, start + i as u64);
            assert_eq!(*got, track[i], "{mode:?} host at input {i}, {rtt} ms");
        }
    }
    for (i, frame) in frames.iter().enumerate() {
        if frame.correction.unwrap_or_default() == 0. {
            assert_eq!(
                frame.pose, track[i],
                "{mode:?} guest at input {i}, {rtt} ms loss={loss}"
            );
        }
    }
    if (rtt, loss) == (100, 0.01) {
        assert_eq!(motion, 1);
        // Four seconds of flat walking, including the reversal.
        assert!(
            flat <= 2 && peak <= 0.1,
            "{flat} flat corrections, largest {peak}"
        );
        assert_eq!(
            jumps,
            (0..TICKS).filter(|&i| track[i].jump).collect::<Vec<_>>()
        );
    }
}

fn matrix(mode: Mode) {
    let keys = recording(mode);
    let track = reference(mode, &keys);
    for group in Impairment::matrix().collect::<Vec<_>>().chunks(3) {
        std::thread::scope(|scope| {
            for &(rtt, loss) in group {
                let (keys, track) = (&keys, &track);
                scope.spawn(move || run(mode, keys, track, rtt, loss));
            }
        });
    }
}

#[test]
#[ignore = "real-time loopback matrix"]
fn guest_prediction_oracle_matrix_2d() {
    matrix(Mode::TwoD);
}

#[test]
#[ignore = "real-time loopback matrix"]
fn guest_prediction_oracle_matrix_3d() {
    matrix(Mode::ThreeD);
}

#[derive(Resource, Default)]
struct JumpMessages(usize);

fn resets(mode: Mode, rtt: u64, loss: f64) {
    use crate::engine::PendingEffects;
    use crate::simulation::SimStep;
    use blockloom_core::blocks::{Instruction, InstructionKind as K, Strand};
    use blockloom_core::material::Tilemap;
    use blockloom_core::physics::controller;
    use blockloom_core::tilemap::{RegionKind, TileRegion};
    use blockloom_core::value::Value;
    use blockloom_core::vm::Effect;

    let u = mode.units_per_metre();
    let (mut project, id) = course(mode, 1);
    let actor = project.active_scene_mut().actor_mut(&id).unwrap();
    actor.graph.push_strand(Strand::with_instructions(
        0,
        0,
        vec![
            Instruction::new(K::WhenMotor {
                event: MotorEvent::Jump,
            }),
            Instruction::new(K::Say {
                text: Value::text("jump"),
            }),
        ],
    ));
    let tilemap = Tilemap {
        width: 1,
        height: 1,
        tile_size: [0.4 * u, u],
        tiles: vec![0],
        regions: vec![TileRegion {
            tile: 0,
            kind: RegionKind::Kill,
        }],
        ..Default::default()
    };
    let mut hazard = Actor::new("Kill", Visual::Tilemap { tilemap });
    hazard.components.placement_mut().position = [-1.95 * u, u, 0.];
    project.active_scene_mut().add_actor(hazard);
    let (mut authority, mut host, mut guest, mut pace) = paired(project, rtt, loss);
    guest
        .add_systems(Update, crate::world::interpolate_poses)
        .init_resource::<JumpMessages>()
        .add_systems(
            FixedUpdate,
            (|effects: Res<PendingEffects>, mut seen: ResMut<JumpMessages>| {
                for effect in &effects.0 {
                    assert!(!matches!(effect, Effect::GoTo { .. }));
                    if matches!(effect, Effect::Say { text, .. } if text == "jump") {
                        seen.0 += 1;
                    }
                }
            })
            .after(SimStep::Common)
            .before(SimStep::ClearEffects),
        );

    // Both jumps are shorter than the distance heuristic. Walk into the kill tile.
    let mut target = pose(&guest, &id).position;
    target.x = -0.8 * u;
    host.world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(Effect::GoTo {
            actor: id.clone(),
            position: target.to_array(),
        });
    for kill in [false, true] {
        let reset = prediction(&guest).reset_tick();
        let mut respawned = false;
        for _ in 0..180 {
            pace();
            let walk = kill && !respawned;
            authority.scope(|| {
                Keys::default().play(&mut host);
                respawned |= pose(&host, &id).position.x == 0.;
            });
            Keys {
                x: if walk { -1. } else { 0. },
                ..Default::default()
            }
            .play(&mut guest);
            if prediction(&guest).reset_tick() != reset {
                let snapshot = guest.world().resource::<Following>();
                let server = snapshot.poses.get(&id).unwrap();
                let x = server.transform.translation.x;
                assert!(
                    (drawn(&guest, &id).x - x).abs() < 0.001 * u,
                    "{mode:?} {rtt}ms {loss} kill={kill} server={x}, drawn={}, physics={}",
                    drawn(&guest, &id).x,
                    pose(&guest, &id).position.x
                );
                assert!(
                    (pose(&guest, &id).position.x - x).abs() < 0.07 * u,
                    "replayed stale input"
                );
                if kill {
                    assert!(respawned && x > -0.75 * u);
                } else {
                    assert_eq!(x, target.x);
                }
                break;
            }
        }
        assert_ne!(
            prediction(&guest).reset_tick(),
            reset,
            "{mode:?} {rtt}ms {loss} kill={kill}"
        );
    }

    // The desktop publishes new input after the fixed step.
    #[derive(Resource, Default)]
    struct Fresh(Option<Keys>);
    guest.init_resource::<Fresh>().add_systems(
        Update,
        (|mut fresh: ResMut<Fresh>, _main: NonSend<Engine>| {
            if let Some(keys) = fresh.0.take() {
                keys.publish();
            }
        })
        .before(crate::predict::preview_guest),
    );
    let mut jumps = 0;
    let mut rewinds = 0;
    for i in 0..180 {
        pace();
        if i == 39 {
            guest.world_mut().resource_mut::<Fresh>().0 = Some(Keys {
                x: 1.,
                jump: true,
                crouch: false,
            });
        }
        Keys {
            x: if (40..75).contains(&i) { 1. } else { 0. },
            jump: (40..60).contains(&i),
            crouch: false,
        }
        .play(&mut guest);
        if i == 39 {
            let fixed = pose(&guest, &id);
            let preview = drawn(&guest, &id) - fixed.position;
            assert!(preview.x > 0. && preview.y > 0. && fixed.grounded && !fixed.jump);
        }
        jumps += usize::from(pose(&guest, &id).jump);
        rewinds += usize::from(prediction(&guest).correction.is_some());
        assert!(motor::take_events().is_empty());
        assert!(controller::take_hits().is_empty());
        assert!(controller::take_moved().is_empty());
        authority.scope(|| Keys::default().play(&mut host));
    }
    assert!(rewinds > 0);
    assert_eq!(jumps, 1);
    assert_eq!(guest.world().resource::<JumpMessages>().0, 1);
    let end = authority.scope(|| pose(&host, &id));
    assert!(end.position.x > 0. && end.grounded);
    assert_eq!(pose(&guest, &id), end);
    assert!(drawn(&guest, &id).distance(end.position) < 0.001 * u);
    eprintln!("{mode:?} {rtt}ms loss={loss} two snaps, {rewinds} rewinds, one jump message");
}

#[test]
#[ignore = "real-time loopback network matrix"]
fn prediction_reset_oracle_matrix() {
    for group in Impairment::matrix().collect::<Vec<_>>().chunks(3) {
        std::thread::scope(|scope| {
            for &(rtt, loss) in group {
                for mode in [Mode::TwoD, Mode::ThreeD] {
                    scope.spawn(move || resets(mode, rtt, loss));
                }
            }
        });
    }
}

#[test]
fn a_scene_switch_starts_prediction_from_the_new_runner() {
    let (mut project, first) = course(Mode::ThreeD, 1);
    let old = project.active_scene.clone();
    let new = project.duplicate_scene(&old).unwrap();
    let scene = project.active_scene_mut();
    scene.name = "Arena".into();
    let runner = scene
        .actors
        .iter_mut()
        .find(|a| a.name == "Runner")
        .unwrap();
    runner.components.placement_mut().position[0] = -1.;
    let second = runner.id.clone();
    project.set_active_scene(&old).unwrap();
    let (mut authority, mut host, mut guest, mut pace) = paired(project, 50, 0.01);
    assert_eq!(prediction(&guest).predicted(), Some(first.as_str()));
    authority.scope(|| {
        let mut engine = host.world_mut().non_send_mut::<Engine>();
        crate::world::request_scene_switch(&mut engine, &first, "Arena", "none", &mut Vec::new());
    });
    for _ in 0..180 {
        pace();
        authority.scope(|| Keys::default().play(&mut host));
        Keys::default().play(&mut guest);
        if prediction(&guest).predicted() == Some(second.as_str()) {
            assert_eq!(guest.world().non_send::<Engine>().project.active_scene, new);
            assert_eq!(drawn(&guest, &second).x, -1.);
            pace();
            authority.scope(|| Keys::default().play(&mut host));
            Keys {
                x: 1.,
                ..Default::default()
            }
            .play(&mut guest);
            assert!(drawn(&guest, &second).x > -1.);
            return;
        }
    }
    panic!("the new motor never took over");
}

fn glide(app: &mut App, deck: &str, u: f32) {
    let mut target = drawn(app, deck);
    target.x += 4. * u;
    app.world_mut()
        .resource_mut::<crate::engine::PendingEffects>()
        .0
        .push(blockloom_core::vm::Effect::Glide {
            actor: deck.into(),
            seconds: 4.,
            target: target.to_array(),
            easing: Default::default(),
        });
}

fn rider_keys(i: usize) -> Keys {
    Keys {
        jump: (90..120).contains(&i),
        ..Default::default()
    }
}

#[derive(Clone, Copy)]
struct RideReference {
    landing: usize,
    before: f32,
    after: f32,
    end: f32,
}

fn direct_ride(mode: Mode) -> RideReference {
    let (mut app, id) = direct(mode);
    let deck = app
        .world()
        .non_send::<Engine>()
        .project
        .actors
        .iter()
        .find(|a| a.name == "Ledge")
        .unwrap()
        .id
        .clone();
    let u = mode.units_per_metre();
    glide(&mut app, &deck, u);
    let mut landed = None;
    let mut relative = Vec::new();
    for i in 0..270 {
        rider_keys(i).play(&mut app);
        let p = pose(&app, &id);
        assert_eq!(p.jump, i == 90);
        if i > 90 && p.grounded && landed.is_none() {
            landed = Some(i);
        }
        relative.push((p.position.x - drawn(&app, &deck).x) / u);
    }
    let end = pose(&app, &id).position.x / u;
    assert!((end - 4.).abs() < 0.15);
    for range in [25..85, 180..230] {
        let x = relative[range.start];
        assert!(relative[range].iter().all(|y| (y - x).abs() < 0.001));
    }
    RideReference {
        landing: landed.unwrap(),
        before: relative[50],
        after: relative[200],
        end,
    }
}

#[test]
fn direct_platform_carries_the_rider_through_a_jump() {
    for mode in [Mode::TwoD, Mode::ThreeD] {
        assert!((125..=160).contains(&direct_ride(mode).landing));
    }
}

fn ride_platform(mode: Mode, rtt: u64, loss: f64, reference: RideReference) {
    let (project, id) = course(mode, 1);
    let u = mode.units_per_metre();
    let deck = project
        .actors
        .iter()
        .find(|a| a.name == "Ledge")
        .unwrap()
        .id
        .clone();
    let (mut authority, mut host, mut guest, mut pace) = paired(project, rtt, loss);
    glide(&mut host, &deck, u);
    let mut slip = 0f32;
    let mut gap = 0f32;
    let mut updates = 0;
    let mut jumps = vec![];
    let mut landed = None;
    let mut departure = 0.;
    let mut host_departure = 0.;
    let mut host_slip = 0f32;
    for i in 0..330 {
        pace();
        let before = drawn(&guest, &id).x;
        rider_keys(i).play(&mut guest);
        let p = pose(&guest, &id);
        if p.jump {
            jumps.push(i);
            departure = motor::state_of(&id).unwrap().carrier[0] / u;
        }
        if i > 90 && p.grounded && landed.is_none() {
            landed = Some(i);
        }
        let x = drawn(&guest, &id).x;
        let platform = drawn(&guest, &deck).x;
        if (25..85).contains(&i) || (180..230).contains(&i) {
            let expected = if i < 90 {
                reference.before
            } else {
                reference.after
            };
            let error = (x - platform) / u - expected;
            slip = slip.max(error.abs());
            updates += usize::from(x > before);
            gap = gap.max((x - before).abs() / u);
            assert_eq!(motor::support_of(&id).as_deref(), Some(deck.as_str()));
        }
        authority.scope(|| {
            Keys::default().play(&mut host);
            let m = motor::state_of(&id).unwrap();
            if !m.grounded && host_departure == 0. {
                host_departure = m.carrier[0] / u;
            }
            if (25..85).contains(&i) || (180..230).contains(&i) {
                let expected = if i < 90 {
                    reference.before
                } else {
                    reference.after
                };
                host_slip = host_slip
                    .max(((drawn(&host, &id).x - drawn(&host, &deck).x) / u - expected).abs());
            }
        });
    }
    let end = authority.scope(|| pose(&host, &id));
    eprintln!(
        "{mode:?} {rtt}ms loss={loss} slip={slip} host={host_slip} step={gap} updates={updates} departed={departure}/{host_departure} jumps={jumps:?} landed={landed:?} end={}",
        end.position.x / u
    );
    assert_eq!(jumps, [90]);
    assert_eq!(landed, Some(reference.landing));
    assert!((departure - 1.).abs() < 0.25 && (host_departure - 1.).abs() < 0.01);
    assert!(slip < 0.08 && host_slip < 0.05 && gap < 0.06 && updates >= 100);
    assert!(end.grounded && (end.position.x / u - reference.end).abs() < 0.05);
    assert!(pose(&guest, &id).position.distance(end.position) < u * 0.001);
}

#[test]
#[ignore = "real-time loopback network matrix"]
fn moving_platform_oracle_matrix() {
    let cases = [Mode::TwoD, Mode::ThreeD].map(|mode| (mode, direct_ride(mode)));
    for group in Impairment::matrix().collect::<Vec<_>>().chunks(3) {
        std::thread::scope(|scope| {
            for &(rtt, loss) in group {
                for (mode, landing) in cases {
                    scope.spawn(move || ride_platform(mode, rtt, loss, landing));
                }
            }
        });
    }
}

#[test]
fn solo_previews_only_the_latest_frame_once_from_each_baseline() {
    use crate::motor::SeatStep;
    use crate::server::{ActorPose, ClientInput, SeatAck, ServerLink, ServerTick};

    // Hold back replies while the client keeps sending frames.
    struct Local {
        frame: u64,
        baseline: ServerTick,
    }

    impl ServerLink for Local {
        fn ticks(&mut self) -> Vec<ServerTick> {
            match self.frame {
                2 => vec![self.baseline.clone()],
                6 | 7 => {
                    let mut tick = self.baseline.clone();
                    let seat = tick.seat.as_mut().unwrap();
                    seat.input_tick = 6;
                    seat.jump_held = true;
                    vec![tick]
                }
                _ => vec![],
            }
        }

        fn local_input(&self, _: &Sensors, _: &crate::server::SeatView) -> Option<(u64, SeatStep)> {
            Some((
                self.frame,
                SeatStep {
                    jump_held: true,
                    ..Default::default()
                },
            ))
        }

        fn send(&mut self, _: ClientInput) {
            self.frame += 1;
        }

        fn editor(&mut self, _: blockloom_protocol::EditorMessage) {}

        fn is_running(&self) -> bool {
            true
        }
    }

    for mode in [Mode::TwoD, Mode::ThreeD] {
        let (mut app, id) = direct(mode);
        let at = drawn(&app, &id);
        let baseline = ServerTick {
            poses: vec![ActorPose {
                id: id.clone(),
                transform: Transform::from_translation(at),
                visible: true,
            }],
            seat: Some(SeatAck {
                actor: id.clone(),
                input_tick: 1,
                motor: motor::save_state(&id).unwrap(),
                ..Default::default()
            }),
            ..Default::default()
        };
        Keys {
            jump: true,
            ..Default::default()
        }
        .play(&mut app);
        let jumped = drawn(&app, &id);
        assert!(jumped.y > at.y);
        crate::server::follow(&mut app, Local { frame: 2, baseline });
        for _ in 2..6 {
            Keys::default().play(&mut app);
            assert_eq!(drawn(&app, &id), jumped);
            assert!(motor::take_events().is_empty());
        }
        // Already consumed, then still held on the next frame.
        Keys::default().play(&mut app);
        assert_eq!(prediction(&app).predicted(), None);
        assert_eq!(drawn(&app, &id), at);
        Keys::default().play(&mut app);
        assert_eq!(prediction(&app).predicted(), Some(id.as_str()));
        assert_eq!(drawn(&app, &id), at);
        assert!(!pose(&app, &id).jump);
    }
}

#[test]
fn a_guest_tap_between_fixed_ticks_jumps_once_on_both_machines() {
    use bevy::time::TimeUpdateStrategy;

    let (project, id) = course(Mode::ThreeD, 1);
    let (mut authority, mut host, mut guest, mut pace) = paired(project, 0, 0.);
    host.init_resource::<crate::motor::SeatTrace>();
    guest.world_mut().non_send_mut::<Engine>().window_focused = true;
    let tick = prediction(&guest).latest_tick();
    let dt = guest.world().resource::<Time<Fixed>>().timestep();
    guest.insert_resource(TimeUpdateStrategy::ManualDuration(dt / 4));
    let jump = |app: &mut App, down: bool| {
        let mut sensors = Sensors::default();
        sensors.actions.insert(
            "Jump".into(),
            ActionSense {
                pressed: down,
                held: down,
                released: !down,
                value: if down { 1. } else { 0. },
                ..Default::default()
            },
        );
        sense::publish(sensors);
        app.update();
    };
    jump(&mut guest, true);
    jump(&mut guest, false);
    assert_eq!(prediction(&guest).latest_tick(), tick);
    guest.insert_resource(TimeUpdateStrategy::ManualDuration(dt - 2 * (dt / 4)));
    jump(&mut guest, false);
    assert_eq!(prediction(&guest).latest_tick(), tick + 1);
    assert!(pose(&guest, &id).jump);

    guest.insert_resource(TimeUpdateStrategy::ManualDuration(dt));
    let mut history = Vec::new();
    for _ in 0..120 {
        pace();
        authority.scope(|| step_host(&mut host, &id, &mut history));
        jump(&mut guest, false);
        assert!(!pose(&guest, &id).jump);
        if link(&host).input_tick(1) >= tick + 3 {
            break;
        }
    }
    assert!(link(&host).input_tick(1) >= tick + 3);
    assert!(!link(&host).input(1).unwrap()["Jump"].held);
    let jumps: Vec<_> = history
        .iter()
        .filter(|(_, p)| p.jump)
        .map(|(n, _)| *n)
        .collect();
    assert_eq!(jumps, [tick + 1]);
}

#[test]
fn guest_redraws_preview_only_one_step_without_advancing_the_motor() {
    use bevy::time::TimeUpdateStrategy;
    use blockloom_core::physics::controller;

    for mode in [Mode::TwoD, Mode::ThreeD] {
        let (project, id) = course(mode, 1);
        let (_authority, _host, mut guest, _) = paired(project, 0, 0.);
        guest.add_systems(Update, crate::world::interpolate_poses);
        let before = pose(&guest, &id);
        let motor = motor::save_state(&id).unwrap();
        let tick = prediction(&guest).latest_tick();
        let dt = guest.world().resource::<Time<Fixed>>().timestep();
        let press = Keys {
            x: 1.,
            jump: true,
            ..Default::default()
        };
        let mut previous = before.position;
        guest.insert_resource(TimeUpdateStrategy::ManualDuration(dt / 4));
        for _ in 0..3 {
            press.play(&mut guest);
            let preview = drawn(&guest, &id);
            assert!(preview.x > before.position.x && preview.y > before.position.y);
            assert!(preview.x > previous.x && preview.y > previous.y);
            previous = preview;
            assert_eq!(prediction(&guest).latest_tick(), tick);
            assert_eq!(pose(&guest, &id), before);
            assert_eq!(motor::save_state(&id).unwrap(), motor);
            assert!(motor::take_events().is_empty());
            assert!(controller::take_moved().is_empty());
            assert!(controller::take_hits().is_empty());
            assert!(controller::take_pending().is_empty());
        }
        guest.insert_resource(TimeUpdateStrategy::ManualDuration(dt - (dt / 4) * 3));
        press.play(&mut guest);
        assert_eq!(prediction(&guest).latest_tick(), tick + 1);
        let first = pose(&guest, &id);
        let drawn = drawn(&guest, &id);
        assert!(first.jump && !first.grounded);
        assert!(first.position.x >= previous.x && first.position.y >= previous.y);
        assert!(drawn.x >= previous.x - 1e-5 && drawn.y >= previous.y - 1e-5);
    }
}

#[test]
fn guest_press_into_a_wall_cannot_preview_through_it() {
    use bevy::time::TimeUpdateStrategy;

    for mode in [Mode::TwoD, Mode::ThreeD] {
        let u = mode.units_per_metre();
        let (mut project, id) = course(mode, 1);
        let wall = project
            .actors
            .iter_mut()
            .find(|a| a.name == "Beam")
            .unwrap();
        wall.components.placement_mut().position[0] = 1.38 * u;
        let (_authority, _host, mut guest, _) = paired(project, 0, 0.);
        guest.add_systems(Update, crate::world::interpolate_poses);
        let before = pose(&guest, &id);
        let dt = guest.world().resource::<Time<Fixed>>().timestep();
        guest.insert_resource(TimeUpdateStrategy::ManualDuration(dt / 3));
        Keys {
            x: 1.,
            ..Default::default()
        }
        .play(&mut guest);
        assert!(drawn(&guest, &id).x - before.position.x < u * 0.001);
        Keys {
            x: -1.,
            ..Default::default()
        }
        .play(&mut guest);
        assert!(drawn(&guest, &id).x < before.position.x);
        Keys::default().play(&mut guest);
        assert_eq!(pose(&guest, &id), before);
        assert_eq!(drawn(&guest, &id), before.position);
    }
}

#[test]
fn guest_interpolates_from_its_last_step_across_delayed_snapshots() {
    for mode in [Mode::TwoD, Mode::ThreeD] {
        let (project, id) = course(mode, 1);
        let (mut authority, mut host, mut guest, mut pace) = paired(project, 50, 0.);
        guest.add_systems(Update, crate::world::interpolate_poses);
        let mut rewinds = 0;
        for i in 0..42 {
            pace();
            let before = pose(&guest, &id).position.x;
            Keys {
                x: -1.,
                ..Default::default()
            }
            .play(&mut guest);
            let after = pose(&guest, &id).position.x;
            let shown = drawn(&guest, &id).x;
            let p = prediction(&guest);
            if i >= 6 && p.correction.is_some() {
                rewinds += 1;
            }
            // At zero overstep the display starts at the last locally settled pose.
            assert!(after < before);
            assert!(
                (shown - before).abs() < mode.units_per_metre() * 1e-4,
                "{mode:?} step {i}: drew {shown} instead of {before}, settled {after}, correction {:?}",
                p.correction
            );
            authority.scope(|| Keys::default().play(&mut host));
        }
        assert!(rewinds > 0, "no delayed snapshot received while walking");
    }
}
