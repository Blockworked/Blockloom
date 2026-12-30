//! 3D room links, mapped scenery and centre crossings.
pub(crate) mod camera;
mod draw;
mod dynamics;
mod queries;
mod reports;
pub(crate) use reports::read as contact_reports;
pub(crate) mod sweep;
mod timeline;
use crate::doorways::DoorProxy;
use crate::engine::{Engine, PhysicsPose, PrevPose};
use crate::tiles::Level;
use bevy::ecs::entity::EntityHashMap;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use bevy_rapier3d::rapier::math::Pose;
use blockloom_core::physics::doorway::{PLANE_EPSILON, Side};
use blockloom_core::physics::doorway3::{Doorway3, Frame3};
use blockloom_core::tilemap::{PortalMotion, RoomBounds, RoomDoorway3, RoomSpec};
pub(crate) use draw::draw;
pub use dynamics::solve;
#[cfg(test)]
pub(crate) use timeline::configure_reference;
pub(crate) use timeline::{CrossingReceipt, install, scheduled};

#[derive(Clone, Copy, PartialEq)]
struct Link {
    rooms: [RoomBounds; 2],
    door: Doorway3,
    continuous: bool,
    rest: Doorway3,
    motion: Option<PortalMotion>,
}

impl Link {
    fn at(mut self, time: f64) -> Self {
        if self.motion.is_some() {
            self.door = self.rest.sample(self.motion, time).door;
        }
        self
    }

    // Subtract the source centre before turning, so the room spacing cannot erase a small gap.
    fn contact_point(&self, side: Side, p: Vec3) -> Vec3 {
        let src: Vec3 = self.door.openings[side as usize].centre.to_array().into();
        let dst: Vec3 = self.door.openings[side.other() as usize]
            .centre
            .to_array()
            .into();
        dst + rotate(self.door.map(side), p - src)
    }

    fn contains(&self, side: Side, p: Vec3) -> bool {
        if self.rooms[side as usize].contains(p.to_array()) {
            return true;
        }
        if !self.continuous {
            return false;
        }
        let opening = self.door.openings[side as usize];
        let at = p.to_array().into();
        let depth = opening.depth(at);
        (-opening.half.length()..=PLANE_EPSILON).contains(&depth) && opening.overlaps(at, default())
    }

    fn sides(&self) -> [(Side, RoomBounds); 2] {
        [(Side::A, self.rooms[0]), (Side::B, self.rooms[1])]
    }
}

#[derive(Default)]
pub(crate) struct RoomLinks {
    inputs: Vec<(String, [RoomBounds; 2], RoomDoorway3)>,
    links: Vec<Link>,
    revision: u64,
}

impl RoomLinks {
    fn sample(&mut self, time: f64) {
        for link in &mut self.links {
            if link.motion.is_some() {
                *link = link.at(time);
            }
        }
    }

    pub(crate) fn transition(&self, from: Vec3, to: Vec3) -> Option<Frame3> {
        if from == to {
            return None;
        }
        // Two rooms can share several openings. Prefer the shortest step in one frame.
        let travel = |map| map_point(map, from).distance_squared(to);
        self.links
            .iter()
            .flat_map(|link| {
                link.sides()
                    .into_iter()
                    .filter(move |(side, _)| {
                        link.contains(*side, from)
                            && !link.contains(*side, to)
                            && link.contains(side.other(), to)
                    })
                    .map(|(side, _)| link.door.map(side))
            })
            .min_by(|a, b| travel(*a).total_cmp(&travel(*b)))
    }

