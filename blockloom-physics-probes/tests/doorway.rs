//! Study 027: can a crate straddle a doorway between differently oriented rooms?
//!
//! Two rooms of one 2D world, linked by a doorway whose isometry turns room B a
//! quarter turn. A 1-unit crate starts half through the opening. The crate is one
//! Rapier body owned by one room; the other room's scenery and pusher near the
//! opening are mapped into the owner's chart as proxy colliders, and a contact
//! hook drops contacts on the wrong side of the doorway plane. Every case also
//! runs with the identity doorway (both rooms in one shared frame), which is the
//! ground truth the rotated run is held to. Thresholds are the study's proposed
//! gates. One gravity only: B's "down" is A's mapped through the doorway.
//!
//! Findings (5 seeds, 10 s each, resting and pushed from either side): the rotated path
//! stays within 1e-4 of the shared-frame one, contact Enter/Exit match it tick for tick
//! with no repeat across the ownership hand-over, penetration stays at 1e-4 (gate 0.02),
//! pushes from either side agree exactly and rays from either room hit the crate itself
//! at the analytic distance. Two details carry over to the engine: the clip judges a
//! contact by its point on the scenery (a speculative contact's crate point can sit just
//! across the plane), and the first contact detection must already be clipped.
//! The release gate compares the rotated straddle to a single floor and a shared straddle.
//! The runtime tests cover room-local gravity, dynamic contacts and mapped joints.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use rapier2d::parry::query;
use rapier2d::prelude::*;

const DT: f32 = 1.0 / 60.0;
const HALF: f32 = 0.5; // crate half width
const ROOM_W: f32 = 16.0;
const ROOM_H: f32 = 9.0;
const DOOR_H: f32 = 2.0;
const WALL: f32 = 0.5;
const G: f32 = 9.81;
const FRICTION: f32 = 0.5;
const SEEDS: [u64; 5] = [1, 2, 3, 4, 5];
const TICKS: usize = 600; // 10 s

const STRADDLER: Group = Group::GROUP_1;
const PROXY: Group = Group::GROUP_2;
const SCENERY: Group = Group::GROUP_3;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
enum Room {
    A,
    B,
}

impl Room {
    fn other(self) -> Room {
        match self {
            Room::A => Room::B,
            Room::B => Room::A,
        }
    }
}

/// Where a collider stands and what it stands for.
#[derive(Clone, Copy, Debug)]
enum Kind {
    /// Real geometry of a room, in that room's region of the world.
    Real(Room),
    /// A copy of `source` (a collider of the other room), placed in `region` through
    /// the doorway. It is only valid beyond `region`'s doorway plane.
    Proxy {
        region: Room,
        source: ColliderHandle,
    },
}

/// The doorway: each room's opening, as a plane with its outward normal, and the
/// isometry taking room A's region to room B's.
#[derive(Clone, Copy)]
struct Door {
    /// A's region to B's region.
    map: Pose,
}

impl Door {
    /// An identity doorway is an ordinary opening in one shared frame: no copies needed.
    fn turned(&self) -> bool {
        self.map != Pose::IDENTITY
    }

    fn to(&self, from: Room) -> Pose {
        match from {
            Room::A => self.map,
            Room::B => self.map.inverse(),
        }
    }

    /// Signed distance of `p` beyond `room`'s doorway plane (positive: past the opening).
    fn beyond(&self, room: Room, p: Vector) -> f32 {
        let local = match room {
            Room::A => p,
            Room::B => self.map.inverse_transform_point(p),
        };
        // Both rooms are authored in A's frame: A's room is x < 0, B's is x > 0.
        match room {
            Room::A => local.x,
            Room::B => -local.x,
        }
    }

    /// Height of `p` up the opening of `room`'s doorway, in the room's own frame.
    fn up(&self, room: Room, p: Vector) -> f32 {
        match room {
            Room::A => p.y,
            Room::B => self.map.inverse_transform_point(p).y,
        }
    }

    /// Does a point on `room`'s plane lie inside the opening?
    fn in_opening(&self, room: Room, p: Vector) -> bool {
        let y = self.up(room, p);
        (0.0..=DOOR_H).contains(&y)
    }
}

/// Drops crate contacts on the wrong side of the doorway while the crate straddles it.
struct Clip<'a> {
    door: Door,
    kinds: &'a HashMap<ColliderHandle, Kind>,
    crate_collider: ColliderHandle,
    owner: Room,
    straddling: bool,
    dropped: AtomicUsize,
}

