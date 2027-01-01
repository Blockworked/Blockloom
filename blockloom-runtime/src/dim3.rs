//! The 3D half of the world: meshes, materials, `bevy_rapier3d` bodies, and
//! the effects that need a 3D physics engine attached. A 3D unit is a metre.

use crate::engine::{Engine, PendingEffects, PhysicsPose, PrevPose};
use crate::materials::GraphMaterial3d;
use bevy::ecs::system::EntityCommands;
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_core::components::JointKind;
use blockloom_core::physics::{ColliderGeometry, ColliderShape, spec::Axis};
use blockloom_core::project::Actor;
use blockloom_core::scene::{BodyKind, Visual};
use blockloom_core::vm::Effect;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// How thick a `plane` actor is made, since a real half-space can't be moved
/// or clicked the way every other actor can.
pub(crate) const PLANE_THICKNESS: f32 = 0.2;

fn collider_for(visual: &Visual) -> Option<rp::Collider> {
    match visual {
        Visual::Cuboid { size, .. } => Some(rp::Collider::cuboid(
            size[0] / 2.0,
            size[1] / 2.0,
            size[2] / 2.0,
        )),
        Visual::Sphere { radius, .. } => Some(rp::Collider::ball(*radius)),
        Visual::Capsule { radius, height, .. } => {
            Some(rp::Collider::capsule_y(height / 2.0, *radius))
        }
        Visual::Plane { size, .. } => Some(rp::Collider::cuboid(
            size[0] / 2.0,
            PLANE_THICKNESS / 2.0,
            size[1] / 2.0,
        )),
        // A rig collides as its authored box; the drawn mesh swaps in.
        Visual::Model { scale, .. } => Some(rp::Collider::cuboid(
            scale[0] / 2.0,
            scale[1] / 2.0,
            scale[2] / 2.0,
        )),
        // A solid tilemap collides tile by tile, one slab-thick box per
        // merged run; a decorative one lets bodies pass through.
        Visual::Tilemap { tilemap } => tilemap_collider(tilemap),
        _ => None,
    }
}

pub(crate) fn tilemap_collider(
    tilemap: &blockloom_core::material::Tilemap,
) -> Option<rp::Collider> {
    let parts: Vec<_> = tilemap
        .solid_rects()
        .into_iter()
        .map(|rect| {
            (
                Vec3::new(rect.center[0], rect.center[1], 0.0),
                Quat::IDENTITY,
                rp::Collider::cuboid(rect.half[0], rect.half[1], PLANE_THICKNESS / 2.0),
            )
        })
        .collect();
    (!parts.is_empty()).then(|| rp::Collider::compound(parts))
}

pub(super) fn mesh_for(visual: &Visual) -> Option<Mesh> {
    match visual {
        Visual::Cuboid { size, .. } => Some(Cuboid::new(size[0], size[1], size[2]).into()),
        Visual::Sphere { radius, .. } => Some(Sphere::new(*radius).into()),
        Visual::Capsule { radius, height, .. } => Some(Capsule3d::new(*radius, *height).into()),
        Visual::Plane { size, .. } => Some(Cuboid::new(size[0], PLANE_THICKNESS, size[1]).into()),
        // Stands in until the glTF scene streams in (see `model`): a tinted
        // box at the authored scale, so a missing rig is visible rather than
        // invisible. `stand_in` finds a better one when the actor has a solid.
        Visual::Model { scale, .. } => Some(Cuboid::new(scale[0], scale[1], scale[2]).into()),
        // An empty tilemap draws nothing: let the unseen fallback take it.
        Visual::Tilemap { tilemap } => {
            let built = tilemap.build_mesh();
            if built.is_empty() {
                None
            } else {
                Some(crate::materials::tilemesh_to_bevy(&built))
            }
        }
        _ => None,
    }
}

/// The solid a model shows as while its file loads, or when it never does: the one its
/// maker says it is, or its only collider. A disabled one counts too, as it can give the
/// size of a body that something else moves.
pub(crate) fn stand_in(actor: &Actor, solid: Option<&ColliderShape>) -> Option<Visual> {
    let Some(Visual::Model { tint, .. }) = actor.visual() else {
        return None;
    };
    if let Some(solid) = solid {
        return drawn_as(solid, tint);
    }
    let mut solids = actor.components.colliders().filter(|c| !c.trigger);
    let solid = solids.next()?;
    if solids.next().is_some() || solid.center != [0.0; 3] || solid.rotation != [0.0; 3] {
        return None;
    }
    let ColliderGeometry::Shape { shape } = &solid.geometry else {
        return None;
    };
    drawn_as(shape, tint)
}

fn drawn_as(shape: &ColliderShape, tint: &str) -> Option<Visual> {
    let color = tint.to_string();
    match *shape {
        ColliderShape::Box { size } => Some(Visual::Cuboid { color, size }),
        ColliderShape::Sphere { radius } => Some(Visual::Sphere { color, radius }),
        ColliderShape::Capsule {
            radius,
            height,
            axis: Axis::Y,
        } => Some(Visual::Capsule {
            color,
            radius,
            // A collider counts from end to end, a look between its caps.
            height: (height - radius * 2.0).max(0.0),
        }),
        _ => None,
    }
}

fn surface_mesh(
    actor: &Actor,
    solid: Option<&ColliderShape>,
    visual: &Visual,
    cache: &mut crate::performance::RenderCache,
    meshes: &mut Assets<Mesh>,
) -> Option<Handle<Mesh>> {
    if let Some(solid) = stand_in(actor, solid) {
        return cache.mesh(&solid, meshes);
    }
    let Some(material) = actor.components.material() else {
        return cache.mesh(visual, meshes);
    };
    let revised = material.is_projected()
        || material.tiling != [1.0, 1.0]
        || material.offset != [0.0, 0.0]
        || material.rotation != 0.0
        || material.sampler != blockloom_core::material::TextureSampler::Clamp
        || !material.normal_texture.is_empty()
        || !material.roughness_texture.is_empty()
        || material.texel_density != 1.0;
    if !revised || !matches!(visual, Visual::Cuboid { .. } | Visual::Plane { .. }) {
        return cache.mesh(visual, meshes);
    }
    cache.scaled_mesh(
        visual,
        || {
            let mut mesh = mesh_for(visual)?;
            scale_primitive_uv(&mut mesh, visual, 1.0);
            Some(mesh)
        },
        meshes,
    )
}

