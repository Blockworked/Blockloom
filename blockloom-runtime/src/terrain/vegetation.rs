//! Grass and scattered props on a terrain.
//!
//! Grass streams in fixed 32 m cells of the terrain, only near the camera
//! and only under active streaming cells, built on `CellTasks`. Scatter is
//! placed once per build: each instance is an entity with a `LodGroup`
//! whose levels show its LOD0, LOD1 or billboard parts, so a model made of
//! several meshes swaps as one. A terrain with ecology rules draws its
//! scatter in patches instead (see [`super::patches`]).

use super::material::{self, GrassMaterial};
use super::{Built, TerrainJobs, Terrained};
use crate::batching::{InstanceRecord, attach_instanced};
use crate::culling::{LodChanged, LodGroup};
use crate::engine::Engine;
use crate::streaming::StreamingCells;
use crate::world::{WorldCamera, parse_color};
use bevy::asset::RenderAssetUsages;
use bevy::gltf::{Gltf, GltfMesh, GltfNode};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_core::material::hex_to_linear;
use blockloom_core::terrain::scatter::{Instance, grass_blades, grass_mesh};
use blockloom_core::terrain::store::Grid;
use blockloom_core::terrain::{ScatterLayer, ScatterShape, TerrainSpec};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

/// Metres a side of one grass cell.
pub const GRASS_CELL: f32 = 32.0;
/// Most blades one cell builds.
const BLADES_PER_CELL: usize = 60_000;
/// The field of view scatter distances are measured against.
pub(super) const REFERENCE_FOV: f32 = std::f32::consts::FRAC_PI_4;

/// Actor, grass layer, cell X and Z.
pub type GrassKey = (String, u32, i32, i32);

pub enum GrassSlot {
    Loading,
    Empty,
    Drawn(Entity),
}

#[derive(Component)]
pub struct GrassCell {
    pub blades: usize,
}

pub fn grass_materials(world: &mut World, spec: &TerrainSpec) -> Vec<Handle<GrassMaterial>> {
    let globals = world
        .resource::<crate::materials::SurfaceGlobals>()
        .buffer
        .clone();
    let mut materials = world.resource_mut::<Assets<GrassMaterial>>();
    spec.grass
        .iter()
        .map(|grass| material::grass_material(&mut materials, globals.clone(), grass))
        .collect()
}

