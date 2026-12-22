//! Live 3D irradiance probes (study 031). A worker voxelizes nearby opaque
//! meshes, then compute or the CPU reference traces a share of the bricks.
//! Both feed the same history and the atlas drawn by `light_probes`.

mod gpu;

use crate::batching::{InstanceSlot, InstanceTable, InstancedMaterial, MergedBatch};
use crate::beams::Additive;
use crate::engine::{ActorId, Engine, PendingEffects};
use crate::fx::{Ghost, Particle};
use crate::light_probes::{LoadedProbes, ProbeOwner, grid_image, probe_actors};
use crate::materials::BoxMaterial;
use crate::ray_tracing::{TracedEmitter, TracedHood, TracedProxy};
use crate::streaming::Placeholder;
use crate::terrain::material::TerrainMaterial;
use crate::verbs::{calls, write_property};
use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::math::Affine3A;
use bevy::mesh::{PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::tasks::{AsyncComputeTaskPool, Task};
use blockloom_core::bounce::{
    self as solver, BounceLight, BounceSettings, BounceVolume, Surface, VoxelScene, scene_key,
};
use blockloom_core::probe::{ProbeKind, ProbeSpec};
use blockloom_core::value::Evaluated;
use blockloom_protocol::RuntimeMessage;
use std::collections::HashMap;
use std::f32::consts::PI;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// The solver keeps its own copy of glam.
fn v(v: Vec3) -> solver::Vec3 {
    solver::Vec3::from_array(v.to_array())
}

fn q(q: Quat) -> solver::Quat {
    solver::Quat::from_array(q.to_array())
}

fn affine(a: Affine3A) -> solver::Affine3A {
    solver::Affine3A::from_cols_array(&a.to_cols_array())
}

pub fn register(app: &mut App) {
    app.init_resource::<DynamicBounce>();
}

/// `set_bounce`, `set_bounce_strength` and `set_bounce_quality`: property
/// writes on the actor's `Probe` for the rest of the run.
pub fn apply_bounce_verbs(effects: Res<PendingEffects>, mut engine: NonSendMut<Engine>) {
    if !engine.running {
        return;
    }
    for (verb, field) in [
        ("set_bounce", "Probe.dynamic"),
        ("set_bounce_strength", "Probe.intensity"),
        ("set_bounce_quality", "Probe.quality"),
    ] {
        for (by, args) in calls(&effects, verb) {
            let target = args.first().and_then(|a| a.as_str()).unwrap_or_default();
            let value = match blockloom_core::verbs::args_of(&args[1.min(args.len())..])
                .into_iter()
                .next()
            {
                // The choice is lower case; the field's variants aren't.
                Some(Evaluated::Text(word)) => Evaluated::Text(capitalized(&word)),
                Some(Evaluated::Number(n)) => Evaluated::Number(n.max(0.0)),
                Some(value) => value,
                None => continue,
            };
            let result = if engine.has_component(target, "Probe") {
                write_property(&mut engine, target, field, &value).map(drop)
            } else {
                let name = engine.actor(target).map(|a| a.name.clone());
                Err(format!(
                    "{} has no Probe: add an irradiance probe to it first",
                    name.as_deref().unwrap_or(target)
                ))
            };
            if let Err(message) = result {
                crate::bridge::send(&RuntimeMessage::Error {
                    actor: by.to_string(),
                    message,
                });
            }
        }
    }
}

fn capitalized(word: &str) -> String {
    let mut letters = word.chars();
    letters
        .next()
        .map(|first| {
            first
                .to_uppercase()
                .chain(letters.flat_map(char::to_lowercase))
                .collect()
        })
        .unwrap_or_default()
}

/// Seconds between a probe's updates.
const PASS_SECONDS: f32 = 0.1;
/// Rays one update may trace, which caps how many bricks it reaches.
const RAYS_PER_PASS: u32 = 32_768;

/// Every dynamic probe's live state, and the triangles of the meshes they
/// have read.
#[derive(Resource, Default)]
pub struct DynamicBounce {
    compute: Option<Option<gpu::Compute>>,
    probes: HashMap<String, Live>,
    shapes: HashMap<AssetId<Mesh>, Option<Arc<Vec<[solver::Vec3; 3]>>>>,
    /// A texture's mean linear color, `None` for one it can't read.
    means: HashMap<AssetId<Image>, Option<Vec3>>,
}

struct Live {
    /// Away on a worker while `task` runs.
    state: Option<State>,
    task: Option<Task<State>>,
    image: Option<Handle<Image>>,
    since: f32,
}

/// What an update carries to the worker and back.
struct State {
    volume: BounceVolume,
    scene: Option<VoxelScene>,
    uploaded: Option<gpu::Scene>,
    cpu_only: bool,
    /// What the scene was built from, so a still world isn't rebuilt.
    built: u64,
}

impl State {
    fn new(volume: BounceVolume) -> Self {
        Self {
            volume,
            scene: None,
            uploaded: None,
            cpu_only: false,
            built: 0,
        }
    }
}

/// One mesh in world space, as the worker draws it into the grid.
struct Shape {
    form: Form,
    transform: Affine3A,
    surface: Surface,
}

enum Form {
    Triangles(Arc<Vec<[solver::Vec3; 3]>>),
    /// A mesh whose data the main world no longer holds: its box.
    Box {
        half: Vec3,
    },
}

struct Job {
    state: State,
    shapes: Vec<Shape>,
    lights: Vec<BounceLight>,
    bounds: (Vec3, Vec3),
    cell: f32,
    built: u64,
    settings: BounceSettings,
    budget: usize,
}

/// The surface a mesh shows the probes, or `None` for one they shouldn't
/// see: see-through, unlit, or an effect. The base color and emissive
/// textures count by their mean color (`texture_mean`).
fn standard_surface(
    material: &StandardMaterial,
    tint: Vec4,
    mut texture: impl FnMut(Option<&Handle<Image>>, Option<f32>) -> Vec3,
) -> Option<Surface> {
    if material.unlit || !matches!(material.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_)) {
        return None;
    }
    let cutoff = match material.alpha_mode {
        AlphaMode::Mask(cutoff) => Some(cutoff),
        _ => None,
    };
    let base = material.base_color.to_linear().to_vec4() * tint;
    let base = base.truncate() * texture(material.base_color_texture.as_ref(), cutoff);
    let glow = material.emissive;
    let glow = Vec3::new(glow.red, glow.green, glow.blue)
        * texture(material.emissive_texture.as_ref(), None);
    Some(Surface {
        albedo: base.to_array().map(|c| c.clamp(0.0, 1.0)),
        emission: glow.to_array().map(|c| c.max(0.0)),
    })
}

