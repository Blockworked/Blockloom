//! Compare the two real render passes with a mesh that never goes through the cut.
use super::*;
use crate::world::{WorldCamera, WorldLight};
use bevy::camera::visibility::RenderLayers;
use view::{capture, coverage, eye, sun};

const REFERENCE: usize = 5;
const ALPHA: f32 = 0.375;

fn setup(app: &mut App) {
    let mut engine = engine();
    engine.rebuild = true;
    crate::world::begin_run(&mut engine, 0., 0.);
    app.init_resource::<crate::performance::RenderCache>()
        .init_resource::<crate::ui::UiManager>()
        .init_resource::<crate::sound::SoundState>()
        .insert_resource(Time::<Fixed>::from_hz(60.))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    crate::simulation::add_simulation(app, Mode::ThreeD, engine);
    animate(app);
    camera::register(app);
    app.add_systems(
        Update,
        crate::world::interpolate_poses.after(crate::world::rebuild_world),
    );
}

fn isolate(app: &mut App, light: Entity) {
    app.update();
    let rail = who(app, "rail");
    let outside = sheet(app, who(app, "outside"));
    let world = app.world_mut();
    // Keep only the offscreen camera and its calibrated key light.
    let mut scenery = world.query_filtered::<Entity, Or<(With<WorldCamera>, With<WorldLight>)>>();
    for id in scenery.iter(world).collect::<Vec<_>>() {
        world.despawn(id);
    }
    world.entity_mut(outside).insert(RenderLayers::none());
    world
        .entity_mut(rail)
        .insert(PoseSmoothing(Interpolation::Extrapolate));
    world
        .get_mut::<DirectionalLight>(light)
        .unwrap()
        .shadow_maps_enabled = false;
    world
        .entity_mut(light)
        .insert(RenderLayers::layer(0).with(REFERENCE));
    // Block direct sightlines between the rooms when observing through a window.
    let wall = world
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::new(0.05, 8., 8.));
    let gray = world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::default());
    world.spawn((
        Mesh3d(wall),
        MeshMaterial3d(gray),
        Transform::from_xyz(10., 0., 0.),
    ));
}

fn unfolded(app: &mut App) -> Entity {
    let actor = who(app, "canvas");
    let primary = sheet(app, actor);
    let world = app.world_mut();
    let material = world
        .get::<MeshMaterial3d<StandardMaterial>>(primary)
        .unwrap()
        .clone();
    let surface = world.get::<Surface>(actor).unwrap();
    let sheet = world.get::<Sheet>(primary).unwrap();
    let mut scratch = Scratch {
        points: reference::points(surface, ALPHA),
        ..default()
    };
    let mut mesh = grid::mesh(sheet, surface.spec.grid);
    grid::deform(&mut mesh, &sheet.triangles, surface.spec.grid, &mut scratch);
    let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
    world
        .spawn((
            Mesh3d(mesh),
            material,
            Transform::IDENTITY,
            RenderLayers::layer(REFERENCE),
        ))
        .id()
}

#[test]
#[ignore = "needs a graphics adapter"]
fn moving_curtain_matches_the_unfolded_lattice_and_both_moving_windows() {
    let (mut app, target, camera, light) = view::with_world(setup);
    isolate(&mut app, light);
    let mut errors = Errors::default();
    let mut counts = Vec::new();
    for tick in 1..=96 {
        step(&mut app, if tick == 1 { 1. + f64::from(ALPHA) } else { 1. });
        let from_b = match tick {
            14 | 74 => false,
            36 | 96 => true,
            _ => continue,
        };
        let time = interval(&app);
        errors.inspect(&app, time, ALPHA);
        // Keep a fractional overstep throughout readback. Pausing would snap to the end.
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        let instant = Instant::at(time, ALPHA);
        let reference = unfolded(&mut app);
        let shot =
            |app: &mut App, name: &str| capture(app, &target, &format!("moving-{tick:03}-{name}"));
        app.world_mut()
            .entity_mut(camera)
            .insert((RenderLayers::layer(REFERENCE), eye(1.)));
        app.world_mut().entity_mut(light).insert(sun(1.));
        let whole = shot(&mut app, "unfolded");
        app.world_mut()
            .entity_mut(camera)
            .insert(RenderLayers::layer(0));
        let near = shot(&mut app, "a");
        app.world_mut()
            .entity_mut(camera)
            .insert(instant.pose(eye(1.)));
        app.world_mut()
            .entity_mut(light)
            .insert(instant.pose(sun(1.)));
        let far = shot(&mut app, "b");
        let fragments = view::check_fragments(&whole, &near, &far);
        let visible = [&near, &far].map(|frame| coverage(frame).iter().sum::<usize>());
        assert!(visible.iter().all(|&n| n > 4000), "coverage {visible:?}");
        counts.push(visible[0]);

        // Keep even the receding, folded fabric large enough for the silhouette test.
        let x = if from_b { 1.35 } else { -1.35 };
        let oblique = Transform::from_xyz(x, 0., 1.5).looking_at(Vec3::ZERO, Vec3::Y);
        app.world_mut()
            .entity_mut(camera)
            .insert((RenderLayers::layer(REFERENCE), oblique));
        app.world_mut().entity_mut(light).insert(sun(1.));
        let expected = shot(&mut app, "reference");
        let observer = if from_b {
            instant.pose(oblique)
        } else {
            oblique
        };
        app.world_mut()
            .entity_mut(camera)
            .insert((WorldCamera, camera::world_layers(), observer));
        let joined = shot(&mut app, "window");
        let window = view::check_window(&mut app, &expected, &joined);
        eprintln!(
            "moving curtain tick {tick}: coverage {visible:?}, silhouette/dye {fragments:?}, window/interior {window:?}"
        );
        assert_eq!(time, interval(&app));
        errors.inspect(&app, time, ALPHA);
        app.world_mut().despawn(reference);
        app.world_mut().entity_mut(camera).remove::<WorldCamera>();
    }
    assert!(
        counts.iter().max().unwrap() - counts.iter().min().unwrap() > 100,
        "stale cut {counts:?}"
    );
    errors.check("rendered");
}