fn scale_primitive_uv(mesh: &mut Mesh, visual: &Visual, density: f32) {
    let (
        Some(bevy::mesh::VertexAttributeValues::Float32x3(normals)),
        Some(bevy::mesh::VertexAttributeValues::Float32x2(uvs)),
    ) = (
        mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
        mesh.attribute(Mesh::ATTRIBUTE_UV_0),
    )
    else {
        return;
    };
    let mut scaled = uvs.clone();
    let extent = match visual {
        Visual::Cuboid { size, .. } => *size,
        Visual::Plane { size, .. } => [size[0], PLANE_THICKNESS, size[1]],
        _ => unreachable!(),
    };
    for (uv, normal) in scaled.iter_mut().zip(normals) {
        let dimensions = if normal[0].abs() > 0.5 {
            [extent[2], extent[1]]
        } else if normal[1].abs() > 0.5 {
            [extent[0], extent[2]]
        } else {
            [extent[0], extent[1]]
        };
        uv[0] *= dimensions[0] * density;
        uv[1] *= dimensions[1] * density;
    }
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, scaled);
}

/// The simulation half of spawning one actor: its entity, pose and body,
/// marked for [`realize_looks`] to draw. Nothing if its visual belongs to the
/// other dimension or a tilemap is empty.
pub fn spawn_actor(commands: &mut Commands, actor: &Actor) -> Option<Entity> {
    if let Some(entity) = crate::cloth::spawn(commands, actor) {
        return Some(entity);
    }
    if !has_look(actor) {
        return None;
    }
    let id = commands
        .spawn((
            crate::world::actor_bundle(actor),
            crate::world::PendingLook::of(actor, false),
        ))
        .id();
    insert_body(&mut commands.entity(id), actor);
    Some(id)
}

/// Whether an actor has a 3D look to draw: a 3D shape, a model, or a map
/// with tiles in it. Anything else spawns unseen.
pub fn has_look(actor: &Actor) -> bool {
    match actor.visual() {
        Some(Visual::Tilemap { tilemap }) => tilemap.has_tiles(),
        Some(visual) => matches!(
            visual,
            Visual::Cuboid { .. }
                | Visual::Sphere { .. }
                | Visual::Capsule { .. }
                | Visual::Plane { .. }
                | Visual::Model { .. }
        ),
        None => false,
    }
}

/// The presentation half of a spawn: mesh, LOD, surface and model for every
/// actor the simulation spawned since the last pass.
#[allow(clippy::too_many_arguments)]
pub fn realize_looks(
    mut commands: Commands,
    pending: Query<(Entity, &crate::world::PendingLook)>,
    dimension: Res<crate::engine::Dimension>,
    document: Option<Res<crate::engine::SceneDocument>>,
    engine: Option<NonSend<crate::engine::Engine>>,
    assets: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut graph_materials: ResMut<Assets<GraphMaterial3d>>,
    mut cache: ResMut<crate::performance::RenderCache>,
) {
    if !dimension.0.is_3d() || pending.is_empty() {
        return;
    }
    let dir = document.as_ref().and_then(|document| document.dir.clone());
    let allow_finishes = document.as_ref().is_some_and(|d| d.allow_finishes);
    for (id, look) in &pending {
        commands.entity(id).remove::<crate::world::PendingLook>();
        let actor = &look.actor;
        if actor.components.deformable_surface().is_some() {
            continue;
        }
        let Some(visual) = actor.visual().cloned() else {
            continue;
        };
        let solid = engine.as_ref().and_then(|e| e.arrived.get(&actor.id));
        let Some(mesh) = surface_mesh(actor, solid, &visual, &mut cache, &mut meshes) else {
            continue;
        };
        commands.entity(id).insert(Mesh3d(mesh.clone()));
        if look.surface_only {
            insert_surface(
                allow_finishes,
                &mut commands,
                id,
                actor,
                &visual,
                dir.as_deref(),
                &assets,
                &mut materials,
                &mut graph_materials,
                &mut cache,
            );
            continue;
        }
        if let Some(lod) = cache.lod(&visual, &mesh, &mut meshes) {
            commands.entity(id).insert(lod);
        }
        insert_look_extras(
            &mut commands,
            id,
            actor,
            &visual,
            &mesh,
            dir.as_deref(),
            &assets,
        );
        insert_surface(
            allow_finishes,
            &mut commands,
            id,
            actor,
            &visual,
            dir.as_deref(),
            &assets,
            &mut materials,
            &mut graph_materials,
            &mut cache,
        );
    }
}

/// What a look draws beyond its mesh and surface: a model's glTF scene, or
/// a tilemap's frame clock.
fn insert_look_extras(
    commands: &mut Commands,
    id: Entity,
    actor: &Actor,
    visual: &Visual,
    mesh: &Handle<Mesh>,
    dir: Option<&Path>,
    assets: &AssetServer,
) {
    let solid = match visual {
        Visual::Cuboid { size, .. } => Some(Vec3::from(*size)),
        Visual::Plane { size, .. } => Some(Vec3::new(size[0], PLANE_THICKNESS, size[1])),
        _ => None,
    };
    if let Some(size) = solid {
        let aabb = bevy::camera::primitives::Aabb::from_min_max(-size * 0.5, size * 0.5);
        commands.entity(id).insert(crate::culling::Occluder(aabb));
    }
    match visual {
        Visual::Model { .. } => {
            crate::model::attach(commands, id, &actor.id, visual, dir, assets);
        }
        Visual::Tilemap { tilemap } => {
            commands.entity(id).insert(crate::materials::TilemapLook);
            if let Some(animated) = crate::materials::AnimatedTiles::of(tilemap, mesh) {
                commands.entity(id).insert(animated);
            }
        }
        _ => {}
    }
}

