//! The rim of an eye's picture. The part its lens can't show is never drawn.
//! Past the middle, a game can also have every other block of pixels left out
//! and colored from the ones around it.
//!
//! Both work by drawing those pixels into the depth first, nearest of all, so
//! nothing after them passes the depth test there.

use super::EyeCamera;
use crate::engine::Engine;
use bevy::core_pipeline::core_3d::{CORE_3D_DEPTH_FORMAT, main_opaque_pass_3d};
use bevy::core_pipeline::prepass::node::early_prepass;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::mesh::VertexBufferLayout;
use bevy::pbr::{ViewTransmissionTexture, main_transmissive_pass_3d};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::binding_types::{texture_2d, uniform_buffer};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::sync_world::RenderEntity;
use bevy::render::view::{ExtractedView, Msaa, StereoEye, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{
    Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems,
};
use std::sync::Arc;

/// What this eye's lens hides, as the headset gives it: triangles, by where
/// their corners are one meter ahead of the eye.
#[derive(Component, Clone, Debug, Default)]
pub struct Hidden(pub Arc<[Vec2]>);

/// How far from straight ahead this eye draws every pixel, as the tangent of
/// the angle.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
struct Sharp(f32);

pub fn register(app: &mut App) {
    app.add_systems(Last, choose);
    draw(app);
}

pub fn draw(app: &mut App) {
    bevy::asset::embedded_asset!(app, "../shaders/xr_edges.wesl");
    let Some(render) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render
        .init_gpu_resource::<SpecializedRenderPipelines<EdgePipeline>>()
        .init_resource::<Lenses>()
        .add_systems(RenderStartup, init_pipeline)
        .add_systems(ExtractSchedule, extract)
        .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
        .add_systems(
            Core3d,
            (
                keep_clear
                    .in_set(Core3dSystems::Prepass)
                    .before(early_prepass),
                // Glass shows what is behind it, so that has to be whole.
                fill_behind_glass
                    .in_set(Core3dSystems::MainPass)
                    .after(main_opaque_pass_3d)
                    .before(main_transmissive_pass_3d),
                // After fog and clouds, which go by depth and pass these pixels by.
                fill.in_set(Core3dSystems::EarlyPostProcess),
            ),
        );
}

fn choose(
    mut commands: Commands,
    engine: NonSend<Engine>,
    eyes: Query<(Entity, Option<&Sharp>), With<EyeCamera>>,
) {
    let sharp = engine
        .project
        .settings
        .quality
        .vr_edges
        .sharp_degrees()
        .map(|degrees| Sharp(degrees.to_radians().tan()));
    for (eye, has) in &eyes {
        match sharp {
            Some(sharp) if has != Some(&sharp) => {
                commands.entity(eye).insert(sharp);
            }
            None if has.is_some() => {
                commands.entity(eye).remove::<Sharp>();
            }
            _ => {}
        }
    }
}

/// On a drawn eye with anything to leave out.
#[derive(Component, Clone)]
struct Rim {
    hidden: Arc<[Vec2]>,
    sharp: Option<Sharp>,
}

fn extract(
    mut commands: Commands,
    eyes: Extract<Query<(RenderEntity, Option<&Hidden>, Option<&Sharp>), With<EyeCamera>>>,
) {
    for (eye, hidden, sharp) in &eyes {
        let hidden = hidden.map(|hidden| hidden.0.clone()).unwrap_or_default();
        if hidden.is_empty() && sharp.is_none() {
            commands.entity(eye).remove::<(Rim, ViewRim)>();
        } else {
            commands.entity(eye).insert(Rim {
                hidden,
                sharp: sharp.copied(),
            });
        }
    }
}

/// `Lens` in `xr_edges.wesl`, field for field.
#[derive(Clone, Copy, Debug, Default, ShaderType)]
struct Lens {
    onto: Vec4,
    size: Vec4,
}

impl Lens {
    fn new(clip_from_view: &Mat4, size: Vec2, sharp: Option<Sharp>) -> Self {
        let [x, y, z] = [0, 1, 2].map(|axis| clip_from_view.col(axis));
        Self {
            onto: Vec4::new(x.x, y.y, -z.x, -z.y),
            size: size
                .extend(sharp.map_or(f32::MAX, |sharp| sharp.0))
                .extend(0.0),
        }
    }
}

#[derive(Resource, Default)]
struct Lenses(DynamicUniformBuffer<Lens>);

/// What an eye's passes draw with.
#[derive(Component)]
struct ViewRim {
    offset: u32,
    hidden: Option<HiddenMesh>,
    hide: CachedRenderPipelineId,
    thin: Option<CachedRenderPipelineId>,
    fill: Option<CachedRenderPipelineId>,
}

#[derive(Clone)]
struct HiddenMesh {
    of: Arc<[Vec2]>,
    corners: Buffer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum EdgeKey {
    Hide { samples: u32 },
    Thin { samples: u32 },
    Fill { format: TextureFormat },
}

#[derive(Resource)]
struct EdgePipeline {
    depth: BindGroupLayoutDescriptor,
    color: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
    fullscreen: FullscreenShader,
}

fn init_pipeline(
    mut commands: Commands,
    fullscreen: Res<FullscreenShader>,
    assets: Res<AssetServer>,
) {
    commands.insert_resource(EdgePipeline {
        depth: BindGroupLayoutDescriptor::new(
            "xr_edges_depth_layout",
            &BindGroupLayoutEntries::single(
                ShaderStages::VERTEX_FRAGMENT,
                uniform_buffer::<Lens>(true),
            ),
        ),
        color: BindGroupLayoutDescriptor::new(
            "xr_edges_fill_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (
                    uniform_buffer::<Lens>(true),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                ),
            ),
        ),
        shader: assets.load(
            bevy::asset::AssetPath::from_path_buf(bevy::asset::embedded_path!(
                "../shaders/xr_edges.wesl"
            ))
            .with_source("embedded"),
        ),
        fullscreen: fullscreen.clone(),
    });
}

