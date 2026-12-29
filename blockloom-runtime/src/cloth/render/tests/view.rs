use super::*;
use bevy::camera::visibility::VisibilitySystems;
use bevy::camera::{Exposure, RenderTarget};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::view::window::screenshot::{Screenshot, ScreenshotCaptured};

fn capture(app: &mut App, target: &Handle<Image>, name: &str) -> image::RgbImage {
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

fn coverage(view: &image::RgbImage) -> [usize; 2] {
    let mut counts = [0; 2];
    for (x, _, p) in view.enumerate_pixels() {
        if blue(p.0) {
            counts[usize::from(x >= view.width() / 2)] += 1;
        }
    }
    counts
}

#[test]
#[ignore = "needs a graphics adapter"]
fn paired_canvas_front_back_fold_and_shadow() {
    let mut app = crate::plugin_arrays::tests::offscreen(|app| {
        let (_, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.running = true;
        engine.paused = true;
        app.insert_engine(engine).add_systems(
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
    let eye = |sign: f32| Transform::from_xyz(0., 0., 2.4 * sign).looking_at(Vec3::ZERO, Vec3::Y);
    let sun =
        |sign: f32| Transform::from_xyz(-1.7, 2.7, 2.7 * sign).looking_at(Vec3::ZERO, Vec3::Y);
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