/// The actor's surface: graph effect, tilemap texture, or PBR properties.
#[allow(clippy::too_many_arguments)]
fn insert_surface(
    allow_finishes: bool,
    commands: &mut Commands,
    id: Entity,
    actor: &Actor,
    visual: &Visual,
    dir: Option<&Path>,
    assets: &AssetServer,
    materials: &mut Assets<StandardMaterial>,
    graph_materials: &mut Assets<GraphMaterial3d>,
    cache: &mut crate::performance::RenderCache,
) {
    let color = visual
        .color()
        .map(crate::world::parse_color)
        .unwrap_or(Color::WHITE);
    let material = actor.components.material();
    // A model wears its file's own materials until one here names a texture.
    let dress = material.filter(|m| {
        let named = !m.albedo_texture.trim().is_empty();
        matches!(visual, Visual::Model { .. }) && named && m.shader.is_none()
    });
    if let Some(material) = dress {
        let surface =
            crate::materials::surface_standard(commands, material, Color::WHITE, dir, assets);
        commands
            .entity(id)
            .insert(crate::model::Dress(materials.add(surface)));
    }
    if let Some((material, effect)) =
        material.and_then(|material| material.shader.as_ref().map(|effect| (material, effect)))
    {
        let secondary = crate::world::parse_color(&effect.color);
        let shader = crate::materials::surface_shader(commands, &actor.id, effect, dir, true);
        let texture = crate::materials::load_surface_image(
            commands,
            &material.albedo_texture,
            material,
            dir,
            assets,
            true,
        );
        commands
            .entity(id)
            .insert(MeshMaterial3d(graph_materials.add(
                crate::materials::graph_material_3d(
                    material, effect, color, secondary, texture, shader,
                ),
            )));
        return;
    }
    if let Some(material) = material.filter(|material| material.is_projected()) {
        let mut surface = crate::materials::box_material(commands, material, color, dir, assets);
        let key = format!(
            "projected:{:?}:{}:{}",
            dir,
            visual.color().unwrap_or(""),
            serde_json::to_string(material).unwrap_or_default()
        );
        commands.queue(move |world: &mut World| {
            if let Some(globals) = world.get_resource::<crate::materials::SurfaceGlobals>() {
                surface.extension.globals = globals.buffer.clone();
            }
            let handle =
                world.resource_scope(|world, mut cache: Mut<crate::performance::RenderCache>| {
                    let mut materials =
                        world.resource_mut::<Assets<crate::materials::BoxMaterial>>();
                    cache.box_material(key, || surface, &mut materials)
                });
            world.entity_mut(id).insert(MeshMaterial3d(handle));
        });
        return;
    }
    if let Visual::Tilemap { tilemap } = visual {
        let key = format!("tile:{}:{:?}", tilemap.tileset, dir);
        let handle = cache.material(
            key,
            || {
                let texture = if tilemap.tileset.trim().is_empty() {
                    None
                } else {
                    Some(assets.load(crate::world::asset_path(dir, tilemap.tileset.trim())))
                };
                StandardMaterial {
                    base_color: Color::WHITE,
                    base_color_texture: texture,
                    alpha_mode: AlphaMode::Blend,
                    cull_mode: None,
                    ..default()
                }
            },
            materials,
        );
        commands.entity(id).insert(MeshMaterial3d(handle));
        return;
    }
    if !matches!(visual, Visual::Model { .. })
        && let Some(m) = material
        && let Some(f) = m.finish_for("").cloned()
        && allow_finishes
    {
        let base = crate::materials::surface_standard(commands, m, color, dir, assets);
        commands.queue(move |world: &mut World| crate::finish::attach(world, id, base, f, false));
        return;
    }
    // Everything else draws instanced: the shared material holds what the
    // surface is made of, the actor's slot its tint and UV transform.
    let key = crate::batching::surface_key(dir, material);
    let base = (!cache.has_instanced(&key)).then(|| {
        let mut base = match material {
            Some(material) => {
                crate::materials::surface_standard(commands, material, Color::WHITE, dir, assets)
            }
            None => StandardMaterial {
                perceptual_roughness: 0.6,
                ..default()
            },
        };
        base.uv_transform = bevy::math::Affine2::IDENTITY;
        // Forward, or deferred while ray tracing lights the G-buffer.
        base.opaque_render_method = bevy::material::OpaqueRendererMethod::Auto;
        base
    });
    let record = crate::batching::InstanceRecord::of(material, color);
    commands.queue(move |world: &mut World| {
        crate::batching::attach_instanced(world, id, key, base, record);
    });
}

/// Drop whatever surface the actor renders with: standard or graph.
fn remove_surface(commands: &mut Commands, id: Entity) {
    commands.entity(id).remove::<crate::model::Dress>();
    commands
        .entity(id)
        .remove::<MeshMaterial3d<crate::finish::Coated>>();
    commands
        .entity(id)
        .remove::<MeshMaterial3d<StandardMaterial>>();
    commands
        .entity(id)
        .remove::<MeshMaterial3d<GraphMaterial3d>>();
    commands
        .entity(id)
        .remove::<MeshMaterial3d<crate::materials::BoxMaterial>>();
    commands.entity(id).remove::<(
        MeshMaterial3d<crate::batching::InstancedMaterial>,
        bevy::mesh::MeshTag,
        crate::batching::InstanceSlot,
    )>();
}

/// Gives an actor the rigid body its `Body` component asks for, with the
/// collider its look implies. Nothing happens without both.
fn insert_body(entity: &mut EntityCommands, actor: &Actor) {
    insert_body_with(entity, actor, actor.visual().and_then(collider_for));
}

/// [`insert_body`] with the collider given: a painted map's live one.
pub(crate) fn insert_body_with(
    entity: &mut EntityCommands,
    actor: &Actor,
    collider: Option<rp::Collider>,
) {
    let physics = actor.physics();
    let Some(collider) = collider else {
        return;
    };
    let Some(body) = body_for(physics.body) else {
        return;
    };
    entity.insert((
        body,
        collider,
        rp::ActiveEvents::COLLISION_EVENTS | rp::ActiveEvents::CONTACT_FORCE_EVENTS,
        rp::Velocity::zero(),
        rp::ExternalImpulse::default(),
        rp::GravityScale(physics.gravity_scale),
        rp::Restitution::coefficient(physics.restitution),
        rp::Friction::coefficient(physics.friction),
        mass_properties(physics),
        groups_for(physics.layer(), physics.collision_mask),
    ));
    if actor.components.grabbable().is_some() {
        entity.insert(rp::ActiveHooks::FILTER_CONTACT_PAIRS);
    }
    if physics.trigger {
        entity.insert(rp::Sensor);
    }
    if physics.lock_rotation {
        entity.insert(rp::LockedAxes::ROTATION_LOCKED);
    }
    if physics.character_controller && physics.body == BodyKind::Kinematic {
        entity.insert(rp::KinematicCharacterController::default());
    }
}

/// Connect authored bodies once both endpoints exist in the world.
pub fn sync_joints(
    mut commands: Commands,
    engine: NonSend<Engine>,
    actors: Query<(
        Entity,
        &crate::engine::ActorId,
        Option<&rp::ImpulseJoint>,
        Option<&rp::RigidBody>,
    )>,
    bodies: Query<&rp::RigidBody>,
    jointed: Query<(), (With<crate::engine::ActorId>, With<rp::ImpulseJoint>)>,
) {
    if !engine.attached.any("Joint") && jointed.is_empty() {
        return;
    }
    for (entity, id, installed, body) in &actors {
        let desired = engine
            .has_component(&id.0, "Joint")
            .then(|| engine.actor(&id.0).and_then(|a| a.components.joint()))
            .flatten();
        let target = desired.and_then(|j| engine.entities.get(&j.target).copied());
        let valid = body.is_some() && target.is_some_and(|t| t != entity && bodies.get(t).is_ok());
        if !valid {
            if installed.is_some() {
                commands.entity(entity).remove::<rp::ImpulseJoint>();
            }
            continue;
        }
        let spec = desired.unwrap();
        let target = target.unwrap();
        if installed.is_some_and(|joint| joint.parent == target) {
            continue;
        }
        let anchor = Vec3::from(spec.anchor);
        let joint = match spec.kind {
            JointKind::Fixed => {
                rp::ImpulseJoint::new(target, rp::FixedJointBuilder::new().local_anchor2(anchor))
            }
            JointKind::Hinge => rp::ImpulseJoint::new(
                target,
                rp::RevoluteJointBuilder::new(Vec3::Z).local_anchor2(anchor),
            ),
            JointKind::Rope => rp::ImpulseJoint::new(
                target,
                rp::RopeJointBuilder::new(spec.length.max(0.01)).local_anchor2(anchor),
            ),
        };
        commands.entity(entity).insert(joint);
    }
}