/// Texels a side at most that `texture_mean` reads.
const MEAN_SAMPLES: u32 = 32;

/// An image's mean linear color over its top level, read on an even grid of
/// up to `MEAN_SAMPLES` texels a side. With a `cutoff` (alpha masking) the
/// texels the mask cuts away don't count. `None` for a format Bevy can't
/// read back, such as a block-compressed one, or an image with no data.
fn texture_mean(image: &Image, cutoff: Option<f32>) -> Option<Vec3> {
    let width = image.texture_descriptor.size.width.max(1);
    let height = image.texture_descriptor.size.height.max(1);
    let (across, down) = (width.min(MEAN_SAMPLES), height.min(MEAN_SAMPLES));
    let mut sum = Vec3::ZERO;
    let mut weight = 0.0;
    for j in 0..down {
        for i in 0..across {
            let x = (i * 2 + 1) * width / (across * 2);
            let y = (j * 2 + 1) * height / (down * 2);
            let color = image.get_color_at(x, y).ok()?.to_linear();
            if cutoff.is_some_and(|cutoff| color.alpha < cutoff) {
                continue;
            }
            sum += Vec3::new(color.red, color.green, color.blue);
            weight += 1.0;
        }
    }
    // A mask that cuts everything away shows nothing.
    Some(if weight > 0.0 {
        sum / weight
    } else {
        Vec3::ZERO
    })
}

/// A terrain's albedo: its layers' tints averaged, since the weights live
/// on the GPU.
fn terrain_surface(material: &TerrainMaterial) -> Option<Surface> {
    // The layers' textures live in a render-world-only array, so tints only.
    let mut surface = standard_surface(&material.base, Vec4::ONE, |_, _| Vec3::ONE)?;
    let uniforms = &material.extension.terrain;
    let layers = (uniforms.maps.x as usize).clamp(1, 4);
    let mean = uniforms.colors[..layers]
        .iter()
        .fold(Vec4::ZERO, |sum, c| sum + *c)
        / layers as f32;
    for (c, tint) in surface.albedo.iter_mut().zip([mean.x, mean.y, mean.z]) {
        *c = (*c * tint).clamp(0.0, 1.0);
    }
    Some(surface)
}

fn triangles(mesh: &Mesh) -> Option<Arc<Vec<[solver::Vec3; 3]>>> {
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return None;
    }
    let VertexAttributeValues::Float32x3(positions) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)?
    else {
        return None;
    };
    let at = |i: usize| positions.get(i).map(|p| solver::Vec3::from_array(*p));
    let indices: Vec<usize> = match mesh.indices() {
        Some(indices) => indices.iter().collect(),
        None => (0..positions.len()).collect(),
    };
    let list = indices
        .chunks_exact(3)
        .filter_map(|t| Some([at(t[0])?, at(t[1])?, at(t[2])?]))
        .collect::<Vec<_>>();
    (!list.is_empty()).then(|| Arc::new(list))
}

