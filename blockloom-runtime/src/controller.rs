//! The Rapier half of the CharacterController: installs each controller's
//! capsule and sweeps it through the simulation's world.
//!
//! Core decides the contract (see `blockloom_core::physics::controller`); this
//! module answers [`ControllerService`] with `KinematicCharacterController`
//! over the same query pipeline, layer matrix and trigger rules queries use.
//! Moves are swept on the spot from the settled pose plus what earlier moves of
//! the step already took; [`apply_motion`] then writes the summed displacement
//! to the actor's transform once, before the physics step.

use crate::physics_install::{PhysicsLayers, PlannedCollider};
use crate::queries::Lookups;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use blockloom_core::physics::ColliderId;
use blockloom_core::physics::controller::{
    CharacterControllerSpec, ControllerService, RawHit, StepOutcome, StepRequest,
};
use blockloom_core::physics::query::{QueryFilter, TriggerPolicy};
use blockloom_core::scene::Mode;
use std::collections::{HashMap, HashSet};

/// The entities of this world's controllers, by actor.
#[derive(Resource, Default, Clone)]
pub struct ControllerEntities {
    pub actors: HashMap<String, Entity>,
    /// The capsule collider, a child of the actor.
    pub capsules: HashMap<String, Entity>,
}

/// Marks a controller's capsule collider.
#[derive(Component, Debug, Clone)]
pub struct ControllerCapsule;

/// Intermediate pivot targets at cumulative tick fractions, in the initial chart.
#[derive(Component)]
pub(crate) struct KinematicPath(pub Vec<(f32, Vec3)>);

/// A KCC chord's mean velocity differs from the derivative at the crossing.
pub(crate) fn crossing_velocity(world: &World, entity: Entity, fraction: f32) -> Option<Vec3> {
    let actor = world.get::<crate::engine::ActorId>(entity)?;
    if world
        .get_resource::<ControllerEntities>()?
        .actors
        .get(&actor.0)
        != Some(&entity)
    {
        return None;
    }
    let result = blockloom_core::physics::controller::last_move(&actor.0)?;
    let (planned, incoming) = result.flight_turn?;
    (result.tick == world.non_send::<crate::engine::Engine>().contact_ticks
        && (planned - fraction).abs() <= 1e-4)
        .then(|| Vec3::from(incoming))
}

/// The id a controller's capsule goes by in contacts and queries.
pub fn capsule_id(actor: &str) -> ColliderId {
    ColliderId::from(format!("{actor}#controller").as_str())
}

// Remote players can enter the capsule between samples. Parallel capsules
// have a stable separation along the line between their nearest axis points.
macro_rules! recover_player {
    ($rapier:ident, $v:ident) => {
        fn separate(
            queries: &$rapier::rapier::pipeline::QueryPipeline<'_>,
            pose: Pose,
            shape: &Capsule,
            skin: f32,
            players: &ControllerEntities,
            colliders: &$rapier::plugin::context::RapierContextColliders,
        ) -> $v {
            use $rapier::rapier::parry::query::{
                ClosestPoints, details::closest_points_segment_segment,
            };
            let mut correction = $v::ZERO;
            for (handle, other) in queries.intersect_aabb_conservative(shape.aabb(&pose)) {
                let Some(capsule) = other.shape().as_capsule() else {
                    continue;
                };
                let Some(entity) = colliders.collider_entity(handle) else {
                    continue;
                };
                if !players.capsules.values().any(|&c| c == entity) {
                    continue;
                }
                let distance = shape.radius + capsule.radius;
                let relative = pose.inv_mul(other.position());
                if let ClosestPoints::WithinMargin(a, b) = closest_points_segment_segment(
                    &relative,
                    &shape.segment,
                    &capsule.segment,
                    distance,
                ) {
                    let gap = pose * a - *other.position() * b;
                    if let Some(normal) = gap.try_normalize() {
                        correction += normal * (distance + skin - gap.length());
                    }
                }
            }
            correction
        }
    };
}

/// What a sweep may hit: solid things the controller's layer rules allow.
fn sweep_filter(actor: &str) -> QueryFilter {
    QueryFilter {
        triggers: TriggerPolicy::Ignore,
        ..QueryFilter::as_actor(actor)
    }
}

/// Registers every controller of a plan and forgets the last world's.
pub fn register_plan(plan: &blockloom_core::physics::PhysicsPlan) {
    blockloom_core::physics::controller::reset();
    for planned in &plan.controllers {
        blockloom_core::physics::controller::register(&planned.actor, planned.spec.clone());
    }
}

/// Forgets every controller: the world is going away.
pub fn clear() {
    blockloom_core::physics::controller::reset();
}

fn streamed_collision_ready(
    actor: &str,
    start: Vec3,
    delta: Vec3,
    spec: &CharacterControllerSpec,
) -> bool {
    use blockloom_core::{sense, value::Evaluated};
    // Enclose the whole tilted capsule and its sweep, including floor contact.
    let up = Vec3::from(spec.up_unit(Mode::ThreeD));
    let extent = Vec3::splat(spec.radius + spec.skin_width + 0.1) + up.abs() * spec.half_segment();
    let lo = start.min(start + delta) - extent;
    let hi = start.max(start + delta) + extent;
    let mut args = vec![Evaluated::Text(actor.into())];
    args.extend(
        lo.to_array()
            .into_iter()
            .chain(hi.to_array())
            .map(|n| Evaluated::Number(f64::from(n))),
    );
    match sense::plugin_read("com.blockworked.voxel", "collision_ready", &args) {
        Ok(Evaluated::Bool(ready)) => ready,
        // Worlds without this plugin keep their normal controller behavior.
        Err(why)
            if why.contains("doesn't answer in this run") || why.contains("only answers while") =>
        {
            true
        }
        _ => false,
    }
}

fn tilt_3d(up: [f32; 3]) -> Quat {
    Quat::from_rotation_arc(Vec3::Y, Vec3::from(up))
}

