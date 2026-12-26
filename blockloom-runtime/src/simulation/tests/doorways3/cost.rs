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

#[test]
#[ignore = "timing probe, run alone with --ignored --nocapture"]
fn doorway_3d_sync_cost() {
    for count in [0, 128, 1024] {
        let mut p = split_floor();
        add_boxes(&mut p, count);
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
        eprintln!(
            "{count} distant boxes, median 3D sync {:.2} us",
            samples[10]
        );
        assert_eq!(world.query::<&DoorProxy>().iter(world).count(), 2);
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