/// A box's world bounds.
fn world_bounds(transform: &Affine3A, center: Vec3, half: Vec3) -> (Vec3, Vec3) {
    let centre = transform.transform_point3(center);
    let reach = transform.matrix3.x_axis.abs() * half.x
        + transform.matrix3.y_axis.abs() * half.y
        + transform.matrix3.z_axis.abs() * half.z;
    let reach = Vec3::from(reach);
    (centre - reach, centre + reach)
}

fn hash_floats(hasher: &mut impl Hasher, values: &[f32]) {
    for v in values {
        v.to_bits().hash(hasher);
    }
}

async fn run(job: Job, compute: Option<gpu::Compute>) -> State {
    let Job {
        mut state,
        shapes,
        lights,
        bounds,
        cell,
        built,
        settings,
        budget,
    } = job;
    let rebuild = state.built != built || state.scene.is_none();
    if rebuild {
        let mut scene = VoxelScene::new(v(bounds.0), v(bounds.1), cell);
        for shape in &shapes {
            match &shape.form {
                Form::Triangles(list) => {
                    scene.fill_mesh(list, affine(shape.transform), shape.surface)
                }
                Form::Box { half } => {
                    let (scale, rotation, translation) =
                        shape.transform.to_scale_rotation_translation();
                    let half = v(*half * scale.abs());
                    scene.fill_box(v(translation), q(rotation), half, shape.surface);
                }
            }
        }
        state.scene = Some(scene);
        state.uploaded = None;
        state.built = built;
    }
    let scene = state.scene.as_ref().expect("built above");
    state
        .volume
        .notice(scene_key(scene, &lights, &settings.sky));
    if let Some(compute) = compute {
        if compute
            .update(
                &mut state.uploaded,
                &mut state.volume,
                scene,
                &lights,
                &settings,
                budget,
            )
            .await
            .is_some()
        {
            return state;
        }
        warn!("3D bounce compute unavailable for this probe: using CPU tracing");
        state.cpu_only = true;
        state.uploaded = None;
    }
    state.volume.update(scene, &lights, &settings, budget);
    state
}

