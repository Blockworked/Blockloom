//! Pictures of a small furnished scene, as a headset's two eyes see it, for the
//! tests that compare ways of drawing it. They need a GPU or lavapipe.

use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::render_resource::{
    CachedPipelineState, PipelineCache, TextureFormat, TextureUsages,
};
use bevy::render::view::StereoTarget;
use bevy_mod_xr::camera::XrCamera;
use std::sync::{Arc, Mutex};

pub const SIZE: u32 = 192;

/// One eye's picture, four bytes a pixel.
pub type Picture = Vec<u8>;

pub struct Stage {
    pub app: App,
    pub eyes: [Entity; 2],
    pictures: [Arc<Mutex<Picture>>; 2],
}

impl Stage {
    pub fn new(msaa: Msaa) -> Self {
        Self::with_renderer(msaa, false)
    }

    fn with_renderer(msaa: Msaa, standalone: bool) -> Self {
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(bevy::window::WindowPlugin {
                    primary_window: None,
                    ..default()
                })
                .set(bevy::render::RenderPlugin {
                    synchronous_pipeline_compilation: true,
                    ..default()
                })
                .disable::<bevy::winit::WinitPlugin>()
                .disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>()
                .disable::<bevy::log::LogPlugin>()
                .disable::<bevy::audio::AudioPlugin>(),
        );
        app.register_required_components::<XrCamera, super::EyeCamera>();
        super::sun::register(&mut app);
        if standalone {
            super::native::standalone_rendering(&mut app);
            super::pair::register_views(&mut app, true);
        } else {
            super::pair::register(&mut app);
        }
        super::edges::draw(&mut app);
        app.init_resource::<crate::quality::Scaling>();
        crate::quality::scale_drawing(&mut app);
        app.finish();
        app.cleanup();
        furnish(&mut app);
        let pictures = [(); 2].map(|_| Arc::new(Mutex::new(Vec::new())));
        let eyes = [0, 1].map(|index| {
            let mut image =
                Image::new_target_texture(SIZE, SIZE, TextureFormat::Rgba8UnormSrgb, None);
            image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
            let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
            let picture = pictures[index].clone();
            app.world_mut()
                .spawn(Readback::texture(image.clone()))
                .observe(move |event: On<ReadbackComplete>| {
                    *picture.lock().unwrap() = event.data.clone();
                });
            app.world_mut().spawn(eye(index as u32, image, msaa)).id()
        });
        Self {
            app,
            eyes,
            pictures,
        }
    }

    pub fn on_both_eyes(&mut self, looks: impl Bundle + Clone) {
        for eye in self.eyes {
            self.app.world_mut().entity_mut(eye).insert(looks.clone());
        }
    }

    /// What both eyes see now.
    pub fn draw(&mut self) -> [Picture; 2] {
        for _ in 0..12 {
            self.app.update();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let render = self.app.sub_app(RenderApp).world();
        for pipeline in render.resource::<PipelineCache>().pipelines() {
            if let CachedPipelineState::Err(error) = &pipeline.state {
                panic!("{error}");
            }
        }
        self.pictures.each_ref().map(|picture| {
            let picture = picture.lock().unwrap().clone();
            assert_eq!(picture.len(), (SIZE * SIZE * 4) as usize);
            picture
        })
    }

    pub fn draws_together(&mut self) -> bool {
        let render = self.app.sub_app_mut(RenderApp).world_mut();
        render.query::<&StereoTarget>().iter(render).count() == 1
    }
}

/// How many values are more than `by` apart.
pub fn differ(one: &Picture, two: &Picture, by: u8) -> usize {
    one.iter()
        .zip(two)
        .filter(|(one, two)| one.abs_diff(**two) > by)
        .count()
}

/// A headset's eye: 90 degrees, leaning towards its own side.
fn eye(index: u32, target: Handle<Image>, msaa: Msaa) -> impl Bundle {
    let side = if index == 0 { -1.0 } else { 1.0 };
    let near = 0.1;
    let projection = bevy_mod_xr::camera::XrProjection {
        near,
        projection_matrix: Mat4::from_cols(
            Vec4::X,
            Vec4::Y,
            Vec4::new(side * 0.2, 0.0, 0.0, -1.0),
            Vec4::new(0.0, 0.0, near, 0.0),
        ),
    };
    (
        Camera3d::default(),
        bevy::camera::RenderTarget::from(target),
        Projection::custom(projection),
        XrCamera(index),
        bevy::camera::Hdr,
        bevy::core_pipeline::prepass::DepthPrepass,
        msaa,
        Transform::from_xyz(side * 0.032, 1.7, 3.0).looking_to(Vec3::NEG_Z, Vec3::Y),
    )
}

