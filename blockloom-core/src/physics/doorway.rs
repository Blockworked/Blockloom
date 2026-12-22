//! Doorways between rooms whose frames differ (study 027).
//!
//! A doorway joins an opening in room A to an opening in room B. The two openings
//! face each other through it, so walking out of A's opening walks into B's, even
//! when B's region is turned or placed anywhere else in the world. A body half
//! through stays one body: the room its centre is in owns it, the other room's
//! scenery near the opening is copied into the owner's region as proxy colliders,
//! and contacts on the wrong side of the opening plane are dropped. Everything here
//! is the pure part of that: the map between the two regions, which side of the
//! plane a point is on, the clip rule, a ray split into legs through the opening,
//! and the contact identity that keeps a proxy and its source one pair.
//!
//! For 3D see `doorway3`. The 2D probe ran with one gravity, B's "down" being A's mapped through
//! the doorway; in a level every room falls the world's way, so a doorway between edges
//! that face differently turns "down" for a body as it changes owner.
//! `blockloom-physics-probes/tests/doorway.rs` is the headless test this follows.

use glam::Vec2;
use std::collections::{BTreeMap, HashMap};

use super::ColliderId;
use crate::tilemap::{RoomBounds, RoomDoorway, RoomEdge};

/// Tolerance for "on the plane", in world units.
pub const PLANE_EPSILON: f32 = 1e-4;

/// A 2D rigid motion: turn by `angle` radians, then move by `translation`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Frame2 {
    pub angle: f32,
    pub translation: Vec2,
}

impl Frame2 {
    pub const IDENTITY: Frame2 = Frame2 {
        angle: 0.0,
        translation: Vec2::ZERO,
    };

    pub fn new(translation: Vec2, angle: f32) -> Self {
        Self { angle, translation }
    }

    pub fn rotate(&self, v: Vec2) -> Vec2 {
        Vec2::from_angle(self.angle).rotate(v)
    }

    pub fn point(&self, p: Vec2) -> Vec2 {
        self.rotate(p) + self.translation
    }

    pub fn inverse(&self) -> Frame2 {
        let back = Vec2::from_angle(-self.angle).rotate(-self.translation);
        Frame2::new(back, -self.angle)
    }

    /// `self` after `inner`: `self.then(inner).point(p) == self.point(inner.point(p))`.
    pub fn then(&self, inner: &Frame2) -> Frame2 {
        Frame2::new(
            self.point(inner.translation),
            wrap(self.angle + inner.angle),
        )
    }

    /// Is this the identity, so both rooms already share a frame?
    pub fn is_identity(&self) -> bool {
        wrap(self.angle).abs() < 1e-6 && self.translation.length() < 1e-6
    }
}

fn wrap(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

/// One room's side of a doorway.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Side {
    A,
    B,
}

impl Side {
    pub fn other(self) -> Side {
        match self {
            Side::A => Side::B,
            Side::B => Side::A,
        }
    }
}

/// An opening in a room's wall: its centre, the direction out of the room (radians)
/// and how wide it is along the wall.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Opening {
    pub centre: Vec2,
    pub facing: f32,
    pub width: f32,
}

impl Opening {
    /// The opening's own frame: x out of the room, y along the wall.
    pub fn frame(&self) -> Frame2 {
        Frame2::new(self.centre, self.facing)
    }
}

/// Two openings joined back to back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Doorway {
    pub a: Opening,
    pub b: Opening,
}

impl Doorway {
    pub fn opening(&self, side: Side) -> &Opening {
        match side {
            Side::A => &self.a,
            Side::B => &self.b,
        }
    }

    /// Takes a point of `from`'s region to where it is in the other room's region.
    /// A step out of one opening is a step in through the other, so the frames meet
    /// turned half way round.
    pub fn map(&self, from: Side) -> Frame2 {
        let (out, into) = (self.opening(from), self.opening(from.other()));
        into.frame()
            .then(&Frame2::new(Vec2::ZERO, std::f32::consts::PI))
            .then(&out.frame().inverse())
    }

    /// True when the doorway is an ordinary opening in one shared frame: nothing needs
    /// copying through it.
    pub fn is_plain(&self) -> bool {
        self.a.centre == self.b.centre && (self.a.facing - self.b.facing).cos() == -1.0
            || self.map(Side::A).is_identity()
    }

    /// How far `p` (a point in `side`'s region) is past that side's opening plane:
    /// positive beyond it, negative inside the room.
    pub fn beyond(&self, side: Side, p: Vec2) -> f32 {
        let opening = self.opening(side);
        (p - opening.centre).dot(Vec2::from_angle(opening.facing))
    }

