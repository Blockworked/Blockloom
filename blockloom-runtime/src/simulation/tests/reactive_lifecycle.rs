use super::*;
use crate::engine::{PendingEffects, PhysicsPose};
use blockloom_core::vm::{Effect, Event};

#[path = "../../../../blockloom-core/tests/fixtures/reactive_scene.rs"]
mod reactive_scene;

use reactive_scene::STEP_SECONDS as STEP;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    PauseAndResume,
    LateCue,
    Cancel,
    LostGoal,
}

#[derive(Resource, Default)]
struct Transcript(Vec<Dispatch>);

#[derive(Debug, PartialEq)]
struct Dispatch {
    world: f64,
    wall: f64,
    effects: Vec<Effect>,
}

fn capture(_engine: NonSend<Engine>, effects: Res<PendingEffects>, mut trace: ResMut<Transcript>) {
    let (world, wall) = blockloom_core::sense::read(|s| (s.time, s.wall_time));
    trace.0.push(Dispatch {
        world,
        wall,
        effects: effects.0.clone(),
    });
}

#[derive(Debug, PartialEq)]
struct Run {
    dispatches: Vec<Dispatch>,
    positions: Vec<Vec2>,
    velocities: Vec<Vec2>,
    paused: Vec<bool>,
    running: Vec<bool>,
    exit_frames: Vec<usize>,
}

fn replay(project: &Project, scenario: Scenario, native: Option<&std::path::Path>) -> Run {
    use bevy_rapier2d::prelude::Velocity;

    let mut app = headless_built(project.clone(), Mode::TwoD, native);
    app.init_resource::<Transcript>();
    app.add_systems(
        FixedUpdate,
        (
            capture.after(SimStep::Vm).before(SimStep::Scripts),
            // The graphical player registers this same effect sink between
            // these same stages. Headless playmode tests do not add it.
            crate::overlay::apply_ui_effects
                .after(SimStep::PluginFixed)
                .before(SimStep::SavedData),
        ),
    );
    app.update();
    assert!(app.world().resource::<Transcript>().0.is_empty());
    let (player, beacon) = {
        let engine = app.world().non_send::<Engine>();
        (engine.entities["a1"], engine.entities["beacon"])
    };
    app.world_mut().non_send_mut::<Engine>().fire(Event::Click {
        actor: "watcher".into(),
    });

    let mut run = Run {
        dispatches: Vec::new(),
        positions: Vec::new(),
        velocities: Vec::new(),
        paused: Vec::new(),
        running: Vec::new(),
        exit_frames: Vec::new(),
    };
    let mut exits = app.world().resource::<Messages<AppExit>>().get_cursor();
    for frame in 0..12 {
        // Publish the simulated sensor readings as the Beacon actor's pose.
        // The player samples it through the runtime's ordinary actor reporter.
        let cue = match scenario {
            Scenario::LateCue if frame >= 3 => STEP,
            Scenario::LateCue => -1.0,
            _ if frame >= 1 => 2.0 * STEP,
            _ => -1.0,
        };
        let goal = match scenario {
            Scenario::PauseAndResume if frame >= 6 => 5.0 * STEP,
            _ if frame >= 3 => 3.0 * STEP,
            _ => 0.0,
        };
        let mut pose = app.world_mut().get_mut::<PhysicsPose>(beacon).unwrap();
        pose.0.translation.x = cue as f32;
        pose.0.translation.y = goal as f32;

        if frame == 2 {
            let element = match scenario {
                Scenario::PauseAndResume => Some("pause"),
                Scenario::Cancel => Some("cancel"),
                _ => None,
            };
            if let Some(element) = element {
                app.world_mut()
                    .non_send_mut::<Engine>()
                    .fire(Event::UiClicked { id: element.into() });
            }
        }
        app.update();
        let world = app.world();
        for exit in exits.read(world.resource::<Messages<AppExit>>()) {
            assert_eq!(*exit, AppExit::Success);
            run.exit_frames.push(frame);
        }
        run.positions.push(
            world
                .get::<PhysicsPose>(player)
                .unwrap()
                .0
                .translation
                .truncate(),
        );
        run.velocities
            .push(world.get::<Velocity>(player).unwrap().linear);
        let engine = world.non_send::<Engine>();
        assert_eq!(engine.logic.is_some(), native.is_some());
        run.paused.push(engine.paused);
        run.running.push(engine.running);
    }
    run.dispatches = app.world_mut().remove_resource::<Transcript>().unwrap().0;
    run
}

