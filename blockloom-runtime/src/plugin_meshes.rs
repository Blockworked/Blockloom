//! The mesh submission service: meshes plugins ask the world to draw.
//!
//! One root per named mesh owns the collider and optional material children.
//! Instances share the surfaces. End of play clears all draws and assets.

pub(crate) mod draw;
pub(crate) mod handoff;
mod mass;
#[cfg(feature = "plugins")]
pub(crate) use mass::MaterialLoad;

use crate::bridge;
use crate::engine::{Engine, PhysicsPose, PrevPose};
use crate::plugins::MeshOp;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::PrimitiveTopology;
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_plugin_api::mesh::{ColliderKind, MeshBlend, MeshSocket, MeshSubmission};
use blockloom_protocol::RuntimeMessage;
use std::collections::{BTreeMap, HashMap, HashSet};

#[cfg(feature = "plugins")]
use crate::plugin_compute::ComputeLink;
#[cfg(not(feature = "plugins"))]
#[derive(Resource)]
pub struct ComputeLink;
#[cfg(not(feature = "plugins"))]
impl ComputeLink {
    fn bind_mesh(&self, _: AssetId<Mesh>, _: &str, _: &str, _: u32) {}
    fn unbind_mesh(&self, _: AssetId<Mesh>) {}
    fn available(&self) -> Option<bool> {
        Some(false)
    }
}

/// Marks the fixed-step solver readback that post-physics plugin hooks read.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PluginReadbackSet;

/// Marks the entity a plugin's mesh became.
#[derive(Component)]
pub struct PluginMesh;

/// A plugin's movable mesh body, named the way a rider's support names it.
/// Kinematic and solver-owned dynamic bodies both carry it; fixed meshes do not.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct PluginBody(pub String);

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginMemberTag {
    pub incarnation: u64,
    pub shape_revision: u64,
    pub collider_generation: u64,
}

/// Reverse lookup for contact witnesses without scanning all resident meshes.
#[derive(Component)]
pub(crate) struct ColliderOwner(pub (String, String));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemberAuthority {
    Fixed,
    Kinematic,
    Dynamic,
}

/// Stable member state the native joint layer resolves endpoints against.
#[derive(Clone, Debug)]
pub(crate) struct PluginMember {
    pub entity: Entity,
    pub incarnation: u64,
    pub shape_revision: u64,
    pub sockets: BTreeMap<String, MeshSocket>,
    pub authority: MemberAuthority,
    pub collider_generation: u64,
}

impl PluginBody {
    pub fn new(plugin: &str, name: &str) -> Self {
        PluginBody(format!("{}{plugin}/{name}", Self::PREFIX))
    }

    /// No actor id starts this way.
    pub const PREFIX: &'static str = "plugin:";
}

/// Marks an entity that is one copy of an instance set.
#[derive(Component)]
pub struct PluginInstance;

#[derive(Component)]
pub struct Crossfade {
    elapsed: f32,
    duration: f32,
    retire: bool,
}

pub fn crossfade(
    mut commands: Commands,
    time: Res<Time>,
    mut state: ResMut<PluginMeshes>,
    cameras: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut meshes: Query<(Entity, &GlobalTransform, &mut Crossfade)>,
) {
    let mut cameras = cameras.iter().filter(|(camera, _)| camera.is_active);
    let camera = cameras.next().map(|(_, pose)| pose.translation());
    let camera = if cameras.next().is_none() {
        camera
    } else {
        None
    };
    for (entity, pose, mut fade) in &mut meshes {
        fade.elapsed += time.delta_secs();
        if fade.elapsed >= fade.duration || camera.is_none() {
            if fade.retire {
                state.retired.retain(|old| *old != entity);
                commands.entity(entity).despawn();
            } else {
                commands
                    .entity(entity)
                    .remove::<(Crossfade, bevy::camera::visibility::VisibilityRange)>();
            }
            continue;
        }
        let progress = (fade.elapsed / fade.duration).clamp(0.0, 1.0);
        let distance = pose.translation().distance(camera.unwrap());
        let range = distance - progress..distance + 1.0 - progress;
        commands
            .entity(entity)
            .insert(bevy::camera::visibility::VisibilityRange {
                start_margin: if fade.retire { 0.0..0.0 } else { range.clone() },
                end_margin: if fade.retire {
                    range
                } else {
                    f32::MAX..f32::MAX
                },
                use_aabb: false,
            });
    }
}

/// Which entity holds each (plugin, name), and the materials in use.
#[derive(Resource, Default)]
pub struct PluginMeshes {
    handoffs: handoff::Handoffs,
    live: HashMap<(String, String), Entity>,
    transitions: HashMap<(String, String), u16>,
    retired: Vec<Entity>,
    hidden: HashSet<(String, String)>,
    /// What each mesh draws with, so a set of copies can share it.
    assets: BTreeMap<(String, String), draw::Published>,
    instances: HashMap<(String, String), Vec<Entity>>,
    materials: draw::Materials,
    quads: HashMap<
        (String, String),
        (
            Handle<crate::plugin_quads::QuadMaterial>,
            bevy::camera::primitives::Aabb,
        ),
    >,
    pub(crate) members: HashMap<(String, String), PluginMember>,
    pub(crate) tick: u64,
}

#[cfg(test)]
impl PluginMeshes {
    pub fn len(&self) -> usize {
        self.live.len()
    }

    pub fn is_empty(&self) -> bool {
        self.live.is_empty() && self.instances.is_empty()
    }
}