fn tilt_2d(up: [f32; 3]) -> Quat {
    Quat::from_rotation_z((-up[0]).atan2(up[1]))
}

/// A system parameter for both dimensions' controller service.
#[derive(SystemParam)]
pub struct ControllerAccess<'w, 's> {
    two: d2::Access2<'w, 's>,
    three: d3::Access3<'w, 's>,
    layers: Option<Res<'w, PhysicsLayers>>,
}

impl ControllerAccess<'_, '_> {
    /// Runs `f` with controllers moving through the world as it stands.
    pub fn scope<R>(&self, tick: u64, f: impl FnOnce() -> R) -> R {
        self.scope_at(tick, None, f)
    }

    pub fn holds(&self, player: &str, item: &str) -> bool {
        self.three
            .held
            .as_ref()
            .is_some_and(|held| held.holds(player, item))
    }

    pub fn mode(&self) -> Mode {
        self.layers
            .as_ref()
            .and_then(|layers| layers.mode)
            .unwrap_or(Mode::ThreeD)
    }

    /// During replay, sweep from the end of the previous input tick.
    pub fn scope_at<R>(&self, tick: u64, at: Option<Vec3>, f: impl FnOnce() -> R) -> R {
        self.run_at(tick, at, false, None, f)
    }

    pub fn predict_at<R>(&self, tick: u64, at: Vec3, f: impl FnOnce() -> R) -> R {
        self.run_at(tick, Some(at), true, None, f)
    }

    pub(crate) fn run_at<R>(
        &self,
        tick: u64,
        at: Option<Vec3>,
        predict: bool,
        support: Option<&d3::portal::Anchor>,
        f: impl FnOnce() -> R,
    ) -> R {
        use blockloom_core::physics::controller::with_service;
        match self.layers.as_ref().and_then(|layers| layers.mode) {
            Some(Mode::TwoD) => with_service(&self.two.service(at, predict), tick, f),
            Some(Mode::ThreeD) => {
                with_service(&self.three.service(at, predict, tick, support), tick, f)
            }
            None => f(),
        }
    }
}

/// Commit earlier ticks before apply_motion adds the last displacement.
pub fn commit_replay(commands: &mut Commands, entity: Entity, position: Vec3) {
    commands
        .entity(entity)
        .queue(move |mut entity: EntityWorldMut| {
            let Some(mut transform) = entity.get_mut::<Transform>() else {
                return;
            };
            transform.translation = position;
            let global = GlobalTransform::from(*transform);
            // Interpolate from the replayed step, never the delayed host snapshot.
            if let Some(mut pose) = entity.get_mut::<crate::engine::PhysicsPose>() {
                pose.0.translation = position;
            }
            if let Some(mut current) = entity.get_mut::<GlobalTransform>() {
                *current = global;
            }
        });
}

/// Writes each controller's displacement for the step to its transform and
/// reshapes capsules a block changed.
pub fn apply_motion(
    // Core keeps controllers in thread-local state: stay on the main thread.
    mut engine: NonSendMut<crate::engine::Engine>,
    time: Res<Time<Fixed>>,
    mut touching: Local<HashMap<String, HashSet<String>>>,
    mut commands: Commands,
    entities: Option<Res<ControllerEntities>>,
    layers: Option<Res<PhysicsLayers>>,
    mut transforms: Query<(&mut Transform, &mut GlobalTransform)>,
    paths: Query<Entity, With<KinematicPath>>,
) {
    use blockloom_core::physics::controller as core;
    let Some(entities) = entities else {
        return;
    };
    let mode = layers
        .and_then(|layers| layers.mode)
        .unwrap_or(Mode::ThreeD);
    for entity in &paths {
        commands.entity(entity).remove::<KinematicPath>();
    }
    for (actor, samples) in core::take_paths() {
        if let Some(&entity) = entities.actors.get(&actor) {
            let path = samples
                .into_iter()
                .map(|(t, p)| (t, Vec3::from(p)))
                .collect();
            commands.entity(entity).insert(KinematicPath(path));
        }
    }
    for (actor, delta) in core::take_pending() {
        let Some(&entity) = entities.actors.get(&actor) else {
            continue;
        };
        if let Ok((mut transform, mut global)) = transforms.get_mut(entity) {
            transform.translation.x += delta[0];
            transform.translation.y += delta[1];
            if mode == Mode::ThreeD {
                transform.translation.z += delta[2];
            }
            // The physics sync reads the global transform, which its own
            // propagation leaves stale for a root with a child collider.
            *global = GlobalTransform::from(*transform);
        }
    }
    announce_hits(&mut engine, &mut touching, time.timestep().as_secs_f32());
    for (actor, spec) in core::take_reshaped() {
        let Some(&capsule) = entities.capsules.get(&actor) else {
            continue;
        };
        let mut e = commands.entity(capsule);
        let transform = |tilt| Transform {
            translation: Vec3::from(spec.center),
            rotation: tilt,
            scale: Vec3::ONE,
        };
        match mode {
            Mode::ThreeD => {
                e.insert((
                    d3::capsule(&spec),
                    transform(tilt_3d(spec.up_unit(Mode::ThreeD))),
                ));
            }
            Mode::TwoD => {
                e.insert((
                    d2::capsule(&spec),
                    transform(tilt_2d(spec.up_unit(Mode::TwoD))),
                ));
            }
        }
        match mode {
            Mode::ThreeD => d3::set_enabled(&mut e, spec.enabled && spec.detect_collisions),
            Mode::TwoD => d2::set_enabled(&mut e, spec.enabled && spec.detect_collisions),
        }
    }
}

