// WebGPU has no Solari acceleration structures. Trace the world meshes in a separate
// pass so forward materials keep their existing binding layouts.
mod tree;
use crate::batching::{InstanceSlot, InstanceTable, InstancedMaterial, MergedBatch};
use crate::engine::SceneDocument;
use crate::environment::Environment;
use crate::ray_tracing::{RayTracingRun, RayTracingState, wanted};
use crate::world::WorldCamera;
use bevy::camera::primitives::Aabb;
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::binding_types::storage_buffer_read_only_sized;
use bevy::render::render_resource::binding_types::{
    texture_2d, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::{ExtractedView, Msaa, ViewTarget};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use std::{collections::HashMap, sync::Arc};
use tree::{Bounds, Element};

pub fn register(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    bevy::asset::embedded_asset!(app, "shaders/web_rays.wesl");
    app.init_resource::<RayScene>()
        .add_plugins((
            ExtractComponentPlugin::<RayView>::default(),
            ExtractResourcePlugin::<RayScene>::default(),
        ))
        .add_systems(PostUpdate, collect.after(crate::batching::batch_meshes));
    app.get_sub_app_mut(RenderApp)
        .unwrap()
        .init_gpu_resource::<SpecializedRenderPipelines<RayPipeline>>()
        .init_resource::<RayUniformBuffer>()
        .init_resource::<Geometry>()
        .add_systems(RenderStartup, init_pipeline)
        .add_systems(Render, prepare_rays.in_set(RenderSystems::PrepareResources))
        .add_systems(
            Core3d,
            draw_rays
                .after(Core3dSystems::MainPass)
                .before(crate::fog::FogPass)
                .before(Core3dSystems::EarlyPostProcess)
                .before(Core3dSystems::PostProcess),
        );
}

#[derive(Component, Clone, Copy, Default, Debug, ExtractComponent)]
#[extract_app(RenderApp)]
#[extract_component_filter(With<Camera>)]
struct RayView;

#[derive(Resource, Default, Clone)]
struct RayScene {
    frame: Option<RayUniforms>,
    instances: Arc<Vec<Vec4>>,
    meshes: Arc<Vec<Vec4>>,
    cells: Arc<Vec<u32>>,
}

impl ExtractResource<RenderApp> for RayScene {
    type Source = Self;
    fn extract_resource(source: &Self) -> Self {
        source.clone()
    }
}

#[derive(Clone, Copy, Default, ShaderType)]
struct RayUniforms {
    world_from_clip: Mat4,
    camera: Vec4,
    sun: Vec4,
    sunlight: Vec4,
    ambient: Vec4,
    sky: Vec4,
    grid: Vec4,
    size: Vec4,
}

#[derive(Default)]
struct Cache {
    trees: HashMap<AssetId<Mesh>, Option<(Bounds, Vec<Vec4>)>>,
    keys: Vec<AssetId<Mesh>>,
    offsets: HashMap<AssetId<Mesh>, usize>,
}

const MAX_TRIANGLES: usize = 120_000;
const MAX_INSTANCES: usize = 512;

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn collect(
    mut commands: Commands,
    mut scene: ResMut<RayScene>,
    mut cache: Local<Cache>,
    state: Option<Res<RayTracingState>>,
    grid: Option<Res<crate::api::WebRayGrid>>,
    cameras: Query<(Entity, &GlobalTransform, Has<RayView>), With<WorldCamera>>,
    settings: (Res<SceneDocument>, Res<RayTracingRun>),
    environment: Res<Environment>,
    meshes: Res<Assets<Mesh>>,
    mut events: MessageReader<AssetEvent<Mesh>>,
    materials: Res<Assets<StandardMaterial>>,
    instanced: Res<Assets<InstancedMaterial>>,
    table: Res<InstanceTable>,
    sources: Query<
        (
            &Mesh3d,
            &GlobalTransform,
            &InheritedVisibility,
            Option<&Aabb>,
            Option<&MeshMaterial3d<StandardMaterial>>,
            Option<(&MeshMaterial3d<InstancedMaterial>, &InstanceSlot)>,
        ),
        (
            Without<MergedBatch>,
            Without<crate::fx::Particle>,
            Without<crate::fx::Ghost>,
            Without<crate::streaming::Placeholder>,
        ),
    >,
) {
    let active = state.is_some_and(|s| s.active);
    let mut eye = None;
    for (entity, transform, has) in &cameras {
        if active && !has {
            commands.entity(entity).insert(RayView);
        }
        if !active && has {
            commands.entity(entity).remove::<RayView>();
        }
        eye = Some(transform.translation());
    }
    let Some(eye) = eye.filter(|_| active) else {
        events.clear();
        if scene.frame.is_some() || !cache.trees.is_empty() {
            *cache = default();
            *scene = default();
        }
        return;
    };
    let mut dirty = false;
    for event in events.read() {
        if let AssetEvent::Modified { id } | AssetEvent::Removed { id } = event {
            dirty |= cache.trees.remove(id).is_some();
        }
    }
    let rt = wanted(&settings.0.world.lighting.ray_tracing, &settings.1);
    let range = rt.gi_distance.clamp(2., 200.);
    let mut candidates = Vec::new();
    for (mesh, transform, visible, bounds, plain, instance) in &sources {
        if !visible.get() || transform.affine().matrix3.determinant().abs() < 1e-12 {
            continue;
        }
        let distance = bounds.map_or_else(
            || eye.distance(transform.translation()),
            |a| {
                let center: Vec3 = a.center.into();
                let extent: Vec3 = a.half_extents.into();
                let Bounds(lo, hi) = Bounds(center - extent, center + extent).world(transform);
                eye.distance(eye.clamp(lo, hi))
            },
        );
        if !distance.is_finite() || distance > range * 2. {
            continue;
        }
        let (material, tint) = if let Some((handle, slot)) = instance {
            (
                instanced.get(handle.id()).map(|i| &i.base),
                table.record(slot.0).map_or(Vec4::ONE, |m| m.tint),
            )
        } else {
            (plain.and_then(|m| materials.get(m.id())), Vec4::ONE)
        };
        if material.is_some_and(|m| !matches!(m.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_)))
        {
            continue;
        }
        let color = material.map_or(Vec4::ONE, |m| m.base_color.to_linear().to_vec4()) * tint;
        let base = color.truncate().extend(material.map_or(0., |m| m.metallic));
        let glow = material.map_or(Vec4::W, |m| {
            m.emissive
                .to_vec4()
                .truncate()
                .extend(m.perceptual_roughness)
        });
        candidates.push((distance, mesh.id(), transform, base, glow));
    }
    candidates.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut keys = Vec::new();
    // Release meshes that left this scene or fell outside the tracing budget.
    let mut selected = std::collections::HashSet::new();
    let mut instances = Vec::new();
    let mut remaining = MAX_TRIANGLES;
    for (_, id, transform, base, glow) in candidates.into_iter().take(MAX_INSTANCES) {
        let Some(mesh) = meshes.get(id) else {
            continue;
        };
        if !selected.contains(&id) {
            let Some(count) = tree::triangle_count(mesh) else {
                continue;
            };
            if count > remaining {
                continue;
            }
            if cache
                .trees
                .entry(id)
                .or_insert_with(|| tree::mesh_tree(mesh))
                .is_none()
            {
                continue;
            }
            remaining -= count;
            keys.push(id);
            selected.insert(id);
        }
        let Some((bounds, _)) = cache.trees[&id].as_ref() else {
            continue;
        };
        instances.push((
            id,
            bounds.world(transform),
            transform.to_matrix().inverse().transpose(),
            base,
            glow,
        ));
    }
    cache
        .trees
        .retain(|id, tree| tree.is_none() || selected.contains(id));
    keys.sort_unstable();
    if dirty || cache.keys != keys {
        let mut data = Vec::new();
        cache.offsets.clear();
        for &id in &keys {
            cache.offsets.insert(id, data.len());
            data.extend_from_slice(&cache.trees[&id].as_ref().unwrap().1);
        }
        scene.meshes = Arc::new(data);
        cache.keys = keys;
    }
    let volume =
        grid.filter(|g| (1..=128).contains(&g.side) && g.cells.len() == (g.side as usize).pow(3));
    if instances.is_empty() && volume.is_none() {
        scene.frame = None;
        return;
    }
    if let Some(grid) = &volume {
        scene.cells = grid.cells.clone();
    } else if scene.cells.len() != 1 {
        scene.cells = Arc::new(vec![0]);
    }
    let mut items = instances
        .into_iter()
        .map(|(id, bounds, m, base, glow)| {
            Element(
                bounds,
                [
                    m.x_axis,
                    m.y_axis,
                    m.z_axis,
                    base,
                    glow,
                    Vec4::splat(cache.offsets[&id] as f32),
                ],
            )
        })
        .collect::<Vec<_>>();
    let mut nodes = Vec::new();
    if items.is_empty() {
        nodes.push(Vec4::ZERO);
        if scene.meshes.is_empty() {
            scene.meshes = Arc::new(vec![Vec4::ZERO]);
        }
    } else {
        tree::build(&mut items, 1, &mut nodes);
    }
    scene.instances = Arc::new(nodes);
    let env = &*environment;
    let rgb = |color: Color| color.to_linear().to_vec4().truncate();
    scene.frame = Some(RayUniforms {
        camera: eye.extend(range),
        sun: env
            .sun
            .direction
            .normalize_or_zero()
            .extend(rt.bounces.clamp(1, 3) as f32),
        sunlight: (rgb(env.sun.color) * (env.sun.illuminance / 3000. / std::f32::consts::PI))
            .extend(0.),
        ambient: (rgb(env.ambient_color) * (env.ambient_brightness / 64. / std::f32::consts::PI))
            .extend(0.),
        sky: rgb(env.background).extend(rt.samples as f32),
        grid: volume.map_or(Vec4::ZERO, |g| g.origin.extend(g.side as f32)),
        ..default()
    });
}