fn check_run(scenario: Scenario, run: &Run) {
    let labels: Vec<_> = run
        .dispatches
        .iter()
        .flat_map(|dispatch| {
            dispatch.effects.iter().filter_map(|effect| match effect {
                Effect::Say { actor, text } => {
                    Some((dispatch.world, actor.as_str(), text.as_str()))
                }
                _ => None,
            })
        })
        .collect();
    let watching = (STEP, "watcher", "watching");
    let watcher_tick = (4.0 * STEP, "watcher", "watcher tick");
    let zero = Vec2::ZERO;
    let forward = Vec2::new(8.0, 0.0);
    let lateral = Vec2::new(0.0, 8.0);

    match scenario {
        Scenario::PauseAndResume => {
            assert_eq!(
                labels,
                [
                    watching,
                    (3.0 * STEP, "a1", "0.625"),
                    watcher_tick,
                    (5.0 * STEP, "a1", "reacquired"),
                    (8.0 * STEP, "a1", "arrived"),
                ]
            );
            for (frame, dispatch) in run.dispatches.iter().enumerate().take(5).skip(2) {
                assert_eq!(dispatch.world, 3.0 * STEP);
                assert_eq!(dispatch.wall, (frame + 1) as f64 * STEP);
            }
            assert_eq!(&run.paused[..6], [false, false, true, true, false, false]);
            assert_eq!(&run.positions[2..=5], [Vec2::new(1.0, 2.0); 4]);
            assert_eq!(
                &run.velocities[..7],
                [forward, lateral, lateral, lateral, lateral, zero, forward]
            );
            assert_eq!(run.positions[9..], [Vec2::new(4.0, 2.0); 3]);
            assert_eq!(run.velocities[9..], [zero; 3]);
            assert!(run.running.iter().all(|running| *running));
        }
        Scenario::LateCue => {
            assert_eq!(labels, [watching, (4.0 * STEP, "a1", "late cue")]);
            assert_eq!(&run.velocities[..3], [forward; 3]);
            assert_eq!(&run.velocities[3..], [zero; 9]);
            assert_eq!(&run.positions[3..], [Vec2::new(3.0, 0.0); 9]);
        }
        Scenario::Cancel => {
            assert_eq!(labels, [watching, (3.0 * STEP, "a1", "canceled")]);
            assert!(matches!(
                run.dispatches[2].effects.as_slice(),
                [Effect::SetVelocity { velocity, .. }, Effect::Say { .. }, Effect::Stopped]
                    if *velocity == [0.0; 3]
            ));
            // The last physics step was admitted before Stop All. It uses
            // the zero velocity already requested by the cancel strand.
            assert_eq!(run.positions[1], Vec2::new(1.0, 1.0));
            assert_eq!(&run.positions[2..], [Vec2::new(1.0, 1.0); 10]);
            assert_eq!(&run.velocities[2..], [zero; 10]);
        }
        Scenario::LostGoal => {
            assert_eq!(
                labels,
                [watching, watcher_tick, (7.0 * STEP, "a1", "goal expired")]
            );
            assert_eq!(&run.velocities[..3], [forward, lateral, lateral]);
            assert_eq!(&run.velocities[3..], [zero; 9]);
            assert_eq!(&run.positions[3..], [Vec2::new(1.0, 2.0); 9]);
        }
    }
    if scenario != Scenario::PauseAndResume {
        let stop = run
            .running
            .iter()
            .position(|running| !*running)
            .expect("the world stopped");
        assert_eq!(run.dispatches[stop].effects.last(), Some(&Effect::Stopped));
        assert_eq!(run.exit_frames, [stop]);
        assert!(run.running[stop..].iter().all(|running| !*running));
        assert!(
            run.dispatches[stop + 1..]
                .iter()
                .all(|dispatch| dispatch.effects.is_empty())
        );
    } else {
        assert!(run.exit_frames.is_empty());
    }
}