/// Tells the blocks what each move met. A fixed obstacle the controller met
/// and had not met on its last move is an Enter, one it keeps meeting a Stay
/// and one it no longer meets an Exit; bodies that move are left to the
/// contact lifecycle, which already hears them.
fn announce_hits(
    engine: &mut crate::engine::Engine,
    touching: &mut HashMap<String, HashSet<String>>,
    dt: f32,
) {
    use blockloom_core::physics::controller as core;
    use blockloom_core::physics::{ContactKind, ContactPhase};
    let moved = core::take_moved();
    let mut now: HashMap<String, HashMap<String, f32>> = HashMap::new();
    for (actor, hit) in core::take_hits() {
        if hit.body.is_none() {
            let speed = if dt > 0.0 { hit.move_length / dt } else { 0.0 };
            now.entry(actor)
                .or_default()
                .insert(hit.actor.clone(), speed);
        }
    }
    let fire = |engine: &mut crate::engine::Engine, actor: &str, with: &str, phase, speed| {
        engine.fire(blockloom_core::vm::Event::Collision {
            actor: actor.to_string(),
            with: with.to_string(),
            phase,
            kind: ContactKind::Collision,
            impulse: 0.0,
            speed,
        });
    };
    for actor in moved {
        let hit = now.remove(&actor).unwrap_or_default();
        let before = touching.remove(&actor).unwrap_or_default();
        for (with, speed) in &hit {
            let phase = if before.contains(with) {
                ContactPhase::Stay
            } else {
                ContactPhase::Enter
            };
            fire(engine, &actor, with, phase, *speed);
        }
        for with in before.iter().filter(|with| !hit.contains_key(*with)) {
            fire(engine, &actor, with, ContactPhase::Exit, 0.0);
        }
        if !hit.is_empty() {
            touching.insert(actor, hit.into_keys().collect());
        }
    }
}

pub mod d3 {
    pub(crate) mod portal;

    use super::*;
    use bevy_rapier3d::prelude as rp;
    use bevy_rapier3d::rapier::control::{
        CharacterAutostep, CharacterLength, KinematicCharacterController,
    };
    use bevy_rapier3d::rapier::math::Pose;
    use bevy_rapier3d::rapier::parry::shape::Capsule;

    pub fn capsule(spec: &CharacterControllerSpec) -> rp::Collider {
        rp::Collider::capsule_y(spec.half_segment(), spec.radius)
    }

    pub fn set_enabled(e: &mut EntityCommands, on: bool) {
        if on {
            e.remove::<rp::ColliderDisabled>();
        } else {
            e.insert(rp::ColliderDisabled);
        }
    }

    /// Gives every planned controller its kinematic body and capsule.
    pub fn install(
        commands: &mut Commands,
        plan: &blockloom_core::physics::PhysicsPlan,
        entities: &HashMap<String, Entity, impl std::hash::BuildHasher>,
    ) -> ControllerEntities {
        let mut out = ControllerEntities::default();
        for planned in &plan.controllers {
            let Some(&frame) = entities.get(&planned.actor) else {
                continue;
            };
            let spec = &planned.spec;
            if !planned.has_body {
                commands.entity(frame).insert((
                    rp::RigidBody::KinematicPositionBased,
                    // A sleeping kinematic body drops the move that would wake it.
                    rp::Sleeping::disabled(),
                    crate::physics_install::PoseSmoothing(
                        blockloom_core::physics::Interpolation::Interpolate,
                    ),
                ));
            }
            let groups = rp::Group::from_bits_retain(planned.memberships);
            let accepts = rp::Group::from_bits_retain(planned.accepts);
            let mut e = commands.spawn((
                ChildOf(frame),
                Transform {
                    translation: Vec3::from(spec.center),
                    rotation: tilt_3d(spec.up_unit(Mode::ThreeD)),
                    scale: Vec3::ONE,
                },
                capsule(spec),
                rp::ColliderScale::Absolute(Vec3::ONE),
                rp::ColliderMassProperties::Density(0.0),
                rp::CollisionGroups::new(groups, accepts),
                rp::SolverGroups::new(groups, accepts),
                rp::ActiveEvents::COLLISION_EVENTS,
                PlannedCollider {
                    id: capsule_id(&planned.actor),
                    actor: planned.actor.clone(),
                    body: Some(planned.actor.clone()),
                    filter: planned.filter,
                    trigger: false,
                    queryable: true,
                },
                ControllerCapsule,
            ));
            if !spec.enabled || !spec.detect_collisions {
                e.insert(rp::ColliderDisabled);
            }
            out.actors.insert(planned.actor.clone(), frame);
            out.capsules.insert(planned.actor.clone(), e.id());
        }
        out
    }

    #[derive(SystemParam)]
    pub struct Access3<'w, 's> {
        context: rp::ReadRapierContext<'w, 's>,
        doors: Option<Res<'w, crate::doorways3::Doorways3>>,
        document: Option<Res<'w, crate::engine::SceneDocument>>,
        solids: Query<
            'w,
            's,
            &'static rp::Collider,
            (Without<rp::ColliderDisabled>, Without<rp::Sensor>),
        >,
        pub(super) held: Option<Res<'w, crate::vr_player::HeldPairs>>,
        planets: Option<Res<'w, crate::planet::Planets>>,
        lookups: Lookups<'w, 's>,
        entities: Option<Res<'w, ControllerEntities>>,
        poses: Query<'w, 's, &'static Transform>,
        config: Query<'w, 's, &'static rp::RapierConfiguration>,
        time: Option<Res<'w, Time<Fixed>>>,
    }

