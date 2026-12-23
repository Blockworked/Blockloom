//! The 2D half of the world: sprites, `bevy_rapier2d` bodies, and the effects
//! that only make sense with a 2D physics engine attached. A 2D unit is a
//! pixel, which is why gravity defaults to a few hundred of them.

use crate::doorways::{DoorProxy, Doorways};
use crate::engine::{Engine, PendingEffects, PhysicsPose, PrevPose};
use crate::materials::{GraphMaterial2d, custom_quad_size};
use bevy::asset::RenderAssetUsages;
use bevy::ecs::system::SystemParam;
use bevy::mesh::Mesh2d;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite_render::{ColorMaterial, MeshMaterial2d};
use bevy_rapier2d::prelude as rp;

/// Bevy loads `mesh2d::bindings` on the asset server after startup, and every
/// 2D pipeline imports it; building before it lands logs an unresolved import.
pub fn sprite_shaders_ready(
    mut ready: Local<bool>,
    shaders: Res<Assets<bevy::shader::Shader>>,
) -> bool {
    if !*ready {
        *ready = shaders.iter().any(|(_, shader)| {
            shader
                .path
                .ends_with("bevy_sprite_render/mesh2d/bindings.wesl")
        });
    }
    *ready
}

/// Static collider whose top face supports falling actors.
#[derive(Component)]
pub struct OneWayPlatform;

#[derive(SystemParam)]
pub struct OneWayHooks<'w, 's> {
    doors: Option<Res<'w, Doorways>>,
    proxies: Query<'w, 's, &'static DoorProxy>,
    platforms: Query<'w, 's, &'static OneWayPlatform>,
    velocities: Query<'w, 's, &'static rp::Velocity>,
    layers: Res<'w, crate::physics_install::PhysicsLayers>,
    colliders: Query<'w, 's, &'static crate::physics_install::PlannedCollider>,
    planned: Query<'w, 's, &'static crate::physics_install::PlannedBody>,
    time: Res<'w, Time>,
}

impl rp::BevyPhysicsHooks for OneWayHooks<'_, '_> {
    fn filter_contact_pair(&self, context: rp::PairFilterContextView) -> Option<rp::SolverFlags> {
        if self.colliders.is_empty() {
            return Some(rp::SolverFlags::COMPUTE_RIGID_IMPULSES);
        }
        let source = |e| self.proxies.get(e).map_or(e, |p| p.source);
        crate::physics_install::pair_allowed(
            &self.layers,
            self.colliders.get(source(context.collider1())).ok(),
            self.colliders.get(source(context.collider2())).ok(),
        )
        .then_some(rp::SolverFlags::COMPUTE_RIGID_IMPULSES)
    }

    fn filter_intersection_pair(&self, context: rp::PairFilterContextView) -> bool {
        if self.proxies.contains(context.collider1()) || self.proxies.contains(context.collider2())
        {
            return false;
        }
        crate::physics_install::pair_allowed(
            &self.layers,
            self.colliders.get(context.collider1()).ok(),
            self.colliders.get(context.collider2()).ok(),
        )
    }

    fn modify_solver_contacts(&self, mut context: rp::ContactModificationContextView) {
        if let Some(doors) = &self.doors {
            doors.clip(&mut context, &self.proxies);
        }
        let planned = |body: Option<Entity>| body.and_then(|b| self.planned.get(b).ok());
        if !self.planned.is_empty()
            && let Some(cap) = crate::physics_install::depenetration_cap(
                planned(context.rigid_body1()),
                planned(context.rigid_body2()),
            )
            && cap.is_finite()
            && let Some(contacts) = context.solver_contacts_mut()
        {
            let deepest = -cap * self.time.delta_secs();
            for contact in contacts.iter_mut() {
                contact.dist = contact.dist.max(deepest);
            }
        }
        if self.platforms.is_empty() {
            return;
        }
        let a = context.collider1();
        let b = context.collider2();
        // Two soft surfaces have no manifold normal; a platform is never soft.
        let Some(normal) = context.normal() else {
            return;
        };
        // A collider on its own entity carries the velocity itself; a planned
        // one hangs off its body.
        let platform_up = |e| {
            if let Ok(proxy) = self.proxies.get(e) {
                let doors = self.doors.as_ref()?;
                self.platforms
                    .contains(proxy.source)
                    .then(|| doors.platform_up(proxy))
            } else {
                self.platforms.contains(e).then_some(Vec2::Y)
            }
        };
        let (other, up, face, other_body) = if let Some(up) = platform_up(a) {
            (b, up, normal, context.rigid_body2())
        } else if let Some(up) = platform_up(b) {
            (a, up, -normal, context.rigid_body1())
        } else {
            return;
        };
        let rising = self
            .velocities
            .get(other_body.unwrap_or(other))
            .is_ok_and(|v| v.linear.dot(up) > 0.0);
        if (face.dot(up) < 0.5 || rising)
            && let Some(contacts) = context.solver_contacts_mut()
        {
            contacts.clear();
        }
    }
}
use blockloom_core::components::JointKind;
use blockloom_core::project::Actor;
use blockloom_core::scene::{BodyKind, Visual};
use blockloom_core::vm::Effect;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// How many pixels make a physics metre - the scale rapier reasons about
/// masses and forces in.
pub const PIXELS_PER_METER: f32 = blockloom_core::scene::PIXELS_PER_METRE;