#[derive(Resource, Default)]
struct Geometry {
    cached: Arc<Vec<Vec4>>,
    triangles: Option<Buffer>,
    instances: Option<Buffer>,
    grid: Option<Buffer>,
    cells: Arc<Vec<u32>>,
}
#[derive(Resource, Default)]
struct RayUniformBuffer(DynamicUniformBuffer<RayUniforms>);

#[derive(Component)]
struct ViewRay {
    offset: u32,
    multisampled: bool,
    pipeline: CachedRenderPipelineId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct RayKey {
    multisampled: bool,
    format: TextureFormat,
}

#[derive(Resource)]
struct RayPipeline {
    layouts: [BindGroupLayoutDescriptor; 2],
    shader: Handle<bevy::shader::Shader>,
    fullscreen: FullscreenShader,
}

fn init_pipeline(
    mut commands: Commands,
    fullscreen: Res<FullscreenShader>,
    assets: Res<AssetServer>,
) {
    let layouts = [false, true].map(|multisampled| {
        let uniforms = uniform_buffer::<RayUniforms>(true);
        let screen = texture_2d(TextureSampleType::Float { filterable: false });
        let tree = || storage_buffer_read_only_sized(false, None);
        let entries = if multisampled {
            BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (
                    uniforms,
                    screen,
                    texture_depth_2d_multisampled(),
                    tree(),
                    tree(),
                    tree(),
                ),
            )
            .to_vec()
        } else {
            BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (uniforms, screen, texture_depth_2d(), tree(), tree(), tree()),
            )
            .to_vec()
        };
        BindGroupLayoutDescriptor::new("web_rays_layout", &entries)
    });
    commands.insert_resource(RayPipeline {
        layouts,
        shader: assets.load(
            bevy::asset::AssetPath::from_path_buf(bevy::asset::embedded_path!(
                "shaders/web_rays.wesl"
            ))
            .with_source("embedded"),
        ),
        fullscreen: fullscreen.clone(),
    });
}

