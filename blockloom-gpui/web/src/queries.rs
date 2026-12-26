//! Block queries read the same Rapier colliders as the fixed step and controllers.
use super::super::{
    cuboid, orientation,
    rapier::{parry::query::ShapeCastOptions, prelude::*},
    vector, xyz,
};
use super::{Project, native};
use blockloom_core::physics::{
    ColliderId,
    query::{self, QueryHit, QueryOutcome, QueryRequest, QueryShape},
};
use std::cell::Cell;

pub(super) struct Queries<'a> {
    pub world: &'a PhysicsWorld,
    pub project: &'a Project,
    pub remaining: Cell<u32>,
}

fn geometry(shape: &QueryShape) -> (SharedShape, Rotation) {
    match *shape {
        QueryShape::Ball { radius } => (SharedShape::ball(radius), Rotation::IDENTITY),
        QueryShape::Box { half, rotation } => (cuboid(half), orientation(rotation)),
        QueryShape::Capsule {
            radius,
            half_height,
            rotation,
        } => (
            SharedShape::capsule_y(half_height, radius),
            orientation(rotation),
        ),
    }
}

impl query::QueryService for Queries<'_> {
    fn run(
        &self,
        request: &QueryRequest,
        filter: &query::QueryFilter,
        limit: usize,
    ) -> QueryOutcome {
        self.ask(request, filter, limit, false)
    }

    fn acoustic(
        &self,
        request: &QueryRequest,
        filter: &query::QueryFilter,
        limit: usize,
    ) -> QueryOutcome {
        self.ask(request, filter, limit, true)
    }
}

impl Queries<'_> {
    fn ask(
        &self,
        request: &QueryRequest,
        filter: &query::QueryFilter,
        limit: usize,
        scenery_only: bool,
    ) -> QueryOutcome {
        if self.remaining.get() == 0 {
            return QueryOutcome::failed(
                "Physics query limit reached: ask fewer questions per frame",
            );
        }
        self.remaining.set(self.remaining.get() - 1);
        let asker = filter
            .as_actor
            .as_deref()
            .and_then(|id| self.project.actor(id));
        // Plugin terrain owns no actor: its owner reads empty, as on desktop.
        let actor = |c: &Collider| self.project.actors.get(c.user_data as usize);
        let owner = |c: &Collider| actor(c).map_or("", |a| a.id.as_str());
        let id = |c: &Collider| {
            actor(c)
                .and_then(|a| native::shape(a, c.user_data))
                .map_or_else(
                    || ColliderId::from(format!("{}#body", owner(c)).as_str()),
                    |spec| spec.id.clone(),
                )
        };
        let allow = |_, c: &Collider| {
            let groups = c.collision_groups();
            c.is_enabled()
                && (!scenery_only
                    || c.parent()
                        .is_none_or(|body| self.world.bodies[body].is_fixed()))
                && actor(c)
                    .and_then(|a| native::shape(a, c.user_data))
                    .is_none_or(|spec| spec.queryable)
                && (!c.is_sensor() || filter.triggers.includes_triggers())
                && groups.memberships.bits() & filter.layers != 0
                && !asker.is_some_and(|me| {
                    let props = native::properties(me);
                    let layer = me
                        .components
                        .character_controller()
                        .map_or(props.layer(), |s| s.layer);
                    owner(c) == me.id
                        || groups.memberships.bits() & u32::from(props.collision_mask) == 0
                        || groups.filter.bits() & (1 << layer.saturating_sub(1).min(7)) == 0
                })
                && !filter.exclude_actors.iter().any(|x| x == owner(c))
                && (filter.exclude_colliders.is_empty()
                    || !filter.exclude_colliders.contains(&id(c)))
        };
        let pipeline = self
            .world
            .query_pipeline_with_filter(QueryFilter::default().predicate(&allow));
        let mut hits = Vec::new();
        let mut add = |c: &Collider, subshape, point, normal, distance, length, started_inside| {
            let actor = owner(c).to_owned();
            hits.push(QueryHit {
                // The web simulation wraps even static scenery in a fixed body.
                body: c.parent().filter(|_| !scenery_only).map(|_| actor.clone()),
                actor,
                collider: id(c),
                subshape,
                point: xyz(point),
                normal: xyz(normal),
                distance,
                fraction: if length > 0. { distance / length } else { 0. },
                started_inside,
                trigger: c.is_sensor(),
            });
        };
        let mut nearest = false;
        match *request {
            QueryRequest::Ray { from, to, all } => {
                let origin = vector(from);
                let delta = vector(to) - origin;
                let length = delta.length();
                nearest = !all;
                if length <= 1e-6 {
                    for (_, c) in pipeline.intersect_point(origin) {
                        add(c, 0, origin, Vector::ZERO, 0., 0., true);
                    }
                } else {
                    let dir = delta / length;
                    let ray = Ray::new(origin, dir);
                    for (_, c, hit) in pipeline.intersect_ray(ray, length, true) {
                        let dist = hit.time_of_impact;
                        let inside = dist <= 1e-6;
                        add(
                            c,
                            hit.subshape,
                            origin + dir * dist,
                            if inside { -dir } else { hit.normal },
                            dist,
                            length,
                            inside,
                        );
                    }
                }
            }
            QueryRequest::Cast {
                ref shape,
                from,
                to,
            }
            | QueryRequest::Overlap {
                ref shape,
                at: from @ to,
            } => {
                let (shape, rotation) = geometry(shape);
                let pose = Pose::from_parts(vector(from), rotation);
                let delta = vector(to) - pose.translation;
                let length = delta.length();
                if length <= 1e-6 {
                    for (_, c) in pipeline.intersect_shape(pose, shape.as_ref()) {
                        add(c, 0, c.position().translation, Vector::ZERO, 0., 0., true);
                    }
                } else {
                    let options = ShapeCastOptions {
                        max_time_of_impact: length,
                        ..Default::default()
                    };
                    let dir = delta / length;
                    if let Some((h, hit)) = pipeline.cast_shape(&pose, dir, shape.as_ref(), options)
                    {
                        let inside = hit.time_of_impact <= 1e-6;
                        add(
                            &self.world.colliders[h],
                            hit.subshape1,
                            hit.witness1,
                            if inside { -dir } else { hit.normal1 },
                            hit.time_of_impact,
                            length,
                            inside,
                        );
                    }
                }
            }
            QueryRequest::Closest {
                point,
                max_distance,
            } => {
                let point = vector(point);
                if let Some((h, p)) = pipeline.project_point(point, max_distance, true) {
                    let delta = point - p.point;
                    let distance = if p.is_inside { 0. } else { delta.length() };
                    if distance <= max_distance {
                        add(
                            &self.world.colliders[h],
                            p.subshape,
                            p.point,
                            delta.normalize_or_zero(),
                            distance,
                            max_distance,
                            p.is_inside,
                        );
                    }
                }
            }
        }
        if nearest {
            hits.sort_by(QueryHit::order);
            hits.truncate(1);
        }
        QueryOutcome::finish(hits, limit)
    }
}