/// The collider a visual implies, or `None` for a 3D visual in a 2D project.
fn collider_for(visual: &Visual) -> Option<rp::Collider> {
    match visual {
        Visual::Rect { size, .. } | Visual::Image { size, .. } => {
            Some(rp::Collider::cuboid(size[0] / 2.0, size[1] / 2.0))
        }
        Visual::Circle { radius, .. } => Some(rp::Collider::ball(*radius)),
        // A solid tilemap collides tile by tile, as the merged runs its
        // filled cells make; a decorative one lets bodies pass through.
        Visual::Tilemap { tilemap } => tilemap_collider(tilemap),
        _ => None,
    }
}

/// A solid map's compound collider, or `None` when nothing in it collides.
pub(crate) fn tilemap_collider(
    tilemap: &blockloom_core::material::Tilemap,
) -> Option<rp::Collider> {
    let parts: Vec<_> = tilemap
        .solid_rects()
        .into_iter()
        .map(|rect| {
            (
                Vec2::from(rect.center),
                0.0,
                rp::Collider::cuboid(rect.half[0], rect.half[1]),
            )
        })
        .collect();
    (!parts.is_empty()).then(|| rp::Collider::compound(parts))
}

/// A build's baked sprite sheet: the sheet's path and each Image look's
/// rectangle in it, keyed by the project-relative path the look names.
struct SpriteAtlas {
    image: std::path::PathBuf,
    rects: HashMap<String, Rect>,
}

/// The sheet a built game carries beside its pack, read once per folder.
/// Only a player has one: Play in the editor draws every file as itself.
fn baked_atlas(dir: Option<&Path>) -> Option<std::sync::Arc<SpriteAtlas>> {
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, Option<Arc<SpriteAtlas>>>>> =
        OnceLock::new();
    if crate::bridge::attached() {
        return None;
    }
    let dir = dir?;
    let mut cache = CACHE.get_or_init(Default::default).lock().ok()?;
    cache
        .entry(dir.to_path_buf())
        .or_insert_with(|| {
            let layout = blockloom_core::pipeline::read_baked_layout(dir)?;
            let rects = layout
                .entries
                .iter()
                .map(|entry| {
                    let min = Vec2::new(entry.x as f32, entry.y as f32);
                    let max = min + Vec2::new(entry.width as f32, entry.height as f32);
                    (entry.name.clone(), Rect::from_corners(min, max))
                })
                .collect();
            Some(Arc::new(SpriteAtlas {
                image: dir.join(blockloom_core::pipeline::BAKED_ATLAS_IMAGE),
                rects,
            }))
        })
        .clone()
}