/// Opaque, cut-out and see-through things under a sun and coloured lamps.
fn furnish(app: &mut App) {
    let mesh = |app: &mut App, mesh: Mesh| {
        let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
        meshes.add(mesh)
    };
    let ground = mesh(app, Plane3d::default().mesh().size(20.0, 20.0).build());
    let ball = mesh(app, bevy::shape::Sphere::new(0.4).mesh().build());
    let block = mesh(app, Cuboid::from_size(Vec3::splat(0.7)).mesh().build());
    let mut paint = |color: Color, alpha_mode: AlphaMode| {
        app.world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                base_color: color,
                alpha_mode,
                ..default()
            })
    };
    let gray = paint(Color::srgb(0.6, 0.6, 0.6), AlphaMode::Opaque);
    let red = paint(Color::srgb(0.9, 0.2, 0.1), AlphaMode::Opaque);
    let cut = paint(Color::srgb(0.1, 0.8, 0.3), AlphaMode::Mask(0.5));
    let glass = paint(Color::srgba(0.2, 0.4, 0.9, 0.4), AlphaMode::Blend);
    app.world_mut()
        .spawn((Mesh3d(ground), MeshMaterial3d(gray)));
    for (index, x) in (-4..=4).enumerate() {
        let (mesh, paint) = match index % 3 {
            0 => (&ball, &red),
            1 => (&block, &cut),
            _ => (&ball, &glass),
        };
        app.world_mut().spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(paint.clone()),
            Transform::from_xyz(x as f32 * 0.8, 0.8, (index % 4) as f32 * -0.9),
        ));
    }
    for (x, color) in [
        (-2.5, Color::srgb(1.0, 0.3, 1.0)),
        (2.0, Color::srgb(0.2, 1.0, 1.0)),
    ] {
        app.world_mut().spawn((
            PointLight {
                color,
                intensity: 400_000.0,
                range: 3.0,
                ..default()
            },
            Transform::from_xyz(x, 1.2, 0.4),
        ));
    }
    app.world_mut().spawn((
        DirectionalLight {
            shadow_maps_enabled: true,
            illuminance: 8_000.0,
            ..default()
        },
        Transform::from_xyz(3.0, 5.0, 2.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

#[test]
#[ignore = "needs a GPU or lavapipe"]
fn standalone_eyes_keep_distinct_stable_pictures() {
    use bevy::light::cluster::ClusterConfig;
    use bevy::render::batching::gpu_preprocessing::GpuPreprocessingSupport;
    let mut stage = Stage::with_renderer(Msaa::Off, true);
    assert_eq!(
        stage
            .app
            .world()
            .resource::<crate::culling::OcclusionPolicy>()
            .width,
        96
    );
    for eye in stage.eyes {
        assert!(matches!(
            stage.app.world().get::<ClusterConfig>(eye),
            Some(ClusterConfig::FixedZ {
                total: 256,
                z_slices: 8,
                ..
            })
        ));
        stage
            .app
            .world_mut()
            .entity_mut(eye)
            .remove::<bevy::camera::Hdr>();
    }
    stage
        .app
        .world_mut()
        .resource_mut::<crate::quality::Scaling>()
        .controller
        .scale = 0.7;
    let first = stage.draw();
    assert!(!stage.draws_together());
    let render = stage.app.sub_app(RenderApp).world();
    assert!(!render.resource::<GpuPreprocessingSupport>().is_available());
    assert!(differ(&first[0], &first[1], 8) > 5_000);
    // Compare every readback. Sampling every twelfth frame misses alternating images.
    let frames = Arc::new(Mutex::new(std::collections::HashMap::new()));
    let counts = frames.clone();
    stage.app.add_observer(move |event: On<ReadbackComplete>| {
        let mut counts = counts.lock().unwrap();
        let (baseline, count) = counts
            .entry(event.entity)
            .or_insert_with(|| (event.data.clone(), 0));
        let changed = differ(baseline, &event.data, 2);
        assert!(changed < 40, "{changed} values changed on frame {count}");
        *count += 1;
    });
    stage.draw();
    let frames = frames.lock().unwrap();
    assert_eq!(frames.len(), 2);
    assert!(frames.values().all(|(_, count)| *count >= 6));
}
