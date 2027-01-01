//! Authoritative physics queries over the Rapier world the simulation runs.
//!
//! The service borrows the physics context for one system and is installed with
//! [`blockloom_core::physics::query::with_service`], so a block, a reporter, a
//! script or compiled logic asks the same world with the same shapes, layer
//! matrix and trigger rules a contact would use. Identity (actor, body,
//! collider id) comes from [`PlannedCollider`]; a legacy collider with none
//! reports its actor and a `<actor>#body` id.

use crate::engine::ActorId;
use crate::physics_install::{PhysicsLayers, PlannedCollider};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use blockloom_core::physics::query::{
    QueryFilter, QueryHit, QueryOutcome, QueryRequest, QueryService, QueryShape,
};
use blockloom_core::physics::{ColliderFilter, ColliderId, layer_bit, pair_collides};

/// Who a collider entity is, as far as queries are concerned.
pub(crate) struct Ident {
    pub(crate) actor: String,
    pub(crate) body: Option<String>,
    pub(crate) collider: ColliderId,
    pub(crate) trigger: bool,
    pub(crate) filter: Option<ColliderFilter>,
}

/// What every dimension looks collider entities up with.
#[derive(SystemParam)]
pub struct Lookups<'w, 's> {
    pub(crate) proxies: Query<'w, 's, &'static crate::doorways::DoorProxy>,
    planned: Query<'w, 's, &'static PlannedCollider>,
    actors: Query<'w, 's, &'static ActorId>,
    parents: Query<'w, 's, &'static ChildOf>,
    plugin_bodies: Query<'w, 's, &'static crate::plugin_meshes::PluginBody>,
    layers: Option<Res<'w, PhysicsLayers>>,
}

impl Lookups<'_, '_> {
    pub(crate) fn ident(&self, entity: Entity, sensor: bool, carried: bool) -> Ident {
        if let Ok(planned) = self.planned.get(entity) {
            return Ident {
                actor: planned.actor.clone(),
                body: planned.body.clone(),
                collider: planned.id.clone(),
                trigger: planned.trigger || sensor,
                filter: Some(planned.filter),
            };
        }
        // A plugin's moving deck: riders name it as their support.
        if let Ok(body) = self.plugin_bodies.get(entity) {
            return Ident {
                collider: ColliderId::from(format!("{}#body", body.0).as_str()),
                body: Some(body.0.clone()),
                actor: body.0.clone(),
                trigger: sensor,
                filter: None,
            };
        }
        // Not installed from a plan: the nearest actor above it owns it.
        let mut at = entity;
        let owner = loop {
            if let Ok(id) = self.actors.get(at) {
                break id.0.clone();
            }
            match self.parents.get(at) {
                Ok(parent) => at = parent.parent(),
                Err(_) => break String::new(),
            }
        };
        Ident {
            collider: ColliderId::from(format!("{owner}#body").as_str()),
            body: (carried && !owner.is_empty()).then(|| owner.clone()),
            actor: owner,
            trigger: sensor,
            filter: None,
        }
    }

    /// The asker's own filter: its first collider's, or the default layer's.
    fn asker(&self, filter: &QueryFilter) -> Option<ColliderFilter> {
        Some(self.filter_of(filter.as_actor.as_ref()?))
    }

    pub(crate) fn filter_of(&self, actor: &str) -> ColliderFilter {
        self.layers
            .as_ref()
            .and_then(|layers| layers.askers.get(actor).copied())
            .unwrap_or(ColliderFilter {
                layer: 1,
                overrides: Default::default(),
                legacy_mask: None,
            })
    }

    /// Which layers meet, once a world is built.
    pub(crate) fn settings(&self) -> Option<&blockloom_core::physics::LayerSettings> {
        self.layers.as_ref().map(|layers| &layers.settings)
    }

    /// Whether `filter` lets a collider be found.
    pub(crate) fn admits(&self, ident: &Ident, queryable: bool, filter: &QueryFilter) -> bool {
        if !queryable
            || (ident.trigger && !filter.triggers.includes_triggers())
            || filter.exclude_colliders.contains(&ident.collider)
        {
            return false;
        }
        let named =
            |actor: &String| ident.actor == *actor || ident.body.as_deref() == Some(actor.as_str());
        if filter.as_actor.as_ref().is_some_and(named) || filter.exclude_actors.iter().any(named) {
            return false;
        }
        let layer = ident.filter.map_or(1, |f| f.layer);
        if filter.layers & layer_bit(layer) == 0 {
            return false;
        }
        match (self.asker(filter), ident.filter, self.layers.as_ref()) {
            (Some(asker), Some(target), Some(layers)) => match layers.mode {
                Some(mode) => pair_collides(&asker, &target, &layers.settings, mode),
                None => true,
            },
            _ => true,
        }
    }
}