#[test]
fn reactive_lifecycle_runs_through_the_headless_player() {
    let root =
        std::env::temp_dir().join(format!("blockloom-reactive-player-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let project = reactive_scene::project();
    let native = blockloom_core::script::toolchain_version().is_ok();
    for scenario in [
        Scenario::PauseAndResume,
        Scenario::LateCue,
        Scenario::Cancel,
        Scenario::LostGoal,
    ] {
        let interpreted = replay(&project, scenario, None);
        check_run(scenario, &interpreted);
        if native {
            let compiled = replay(&project, scenario, Some(&root));
            assert_eq!(interpreted, compiled, "{scenario:?}");
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn stop_all_applies_only_pre_stop_velocity_in_3d() {
    use bevy_rapier3d::prelude::Velocity;
    use blockloom_core::blocks::InstructionKind as K;
    use blockloom_core::components::ActorComponent;
    use blockloom_core::scene::{BodyKind, Physics};
    use blockloom_core::value::Value;

    let velocity = |z| K::SetVelocity {
        x: Value::number(0.0),
        y: Value::number(0.0),
        z: Value::number(z),
    };
    let mode = Mode::ThreeD;
    let mut project = Project::starter("Terminal velocity", mode);
    project.world.fixed_rate = (1.0 / STEP) as f32;
    let mut actor = Actor::new(
        "Body",
        Visual::Cuboid {
            color: "#FFFFFF".into(),
            size: [1.0; 3],
        },
    );
    actor.id = "body".into();
    actor.components.insert(ActorComponent::Body {
        physics: Physics {
            body: BodyKind::Dynamic,
            gravity_scale: 0.0,
            ..Default::default()
        },
    });
    actor.graph.push_strand(Strand::with_instructions(
        0,
        0,
        [
            K::WhenStarted,
            velocity(8.0),
            K::Wait {
                duration: Value::number(STEP),
            },
            velocity(16.0),
            velocity(0.0),
            K::StopAll,
            velocity(32.0),
        ]
        .into_iter()
        .map(Instruction::new)
        .collect::<Vec<_>>(),
    ));
    project.actors = vec![actor];

    let root = std::env::temp_dir().join(format!(
        "blockloom-terminal-velocity-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    for native in std::iter::once(None).chain(
        blockloom_core::script::toolchain_version()
            .is_ok()
            .then_some(Some(root.as_path())),
    ) {
        let mut app = headless_built(project.clone(), mode, native);
        app.add_systems(
            FixedUpdate,
            (|mut effects: ResMut<PendingEffects>| {
                if effects.0.iter().any(|e| matches!(e, Effect::Stopped)) {
                    assert!(matches!(
                        effects.0.as_slice(),
                        [Effect::SetVelocity { velocity: first, .. }, Effect::SetVelocity { velocity: last, .. }, Effect::Stopped]
                            if *first == [0.0, 0.0, 16.0] && *last == [0.0; 3]
                    ));
                    // Another host producer can append to the fixed queue.
                    effects.0.push(Effect::SetVelocity {
                        actor: "body".into(),
                        velocity: [0.0, 0.0, 64.0],
                    });
                }
            })
            .after(SimStep::Scripts)
            .before(SimStep::SavedData),
        );
        app.update();
        let body = app.world().non_send::<Engine>().entities["body"];
        app.update();
        assert_eq!(
            app.world().get::<Velocity>(body).unwrap().linear,
            Vec3::Z * 8.0
        );
        let moving_pose = app.world().get::<PhysicsPose>(body).unwrap().0.translation;
        assert_eq!(moving_pose, Vec3::Z);
        assert!(app.should_exit().is_none());

        for tick in 0..3 {
            app.update();
            assert!(!app.world().non_send::<Engine>().running);
            assert_eq!(
                app.world().get::<Velocity>(body).unwrap().linear,
                Vec3::ZERO
            );
            assert_eq!(
                app.world().get::<PhysicsPose>(body).unwrap().0.translation,
                moving_pose
            );
            if tick == 0 {
                assert_eq!(app.should_exit(), Some(AppExit::Success));
            }
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}
