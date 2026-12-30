mod loaded;
use super::*;
use std::time::Instant;

fn add_boxes(p: &mut Project, count: usize) {
    for i in 0..count {
        let y = ((i % 32) as f32 - 16.) * 0.18;
        let z = ((i / 32) as f32 - 16.) * 0.18;
        p.add_actor(cuboid(
            &format!("tile{i}"),
            [-6., y, z],
            [0.15; 3],
            BodyKind::Static,
        ));
    }
}

fn sync_cost(p: Project) -> (App, f64) {
    let mut app = run(p);
    app.update();
    let mut schedule = Schedule::default();
    schedule.add_systems(crate::doorways3::sync);
    let world = app.world_mut();
    schedule.run(world);
    let mut samples = Vec::new();
    for _ in 0..21 {
        let start = Instant::now();
        for _ in 0..50 {
            schedule.run(world);
        }
        samples.push(start.elapsed().as_secs_f64() * 1e6 / 50.);
    }
    samples.sort_by(f64::total_cmp);
    (app, samples[10])
}

#[test]
#[ignore = "timing probe, run alone with --ignored --nocapture"]
fn doorway_3d_sync_cost() {
    for count in [0, 128, 1024] {
        let mut p = split_floor();
        add_boxes(&mut p, count);
        let (mut app, time) = sync_cost(p);
        eprintln!("{count} distant boxes, median 3D sync {time:.2} us");
        let mut copies = app.world_mut().query::<&DoorProxy>();
        assert_eq!(copies.iter(app.world()).count(), 2);
    }
    for count in [1, 32, 128] {
        let mut p = rooms(RoomFace::Back);
        for i in 1..count {
            for (name, at, target) in [
                ("hall", [-4., 0., 0.], format!("vault{i}")),
                ("vault", [20., 0., 4.], String::new()),
            ] {
                let mut room = p.actor(name).unwrap().clone();
                room.id = format!("{name}{i}");
                room.components.placement_mut().position =
                    (Vec3::from(at) + Vec3::X * (i as f32 * 32.)).to_array();
                let mut spec = room.components.room().unwrap().clone();
                spec.doorway_3d.to = target;
                room.components.insert(ActorComponent::Room { room: spec });
                p.add_actor(room);
            }
        }
        let (app, time) = sync_cost(p);
        eprintln!("{count} room links, median 3D sync {time:.2} us");
        let doors = app.world().resource::<crate::doorways3::Doorways3>();
        for i in 0..count {
            let start = 32. * i as f32;
            let (d, map) = doors
                .exit(Vec3::new(start - 1., 0., 0.), Vec3::X, 2.)
                .unwrap();
            assert_eq!(d, 1.);
            assert_eq!(
                crate::doorways3::map_point(map, Vec3::X * start),
                Vec3::X * (start + 20.)
            );
        }
    }
}

fn backend(p: Project, awake: &[String]) -> (App, Schedule) {
    use rp::{PhysicsSet, RapierPhysicsPlugin};
    let mut app = run(p);
    for name in awake {
        let body = id(&app, name);
        app.world_mut()
            .entity_mut(body)
            .insert(rp::Sleeping::disabled());
    }
    app.update();
    let systems = RapierPhysicsPlugin::<crate::physics_install::d3::Hooks3>::get_systems;
    let mut schedule = Schedule::default();
    schedule.set_executor(bevy::ecs::schedule::SingleThreadedExecutor::new());
    schedule.add_systems(
        (
            crate::doorways3::sync,
            crate::constraints::d3::map_joints,
            systems(PhysicsSet::SyncBackend),
            crate::doorways3::solve,
            systems(PhysicsSet::StepSimulation),
            systems(PhysicsSet::Writeback),
            crate::doorways3::cross,
            crate::dim3::record_poses,
            crate::dim3::track_contacts,
        )
            .chain(),
    );
    (app, schedule)
}