impl PhysicsHooks for Clip<'_> {
    fn filter_contact_pair(&self, ctx: &PairFilterContext) -> Option<SolverFlags> {
        // Only static slabs entirely beyond their own lip request the early filter.
        let other = if ctx.collider1 == self.crate_collider {
            ctx.collider2
        } else if ctx.collider2 == self.crate_collider {
            ctx.collider1
        } else {
            return Some(SolverFlags::COMPUTE_RIGID_IMPULSES);
        };
        if self.straddling && ctx.colliders[other].user_data == self.owner as u128 {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        Some(SolverFlags::COMPUTE_RIGID_IMPULSES)
    }

    fn modify_solver_contacts(&self, ctx: &mut ContactModificationContext) {
        if !self.straddling {
            return;
        }
        // The other collider, and whether its contact points are anchor2 or anchor1.
        let (other, second) = if ctx.collider1 == self.crate_collider {
            (ctx.collider2, true)
        } else if ctx.collider2 == self.crate_collider {
            (ctx.collider1, false)
        } else {
            return;
        };
        let Some(kind) = self.kinds.get(&other).copied() else {
            return;
        };
        let (region, keep_beyond) = match kind {
            Kind::Real(room) => (room, false),
            Kind::Proxy { region, .. } => (region, true),
        };
        if region != self.owner {
            return;
        }
        let door = self.door;
        let Some(rigid) = ctx.rigid_mut() else { return };
        let before = rigid.solver_contacts.len();
        rigid.solver_contacts.retain(|c| {
            // Judge by the point on the scenery: a speculative contact's crate point can
            // sit just across the plane from the surface it is about to touch.
            let p = if second { c.anchor2 } else { c.anchor1 };
            let s = door.beyond(region, p);
            if keep_beyond { s >= -1e-4 } else { s <= 1e-4 }
        });
        if before > rigid.solver_contacts.len() {
            self.dropped
                .fetch_add(before - rigid.solver_contacts.len(), Ordering::Relaxed);
        }
    }
}

#[derive(Default)]
struct Events(Mutex<Vec<CollisionEvent>>);

impl EventHandler for Events {
    fn handle_collision_event(
        &self,
        _: &RigidBodySet,
        _: &ColliderSet,
        event: CollisionEvent,
        _: Option<&ContactPair>,
    ) {
        self.0.lock().unwrap().push(event);
    }
    fn handle_contact_force_event(
        &self,
        _: Real,
        _: &RigidBodySet,
        _: &ColliderSet,
        _: &ContactPair,
        _: Real,
    ) {
    }
    fn handle_soft_body_tear_event(&self, _: &SoftBodySet, _: &SoftBodyTearEvent) {}
}

/// A deterministic small generator, so a seed names a run.
struct Lcg(u64);

impl Lcg {
    fn unit(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32) / ((1u64 << 24) as f32)
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
enum Push {
    None,
    FromA,
    FromB,
}

/// One run's parameters.
#[derive(Clone, Copy)]
struct Case {
    door: Door,
    push: Push,
    /// Crate centre along the doorway axis, in A's frame (0 = half through).
    start: f32,
    /// Pusher acceleration, metres per second squared.
    accel: f32,
    /// Put scenery behind each room's wall, where the other room is not.
    junk: bool,
}

struct Pusher {
    room: Room,
    body: RigidBodyHandle,
    proxy: Option<RigidBodyHandle>,
    /// Distance travelled toward the doorway and speed, in its own room's frame.
    travelled: f32,
    speed: f32,
    start: f32,
}

struct Sim {
    w: PhysicsWorld,
    case: Case,
    kinds: HashMap<ColliderHandle, Kind>,
    crate_body: RigidBodyHandle,
    crate_collider: ColliderHandle,
    owner: Room,
    pushers: Vec<Pusher>,
    events: Events,
    dropped: usize,
    tick: usize,
}

/// A box in a room's frame (authored in A's frame), from its corners.
fn slab(x0: f32, y0: f32, x1: f32, y1: f32) -> (Vector, Vector) {
    (
        Vector::new((x0 + x1) * 0.5, (y0 + y1) * 0.5),
        Vector::new((x1 - x0) * 0.5, (y1 - y0) * 0.5),
    )
}

fn room_pose(door: Door, room: Room) -> Pose {
    match room {
        Room::A => Pose::IDENTITY,
        Room::B => door.map,
    }
}

impl Sim {
    fn new(case: Case) -> Sim {
        Self::build(case, true)
    }