/// The rapier filter for one actor's layer and mask, on both halves so a
/// filtered pair neither reports nor pushes.
fn groups_for(layer: u8, mask: u8) -> (rp::CollisionGroups, rp::SolverGroups) {
    let layer = layer.clamp(1, 8);
    let memberships = rp::Group::from_bits(1 << (layer - 1)).unwrap_or(rp::Group::ALL);
    let filters = rp::Group::from_bits(mask as u32).unwrap_or(rp::Group::ALL);
    (
        rp::CollisionGroups::new(memberships, filters),
        rp::SolverGroups::new(memberships, filters),
    )
}

fn apply_filter(entity: &mut EntityCommands, layer: u8, mask: u8, trigger: bool) {
    let (collision, solver) = groups_for(layer, mask);
    entity.insert((collision, solver));
    if trigger {
        entity.insert(rp::Sensor);
    } else {
        entity.remove::<rp::Sensor>();
    }
}

/// How heavy the collider is: an explicit mass wins over the density its
/// shape would otherwise imply.
fn mass_properties(physics: blockloom_core::scene::Physics) -> rp::ColliderMassProperties {
    match physics.mass {
        Some(mass) => rp::ColliderMassProperties::Mass(mass),
        None => rp::ColliderMassProperties::Density(physics.density),
    }
}

fn body_for(body: BodyKind) -> Option<rp::RigidBody> {
    match body {
        BodyKind::None => None,
        BodyKind::Static => Some(rp::RigidBody::Fixed),
        BodyKind::Dynamic => Some(rp::RigidBody::Dynamic),
        BodyKind::Kinematic => Some(rp::RigidBody::KinematicPositionBased),
    }
}

pub fn set_gravity(config: &mut rp::RapierConfiguration, gravity: [f32; 3]) {
    config.gravity = Vec3::new(gravity[0], gravity[1], gravity[2]);
}