    impl<'w, 's> Access3<'w, 's> {
        pub(super) fn service<'a>(
            &'a self,
            at: Option<Vec3>,
            predict: bool,
            tick: u64,
            support: Option<&'a portal::Anchor>,
        ) -> View3<'a, 'w, 's> {
            // The initial gravity effect runs after the first motor pass.
            let gravity =
                if tick == 0 && self.doors.as_ref().is_some_and(|d| d.has_continuous_pair()) {
                    self.document.as_ref().map(|doc| doc.world.gravity)
                } else {
                    None
                };
            View3 {
                world: self,
                at,
                predict,
                initial_gravity: gravity,
                support,
            }
        }
    }

    pub struct View3<'a, 'w, 's> {
        world: &'a Access3<'w, 's>,
        at: Option<Vec3>,
        predict: bool,
        initial_gravity: Option<[f32; 3]>,
        support: Option<&'a portal::Anchor>,
    }

    recover_player!(bevy_rapier3d, Vec3);

    /// Rapier's controller configured the way the spec asks.
    pub(super) fn configured(
        spec: &CharacterControllerSpec,
        up: Vec3,
    ) -> KinematicCharacterController {
        KinematicCharacterController {
            up,
            offset: CharacterLength::Absolute(spec.skin_width),
            slide: true,
            autostep: (spec.step_offset > 0.0).then_some(CharacterAutostep {
                max_height: CharacterLength::Absolute(spec.step_offset),
                min_width: CharacterLength::Absolute(spec.radius * 0.5),
                include_dynamic_bodies: true,
            }),
            max_slope_climb_angle: spec.slope_limit.to_radians(),
            // Unity never slides on its own: only a move pushes it down a slope.
            min_slope_slide_angle: std::f32::consts::FRAC_PI_2,
            snap_to_ground: None,
            normal_nudge_factor: 1.0e-4,
        }
    }

    /// A grazing capsule cast can nudge a walker up on a flat triangle.
    /// Only recover the skin distance on the same verified horizontal plane.
    fn level_step(
        queries: &bevy_rapier3d::rapier::pipeline::QueryPipeline<'_>,
        spec: &CharacterControllerSpec,
        pose: Pose,
        up: Vec3,
        moved: Vec3,
        hits: &[bevy_rapier3d::rapier::control::CharacterCollision],
    ) -> Option<Vec3> {
        use bevy_rapier3d::rapier::parry::query::Ray;
        let rise = moved.dot(up);
        let limit = spec.skin_width.min(spec.radius) * 0.5;
        if !(0.0002..=limit).contains(&rise) {
            return None;
        }
        let handle = hits.first()?.handle;
        if hits
            .iter()
            .any(|h| h.handle != handle || h.hit.normal1.dot(up) < 0.99)
        {
            return None;
        }
        let raw = queries.colliders.get(handle)?;
        if !queries.bodies.get(raw.parent()?)?.is_fixed() || raw.shape().as_trimesh().is_none() {
            return None;
        }
        let offset = spec.half_segment() + spec.radius + spec.skin_width;
        let height = |at| {
            let (id, hit) =
                queries.cast_ray_and_get_normal(&Ray::new(at, -up), offset + limit, true)?;
            (id == handle && (hit.normal - up).length_squared() < 1e-10)
                .then_some(hit.time_of_impact)
        };
        let from = height(pose.translation)?;
        if (from - offset).abs() > 0.001 {
            return None;
        }
        let to = height(pose.translation + moved)?;
        let excess = to - (offset + 1.0e-4);
        if !(0.0..=limit).contains(&excess) || (to - from - rise).abs() > 1.0e-5 {
            return None;
        }
        let resolved = moved - up * excess;
        let end = Pose::from_parts(pose.translation + resolved, pose.rotation);
        let padded = Capsule::new_y(spec.half_segment(), spec.radius + spec.skin_width);
        queries
            .intersect_shape(end, &padded)
            .next()
            .is_none()
            .then_some(resolved)
    }

    // Cloth receives the kinematic capsule in Rapier. It cannot carry the
    // player or stop a motor on a snapshot of its previous shape.
    fn controller_solid(
        shape: &bevy_rapier3d::rapier::geometry::Collider,
        bodies: &rp::RapierRigidBodySet,
    ) -> bool {
        shape.is_enabled()
            && !shape.is_sensor()
            && shape
                .parent()
                .is_none_or(|h| !bodies.bodies[h].is_soft_frame())
    }

    impl ControllerService for View3<'_, '_, '_> {
        fn step(&self, r: &StepRequest) -> Result<StepOutcome, String> {
            let world = self.world;
            let context = world
                .context
                .single()
                .map_err(|_| "the physics world is not built yet".to_string())?;
            let entity = world
                .entities
                .as_ref()
                .and_then(|e| e.actors.get(r.actor))
                .copied()
                .ok_or_else(|| "this actor's controller is not part of the world".to_string())?;
            let transform = world
                .poses
                .get(entity)
                .map_err(|_| "this actor has no transform".to_string())?;
            let spec = r.spec;
            let axis = Vec3::from(spec.up_unit(Mode::ThreeD));
            let up = self.exterior_up(r.actor).map(Vec3::from).unwrap_or(axis);
            let shape = Capsule::new_y(spec.half_segment(), spec.radius);
            let tilt = Quat::from_rotation_arc(Vec3::Y, axis);
            let centre = transform.rotation * Vec3::from(spec.center);
            let owner = self.at.unwrap_or(transform.translation);
            let start = owner + Vec3::from(r.pending) + centre;
            let mut flight = if let Some(doors) = &world.doors
                && r.flight.is_some()
                && spec.detect_collisions
            {
                portal::gravity::Path::plan(doors, owner, r, up, Pose::from_parts(centre, tilt))?
            } else {
                None
            };
            if let Some(path) = &mut flight
                && let Some(normal) = r.flight.and_then(|f| f.support_normal)
                && !path.supported(
                    self,
                    Pose::from_parts(start, tilt),
                    &shape,
                    normal.into(),
                    spec.skin_width,
                )
            {
                if path.requires_transfer() {
                    return Err(
                        "Support ends before the gravity turn: jump clear of the edge".into(),
                    );
                }
                flight = None;
            }
            let displacement =
                flight.map_or_else(|| Vec3::from(r.displacement), |path| path.displacement());
            let transit = portal::Transit::near(world, owner, start, displacement, spec);
            if transit.is_some_and(|t| !t.ready(r.actor, start, displacement, spec)) {
                return Err(
                    "Portal destination collision unavailable: load the receiving terrain".into(),
                );
            }
            if spec.detect_collisions
                && !streamed_collision_ready(r.actor, start, displacement, spec)
            {
                if transit.is_some() {
                    return Err(
                        "Portal source collision unavailable: load the approach terrain".into(),
                    );
                }
                return Ok(StepOutcome {
                    grounded: true,
                    ..StepOutcome::default()
                });
            }
            let controller = configured(spec, up);
            let dt = r.dt.max(1.0e-4);

            let mut filter = sweep_filter(r.actor);
            if let Some(held) = &world.held {
                filter.exclude_actors.extend(held.items(r.actor).cloned());
            }
            let lookups = &world.lookups;
            let predicate =
                |entity: Entity, raw: &bevy_rapier3d::rapier::geometry::Collider| -> bool {
                    controller_solid(raw, context.rigidbody_set)
                        && !lookups.proxies.contains(entity)
                        && {
                            let ident = lookups.ident(entity, false, raw.parent().is_some());
                            r.lift != Some(ident.actor.as_str())
                                && lookups.admits(&ident, true, &filter)
                        }
                };
            let query_filter = rp::QueryFilter::default().predicate(&predicate);
            context.with_query_pipeline(query_filter, |pipeline| {
                // The motor carries riders on moving bodies itself; a sweep that also read
                // body velocities would carry them twice, so it sees colliders only.
                let still = bevy_rapier3d::rapier::dynamics::RigidBodySet::new();
                let local = bevy_rapier3d::rapier::pipeline::QueryPipeline {
                    bodies: &still,
                    ..pipeline.query_pipeline
                };
                let index =
                    transit.map(|t| portal::Unfolded::new(t, start, &pipeline.query_pipeline));
                let queries = &index.as_ref().map_or(local, |index| index.view(local));
                if let Some(path) = flight
                    && let Some(result) = path.cast(
                        transit,
                        index.as_ref(),
                        &controller,
                        queries,
                        &shape,
                        centre,
                        tilt,
                        spec.skin_width,
                    )?
                {
                    return Ok(result);
                }
                let mut outcome = StepOutcome::default();
                let mut pose = Pose::from_parts(start, tilt);
                let mut recovered = Vec3::ZERO;
                if spec.overlap_recovery {
                    if self.predict
                        && spec.detect_collisions
                        && index.is_none()
                        && let Some(players) = &world.entities
                        && players.capsules.len() > 1
                    {
                        recovered = separate(
                            queries,
                            pose,
                            &shape,
                            spec.skin_width,
                            players,
                            context.colliders,
                        );
                        pose = Pose::from_parts(start + recovered, tilt);
                    }
                    let fix = controller.move_shape(dt, queries, &shape, &pose, Vec3::ZERO, |_| {});
                    recovered += fix.translation;
                    pose = Pose::from_parts(start + recovered, tilt);
                    outcome.grounded = fix.grounded;
                }
                let mut collisions = Vec::new();
                let mut times = Vec::new();
                if let Some((t, index)) = transit.zip(index.as_ref())
                    && t.motion.is_some()
                    && index.has_receiving_shapes()
                {
                    let movement = index.moving_cast(
                        t,
                        &controller,
                        queries,
                        pose,
                        &shape,
                        centre,
                        displacement,
                    )?;
                    outcome.effective = movement.delta.to_array();
                    outcome.grounded = movement.grounded;
                    outcome.surface_velocities = movement.velocities;
                    collisions = movement.hits;
                    times = movement.times;
                } else if displacement.length_squared() > 0.0 {
                    let mut hidden = Vec::new();
                    let moved = loop {
                        let visible = |id, _: &bevy_rapier3d::rapier::geometry::Collider| {
                            !hidden.contains(&id)
                        };
                        let mut filtered = *queries;
                        if !hidden.is_empty() {
                            filtered.filter = filtered.filter.predicate(&visible);
                        }
                        collisions.clear();
                        let step = controller.move_shape(
                            dt,
                            &filtered,
                            &shape,
                            &pose,
                            displacement,
                            |c| collisions.push(c),
                        );
                        let Some(index) = &index else { break step };
                        let visible = |c: &bevy_rapier3d::rapier::control::CharacterCollision| {
                            index.visible(
                                c.handle,
                                c.hit.witness1,
                                c.character_pos.translation - centre,
                            )
                        };
                        let Some(bad) = collisions.iter().find(|c| !visible(c)) else {
                            break step;
                        };
                        if hidden.len() == 4
                            || collisions
                                .iter()
                                .any(|c| c.handle == bad.handle && visible(c))
                        {
                            return Err(
                                "Ambiguous portal contact: separate the colliders at the opening"
                                    .into(),
                            );
                        }
                        hidden.push(bad.handle);
                    };
                    let mut effective = moved.translation;
                    if moved.grounded
                        && index.is_none()
                        && recovered == Vec3::ZERO
                        && displacement.dot(up) < 0.
                        && displacement.cross(up).length_squared() > 1e-10
                        && let Some(level) = level_step(
                            &pipeline.query_pipeline,
                            spec,
                            pose,
                            up,
                            effective,
                            &collisions,
                        )
                    {
                        effective = level;
                    }
                    outcome.effective = effective.to_array();
                    outcome.grounded = moved.grounded;
                } else if !spec.overlap_recovery {
                    let probe =
                        controller.move_shape(dt, queries, &shape, &pose, Vec3::ZERO, |_| {});
                    outcome.grounded = probe.grounded;
                }
                outcome.recovered = recovered.to_array();
                if let Some(t) = transit
                    && t.trace(
                        pose,
                        centre,
                        &shape,
                        self.gravity().into(),
                        &mut collisions,
                        &times,
                        &mut outcome,
                    )?
                {
                    let end =
                        Pose::from_parts(pose.translation + Vec3::from(outcome.effective), tilt);
                    outcome.grounded = controller
                        .move_shape(dt, queries, &shape, &end, Vec3::ZERO, |_| {})
                        .grounded;
                }
                for c in collisions {
                    let original = portal::original(index.as_ref(), c.handle);
                    let Some(hit_entity) = context.colliders.collider_entity(original) else {
                        continue;
                    };
                    let (sensor, carried) = context
                        .colliders
                        .colliders
                        .get(original)
                        .map_or((false, false), |raw| {
                            (raw.is_sensor(), raw.parent().is_some())
                        });
                    let ident = lookups.ident(hit_entity, sensor, carried);
                    let (point, normal) = (c.hit.witness1, c.hit.normal1);
                    outcome.hits.push(RawHit {
                        actor: ident.actor,
                        body: ident.body,
                        collider: ident.collider,
                        point: point.to_array(),
                        normal: normal.to_array(),
                        applied: c.translation_applied.to_array(),
                    });
                }
                Ok(outcome)
            })
        }

        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        fn ground_snap(&self, r: &StepRequest) -> blockloom_core::physics::controller::GroundSnap {
            use bevy_rapier3d::rapier::parry::query::{ShapeCastOptions, contact};
            use blockloom_core::physics::controller::GroundSnap;

            let world = self.world;
            let Some(&entity) = world
                .entities
                .as_ref()
                .and_then(|map| map.actors.get(r.actor))
            else {
                return GroundSnap::Unavailable;
            };
            let (Ok(transform), Ok(context)) = (world.poses.get(entity), world.context.single())
            else {
                return GroundSnap::Unavailable;
            };
            let spec = r.spec;
            let axis = Vec3::from(spec.up_unit(Mode::ThreeD));
            let up = self.exterior_up(r.actor).map(Vec3::from).unwrap_or(axis);
            let owner = self.at.unwrap_or(transform.translation);
            let centre = transform.rotation * Vec3::from(spec.center);
            let start = owner + Vec3::from(r.pending) + centre;
            let delta = Vec3::from(r.displacement);
            let transit = portal::Transit::near(world, owner, start, delta, spec).map(|t| t.at(1.));
            if !streamed_collision_ready(r.actor, start, delta, spec)
                || transit.is_some_and(|t| !t.ready(r.actor, start, delta, spec))
            {
                return GroundSnap::Unavailable;
            }
            let mut filter = sweep_filter(r.actor);
            if let Some(held) = &world.held {
                if transit.is_some() {
                    filter.exclude_actors.extend(held.items(r.actor).cloned());
                } else {
                    // A body never stands on its own feet.
                    filter.exclude_actors.extend(held.own(r.actor).cloned());
                }
            }
            let admits = |entity, raw: &bevy_rapier3d::rapier::geometry::Collider| {
                controller_solid(raw, context.rigidbody_set)
                    && (transit.is_none() || !world.lookups.proxies.contains(entity))
                    && world.lookups.admits(
                        &world.lookups.ident(entity, false, raw.parent().is_some()),
                        true,
                        &filter,
                    )
            };
            context.with_query_pipeline(rp::QueryFilter::default().predicate(&admits), |pipeline| {
                let shape = Capsule::new_y(spec.half_segment(), spec.radius);
                let tilt = Quat::from_rotation_arc(Vec3::Y, axis);
                let options = ShapeCastOptions {
                    target_distance: spec.skin_width,
                    max_time_of_impact: delta.length(),
                    stop_at_penetration: false,
                    ..Default::default()
                };
                let real = pipeline.query_pipeline;
                let index = transit.map(|t| portal::Unfolded::new(t, start, &real));
                let queries = index.as_ref().map_or(real, |index| index.view(real));
                let Some((handle, hit)) =
                    queries.cast_shape(&Pose::from_parts(start, tilt), -up, &shape, options)
                else {
                    return GroundSnap::NoFloor;
                };
                // Resolve the same generational handle at the final capsule pose.
                let Some(collider) = queries.colliders.get(handle) else {
                    return GroundSnap::Unavailable;
                };
                let original = portal::original(index.as_ref(), handle);
                let Some(entity) = context.colliders.collider_entity(original) else {
                    return GroundSnap::Unavailable;
                };
                let distance = hit.time_of_impact;
                if let Some(t) = transit {
                    let actual = -up * distance;
                    if t.limit(
                        start,
                        actual,
                        centre,
                        &shape,
                        tilt,
                        self.gravity().into(),
                        [1., 1.],
                    ) != Ok(actual)
                    {
                        return GroundSnap::Unavailable;
                    }
                }
                let end = Pose::from_parts(start - up * distance, tilt);
                if index
                    .as_ref()
                    .is_some_and(|i| !i.visible(handle, hit.witness1, end.translation - centre))
                {
                    return GroundSnap::NoFloor;
                }
                let tolerance = 1e-4;
                let Ok(Some(floor)) = contact(
                    collider.position(),
                    collider.shape(),
                    &end,
                    &shape,
                    spec.skin_width + tolerance,
                ) else {
                    return GroundSnap::NoFloor;
                };
                if !floor.dist.is_finite()
                    || floor.dist < -tolerance
                    || floor.dist > spec.skin_width + tolerance
                {
                    return GroundSnap::NoFloor;
                }
                let owner = world
                    .lookups
                    .ident(entity, false, real.colliders[original].parent().is_some())
                    .actor;
                GroundSnap::Floor {
                    distance,
                    actor: (!owner.is_empty()).then_some(owner),
                    normal: floor.normal1.to_array(),
                }
            })
        }

        fn exterior_up(&self, actor: &str) -> Option<[f32; 3]> {
            let doors = self.world.doors.as_deref()?;
            if !doors.has_continuous_pair() {
                return None;
            }
            let entity = self.world.entities.as_ref()?.actors.get(actor)?;
            let position = self
                .at
                .unwrap_or(self.world.poses.get(*entity).ok()?.translation);
            let gravity = Vec3::from(self.gravity());
            if doors.continuous(position).is_none()
                && blockloom_core::physics::controller::has_mapped_up(actor)
            {
                return (-gravity).try_normalize().map(|up| up.to_array());
            }
            Some(portal::gravity::up(doors, position, gravity)?.to_array())
        }

        fn field(&self, actor: &str) -> Option<blockloom_core::physics::controller::Field> {
            use blockloom_core::physics::controller::{Field, pending_of};
            use blockloom_core::planet::kernel::gravity::Fall;
            let planets = self.world.planets.as_deref()?;
            let entity = self.world.entities.as_ref()?.actors.get(actor)?;
            let at = self
                .at
                .unwrap_or(self.world.poses.get(*entity).ok()?.translation);
            let at = at + Vec3::from(pending_of(actor).unwrap_or_default());
            Some(match planets.fall(at)? {
                Fall::Pulled(g) => Field::Pull(g.as_vec3().to_array()),
                Fall::Free(_) => Field::Pull([0.0; 3]),
                Fall::Unknown => Field::Unknown,
            })
        }

        fn gravity(&self) -> [f32; 3] {
            if let Some(initial) = self.initial_gravity {
                return initial;
            }
            self.world
                .config
                .single()
                .map_or([0.0, -9.81, 0.0], |config| config.gravity.to_array())
        }

        fn timestep(&self) -> f32 {
            self.world
                .time
                .as_ref()
                .map_or(1.0 / 60.0, |time| time.timestep().as_secs_f32())
        }

        fn mode(&self) -> Mode {
            Mode::ThreeD
        }
    }
}

