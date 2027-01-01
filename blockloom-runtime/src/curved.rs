//! Runs a scene on curved ground (`blockloom_core::curved`) inside a game.
//!
//! The ground answers walking, queries and sight; what is here only tells it
//! where actors are and puts them where it says. Rapier holds nothing of a
//! curved scene, so no part of the engine can ask it a flat question.
//!
//! An actor's Transform stays what its author would have typed. Only the
//! picture is bent, and that is [`draw`]'s business.

use crate::bridge;
use crate::engine::{ActorId, Engine, PendingEffects};
use crate::physics_install::PlannedCollider;
use crate::simulation::{SimStep, is_authority};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use blockloom_core::curved::ground::Ground;
use blockloom_core::curved::needle::{self, Needle, Saved, Walker};
use blockloom_core::curved::{CurvedSense, Geometry, NeedleSpec, bearing, turn_about, upright};
use blockloom_core::physics::{ContactPayload, PhysicsPlan, controller, motor};
use blockloom_core::project::Project;
use blockloom_core::scene::Axis;
use blockloom_core::sense;
use blockloom_core::vm::Effect;
use blockloom_protocol::RuntimeMessage;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

pub(crate) mod draw;
pub(crate) mod map;
pub mod picture;
mod shade;
pub mod space;
#[cfg(test)]
mod space_tests;
pub(crate) mod studio;
#[cfg(test)]
mod tests;

/// Ticks between writing down where everyone is.
const WRITE_EVERY: u32 = 60;

/// The curved ground of the scene that runs, or nothing in an ordinary one.
#[derive(Resource, Default)]
pub struct CurvedGround(pub Option<Ground>);

impl CurvedGround {
    pub fn get(&self) -> Option<&Ground> {
        self.0.as_ref()
    }
}

/// Every needle of the running scene, and where the scene had everyone.
#[derive(Resource, Default)]
pub struct Needles {
    all: BTreeMap<String, Needle>,
    /// Where the scene has them, for starting over.
    home: Saved,
    /// Nobody was put back where the save has them yet.
    fresh: bool,
    serial: u64,
    scene: String,
    /// The collider of each of the ground's things, in its order.
    bodies: Vec<Entity>,
    touching: BTreeSet<(usize, usize)>,
    since: u32,
    /// What was said no to, so it is said once.
    said: HashSet<String>,
}

impl Needles {
    pub fn get(&self, actor: &str) -> Option<&Needle> {
        self.all.get(actor)
    }
}

/// True in a curved scene.
pub fn is_curved(ground: Option<Res<CurvedGround>>) -> bool {
    ground.is_some_and(|g| g.0.is_some())
}

/// True in a scene that curves at all, its ground or its whole space.
pub fn is_bent(ground: Option<Res<CurvedGround>>, space: Option<Res<space::CurvedSpace>>) -> bool {
    is_curved(ground) || space::is_space(space)
}

pub(crate) fn register_simulation(app: &mut App) {
    space::register_simulation(app);
    app.init_resource::<CurvedGround>()
        .init_resource::<Needles>()
        .add_systems(
            FixedUpdate,
            (begin, sync)
                .chain()
                .after(SimStep::Sample)
                .before(SimStep::PluginInput)
                .in_set(crate::world::SimulationSet)
                .run_if(is_curved),
        )
        .add_systems(
            FixedUpdate,
            ask.after(SimStep::Lifetimes)
                .before(SimStep::Common)
                .in_set(crate::world::SimulationSet)
                .run_if(is_curved)
                .run_if(is_authority),
        )
        .add_systems(
            FixedUpdate,
            settle
                .after(SimStep::Animation)
                .before(SimStep::ClearEffects)
                .in_set(crate::world::SimulationSet)
                .run_if(is_curved)
                .run_if(is_authority),
        );
}

