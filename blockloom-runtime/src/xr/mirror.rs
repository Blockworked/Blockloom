//! The window beside a headset shows what one eye saw, instead of the world
//! camera drawing the whole scene a third time.

use crate::world::WorldCamera;
use bevy::camera::RenderTarget;
use bevy::core_pipeline::{Core2d, Core2dSystems, FullscreenShader};
use bevy::prelude::*;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::binding_types::{sampler, texture_2d};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

/// The eye the window shows.
#[derive(Component, ExtractComponent, Clone, Copy, Debug, Default)]
#[extract_app(RenderApp)]
pub struct Mirrored;

/// The camera that shows it on the window.
#[derive(Component, ExtractComponent, Clone, Copy, Debug, Default)]
#[extract_app(RenderApp)]
pub struct Mirror;

pub fn register(app: &mut App) {
    if cfg!(target_os = "android") {
        app.add_systems(Last, skip_window);
        return;
    }
    app.add_systems(Last, show);
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    bevy::asset::embedded_asset!(app, "../shaders/xr_mirror.wesl");
    app.add_plugins((
        ExtractComponentPlugin::<Mirrored>::default(),
        ExtractComponentPlugin::<Mirror>::default(),
    ));
    app.sub_app_mut(RenderApp)
        .add_systems(RenderStartup, init)
        .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
        .add_systems(Core2d, draw.after(Core2dSystems::MainPass));
}

// A standalone headset has no desktop mirror, even while the eyes start or stop.
fn skip_window(mut worlds: Query<&mut Camera, With<WorldCamera>>) {
    for mut world in &mut worlds {
        if world.is_active {
            world.is_active = false;
        }
    }
}

/// While an eye draws the game, its picture takes the window over from the
/// world camera. That one keeps its place, for everything that asks where the
/// player looks from, and draws again once no eye does.
fn show(
    mut commands: Commands,
    eyes: Query<&Camera, (With<Mirrored>, Without<WorldCamera>, Without<Mirror>)>,
    mut worlds: Query<(&mut Camera, &RenderTarget), (With<WorldCamera>, Without<Mirror>)>,
    mut mirrors: Query<(&mut Camera, &mut RenderTarget), (With<Mirror>, Without<WorldCamera>)>,
) {
    // The eyes skip frames the headset doesn't want, which mustn't flicker.
    let worn = !eyes.is_empty();
    let Ok((mut world, target)) = worlds.single_mut() else {
        return;
    };
    if world.is_active == worn {
        world.is_active = !worn;
    }
    let Ok((mut mirror, mut window)) = mirrors.single_mut() else {
        if worn {
            commands.spawn((
                Mirror,
                Camera2d,
                Msaa::Off,
                target.clone(),
                Camera {
                    // After the eyes, whose picture it is.
                    order: world.order + 1,
                    ..default()
                },
            ));
        }
        return;
    };
    if mirror.is_active != worn {
        mirror.is_active = worn;
    }
    if !same(&window, target) {
        *window = target.clone();
    }
}

fn same(a: &RenderTarget, b: &RenderTarget) -> bool {
    let window = Some(Entity::PLACEHOLDER);
    a.normalize(window) == b.normalize(window)
}

#[derive(Resource)]
struct Pipelines {
    shader: Handle<Shader>,
    fullscreen: FullscreenShader,
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
}

impl SpecializedRenderPipeline for Pipelines {
    type Key = TextureFormat;

    fn specialize(&self, format: TextureFormat) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("xr_mirror".into()),
            layout: vec![self.layout.clone()],
            vertex: self.fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                targets: vec![Some(format.into())],
                ..default()
            }),
            ..default()
        }
    }
}

#[derive(Component)]
struct Pipeline(CachedRenderPipelineId);

fn init(
    mut commands: Commands,
    assets: Res<AssetServer>,
    fullscreen: Res<FullscreenShader>,
    device: Res<RenderDevice>,
) {
    commands.insert_resource(Pipelines {
        shader: bevy::asset::load_embedded_asset!(assets.as_ref(), "../shaders/xr_mirror.wesl"),
        fullscreen: fullscreen.clone(),
        layout: BindGroupLayoutDescriptor::new(
            "xr_mirror",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (
                    texture_2d(TextureSampleType::Float { filterable: true }),
                    sampler(SamplerBindingType::Filtering),
                ),
            ),
        ),
        sampler: device.create_sampler(&SamplerDescriptor {
            label: Some("xr_mirror"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..default()
        }),
    });
    commands.init_resource::<SpecializedRenderPipelines<Pipelines>>();
}

fn prepare(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    pipelines: Res<Pipelines>,
    mut specialized: ResMut<SpecializedRenderPipelines<Pipelines>>,
    views: Query<(Entity, &ViewTarget), With<Mirror>>,
) {
    for (entity, target) in &views {
        let id = specialized.specialize(&cache, &pipelines, target.main_texture_format());
        commands.entity(entity).insert(Pipeline(id));
    }
}

fn draw(
    view: ViewQuery<(&ViewTarget, &Pipeline), With<Mirror>>,
    eyes: Query<&ViewTarget, With<Mirrored>>,
    pipelines: Res<Pipelines>,
    cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let (target, pipeline) = view.into_inner();
    let (Ok(eye), Some(pipeline)) = (eyes.single(), cache.get_render_pipeline(pipeline.0)) else {
        return;
    };
    let group = ctx.render_device().create_bind_group(
        "xr_mirror",
        &cache.get_bind_group_layout(&pipelines.layout),
        &BindGroupEntries::sequential((eye.main_texture_view(), &pipelines.sampler)),
    );
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("xr_mirror"),
        color_attachments: &[Some(target.get_color_attachment())],
        ..default()
    });
    pass.set_render_pipeline(pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_skips_the_window_before_during_and_after_tracking() {
        let mut app = App::new();
        app.add_systems(Last, skip_window);
        let world = app.world_mut().spawn((WorldCamera, Camera::default())).id();
        app.update();
        assert!(!app.world().get::<Camera>(world).unwrap().is_active);
        let eye = app.world_mut().spawn((Mirrored, Camera::default())).id();
        app.update();
        assert!(app.world().get::<Camera>(eye).unwrap().is_active);
        assert!(
            app.world_mut()
                .query::<&Mirror>()
                .iter(app.world())
                .next()
                .is_none()
        );
        app.world_mut().despawn(eye);
        app.update();
        assert!(!app.world().get::<Camera>(world).unwrap().is_active);
    }

    #[test]
    fn the_window_shows_an_eye_only_while_one_draws() {
        let mut app = App::new();
        app.add_systems(Last, show);
        let world = app
            .world_mut()
            .spawn((WorldCamera, Camera::default(), RenderTarget::default()))
            .id();
        let drawing = |app: &App, entity| app.world().get::<Camera>(entity).unwrap().is_active;
        app.update();
        assert!(drawing(&app, world));

        let eye = app.world_mut().spawn((Mirrored, Camera::default())).id();
        app.update();
        let mut mirrors = app.world_mut().query_filtered::<Entity, With<Mirror>>();
        let mirror = mirrors.single(app.world()).unwrap();
        assert!(!drawing(&app, world) && drawing(&app, mirror));

        // The session ended: the game plays on in the window.
        app.world_mut().despawn(eye);
        app.update();
        assert!(drawing(&app, world) && !drawing(&app, mirror));
    }
}