impl SpecializedRenderPipeline for EdgePipeline {
    type Key = EdgeKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        let vertex = |entry: &'static str, buffers| VertexState {
            shader: self.shader.clone(),
            shader_defs: Vec::new(),
            entry_point: Some(entry.into()),
            buffers,
            ..default()
        };
        let fragment = |entry: &'static str, targets| {
            Some(FragmentState {
                shader: self.shader.clone(),
                shader_defs: Vec::new(),
                entry_point: Some(entry.into()),
                targets,
                ..default()
            })
        };
        let onto_depth =
            |label: &'static str, samples, vertex, fragment| RenderPipelineDescriptor {
                label: Some(label.into()),
                layout: vec![self.depth.clone()],
                vertex,
                fragment,
                depth_stencil: Some(DepthStencilState {
                    format: CORE_3D_DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(CompareFunction::Always),
                    stencil: default(),
                    bias: default(),
                }),
                multisample: MultisampleState {
                    count: samples,
                    ..default()
                },
                ..default()
            };
        match key {
            EdgeKey::Hide { samples } => onto_depth(
                "xr_edges_hide",
                samples,
                vertex(
                    "hidden",
                    vec![VertexBufferLayout::from_vertex_formats(
                        VertexStepMode::Vertex,
                        [VertexFormat::Float32x2],
                    )],
                ),
                None,
            ),
            EdgeKey::Thin { samples } => onto_depth(
                "xr_edges_thin",
                samples,
                vertex("everywhere", Vec::new()),
                fragment("thinned", Vec::new()),
            ),
            EdgeKey::Fill { format } => RenderPipelineDescriptor {
                label: Some("xr_edges_fill".into()),
                layout: vec![self.color.clone()],
                vertex: self.fullscreen.to_vertex_state(),
                fragment: fragment(
                    "fill",
                    vec![Some(ColorTargetState {
                        format,
                        blend: None,
                        write_mask: ColorWrites::ALL,
                    })],
                ),
                ..default()
            },
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<EdgePipeline>>,
    edges: Res<EdgePipeline>,
    mut lenses: ResMut<Lenses>,
    eyes: Query<(
        Entity,
        &Rim,
        &ExtractedView,
        &ExtractedCamera,
        &Msaa,
        Option<&ViewRim>,
    )>,
) {
    lenses.0.clear();
    for (eye, rim, view, camera, msaa, had) in &eyes {
        let size = camera.physical_viewport_size.unwrap_or(UVec2::ONE);
        let samples = msaa.samples();
        let hidden = (!rim.hidden.is_empty()).then(|| {
            had.and_then(|had| had.hidden.as_ref())
                .filter(|mesh| Arc::ptr_eq(&mesh.of, &rim.hidden))
                .cloned()
                .unwrap_or_else(|| HiddenMesh {
                    of: rim.hidden.clone(),
                    corners: device.create_buffer_with_data(&BufferInitDescriptor {
                        label: Some("xr_hidden_area"),
                        contents: bytemuck::cast_slice(&rim.hidden),
                        usage: BufferUsages::VERTEX,
                    }),
                })
        });
        let mut pipeline = |key| pipelines.specialize(&cache, &edges, key);
        commands.entity(eye).insert(ViewRim {
            offset: lenses
                .0
                .push(&Lens::new(&view.clip_from_view, size.as_vec2(), rim.sharp)),
            hidden,
            hide: pipeline(EdgeKey::Hide { samples }),
            thin: rim.sharp.map(|_| pipeline(EdgeKey::Thin { samples })),
            fill: rim.sharp.map(|_| {
                pipeline(EdgeKey::Fill {
                    format: view.target_format,
                })
            }),
        });
    }
    lenses.0.write_buffer(&device, &queue);
}

