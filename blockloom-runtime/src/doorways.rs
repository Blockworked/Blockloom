//! Dynamic bodies exchange impulses across the opening. Only scenery has copies.
mod dynamics;
pub(crate) mod shared;
use crate::engine::{Engine, PhysicsPose, PrevPose};
use crate::tiles::Level;
use bevy::ecs::entity::EntityHashMap;
use bevy::prelude::*;
use bevy_rapier2d::prelude as rp;
use bevy_rapier2d::rapier::math::Pose;
use blockloom_core::physics::doorway::{Doorway, Frame2, PLANE_EPSILON, Side, room_doorway};
use blockloom_core::tilemap::RoomBounds;
pub use dynamics::solve;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Link {
    door: Doorway,
    rooms: [RoomBounds; 2],
    normals: [Vec2; 2],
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
    pub(crate) link: usize,
    pub(crate) region: Side,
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

// A row is a hint only. Check both identities after archetype moves and reparenting.
#[derive(Clone, Copy, PartialEq)]
struct Distant {
    collider: Entity,
    body: Entity,
    scale: Option<rp::ColliderScale>,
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
    distant: Vec<Option<Distant>>,
    pub crossed: EntityHashMap<Pose>,
    // Only hooks added by sync. The value marks a straddler seen this tick.
    hooked: EntityHashMap<bool>,
    candidates: Vec<[Vec<dynamics::Candidate>; 2]>,
    pub contacts: dynamics::Contacts,
    links: Vec<Link>,
    room_inputs: Vec<(String, [RoomBounds; 2], Doorway)>,
    // A body's colliders all cross together.
    spans: EntityHashMap<(usize, Side)>,
    // Rapier can send Stopped after the proxy entity has gone.
    retired: EntityHashMap<Entity>,
}

impl Doorways {
    fn retire_unseen(&mut self, commands: &mut Commands, hooks: &Query<&rp::ActiveHooks>) {
        self.hooked.retain(|&entity, seen| {
            if std::mem::take(seen) {
                return true;
            }
            if let Ok(flags) = hooks.get(entity) {
                commands
                    .entity(entity)
                    .insert(*flags - rp::ActiveHooks::MODIFY_SOLVER_CONTACTS);
            }
            false
        });
        self.scenery.retain(|_, cache| {
            if std::mem::take(&mut cache.seen) {
                return true;
            }
            for (key, id) in cache.copies.drain(..) {
                self.retired.insert(id, key.source);
                commands.entity(id).despawn();
            }
            false
        });
    }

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
                    // Reject motion parallel to or away from the lip before constructing its frame.
                    if dir.dot(link.normals[side as usize]) <= 0. {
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
        let opening = self.links[link].door.opening(side);
        let normal = self.links[link].normals[side as usize];
        let centre = Vec2::from_array(opening.centre.to_array());
        let proxy = proxies.get(scenery).ok();
        if let Some(points) = ctx.solver_contacts_mut() {
            if proxy.is_some_and(|p| (p.link, p.region) != active) {
                points.clear();
                return;
            }
            points.retain(|c| {
                // Speculative contacts can put the body's anchor across the plane.
                let anchor = if second { c.anchor2 } else { c.anchor1 };
                let offset = anchor - centre;
                if offset.dot(normal.perp()).abs() > opening.width * 0.5 + PLANE_EPSILON {
                    return proxy.is_none();
                }
                let depth = offset.dot(normal);
                if proxy.is_some() {
                    depth >= -PLANE_EPSILON
                } else {
                    depth <= PLANE_EPSILON
                }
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

fn room_inputs(
    level: &Level,
    pose: impl Fn(&str) -> Option<Transform>,
) -> impl Iterator<Item = (&str, [RoomBounds; 2], Doorway)> {
    level.rooms.iter().filter_map(move |(id, room)| {
        let target = room.doorway.target()?;
        if id == target {
            return None;
        }
        let from = pose(id)?;
        let to = pose(target)?;
        let a = room.bounds(from.translation.to_array(), from.scale.to_array(), true);
        let b =
            level
                .rooms
                .get(target)?
                .bounds(to.translation.to_array(), to.scale.to_array(), true);
        Some((id.as_str(), [a, b], room_doorway(&a, &b, &room.doorway)))
    })
}

/// Presentation can follow another world's simulation. Resolve its own interpolated rooms.
pub(crate) fn resolve(level: &Level, pose: impl Fn(&str) -> Option<Transform>) -> Vec<Link> {
    build_links(room_inputs(level, pose).collect())
}

fn build_links(mut inputs: Vec<(&str, [RoomBounds; 2], Doorway)>) -> Vec<Link> {
    inputs.sort_unstable_by_key(|(id, _, _)| *id);
    let mut resolved: Vec<Link> = Vec::new();
    for (_, rooms, door) in inputs {
        if door.a.width > 0.
            && !door.is_plain()
            && !resolved
                .iter()
                .any(|l| l.door.a == door.b && l.door.b == door.a)
        {
            resolved.push(Link {
                door,
                rooms,
                normals: [
                    Vec2::from_angle(door.a.facing),
                    Vec2::from_angle(door.b.facing),
                ],
            });
        }
    }
    resolved
}

impl Doorways {
    // Compare in level iteration order. Only sort and resolve reciprocal links on an edit.
    fn refresh_links(&mut self, level: &Level, pose: impl Fn(&str) -> Option<Transform>) -> bool {
        let inputs = &mut self.room_inputs;
        let mut dirty = false;
        let mut count = 0;
        for (id, rooms, door) in room_inputs(level, pose) {
            if let Some((old_id, old_rooms, old_door)) = inputs.get_mut(count) {
                if old_id != id || *old_rooms != rooms || *old_door != door {
                    id.clone_into(old_id);
                    *old_rooms = rooms;
                    *old_door = door;
                    dirty = true;
                }
            } else {
                inputs.push((id.to_owned(), rooms, door));
                dirty = true;
            }
            count += 1;
        }
        if !dirty && count == inputs.len() {
            return false;
        }
        inputs.truncate(count);
        let links = build_links(
            inputs
                .iter()
                .map(|(id, rooms, door)| (id.as_str(), *rooms, *door))
                .collect(),
        );
        let changed = links != self.links;
        self.links = links;
        changed
    }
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
        Ref<Transform>,
        Option<&rp::RigidBody>,
        Has<rp::RigidBodyDisabled>,
        Option<&rp::Velocity>,
    )>,
    hooks: Query<&rp::ActiveHooks>,
    time: Res<Time>,
    shapes: Query<
        (
            Entity,
            Ref<rp::Collider>,
            Option<&ChildOf>,
            Option<&rp::ColliderScale>,
            Ref<Transform>,
            Option<&rp::RigidBody>,
            Option<&rp::CollisionGroups>,
            Option<&rp::SolverGroups>,
            Option<&rp::Friction>,
            Option<&rp::Restitution>,
            Option<&rp::ContactSkin>,
            Option<&rp::Velocity>,
            Option<&rp::ActiveHooks>,
        ),
        (
            Without<DoorProxy>,
            Without<rp::ColliderDisabled>,
            Without<rp::RigidBodyDisabled>,
            Without<rp::Sensor>,
        ),
    >,
) {
    let doors = &mut *doors;
    doors.spans.clear();
    doors.retired.clear();
    let changed = if let Some(level) = level {
        doors.refresh_links(&level, |id| {
            poses.get(*engine.entities.get(id)?).ok().copied()
        })
    } else {
        doors.room_inputs.clear();
        doors.links.clear();
        true
    };
    if changed {
        doors.distant.clear();
    }
    doors
        .candidates
        .resize_with(doors.links.len(), Default::default);
    for side in doors.candidates.iter_mut().flatten() {
        side.clear();
    }
    if doors.links.is_empty() {
        doors.retire_unseen(&mut commands, &hooks);
        return;
    }
    // Read the table columns directly. Distant scenery needs only identity and change ticks.
    let mut rows = 0;
    for (
        entities,
        colliders,
        children,
        scales,
        poses,
        kinds,
        groups,
        solver,
        friction,
        bounce,
        skin,
        velocities,
        flags,
    ) in shapes
        .contiguous_iter()
        .expect("doorway components use table storage")
    {
        let start = rows;
        rows += entities.len();
        if rows > doors.distant.len() {
            doors.distant.resize(rows, None);
        }
        let table = &mut doors.distant[start..rows];
        let (colliders, shape_ticks) = ContiguousRef::split(colliders);
        let (poses, pose_ticks) = ContiguousRef::split(poses);
        let changes = shape_ticks
            .is_changed_iter()
            .zip(pose_ticks.is_changed_iter());
        for (i, (distant, (new_shape, moved))) in table.iter_mut().zip(changes).enumerate() {
            let entity = entities[i];
            let local = &poses[i];
            let (body, root, root_changed, kind, velocity) = if let Some(children) = children {
                let body = children[i].parent();
                let Ok((root, kind, false, velocity)) = parents.get(body) else {
                    *distant = None;
                    continue;
                };
                (body, root.into_inner(), root.is_changed(), kind, velocity)
            } else {
                (
                    entity,
                    local,
                    false,
                    kinds.map(|v| &v[i]),
                    velocities.map(|v| &v[i]),
                )
            };
            let dynamic = kind == Some(&rp::RigidBody::Dynamic);
            let scale = scales.map(|v| v[i]);
            let key = Distant {
                collider: entity,
                body,
                scale,
            };
            if !dynamic && *distant == Some(key) && !new_shape && !root_changed && !moved {
                continue;
            }
            *distant = None;
            let collider = &colliders[i];
            let pose = if children.is_some() {
                root.mul_transform(*local)
            } else {
                *local
            };
            let size = match scale {
                Some(rp::ColliderScale::Absolute(s)) => s,
                Some(rp::ColliderScale::Relative(s)) => s * pose.scale.truncate(),
                None => pose.scale.truncate(),
            };
            let skin = skin.map(|v| v[i]).unwrap_or_default();
            let source = || Scenery {
                pose,
                scale: size,
                groups: groups.map(|v| v[i]).unwrap_or_default(),
                solver: solver.map(|v| v[i]).unwrap_or_default(),
                friction: friction.map(|v| v[i]).unwrap_or_default(),
                bounce: bounce.map(|v| v[i]).unwrap_or_default(),
                skin,
            };
            if !dynamic
                && let Some(cache) = doors.scenery.get_mut(&entity)
                && !changed
                && !new_shape
                && cache.source == source()
            {
                cache.seen = true;
                continue;
            }
            let mut clip = false;
            let scaled;
            let shape = if collider.scale() == size {
                collider
            } else {
                scaled = {
                    let mut value = collider.clone();
                    value.set_scale(size, 10);
                    value
                };
                &scaled
            };
            let at = if pose.rotation == Quat::IDENTITY {
                Pose::from_translation(pose.translation.truncate())
            } else {
                Pose::new(
                    pose.translation.truncate(),
                    pose.rotation.to_euler(EulerRot::ZYX).0,
                )
            };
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
                    let normal = link.normals[side as usize];
                    let offset = aabb.center() - Vec2::from_array(opening.centre.to_array());
                    let distance = offset.dot(normal);
                    let lateral = offset.dot(normal.perp());
                    let depth = half.dot(normal.abs());
                    let along = half.dot(normal.perp().abs());
                    let width = opening.width * 0.5;
                    if !dynamic {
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
                        let source = source();
                        let cache = doors.scenery.entry(entity).or_insert_with(|| Cached {
                            source,
                            copies: Vec::new(),
                            seen: true,
                        });
                        let transform = mapped(pose, door.map(side));
                        cache.update(
                            &mut commands,
                            kept,
                            key,
                            transform,
                            source,
                            shape,
                            new_shape,
                        );
                        kept += 1;
                    } else {
                        if distance + depth > 0. && lateral.abs() < width + along {
                            clip = true;
                            doors.spans.entry(body).or_insert((index, side));
                        }
                        let travel = velocity
                            .map_or(0., |v| v.linear.dot(normal).max(0.) * time.delta_secs());
                        let pad = skin.0 + dynamics::SLOP;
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
                let flags = flags.map(|v| v[i]).unwrap_or_default();
                if !flags.contains(modify) {
                    doors.hooked.insert(entity, true);
                    commands.entity(entity).insert(flags | modify);
                } else if let Some(seen) = doors.hooked.get_mut(&entity) {
                    *seen = true;
                }
            }
            if !dynamic && kept == 0 {
                *distant = Some(key);
            } else if kept > 0 {
                let cache = doors.scenery.get_mut(&entity).unwrap();
                cache.source = source();
                cache.seen = true;
                for (key, id) in cache.copies.drain(kept..) {
                    doors.retired.insert(id, key.source);
                    commands.entity(id).despawn();
                }
            }
        }
    }
    doors.distant.truncate(rows);
    doors.retire_unseen(&mut commands, &hooks);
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
    // Only fetch mutable components for the few bodies that actually crossed.
    let mut crossings = Vec::new();
    for (kinds, _, entities, poses, previous, _) in bodies
        .contiguous_iter()
        .expect("doorway components use table storage")
    {
        for (i, &kind) in kinds.iter().enumerate() {
            if kind == rp::RigidBody::Fixed {
                continue;
            }
            let from = previous[i].0.translation.truncate();
            let delta = poses[i].translation.truncate() - from;
            let length = delta.length();
            if length > 0.
                && let Some((distance, link, side)) = doors.first_exit(from, delta / length, length)
                && distance < length
            {
                crossings.push((entities[i], link.pose(side)));
            }
        }
    }
    let mut moved = Vec::new();
    for (entity, map) in crossings {
        let (_, handle, _, mut pose, mut previous, velocity) = bodies.get_mut(entity).unwrap();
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