/// What a game with a picture adds: the ground follows what is shown, and the
/// picture is bent to the eye.
pub(crate) fn register_presentation(app: &mut App) {
    use bevy::camera::visibility::VisibilitySystems;
    use bevy::transform::TransformSystems;
    picture::register(app);
    app.add_systems(Update, picture::sweep);
    app.add_systems(First, draw::unbend.run_if(is_curved))
        .add_systems(
            Update,
            (sync, draw::adopt, draw::follow_ghosts)
                .chain()
                .after(crate::world::interpolate_poses)
                .after(crate::dim3::realize_looks)
                .before(crate::world::drive_camera)
                .run_if(is_curved),
        )
        .add_systems(
            PostUpdate,
            (draw::bend, draw::shade_ghosts)
                .chain()
                .after(TransformSystems::Propagate)
                .before(VisibilitySystems::CalculateBounds)
                .before(VisibilitySystems::CheckVisibility)
                .before(crate::culling::select_lod)
                .run_if(is_curved),
        )
        .add_systems(Update, draw::drop_ghosts.run_if(not(is_curved)))
        .add_systems(Update, forget.after(crate::world::rebuild_world));
}

/// A spot reckoned as if the ground round `from` were flat, where it really
/// is, and how far what stands there is turned on the way.
pub(crate) fn carried(ground: &Ground, from: Vec3, to: Vec3) -> (Vec3, Quat) {
    let over = to - from;
    let (at, turn) = ground.travel(from.to_array(), [f64::from(over.x), f64::from(over.z)]);
    (Vec3::new(at[0], to.y, at[2]), turned_to(turn))
}

/// The place under a spot of the picture, as its author would type it.
pub(crate) fn under(
    ground: Option<&CurvedGround>,
    cameras: &Query<(&Camera, &GlobalTransform), With<crate::world::WorldCamera>>,
    at: [f32; 2],
) -> [f32; 2] {
    let Some(ground) = ground.and_then(CurvedGround::get) else {
        return at;
    };
    let Some((_, camera)) = cameras.iter().next() else {
        return at;
    };
    let eye = camera.compute_transform();
    let view = draw::view_of(ground, Some(&eye));
    let under = view.under(f64::from(at[0]), f64::from(at[1]));
    ground.space().chart(under).map(|v| v as f32)
}

/// What of a scene curves, for systems that only look.
#[derive(SystemParam)]
pub struct Bends<'w> {
    ground: Option<Res<'w, CurvedGround>>,
    space: Option<Res<'w, space::CurvedSpace>>,
}

impl Bends<'_> {
    pub(crate) fn ground(&self) -> Option<&Ground> {
        self.ground.as_ref()?.get()
    }

    pub(crate) fn space(&self) -> Option<&blockloom_core::curved::space::SpaceWorld> {
        self.space.as_ref()?.get()
    }
}

/// The curved ground with everyone's pose on it, for picking what is drawn.
#[derive(SystemParam)]
pub struct Standing<'w, 's> {
    ground: Option<Res<'w, CurvedGround>>,
    space: Option<Res<'w, space::CurvedSpace>>,
    eye: Option<Res<'w, picture::SpaceEye>>,
    actors: Query<
        'w,
        's,
        (
            &'static ActorId,
            &'static Transform,
            Option<&'static Visibility>,
        ),
    >,
}

impl Standing<'_, '_> {
    pub(crate) fn ground(&self) -> Option<&Ground> {
        self.ground.as_ref()?.get()
    }

    /// Whether what is drawn is anywhere but where a flat ray would look.
    pub(crate) fn bent(&self) -> bool {
        self.ground().is_some() || self.in_space().is_some()
    }

    fn in_space(&self) -> Option<&blockloom_core::curved::space::SpaceWorld> {
        self.space.as_ref()?.get()
    }

    /// What shows under a ray of the picture, if the scene is bent: the actor
    /// drawn nearest there.
    pub(crate) fn under(&self, engine: &Engine, ray: Ray3d) -> Option<String> {
        if let Some(ground) = self.ground() {
            return self.pointed(engine, ground, ray);
        }
        let (world, eye) = (self.in_space()?, self.eye.as_ref()?);
        let shown = (self.actors.iter())
            .filter(|(.., shown)| *shown != Some(&Visibility::Hidden))
            .map(|(id, at, _)| (id.0.as_str(), at));
        picture::pointed(engine, world, &eye.pose, *ray.direction, shown).map(|(id, _)| id)
    }

