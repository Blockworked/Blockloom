//! How one observer hears one source: loudness, muffle and the direction the
//! sound seems to come from.
//!
//! One answer for every consumer. Native audio, the web snapshot and AI
//! hearing all ask [`hear`], so a player and an NPC standing in the same spot
//! perceive a bell behind a door the same way. Walls are found with rays
//! ([`Caster`]); [`WorldCaster`] asks the physics query service the
//! simulation installed. Beside the straight line through any walls, a few
//! rays slide along the first wall hit looking for an opening, so an open
//! door around a corner turns the sound toward the doorway and makes it louder.

use glam::Vec3;
use serde::Serialize;

use crate::physics::query::{self, QueryFilter, QueryRequest, TriggerPolicy};
use crate::scene::PIXELS_PER_METRE;
use crate::sound::{distance_gain, max_audible_distance};
use crate::soundscape::Occlusion;

/// The point type the query works in, for callers implementing [`Caster`].
pub type Point = Vec3;

/// The most rays one query casts, direct line included.
pub const RAY_BUDGET: u32 = 12;

/// How far apart the points tried along a wall are, in metres. Narrower
/// openings can be missed.
const SLIDE_STEP: f32 = 0.5;
/// How far past the wall a tried point sits, in metres.
const REACH: f32 = 0.4;
/// Tries between a wall's last point and its end, for narrow gaps.
const GAP_LOOKS: u32 = 2;

/// Which way the sound got there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Route {
    /// A clear straight line.
    Direct,
    /// Round an edge, through an opening.
    Bent,
    /// Only through walls.
    Through,
    /// Out of range.
    Silent,
}

/// What an observer hears of a source, before the voice and bus gains.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Audibility {
    /// Linear 0-1: distance falloff, walls and bends together.
    pub gain: f32,
    /// 0-1, through [`crate::soundscape::cutoff_for`].
    pub muffle: f32,
    /// Unit vector from the observer toward where the sound seems to be.
    pub direction: [f32; 3],
    /// Length of the loudest route, in world units.
    pub path_length: f32,
    /// Where a bent route turns: the opening it goes through.
    pub via: Option<[f32; 3]>,
    pub route: Route,
    /// Rays cast for this answer.
    pub rays: u32,
}

impl Audibility {
    /// The straight-line answer, walls ignored: what plays when occlusion is off.
    pub fn straight(source: Vec3, observer: Vec3, is_3d: bool) -> Self {
        let span = source - observer;
        let length = span.length();
        Self {
            gain: distance_gain(length, is_3d),
            muffle: 0.0,
            direction: span.normalize_or_zero().to_array(),
            path_length: length,
            via: None,
            route: if length >= max_audible_distance(is_3d) {
                Route::Silent
            } else {
                Route::Direct
            },
            rays: 0,
        }
    }

    /// The route's gain over plain distance falloff on the straight line, so
    /// a caller that applies falloff per frame can scale by just this.
    pub fn path_factor(&self, straight_length: f32, is_3d: bool) -> f32 {
        let falloff = distance_gain(straight_length, is_3d);
        if falloff <= 1e-6 {
            return 0.0;
        }
        (self.gain / falloff).clamp(0.0, 1.0)
    }
}

/// The first thing a segment meets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    pub point: Vec3,
    /// Facing back toward the segment's start.
    pub normal: Vec3,
    pub distance: f32,
}

/// What blocks a segment.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Crossing {
    pub walls: u32,
    pub first: Option<Contact>,
}

/// Casts a segment against whatever blocks sound.
pub trait Caster {
    fn cast(&mut self, from: Vec3, to: Vec3) -> Crossing;
}

/// Gain and muffle for a route that turns `turn_degrees` in total.
pub fn bend_effect(turn_degrees: f32, occlusion: &Occlusion) -> (f32, f32) {
    let t = (turn_degrees / 90.0).clamp(0.0, 2.0);
    let obstruction = occlusion.obstruction.clamp(0.0, 1.0);
    (1.0 - 0.5 * obstruction * t, obstruction * t.min(1.0))
}

/// What `observer` hears of `source`. Deterministic: the same poses and walls
/// give the same answer whoever asks.
pub fn hear(
    caster: &mut dyn Caster,
    source: Vec3,
    observer: Vec3,
    is_3d: bool,
    occlusion: &Occlusion,
) -> Audibility {
    hear_within(caster, source, observer, is_3d, occlusion, RAY_BUDGET)
}