/// Read-only physics query access without the controller service's transform
/// query, so a system may also hold a mutable transform query for its actors.
#[derive(SystemParam)]
pub struct PhysicsAccess<'w, 's> {
    two: d2::World2<'w, 's>,
    three: d3::World3<'w, 's>,
    layers: Option<Res<'w, PhysicsLayers>>,
}

impl PhysicsAccess<'_, '_> {
    /// Runs `f` with authoritative physics queries for the world as it stood
    /// after `tick`.
    pub fn scope<R>(&self, tick: u64, f: impl FnOnce() -> R) -> R {
        use blockloom_core::physics::query::with_service;
        use blockloom_core::scene::Mode;
        match self.layers.as_ref().and_then(|layers| layers.mode) {
            Some(Mode::TwoD) => with_service(&self.two.service(), tick, f),
            Some(Mode::ThreeD) => with_service(&self.three.service(), tick, f),
            _ => f(),
        }
    }
}

/// Both dimensions' query access in one system parameter, so a system that
/// runs blocks, scripts or plugin hooks can open a query scope without being
/// generic over the live dimension.
#[derive(SystemParam)]
pub struct QueryAccess<'w, 's> {
    two: d2::World2<'w, 's>,
    three: d3::World3<'w, 's>,
    layers: Option<Res<'w, PhysicsLayers>>,
    controllers: crate::controller::ControllerAccess<'w, 's>,
}

impl QueryAccess<'_, '_> {
    // A third-person boom meets the displayed aperture and the same Rapier colliders.
    pub(crate) fn camera_scope<R>(
        &self,
        tick: u64,
        rooms: Option<&crate::doorways3::RoomLinks>,
        f: impl FnOnce() -> R,
    ) -> R {
        if let Some(rooms) = rooms
            && self.layers.as_ref().and_then(|l| l.mode)
                == Some(blockloom_core::scene::Mode::ThreeD)
        {
            let view = self.three.camera(rooms);
            blockloom_core::physics::query::with_service(&view, tick, f)
        } else {
            self.scope(tick, f)
        }
    }

    /// Runs `f` with queries answering for the world as it stood after `tick`.
    /// With no physics world built (a project that has not started) queries
    /// report that instead of an empty world.
    pub fn scope<R>(&self, tick: u64, f: impl FnOnce() -> R) -> R {
        use blockloom_core::physics::query::with_service;
        use blockloom_core::scene::Mode;
        match self.layers.as_ref().and_then(|layers| layers.mode) {
            Some(Mode::TwoD) => with_service(&self.two.service(), tick, || {
                self.controllers.scope(tick, f)
            }),
            Some(Mode::ThreeD) => with_service(&self.three.service(), tick, || {
                self.controllers.scope(tick, f)
            }),
            None => f(),
        }
    }
}

/// Splits a segment into its unit direction and length; `None` when it is a
/// point.
fn segment(from: [f32; 3], to: [f32; 3]) -> Option<([f32; 3], f32)> {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    (length > 1e-6).then(|| ([d[0] / length, d[1] / length, d[2] / length], length))
}

pub mod d3 {
    use super::*;
    use bevy_rapier3d::prelude as rp;
    use bevy_rapier3d::rapier::math::Pose;
    use bevy_rapier3d::rapier::parry::bounding_volume::Aabb;
    use bevy_rapier3d::rapier::parry::query::{self, ShapeCastOptions};
    use bevy_rapier3d::rapier::parry::shape::{Ball, Capsule, Cuboid, Shape};

    /// The 3D world's query access, as a system parameter.
    #[derive(SystemParam)]
    pub struct World3<'w, 's> {
        charts: Query<'w, 's, &'static crate::cloth::Chart>,
        doors: Option<Res<'w, crate::doorways3::Doorways3>>,
        context: rp::ReadRapierContext<'w, 's>,
        lookups: Lookups<'w, 's>,
        planets: Option<Res<'w, crate::planet::Planets>>,
    }

    impl<'w, 's> World3<'w, 's> {
        pub fn service(&self) -> View3<'_, 'w, 's> {
            View3 {
                world: self,
                doors: self.doors.as_deref().and_then(|d| d.query_links()),
            }
        }

