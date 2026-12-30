use super::*;

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "needs a graphics adapter"]
fn the_3d_template_keeps_the_crate_and_both_paddles_in_a_four_by_three_view() {
    use crate::engine::{Dimension, InsertEngine};
    use bevy::camera::RenderTarget;
    use bevy::camera::visibility::VisibilitySystems;
    use bevy::render::view::window::screenshot::{Screenshot, ScreenshotCaptured};
    use bevy::window::ExitCondition;
    blockloom_core::init();
    let p =
        blockloom_core::physics::sample::build("doorways", "Doorways 3D", Mode::ThreeD).unwrap();
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(bevy::render::RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>(),
    );
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut engine = Engine::new(rx, Mode::ThreeD);
    crate::passes::register(&mut app);
    crate::batching::register(&mut app);
    crate::doorways3::camera::register(&mut app);
    app.init_asset::<crate::materials::GraphMaterial3d>()
        .init_resource::<crate::materials::SurfaceGlobals>()
        .add_systems(PostUpdate, crate::batching::upload_instances)
        .add_systems(
            PostUpdate,
            crate::doorways3::draw
                .after(bevy::transform::TransformSystems::Propagate)
                .after(VisibilitySystems::VisibilityPropagate)
                .before(VisibilitySystems::CalculateBounds)
                .before(VisibilitySystems::CheckVisibility),
        )
        .init_resource::<crate::performance::RenderCache>()
        .insert_resource(Dimension(Mode::ThreeD))
        .insert_resource(crate::tiles::Level::seed(&p))
        .insert_resource(crate::environment::Environment::from_world(&p.world))
        .init_resource::<crate::hdr::HdrDebug>()
        .init_resource::<crate::hdr::HdrFrame>()
        .add_systems(
            Update,
            (
                crate::dim3::realize_looks,
                crate::environment::apply_environment,
            ),
        );
    let mut image = Image::new_target_texture(
        720,
        540,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        None,
    );
    image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let mut commands = app.world_mut().commands();
    crate::dim3::spawn_scenery(&mut commands, &p.world.camera);
    for actor in &p.actors {
        let entity = crate::dim3::spawn_actor(&mut commands, actor)
            .unwrap_or_else(|| crate::world::spawn_unseen(&mut commands, actor, Mode::ThreeD));
        engine.entities.insert(actor.id.clone(), entity);
        engine.spawned.insert(actor.id.clone(), actor.clone());
    }
    crate::physics_install::install(&mut commands, &p, &engine.entities);
    let cube = engine.entities[&p.actors.iter().find(|a| a.name == "Crate").unwrap().id];
    app.world_mut().flush();
    app.insert_engine(engine);
    let world = app.world_mut();
    let camera = world
        .query_filtered::<Entity, With<Camera3d>>()
        .single(world)
        .unwrap();
    world
        .entity_mut(camera)
        .insert(RenderTarget::from(target.clone()));
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    for _ in 0..8 {
        app.update();
    }
    let capture = |app: &mut App| {
        let (send, receive) = std::sync::mpsc::channel();
        app.world_mut()
            .spawn(Screenshot::image(target.clone()))
            .observe(move |shot: On<ScreenshotCaptured>| {
                send.send(shot.image.clone()).unwrap();
            });
        (0..45)
            .find_map(|_| {
                app.update();
                receive.try_recv().ok()
            })
            .expect("the 3D target never read back")
            .try_into_dynamic()
            .unwrap()
            .to_rgb8()
    };
    let frame = capture(&mut app);
    let gold = |[r, g, b]: [u8; 3]| r > 175 && g > 95 && b < 145;
    if let Some(path) = std::env::var_os("BLOCKLOOM_DOORWAY_3D_FRAME") {
        frame.save(path).unwrap();
    }
    let mut crate_pixels = 0;
    let mut teal = 0;
    let mut violet = 0;
    for (x, y, pixel) in frame.enumerate_pixels() {
        let [r, g, b] = pixel.0;
        if gold(pixel.0) {
            assert!(
                x > 180 && x < 350 && y > 200 && y < 340,
                "stray crate pixel at {x}, {y}"
            );
            crate_pixels += 1;
        }
        if x < 150 && g > 145 && g > r.saturating_add(35) && b > 100 {
            teal += 1;
        }
        if x > 500 && y < 150 && r > 125 && b > 165 && b > g.saturating_add(18) {
            violet += 1;
        }
    }
    assert!(
        crate_pixels > 1000 && teal > 500 && violet > 500,
        "crate {crate_pixels}, teal {teal}, violet {violet}"
    );

    // Put the centre exactly on the opening, then hand the same pose to the shaft.
    let hall = Transform::from_xyz(-0.5, 0., 0.);
    let shaft = Transform::from_xyz(3., -3., 0.).with_rotation(Quat::from_mat3(&Mat3::from_cols(
        Vec3::Y,
        Vec3::NEG_Z,
        Vec3::NEG_X,
    )));
    let at = |app: &mut App, pose| {
        *app.world_mut().get_mut::<Transform>(cube).unwrap() = pose;
        for _ in 0..4 {
            app.update();
        }
        capture(app)
    };
    let first = at(&mut app, hall);
    if let Some(path) = std::env::var_os("BLOCKLOOM_DOORWAY_3D_CUT") {
        first.save(path).unwrap();
    }
    let second = at(&mut app, shaft);
    let mut halves = [0; 2];
    for (x, y, pixel) in first.enumerate_pixels() {
        if gold(pixel.0) {
            halves[usize::from(x > 470)] += 1;
        }
        if gold(pixel.0) != gold(second.get_pixel(x, y).0) {
            let changed = (x.saturating_sub(1)..=(x + 1).min(719)).all(|i| {
                (y.saturating_sub(1)..=(y + 1).min(539))
                    .all(|j| gold(first.get_pixel(i, j).0) == gold(pixel.0))
            });
            assert!(!changed, "crate moved more than one pixel at {x}, {y}");
        }
    }
    app.world_mut()
        .resource_mut::<crate::tiles::Level>()
        .rooms
        .clear();
    // Keep the reference crate inside the rim so the frame cannot hide its far half.
    let inside = [
        hall.with_translation(Vec3::new(-0.93, 0., 0.)),
        shaft.with_translation(Vec3::new(3., -2.57, 0.)),
    ];
    for (i, pose) in inside.into_iter().enumerate() {
        let full = at(&mut app, pose).pixels().filter(|p| gold(p.0)).count();
        assert!(
            full > 1000 && (full * 3 / 10..full * 7 / 10).contains(&halves[i]),
            "part {i} has {} pixels, whole {full}",
            halves[i]
        );
    }
    // At a slant the side face spans the local mesh and the camera texture.
    let eye = Transform::from_xyz(-1.9, 0.15, 1.0).looking_at(hall.translation, Vec3::Y);
    *app.world_mut().get_mut::<Transform>(camera).unwrap() = eye;
    let whole = at(&mut app, hall);
    app.insert_resource(crate::tiles::Level::seed(&p));
    let amber = |[r, g, b]: [u8; 3]| r > g.saturating_add(12) && g > b.saturating_add(10);
    let expected = whole.pixels().filter(|p| amber(p.0)).count();
    assert!(expected > 8000, "missing reference crate: {expected}");
    for (name, pose) in [("before", hall), ("after", shaft)] {
        let split = at(&mut app, pose);
        save_view(name, &split);
        let changed = whole
            .pixels()
            .zip(split.pixels())
            .filter(|(a, b)| amber(a.0) != amber(b.0))
            .count();
        assert!(
            changed * 50 < expected,
            "{name} handover: {changed} of {expected} pixels differ"
        );
    }
    *app.world_mut().get_mut::<Transform>(cube).unwrap() = Transform::from_xyz(-4.5, 0., 0.);
    *app.world_mut().get_mut::<Transform>(camera).unwrap() = Transform::from_xyz(0., 0., 6.);
    app.update();
    test_window(&mut app, camera, &capture);
    test_oblique_window(&mut app, camera, cube, capture);
}

