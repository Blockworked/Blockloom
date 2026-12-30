use super::*;
use bevy::camera::visibility::VisibilitySystems;
use bevy::camera::{Exposure, RenderTarget};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::view::window::screenshot::{Screenshot, ScreenshotCaptured};

pub(super) fn capture(app: &mut App, target: &Handle<Image>, name: &str) -> image::RgbImage {
    for _ in 0..5 {
        app.update();
    }
    let (send, receive) = std::sync::mpsc::channel();
    app.world_mut()
        .spawn(Screenshot::image(target.clone()))
        .observe(move |shot: On<ScreenshotCaptured>| {
            send.send(shot.image.clone()).unwrap();
        });
    let frame = (0..45)
        .find_map(|_| {
            app.update();
            receive.try_recv().ok()
        })
        .expect("cloth target never read back")
        .try_into_dynamic()
        .unwrap()
        .to_rgb8();
    if let Some(dir) = std::env::var_os("BLOCKLOOM_CLOTH_VIEWS") {
        std::fs::create_dir_all(&dir).unwrap();
        frame
            .save(std::path::PathBuf::from(dir).join(format!("{name}.png")))
            .unwrap();
    }
    frame
}

fn blue([r, g, b]: [u8; 3]) -> bool {
    b > r.saturating_add(35) && g > r.saturating_add(12)
}

pub(super) fn coverage(view: &image::RgbImage) -> [usize; 2] {
    let mut counts = [0; 2];
    for (x, _, p) in view.enumerate_pixels() {
        if blue(p.0) {
            counts[usize::from(x >= view.width() / 2)] += 1;
        }
    }
    counts
}

pub(super) fn eye(sign: f32) -> Transform {
    Transform::from_xyz(0., 0., 2.4 * sign).looking_at(Vec3::ZERO, Vec3::Y)
}
pub(super) fn sun(sign: f32) -> Transform {
    Transform::from_xyz(-1.7, 2.7, 2.7 * sign).looking_at(Vec3::ZERO, Vec3::Y)
}

pub(super) fn check_fragments(
    whole: &image::RgbImage,
    near: &image::RgbImage,
    far: &image::RgbImage,
) -> [usize; 2] {
    let mut errors = [0usize; 2];
    for (x, y, p) in whole.enumerate_pixels() {
        let a = near.get_pixel(x, y).0;
        let b = far.get_pixel(x, y).0;
        if usize::from(blue(a)) + usize::from(blue(b)) != usize::from(blue(p.0)) {
            errors[0] += 1;
        } else if blue(p.0) && p.0[2].abs_diff(if blue(a) { a[2] } else { b[2] }) > 8 {
            errors[1] += 1;
        }
    }
    assert!(
        errors[0] < 64 && errors[1] < 300,
        "silhouette and dye errors {errors:?}"
    );
    errors
}

pub(super) fn check_window(
    app: &mut App,
    reference: &image::RgbImage,
    joined: &image::RgbImage,
) -> [usize; 2] {
    use crate::doorways3::camera::DoorPanel;
    let world = app.world_mut();
    let mut windows = world.query_filtered::<Entity, With<DoorPanel>>();
    assert_eq!(windows.iter(world).count(), 1);
    let mut difference = 0;
    let mut interior = 0;
    for (x, y, p) in reference.enumerate_pixels() {
        if blue(p.0) == blue(joined.get_pixel(x, y).0) {
            continue;
        }
        difference += 1;
        if (x.saturating_sub(2)..=(x + 2).min(639)).all(|u| {
            (y.saturating_sub(2)..=(y + 2).min(359))
                .all(|v| blue(reference.get_pixel(u, v).0) == blue(p.0))
        }) {
            interior += 1;
        }
    }
    let count = reference.pixels().filter(|p| blue(p.0)).count();
    assert!(
        count > 12_000 && difference < count / 20 && interior < 32,
        "window full {count}, changed {difference}, inside {interior}"
    );
    [difference, interior]
}