        pub(super) fn camera<'a>(
            &'a self,
            rooms: &'a crate::doorways3::RoomLinks,
        ) -> View3<'a, 'w, 's> {
            View3 {
                world: self,
                doors: Some(rooms),
            }
        }
    }

    pub struct View3<'a, 'w, 's> {
        world: &'a World3<'w, 's>,
        doors: Option<&'a crate::doorways3::RoomLinks>,
    }

    fn vec(v: [f32; 3]) -> Vec3 {
        Vec3::from(v)
    }

    fn quat(q: [f32; 4]) -> Quat {
        let q = Quat::from_array(q);
        if q.is_finite() && q.length_squared() > 1e-12 {
            q.normalize()
        } else {
            Quat::IDENTITY
        }
    }

    enum Cast {
        Ball(Ball),
        Box(Cuboid),
        Capsule(Capsule),
    }

    impl Cast {
        fn shape(&self) -> &dyn Shape {
            match self {
                Self::Ball(s) => s,
                Self::Box(s) => s,
                Self::Capsule(s) => s,
            }
        }
    }

    fn shape_of(shape: &QueryShape) -> (Cast, Quat) {
        match shape {
            QueryShape::Ball { radius } => (Cast::Ball(Ball::new(*radius)), Quat::IDENTITY),
            QueryShape::Box { half, rotation } => {
                (Cast::Box(Cuboid::new(vec(*half))), quat(*rotation))
            }
            QueryShape::Capsule {
                radius,
                half_height,
                rotation,
            } => (
                Cast::Capsule(Capsule::new_y(*half_height, *radius)),
                quat(*rotation),
            ),
        }
    }

    impl QueryService for View3<'_, '_, '_> {
        fn run(&self, request: &QueryRequest, filter: &QueryFilter, limit: usize) -> QueryOutcome {
            let near = self.query(request, filter, limit, false);
            self.far_ground(request, filter, limit, near)
        }

        fn acoustic(
            &self,
            request: &QueryRequest,
            filter: &QueryFilter,
            limit: usize,
        ) -> QueryOutcome {
            self.query(request, filter, limit, true)
        }
    }

    impl View3<'_, '_, '_> {
        /// Adds a planet's ground where nobody stands near enough for it to
        /// be in the physics world: a long shot ends on a mountain all the
        /// same.
        fn far_ground(
            &self,
            request: &QueryRequest,
            filter: &QueryFilter,
            limit: usize,
            near: QueryOutcome,
        ) -> QueryOutcome {
            let QueryRequest::Ray { from, to, all } = request else {
                return near;
            };
            let mut near = near;
            // Two pieces of ground share their edge, and a shot right along
            // it meets the one ground there once.
            let pieces = |h: &QueryHit| {
                let id = h.collider.to_string();
                id.strip_prefix(&h.actor)
                    .is_some_and(|rest| rest.starts_with('#'))
            };
            near.hits.dedup_by(|b, a| {
                a.actor == b.actor
                    && (a.distance - b.distance).abs() < 1e-3
                    && a.collider != b.collider
                    && pieces(a)
                    && pieces(b)
            });
            let Some(planets) = (self.world.planets.as_ref()).filter(|p| !p.all.is_empty()) else {
                return near;
            };
            let Some((way, length)) = segment(*from, *to).filter(|_| near.error.is_none()) else {
                return near;
            };
            let Some((live, hit)) = planets.cast(vec(*from), vec(way), f64::from(length)) else {
                return near;
            };
            let distance = hit.far as f32;
            // The piece of it that is there has the better answer.
            let known = |h: &QueryHit| h.actor == live.actor || !*all && h.distance <= distance;
            if near.hits.iter().any(known) {
                return near;
            }
            let ident = Ident {
                actor: live.actor.clone(),
                body: None,
                collider: ColliderId::from(format!("{}#far", live.actor).as_str()),
                trigger: false,
                filter: Some(crate::planet::solid::filter()),
            };
            if !self.world.lookups.admits(&ident, true, filter) {
                return near;
            }
            let mut hits = if *all { near.hits } else { Vec::new() };
            let point = live.scene(hit.at);
            let normal = live.frame.turn * live.ground.normal_at(hit.at);
            hits.push(QueryHit {
                actor: ident.actor,
                body: None,
                collider: ident.collider,
                subshape: 0,
                point: point.to_array(),
                normal: normal.as_vec3().to_array(),
                distance,
                fraction: distance / length,
                started_inside: distance <= 1e-6,
                trigger: false,
            });
            QueryOutcome::finish(hits, limit)
        }

        fn query(
            &self,
            request: &QueryRequest,
            filter: &QueryFilter,
            limit: usize,
            scenery: bool,
        ) -> QueryOutcome {
            let world = self.world;
            let Ok(context) = world.context.single() else {
                return QueryOutcome::failed("the physics world is not built yet");
            };
            let lookups = &world.lookups;
            let doors = self.doors;
            let origin = match request {
                QueryRequest::Ray { from, .. } | QueryRequest::Cast { from, .. } => vec(*from),
                QueryRequest::Overlap { at, .. } => vec(*at),
                QueryRequest::Closest { point, .. } => vec(*point),
            };
            let predicate =
                |entity: Entity, raw: &bevy_rapier3d::rapier::geometry::Collider| -> bool {
                    if let Some(doors) = doors
                        && let Ok(chart) = world.charts.get(entity)
                        && doors.behind_chart(origin, chart.side)
                    {
                        return false;
                    }
                    if let Some(doors) = doors
                        && let Some(parent) = raw.parent()
                        && context.rigidbody_set.bodies[parent].is_dynamic()
                        && !context.rigidbody_set.bodies[parent].is_soft_frame()
                        && doors.behind_wall(
                            origin,
                            context.rigidbody_set.bodies[parent].translation(),
                            raw,
                        )
                    {
                        return false;
                    }
                    raw.is_enabled() && !lookups.proxies.contains(entity) && {
                        let ident = lookups.ident(entity, raw.is_sensor(), raw.parent().is_some());
                        let queryable = lookups
                            .planned
                            .get(entity)
                            .map_or(true, |planned| planned.queryable);
                        lookups.admits(&ident, queryable, filter)
                    }
                };
            let query_filter = if scenery {
                rp::QueryFilter::only_fixed()
            } else {
                rp::QueryFilter::default()
            }
            .predicate(&predicate);
            let hit_of = |entity: Entity,
                          sensor: bool,
                          carried: bool,
                          subshape: u32,
                          point: Vec3,
                          normal: Vec3,
                          distance: f32,
                          length: f32,
                          inside: bool| {
                let ident = lookups.ident(entity, sensor, carried);
                QueryHit {
                    actor: ident.actor,
                    body: if scenery { None } else { ident.body },
                    collider: ident.collider,
                    subshape,
                    point: point.to_array(),
                    normal: normal.to_array(),
                    distance,
                    fraction: if length > 0.0 { distance / length } else { 0.0 },
                    started_inside: inside,
                    trigger: ident.trigger,
                }
            };
            let collider_flags = |entity: Entity| -> (bool, bool) {
                context
                    .colliders
                    .entity2collider()
                    .get(&entity)
                    .and_then(|handle| context.colliders.colliders.get(*handle))
                    .map_or((false, false), |c| (c.is_sensor(), c.parent().is_some()))
            };
            let overlap = |pipeline: &rp::RapierQueryPipeline, cast: &Cast, rotation| {
                let pose = Pose::from_parts(origin, rotation);
                let mut hits: Vec<_> = pipeline
                    .query_pipeline
                    .intersect_shape(pose, cast.shape())
                    .filter(|(_, c)| doors.is_none_or(|d| d.local_projection(origin, c)))
                    .map(|(handle, c)| {
                        hit_of(
                            pipeline.collider_entity(handle),
                            c.is_sensor(),
                            c.parent().is_some(),
                            0,
                            c.translation(),
                            Vec3::ZERO,
                            0.,
                            0.,
                            true,
                        )
                    })
                    .collect();
                if let Some(doors) = doors {
                    let bounds = cast.shape().compute_aabb(&pose);
                    doors.across(pipeline, origin, bounds, true, |e, c, at, visible| {
                        let nearest = c.shape().project_point(&at, origin, true);
                        if visible(nearest.point, origin)
                            && query::intersection_test(&pose, cast.shape(), &at, c.shape())
                                .is_ok_and(|test| test.intersecting)
                        {
                            let mapped = hit_of(
                                e,
                                c.is_sensor(),
                                c.parent().is_some(),
                                nearest.subshape,
                                nearest.point,
                                Vec3::ZERO,
                                0.,
                                0.,
                                true,
                            );
                            if !hits.iter().any(|hit| hit.collider == mapped.collider) {
                                hits.push(mapped);
                            }
                        }
                    });
                }
                QueryOutcome::finish(hits, limit)
            };
            context.with_query_pipeline(query_filter, |pipeline| match request {
                QueryRequest::Ray { from, to, all } => {
                    let Some((dir, length)) = segment(*from, *to) else {
                        let mut hits: Vec<_> = pipeline
                            .intersect_point(origin)
                            .map(|(entity, collider)| {
                                hit_of(
                                    entity,
                                    collider.is_sensor(),
                                    collider.parent().is_some(),
                                    0,
                                    origin,
                                    Vec3::ZERO,
                                    0.0,
                                    0.0,
                                    true,
                                )
                            })
                            .collect();
                        if let Some(doors) = doors {
                            let bounds = Aabb::from_half_extents(origin, Vec3::ZERO);
                            doors.across(&pipeline, origin, bounds, false, |e, c, at, visible| {
                                if visible(origin, origin) && c.shape().contains_point(&at, origin)
                                {
                                    hits.push(hit_of(
                                        e,
                                        c.is_sensor(),
                                        true,
                                        0,
                                        origin,
                                        Vec3::ZERO,
                                        0.,
                                        0.,
                                        true,
                                    ));
                                }
                            });
                        }
                        return QueryOutcome::finish(hits, limit);
                    };
                    let (mut origin, mut dir, mut start) = (origin, vec(dir), 0.0);
                    let mut hits = Vec::new();
                    const MAX: usize = blockloom_core::physics::doorway::MAX_CROSSINGS;
                    for crossing in 0..=MAX {
                        let left = length - start;
                        // Even the final leg stops at the next opening, hiding the wall beyond.
                        let exit = doors.and_then(|doors| doors.exit(origin, dir, left));
                        let reach = exit.map_or(left, |(distance, _)| distance);
                        let make = |entity, (sensor, carried), hit: rp::RayIntersection| {
                            let distance = start + hit.time_of_impact;
                            let normal = if hit.time_of_impact <= 1e-6
                                || hit.normal.length_squared() < 1e-12
                            {
                                -dir
                            } else {
                                hit.normal
                            };
                            hit_of(
                                entity,
                                sensor,
                                carried,
                                hit.subshape,
                                hit.point,
                                normal,
                                distance,
                                length,
                                distance <= 1e-6,
                            )
                        };
                        if let Some(doors) = doors {
                            doors.overhangs(
                                &context,
                                &pipeline,
                                origin,
                                dir,
                                reach,
                                |e, sensor, hit| {
                                    hits.push(make(e, (sensor, true), hit));
                                },
                            );
                        }
                        if *all {
                            for (e, c, hit) in pipeline.intersect_ray(origin, dir, reach, true) {
                                let item = make(e, (c.is_sensor(), c.parent().is_some()), hit);
                                // The next leg can start inside a shape already hit across the seam.
                                if start > 0.
                                    && item.distance == start
                                    && hits.iter().any(|h| h.collider == item.collider)
                                {
                                    continue;
                                }
                                hits.push(item);
                            }
                        } else {
                            if let Some((e, hit)) =
                                pipeline.cast_ray_and_get_normal(origin, dir, reach, true)
                            {
                                hits.push(make(e, collider_flags(e), hit));
                            }
                            if !hits.is_empty() {
                                hits.sort_by(QueryHit::order);
                                hits.truncate(1);
                                break;
                            }
                        }
                        let Some((distance, map)) = exit else { break };
                        start += distance;
                        if crossing == MAX || start >= length {
                            break;
                        }
                        origin = crate::doorways3::map_point(map, origin + dir * distance);
                        dir = crate::doorways3::rotate(map, dir);
                    }
                    QueryOutcome::finish(hits, limit)
                }
                QueryRequest::Cast { shape, from, to } => {
                    let (cast, rotation) = shape_of(shape);
                    let Some((dir, length)) = segment(*from, *to) else {
                        return overlap(&pipeline, &cast, rotation);
                    };
                    let options = ShapeCastOptions {
                        max_time_of_impact: length,
                        target_distance: 0.0,
                        stop_at_penetration: true,
                        compute_impact_geometry_on_penetration: true,
                    };
                    let dir_v = vec(dir);
                    let pose = Pose::from_parts(origin, rotation);
                    let found = match doors {
                        Some(doors) => doors.cast(&pipeline, cast.shape(), pose, dir_v, options),
                        None => pipeline
                            .query_pipeline
                            .cast_shape(&pose, dir_v, cast.shape(), options)
                            .map(|(handle, hit)| (pipeline.collider_entity(handle), hit)),
                    };
                    let hits = found
                        .map(|(entity, raw)| {
                            let hit = rp::ShapeCastHit::from_rapier(raw, true);
                            let (sensor, carried) = collider_flags(entity);
                            let inside = hit.time_of_impact <= 1e-6;
                            let details = hit.details;
                            let point = details.map_or(origin, |d| d.witness1);
                            let normal = match details {
                                Some(d) if !inside => d.normal1,
                                _ => -dir_v,
                            };
                            hit_of(
                                entity,
                                sensor,
                                carried,
                                hit.subshape1,
                                point,
                                normal,
                                hit.time_of_impact,
                                length,
                                inside,
                            )
                        })
                        .into_iter()
                        .collect();
                    QueryOutcome::finish(hits, limit)
                }
                QueryRequest::Overlap { shape, .. } => {
                    let (cast, rotation) = shape_of(shape);
                    overlap(&pipeline, &cast, rotation)
                }
                QueryRequest::Closest { max_distance, .. } => {
                    let world = pipeline.query_pipeline;
                    let visible = |handle, c: &bevy_rapier3d::rapier::geometry::Collider| {
                        world.filter.predicate.is_none_or(|admit| admit(handle, c))
                            && doors.is_none_or(|d| d.local_projection(origin, c))
                    };
                    let local = if doors.is_some() {
                        world.with_filter(world.filter.predicate(&visible))
                    } else {
                        world
                    };
                    let mut found = local
                        .project_point(origin, *max_distance, true)
                        .map(|(handle, hit)| (pipeline.collider_entity(handle), hit));
                    if let Some(doors) = doors {
                        let bounds = Aabb::from_half_extents(origin, Vec3::splat(*max_distance));
                        doors.across(&pipeline, origin, bounds, false, |e, c, at, visible| {
                            let hit = c.shape().project_point(&at, origin, true);
                            let distance = origin.distance(hit.point);
                            if distance <= *max_distance
                                && visible(hit.point, origin)
                                && found
                                    .as_ref()
                                    .is_none_or(|(_, old)| distance < origin.distance(old.point))
                            {
                                found = Some((e, hit));
                            }
                        });
                    }
                    let hits = found
                        .map(|(entity, projection)| {
                            let (sensor, carried) = collider_flags(entity);
                            let distance = if projection.is_inside {
                                0.0
                            } else {
                                origin.distance(projection.point)
                            };
                            let normal = if projection.is_inside || distance <= 1e-9 {
                                Vec3::ZERO
                            } else {
                                (origin - projection.point) / distance
                            };
                            hit_of(
                                entity,
                                sensor,
                                carried,
                                projection.subshape,
                                projection.point,
                                normal,
                                distance,
                                *max_distance,
                                projection.is_inside,
                            )
                        })
                        .into_iter()
                        .filter(|hit| hit.distance <= *max_distance)
                        .collect();
                    QueryOutcome::finish(hits, limit)
                }
            })
        }
    }
}