/// The effects that need 3D physics or a material - everything else is handled
/// once, dimension-agnostically, in `world::apply_common`.
pub fn apply_effects(
    mut commands: Commands,
    effects: Res<PendingEffects>,
    mut engine: NonSendMut<Engine>,
    time: Res<Time>,
    mut bodies: Query<(&mut rp::Velocity, &mut rp::ExternalImpulse)>,
    mut controllers: Query<&mut rp::KinematicCharacterController>,
    mut transforms: Query<&mut Transform>,
    mut config: Query<&mut rp::RapierConfiguration>,
    models: Query<&crate::model::ModelChild>,
    planets: Option<Res<crate::planet::Planets>>,
) {
    if !engine.running || engine.paused {
        // Still apply gravity while idle so the config is correct on Play.
        for effect in &effects.0 {
            if let Effect::SetGravity { gravity } = effect
                && let Ok(mut config) = config.single_mut()
            {
                set_gravity(&mut config, *gravity);
            }
        }
        return;
    }
    let dt = time.delta_secs().max(1.0 / 1000.0);
    // Dynamic actors a walk verb drives this tick. Whoever was driven last
    // tick but isn't now just let go: brake them below.
    let mut driven: HashSet<String> = HashSet::new();
    // Each walked actor's composed tick total, per axis, with which axes a
    // real walk named. An axis only facing dust touched stays unnamed, so it
    // keeps its falling or cruising speed; an axis walks canceled out on
    // still writes zero, stopping instead of cruising stale.
    let mut walks: HashMap<String, (Vec3, [bool; 3])> = HashMap::new();
    let mut last = crate::world::LastActor::default();
    for effect in &effects.0 {
        if let Effect::Move { actor, .. }
        | Effect::ChangePosition { actor, .. }
        | Effect::NavigateTo { actor, .. } = effect
        {
            last.entity(&engine, actor);
            if last.is_dynamic(&engine) && !driven.contains(actor) {
                driven.insert(actor.clone());
            }
        }
        match effect {
            // A dynamic body's turns land here rather than in
            // `world::apply_common`, in effect order with the deferred
            // `move` below. That keeps a turn-move-turn sandwich (how
            // strafe is spelled) turned while the move reads its facing;
            // turning in the common pass would net the sandwich to zero
            // first, walking both strafe keys forward.
            Effect::Turn {
                actor,
                axis,
                degrees,
            } => {
                let Some(entity) = last.entity(&engine, actor) else {
                    continue;
                };
                if !last.is_dynamic(&engine) {
                    continue;
                }
                if let Ok(mut transform) = transforms.get_mut(entity) {
                    crate::world::turn_3d(&mut transform, *axis, degrees.to_radians());
                }
            }
            // A dynamic body walks by velocity, not by teleporting: that keeps
            // the solver able to resolve contacts, so it stops at walls and
            // rests on floors instead of passing through them. One tick's
            // walks compose per actor into `walks`, written once below: each
            // move writing straight through lets float dust from a turned
            // facing clobber another move's axis, and W+A would walk purely
            // sideways.
            Effect::Move { actor, steps } => {
                let Some(entity) = last.entity(&engine, actor) else {
                    continue;
                };
                if let Ok(mut controller) = controllers.get_mut(entity) {
                    if let Ok(transform) = transforms.get(entity) {
                        let delta = crate::world::forward_of(
                            transform,
                            blockloom_core::scene::Mode::ThreeD,
                        ) * *steps;
                        controller.translation =
                            Some(controller.translation.unwrap_or(Vec3::ZERO) + delta);
                    }
                    continue;
                }
                if !last.is_dynamic(&engine) {
                    continue;
                }
                let Ok(transform) = transforms.get(entity) else {
                    continue;
                };
                let forward =
                    crate::world::forward_of(transform, blockloom_core::scene::Mode::ThreeD);
                let walk = walks
                    .entry(actor.clone())
                    .or_insert((Vec3::ZERO, [false; 3]));
                for axis in 0..3 {
                    let part = forward[axis] * *steps;
                    walk.0[axis] += part;
                    // Steps units, so no frame rate can move the line: a real
                    // walk is orders above it, facing dust orders below.
                    walk.1[axis] |= part.abs() > 1e-5;
                }
            }
            Effect::ChangePosition { actor, axis, by } => {
                let Some(entity) = last.entity(&engine, actor) else {
                    continue;
                };
                if let Ok(mut controller) = controllers.get_mut(entity) {
                    let mut delta = controller.translation.unwrap_or(Vec3::ZERO);
                    delta[axis.index()] += *by;
                    controller.translation = Some(delta);
                    continue;
                }
                if !last.is_dynamic(&engine) {
                    continue;
                }
                if let Ok((mut velocity, _)) = bodies.get_mut(entity) {
                    velocity.linear[axis.index()] = *by / dt;
                }
            }
            Effect::SetVelocity { actor, velocity } => {
                if let Some((mut current, _)) = engine
                    .entities
                    .get(actor)
                    .and_then(|entity| bodies.get_mut(*entity).ok())
                {
                    current.linear = Vec3::new(velocity[0], velocity[1], velocity[2]);
                }
            }
            Effect::ApplyImpulse { actor, impulse } => {
                if let Some((mut velocity, _)) = engine
                    .entities
                    .get(actor)
                    .and_then(|entity| bodies.get_mut(*entity).ok())
                {
                    velocity.linear += Vec3::new(impulse[0], impulse[1], impulse[2]);
                }
            }
            Effect::SetGravity { gravity } => {
                if let Ok(mut config) = config.single_mut() {
                    set_gravity(&mut config, *gravity);
                }
            }
            // `bevy_rapier` watches this component: a change recomputes the
            // rigid body's mass.
            Effect::SetDensity { actor, density } => {
                if let Some(entity) = engine.entities.get(actor).copied() {
                    commands
                        .entity(entity)
                        .insert(rp::ColliderMassProperties::Density(*density));
                }
            }
            Effect::SetMass { actor, mass } => {
                if let Some(entity) = engine.entities.get(actor).copied() {
                    commands
                        .entity(entity)
                        .insert(rp::ColliderMassProperties::Mass(*mass));
                }
            }
            Effect::SetColor { actor, color } => {
                let Some(entity) = engine.entities.get(actor).copied() else {
                    continue;
                };
                // An instanced actor recolors its own slot; anything else
                // gets a material of its own.
                let color = crate::world::parse_color(color);
                commands.queue(move |world: &mut World| {
                    if let Some(h) = world
                        .get::<MeshMaterial3d<crate::finish::Coated>>(entity)
                        .cloned()
                    {
                        if let Some(mut m) = world
                            .resource_mut::<Assets<crate::finish::Coated>>()
                            .get_mut(&h.0)
                        {
                            m.base.base_color = color;
                        }
                        return;
                    }
                    if crate::batching::set_tint(world, entity, color) {
                        return;
                    }
                    let Some(handle) = world
                        .get::<MeshMaterial3d<StandardMaterial>>(entity)
                        .cloned()
                    else {
                        return;
                    };
                    let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
                    let Some(mut unique) = materials.get(&handle.0).cloned() else {
                        return;
                    };
                    unique.base_color = color;
                    let unique = materials.add(unique);
                    world.entity_mut(entity).insert(MeshMaterial3d(unique));
                });
            }
            Effect::SetEmissiveStrength { actor, strength } => {
                let Some(entity) = engine.entities.get(actor).copied() else {
                    continue;
                };
                if !strength.is_finite() {
                    continue;
                }
                let strength = strength.max(0.0);
                commands.queue(move |world: &mut World| set_glow(world, entity, strength));
            }
            Effect::SetBody { actor, body } => {
                let Some(id) = engine.entities.get(actor).copied() else {
                    continue;
                };
                let Some(visual) = engine.actor(actor).and_then(|a| a.visual()).cloned() else {
                    continue;
                };
                let (layer, mask, trigger) = engine.filter_of(actor);
                let (collision, solver) = groups_for(layer, mask);
                let mut entity = commands.entity(id);
                match (body_for(*body), collider_for(&visual)) {
                    (Some(rigid_body), Some(collider)) => {
                        entity.insert((
                            rigid_body,
                            collider,
                            rp::ActiveEvents::COLLISION_EVENTS
                                | rp::ActiveEvents::CONTACT_FORCE_EVENTS,
                            collision,
                            solver,
                        ));
                        if trigger {
                            entity.insert(rp::Sensor);
                        } else {
                            entity.remove::<rp::Sensor>();
                        }
                        if *body == BodyKind::Kinematic
                            && engine
                                .actor(actor)
                                .is_some_and(|a| a.physics().character_controller)
                        {
                            entity.insert(rp::KinematicCharacterController::default());
                        } else {
                            entity.remove::<rp::KinematicCharacterController>();
                        }
                        // Rebase the pose slider so a fresh body starts
                        // interpolating from where it actually is.
                        if let Ok(transform) = transforms.get(id) {
                            entity.insert((PhysicsPose(*transform), PrevPose(*transform)));
                        }
                    }
                    _ => {
                        entity.remove::<rp::RigidBody>();
                        entity.remove::<rp::Collider>();
                        entity.remove::<rp::KinematicCharacterController>();
                    }
                }
            }
            Effect::SetTrigger { actor, trigger } => {
                let Some(id) = engine.entities.get(actor).copied() else {
                    continue;
                };
                engine.set_filter(actor, None, None, Some(*trigger));
                let (layer, mask, trigger) = engine.filter_of(actor);
                apply_filter(&mut commands.entity(id), layer, mask, trigger);
            }
            Effect::SetCollisionLayer { actor, layer } => {
                let Some(id) = engine.entities.get(actor).copied() else {
                    continue;
                };
                engine.set_filter(actor, Some(*layer), None, None);
                let (layer, mask, trigger) = engine.filter_of(actor);
                apply_filter(&mut commands.entity(id), layer, mask, trigger);
            }
            Effect::SetCollisionMask { actor, mask } => {
                let Some(id) = engine.entities.get(actor).copied() else {
                    continue;
                };
                engine.set_filter(actor, None, Some(*mask), None);
                let (layer, mask, trigger) = engine.filter_of(actor);
                apply_filter(&mut commands.entity(id), layer, mask, trigger);
            }
            // A body or a look arriving or leaving mid-run needs this
            // dimension's own pipeline; `world::apply_component_effects`
            // owns everything else about the same effect.
            Effect::AttachComponent { actor, component } => {
                let Some(entity) = engine.entities.get(actor).copied() else {
                    continue;
                };
                let Some(authored) = engine.actor(actor).cloned() else {
                    continue;
                };
                match component.as_str() {
                    "Body" => {
                        insert_body(&mut commands.entity(entity), &authored);
                        let (layer, mask, trigger) = engine.filter_of(actor);
                        apply_filter(&mut commands.entity(entity), layer, mask, trigger);
                    }
                    // A look arriving mid-run is drawn again from the authored
                    // actor by `realize_looks`, the drawing half; a material
                    // only redraws the surface.
                    "Look" => {
                        commands
                            .entity(entity)
                            .remove::<(crate::culling::LodGroup, crate::culling::Occluder)>();
                        crate::model::detach(&mut commands, entity, &models);
                        remove_surface(&mut commands, entity);
                        commands
                            .entity(entity)
                            .insert(crate::world::PendingLook::of(&authored, false));
                    }
                    "Material" => {
                        remove_surface(&mut commands, entity);
                        commands
                            .entity(entity)
                            .insert(crate::world::PendingLook::surface(&authored));
                    }
                    _ => {}
                }
            }
            Effect::DetachComponent { actor, component } => {
                let Some(id) = engine.entities.get(actor).copied() else {
                    continue;
                };
                match component.as_str() {
                    "Body" => {
                        let mut entity = commands.entity(id);
                        entity.remove::<rp::RigidBody>();
                        entity.remove::<rp::Collider>();
                        entity.remove::<rp::KinematicCharacterController>();
                    }
                    // Nothing to draw, but the actor is still there to be
                    // moved, sensed and given a look again.
                    "Look" => {
                        commands.entity(id).remove::<(
                            Mesh3d,
                            crate::materials::AnimatedTiles,
                            crate::culling::LodGroup,
                            crate::culling::Occluder,
                        )>();
                        remove_surface(&mut commands, id);
                        crate::model::detach(&mut commands, id, &models);
                    }
                    // Back to the plain standard surface.
                    "Material" => {
                        let Some(mut authored) = engine.actor(actor).cloned() else {
                            continue;
                        };
                        authored.components.remove("Material");
                        remove_surface(&mut commands, id);
                        commands
                            .entity(id)
                            .insert(crate::world::PendingLook::surface(&authored));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    for (actor, (total, named)) in &walks {
        let Some(entity) = engine.entities.get(actor) else {
            continue;
        };
        if let Ok((mut velocity, _)) = bodies.get_mut(*entity) {
            for (axis, named) in named.iter().enumerate() {
                if *named {
                    velocity.linear[axis] = total[axis] / dt;
                }
            }
        }
    }
    // A walk sets an absolute velocity, so the tick after the strand goes
    // quiet that speed would otherwise glide on. Brake every axis but the
    // one gravity pulls along: releasing a key stops the run, never a fall.
    // Only ever walk-driven actors are braked, so solver-driven motion - a
    // ball off a collision, an impulse, an explicit `set velocity` - keeps
    // its inertia.
    let gravity = config
        .single()
        .map(|config| config.gravity)
        .unwrap_or(Vec3::NEG_Y * 9.81);
    let brakes = crate::world::stop_axes(gravity);
    let previous = std::mem::replace(&mut engine.driven, driven);
    for id in &previous {
        if engine.driven.contains(id) {
            continue;
        }
        let Some(entity) = engine.entities.get(id) else {
            continue;
        };
        if !crate::world::is_dynamic(&engine, id) {
            continue;
        }
        if let Ok((mut velocity, _)) = bodies.get_mut(*entity) {
            // On a planet the fall goes whichever way is down there.
            if let Some(fall) = (planets.as_deref().filter(|p| p.rules()))
                .zip(transforms.get(*entity).ok())
                .and_then(|(planets, at)| planets.fall(at.translation))
            {
                velocity.linear = match fall.up() {
                    Some(up) => velocity.linear.project_onto_normalized(up.as_vec3()),
                    None => Vec3::ZERO,
                };
                continue;
            }
            for (axis, brake) in brakes.iter().enumerate() {
                if *brake {
                    velocity.linear[axis] = 0.0;
                }
            }
        }
    }
}

/// Closes one fixed tick of contacts: rapier's begin and end reports go to the
/// tracker, which makes the tick's events for the next one to hear.
#[allow(clippy::too_many_arguments)]
pub fn track_contacts(
    charts: Query<&crate::cloth::Chart>,
    sheets: Query<(), With<crate::cloth::Surface>>,
    doors: Option<Res<crate::doorways3::Doorways3>>,
    proxies: Query<&crate::doorways::DoorProxy>,
    mut messages: MessageReader<rp::CollisionEvent>,
    actors: Query<&crate::engine::ActorId>,
    mut engine: NonSendMut<Engine>,
    ground: Query<&ChildOf, With<crate::terrain::TerrainCollider>>,
    planned: Query<&crate::physics_install::PlannedCollider>,
    bodies: Query<(&rp::RigidBody, Option<&rp::Sleeping>)>,
    velocities: Query<&rp::Velocity>,
    disabled: Query<(), With<rp::ColliderDisabled>>,
    context: rp::ReadRapierContext,
) {
    if !engine.running || engine.paused {
        messages.clear();
        return;
    }
    let source = |entity| {
        proxies
            .get(entity)
            .ok()
            .map(|p| p.source)
            .or_else(|| charts.get(entity).ok().map(|chart| chart.root))
            .or_else(|| doors.as_ref()?.retired.get(&entity).copied())
            .unwrap_or(entity)
    };
    let who = |engine: &Engine, entity: Entity| {
        let entity = source(entity);
        // A terrain's collider hangs off its actor; a planned collider names it.
        let planned_collider = planned.get(entity).ok();
        let owner = match planned_collider {
            Some(shape) => engine.entities.get(&shape.actor).copied()?,
            None => ground.get(entity).map_or(entity, ChildOf::parent),
        };
        Some(crate::contacts::Who {
            owner,
            actor: actors.get(owner).ok().map(|id| id.0.as_str()),
            planned: planned_collider,
            moving: sheets.contains(owner)
                || bodies
                    .get(owner)
                    .is_ok_and(|(body, _)| !matches!(body, rp::RigidBody::Fixed)),
            disabled: disabled.contains(entity),
        })
    };
    let seen = crate::doorways3::contact_reports(doors.as_deref(), &mut messages, source, |e| {
        disabled.contains(e)
    });
    let rapier = context.single().ok();
    let read = |pair: &rp::ContactPairView<'_>,
                out: &mut blockloom_core::physics::ContactPayload| {
        if let Some(hit) = pair
            .collider1()
            .zip(pair.collider2())
            .and_then(|(a, b)| doors.as_ref()?.impact(None, a, b, source))
        {
            *out = hit;
            return;
        }
        // Keep both allocations while refreshing the pair in its current room.
        let mut points = std::mem::take(&mut out.points);
        let old_frame = out.other_frame_3d.take();
        points.clear();
        *out = blockloom_core::physics::ContactPayload {
            points,
            ..Default::default()
        };
        let mut speed = Vec3::ZERO;
        for manifold in pair.manifolds() {
            out.normal = manifold.normal().to_array();
            for point in manifold.solver_contacts() {
                out.points.push(blockloom_core::physics::ContactPoint {
                    point: point.point().to_array(),
                    separation: point.dist(),
                });
            }
            for point in manifold.points() {
                out.impulse += point.impulse();
            }
            let velocity = |body: Option<Entity>| {
                body.and_then(|e| velocities.get(e).ok())
                    .map_or(Vec3::ZERO, |v| v.linear)
            };
            speed = velocity(manifold.rigid_body2()) - velocity(manifold.rigid_body1());
        }
        out.relative_velocity = speed.to_array();
        if let Some(doors) = &doors {
            if !doors.impulses.is_empty()
                && let (Some(a), Some(b)) = (pair.collider1(), pair.collider2())
                && let (a, b) = (source(a), source(b))
                && let Some(&total) = doors.impulses.get(&(a.min(b), a.max(b)))
            {
                out.impulse = total;
            }
            let mut old_frame = old_frame;
            let mut mapped = |entity| {
                let map = proxies
                    .get(entity)
                    .ok()
                    .map(|p| doors.source_frame(p))
                    .or_else(|| doors.cloth_frame(charts.get(entity).ok()?, entity))?;
                let mut frame = old_frame.take().unwrap_or_else(|| Box::new(map));
                *frame = map;
                Some(frame)
            };
            if let Some(frame) = pair.collider2().and_then(&mut mapped) {
                out.other_frame_3d = Some(frame);
            } else if let Some(frame) = pair.collider1().and_then(mapped) {
                out.reverse();
                out.other_frame_3d = Some(frame);
                out.reverse();
            }
        }
    };
    let payload =
        |event: &crate::contacts::Seen| -> Option<blockloom_core::physics::ContactPayload> {
            let (a, b) = (event.a, event.b);
            if let Some(hit) = doors
                .as_ref()
                .and_then(|d| d.impact(Some(event.interval), a, b, source))
            {
                return Some(hit);
            }
            let rapier = rapier.as_ref()?;
            let pair =
                rapier
                    .simulation
                    .contact_pair(rapier.colliders, rapier.rigidbody_set, a, b)?;
            let swapped = pair.collider1() != Some(a);
            let mut out = blockloom_core::physics::ContactPayload::default();
            read(&pair, &mut out);
            if swapped {
                out.reverse();
            }
            Some(out)
        };
    let still = |body: Option<Entity>| {
        body.and_then(|entity| bodies.get(entity).ok())
            .is_none_or(|(body, sleeping)| {
                matches!(body, rp::RigidBody::Fixed) || sleeping.is_some_and(|s| s.sleeping)
            })
    };
    let refresh = |each: &mut crate::contacts::Refresh<'_>| {
        if let Some(world) = &rapier {
            for pair in world
                .simulation
                .contact_pairs(world.colliders, world.rigidbody_set)
                .filter(|pair| pair.has_any_active_contact())
            {
                let (Some(a), Some(b)) = (pair.collider1(), pair.collider2()) else {
                    continue;
                };
                let quiet = pair.raw.soft().is_none()
                    && pair.raw.soft_contact_impulses().is_empty()
                    && pair
                        .manifolds()
                        .all(|m| still(m.rigid_body1()) && still(m.rigid_body2()));
                each.pair(a, b, quiet, |out| read(&pair, out));
            }
        }
        if let Some(doors) = &doors {
            for (&(a, b), hit) in &doors.contacts.current {
                each.pair(a, b, false, |out| out.clone_from(hit));
            }
        }
    };
    let awake = |engine: &Engine, endpoint: &blockloom_core::physics::Endpoint| {
        endpoint
            .body
            .as_ref()
            .and_then(|actor| engine.entities.get(actor))
            .is_some_and(|entity| {
                sheets.contains(*entity)
                    || bodies
                        .get(*entity)
                        .is_ok_and(|(_, sleeping)| !sleeping.is_some_and(|s| s.sleeping))
            })
    };
    crate::contacts::track(&mut engine, &seen, who, payload, refresh, awake);
}

/// Freezes the physics pipeline while paused or stopped so bodies stop falling
/// and velocities don't integrate. Runs before the rapier systems of the same
/// `FixedUpdate` pass, so it takes effect the same step.
pub fn sync_pause(engine: NonSend<Engine>, mut configs: Query<&mut rp::RapierConfiguration>) {
    for mut config in &mut configs {
        config.physics_pipeline_active = engine.running && !engine.paused && engine.authority;
    }
}

/// Steps the physics pipeline at the project's own fixed rate, the same rate
/// the blocks run at, so a body and a `move` never fight over time.
pub fn sync_timestep(
    document: Res<crate::engine::SceneDocument>,
    mut timestep: ResMut<rp::TimestepMode>,
) {
    let rate = document.world.fixed_rate;
    if !rate.is_finite() {
        return;
    }
    let rate = rate.clamp(1.0, 1000.0);
    *timestep = rp::TimestepMode::Fixed {
        dt: 1.0 / rate,
        substeps: 1,
    };
}

/// Shifts each actor's pose slider forward at the end of a fixed step. Runs in
/// `FixedPostUpdate`, just after rapier's own writeback, so `PhysicsPose` is
/// exactly where the actor settled - physics bodies at the pose physics wrote,
/// and everyone else at the pose the step's effects pushed it to.
pub fn record_poses(mut posed: Query<(&Transform, &mut PhysicsPose, &mut PrevPose)>) {
    // An unmoved actor stays unmarked, so what follows changes can skip it.
    for (transform, mut current, mut previous) in &mut posed {
        if previous.0 != current.0 {
            previous.0 = current.0;
        }
        if current.0 != *transform {
            current.0 = *transform;
        }
    }
}

/// A camera and a sun, so a fresh 3D project isn't a black window. How they
/// look - exposure, post, AO, the light itself - comes from the blended
/// environment (`environment::apply_environment`).
pub fn spawn_scenery(commands: &mut Commands, camera: &blockloom_core::scene::Camera) {
    commands.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: 75.0_f32.to_radians(),
            ..default()
        }),
        Transform::from_xyz(camera.position[0], camera.position[1], camera.position[2]).looking_at(
            Vec3::new(camera.look_at[0], camera.look_at[1], camera.look_at[2]),
            Vec3::Y,
        ),
        crate::world::WorldCamera,
        crate::doorways3::camera::world_layers(),
        // The one listener positional voices pan against. It rides the
        // camera, so what the player sees is what they hear.
        bevy::audio::SpatialListener::default(),
        // Bevy's depth pyramid culls hidden meshes after the depth prepass;
        // `culling::configure_cameras` adds `OcclusionCulling` per policy.
        bevy::core_pipeline::prepass::DepthPrepass,
    ));
    commands.spawn((
        DirectionalLight {
            shadow_maps_enabled: true,
            ..default()
        },
        crate::world::WorldLight,
    ));
}