/// Wants the grass cells within each layer's cull distance whose streaming
/// cell is active, and drops the rest.
pub fn stream_grass(
    scaling: Option<Res<crate::quality::Scaling>>,
    mut last_density: Local<Option<f32>>,
    mut commands: Commands,
    mut jobs: ResMut<TerrainJobs>,
    mut cells: ResMut<StreamingCells>,
    camera: Query<&GlobalTransform, With<WorldCamera>>,
    mut roots: Query<(&crate::engine::ActorId, &Transform, &mut Terrained)>,
) {
    let Ok(camera) = camera.single() else {
        return;
    };
    let density = scaling
        .as_ref()
        .map_or(1.0, |s| s.budget().density * s.geometry.factors[1].powi(2));
    let density_changed = last_density.is_some_and(|old| old != density);
    *last_density = Some(density);
    let eye = camera.translation();
    for (id, transform, mut terrained) in &mut roots {
        let Some(built) = terrained.built.clone() else {
            continue;
        };
        if terrained.spec.grass.is_empty() {
            continue;
        }
        let affine = transform.compute_affine();
        let local_eye = affine.inverse().transform_point3(eye);
        let shape = built.geometry.shape;
        let half = [shape.size[0] * 0.5, shape.size[1] * 0.5];
        let stands = built.stands.as_deref();
        let sum =
            |key: &GrassKey| stands.map_or(0, |s| s.grass_sum(key.1 as usize, [key.2, key.3]));
        let mut wanted = HashSet::new();
        for (layer, grass) in terrained.spec.grass.iter().enumerate() {
            let distance = grass.cull_distance
                * scaling
                    .as_ref()
                    .map_or(1.0, |s| s.budget().distance * s.geometry.factors[1]);
            let reach = distance + GRASS_CELL * 0.75;
            let cell_of = |v: f32, h: f32| ((v + h) / GRASS_CELL).floor() as i32;
            let (x0, x1) = (
                cell_of(local_eye.x - reach, half[0]),
                cell_of(local_eye.x + reach, half[0]),
            );
            let (z0, z1) = (
                cell_of(local_eye.z - reach, half[1]),
                cell_of(local_eye.z + reach, half[1]),
            );
            let max_x = (shape.size[0] / GRASS_CELL).ceil() as i32;
            let max_z = (shape.size[1] / GRASS_CELL).ceil() as i32;
            for gz in z0.max(0)..=z1.min(max_z - 1) {
                for gx in x0.max(0)..=x1.min(max_x - 1) {
                    let min = [
                        -half[0] + gx as f32 * GRASS_CELL,
                        -half[1] + gz as f32 * GRASS_CELL,
                    ];
                    let centre = Vec3::new(
                        min[0] + GRASS_CELL * 0.5,
                        local_eye.y,
                        min[1] + GRASS_CELL * 0.5,
                    );
                    let near = Vec2::new(
                        local_eye.x.clamp(min[0], min[0] + GRASS_CELL),
                        local_eye.z.clamp(min[1], min[1] + GRASS_CELL),
                    );
                    if near.distance(Vec2::new(local_eye.x, local_eye.z)) > distance {
                        continue;
                    }
                    let world_cell = StreamingCells::cell_at(affine.transform_point3(centre));
                    if !cells.active.contains(&world_cell) {
                        continue;
                    }
                    wanted.insert((id.0.clone(), layer as u32, gx, gz));
                }
            }
        }
        let stale: Vec<GrassKey> = terrained
            .grass_cells
            .keys()
            .filter(|key| density_changed || !wanted.contains(*key))
            .cloned()
            .collect();
        for key in stale {
            match terrained.grass_cells.remove(&key) {
                Some(GrassSlot::Drawn(entity)) => commands.entity(entity).try_despawn(),
                Some(GrassSlot::Loading) => jobs.grass.cancel(&mut cells, &key),
                _ => {}
            }
            terrained.grass_sums.remove(&key);
            if let Some(old) = terrained.outgrown.remove(&key) {
                commands.entity(old).try_despawn();
            }
        }
        // What an edit outdated stays on show until what replaces it lands.
        if stands.is_some() {
            let old = terrained.grass_sums.iter();
            let old: Vec<GrassKey> = old
                .filter(|(key, was)| sum(key) != **was)
                .map(|(key, _)| key.clone())
                .collect();
            for key in old {
                terrained.grass_sums.remove(&key);
                match terrained.grass_cells.remove(&key) {
                    Some(GrassSlot::Drawn(entity)) => {
                        terrained.outgrown.insert(key, entity);
                    }
                    Some(GrassSlot::Loading) => jobs.grass.cancel(&mut cells, &key),
                    _ => {}
                }
            }
        }
        for key in wanted {
            if terrained.grass_cells.contains_key(&key) {
                continue;
            }
            let (_, layer, gx, gz) = key.clone();
            let mut grass = terrained.spec.grass[layer as usize].clone();
            grass.density *= density;
            let built = built.clone();
            let min = [
                -half[0] + gx as f32 * GRASS_CELL,
                -half[1] + gz as f32 * GRASS_CELL,
            ];
            let max = [min[0] + GRASS_CELL, min[1] + GRASS_CELL];
            let centre = Vec3::new(min[0] + GRASS_CELL * 0.5, 0.0, min[1] + GRASS_CELL * 0.5);
            let world_cell = StreamingCells::cell_at(affine.transform_point3(centre));
            terrained
                .grass_cells
                .insert(key.clone(), GrassSlot::Loading);
            if stands.is_some() {
                terrained.grass_sums.insert(key.clone(), sum(&key));
            }
            jobs.grass.spawn(&mut cells, key, world_cell, move || {
                grass_cell(&built, &grass, layer as usize, min, max)
            });
        }
    }
}

/// One cell's blades as a mesh, centred on the cell.
fn grass_cell(
    built: &Built,
    grass: &blockloom_core::terrain::GrassLayer,
    layer: usize,
    min: [f32; 2],
    max: [f32; 2],
) -> Option<(Mesh, usize, [f32; 3])> {
    let ground = built.geometry.ground(Some(&built.weights));
    let map = built
        .grass_maps
        .get(layer)
        .and_then(Option::as_ref)
        .and_then(Grid::mask);
    let rules = built.stands.as_ref().and_then(|s| s.grass_rules(layer));
    let blades = grass_blades(&ground, grass, rules, map, min, max, BLADES_PER_CELL);
    if blades.is_empty() {
        return None;
    }
    let height = blades.iter().map(|b| b.root[1]).sum::<f32>() / blades.len() as f32;
    let origin = [(min[0] + max[0]) * 0.5, height, (min[1] + max[1]) * 0.5];
    let data = grass_mesh(&blades, grass, origin);
    let mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, data.normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, data.uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, data.colors)
    .with_inserted_indices(Indices::U32(data.indices));
    Some((mesh, blades.len(), origin))
}

