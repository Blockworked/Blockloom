//! Shows a picture a plugin computed on the GPU where the sky would be.
//!
//! The picture goes in the slot Bevy's opaque pass draws a skybox from, after
//! [`crate::sky`] has filled it, so a project without a backdrop is untouched.

use crate::plugin_compute::ComputeLink;
use crate::world::WorldCamera;
use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::skybox::{SkyboxBindGroup, SkyboxPipelineId};
use bevy::prelude::*;
use bevy::render::render_resource::binding_types::{
    storage_buffer_read_only_sized, uniform_buffer,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::sync_component::{SyncComponent, SyncComponentPlugin};
use bevy::render::sync_world::RenderEntity;
use bevy::render::view::{ExtractedView, Msaa, ViewUniform, ViewUniforms};
use bevy::render::{
    Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems,
};
use blockloom_plugin_api::backdrop::Backdrop;

struct BackdropPlugin;

/// A camera that has the backdrop behind it.
#[derive(Component, Clone, Copy)]
struct BackdropView;

impl SyncComponent<RenderApp, BackdropPlugin> for BackdropView {
    type Target = (BackdropView, SkyboxPipelineId, SkyboxBindGroup);
}

/// The buffer the picture is in, once a plugin has one.
#[derive(Resource, Default)]
pub struct BackdropSource(pub Option<(Backdrop, wgpu::Buffer)>);

/// `Picture` in the shader, field for field.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
struct Picture {
    right: Vec4,
    up: Vec4,
    forward: Vec4,
    size: UVec4,
}

impl Picture {
    fn of(backdrop: &Backdrop) -> Option<Picture> {
        let [right, up, forward] = backdrop.basis()?.map(Vec3::from_array);
        let high = (backdrop.fov_y.to_radians() * 0.5).tan();
        let wide = high * backdrop.width as f32 / backdrop.height as f32;
        Some(Picture {
            right: (right / wide).extend(0.0),
            up: (up / high).extend(0.0),
            forward: forward.extend(backdrop.intensity),
            size: UVec4::new(backdrop.width, backdrop.height, 0, 0),
        })
    }
}

pub fn register(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    bevy::asset::embedded_asset!(app, "shaders/plugin_backdrop.wesl");
    app.add_plugins(SyncComponentPlugin::<BackdropView, BackdropPlugin>::default())
        .add_systems(PostUpdate, mark);
    app.get_sub_app_mut(RenderApp)
        .unwrap()
        .init_gpu_resource::<SpecializedRenderPipelines<BackdropPipeline>>()
        .init_resource::<BackdropSource>()
        .init_resource::<PictureUniform>()
        .add_systems(ExtractSchedule, extract)
        .add_systems(RenderStartup, init)
        .add_systems(
            Render,
            prepare
                // Once the sky has filled the slot and the kernels have run.
                .after(RenderSystems::PrepareBindGroups)
                .before(RenderSystems::Render),
        );
}

fn mark(
    mut commands: Commands,
    link: Res<ComputeLink>,
    cameras: Query<(Entity, Has<BackdropView>), With<WorldCamera>>,
) {
    let wanted = link.has_backdrop();
    for (camera, has) in &cameras {
        if wanted && !has {
            commands.entity(camera).insert(BackdropView);
        } else if !wanted && has {
            commands.entity(camera).remove::<BackdropView>();
        }
    }
}

fn extract(mut commands: Commands, views: Extract<Query<(RenderEntity, &BackdropView)>>) {
    commands.try_insert_batch(views.iter().map(|(e, v)| (e, *v)).collect::<Vec<_>>());
}

#[derive(Resource, Default)]
struct PictureUniform(UniformBuffer<Picture>);

#[derive(Resource)]
struct BackdropPipeline {
    layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
}

impl SpecializedRenderPipeline for BackdropPipeline {
    type Key = (TextureFormat, u32);

    fn specialize(&self, (format, samples): Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("plugin_backdrop".into()),
            layout: vec![self.layout.clone()],
            vertex: VertexState {
                shader: self.shader.clone(),
                entry_point: Some("vertex".into()),
                ..default()
            },
            // Only where nothing was drawn: reverse Z puts the far plane at 0.
            depth_stencil: Some(DepthStencilState {
                format: CORE_3D_DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: StencilState::default(),
                bias: DepthBiasState::default(),
            }),
            multisample: MultisampleState {
                count: samples,
                ..default()
            },
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                entry_point: Some("fragment".into()),
                targets: vec![Some(ColorTargetState {
                    format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }
    }
}

fn init(mut commands: Commands, assets: Res<AssetServer>) {
    commands.insert_resource(BackdropPipeline {
        layout: BindGroupLayoutDescriptor::new(
            "plugin_backdrop_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (
                    uniform_buffer::<ViewUniform>(true),
                    // The pass hands the slot two offsets, the view's and ours.
                    uniform_buffer::<Picture>(true),
                    storage_buffer_read_only_sized(false, None),
                ),
            ),
        ),
        shader: bevy::asset::load_embedded_asset!(assets.as_ref(), "shaders/plugin_backdrop.wesl"),
    });
}

/// Puts the picture over whatever sky the view was given.
#[allow(clippy::too_many_arguments)]
fn prepare(
    mut commands: Commands,
    source: Res<BackdropSource>,
    pipeline: Option<Res<BackdropPipeline>>,
    mut specialized: ResMut<SpecializedRenderPipelines<BackdropPipeline>>,
    cache: Res<PipelineCache>,
    view_uniforms: Res<ViewUniforms>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut uniform: ResMut<PictureUniform>,
    views: Query<(Entity, &ExtractedView, &Msaa), With<BackdropView>>,
) {
    let (Some((backdrop, pixels)), Some(pipeline), Some(view)) =
        (&source.0, pipeline, view_uniforms.uniforms.binding())
    else {
        return;
    };
    let Some(picture) = Picture::of(backdrop).filter(|_| !views.is_empty()) else {
        return;
    };
    uniform.0.set(picture);
    uniform.0.write_buffer(&device, &queue);
    let Some(picture) = uniform.0.binding() else {
        return;
    };
    let group = device.create_bind_group(
        "plugin_backdrop",
        &cache.get_bind_group_layout(&pipeline.layout),
        &BindGroupEntries::sequential((view, picture, pixels.as_entire_binding())),
    );
    for (entity, view, msaa) in &views {
        let id = specialized.specialize(&cache, &pipeline, (view.target_format, msaa.samples()));
        // The sky stays until the pipeline is ready to draw.
        if cache.get_render_pipeline(id).is_some() {
            commands
                .entity(entity)
                .insert((SkyboxPipelineId(id), SkyboxBindGroup((group.clone(), 0))));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_spans_its_field_of_view() {
        let picture = Picture::of(&Backdrop {
            buffer: "view".into(),
            width: 200,
            height: 100,
            forward: [0.0, 0.0, -1.0],
            up: [0.0, 1.0, 0.0],
            fov_y: 90.0,
            intensity: 500.0,
        })
        .unwrap();
        // The corner of the picture lands at one on both axes.
        let corner = Vec3::new(2.0, 1.0, -1.0);
        let ahead = corner.dot(picture.forward.truncate());
        assert!((corner.dot(picture.right.truncate()) / ahead - 1.0).abs() < 1e-5);
        assert!((corner.dot(picture.up.truncate()) / ahead - 1.0).abs() < 1e-5);
        assert_eq!(picture.forward.w, 500.0);
    }
}
