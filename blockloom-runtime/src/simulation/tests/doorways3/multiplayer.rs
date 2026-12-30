//! The native pilot stays on the integrated authority. Its drawing world never re-solves a crossing.
use super::*;
use crate::doorways3::{Doorways3, camera};
use crate::server::{ClientInput, Following, ServerLink, ServerTick, SteppedServer, ToServer};
use blockloom_core::{
    multiplayer::cohort::{Profile, Rules},
    pack::GamePack,
    physics::{ColliderShape, ColliderSpec, MassSource, RigidbodySpec, doorway::Side},
    project::{read_project_dir, save_project},
    sync,
    tilemap::{ContinuousPortal, PortalMotion},
    vm::{Effect, Event},
};
use blockloom_protocol::EditorMessage;
use std::{collections::VecDeque, sync::mpsc::channel};

// Insertion and lexical order both oppose crossing order.
const BODIES: [(&str, Vec3); 2] = [
    ("swept", Vec3::new(-0.103, 0.45, 0.2)),
    ("fired", Vec3::new(-0.174, -0.45, -0.2)),
];

fn fixture() -> Project {
    let mut project = rooms(RoomFace::Back);
    project.world.fixed_rate = 60.;
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    room.doorway_3d.continuous = Some(ContinuousPortal {
        to_rotation: [0., 37., 0.],
        motion: Some(PortalMotion {
            velocity: [-1., 0., 0.],
            to_velocity: [0., 0.2, 0.],
            to_angular_velocity: [0., 20., 0.],
            ..default()
        }),
        ..default()
    });
    hall.components.insert(ActorComponent::Room { room });
    let library = project.physics.materials.clone();
    for (name, start) in BODIES.into_iter().rev() {
        let mut ball = cuboid(name, start.to_array(), [0.12; 3], BodyKind::None);
        if name == "fired" {
            ball.graph.strands = [std::sync::Arc::new(Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenKeyPressed { key: "e".into() }),
                    Instruction::new(InstructionKind::SetVelocity {
                        x: Value::number(1.),
                        y: Value::number(0.),
                        z: Value::number(0.),
                    }),
                ],
            ))]
            .into_iter()
            .collect();
        }
        project.add_actor(ball);
        let scene = project.active_scene_mut();
        let body = RigidbodySpec {
            mass: MassSource::Explicit { mass: 2. },
            angular_damping: 0.,
            ..default()
        };
        scene.set_rigidbody(name, body, &library).unwrap();
        let shape = ColliderSpec::new(ColliderShape::Sphere { radius: 0.06 });
        scene.add_collider(name, shape, &library).unwrap();
    }
    // A real local motor makes a false positive for preview suppression observable.
    let mut player = cuboid("player", [-3., 0., 0.], [0.6, 1.8, 0.6], BodyKind::None);
    player
        .components
        .insert(ActorComponent::CharacterController {
            controller: default(),
        });
    player
        .components
        .insert(ActorComponent::CharacterMotor { motor: default() });
    project.add_actor(player);
    project
}

#[track_caller]
fn close(actual: Vec3, expected: Vec3) {
    assert!(
        actual.distance(expected) < 0.0005,
        "{actual:?} vs {expected:?}"
    );
}

fn turn(at: f32) -> Quat {
    Quat::from_rotation_y((-53. + 20. * at).to_radians())
}

struct Flight {
    start: Vec3,
    press: f32,
    v: Vec3,
    t: f32,
    exit: Vec3,
    spin: Vec3,
    out: Vec3,
}

impl Flight {
    fn new(name: &str, start: Vec3, launch: u64) -> Self {
        // Solve x(t) = -t. At the exit, add the velocity of the rotating surface.
        let press = (launch - 1) as f32 / 60.;
        let v = if name == "fired" { Vec3::X } else { Vec3::ZERO };
        let t = (v.x * press - start.x) / (1. + v.x);
        let r = turn(t) * Vec3::new(0., start.y, start.z);
        let exit = Vec3::new(20., 0.2 * t, 0.) + r;
        let spin = Vec3::Y * 20_f32.to_radians();
        let out = turn(t) * (v + Vec3::X) + Vec3::Y * 0.2 + spin.cross(r);
        Self {
            start,
            press,
            v,
            t,
            exit,
            spin,
            out,
        }
    }