/// The emissive a glowing actor started from, so strengths don't compound,
/// and the material made its own, which later writes change in place.
#[derive(Component, Clone, Copy)]
struct OwnGlow(LinearRgba, bevy::asset::UntypedAssetId);

/// Glows `strength` times the surface's authored emissive, or its color when
/// it has none. The first write gives the actor a material of its own.
fn set_glow(world: &mut World, entity: Entity, strength: f32) {
    let tint = crate::batching::tint_of(world, entity);
    let _ =
        glow::<crate::batching::InstancedMaterial>(world, entity, strength, tint, |m| &mut m.base)
            || glow::<crate::materials::BoxMaterial>(world, entity, strength, None, |m| {
                &mut m.base
            })
            || glow::<crate::finish::Coated>(world, entity, strength, None, |m| &mut m.base)
            || glow::<StandardMaterial>(world, entity, strength, None, |m| m);
}

fn glow<M: Material + Clone>(
    world: &mut World,
    entity: Entity,
    strength: f32,
    tint: Option<LinearRgba>,
    surface: impl Fn(&mut M) -> &mut StandardMaterial,
) -> bool {
    let Some(handle) = world.get::<MeshMaterial3d<M>>(entity).map(|m| m.0.clone()) else {
        return false;
    };
    let own = world.get::<OwnGlow>(entity).copied();
    let unique = own.is_some_and(|own| own.1 == handle.id().untyped());
    let mut materials = world.resource_mut::<Assets<M>>();
    let Some(mut material) = materials.get(&handle).cloned() else {
        return true;
    };
    let base = surface(&mut material);
    let authored = own.map_or_else(
        || {
            if base.emissive == LinearRgba::BLACK {
                tint.unwrap_or_else(|| base.base_color.into())
            } else {
                base.emissive
            }
        },
        |own| own.0,
    );
    base.emissive = authored * strength;
    if unique {
        if let Some(mut current) = materials.get_mut(&handle) {
            *current = material;
        }
    } else {
        let made = materials.add(material);
        let id = made.id().untyped();
        world
            .entity_mut(entity)
            .insert((MeshMaterial3d(made), OwnGlow(authored, id)));
    }
    true
}