/// Puts what isn't drawn into the depth, for both eyes before the left one
/// draws them together.
fn keep_clear(
    view: ViewQuery<Option<&StereoEye>, With<Rim>>,
    eyes: Query<(&ViewDepthStencilTexture, &ViewRim)>,
    edges: Option<Res<EdgePipeline>>,
    lenses: Res<Lenses>,
    cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let this = view.entity();
    let of = match view.into_inner() {
        Some(eye) if !eye.draws_both() => return,
        Some(eye) => [Some(this), Some(eye.other)],
        None => [Some(this), None],
    };
    let Some((edges, uniforms)) = edges.zip(lenses.0.binding()) else {
        return;
    };
    let bind_group = ctx.render_device().create_bind_group(
        "xr_edges",
        &cache.get_bind_group_layout(&edges.depth),
        &BindGroupEntries::single(uniforms),
    );
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    for (depth, rim) in eyes.iter_many(of.into_iter().flatten()).flatten() {
        let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("xr_edges"),
            color_attachments: &[],
            depth_stencil_attachment: Some(depth.get_attachment(StoreOp::Store)),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let span = diagnostics.pass_span(&mut pass, "xr_edges");
        // Until its fill is ready, what is thinned would show as holes.
        if let (Some(thin), Some(fill)) = (rim.thin, rim.fill)
            && let Some(thin) = cache.get_render_pipeline(thin)
            && cache.get_render_pipeline(fill).is_some()
        {
            pass.set_render_pipeline(thin);
            pass.set_bind_group(0, &bind_group, &[rim.offset]);
            pass.draw(0..3, 0..1);
        }
        if let Some(hidden) = &rim.hidden
            && let Some(hide) = cache.get_render_pipeline(rim.hide)
        {
            pass.set_render_pipeline(hide);
            pass.set_bind_group(0, &bind_group, &[rim.offset]);
            pass.set_vertex_buffer(0, hidden.corners.slice(..));
            pass.draw(0..hidden.of.len() as u32, 0..1);
        }
        span.end(&mut pass);
    }
}

fn fill_behind_glass(
    view: ViewQuery<(&ViewTarget, &ViewRim), With<ViewTransmissionTexture>>,
    edges: Option<Res<EdgePipeline>>,
    lenses: Res<Lenses>,
    cache: Res<PipelineCache>,
    ctx: RenderContext,
) {
    draw_fill(view.into_inner(), edges.as_deref(), &lenses, &cache, ctx);
}

fn fill(
    view: ViewQuery<(&ViewTarget, &ViewRim)>,
    edges: Option<Res<EdgePipeline>>,
    lenses: Res<Lenses>,
    cache: Res<PipelineCache>,
    ctx: RenderContext,
) {
    draw_fill(view.into_inner(), edges.as_deref(), &lenses, &cache, ctx);
}

fn draw_fill(
    (target, rim): (&ViewTarget, &ViewRim),
    edges: Option<&EdgePipeline>,
    lenses: &Lenses,
    cache: &PipelineCache,
    mut ctx: RenderContext,
) {
    let (Some(edges), Some(uniforms), Some(pipeline)) = (
        edges,
        lenses.0.binding(),
        rim.fill.and_then(|fill| cache.get_render_pipeline(fill)),
    ) else {
        return;
    };
    let post = target.post_process_write();
    let bind_group = ctx.render_device().create_bind_group(
        "xr_edges_fill",
        &cache.get_bind_group_layout(&edges.color),
        &BindGroupEntries::sequential((uniforms, post.source)),
    );
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("xr_edges_fill"),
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
    let span = diagnostics.pass_span(&mut pass, "xr_edges_fill");
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind_group, &[rim.offset]);
    pass.draw(0..3, 0..1);
    span.end(&mut pass);
}

#[cfg(test)]
mod tests {
    use super::super::pictures::{Picture, SIZE, Stage};
    use super::*;
    use blockloom_core::shader_lib;