// Time the physics schedule through delivery of the contacts for the next tick.
fn steps<const N: usize>(scenes: &mut [(App, Schedule); N]) -> [f64; N] {
    let mut times = [[0.; 17]; N];
    for batch in 0..=17 {
        for i in 0..N {
            let lane = (i + batch) % N;
            let (app, schedule) = &mut scenes[lane];
            let world = app.world_mut();
            let start = Instant::now();
            for _ in 0..16 {
                schedule.run(world);
                world.non_send_mut::<Engine>().contacts.deliver(u64::MAX);
            }
            if batch > 0 {
                times[lane][batch - 1] = start.elapsed().as_secs_f64() * 1e6 / 16.;
            }
        }
    }
    times.map(|mut samples| {
        samples.sort_by(f64::total_cmp);
        samples[8]
    })
}

#[test]
#[ignore = "timing probe, run alone with --ignored --nocapture"]
fn doorway_3d_backend_cost() {
    #[derive(PartialEq)]
    enum Floor {
        Single,
        Split,
        Turned,
    }
    for count in [0, 1024] {
        let mut scenes = [Floor::Single, Floor::Split, Floor::Turned].map(|floor| {
            let mut p = split_floor();
            if floor != Floor::Turned {
                let hall = p.actor_mut("hall").unwrap();
                let mut room = hall.components.room().unwrap().clone();
                room.doorway_3d = default();
                hall.components.insert(ActorComponent::Room { room });
                if floor == Floor::Split {
                    p.actor_mut("remote")
                        .unwrap()
                        .components
                        .placement_mut()
                        .position = [4., -0.75, 0.];
                } else {
                    p.actors.retain(|a| a.id != "local" && a.id != "remote");
                    p.add_actor(cuboid(
                        "local",
                        [0., -0.75, 0.],
                        [16., 0.5, 8.],
                        BodyKind::Static,
                    ));
                }
            }
            for actor in &mut p.actors[2..] {
                actor.components.set_physics(Physics {
                    friction: 0.5,
                    ..actor.physics()
                });
            }
            add_boxes(&mut p, count);
            backend(p, &["cube".to_owned()])
        });
        let [single, split, turned] = steps(&mut scenes);
        for (lane, (app, _)) in scenes.iter().enumerate() {
            let cube = id(app, "cube");
            assert!(!app.world().get::<rp::Sleeping>(cube).unwrap().sleeping);
            let at = pos(app, "cube");
            assert!(at.distance(Vec3::new(-0.1, 0., 0.)) < 0.01, "{lane} {at:?}");
            let engine = app.world().non_send::<Engine>();
            assert!(engine.contacts.is_touching("cube", "local"));
            assert_eq!(engine.contacts.is_touching("cube", "remote"), lane != 0);
            assert_eq!(
                app.world()
                    .resource::<crate::doorways3::Doorways3>()
                    .active(),
                lane == 2
            );
        }
        eprintln!(
            "{count} distant boxes, median 3D physics step in us, single {single:.2}, split {split:.2}, turned {turned:.2}, ratios {:.3}x / {:.3}x",
            turned / single,
            turned / split
        );
    }
}

#[test]
#[ignore = "timing probe, run alone with --ignored --nocapture"]
fn doorway_3d_pair_cost() {
    for count in [1, 16, 64] {
        let mut p = rooms(RoomFace::Back);
        let mut awake = Vec::new();
        for i in 0..count {
            let y = ((i % 8) as f32 - 3.5) * 0.25;
            let z = ((i / 8) as f32 - 3.5) * 0.25;
            for (prefix, at, size) in [
                ("a", [-0.05, y, z], [0.2, 0.14, 0.14]),
                ("b", [20. - z, y, 0.15], [0.14, 0.14, 0.2]),
            ] {
                let name = format!("{prefix}{i}");
                p.add_actor(cuboid(&name, at, size, BodyKind::Dynamic));
                awake.push(name);
            }
        }
        let mut scenes = [backend(p, &awake)];
        let [step] = steps(&mut scenes);
        let app = &scenes[0].0;
        let world = app.world();
        assert_eq!(
            world
                .resource::<crate::doorways3::Doorways3>()
                .contacts
                .current
                .len(),
            count
        );
        for name in &awake {
            assert!(!world.get::<rp::Sleeping>(id(app, name)).unwrap().sleeping);
        }
        eprintln!("{count} awake pairs, median 3D physics step {step:.2} us");
    }
}