    /// Where `p` is along `side`'s opening, from its centre.
    pub fn along(&self, side: Side, p: Vec2) -> f32 {
        let opening = self.opening(side);
        (p - opening.centre).dot(Vec2::from_angle(opening.facing).perp())
    }

    /// Does a point on `side`'s plane fall inside the opening?
    pub fn in_opening(&self, side: Side, p: Vec2) -> bool {
        self.along(side, p).abs() <= self.opening(side).width * 0.5 + PLANE_EPSILON
    }

    /// Distance to the opening along a unit ray leaving this room.
    pub fn exit_distance(&self, side: Side, origin: Vec2, dir: Vec2, length: f32) -> Option<f32> {
        let s = self.beyond(side, origin);
        let rate = self.opening(side).frame().inverse().rotate(dir).x;
        (rate > 1e-6 && s <= PLANE_EPSILON)
            .then(|| (-s / rate).max(0.0))
            .filter(|t| *t <= length && self.in_opening(side, origin + dir * *t))
    }

    /// Test a scenery anchor without constructing a collider id in the solver.
    pub fn keep_anchor(&self, side: Side, proxy: bool, point: Vec2) -> bool {
        let s = self.beyond(side, point);
        if proxy {
            s >= -PLANE_EPSILON
        } else {
            s <= PLANE_EPSILON
        }
    }

    /// Is a body whose extent is `centre` plus or minus `half` (in its frame axes,
    /// given as the projection radius onto the opening's normal and along it) half
    /// through `side`'s opening?
    pub fn straddles(
        &self,
        side: Side,
        centre: Vec2,
        normal_radius: f32,
        along_radius: f32,
    ) -> bool {
        let s = self.beyond(side, centre);
        let t = self.along(side, centre);
        let w = self.opening(side).width * 0.5;
        s - normal_radius < 0.0 && s + normal_radius > 0.0 && t.abs() - along_radius < w
    }

    /// The side that owns a body whose centre is `centre` (a point in `owner`'s region):
    /// the same owner, or the other once the centre is past the plane.
    pub fn owner_after(&self, owner: Side, centre: Vec2) -> Side {
        if self.beyond(owner, centre) > 0.0 {
            owner.other()
        } else {
            owner
        }
    }
}

/// The opening `edge` of a room makes, `offset` along it from its middle (right or
/// up) and `width` across, slid back inside the edge if it would hang off a corner.
pub fn room_opening(bounds: &RoomBounds, edge: RoomEdge, offset: f32, width: f32) -> Opening {
    let (min, max) = (
        Vec2::new(bounds.min[0], bounds.min[1]),
        Vec2::new(bounds.max[0], bounds.max[1]),
    );
    let mid = (min + max) * 0.5;
    let half = (max - min) * 0.5;
    let (along_half, facing) = match edge {
        RoomEdge::Right | RoomEdge::Left => (
            half.y,
            if edge == RoomEdge::Right {
                0.0
            } else {
                std::f32::consts::PI
            },
        ),
        RoomEdge::Top | RoomEdge::Bottom => (
            half.x,
            if edge == RoomEdge::Top {
                std::f32::consts::FRAC_PI_2
            } else {
                -std::f32::consts::FRAC_PI_2
            },
        ),
    };
    let width = width.min(along_half * 2.0).max(0.0);
    let room = (along_half - width * 0.5).max(0.0);
    let offset = offset.clamp(-room, room);
    let centre = match edge {
        RoomEdge::Right => Vec2::new(max.x, mid.y + offset),
        RoomEdge::Left => Vec2::new(min.x, mid.y + offset),
        RoomEdge::Top => Vec2::new(mid.x + offset, max.y),
        RoomEdge::Bottom => Vec2::new(mid.x + offset, min.y),
    };
    Opening {
        centre,
        facing,
        width,
    }
}

/// The doorway a room's link makes from room `a` (the one holding the link) into
/// room `b`. Both openings take the link's width, trimmed to the shorter edge.
pub fn room_doorway(a: &RoomBounds, b: &RoomBounds, link: &RoomDoorway) -> Doorway {
    let first = room_opening(a, link.edge, link.offset, link.width);
    let second = room_opening(b, link.to_edge, link.to_offset, link.width);
    let width = first.width.min(second.width);
    Doorway {
        a: Opening { width, ..first },
        b: Opening { width, ..second },
    }
}

/// What a collider in a doorway's world stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    /// A room's own collider, in that room's region.
    Real(Side),
    /// A copy of `source`, a collider of the other room, placed in `region` through the
    /// doorway. It only counts past `region`'s opening plane.
    Proxy { region: Side, source: ColliderId },
}