#[cfg(not(target_arch = "wasm32"))]
fn save_view(name: &str, frame: &image::RgbImage) {
    if let Some(path) = std::env::var_os("BLOCKLOOM_DOORWAY_VIEWS") {
        frame
            .save(std::path::PathBuf::from(path).join(format!("{name}.png")))
            .unwrap();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn test_window(app: &mut App, camera: Entity, capture: impl Fn(&mut App) -> image::RgbImage) {
    use crate::doorways3::camera::DoorCamera;
    let see = |app: &mut App, name: &str, pose: Transform| {
        *app.world_mut().get_mut::<Transform>(camera).unwrap() = pose;
        for _ in 0..6 {
            app.update();
        }
        let frame = capture(app);
        save_view(name, &frame);
        frame
    };
    let hall = |x, z| Transform::from_xyz(x, 0., z).looking_to(Vec3::X, Vec3::Y);
    let shaft = Transform::from_xyz(3., -1.35, 0.).looking_to(Vec3::NEG_Y, Vec3::NEG_Z);
    let mut cameras = app.world_mut().query_filtered::<Entity, With<DoorCamera>>();
    assert_eq!(cameras.iter(app.world()).count(), 0);
    see(app, "hall", hall(-2.15, 0.));
    let view = cameras.single(app.world()).unwrap();
    see(app, "shaft", shaft);
    assert_eq!(cameras.single(app.world()).unwrap(), view);

    let block = |app: &mut App, at: Vec3, size: Vec3, color: Color| {
        let mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::from_size(size));
        let material = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                base_color: color,
                unlit: true,
                ..default()
            });
        app.world_mut()
            .spawn((
                Mesh3d(mesh),
                MeshMaterial3d(material),
                Transform::from_translation(at),
            ))
            .id()
    };
    // The green block is inside the shaft. Red is between its exit and the virtual eye.
    let green = block(
        app,
        Vec3::new(3.15, -1.5, -0.12),
        Vec3::splat(0.45),
        Color::srgb(0., 1., 0.),
    );
    let red = block(
        app,
        Vec3::new(3., -3.4, 0.),
        Vec3::new(2., 0.1, 2.),
        Color::srgb(1., 0., 0.),
    );
    let centre = |frame: &image::RgbImage| {
        let mut sum = Vec2::ZERO;
        let mut count = 0;
        for (x, y, p) in frame.enumerate_pixels() {
            let [r, g, b] = p.0;
            if g > 140 && g > r.saturating_add(65) && g > b.saturating_add(65) {
                sum += Vec2::new(x as f32, y as f32);
                count += 1;
            }
        }
        assert!(count > 500, "missing green marker: {count}");
        sum / count as f32
    };
    let frame = see(app, "forward", hall(-2.15, 0.));
    let front = centre(&frame);
    assert!(front.x < 360. && front.y < 270., "{front}");
    let shifted = centre(&see(app, "offset", hall(-2.15, -0.24)));
    assert!(shifted.x > front.x + 20., "{shifted} vs {front}");
    app.world_mut().despawn(red);
    // Read the first frame after each movement, including texture size changes.
    for (i, x) in [-2.75, -2.35, -1.9, -1.5, -1.1, -0.65, -0.51, -0.5]
        .into_iter()
        .enumerate()
    {
        *app.world_mut().get_mut::<Transform>(camera).unwrap() = hall(x, 0.);
        let frame = capture(app);
        save_view(&format!("approach-{i}"), &frame);
        let marker = centre(&frame);
        let pixels = 270. / (37.5_f32.to_radians().tan() * (1. - x));
        let expected = Vec2::new(359.5, 269.5) - pixels * Vec2::new(0.15, 0.12);
        assert!(
            marker.distance(expected) < 12.,
            "at {x}: {marker} vs {expected}"
        );
    }
    let close = centre(&see(app, "close", hall(-0.501, 0.)));
    let through = Transform::from_xyz(3., -2.999, 0.).looking_to(Vec3::Y, Vec3::NEG_Z);
    let after = centre(&see(app, "crossed", through));
    assert!(close.distance(after) < 2., "jumped from {close} to {after}");
    assert_eq!(cameras.iter(app.world()).count(), 0);

    let blocker = block(
        app,
        Vec3::new(-1., 0., 0.),
        Vec3::new(0.1, 0.6, 0.6),
        Color::srgb(1., 0., 0.),
    );
    let blocked = see(app, "occluded", hall(-2.15, 0.));
    let [r, g, _] = blocked.get_pixel(345, 258).0;
    assert!(r > g.saturating_add(80), "foreground lost: {r} {g}");
    app.world_mut().despawn(blocker);
    app.world_mut().despawn(green);
    app.world_mut()
        .resource_mut::<crate::tiles::Level>()
        .rooms
        .clear();
    see(app, "closed", hall(-2.15, 0.));
    assert_eq!(cameras.iter(app.world()).count(), 0);
}