    fn position(&self, now: f32) -> Vec3 {
        if now < self.t {
            self.start + self.v * (now - self.press).max(0.)
        } else {
            self.exit + (now - self.t) * self.out
        }
    }
}

fn simulate(project: Project, launch: u64) -> Vec<ServerTick> {
    let (editor, incoming) = channel();
    let (to, inbox) = channel();
    let (outbox, from) = channel();
    let (capture, observed) = channel();
    let mut owners = None;
    let check =
        move |engine: NonSend<Engine>,
              doors: Res<Doorways3>,
              bodies: Query<(&rp::RapierRigidBodyHandle, &PhysicsPose, &rp::Velocity)>| {
            assert!(engine.authority && engine.running && !engine.paused);
            assert_eq!(doors.stopped, None);
            let tick = engine.contact_ticks;
            let now = tick as f32 / 60.;
            let mut events = Vec::new();
            let ids = BODIES.map(|(name, start)| {
                let entity = engine.entities[name];
                let (handle, pose, velocity) = bodies.get(entity).unwrap();
                let flight = Flight::new(name, start, launch);
                close(pose.0.translation, flight.position(now));
                let Flight {
                    t,
                    v,
                    press,
                    exit,
                    out,
                    spin,
                    ..
                } = flight;
                if now >= t {
                    close(pose.0.rotation * Vec3::X, turn(now) * Vec3::X);
                    close(velocity.linear, out);
                    close(velocity.angular, spin);
                }
                let event = doors.receipts.get(&entity);
                assert_eq!(
                    event.is_some(),
                    tick == (t * 60.).ceil() as u64,
                    "{name} tick {tick}"
                );
                if let Some(e) = event {
                    assert_eq!(e.tick + 1, tick);
                    assert_eq!(e.ordinal, events.len());
                    assert_eq!(e.revision, doors.revision());
                    assert_eq!(e.side, Side::A);
                    assert!(((e.tick as f32 + e.fraction) / 60. - t).abs() < 1e-4);
                    close(e.before.translation, start + v * (t - press));
                    close(e.after.translation, exit);
                    close(e.incoming.linear, v);
                    close(e.outgoing.linear, out);
                    close(e.outgoing.angular, spin);
                    let work = out.length_squared() - v.length_squared()
                        + 0.4 * 0.06 * 0.06 * spin.length_squared();
                    assert!((e.transport_work - work).abs() < 1e-3);
                    events.push((name, *e));
                }
                (entity, handle.0)
            });
            assert_eq!(*owners.get_or_insert(ids), ids);
            assert_eq!(doors.receipts.len(), events.len());
            assert!(doors.accepted_intervals.len() > events.len());
            assert!((doors.accepted_intervals.iter().sum::<f32>() - 1. / 60.).abs() < 1e-6);
            let bodies_at_cut = BODIES.map(|(name, _)| {
                let (_, pose, velocity) = bodies.get(engine.entities[name]).unwrap();
                (
                    pose.0,
                    velocity.linear.to_array(),
                    velocity.angular.to_array(),
                )
            });
            capture.send((tick, events, bodies_at_cut)).unwrap();
        };
    let mut server = SteppedServer::new(Mode::ThreeD, 60., incoming, inbox, outbox, |app| {
        app.add_systems(FixedPostUpdate, check.after(crate::dim3::track_contacts));
    });
    editor
        .send(EditorMessage::Load {
            project: Box::new(project),
            dir: None,
        })
        .unwrap();
    editor.send(EditorMessage::Start).unwrap();
    assert!(server.step());
    assert!(from.try_recv().is_err());
    let mut frames = Vec::new();
    let mut presented = [None, None];
    for tick in 1..=12 {
        let mut input = ClientInput::default();
        if tick == launch {
            input.events.push(Event::Key("e".into()));
            input.sensors.keys.insert("e".into());
        }
        to.send(ToServer::Input(Box::new(input), 100 + tick))
            .unwrap();
        assert!(server.step());
        let frame = from.try_recv().unwrap();
        assert_eq!(frame.tick, tick);
        let seat = frame.seat.as_ref().unwrap();
        assert_eq!(seat.input_tick, 100 + tick);
        assert_eq!(seat.actor, "player");
        assert!(!seat.motor.is_empty());
        assert_eq!(
            frame
                .effects
                .iter()
                .filter(|e| matches!(e, Effect::SetVelocity { .. }))
                .count(),
            usize::from(tick == launch)
        );
        let interval = frame.portal_interval.unwrap();
        assert!((interval.start - (tick - 1) as f64 / 60.).abs() < 1e-6);
        assert!((interval.end - tick as f64 / 60.).abs() < 1e-6);
        let (step, events, bodies_at_cut) = observed.try_recv().unwrap();
        assert_eq!(step, tick);
        assert_eq!(frame.crossings.len(), events.len());
        for ((actor, pose), (name, e)) in frame.crossings.iter().zip(events) {
            assert_eq!(actor, name);
            let wire = serde_json::to_value(pose).unwrap();
            assert_eq!(wire["tick"], e.tick);
            assert_eq!(wire["revision"], e.revision);
            assert_eq!(wire["from_b"], false);
            assert_eq!(pose.ordinal, e.ordinal);
            assert_eq!(wire["fraction"].as_f64().unwrap() as f32, e.fraction);
            eprintln!(
                "launch={launch} host={tick} actor={actor} ordinal={} fraction={} work={} J",
                e.ordinal, e.fraction, e.transport_work
            );
        }
        // Partial frames omit unchanged bodies. Only a complete frame replaces the baseline.
        for (i, (name, _)) in BODIES.into_iter().enumerate() {
            let update = frame.poses.iter().find(|p| p.id == name);
            if !frame.partial || update.is_some() {
                presented[i] = update.cloned();
            }
            let pose = presented[i].as_ref().expect("missing initial body pose");
            assert_eq!(pose.transform, bodies_at_cut[i].0, "{name} at tick {tick}");
        }
        if std::env::var_os("BLOCKLOOM_COMPARE_CROSSINGS").is_some() {
            let projection = (
                launch,
                tick,
                seat.input_tick,
                interval,
                &presented,
                bodies_at_cut.map(|(_, linear, angular)| (linear, angular)),
                &frame.crossings,
            );
            eprintln!(
                "portal-observation {}",
                serde_json::to_string(&projection).unwrap()
            );
        }
        frames.push(frame);
    }
    frames
}