pub fn land_grass(
    mut commands: Commands,
    engine: NonSend<Engine>,
    mut jobs: ResMut<TerrainJobs>,
    mut cells: ResMut<StreamingCells>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut roots: Query<&mut Terrained>,
) {
    for (key, result) in jobs.grass.poll(&mut cells) {
        let Some(&root) = engine.entities.get(&key.0) else {
            continue;
        };
        let Ok(mut terrained) = roots.get_mut(root) else {
            continue;
        };
        if !matches!(terrained.grass_cells.get(&key), Some(GrassSlot::Loading)) {
            continue;
        }
        let slot = match (result, terrained.grass_materials.get(key.1 as usize)) {
            (Some((mesh, blades, origin)), Some(material)) => GrassSlot::Drawn(
                commands
                    .spawn((
                        GrassCell { blades },
                        Mesh3d(meshes.add(mesh)),
                        MeshMaterial3d(material.clone()),
                        Transform::from_translation(Vec3::from(origin)),
                        bevy::light::NotShadowCaster,
                        ChildOf(root),
                    ))
                    .id(),
            ),
            _ => GrassSlot::Empty,
        };
        if let Some(old) = terrained.outgrown.remove(&key) {
            commands.entity(old).try_despawn();
        }
        terrained.grass_cells.insert(key, slot);
    }
}

// ─── Scatter ───────────────────────────────────────────────────────────────

/// What each level of a scatter instance shows.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Part {
    Near,
    Far,
    Billboard,
}

/// A scattered tree or rock: its parts by level.
#[derive(Component, Default)]
pub struct ScatterInstance {
    pub levels: Vec<Part>,
    pub parts: Vec<(Part, Entity)>,
}

/// A part holder waiting on a model file.
#[derive(Component)]
pub struct PendingModel {
    gltf: Handle<Gltf>,
    key: String,
    tint: f32,
}

/// What an instance of a layer collides as at a scale, and how far over its
/// foot.
fn solid(layer: &ScatterLayer, scale: f32) -> (rp::Collider, Vec3) {
    let r = layer.radius.max(0.05) * scale;
    let half = shape_height(layer.shape) * 0.5 * scale;
    let rock = layer.shape == ScatterShape::Rock;
    let solid = if layer.length > 0.0 {
        let reach = (layer.length * 0.5 * scale - r).max(0.0);
        rp::Collider::capsule(Vec3::X * -reach, Vec3::X * reach, r)
    } else if rock && layer.model.is_empty() {
        rp::Collider::ball(r)
    } else {
        rp::Collider::cylinder(half, r)
    };
    let lift = match (layer.length > 0.0, rock) {
        (true, _) => r,
        (_, true) => r * 0.5,
        _ => half,
    };
    (solid, Vec3::Y * lift)
}

/// An instance's solid and where it lies, as one of many in a body.
pub(super) fn solid_at(layer: &ScatterLayer, instance: &Instance) -> (Vec3, Quat, rp::Collider) {
    let (solid, lift) = solid(layer, instance.scale);
    let turn = Quat::from_array(instance.rotation);
    let at = Vec3::from(instance.position) + turn * lift;
    (at, turn, solid)
}

/// An instance as its solid alone, for a world nobody looks at.
pub fn trunk(layer: &ScatterLayer, instance: &Instance) -> impl Bundle + use<> {
    let (solid, lift) = solid(layer, 1.0);
    let at = Transform::from_translation(Vec3::from(instance.position))
        .with_rotation(Quat::from_array(instance.rotation))
        .with_scale(Vec3::splat(instance.scale));
    (
        rp::RigidBody::Fixed,
        solid,
        at * Transform::from_translation(lift),
    )
}

