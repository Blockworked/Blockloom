//! 3D room links, mapped scenery and centre crossings.
mod dynamics;
use crate::doorways::DoorProxy;
use crate::engine::{Engine, PhysicsPose, PrevPose};
use crate::tiles::Level;
use bevy::ecs::entity::EntityHashMap;
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use bevy_rapier3d::rapier::math::Pose;
use blockloom_core::physics::doorway::{PLANE_EPSILON, Side};
use blockloom_core::physics::doorway3::{Doorway3, Frame3};
use blockloom_core::tilemap::RoomBounds;
pub use dynamics::solve;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq)]
struct Link {
    rooms: [RoomBounds; 2],
    door: Doorway3,
}

impl Link {
    fn sides(&self) -> [(Side, RoomBounds); 2] {
        [(Side::A, self.rooms[0]), (Side::B, self.rooms[1])]
    }
}

fn resolve(level: &Level, engine: &Engine, poses: &Query<&Transform>) -> Vec<Link> {
    let bounds = |id: &str| {
        let pose = poses.get(*engine.entities.get(id)?).ok()?;
        Some(
            level
                .rooms
                .get(id)?
                .bounds(pose.translation.to_array(), pose.scale.to_array(), false),
        )
    };
    let mut inputs = level
        .rooms
        .iter()
        .filter_map(|(id, room)| {
            let link = &room.doorway_3d;
            if link.to.is_empty() || link.to == *id {
                return None;
            }
            let rooms = [bounds(id)?, bounds(&link.to)?];
            let door = Doorway3::new(rooms[0], rooms[1], link)?;
            (!door.is_plain()).then_some((id, Link { rooms, door }))
        })
        .collect::<Vec<_>>();
    inputs.sort_unstable_by_key(|(id, _)| *id);
    let mut links: Vec<Link> = Vec::new();
    for (_, link) in inputs {
        let [a, b] = link.door.openings;
        if !links.iter().any(|old| old.door.openings == [b, a]) {
            links.push(link);
        }
    }
    links
}

pub fn map_point(map: Frame3, point: Vec3) -> Vec3 {
    map.point(point.to_array().into()).to_array().into()
}

pub fn rotate(map: Frame3, v: Vec3) -> Vec3 {
    Mat3::from_cols_array(&map.rotation.to_cols_array()) * v
}

fn as_pose(map: Frame3) -> Pose {
    let rotation = Mat3::from_cols_array(&map.rotation.to_cols_array());
    Pose::from_parts(
        map.translation.to_array().into(),
        Quat::from_mat3(&rotation).normalize(),
    )
}

fn mapped(mut pose: Transform, map: Frame3) -> Transform {
    pose.translation = map_point(map, pose.translation);
    pose.rotation = (as_pose(map).rotation * pose.rotation).normalize();
    pose
}

type Surface = (
    rp::ColliderScale,
    rp::CollisionGroups,
    rp::SolverGroups,
    rp::Friction,
    rp::Restitution,
    rp::ContactSkin,
);

// A table row can move or acquire a new parent without a local pose change.
#[derive(Clone, Copy, PartialEq)]
struct Distant {
    collider: Entity,
    body: Entity,
    scale: Option<rp::ColliderScale>,
}

struct CopyState {
    entity: Entity,
    pose: Transform,
    kind: rp::RigidBody,
    surface: Surface,
    seen: bool,
}

#[derive(Resource, Default)]
pub struct Doorways3 {
    links: Vec<Link>,
    links_changed: bool,
    pub crossed: EntityHashMap<Pose>,
    pub contacts: dynamics::Contacts,
    pub triggers: crate::contacts::TriggerPairs,
    pub previous_triggers: crate::contacts::TriggerPairs,
    sources: Vec<[Vec<dynamics::Source>; 2]>,
    projected: [Vec<dynamics::Candidate>; 2],
    copies: HashMap<DoorProxy, CopyState>,
    distant: Vec<Option<Distant>>,
    had_sensors: bool,
    pub retired: EntityHashMap<Entity>,
    spans: EntityHashMap<(usize, Side)>,
    prior_spans: EntityHashMap<(usize, Side)>,
    hooked: EntityHashMap<(rp::ActiveHooks, bool)>,
}

impl Doorways3 {
    fn retire_unseen(&mut self, commands: &mut Commands, hooks: &Query<&rp::ActiveHooks>) {
        self.copies.retain(|key, copy| {
            if std::mem::take(&mut copy.seen) {
                return true;
            }
            self.retired.insert(copy.entity, key.source);
            commands.entity(copy.entity).despawn();
            false
        });
        self.hooked.retain(|&id, (added, seen)| {
            if std::mem::take(seen) {
                return true;
            }
            if let Ok(flags) = hooks.get(id) {
                commands.entity(id).insert(*flags - *added);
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
                    let map = as_pose(link.door.map(side)) * frame;
                    if next == goal {
                        return Some(map);
                    }
                    queue.push((next, map));
                }
            }
        }
        None
    }