    /// The nearest actor a line of sight meets, by what it is drawn as.
    pub(crate) fn pointed(&self, engine: &Engine, ground: &Ground, ray: Ray3d) -> Option<String> {
        let (ids, shapes): (Vec<_>, Vec<_>) = (self.actors.iter())
            .filter(|(.., shown)| *shown != Some(&Visibility::Hidden))
            .filter_map(|(id, at, _)| {
                let visual = engine.actor(&id.0)?.visual()?;
                Some((&id.0, map::filled(ground, Some(visual), at)))
            })
            .unzip();
        let reach = f64::from(ground.geometry.sight);
        let sight = ground.sight(ray.origin.to_array(), ray.direction.to_array(), reach);
        let met = sight.all(ground.space(), &shapes);
        met.first().map(|met| ids[met.solid].clone())
    }
}

/// Puts a scene on its curved ground in place of the ordinary physics.
pub(crate) fn install(
    commands: &mut Commands,
    project: &Project,
    entities: &HashMap<String, Entity, impl std::hash::BuildHasher>,
    plan: &PhysicsPlan,
) {
    let geometry = project.world.geometry;
    let mut ground = Ground::new(&geometry, &project.actors, plan, &project.physics.layers);
    ground.gravity = project.world.gravity;
    crate::controller::register_plan(plan);
    crate::motor::register_plan(plan);
    let mut needles = Needles {
        fresh: true,
        scene: project.active_scene.clone(),
        home: Saved {
            geometry,
            ..Saved::default()
        },
        ..Needles::default()
    };
    let mut installed = crate::controller::ControllerEntities::default();
    for thing in ground.things() {
        let Some(&owner) = entities.get(&thing.actor) else {
            needles.bodies.push(Entity::PLACEHOLDER);
            continue;
        };
        let body = commands
            .spawn((
                ChildOf(owner),
                PlannedCollider {
                    id: thing.id.clone(),
                    actor: thing.actor.clone(),
                    body: thing.body.clone(),
                    filter: thing.filter,
                    trigger: thing.trigger,
                    queryable: thing.queryable,
                },
            ))
            .id();
        needles.bodies.push(body);
        if thing.walker {
            installed.actors.insert(thing.actor.clone(), owner);
            installed.capsules.insert(thing.actor.clone(), body);
        }
    }
    for actor in &project.actors {
        let Some((position, yaw)) = ground.spot(&actor.id) else {
            continue;
        };
        if actor.components.needle().is_some() {
            let needle = Needle {
                position,
                yaw: f64::from(yaw),
                ..Needle::default()
            };
            needles
                .home
                .needles
                .insert(actor.id.clone(), needle.clone());
            needles.all.insert(actor.id.clone(), needle);
        }
        if actor.components.character_controller().is_some() {
            let walker = Walker { position, yaw };
            needles.home.walkers.insert(actor.id.clone(), walker);
        }
    }
    commands.insert_resource(installed);
    commands.insert_resource(needles);
    commands.insert_resource(CurvedGround(Some(ground)));
}

fn complain(actor: &str, message: impl Into<String>) {
    let message = message.into();
    if !bridge::attached() {
        warn!("{actor}: {message}");
    }
    bridge::send(&RuntimeMessage::Error {
        actor: actor.to_string(),
        message,
    });
}

fn yaw_of(transform: &Transform) -> f32 {
    upright(transform.rotation.to_array()).0
}

fn turned_to(yaw: f64) -> Quat {
    Quat::from_rotation_y(yaw as f32)
}