impl Placement {
    pub fn region(&self) -> Side {
        match self {
            Placement::Real(side) => *side,
            Placement::Proxy { region, .. } => *region,
        }
    }
}

/// Should a straddling body owned by `owner` keep a contact with a collider placed at
/// `placement`? `point` is the contact point on that collider's surface (not on the
/// body: a speculative contact's body point can sit just across the plane from the
/// surface it is about to reach). Contacts with the other region are not clipped.
pub fn keep_contact(door: &Doorway, owner: Side, placement: &Placement, point: Vec2) -> bool {
    let region = placement.region();
    if region != owner {
        return true;
    }
    door.keep_anchor(region, matches!(placement, Placement::Proxy { .. }), point)
}

/// One straight part of a ray that may pass through a doorway: where it runs, in which
/// side's region, and how far along the whole ray it starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leg {
    pub side: Side,
    pub origin: Vec2,
    pub dir: Vec2,
    /// Distance along the whole ray where this leg starts.
    pub start: f32,
    /// How long this leg is.
    pub length: f32,
    /// True when the leg ends at the opening and the ray carries on in the next leg.
    pub crosses: bool,
}

/// The most times one ray passes through the doorway. One doorway in a straight line
/// can only be crossed once each way, so two covers it.
pub const MAX_CROSSINGS: usize = 2;

/// Splits a ray (in `side`'s region, `dir` a unit vector) into legs, each ending where
/// it meets an opening plane inside the opening. A caller casts each leg in turn and
/// stops at the first hit; a hit's distance is `leg.start` plus its distance in the leg.
pub fn legs(door: &Doorway, side: Side, origin: Vec2, dir: Vec2, max: f32) -> Vec<Leg> {
    let mut out = Vec::new();
    let (mut side, mut o, mut d, mut start) = (side, origin, dir, 0.0f32);
    for crossing in 0..=MAX_CROSSINGS {
        let left = max - start;
        if left <= 0.0 {
            break;
        }
        let hit = if crossing < MAX_CROSSINGS {
            door.exit_distance(side, o, d, left)
        } else {
            None
        };
        let length = hit.unwrap_or(left);
        out.push(Leg {
            side,
            origin: o,
            dir: d,
            start,
            length,
            crosses: hit.is_some(),
        });
        let Some(t) = hit else { break };
        let to = door.map(side);
        o = to.point(o + d * t);
        d = to.rotate(d);
        start += t;
        side = side.other();
    }
    out
}

/// Maps proxy colliders to the colliders they copy, so a contact or a query hit with
/// a proxy is reported as the real thing.
#[derive(Debug, Clone, Default)]
pub struct ProxyIds {
    source: HashMap<ColliderId, ColliderId>,
}

impl ProxyIds {
    pub fn insert(&mut self, proxy: ColliderId, source: ColliderId) {
        self.source.insert(proxy, source);
    }

    pub fn remove(&mut self, proxy: &ColliderId) {
        self.source.remove(proxy);
    }

    pub fn is_proxy(&self, id: &ColliderId) -> bool {
        self.source.contains_key(id)
    }

    /// The collider `id` stands for: its source if it is a proxy, else itself.
    pub fn canon<'a>(&'a self, id: &'a ColliderId) -> &'a ColliderId {
        self.source.get(id).unwrap_or(id)
    }
}

/// Collects one tick's raw contact transitions by canonical pair and nets them, so a
/// body handed through a doorway (its old pair stops and the proxy's or source's pair
/// starts in the same tick) makes no Exit and Enter. What comes out goes to the
/// [`super::ContactTracker`] unchanged.
#[derive(Debug, Clone, Default)]
pub struct Handover {
    net: BTreeMap<(ColliderId, ColliderId), i32>,
}

impl Handover {
    fn key(ids: &ProxyIds, a: &ColliderId, b: &ColliderId) -> (ColliderId, ColliderId) {
        let (a, b) = (ids.canon(a).clone(), ids.canon(b).clone());
        if a <= b { (a, b) } else { (b, a) }
    }

    pub fn started(&mut self, ids: &ProxyIds, a: &ColliderId, b: &ColliderId) {
        *self.net.entry(Self::key(ids, a, b)).or_default() += 1;
    }

    pub fn stopped(&mut self, ids: &ProxyIds, a: &ColliderId, b: &ColliderId) {
        *self.net.entry(Self::key(ids, a, b)).or_default() -= 1;
    }

