//! Dynamic bodies exchange impulses across the opening. Only scenery has copies.
mod dynamics;
use crate::engine::{Engine, PhysicsPose, PrevPose};
use crate::tiles::Level;
use bevy::ecs::entity::{EntityHashMap, EntityHashSet};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy_rapier2d::prelude as rp;
use bevy_rapier2d::rapier::math::Pose;
use blockloom_core::physics::doorway::{Doorway, Frame2, Side, room_doorway};
use blockloom_core::tilemap::RoomBounds;
pub use dynamics::solve;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Link {
    door: Doorway,
    rooms: [RoomBounds; 2],
}

impl Link {
    // Room edges turn in exact quarter turns. Keep distant origins out of the rounding error.
    fn pose(self, side: Side) -> Pose {
        let from = self.door.opening(side);
        let to = self.door.opening(side.other());
        let (s, c) = (to.facing - from.facing + std::f32::consts::PI).sin_cos();
        let rot =
            bevy_rapier2d::rapier::math::Rotation::from_cos_sin_unchecked(c.round(), s.round());
        Pose::from_parts(
            Vec2::from_array(to.centre.to_array()) - rot * Vec2::from_array(from.centre.to_array()),
            rot,
        )
    }

    fn sides(&self) -> [(Side, RoomBounds); 2] {
        [(Side::A, self.rooms[0]), (Side::B, self.rooms[1])]
    }
}

#[derive(Component, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DoorProxy {
    pub source: Entity,
    link: usize,
    region: Side,
}

#[derive(Clone, Copy, PartialEq)]
struct Scenery {
    pose: Transform,
    scale: Vec2,
    groups: rp::CollisionGroups,
    solver: rp::SolverGroups,
    friction: rp::Friction,
    bounce: rp::Restitution,
    skin: rp::ContactSkin,
}

struct Cached {
    source: Scenery,
    copies: Vec<(DoorProxy, Entity)>,
    seen: bool,
}

impl Cached {
    fn update(
        &mut self,
        commands: &mut Commands,
        kept: usize,
        key: DoorProxy,
        transform: Transform,
        source: Scenery,
        shape: &rp::Collider,
        changed: bool,
    ) {
        let material = (
            rp::ColliderScale::Absolute(source.scale),
            source.groups,
            source.solver,
            source.friction,
            source.bounce,
            source.skin,
        );
        if let Some(i) = self.copies[kept..].iter().position(|(p, _)| *p == key) {
            self.copies.swap(kept, kept + i);
            let mut e = commands.entity(self.copies[kept].1);
            e.insert_if_neq(transform);
            if changed {
                e.insert(shape.clone());
            }
            if self.source
                != (Scenery {
                    pose: self.source.pose,
                    ..source
                })
            {
                e.insert(material);
            }
        } else {
            let id = commands
                .spawn((
                    key,
                    transform,
                    shape.clone(),
                    material,
                    rp::RigidBody::KinematicPositionBased,
                    rp::ControllerIgnored,
                    rp::ActiveEvents::COLLISION_EVENTS,
                    rp::ActiveHooks::MODIFY_SOLVER_CONTACTS
                        | rp::ActiveHooks::FILTER_CONTACT_PAIRS
                        | rp::ActiveHooks::FILTER_INTERSECTION_PAIR,
                ))
                .id();
            self.copies.insert(kept, (key, id));
        }
    }
}

#[derive(Resource, Default)]
pub struct Doorways {
    scenery: EntityHashMap<Cached>,
    pub crossed: EntityHashMap<Pose>,
    hooked: EntityHashSet,
    candidates: Vec<[Vec<dynamics::Candidate>; 2]>,
    pub contacts: dynamics::Contacts,
    links: Vec<Link>,
    // A body's colliders all cross together.
    spans: HashMap<Entity, (usize, Side)>,
    // Rapier can send Stopped after the proxy entity has gone.
    retired: HashMap<Entity, Entity>,
}

impl Doorways {
    pub fn active(&self) -> bool {
        !self.links.is_empty()
    }