    fn build(case: Case, optimized: bool) -> Sim {
        let mut w = PhysicsWorld::default();
        w.integration_parameters.dt = DT;
        if optimized {
            w.physics_pipeline.set_stitch_static_contacts(true);
            // Recheck edges within a millimetre. The default 5 cm can delay an Exit.
            w.integration_parameters.normalized_contact_recycle_distance = 0.001;
        }
        w.gravity = Vector::ZERO;
        let mut kinds = HashMap::new();
        let scenery = InteractionGroups::new(SCENERY, Group::ALL, InteractionTestMode::And);
        let proxy = InteractionGroups::new(PROXY, STRADDLER, InteractionTestMode::And);
        let door = case.door;

        // Each room's scenery in its own frame (A's frame extended), placed by its pose.
        let mut real = Vec::new();
        let a = [
            slab(-ROOM_W - WALL, -WALL, 0.0, 0.0), // floor, under the wall too
            slab(-WALL, DOOR_H, 0.0, ROOM_H),      // lintel over the opening
            slab(-ROOM_W - WALL, 0.0, -ROOM_W, ROOM_H), // far wall
        ];
        let b = [
            slab(0.0, -WALL, ROOM_W + WALL, 0.0),
            slab(0.0, DOOR_H, WALL, ROOM_H),
            slab(ROOM_W, 0.0, ROOM_W + WALL, ROOM_H),
        ];
        for (room, slabs) in [(Room::A, &a[..]), (Room::B, &b[..])] {
            for &(centre, half) in slabs {
                real.push((room, centre, half, true));
            }
        }
        if case.junk {
            // Scenery of each room's own region behind its doorway wall, where the
            // other room is not. A straddling crate overlaps it and must not feel it.
            real.push((Room::A, Vector::new(1.6, 1.0), Vector::new(1.4, 1.5), false));
            real.push((
                Room::B,
                Vector::new(-1.6, 1.0),
                Vector::new(1.4, 1.5),
                false,
            ));
        }
        for (room, centre, half, near_door) in real {
            let pose = room_pose(door, room) * Pose::from_translation(centre);
            // Static slabs wholly on their own side never need a per-point clip.
            // The mapped copy has the same clearance on its side of the cut.
            let distance = match room {
                Room::A => centre.x,
                Room::B => -centre.x,
            };
            let clip = if !optimized || distance + half.x > 0. {
                ActiveHooks::MODIFY_SOLVER_CONTACTS
            } else {
                ActiveHooks::empty()
            };
            let fully_past = optimized && distance - half.x > 1e-4;
            let h = w.colliders.insert(
                ColliderBuilder::cuboid(half.x, half.y)
                    .user_data(room as u128)
                    .active_hooks(if fully_past {
                        ActiveHooks::FILTER_CONTACT_PAIRS
                    } else {
                        clip
                    })
                    .position(pose)
                    .friction(FRICTION)
                    .collision_groups(scenery)
                    .active_events(ActiveEvents::COLLISION_EVENTS),
            );
            kinds.insert(h, Kind::Real(room));
            if near_door && door.turned() {
                // Its copy in the other room's region, through the doorway.
                let copy = door.to(room) * pose;
                let region = room.other();
                let p = w.colliders.insert(
                    ColliderBuilder::cuboid(half.x, half.y)
                        .active_hooks(clip)
                        .position(copy)
                        .friction(FRICTION)
                        .collision_groups(proxy)
                        .active_events(ActiveEvents::COLLISION_EVENTS),
                );
                kinds.insert(p, Kind::Proxy { region, source: h });
            }
        }

        // The crate: one body, owned by A while its centre is on A's side.
        let start = Pose::from_translation(Vector::new(case.start, HALF));
        let owner = if case.start > 0.0 { Room::B } else { Room::A };
        let pose = room_pose(door, owner) * start;
        let (crate_body, crate_collider) = w.insert(
            RigidBodyBuilder::dynamic().pose(pose).can_sleep(false),
            ColliderBuilder::cuboid(HALF, HALF)
                .friction(FRICTION)
                .density(1.0)
                .collision_groups(InteractionGroups::new(
                    STRADDLER | SCENERY,
                    Group::ALL,
                    InteractionTestMode::And,
                ))
                .active_events(ActiveEvents::COLLISION_EVENTS),
        );

        let mut pushers = Vec::new();
        for room in [Room::A, Room::B] {
            let active = matches!(
                (case.push, room),
                (Push::FromA, Room::A) | (Push::FromB, Room::B)
            );
            if !active {
                continue;
            }
            // Pusher face starts against the crate's face, inside the doorway tunnel.
            let x = match room {
                Room::A => case.start - HALF - 0.25,
                Room::B => case.start + HALF + 0.25,
            };
            let shape = || {
                ColliderBuilder::cuboid(0.25, 0.75)
                    .active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS)
                    .friction(0.0)
                    .active_events(ActiveEvents::COLLISION_EVENTS)
            };
            let local = Pose::from_translation(Vector::new(x, 0.76));
            let (body, collider) = w.insert(
                RigidBodyBuilder::kinematic_position_based().pose(room_pose(door, room) * local),
                shape().collision_groups(scenery),
            );
            kinds.insert(collider, Kind::Real(room));
            let region = room.other();
            let proxy_body = door.turned().then(|| {
                let (body, proxy_collider) = w.insert(
                    RigidBodyBuilder::kinematic_position_based()
                        .pose(room_pose(door, region) * local),
                    shape().collision_groups(proxy),
                );
                kinds.insert(
                    proxy_collider,
                    Kind::Proxy {
                        region,
                        source: collider,
                    },
                );
                body
            });
            pushers.push(Pusher {
                room,
                body,
                proxy: proxy_body,
                travelled: 0.0,
                speed: 0.0,
                start: x,
            });
        }

        let mut sim = Sim {
            w,
            case,
            kinds,
            crate_body,
            crate_collider,
            owner,
            pushers,
            events: Events::default(),
            dropped: 0,
            tick: 0,
        };
        // Query geometry and first contacts, already clipped.
        sim.clipped(|w, hooks, events| w.detect_collisions(hooks, events));
        sim
    }

