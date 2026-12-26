use super::*;

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "needs a graphics adapter"]
fn the_3d_template_keeps_the_crate_and_both_paddles_in_a_four_by_three_view() {
    use crate::engine::{Dimension, InsertEngine};
    use bevy::camera::RenderTarget;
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
    app.insert_engine(Engine::new(rx, Mode::ThreeD));
    crate::passes::register(&mut app);
    crate::batching::register(&mut app);
    app.init_asset::<crate::materials::GraphMaterial3d>()
        .init_resource::<crate::materials::SurfaceGlobals>()
        .add_systems(PostUpdate, crate::batching::upload_instances)
        .init_resource::<crate::performance::RenderCache>()
        .insert_resource(Dimension(Mode::ThreeD))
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
        crate::dim3::spawn_actor(&mut commands, actor).unwrap();
    }
    app.world_mut().flush();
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
    let (send, receive) = std::sync::mpsc::channel();
    app.world_mut().spawn(Screenshot::image(target)).observe(
        move |shot: On<ScreenshotCaptured>| {
            send.send(shot.image.clone()).unwrap();
        },
    );
    let frame = (0..45)
        .find_map(|_| {
            app.update();
            receive.try_recv().ok()
        })
        .expect("the 3D target never read back")
        .try_into_dynamic()
        .unwrap()
        .to_rgb8();
    if let Some(path) = std::env::var_os("BLOCKLOOM_DOORWAY_3D_FRAME") {
        frame.save(path).unwrap();
    }
    let mut crate_pixels = 0;
    let mut teal = 0;
    let mut violet = 0;
    for (x, y, pixel) in frame.enumerate_pixels() {
        let [r, g, b] = pixel.0;
        if r > 175 && g > 95 && b < 145 {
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
}