    /// Initial joint route. Breadth first, with room id order breaking ties.
    pub fn between(&self, from: Vec3, to: Vec3) -> Option<Pose> {
        let owner = |point: Vec3| {
            self.links
                .iter()
                .flat_map(|l| l.rooms)
                .find(|room| room.contains(point.to_array()))
        };
        let (start, goal) = (owner(from)?, owner(to)?);
        if start == goal {
            return None;
        }
        let mut queue = vec![(start, Pose::IDENTITY)];
        let mut head = 0;
        while let Some(&(current, frame)) = queue.get(head) {
            head += 1;
            for link in &self.links {
                for (side, room) in link.sides() {
                    if room != current {
                        continue;
                    }
                    let next = link.rooms[side.other() as usize];
                    if queue.iter().any(|(seen, _)| *seen == next) {
                        continue;
                    }
                    let map = link.pose(side) * frame;
                    if next == goal {
                        return Some(map);
                    }
                    queue.push((next, map));
                }
            }
        }
        None
    }

    pub fn retired_source(&self, entity: Entity) -> Option<Entity> {
        self.retired.get(&entity).copied()
    }

    /// Nearest outward crossing on a segment starting inside a linked room.
    pub fn exit(&self, origin: Vec2, dir: Vec2, length: f32) -> Option<(f32, Frame2)> {
        self.first_exit(origin, dir, length)
            .map(|(distance, link, side)| (distance, link.door.map(side)))
    }