/// [`hear`] casting at most `budget` rays.
pub fn hear_within(
    caster: &mut dyn Caster,
    source: Vec3,
    observer: Vec3,
    is_3d: bool,
    occlusion: &Occlusion,
    budget: u32,
) -> Audibility {
    let straight = Audibility::straight(source, observer, is_3d);
    if budget == 0
        || !occlusion.enabled
        || straight.route == Route::Silent
        || straight.path_length < 1e-4
    {
        return straight;
    }
    let mut rays = 1;
    let direct = caster.cast(observer, source);
    if direct.walls == 0 {
        return Audibility { rays, ..straight };
    }
    let through = occlusion.effect(direct.walls, false);
    let through_gain = straight.gain * through.gain;

    let bent = if occlusion.obstruction > 0.0 {
        direct
            .first
            .and_then(|wall| find_opening(caster, source, observer, wall, is_3d, budget, &mut rays))
    } else {
        None
    };
    let Some(via) = bent else {
        return Audibility {
            gain: through_gain,
            muffle: through.muffle,
            route: Route::Through,
            rays,
            ..straight
        };
    };
    let first = via - observer;
    let second = source - via;
    let length = first.length() + second.length();
    let turn = first.angle_between(second).to_degrees();
    let (bend_gain, bend_muffle) = bend_effect(turn, occlusion);
    let bent_gain = distance_gain(length, is_3d) * bend_gain;
    // Both routes carry energy; the louder one says where the sound is.
    let (e_bent, e_through) = (bent_gain * bent_gain, through_gain * through_gain);
    let energy = e_bent + e_through;
    let muffle = if energy > 1e-12 {
        (bend_muffle * e_bent + through.muffle * e_through) / energy
    } else {
        bend_muffle
    };
    if e_through > e_bent {
        return Audibility {
            gain: energy.sqrt(),
            muffle,
            route: Route::Through,
            rays,
            ..straight
        };
    }
    Audibility {
        gain: energy.sqrt().min(1.0),
        muffle,
        direction: first.normalize_or_zero().to_array(),
        path_length: length,
        via: Some(via.to_array()),
        route: Route::Bent,
        rays,
    }
}

/// Slides along the wall the direct line hit, alternating sides, until the
/// line from the observer through a point on the wall is clear past it and on
/// to the source. A side ends where its probe meets a different surface. Rays
/// left over narrow the opening toward its edge, where the shortest route
/// turns. Returns the point just past the wall.
fn find_opening(
    caster: &mut dyn Caster,
    source: Vec3,
    observer: Vec3,
    wall: Contact,
    is_3d: bool,
    budget: u32,
    rays: &mut u32,
) -> Option<Vec3> {
    let unit = if is_3d { 1.0 } else { PIXELS_PER_METRE };
    let normal = wall.normal.normalize_or_zero();
    if normal == Vec3::ZERO {
        return None;
    }
    // Along the wall: in 2D the one in-plane direction, in 3D level where the
    // wall stands up.
    let along = if !is_3d {
        Vec3::new(-normal.y, normal.x, 0.0)
    } else {
        let level = normal.cross(Vec3::Y);
        if level.length_squared() > 1e-4 {
            level
        } else {
            normal.cross(Vec3::X)
        }
    }
    .normalize();
    let reach = REACH * unit;
    let step = SLIDE_STEP * unit;
    // The point past the wall on the observer's line through `offset`.
    let probe = |offset: f32| {
        let on_wall = wall.point + along * offset;
        let span = on_wall - observer;
        let length = span.length().max(1e-4);
        observer + span * ((length + reach) / length)
    };
    enum Probe {
        Clear(Vec3),
        Wall,
        NearEnd,
        Short,
    }
    let mut test = |offset: f32, rays: &mut u32| -> Option<Probe> {
        if *rays >= budget {
            return None;
        }
        let mut point = probe(offset);
        *rays += 1;
        let leg = caster.cast(observer, point);
        if let Some(hit) = leg.first {
            // How far past the wall's face the line got before it stopped.
            let depth = (wall.point - hit.point).dot(normal);
            if hit.normal.dot(normal) > 0.9 && depth.abs() < reach {
                return Some(Probe::Wall);
            }
            if depth <= 0.0 {
                return Some(if depth > -reach {
                    Probe::NearEnd
                } else {
                    Probe::Short
                });
            }
            // Through an opening and into something beyond it: stop short.
            point = observer + (point - observer).normalize() * (hit.distance - 0.05 * unit);
        }
        if *rays >= budget {
            return None;
        }
        *rays += 1;
        Some(if caster.cast(point, source).walls == 0 {
            Probe::Clear(point)
        } else {
            Probe::Wall
        })
    };
    let mut open = [true, true];
    // Last offset per side still on this wall.
    let mut last = [0.0f32, 0.0];
    let mut found = None;
    'slide: for k in 1.. {
        for (side, sign) in [1.0f32, -1.0].into_iter().enumerate() {
            if !open[side] {
                continue;
            }
            let offset = sign * step * k as f32;
            match test(offset, rays)? {
                Probe::Clear(point) => {
                    found = Some((last[side], offset, point));
                    break 'slide;
                }
                Probe::Wall => last[side] = offset,
                Probe::Short => open[side] = false,
                Probe::NearEnd => {
                    open[side] = false;
                    // A gap narrower than a step can hide just before the
                    // wall's end: look between the two once or twice.
                    let (mut on, mut off) = (last[side], offset);
                    for _ in 0..GAP_LOOKS {
                        let mid = (on + off) * 0.5;
                        match test(mid, rays)? {
                            Probe::Clear(point) => {
                                found = Some((on, mid, point));
                                break 'slide;
                            }
                            Probe::Wall => on = mid,
                            Probe::NearEnd => off = mid,
                            _ => break,
                        }
                    }
                }
            }
        }
        if open == [false, false] {
            return None;
        }
    }
    // The offset brackets the search. Only the tested point includes a shortened leg.
    let (mut blocked, mut clear, mut via) = found?;
    while *rays + 2 <= budget && (clear - blocked).abs() > 0.05 * unit {
        let mid = (blocked + clear) * 0.5;
        match test(mid, rays) {
            Some(Probe::Clear(point)) => (clear, via) = (mid, point),
            Some(_) => blocked = mid,
            None => break,
        }
    }
    Some(via)
}