pub mod d2 {
    use super::*;
    use bevy_rapier2d::prelude as rp;
    use bevy_rapier2d::rapier::control::{
        CharacterAutostep, CharacterLength, KinematicCharacterController,
    };
    use bevy_rapier2d::rapier::math::Pose;
    use bevy_rapier2d::rapier::parry::shape::Capsule;

    pub fn capsule(spec: &CharacterControllerSpec) -> rp::Collider {
        rp::Collider::capsule_y(spec.half_segment(), spec.radius)
    }

    pub fn set_enabled(e: &mut EntityCommands, on: bool) {
        if on {
            e.remove::<rp::ColliderDisabled>();
        } else {
            e.insert(rp::ColliderDisabled);
        }
    }

    /// Gives every planned controller its kinematic body and capsule.
    pub fn install(
        commands: &mut Commands,
        plan: &blockloom_core::physics::PhysicsPlan,
        entities: &HashMap<String, Entity, impl std::hash::BuildHasher>,
    ) -> ControllerEntities {
        let mut out = ControllerEntities::default();
        for planned in &plan.controllers {
            let Some(&frame) = entities.get(&planned.actor) else {
                continue;
            };
            let spec = &planned.spec;
            if !planned.has_body {
                commands.entity(frame).insert((
                    rp::RigidBody::KinematicPositionBased,
                    // A sleeping kinematic body drops the move that would wake it.
                    rp::Sleeping::disabled(),
                    crate::physics_install::PoseSmoothing(
                        blockloom_core::physics::Interpolation::Interpolate,
                    ),
                ));
            }
            let groups = rp::Group::from_bits_retain(planned.memberships);
            let accepts = rp::Group::from_bits_retain(planned.accepts);
            let mut e = commands.spawn((
                ChildOf(frame),
                Transform {
                    translation: Vec3::from(spec.center),
                    rotation: tilt_2d(spec.up_unit(Mode::TwoD)),
                    scale: Vec3::ONE,
                },
                capsule(spec),
                rp::ColliderScale::Absolute(Vec2::ONE),
                rp::ColliderMassProperties::Density(0.0),
                rp::CollisionGroups::new(groups, accepts),
                rp::SolverGroups::new(groups, accepts),
                rp::ActiveEvents::COLLISION_EVENTS,
                PlannedCollider {
                    id: capsule_id(&planned.actor),
                    actor: planned.actor.clone(),
                    body: Some(planned.actor.clone()),
                    filter: planned.filter,
                    trigger: false,
                    queryable: true,
                },
                ControllerCapsule,
            ));
            if !spec.enabled || !spec.detect_collisions {
                e.insert(rp::ColliderDisabled);
            }
            out.actors.insert(planned.actor.clone(), frame);
            out.capsules.insert(planned.actor.clone(), e.id());
        }
        out
    }