#[test]
fn a_cut_reuses_both_meshes_and_restores_the_active_look_when_the_opening_closes() {
    use crate::batching::InstancedMaterial;
    use crate::engine::ActorId;
    use bevy::mesh::MeshTag;
    let mut p = rooms(RoomFace::Bottom);
    p.add_actor(cuboid("cube", [-0.2, 0., 0.], [1.; 3], BodyKind::Dynamic));
    let mut app = run(p);
    let cube = id(&app, "cube");
    let world = app.world_mut();
    world.init_resource::<Assets<Mesh>>();
    let original = world
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::new(1., 1., 1.));
    world.entity_mut(cube).insert((
        Mesh3d(original.clone()),
        MeshMaterial3d::<InstancedMaterial>::default(),
        MeshTag::new(17),
        InheritedVisibility::VISIBLE,
    ));
    let mut schedule = Schedule::default();
    world.init_resource::<crate::doorways3::camera::RoomViews>();
    schedule.add_systems((crate::doorways3::camera::read_rooms, crate::doorways3::draw).chain());
    schedule.run(world);
    let mut other = world.query_filtered::<Entity, (With<Mesh3d>, Without<ActorId>)>();
    let far = other.single(world).unwrap();
    assert_eq!(world.get::<MeshTag>(far).unwrap().value, 17);
    assert!(world.get::<rp::RigidBody>(far).is_none());
    assert!(world.get::<rp::Collider>(far).is_none());
    let mesh = |world: &World, e| world.get::<Mesh3d>(e).unwrap().0.clone();
    let handles = [mesh(world, cube), mesh(world, far)];
    assert!(!handles.contains(&original));
    assert_ne!(handles[0], handles[1]);
    world.get_mut::<Transform>(cube).unwrap().translation.x = -0.1;
    world.entity_mut(cube).insert(MeshTag::new(31));
    schedule.run(world);
    assert_eq!(world.get::<MeshTag>(far).unwrap().value, 31);
    assert_eq!(handles, [mesh(world, cube), mesh(world, far)]);
    assert!(
        world
            .get::<GlobalTransform>(far)
            .unwrap()
            .translation()
            .distance(Vec3::new(20., -0.1, 0.))
            < 1e-5
    );
    let replacement = world
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::new(0.8, 0.8, 0.8));
    world.entity_mut(cube).insert(Mesh3d(replacement.clone()));
    schedule.run(world);
    assert_eq!(mesh(world, cube), handles[0]);
    let links = std::mem::take(&mut world.resource_mut::<crate::tiles::Level>().rooms);
    schedule.run(world);
    assert_eq!(mesh(world, cube), replacement);
    assert!(other.iter(world).next().is_none());
    world.resource_mut::<crate::tiles::Level>().rooms = links;
    schedule.run(world);
    assert_ne!(mesh(world, cube), replacement);
    world.despawn(cube);
    schedule.run(world);
    assert!(other.iter(world).next().is_none());
}