    /// The crate's pose in a room's frame (A's frame extended).
    fn crate_local(&self) -> Pose {
        let pose = *self.w.bodies[self.crate_body].position();
        room_pose(self.case.door, self.owner).inverse() * pose
    }

    /// The crate's linear velocity in its owner's frame.
    fn crate_velocity_local(&self) -> Vector {
        let v = self.w.bodies[self.crate_body].linvel();
        room_pose(self.case.door, self.owner).rotation.inverse() * v
    }

    /// Does the crate cross its owner's doorway plane inside the opening?
    fn straddling(&self) -> bool {
        let local = self.crate_local();
        let (lo, hi) = (local.translation.x - 0.75, local.translation.x + 0.75);
        lo < 0.0 && hi > 0.0 && local.translation.y < DOOR_H
    }

    /// Runs `f` on the world with the clip hook for the crate's current state.
    fn clipped(&mut self, f: impl FnOnce(&mut PhysicsWorld, &Clip, &Events)) {
        let hooks = Clip {
            door: self.case.door,
            kinds: &self.kinds,
            crate_collider: self.crate_collider,
            owner: self.owner,
            straddling: self.case.door.turned() && self.straddling(),
            dropped: AtomicUsize::new(0),
        };
        f(&mut self.w, &hooks, &self.events);
        self.dropped += hooks.dropped.into_inner();
    }

    fn step(&mut self) {
        let door = self.case.door;
        // Pushers: accelerate toward the doorway, stopping before they reach it.
        for p in &mut self.pushers {
            let limit = (p.start.abs() - 0.25).max(0.0);
            p.speed += self.case.accel * DT;
            p.travelled += p.speed * DT;
            if p.travelled >= limit {
                p.travelled = limit;
                p.speed = 0.0;
            }
            let dir = match p.room {
                Room::A => 1.0,
                Room::B => -1.0,
            };
            let local = Pose::from_translation(Vector::new(p.start + dir * p.travelled, 0.76));
            let real = room_pose(door, p.room) * local;
            let copy = room_pose(door, p.room.other()) * local;
            self.w.bodies[p.body].set_next_kinematic_position(real);
            if let Some(proxy) = p.proxy {
                self.w.bodies[proxy].set_next_kinematic_position(copy);
            }
        }
        // One gravity: the owner room's down, which is A's mapped through the doorway.
        let down = room_pose(door, self.owner).rotation * Vector::new(0.0, -G);
        let body = &mut self.w.bodies[self.crate_body];
        let m = body.mass();
        body.reset_forces(true);
        body.add_force(down * m, true);

        self.clipped(|w, hooks, events| w.step_with_events(hooks, events));

        // Ownership follows the centre: past the plane, the crate moves to the other room.
        let centre = self.w.bodies[self.crate_body].translation();
        if door.beyond(self.owner, centre) > 0.0 {
            if door.turned() {
                let to = door.to(self.owner);
                let body = &mut self.w.bodies[self.crate_body];
                let pose = to * *body.position();
                let v = to.rotation * body.linvel();
                body.set_position(pose, true);
                body.set_linvel(v, true);
            }
            self.owner = self.owner.other();
        }
        self.tick += 1;
    }

    /// Canonical id of a collider: a proxy stands for its source.
    fn canon(&self, h: ColliderHandle) -> ColliderHandle {
        match self.kinds.get(&h) {
            Some(Kind::Proxy { source, .. }) => *source,
            _ => h,
        }
    }

    /// Crate contact events this step, canonicalized, with a stop and a start of the same
    /// canonical pair in one step cancelling (that is a teleport, not a lifecycle).
    fn crate_events(&self) -> Vec<(ColliderHandle, bool)> {
        let raw = std::mem::take(&mut *self.events.0.lock().unwrap());
        let mut net: BTreeMap<(u32, u32), (ColliderHandle, i32)> = BTreeMap::new();
        for e in raw {
            let (a, b) = (e.collider1(), e.collider2());
            let other = if a == self.crate_collider {
                b
            } else if b == self.crate_collider {
                a
            } else {
                continue;
            };
            let c = self.canon(other);
            let entry = net.entry(c.into_raw_parts()).or_insert((c, 0));
            entry.1 += if e.started() { 1 } else { -1 };
        }
        net.values()
            .filter(|(_, n)| *n != 0)
            .map(|&(c, n)| (c, n > 0))
            .collect()
    }

    /// Deepest penetration of the crate into real scenery, measured without the hook:
    /// in each room, the crate at its pose in that room's region, counting only contact
    /// points on that room's side of the doorway.
    fn true_penetration(&self) -> f32 {
        let door = self.case.door;
        let crate_shape = self.w.colliders[self.crate_collider].shape();
        let own = *self.w.bodies[self.crate_body].position();
        let mut deepest = 0.0f32;
        for (h, kind) in &self.kinds {
            let Kind::Real(room) = *kind else { continue };
            let c = &self.w.colliders[*h];
            if c.parent().is_some() {
                continue; // pushers: kinematic, not scenery
            }
            let at = if room == self.owner {
                own
            } else {
                door.to(self.owner) * own
            };
            if let Ok(Some(contact)) =
                query::contact(&at, crate_shape, c.position(), c.shape(), 0.0)
            {
                let s = door.beyond(room, contact.point1);
                if contact.dist < 0.0 && s <= 1e-4 {
                    deepest = deepest.max(-contact.dist);
                }
            }
        }
        deepest
    }