/// Relights every dynamic irradiance probe: lands finished updates in its
/// image, and starts the next once `PASS_SECONDS` have gone by.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn relight(
    engine: NonSend<Engine>,
    time: Res<Time>,
    mut bounce: ResMut<DynamicBounce>,
    mut loaded: ResMut<LoadedProbes>,
    mut images: ResMut<Assets<Image>>,
    meshes: Res<Assets<Mesh>>,
    (standard, instanced, boxed, terrain, table): (
        Res<Assets<StandardMaterial>>,
        Res<Assets<InstancedMaterial>>,
        Res<Assets<BoxMaterial>>,
        Res<Assets<TerrainMaterial>>,
        Res<InstanceTable>,
    ),
    (mut mesh_events, mut image_events): (
        MessageReader<AssetEvent<Mesh>>,
        MessageReader<AssetEvent<Image>>,
    ),
    actors: Query<(&ActorId, &GlobalTransform)>,
    sources: Query<
        (
            &Mesh3d,
            &GlobalTransform,
            &InheritedVisibility,
            &Aabb,
            Option<&MeshMaterial3d<StandardMaterial>>,
            Option<(&MeshMaterial3d<InstancedMaterial>, &InstanceSlot)>,
            Option<&MeshMaterial3d<BoxMaterial>>,
            Option<&MeshMaterial3d<TerrainMaterial>>,
        ),
        (
            Without<MergedBatch>,
            Without<Placeholder>,
            Without<Particle>,
            Without<Ghost>,
            Without<Additive>,
            Without<ProbeOwner>,
            Without<TracedProxy>,
            Without<TracedEmitter>,
            Without<TracedHood>,
        ),
    >,
    points: Query<(&PointLight, &GlobalTransform, &InheritedVisibility)>,
    spots: Query<(&SpotLight, &GlobalTransform, &InheritedVisibility)>,
    suns: Query<(&DirectionalLight, &GlobalTransform, &InheritedVisibility)>,
    (mut sky, device, queue): (
        Option<ResMut<crate::sky::BounceSky>>,
        Option<Res<RenderDevice>>,
        Option<Res<RenderQueue>>,
    ),
) {
    let bounce = &mut *bounce;
    for event in mesh_events.read() {
        if let AssetEvent::Modified { id } | AssetEvent::Removed { id } = event {
            bounce.shapes.remove(id);
        }
    }
    for event in image_events.read() {
        if let AssetEvent::Added { id } | AssetEvent::Modified { id } | AssetEvent::Removed { id } =
            event
        {
            bounce.means.remove(id);
        }
    }
    let wanted: Vec<(String, ProbeSpec)> = probe_actors(&engine)
        .into_iter()
        .filter(|(_, _, spec)| spec.is_dynamic())
        .map(|(id, _, spec)| (id, spec))
        .collect();
    // Probes that went away, or stopped being dynamic, hand their light
    // back to the bake.
    bounce.probes.retain(|actor, live| {
        let keep = wanted.iter().any(|(id, _)| id == actor);
        if !keep && let Some(image) = &live.image {
            loaded.forget_live(actor, image.id());
        }
        keep
    });
    if let Some(sky) = &mut sky
        && sky.wanted == wanted.is_empty()
    {
        sky.wanted = !wanted.is_empty();
    }
    if wanted.is_empty() {
        return;
    }
    let sky = sky.map_or_else(solver::SkyMap::black, |sky| sky.map.clone());
    let compute = device
        .as_deref()
        .zip(queue.as_deref())
        .and_then(|(device, queue)| {
            bounce
                .compute
                .get_or_insert_with(|| gpu::Compute::new(device.wgpu_device(), queue))
                .as_ref()
        });
    // Drive native map callbacks without ever waiting for a frame to finish.
    if let Some(device) = device.as_deref()
        && compute.is_some()
        && bounce.probes.values().any(|live| live.task.is_some())
    {
        let _ = device.wgpu_device().poll(wgpu::PollType::Poll);
    }
    let places: HashMap<&str, &GlobalTransform> =
        actors.iter().map(|(id, at)| (id.0.as_str(), at)).collect();

    let mut lights = Vec::new();
    for (light, at, visible) in &points {
        let color = light.color.to_linear();
        let candela = light.intensity / (4.0 * PI);
        if visible.get() && candela > 0.0 {
            lights.push(BounceLight::Point {
                position: v(at.translation()),
                intensity: [color.red, color.green, color.blue].map(|c| c * candela),
                range: light.range,
            });
        }
    }
    for (light, at, visible) in &spots {
        let color = light.color.to_linear();
        let candela = light.intensity / (4.0 * PI);
        if visible.get() && candela > 0.0 {
            lights.push(BounceLight::Spot {
                position: v(at.translation()),
                direction: v(at.forward().as_vec3()),
                intensity: [color.red, color.green, color.blue].map(|c| c * candela),
                range: light.range,
                inner: light.inner_angle,
                outer: light.outer_angle,
            });
        }
    }
    for (light, at, visible) in &suns {
        let color = light.color.to_linear();
        if visible.get() && light.illuminance > 0.0 {
            lights.push(BounceLight::Directional {
                direction: v(at.forward().as_vec3()),
                illuminance: [color.red, color.green, color.blue].map(|c| c * light.illuminance),
            });
        }
    }

    for (actor, spec) in wanted {
        let Some(place) = places.get(actor.as_str()) else {
            continue;
        };
        let live = bounce.probes.entry(actor.clone()).or_insert_with(|| Live {
            state: None,
            task: None,
            image: None,
            since: PASS_SECONDS,
        });
        live.since += time.delta_secs();

        if let Some(task) = &mut live.task
            && let Some(state) = bevy::tasks::futures::check_ready(task)
        {
            live.task = None;
            if state.volume.primed() {
                let mut image = grid_image(&state.volume.grid());
                image.asset_usage = RenderAssetUsages::default();
                // Written in place, so the Bevy probe keeps its image.
                let handle = match live.image.clone() {
                    Some(handle) if images.contains(&handle) => {
                        images.insert(&handle, image).ok();
                        handle
                    }
                    _ => images.add(image),
                };
                loaded.set_live(&actor, ProbeKind::Irradiance, handle.clone());
                live.image = Some(handle);
            }
            live.state = Some(state);
        }
        if live.task.is_some() || live.since < PASS_SECONDS {
            continue;
        }
        live.since = 0.0;

        let (_, rotation, center) = place.to_scale_rotation_translation();
        let half = Vec3::from_array(spec.half_extents());
        let bricks = spec.bricks();
        let mut state = live.state.take().unwrap_or_else(|| {
            State::new(BounceVolume::new(v(center), q(rotation), v(half), bricks))
        });
        state.volume.place(v(center), q(rotation), v(half), bricks);

        // The box, plus room for what bounces light into it.
        let (lo, hi) = world_bounds(
            &Affine3A::from_rotation_translation(rotation, center),
            Vec3::ZERO,
            half,
        );
        let margin = Vec3::splat((half.max_element() * 0.5).max(1.0));
        let bounds = (lo - margin, hi + margin);
        let cell = spec.quality.cell();

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        hash_floats(
            &mut hasher,
            &[
                bounds.0.x, bounds.0.y, bounds.0.z, bounds.1.x, bounds.1.y, bounds.1.z, cell,
            ],
        );
        let mut shapes = Vec::new();
        for (mesh, at, visible, aabb, plain, instance, boxy, ground) in &sources {
            if !visible.get() {
                continue;
            }
            let transform = at.affine();
            let (min, max) = world_bounds(&transform, aabb.center.into(), aabb.half_extents.into());
            if min.cmpgt(bounds.1).any() || max.cmplt(bounds.0).any() {
                continue;
            }
            let means = &mut bounce.means;
            let images = &*images;
            // A texture not loaded yet counts as white until it lands, and
            // its landing changes the scene's key.
            let texture = |handle: Option<&Handle<Image>>, cutoff: Option<f32>| {
                let Some(handle) = handle else {
                    return Vec3::ONE;
                };
                let Some(image) = images.get(handle) else {
                    return Vec3::ONE;
                };
                means
                    .entry(handle.id())
                    .or_insert_with(|| texture_mean(image, cutoff))
                    .unwrap_or(Vec3::ONE)
            };
            let surface = if let Some((material, slot)) = instance {
                let tint = table.record(slot.0).map(|r| r.tint).unwrap_or(Vec4::ONE);
                instanced
                    .get(&material.0)
                    .and_then(|m| standard_surface(&m.base, tint, texture))
            } else if let Some(material) = boxy {
                boxed
                    .get(&material.0)
                    .and_then(|m| standard_surface(&m.base, Vec4::ONE, texture))
            } else if let Some(material) = ground {
                terrain.get(&material.0).and_then(terrain_surface)
            } else if let Some(material) = plain {
                standard
                    .get(&material.0)
                    .and_then(|m| standard_surface(m, Vec4::ONE, texture))
            } else {
                None
            };
            let Some(surface) = surface else {
                continue;
            };
            let form = bounce
                .shapes
                .entry(mesh.id())
                .or_insert_with(|| meshes.get(&mesh.0).and_then(triangles))
                .clone()
                .map(Form::Triangles)
                .unwrap_or(Form::Box {
                    half: aabb.half_extents.into(),
                });
            let transform = match &form {
                // The box fill works from the box's own centre.
                Form::Box { .. } => transform * Affine3A::from_translation(aabb.center.into()),
                Form::Triangles(_) => transform,
            };
            mesh.id().hash(&mut hasher);
            hash_floats(&mut hasher, &transform.to_cols_array());
            hash_floats(&mut hasher, &surface.albedo);
            hash_floats(&mut hasher, &surface.emission);
            shapes.push(Shape {
                form,
                transform,
                surface,
            });
        }
        let job = Job {
            state,
            shapes,
            lights: lights.clone(),
            bounds,
            cell,
            built: hasher.finish() | 1,
            settings: BounceSettings {
                rays: spec.quality.rays(),
                sky: sky.clone(),
                ..BounceSettings::default()
            },
            budget: (RAYS_PER_PASS / spec.quality.rays()).max(1) as usize,
        };
        let gpu = compute.filter(|_| !job.state.cpu_only).cloned();
        live.task = Some(AsyncComputeTaskPool::get().spawn(run(job, gpu)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::InsertEngine;
    use bevy::light::IrradianceVolume;
    use bevy::render::render_resource::TextureFormat;
    use bevy::tasks::TaskPool;
    use blockloom_core::components::ActorComponent;
    use blockloom_core::probe::BounceQuality;
    use blockloom_core::scene::Mode;
    use std::time::Duration;

    /// A red floor under a white lamp, in a dynamic irradiance probe's box.
    fn app() -> (App, Entity) {
        AsyncComputeTaskPool::get_or_init(TaskPool::default);
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.rebuild = false;
        let actor = &mut engine.project.actors[0];
        actor.components.insert(ActorComponent::Probe {
            probe: ProbeSpec {
                kind: ProbeKind::Irradiance,
                grid: [2, 2, 2],
                size: [4.0, 2.0, 4.0],
                dynamic: true,
                quality: BounceQuality::Low,
                ..ProbeSpec::default()
            },
        });
        let id = actor.id.clone();
        engine
            .attached
            .entry(id.clone())
            .or_default()
            .insert("Probe".to_string());
        let mut app = App::new();
        app.insert_engine(engine)
            .init_resource::<Time>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<InstancedMaterial>>()
            .init_resource::<Assets<BoxMaterial>>()
            .init_resource::<Assets<TerrainMaterial>>()
            .init_resource::<InstanceTable>()
            .init_resource::<crate::environment::Environment>()
            .add_message::<AssetEvent<Mesh>>()
            .add_message::<AssetEvent<Image>>();
        crate::light_probes::register(&mut app);
        register(&mut app);
        app.init_resource::<PendingEffects>().add_systems(
            Update,
            (
                apply_bounce_verbs,
                relight,
                crate::light_probes::sync_probes,
            )
                .chain(),
        );
        app.world_mut().spawn((
            ActorId(id),
            GlobalTransform::from(Transform::from_xyz(0.0, 1.0, 0.0)),
        ));
        let floor = Plane3d::new(Vec3::Y, Vec2::splat(3.0)).mesh().build();
        let aabb = Aabb::from_min_max(Vec3::new(-3.0, 0.0, -3.0), Vec3::new(3.0, 0.0, 3.0));
        let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(floor);
        let red = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::from(Color::srgb(0.9, 0.1, 0.1)));
        app.world_mut().spawn((
            Mesh3d(mesh),
            MeshMaterial3d(red),
            aabb,
            GlobalTransform::IDENTITY,
            InheritedVisibility::VISIBLE,
        ));
        let lamp = app
            .world_mut()
            .spawn((
                PointLight {
                    intensity: 100_000.0,
                    range: 20.0,
                    ..default()
                },
                GlobalTransform::from(Transform::from_xyz(0.0, 1.8, 0.0)),
                InheritedVisibility::VISIBLE,
            ))
            .id();
        (app, lamp)
    }

    /// Runs updates until the probe's work is back, a pass at a time.
    fn settle(app: &mut App, passes: usize) {
        for _ in 0..passes {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs_f32(PASS_SECONDS));
            app.update();
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::ZERO);
            let start = std::time::Instant::now();
            loop {
                app.update();
                let idle = app
                    .world()
                    .resource::<DynamicBounce>()
                    .probes
                    .values()
                    .all(|live| live.task.is_none());
                if idle {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(10), "probe timed out");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// One texel of the probe's atlas, rgb.
    fn atlas_texel(app: &mut App, at: usize) -> [f32; 3] {
        let volume = app
            .world_mut()
            .query::<&IrradianceVolume>()
            .single(app.world())
            .unwrap()
            .voxels
            .clone();
        let images = app.world().resource::<Assets<Image>>();
        let data = images.get(&volume).unwrap().data.clone().unwrap();
        std::array::from_fn(|channel| {
            let at = (at * 4 + channel) * 2;
            half::f16::from_le_bytes([data[at], data[at + 1]]).to_f32()
        })
    }

    /// Light coming up off the floor into the lowest bricks, red over green.
    fn floor_bounce(app: &mut App) -> (f32, f32) {
        let volume = app
            .world_mut()
            .query::<&IrradianceVolume>()
            .single(app.world())
            .unwrap()
            .voxels
            .clone();
        let images = app.world().resource::<Assets<Image>>();
        let data = images.get(&volume).unwrap().data.clone().unwrap();
        let texel = |at: usize, channel: usize| {
            let at = (at * 4 + channel) * 2;
            half::f16::from_le_bytes([data[at], data[at + 1]]).to_f32()
        };
        // Atlas (2, 4, 6): the -Y slab of brick (0, 0, 0) sits at y = 2,
        // depth 2.
        let at = 2 * 2 + 2 * 4 * 2;
        (texel(at, 0), texel(at, 1))
    }

    #[test]
    fn the_bounce_blocks_write_the_probe_for_the_run() {
        let (mut app, _) = app();
        settle(&mut app, 1);
        let volumes = |app: &mut App| {
            app.world_mut()
                .query::<&IrradianceVolume>()
                .iter(app.world())
                .count()
        };
        assert_eq!(volumes(&mut app), 1);
        let id = app.world().non_send::<Engine>().project.actors[0]
            .id
            .clone();
        app.world_mut().non_send_mut::<Engine>().running = true;
        let call = |verb: &str, value: serde_json::Value| blockloom_core::vm::Effect::Verb {
            actor: id.clone(),
            verb: verb.to_string(),
            args: vec![serde_json::json!(id), value],
        };
        app.world_mut().resource_mut::<PendingEffects>().0.extend([
            call("set_bounce_quality", serde_json::json!("high")),
            call("set_bounce_strength", serde_json::json!(2.5)),
            call("set_bounce", serde_json::json!(false)),
        ]);
        app.update();
        let engine = app.world().non_send::<Engine>();
        let spec = engine
            .actor(&id)
            .unwrap()
            .components
            .probe()
            .unwrap()
            .clone();
        assert_eq!(spec.quality, BounceQuality::High);
        assert_eq!(spec.intensity, 2.5);
        assert!(!spec.dynamic);
        // Off, with no bake to fall back on, the probe stops lighting.
        assert!(app.world().resource::<DynamicBounce>().probes.is_empty());
        app.update();
        assert_eq!(volumes(&mut app), 0);
    }

    #[test]
    #[ignore = "needs a compute adapter or lavapipe"]
    fn compute_matches_cpu_as_a_panel_closes() {
        let instance = wgpu::Instance::default();
        let adapter = bevy::tasks::block_on(instance.request_adapter(&Default::default())).unwrap();
        eprintln!("3D bounce on {}", adapter.get_info().name);
        let (device, queue) =
            bevy::tasks::block_on(adapter.request_device(&Default::default())).unwrap();
        let compute = gpu::Compute::new(&device, &queue).expect("compute support");
        let initial = || {
            State::new(BounceVolume::new(
                solver::Vec3::new(0.0, 1.5, 0.0),
                solver::Quat::from_rotation_y(0.17),
                solver::Vec3::new(2.5, 1.5, 2.0),
                [5, 3, 4],
            ))
        };
        let (mut cpu, mut gpu) = (initial(), initial());
        let panel = |at: Vec3, half: Vec3, albedo, emission| Shape {
            form: Form::Box { half },
            transform: Affine3A::from_translation(at),
            surface: Surface { albedo, emission },
        };
        for pass in 0..12 {
            let closed = pass >= 5;
            let job = |state| Job {
                state,
                shapes: vec![
                    panel(
                        Vec3::new(0.0, -0.25, 0.0),
                        Vec3::new(3.5, 0.25, 2.75),
                        [0.8, 0.4, 0.2],
                        [0.0; 3],
                    ),
                    panel(
                        Vec3::new(-2.25, 1.5, 0.0),
                        Vec3::new(0.25, 1.5, 2.0),
                        [0.5; 3],
                        [0.0, 0.1, 0.3],
                    ),
                    panel(
                        Vec3::new(0.0, 1.5, if closed { 0.0 } else { 2.25 }),
                        Vec3::new(0.25, 1.5, 1.25),
                        [0.65; 3],
                        [0.0; 3],
                    ),
                ],
                lights: vec![
                    BounceLight::Point {
                        position: solver::Vec3::new(1.5, 2.1, 0.0),
                        intensity: [32.0, 8.0, 4.0],
                        range: 6.0,
                    },
                    BounceLight::Spot {
                        position: solver::Vec3::new(-1.0, 2.0, 0.5),
                        direction: -solver::Vec3::Y,
                        intensity: [1.0, 9.0, 3.0],
                        range: 4.0,
                        inner: 0.2,
                        outer: 0.8,
                    },
                    BounceLight::Directional {
                        direction: -solver::Vec3::Y,
                        illuminance: [0.2, 0.4, 1.0],
                    },
                ],
                bounds: (Vec3::new(-3.5, -0.75, -3.0), Vec3::new(3.5, 3.75, 3.0)),
                cell: 0.25,
                built: if closed { 2 } else { 1 },
                settings: BounceSettings {
                    rays: [64, 128, 256][pass % 3],
                    sky: solver::SkyMap::from_fn(4, |d| [0.05, 0.1, 0.3 * d.y.max(0.0)]),
                    ..default()
                },
                // Deliberately wrap partway through a batch.
                budget: 37,
            };
            cpu = bevy::tasks::block_on(run(job(cpu), None));
            gpu = {
                let mut task = std::pin::pin!(run(job(gpu), Some(compute.clone())));
                loop {
                    if let Some(done) = bevy::tasks::futures::check_ready(&mut task) {
                        break done;
                    }
                    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                }
            };
            assert!(gpu.uploaded.is_some() && !gpu.cpu_only, "fell back to CPU");
            assert_eq!(cpu.volume.primed(), gpu.volume.primed());
            let actual = gpu.volume.cubes().as_flattened().as_flattened();
            let expected = cpu.volume.cubes().as_flattened().as_flattened();
            assert_eq!(actual.len(), expected.len());
            let mut error = 0.0;
            let mut energy = 0.0;
            for (a, b) in actual.iter().zip(expected) {
                error += (a - b).powi(2);
                energy += b * b;
            }
            assert!(energy > 0.0);
            let rms = (error / energy).sqrt();
            eprintln!("pass {pass}, relative RMS {rms:.7}");
            assert!(rms < 1e-4, "pass {pass}, relative RMS {rms}");
        }

        // Exercise automatic selection and the image the Bevy probe receives.
        let (mut app, lamp) = app();
        app.insert_resource(RenderDevice::new(device))
            .insert_resource(RenderQueue::new(queue));
        lamp_goes_out(&mut app, lamp);
        let live = app
            .world()
            .resource::<DynamicBounce>()
            .probes
            .values()
            .next()
            .unwrap();
        assert!(live.state.as_ref().unwrap().uploaded.is_some());
    }

    #[test]
    fn a_dynamic_probe_relights_as_its_lamp_goes_out() {
        let (mut app, lamp) = app();
        lamp_goes_out(&mut app, lamp);
    }

    fn lamp_goes_out(app: &mut App, lamp: Entity) {
        settle(app, 3);
        let (red, green) = floor_bounce(app);
        assert!(red > 0.0 && red > green * 3.0, "red {red}, green {green}");
        app.world_mut()
            .entity_mut(lamp)
            .insert(InheritedVisibility::HIDDEN);
        settle(app, 6);
        let (dark, _) = floor_bounce(app);
        assert!(dark < red * 0.05, "lit {red}, after {dark}");
    }

    #[test]
    fn a_dynamic_probe_sees_the_sky_and_follows_it() {
        let (mut app, lamp) = app();
        app.world_mut()
            .entity_mut(lamp)
            .insert(InheritedVisibility::HIDDEN);
        let blue = |d: solver::Vec3| {
            if d.y > 0.0 {
                [10.0, 20.0, 40.0]
            } else {
                [0.0; 3]
            }
        };
        let mut sky = crate::sky::BounceSky::default();
        sky.map = solver::SkyMap::from_fn(8, blue);
        app.world_mut().insert_resource(sky);
        settle(&mut app, 4);
        // Atlas (2, 4, 6): the +Y slab of brick (0, 1, 0) sits at y = 1,
        // depth 2. Its rays up all leave for the sky.
        let up = atlas_texel(&mut app, 2 + 2 * 4 * 2);
        assert!(up[2] > 25.0 && up[2] > up[0] * 3.0, "{up:?}");
        // The floor sends some of it back up, red, into the lowest bricks.
        let (red, green) = floor_bounce(&mut app);
        assert!(red > 0.5 && red > green * 3.0, "red {red}, green {green}");
        // Night falls: the probe goes dark with it.
        app.world_mut().resource_mut::<crate::sky::BounceSky>().map = solver::SkyMap::black();
        settle(&mut app, 6);
        let night = atlas_texel(&mut app, 2 + 2 * 4 * 2);
        assert!(night[2] < up[2] * 0.05, "day {up:?}, night {night:?}");
    }

    fn texture(width: u32, height: u32, texels: &[[u8; 4]], format: TextureFormat) -> Image {
        Image::new(
            bevy::render::render_resource::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            texels.iter().flatten().copied().collect(),
            format,
            bevy::asset::RenderAssetUsages::default(),
        )
    }

    #[test]
    fn a_texture_counts_by_its_mean_linear_color() {
        // Half sRGB white, half sRGB mid grey: the mean is in linear light.
        let half = texture(
            2,
            1,
            &[[255, 255, 255, 255], [188, 188, 188, 255]],
            TextureFormat::Rgba8UnormSrgb,
        );
        let mean = texture_mean(&half, None).unwrap();
        let grey = Color::srgb_u8(188, 188, 188).to_linear().red;
        assert!((mean.x - (1.0 + grey) / 2.0).abs() < 1e-3, "{mean}");
        // A mask leaves out what it cuts away.
        let leaf = texture(
            2,
            1,
            &[[0, 255, 0, 255], [255, 0, 0, 0]],
            TextureFormat::Rgba8Unorm,
        );
        assert_eq!(
            texture_mean(&leaf, Some(0.5)).unwrap(),
            Vec3::new(0.0, 1.0, 0.0)
        );
        assert_eq!(texture_mean(&leaf, None).unwrap(), Vec3::new(0.5, 0.5, 0.0));
        // A big texture is read on a grid, not texel by texel.
        let big = texture(
            256,
            256,
            &vec![[0, 0, 255, 255]; 256 * 256],
            TextureFormat::Rgba8Unorm,
        );
        assert_eq!(texture_mean(&big, None).unwrap(), Vec3::Z);
        // A block-compressed one can't be read back: base color only.
        let mut packed = texture(4, 4, &[[0; 4]; 16], TextureFormat::Rgba8Unorm);
        packed.texture_descriptor.format = TextureFormat::Bc7RgbaUnorm;
        assert_eq!(texture_mean(&packed, None), None);
    }

    #[test]
    fn a_textured_floor_bounces_its_texture_color() {
        let (mut app, _) = app();
        // The red floor gets a white base color and a blue texture.
        let blue = texture(2, 2, &[[0, 0, 230, 255]; 4], TextureFormat::Rgba8UnormSrgb);
        let blue = app.world_mut().resource_mut::<Assets<Image>>().add(blue);
        let handle = app
            .world_mut()
            .query::<&MeshMaterial3d<StandardMaterial>>()
            .single(app.world())
            .unwrap()
            .0
            .clone();
        {
            let mut materials = app.world_mut().resource_mut::<Assets<StandardMaterial>>();
            let mut material = materials.get_mut(&handle).unwrap();
            material.base_color = Color::WHITE;
            material.base_color_texture = Some(blue);
        }
        settle(&mut app, 3);
        // The -Y slab of brick (0, 0, 0), as in `floor_bounce`.
        let up_off_floor = atlas_texel(&mut app, 2 * 2 + 2 * 4 * 2);
        assert!(
            up_off_floor[2] > 0.0 && up_off_floor[2] > up_off_floor[0] * 3.0,
            "{up_off_floor:?}"
        );
    }
}