/// Casts through the physics query service installed for this step: static,
/// non-trigger scenery between the ends blocks, the way the native occlusion
/// probe always has. Moving bodies never do.
pub struct WorldCaster {
    pub filter: QueryFilter,
    /// Hits this close to either end are the ends' own surfaces.
    pub skin: f32,
}

impl WorldCaster {
    pub fn new(is_3d: bool) -> Self {
        Self {
            filter: QueryFilter {
                triggers: TriggerPolicy::Ignore,
                ..QueryFilter::default()
            },
            skin: if is_3d { 0.05 } else { 5.0 },
        }
    }

    fn sample(&self, from: Vec3, to: Vec3) -> (Crossing, bool) {
        let request = QueryRequest::Ray {
            from: from.to_array(),
            to: to.to_array(),
            all: true,
        };
        let length = from.distance(to);
        let out = query::acoustic(&request, &self.filter, 16);
        let mut crossing = Crossing::default();
        for hit in out.hits.iter().filter(|hit| {
            hit.body.is_none()
                && !hit.trigger
                && hit.distance > self.skin
                && hit.distance < length - self.skin
        }) {
            if crossing.first.is_none() {
                crossing.first = Some(Contact {
                    point: Vec3::from_array(hit.point),
                    normal: Vec3::from_array(hit.normal),
                    distance: hit.distance,
                });
            }
            crossing.walls += 1;
        }
        (crossing, out.error.is_none() && !out.overflow)
    }
}

impl Caster for WorldCaster {
    fn cast(&mut self, from: Vec3, to: Vec3) -> Crossing {
        self.sample(from, to).0
    }
}

/// [`hear`] through the installed query service. Positions are arrays so
/// callers on another `glam` need no conversion.
pub fn hear_in_world(
    source: [f32; 3],
    observer: [f32; 3],
    is_3d: bool,
    occlusion: &Occlusion,
) -> Audibility {
    hear(
        &mut WorldCaster::new(is_3d),
        Vec3::from_array(source),
        Vec3::from_array(observer),
        is_3d,
        occlusion,
    )
}