#[test]
fn an_integrated_crossing_is_drawn_from_the_servers_two_segments() {
    replay_crossing(false, false);
}

#[test]
fn a_stopped_prefix_publishes_its_one_accepted_view_turn_once() {
    replay_crossing(true, false);
}

#[test]
fn an_integrated_translating_portal_samples_the_authoritative_interval_even_on_idle_frames() {
    replay_crossing(false, true);
}

fn replay_crossing(stop: bool, moving: bool) {
    use crate::server::{ClientInput, JsonServer, ServerLink, ServerTick};
    use blockloom_core::tilemap::ContinuousPortal;
    use blockloom_protocol::EditorMessage;
    use std::collections::VecDeque;

    let mut project = rooms(RoomFace::Back);
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    let turn = Quat::from_euler(EulerRot::XYZ, 0., 37_f32.to_radians(), 23_f32.to_radians());
    room.doorway_3d.continuous = Some(ContinuousPortal {
        to_rotation: [0., 37., 23.],
        motion: moving.then(|| blockloom_core::tilemap::PortalMotion {
            velocity: [0., 0.8, 0.],
            to_velocity: (turn * Vec3::NEG_Y * 0.4).to_array(),
            ..default()
        }),
        ..default()
    });
    hall.components.insert(ActorComponent::Room { room });
    let mut body = cuboid("cube", [-0.5, 0., 0.], [0.2; 3], BodyKind::Dynamic);
    body.graph.strands = vec![std::sync::Arc::new(Strand::with_instructions(
        0,
        0,
        vec![
            Instruction::new(InstructionKind::WhenStarted),
            Instruction::new(InstructionKind::SetVelocity {
                x: Value::number(12.),
                y: Value::number(0.),
                z: Value::number(0.),
            }),
        ],
    ))]
    .into_iter()
    .collect();
    if stop {
        // Cross the same plane a quarter tick later under an unsupported axis lock.
        let mut blocked = body.clone();
        blocked.id = "blocked".into();
        blocked.name = "Blocked".into();
        blocked.components.placement_mut().position = [-0.55, 0.7, 0.];
        project.add_actor(blocked);
    }
    project.add_actor(body);

    let mut server = JsonServer::new(Mode::ThreeD, 60., |app| {
        if stop {
            let lock = |engine: NonSend<Engine>, mut commands: Commands| {
                if let Some(&entity) = engine.entities.get("blocked") {
                    commands
                        .entity(entity)
                        .insert(rp::LockedAxes::TRANSLATION_LOCKED_Y);
                }
            };
            app.add_systems(
                FixedUpdate,
                lock.after(crate::world::SimulationSet)
                    .before(rp::PhysicsSet::SyncBackend),
            );
        }
    });
    let mut ticks = Vec::new();
    for message in [
        EditorMessage::Load {
            project: Box::new(project.clone()),
            dir: None,
        },
        EditorMessage::Start,
    ] {
        server
            .editor(&blockloom_protocol::encode(&message))
            .unwrap();
    }
    for _ in 0..10 {
        for json in server.step().unwrap() {
            ticks.push(serde_json::from_str::<ServerTick>(&json).unwrap());
        }
    }
    drop(server);
    let at = ticks
        .iter()
        .position(|t| !t.crossings.is_empty())
        .expect("missing receipt");
    assert_eq!(ticks.iter().map(|t| t.crossings.len()).sum::<usize>(), 1);
    assert_eq!(ticks[at].crossings[0].0, "cube");
    let mut errors = Vec::new();
    let mut pauses = Vec::new();
    for (i, tick) in ticks.iter().enumerate() {
        use blockloom_core::vm::Effect;
        for effect in &tick.effects {
            match effect {
                Effect::Error { message, .. } if message.contains("lock") => errors.push(i),
                Effect::SetPaused { paused: true } => pauses.push(i),
                _ => {}
            }
        }
    }
    let expected = stop.then_some(at).into_iter().collect::<Vec<_>>();
    assert_eq!(errors, expected);
    assert_eq!(pauses, expected);
    if moving {
        for pair in ticks[at - 1..=at + 1].windows(2) {
            let a = pair[0].portal_interval.unwrap();
            let b = pair[1].portal_interval.unwrap();
            assert!(b.follows(Some(a)));
            assert!((b.end - b.start - 1. / 60.).abs() < 0.000001);
        }
    } else {
        assert!(ticks.iter().all(|tick| tick.portal_interval.is_none()));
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
    for coalesced in [false, true] {
        let mut client = run(project.clone());
        let cube = id(&client, "cube");
        let last = at + usize::from(coalesced);
        let frames = [ticks[..at].to_vec(), ticks[at..=last].to_vec()];
        crate::server::follow(&mut client, Replay(VecDeque::from(frames)));
        crate::doorways3::camera::register_history(&mut client);
        client.add_systems(
            Update,
            (
                crate::world::interpolate_poses,
                crate::doorways3::camera::read_rooms,
            )
                .chain(),
        );
        if moving {
            client
                .world_mut()
                .entity_mut(cube)
                .insert(crate::physics_install::PoseSmoothing(
                    blockloom_core::physics::Interpolation::Extrapolate,
                ));
        }
        client.update();
        client.update();
        let target = |z: f32, time: f64| {
            Vec3::new(20., 0., 0.) + turn * Vec3::new(0., -1.2 * time as f32, z)
        };
        let check_eye = |app: &mut App, time: f64| {
            let mut views = app
                .world_mut()
                .resource_mut::<crate::doorways3::camera::RoomViews>();
            let eye = views.route_eye(Vec3::NEG_X, Transform::from_xyz(0.2, 0., 0.));
            let expected = target(0.2, time);
            assert!(
                eye.translation.abs_diff_eq(expected, 0.00001),
                "{eye:?} vs {expected:?}"
            );
        };
        let interval = ticks[last].portal_interval;
        if let Some(interval) = interval {
            check_eye(
                &mut client,
                if coalesced {
                    interval.end
                } else {
                    interval.start
                },
            );
        }
        let draw = |app: &App| app.world().get::<Transform>(cube).unwrap().translation;
        let settled = pos(&client, "cube");
        assert!(settled.x > 19.);
        if coalesced || stop {
            let turned = |app: &App| {
                app.world()
                    .resource::<crate::doorways3::camera::RoomViews>()
                    .turn(cube)
                    .is_some()
            };
            if stop {
                assert!(
                    settled.abs_diff_eq(Vec3::new(20., 0., 0.), 0.0001),
                    "{settled:?}"
                );
            }
            assert_eq!(draw(&client), settled);
            assert!(turned(&client));
            client.update();
            if let Some(interval) = interval {
                check_eye(&mut client, interval.end);
            }
            assert!(!turned(&client));
            assert_eq!(draw(&client), settled);
            continue;
        }
        // The authority is in B while the display still samples the start in A.
        assert!(
            draw(&client).abs_diff_eq(Vec3::new(-0.1, 0., 0.), 0.0001),
            "{:?}",
            draw(&client)
        );
        client.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            0.75 / 60.,
        )));
        client.update();
        let time = interval.map_or(0., |i| i.start + 0.75 * (i.end - i.start));
        if moving {
            check_eye(&mut client, time);
        }
        let expected = target(0.05, time);
        assert!(
            draw(&client).abs_diff_eq(expected, 0.0001),
            "{:?} vs {expected:?}",
            draw(&client)
        );
        assert_eq!(pos(&client, "cube"), settled);
        if let Some(interval) = interval {
            client.update();
            check_eye(&mut client, interval.end);
            assert_eq!(draw(&client), settled);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn test_oblique_window(
    app: &mut App,
    camera: Entity,
    cube: Entity,
    capture: impl Fn(&mut App) -> image::RgbImage,
) {
    use blockloom_core::tilemap::ContinuousPortal;
    // Keep the other room and the original template out of both direct fields of view.
    let source = Vec3::new(0., 48., 18.);
    let destination = Vec3::new(26., -48., -8.);
    let a = Quat::from_euler(EulerRot::XYZ, 0., 37_f32.to_radians(), 23_f32.to_radians())
        * Quat::from_rotation_y(std::f32::consts::PI);
    let b = Quat::from_euler(
        EulerRot::XYZ,
        -13_f32.to_radians(),
        -21_f32.to_radians(),
        17_f32.to_radians(),
    ) * Quat::from_rotation_y(std::f32::consts::PI);
    let world = app.world_mut();
    for (id, at, to) in [
        ("oblique-a", source - Vec3::Z * 4., "oblique-b"),
        ("oblique-b", destination + Vec3::Z * 4., ""),
    ] {
        let entity = world.spawn(Transform::from_translation(at)).id();
        world
            .non_send_mut::<Engine>()
            .entities
            .insert(id.into(), entity);
        world.resource_mut::<crate::tiles::Level>().rooms.insert(
            id.into(),
            RoomSpec {
                size: [8.; 2],
                depth: 8.,
                doorway_3d: RoomDoorway3 {
                    face: RoomFace::Front,
                    to_face: RoomFace::Back,
                    to: to.into(),
                    continuous: (!to.is_empty()).then_some(ContinuousPortal {
                        rotation: [0., 37., 23.],
                        to_rotation: [-13., -21., 17.],
                        ..default()
                    }),
                    ..default()
                },
                ..default()
            },
        );
    }
    let eye = Transform::from_translation(source + a * Vec3::Z * 2.5).with_rotation(a);
    world.entity_mut(camera).insert((eye, Msaa::Off));
    let marker = |world: &mut World, p: Transform, size: Vec3, color: Color| {
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::from_size(size));
        let material = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                base_color: color,
                unlit: true,
                ..default()
            });
        world
            .spawn((Mesh3d(mesh), MeshMaterial3d(material), p))
            .id()
    };
    let offset = Vec3::new(0.17, 0.12, -1.4);
    let green = marker(
        world,
        Transform::from_translation(destination + b * offset).with_rotation(b),
        Vec3::new(0.55, 0.45, 0.04),
        Color::srgb(0., 1., 0.),
    );
    let red = marker(
        world,
        Transform::from_translation(destination + b * Vec3::Z * 0.7).with_rotation(b),
        Vec3::new(2., 2., 0.05),
        Color::srgb(1., 0., 0.),
    );
    let read = |app: &mut App, name: &str| {
        for _ in 0..6 {
            app.update();
        }
        let frame = capture(app);
        save_view(name, &frame);
        frame
    };
    let centroid = |frame: &image::RgbImage| {
        let mut center = Vec2::ZERO;
        let mut count = 0;
        for (x, y, pixel) in frame.enumerate_pixels() {
            let [r, g, b] = pixel.0;
            if g > 140 && g > r.saturating_add(65) && g > b.saturating_add(65) {
                center += Vec2::new(x as f32, y as f32);
                count += 1;
            }
            if (315..415).contains(&x) && (210..300).contains(&y) {
                assert!(r < g.saturating_add(80), "wrong-side marker at ({x},{y})");
            }
        }
        assert!(count > 500, "missing marker: {count} pixels");
        center / count as f32
    };
    let through = centroid(&read(app, "tilted"));
    app.world_mut().despawn(red);
    let blocker = marker(
        app.world_mut(),
        Transform::from_translation(source + a * Vec3::Z).with_rotation(a),
        Vec3::new(0.8, 0.8, 0.04),
        Color::srgb(1., 0., 0.),
    );
    let occluded = read(app, "tilted-occlusion");
    let [r, g, _] = occluded.get_pixel(through.x as u32, through.y as u32).0;
    assert!(r > g.saturating_add(80));
    app.world_mut().despawn(blocker);
    let rooms = std::mem::take(&mut app.world_mut().resource_mut::<crate::tiles::Level>().rooms);
    *app.world_mut().get_mut::<Transform>(green).unwrap() =
        Transform::from_translation(source + a * offset).with_rotation(a);
    let unfolded = centroid(&read(app, "tilted-unfolded"));
    assert!(
        through.distance(unfolded) <= 0.5,
        "projected {through:?} vs unfolded {unfolded:?}"
    );
    app.world_mut().despawn(green);
    app.world_mut().resource_mut::<crate::tiles::Level>().rooms = rooms;

    // Force the same material pose under either owner. Its left edge overhangs the jamb.
    let parked = *app.world().get::<Transform>(cube).unwrap();
    let changed = |a: &image::RgbImage, b: &image::RgbImage| {
        a.pixels()
            .zip(b.pixels())
            .filter(|(a, b)| (0..3).any(|i| a.0[i].abs_diff(b.0[i]) > 30))
            .count()
    };
    for (side, centre, turn, eye) in [("a", source, a, 2.5), ("b", destination, b, -2.5)] {
        let focus = Vec3::new(-0.8, 0., 0.);
        *app.world_mut().get_mut::<Transform>(camera).unwrap() =
            Transform::from_translation(centre + turn * (focus + Vec3::new(0., 0.35, eye)))
                .looking_at(centre + turn * focus, turn * Vec3::Y);
        *app.world_mut().get_mut::<Transform>(cube).unwrap() = parked;
        let empty = read(app, &format!("tilted-{side}-empty"));
        // The template crate is 0.86 metres deep. At -0.43 one face lies on the lip.
        for (case, depth) in [("overhang", 0.), ("flush", -0.43)] {
            let place = |app: &mut App, room, centre, turn: Quat| {
                *app.world_mut().get_mut::<Transform>(cube).unwrap() =
                    Transform::from_translation(centre + turn * (focus + Vec3::Z * depth))
                        .with_rotation(turn);
                read(app, &format!("tilted-{side}-{case}-{room}"))
            };
            let from_a = place(app, "a", source, a);
            let from_b = place(app, "b", destination, b);
            let visible = changed(&from_a, &empty);
            let delta = changed(&from_a, &from_b);
            assert!(
                visible > 500 && delta * 50 < visible,
                "{side} {case} changed {delta} of {visible} visible pixels on handover"
            );
            if side == "a" {
                // Matching owners alone would miss a face lost to the panel in both frames.
                let rooms = std::mem::take(
                    &mut app.world_mut().resource_mut::<crate::tiles::Level>().rooms,
                );
                let direct = place(app, "unfolded", source, a);
                app.world_mut().resource_mut::<crate::tiles::Level>().rooms = rooms;
                let reference = changed(&direct, &empty);
                let mismatch = changed(&direct, &from_a);
                assert!(
                    reference > 8000 && mismatch * 50 < reference,
                    "{case} changed {mismatch} of {reference} pixels versus the unfolded face"
                );
            }
        }
    }

    // Keep a world-fixed marker in B. Its apparent motion in A includes both mouth velocities.
    app.init_resource::<crate::doorways3::Doorways3>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1. / 30.,
        )))
        .add_systems(Update, crate::world::interpolate_poses);
    let world = app.world_mut();
    world.non_send_mut::<Engine>().running = true;
    world.non_send_mut::<Engine>().rebuild = false;
    world
        .resource_mut::<crate::tiles::Level>()
        .rooms
        .get_mut("oblique-a")
        .unwrap()
        .doorway_3d
        .continuous
        .as_mut()
        .unwrap()
        .motion = Some(blockloom_core::tilemap::PortalMotion {
        velocity: (a * Vec3::X * 0.3).to_array(),
        to_velocity: (b * Vec3::NEG_X * 0.2).to_array(),
        ..default()
    });
    world
        .run_system_once(crate::doorways3::before_motor)
        .unwrap();
    let fixed = Transform::from_translation(destination + b * offset).with_rotation(b);
    let green = marker(
        world,
        fixed,
        Vec3::new(0.55, 0.45, 0.04),
        Color::srgb(0., 1., 0.),
    );
    for (label, t, displacement) in [("leg", 0.5, 0.5), ("turn", 2., 1.5)] {
        let world = app.world_mut();
        {
            let mut doors = world.resource_mut::<crate::doorways3::Doorways3>();
            doors.elapsed = t;
            doors.previous_elapsed = t;
        }
        *world.get_mut::<Transform>(camera).unwrap() = eye;
        *world.get_mut::<Transform>(green).unwrap() = fixed;
        let projected = centroid(&read(app, &format!("moving-{label}")));
        let shift = Vec3::X * 100.;
        let world = app.world_mut();
        *world.get_mut::<Transform>(camera).unwrap() =
            eye.with_translation(eye.translation + shift);
        *world.get_mut::<Transform>(green).unwrap() = Transform::from_translation(
            source + shift + a * (offset + Vec3::X * 0.5 * displacement),
        )
        .with_rotation(a);
        let reference = centroid(&read(app, &format!("moving-{label}-unfolded")));
        assert!(
            projected.distance(reference) <= 0.5,
            "{label}: projected {projected:?} vs unfolded {reference:?}"
        );
    }
}