impl SpecializedRenderPipeline for RayPipeline {
    type Key = RayKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        let shader_defs = if key.multisampled {
            vec!["MULTISAMPLED".into()]
        } else {
            Vec::new()
        };
        RenderPipelineDescriptor {
            label: Some("web_rays".into()),
            layout: vec![self.layouts[key.multisampled as usize].clone()],
            vertex: self.fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                shader_defs,
                targets: vec![Some(ColorTargetState {
                    format: key.format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn prepare_rays(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<RayPipeline>>,
    rays_pipeline: Res<RayPipeline>,
    mut buffer: ResMut<RayUniformBuffer>,
    render: Res<RayScene>,
    mut geometry: ResMut<Geometry>,
    views: Query<(Entity, &ExtractedView, &ExtractedCamera, Option<&Msaa>), With<RayView>>,
    stale: Query<Entity, (With<ViewRay>, Without<RayView>)>,
) {
    for entity in &stale {
        commands.entity(entity).remove::<ViewRay>();
    }
    buffer.0.clear();
    let Some(base) = render.frame else {
        if geometry.instances.is_some() {
            *geometry = default();
        }
        for (entity, ..) in &views {
            commands.entity(entity).remove::<ViewRay>();
        }
        return;
    };
    if !Arc::ptr_eq(&geometry.cached, &render.meshes) {
        geometry.triangles = Some(device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("ray triangles"),
            contents: bytemuck::cast_slice(render.meshes.as_slice()),
            usage: BufferUsages::STORAGE,
        }));
        geometry.cached = render.meshes.clone();
    }
    if !Arc::ptr_eq(&geometry.cells, &render.cells) {
        geometry.grid = Some(device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("ray cells"),
            contents: bytemuck::cast_slice(render.cells.as_slice()),
            usage: BufferUsages::STORAGE,
        }));
        geometry.cells = render.cells.clone();
    }
    let rows = bytemuck::cast_slice(render.instances.as_slice());
    if let Some(buffer) = &geometry.instances
        && buffer.size() >= rows.len() as u64
    {
        queue.write_buffer(buffer, 0, rows);
    } else {
        geometry.instances = Some(device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("ray instances"),
            contents: rows,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        }));
    }
    for (entity, view, camera, msaa) in &views {
        let multisampled = msaa.is_some_and(|msaa| msaa.samples() > 1);
        let pipeline = pipelines.specialize(
            &cache,
            &rays_pipeline,
            RayKey {
                multisampled,
                format: view.target_format,
            },
        );
        let size = camera
            .physical_viewport_size
            .unwrap_or(UVec2::ONE)
            .max(UVec2::ONE);
        let world_from_clip = view
            .clip_from_world
            .map(|clip_from_world| clip_from_world.inverse())
            .unwrap_or_else(|| view.world_from_view.to_matrix() * view.clip_from_view.inverse());
        let offset = buffer.0.push(&RayUniforms {
            world_from_clip,
            size: size.as_vec2().extend(0.0).extend(0.0),
            ..base
        });
        commands.entity(entity).insert(ViewRay {
            offset,
            multisampled,
            pipeline,
        });
    }
    buffer.0.write_buffer(&device, &queue);
}