/// A white disc on a transparent background, so a `Circle` draws round
/// through the same sprite pipeline every other 2D actor uses. The texture
/// is white so `Sprite::color` tints it exactly; the transparent corners are
/// what makes it read as a circle instead of a square.
fn circle_image(radius: f32) -> Image {
    let diameter = (radius * 2.0).ceil().max(2.0) as u32;
    let center = diameter as f32 / 2.0;
    let mut data = Vec::with_capacity((diameter * diameter * 4) as usize);
    for y in 0..diameter {
        for x in 0..diameter {
            // Half-pixel antialiased edge: fully opaque half a pixel inside
            // the radius, fading to transparent half a pixel outside it.
            let dist = Vec2::new(x as f32 + 0.5 - center, y as f32 + 0.5 - center).length();
            let alpha = (radius + 0.5 - dist).clamp(0.0, 1.0);
            data.extend_from_slice(&[255, 255, 255, (alpha * 255.0) as u8]);
        }
    }
    Image::new(
        Extent3d {
            width: diameter,
            height: diameter,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    )
}

fn sprite_for(
    visual: &Visual,
    dir: Option<&Path>,
    assets: &AssetServer,
    textures: &mut Assets<Image>,
) -> Option<Sprite> {
    match visual {
        Visual::Rect { color, size } => Some(Sprite {
            color: crate::world::parse_color(color),
            custom_size: Some(Vec2::new(size[0], size[1])),
            ..default()
        }),
        Visual::Circle { color, radius } => Some(Sprite {
            image: textures.add(circle_image(*radius)),
            color: crate::world::parse_color(color),
            custom_size: Some(Vec2::splat(radius * 2.0)),
            ..default()
        }),
        Visual::Image { path, size } => {
            let custom_size = Some(Vec2::new(size[0], size[1]));
            let baked = baked_atlas(dir).and_then(|atlas| {
                let rect = *atlas.rects.get(&blockloom_core::assets::normalize(path)?)?;
                Some((atlas.image.clone(), rect))
            });
            Some(match baked {
                Some((sheet, rect)) => Sprite {
                    image: assets.load(sheet),
                    rect: Some(rect),
                    custom_size,
                    ..default()
                },
                None => Sprite {
                    image: assets.load(crate::world::asset_path(dir, path)),
                    custom_size,
                    ..default()
                },
            })
        }
        _ => None,
    }
}

/// The simulation half of spawning one actor: its entity, pose, body and
/// sprite dials, marked for [`realize_looks`] to draw. Nothing if its visual
/// belongs to the other dimension.
pub fn spawn_actor(commands: &mut Commands, actor: &Actor, streamed: bool) -> Option<Entity> {
    if !has_look(actor) {
        return None;
    }
    let (transform, pose, prev) = spawn_pose(actor);
    let id = commands
        .spawn((
            crate::world::actor_bundle(actor),
            crate::world::PendingLook::of(actor, streamed),
        ))
        // The sort layer rides on z, leaving the authored depth alone.
        .insert((transform, pose, prev))
        .id();
    insert_body(&mut commands.entity(id), actor);
    if let Some(spec) = actor.components.sprite() {
        commands
            .entity(id)
            .insert(crate::sprites::SpriteDials(spec.clone()));
    }
    Some(id)
}

/// Whether an actor has a 2D look to draw: a map (even an empty one, to be
/// painted on), a custom-shaded quad, or a rect, circle or image.
pub fn has_look(actor: &Actor) -> bool {
    let Some(visual) = actor.visual() else {
        return false;
    };
    match visual {
        Visual::Tilemap { .. } => true,
        _ if shader_of(actor).is_some() => custom_quad_size(visual).is_some(),
        _ => matches!(
            visual,
            Visual::Rect { .. } | Visual::Circle { .. } | Visual::Image { .. }
        ),
    }
}

/// The presentation half of a spawn: sprite, map or shaded quad for every
/// actor the simulation spawned since the last pass. A map a room streams in
/// is built when its room comes near.
#[allow(clippy::too_many_arguments)]
pub fn realize_looks(
    mut commands: Commands,
    pending: Query<(Entity, &crate::world::PendingLook)>,
    dimension: Res<crate::engine::Dimension>,
    document: Option<Res<crate::engine::SceneDocument>>,
    assets: Res<AssetServer>,
    mut textures: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut graph_materials: ResMut<Assets<GraphMaterial2d>>,
    mut tile_materials: ResMut<Assets<ColorMaterial>>,
) {
    if dimension.0.is_3d() || pending.is_empty() {
        return;
    }
    let dir = document.as_ref().and_then(|document| document.dir.clone());
    let dir = dir.as_deref();
    for (id, look) in &pending {
        commands.entity(id).remove::<crate::world::PendingLook>();
        let actor = &look.actor;
        let Some(visual) = actor.visual() else {
            continue;
        };
        match visual {
            Visual::Tilemap { .. } if look.streamed => {}
            Visual::Tilemap { tilemap } => {
                crate::materials::spawn_tilemap_2d(
                    &mut commands,
                    id,
                    tilemap,
                    dir,
                    &assets,
                    &mut meshes,
                    &mut tile_materials,
                );
            }
            _ if shader_of(actor).is_some() => {
                insert_graph(
                    &mut commands,
                    id,
                    actor,
                    dir,
                    &assets,
                    &mut meshes,
                    &mut graph_materials,
                );
            }
            _ => {
                if let Some(sprite) = sprite_for(visual, dir, &assets, &mut textures) {
                    commands.entity(id).insert(sprite);
                }
            }
        }
    }
}

/// The spawn transform: placement plus the sort layer, so a higher layer
/// draws on top without touching the authored z.
fn spawn_pose(actor: &Actor) -> (Transform, PhysicsPose, PrevPose) {
    let mut transform = crate::world::transform_for(actor);
    transform.translation.z += actor.components.layer() as f32;
    (transform, PhysicsPose(transform), PrevPose(transform))
}

/// The actor's custom effect, if it carries a Material with a shader.
fn shader_of(actor: &Actor) -> Option<blockloom_core::material::GraphEffect> {
    actor
        .components
        .material()
        .and_then(|material| material.shader.clone())
}

/// Render a custom-shaded look on a quad through the graph material. The
/// image look keeps its texture under the effect; the circle look renders
/// its quad round.
#[allow(clippy::too_many_arguments)]
fn insert_graph(
    commands: &mut Commands,
    entity: Entity,
    actor: &Actor,
    dir: Option<&Path>,
    assets: &AssetServer,
    meshes: &mut Assets<Mesh>,
    graph_materials: &mut Assets<GraphMaterial2d>,
) {
    let Some(effect) = shader_of(actor) else {
        return;
    };
    let material = actor.components.material().expect("shader needs material");
    let visual = actor.visual().cloned();
    let size = visual
        .as_ref()
        .and_then(custom_quad_size)
        .unwrap_or(Vec2::new(64.0, 64.0));
    let tint = visual
        .as_ref()
        .and_then(|visual| visual.color())
        .map(crate::world::parse_color)
        .unwrap_or(Color::WHITE);
    let texture = match &visual {
        Some(Visual::Image { path, .. }) => {
            crate::materials::load_surface_image(commands, path, material, dir, assets, true)
        }
        _ => crate::materials::load_surface_image(
            commands,
            &material.albedo_texture,
            material,
            dir,
            assets,
            true,
        ),
    };
    let rounded = matches!(visual, Some(Visual::Circle { .. }));
    let secondary = crate::world::parse_color(&effect.color);
    let shader = crate::materials::surface_shader(commands, &actor.id, &effect, dir, false);
    let mesh = meshes.add(Mesh::from(bevy::shape::Rectangle::new(size.x, size.y)));
    commands.entity(entity).insert((
        Mesh2d(mesh),
        MeshMaterial2d(graph_materials.add(crate::materials::graph_material_2d(
            material, &effect, tint, secondary, texture, rounded, shader,
        ))),
    ));
}

/// Drop whatever the look currently draws with: sprite, graph quad, tilemap
/// child, or any mix a mid-run attach sequence left behind.
fn remove_drawn(
    commands: &mut Commands,
    id: Entity,
    tiles: &Query<&crate::materials::TilemapMesh>,
) {
    commands.entity(id).remove::<Sprite>();
    commands.entity(id).remove::<Mesh2d>();
    // A sprite draws as a Mesh2d quad with a material Bevy adds for it, which
    // would otherwise stay and draw under whatever the look becomes next.
    commands
        .entity(id)
        .remove::<MeshMaterial2d<bevy::sprite_render::SpriteMeshMaterial>>();
    commands
        .entity(id)
        .remove::<MeshMaterial2d<GraphMaterial2d>>();
    if let Ok(marker) = tiles.get(id) {
        commands.entity(marker.0).despawn();
        commands
            .entity(id)
            .remove::<crate::materials::TilemapMesh>();
    }
}

fn insert_body(entity: &mut EntityCommands, actor: &Actor) {
    insert_body_with(entity, actor, actor.visual().and_then(collider_for));
}

/// [`insert_body`] with the collider given, for a map painted solid mid-run.
pub(crate) fn insert_body_with(
    entity: &mut EntityCommands,
    actor: &Actor,
    collider: Option<rp::Collider>,
) {
    let physics = actor.physics();
    if let (Some(body), Some(collider)) = (body_for(physics.body), collider) {
        entity.insert((
            body,
            collider,
            rp::ActiveEvents::COLLISION_EVENTS,
            rp::Velocity::zero(),
            rp::ExternalImpulse::default(),
            rp::GravityScale(physics.gravity_scale),
            rp::Restitution::coefficient(physics.restitution),
            rp::Friction::coefficient(physics.friction),
            mass_properties(physics),
            groups_for(physics.layer(), physics.collision_mask),
        ));
        if physics.trigger {
            entity.insert(rp::Sensor);
        }
        if physics.lock_rotation {
            entity.insert(rp::LockedAxes::ROTATION_LOCKED);
        }
        if physics.one_way && physics.body == BodyKind::Static {
            entity.insert((OneWayPlatform, rp::ActiveHooks::MODIFY_SOLVER_CONTACTS));
        }
        if physics.character_controller && physics.body == BodyKind::Kinematic {
            entity.insert(rp::KinematicCharacterController::default());
        }
    }
}

/// Connect authored bodies after all entities are present. A chain of
/// hinged dynamic bodies is a ragdoll; ropes and fixed joints use the same path.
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
        let anchor = Vec2::new(spec.anchor[0], spec.anchor[1]);
        let joint = match spec.kind {
            JointKind::Fixed => {
                rp::ImpulseJoint::new(target, rp::FixedJointBuilder::new().local_anchor2(anchor))
            }
            JointKind::Hinge => rp::ImpulseJoint::new(
                target,
                rp::RevoluteJointBuilder::new().local_anchor2(anchor),
            ),
            JointKind::Rope => rp::ImpulseJoint::new(
                target,
                rp::RopeJointBuilder::new(spec.length.max(0.01)).local_anchor2(anchor),
            ),
        };
        commands.entity(entity).insert(joint);
    }
}