    /// A ray through the doorway: cast in `room`'s region from `origin` along `dir` (both
    /// in the room's frame), crossing to the other room where it meets the opening.
    /// Returns the canonical collider hit and the total distance.
    fn cast(
        &self,
        mut room: Room,
        origin: Vector,
        dir: Vector,
        max: f32,
    ) -> Option<(ColliderHandle, f32)> {
        let door = self.case.door;
        let pose = room_pose(door, room);
        let mut o = pose * origin;
        let mut d = pose.rotation * dir;
        let mut travelled = 0.0;
        for _ in 0..4 {
            let left = max - travelled;
            // Where does the ray meet this room's doorway plane, inside the opening?
            let s0 = door.beyond(room, o);
            let s1 = door.beyond(room, o + d);
            let rate = s1 - s0;
            let plane = if rate > 1e-6 && s0 <= 0.0 {
                let t = -s0 / rate;
                (t <= left && door.in_opening(room, o + d * t)).then_some(t)
            } else {
                None
            };
            let reach = plane.unwrap_or(left);
            let ray = Ray::new(o, d);
            let skip_crate = |h: ColliderHandle, _: &Collider| {
                h != self.crate_collider && !matches!(self.kinds.get(&h), Some(Kind::Proxy { .. }))
            };
            let mut best = self.w.cast_ray(
                &ray,
                reach,
                true,
                QueryFilter::default().predicate(&skip_crate),
            );
            // The crate, at its pose in this region, counts only on this room's side.
            let at = if room == self.owner {
                *self.w.bodies[self.crate_body].position()
            } else {
                door.to(self.owner) * *self.w.bodies[self.crate_body].position()
            };
            let shape = self.w.colliders[self.crate_collider].shape();
            if let Some(t) = shape.cast_ray(&at, &ray, reach, true)
                && door.beyond(room, o + d * t) <= 1e-4
                && best.is_none_or(|b| t < b.1)
            {
                best = Some((self.crate_collider, t));
            }
            if let Some((h, t)) = best {
                return Some((self.canon(h), travelled + t));
            }
            let t = plane?;
            travelled += t;
            let to = door.to(room);
            o = to * (o + d * t);
            d = to.rotation * d;
            room = room.other();
        }
        None
    }

    /// A ball overlap in `room`'s frame. Only a ball wholly on one side of the doorway
    /// plane is answered; the crate counts where its part in this room is.
    fn overlap(&self, room: Room, centre: Vector, radius: f32) -> Vec<ColliderHandle> {
        let door = self.case.door;
        let pose = room_pose(door, room) * Pose::from_translation(centre);
        let ball = Ball::new(radius);
        let in_room = door.beyond(room, pose.translation) + radius <= 0.0;
        let skip = |h: ColliderHandle, _: &Collider| {
            h != self.crate_collider && !matches!(self.kinds.get(&h), Some(Kind::Proxy { .. }))
        };
        let mut hits: Vec<_> = self
            .w
            .intersect_shape(pose, &ball, QueryFilter::default().predicate(&skip))
            .map(|(h, _)| self.canon(h))
            .collect();
        let own = *self.w.bodies[self.crate_body].position();
        let at = if room == self.owner {
            own
        } else {
            door.to(self.owner) * own
        };
        let shape = self.w.colliders[self.crate_collider].shape();
        let touches =
            query::intersection_test(&pose, &ball, &at, shape).is_ok_and(|i| i.intersecting);
        // Outside this room (behind its doorway wall) the crate's far part is elsewhere.
        if touches && (in_room || room == self.owner && !self.straddling()) {
            hits.push(self.crate_collider);
        }
        hits.sort_by_key(|h| h.into_raw_parts());
        hits
    }
}

fn rotated() -> Door {
    // B's region a quarter turn from A's, far away.
    Door {
        map: Pose::new(Vector::new(60.0, 25.0), std::f32::consts::FRAC_PI_2),
    }
}

fn shared() -> Door {
    Door {
        map: Pose::IDENTITY,
    }
}

fn case(door: Door, push: Push, seed: u64, junk: bool) -> Case {
    let mut r = Lcg(seed);
    Case {
        door,
        push,
        start: r.range(-0.05, 0.05),
        accel: r.range(1.8, 2.2),
        junk,
    }
}

/// What one run produced, in the rooms' own frames so runs compare directly.
struct Trace {
    poses: Vec<(Room, Pose)>,
    velocity: Vec<Vector>,
    events: Vec<(usize, ColliderHandle, bool)>,
    penetration: f32,
    dropped: usize,
    teleports: usize,
}