/// Tells the ground where everyone stands.
pub(crate) fn sync(
    mut ground: ResMut<CurvedGround>,
    time: Res<Time<Fixed>>,
    places: Query<(&ActorId, &Transform), Changed<Transform>>,
) {
    let Some(ground) = ground.bypass_change_detection().0.as_mut() else {
        return;
    };
    ground.timestep = time.timestep().as_secs_f32();
    for (id, at) in &places {
        ground.put(&id.0, at.translation.to_array(), yaw_of(at));
    }
}

type Poses<'w, 's> = Query<'w, 's, (&'static mut Transform, &'static mut GlobalTransform)>;

/// Writes a place to an actor and to the ground at once.
fn stand(engine: &Engine, ground: &mut Ground, poses: &mut Poses, id: &str, at: Vec3, yaw: f64) {
    let Some(Ok((mut transform, mut global))) = engine.entities.get(id).map(|e| poses.get_mut(*e))
    else {
        return;
    };
    transform.translation = at;
    transform.rotation = turned_to(yaw);
    *global = GlobalTransform::from(*transform);
    ground.put(id, at.to_array(), yaw as f32);
}

/// Before the first step of a run, or after another save was opened: puts
/// walkers and needles where the save left them.
fn begin(
    engine: NonSend<Engine>,
    mut ground: ResMut<CurvedGround>,
    mut needles: ResMut<Needles>,
    mut poses: Poses,
    following: Option<Res<crate::server::Following>>,
) {
    if !engine.running || engine.paused || !is_authority(following) {
        return;
    }
    let needles = &mut *needles;
    if !needles.fresh && needles.serial == engine.save_serial {
        return;
    }
    let Some(ground) = ground.0.as_mut() else {
        return;
    };
    let again = !needles.fresh;
    needles.fresh = false;
    needles.serial = engine.save_serial;
    let saved = ground
        .geometry
        .remembers
        .then(|| engine.save_data.curved.get(&needles.scene))
        .flatten()
        .filter(|saved| same_ground(&saved.geometry, &ground.geometry))
        .cloned();
    if let Some(saved) = saved.or_else(|| again.then(|| needles.home.clone())) {
        put_back(&engine, ground, needles, &mut poses, &saved);
    }
    publish(&engine, ground, needles);
}

/// Whether places on one ground mean the same on the other.
fn same_ground(a: &Geometry, b: &Geometry) -> bool {
    (a.curve, a.radius, a.edge) == (b.curve, b.radius, b.edge)
}

fn put_back(
    engine: &Engine,
    ground: &mut Ground,
    needles: &mut Needles,
    poses: &mut Poses,
    saved: &Saved,
) {
    for (id, walker) in &saved.walkers {
        if needles.home.walkers.contains_key(id) {
            let at = Vec3::from(walker.position);
            stand(engine, ground, poses, id, at, f64::from(walker.yaw));
        }
    }
    for (id, needle) in &saved.needles {
        if !needles.all.contains_key(id) {
            continue;
        }
        let mut needle = needle.clone();
        if !needles.home.walkers.contains_key(&needle.holder) {
            needle.holder.clear();
        }
        let held = Some(needle.holder.as_str()).filter(|h| !h.is_empty());
        ground.carry(id, held);
        stand(
            engine,
            ground,
            poses,
            id,
            needle.position.into(),
            needle.yaw,
        );
        needles.all.insert(id.clone(), needle);
    }
}

/// What an effect does to a place, done the curved way. `None` leaves it to
/// the rest of the engine.
fn moved(ground: &Ground, at: [f32; 3], yaw: f64, effect: &Effect) -> Option<([f32; 3], f64)> {
    Some(match effect {
        Effect::Move { steps, .. } => {
            let (sin, cos) = yaw.sin_cos();
            let steps = f64::from(*steps);
            let (to, turned) = ground.travel(at, [-sin * steps, -cos * steps]);
            (to, yaw + turned)
        }
        Effect::GoTo { position, .. } => (*position, yaw),
        Effect::ChangePosition { axis, by, .. } => {
            let mut to = at;
            to[axis.index()] += by;
            (to, yaw)
        }
        Effect::Turn {
            axis: Axis::Y,
            degrees,
            ..
        } => (at, yaw + f64::from(degrees.to_radians())),
        Effect::SetRotation {
            axis: Axis::Y,
            degrees,
            ..
        } => (at, f64::from(degrees.to_radians())),
        _ => return None,
    })
}