    #[derive(SystemParam)]
    pub struct Access2<'w, 's> {
        context: rp::ReadRapierContext<'w, 's>,
        lookups: Lookups<'w, 's>,
        entities: Option<Res<'w, ControllerEntities>>,
        poses: Query<'w, 's, &'static Transform>,
        config: Query<'w, 's, &'static rp::RapierConfiguration>,
        time: Option<Res<'w, Time<Fixed>>>,
    }

    impl Access2<'_, '_> {
        pub(super) fn service(&self, at: Option<Vec3>, predict: bool) -> View2<'_, '_, '_> {
            View2(self, at, predict)
        }
    }

    pub struct View2<'a, 'w, 's>(&'a Access2<'w, 's>, Option<Vec3>, bool);

    recover_player!(bevy_rapier2d, Vec2);

    fn planar(v: [f32; 3]) -> Vec2 {
        Vec2::new(v[0], v[1])
    }

    fn lift(v: Vec2) -> [f32; 3] {
        [v.x, v.y, 0.0]
    }

    pub(super) fn configured(
        spec: &CharacterControllerSpec,
        up: Vec2,
    ) -> KinematicCharacterController {
        KinematicCharacterController {
            up,
            offset: CharacterLength::Absolute(spec.skin_width),
            slide: true,
            autostep: (spec.step_offset > 0.0).then_some(CharacterAutostep {
                max_height: CharacterLength::Absolute(spec.step_offset),
                min_width: CharacterLength::Absolute(spec.radius * 0.5),
                include_dynamic_bodies: true,
            }),
            max_slope_climb_angle: spec.slope_limit.to_radians(),
            min_slope_slide_angle: std::f32::consts::FRAC_PI_2,
            snap_to_ground: None,
            normal_nudge_factor: 1.0e-4,
        }
    }

    impl ControllerService for View2<'_, '_, '_> {
        fn step(&self, r: &StepRequest) -> Result<StepOutcome, String> {
            let world = self.0;
            let context = world
                .context
                .single()
                .map_err(|_| "the physics world is not built yet".to_string())?;
            let entity = world
                .entities
                .as_ref()
                .and_then(|e| e.actors.get(r.actor))
                .copied()
                .ok_or_else(|| "this actor's controller is not part of the world".to_string())?;
            let transform = world
                .poses
                .get(entity)
                .map_err(|_| "this actor has no transform".to_string())?;
            let spec = r.spec;
            let up = planar(spec.up_unit(Mode::TwoD));
            let shape = Capsule::new_y(spec.half_segment(), spec.radius);
            let angle = (-up.x).atan2(up.y);
            let turn = transform.rotation * Vec3::from(spec.center);
            let start = self.1.unwrap_or(transform.translation).truncate()
                + planar(r.pending)
                + turn.truncate();
            let mut controller = configured(spec, up);
            if self.gravity() == [0.0; 3] {
                // Seen from above everything is a wall. In pixels the usual
                // nudge is lost to rounding, and one it grazes would hold it.
                controller.normal_nudge_factor = (spec.skin_width * 0.05).max(1.0e-4);
            }
            let dt = r.dt.max(1.0e-4);

            let filter = sweep_filter(r.actor);
            let lookups = &world.lookups;
            let predicate = |entity: Entity,
                             raw: &bevy_rapier2d::rapier::geometry::Collider|
             -> bool {
                raw.is_enabled() && !raw.is_sensor() && !lookups.proxies.contains(entity) && {
                    let ident = lookups.ident(entity, false, raw.parent().is_some());
                    r.lift != Some(ident.actor.as_str()) && lookups.admits(&ident, true, &filter)
                }
            };
            let query_filter = rp::QueryFilter::default().predicate(&predicate);
            Ok(context.with_query_pipeline(query_filter, |pipeline| {
                // The motor carries riders on moving bodies itself; a sweep that also read
                // body velocities would carry them twice, so it sees colliders only.
                let still = bevy_rapier2d::rapier::dynamics::RigidBodySet::new();
                let queries = &bevy_rapier2d::rapier::pipeline::QueryPipeline {
                    bodies: &still,
                    ..pipeline.query_pipeline
                };
                let mut outcome = StepOutcome::default();
                let mut pose = Pose::new(start, angle);
                let mut recovered = Vec2::ZERO;
                if spec.overlap_recovery {
                    if self.2
                        && spec.detect_collisions
                        && let Some(players) = &world.entities
                        && players.capsules.len() > 1
                    {
                        recovered = separate(
                            queries,
                            pose,
                            &shape,
                            spec.skin_width,
                            players,
                            context.colliders,
                        );
                        pose = Pose::new(start + recovered, angle);
                    }
                    let fix = controller.move_shape(dt, queries, &shape, &pose, Vec2::ZERO, |_| {});
                    recovered += fix.translation;
                    pose = Pose::new(start + recovered, angle);
                    outcome.grounded = fix.grounded;
                }
                let displacement = planar(r.displacement);
                let mut collisions = Vec::new();
                if displacement.length_squared() > 0.0 {
                    let moved =
                        controller.move_shape(dt, queries, &shape, &pose, displacement, |c| {
                            collisions.push(c)
                        });
                    outcome.effective = lift(moved.translation);
                    outcome.grounded = moved.grounded;
                } else if !spec.overlap_recovery {
                    let probe =
                        controller.move_shape(dt, queries, &shape, &pose, Vec2::ZERO, |_| {});
                    outcome.grounded = probe.grounded;
                }
                outcome.recovered = lift(recovered);
                for c in collisions {
                    let Some(hit_entity) = context.colliders.collider_entity(c.handle) else {
                        continue;
                    };
                    let (sensor, carried) = context
                        .colliders
                        .colliders
                        .get(c.handle)
                        .map_or((false, false), |raw| {
                            (raw.is_sensor(), raw.parent().is_some())
                        });
                    let ident = lookups.ident(hit_entity, sensor, carried);
                    let (point, normal) = (c.hit.witness1, c.hit.normal1);
                    outcome.hits.push(RawHit {
                        actor: ident.actor,
                        body: ident.body,
                        collider: ident.collider,
                        point: lift(point),
                        normal: lift(normal),
                        applied: lift(c.translation_applied),
                    });
                }
                outcome
            }))
        }

        fn gravity(&self) -> [f32; 3] {
            self.0
                .config
                .single()
                .map_or([0.0, -981.0, 0.0], |config| lift(config.gravity))
        }

        fn timestep(&self) -> f32 {
            self.0
                .time
                .as_ref()
                .map_or(1.0 / 60.0, |time| time.timestep().as_secs_f32())
        }

        fn mode(&self) -> Mode {
            Mode::TwoD
        }
    }
}