fn trace(c: Case) -> (Sim, Trace) {
    let mut sim = Sim::new(c);
    let mut t = Trace {
        poses: Vec::new(),
        velocity: Vec::new(),
        events: Vec::new(),
        penetration: 0.0,
        dropped: 0,
        teleports: 0,
    };
    let mut owner = sim.owner;
    for _ in 0..TICKS {
        sim.step();
        if sim.owner != owner {
            t.teleports += 1;
            owner = sim.owner;
        }
        let pose = sim.crate_local();
        t.poses.push((sim.owner, pose));
        t.velocity.push(sim.crate_velocity_local());
        for (h, started) in sim.crate_events() {
            t.events.push((sim.tick, h, started));
        }
        // Settled ticks only: skip the first half second of each run.
        if sim.tick > 30 {
            t.penetration = t.penetration.max(sim.true_penetration());
        }
    }
    t.dropped = sim.dropped;
    (sim, t)
}

/// Names a collider by what it is, so two runs' events compare across handles.
fn label(sim: &Sim, h: ColliderHandle) -> String {
    let c = &sim.w.colliders[h];
    let room = match sim.kinds.get(&h) {
        Some(Kind::Real(r)) => format!("{r:?}"),
        _ => "?".into(),
    };
    let local = room_pose(
        sim.case.door,
        match sim.kinds.get(&h) {
            Some(Kind::Real(r)) => *r,
            _ => Room::A,
        },
    )
    .inverse()
        * *c.position();
    format!(
        "{room}@({:.2},{:.2})",
        local.translation.x, local.translation.y
    )
}

/// The rotated doorway reproduces the shared-frame run: same path, same contacts in the
/// same order, no extra Enter or Exit, nothing sinking into the floor.
#[test]
fn rotated_doorway_matches_the_shared_frame() {
    let mut worst_pos = 0.0f32;
    let mut worst_pen = 0.0f32;
    for push in [Push::None, Push::FromA, Push::FromB] {
        for seed in SEEDS {
            let (ss, s) = trace(case(shared(), push, seed, false));
            let (rs, r) = trace(case(rotated(), push, seed, true));
            let mut dev = 0.0f32;
            for ((so, sp), (ro, rp)) in s.poses.iter().zip(&r.poses) {
                assert_eq!(so, ro, "{push:?} seed {seed}: owner");
                dev = dev.max((sp.translation - rp.translation).length());
                dev = dev.max((sp.rotation.angle() - rp.rotation.angle()).abs());
            }
            let se: Vec<_> = s
                .events
                .iter()
                .map(|(t, h, on)| (*t, label(&ss, *h), *on))
                .collect();
            let re: Vec<_> = r
                .events
                .iter()
                .map(|(t, h, on)| (*t, label(&rs, *h), *on))
                .collect();
            assert_eq!(se, re, "{push:?} seed {seed}: contact lifecycle");
            // No canonical pair enters twice without exiting between.
            let mut open: HashMap<String, bool> = HashMap::new();
            for (_, l, on) in &re {
                let was = open.insert(l.clone(), *on).unwrap_or(false);
                assert_ne!(was, *on, "{push:?} seed {seed}: {l} repeated {on}");
            }
            println!(
                "{push:?} seed {seed}: end x {:+.3} ({:?}), dev {dev:.2e}, events {}, \
                 penetration shared {:.4} rotated {:.4}, clip rejections {}, teleports {}",
                r.poses.last().unwrap().1.translation.x,
                r.poses.last().unwrap().0,
                re.len(),
                s.penetration,
                r.penetration,
                r.dropped,
                r.teleports,
            );
            worst_pos = worst_pos.max(dev);
            worst_pen = worst_pen.max(r.penetration).max(s.penetration);
            assert!(dev < 1e-3, "{push:?} seed {seed}: path deviates {dev}");
            assert!(
                r.penetration <= 0.02 * 2.0 * HALF,
                "penetration {}",
                r.penetration
            );
            if push == Push::None {
                // Resting half through, both floors and nothing else hold the crate.
                assert!(r.dropped > 0, "junk overlapped and was clipped");
            }
        }
    }
    println!("worst path deviation {worst_pos:.2e}, worst penetration {worst_pen:.4} (gate 0.02)");
}

/// Keep the original solver and per-point clip as an independent lifecycle control.
#[test]
fn optimized_steps_match_unstitched_contacts_and_per_point_clipping() {
    for push in [Push::None, Push::FromA, Push::FromB] {
        for seed in SEEDS {
            let c = case(rotated(), push, seed, true);
            let mut reference = Sim::build(c, false);
            let mut fast = Sim::new(c);
            for tick in 1..=TICKS {
                reference.step();
                fast.step();
                assert_eq!(
                    fast.crate_events(),
                    reference.crate_events(),
                    "{push:?} {seed} {tick}"
                );
                assert_eq!(fast.owner, reference.owner);
                let (a, b) = (fast.crate_local(), reference.crate_local());
                assert!(
                    (a.translation - b.translation).length() < 1e-3,
                    "{push:?} {seed} {tick}"
                );
                assert!((a.rotation.angle() - b.rotation.angle()).abs() < 1e-3);
            }
        }
    }
}