/// The rapier filter for one actor's layer and mask. Both the collision and
/// the solver halves, so a filtered pair neither reports nor pushes.
fn groups_for(layer: u8, mask: u8) -> (rp::CollisionGroups, rp::SolverGroups) {
    let layer = layer.clamp(1, 8);
    let memberships = rp::Group::from_bits(1 << (layer - 1)).unwrap_or(rp::Group::ALL);
    let filters = rp::Group::from_bits(mask as u32).unwrap_or(rp::Group::ALL);
    (
        rp::CollisionGroups::new(memberships, filters),
        rp::SolverGroups::new(memberships, filters),
    )
}

/// Applies a live filter change to an entity: the sensor marker on or off,
/// and both group halves rewritten.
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

/// Applies the world's gravity setting to the physics pipeline.
pub fn set_gravity(config: &mut rp::RapierConfiguration, gravity: [f32; 3]) {
    config.gravity = Vec2::new(gravity[0], gravity[1]);
}

/// The effects that need 2D physics or a sprite - everything else is handled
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
    mut sprites: Query<&mut Sprite>,
    tiles: Query<&crate::materials::TilemapMesh>,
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
    // Turning "this far this step" into a velocity needs the step's length -
    // a fixed rate keeps it constant, whatever the display does.
    let dt = time.delta_secs().max(1.0 / 1000.0);
    // Dynamic actors a walk verb drives this tick. Whoever was driven last
    // tick but isn't now just let go: brake them below.
    let mut driven: HashSet<String> = HashSet::new();
    // Each walked actor's composed tick total; see `dim3` for why one
    // tick's walks share one velocity write.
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
            // `move` below - same sandwich reasoning as `dim3`.
            Effect::Turn {
                actor,
                axis,
                degrees,
            } => {
                // Only Z is a rotation in 2D; X and Y stay ignored, exactly
                // as `world::apply_common` treats them.
                if axis.index() != 2 {
                    continue;
                }
                let Some(entity) = last.entity(&engine, actor) else {
                    continue;
                };
                if !last.is_dynamic(&engine) {
                    continue;
                }
                if let Ok(mut transform) = transforms.get_mut(entity) {
                    crate::world::turn_2d(&mut transform, degrees.to_radians());
                }
            }
            // A dynamic body walks by velocity, not by teleporting: that keeps
            // the solver able to resolve contacts, so it stops at walls and
            // rests on floors instead of passing through them. One tick's
            // walks compose per actor (see `dim3`); only the axes a real
            // walk names are written, so an upright actor's `move` leaves
            // the falling to gravity.
            Effect::Move { actor, steps } => {
                let Some(entity) = last.entity(&engine, actor) else {
                    continue;
                };
                if let Ok(mut controller) = controllers.get_mut(entity) {
                    if let Ok(transform) = transforms.get(entity) {
                        let delta =
                            crate::world::forward_of(transform, blockloom_core::scene::Mode::TwoD)
                                .truncate()
                                * *steps;
                        controller.translation =
                            Some(controller.translation.unwrap_or(Vec2::ZERO) + delta);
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
                    crate::world::forward_of(transform, blockloom_core::scene::Mode::TwoD);
                let walk = walks
                    .entry(actor.clone())
                    .or_insert((Vec3::ZERO, [false; 3]));
                for axis in 0..2 {
                    let part = forward.truncate()[axis] * *steps;
                    walk.0[axis] += part;
                    walk.1[axis] |= part.abs() > 1e-5;
                }
            }
            Effect::ChangePosition { actor, axis, by } => {
                let Some(entity) = last.entity(&engine, actor) else {
                    continue;
                };
                if let Ok(mut controller) = controllers.get_mut(entity) {
                    if axis.index() < 2 {
                        let mut delta = controller.translation.unwrap_or(Vec2::ZERO);
                        delta[axis.index()] += *by;
                        controller.translation = Some(delta);
                    }
                    continue;
                }
                if !last.is_dynamic(&engine) {
                    continue;
                }
                let Some(index) =
                    crate::world::position_axis(blockloom_core::scene::Mode::TwoD, *axis)
                else {
                    continue;
                };
                if let Ok((mut velocity, _)) = bodies.get_mut(entity)
                    && index < 2
                {
                    velocity.linear[index] = *by / dt;
                }
            }
            Effect::SetVelocity { actor, velocity } => {
                if let Some((mut current, _)) = engine
                    .entities
                    .get(actor)
                    .and_then(|entity| bodies.get_mut(*entity).ok())
                {
                    current.linear = Vec2::new(velocity[0], velocity[1]);
                }
            }
            Effect::ApplyImpulse { actor, impulse } => {
                if let Some((mut velocity, _)) = engine
                    .entities
                    .get(actor)
                    .and_then(|entity| bodies.get_mut(*entity).ok())
                {
                    velocity.linear += Vec2::new(impulse[0], impulse[1]);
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
                // Sprites only: a custom-shaded actor keeps its graph tint,
                // which the material owns rather than the color block.
                if let Some(mut sprite) = engine
                    .entities
                    .get(actor)
                    .and_then(|entity| sprites.get_mut(*entity).ok())
                {
                    sprite.color = crate::world::parse_color(color);
                }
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
                            rp::ActiveEvents::COLLISION_EVENTS,
                            collision,
                            solver,
                        ));
                        if trigger {
                            entity.insert(rp::Sensor);
                        } else {
                            entity.remove::<rp::Sensor>();
                        }
                        if *body == BodyKind::Static
                            && engine.actor(actor).is_some_and(|a| a.physics().one_way)
                        {
                            entity
                                .insert((OneWayPlatform, rp::ActiveHooks::MODIFY_SOLVER_CONTACTS));
                        } else {
                            entity.remove::<OneWayPlatform>();
                            entity.remove::<rp::ActiveHooks>();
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
                        entity.remove::<OneWayPlatform>();
                        entity.remove::<rp::ActiveHooks>();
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
                match component.as_str() {
                    "Body" => {
                        if engine.actor(actor).is_some() {
                            let (layer, mask, trigger) = engine.filter_of(actor);
                            // insert_body reads the authored document; the
                            // live filter is re-applied after so a mid-run
                            // trigger/layer change survives a re-attach.
                            if let Some(authored) = engine.actor(actor).cloned() {
                                insert_body(&mut commands.entity(entity), &authored);
                            }
                            apply_filter(&mut commands.entity(entity), layer, mask, trigger);
                        }
                    }
                    // A look or material arriving mid-run is redrawn from the
                    // authored actor by `realize_looks`, the drawing half.
                    "Look" | "Material" => {
                        let Some(authored) = engine.actor(actor).cloned() else {
                            continue;
                        };
                        remove_drawn(&mut commands, entity, &tiles);
                        commands
                            .entity(entity)
                            .insert(crate::world::PendingLook::of(&authored, false));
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
                        entity.remove::<OneWayPlatform>();
                        entity.remove::<rp::ActiveHooks>();
                        entity.remove::<rp::KinematicCharacterController>();
                    }
                    // Nothing to draw, but the actor is still there to be
                    // moved, sensed and given a look again.
                    "Look" => {
                        remove_drawn(&mut commands, id, &tiles);
                    }
                    // Back to the plain sprite pipeline.
                    "Material" => {
                        remove_drawn(&mut commands, id, &tiles);
                        if let Some(mut authored) = engine.actor(actor).cloned() {
                            authored.components.remove("Material");
                            commands
                                .entity(id)
                                .insert(crate::world::PendingLook::of(&authored, false));
                        }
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
            for (axis, named) in named.iter().enumerate().take(2) {
                if *named {
                    velocity.linear[axis] = total[axis] / dt;
                }
            }
        }
    }
    // Same release-braking as `dim3`: a walk sets an absolute velocity, so
    // brake whoever went quiet, every axis but the one gravity pulls along.
    let gravity = config
        .single()
        .map(|config| Vec3::new(config.gravity.x, config.gravity.y, 0.0))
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
            for (axis, brake) in brakes.iter().enumerate().take(2) {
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
    mut messages: MessageReader<rp::CollisionEvent>,
    actors: Query<&crate::engine::ActorId>,
    doors: Option<Res<Doorways>>,
    proxies: Query<&DoorProxy>,
    mut engine: NonSendMut<Engine>,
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
            .or_else(|| doors.as_ref()?.retired_source(entity))
            .unwrap_or(entity)
    };
    let who = |engine: &Engine, entity: Entity| {
        let entity = source(entity);
        // A planned collider is its own entity; the touch is its actor's.
        let planned_collider = planned.get(entity).ok();
        let owner = match planned_collider {
            Some(shape) => engine.entities.get(&shape.actor).copied()?,
            None => entity,
        };
        Some(crate::contacts::Who {
            owner,
            actor: actors.get(owner).ok().map(|id| id.0.as_str()),
            planned: planned_collider,
            moving: bodies
                .get(owner)
                .is_ok_and(|(body, _)| !matches!(body, rp::RigidBody::Fixed)),
            disabled: disabled.contains(entity),
        })
    };
    let mut seen: Vec<_> = messages
        .read()
        .map(|message| match message {
            rp::CollisionEvent::Started(a, b, flags) => crate::contacts::Seen {
                a: *a,
                b: *b,
                started: true,
                sensor: flags
                    .contains(bevy_rapier2d::rapier::geometry::CollisionEventFlags::SENSOR),
                removed: false,
            },
            rp::CollisionEvent::Stopped(a, b, flags) => crate::contacts::Seen {
                a: *a,
                b: *b,
                started: false,
                sensor: flags
                    .contains(bevy_rapier2d::rapier::geometry::CollisionEventFlags::SENSOR),
                removed: flags
                    .contains(bevy_rapier2d::rapier::geometry::CollisionEventFlags::REMOVED),
            },
        })
        .collect();
    // Keep raw entities for the manifold, but cancel a copy/source handover in either order.
    let key = |r: &crate::contacts::Seen| {
        let (a, b) = (source(r.a), source(r.b));
        (a.min(b), a.max(b))
    };
    let mut net = HashMap::new();
    if let Some(doors) = &doors {
        let pairs = &doors.contacts;
        for (started, active, other) in [
            (true, &pairs.current, &pairs.previous),
            (false, &pairs.previous, &pairs.current),
        ] {
            for &(a, b) in active.keys() {
                if !other.contains_key(&(a, b)) && !other.contains_key(&(b, a)) {
                    net.insert((a.min(b), a.max(b)), 0);
                    seen.push(crate::contacts::Seen {
                        a,
                        b,
                        started,
                        sensor: false,
                        removed: disabled.contains(a) || disabled.contains(b),
                    });
                }
            }
        }
    }
    for r in &seen {
        if source(r.a) != r.a || source(r.b) != r.b {
            net.insert(key(r), 0i32);
        }
    }
    if !net.is_empty() {
        for r in &seen {
            if let Some(count) = net.get_mut(&key(r)) {
                *count += if r.started { 1 } else { -1 };
            }
        }
        seen.retain(|r| {
            let Some(count) = net.get_mut(&key(r)) else {
                return true;
            };
            let keep = *count != 0 && (*count > 0) == r.started;
            if keep {
                *count = 0;
            }
            keep
        });
    }
    let rapier = context.single().ok();
    let read = |pair: &rp::ContactPairView<'_>,
                out: &mut blockloom_core::physics::ContactPayload| {
        // Written over: the points keep their room from tick to tick.
        let mut points = std::mem::take(&mut out.points);
        points.clear();
        *out = blockloom_core::physics::ContactPayload {
            points,
            ..Default::default()
        };
        let mut speed = Vec2::ZERO;
        for manifold in pair.manifolds() {
            let n = manifold.normal();
            out.normal = [n.x, n.y, 0.0];
            for point in manifold.solver_contacts() {
                let p = point.point();
                out.points.push(blockloom_core::physics::ContactPoint {
                    point: [p.x, p.y, 0.0],
                    separation: point.dist(),
                });
            }
            for point in manifold.points() {
                out.impulse += point.impulse();
            }
            let velocity = |body: Option<Entity>| {
                body.and_then(|e| velocities.get(e).ok())
                    .map_or(Vec2::ZERO, |v| v.linear)
            };
            speed = velocity(manifold.rigid_body2()) - velocity(manifold.rigid_body1());
        }
        out.relative_velocity = [speed.x, speed.y, 0.0];
        if let Some(doors) = &doors {
            if let Some(proxy) = pair.collider2().and_then(|e| proxies.get(e).ok()) {
                out.other_frame = Some(doors.source_frame(proxy));
            } else if let Some(proxy) = pair.collider1().and_then(|e| proxies.get(e).ok()) {
                out.reverse();
                out.other_frame = Some(doors.source_frame(proxy));
                out.reverse();
            }
        }
    };
    let payload = |a: Entity, b: Entity| -> Option<blockloom_core::physics::ContactPayload> {
        if let Some(hit) = doors.as_ref().and_then(|d| d.contacts.get(a, b)) {
            return Some(hit);
        }
        let rapier = rapier.as_ref()?;
        let pair = rapier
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
                let quiet = pair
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
                bodies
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn circle_texture_is_a_disc_not_a_square() {
        let radius = 30.0;
        let image = circle_image(radius);
        let data = image.data.as_ref().expect("texture has pixel data");
        let d = (radius * 2.0).ceil() as usize;
        assert_eq!(data.len(), d * d * 4);
        let alpha_at = |x: usize, y: usize| data[(y * d + x) * 4 + 3];
        // The middle of the disc is fully opaque...
        assert_eq!(alpha_at(d / 2, d / 2), 255);
        // ...the middle of each edge is on the disc (up to antialiasing)...
        assert!(alpha_at(d / 2, 0) >= 250);
        assert!(alpha_at(d / 2, d - 1) >= 250);
        assert!(alpha_at(0, d / 2) >= 250);
        assert!(alpha_at(d - 1, d / 2) >= 250);
        // ...and the corners are fully transparent: the square is gone.
        assert_eq!(alpha_at(0, 0), 0);
        assert_eq!(alpha_at(d - 1, 0), 0);
        assert_eq!(alpha_at(0, d - 1), 0);
        assert_eq!(alpha_at(d - 1, d - 1), 0);
        // White throughout so `Sprite::color` tints the actor exactly.
        assert!(
            data.as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[0] == 255 && p[1] == 255 && p[2] == 255)
        );
        assert_eq!(
            image.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
    }

    #[test]
    fn one_way_platform_stops_falls_and_allows_rising_through() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(TransformPlugin);
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Time>();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Duration::from_secs_f32(1.0 / 60.0),
        ));
        app.init_resource::<crate::physics_install::PhysicsLayers>();
        app.add_plugins(rp::RapierPhysicsPlugin::<OneWayHooks>::default());
        app.world_mut().spawn((
            rp::RigidBody::Fixed,
            rp::Collider::cuboid(5.0, 0.1),
            rp::ActiveHooks::MODIFY_SOLVER_CONTACTS,
            OneWayPlatform,
            Transform::default(),
        ));
        let falling = app
            .world_mut()
            .spawn((
                rp::RigidBody::Dynamic,
                rp::Collider::ball(0.5),
                rp::GravityScale(0.0),
                rp::Velocity {
                    linear: Vec2::new(0.0, -5.0),
                    angular: 0.0,
                },
                Transform::from_xyz(-2.0, 2.0, 0.0),
            ))
            .id();
        let rising = app
            .world_mut()
            .spawn((
                rp::RigidBody::Dynamic,
                rp::Collider::ball(0.5),
                rp::GravityScale(0.0),
                rp::Velocity {
                    linear: Vec2::new(0.0, 5.0),
                    angular: 0.0,
                },
                Transform::from_xyz(2.0, -2.0, 0.0),
            ))
            .id();
        for _ in 0..60 {
            app.update();
        }
        let y = |entity: Entity| {
            app.world()
                .entity(entity)
                .get::<Transform>()
                .unwrap()
                .translation
                .y
        };
        assert!(
            y(falling) > 0.4,
            "falling body crossed the platform: {}",
            y(falling)
        );
        assert!(
            y(rising) > 1.0,
            "rising body hit the underside: {}",
            y(rising)
        );
    }
}