#[cfg(test)]
mod stand_in_tests {
    use super::*;
    use blockloom_core::components::ActorComponent;
    use blockloom_core::physics::ColliderSpec;

    fn worn(shape: Option<ColliderShape>, change: impl Fn(&mut ColliderSpec)) -> Actor {
        let mut actor = Actor::new(
            "Foot",
            Visual::Model {
                path: "assets/creatures/gone.glb".into(),
                tint: "#ffffff".into(),
                scale: [1.0; 3],
                animation: String::new(),
            },
        );
        if let Some(shape) = shape {
            let mut collider = ColliderSpec::new(shape);
            change(&mut collider);
            actor
                .components
                .insert(ActorComponent::Collider { collider });
        }
        actor
    }

    fn drawn(actor: &Actor, solid: Option<&ColliderShape>) -> Vec3 {
        let mut meshes = Assets::<Mesh>::default();
        let mut cache = crate::performance::RenderCache::default();
        let visual = actor.visual().unwrap();
        let handle = surface_mesh(actor, solid, visual, &mut cache, &mut meshes).unwrap();
        let bevy::mesh::VertexAttributeValues::Float32x3(points) = meshes
            .get(&handle)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
        else {
            panic!("positions");
        };
        let points = points.iter().map(|p| Vec3::from(*p));
        let low = points.clone().fold(Vec3::MAX, Vec3::min);
        points.fold(Vec3::MIN, Vec3::max) - low
    }