/// Why an effect can't happen on curved ground, if it can't.
fn refused(ground: &Ground, effect: &Effect) -> Option<&'static str> {
    Some(match effect {
        Effect::NavigateTo { .. } => {
            "Routes are planned on flat ground only: use 'point towards' and 'move' here"
        }
        Effect::Glide { actor, target, .. } => {
            let (at, _) = ground.spot(actor)?;
            if (at[0] - target[0]).hypot(target[2] - at[2]) < 1e-3 {
                return None;
            }
            "A glide goes straight over the map, not over curved ground: glide up and down only, or use 'move'"
        }
        Effect::SetBody { .. }
        | Effect::ApplyImpulse { .. }
        | Effect::AddForce { .. }
        | Effect::SetVelocity { .. } => {
            "Nothing is pushed about on curved ground yet: use 'move' or a CharacterMotor"
        }
        Effect::SetParent { .. } => "Nothing can hang off another actor on curved ground",
        Effect::CreateClone { .. } | Effect::CreateActor { .. } => {
            "New actors can't join curved ground while it plays: put them in the scene and show them"
        }
        Effect::AttachComponent { .. } | Effect::DetachComponent { .. } => {
            "Components can't change on curved ground while it plays"
        }
        Effect::SetScale { actor, .. } | Effect::TweenScale { actor, .. }
            if !ground.of(actor).is_empty() =>
        {
            "A solid keeps its size on curved ground: remove its collider to grow it"
        }
        Effect::Turn { actor, .. }
        | Effect::SetRotation { actor, .. }
        | Effect::TweenRotation { actor, .. }
            if !ground.of(actor).is_empty() =>
        {
            "Solids stand upright on curved ground: turn them about y only"
        }
        Effect::StrikeLightning { .. }
        | Effect::Fracture { .. }
        | Effect::Splash { .. }
        | Effect::PuffSmoke { .. }
        | Effect::SpawnDecal(_)
        | Effect::BurstParticles { .. }
        | Effect::Say { .. } => "That is drawn on flat ground only",
        _ => return None,
    })
}

/// Does what blocks asked of places and needles, in the order they asked, and
/// turns down what only works flat.
fn ask(
    engine: NonSend<Engine>,
    mut commands: Commands,
    mut ground: ResMut<CurvedGround>,
    mut needles: ResMut<Needles>,
    mut effects: ResMut<PendingEffects>,
    mut poses: Poses,
) {
    if !engine.running || engine.paused {
        return;
    }
    let Some(ground) = ground.0.as_mut() else {
        return;
    };
    let needles = &mut *needles;
    let mut kept = Vec::with_capacity(effects.0.len());
    for effect in std::mem::take(&mut effects.0) {
        let actor = crate::world::effect_actor(&effect).cloned();
        if let Effect::SetGravity { gravity } = &effect {
            ground.gravity = *gravity;
        }
        if let Effect::Verb { actor, verb, .. } = &effect {
            let did = match verb.as_str() {
                "take_needle" => take(&engine, ground, needles, actor),
                "lay_needle" => lay(&engine, ground, needles, &mut poses, actor),
                "needle_start_over" => {
                    let home = needles.home.clone();
                    put_back(&engine, ground, needles, &mut poses, &home);
                    for id in home.walkers.keys() {
                        controller::take_pending_of(id);
                    }
                    needles.since = WRITE_EVERY;
                    Ok(())
                }
                _ => {
                    kept.push(effect);
                    continue;
                }
            };
            if let Err(why) = did {
                complain(actor, why);
            }
            continue;
        }
        let Some(actor) = actor else {
            kept.push(effect);
            continue;
        };
        if let Some((at, yaw)) = ground.spot(&actor) {
            let aimed = match &effect {
                Effect::PointTowards { target, .. } => {
                    aim(&engine, ground, at, target).map(|to| (at, to))
                }
                _ => moved(ground, at, f64::from(yaw), &effect),
            };
            if let Some((to, yaw)) = aimed {
                if matches!(effect, Effect::GoTo { .. })
                    && let Some(&entity) = engine.entities.get(&actor)
                {
                    commands.entity(entity).insert(crate::motor::Teleported);
                }
                stand(&engine, ground, &mut poses, &actor, to.into(), yaw);
                continue;
            }
            if matches!(effect, Effect::PointTowards { .. }) {
                continue;
            }
        }
        match refused(ground, &effect) {
            Some(why) => {
                if needles.said.insert(format!("{actor}: {why}")) {
                    complain(&actor, why);
                }
            }
            None => kept.push(effect),
        }
    }
    effects.0 = kept;
}