#[cfg(test)]
mod streaming_safety_tests {
    use super::*;
    use blockloom_core::{sense, value::Evaluated};

    #[test]
    fn guard_checks_the_entire_capsule_sweep_and_fails_closed() {
        sense::set_plugin_reader(Some(Box::new(|plugin, block, args| {
            assert_eq!(plugin, "com.blockworked.voxel");
            assert_eq!(block, "collision_ready");
            assert_eq!(args[0], Evaluated::Text("player".into()));
            let numbers: Vec<_> = args[1..]
                .iter()
                .map(|v| match v {
                    Evaluated::Number(n) => *n,
                    _ => panic!("expected coordinate"),
                })
                .collect();
            assert!(numbers[0] < 30.0 && numbers[3] > 34.0);
            assert!(numbers[1] < 9.0 && numbers[4] > 12.0);
            Ok(Evaluated::Bool(false))
        })));
        let spec = CharacterControllerSpec::default();
        assert!(!streamed_collision_ready(
            "player",
            Vec3::new(30.0, 12.0, 4.0),
            Vec3::new(4.0, -3.0, 0.0),
            &spec
        ));
        sense::set_plugin_reader(Some(Box::new(|_, _, _| {
            Err("portable module trapped".into())
        })));
        assert!(!streamed_collision_ready(
            "player",
            Vec3::ZERO,
            Vec3::ZERO,
            &spec
        ));
        sense::set_plugin_reader(None);
        assert!(streamed_collision_ready(
            "player",
            Vec3::ZERO,
            Vec3::ZERO,
            &spec
        ));
    }
}