    /// The tick's net transitions in pair order: `true` for started, `false` for stopped.
    /// Pairs that stopped and started again cancel.
    pub fn finish(&mut self) -> Vec<(ColliderId, ColliderId, bool)> {
        std::mem::take(&mut self.net)
            .into_iter()
            .filter(|(_, n)| *n != 0)
            .map(|((a, b), n)| (a, b, n > 0))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    fn close(a: Vec2, b: Vec2) -> bool {
        (a - b).length() < 1e-4
    }

    fn room(min: [f32; 2], max: [f32; 2]) -> RoomBounds {
        RoomBounds {
            min: [min[0], min[1], f32::NEG_INFINITY],
            max: [max[0], max[1], f32::INFINITY],
        }
    }

    #[test]
    fn a_room_link_joins_the_edges_it_names() {
        // A hall's right wall opens into a shaft's floor, a quarter turn.
        let hall = room([-640.0, -360.0], [640.0, 360.0]);
        let shaft = room([2000.0, 0.0], [2400.0, 1000.0]);
        let link = RoomDoorway {
            to: "shaft".into(),
            edge: RoomEdge::Right,
            offset: -300.0,
            to_edge: RoomEdge::Bottom,
            to_offset: 0.0,
            width: 128.0,
        };
        let door = room_doorway(&hall, &shaft, &link);
        // The opening is slid up off the corner so all 128 fit.
        assert!(close(door.a.centre, Vec2::new(640.0, -296.0)));
        assert!(close(door.b.centre, Vec2::new(2200.0, 0.0)));
        // Walking right out of the hall is walking up out of the shaft's floor.
        let map = door.map(Side::A);
        assert!(close(
            map.point(Vec2::new(650.0, -296.0)),
            Vec2::new(2200.0, 10.0)
        ));
        assert!(close(map.rotate(Vec2::X), Vec2::Y));
        assert!(!door.is_plain());
        // A width wider than the shaft's floor is trimmed on both sides.
        let wide = room_doorway(
            &hall,
            &shaft,
            &RoomDoorway {
                width: 900.0,
                ..link
            },
        );
        assert_eq!(wide.a.width, 400.0);
        assert_eq!(wide.b.width, 400.0);
    }

    /// Room A is x < 0 with its opening at the origin facing +x; room B, authored the
    /// same way facing -x, sits a quarter turn round at (60, 25), as in the probe.
    fn turned() -> Doorway {
        let b_pose = Frame2::new(Vec2::new(60.0, 25.0), FRAC_PI_2);
        Doorway {
            a: Opening {
                centre: Vec2::new(0.0, 1.0),
                facing: 0.0,
                width: 2.0,
            },
            b: Opening {
                centre: b_pose.point(Vec2::new(0.0, 1.0)),
                facing: wrap(b_pose.angle + PI),
                width: 2.0,
            },
        }
    }

    fn plain() -> Doorway {
        Doorway {
            a: Opening {
                centre: Vec2::new(0.0, 1.0),
                facing: 0.0,
                width: 2.0,
            },
            b: Opening {
                centre: Vec2::new(0.0, 1.0),
                facing: PI,
                width: 2.0,
            },
        }
    }

    #[test]
    fn back_to_back_openings_in_one_frame_are_plain() {
        assert!(plain().is_plain());
        assert!(!turned().is_plain());
    }

    #[test]
    fn the_map_carries_a_point_through_and_back() {
        let d = turned();
        let p = Vec2::new(0.3, 0.5);
        let there = d.map(Side::A).point(p);
        // B was placed by a quarter turn about its own frame, then moved.
        assert!(close(
            there,
            Frame2::new(Vec2::new(60.0, 25.0), FRAC_PI_2).point(p)
        ));
        assert!(close(d.map(Side::B).point(there), p));
        // Past A's plane is inside B's room.
        assert!(d.beyond(Side::A, p) > 0.0);
        assert!(d.beyond(Side::B, there) < 0.0);
        assert!((d.beyond(Side::A, p) + d.beyond(Side::B, there)).abs() < 1e-4);
    }

    #[test]
    fn ownership_follows_the_centre() {
        let d = turned();
        assert_eq!(d.owner_after(Side::A, Vec2::new(-0.01, 0.5)), Side::A);
        assert_eq!(d.owner_after(Side::A, Vec2::new(0.01, 0.5)), Side::B);
        let inside_b = d.map(Side::A).point(Vec2::new(0.01, 0.5));
        assert_eq!(d.owner_after(Side::B, inside_b), Side::B);
    }

    #[test]
    fn straddling_needs_both_sides_and_the_opening() {
        let d = turned();
        assert!(d.straddles(Side::A, Vec2::new(0.0, 0.5), 0.5, 0.5));
        assert!(!d.straddles(Side::A, Vec2::new(-1.0, 0.5), 0.5, 0.5));
        // Level with the wall above the opening.
        assert!(!d.straddles(Side::A, Vec2::new(0.0, 4.0), 0.5, 0.5));
    }

    #[test]
    fn the_clip_keeps_each_room_on_its_own_side() {
        let d = turned();
        let src = ColliderId::from("floor-b");
        let proxy = Placement::Proxy {
            region: Side::A,
            source: src,
        };
        let real = Placement::Real(Side::A);
        let past = Vec2::new(0.4, 0.0);
        let before = Vec2::new(-0.4, 0.0);
        assert!(
            !keep_contact(&d, Side::A, &real, past),
            "scenery behind A's wall"
        );
        assert!(keep_contact(&d, Side::A, &real, before));
        assert!(
            keep_contact(&d, Side::A, &proxy, past),
            "B's floor through the door"
        );
        assert!(!keep_contact(&d, Side::A, &proxy, before));
        // Exactly on the plane, both keep it.
        assert!(keep_contact(&d, Side::A, &real, Vec2::new(0.0, 0.0)));
        assert!(keep_contact(&d, Side::A, &proxy, Vec2::new(0.0, 0.0)));
        // The other room's own colliders are not this body's business.
        assert!(keep_contact(&d, Side::A, &Placement::Real(Side::B), past));
    }

    #[test]
    fn a_ray_runs_through_the_opening_into_the_turned_room() {
        let d = turned();
        let legs = legs(&d, Side::A, Vec2::new(-10.0, 1.5), Vec2::X, 40.0);
        assert_eq!(legs.len(), 2);
        assert!(legs[0].crosses && !legs[1].crosses);
        assert!((legs[0].length - 10.0).abs() < 1e-4);
        assert_eq!(legs[1].side, Side::B);
        assert!((legs[1].start - 10.0).abs() < 1e-4);
        assert!((legs[1].length - 30.0).abs() < 1e-4);
        // In B's region the ray runs along B's own +x, turned a quarter.
        let b = Frame2::new(Vec2::new(60.0, 25.0), FRAC_PI_2);
        assert!(close(legs[1].origin, b.point(Vec2::new(0.0, 1.5))));
        assert!(close(legs[1].dir, b.rotate(Vec2::X)));
    }

    #[test]
    fn a_ray_beside_the_opening_stays_in_its_room() {
        let d = turned();
        // Level with the wall above the opening.
        let legs = legs(&d, Side::A, Vec2::new(-10.0, 4.0), Vec2::X, 40.0);
        assert_eq!(legs.len(), 1);
        assert!(!legs[0].crosses);
        // Heading away from the opening.
        let legs = super::legs(&d, Side::A, Vec2::new(-10.0, 1.0), -Vec2::X, 40.0);
        assert_eq!(legs.len(), 1);
    }

    #[test]
    fn a_short_ray_stops_before_the_plane() {
        let d = turned();
        let legs = legs(&d, Side::A, Vec2::new(-10.0, 1.0), Vec2::X, 5.0);
        assert_eq!(legs.len(), 1);
        assert!((legs[0].length - 5.0).abs() < 1e-4);
    }

    #[test]
    fn a_proxy_and_its_source_are_one_pair_across_a_handover() {
        let mut ids = ProxyIds::default();
        let (crate_, floor, copy) = (
            ColliderId::from("crate"),
            ColliderId::from("floor-b"),
            ColliderId::from("floor-b-copy"),
        );
        ids.insert(copy.clone(), floor.clone());
        assert_eq!(ids.canon(&copy), &floor);
        assert_eq!(ids.canon(&crate_), &crate_);
        let mut h = Handover::default();
        // The crate crosses: its contact with the copy ends, the real floor's starts.
        h.stopped(&ids, &crate_, &copy);
        h.started(&ids, &floor, &crate_);
        assert!(h.finish().is_empty());
        // A real start or stop still comes through, canonical and ordered.
        h.started(&ids, &copy, &crate_);
        assert_eq!(h.finish(), vec![(crate_.clone(), floor.clone(), true)]);
        h.stopped(&ids, &crate_, &floor);
        assert_eq!(h.finish(), vec![(crate_, floor, false)]);
    }

    #[test]
    fn frames_compose_and_invert() {
        let f = Frame2::new(Vec2::new(3.0, -2.0), 0.7);
        let g = Frame2::new(Vec2::new(-1.0, 5.0), -2.1);
        let p = Vec2::new(0.25, 4.0);
        assert!(close(f.then(&g).point(p), f.point(g.point(p))));
        assert!(close(f.inverse().point(f.point(p)), p));
        assert!(f.then(&f.inverse()).is_identity());
    }
}
