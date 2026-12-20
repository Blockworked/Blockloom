//! The 2D solver sees one dynamic body and a kinematic copy of nearby scenery.
use crate::engine::{Engine, PhysicsPose, PrevPose};
use crate::tiles::Level;
use bevy::prelude::*;
use bevy_rapier2d::prelude as rp;
use bevy_rapier2d::rapier::math::Pose;
use blockloom_core::physics::doorway::{Doorway, Frame2, Side, room_doorway};
use blockloom_core::tilemap::RoomBounds;
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub(crate) struct Link {
    door: Doorway,
    rooms: [RoomBounds; 2],
}

impl Link {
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

#[derive(Resource, Default)]
pub struct Doorways {
    links: Vec<Link>,
    // A body's colliders all cross together.
    spans: HashMap<Entity, (usize, Side)>,
    // Rapier can send Stopped after the proxy entity has gone.
    retired: HashMap<Entity, Entity>,
}

impl Doorways {
    pub fn retired_source(&self, entity: Entity) -> Option<Entity> {
        self.retired.get(&entity).copied()
    }

    /// Nearest outward crossing on a segment starting inside a linked room.
    pub fn exit(&self, origin: Vec2, dir: Vec2, length: f32) -> Option<(f32, Frame2)> {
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
                    Some((distance, link.door.map(side)))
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
        let dynamic = |handle: bevy_rapier2d::rapier::prelude::RigidBodyHandle| {
            ctx.raw.bodies[handle].is_dynamic()
        };
        let (scenery, second, active) = match (span(ctx.rigid_body1()), span(ctx.rigid_body2())) {
            (Some(s), _) if !ctx.raw.rigid_body2.is_some_and(dynamic) => (b, true, s),
            (_, Some(s)) if !ctx.raw.rigid_body1.is_some_and(dynamic) => (a, false, s),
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
    bodies: Query<(&rp::RigidBody, Has<rp::RigidBodyDisabled>)>,
    shapes: Query<
        (
            Entity,
            Ref<rp::Collider>,
            Option<&ChildOf>,
            Option<&rp::ColliderScale>,
            Option<&rp::ActiveHooks>,
            Option<&rp::CollisionGroups>,
            Option<&rp::SolverGroups>,
            Option<&rp::Friction>,
            Option<&rp::Restitution>,
            Option<&rp::ContactSkin>,
        ),
        (
            Without<DoorProxy>,
            Without<rp::ColliderDisabled>,
            Without<rp::Sensor>,
        ),
    >,
    proxies: Query<(Entity, &DoorProxy)>,
) {
    let Some(level) = level else { return };
    doors.spans.clear();
    doors.retired.clear();
    doors.links = resolve(&level, |id| {
        poses.get(*engine.entities.get(id)?).ok().copied()
    });
    if doors.links.is_empty() && proxies.is_empty() {
        return;
    }
    let mut old: HashMap<_, _> = proxies.iter().map(|(e, p)| (*p, e)).collect();
    let doors = &mut *doors;
    for (entity, collider, parent, scale, hooks, groups, solver, friction, bounce, skin) in &shapes
    {
        let body = parent.map_or(entity, ChildOf::parent);
        let kind = match bodies.get(body) {
            Ok((_, true)) => continue,
            Ok((kind, _)) => *kind,
            Err(_) => rp::RigidBody::Fixed,
        };
        let Ok(root) = poses.get(body) else { continue };
        let pose = if parent.is_some() {
            let Ok(local) = poses.get(entity) else {
                continue;
            };
            root.mul_transform(*local)
        } else {
            *root
        };
        let size = match scale {
            Some(rp::ColliderScale::Absolute(s)) => *s,
            Some(rp::ColliderScale::Relative(s)) => *s * pose.scale.truncate(),
            None => pose.scale.truncate(),
        };
        let mut shape = (*collider).clone();
        shape.set_scale(size, 10);
        let at = Pose::new(
            pose.translation.truncate(),
            pose.rotation.to_euler(EulerRot::ZYX).0,
        );
        let aabb = shape.raw.compute_aabb(&at);
        for (index, link) in doors.links.iter().enumerate() {
            for (side, room) in link.sides() {
                let door = link.door;
                let opening = door.opening(side);
                let centre = aabb.center().to_array().into();
                let half = aabb.half_extents();
                let (depth, along) = if opening.facing.cos().abs() > 0.5 {
                    (half.x, half.y)
                } else {
                    (half.y, half.x)
                };
                if kind == rp::RigidBody::Dynamic {
                    if room.contains(root.translation.to_array())
                        && door.straddles(side, centre, depth, along)
                    {
                        doors.spans.entry(body).or_insert((index, side));
                    }
                    continue;
                }
                // Only copy the strip inside the opening. A long wall may span it.
                if !room.overlaps([0, 1], aabb.mins.to_array(), aabb.maxs.to_array())
                    || door.beyond(side, centre).abs() > depth + opening.width
                    || door.along(side, centre).abs() > along + opening.width * 0.5
                {
                    continue;
                }
                let key = DoorProxy {
                    source: entity,
                    link: index,
                    region: side.other(),
                };
                let transform = mapped(pose, door.map(side));
                let mut proxy = if let Some(id) = old.remove(&key) {
                    let mut e = commands.entity(id);
                    e.insert_if_neq(transform);
                    if collider.is_changed() {
                        e.insert(shape.clone());
                    }
                    e
                } else {
                    commands.spawn((
                        key,
                        transform,
                        shape.clone(),
                        rp::RigidBody::KinematicPositionBased,
                        rp::ControllerIgnored,
                        rp::ActiveEvents::COLLISION_EVENTS,
                        rp::ActiveHooks::MODIFY_SOLVER_CONTACTS
                            | rp::ActiveHooks::FILTER_CONTACT_PAIRS
                            | rp::ActiveHooks::FILTER_INTERSECTION_PAIR,
                    ))
                };
                proxy
                    .insert_if_neq(rp::ColliderScale::Absolute(size))
                    .insert_if_neq(groups.copied().unwrap_or_default())
                    .insert_if_neq(solver.copied().unwrap_or_default())
                    .insert_if_neq(friction.copied().unwrap_or_default())
                    .insert_if_neq(bounce.copied().unwrap_or_default())
                    .insert_if_neq(skin.copied().unwrap_or_default());
            }
        }
        if kind == rp::RigidBody::Dynamic {
            let flags = hooks.copied().unwrap_or_default();
            if !flags.contains(rp::ActiveHooks::MODIFY_SOLVER_CONTACTS) {
                commands
                    .entity(entity)
                    .insert(flags | rp::ActiveHooks::MODIFY_SOLVER_CONTACTS);
            }
        }
    }
    for (key, id) in old {
        doors.retired.insert(id, key.source);
        commands.entity(id).despawn();
    }
}

/// Carry the whole overshoot and the velocity into the new frame. Gravity stays world-relative.
pub fn cross(
    doors: Res<Doorways>,
    engine: NonSend<Engine>,
    mut context: rp::WriteRapierContext,
    mut bodies: Query<
        (
            &rp::RigidBody,
            &rp::RapierRigidBodyHandle,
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
    let mut moved = Vec::new();
    for (kind, handle, mut pose, mut previous, velocity) in &mut bodies {
        if *kind == rp::RigidBody::Fixed {
            continue;
        }
        let from = previous.0.translation.truncate();
        let delta = pose.translation.truncate() - from;
        let Some(dir) = delta.try_normalize() else {
            continue;
        };
        if let Some((distance, map)) = doors.exit(from, dir, delta.length())
            && distance < delta.length()
        {
            *pose = mapped(*pose, map);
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
                velocity.linear = map
                    .rotate(velocity.linear.to_array().into())
                    .to_array()
                    .into();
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