struct Replay(VecDeque<Vec<ServerTick>>);

impl ServerLink for Replay {
    fn ticks(&mut self) -> Vec<ServerTick> {
        self.0.pop_front().unwrap_or_default()
    }
    fn send(&mut self, _: ClientInput) {}
    fn editor(&mut self, _: EditorMessage) {}
    fn is_running(&self) -> bool {
        true
    }
}

fn follow(project: Project, ticks: &[ServerTick], late: bool) {
    let mut app = run(project);
    let mut batches = VecDeque::from([ticks[..6].to_vec()]);
    if late {
        batches.push_back(vec![]);
    }
    batches.push_back(ticks[6..7 + usize::from(late)].to_vec());
    crate::server::follow(&mut app, Replay(batches));
    camera::register_history(&mut app);
    app.add_systems(
        Update,
        (crate::world::interpolate_poses, camera::read_rooms).chain(),
    );
    let draw = |app: &mut App, dt: f64, tick: u64, display: f32, turns: [bool; 2]| {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            dt / 60.,
        )));
        app.update();
        assert!(!app.world().non_send::<Engine>().authority);
        assert!(app.world().resource::<Doorways3>().receipts.is_empty());
        let link = app.world().resource::<Following>();
        assert_eq!(link.last_tick, tick);
        assert!(!link.prediction.local_baseline());
        let time = display / 60.;
        let eye = app
            .world_mut()
            .resource_mut::<camera::RoomViews>()
            .route_eye(Vec3::NEG_X, Transform::from_xyz(0.2, 0., 0.));
        close(
            eye.translation,
            Vec3::new(20., 0.2 * time, 0.) + turn(time) * Vec3::X * (0.2 + time),
        );
        let views = app.world().resource::<camera::RoomViews>();
        for (i, (name, start)) in BODIES.into_iter().enumerate() {
            let entity = id(app, name);
            assert_eq!(views.turn(entity).is_some(), turns[i], "{name} tick {tick}");
            let flight = Flight::new(name, start, 4);
            let drawn = app.world().get::<Transform>(entity).unwrap().translation;
            close(drawn, flight.position(time));
            close(pos(app, name), flight.position(tick as f32 / 60.));
        }
    };
    draw(&mut app, 1., 6, 6., [false; 2]);
    if late {
        draw(&mut app, 1., 6, 6., [false; 2]);
        draw(&mut app, 1., 8, 8., [true; 2]);
        draw(&mut app, 1., 8, 8., [false; 2]);
    } else {
        draw(&mut app, 1., 7, 6., [false; 2]);
        draw(&mut app, 0.5, 7, 6.5, [true, false]);
        draw(&mut app, 0.4, 7, 6.9, [false, true]);
        draw(&mut app, 1., 7, 7., [false; 2]);
    }
}