fn rig(rooms: bool) -> (App, Handle<Image>, Entity, Entity) {
    with_world(|app| {
        if rooms {
            crate::doorways3::camera::register(app);
        }
        let (_, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.running = true;
        engine.paused = true;
        app.insert_engine(engine);
    })
}

pub(super) fn with_world(setup: impl FnOnce(&mut App)) -> (App, Handle<Image>, Entity, Entity) {
    let mut app = crate::plugin_arrays::tests::offscreen(|app| {
        setup(app);
        app.add_systems(
            PostUpdate,
            draw.after(bevy::transform::TransformSystems::Propagate)
                .after(VisibilitySystems::VisibilityPropagate)
                .before(VisibilitySystems::CalculateBounds)
                .before(VisibilitySystems::CheckVisibility),
        );
    });
    let mut texture = Image::new_target_texture(640, 360, TextureFormat::Rgba8UnormSrgb, None);
    texture.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(texture);
    let camera = app
        .world_mut()
        .spawn((
            Camera3d::default(),
            RenderTarget::from(target.clone()),
            Msaa::Off,
            Tonemapping::None,
            Exposure { ev100: 11. },
            Projection::Perspective(PerspectiveProjection {
                fov: 0.85,
                ..default()
            }),
            eye(1.),
        ))
        .id();
    let light = app
        .world_mut()
        .spawn((
            DirectionalLight {
                illuminance: 10_000.,
                shadow_maps_enabled: true,
                ..default()
            },
            sun(1.),
        ))
        .id();
    (app, target, camera, light)
}

#[test]
#[ignore = "needs a graphics adapter"]
fn paired_canvas_front_back_fold_and_shadow() {
    let (mut app, target, camera, light) = rig(false);
    let first = spawn(&mut app, "left", Transform::from_xyz(-0.65, 0.475, 0.));
    spawn(&mut app, "right", Transform::from_xyz(0.65, 0.475, 0.));
    let front = capture(&mut app, &target, "front");
    app.world_mut().entity_mut(camera).insert(eye(-1.));
    app.world_mut().entity_mut(light).insert(sun(-1.));
    let back = capture(&mut app, &target, "back");
    for view in [&front, &back] {
        let count = coverage(view);
        assert!(count.iter().all(|&n| n > 5_000), "blue coverage {count:?}");
        let squares = (0..8).map(|i| view.get_pixel(144 + 19 * i, 170).0[2]);
        let range = squares
            .clone()
            .max()
            .unwrap()
            .saturating_sub(squares.min().unwrap());
        assert!(range > 20, "check contrast {range}");
    }
    app.world_mut().entity_mut(camera).insert(eye(1.));
    app.world_mut().entity_mut(light).insert(sun(1.));
    // A known arc isolates mesh upload from the physics fixture.
    let spec = DeformableSurface::default();
    let mut data = frame(&spec);
    for (i, p) in data.current.iter_mut().enumerate() {
        let [x, y, _] = spec.rest(i as u32);
        let a = x / 0.48;
        *p = Vec3::new(-0.65 + 0.48 * a.sin(), 0.475 + y, 0.48 * (a.cos() - 1.));
    }
    app.world_mut().get_mut::<Surface>(first).unwrap().frame = Some(Arc::new(data));
    let fold = capture(&mut app, &target, "fold");
    let mut changes = [0; 2];
    for (x, y, p) in fold.enumerate_pixels() {
        if blue(p.0) != blue(front.get_pixel(x, y).0) {
            changes[usize::from(x >= fold.width() / 2)] += 1;
        }
    }
    assert!(
        changes[0] > 1_000 && changes[1] < 32,
        "silhouette changes {changes:?}"
    );
    let wall = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::new(6., 4., 0.05));
    let gray = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color: Color::srgb(0.7, 0.7, 0.7),
            ..default()
        });
    app.world_mut().spawn((
        Mesh3d(wall),
        MeshMaterial3d(gray),
        Transform::from_xyz(0., 0., -0.6),
    ));
    let shadow = capture(&mut app, &target, "shadow");
    let surface = sheet(&app, first);
    app.world_mut()
        .entity_mut(surface)
        .insert(bevy::light::NotShadowCaster);
    let bare = capture(&mut app, &target, "shadow-off");
    let cast = shadow
        .pixels()
        .zip(bare.pixels())
        .filter(|(lit, unlit)| !blue(lit.0) && unlit.0[0] > lit.0[0].saturating_add(15))
        .count();
    assert!(cast > 200, "cast {cast} wall pixels");
    app.world_mut().entity_mut(first).insert(Visibility::Hidden);
    let hidden = capture(&mut app, &target, "hidden");
    assert_eq!(coverage(&hidden), [0, coverage(&fold)[1]]);
}