/// Places every scatter layer's instances under the root. Answers what it
/// spawned and how many instances.
pub fn spawn_scatter(
    world: &mut World,
    root: Entity,
    spec: &TerrainSpec,
    built: &Arc<Built>,
    dir: Option<&Path>,
) -> (Vec<Entity>, usize) {
    let mut spawned = Vec::new();
    let mut count = 0;
    for (index, layer) in spec.scatter.iter().enumerate() {
        let Some(instances) = built.scatter.get(index) else {
            continue;
        };
        if instances.is_empty() {
            continue;
        }
        let look = Look::of(world, layer, dir);
        for instance in instances {
            let transform = Transform::from_translation(Vec3::from(instance.position))
                .with_rotation(Quat::from_array(instance.rotation))
                .with_scale(Vec3::splat(instance.scale));
            let holder = world
                .spawn((
                    transform,
                    Visibility::default(),
                    look.group.clone(),
                    ChildOf(root),
                ))
                .id();
            let record = InstanceRecord {
                tint: Vec4::new(instance.tint, instance.tint, instance.tint, 1.0),
                ..InstanceRecord::IDENTITY
            };
            let mut parts = Vec::new();
            for (part, source) in &look.sources {
                let visibility = if look.order.first() == Some(part) {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
                let entity = world
                    .spawn((Transform::default(), visibility, ChildOf(holder)))
                    .id();
                match source {
                    Source::Mesh(part) => {
                        world.entity_mut(entity).insert(Mesh3d(part.mesh.clone()));
                        let base = Some(part.base.clone());
                        attach_instanced(world, entity, part.key.clone(), base, record);
                    }
                    Source::Model { gltf, key } => {
                        world.entity_mut(entity).insert(PendingModel {
                            gltf: gltf.clone(),
                            key: key.clone(),
                            tint: instance.tint,
                        });
                    }
                }
                parts.push((*part, entity));
            }
            if layer.collide {
                let (solid, lift) = solid(layer, 1.0);
                let lift = Transform::from_translation(lift);
                world.spawn((rp::RigidBody::Fixed, solid, lift, ChildOf(holder)));
            }
            world.entity_mut(holder).insert(ScatterInstance {
                levels: look.order.clone(),
                parts,
            });
            spawned.push(holder);
            count += 1;
        }
    }
    (spawned, count)
}

/// One mesh of a level, and the material it wears.
#[derive(Clone)]
pub(super) struct ModelPart {
    pub mesh: Handle<Mesh>,
    pub transform: Transform,
    /// What its material is shared under.
    pub key: String,
    pub base: StandardMaterial,
}

enum Source {
    Mesh(Box<ModelPart>),
    Model { gltf: Handle<Gltf>, key: String },
}

/// What a layer's instances draw as, level by level.
pub(super) struct Look {
    /// What it was made from.
    worn: [String; 4],
    distances: [f32; 3],
    sources: Vec<(Part, Source)>,
    pub group: LodGroup,
    /// What each level of the group shows.
    pub order: Vec<Part>,
    /// Models taken apart, once they have loaded.
    ready: Mutex<HashMap<Part, Arc<Vec<ModelPart>>>>,
}

impl Look {
    fn made_from(layer: &ScatterLayer) -> ([String; 4], [f32; 3]) {
        (
            [
                layer.model.clone(),
                layer.model_lod1.clone(),
                layer.billboard.clone(),
                format!("{:?}{}", layer.shape, layer.color),
            ],
            [
                layer.lod1_distance,
                layer.billboard_distance,
                layer.cull_distance,
            ],
        )
    }

    /// Whether a layer would look no different.
    pub fn fits(&self, layer: &ScatterLayer) -> bool {
        let (worn, distances) = Self::made_from(layer);
        self.worn == worn && self.distances == distances
    }

    pub fn of(world: &mut World, layer: &ScatterLayer, dir: Option<&Path>) -> Look {
        let (worn, distances) = Self::made_from(layer);
        let height = shape_height(layer.shape);
        let radius = height.max(1.0) * 0.6;
        let mut sources = vec![
            (Part::Near, level_parts(world, layer, dir, Part::Near)),
            (Part::Far, level_parts(world, layer, dir, Part::Far)),
        ];
        let screen = |distance: f32| radius / (distance.max(0.01) * (REFERENCE_FOV * 0.5).tan());
        let mut levels = vec![(screen(layer.lod1_distance), Part::Near)];
        match billboard_part(world, layer, dir, height) {
            Some(billboard) => {
                sources.push((Part::Billboard, billboard));
                levels.push((screen(layer.billboard_distance), Part::Far));
                levels.push((screen(layer.cull_distance), Part::Billboard));
            }
            None => levels.push((screen(layer.cull_distance), Part::Far)),
        }
        levels.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut group = LodGroup::new(radius);
        for (min_screen, _) in &levels {
            group = group.level(*min_screen, None);
        }
        Look {
            worn,
            distances,
            sources,
            group,
            order: levels.iter().map(|(_, part)| *part).collect(),
            ready: Mutex::default(),
        }
    }

    /// The meshes of a level, or `None` while its model loads.
    pub fn parts(&self, world: &World, part: Part) -> Option<Arc<Vec<ModelPart>>> {
        let mut ready = self.ready.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(parts) = ready.get(&part) {
            return Some(parts.clone());
        }
        let source = self.sources.iter().find(|(own, _)| *own == part);
        let parts = match source.map(|(_, source)| source) {
            None => Vec::new(),
            Some(Source::Mesh(part)) => vec![(**part).clone()],
            Some(Source::Model { gltf, key }) => {
                let assets = world.resource::<AssetServer>();
                if assets.load_state(gltf).is_failed() {
                    Vec::new()
                } else if assets.is_loaded_with_dependencies(gltf) {
                    model_parts(
                        world.resource::<Assets<Gltf>>().get(gltf)?,
                        world.resource(),
                        world.resource(),
                        world.resource(),
                        key,
                    )
                } else {
                    return None;
                }
            }
        };
        let parts = Arc::new(parts);
        ready.insert(part, parts.clone());
        Some(parts)
    }
}

/// A model's meshes. Nodes draw at their own transforms, so a nested
/// hierarchy flattens.
fn model_parts(
    gltf: &Gltf,
    nodes: &Assets<GltfNode>,
    meshes: &Assets<GltfMesh>,
    materials: &Assets<bevy::gltf::GltfMaterial>,
    key: &str,
) -> Vec<ModelPart> {
    let mut out = Vec::new();
    for (n, node) in gltf.nodes.iter().filter_map(|h| nodes.get(h)).enumerate() {
        let Some(mesh) = node.mesh.as_ref().and_then(|h| meshes.get(h)) else {
            continue;
        };
        for (p, primitive) in mesh.primitives.iter().enumerate() {
            let base = primitive
                .material
                .as_ref()
                .and_then(|h| materials.get(h))
                .map(bevy::pbr::gltf::standard_material_from_gltf_material)
                .unwrap_or_default();
            out.push(ModelPart {
                mesh: primitive.mesh.clone(),
                transform: node.transform,
                key: format!("{key}:{n}:{p}"),
                base,
            });
        }
    }
    out
}

/// A level's parts: the layer's model (or its lighter one far away), or a
/// procedural shape.
fn level_parts(world: &mut World, layer: &ScatterLayer, dir: Option<&Path>, part: Part) -> Source {
    let file = match part {
        Part::Far if !layer.model_lod1.is_empty() => &layer.model_lod1,
        _ => &layer.model,
    };
    if !file.is_empty() {
        return model_source(world, dir, file);
    }
    let detail = if part == Part::Near { 1.0 } else { 0.45 };
    let mesh =
        world
            .resource_mut::<Assets<Mesh>>()
            .add(shape_mesh(layer.shape, &layer.color, detail));
    Source::Mesh(Box::new(ModelPart {
        mesh,
        transform: Transform::default(),
        key: "scatter-shape".to_string(),
        base: StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: 0.85,
            ..default()
        },
    }))
}