    // Compare in level order. Resolve and sort reciprocal links only after edits.
    fn refresh(&mut self, level: &Level, engine: &Engine, poses: &Query<&Transform>) -> bool {
        let bounds = |id: &str, room: &RoomSpec| {
            let pose = poses.get(*engine.entities.get(id)?).ok()?;
            Some(room.bounds(pose.translation.to_array(), pose.scale.to_array(), false))
        };
        let mut count = 0;
        let mut changed = false;
        for (id, room) in &level.rooms {
            let link = &room.doorway_3d;
            if link.to.is_empty() || link.to == *id {
                continue;
            }
            let Some(target) = level.rooms.get(&link.to) else {
                continue;
            };
            let (Some(a), Some(b)) = (bounds(id, room), bounds(&link.to, target)) else {
                continue;
            };
            if let Some((old_id, old_rooms, old_link)) = self.inputs.get_mut(count) {
                if old_id != id || *old_rooms != [a, b] || old_link != link {
                    old_id.clone_from(id);
                    *old_rooms = [a, b];
                    old_link.clone_from(link);
                    changed = true;
                }
            } else {
                self.inputs.push((id.clone(), [a, b], link.clone()));
                changed = true;
            }
            count += 1;
        }
        if !changed && count == self.inputs.len() {
            return false;
        }
        self.inputs.truncate(count);
        let mut ordered: Vec<_> = self.inputs.iter().collect();
        ordered.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let mut links: Vec<Link> = Vec::new();
        for (_, rooms, spec) in ordered {
            let Some(door) = Doorway3::new(rooms[0], rooms[1], spec) else {
                continue;
            };
            let [a, b] = door.openings;
            if (spec.continuous.is_some() || !door.is_plain())
                && !links.iter().any(|old| old.door.openings == [b, a])
            {
                links.push(Link {
                    rooms: *rooms,
                    continuous: spec.continuous.is_some(),
                    rest: door,
                    motion: spec.continuous.and_then(|s| s.motion),
                    door,
                });
            }
        }
        let changed = self.links != links;
        if changed {
            self.revision += 1;
        }
        self.links = links;
        changed
    }
}

pub fn map_point(map: Frame3, point: Vec3) -> Vec3 {
    map.point(point.to_array().into()).to_array().into()
}

pub fn rotate(map: Frame3, v: Vec3) -> Vec3 {
    Mat3::from_cols_array(&map.rotation.to_cols_array()) * v
}

// Equivalent antipodal quaternions can appear as the sampled frame crosses a basis branch.
pub(crate) fn short_spin(from: Quat, to: Quat) -> Vec3 {
    let delta = to * from.inverse();
    if delta.w < 0. { -delta } else { delta }.to_scaled_axis()
}