#[test]
#[ignore = "needs a graphics adapter"]
fn portal_canvas_matches_an_unfolded_sheet_in_both_rooms_and_both_windows() {
    use crate::doorways3::{as_pose, camera::world_layers};
    use crate::world::WorldCamera;
    use bevy::light::NotShadowCaster;
    use blockloom_core::physics::doorway::Side;
    let (mut app, target, camera, light) = rig(true);
    let door = portal::install(&mut app, [0.; 3], [12., -18., 17.], 2.);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    let mut clock = Time::<Fixed>::from_hz(60.);
    clock.accumulate_overstep(Duration::from_secs_f64(0.375 / 60.));
    app.insert_resource(clock);
    app.world_mut().non_send_mut::<Engine>().paused = false;
    let actor = spawn(&mut app, "cloth", Transform::IDENTITY);
    let set_frame = |app: &mut App, split: bool| {
        let mut data = portal::moving(door, Side::A, -0.3, 0.5);
        if !split {
            data.side = None;
        }
        app.world_mut().get_mut::<Surface>(actor).unwrap().frame = Some(Arc::new(data));
    };
    let exit = as_pose(door.map(Side::A));
    let at = |room: usize, pose: Transform| {
        if room == 0 {
            return pose;
        }
        Transform::from_translation(exit.translation + exit.rotation * pose.translation)
            .with_rotation((exit.rotation * pose.rotation).normalize())
    };
    set_frame(&mut app, false);
    // Compare dye in direct light before varying shadow casters in each chart.
    app.world_mut()
        .get_mut::<DirectionalLight>(light)
        .unwrap()
        .shadow_maps_enabled = false;
    let whole = capture(&mut app, &target, "unfolded");
    set_frame(&mut app, true);
    let near = capture(&mut app, &target, "chart-a");
    let pieces = portal::parts(&app, actor);
    app.world_mut().entity_mut(camera).insert(at(1, eye(1.)));
    app.world_mut().entity_mut(light).insert(at(1, sun(1.)));
    let far = capture(&mut app, &target, "chart-b");
    check_fragments(&whole, &near, &far);
    let [a, b] = [coverage(&near), coverage(&far)];
    assert!(
        a[0] > 7_000 && b[1] > 7_000 && a[1] < 32 && b[0] < 32,
        "room coverage {a:?} {b:?}"
    );
    let wall = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::new(6., 4., 0.05));
    let gray = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color: Color::srgb(0.7, 0.7, 0.7),
            ..default()
        });
    app.world_mut()
        .get_mut::<DirectionalLight>(light)
        .unwrap()
        .shadow_maps_enabled = true;
    let screen = app
        .world_mut()
        .spawn((Mesh3d(wall), MeshMaterial3d(gray)))
        .id();
    for (i, id) in pieces.into_iter().enumerate() {
        app.world_mut().entity_mut(camera).insert(at(i, eye(1.)));
        app.world_mut().entity_mut(light).insert(at(i, sun(1.)));
        app.world_mut()
            .entity_mut(screen)
            .insert(at(i, Transform::from_xyz(0., 0., -0.6)));
        let shadow = capture(&mut app, &target, &format!("room-{i}-shadow"));
        app.world_mut().entity_mut(id).insert(NotShadowCaster);
        let clear = capture(&mut app, &target, &format!("room-{i}-unshadowed"));
        let count = shadow
            .pixels()
            .zip(clear.pixels())
            .filter(|(a, b)| !blue(a.0) && b.0[0] > a.0[0].saturating_add(15))
            .count();
        assert!(count > 200, "room {i} shadow {count}");
        app.world_mut().entity_mut(id).remove::<NotShadowCaster>();
    }
    // Block the direct sightline between sets. Only the window should show the other half.
    app.world_mut().entity_mut(screen).insert(
        Transform::from_xyz(10., 0., 0.)
            .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)),
    );
    app.world_mut()
        .get_mut::<DirectionalLight>(light)
        .unwrap()
        .shadow_maps_enabled = false;
    app.world_mut().entity_mut(light).insert(sun(1.));
    // The normal game cameras and doorway panels must also reassemble both pieces.
    for (i, x) in [-1.65, 1.65].into_iter().enumerate() {
        let oblique = Transform::from_xyz(x, 0., 1.5).looking_at(Vec3::ZERO, Vec3::Y);
        set_frame(&mut app, false);
        app.world_mut()
            .entity_mut(camera)
            .remove::<WorldCamera>()
            .insert(oblique);
        let reference = capture(&mut app, &target, &format!("room-{i}-reference"));
        set_frame(&mut app, true);
        app.world_mut()
            .entity_mut(camera)
            .insert((WorldCamera, world_layers(), at(i, oblique)));
        let joined = capture(&mut app, &target, &format!("room-{i}-window"));
        check_window(&mut app, &reference, &joined);
    }

    // A flush triangle belongs to A even for a sheet originally bound in B.
    let mut flush = portal::moving(door, Side::A, 0., 0.);
    flush.side = Some(Side::B);
    for p in &mut flush.previous {
        *p = exit.translation + exit.rotation * Vec3::new(0., p.y, p.x);
    }
    flush.current.clone_from(&flush.previous);
    app.world_mut().get_mut::<Surface>(actor).unwrap().frame = Some(Arc::new(flush));
    for (i, sign) in [-1.0_f32, 1.].into_iter().enumerate() {
        let lens = Transform::from_xyz(2.4 * sign, 0., 0.).looking_at(Vec3::ZERO, Vec3::Y);
        let key = Transform::from_xyz(2.4 * sign, 1., 1.).looking_at(Vec3::ZERO, Vec3::Y);
        app.world_mut().entity_mut(camera).insert(at(i, lens));
        app.world_mut().entity_mut(light).insert(key);
        let view = capture(&mut app, &target, &format!("room-{i}-flush"));
        let count = coverage(&view);
        assert!(count.iter().all(|&n| n > 8_000), "room {i} flush {count:?}");
        assert!(app.world().get::<Other>(sheet(&app, actor)).is_none());
    }
}
