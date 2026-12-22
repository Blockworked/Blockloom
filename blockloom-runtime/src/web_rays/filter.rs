// The desktop SVGF passes, with a sampled input and a render attachment for resolve.
use super::*;
use bevy::render::render_resource::binding_types::{texture_storage_2d, uniform_buffer_sized};
use bevy::render::view::{ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::shader::ShaderDefVal;
use std::num::NonZero;

const STEPS: usize = 5;
const FORMAT: TextureFormat = TextureFormat::Rgba16Float;

pub(super) fn register(app: &mut App) {
    app.get_sub_app_mut(RenderApp)
        .unwrap()
        .add_systems(RenderStartup, init)
        .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
        .add_systems(
            Core3d,
            run.in_set(Core3dSystems::MainPass)
                .after(draw_rays::<true>)
                .before(main_transparent_pass_3d),
        );
}

#[derive(Resource)]
struct Pipelines {
    layout: BindGroupLayoutDescriptor,
    stages: Vec<CachedComputePipelineId>,
    resolve: CachedRenderPipelineId,
}

fn init(
    mut commands: Commands,
    assets: Res<AssetServer>,
    cache: Res<PipelineCache>,
    fullscreen: Res<FullscreenShader>,
) {
    let read = || texture_2d(TextureSampleType::Float { filterable: false });
    let write = || texture_storage_2d(FORMAT, StorageTextureAccess::WriteOnly);
    let layout = BindGroupLayoutDescriptor::new(
        "web_svgf",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE | ShaderStages::FRAGMENT,
            (
                (0, read()),
                (1, texture_2d(TextureSampleType::Uint)),
                (2, texture_depth_2d()),
                (3, read()),
                (4, uniform_buffer::<ViewUniform>(true)),
                (6, uniform_buffer_sized(false, NonZero::new(16))),
                (7, read()),
                (8, read()),
                (9, read()),
                (10, write()),
                (11, write()),
                (12, write()),
                (13, read()),
                (14, write()),
            ),
        ),
    );
    let shader = super::denoise_shader(&assets);
    let mut stages = Vec::new();
    for i in 0..=STEPS {
        let mut defs = vec![
            "WEB_PATHS".into(),
            ShaderDefVal::UInt("STEP".into(), 1 << i.saturating_sub(1)),
        ];
        if i == 1 {
            defs.push("FEEDBACK".into());
        }
        let entry = if i == 0 { "temporal" } else { "atrous" };
        stages.push(cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(format!("web_svgf_{entry}_{i}").into()),
            layout: vec![layout.clone()],
            shader: shader.clone(),
            shader_defs: defs,
            entry_point: Some(entry.into()),
            ..default()
        }));
    }
    let resolve = cache.queue_render_pipeline(RenderPipelineDescriptor {
        layout: vec![layout.clone()],
        label: Some("web_svgf_resolve".into()),
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader,
            shader_defs: vec!["WEB_PATHS".into(), ShaderDefVal::UInt("STEP".into(), 1)],
            entry_point: Some("web_resolve".into()),
            targets: vec![Some(FORMAT.into())],
            ..default()
        }),
        ..default()
    });
    commands.insert_resource(Pipelines {
        layout,
        stages,
        resolve,
    });
}

#[derive(Component)]
pub(super) struct History {
    pub guide: TextureView,
    pub motion: TextureView,
    size: UVec2,
    settings: UVec4,
    frame: usize,
    filter: Option<Buffers>,
}

struct Buffers {
    color: [TextureView; 2],
    moments: [TextureView; 2],
    normals: [TextureView; 2],
    scratch: [TextureView; 2],
    uniform: Buffer,
}