    pub fn source_frame(&self, proxy: &DoorProxy) -> Frame3 {
        self.links[proxy.link].door.map(proxy.region)
    }

    pub fn exit(&self, origin: Vec3, dir: Vec3, length: f32) -> Option<(f32, Frame3)> {
        self.links
            .iter()
            .flat_map(|link| {
                link.sides().into_iter().filter_map(move |(side, room)| {
                    if !room.contains(origin.to_array()) {
                        return None;
                    }
                    let opening = link.door.openings[side as usize];
                    let distance = opening.exit_distance(
                        origin.to_array().into(),
                        dir.to_array().into(),
                        length,
                    )?;
                    Some((distance, link.door.map(side)))
                })
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    pub fn overhangs(
        &self,
        context: &rp::RapierContext,
        pipeline: &rp::RapierQueryPipeline,
        origin: Vec3,
        dir: Vec3,
        reach: f32,
        mut report: impl FnMut(Entity, rp::RayIntersection),
    ) {
        for link in &self.links {
            for (side, room) in link.sides() {
                if !room.contains(origin.to_array()) {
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
                    if !body.is_dynamic()
                        || shape.is_sensor()
                        || !link.rooms[owner].contains(body.translation().to_array())
                        || opening.depth(point) <= PLANE_EPSILON
                        || !opening.overlaps(point, Default::default())
                    {
                        continue;
                    }
                    hit.point = origin + dir * hit.time_of_impact;
                    hit.normal = rotate(map.inverse(), hit.normal);
                    report(entity, hit);
                }
            }
        }
    }

    // A local sensor behind the open face must not see the part in the other room.
    pub fn local_intersection(&self, ctx: &rp::PairFilterContextView) -> bool {
        let span = |body: Option<Entity>| body.and_then(|e| self.spans.get(&e).copied());
        let Some((link, side)) = span(ctx.rigid_body1()).or_else(|| span(ctx.rigid_body2())) else {
            return true;
        };
        let a = ctx.raw.colliders[ctx.raw.collider1].compute_aabb();
        let b = ctx.raw.colliders[ctx.raw.collider2].compute_aabb();
        let Some(overlap) = a.intersection(&b) else {
            return false;
        };
        let opening = self.links[link].door.openings[side as usize];
        let centre = overlap.center().to_array().into();
        let half = overlap.half_extents().to_array().into();
        opening.depth(centre) <= opening.normal.abs().dot(half) + PLANE_EPSILON
            || !opening.overlaps(centre, -half)
    }

    // A changed link, a moving support or a new overhang needs fresh clipping.
    pub fn stable_support(
        &self,
        ctx: &rp::PairFilterContextView,
        proxies: &Query<&DoorProxy>,
    ) -> bool {
        let raw = ctx.raw;
        let (body, support, other) = if raw.rigid_body1.is_some_and(|h| raw.bodies[h].is_dynamic())
        {
            (ctx.rigid_body1(), raw.rigid_body2, ctx.collider2())
        } else {
            (ctx.rigid_body2(), raw.rigid_body1, ctx.collider1())
        };
        let Some(body) = body else { return false };
        let Some(span) = self.spans.get(&body) else {
            return false;
        };
        !self.links_changed
            && self.prior_spans.get(&body) == Some(span)
            && !support.is_some_and(|h| raw.bodies[h].is_dynamic() || raw.bodies[h].is_moving())
            && proxies
                .get(other)
                .map_or(true, |p| (p.link, p.region) == *span)
    }

    pub fn clip(&self, ctx: &mut rp::ContactModificationContextView, proxies: &Query<&DoorProxy>) {
        if self.links.is_empty() {
            return;
        }
        let span = |body: Option<Entity>| body.and_then(|e| self.spans.get(&e).copied());
        let (a, b) = (ctx.collider1(), ctx.collider2());
        let (scenery, second, active) = match (span(ctx.rigid_body1()), span(ctx.rigid_body2())) {
            (Some(s), _)
                if !ctx
                    .raw
                    .rigid_body2
                    .is_some_and(|h| ctx.raw.bodies[h].is_dynamic()) =>
            {
                (b, true, s)
            }
            (_, Some(s))
                if !ctx
                    .raw
                    .rigid_body1
                    .is_some_and(|h| ctx.raw.bodies[h].is_dynamic()) =>
            {
                (a, false, s)
            }
            _ => {
                if (proxies.contains(a) || proxies.contains(b))
                    && let Some(points) = ctx.solver_contacts_mut()
                {
                    points.clear();
                }
                return;
            }
        };
        let opening = self.links[active.0].door.openings[active.1 as usize];
        let proxy = proxies.get(scenery).ok();
        if let Some(points) = ctx.solver_contacts_mut() {
            if proxy.is_some_and(|p| (p.link, p.region) != active) {
                points.clear();
                return;
            }
            points.retain(|c| {
                let anchor = if second { c.anchor2 } else { c.anchor1 };
                opening.keep_anchor(proxy.is_some(), anchor.to_array().into())
            });
        }
    }
}

pub fn sync(
    mut commands: Commands,
    engine: NonSend<Engine>,
    level: Res<Level>,
    mut doors: ResMut<Doorways3>,
    poses: Query<&Transform>,
    parents: Query<(
        Ref<Transform>,
        Option<&rp::RigidBody>,
        Has<rp::RigidBodyDisabled>,
    )>,
    hooks: Query<&rp::ActiveHooks>,
    sensors: Query<(), With<rp::Sensor>>,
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
            Option<&rp::Sensor>,
        ),
        (
            Without<DoorProxy>,
            Without<rp::ColliderDisabled>,
            Without<rp::RigidBodyDisabled>,
        ),
    >,
) {
    let doors = &mut *doors;
    doors.retired.clear();
    std::mem::swap(&mut doors.spans, &mut doors.prior_spans);
    doors.spans.clear();
    let links = resolve(&level, &engine, &poses);
    doors.links_changed = links != doors.links;
    doors.links = links;
    let has_sensors = !sensors.is_empty();
    if doors.links_changed || doors.had_sensors != has_sensors {
        doors.distant.clear();
        doors.had_sensors = has_sensors;
    }
    doors
        .sources
        .resize_with(doors.links.len(), Default::default);
    for list in doors.sources.iter_mut().flatten() {
        list.clear();
    }
    let modify = rp::ActiveHooks::MODIFY_SOLVER_CONTACTS;
    if doors.links.is_empty() {
        doors.retire_unseen(&mut commands, &hooks);
        return;
    }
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
        sensors,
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
            let (body, root, root_changed, kind) = if let Some(children) = children {
                let body = children[i].parent();
                let Ok((root, kind, false)) = parents.get(body) else {
                    *distant = None;
                    continue;
                };
                (body, root.into_inner(), root.is_changed(), kind)
            } else {
                (entity, local, false, kinds.map(|v| &v[i]))
            };
            let dynamic = kind == Some(&rp::RigidBody::Dynamic);
            let scale = scales.map(|v| v[i]);
            let key = Distant {
                collider: entity,
                body,
                scale,
            };
            if !dynamic && !new_shape && !moved && !root_changed && *distant == Some(key) {
                continue;
            }
            *distant = None;
            let collider = &colliders[i];
            let pose = if children.is_some() {
                root.mul_transform(*local)
            } else {
                *local
            };
            let mut needed = dynamic;
            let size = match scale {
                Some(rp::ColliderScale::Absolute(s)) => s,
                Some(rp::ColliderScale::Relative(s)) => s * pose.scale,
                None => pose.scale,
            };
            let mut scaled;
            let shape = if collider.scale() == size {
                collider
            } else {
                scaled = collider.clone();
                scaled.set_scale(size, 10);
                &scaled
            };
            let bounds = shape
                .raw
                .compute_aabb(&Pose::from_parts(pose.translation, pose.rotation));
            let half = bounds.half_extents().to_array().into();
            let centre = bounds.center().to_array().into();
            for (index, link) in doors.links.iter().enumerate() {
                for (side, room) in link.sides() {
                    let opening = link.door.openings[side as usize];
                    let owned = room.contains(root.translation.to_array());
                    let scenery = !dynamic
                        && !(0..3).any(|axis| {
                            bounds.maxs[axis] < room.min[axis] || bounds.mins[axis] > room.max[axis]
                        });
                    let overlaps = opening.overlaps(centre, half);
                    if (dynamic && owned) || (has_sensors && scenery && overlaps) {
                        needed = true;
                        doors.sources[index][side as usize].push(dynamics::Source {
                            entity,
                            body,
                            bounds,
                            dynamic,
                        });
                    }
                    if !overlaps {
                        continue;
                    }
                    let distance = opening.depth(centre);
                    let radius = opening.normal.abs().dot(half);
                    if dynamic {
                        if owned && distance + radius > 0. {
                            doors.spans.entry(body).or_insert((index, side));
                            let flags = hooks.get(entity).copied().unwrap_or_default();
                            let required = modify
                                | rp::ActiveHooks::FILTER_INTERSECTION_PAIR
                                | rp::ActiveHooks::FILTER_CONTACT_PAIRS;
                            let missing = required - flags;
                            if !missing.is_empty() {
                                commands.entity(entity).insert(flags | required);
                                doors.hooked.entry(entity).or_default().0 |= missing;
                            }
                            if let Some((_, seen)) = doors.hooked.get_mut(&entity) {
                                *seen = true;
                            }
                        }
                        continue;
                    }
                    if sensors.is_some()
                        || !scenery
                        || distance > radius + PLANE_EPSILON
                        || -distance > radius + 2. * opening.half.max_element()
                    {
                        continue;
                    }
                    needed = true;
                    let key = DoorProxy {
                        source: entity,
                        link: index,
                        region: side.other(),
                    };
                    let transform = mapped(pose, link.door.map(side));
                    let proxy_kind = match kind {
                        None | Some(rp::RigidBody::Fixed) => rp::RigidBody::Fixed,
                        _ => rp::RigidBody::KinematicPositionBased,
                    };
                    let surface = (
                        rp::ColliderScale::Absolute(size),
                        groups.map(|v| v[i]).unwrap_or_default(),
                        solver.map(|v| v[i]).unwrap_or_default(),
                        friction.map(|v| v[i]).unwrap_or_default(),
                        bounce.map(|v| v[i]).unwrap_or_default(),
                        skin.map(|v| v[i]).unwrap_or_default(),
                    );
                    if let Some(copy) = doors.copies.get_mut(&key) {
                        copy.seen = true;
                        if new_shape {
                            commands.entity(copy.entity).insert(shape.clone());
                        }
                        if copy.kind != proxy_kind {
                            commands.entity(copy.entity).insert(proxy_kind);
                            copy.kind = proxy_kind;
                        }
                        if copy.pose != transform {
                            commands.entity(copy.entity).insert(transform);
                            copy.pose = transform;
                        }
                        if copy.surface != surface {
                            commands.entity(copy.entity).insert(surface);
                            copy.surface = surface;
                        }
                    } else {
                        let entity = commands
                            .spawn((
                                key,
                                transform,
                                shape.clone(),
                                surface,
                                proxy_kind,
                                rp::ControllerIgnored,
                                rp::ActiveEvents::COLLISION_EVENTS,
                                modify
                                    | rp::ActiveHooks::FILTER_CONTACT_PAIRS
                                    | rp::ActiveHooks::FILTER_INTERSECTION_PAIR,
                            ))
                            .id();
                        doors.copies.insert(
                            key,
                            CopyState {
                                entity,
                                pose: transform,
                                kind: proxy_kind,
                                surface,
                                seen: true,
                            },
                        );
                    }
                }
            }
            if !needed {
                *distant = Some(key);
            }
        }
    }
    doors.distant.truncate(rows);
    doors.retire_unseen(&mut commands, &hooks);
}