fn model_source(world: &World, dir: Option<&Path>, file: &str) -> Source {
    let path = crate::world::asset_path(dir, file);
    let gltf = world.resource::<AssetServer>().load::<Gltf>(path.clone());
    Source::Model {
        gltf,
        key: format!("scatter-model:{}", path.display()),
    }
}

/// The layer's far model, or crossed quads showing its image.
fn billboard_part(
    world: &mut World,
    layer: &ScatterLayer,
    dir: Option<&Path>,
    height: f32,
) -> Option<Source> {
    if layer.billboard.is_empty() {
        return None;
    }
    let kind = Path::new(&layer.billboard)
        .extension()?
        .to_ascii_lowercase();
    if kind == "glb" || kind == "gltf" {
        return Some(model_source(world, dir, &layer.billboard));
    }
    let path = crate::world::asset_path(dir, &layer.billboard);
    let texture = world.resource::<AssetServer>().load::<Image>(path.clone());
    let tint = parse_color(&layer.color);
    let mesh = world
        .resource_mut::<Assets<Mesh>>()
        .add(crossed_quads(height * 0.75, height));
    Some(Source::Mesh(Box::new(ModelPart {
        mesh,
        transform: Transform::default(),
        key: format!("scatter-billboard:{}:{}", path.display(), layer.color),
        base: StandardMaterial {
            base_color: tint,
            base_color_texture: Some(texture),
            alpha_mode: AlphaMode::Mask(0.5),
            double_sided: true,
            cull_mode: None,
            perceptual_roughness: 0.9,
            ..default()
        },
    })))
}