/// Full fixed ticks. Reverse the velocity after each crossing to exercise both directions.
fn measure_physics(app: &mut App) {
    app.init_resource::<Interval>().add_systems(
        FixedUpdate,
        (
            start_step
                .after(crate::world::SimulationSet)
                .before(crate::doorways3::sync),
            end_step.after(rp::PhysicsSet::Writeback),
        ),
    );
}

#[test]
#[ignore = "timing probe, run alone with --ignored --nocapture"]
fn repeated_transfers_keep_the_owner_and_report_tail_latency() {
    use blockloom_core::tilemap::{ContinuousPortal, PortalMotion};
    for count in [0, 128, 1024] {
        for lane in ["ordinary", "crossing", "rotating"] {
            let continuous = lane != "ordinary";
            let mut project = rooms(RoomFace::Back);
            let hall = project.actor_mut("hall").unwrap();
            let mut room = hall.components.room().unwrap().clone();
            let forward = if continuous {
                room.doorway_3d.continuous = Some(ContinuousPortal {
                    to_rotation: [17., 37., -11.],
                    motion: (lane == "rotating").then_some(PortalMotion {
                        angular_velocity: [45., 0., 0.],
                        ..default()
                    }),
                    ..default()
                });
                Quat::from_euler(
                    EulerRot::XYZ,
                    17_f32.to_radians(),
                    37_f32.to_radians(),
                    -11_f32.to_radians(),
                ) * Vec3::Z
            } else {
                room.doorway_3d.to.clear();
                Vec3::X
            };
            hall.components.insert(ActorComponent::Room { room });
            add_boxes(&mut project, count);
            project.add_actor(cuboid(
                "probe",
                [-0.025, 0., 0.],
                [0.25; 3],
                BodyKind::Dynamic,
            ));
            let mut app = run(project);
            let owner = id(&app, "probe");
            measure_physics(&mut app);
            let mut samples = Vec::new();
            let mut physics = Vec::new();
            let (mut segments, mut retries) = (0, 0);
            for i in 0..544 {
                let velocity = if i % 2 == 0 { Vec3::X } else { -forward };
                launch(&mut app, "probe", velocity * 3.);
                let start = Instant::now();
                app.update();
                let cost = start.elapsed().as_secs_f64() * 1e6;
                let elapsed = app
                    .world_mut()
                    .resource_mut::<Interval>()
                    .sample
                    .take()
                    .unwrap();
                let doors = app.world().resource::<crate::doorways3::Doorways3>();
                if i >= 32 {
                    samples.push(cost);
                    physics.push(elapsed);
                    let accepted = doors.accepted_intervals.len();
                    segments = segments.max(accepted);
                    retries = retries.max(doors.last_accepted_trial - accepted);
                }
                assert_eq!(doors.stopped, None, "tick {i}");
                assert_eq!(doors.receipts.contains_key(&owner), continuous, "tick {i}");
                if i % 2 == 1 {
                    let at = pos(&app, "probe");
                    assert!(at.distance(-0.025 * Vec3::X) < 0.001, "tick {i}: {at:?}");
                }
            }
            for (kind, values) in [
                ("physics steps", &mut physics),
                ("whole ticks", &mut samples),
            ] {
                values.sort_by(f64::total_cmp);
                eprintln!(
                    "{lane}, {count} boxes, 512 {kind} in us, p50 {:.1} p95 {:.1} p99 {:.1} peak {:.1}, up to {segments} accepted intervals and {retries} retries",
                    values[255], values[486], values[506], values[511]
                );
            }
        }
    }
}

// Keep this fixture portable to the preceding runtime for before/after measurements.
#[derive(Resource, Default)]
struct Interval {
    start: Option<Instant>,
    sample: Option<f64>,
    boundaries: [f64; 5],
}

fn mark<const SLOT: usize>(mut interval: ResMut<Interval>) {
    interval.boundaries[SLOT] = interval.start.unwrap().elapsed().as_secs_f64() * 1e6;
}

fn start_step(mut interval: ResMut<Interval>) {
    assert!(interval.start.replace(Instant::now()).is_none());
}

fn end_step(mut interval: ResMut<Interval>) {
    let cost = interval.start.take().unwrap().elapsed().as_secs_f64() * 1e6;
    assert!(interval.sample.replace(cost).is_none());
}