fn draw_rays(
    view: ViewQuery<(&ViewTarget, &ViewRay, Option<&ViewPrepassTextures>), With<RayView>>,
    rays: Option<Res<RayPipeline>>,
    buffer: Res<RayUniformBuffer>,
    geometry: Res<Geometry>,
    cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let (target, view_rays, prepass) = view.into_inner();
    let Some(rays) = rays else {
        return;
    };
    let (Some(pipeline), Some(uniforms), Some(depth)) = (
        cache.get_render_pipeline(view_rays.pipeline),
        buffer.0.binding(),
        prepass.and_then(ViewPrepassTextures::depth_only_view),
    ) else {
        return;
    };
    let (Some(objects), Some(triangles)) = (&geometry.instances, &geometry.triangles) else {
        return;
    };
    let Some(grid) = &geometry.grid else {
        return;
    };
    let layout = cache.get_bind_group_layout(&rays.layouts[view_rays.multisampled as usize]);
    let post = target.post_process_write();
    let bind_group = ctx.render_device().create_bind_group(
        "web_rays",
        &layout,
        &BindGroupEntries::sequential((
            uniforms,
            post.source,
            depth,
            objects.as_entire_binding(),
            triangles.as_entire_binding(),
            grid.as_entire_binding(),
        )),
    );
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("web_rays"),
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
    let span = diagnostics.pass_span(&mut pass, "web_rays");
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind_group, &[view_rays.offset]);
    pass.draw(0..3, 0..1);
    span.end(&mut pass);
}