#[test]
fn both_floors_keep_their_own_impulses() {
    for seed in SEEDS {
        let mut sim = Sim::new(case(rotated(), Push::None, seed, true));
        for _ in 0..60 {
            sim.step();
        }
        let mut loads = Vec::new();
        for pair in sim
            .w
            .narrow_phase
            .contact_pairs()
            .filter(|p| p.has_any_active_contact())
        {
            let m = &pair.manifolds()[0];
            assert_eq!(m.data.solver_contacts.len(), 2);
            assert_eq!(m.points.iter().filter(|p| p.data.impulse > 0.).count(), 1);
            loads.push(pair.total_impulse_magnitude());
        }
        assert_eq!(loads.len(), 2);
        let expected = sim.w.bodies[sim.crate_body].mass() * G * DT * 0.5;
        for load in loads {
            assert!((load - expected).abs() < 1e-4, "{load} vs {expected}");
        }
        assert!(!sim.w.bodies[sim.crate_body].is_sleeping());
    }
}

#[test]
fn gaps_and_different_materials_keep_separate_constraints() {
    for gap in [true, false] {
        let make = |stitch| {
            let mut sim = Sim::build(case(shared(), Push::None, 1, false), false);
            sim.w.physics_pipeline.set_stitch_static_contacts(stitch);
            for (h, collider) in sim.w.colliders.iter_mut() {
                if matches!(sim.kinds.get(&h), Some(Kind::Real(Room::B))) {
                    if gap {
                        collider.set_translation(collider.translation() + Vector::new(0.01, 0.));
                    } else {
                        collider.set_friction(0.1);
                    }
                }
            }
            sim
        };
        let mut fast = make(true);
        let mut reference = make(false);
        for _ in 0..60 {
            fast.step();
            reference.step();
            assert_eq!(fast.crate_local(), reference.crate_local());
            assert_eq!(
                fast.crate_velocity_local(),
                reference.crate_velocity_local()
            );
        }
    }
}

/// Without the clip, the scenery behind the wall throws the crate: the hook is what
/// keeps a straddler out of the owner region's own geometry past the opening.
#[test]
fn without_the_clip_scenery_behind_the_wall_interferes() {
    let c = case(rotated(), Push::None, 1, true);
    let mut sim = Sim::new(c);
    let start = sim.crate_local();
    for _ in 0..120 {
        // Step with no hook at all.
        let door = sim.case.door;
        let down = room_pose(door, sim.owner).rotation * Vector::new(0.0, -G);
        let body = &mut sim.w.bodies[sim.crate_body];
        let m = body.mass();
        body.reset_forces(true);
        body.add_force(down * m, true);
        sim.w.step_with_events(&(), &());
    }
    let moved = (sim.crate_local().translation - start.translation).length();
    println!("unclipped crate moved {moved:.3}");
    assert!(
        moved > 0.1,
        "overlapping scenery should push an unclipped crate"
    );
}

/// Pushes from either side move the crate alike: the crate's acceleration along the
/// push, read in the pushing room's frame, matches the shared-frame run and the other side.
#[test]
fn pushes_from_either_side_agree() {
    for seed in SEEDS {
        let mut accel = BTreeMap::new();
        for (door_name, door) in [("shared", shared()), ("rotated", rotated())] {
            for push in [Push::FromA, Push::FromB] {
                let c = case(door, push, seed, door_name == "rotated");
                let (_, t) = trace(c);
                // Mean acceleration over the pusher's first 0.3 s, along its direction.
                let dir = if push == Push::FromA { 1.0 } else { -1.0 };
                let (i0, i1) = (3, 18);
                let dv = (t.velocity[i1].x - t.velocity[i0].x) * dir;
                let a = dv / ((i1 - i0) as f32 * DT);
                accel.insert((door_name, push), (a, c.accel));
            }
        }
        let (aa, want) = accel[&("rotated", Push::FromA)];
        let (ab, _) = accel[&("rotated", Push::FromB)];
        let (sa, _) = accel[&("shared", Push::FromA)];
        let (sb, _) = accel[&("shared", Push::FromB)];
        println!(
            "seed {seed}: pusher {want:.3}; rotated A {aa:.3} B {ab:.3}; shared A {sa:.3} B {sb:.3}"
        );
        let rel = |x: f32, y: f32| (x - y).abs() / y.abs().max(1e-6);
        assert!(rel(ab, aa) < 0.05, "B push vs A push");
        assert!(
            rel(aa, sa) < 0.05 && rel(ab, sb) < 0.05,
            "rotated vs shared"
        );
        assert!(rel(aa, want) < 0.05, "crate follows the pusher");
    }
}