    fn first_exit(&self, origin: Vec2, dir: Vec2, length: f32) -> Option<(f32, Link, Side)> {
        self.links
            .iter()
            .flat_map(|link| {
                link.sides().into_iter().filter_map(move |(side, room)| {
                    if !room.contains(origin.extend(0.).to_array()) {
                        return None;
                    }
                    let distance = link.door.exit_distance(
                        side,
                        origin.to_array().into(),
                        dir.to_array().into(),
                        length,
                    )?;
                    Some((distance, *link, side))
                })
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Test the part of a dynamic shape that sticks into the ray's room.
    pub fn overhangs(
        &self,
        context: &rp::RapierContext,
        pipeline: &rp::RapierQueryPipeline,
        origin: Vec2,
        dir: Vec2,
        reach: f32,
        mut report: impl FnMut(Entity, rp::RayIntersection),
    ) {
        for link in &self.links {
            for (side, room) in link.sides() {
                if !room.contains(origin.extend(0.).to_array()) {
                    continue;
                }
                let map = link.door.map(side);
                let remote = map.point(origin.to_array().into()).to_array().into();
                let heading = map.rotate(dir.to_array().into()).to_array().into();
                for (entity, shape, mut hit) in pipeline.intersect_ray(remote, heading, reach, true)
                {
                    let Some(parent) = shape.parent() else {
                        continue;
                    };
                    let body = &context.rigidbody_set.bodies[parent];
                    if !body.is_dynamic() || shape.is_sensor() {
                        continue;
                    }
                    let owner = side.other();
                    let point = hit.point.to_array().into();
                    if !link.rooms[owner as usize]
                        .contains(body.translation().extend(0.).to_array())
                        || link.door.beyond(owner, point)
                            <= blockloom_core::physics::doorway::PLANE_EPSILON
                        || !link.door.in_opening(owner, point)
                    {
                        continue;
                    }
                    hit.point = origin + dir * hit.time_of_impact;
                    hit.normal = map
                        .inverse()
                        .rotate(hit.normal.to_array().into())
                        .to_array()
                        .into();
                    report(entity, hit);
                }
            }
        }
    }

    /// Visit solid bodies at the opposite lip in the caller's frame, with the original filter.
    pub fn protrusions(
        &self,
        pipeline: &rp::RapierQueryPipeline,
        origin: Vec2,
        mut visit: impl FnMut(
            Entity,
            &dyn bevy_rapier2d::rapier::parry::shape::Shape,
            Pose,
            &dyn Fn(Vec2) -> bool,
        ),
    ) {
        use bevy_rapier2d::rapier::parry::bounding_volume::Aabb;
        for link in &self.links {
            let door = link.door;
            for (side, room) in link.sides() {
                if !room.contains(origin.extend(0.).to_array()) {
                    continue;
                }
                let owner = side.other();
                let opening = door.opening(owner);
                let tangent = Vec2::from_angle(opening.facing).perp().abs();
                let strip = Aabb::from_half_extents(
                    opening.centre.to_array().into(),
                    tangent * (opening.width * 0.5) + Vec2::splat(0.001),
                );
                let map = door.map(owner);
                let into_room = Pose::new(map.translation.to_array().into(), map.angle);
                let visible = |p: Vec2| {
                    let point = p.to_array().into();
                    door.beyond(side, point) < 0. && door.in_opening(side, point)
                };
                for (handle, collider) in pipeline.query_pipeline.intersect_aabb_conservative(strip)
                {
                    let Some(parent) = collider.parent() else {
                        continue;
                    };
                    let body = &pipeline.query_pipeline.bodies[parent];
                    if body.is_dynamic()
                        && !collider.is_sensor()
                        && link.rooms[owner as usize]
                            .contains(body.translation().extend(0.).to_array())
                    {
                        visit(
                            pipeline.collider_entity(handle),
                            collider.shape(),
                            into_room * *collider.position(),
                            &visible,
                        );
                    }
                }
            }
        }
    }

    /// Behind the wall, the protruding part belongs to the other region.
    pub fn behind_wall(
        &self,
        body: Vec2,
        origin: Vec2,
        collider: &bevy_rapier2d::rapier::geometry::Collider,
    ) -> bool {
        let point = origin.to_array().into();
        self.links.iter().any(|link| {
            link.sides().into_iter().any(|(side, room)| {
                room.contains(body.extend(0.).to_array())
                    && link.door.beyond(side, point) > 0.
                    && link.door.in_opening(side, point)
                    && !link.rooms[side.other() as usize].contains(origin.extend(0.).to_array())
                    && {
                        let at = collider
                            .shape()
                            .project_point(collider.position(), origin, true)
                            .point;
                        link.door.beyond(side, at.to_array().into()) > 0.
                    }
            })
        })
    }

    pub fn source_frame(&self, proxy: &DoorProxy) -> Frame2 {
        self.links[proxy.link].door.map(proxy.region)
    }

    pub fn platform_up(&self, proxy: &DoorProxy) -> Vec2 {
        let map = self.links[proxy.link].door.map(proxy.region.other());
        Vec2::from_angle(map.angle).perp()
    }

    pub fn clip(&self, ctx: &mut rp::ContactModificationContextView, proxies: &Query<&DoorProxy>) {
        if self.links.is_empty() {
            return;
        }
        let (a, b) = (ctx.collider1(), ctx.collider2());
        let span = |body: Option<Entity>| body.and_then(|e| self.spans.get(&e).copied());
        let local_dynamic =
            |(link, side): (usize, Side),
             handle: Option<bevy_rapier2d::rapier::prelude::RigidBodyHandle>| {
                handle.is_some_and(|h| {
                    let other = &ctx.raw.bodies[h];
                    other.is_dynamic()
                        && self.links[link].rooms[side as usize]
                            .contains(other.translation().extend(0.).to_array())
                })
            };
        let (scenery, second, active) = match (span(ctx.rigid_body1()), span(ctx.rigid_body2())) {
            (Some(s), _) if !local_dynamic(s, ctx.raw.rigid_body2) => (b, true, s),
            (_, Some(s)) if !local_dynamic(s, ctx.raw.rigid_body1) => (a, false, s),
            _ => {
                if (proxies.contains(a) || proxies.contains(b))
                    && let Some(points) = ctx.solver_contacts_mut()
                {
                    points.clear();
                }
                return;
            }
        };
        let (link, side) = active;
        let door = self.links[link].door;
        let proxy = proxies.get(scenery).ok();
        if let Some(points) = ctx.solver_contacts_mut() {
            if proxy.is_some_and(|p| (p.link, p.region) != active) {
                points.clear();
                return;
            }
            points.retain(|c| {
                // Speculative contacts can put the body's anchor across the plane.
                let anchor = if second { c.anchor2 } else { c.anchor1 };
                let point = anchor.to_array().into();
                if !door.in_opening(side, point) {
                    return proxy.is_none();
                }
                door.keep_anchor(side, proxy.is_some(), point)
            });
        }
    }
}

fn mapped(mut pose: Transform, map: Frame2) -> Transform {
    let xy = map.point(pose.translation.truncate().to_array().into());
    pose.translation.x = xy.x;
    pose.translation.y = xy.y;
    pose.rotation = Quat::from_rotation_z(map.angle) * pose.rotation;
    pose
}

/// Presentation can follow another world's simulation. Resolve its own interpolated rooms.
pub(crate) fn resolve(level: &Level, pose: impl Fn(&str) -> Option<Transform>) -> Vec<Link> {
    let mut resolved: Vec<Link> = Vec::new();
    let bounds = |id: &str| {
        let t = pose(id)?;
        Some(
            level
                .rooms
                .get(id)?
                .bounds(t.translation.to_array(), t.scale.to_array(), true),
        )
    };
    let mut links: Vec<_> = level
        .rooms
        .iter()
        .filter_map(|(id, room)| Some((id, room, room.doorway.target()?)))
        .collect();
    links.sort_by_key(|(id, _, _)| *id);
    for (id, room, target) in links {
        let (Some(a), Some(b)) = (bounds(id), bounds(target)) else {
            continue;
        };
        let door = room_doorway(&a, &b, &room.doorway);
        if id != target
            && door.a.width > 0.
            && !door.is_plain()
            && !resolved
                .iter()
                .any(|l| l.door.a == door.b && l.door.b == door.a)
        {
            resolved.push(Link {
                door,
                rooms: [a, b],
            });
        }
    }
    resolved
}

/// Clip uniforms for the two independently culled sprite quads and the far child's local pose.
pub(crate) fn sprite_cut(
    links: &[Link],
    pose: &Transform,
    size: Vec2,
) -> Option<(Vec4, Vec4, Transform)> {
    let centre = pose.translation.truncate().to_array().into();
    let axes = pose.compute_affine().matrix3;
    let half = (axes.x_axis.abs() * size.x + axes.y_axis.abs() * size.y) * 0.5;
    if pose.scale.min_element() <= 0. {
        return None;
    }
    for link in links {
        for (side, room) in link.sides() {
            if !room.contains(pose.translation.to_array()) {
                continue;
            }
            let door = link.door;
            let a = door.opening(side);
            let b = door.opening(side.other());
            let (depth, along) = if a.facing.cos().abs() > 0.5 {
                (half.x, half.y)
            } else {
                (half.y, half.x)
            };
            if !door.straddles(side, centre, depth, along) {
                continue;
            }
            let far = mapped(*pose, door.map(side));
            // Room edges turn in quarter turns, so this remains TRS even with uneven scale.
            let local = Transform::from_matrix(pose.to_matrix().inverse() * far.to_matrix());
            return Some((
                Vec4::new(a.centre.x, a.centre.y, a.facing, a.width * 0.5),
                Vec4::new(b.centre.x, b.centre.y, b.facing, -b.width * 0.5),
                local,
            ));
        }
    }
    None
}

/// Read local transforms before Rapier propagates them, including on the first step.
pub fn sync(
    mut commands: Commands,
    engine: NonSend<Engine>,
    level: Option<Res<Level>>,
    mut doors: ResMut<Doorways>,
    poses: Query<&Transform>,
    parents: Query<(
        &Transform,
        Option<&rp::RigidBody>,
        Has<rp::RigidBodyDisabled>,
    )>,
    velocities: Query<&rp::Velocity>,
    hooks: Query<&rp::ActiveHooks>,
    time: Res<Time>,
    shapes: Query<
        (
            Entity,
            Ref<rp::Collider>,
            Option<&ChildOf>,
            Option<&rp::ColliderScale>,
            &Transform,
            Option<&rp::RigidBody>,
            Option<&rp::CollisionGroups>,
            Option<&rp::SolverGroups>,
            Option<&rp::Friction>,
            Option<&rp::Restitution>,
            Option<&rp::ContactSkin>,
        ),
        (
            Without<DoorProxy>,
            Without<rp::ColliderDisabled>,
            Without<rp::RigidBodyDisabled>,
            Without<rp::Sensor>,
        ),
    >,
) {
    let Some(level) = level else { return };
    let doors = &mut *doors;
    doors.spans.clear();
    doors.retired.clear();
    let links = resolve(&level, |id| {
        poses.get(*engine.entities.get(id)?).ok().copied()
    });
    let changed = links != doors.links;
    doors.links = links;
    doors
        .candidates
        .resize_with(doors.links.len(), Default::default);
    for side in doors.candidates.iter_mut().flatten() {
        side.clear();
    }
    if doors.links.is_empty() {
        for (_, cache) in doors.scenery.drain() {
            for (key, id) in cache.copies {
                doors.retired.insert(id, key.source);
                commands.entity(id).despawn();
            }
        }
        for entity in doors.hooked.drain() {
            if let Ok(flags) = hooks.get(entity) {
                commands
                    .entity(entity)
                    .insert(*flags - rp::ActiveHooks::MODIFY_SOLVER_CONTACTS);
            }
        }
        return;
    }
    for (entity, collider, parent, scale, local, kind, groups, solver, friction, bounce, skin) in
        &shapes
    {
        let (body, root, pose, kind) = if let Some(parent) = parent {
            let Ok((root, kind, false)) = parents.get(parent.parent()) else {
                continue;
            };
            (parent.parent(), root, root.mul_transform(*local), kind)
        } else {
            (entity, local, *local, kind)
        };
        let dynamic = kind == Some(&rp::RigidBody::Dynamic);
        let size = match scale {
            Some(rp::ColliderScale::Absolute(s)) => *s,
            Some(rp::ColliderScale::Relative(s)) => *s * pose.scale.truncate(),
            None => pose.scale.truncate(),
        };
        let source = Scenery {
            pose,
            scale: size,
            groups: groups.copied().unwrap_or_default(),
            solver: solver.copied().unwrap_or_default(),
            friction: friction.copied().unwrap_or_default(),
            bounce: bounce.copied().unwrap_or_default(),
            skin: skin.copied().unwrap_or_default(),
        };
        let velocity = if dynamic {
            velocities.get(body).ok()
        } else {
            None
        };
        let mut clip = false;
        let mut cache = if dynamic {
            None
        } else {
            let slot = doors.scenery.entry(entity);
            let mut known = true;
            let cache = slot.or_insert_with(|| {
                known = false;
                Cached {
                    source,
                    copies: Vec::new(),
                    seen: true,
                }
            });
            cache.seen = true;
            if known && !changed && !collider.is_changed() && cache.source == source {
                continue;
            }
            Some(cache)
        };
        let scaled;
        let shape = if collider.scale() == size {
            &*collider
        } else {
            scaled = {
                let mut value = (*collider).clone();
                value.set_scale(size, 10);
                value
            };
            &scaled
        };
        let at = Pose::new(
            pose.translation.truncate(),
            pose.rotation.to_euler(EulerRot::ZYX).0,
        );
        let aabb = shape.raw.compute_aabb(&at);
        let half = aabb.half_extents();
        let mut kept = 0;
        for (index, link) in doors.links.iter().enumerate() {
            for (side, room) in link.sides() {
                if dynamic && !room.contains(root.translation.to_array()) {
                    continue;
                }
                let door = link.door;
                let opening = door.opening(side);
                let normal = Vec2::from_angle(opening.facing);
                let offset = aabb.center() - Vec2::from_array(opening.centre.to_array());
                let distance = offset.dot(normal);
                let lateral = offset.dot(normal.perp());
                let depth = half.dot(normal.abs());
                let along = half.dot(normal.perp().abs());
                let width = opening.width * 0.5;
                if let Some(cache) = &mut cache {
                    if !room.overlaps([0, 1], aabb.mins.to_array(), aabb.maxs.to_array())
                        || distance.abs() > depth + opening.width
                        || lateral.abs() > along + width
                    {
                        continue;
                    }
                    let key = DoorProxy {
                        source: entity,
                        link: index,
                        region: side.other(),
                    };
                    let transform = mapped(pose, door.map(side));
                    cache.update(
                        &mut commands,
                        kept,
                        key,
                        transform,
                        source,
                        shape,
                        collider.is_changed(),
                    );
                    kept += 1;
                } else {
                    if distance + depth > 0. && lateral.abs() < width + along {
                        clip = true;
                        doors.spans.entry(body).or_insert((index, side));
                    }
                    let travel =
                        velocity.map_or(0., |v| v.linear.dot(normal).max(0.) * time.delta_secs());
                    let pad = source.skin.0 + dynamics::SLOP;
                    if lateral.abs() <= width + along + pad {
                        doors.candidates[index][side as usize].push(dynamics::Candidate {
                            entity,
                            body,
                            reach: distance + depth + travel + pad,
                            along: if side == Side::A { lateral } else { -lateral },
                            radius: along + pad,
                        });
                    }
                }
            }
        }
        // Rapier cannot recycle contact manifolds on a collider with active hooks.
        let modify = rp::ActiveHooks::MODIFY_SOLVER_CONTACTS;
        if clip {
            let flags = hooks.get(entity).copied().unwrap_or_default();
            if !flags.contains(modify) {
                doors.hooked.insert(entity);
                commands.entity(entity).insert(flags | modify);
            }
        } else if doors.hooked.remove(&entity)
            && let Ok(flags) = hooks.get(entity)
        {
            commands.entity(entity).insert(*flags - modify);
        }
        if let Some(cache) = cache {
            cache.source = source;
            for (key, id) in cache.copies.drain(kept..) {
                doors.retired.insert(id, key.source);
                commands.entity(id).despawn();
            }
        }
    }
    doors
        .hooked
        .retain(|&entity| hooks.contains(entity) || shapes.contains(entity));
    doors.scenery.retain(|_, cache| {
        if std::mem::take(&mut cache.seen) {
            return true;
        }
        for (key, id) in cache.copies.drain(..) {
            doors.retired.insert(id, key.source);
            commands.entity(id).despawn();
        }
        false
    });
}

/// Carry the whole overshoot and the velocity into the new frame. Gravity stays world-relative.
pub fn cross(
    mut doors: ResMut<Doorways>,
    engine: NonSend<Engine>,
    mut context: rp::WriteRapierContext,
    mut bodies: Query<
        (
            &rp::RigidBody,
            &rp::RapierRigidBodyHandle,
            Entity,
            &mut Transform,
            &mut PhysicsPose,
            Option<&mut rp::Velocity>,
        ),
        Without<rp::RigidBodyDisabled>,
    >,
) {
    if doors.links.is_empty() || !engine.running || engine.paused {
        return;
    }
    let Ok(mut world) = context.single_mut() else {
        return;
    };
    doors
        .contacts
        .readback(&world.joints.impulse_joints, &world.rigidbody_set.bodies);
    let mut moved = Vec::new();
    for (kind, handle, entity, mut pose, mut previous, velocity) in &mut bodies {
        if *kind == rp::RigidBody::Fixed {
            continue;
        }
        let from = previous.0.translation.truncate();
        let delta = pose.translation.truncate() - from;
        let length = delta.length();
        if length > 0.
            && let Some((distance, link, side)) = doors.first_exit(from, delta / length, length)
            && distance < length
        {
            let map = link.pose(side);
            let xy = map * pose.translation.truncate();
            pose.translation = xy.extend(pose.translation.z);
            pose.rotation = Quat::from_rotation_z(map.rotation.angle()) * pose.rotation;
            doors.crossed.insert(entity, map);
            // record_poses must not interpolate through the gap between regions.
            previous.0 = *pose;
            let body = &mut world.rigidbody_set.bodies[handle.0];
            body.set_position(
                Pose::new(
                    pose.translation.truncate(),
                    pose.rotation.to_euler(EulerRot::ZYX).0,
                ),
                true,
            );
            if let Some(mut velocity) = velocity {
                velocity.linear = map.rotation * velocity.linear;
                body.set_linvel(velocity.linear, true);
            }
            moved.extend_from_slice(body.colliders());
        }
    }
    // The next VM tick queries Rapier before it syncs transforms again.
    if !moved.is_empty() {
        world.propagate_modified_body_positions_to_colliders();
        let sim = &mut *world.simulation;
        for handle in moved {
            let collider = &world.colliders.colliders[handle];
            if collider.is_enabled() {
                let bounds = collider.compute_broad_phase_aabb(
                    &sim.integration_parameters,
                    &world.rigidbody_set.bodies,
                );
                sim.broad_phase
                    .set_aabb(&sim.integration_parameters, handle, bounds);
            }
        }
    }
}

/// A follower can receive several ticks at once. Never draw the trip between room regions.
pub fn follow_crossings(
    engine: NonSend<Engine>,
    level: Option<Res<Level>>,
    poses: Query<&Transform>,
    mut actors: Query<(&PhysicsPose, &mut PrevPose), With<rp::RigidBody>>,
) {
    let Some(level) = level else { return };
    let links = resolve(&level, |id| {
        poses.get(*engine.entities.get(id)?).ok().copied()
    });
    if links.is_empty() {
        return;
    }
    for (current, mut previous) in &mut actors {
        let from = previous.0.translation.to_array();
        let to = current.0.translation.to_array();
        if links.iter().any(|link| {
            link.sides().into_iter().any(|(side, room)| {
                room.contains(from)
                    && !room.contains(to)
                    && link.rooms[side.other() as usize].contains(to)
            })
        }) {
            previous.0 = current.0;
        }
    }
}