    #[test]
    fn the_edges_shader_compiles() {
        shader_lib::validate(include_str!("../shaders/xr_edges.wesl"), &[])
            .unwrap_or_else(|error| panic!("{error}"));
    }

    /// A lens that leans outwards, as every headset's do.
    #[test]
    fn what_a_lens_hides_lands_where_the_eye_would_see_it() {
        let clip_from_view = Mat4::from_cols(
            Vec4::new(0.9, 0.0, 0.0, 0.0),
            Vec4::new(0.0, 0.8, 0.0, 0.0),
            Vec4::new(-0.2, 0.1, 0.0, -1.0),
            Vec4::new(0.0, 0.0, 0.1, 0.0),
        );
        let lens = Lens::new(&clip_from_view, Vec2::splat(100.0), None);
        for toward in [Vec2::ZERO, Vec2::new(0.7, -0.4), Vec2::new(-1.1, 0.9)] {
            let seen = clip_from_view
                .project_point3(toward.extend(-1.0))
                .truncate();
            let put = toward * lens.onto.xy() + lens.onto.zw();
            assert!(seen.abs_diff_eq(put, 1e-6), "{seen} {put}");
        }
    }

    fn pixels(picture: &Picture) -> impl Iterator<Item = (Vec2, &[u8])> {
        picture.chunks_exact(4).enumerate().map(|(at, color)| {
            let at = UVec2::new(at as u32 % SIZE, at as u32 / SIZE);
            (at.as_vec2() + 0.5, color)
        })
    }

    /// But for rounding, and a little noise against banding.
    fn same(one: &[u8], two: &[u8]) -> bool {
        one.iter().zip(two).all(|(one, two)| one.abs_diff(*two) < 3)
    }

    #[test]
    #[ignore = "needs a GPU or lavapipe"]
    fn only_what_a_lens_hides_is_left_out() {
        for msaa in [Msaa::Off, Msaa::Sample4] {
            let mut stage = Stage::new(msaa);
            let whole = stage.draw();
            // All below a line half way from the middle to the bottom.
            let [left, right, top, bottom] = [-3.0, 3.0, -0.5, -3.0];
            stage.on_both_eyes(Hidden(
                [
                    Vec2::new(left, top),
                    Vec2::new(right, top),
                    Vec2::new(left, bottom),
                    Vec2::new(right, top),
                    Vec2::new(right, bottom),
                    Vec2::new(left, bottom),
                ]
                .into(),
            ));
            let cut = stage.draw();
            assert!(stage.draws_together());
            let edge = SIZE as f32 * 0.75;
            for (whole, cut) in whole.iter().zip(&cut) {
                let nothing = &cut[..4];
                for ((at, whole), (_, cut)) in pixels(whole).zip(pixels(cut)) {
                    if at.y < edge {
                        assert!(same(whole, cut), "{msaa:?} at {at}");
                    } else {
                        assert!(same(cut, nothing), "{msaa:?} at {at}");
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "needs a GPU or lavapipe"]
    fn thinned_edges_look_like_whole_ones() {
        for msaa in [Msaa::Off, Msaa::Sample4] {
            let mut stage = Stage::new(msaa);
            let whole = stage.draw();
            stage.on_both_eyes(Sharp(0.4));
            let thinned = stage.draw();
            assert!(stage.draws_together());
            for (eye, (whole, thinned)) in whole.iter().zip(&thinned).enumerate() {
                // The lens leans outwards.
                let ahead = Vec2::new(if eye == 0 { 0.2 } else { -0.2 }, 0.0);
                let (mut guessed, mut off) = (0, 0.0);
                for ((at, whole), (_, thinned)) in pixels(whole).zip(pixels(thinned)) {
                    let ndc = at / SIZE as f32 * 2.0 - 1.0;
                    let block = at.as_uvec2() / 2;
                    if (block.x + block.y) % 2 == 0 || ndc.distance(ahead) < 0.39 {
                        assert!(same(whole, thinned), "{msaa:?}, eye {eye} at {at}");
                    } else if ndc.distance(ahead) > 0.41 {
                        guessed += 1;
                        off += whole
                            .iter()
                            .zip(thinned)
                            .map(|(one, two)| f32::from(one.abs_diff(*two)))
                            .sum::<f32>()
                            / 3.0;
                    }
                }
                let share = guessed as f32 / (SIZE * SIZE) as f32;
                assert!(share > 0.4, "{share} is left out");
                let off = off / guessed as f32;
                assert!(off < 2.0, "{msaa:?}, eye {eye}: {off} off on average");
            }
        }
    }
}
