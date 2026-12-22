// WebGPU has no Solari acceleration structures. Trace the world meshes in a separate
// pass so forward materials keep their existing binding layouts.
mod atlas;
mod filter;
mod tree;
use crate::batching::{InstanceSlot, InstanceTable, InstancedMaterial, MergedBatch};
use crate::engine::SceneDocument;
use crate::environment::Environment;
use crate::lights::{ActorLight, Lit};
use crate::materials::{BoxMaterial, GraphMaterial3d};
use crate::ray_tracing::{RayTracingRun, RayTracingState, wanted};
use crate::world::WorldCamera;
use bevy::camera::primitives::Aabb;
use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, main_transparent_pass_3d};
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::light::EnvironmentMapLight;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::storage_buffer_read_only_sized;
use bevy::render::render_resource::binding_types::{sampler, texture_cube};
use bevy::render::render_resource::binding_types::{
    texture_2d, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::{ExtractedView, Msaa, ViewTarget};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use blockloom_core::scene::TracingMode;
use std::{collections::HashMap, sync::Arc};
use tree::{Bounds, Element};

fn denoise_shader(assets: &AssetServer) -> Handle<Shader> {
    bevy::asset::load_embedded_asset!(assets, "shaders/denoise.wesl")
}

pub fn register(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    let source = concat!(
        include_str!("shaders/web_paths.wesl"),
        include_str!("shaders/web_rays.wesl"),
        include_str!("shaders/path_integrator.wesl")
    );
    app.world()
        .resource::<bevy::asset::io::embedded::EmbeddedAssetRegistry>()
        .insert_asset(
            Default::default(),
            &bevy::asset::embedded_path!("shaders/web_rays.wesl"),
            source.as_bytes(),
        );
    bevy::asset::embedded_asset!(app, "shaders/denoise.wesl");
    filter::register(app);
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
            draw_rays::<true>
                .in_set(Core3dSystems::MainPass)
                .after(main_opaque_pass_3d)
                .before(main_transparent_pass_3d),
        )
        .add_systems(
            Core3d,
            draw_rays::<false>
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

#[derive(Component)]
struct PathView {
    msaa: Msaa,
}

#[derive(Resource, Default, Clone)]
struct RayScene {
    frame: Option<RayUniforms>,
    instances: Arc<Vec<Vec4>>,
    meshes: Arc<Vec<Vec4>>,
    cells: Arc<Vec<u32>>,
    atlas: Arc<Vec<u32>>,
    sky_map: Option<AssetId<Image>>,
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
    counts: UVec4,
    map: Vec4,
    flat: Vec4,
    direct: Vec4,
    light_from_world: Mat4,
    previous_clip: Mat4,
    previous_depth: Vec4,
}

#[derive(Default)]
struct Cache {
    atlas: atlas::Atlas,
    poses: HashMap<Entity, Mat4>,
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
    cameras: Query<
        (
            Entity,
            &GlobalTransform,
            Has<RayView>,
            Option<&EnvironmentMapLight>,
            &Msaa,
            Option<&PathView>,
        ),
        With<WorldCamera>,
    >,
    (lights, lit, mut shapes): (
        Query<(Entity, &GlobalTransform, &InheritedVisibility, &ChildOf), With<ActorLight>>,
        Query<&Lit>,
        Local<Option<crate::ray_tracing::EmitterShapes>>,
    ),
    (images, mut image_events): (Res<Assets<Image>>, MessageReader<AssetEvent<Image>>),
    settings: (Res<SceneDocument>, Res<RayTracingRun>),
    environment: Res<Environment>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut events: MessageReader<AssetEvent<Mesh>>,
    (materials, boxed, graphs): (
        Res<Assets<StandardMaterial>>,
        Res<Assets<BoxMaterial>>,
        Res<Assets<GraphMaterial3d>>,
    ),
    instanced: Res<Assets<InstancedMaterial>>,
    table: Res<InstanceTable>,
    sources: Query<
        (
            Entity,
            &Mesh3d,
            &GlobalTransform,
            &InheritedVisibility,
            Option<&Aabb>,
            Option<&MeshMaterial3d<StandardMaterial>>,
            Option<(&MeshMaterial3d<InstancedMaterial>, &InstanceSlot)>,
            Option<&MeshMaterial3d<BoxMaterial>>,
            Option<&MeshMaterial3d<GraphMaterial3d>>,
        ),
        (
            Without<MergedBatch>,
            Without<crate::beams::Additive>,
            Without<crate::water::WaterSurface>,
            Without<crate::fx::Particle>,
            Without<crate::fx::Ghost>,
            Without<crate::streaming::Placeholder>,
        ),
    >,
) {
    let active = state.is_some_and(|s| s.active);
    let rt = wanted(&settings.0.world.lighting.ray_tracing, &settings.1);
    let path = active && rt.mode == TracingMode::PathTraced;
    let mut eye = None;
    let mut sky = None;
    for (entity, transform, has, map, msaa, saved) in &cameras {
        sky = map;
        if path {
            if saved.is_none() {
                commands.entity(entity).insert(PathView { msaa: *msaa });
            }
            if *msaa != Msaa::Off {
                commands.entity(entity).insert(Msaa::Off);
            }
        } else if let Some(saved) = saved {
            commands
                .entity(entity)
                .remove::<PathView>()
                .insert(saved.msaa);
        }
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
    cache.atlas.invalidate(&mut image_events);
    let range = if path {
        f32::MAX
    } else {
        rt.gi_distance.clamp(2., 200.)
    };
    let mut candidates = Vec::new();
    for (entity, mesh, transform, visible, bounds, plain, instance, box_mat, graph) in &sources {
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
            (
                plain
                    .and_then(|m| materials.get(m.id()))
                    .or_else(|| box_mat.and_then(|m| boxed.get(m.id())).map(|m| &m.base)),
                graph
                    .and_then(|m| graphs.get(m.id()))
                    .map_or(Vec4::ONE, |m| m.tint),
            )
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
        let mut maps = Vec4::ZERO;
        let mut uv = bevy::math::Affine2::IDENTITY;
        if let Some(m) = material.filter(|_| path) {
            maps.x = cache.atlas.map(&images, m.base_color_texture.as_ref());
            maps.y = cache
                .atlas
                .map(&images, m.metallic_roughness_texture.as_ref());
            maps.z = cache.atlas.map(&images, m.emissive_texture.as_ref());
            if let AlphaMode::Mask(alpha) = m.alpha_mode {
                maps.w = alpha;
            }
            uv = instance
                .and_then(|(_, slot)| table.record(slot.0))
                .map_or(m.uv_transform, |rec| rec.uv_transform());
        }
        let props = Vec4::new(0., material.map_or(0.5, |m| m.reflectance), 0., 0.);
        let previous = cache
            .poses
            .get(&entity)
            .copied()
            .unwrap_or_else(|| transform.to_matrix());
        candidates.push((
            distance,
            mesh.id(),
            *transform,
            base,
            glow,
            props,
            maps,
            uv,
            entity,
            previous,
        ));
    }
    if path {
        for (entity, transform, visible, parent) in &lights {
            let Ok(Lit { spec, .. }) = lit.get(parent.parent()) else {
                continue;
            };
            if !visible.get() || !spec.ray_traced {
                continue;
            }
            let shapes =
                shapes.get_or_insert_with(|| crate::ray_tracing::EmitterShapes::new(&mut meshes));
            let (id, pose, power, cutoff) = shapes.web_light(spec, transform);
            candidates.push((
                -1.,
                id,
                pose,
                Vec4::ZERO,
                power.extend(1.),
                Vec4::new(0., 0., cutoff, 0.),
                Vec4::ZERO,
                bevy::math::Affine2::IDENTITY,
                entity,
                pose.to_matrix(),
            ));
        }
    }
    candidates.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut keys = Vec::new();
    // Release meshes that left this scene or fell outside the tracing budget.
    let mut selected = std::collections::HashSet::new();
    let mut instances = Vec::new();
    let mut remaining = MAX_TRIANGLES;
    let mut emitters = Vec::new();
    cache.poses.clear();
    for (_, id, transform, base, glow, mut props, maps, uv, entity, previous) in
        candidates.into_iter().take(MAX_INSTANCES)
    {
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
        if path {
            cache.poses.insert(entity, transform.to_matrix());
        }
        let Some((bounds, data)) = cache.trees[&id].as_ref() else {
            continue;
        };
        if path
            && glow.truncate().max_element() > 0.
            && tree::emitter(data, transform.to_matrix(), glow, props.z, &mut emitters)
        {
            props.w = 1.;
        }
        instances.push((
            id,
            bounds.world(&transform),
            transform.to_matrix().inverse().transpose(),
            base,
            glow,
            props,
            maps,
            uv,
            previous.transpose(),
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
    let volume = grid.filter(|g| {
        if !(1..=128).contains(&g.side) {
            return false;
        }
        let count = (g.side as usize).pow(3);
        let tiles = g.cells.len().saturating_sub(2 * count);
        g.cells.len() == count || (tiles > 0 && tiles.is_multiple_of(768) && tiles <= 256 * 768)
    });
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
        .map(
            |(id, bounds, m, base, glow, mut props, maps, uv, previous)| {
                props.x = cache.offsets[&id] as f32;
                Element(
                    bounds,
                    [
                        m.x_axis,
                        m.y_axis,
                        m.z_axis,
                        base,
                        glow,
                        props,
                        maps,
                        Vec4::new(
                            uv.matrix2.x_axis.x,
                            uv.matrix2.x_axis.y,
                            uv.matrix2.y_axis.x,
                            uv.matrix2.y_axis.y,
                        ),
                        uv.translation.extend(0.).extend(0.),
                        previous.x_axis,
                        previous.y_axis,
                        previous.z_axis,
                    ],
                )
            },
        )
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
    let triangles = emitters.len() / 4;
    nodes.extend(emitters);
    scene.instances = Arc::new(nodes);
    if cache.atlas.pixels.is_empty() {
        cache.atlas.pixels = Arc::new(vec![0]);
    }
    scene.atlas = cache.atlas.pixels.clone();
    scene.sky_map = sky.map(|s| s.specular_map.id());
    let env = &*environment;
    let rgb = |color: Color| color.to_linear().to_vec4().truncate();
    let sun_probability = if triangles == 0 {
        1.
    } else if env.sun.illuminance > 0. {
        0.5
    } else {
        0.
    };
    scene.frame = Some(RayUniforms {
        counts: UVec4::new(
            if path { rt.paths } else { 0 },
            rt.bounces,
            0,
            rt.denoiser.filters() as u32,
        ),
        map: Vec4::new(
            sun_probability,
            triangles as f32 / (1. - sun_probability).max(0.5),
            triangles as f32,
            sky.map_or(-1., |s| s.intensity),
        ),
        flat: (rgb(env.ambient_color) * env.ambient_brightness).extend(0.),
        direct: (rgb(env.sun.color) * env.sun.illuminance).extend(0.),
        light_from_world: sky.map_or(Mat4::IDENTITY, |s| Mat4::from_quat(s.rotation.inverse())),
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
    atlas: Option<Buffer>,
    pixels: Arc<Vec<u32>>,
    sky: Option<AssetId<Image>>,
    cells: Arc<Vec<u32>>,
}
#[derive(Resource, Default)]
struct RayUniformBuffer(DynamicUniformBuffer<RayUniforms>);

#[derive(Component)]
struct ViewRay {
    clip: Mat4,
    depth: Vec4,
    offset: u32,
    multisampled: bool,
    pipeline: CachedRenderPipelineId,
    path: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct RayKey {
    path: bool,
    multisampled: bool,
    format: TextureFormat,
}

#[derive(Resource)]
struct RayPipeline {
    layouts: [BindGroupLayoutDescriptor; 2],
    shader: Handle<bevy::shader::Shader>,
    fullscreen: FullscreenShader,
    sampler: Sampler,
}

fn init_pipeline(
    mut commands: Commands,
    fullscreen: Res<FullscreenShader>,
    assets: Res<AssetServer>,
    device: Res<RenderDevice>,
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
                    tree(),
                    texture_cube(TextureSampleType::Float { filterable: true }),
                    sampler(SamplerBindingType::Filtering),
                ),
            )
            .to_vec()
        } else {
            BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (
                    uniforms,
                    screen,
                    texture_depth_2d(),
                    tree(),
                    tree(),
                    tree(),
                    tree(),
                    texture_cube(TextureSampleType::Float { filterable: true }),
                    sampler(SamplerBindingType::Filtering),
                ),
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
        sampler: device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..default()
        }),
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
            label: Some(if key.path { "web_paths" } else { "web_rays" }.into()),
            layout: vec![self.layouts[key.multisampled as usize].clone()],
            vertex: self.fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                shader_defs,
                entry_point: Some(
                    if key.path {
                        "path_fragment"
                    } else {
                        "fragment"
                    }
                    .into(),
                ),
                targets: if key.path {
                    vec![
                        Some(key.format.into()),
                        Some(TextureFormat::Rgba32Uint.into()),
                        Some(TextureFormat::Rgba16Float.into()),
                    ]
                } else {
                    vec![Some(key.format.into())]
                },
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
    frame: Res<bevy::diagnostic::FrameCount>,
    gpu: Res<RenderAssets<GpuImage>>,
    views: Query<
        (
            Entity,
            &ExtractedView,
            &ExtractedCamera,
            Option<&Msaa>,
            Option<&ViewRay>,
        ),
        With<RayView>,
    >,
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
    geometry.sky = render.sky_map.filter(|id| gpu.get(*id).is_some());
    if !Arc::ptr_eq(&geometry.pixels, &render.atlas) {
        geometry.atlas = Some(device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("ray textures"),
            contents: bytemuck::cast_slice(render.atlas.as_slice()),
            usage: BufferUsages::STORAGE,
        }));
        geometry.pixels = render.atlas.clone();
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
    for (entity, view, camera, msaa, previous) in &views {
        let multisampled = msaa.is_some_and(|msaa| msaa.samples() > 1);
        let path = base.counts.x > 0;
        let pipeline = pipelines.specialize(
            &cache,
            &rays_pipeline,
            RayKey {
                path,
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
        let clip = world_from_clip.inverse();
        let depth = -view.world_from_view.to_matrix().inverse().row(2);
        let offset = buffer.0.push(&RayUniforms {
            previous_clip: previous.map_or(clip, |p| p.clip),
            previous_depth: previous.map_or(depth, |p| p.depth),
            world_from_clip,
            size: size.as_vec2().extend(camera.exposure).extend(0.0),
            counts: UVec4::new(base.counts.x, base.counts.y, frame.0, base.counts.w),
            map: if geometry.sky.is_some() {
                base.map
            } else {
                base.map.truncate().extend(-1.)
            },
            ..base
        });
        commands.entity(entity).insert(ViewRay {
            clip,
            depth,
            offset,
            path,
            multisampled,
            pipeline,
        });
    }
    buffer.0.write_buffer(&device, &queue);
}

fn draw_rays<const PATH: bool>(
    view: ViewQuery<
        (
            &ViewTarget,
            &ViewRay,
            Option<&ViewPrepassTextures>,
            Option<&filter::History>,
        ),
        With<RayView>,
    >,
    rays: Option<Res<RayPipeline>>,
    gpu: Res<RenderAssets<GpuImage>>,
    fallback: Res<FallbackImage>,
    buffer: Res<RayUniformBuffer>,
    geometry: Res<Geometry>,
    cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let (target, view_rays, prepass, history) = view.into_inner();
    if PATH != view_rays.path {
        return;
    }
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
    let Some(atlas) = &geometry.atlas else {
        return;
    };
    let sky = geometry
        .sky
        .and_then(|id| gpu.get(id))
        .unwrap_or(&fallback.cube);
    let guide = if view_rays.path {
        let Some(h) = history else {
            return;
        };
        Some([&h.guide, &h.motion])
    } else {
        None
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
            atlas.as_entire_binding(),
            &sky.texture_view,
            &rays.sampler,
        )),
    );
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut attachments = vec![Some(RenderPassColorAttachment {
        view: post.destination,
        depth_slice: None,
        resolve_target: None,
        ops: Operations::default(),
    })];
    for view in guide.into_iter().flatten() {
        attachments.push(Some(RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations::default(),
        }));
    }
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("web_rays"),
            color_attachments: &attachments,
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
