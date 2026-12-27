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
    test_window(&mut app, camera, capture);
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