/// The turn that faces `target` along the shortest way.
fn aim(engine: &Engine, ground: &Ground, at: [f32; 3], target: &str) -> Option<f64> {
    let to = if target.eq_ignore_ascii_case("mouse") {
        let [x, z] = sense::read(|s| s.mouse);
        [x, at[1], z]
    } else {
        ground
            .spot(&crate::world::resolve_actor(engine, target, target)?)?
            .0
    };
    let (way, far) = ground.way(at, to)?;
    (far > 1e-6).then(|| bearing([way[0], -way[1]]).to_radians())
}

fn spec_of(engine: &Engine, id: &str) -> Option<NeedleSpec> {
    engine.actor(id)?.components.needle().copied()
}

/// The height of a walker's feet.
fn feet_of(ground: &Ground, id: &str) -> Option<[f32; 3]> {
    let (at, _) = ground.spot(id)?;
    let low = (ground.of(id).iter())
        .find(|&&i| ground.things()[i].walker)
        .map_or(at[1], |&i| ground.solids()[i].low as f32);
    Some([at[0], low, at[2]])
}

/// The needle `by` could pick up now: the nearest in reach.
fn nearest(engine: &Engine, ground: &Ground, needles: &Needles, by: &str) -> Option<String> {
    let feet = feet_of(ground, by)?;
    (needles.all.iter())
        .filter_map(|(id, n)| {
            let far = needle::in_reach(ground, feet, n, &spec_of(engine, id)?)?;
            Some((far, id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id.clone())
}

fn take(
    engine: &Engine,
    ground: &mut Ground,
    needles: &mut Needles,
    by: &str,
) -> Result<(), String> {
    if needles.all.values().any(|n| n.holder == by) {
        return Err("Its hands are full: lay the needle down first".into());
    }
    // Nothing near is no mistake: the key was pressed somewhere else.
    let Some(id) = nearest(engine, ground, needles, by) else {
        return Ok(());
    };
    let (Some(feet), Some(spec)) = (feet_of(ground, by), spec_of(engine, &id)) else {
        return Ok(());
    };
    if let Some(needle) = needles.all.get_mut(&id) {
        needle.take(ground, by, feet, &spec);
    }
    ground.carry(&id, Some(by));
    needles.since = WRITE_EVERY;
    Ok(())
}

fn lay(
    engine: &Engine,
    ground: &mut Ground,
    needles: &mut Needles,
    poses: &mut Poses,
    by: &str,
) -> Result<(), String> {
    let held = needles.all.iter().find(|(_, n)| n.holder == by);
    let Some((id, _)) = held else {
        return Ok(());
    };
    let id = id.clone();
    let name = |id: &str| {
        engine
            .actor(id)
            .map_or_else(|| id.to_string(), |a| a.name.clone())
    };
    let (y, top) = needle::lay(ground, &id, name)?;
    let needle = needles.all.get_mut(&id).expect("it was just found");
    needle.holder.clear();
    needle.position[1] = y;
    ground.carry(&id, None);
    let (at, yaw) = (needle.position, needle.yaw);
    stand(engine, ground, poses, &id, at.into(), yaw);
    // Whoever laid it down stands on it, not in it.
    if let (Some(feet), Some((here, turn))) = (feet_of(ground, by), ground.spot(by))
        && feet[1] < top
    {
        let up = here[1] + top - feet[1];
        stand(
            engine,
            ground,
            poses,
            by,
            Vec3::new(here[0], up, here[2]),
            f64::from(turn),
        );
    }
    needles.since = WRITE_EVERY;
    Ok(())
}

/// Moves every controller by what its motor walked this step, and turns what
/// it remembers by what that way turned.
pub(crate) fn apply_motion(
    mut engine: NonSendMut<Engine>,
    time: Res<Time<Fixed>>,
    mut touching: Local<HashMap<String, HashSet<String>>>,
    mut ground: ResMut<CurvedGround>,
    mut poses: Poses,
    mut facing: ResMut<crate::player_camera::BodyFacing>,
    mut views: Option<ResMut<crate::server::SeatViews>>,
) {
    let Some(ground) = ground.0.as_mut() else {
        return;
    };
    for (actor, delta) in controller::take_pending() {
        let Some(&entity) = engine.entities.get(&actor) else {
            continue;
        };
        let Ok((mut transform, mut global)) = poses.get_mut(entity) else {
            continue;
        };
        // The motor turned the body since the ground last looked.
        let at = transform.translation.to_array();
        let (mut to, turned) = ground.travel(at, [f64::from(delta[0]), f64::from(delta[2])]);
        to[1] += delta[1];
        transform.translation = to.into();
        if turned != 0.0 {
            let turn = turned as f32;
            transform.rotation = turned_to(f64::from(yaw_of(&transform)) + turned);
            if let Some(yaw) = facing.0.get_mut(&actor) {
                *yaw += turn;
            }
            facing.1 = facing.1.map(|yaw| yaw + turn);
            if let Some(views) = &mut views {
                views.transport(&actor, |yaw| yaw + turn);
            }
            controller::cross_portal(&actor, turn_about(turn, to), [0.0; 3]);
        }
        *global = GlobalTransform::from(*transform);
        ground.put(&actor, to, yaw_of(&transform));
    }
    crate::controller::announce_hits(&mut engine, &mut touching, time.timestep().as_secs_f32());
    for (actor, spec) in controller::take_reshaped() {
        ground.reshape(&actor, &spec);
    }
}

/// Brings needles along with whoever carries them, once everything of the
/// step has moved.
fn settle(
    engine: NonSend<Engine>,
    mut ground: ResMut<CurvedGround>,
    mut needles: ResMut<Needles>,
    mut poses: Poses,
) {
    if !engine.running || engine.paused {
        return;
    }
    let Some(ground) = ground.0.as_mut() else {
        return;
    };
    let needles = &mut *needles;
    let ids: Vec<String> = needles.all.keys().cloned().collect();
    for id in ids {
        let Some(needle) = needles.all.get_mut(&id) else {
            continue;
        };
        if needle.holder.is_empty() {
            // A block may have turned or moved one nobody carries.
            if let Some((at, yaw)) = ground.spot(&id)
                && (at != needle.position || yaw != needle.yaw as f32)
            {
                needle.position = at;
                needle.yaw = f64::from(yaw);
            }
            continue;
        }
        let Some(feet) = feet_of(ground, &needle.holder) else {
            needle.holder.clear();
            ground.carry(&id, None);
            continue;
        };
        let high = spec_of(&engine, &id).unwrap_or_default().height;
        let to = [feet[0], feet[1] + high, feet[2]];
        let over = ground.way(needle.position, to).map_or(0.0, |(_, far)| far);
        needle.follow(ground, to, over);
        let yaw = needle.yaw;
        stand(&engine, ground, &mut poses, &id, to.into(), yaw);
    }
}

/// Closes one step: who touches whom, what blocks can ask next, and what the
/// save keeps.
pub(crate) fn finish(
    mut engine: NonSendMut<Engine>,
    ground: Res<CurvedGround>,
    mut needles: ResMut<Needles>,
    planned: Query<&PlannedCollider>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let Some(ground) = ground.get() else {
        return;
    };
    let needles = &mut *needles;
    let mut now = BTreeSet::new();
    for (i, thing) in ground.things().iter().enumerate() {
        if thing.walker || needles.all.contains_key(&thing.actor) {
            now.extend(ground.touching(i).into_iter().map(|j| (i.min(j), i.max(j))));
        }
    }
    let sensor =
        |&(a, b): &(usize, usize)| ground.things()[a].trigger || ground.things()[b].trigger;
    let report = |pair: &(usize, usize), started| crate::contacts::Seen {
        interval: 0,
        a: needles.bodies[pair.0],
        b: needles.bodies[pair.1],
        started,
        sensor: sensor(pair),
        removed: false,
    };
    let mut seen: Vec<_> = needles
        .touching
        .difference(&now)
        .map(|p| report(p, false))
        .collect();
    seen.extend(now.difference(&needles.touching).map(|p| report(p, true)));
    let who = |engine: &Engine, entity: Entity| {
        let planned = planned.get(entity).ok()?;
        Some(crate::contacts::Who {
            owner: *engine.entities.get(&planned.actor)?,
            actor: Some(planned.actor.as_str()),
            planned: Some(planned),
            moving: planned.body.is_some() || needles.all.contains_key(&planned.actor),
            disabled: false,
        })
    };
    let refresh = |each: &mut crate::contacts::Refresh<'_>| {
        for pair in now.iter().filter(|p| !sensor(p)) {
            each.pair(
                needles.bodies[pair.0],
                needles.bodies[pair.1],
                false,
                |_| {},
            );
        }
    };
    crate::contacts::track(
        &mut engine,
        &seen,
        who,
        |_| Some(ContactPayload::default()),
        refresh,
        |_, endpoint| endpoint.body.is_some(),
    );
    needles.touching = now;
    publish(&engine, ground, needles);
    if !ground.geometry.remembers {
        return;
    }
    needles.since += 1;
    if needles.since < WRITE_EVERY {
        return;
    }
    needles.since = 0;
    let saved = Saved {
        geometry: ground.geometry,
        walkers: (needles.home.walkers.keys())
            .filter_map(|id| {
                let (position, yaw) = ground.spot(id)?;
                Some((id.clone(), Walker { position, yaw }))
            })
            .collect(),
        needles: needles.all.clone(),
    };
    if engine.save_data.curved.get(&needles.scene) == Some(&saved) {
        return;
    }
    engine.save_data.curved.insert(needles.scene.clone(), saved);
    saved_ok(&engine);
}

/// Writes the save, and says so if it can't.
fn saved_ok(engine: &Engine) {
    if let Err(why) = crate::world::persist_save_data(engine) {
        complain("", format!("Places couldn't be saved: {why}"));
    }
}

fn publish(engine: &Engine, ground: &Ground, needles: &Needles) {
    let players = motor::actors();
    sense::publish_curved(Arc::new(CurvedSense {
        space: Some(*ground.space()),
        frame: None,
        needles: (needles.all.iter())
            .map(|(id, n)| (id.clone(), n.view()))
            .collect(),
        near: players
            .into_iter()
            .filter_map(|id| Some((id.clone(), nearest(engine, ground, needles, &id)?)))
            .collect(),
    }));
}

/// Forgets what blocks could ask once a scene isn't curved any more.
pub(crate) fn forget(
    mut rebuilt: MessageReader<crate::module::WorldRebuilt>,
    ground: Res<CurvedGround>,
    seen: Res<space::SpaceSeen>,
    space: Res<space::CurvedSpace>,
) {
    if rebuilt.read().count() > 0 {
        if space.get().is_some() {
            space::publish(seen.now.clone());
            return;
        }
        sense::publish_curved(Arc::new(CurvedSense {
            space: ground.get().map(|g| *g.space()),
            ..CurvedSense::default()
        }));
    }
}