fn prepare(
    mut commands: Commands,
    scene: Res<RayScene>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut views: Query<(
        Entity,
        &ExtractedView,
        &ExtractedCamera,
        Has<RayView>,
        Option<&mut History>,
    )>,
) {
    for (id, view, camera, active, mut previous) in &mut views {
        let Some(frame) = scene.frame.filter(|f| active && f.counts.x > 0) else {
            if previous.is_some() {
                commands.entity(id).remove::<History>();
            }
            continue;
        };
        let size = camera
            .physical_viewport_size
            .unwrap_or(UVec2::ONE)
            .max(UVec2::ONE);
        if let Some(h) = previous
            .as_mut()
            .filter(|h| h.size == size && h.settings == frame.counts)
        {
            h.frame = 1 - h.frame;
            if let Some(b) = &h.filter {
                queue.write_buffer(&b.uniform, 0, &0u32.to_le_bytes());
            }
            continue;
        }
        let texture = |format, usage| {
            device
                .create_texture(&TextureDescriptor {
                    label: Some("web_path_history"),
                    size: Extent3d {
                        width: size.x,
                        height: size.y,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format,
                    usage: TextureUsages::TEXTURE_BINDING | usage,
                    view_formats: &[],
                })
                .create_view(&default())
        };
        let pair = || std::array::from_fn(|_| texture(FORMAT, TextureUsages::STORAGE_BINDING));
        let filter = (frame.counts.w != 0 && view.target_format == FORMAT).then(|| Buffers {
            color: pair(),
            moments: pair(),
            normals: pair(),
            scratch: pair(),
            uniform: device.create_buffer_with_data(&BufferInitDescriptor {
                label: Some("web_svgf_settings"),
                contents: bytemuck::cast_slice(&[
                    1u32,
                    32f32.to_bits(),
                    4f32.to_bits(),
                    4f32.to_bits(),
                ]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
        });
        commands.entity(id).insert(History {
            guide: texture(TextureFormat::Rgba32Uint, TextureUsages::RENDER_ATTACHMENT),
            motion: texture(FORMAT, TextureUsages::RENDER_ATTACHMENT),
            size,
            settings: frame.counts,
            frame: 0,
            filter,
        });
    }
}

#[allow(clippy::type_complexity)]
fn run(
    view: ViewQuery<(
        &History,
        &ViewRay,
        &ViewTarget,
        &ViewPrepassTextures,
        &ViewUniformOffset,
    )>,
    pipelines: Option<Res<Pipelines>>,
    cache: Res<PipelineCache>,
    current: Res<ViewUniforms>,
    mut ctx: RenderContext,
) {
    let (history, rays, target, prepass, offset) = view.into_inner();
    let (Some(p), Some(t)) = (pipelines, history.filter.as_ref()) else {
        return;
    };
    if rays.multisampled || !rays.path || cache.get_render_pipeline(rays.pipeline).is_none() {
        return;
    }
    let (Some(depth), Some(uniforms)) = (prepass.depth_only_view(), current.uniforms.binding())
    else {
        return;
    };
    let Some(resolve) = cache.get_render_pipeline(p.resolve) else {
        return;
    };
    let Some(stages) = p
        .stages
        .iter()
        .map(|id| cache.get_compute_pipeline(*id))
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let post = target.post_process_write();
    let layout = cache.get_bind_group_layout(&p.layout);
    let now = history.frame;
    let prev = 1 - now;
    let groups = [0, 1].map(|read| {
        ctx.render_device().create_bind_group(
            "web_svgf",
            &layout,
            &BindGroupEntries::with_indices((
                (0, post.source),
                (1, &history.guide),
                (2, depth),
                (3, &history.motion),
                (4, uniforms.clone()),
                (6, t.uniform.as_entire_binding()),
                (7, &t.color[prev]),
                (8, &t.moments[prev]),
                (9, &t.normals[prev]),
                (10, &t.color[now]),
                (11, &t.moments[now]),
                (12, &t.normals[now]),
                (13, &t.scratch[read]),
                (14, &t.scratch[1 - read]),
            )),
        )
    });
    let offsets = [offset.offset];
    let mut pass = ctx
        .command_encoder()
        .begin_compute_pass(&ComputePassDescriptor {
            label: Some("web_svgf"),
            timestamp_writes: None,
        });
    for (i, stage) in stages.into_iter().enumerate() {
        pass.set_pipeline(stage);
        pass.set_bind_group(0, &groups[1 - i % 2], &offsets);
        pass.dispatch_workgroups(history.size.x.div_ceil(8), history.size.y.div_ceil(8), 1);
    }
    drop(pass);
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("web_svgf_resolve"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(resolve);
    pass.set_bind_group(0, &groups[STEPS % 2], &offsets);
    pass.draw(0..3, 0..1);
}