#[test]
fn two_moving_frame_crossings_survive_reopen_and_late_display() {
    blockloom_core::init();
    let project = fixture();
    let dir = std::env::temp_dir().join(format!("loom-two-crossings-{}", sync::new_session()));
    std::fs::create_dir(&dir).unwrap();
    save_project(&project, &dir).unwrap();
    let reopened = read_project_dir(&dir).unwrap();
    let path = dir.join("game.pack");
    GamePack::new(reopened.clone()).write(&path).unwrap();
    let packed = GamePack::read(&path).unwrap().project;
    let mut denied = reopened;
    denied.multiplayer.enabled = true;
    let error = GamePack::new(denied.clone())
        .bind_multiplayer(&dir)
        .unwrap_err();
    assert!(error.contains("single-player"), "{error}");
    for profile in [Profile::Confirmed, Profile::Rollback] {
        let rules = Rules {
            profile,
            arena: default(),
        };
        denied.multiplayer.cohort = Some(rules.clone());
        assert!(rules.validate_project(&denied).is_err());
    }
    std::fs::remove_dir_all(&dir).unwrap();

    // New authorities with separate VM thread-locals. Compare named projections only.
    let execute = |p, t| std::thread::spawn(move || simulate(p, t)).join().unwrap();
    let first = execute(project.clone(), 4);
    let second = execute(packed.clone(), 4);
    let later = execute(packed.clone(), 6);
    for (a, b) in first.iter().zip(&second) {
        assert_eq!(a.portal_interval, b.portal_interval);
        for (name, _) in BODIES {
            assert_eq!(
                a.poses.iter().find(|p| p.id == name),
                b.poses.iter().find(|p| p.id == name)
            );
        }
        assert_eq!(
            serde_json::to_vec(&a.crossings).unwrap(),
            serde_json::to_vec(&b.crossings).unwrap()
        );
    }
    assert_eq!(first[6].crossings.len(), 2);
    assert_eq!(later[6].crossings.len(), 1);
    assert_eq!(later[7].crossings[0].0, "fired");
    follow(project, &first, false);
    follow(packed, &second, true);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "launches 20 native authorities with fresh process state"]
fn compare_moving_frame_observations_in_fresh_processes() {
    let mut control = None;
    for run in 1..=20 {
        let output = blockloom_core::process::background_command(std::env::current_exe().unwrap())
            .args([
                "doorways3::multiplayer::two_moving_frame_crossings_survive_reopen_and_late_display",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("BLOCKLOOM_COMPARE_CROSSINGS", "1")
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "run {run}: {log}");
        let rows: Vec<_> = log
            .lines()
            .filter_map(|line| line.strip_prefix("portal-observation ").map(str::to_owned))
            .collect();
        assert_eq!(
            rows.len(),
            36,
            "expected 12 steps for each of three authorities"
        );
        let reference = control.get_or_insert_with(|| rows.clone());
        for (i, (actual, expected)) in rows.iter().zip(reference.iter()).enumerate() {
            assert_eq!(
                actual,
                expected,
                "run {run}, authority {}, tick {}",
                i / 12,
                i % 12 + 1
            );
        }
    }
}