pub mod d2 {
    use super::*;
    use bevy_rapier2d::prelude as rp;
    use bevy_rapier2d::rapier::math::Pose;
    use bevy_rapier2d::rapier::parry::query::{self, ShapeCastOptions};
    use bevy_rapier2d::rapier::parry::shape::Shape;
    use bevy_rapier2d::rapier::parry::shape::{Ball, Capsule, Cuboid};

    /// The 2D world's query access, as a system parameter.
    #[derive(SystemParam)]
    pub struct World2<'w, 's> {
        doors: Option<Res<'w, crate::doorways::Doorways>>,
        context: rp::ReadRapierContext<'w, 's>,
        lookups: Lookups<'w, 's>,
    }

    impl World2<'_, '_> {
        pub fn service(&self) -> View2<'_, '_, '_> {
            View2(self)
        }
    }

    pub struct View2<'a, 'w, 's>(&'a World2<'w, 's>);

    fn vec(v: [f32; 3]) -> Vec2 {
        Vec2::new(v[0], v[1])
    }

    fn planar(v: [f32; 3]) -> [f32; 3] {
        [v[0], v[1], 0.0]
    }

    /// The turn about z a quaternion makes, in radians.
    fn quat(q: [f32; 4]) -> f32 {
        let q = Quat::from_array(q);
        if q.is_finite() && q.length_squared() > 1e-12 {
            let q = q.normalize();
            2.0 * q.z.atan2(q.w)
        } else {
            0.0
        }
    }

    enum Cast {
        Ball(Ball),
        Box(Cuboid),
        Capsule(Capsule),
    }

    impl Cast {
        fn shape(&self) -> &dyn Shape {
            match self {
                Self::Ball(s) => s,
                Self::Box(s) => s,
                Self::Capsule(s) => s,
            }
        }
    }

    fn shape_of(shape: &QueryShape) -> (Cast, f32) {
        match shape {
            QueryShape::Ball { radius } => (Cast::Ball(Ball::new(*radius)), 0.0),
            QueryShape::Box { half, rotation } => {
                (Cast::Box(Cuboid::new(vec(*half))), quat(*rotation))
            }
            QueryShape::Capsule {
                radius,
                half_height,
                rotation,
            } => (
                Cast::Capsule(Capsule::new_y(*half_height, *radius)),
                quat(*rotation),
            ),
        }
    }

    impl QueryService for View2<'_, '_, '_> {
        fn run(&self, request: &QueryRequest, filter: &QueryFilter, limit: usize) -> QueryOutcome {
            self.query(request, filter, limit, false)
        }

        fn acoustic(
            &self,
            request: &QueryRequest,
            filter: &QueryFilter,
            limit: usize,
        ) -> QueryOutcome {
            self.query(request, filter, limit, true)
        }
    }

    impl View2<'_, '_, '_> {
        fn query(
            &self,
            request: &QueryRequest,
            filter: &QueryFilter,
            limit: usize,
            scenery: bool,
        ) -> QueryOutcome {
            let world = self.0;
            let Ok(context) = world.context.single() else {
                return QueryOutcome::failed("the physics world is not built yet");
            };
            let lookups = &world.lookups;
            let origin = match request {
                QueryRequest::Ray { from, .. } | QueryRequest::Cast { from, .. } => vec(*from),
                QueryRequest::Overlap { at, .. } => vec(*at),
                QueryRequest::Closest { point, .. } => vec(*point),
            };
            let doors = world.doors.as_deref();
            let predicate = |entity: Entity,
                             raw: &bevy_rapier2d::rapier::geometry::Collider|
             -> bool {
                if !matches!(request, QueryRequest::Ray { from, to, .. } if planar(*from) != planar(*to))
                    && let Some(doors) = doors
                    && let Some(parent) = raw.parent()
                    && context.rigidbody_set.bodies[parent].is_dynamic()
                    && !raw.is_sensor()
                    && doors.behind_wall(
                        context.rigidbody_set.bodies[parent].translation(),
                        origin,
                        raw,
                    )
                {
                    return false;
                }
                raw.is_enabled() && !lookups.proxies.contains(entity) && {
                    let ident = lookups.ident(entity, raw.is_sensor(), raw.parent().is_some());
                    let queryable = lookups
                        .planned
                        .get(entity)
                        .map_or(true, |planned| planned.queryable);
                    lookups.admits(&ident, queryable, filter)
                }
            };
            let query_filter = if scenery {
                rp::QueryFilter::only_fixed()
            } else {
                rp::QueryFilter::default()
            }
            .predicate(&predicate);
            let hit_of = |entity: Entity,
                          sensor: bool,
                          carried: bool,
                          subshape: u32,
                          point: Vec2,
                          normal: Vec2,
                          distance: f32,
                          length: f32,
                          inside: bool| {
                let ident = lookups.ident(entity, sensor, carried);
                QueryHit {
                    actor: ident.actor,
                    body: if scenery { None } else { ident.body },
                    collider: ident.collider,
                    subshape,
                    point: [point.x, point.y, 0.0],
                    normal: [normal.x, normal.y, 0.0],
                    distance,
                    fraction: if length > 0.0 { distance / length } else { 0.0 },
                    started_inside: inside,
                    trigger: ident.trigger,
                }
            };
            let collider_flags = |entity: Entity| -> (bool, bool) {
                context
                    .colliders
                    .entity2collider()
                    .get(&entity)
                    .and_then(|handle| context.colliders.colliders.get(*handle))
                    .map_or((false, false), |c| (c.is_sensor(), c.parent().is_some()))
            };
            let overlap = |pipeline: &rp::RapierQueryPipeline, cast: &Cast, rotation| {
                let pose = Pose::new(origin, rotation);
                let mut hits: Vec<_> = pipeline
                    .query_pipeline
                    .intersect_shape(pose, cast.shape())
                    .map(|(handle, c)| {
                        hit_of(
                            pipeline.collider_entity(handle),
                            c.is_sensor(),
                            c.parent().is_some(),
                            0,
                            c.translation(),
                            Vec2::ZERO,
                            0.,
                            0.,
                            true,
                        )
                    })
                    .collect();
                if let Some(doors) = doors {
                    doors.protrusions(pipeline, origin, |e, shape, at, visible| {
                        let nearest = shape.project_point(&at, origin, true);
                        if visible(nearest.point)
                            && query::intersection_test(&pose, cast.shape(), &at, shape)
                                .is_ok_and(|test| test.intersecting)
                        {
                            hits.push(hit_of(
                                e,
                                false,
                                true,
                                nearest.subshape,
                                nearest.point,
                                Vec2::ZERO,
                                0.,
                                0.,
                                true,
                            ));
                        }
                    });
                }
                QueryOutcome::finish(hits, limit)
            };
            context.with_query_pipeline(query_filter, |pipeline| match request {
                QueryRequest::Ray { from, to, all } => {
                    let Some((dir, length)) = segment(planar(*from), planar(*to)) else {
                        let mut hits: Vec<_> = pipeline
                            .intersect_point(origin)
                            .map(|(entity, collider)| {
                                hit_of(
                                    entity,
                                    collider.is_sensor(),
                                    collider.parent().is_some(),
                                    0,
                                    origin,
                                    Vec2::ZERO,
                                    0.0,
                                    0.0,
                                    true,
                                )
                            })
                            .collect();
                        if let Some(doors) = doors {
                            doors.protrusions(&pipeline, origin, |entity, shape, at, visible| {
                                if visible(origin) && shape.contains_point(&at, origin) {
                                    hits.push(hit_of(
                                        entity,
                                        false,
                                        true,
                                        0,
                                        origin,
                                        Vec2::ZERO,
                                        0.,
                                        0.,
                                        true,
                                    ));
                                }
                            });
                        }
                        return QueryOutcome::finish(hits, limit);
                    };
                    let (mut origin, mut dir, mut start) = (origin, vec(dir), 0.0);
                    let mut hits = Vec::new();
                    const MAX: usize = blockloom_core::physics::doorway::MAX_CROSSINGS;
                    for crossing in 0..=MAX {
                        let left = length - start;
                        let exit = world
                            .doors
                            .as_ref()
                            .filter(|_| crossing < MAX)
                            .and_then(|doors| doors.exit(origin, dir, left));
                        let reach = exit.map_or(left, |(distance, _)| distance);
                        let make = |entity, (sensor, carried), hit: rp::RayIntersection| {
                            let distance = start + hit.time_of_impact;
                            let normal = if hit.time_of_impact <= 1e-6
                                || hit.normal.length_squared() < 1e-12
                            {
                                -dir
                            } else {
                                hit.normal
                            };
                            hit_of(
                                entity,
                                sensor,
                                carried,
                                hit.subshape,
                                hit.point,
                                normal,
                                distance,
                                length,
                                distance <= 1e-6,
                            )
                        };
                        if !scenery && let Some(doors) = &world.doors {
                            doors.overhangs(&context, &pipeline, origin, dir, reach, |e, hit| {
                                hits.push(make(e, (false, true), hit));
                            });
                        }
                        if *all {
                            for (e, c, hit) in pipeline.intersect_ray(origin, dir, reach, true) {
                                let item = make(e, (c.is_sensor(), c.parent().is_some()), hit);
                                // The next leg can start inside a shape already hit across the seam.
                                if start > 0.
                                    && item.distance == start
                                    && hits.iter().any(|h| h.collider == item.collider)
                                {
                                    continue;
                                }
                                hits.push(item);
                            }
                        } else {
                            if let Some((e, hit)) =
                                pipeline.cast_ray_and_get_normal(origin, dir, reach, true)
                            {
                                hits.push(make(e, collider_flags(e), hit));
                            }
                            if !hits.is_empty() {
                                hits.sort_by(QueryHit::order);
                                hits.truncate(1);
                                break;
                            }
                        }
                        let Some((distance, map)) = exit else { break };
                        start += distance;
                        if start >= length {
                            break;
                        }
                        origin = map
                            .point((origin + dir * distance).to_array().into())
                            .to_array()
                            .into();
                        dir = map.rotate(dir.to_array().into()).to_array().into();
                    }
                    QueryOutcome::finish(hits, limit)
                }
                QueryRequest::Cast { shape, from, to } => {
                    let (cast, rotation) = shape_of(shape);
                    let Some((dir, length)) = segment(planar(*from), planar(*to)) else {
                        // No travel: it is the overlap at the start, nearest first.
                        return overlap(&pipeline, &cast, rotation);
                    };
                    let options = ShapeCastOptions {
                        max_time_of_impact: length,
                        target_distance: 0.0,
                        stop_at_penetration: true,
                        compute_impact_geometry_on_penetration: true,
                    };
                    let dir_v = vec(dir);
                    let pose = Pose::new(origin, rotation);
                    let mut found = pipeline
                        .query_pipeline
                        .cast_shape(&pose, dir_v, cast.shape(), options)
                        .map(|(handle, hit)| (pipeline.collider_entity(handle), hit));
                    if let Some(doors) = doors {
                        doors.protrusions(&pipeline, origin, |entity, shape, at, visible| {
                            if let Ok(Some(hit)) = query::cast_shapes(
                                &at,
                                Vec2::ZERO,
                                shape,
                                &pose,
                                dir_v,
                                cast.shape(),
                                options,
                            ) {
                                let hit = hit.transform1_by(&at);
                                if visible(hit.witness1)
                                    && found.as_ref().is_none_or(|(_, old)| {
                                        hit.time_of_impact < old.time_of_impact
                                    })
                                {
                                    found = Some((entity, hit));
                                }
                            }
                        });
                    }
                    let hits = found
                        .map(|(entity, raw)| {
                            let hit = rp::ShapeCastHit::from_rapier(raw, true);
                            let (sensor, carried) = collider_flags(entity);
                            let inside = hit.time_of_impact <= 1e-6;
                            let details = hit.details;
                            let point = details.map_or(origin, |d| d.witness1);
                            let normal = match details {
                                Some(d) if !inside => d.normal1,
                                _ => -dir_v,
                            };
                            hit_of(
                                entity,
                                sensor,
                                carried,
                                hit.subshape1,
                                point,
                                normal,
                                hit.time_of_impact,
                                length,
                                inside,
                            )
                        })
                        .into_iter()
                        .collect();
                    QueryOutcome::finish(hits, limit)
                }
                QueryRequest::Overlap { shape, .. } => {
                    let (cast, rotation) = shape_of(shape);
                    overlap(&pipeline, &cast, rotation)
                }
                QueryRequest::Closest { max_distance, .. } => {
                    let mut found = pipeline
                        .query_pipeline
                        .project_point(origin, *max_distance, true)
                        .map(|(handle, hit)| (pipeline.collider_entity(handle), hit));
                    if let Some(doors) = doors {
                        doors.protrusions(&pipeline, origin, |entity, shape, at, visible| {
                            let hit = shape.project_point(&at, origin, true);
                            let distance = origin.distance(hit.point);
                            if distance <= *max_distance
                                && visible(hit.point)
                                && found
                                    .as_ref()
                                    .is_none_or(|(_, old)| distance < origin.distance(old.point))
                            {
                                found = Some((entity, hit));
                            }
                        });
                    }
                    let hits = found
                        .map(|(entity, projection)| {
                            let (sensor, carried) = collider_flags(entity);
                            let distance = if projection.is_inside {
                                0.0
                            } else {
                                origin.distance(projection.point)
                            };
                            let normal = if projection.is_inside || distance <= 1e-9 {
                                Vec2::ZERO
                            } else {
                                (origin - projection.point) / distance
                            };
                            hit_of(
                                entity,
                                sensor,
                                carried,
                                projection.subshape,
                                projection.point,
                                normal,
                                distance,
                                *max_distance,
                                projection.is_inside,
                            )
                        })
                        .into_iter()
                        .filter(|hit| hit.distance <= *max_distance)
                        .collect();
                    QueryOutcome::finish(hits, limit)
                }
            })
        }
    }
}