#[test]
fn a_translating_mouth_recuts_a_stationary_mesh_at_the_same_time_as_a_moving_actor() {
    use crate::batching::InstancedMaterial;
    use crate::doorways3::camera;
    use crate::engine::ActorId;
    use bevy::mesh::MeshTag;
    use blockloom_core::tilemap::{ContinuousPortal, PortalMotion};
    let mut project = rooms(RoomFace::Back);
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    room.doorway_3d.continuous = Some(ContinuousPortal {
        motion: Some(PortalMotion {
            velocity: [-1., 0.3, 0.],
            to_velocity: [0., -0.2, 0.4],
            ..default()
        }),
        ..default()
    });
    hall.components.insert(ActorComponent::Room { room });
    project.add_actor(cuboid("cube", [-0.2, 0., 0.], [1.; 3], BodyKind::Dynamic));
    project.add_actor(cuboid("marker", [-2., 0., 3.], [0.2; 3], BodyKind::Dynamic));
    let mut app = run(project);
    let cube = id(&app, "cube");
    let marker = id(&app, "marker");
    let world = app.world_mut();
    let original = world
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::new(1., 1., 1.));
    world.entity_mut(cube).insert((
        Mesh3d(original),
        MeshMaterial3d::<InstancedMaterial>::default(),
        MeshTag::new(11),
        InheritedVisibility::VISIBLE,
    ));
    world
        .entity_mut(marker)
        .insert(crate::physics_install::PoseSmoothing(
            blockloom_core::physics::Interpolation::None,
        ));
    world.get_mut::<rp::Velocity>(marker).unwrap().linear = 3. * Vec3::X;
    let mut other = world.query_filtered::<Entity, (With<Mesh3d>, Without<ActorId>)>();
    camera::register_history(&mut app);
    app.add_systems(
        Update,
        (
            crate::world::interpolate_poses,
            camera::read_rooms,
            crate::doorways3::draw,
        )
            .chain(),
    );
    let mut retained = None;
    for (step, time) in [(1., 0.), (0.25, 0.25), (0.5, 0.75), (0.5, 1.25)] {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            step / 60.,
        )));
        app.update();
        let world = app.world();
        let t = time / 60_f32;
        let far = other.single(world).unwrap();
        assert_eq!(*retained.get_or_insert(far), far);
        let remote = world.get::<Transform>(far).unwrap().translation;
        let target = Vec3::new(20., -0.5 * t, -0.2 + 1.4 * t);
        assert!(
            remote.abs_diff_eq(target, 0.00001),
            "{remote:?} vs {target:?}"
        );
        let local = world.get::<Mesh3d>(cube).unwrap();
        let cut = world.resource::<Assets<Mesh>>().get(&local.0).unwrap();
        let edge = cut
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap()
            .iter()
            .map(|point| point[0])
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            (edge - (0.2 - t)).abs() < 0.00001,
            "cut at {edge} at time {t}"
        );
        let on_screen = world.get::<Transform>(marker).unwrap().translation.x;
        assert!(
            (on_screen - (-2. + 3. * t)).abs() < 0.00001,
            "{on_screen} at {t}"
        );
        assert_eq!(pos(&app, "cube"), Vec3::new(-0.2, 0., 0.));
        assert!(pos(&app, "marker").x > on_screen);
    }
}