pub fn cross(
    mut doors: ResMut<Doorways3>,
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
    if !engine.running || engine.paused || doors.links.is_empty() {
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
        let from = previous.0.translation;
        let delta = pose.translation - from;
        let length = delta.length();
        if length <= 0. {
            continue;
        }
        let Some((distance, map)) = doors.exit(from, delta / length, length) else {
            continue;
        };
        if distance >= length {
            continue;
        }
        doors.crossed.insert(entity, as_pose(map));
        *pose = mapped(*pose, map);
        previous.0 = *pose;
        let body = &mut world.rigidbody_set.bodies[handle.0];
        body.set_position(Pose::from_parts(pose.translation, pose.rotation), true);
        let linear = rotate(map, body.linvel());
        let angular = rotate(map, body.angvel());
        body.set_linvel(linear, true);
        body.set_angvel(angular, true);
        if let Some(mut velocity) = velocity {
            velocity.linear = linear;
            velocity.angular = angular;
        }
        moved.extend_from_slice(body.colliders());
    }
    if moved.is_empty() {
        return;
    }
    world.propagate_modified_body_positions_to_colliders();
    let sim = &mut *world.simulation;
    for handle in moved {
        let collider = &world.colliders.colliders[handle];
        if collider.is_enabled() {
            let bounds = collider
                .compute_broad_phase_aabb(&sim.integration_parameters, &world.rigidbody_set.bodies);
            sim.broad_phase
                .set_aabb(&sim.integration_parameters, handle, bounds);
        }
    }
}

pub fn follow_crossings(
    engine: NonSend<Engine>,
    level: Option<Res<Level>>,
    poses: Query<&Transform>,
    mut actors: Query<(&PhysicsPose, &mut PrevPose), With<rp::RigidBody>>,
) {
    let Some(level) = level else { return };
    let links = resolve(&level, &engine, &poses);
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