pub(crate) fn as_pose(map: Frame3) -> Pose {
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
struct ShapeKey {
    collider: Entity,
    body: Entity,
    scale: Option<rp::ColliderScale>,
}

#[derive(Clone, Copy)]
struct Scenery {
    key: ShapeKey,
    copy: Option<(usize, Side)>,
}

struct CopyState {
    entity: Entity,
    pose: Transform,
    kind: rp::RigidBody,
    surface: Surface,
    driven: bool,
    seen: bool,
}

impl CopyState {
    fn refresh(
        &mut self,
        commands: &mut Commands,
        kind: rp::RigidBody,
        driven: bool,
        surface: Surface,
    ) {
        self.driven = driven;
        self.seen = true;
        if self.kind != kind {
            commands.entity(self.entity).insert(kind);
            self.kind = kind;
        }
        if self.surface != surface {
            commands.entity(self.entity).insert(surface);
            self.surface = surface;
        }
    }
}

#[derive(Resource, Default)]
pub struct Doorways3 {
    rooms: RoomLinks,
    pub(crate) elapsed: f64,
    pub(crate) previous_elapsed: f64,
    pub(crate) contact_work: f32,
    pub(crate) joint_work: f32,
    routes: HashMap<bevy_rapier3d::rapier::dynamics::ImpulseJointHandle, Side>,
    pub(crate) receipts: EntityHashMap<CrossingReceipt>,
    pub(crate) samples: EntityHashMap<Vec<(f32, Transform)>>,
    pub(crate) joint_impulses: EntityHashMap<rp::ImpulseJointImpulses>,
    pub(crate) segment_dt: Option<f32>,
    #[cfg(test)]
    pub(crate) accepted_intervals: Vec<f32>,
    #[cfg(test)]
    pub(crate) last_accepted_trial: usize,
    epoch: Option<u64>,
    pending_refresh: bool,
    pub(crate) stopped: Option<&'static str>,
    links_changed: bool,
    pub crossed: EntityHashMap<Pose>,
    pub contacts: dynamics::Contacts,
    intervals: reports::Samples,
    pub(crate) impulses: HashMap<(Entity, Entity), f32>,
    pub(crate) admission: crate::cloth::Admission,
    pub triggers: crate::contacts::TriggerPairs,
    pub previous_triggers: crate::contacts::TriggerPairs,
    sources: Vec<[Vec<dynamics::Source>; 2]>,
    projected: [Vec<dynamics::Candidate>; 2],
    copies: HashMap<DoorProxy, CopyState>,
    scenery: Vec<Option<Scenery>>,
    had_sensors: bool,
    pub retired: EntityHashMap<Entity>,
    spans: EntityHashMap<(usize, Side)>,
    prior_spans: EntityHashMap<(usize, Side)>,
    hooked: EntityHashMap<(rp::ActiveHooks, bool)>,
}

impl Doorways3 {
    pub(crate) fn has_continuous_pair(&self) -> bool {
        self.pair().is_some()
    }

    pub(crate) fn motion(&self) -> Option<(Doorway3, PortalMotion)> {
        let link = self.pair()?;
        Some((link.rest, link.motion?))
    }

    pub(crate) fn revision(&self) -> u64 {
        self.rooms.revision
    }

    pub(crate) fn continuous(&self, origin: Vec3) -> Option<(Doorway3, Side)> {
        let link = self.pair()?;
        let side = [Side::A, Side::B]
            .into_iter()
            .find(|&s| link.contains(s, origin))?;
        Some((link.door, side))
    }

    fn pair(&self) -> Option<Link> {
        match self.rooms.links.as_slice() {
            [link] if link.continuous => Some(*link),
            _ => None,
        }
    }

    fn refresh(&mut self, engine: &Engine, level: &Level, poses: &Query<&Transform>) {
        if self.epoch != Some(engine.scene_serial) {
            self.epoch = Some(engine.scene_serial);
            self.elapsed = 0.;
            self.previous_elapsed = 0.;
            self.rooms = RoomLinks {
                revision: engine.scene_serial,
                ..default()
            };
            self.pending_refresh = true;
            self.stopped = None;
            self.receipts.clear();
            self.samples.clear();
            self.crossed.clear();
            self.routes.clear();
        }
        if self.pair().is_some() {
            // The rest poses and the authored trajectory stay fixed until restart.
            let mut next = RoomLinks::default();
            next.refresh(level, engine, poses);
            if next.inputs != self.rooms.inputs {
                self.stopped = Some("Portal attachment changed during Play: restart the scene");
            }
        } else {
            self.pending_refresh |= self.rooms.refresh(level, engine, poses);
        }
    }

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
        !self.rooms.links.is_empty()
    }

    /// Initial joint route. Breadth first, with room id order breaking ties.
    pub fn between(&self, from: Vec3, to: Vec3) -> Option<Pose> {
        if self.has_continuous_pair() {
            let (door, side) = self.continuous(from)?;
            let (_, other) = self.continuous(to)?;
            return (side != other).then(|| as_pose(door.map(side)));
        }
        let owner = |point: Vec3| {
            self.rooms
                .links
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
            for link in &self.rooms.links {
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

    pub(crate) fn cloth_frame(
        &self,
        chart: &crate::cloth::Chart,
        entity: Entity,
    ) -> Option<Frame3> {
        let pair = self.pair()?;
        (entity != chart.root).then(|| pair.door.map(chart.side))
    }

    pub fn source_frame(&self, proxy: &DoorProxy) -> Frame3 {
        self.rooms.links[proxy.link].door.map(proxy.region)
    }

    // A local sensor behind the open face must not see the part in the other room.
    pub fn local_intersection(&self, ctx: &rp::PairFilterContextView) -> bool {
        if let Some(visible) = self.admission.sensor(self, ctx) {
            return visible;
        }
        let span = |body: Option<Entity>| body.and_then(|e| self.spans.get(&e).copied());
        let Some((link, side)) = span(ctx.rigid_body1()).or_else(|| span(ctx.rigid_body2())) else {
            return true;
        };
        let a = ctx.raw.colliders[ctx.raw.collider1].compute_aabb();
        let b = ctx.raw.colliders[ctx.raw.collider2].compute_aabb();
        let Some(overlap) = a.intersection(&b) else {
            return false;
        };
        let opening = self.rooms.links[link].door.openings[side as usize];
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
            && !self.rooms.links[span.0].continuous
            && self.prior_spans.get(&body) == Some(span)
            && !support.is_some_and(|h| raw.bodies[h].is_dynamic() || raw.bodies[h].is_moving())
            && proxies
                .get(other)
                .map_or(true, |p| (p.link, p.region) == *span)
    }

    pub fn clip(&self, ctx: &mut rp::ContactModificationContextView, proxies: &Query<&DoorProxy>) {
        if self.rooms.links.is_empty() {
            return;
        }
        if self.admission.clip(ctx) {
            return;
        }
        let span = |body: Option<Entity>| body.and_then(|e| self.spans.get(&e).copied());
        let (a, b) = (ctx.collider1(), ctx.collider2());
        let (scenery, second, active) = match (span(ctx.rigid_body1()), span(ctx.rigid_body2())) {
            // Both trajectories are swept by the event clock. A speculative local
            // impulse would change the motion before either body reaches the gap.
            (Some((i, _)), Some((j, _))) if i == j && self.rooms.links[i].continuous => {
                if let Some(points) = ctx.solver_contacts_mut() {
                    points.retain(|p| p.dist <= timeline::CONTACT_TOLERANCE);
                }
                return;
            }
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
        let opening = self.rooms.links[active.0].door.openings[active.1 as usize];
        let proxy = proxies.get(scenery).ok();
        // A kinematic owner can reach over the lip just like a dynamic body.
        let driven = self.has_continuous_pair()
            && proxy.map_or_else(
                || {
                    let h = if second {
                        ctx.raw.rigid_body2
                    } else {
                        ctx.raw.rigid_body1
                    };
                    h.is_some_and(|h| ctx.raw.bodies[h].is_kinematic())
                },
                |p| self.copies.get(p).is_some_and(|c| c.driven),
            );
        if let Some(points) = ctx.solver_contacts_mut() {
            if proxy.is_some_and(|p| (p.link, p.region) != active) {
                points.clear();
                return;
            }
            // The event clock sweeps the prescribed path. Its tangent can hit early.
            // Leave ordinary same-room supports to Rapier, including an active motor stop.
            let swept = driven || (proxy.is_some() && self.rooms.links[active.0].motion.is_some());
            points.retain(|c| {
                if swept && c.dist > timeline::CONTACT_TOLERANCE {
                    return false;
                }
                if driven {
                    let p = (c.anchor1 + c.anchor2) * 0.5;
                    return proxy.is_none() || opening.overlaps(p.to_array().into(), default());
                }
                let anchor = if second { c.anchor2 } else { c.anchor1 };
                opening.keep_anchor(proxy.is_some(), anchor.to_array().into())
            });
        }
    }
}

pub(crate) fn before_motor(
    engine: NonSend<Engine>,
    level: Res<Level>,
    mut doors: ResMut<Doorways3>,
    poses: Query<&Transform>,
) {
    if level
        .rooms
        .values()
        .any(|room| room.doorway_3d.continuous.is_some())
    {
        doors.refresh(&engine, &level, &poses);
    }
}

pub fn sync(
    mut commands: Commands,
    engine: NonSend<Engine>,
    level: Res<Level>,
    mut doors: ResMut<Doorways3>,
    poses: Query<&Transform>,
    previous: Query<&rp::RapierRigidBodySet>,
    parents: Query<(
        Ref<Transform>,
        Option<&rp::RigidBody>,
        Has<rp::RigidBodyDisabled>,
    )>,
    timestep: Option<Res<rp::TimestepMode>>,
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
            Without<rp::DeformableCollider>,
            Without<rp::ColliderDisabled>,
            Without<rp::RigidBodyDisabled>,
        ),
    >,
) {
    let doors = &mut *doors;
    doors.retired.clear();
    std::mem::swap(&mut doors.spans, &mut doors.prior_spans);
    doors.spans.clear();
    doors.refresh(&engine, &level, &poses);
    doors.previous_elapsed = doors.elapsed;
    doors.contact_work = 0.;
    doors.joint_work = 0.;
    let continuous = doors.has_continuous_pair();
    let previous = continuous.then(|| previous.single().ok()).flatten();
    let moving = doors.pair().is_some_and(|l| l.motion.is_some());
    let sweep_dt = match timestep.as_deref() {
        Some(rp::TimestepMode::Fixed { dt, .. }) => *dt,
        _ => f32::INFINITY,
    };
    doors.links_changed = std::mem::take(&mut doors.pending_refresh);
    doors.receipts.clear();
    doors.samples.clear();
    #[cfg(test)]
    {
        doors.accepted_intervals.clear();
        doors.last_accepted_trial = 0;
    }
    doors.joint_impulses.clear();
    doors.impulses.clear();
    doors.intervals.clear();
    let has_sensors = !sensors.is_empty();
    if moving || doors.links_changed || doors.had_sensors != has_sensors {
        doors.scenery.clear();
        doors.had_sensors = has_sensors;
    }
    doors
        .sources
        .resize_with(doors.rooms.links.len(), Default::default);
    for list in doors.sources.iter_mut().flatten() {
        list.clear();
    }
    let modify = rp::ActiveHooks::MODIFY_SOLVER_CONTACTS;
    if doors.rooms.links.is_empty() {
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
        if rows > doors.scenery.len() {
            doors.scenery.resize(rows, None);
        }
        let table = &mut doors.scenery[start..rows];
        let (colliders, shape_ticks) = ContiguousRef::split(colliders);
        let (poses, pose_ticks) = ContiguousRef::split(poses);
        let changes = shape_ticks
            .is_changed_iter()
            .zip(pose_ticks.is_changed_iter());
        for (i, (cached, (new_shape, moved))) in table.iter_mut().zip(changes).enumerate() {
            let entity = entities[i];
            let local = &poses[i];
            let (body, root, root_changed, kind) = if let Some(children) = children {
                let body = children[i].parent();
                let Ok((root, kind, false)) = parents.get(body) else {
                    *cached = None;
                    continue;
                };
                (body, root.into_inner(), root.is_changed(), kind)
            } else {
                (entity, local, false, kinds.map(|v| &v[i]))
            };
            let dynamic = kind == Some(&rp::RigidBody::Dynamic);
            let driven = continuous
                && matches!(
                    kind,
                    Some(
                        rp::RigidBody::KinematicPositionBased
                            | rp::RigidBody::KinematicVelocityBased
                    )
                );
            let scale = scales.map(|v| v[i]);
            let key = ShapeKey {
                collider: entity,
                body,
                scale,
            };
            let proxy_kind = || match kind {
                _ if moving || driven => rp::RigidBody::KinematicVelocityBased,
                None | Some(rp::RigidBody::Fixed) => rp::RigidBody::Fixed,
                _ => rp::RigidBody::KinematicPositionBased,
            };
            let surface = |scale| {
                (
                    scale,
                    groups.map(|v| v[i]).unwrap_or_default(),
                    solver.map(|v| v[i]).unwrap_or_default(),
                    friction.map(|v| v[i]).unwrap_or_default(),
                    bounce.map(|v| v[i]).unwrap_or_default(),
                    skin.map(|v| v[i]).unwrap_or_default(),
                )
            };
            if !dynamic
                && !driven
                && !new_shape
                && !moved
                && !root_changed
                && let Some(row) = cached
                && row.key == key
            {
                let Some((link, region)) = row.copy else {
                    continue;
                };
                // A stationary copy can still change its material or start moving.
                let id = DoorProxy {
                    source: entity,
                    link,
                    region,
                };
                if let Some(copy) = doors.copies.get_mut(&id) {
                    copy.refresh(&mut commands, proxy_kind(), driven, surface(copy.surface.0));
                    continue;
                }
            }
            *cached = None;
            let collider = &colliders[i];
            let pose = if children.is_some() {
                root.mul_transform(*local)
            } else {
                *local
            };
            // The target may already be outside the opening. Keep the image for the
            // entire prescribed path, starting at the owner's last accepted pose.
            let prior = if driven {
                previous.and_then(|set| set.bodies.get(*set.entity2body().get(&body)?))
            } else {
                None
            };
            let origin = prior.map_or(root.translation, |b| b.translation());
            let start_pose = prior.map_or(pose, |b| {
                let t = Transform {
                    translation: b.translation(),
                    rotation: *b.rotation(),
                    scale: root.scale,
                };
                if children.is_some() {
                    t.mul_transform(*local)
                } else {
                    t
                }
            });
            let mut cacheable = !dynamic && !driven;
            let mut placement = None;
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
            for (index, link) in doors.rooms.links.iter().enumerate() {
                let owner = if driven {
                    [origin, root.translation].into_iter().find_map(|p| {
                        [Side::A, Side::B]
                            .into_iter()
                            .find(|&s| link.contains(s, p))
                    })
                } else {
                    None
                };
                for (side, room) in link.sides() {
                    let opening = link.door.openings[side as usize];
                    let owned = link.contains(side, root.translation);
                    let scenery = !dynamic
                        && owner.map_or_else(
                            || {
                                !(0..3).any(|axis| {
                                    bounds.maxs[axis] < room.min[axis]
                                        || bounds.mins[axis] > room.max[axis]
                                })
                            },
                            |s| s == side,
                        );
                    let overlaps = opening.overlaps(centre, half);
                    // A fixed shape outside the swept prism needs no collision image this tick.
                    let reachable = scenery
                        && (driven
                            || link.motion.is_some_and(|motion| {
                                if !sweep_dt.is_finite()
                                    || kind.is_some_and(|k| *k != rp::RigidBody::Fixed)
                                {
                                    return true;
                                }
                                let extent = (centre - opening.centre).length() + half.length();
                                let travel = (motion.linear(side).length()
                                    + motion.angular(side).length() * extent)
                                    * sweep_dt;
                                let pad = travel + skin.map_or(0., |s| s[i].0);
                                opening.overlaps(centre, half + pad)
                            }));
                    if (dynamic && owned) || (has_sensors && scenery && (overlaps || reachable)) {
                        cacheable = false;
                        doors.sources[index][side as usize].push(dynamics::Source {
                            entity,
                            body,
                            bounds,
                            dynamic,
                        });
                    }
                    // A coupled impulse can send a body into the opening later in this tick.
                    if !(overlaps || dynamic && owned && link.continuous || reachable) {
                        continue;
                    }
                    let distance = opening.depth(centre);
                    let radius = opening.normal.abs().dot(half);
                    if dynamic {
                        if owned && (link.continuous || distance + radius > 0.) {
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
                        || !moving
                            && !driven
                            && (distance > radius + PLANE_EPSILON
                                || -distance > radius + 2. * opening.half.max_element())
                    {
                        continue;
                    }
                    // Multiple openings need a fresh pass to keep every copy alive.
                    cacheable &= placement.is_none();
                    placement = Some((index, side.other()));
                    let key = DoorProxy {
                        source: entity,
                        link: index,
                        region: side.other(),
                    };
                    let transform = mapped(start_pose, link.door.map(side));
                    let proxy_kind = proxy_kind();
                    let surface = surface(rp::ColliderScale::Absolute(size));
                    if let Some(copy) = doors.copies.get_mut(&key) {
                        copy.refresh(&mut commands, proxy_kind, driven, surface);
                        if new_shape {
                            commands.entity(copy.entity).insert(shape.clone());
                        }
                        if copy.pose != transform {
                            commands.entity(copy.entity).insert(transform);
                            copy.pose = transform;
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
                                driven,
                                seen: true,
                            },
                        );
                    }
                }
            }
            if cacheable {
                *cached = Some(Scenery {
                    key,
                    copy: placement,
                });
            }
        }
    }
    doors.scenery.truncate(rows);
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
    if !engine.running || engine.paused || doors.rooms.links.is_empty() || doors.pair().is_some() {
        return;
    }
    let Ok(mut world) = context.single_mut() else {
        return;
    };
    doors
        .contacts
        .readback(&world.joints.impulse_joints, &world.rigidbody_set.bodies);
    // Scan body kinds together. Only a crossing needs mutable poses and velocities.
    let mut crossings = Vec::new();
    for (kinds, _, entities, poses, previous, _) in bodies
        .contiguous_iter()
        .expect("doorway components use table storage")
    {
        for (i, &kind) in kinds.iter().enumerate() {
            if kind == rp::RigidBody::Fixed {
                continue;
            }
            let from = previous[i].0.translation;
            let delta = poses[i].translation - from;
            let length = delta.length();
            if length > 0.
                && let Some((distance, map)) = doors.exit(from, delta / length, length)
                && distance < length
            {
                crossings.push((entities[i], map));
            }
        }
    }
    let mut moved = Vec::new();
    for (entity, map) in crossings {
        let (_, handle, _, mut pose, mut previous, velocity) = bodies.get_mut(entity).unwrap();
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
    mut rooms: Local<RoomLinks>,
) {
    let Some(level) = level else { return };
    rooms.refresh(&level, &engine, &poses);
    if rooms.links.is_empty() {
        return;
    }
    for (current, mut previous) in &mut actors {
        if rooms
            .transition(previous.0.translation, current.0.translation)
            .is_some()
        {
            previous.0 = current.0;
        }
    }
}