/// Rays and overlaps from either room find the crate itself, never a proxy, at the
/// analytic distance through the doorway; scenery behind a wall sees no crate.
#[test]
fn queries_from_either_side_agree() {
    let mut worst = 0.0f32;
    for seed in SEEDS {
        let c = case(rotated(), Push::None, seed, true);
        let (sim, _) = trace(c);
        let x = sim.crate_local().translation.x;
        // Through the opening from deep in A, and from deep in B.
        let from_a = sim.cast(
            Room::A,
            Vector::new(-10.0, 0.5),
            Vector::new(1.0, 0.0),
            40.0,
        );
        let from_b = sim.cast(
            Room::B,
            Vector::new(10.0, 0.5),
            Vector::new(-1.0, 0.0),
            40.0,
        );
        let (ha, da) = from_a.expect("ray from A hits");
        let (hb, db) = from_b.expect("ray from B hits");
        let (wa, wb) = ((x - HALF) + 10.0, 10.0 - (x + HALF));
        println!(
            "seed {seed}: crate x {x:+.4}; from A {da:.4} (analytic {wa:.4}), from B {db:.4} (analytic {wb:.4})"
        );
        assert_eq!(ha, sim.crate_collider, "A ray returns the crate");
        assert_eq!(
            hb, sim.crate_collider,
            "B ray returns the crate, not a copy"
        );
        worst = worst.max((da - wa).abs()).max((db - wb).abs());
        assert!((da - wa).abs() < 0.01 && (db - wb).abs() < 0.01);

        // A ray that runs past the crate's height crosses the opening and hits B's far wall.
        let over = sim.cast(
            Room::A,
            Vector::new(-10.0, 1.5),
            Vector::new(1.0, 0.0),
            60.0,
        );
        let (h, d) = over.expect("ray reaches B's far wall");
        assert!((d - (10.0 + ROOM_W)).abs() < 0.01, "far wall at {d}");
        assert!(matches!(sim.kinds.get(&h), Some(Kind::Real(Room::B))));

        // Overlaps: the crate from each room's side; behind A's wall, only A's scenery.
        let crate_only = vec![sim.crate_collider];
        assert_eq!(
            sim.overlap(Room::A, Vector::new(-0.25, 0.5), 0.2),
            crate_only
        );
        assert_eq!(
            sim.overlap(Room::B, Vector::new(0.25, 0.5), 0.2),
            crate_only
        );
        let behind = sim.overlap(Room::A, Vector::new(0.3, 0.5), 0.2);
        assert!(
            !behind.contains(&sim.crate_collider),
            "behind the wall: {behind:?}"
        );
        assert_eq!(behind.len(), 1, "A's scenery behind the wall");
    }
    println!("worst query error {worst:.2e} (gate 0.01)");
}

/// Cost of one straddling crate against the same crate fully inside A, and against the
/// same straddle through an ordinary shared-frame doorway (which already has two floor
/// contacts). Timings are only held to the gate in release builds; debug prints them.
#[test]
fn straddling_costs_little_more_than_inside() {
    let scene = |door: Door, junk: bool, offset: f32, seed| {
        let mut c = case(door, Push::None, seed, junk);
        c.start += offset;
        Sim::new(c)
    };
    let sample = |sim: &mut Sim, times: &mut Vec<f64>, ticks| {
        for _ in 0..ticks {
            let t0 = Instant::now();
            sim.step();
            times.push(t0.elapsed().as_secs_f64());
        }
    };
    let mut warmup = Vec::new();
    for seed in SEEDS {
        sample(&mut scene(rotated(), true, 0., seed), &mut warmup, TICKS);
    }

    // Rotate short batches so CPU frequency changes affect all three scenes.
    const BATCH: usize = 60;
    let mut rounds = Vec::new();
    for round in 0..5 {
        let mut times: [Vec<f64>; 3] =
            std::array::from_fn(|_| Vec::with_capacity(SEEDS.len() * TICKS));
        for seed in SEEDS {
            let mut sims = [
                scene(rotated(), true, -6., seed),
                scene(shared(), false, 0., seed),
                scene(rotated(), true, 0., seed),
            ];
            for (batch, tick) in (0..TICKS).step_by(BATCH).enumerate() {
                for lane in 0..3 {
                    let i = (round + batch + lane) % 3;
                    sample(&mut sims[i], &mut times[i], BATCH.min(TICKS - tick));
                }
            }
        }
        let [inside, shared, turned] = times.map(|mut all| {
            all.sort_by(f64::total_cmp);
            all[all.len() / 2]
        });
        rounds.push((turned / inside, turned / shared, inside, shared, turned));
    }
    rounds.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (vs_inside, vs_shared, inside, shared, turned) = rounds[2];
    println!(
        "median step: inside {:.2} us, shared-frame straddle {:.2} us, rotated straddle {:.2} us; \
         rotated/inside {vs_inside:.3} (study gate 1.15), rotated/shared {vs_shared:.3} (held to 1.15)",
        inside * 1e6,
        shared * 1e6,
        turned * 1e6
    );
    if !cfg!(debug_assertions) {
        assert!(
            vs_inside <= 1.15,
            "the doorway costs {vs_inside:.3}x a crate fully inside"
        );
        assert!(
            vs_shared <= 1.15,
            "the doorway costs {vs_shared:.3}x a plain straddle"
        );
    }
}
