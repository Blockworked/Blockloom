use super::*;
use bevy_rapier3d::rapier::{
    geometry::Collider,
    parry::{
        bounding_volume::Aabb,
        query::{self, ShapeCastHit, ShapeCastOptions},
        shape::Shape,
    },
};
use blockloom_core::physics::doorway::MAX_CROSSINGS;

impl RoomLinks {
    pub(super) fn eye_exit(
        &self,
        origin: Vec3,
        dir: Vec3,
        length: f32,
    ) -> Option<(f32, Frame3, &RoomBounds)> {
        self.links
            .iter()
            .flat_map(|link| {
                link.sides().into_iter().filter_map(move |(side, _)| {
                    if !link.contains(side, origin) {
                        return None;
                    }
                    let opening = link.door.openings[side as usize];
                    let distance = opening.exit_distance(
                        origin.to_array().into(),
                        dir.to_array().into(),
                        length,
                    )?;
                    Some((
                        distance,
                        link.door.map(side),
                        &link.rooms[side.other() as usize],
                    ))
                })
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }
}

impl Doorways3 {
    pub fn exit(&self, origin: Vec3, dir: Vec3, length: f32) -> Option<(f32, Frame3)> {
        self.rooms.exit(origin, dir, length)
    }

    pub(crate) fn query_links(&self) -> Option<&RoomLinks> {
        self.active().then_some(&self.rooms)
    }
}

// The simulation and the camera use the same queries at their respective aperture times.
impl RoomLinks {
    pub(crate) fn exit(&self, origin: Vec3, dir: Vec3, length: f32) -> Option<(f32, Frame3)> {
        self.eye_exit(origin, dir, length)
            .map(|(distance, map, _)| (distance, map))
    }

    pub fn overhangs(
        &self,
        context: &rp::RapierContext,
        pipeline: &rp::RapierQueryPipeline,
        origin: Vec3,
        dir: Vec3,
        reach: f32,
        mut report: impl FnMut(Entity, bool, rp::RayIntersection),
    ) {
        for link in &self.links {
            for (side, _) in link.sides() {
                if !link.contains(side, origin) {
                    continue;
                }
                let map = link.door.map(side);
                let owner = side.other() as usize;
                let opening = link.door.openings[owner];
                for (entity, shape, mut hit) in
                    pipeline.intersect_ray(map_point(map, origin), rotate(map, dir), reach, true)
                {
                    let Some(parent) = shape.parent() else {
                        continue;
                    };
                    let body = &context.rigidbody_set.bodies[parent];
                    let point = hit.point.to_array().into();
                    if body.is_soft_frame()
                        || !body.is_dynamic()
                        || !link.contains(side.other(), body.translation())
                        || opening.depth(point) <= PLANE_EPSILON
                        || !opening.overlaps(point, Default::default())
                    {
                        continue;
                    }
                    hit.point = origin + dir * hit.time_of_impact;
                    hit.normal = rotate(map.inverse(), hit.normal);
                    report(entity, shape.is_sensor(), hit);
                }
            }
        }
    }

    fn local_anchor(&self, origin: Vec3, p: Vec3) -> bool {
        self.links.iter().all(|link| {
            link.sides().into_iter().all(|(side, _)| {
                !link.contains(side, origin)
                    || link.door.openings[side as usize].keep_anchor(false, p.to_array().into())
            })
        })
    }

    pub fn local_projection(&self, origin: Vec3, collider: &Collider) -> bool {
        let nearest = collider
            .shape()
            .project_point(collider.position(), origin, true);
        self.local_anchor(origin, nearest.point)
    }

    pub(crate) fn behind_chart(&self, origin: Vec3, side: Side) -> bool {
        self.links.iter().any(|link| {
            let opening = link.door.openings[side as usize];
            !link.contains(side.other(), origin)
                && !opening.keep_anchor(false, origin.to_array().into())
        })
    }

    // The part past the wall now occupies the other room.
    pub fn behind_wall(&self, origin: Vec3, body: Vec3, collider: &Collider) -> bool {
        self.links.iter().any(|link| {
            link.sides().into_iter().any(|(side, _)| {
                let opening = link.door.openings[side as usize];
                link.contains(side, body)
                    && !link.contains(side.other(), origin)
                    && !opening.keep_anchor(false, origin.to_array().into())
                    && {
                        let hit = collider
                            .shape()
                            .project_point(collider.position(), origin, true);
                        !opening.keep_anchor(false, hit.point.to_array().into())
                    }
            })
        })
    }

    // Query the real colliders through Rapier's filtered tree, including compound children.
    pub fn across(
        &self,
        pipeline: &rp::RapierQueryPipeline,
        origin: Vec3,
        bounds: Aabb,
        cross_plane: bool,
        mut visit: impl FnMut(Entity, &Collider, Pose, &dyn Fn(Vec3, Vec3) -> bool),
    ) {
        let world = &pipeline.query_pipeline;
        for link in &self.links {
            for (side, _) in link.sides() {
                let opening = link.door.openings[side as usize];
                if !link.contains(side, origin) {
                    continue;
                }
                // Limit wide searches to the column through the opening.
                let centre = Vec3::from_array(opening.centre.to_array());
                let normal = Vec3::from_array(opening.normal.to_array());
                let width =
                    opening.right.abs() * opening.half.x + opening.up.abs() * opening.half.y;
                let window = Aabb::from_half_extents(
                    centre + normal * normal.dot(bounds.center() - centre),
                    Vec3::from_array(width.to_array())
                        + normal.abs() * normal.abs().dot(bounds.half_extents())
                        + Vec3::splat(PLANE_EPSILON),
                );
                let Some(region) = bounds.intersection(&window) else {
                    continue;
                };
                let map = link.door.map(side);
                let back = map.inverse();
                let rotation = as_pose(back).rotation;

                let area = Aabb::from_half_extents(
                    map_point(map, region.center()),
                    Mat3::from_cols_array(&map.rotation.to_cols_array()).abs()
                        * region.half_extents()
                        + Vec3::splat(PLANE_EPSILON),
                );
                for (handle, collider) in world.intersect_aabb_conservative(area) {
                    let body = collider.parent().map(|h| &world.bodies[h]);
                    // A sheet already has a direct binding in each room.
                    let overhang = body.is_some_and(|b| b.is_dynamic() && !b.is_soft_frame());
                    if (!cross_plane && !overhang)
                        || body.is_some_and(|b| {
                            b.is_dynamic()
                                && !b.is_soft_frame()
                                && !link.contains(side.other(), b.translation())
                        })
                    {
                        continue;
                    }
                    let visible = |point: Vec3, centre: Vec3| {
                        let p = point.to_array().into();
                        opening.depth(centre.to_array().into()) <= PLANE_EPSILON
                            && opening.overlaps(p, Default::default())
                            && if opening.depth(p) < -PLANE_EPSILON {
                                overhang
                            } else {
                                cross_plane
                            }
                    };
                    let at = Pose::from_parts(
                        map_point(back, collider.translation()),
                        (rotation * collider.rotation()).normalize(),
                    );
                    visit(pipeline.collider_entity(handle), collider, at, &visible);
                }
            }
        }
    }

    // Cast each leg in one room. A leading edge can touch the far side before the centre crosses.
    pub fn cast(
        &self,
        pipeline: &rp::RapierQueryPipeline,
        shape: &dyn Shape,
        mut pose: Pose,
        mut dir: Vec3,
        mut options: ShapeCastOptions,
    ) -> Option<(Entity, ShapeCastHit)> {
        let length = options.max_time_of_impact;
        let mut start = 0.;
        for crossing in 0..=MAX_CROSSINGS {
            let origin = pose.translation;
            let left = length - start;
            let exit = self.exit(origin, dir, left);
            let reach = exit.map_or(left, |(t, _)| t);
            options.max_time_of_impact = reach;
            let travel = dir * (reach * 0.5);
            let bounds = Aabb::from_half_extents(
                origin + travel,
                shape.compute_aabb(&pose).half_extents()
                    + travel.abs()
                    + Vec3::splat(PLANE_EPSILON),
            );
            let mut found = None;
            let mut test =
                |entity, collider: &Collider, at: Pose, visible: &dyn Fn(Vec3, Vec3) -> bool| {
                    let Ok(Some(raw)) = query::cast_shapes(
                        &at,
                        Vec3::ZERO,
                        collider.shape(),
                        &pose,
                        dir,
                        shape,
                        options,
                    ) else {
                        return;
                    };
                    let mut hit = raw.transform1_by(&at);
                    if !visible(hit.witness1, origin + dir * hit.time_of_impact) {
                        return;
                    }
                    options.max_time_of_impact = hit.time_of_impact;
                    hit.time_of_impact += start;
                    found = Some((entity, hit));
                };
            let local = |point, _| self.local_anchor(origin, point);
            for (handle, collider) in pipeline.query_pipeline.intersect_aabb_conservative(bounds) {
                test(
                    pipeline.collider_entity(handle),
                    collider,
                    *collider.position(),
                    &local,
                );
            }
            self.across(pipeline, origin, bounds, crossing < MAX_CROSSINGS, test);
            if found.is_some() || crossing == MAX_CROSSINGS {
                return found;
            }
            let (distance, map) = exit?;
            start += distance;
            if start >= length {
                break;
            }
            pose = Pose::from_parts(
                map_point(map, origin + dir * distance),
                (as_pose(map).rotation * pose.rotation).normalize(),
            );
            dir = rotate(map, dir);
        }
        None
    }
}