    #[test]
    fn a_model_without_its_file_is_as_big_as_the_solid_it_collides_as() {
        let near = |actor: &Actor, size: [f32; 3]| {
            let drawn = drawn(actor, None);
            assert!(
                (drawn - Vec3::from(size)).abs().max_element() < 0.005,
                "{drawn} {size:?}"
            );
        };
        let leg = ColliderShape::Box {
            size: [0.09, 0.42, 0.09],
        };
        near(&worn(Some(leg.clone()), |_| {}), [0.09, 0.42, 0.09]);
        near(
            &worn(Some(ColliderShape::Sphere { radius: 0.07 }), |_| {}),
            [0.14; 3],
        );
        let capsule = |axis| ColliderShape::Capsule {
            radius: 0.05,
            height: 0.2,
            axis,
        };
        near(&worn(Some(capsule(Axis::Y)), |_| {}), [0.1, 0.2, 0.1]);
        // A trunk is moved by its controller and only carries its size.
        near(
            &worn(Some(leg.clone()), |c| c.enabled = false),
            [0.09, 0.42, 0.09],
        );
        // A creature's trunk has no collider at all. Whoever made it knows its size.
        let size = drawn(&worn(None, |_| {}), Some(&leg));
        assert!((size - Vec3::new(0.09, 0.42, 0.09)).abs().max_element() < 0.005);
        // Nothing here says how big these look, so they keep the authored box.
        near(&worn(None, |_| {}), [1.0; 3]);
        near(&worn(Some(leg.clone()), |c| c.trigger = true), [1.0; 3]);
        near(&worn(Some(leg), |c| c.center = [0.0, 1.0, 0.0]), [1.0; 3]);
        near(&worn(Some(capsule(Axis::X)), |_| {}), [1.0; 3]);
        // Blocks sense that solid too, not a box of one metre around it.
        let sensed = |actor: &Actor| {
            let mode = blockloom_core::scene::Mode::ThreeD;
            crate::world::collider_shape(actor, None, mode, &Transform::default())
        };
        let ball = worn(Some(ColliderShape::Sphere { radius: 0.07 }), |_| {});
        let radius = 0.07;
        assert_eq!(
            sensed(&ball),
            blockloom_core::sense::ColliderShape::Ball { radius }
        );
        // Other looks draw themselves, whatever they collide as.
        let mut ball = worn(Some(ColliderShape::Sphere { radius: 2.0 }), |_| {});
        let color = "#ffffff".to_string();
        ball.components.set_visual(Visual::Cuboid {
            color,
            size: [0.3; 3],
        });
        assert!(stand_in(&ball, None).is_none());
        near(&ball, [0.3; 3]);
    }
}

#[cfg(test)]
mod texture_tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    #[test]
    fn box_faces_tile_by_their_own_world_dimensions() {
        let visual = Visual::Cuboid {
            color: "#FFFFFF".into(),
            size: [4.0, 2.0, 8.0],
        };
        let mut mesh = mesh_for(&visual).unwrap();
        let VertexAttributeValues::Float32x3(normals) =
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL).unwrap()
        else {
            panic!("normals");
        };
        let normals = normals.clone();
        let VertexAttributeValues::Float32x2(original) =
            mesh.attribute(Mesh::ATTRIBUTE_UV_0).unwrap()
        else {
            panic!("uvs");
        };
        let original = original.clone();
        scale_primitive_uv(&mut mesh, &visual, 2.0);
        let VertexAttributeValues::Float32x2(scaled) =
            mesh.attribute(Mesh::ATTRIBUTE_UV_0).unwrap()
        else {
            panic!("scaled uvs");
        };
        for ((normal, before), after) in normals.iter().zip(&original).zip(scaled) {
            let dimensions = if normal[0].abs() > 0.5 {
                [8.0, 2.0]
            } else if normal[1].abs() > 0.5 {
                [4.0, 8.0]
            } else {
                [4.0, 2.0]
            };
            assert_eq!(
                *after,
                [
                    before[0] * dimensions[0] * 2.0,
                    before[1] * dimensions[1] * 2.0
                ]
            );
        }
    }
}