#[test]
#[ignore = "measure per-step latency on both builds with the same native driver"]
fn compare_ordinary_and_legacy_contact_latency() {
    let phases = std::env::var("BLOCKLOOM_PHASE_COST").as_deref() == Ok("1");
    for count in [0, 1024] {
        let mut scenes = [false, true].map(|linked| {
            let mut p = split_floor();
            if !linked {
                p.actors.retain(|a| a.id == "cube");
                p.add_actor(cuboid(
                    "local",
                    [0., -0.75, 0.],
                    [16., 0.5, 8.],
                    BodyKind::Static,
                ));
            }
            add_boxes(&mut p, count);
            let mut app = run(p);
            let owner = id(&app, "cube");
            app.world_mut()
                .entity_mut(owner)
                .insert(rp::Sleeping::disabled());
            // Include the real dispatch, synchronization and solver in both builds.
            app.init_resource::<Interval>().add_systems(
                FixedUpdate,
                (
                    start_step
                        .after(crate::world::SimulationSet)
                        .before(crate::doorways3::sync),
                    end_step.after(rp::PhysicsSet::Writeback),
                ),
            );
            if phases {
                app.add_systems(
                    FixedUpdate,
                    (
                        mark::<0>
                            .after(crate::doorways3::sync)
                            .before(rp::PhysicsSet::SyncBackend),
                        mark::<1>
                            .after(rp::PhysicsSet::SyncBackend)
                            .before(crate::doorways3::solve),
                        mark::<2>
                            .after(crate::doorways3::solve)
                            .before(rp::PhysicsSet::StepSimulation),
                        mark::<3>
                            .after(rp::PhysicsSet::StepSimulation)
                            .before(rp::PhysicsSet::Writeback),
                        mark::<4>.after(rp::PhysicsSet::Writeback).before(end_step),
                    ),
                );
            }
            app
        });
        let mut segments = [
            [const { Vec::<f64>::new() }; 6],
            [const { Vec::<f64>::new() }; 6],
        ];
        let mut whole = [Vec::with_capacity(1024), Vec::with_capacity(1024)];
        let mut samples = [Vec::with_capacity(1024), Vec::with_capacity(1024)];
        for tick in 0..1088 {
            for i in 0..2 {
                let lane = (i + tick) % 2;
                let app = &mut scenes[lane];
                let start = Instant::now();
                app.update();
                let full = start.elapsed().as_secs_f64() * 1e6;
                let cost = app
                    .world_mut()
                    .resource_mut::<Interval>()
                    .sample
                    .take()
                    .unwrap();
                if tick >= 64 {
                    samples[lane].push(cost);
                    whole[lane].push(full);
                    if phases {
                        let mut last = 0.;
                        let marks = app.world().resource::<Interval>().boundaries;
                        for (time, values) in
                            marks.into_iter().chain([cost]).zip(&mut segments[lane])
                        {
                            values.push(time - last);
                            last = time;
                        }
                    }
                }
            }
        }
        for (lane, app) in scenes.iter().enumerate() {
            let contacts = &app.world().non_send::<Engine>().contacts;
            assert!(contacts.is_touching("cube", "local"));
            assert_eq!(contacts.is_touching("cube", "remote"), lane == 1);
            assert!(
                !app.world()
                    .get::<rp::Sleeping>(id(app, "cube"))
                    .unwrap()
                    .sleeping
            );
            let label = ["ordinary", "legacy"][lane];
            if phases {
                let names = ["prepare", "sync", "rows", "solve", "write", "tail"];
                for (kind, values) in names.into_iter().zip(&mut segments[lane]) {
                    values.sort_by(f64::total_cmp);
                    eprintln!(
                        "{label}, {count} boxes, {kind} us {:.3}/{:.3}/{:.3}",
                        values[511], values[972], values[1013]
                    );
                }
            }
            for (kind, values) in [
                ("physics steps", &mut samples[lane]),
                ("whole ticks", &mut whole[lane]),
            ] {
                values.sort_by(f64::total_cmp);
                eprintln!(
                    "{label}, {count} distant boxes, 1024 {kind} in us, p50 {:.2} p95 {:.2} p99 {:.2} peak {:.2}",
                    values[511], values[972], values[1013], values[1023]
                );
            }
        }
    }
}