#[test]
fn a_camera_cast_uses_the_translating_exit_without_changing_gameplay_queries() {
    use crate::doorways3::camera;
    use crate::queries::QueryAccess;
    use blockloom_core::tilemap::{ContinuousPortal, PortalMotion};

    let mut project = rooms(RoomFace::Back);
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    room.doorway_3d.continuous = Some(ContinuousPortal {
        motion: Some(PortalMotion {
            period: 2.,
            to_velocity: [0., 6., 0.],
            ..default()
        }),
        ..default()
    });
    hall.components.insert(ActorComponent::Room { room });
    project.add_actor(cuboid(
        "beam",
        [20., 0.6, 1.],
        [1., 0.04, 0.2],
        BodyKind::Static,
    ));
    let mut app = run(project);
    camera::register_history(&mut app);
    app.add_systems(
        Update,
        (crate::world::interpolate_poses, camera::read_rooms).chain(),
    );
    // Display time is 0.1 s. Physics is one step ahead, with the exit 0.1 m higher.
    for _ in 0..7 {
        app.update();
    }
    let cast = QueryRequest::Cast {
        shape: QueryShape::Ball { radius: 0.01 },
        from: [-0.5, 0., 0.],
        to: [1.5, 0., 0.],
    };
    assert!(ask(&mut app, cast.clone(), default()).hits.is_empty());
    let display = app
        .world_mut()
        .run_system_once(
            move |queries: QueryAccess, rooms: Res<camera::RoomViews>, engine: NonSend<Engine>| {
                queries.camera_scope(engine.contact_ticks, rooms.moving_geometry(), || {
                    blockloom_core::physics::query::dispatch(&cast, &default(), 1)
                })
            },
        )
        .unwrap();
    assert_eq!(display.hits.len(), 1, "{display:?}");
    assert_eq!(display.hits[0].actor, "beam");
    assert!((display.hits[0].distance - 1.39).abs() < 0.001);
}