/// Shows the parts of whichever level an instance moved to.
pub fn swap_levels(
    event: On<LodChanged>,
    instances: Query<&ScatterInstance>,
    mut visibility: Query<&mut Visibility>,
) {
    let Ok(instance) = instances.get(event.entity) else {
        return;
    };
    let showing = event
        .level
        .and_then(|level| instance.levels.get(level))
        .copied();
    for (part, entity) in &instance.parts {
        if let Ok(mut v) = visibility.get_mut(*entity) {
            let wanted = if Some(*part) == showing {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            if *v != wanted {
                *v = wanted;
            }
        }
    }
}

/// Fills part holders with a model's meshes once the file has loaded.
pub fn attach_models(
    mut commands: Commands,
    assets: Res<AssetServer>,
    gltfs: Res<Assets<Gltf>>,
    nodes: Res<Assets<GltfNode>>,
    gltf_meshes: Res<Assets<GltfMesh>>,
    materials: Res<Assets<bevy::gltf::GltfMaterial>>,
    pending: Query<(Entity, &PendingModel)>,
) {
    for (entity, model) in &pending {
        if assets.load_state(&model.gltf).is_failed() {
            commands.entity(entity).remove::<PendingModel>();
            continue;
        }
        if !assets.is_loaded_with_dependencies(&model.gltf) {
            continue;
        }
        let Some(gltf) = gltfs.get(&model.gltf) else {
            continue;
        };
        let record = InstanceRecord {
            tint: Vec4::new(model.tint, model.tint, model.tint, 1.0),
            ..InstanceRecord::IDENTITY
        };
        for part in model_parts(gltf, &nodes, &gltf_meshes, &materials, &model.key) {
            let child = commands
                .spawn((Mesh3d(part.mesh), part.transform, ChildOf(entity)))
                .id();
            commands.queue(move |world: &mut World| {
                attach_instanced(world, child, part.key, Some(part.base), record);
            });
        }
        commands.entity(entity).remove::<PendingModel>();
    }
}

fn shape_height(shape: ScatterShape) -> f32 {
    match shape {
        ScatterShape::Tree => 5.0,
        ScatterShape::Pine => 5.3,
        ScatterShape::Bush => 1.1,
        ScatterShape::Rock => 0.85,
    }
}

/// Vertex-colored geometry for a procedural shape; `detail` below 1 is the
/// lighter level.
pub fn shape_mesh(shape: ScatterShape, color: &str, detail: f32) -> Mesh {
    let crown = hex_to_linear(color);
    let crown = [crown[0], crown[1], crown[2], 1.0];
    let bark = [0.16, 0.10, 0.06, 1.0];
    let segments = ((12.0 * detail).round() as u32).max(5);
    let rings = ((8.0 * detail).round() as u32).max(3);
    let mut builder = Builder::default();
    match shape {
        ScatterShape::Tree => {
            builder.cone(Vec3::ZERO, 0.2, 0.14, 2.4, segments.min(8), bark);
            builder.blob(
                Vec3::new(0.0, 3.4, 0.0),
                Vec3::new(1.6, 1.5, 1.6),
                segments,
                rings,
                crown,
                0.12,
            );
        }
        ScatterShape::Pine => {
            builder.cone(Vec3::ZERO, 0.16, 0.1, 1.4, segments.min(8), bark);
            for (y, r, h) in [(1.0, 1.5, 2.2), (2.2, 1.15, 1.9), (3.3, 0.8, 2.0)] {
                builder.cone(Vec3::new(0.0, y, 0.0), r, 0.0, h, segments, crown);
            }
        }
        ScatterShape::Bush => {
            builder.blob(
                Vec3::new(0.0, 0.5, 0.0),
                Vec3::new(0.9, 0.6, 0.9),
                segments,
                rings,
                crown,
                0.15,
            );
        }
        ScatterShape::Rock => {
            builder.blob(
                Vec3::new(0.0, 0.3, 0.0),
                Vec3::new(0.8, 0.55, 0.7),
                segments,
                rings,
                crown,
                0.25,
            );
        }
    }
    builder.finish()
}

#[derive(Default)]
struct Builder {
    positions: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Builder {
    /// A capped cone (or cylinder) standing on `base`.
    fn cone(
        &mut self,
        base: Vec3,
        bottom: f32,
        top: f32,
        height: f32,
        segments: u32,
        color: [f32; 4],
    ) {
        let first = self.positions.len() as u32;
        for ring in 0..2 {
            let (y, r) = if ring == 0 {
                (0.0, bottom)
            } else {
                (height, top)
            };
            for s in 0..segments {
                let a = s as f32 / segments as f32 * std::f32::consts::TAU;
                self.positions
                    .push((base + Vec3::new(a.cos() * r, y, a.sin() * r)).to_array());
                self.colors.push(color);
            }
        }
        for s in 0..segments {
            let (a, b) = (first + s, first + (s + 1) % segments);
            let (c, d) = (a + segments, b + segments);
            self.indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
        // Bottom cap.
        let centre = self.positions.len() as u32;
        self.positions.push(base.to_array());
        self.colors.push(color);
        for s in 0..segments {
            self.indices
                .extend_from_slice(&[centre, first + s, first + (s + 1) % segments]);
        }
    }

    /// A lumpy ellipsoid.
    fn blob(
        &mut self,
        centre: Vec3,
        radii: Vec3,
        segments: u32,
        rings: u32,
        color: [f32; 4],
        lumps: f32,
    ) {
        let first = self.positions.len() as u32;
        for ring in 0..=rings {
            let v = ring as f32 / rings as f32 * std::f32::consts::PI;
            for s in 0..segments {
                let u = s as f32 / segments as f32 * std::f32::consts::TAU;
                let dir = Vec3::new(v.sin() * u.cos(), v.cos(), v.sin() * u.sin());
                let bump = 1.0
                    + lumps
                        * ((u * 3.0).sin() * (v * 2.0 + 1.3).cos()
                            + (u * 5.0 + v * 3.0).sin() * 0.5);
                self.positions
                    .push((centre + dir * radii * bump).to_array());
                self.colors.push(color);
            }
        }
        for ring in 0..rings {
            for s in 0..segments {
                let a = first + ring * segments + s;
                let b = first + ring * segments + (s + 1) % segments;
                let c = a + segments;
                let d = b + segments;
                self.indices.extend_from_slice(&[a, b, c, b, d, c]);
            }
        }
    }

    fn finish(self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
        .with_inserted_indices(Indices::U32(self.indices));
        mesh.compute_smooth_normals();
        mesh
    }
}

/// Two quads crossing on the vertical axis, standing on the origin.
fn crossed_quads(width: f32, height: f32) -> Mesh {
    let w = width * 0.5;
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();
    for (axis, normal) in [(Vec3::X, Vec3::Z), (Vec3::Z, Vec3::X)] {
        let first = positions.len() as u32;
        for (u, v) in [(0.0, 1.0), (1.0, 1.0), (1.0, 0.0), (0.0, 0.0)] {
            let p = axis * (u * 2.0 - 1.0) * w + Vec3::Y * (1.0 - v) * height;
            positions.push(p.to_array());
            normals.push(normal.to_array());
            uvs.push([u, v]);
        }
        indices.extend_from_slice(&[first, first + 1, first + 2, first, first + 2, first + 3]);
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_shapes_have_normals_and_a_lighter_level() {
        for shape in [
            ScatterShape::Tree,
            ScatterShape::Pine,
            ScatterShape::Bush,
            ScatterShape::Rock,
        ] {
            let near = shape_mesh(shape, "#4A7A30", 1.0);
            let far = shape_mesh(shape, "#4A7A30", 0.45);
            assert!(near.attribute(Mesh::ATTRIBUTE_NORMAL).is_some());
            assert!(far.count_vertices() < near.count_vertices(), "{shape:?}");
        }
    }
}