fn raster_mesh(data: &MeshSubmission, count: usize) -> Mesh {
    let mut positions = vec![[0.0; 3]; count];
    let mut normals = vec![[0.0; 3]; count];
    let mut colors = vec![[0.0; 4]; count];
    let textured = !data.uvs.is_empty();
    let mut uvs = vec![[0.0; 2]; count];
    // Keep the CPU fallback visible until the compute buffer has completed.
    for (out, &index) in data.indices.iter().enumerate() {
        let i = index as usize;
        positions[out].copy_from_slice(&data.positions[i * 3..i * 3 + 3]);
        normals[out].copy_from_slice(&data.normals[i * 3..i * 3 + 3]);
        colors[out].copy_from_slice(&data.colors[i * 4..i * 4 + 4]);
        if textured {
            uvs[out].copy_from_slice(&data.uvs[i * 2..i * 2 + 2]);
        }
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    if textured {
        mesh = mesh.with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    }
    mesh
}

pub(crate) fn alpha_mode(blend: MeshBlend) -> AlphaMode {
    match blend {
        MeshBlend::Opaque => AlphaMode::Opaque,
        MeshBlend::Cutout => AlphaMode::Mask(0.5),
        MeshBlend::Translucent | MeshBlend::Guide => AlphaMode::Blend,
    }
}

/// A dynamic member's mass, optionally with an explicit centre of mass in the
/// body frame. The inertia is shifted to the requested centre so the solver
/// uses the plugin's authored balance point rather than the compound's centroid.
fn collider_mass(
    shape: &rp::Collider,
    mass: f32,
    center_of_mass: Option<[f32; 3]>,
) -> rp::ColliderMassProperties {
    let Some(center) = center_of_mass else {
        return rp::ColliderMassProperties::Mass(mass);
    };
    let mut props = shape.mass_properties(1.0).into_rapier();
    let volume_mass = props.mass();
    if !(volume_mass.is_finite() && volume_mass > 0.0) {
        return rp::ColliderMassProperties::Mass(mass);
    }
    props.set_mass(mass, true);
    let target = Vec3::from_array(center);
    let offset = props.local_com - target;
    let inertia = if offset.length_squared() > 1e-12 {
        let parallel = (Mat3::from_diagonal(Vec3::splat(offset.length_squared()))
            - Mat3::from_cols(offset * offset.x, offset * offset.y, offset * offset.z))
            * mass;
        props.reconstruct_inertia_matrix() + parallel
    } else {
        props.reconstruct_inertia_matrix()
    };
    let shifted =
        bevy_rapier3d::rapier::dynamics::MassProperties::with_inertia_matrix(target, mass, inertia);
    rp::ColliderMassProperties::MassProperties(rp::MassProperties::from_rapier(shifted))
}

fn collider(data: &MeshSubmission) -> Option<rp::Collider> {
    if data.collider_kind == ColliderKind::Compound {
        let mut parts = Vec::with_capacity(data.collider_boxes.len() + data.collider_hulls.len());
        for b in &data.collider_boxes {
            let [x, y, z] = b.half_extents;
            parts.push((
                Vec3::from(b.center),
                Quat::IDENTITY,
                rp::Collider::cuboid(x, y, z),
            ));
        }
        for points in &data.collider_hulls {
            let origin = Vec3::from(*points.first()?);
            let local: Vec<_> = points.iter().map(|&p| Vec3::from(p) - origin).collect();
            parts.push((origin, Quat::IDENTITY, rp::Collider::convex_hull(&local)?));
        }
        return (!parts.is_empty()).then(|| rp::Collider::compound(parts));
    }
    let vertices: Vec<Vec3> = data
        .positions
        .as_chunks::<3>()
        .0
        .iter()
        .map(|v| Vec3::from(*v))
        .collect();
    let triangles: Vec<[u32; 3]> = data.indices.as_chunks::<3>().0.to_vec();
    // An empty mesh has nothing to collide with.
    if triangles.is_empty() {
        return None;
    }
    match data.collider_kind {
        ColliderKind::Trimesh => rp::Collider::trimesh(vertices, triangles).ok(),
        // Each edge's normal becomes the sum of the faces that share it, so a
        // body sliding across a seam between coplanar faces sees the plane,
        // not the edge. The vertices must merge for faces to share edges.
        ColliderKind::Terrain => rp::Collider::trimesh_with_flags(
            vertices,
            triangles,
            rp::TriMeshFlags::FIX_INTERNAL_EDGES | rp::TriMeshFlags::MERGE_DUPLICATE_VERTICES,
        )
        .ok(),
        ColliderKind::ConvexHull => rp::Collider::convex_hull(&vertices),
        ColliderKind::Aabb => {
            let (min, max) = vertices.iter().fold(
                (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
                |(lo, hi), v| (lo.min(*v), hi.max(*v)),
            );
            let half = (max - min) / 2.0;
            Some(rp::Collider::compound(vec![(
                (min + max) / 2.0,
                Quat::IDENTITY,
                rp::Collider::cuboid(half.x.max(1e-4), half.y.max(1e-4), half.z.max(1e-4)),
            )]))
        }
        ColliderKind::Compound => unreachable!(),
    }
}

/// Moves posed bodies in the fixed step their plugin posed them in, so the
/// motor carries riders and the sweep meets the deck where the tick put it.
/// Other operations, and poses for bodies not spawned yet, wait for [`sync`].
pub fn apply_poses(
    mut engine: NonSendMut<Engine>,
    mut bodies: Query<(
        &PluginBody,
        &mut Transform,
        Option<&mut rp::Velocity>,
        Option<&rp::RigidBody>,
        Option<&mut PhysicsPose>,
    )>,
) {
    if !engine
        .plugins
        .meshes
        .iter()
        .any(|op| matches!(op, MeshOp::Pose { .. }))
    {
        return;
    }
    let operations = std::mem::take(&mut engine.plugins.meshes);
    let mut rest = Vec::with_capacity(operations.len());
    for op in operations {
        let MeshOp::Pose { plugin, pose } = op else {
            rest.push(op);
            continue;
        };
        let key = PluginBody::new(&plugin, &pose.name);
        let Some((_, mut at, velocity, body, settled)) =
            bodies.iter_mut().find(|(body, ..)| **body == key)
        else {
            rest.push(MeshOp::Pose { plugin, pose });
            continue;
        };
        if body.is_some_and(|b| *b != rp::RigidBody::KinematicPositionBased) {
            continue;
        }
        at.translation = Vec3::from(pose.position);
        at.rotation = Quat::from_array(pose.rotation).normalize();
        // An origin shift or teleport must not draw a sweep across the map.
        if let Some(mut settled) = settled
            && settled.0.translation.distance_squared(at.translation) > 25.
        {
            settled.0 = *at;
        }
        if let Some(mut v) = velocity {
            v.linear = Vec3::from(pose.velocity);
            v.angular = Vec3::from(pose.angular_velocity);
        }
    }
    engine.plugins.meshes = rest;
}

/// Read backward so a later ordinary edit to the same tile stays in Update.
#[cfg(feature = "plugins")]
fn material_batches(operations: Vec<MeshOp>) -> (Vec<MeshOp>, Vec<MeshOp>) {
    // A new scene may reuse names. Never move a replacement across a reset.
    if operations.iter().any(|op| matches!(op, MeshOp::Clear)) {
        return (operations, Vec::new());
    }
    let mut requested = HashMap::<String, HashSet<String>>::new();
    let (mut fixed, mut later) = (Vec::new(), Vec::new());
    for op in operations.into_iter().rev() {
        let selected = match op {
            MeshOp::BeforeSolve { plugin, names } => {
                requested.entry(plugin).or_default().extend(names);
                continue;
            }
            MeshOp::Put {
                ref plugin,
                ref mesh,
            } => requested
                .get(plugin)
                .is_some_and(|set| set.contains(&mesh.name)),
            MeshOp::Remove {
                ref plugin,
                ref name,
            }
            | MeshOp::Visibility {
                ref plugin,
                ref name,
                ..
            } => requested.get(plugin).is_some_and(|set| set.contains(name)),
            _ => false,
        };
        if selected {
            fixed.push(op);
        } else {
            later.push(op);
        }
    }
    fixed.reverse();
    later.reverse();
    (fixed, later)
}

/// Publish material changes before Rapier even during several solves per frame.
#[cfg(feature = "plugins")]
pub(crate) fn sync_material(mut commands: Commands, mut engine: NonSendMut<Engine>) {
    if engine.plugins.mass_pending {
        // A member and its mass update form one ordered batch.
        commands.run_system_cached(sync);
        return;
    }
    if !engine.plugins.terrain_pending {
        return;
    }
    engine.plugins.terrain_pending = false;
    let (fixed, later) = material_batches(std::mem::take(&mut engine.plugins.meshes));
    engine.plugins.meshes = fixed;
    commands.run_system_cached(sync);
    // Restore the ordinary queue after sync has consumed the selected replacements.
    if !later.is_empty() {
        commands.queue(move |world: &mut World| {
            world.non_send_mut::<Engine>().plugins.meshes.extend(later);
        });
    }
}

/// Applies the queued mesh operations in the order the plugins made them.
pub fn sync(
    mut commands: Commands,
    mut engine: NonSendMut<Engine>,
    mut state: ResMut<PluginMeshes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    lod: Option<Res<crate::plugins::LodBridge>>,
    mut textures: draw::Textures,
    link: Option<Res<ComputeLink>>,
    mut quad_materials: Option<ResMut<Assets<crate::plugin_quads::QuadMaterial>>>,
    mut buffers: Option<ResMut<Assets<bevy::render::storage::ShaderBuffer>>>,
    mut caves: Option<ResMut<crate::culling::CaveCulling>>,
    mut joints: Option<ResMut<crate::plugin_joints::PluginJoints>>,
    mut doors: Option<ResMut<crate::doorways3::Doorways3>>,
) {
    if engine.plugins.meshes.is_empty() {
        return;
    }
    if let Some(joints) = joints.as_deref()
        && crate::plugin_joints::blocks_edit(doors.as_deref_mut(), &engine, joints)
    {
        return;
    }
    engine.plugins.mass_pending = false;
    engine.plugins.terrain_pending = false;
    let operations = std::mem::take(&mut engine.plugins.meshes);
    // Intermediate mesh updates in one batch are not member replacements: a
    // joint waiting for a brand-new member may still bind after this sync.
    let existing_before: HashSet<_> = state.members.keys().cloned().collect();
    let incoming: HashSet<_> = operations
        .iter()
        .filter_map(|op| match op {
            MeshOp::Put { plugin, mesh } if mesh.transition_ms > 0 => Some(plugin.clone()),
            _ => None,
        })
        .collect();
    let transitioning: HashSet<_> = operations
        .iter()
        .filter_map(|op| {
            let (plugin, name) = match op {
                MeshOp::Remove { plugin, name } => (plugin, name),
                MeshOp::Put { plugin, mesh } => (plugin, &mesh.name),
                _ => return None,
            };
            (incoming.contains(plugin)
                && state
                    .transitions
                    .get(&(plugin.clone(), name.clone()))
                    .is_some_and(|ms| *ms > 0))
            .then(|| plugin.clone())
        })
        .collect();
    if !transitioning.is_empty() {
        for entity in state.retired.drain(..) {
            commands.entity(entity).despawn();
        }
    }
    let mut created = None;
    for op in operations {
        let fresh = created.take();
        match op {
            MeshOp::BeforeSolve { .. } => continue,
            MeshOp::PreloadTiles(paths) => {
                for path in paths {
                    textures.image(
                        engine.project_dir.as_deref(),
                        &mut state.materials,
                        &path,
                        true,
                    );
                }
            }
            MeshOp::Mass { plugin, mass } => {
                mass::apply(&mut commands, &state, plugin, mass, fresh);
            }
            MeshOp::Handoff { plugin, change } => {
                state.handoff(&mut commands, plugin, change);
            }
            MeshOp::Put { plugin, mesh } => {
                let key = (plugin.clone(), mesh.name.clone());
                let authority = mesh.body.as_ref().map_or(MemberAuthority::Fixed, |b| {
                    if b.kinematic {
                        MemberAuthority::Kinematic
                    } else {
                        MemberAuthority::Dynamic
                    }
                });
                let old_member = state.members.get(&key).cloned();
                let mut reuse = None;
                if let (Some(old), Some(member)) = (&old_member, &mesh.member)
                    && state
                        .live
                        .get(&key)
                        .is_some_and(|entity| *entity == old.entity)
                    && old.authority == authority
                {
                    if member.shape_revision < old.shape_revision {
                        // A stale shape job never overwrites a newer member.
                        continue;
                    }
                    if member.incarnation == old.incarnation {
                        reuse = Some(old.entity);
                    }
                }
                let shape_changed = match (&reuse, &old_member, &mesh.member) {
                    (Some(_), Some(old), Some(new)) => old.shape_revision != new.shape_revision,
                    _ => true,
                };
                let new_shape = if shape_changed && mesh.collider {
                    let shape = collider(&mesh);
                    if shape.is_none() && mesh.body.is_some() {
                        warn!(
                            "Invalid collider for {plugin}/{}: supply a solid moving shape",
                            mesh.name
                        );
                        continue;
                    }
                    shape
                } else {
                    None
                };
                if reuse.is_none() {
                    if let Some(old) = state.live.remove(&key) {
                        if transitioning.contains(&plugin) && mesh.transition_ms > 0 {
                            commands.entity(old).insert(Crossfade {
                                elapsed: 0.0,
                                duration: mesh.transition_ms as f32 / 1000.0,
                                retire: true,
                            });
                            state.retired.push(old);
                        } else {
                            commands.entity(old).despawn();
                        }
                    }
                    state.members.remove(&key);
                    // A brand-new member may satisfy a queued joint; only a
                    // removed or replaced existing member invalidates waits.
                    if existing_before.contains(&key)
                        && let Some(joints) = joints.as_deref_mut()
                    {
                        crate::plugin_joints::drop_for_body(
                            joints,
                            &plugin,
                            &mesh.name,
                            &mut commands,
                        );
                    }
                }
                if let Some(old) = state.assets.remove(&key) {
                    if let Some(link) = &link {
                        link.unbind_mesh(old.main.mesh.id());
                    }
                    if reuse.is_some() {
                        for (part, _) in old.parts {
                            commands.entity(part).despawn();
                        }
                    }
                }
                let mut draws = draw::draws(&mesh);
                let first = draws.next().unwrap();
                let mut material_for = |draw: &draw::Draw| {
                    draw.material(
                        engine.project_dir.as_deref(),
                        &mut state.materials,
                        &mut materials,
                        &mut textures,
                    )
                };
                let material = material_for(&first);
                let extras = draws
                    .map(|d| draw::Surface {
                        mesh: meshes.add(d.geometry()),
                        material: material_for(&d),
                    })
                    .collect::<Vec<_>>();
                state.quads.remove(&key);
                let emission = mesh.emission.unwrap_or_default();
                let compact = mesh
                    .gpu
                    .as_ref()
                    .and_then(|g| g.quads.as_ref())
                    .filter(|_| {
                        mesh.texture.is_none()
                            && mesh.uvs.is_empty()
                            && mesh.blend.is_opaque()
                            && link
                                .as_ref()
                                .is_none_or(|link| link.available() != Some(false))
                    });
                let compact = compact.zip(quad_materials.as_mut()).zip(buffers.as_mut());
                let quad = compact.map(|((q, materials), buffers)| {
                    let base = StandardMaterial {
                        base_color: Color::WHITE,
                        perceptual_roughness: mesh.roughness.clamp(0.05, 1.0),
                        emissive: LinearRgba::rgb(emission[0], emission[1], emission[2]),
                        ..default()
                    };
                    (
                        crate::plugin_quads::mesh(q),
                        materials.add(crate::plugin_quads::QuadMaterial {
                            base,
                            extension: crate::plugin_quads::surface(q, buffers),
                        }),
                        crate::plugin_quads::bounds(&mesh),
                    )
                });
                let handle = meshes.add(
                    quad.as_ref()
                        .map_or_else(|| first.geometry(), |q| q.0.clone()),
                );
                if let Some(gpu) = &mesh.gpu
                    && gpu.quads.is_none()
                    && let Some(link) = &link
                {
                    link.bind_mesh(handle.id(), &plugin, &gpu.buffer, gpu.vertices);
                }
                let main = draw::Surface {
                    mesh: handle,
                    material,
                };
                let previous_generation = old_member.as_ref().map_or(0, |m| m.collider_generation);
                let collider_generation = if reuse.is_some() {
                    previous_generation + u64::from(shape_changed)
                } else {
                    1
                };
                let quad = if let Some((_, material, bounds)) = quad {
                    state.quads.insert(key.clone(), (material.clone(), bounds));
                    Some((material, bounds))
                } else {
                    None
                };
                let mut root = if let Some(existing) = reuse {
                    let mut old = commands.entity(existing);
                    old.remove::<MeshMaterial3d<crate::plugin_arrays::ArrayMaterial>>()
                        .remove::<MeshMaterial3d<StandardMaterial>>()
                        .remove::<MeshMaterial3d<crate::plugin_quads::QuadMaterial>>()
                        .remove::<bevy::light::NotShadowCaster>()
                        .remove::<bevy::camera::primitives::Aabb>();
                    old
                } else {
                    commands.spawn((
                        PluginMesh,
                        if state.hidden.contains(&key) {
                            Visibility::Hidden
                        } else {
                            Visibility::Inherited
                        },
                        Transform::from_translation(Vec3::from(mesh.origin)),
                    ))
                };
                if let Some((material, bounds)) = quad {
                    root.insert((Mesh3d(main.mesh.clone()), MeshMaterial3d(material), bounds));
                } else {
                    main.insert(&mut root);
                }
                let entity = root.id();
                if reuse.is_none() {
                    created = Some(entity);
                }
                let parts = extras
                    .into_iter()
                    .map(|surface| (surface.attach(&mut commands, entity), surface))
                    .collect();
                state.assets.insert(
                    key.clone(),
                    draw::Published {
                        main,
                        parts,
                        fixed: (mesh.body.is_none()
                            && mesh.gpu.is_none()
                            && mesh.transition_ms == 0)
                            .then_some((
                                mesh.origin,
                                mesh.positions.len()
                                    + mesh.normals.len()
                                    + mesh.indices.len()
                                    + mesh.uvs.len()
                                    + mesh.colors.len()
                                    + mesh.layers.len(),
                            )),
                    },
                );
                if reuse.is_some() {
                    if authority != MemberAuthority::Dynamic
                        && let Some(body) = &mesh.body
                    {
                        let at = Transform {
                            translation: Vec3::from(mesh.origin),
                            rotation: Quat::from_array(body.rotation).normalize(),
                            ..default()
                        };
                        commands
                            .entity(entity)
                            .queue(move |mut entity: EntityWorldMut| {
                                // Shape edits can arrive after a new fixed pose in the same frame.
                                if entity.get::<PhysicsPose>().is_some_and(|p| p.0 == at) {
                                    return;
                                }
                                entity.insert((at, PhysicsPose(at), PrevPose(at)));
                            });
                        commands.entity(entity).insert(rp::Velocity {
                            linear: Vec3::from(body.velocity),
                            angular: Vec3::from(body.angular_velocity),
                        });
                    }
                    if shape_changed && !mesh.collider {
                        commands.entity(entity).remove::<rp::Collider>();
                    }
                    if let Some(shape) = new_shape {
                        if let Some(body) = mesh.body.as_ref().filter(|b| !b.kinematic) {
                            let mass = collider_mass(
                                &shape,
                                body.mass,
                                mesh.member.as_ref().and_then(|m| m.center_of_mass),
                            );
                            commands.entity(entity).insert((shape, mass));
                        } else {
                            commands.entity(entity).insert(shape);
                        }
                    }
                } else {
                    if let Some(body) = &mesh.body {
                        let at = Transform {
                            translation: Vec3::from(mesh.origin),
                            rotation: Quat::from_array(body.rotation).normalize(),
                            ..default()
                        };
                        commands.entity(entity).insert(at);
                        if new_shape.is_some()
                            && (body.kinematic
                                || doors.as_ref().is_some_and(|d| d.has_continuous_pair()))
                        {
                            commands
                                .entity(entity)
                                .insert((PhysicsPose(at), PrevPose(at)));
                        }
                    }
                    if let Some(shape) = new_shape {
                        if let Some(body) = mesh.body.as_ref().filter(|b| b.kinematic) {
                            commands.entity(entity).insert((
                                rp::RigidBody::KinematicPositionBased,
                                shape,
                                PluginBody::new(&plugin, &mesh.name),
                                rp::Velocity {
                                    linear: Vec3::from(body.velocity),
                                    angular: Vec3::from(body.angular_velocity),
                                },
                            ));
                        } else if let Some(body) = &mesh.body {
                            let mass = collider_mass(
                                &shape,
                                body.mass,
                                mesh.member.as_ref().and_then(|m| m.center_of_mass),
                            );
                            commands.entity(entity).insert((
                                rp::RigidBody::Dynamic,
                                shape,
                                mass,
                                rp::Velocity {
                                    linear: Vec3::from(body.velocity),
                                    angular: Vec3::from(body.angular_velocity),
                                },
                                PluginBody::new(&plugin, &mesh.name),
                            ));
                        } else {
                            commands
                                .entity(entity)
                                .insert((rp::RigidBody::Fixed, shape));
                        }
                    }
                    if transitioning.contains(&plugin) && mesh.transition_ms > 0 {
                        commands.entity(entity).insert(Crossfade {
                            elapsed: 0.0,
                            duration: mesh.transition_ms as f32 / 1000.0,
                            retire: false,
                        });
                    }
                    if let (Some(tile), Some(caves)) = (mesh.cull_cell, caves.as_mut()) {
                        commands.entity(entity).insert(crate::culling::CullTile {
                            map: caves.index(&plugin),
                            tile,
                        });
                    }
                }
                if let Some(member) = &mesh.member {
                    if mesh.collider {
                        commands.entity(entity).insert(ColliderOwner(key.clone()));
                    } else {
                        commands.entity(entity).remove::<ColliderOwner>();
                    }
                    commands.entity(entity).insert(PluginMemberTag {
                        incarnation: member.incarnation,
                        shape_revision: member.shape_revision,
                        collider_generation,
                    });
                    state.members.insert(
                        key.clone(),
                        PluginMember {
                            entity,
                            incarnation: member.incarnation,
                            shape_revision: member.shape_revision,
                            sockets: member.sockets.clone(),
                            authority,
                            collider_generation,
                        },
                    );
                } else {
                    commands
                        .entity(entity)
                        .remove::<(ColliderOwner, PluginMemberTag)>();
                    state.members.remove(&key);
                }
                #[cfg(feature = "plugins")]
                handoff::probe::changed(&key);
                #[cfg(feature = "plugins")]
                if shape_changed {
                    crate::mesh_installation::changed(&key, mesh.member.is_some() && mesh.collider);
                }
                state.transitions.insert(key.clone(), mesh.transition_ms);
                state.live.insert(key, entity);
            }
            MeshOp::Visibility {
                plugin,
                name,
                visible,
            } => {
                let key = (plugin, name);
                if let Some(&entity) = state.live.get(&key) {
                    #[cfg(feature = "plugins")]
                    if visible == state.hidden.contains(&key) {
                        handoff::probe::changed(&key);
                    }
                    if visible {
                        state.hidden.remove(&key);
                    } else {
                        state.hidden.insert(key);
                    }
                    commands.entity(entity).insert(if visible {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    });
                }
            }
            MeshOp::Uvs { plugin, change } => {
                let name = change.name.clone();
                let target = state
                    .assets
                    .get(&(plugin.clone(), name.clone()))
                    .filter(|drawn| drawn.parts.is_empty())
                    .map(|drawn| drawn.main.mesh.id());
                if !target.is_some_and(|id| draw::set_uvs(&mut meshes, id, &change)) {
                    bridge::send(&RuntimeMessage::Error {
                        actor: String::new(),
                        message: format!(
                            "{plugin}: new UVs for {name} need a drawn, textured mesh with one surface and the same vertex count: send the mesh again"
                        ),
                    });
                }
            }
            MeshOp::Pose { plugin, pose } => {
                if let Some(&entity) = state.live.get(&(plugin, pose.name.clone())) {
                    commands
                        .entity(entity)
                        .queue(move |mut entity: EntityWorldMut| {
                            if !entity.contains::<PluginBody>()
                                || entity
                                    .get::<rp::RigidBody>()
                                    .is_some_and(|b| *b != rp::RigidBody::KinematicPositionBased)
                            {
                                return;
                            }
                            if let Some(mut at) = entity.get_mut::<Transform>() {
                                at.translation = Vec3::from(pose.position);
                                at.rotation = Quat::from_array(pose.rotation).normalize();
                                let at = *at;
                                entity.insert((PhysicsPose(at), PrevPose(at)));
                            }
                            if let Some(mut v) = entity.get_mut::<rp::Velocity>() {
                                v.linear = Vec3::from(pose.velocity);
                                v.angular = Vec3::from(pose.angular_velocity);
                            }
                        });
                }
            }
            MeshOp::Remove { plugin, name } => {
                state.quads.remove(&(plugin.clone(), name.clone()));
                state.hidden.remove(&(plugin.clone(), name.clone()));
                if let Some(old) = state.assets.remove(&(plugin.clone(), name.clone()))
                    && let Some(link) = &link
                {
                    link.unbind_mesh(old.main.mesh.id());
                }
                let key = (plugin.clone(), name.clone());
                state.members.remove(&key);
                #[cfg(feature = "plugins")]
                handoff::probe::changed(&key);
                #[cfg(feature = "plugins")]
                crate::mesh_installation::changed(&key, false);
                if let Some(joints) = joints.as_deref_mut() {
                    crate::plugin_joints::drop_for_body(joints, &plugin, &name, &mut commands);
                }
                let duration = state.transitions.remove(&key).unwrap_or(0);
                if let Some(old) = state.live.remove(&key) {
                    if transitioning.contains(&plugin) && duration > 0 {
                        commands.entity(old).insert(Crossfade {
                            elapsed: 0.0,
                            duration: duration as f32 / 1000.0,
                            retire: true,
                        });
                        state.retired.push(old);
                    } else {
                        commands.entity(old).despawn();
                    }
                }
            }
            MeshOp::Instances { plugin, set } => {
                let key = (plugin.clone(), set.name.clone());
                for old in state.instances.remove(&key).unwrap_or_default() {
                    commands.entity(old).despawn();
                }
                let Some(assets) = state.assets.get(&(plugin.clone(), set.mesh.clone())) else {
                    bridge::send(&RuntimeMessage::Error {
                        actor: String::new(),
                        message: format!(
                            "{plugin}: instances {} name the mesh {}, which was never drawn",
                            set.name, set.mesh
                        ),
                    });
                    continue;
                };
                let copies: Vec<Entity> = (0..set.count())
                    .map(|i| {
                        let at = &set.positions[i * 3..i * 3 + 3];
                        let mut copy = commands.spawn((
                            PluginInstance,
                            Transform {
                                translation: Vec3::new(at[0], at[1], at[2]),
                                rotation: Quat::from_rotation_y(
                                    set.yaw.get(i).copied().unwrap_or(0.0),
                                ),
                                scale: Vec3::splat(set.scales.get(i).copied().unwrap_or(1.0)),
                            },
                        ));
                        if let Some((material, bounds)) =
                            state.quads.get(&(plugin.clone(), set.mesh.clone()))
                        {
                            copy.insert((
                                Mesh3d(assets.main.mesh.clone()),
                                MeshMaterial3d(material.clone()),
                                *bounds,
                            ));
                        } else {
                            assets.main.insert(&mut copy);
                        }
                        let id = copy.id();
                        for (_, part) in &assets.parts {
                            part.attach(&mut commands, id);
                        }
                        id
                    })
                    .collect();
                state.instances.insert(key, copies);
            }
            MeshOp::RemoveInstances { plugin, name } => {
                for old in state.instances.remove(&(plugin, name)).unwrap_or_default() {
                    commands.entity(old).despawn();
                }
            }
            MeshOp::LodTiles { plugin, set } => {
                if let Some(lod) = &lod {
                    lod.submit(plugin, set);
                }
            }
            MeshOp::CullCells { plugin, set } => {
                if let Some(caves) = caves.as_mut() {
                    let map = caves.index(&plugin);
                    caves.maps[map].1.apply(&set);
                }
            }
            MeshOp::Clear => {
                state.handoffs.clear(&mut commands);
                if let Some(caves) = caves.as_mut() {
                    caves.maps.clear();
                }
                if let Some(lod) = &lod {
                    lod.clear();
                }
                for (_, old) in state.live.drain() {
                    commands.entity(old).despawn();
                }
                for (_, copies) in state.instances.drain() {
                    for old in copies {
                        commands.entity(old).despawn();
                    }
                }
                if let Some(link) = &link {
                    for assets in state.assets.values() {
                        link.unbind_mesh(assets.main.mesh.id());
                    }
                }
                for entity in state.retired.drain(..) {
                    commands.entity(entity).despawn();
                }
                state.transitions.clear();
                state.hidden.clear();
                state.assets.clear();
                #[cfg(feature = "plugins")]
                handoff::probe::begin();
                state.materials = default();
                textures.clear(engine.plugins.previewing());
                state.quads.clear();
                #[cfg(feature = "plugins")]
                for key in state.members.keys() {
                    crate::mesh_installation::changed(key, false);
                }
                state.members.clear();
                if let Some(joints) = joints.as_deref_mut() {
                    crate::plugin_joints::clear(joints, &mut commands);
                }
            }
        }
    }
}

fn pose_map(
    state: &PluginMeshes,
    query: &Query<(&Transform, Option<&rp::Velocity>, Option<&PhysicsPose>)>,
    tick: u64,
    fixed: bool,
) -> std::collections::BTreeMap<(String, String), serde_json::Value> {
    state
        .live
        .iter()
        .filter_map(|(key, entity)| {
            let (drawn, velocity, settled) = query.get(*entity).ok()?;
            // Fixed readback runs before the pose history advances.
            let pose = if fixed {
                drawn
            } else {
                settled.map_or(drawn, |p| &p.0)
            };
            let mut value = serde_json::json!({
                "position": pose.translation.to_array(),
                "rotation": pose.rotation.to_array(),
                "velocity": velocity.map_or([0.0; 3], |v| v.linear.to_array()),
                "angular_velocity": velocity.map_or([0.0; 3], |v| v.angular.to_array()),
                "tick": tick,
            });
            if let Some(member) = state.members.get(key) {
                value["incarnation"] = serde_json::json!(member.incarnation);
                value["shape_revision"] = serde_json::json!(member.shape_revision);
                value["collider_generation"] = serde_json::json!(member.collider_generation);
            }
            Some((key.clone(), value))
        })
        .collect()
}

/// Publish moving plugin mesh poses for checkpoints and continued editing.
#[cfg(feature = "plugins")]
pub fn publish_poses(
    state: Res<PluginMeshes>,
    query: Query<(&Transform, Option<&rp::Velocity>, Option<&PhysicsPose>)>,
    doors: Res<crate::doorways3::Doorways3>,
) {
    if doors.stopped.is_some() {
        crate::plugin_services::publish_mesh_poses(default());
        return;
    }
    let poses = pose_map(&state, &query, state.tick, false);
    crate::plugin_services::publish_mesh_poses(poses);
}

/// Fixed-step readback after Rapier writeback, before post-physics hooks ask.
#[cfg(feature = "plugins")]
pub fn publish_fixed_poses(
    _engine: NonSend<Engine>,
    mut state: ResMut<PluginMeshes>,
    doors: Res<crate::doorways3::Doorways3>,
    query: Query<(&Transform, Option<&rp::Velocity>, Option<&PhysicsPose>)>,
    contexts: Query<(&rp::RapierContextColliders, &rp::RapierRigidBodySet)>,
    shapes: Query<(&rp::Collider, &rp::RapierColliderHandle, &PluginMemberTag)>,
    loads: Query<(&ColliderOwner, &MaterialLoad, &rp::RapierRigidBodyHandle)>,
) {
    if doors.stopped.is_some() {
        crate::plugin_services::publish_mesh_poses(default());
        return;
    }
    state.tick = state.tick.wrapping_add(1);
    if let Ok((context, bodies)) = contexts.single() {
        crate::mesh_installation::publish(&state, context, &shapes);
        crate::mesh_installation::publish_mass(context, bodies, &loads, !doors.active());
    }
    let poses = pose_map(&state, &query, state.tick, true);
    crate::plugin_services::publish_mesh_poses(poses);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::engine::InsertEngine;
    use blockloom_core::scene::Mode;
    use blockloom_plugin_api::mesh::{ColliderBox, MeshData};
    use blockloom_plugin_api::rendering::InstanceData;

    pub(super) fn cube(name: &str, origin: [f32; 3], collider: bool) -> MeshData {
        // One quad facing +y.
        MeshData {
            name: name.to_string(),
            positions: vec![0., 1., 0., 1., 1., 0., 1., 1., 1., 0., 1., 1.],
            normals: [0., 1., 0.].repeat(4),
            colors: [1.0, 0.5, 0.25, 1.0].repeat(4),
            indices: vec![0, 2, 1, 0, 3, 2],
            origin,
            emission: None,
            roughness: 0.9,
            transition_ms: 0,
            collider,
            collider_kind: ColliderKind::Trimesh,
            collider_boxes: Vec::new(),
            member: None,
            blend: Default::default(),
            texture_layers: Vec::new(),
            layers: Vec::new(),
            gpu: None,
            uvs: Vec::new(),
            texture: None,
            body: None,
            cull_cell: None,
        }
    }

    pub(super) fn app() -> App {
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut app = App::new();
        app.insert_engine(Engine::new(rx, Mode::ThreeD))
            .init_resource::<PluginMeshes>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(Update, sync);
        app
    }

    pub(crate) fn push(app: &mut App, ops: Vec<MeshOp>) {
        app.world_mut()
            .non_send_mut::<Engine>()
            .plugins
            .meshes
            .extend(ops);
        app.update();
    }

    pub(super) fn put(mesh: MeshData) -> MeshOp {
        MeshOp::Put {
            plugin: "p".to_string(),
            mesh: mesh.into(),
        }
    }

    #[cfg(all(
        feature = "plugins",
        not(any(target_arch = "wasm32", target_os = "android"))
    ))]
    pub(crate) fn deck(rev: u64) -> MeshOp {
        use blockloom_plugin_api::mesh::{MeshBody, MeshMember};
        let mut mesh = cube("deck", [1., 0., 0.], true);
        mesh.body = Some(MeshBody {
            mass: 0.,
            velocity: [0.; 3],
            angular_velocity: [0.; 3],
            rotation: Quat::IDENTITY.to_array(),
            kinematic: true,
        });
        mesh.member = Some(MeshMember {
            incarnation: 7,
            shape_revision: rev,
            grid_origin: [0.; 3],
            sockets: BTreeMap::new(),
            center_of_mass: None,
        });
        put(mesh)
    }

    #[cfg(all(
        feature = "plugins",
        not(any(target_arch = "wasm32", target_os = "android"))
    ))]
    #[test]
    fn acoustic_pose_requires_the_installed_moving_member_and_current_revision() {
        use crate::mesh_installation::{acoustic_pose, begin};
        use blockloom_plugin_api::mesh::MeshPose;
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut app =
            crate::simulation::headless(Engine::new(rx, Mode::ThreeD), Mode::ThreeD, false);
        app.init_resource::<Assets<StandardMaterial>>()
            .add_systems(Update, sync);
        app.update();
        begin();
        let key = ("p".to_owned(), "deck".to_owned());
        let get = |app: &App, inc, revision| {
            acoustic_pose(app.world().resource::<PluginMeshes>(), &key, inc, revision)
        };
        push(&mut app, vec![deck(1)]);
        assert!(get(&app, 7, 1).is_none());
        app.update();
        let (entity, _, pose) = get(&app, 7, 1).unwrap();
        assert_eq!(pose.translation, Vec3::X);
        assert!(get(&app, 8, 1).is_none());
        let turn = Quat::from_rotation_y(0.75);
        push(
            &mut app,
            vec![MeshOp::Pose {
                plugin: key.0.clone(),
                pose: MeshPose {
                    name: key.1.clone(),
                    position: [2., 0., 3.],
                    rotation: turn.to_array(),
                    velocity: [0.; 3],
                    angular_velocity: [0.; 3],
                },
            }],
        );
        app.update();
        let (same, _, pose) = get(&app, 7, 1).unwrap();
        assert_eq!(entity, same);
        assert!(pose.translation.abs_diff_eq(Vec3::new(2., 0., 3.), 1e-5));
        assert!(pose.rotation.angle_between(turn) < 1e-3);
        push(&mut app, vec![deck(2)]);
        assert!(get(&app, 7, 1).is_none() && get(&app, 7, 2).is_none());
        app.update();
        assert!(get(&app, 7, 1).is_none() && get(&app, 7, 2).is_some());
        begin();
        assert!(get(&app, 7, 2).is_none());
    }

    #[cfg(feature = "plugins")]
    #[test]
    fn collider_receipts_require_installed_shapes_and_confirm_removal() {
        use crate::mesh_installation::{begin, query};
        use blockloom_plugin_api::mesh::MeshMember;
        use serde_json::json;

        let (_tx, rx) = std::sync::mpsc::channel();
        let engine = Engine::new(rx, Mode::ThreeD);
        let mut app = crate::simulation::headless(engine, Mode::ThreeD, false);
        app.init_resource::<Assets<StandardMaterial>>()
            .add_systems(Update, sync);
        app.update();
        begin();
        let epoch = query("p", &json!({})).unwrap()["epoch"].as_u64().unwrap();
        let ready = |plugin: &str, rev: u64| {
            query(
                plugin,
                &json!({"epoch":epoch,"group":"tile","count":u64::from(rev != 0),"revision":rev}),
            )
            .unwrap()["ready"]
                == true
        };
        let named = |name: &str, rev: u64, solid: bool| {
            let mut mesh = cube(name, [0.; 3], solid);
            for pos in mesh.positions.chunks_exact_mut(3) {
                pos[1] = rev as f32;
            }
            mesh.member = Some(MeshMember {
                incarnation: epoch,
                shape_revision: rev,
                grid_origin: [0.; 3],
                sockets: BTreeMap::new(),
                center_of_mass: None,
            });
            put(mesh)
        };
        let mesh = |rev, solid| named("tile", rev, solid);
        push(&mut app, vec![mesh(1, true), named("tile2", 1, true)]);
        assert!(!ready("p", 1));
        app.update();
        assert!(ready("p", 1));
        assert!(!ready("other", 1));
        push(&mut app, vec![named("tile/glow", 1, true)]);
        app.update();
        assert!(!ready("p", 1));
        let pair = json!({"epoch":epoch,"group":"tile","count":2,"revision":1});
        assert_eq!(query("p", &pair).unwrap()["ready"], true);
        push(
            &mut app,
            vec![MeshOp::Remove {
                plugin: "p".into(),
                name: "tile/glow".into(),
            }],
        );
        assert!(!ready("p", 1));
        app.update();
        assert!(ready("p", 1));
        let key = ("p".to_owned(), "tile".to_owned());
        let body = app.world().resource::<PluginMeshes>().live[&key];
        push(&mut app, vec![mesh(2, true)]);
        assert!(!ready("p", 2));
        app.update();
        assert!(ready("p", 2));
        assert!(!ready("p", 1));
        assert_eq!(app.world().resource::<PluginMeshes>().live[&key], body);
        push(&mut app, vec![mesh(1, true)]);
        assert!(ready("p", 2));
        push(&mut app, vec![mesh(3, false)]);
        assert!(!ready("p", 0));
        app.update();
        assert!(ready("p", 0));
        assert!(app.world().get::<rp::Collider>(body).is_none());
        push(&mut app, vec![mesh(4, true)]);
        app.update();
        assert!(ready("p", 4));
        push(
            &mut app,
            vec![MeshOp::Remove {
                plugin: key.0,
                name: key.1,
            }],
        );
        assert!(!ready("p", 0));
        app.update();
        assert!(ready("p", 0));
        begin();
        app.update();
        assert!(
            !ready("p", 0),
            "an old scene's receipts cannot confirm a removal"
        );
    }

    pub(super) fn count<F: bevy::ecs::query::QueryFilter>(app: &mut App) -> usize {
        app.world_mut()
            .query_filtered::<(), F>()
            .iter(app.world())
            .count()
    }

    #[test]
    fn compound_hulls_include_the_slope_but_leave_the_opening() {
        let mut data = MeshSubmission::from(cube("hold", [0.; 3], true));
        data.data.collider_kind = ColliderKind::Compound;
        data.data.collider_boxes.push(ColliderBox {
            center: [-1., 0., 0.],
            half_extents: [0.5; 3],
        });
        data.collider_hulls.push(vec![
            [4., 0., 0.],
            [4., 0., 1.],
            [4., 1., 1.],
            [5., 0., 0.],
            [5., 0., 1.],
            [5., 1., 1.],
        ]);
        data.check().unwrap();
        let shape = collider(&data).unwrap();
        let inside =
            |point: [f32; 3]| shape.contains_point(Vec3::ZERO, Quat::IDENTITY, point.into());
        assert!(inside([-1., 0., 0.]));
        assert!(!inside([1., 0., 0.]));
        assert!(inside([4.5, 0.2, 0.3]));
        assert!(!inside([4.5, 0.4, 0.3]));
    }

    #[test]
    fn a_member_center_of_mass_sets_the_solver_balance_point() {
        let mut app = app();
        let mut body = cube("balanced", [0.0; 3], true);
        body.collider_kind = ColliderKind::Compound;
        body.collider_boxes = vec![
            ColliderBox {
                center: [-1.0, 0.0, 0.0],
                half_extents: [1.0, 1.0, 1.0],
            },
            ColliderBox {
                center: [1.0, 0.0, 0.0],
                half_extents: [0.5, 1.0, 1.0],
            },
        ];
        let mut sockets = std::collections::BTreeMap::new();
        sockets.insert(
            "tip".into(),
            MeshSocket {
                anchor: [0.5, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        );
        body.member = Some(blockloom_plugin_api::mesh::MeshMember {
            incarnation: 1,
            shape_revision: 1,
            grid_origin: [0.0; 3],
            sockets,
            center_of_mass: Some([0.25, 0.0, 0.0]),
        });
        body.body = Some(blockloom_plugin_api::mesh::MeshBody {
            mass: 50.0,
            velocity: [0.0; 3],
            angular_velocity: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            kinematic: false,
        });
        body.check().unwrap();
        push(&mut app, vec![put(body)]);
        let props = app
            .world_mut()
            .query::<&rp::ColliderMassProperties>()
            .single(app.world())
            .unwrap();
        let rp::ColliderMassProperties::MassProperties(props) = props else {
            panic!("expected explicit mass properties");
        };
        assert!((props.mass - 50.0).abs() < 1e-3, "{props:?}");
        assert!(
            (props.local_center_of_mass.x - 0.25).abs() < 1e-4,
            "{props:?}"
        );
        assert!(
            props
                .principal_inertia
                .to_array()
                .iter()
                .all(|v| v.is_finite() && *v > 0.0)
        );
    }

    #[test]
    fn cut_crossfades_keep_one_previous_cut_and_clear_retired_entities() {
        let mut app = app();
        let mut a = cube("visual/coarse", [0.0; 3], false);
        a.transition_ms = 150;
        push(&mut app, vec![put(a)]);
        assert_eq!(count::<With<Crossfade>>(&mut app), 0);
        let mut b = cube("visual/fine", [0.0; 3], false);
        b.transition_ms = 150;
        push(
            &mut app,
            vec![
                put(b.clone()),
                MeshOp::Remove {
                    plugin: "p".into(),
                    name: "visual/coarse".into(),
                },
            ],
        );
        assert_eq!(count::<With<PluginMesh>>(&mut app), 2);
        assert_eq!(count::<With<Crossfade>>(&mut app), 2);
        b.name = "visual/next".into();
        push(
            &mut app,
            vec![
                put(b),
                MeshOp::Remove {
                    plugin: "p".into(),
                    name: "visual/fine".into(),
                },
            ],
        );
        assert_eq!(count::<With<PluginMesh>>(&mut app), 2);
        assert_eq!(app.world().resource::<PluginMeshes>().retired.len(), 1);
        push(&mut app, vec![MeshOp::Clear]);
        assert_eq!(count::<With<PluginMesh>>(&mut app), 0);
        assert!(app.world().resource::<PluginMeshes>().retired.is_empty());
    }

    #[test]
    fn crossfade_masks_are_complementary_and_retire_after_the_duration() {
        let mut app = app();
        let mut coarse = cube("coarse", [0.0; 3], false);
        coarse.transition_ms = 150;
        push(&mut app, vec![put(coarse)]);
        let mut fine = cube("fine", [0.0; 3], false);
        fine.transition_ms = 150;
        push(
            &mut app,
            vec![
                put(fine),
                MeshOp::Remove {
                    plugin: "p".into(),
                    name: "coarse".into(),
                },
            ],
        );
        app.insert_resource(Time::<()>::default())
            .add_systems(PostUpdate, crossfade);
        app.world_mut().spawn((
            Camera3d::default(),
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, 5.0)),
        ));
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(75));
        app.update();
        let mut ranges = app
            .world_mut()
            .query::<(&Crossfade, &bevy::camera::visibility::VisibilityRange)>();
        let ranges: Vec<_> = ranges
            .iter(app.world())
            .map(|(fade, range)| {
                (
                    fade.retire,
                    if fade.retire {
                        range.end_margin.clone()
                    } else {
                        range.start_margin.clone()
                    },
                )
            })
            .collect();
        assert_eq!(ranges.len(), 2);
        assert!(
            ranges.iter().all(
                |(_, range)| (range.start - 4.5).abs() < 1e-5 && (range.end - 5.5).abs() < 1e-5
            )
        );
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(75));
        app.update();
        assert_eq!(count::<With<Crossfade>>(&mut app), 0);
        assert_eq!(count::<With<PluginMesh>>(&mut app), 1);
        assert!(app.world().resource::<PluginMeshes>().retired.is_empty());
    }

    #[test]
    fn compact_assets_share_records_with_instances_and_release_on_clear() {
        let mut app = app();
        app.init_resource::<Assets<crate::plugin_quads::QuadMaterial>>()
            .init_resource::<Assets<bevy::render::storage::ShaderBuffer>>();
        let mut data = cube("quad", [0.0; 3], true);
        data.gpu = Some(blockloom_plugin_api::mesh::GpuVertices {
            buffer: "unused".into(),
            vertices: 6,
            quads: Some(blockloom_plugin_api::mesh::CompactQuads {
                records: vec![[2u32 << 24 | 1, 1 | 1 << 8]],
                palette: vec![[1.0; 4]],
                voxel: 1.0,
            }),
        });
        push(
            &mut app,
            vec![
                put(data),
                MeshOp::Instances {
                    plugin: "p".into(),
                    set: InstanceData {
                        name: "copies".into(),
                        mesh: "quad".into(),
                        positions: vec![2.0, 0.0, 0.0],
                        yaw: vec![],
                        scales: vec![],
                    },
                },
            ],
        );
        assert_eq!(
            count::<With<MeshMaterial3d<crate::plugin_quads::QuadMaterial>>>(&mut app),
            2
        );
        assert_eq!(count::<With<rp::Collider>>(&mut app), 1);
        let state = app.world().resource::<PluginMeshes>();
        let mesh = &state.assets[&("p".into(), "quad".into())].main.mesh;
        let mesh = app.world().resource::<Assets<Mesh>>().get(mesh).unwrap();
        assert!(mesh.attribute(Mesh::ATTRIBUTE_POSITION).is_none());
        assert_eq!(mesh.count_vertices(), 4);
        push(&mut app, vec![MeshOp::Clear]);
        assert_eq!(count::<With<Mesh3d>>(&mut app), 0);
        assert!(app.world().resource::<PluginMeshes>().quads.is_empty());
    }

    /// The outward quads of unit cubes, four corners apiece and none between
    /// two cubes, the way VOXEL emits faces.
    fn cubes(name: &str, at: &[[f32; 3]]) -> MeshData {
        const FACES: [[[f32; 3]; 4]; 6] = [
            [[0., 0., 0.], [0., 0., 1.], [0., 1., 1.], [0., 1., 0.]],
            [[1., 0., 0.], [1., 1., 0.], [1., 1., 1.], [1., 0., 1.]],
            [[0., 0., 0.], [1., 0., 0.], [1., 0., 1.], [0., 0., 1.]],
            [[0., 1., 0.], [0., 1., 1.], [1., 1., 1.], [1., 1., 0.]],
            [[0., 0., 0.], [0., 1., 0.], [1., 1., 0.], [1., 0., 0.]],
            [[0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]],
        ];
        let mut mesh = cube(name, [0.0; 3], true);
        mesh.collider_kind = ColliderKind::Terrain;
        mesh.positions.clear();
        mesh.indices.clear();
        for o in at {
            for (f, face) in FACES.iter().enumerate() {
                let mut next = *o;
                next[f / 2] += if f % 2 == 0 { -1.0 } else { 1.0 };
                if at.contains(&next) {
                    continue;
                }
                let base = (mesh.positions.len() / 3) as u32;
                for corner in *face {
                    mesh.positions.extend([0, 1, 2].map(|a| o[a] + corner[a]));
                }
                mesh.indices
                    .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
            }
        }
        let count = mesh.positions.len() / 3;
        mesh.normals = [0., 1., 0.].repeat(count);
        mesh.colors = [1.0; 4].repeat(count);
        mesh.check().unwrap();
        mesh
    }

    #[test]
    fn terrain_colliders_smooth_their_seams() {
        let shape = |mesh: &MeshData| {
            let collider = collider(&mesh.clone().into()).expect("a terrain mesh collides");
            let trimesh = collider.raw.as_trimesh().expect("still a trimesh");
            (
                trimesh.flags(),
                trimesh.num_triangles(),
                trimesh.vertices().len(),
            )
        };
        // A row of two blocks: the per-face corners merge and the seams smooth.
        let (flags, triangles, vertices) = shape(&cubes("row", &[[0., 0., 0.], [1., 0., 0.]]));
        assert!(flags.contains(rp::TriMeshFlags::FIX_INTERNAL_EDGES));
        assert_eq!((triangles, vertices), (20, 12));
        // Blocks touching along one edge put four faces on it; the mesh still
        // builds, and Parry leaves the triangles on that edge uncorrected.
        let (flags, triangles, _) = shape(&cubes("diagonal", &[[0., 0., 0.], [1., 1., 0.]]));
        assert!(flags.contains(rp::TriMeshFlags::FIX_INTERNAL_EDGES));
        assert_eq!(triangles, 24);
        // Plain trimeshes from other plugins are left as they were.
        let mut plain = cubes("plain", &[[0., 0., 0.]]);
        plain.collider_kind = ColliderKind::Trimesh;
        assert!(shape(&plain).0.is_empty());
    }

    #[test]
    fn moving_meshes_have_mass_and_pose_and_gpu_fallback_has_the_fixed_capacity() {
        use blockloom_plugin_api::mesh::{GpuVertices, MeshBody};
        let mut app = app();
        let mut mesh = cube("piece", [3.0, 4.0, 5.0], true);
        mesh.positions = vec![0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1.];
        mesh.indices = vec![0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3];
        mesh.collider_kind = ColliderKind::ConvexHull;
        mesh.body = Some(MeshBody {
            mass: 2500.0,
            velocity: [2.0, 0.0, 0.0],
            angular_velocity: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            kinematic: false,
        });
        mesh.gpu = Some(GpuVertices {
            buffer: "vertices1".into(),
            vertices: 24,
            quads: None,
        });
        mesh.check().unwrap();
        let raster = draw::draws(&mesh.clone().into()).next().unwrap().geometry();
        assert_eq!(raster.count_vertices(), 24);
        assert!(raster.indices().is_none());
        let mut layouts = bevy::mesh::MeshVertexBufferLayouts::default();
        let layout = raster.get_mesh_vertex_buffer_layout(&mut layouts);
        assert_eq!(layout.0.layout().array_stride, 40);
        push(&mut app, vec![put(mesh)]);
        let (body, mass, velocity, pose) = app
            .world_mut()
            .query::<(
                &rp::RigidBody,
                &rp::ColliderMassProperties,
                &rp::Velocity,
                &Transform,
            )>()
            .single(app.world())
            .unwrap();
        assert_eq!(*body, rp::RigidBody::Dynamic);
        assert_eq!(*mass, rp::ColliderMassProperties::Mass(2500.0));
        assert_eq!(velocity.linear, Vec3::new(2.0, 0.0, 0.0));
        assert_eq!(pose.translation, Vec3::new(3.0, 4.0, 5.0));
    }

    #[test]
    fn kinematic_meshes_keep_their_trimesh_and_move_by_pose() {
        use blockloom_plugin_api::mesh::{MeshBody, MeshPose};
        let mut app = app();
        let mut deck = cube("deck", [1.0, 0.0, 0.0], true);
        deck.body = Some(MeshBody {
            mass: 0.0,
            velocity: [0.0; 3],
            angular_velocity: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            kinematic: true,
        });
        deck.check().unwrap();
        // A fixed mesh of the same plugin ignores poses.
        push(
            &mut app,
            vec![put(deck), put(cube("ground", [0.0; 3], true))],
        );
        let turn = Quat::from_rotation_y(0.5);
        let pose = |name: &str| MeshOp::Pose {
            plugin: "p".into(),
            pose: MeshPose {
                name: name.into(),
                position: [2.0, 0.0, 3.0],
                rotation: turn.to_array(),
                velocity: [4.0, 0.0, 0.0],
                angular_velocity: [0.0, 0.5, 0.0],
            },
        };
        push(&mut app, vec![pose("deck"), pose("ground")]);
        let (body, owner, at, v) = app
            .world_mut()
            .query::<(&rp::RigidBody, &PluginBody, &Transform, &rp::Velocity)>()
            .single(app.world())
            .unwrap();
        assert_eq!(*body, rp::RigidBody::KinematicPositionBased);
        assert_eq!(owner.0, "plugin:p/deck");
        assert_eq!(at.translation, Vec3::new(2.0, 0.0, 3.0));
        assert!(at.rotation.angle_between(turn) < 1e-5);
        assert_eq!(v.linear, Vec3::new(4.0, 0.0, 0.0));
        let (previous, current) = app
            .world_mut()
            .query::<(&PrevPose, &PhysicsPose)>()
            .single(app.world())
            .unwrap();
        assert_eq!(previous.0, current.0);
        assert_eq!(current.0.translation, Vec3::new(2., 0., 3.));
        let fixed: Vec<Vec3> = app
            .world_mut()
            .query_filtered::<&Transform, (With<PluginMesh>, Without<PluginBody>)>()
            .iter(app.world())
            .map(|t| t.translation)
            .collect();
        assert_eq!(fixed, vec![Vec3::ZERO]);
    }

    #[test]
    fn mixed_body_draws_share_one_collider_and_replace_only_their_surfaces() {
        use blockloom_plugin_api::mesh::{MaterialGroup, MeshBody, MeshMember};
        let mut app = app();
        app.init_resource::<crate::plugin_arrays::TextureArrays>()
            .init_resource::<Assets<crate::plugin_arrays::ArrayMaterial>>()
            .init_resource::<Assets<Image>>();
        let member = |rev: u64, multi: bool| {
            let mut data = cube("deck", [2., 0., 3.], true);
            data.body = Some(MeshBody {
                mass: 1.,
                velocity: [0.; 3],
                angular_velocity: [0.; 3],
                rotation: [0., 0., 0., 1.],
                kinematic: true,
            });
            data.member = Some(MeshMember {
                incarnation: 1,
                shape_revision: rev,
                grid_origin: [0.; 3],
                center_of_mass: None,
                sockets: default(),
            });
            let mut mesh = MeshSubmission::from(data);
            if multi {
                for y in [2., 3.] {
                    for p in [[0., y, 0.], [1., y, 0.], [1., y, 1.], [0., y, 1.]] {
                        mesh.data.positions.extend(p);
                    }
                    mesh.data.colors.extend([1.; 16]);
                    mesh.data.normals.extend([0., 1., 0.].repeat(4));
                    mesh.data
                        .indices
                        .extend([0, 2, 1, 0, 3, 2].map(|i| i + 4 * (y as u32 - 1)));
                }
                mesh.data.uvs = vec![0.; 24];
                mesh.data.layers = vec![0; 12];
                mesh.data.texture_layers = vec!["wood".into()];
                let group = MaterialGroup {
                    vertices: 4,
                    indices: 6,
                    ..default()
                };
                mesh.material_groups = vec![
                    MaterialGroup {
                        array: true,
                        ..group.clone()
                    },
                    MaterialGroup {
                        emission: Some([3., 2., 1.]),
                        ..group.clone()
                    },
                    MaterialGroup {
                        blend: MeshBlend::Translucent,
                        ..group
                    },
                ];
            }
            mesh.check().unwrap();
            MeshOp::Put {
                plugin: "p".into(),
                mesh,
            }
        };
        let key = ("p".into(), "deck".into());
        push(&mut app, vec![member(1, true)]);
        let root = app.world().resource::<PluginMeshes>().live[&key];
        let parts = app
            .world()
            .get::<Children>(root)
            .unwrap()
            .iter()
            .collect::<Vec<_>>();
        assert_eq!(parts.len(), 2);
        assert_eq!(count::<With<rp::Collider>>(&mut app), 1);
        for (i, &id) in parts.iter().enumerate() {
            assert_eq!(
                app.world().get::<Transform>(id).unwrap(),
                &Transform::IDENTITY
            );
            let mesh = &app.world().get::<Mesh3d>(id).unwrap().0;
            let mesh = app.world().resource::<Assets<Mesh>>().get(mesh).unwrap();
            assert_eq!(mesh.count_vertices(), 4);
            assert_eq!(
                mesh.indices().unwrap().iter().collect::<Vec<_>>(),
                [0, 2, 1, 0, 3, 2]
            );
            let mat = &app
                .world()
                .get::<MeshMaterial3d<StandardMaterial>>(id)
                .unwrap()
                .0;
            let mat = app
                .world()
                .resource::<Assets<StandardMaterial>>()
                .get(mat)
                .unwrap();
            assert_eq!(mat.emissive.red, if i == 0 { 3. } else { 0. });
            assert_eq!(mat.alpha_mode == AlphaMode::Blend, i == 1);
        }
        push(
            &mut app,
            vec![member(2, true), member(3, false), member(2, true)],
        );
        assert_eq!(app.world().resource::<PluginMeshes>().live[&key], root);
        assert_eq!(count::<With<Mesh3d>>(&mut app), 1);
        assert!(
            app.world()
                .get::<MeshMaterial3d<StandardMaterial>>(root)
                .is_some()
        );
        assert_eq!(
            count::<With<MeshMaterial3d<crate::plugin_arrays::ArrayMaterial>>>(&mut app),
            0
        );
        push(&mut app, vec![member(4, true), MeshOp::Clear]);
        assert_eq!(count::<With<Mesh3d>>(&mut app), 0);
    }

    #[test]
    fn depth_guides_dont_cast_shadows_or_change_ordinary_glass() {
        let mut app = app();
        let mut data = cube("wire", [0.; 3], false);
        for (blend, guide) in [
            (MeshBlend::Translucent, false),
            (MeshBlend::Guide, true),
            (MeshBlend::Opaque, false),
        ] {
            data.blend = blend;
            push(&mut app, vec![put(data.clone())]);
            let world = app.world();
            let root = world.resource::<PluginMeshes>().live[&("p".into(), "wire".into())];
            assert_eq!(
                world.get::<bevy::light::NotShadowCaster>(root).is_some(),
                guide
            );
            let handle = &world
                .get::<MeshMaterial3d<StandardMaterial>>(root)
                .unwrap()
                .0;
            let material = world
                .resource::<Assets<StandardMaterial>>()
                .get(handle)
                .unwrap();
            assert_eq!(material.unlit, guide);
            assert_eq!(material.alpha_mode, alpha_mode(blend));
        }
    }

    #[test]
    fn blend_modes_get_their_own_alpha_materials() {
        let mut app = app();
        let mut glass = cube("glass", [0.0; 3], false);
        glass.blend = MeshBlend::Translucent;
        let mut leaves = cube("leaves", [0.0; 3], false);
        leaves.blend = MeshBlend::Cutout;
        push(
            &mut app,
            vec![put(cube("stone", [0.0; 3], false)), put(glass), put(leaves)],
        );
        let mut modes: Vec<_> = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .iter()
            .map(|(_, m)| format!("{:?}", m.alpha_mode))
            .collect();
        modes.sort();
        assert_eq!(modes, ["Blend", "Mask(0.5)", "Opaque"]);
    }

    #[test]
    fn texture_array_meshes_draw_with_one_shared_array_material() {
        let mut app = app();
        app.init_resource::<crate::plugin_arrays::TextureArrays>()
            .init_resource::<Assets<crate::plugin_arrays::ArrayMaterial>>()
            .init_resource::<Assets<Image>>();
        let layered = |name: &str| {
            let mut mesh = cube(name, [0.0; 3], false);
            mesh.uvs = [0.0, 0.0, 4.0, 0.0, 4.0, 1.0, 0.0, 1.0].to_vec();
            mesh.texture_layers = vec!["a.png".into(), "b.png".into()];
            mesh.layers = vec![1; 4];
            mesh
        };
        let mut second = put(layered("two"));
        let MeshOp::Put { mesh, .. } = &mut second else {
            unreachable!()
        };
        mesh.lighting_texels = 16;
        push(&mut app, vec![put(layered("one")), second]);
        assert_eq!(
            count::<With<MeshMaterial3d<crate::plugin_arrays::ArrayMaterial>>>(&mut app),
            2
        );
        assert_eq!(count::<With<MeshMaterial3d<StandardMaterial>>>(&mut app), 0);
        let world = app.world();
        assert_eq!(
            world
                .resource::<Assets<crate::plugin_arrays::ArrayMaterial>>()
                .len(),
            1
        );
        let image = world.resource::<Assets<Image>>().iter().next().unwrap().1;
        assert_eq!(image.texture_descriptor.size.depth_or_array_layers, 2);
        let mut grids = Vec::new();
        for (_, mesh) in world.resource::<Assets<Mesh>>().iter() {
            let Some(bevy::mesh::VertexAttributeValues::Float32x2(uv)) =
                mesh.attribute(Mesh::ATTRIBUTE_UV_1)
            else {
                panic!("missing array coordinates")
            };
            assert!(uv.iter().all(|v| *v == [1., uv[0][1]]));
            grids.push(uv[0][1] as u16);
        }
        grids.sort_unstable();
        assert_eq!(grids, [0, 16]);
    }

    #[test]
    fn a_mesh_becomes_one_entity_that_a_same_named_mesh_replaces() {
        let mut app = app();
        push(&mut app, vec![put(cube("a", [0.0; 3], false))]);
        assert_eq!(count::<With<PluginMesh>>(&mut app), 1);
        assert_eq!(count::<With<rp::Collider>>(&mut app), 0);
        push(&mut app, vec![put(cube("a", [4.0, 0.0, 0.0], true))]);
        assert_eq!(count::<With<PluginMesh>>(&mut app), 1);
        assert_eq!(count::<With<rp::Collider>>(&mut app), 1);
        let x = app
            .world_mut()
            .query::<(&PluginMesh, &Transform)>()
            .single(app.world())
            .unwrap()
            .1
            .translation
            .x;
        assert_eq!(x, 4.0);
        push(&mut app, vec![put(cube("b", [0.0; 3], false))]);
        assert_eq!(count::<With<PluginMesh>>(&mut app), 2);
        assert_eq!(app.world().resource::<PluginMeshes>().len(), 2);
    }

    #[test]
    fn visibility_changes_preserve_colliders_and_replacements() {
        let mut app = app();
        let visibility = |visible| MeshOp::Visibility {
            plugin: "p".into(),
            name: "a".into(),
            visible,
        };
        push(
            &mut app,
            vec![put(cube("a", [0.0; 3], true)), visibility(false)],
        );
        assert_eq!(count::<With<rp::Collider>>(&mut app), 1);
        assert_eq!(
            *app.world_mut()
                .query_filtered::<&Visibility, With<PluginMesh>>()
                .single(app.world())
                .unwrap(),
            Visibility::Hidden
        );
        push(&mut app, vec![put(cube("a", [1.0; 3], true))]);
        assert_eq!(
            *app.world_mut()
                .query_filtered::<&Visibility, With<PluginMesh>>()
                .single(app.world())
                .unwrap(),
            Visibility::Hidden
        );
        push(&mut app, vec![visibility(true)]);
        assert_eq!(count::<With<rp::Collider>>(&mut app), 1);
        assert_eq!(
            *app.world_mut()
                .query_filtered::<&Visibility, With<PluginMesh>>()
                .single(app.world())
                .unwrap(),
            Visibility::Inherited
        );
        push(
            &mut app,
            vec![
                visibility(false),
                MeshOp::Clear,
                put(cube("a", [0.0; 3], true)),
            ],
        );
        assert_eq!(
            *app.world_mut()
                .query_filtered::<&Visibility, With<PluginMesh>>()
                .single(app.world())
                .unwrap(),
            Visibility::Inherited
        );
    }

    #[test]
    fn new_uvs_keep_the_mesh_its_copies_and_everything_else() {
        let mut app = app();
        let mut textured = cube("a", [0.0; 3], true);
        let vertices = textured.positions.len() / 3;
        textured.uvs = vec![0.0; vertices * 2];
        let copies = MeshOp::Instances {
            plugin: "p".into(),
            set: serde_json::from_value(serde_json::json!({
                "name":"set","mesh":"a","positions":[1.0, 0.0, 0.0]}))
            .unwrap(),
        };
        push(&mut app, vec![put(textured.clone()), copies]);
        let handles = |app: &mut App| {
            let mut found = app
                .world_mut()
                .query::<(Entity, &Mesh3d)>()
                .iter(app.world())
                .map(|(e, m)| (e, m.0.id()))
                .collect::<Vec<_>>();
            found.sort();
            found
        };
        let before = handles(&mut app);
        assert_eq!(before.len(), 2);
        assert_eq!(before[0].1, before[1].1);
        let read = |app: &App| {
            app.world()
                .resource::<Assets<Mesh>>()
                .get(before[0].1)
                .unwrap()
                .clone()
        };
        let old = read(&app);
        let uvs = |count: usize| MeshOp::Uvs {
            plugin: "p".into(),
            change: blockloom_plugin_api::mesh::MeshUvs {
                name: "a".into(),
                uvs: (0..count * 2).map(|i| i as f32).collect(),
            },
        };
        // A wrong length changes nothing.
        push(&mut app, vec![uvs(vertices - 1)]);
        assert_eq!(
            read(&app)
                .attribute(Mesh::ATTRIBUTE_UV_0)
                .unwrap()
                .get_bytes(),
            old.attribute(Mesh::ATTRIBUTE_UV_0).unwrap().get_bytes()
        );
        push(&mut app, vec![uvs(vertices)]);
        let new = read(&app);
        assert_eq!(handles(&mut app), before);
        assert_eq!(count::<With<rp::Collider>>(&mut app), 1);
        // The result is the mesh a full submission would have made.
        textured.uvs = (0..vertices * 2).map(|i| i as f32).collect();
        let data = MeshSubmission::from(textured);
        let whole = draw::draws(&data).next().unwrap().geometry();
        for attribute in [
            Mesh::ATTRIBUTE_POSITION,
            Mesh::ATTRIBUTE_NORMAL,
            Mesh::ATTRIBUTE_COLOR,
            Mesh::ATTRIBUTE_UV_0,
        ] {
            assert_eq!(
                new.attribute(attribute).unwrap().get_bytes(),
                whole.attribute(attribute).unwrap().get_bytes()
            );
        }
    }

    #[test]
    fn remove_and_clear_take_meshes_out() {
        let mut app = app();
        push(
            &mut app,
            vec![
                put(cube("a", [0.0; 3], false)),
                put(cube("b", [0.0; 3], false)),
                MeshOp::Remove {
                    plugin: "p".to_string(),
                    name: "a".to_string(),
                },
            ],
        );
        assert_eq!(count::<With<PluginMesh>>(&mut app), 1);
        push(&mut app, vec![MeshOp::Clear]);
        assert_eq!(count::<With<PluginMesh>>(&mut app), 0);
        assert!(app.world().resource::<PluginMeshes>().is_empty());
    }

    #[test]
    fn instances_share_their_meshs_buffers_and_go_with_it() {
        let mut app = app();
        let set = |name: &str, n: usize| MeshOp::Instances {
            plugin: "p".to_string(),
            set: InstanceData {
                name: name.to_string(),
                mesh: "a".to_string(),
                positions: (0..n * 3).map(|i| i as f32).collect(),
                yaw: vec![0.5; n],
                scales: vec![],
            },
        };
        push(
            &mut app,
            vec![put(cube("a", [0.0; 3], false)), set("rows", 50)],
        );
        assert_eq!(count::<With<PluginInstance>>(&mut app), 50);
        assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 1);
        // The same name replaces the set.
        push(&mut app, vec![set("rows", 10)]);
        assert_eq!(count::<With<PluginInstance>>(&mut app), 10);
        // A set naming a mesh nobody drew makes nothing.
        push(
            &mut app,
            vec![MeshOp::Instances {
                plugin: "q".to_string(),
                set: InstanceData {
                    name: "x".to_string(),
                    mesh: "a".to_string(),
                    positions: vec![0.0; 3],
                    yaw: vec![],
                    scales: vec![],
                },
            }],
        );
        assert_eq!(count::<With<PluginInstance>>(&mut app), 10);
        push(
            &mut app,
            vec![MeshOp::RemoveInstances {
                plugin: "p".to_string(),
                name: "rows".to_string(),
            }],
        );
        assert_eq!(count::<With<PluginInstance>>(&mut app), 0);
        push(&mut app, vec![set("rows", 3), MeshOp::Clear]);
        assert_eq!(count::<With<PluginInstance>>(&mut app), 0);
        assert!(app.world().resource::<PluginMeshes>().is_empty());
    }

    #[test]
    fn meshes_with_the_same_look_share_a_material() {
        let mut app = app();
        let mut glow = cube("g", [0.0; 3], false);
        glow.emission = Some([4.0, 1.0, 0.0]);
        push(
            &mut app,
            vec![
                put(cube("a", [0.0; 3], false)),
                put(cube("b", [1.0, 0.0, 0.0], false)),
                put(glow),
            ],
        );
        assert_eq!(app.world().resource::<Assets<StandardMaterial>>().len(), 2);
    }
}