/// Like [`hear_in_world`], but a denied or truncated ray invalidates the
/// whole estimate, including rays used to find an opening.
pub fn try_hear_in_world(
    source: [f32; 3],
    observer: [f32; 3],
    is_3d: bool,
    occlusion: &Occlusion,
) -> Option<Audibility> {
    struct Checked {
        world: WorldCaster,
        complete: bool,
    }

    impl Caster for Checked {
        fn cast(&mut self, from: Vec3, to: Vec3) -> Crossing {
            if !self.complete {
                return Crossing::default();
            }
            let (crossing, complete) = self.world.sample(from, to);
            self.complete = complete;
            crossing
        }
    }

    let mut checked = Checked {
        world: WorldCaster::new(is_3d),
        complete: true,
    };
    let heard = hear(
        &mut checked,
        Vec3::from_array(source),
        Vec3::from_array(observer),
        is_3d,
        occlusion,
    );
    checked.complete.then_some(heard)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Axis-aligned walls in the x/z plane, infinitely tall.
    pub(crate) struct Plan(pub Vec<([f32; 2], [f32; 2])>);

    impl Caster for Plan {
        fn cast(&mut self, from: Vec3, to: Vec3) -> Crossing {
            let mut hits = Vec::new();
            for (min, max) in &self.0 {
                if let Some(hit) = slab(from, to, *min, *max) {
                    hits.push(hit);
                }
            }
            hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
            Crossing {
                walls: hits.len() as u32,
                first: hits.first().copied(),
            }
        }
    }

    /// Where a segment enters a box in x/z, if it does.
    fn slab(from: Vec3, to: Vec3, min: [f32; 2], max: [f32; 2]) -> Option<Contact> {
        let o = [from.x, from.z];
        let d = [to.x - from.x, to.z - from.z];
        let (mut t0, mut t1, mut axis, mut sign) = (0.0f32, 1.0f32, 0, 0.0);
        for i in 0..2 {
            if d[i].abs() < 1e-9 {
                if o[i] < min[i] || o[i] > max[i] {
                    return None;
                }
                continue;
            }
            let (mut a, mut b) = ((min[i] - o[i]) / d[i], (max[i] - o[i]) / d[i]);
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            if a > t0 {
                t0 = a;
                axis = i;
                sign = -d[i].signum();
            }
            t1 = t1.min(b);
            if t0 > t1 {
                return None;
            }
        }
        if t0 <= 0.0 || t0 >= 1.0 {
            return None;
        }
        let point = from + (to - from) * t0;
        let normal = if axis == 0 {
            Vec3::new(sign, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 0.0, sign)
        };
        Some(Contact {
            point,
            normal,
            distance: (to - from).length() * t0,
        })
    }

    fn on() -> Occlusion {
        Occlusion {
            enabled: true,
            ..Occlusion::default()
        }
    }

    fn p(x: f32, z: f32) -> Vec3 {
        Vec3::new(x, 0.0, z)
    }

    /// Room A [0,4]x[0,4] beside room B [4,8]x[0,4], doorway z 3..4 in the
    /// shared wall. `door` covers the part of the doorway it still closes.
    pub(crate) fn corner(door: Option<(f32, f32)>) -> Plan {
        let mut walls = vec![
            ([-0.1, -0.1], [8.1, 0.0]),
            ([-0.1, 4.0], [8.1, 4.1]),
            ([-0.1, 0.0], [0.0, 4.0]),
            ([8.0, 0.0], [8.1, 4.0]),
            ([3.95, 0.0], [4.05, 3.0]),
        ];
        if let Some((a, b)) = door {
            walls.push(([3.95, a], [4.05, b]));
        }
        Plan(walls)
    }

    #[test]
    fn failed_and_truncated_paths_never_qualify_as_clear() {
        use crate::physics::query::{QueryHit, QueryOutcome, QueryService};
        use std::cell::Cell;

        struct Obstructed {
            count: Cell<u32>,
            overflow: bool,
        }
        impl QueryService for Obstructed {
            fn run(&self, _: &QueryRequest, _: &QueryFilter, _: usize) -> QueryOutcome {
                let count = self.count.get() + 1;
                self.count.set(count);
                if count > 1 {
                    return if self.overflow {
                        QueryOutcome {
                            overflow: true,
                            ..Default::default()
                        }
                    } else {
                        QueryOutcome::failed("Query limit reached: ask again on the next tick")
                    };
                }
                QueryOutcome::finish(
                    vec![QueryHit {
                        actor: "wall".into(),
                        body: None,
                        collider: "wall".into(),
                        subshape: 0,
                        point: [0.0; 3],
                        normal: [0., 0., 1.],
                        distance: 2.,
                        fraction: 0.5,
                        started_inside: false,
                        trigger: false,
                    }],
                    16,
                )
            }
        }

        let source = [0., 0., -2.];
        let ear = [0., 0., 2.];
        let checked = || try_hear_in_world(source, ear, true, &on());
        assert!(checked().is_none());
        assert!(try_hear_in_world(source, ear, true, &Occlusion::default()).is_some());
        for overflow in [false, true] {
            let service = Obstructed {
                count: Cell::new(0),
                overflow,
            };
            assert!(query::with_service(&service, 1, checked).is_none());
            assert_eq!(service.count.get(), 2);
        }
    }

    #[test]
    fn bent_route_uses_the_exact_point_tested_after_shortening() {
        let mut walls = Plan(vec![
            ([2., -0.48], [2.04, 1.]),
            ([2.16, -0.65], [2.32, -0.55]),
        ]);
        let (ear, bell) = (p(0., 0.), p(4., 0.));
        for budget in [3, RAY_BUDGET] {
            let heard = hear_within(&mut walls, bell, ear, true, &on(), budget);
            assert_eq!(heard.route, Route::Bent);
            let via = Vec3::from_array(heard.via.unwrap());
            assert_eq!(walls.cast(ear, via).walls, 0, "{heard:?}");
            assert_eq!(walls.cast(via, bell).walls, 0);
            assert_eq!(heard.direction, (via - ear).normalize().to_array());
            assert_eq!(heard.path_length, via.distance(ear) + via.distance(bell));
            assert!(heard.rays <= budget);
        }
    }

    #[test]
    fn a_clear_line_is_direct_with_one_ray() {
        let heard = hear(&mut corner(None), p(1.0, 3.5), p(7.0, 3.5), true, &on());
        assert_eq!(heard.route, Route::Direct);
        assert_eq!(heard.rays, 1);
        assert_eq!(heard.gain, distance_gain(6.0, true));
        assert_eq!(heard.direction, [-1.0, 0.0, 0.0]);
    }

    #[test]
    fn zero_budget_returns_the_unprobed_estimate() {
        let heard = hear_within(&mut corner(None), p(1., 1.), p(7., 1.), true, &on(), 0);
        assert_eq!(heard, Audibility::straight(p(1., 1.), p(7., 1.), true));
    }

    #[test]
    fn occlusion_off_casts_nothing() {
        let heard = hear(
            &mut corner(Some((3.0, 4.0))),
            p(1.0, 1.0),
            p(7.0, 1.0),
            true,
            &Occlusion::default(),
        );
        assert_eq!(heard.rays, 0);
        assert_eq!(heard.route, Route::Direct);
    }

    #[test]
    fn opening_the_door_turns_the_bell_toward_it_and_makes_it_louder() {
        let (bell, ear) = (p(1.0, 1.0), p(7.0, 1.0));
        let shut = hear(&mut corner(Some((3.0, 4.0))), bell, ear, true, &on());
        let open = hear(&mut corner(None), bell, ear, true, &on());
        assert_eq!(shut.route, Route::Through);
        assert_eq!(open.route, Route::Bent);
        assert!(open.rays <= RAY_BUDGET && shut.rays <= RAY_BUDGET);
        let louder = 20.0 * (open.gain / shut.gain).log10();
        let turned = Vec3::from_array(open.direction)
            .angle_between(Vec3::from_array(shut.direction))
            .to_degrees();
        assert!(louder >= 3.0, "{louder} dB");
        assert!(turned >= 15.0, "{turned} degrees");
        assert!(open.muffle > 0.0 && open.muffle < shut.muffle);
        // The opening is in the doorway.
        let via = open.via.unwrap();
        assert!(
            (3.0..4.5).contains(&via[0]) && (3.0..4.0).contains(&via[2]),
            "{via:?}"
        );
    }

    #[test]
    fn the_same_pose_hears_the_same_thing() {
        let a = hear(&mut corner(None), p(1.5, 0.5), p(6.0, 2.0), true, &on());
        let b = hear(&mut corner(None), p(1.5, 0.5), p(6.0, 2.0), true, &on());
        assert_eq!(a, b);
    }

    #[test]
    fn two_d_uses_the_plane_and_pixels() {
        // The same corner in 2D pixels, walls in the x/y plane.
        struct Flat(Plan);
        impl Caster for Flat {
            fn cast(&mut self, from: Vec3, to: Vec3) -> Crossing {
                let swap = |v: Vec3| Vec3::new(v.x / 100.0, 0.0, v.y / 100.0);
                let c = self.0.cast(swap(from), swap(to));
                Crossing {
                    walls: c.walls,
                    first: c.first.map(|hit| Contact {
                        point: Vec3::new(hit.point.x * 100.0, hit.point.z * 100.0, 0.0),
                        normal: Vec3::new(hit.normal.x, hit.normal.z, 0.0),
                        distance: hit.distance * 100.0,
                    }),
                }
            }
        }
        let open = hear(
            &mut Flat(corner(None)),
            Vec3::new(300.0, 250.0, 0.0),
            Vec3::new(500.0, 250.0, 0.0),
            false,
            &on(),
        );
        assert_eq!(open.route, Route::Bent);
        assert!(open.direction[1] > 0.3, "{:?}", open.direction);
        assert_eq!(open.direction[2], 0.0);
    }
}
