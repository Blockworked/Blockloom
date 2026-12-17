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
//! 2D only for now, with one gravity: B's "down" is A's mapped through the doorway.
//! `blockloom-physics-probes/tests/doorway.rs` is the headless test this follows.

use glam::Vec2;
use std::collections::{BTreeMap, HashMap};

use super::ColliderId;

/// Tolerance for "on the plane", in world units.
pub const PLANE_EPSILON: f32 = 1e-4;

/// A 2D rigid motion: turn by `angle` radians, then move by `translation`.
#[derive(Debug, Clone, Copy, PartialEq)]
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
        self.map(Side::A).is_identity()
    }

    /// How far `p` (a point in `side`'s region) is past that side's opening plane:
    /// positive beyond it, negative inside the room.
    pub fn beyond(&self, side: Side, p: Vec2) -> f32 {
        self.opening(side).frame().inverse().point(p).x
    }

    /// Where `p` is along `side`'s opening, from its centre.
    pub fn along(&self, side: Side, p: Vec2) -> f32 {
        self.opening(side).frame().inverse().point(p).y
    }

    /// Does a point on `side`'s plane fall inside the opening?
    pub fn in_opening(&self, side: Side, p: Vec2) -> bool {
        self.along(side, p).abs() <= self.opening(side).width * 0.5 + PLANE_EPSILON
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
    let s = door.beyond(region, point);
    match placement {
        Placement::Real(_) => s <= PLANE_EPSILON,
        Placement::Proxy { .. } => s >= -PLANE_EPSILON,
    }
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
        let s0 = door.beyond(side, o);
        let rate = door.opening(side).frame().inverse().rotate(d).x;
        let hit = (rate > 1e-6 && s0 <= PLANE_EPSILON && crossing < MAX_CROSSINGS)
            .then(|| (-s0 / rate).max(0.0))
            .filter(|t| *t <= left && door.in_opening(side, o + d * *t));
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
