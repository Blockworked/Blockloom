//! The ground and the searches over it, on worlds of plain boxes. Random
//! worlds are held to an answer worked out separately, straight from the
//! boxes, by trying every move until nothing gets cheaper.

use super::NavArea;
use super::ground::{Body, Face, Ground, Located, Survey, TILE};
use super::search::{End, Goal, Leg, Link, Outcome, Route, Rules, Search, Start, Zone};

const BODY: Body = Body {
    radius: 0.4,
    height: 1.8,
    step: 0.3,
    slope: 45.0,
    drop: 1.0,
};

#[derive(Debug, Clone, Copy, PartialEq)]
struct Block {
    lo: [f32; 3],
    hi: [f32; 3],
    owner: u16,
}

/// A world of boxes, with parts of the plane not loaded yet.
#[derive(Debug, Clone, Default)]
struct Blocks {
    all: Vec<Block>,
    unknown: Vec<[f32; 4]>,
}

impl Blocks {
    fn add(&mut self, lo: [f32; 3], hi: [f32; 3]) -> &mut Self {
        self.own(lo, hi, 0)
    }

    fn own(&mut self, lo: [f32; 3], hi: [f32; 3], owner: u16) -> &mut Self {
        self.all.push(Block { lo, hi, owner });
        self
    }

    /// A floor with its top at `y`.
    fn floor(&mut self, lo: [f32; 2], hi: [f32; 2], y: f32) -> &mut Self {
        self.add([lo[0], y - 0.2, lo[1]], [hi[0], y, hi[1]])
    }

    fn stands(&self, [x, y, z]: [f32; 3], body: &Body, extra: f32) -> bool {
        let r = body.radius + extra;
        !self.all.iter().any(|b| {
            let dx = (b.lo[0] - x).max(x - b.hi[0]).max(0.0);
            let dz = (b.lo[2] - z).max(z - b.hi[2]).max(0.0);
            dx.hypot(dz) < r && b.lo[1] < y + body.height && b.hi[1] > y + body.step + 1e-3
        })
    }
}

impl Survey for Blocks {
    fn open(&mut self, lo: [f32; 2], hi: [f32; 2], _: f32) -> bool {
        !self
            .unknown
            .iter()
            .any(|u| lo[0] < u[2] && hi[0] > u[0] && lo[1] < u[3] && hi[1] > u[1])
    }

    fn column(&mut self, x: f32, z: f32, out: &mut Vec<Face>) {
        for b in &self.all {
            if x < b.lo[0] || x > b.hi[0] || z < b.lo[2] || z > b.hi[2] {
                continue;
            }
            for (y, up) in [(b.hi[1], true), (b.lo[1], false)] {
                out.push(Face {
                    y,
                    level: 1.0,
                    up,
                    owner: b.owner,
                });
            }
        }
    }

    fn fits(&mut self, feet: [f32; 3], body: &Body, extra: f32) -> bool {
        self.stands(feet, body, extra)
    }

    fn free(&mut self, feet: [f32; 3], body: &Body) -> bool {
        self.stands(feet, body, 0.0)
    }
}

fn rules() -> Rules {
    Rules {
        speed: 2.0,
        ..Rules::default()
    }
}

fn near(at: [f32; 3], reach: f32) -> Goal {
    Goal::Near {
        at: [at[0], at[2]],
        low: at[1],
        high: at[1],
        reach,
    }
}

fn seek(world: &mut Blocks, body: Body, from: [f32; 3], goal: Goal, rules: Rules) -> Outcome {
    let mut ground = Ground::new(body);
    let mut search = Search::new(Start::Feet(from), goal, rules);
    loop {
        match search.advance(&mut ground, world, 5_000) {
            Outcome::Looking => {}
            done => return done,
        }
    }
}

fn found(outcome: Outcome) -> Route {
    match outcome {
        Outcome::Found(route) => route,
        other => panic!("no route: {other:?}"),
    }
}

fn length(from: [f32; 3], route: &Route) -> f32 {
    let mut at = from;
    let mut long = 0.0;
    for leg in &route.legs {
        match leg {
            Leg::Walk(ways) => {
                for way in ways {
                    long += (way.at[0] - at[0]).hypot(way.at[2] - at[2]);
                    at = way.at;
                }
            }
            Leg::Link(_, End::Floor(to)) => at = *to,
            Leg::Link(..) => {}
        }
    }
    long
}

#[test]
fn a_wall_is_walked_round_with_room_for_the_body() {
    let mut world = Blocks::default();
    world.floor([-10.0, -10.0], [10.0, 10.0], 0.0);
    world.add([-10.0, 0.0, -0.25], [4.0, 3.0, 0.25]);
    let from = [0.0, 0.0, -5.0];
    let route = found(seek(
        &mut world,
        BODY,
        from,
        near([0.0, 0.0, 5.0], 0.3),
        rules(),
    ));
    let Leg::Walk(ways) = &route.legs[0] else {
        panic!("{route:?}")
    };
    let mut at = from;
    for way in ways {
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            let p = [0, 1, 2].map(|a| at[a] + (way.at[a] - at[a]) * t);
            assert!(world.stands(p, &BODY, -0.02), "{p:?} touches the wall");
        }
        at = way.at;
    }
    let least = 2.0 * 5f32.hypot(4.4);
    let long = length(from, &route);
    assert!((least - 0.5..least + 0.8).contains(&long), "{long} {least}");
    assert_eq!(route.least, route.cost, "everything was in sight");
}

#[test]
fn a_small_body_takes_the_gap_a_wide_one_and_a_tall_one_go_round() {
    let mut world = Blocks::default();
    world.floor([-10.0, -10.0], [10.0, 10.0], 0.0);
    // A wall with a hole one metre wide and 2.2 high, open at one end.
    world.add([-10.0, 0.0, -0.25], [-0.5, 3.0, 0.25]);
    world.add([0.5, 0.0, -0.25], [8.0, 3.0, 0.25]);
    world.add([-0.5, 2.2, -0.25], [0.5, 3.0, 0.25]);
    let from = [0.0, 0.0, -4.0];
    let mut long = |body| {
        let route = found(seek(
            &mut world,
            body,
            from,
            near([0.0, 0.0, 4.0], 0.3),
            rules(),
        ));
        length(from, &route)
    };
    assert!(long(BODY) < 9.0);
    let wide = Body {
        radius: 0.7,
        ..BODY
    };
    let tall = Body {
        height: 2.6,
        ..BODY
    };
    assert!(long(wide) > 15.0);
    assert!(long(tall) > 15.0);
}

#[test]
fn stairs_lead_up_and_a_ledge_only_down() {
    let mut world = Blocks::default();
    world.floor([-6.0, -6.0], [6.0, 6.0], 0.0);
    // A gallery 0.9 up, with three steps at one end.
    world.add([-6.0, 0.0, 3.0], [6.0, 0.9, 6.0]);
    for i in 0..3 {
        let x = -6.0 + i as f32;
        world.add(
            [-6.0, 0.0, 2.0 - i as f32],
            [-4.0, 0.9 - 0.3 * i as f32 - 0.01, 3.0 - i as f32],
        );
        let _ = x;
    }
    let (low, high) = ([4.0, 0.0, 0.0], [4.0, 0.9, 5.0]);
    let up = found(seek(&mut world, BODY, low, near(high, 0.3), rules()));
    assert!(length(low, &up) > 12.0, "by the steps: {up:?}");
    let down = found(seek(&mut world, BODY, high, near(low, 0.3), rules()));
    assert!(length(high, &down) < 6.0, "off the ledge: {down:?}");
    let Leg::Walk(ways) = &down.legs[0] else {
        panic!("{down:?}")
    };
    assert_eq!(ways.iter().filter(|w| w.drop).count(), 1);
    // One that never steps off a ledge comes down the way it went up.
    let careful = Body { drop: 0.0, ..BODY };
    let round = found(seek(&mut world, careful, high, near(low, 0.3), rules()));
    assert!(length(high, &round) > 12.0);
    // With no steps the way up is gone, and that is certain.
    world.all.truncate(2);
    assert_eq!(
        seek(&mut world, BODY, low, near(high, 0.3), rules()),
        Outcome::NoWay
    );
}

#[test]
fn a_crack_is_stepped_over_and_a_narrow_place_is_not() {
    let mut world = Blocks::default();
    world.floor([-5.0, -1.0], [-0.1, 1.0], 0.0);
    world.floor([0.1, -1.0], [5.0, 1.0], 0.0);
    let go = |world: &mut Blocks| {
        seek(
            world,
            BODY,
            [-3.0, 0.0, 0.0],
            near([3.0, 0.0, 0.0], 0.3),
            rules(),
        )
    };
    found(go(&mut world));
    // Two posts closer than the body is wide, over the same floor.
    let mut world = Blocks::default();
    world.floor([-5.0, -1.0], [5.0, 1.0], 0.0);
    world.add([-0.05, 0.0, -1.0], [0.05, 2.0, -0.35]);
    world.add([-0.05, 0.0, 0.35], [0.05, 2.0, 1.0]);
    assert_eq!(go(&mut world), Outcome::NoWay);
    // And the same posts over a crack.
    let mut world = Blocks::default();
    world.floor([-5.0, -1.0], [-0.1, 1.0], 0.0);
    world.floor([0.1, -1.0], [5.0, 1.0], 0.0);
    world.add([-0.05, 0.0, -1.0], [0.05, 2.0, -0.35]);
    world.add([-0.05, 0.0, 0.35], [0.05, 2.0, 1.0]);
    assert_eq!(go(&mut world), Outcome::NoWay);
}

#[test]
fn floors_over_each_other_are_told_apart() {
    let mut world = Blocks::default();
    world.floor([-5.0, -5.0], [5.0, 5.0], 0.0);
    world.floor([-5.0, -5.0], [5.0, 5.0], 3.0);
    let from = [0.0, 0.0, 0.0];
    let above = near([3.0, 3.0, 0.0], 0.5);
    assert_eq!(seek(&mut world, BODY, from, above, rules()), Outcome::NoWay);
    found(seek(
        &mut world,
        BODY,
        from,
        near([3.0, 0.0, 0.0], 0.5),
        rules(),
    ));
    // A way up that isn't walked, and only up.
    let lift = Rules {
        links: vec![Link {
            id: 7,
            from: End::Floor([-4.0, 0.0, 0.0]),
            to: End::Floor([-4.0, 3.0, 0.0]),
            cost: 5.0,
        }],
        ..rules()
    };
    let route = found(seek(&mut world, BODY, from, above, lift.clone()));
    assert_eq!(route.legs.len(), 3, "{route:?}");
    assert!(matches!(route.legs[1], Leg::Link(7, End::Floor([_, y, _])) if y == 3.0));
    let down = seek(&mut world, BODY, [0.0, 3.0, 0.0], near(from, 0.5), lift);
    assert_eq!(down, Outcome::NoWay);
}

#[test]
fn a_walk_over_a_links_two_ends_is_still_a_walk() {
    // The planar mesh's crossing is told by where the path runs. A link that
    // costs more than walking is never the one taken here.
    let mut world = Blocks::default();
    world.floor([-1.0, -1.0], [9.0, 1.0], 0.0);
    let dear = Rules {
        links: vec![Link {
            id: 1,
            from: End::Floor([0.0, 0.0, 0.0]),
            to: End::Floor([8.0, 0.0, 0.0]),
            cost: 60.0,
        }],
        ..rules()
    };
    let route = found(seek(
        &mut world,
        BODY,
        [0.0; 3],
        near([8.0, 0.0, 0.0], 0.3),
        dear,
    ));
    assert!(matches!(&route.legs[..], [Leg::Walk(_)]), "{route:?}");
}

#[test]
fn a_far_cheap_link_beats_the_straight_way() {
    let mut world = Blocks::default();
    world.floor([-20.0, -2.0], [40.0, 2.0], 0.0);
    let quick = Rules {
        links: vec![Link {
            id: 3,
            from: End::Floor([-15.0, 0.0, 0.0]),
            to: End::Floor([35.0, 0.0, 0.0]),
            cost: 0.5,
        }],
        ..rules()
    };
    let route = found(seek(
        &mut world,
        BODY,
        [0.0; 3],
        near([36.0, 0.0, 0.0], 0.3),
        quick,
    ));
    assert_eq!(route.legs.len(), 3, "away from the goal first: {route:?}");
}

#[test]
fn a_deck_joins_its_stops_and_nobody_walks_over_it_otherwise() {
    let mut world = Blocks::default();
    world.floor([-10.0, -3.0], [-2.0, 3.0], 0.0);
    world.floor([2.0, -3.0], [10.0, 3.0], 0.0);
    // A ferry lies between the two banks and touches both.
    world.own([-2.0, -0.2, -3.0], [2.0, 0.0, 3.0], 5);
    let (from, to) = ([-6.0, 0.0, 0.0], near([6.0, 0.0, 0.0], 0.3));
    let ferry = Rules {
        decks: vec![5],
        ..rules()
    };
    assert_eq!(
        seek(&mut world, BODY, from, to, ferry.clone()),
        Outcome::NoWay,
        "it may leave"
    );
    let (west, east) = (End::Floor([-3.0, 0.0, 0.0]), End::Floor([3.0, 0.0, 0.0]));
    let rides = Rules {
        links: vec![
            Link {
                id: 0,
                from: west,
                to: End::Deck(5),
                cost: 4.0,
            },
            Link {
                id: 1,
                from: End::Deck(5),
                to: east,
                cost: 4.0,
            },
        ],
        ..ferry
    };
    let route = found(seek(&mut world, BODY, from, to, rides.clone()));
    let kinds: Vec<_> = route
        .legs
        .iter()
        .map(|leg| match leg {
            Leg::Walk(_) => None,
            Leg::Link(id, end) => Some((*id, *end == End::Deck(5))),
        })
        .collect();
    assert_eq!(kinds, [None, Some((0, true)), Some((1, false)), None]);
    // Already aboard, it only has to get off.
    let mut ground = Ground::new(BODY);
    let mut search = Search::new(Start::Deck(5), to, rides.clone());
    let route = found(search.advance(&mut ground, &mut world, usize::MAX));
    assert!(matches!(route.legs[0], Leg::Link(1, _)), "{route:?}");
    // Boarding: a place on it, clear of the edge and of who stands there.
    let board = Rules {
        aboard: Some(5),
        taken: vec![[0.0, 0.0, 0.0]],
        apart: 1.0,
        ..rides
    };
    let route = found(seek(
        &mut world,
        BODY,
        [-3.0, 0.0, 0.0],
        Goal::Deck(5),
        board,
    ));
    let Some(Leg::Walk(ways)) = route.legs.last() else {
        panic!("{route:?}")
    };
    let [x, _, z] = ways.last().unwrap().at;
    assert!(x > -2.0 + 0.35 && x < 2.0 - 0.35, "{x}");
    assert!(x.hypot(z) >= 1.0);
}

/// A lift let into the floor rests a hair over or under it.
#[test]
fn a_deck_flush_with_its_floor_is_the_deck() {
    for off in [-1e-3, -1e-6, 0.0, 1e-6, 1e-3] {
        let mut world = Blocks::default();
        world.own([-1.5, -0.2 + off, -1.5], [1.5, off, 1.5], 5);
        world.floor([-6.0, -6.0], [6.0, 6.0], 0.0);
        let board = Rules {
            aboard: Some(5),
            decks: vec![5],
            ..rules()
        };
        found(seek(
            &mut world,
            BODY,
            [-3.0, 0.0, 0.0],
            Goal::Deck(5),
            board,
        ));
    }
}

#[test]
fn ground_that_is_not_loaded_is_neither_a_wall_nor_a_floor() {
    let mut world = Blocks::default();
    world.floor([-20.0, -4.0], [20.0, 4.0], 0.0);
    world.unknown.push([4.0, -8.0, 8.0, 8.0]);
    let (from, to) = ([0.0; 3], near([15.0, 0.0, 0.0], 0.3));
    let mut ground = Ground::new(BODY);
    let mut search = Search::new(Start::Feet(from), to, rules());
    assert_eq!(
        search.advance(&mut ground, &mut world, usize::MAX),
        Outcome::Unknown
    );
    // A way round through a link is known, but the short one may exist.
    let round = Rules {
        links: vec![Link {
            id: 0,
            from: End::Floor([-15.0, 0.0, 0.0]),
            to: End::Floor([15.0, 0.0, 0.0]),
            cost: 5.0,
        }],
        ..rules()
    };
    let route = found(seek(&mut world, BODY, from, to, round));
    assert!(route.least < route.cost, "{route:?}");
    assert!(route.least <= 15.0 / 2.0 + 0.1);
    // Loaded, the first search answers without being asked anew.
    world.unknown.clear();
    ground.retry_unknown();
    let mut search = Search::new(Start::Feet(from), to, rules());
    let route = found(search.advance(&mut ground, &mut world, usize::MAX));
    assert_eq!(route.least, route.cost);
}

#[test]
fn an_edit_reads_only_its_own_tiles_again_and_is_told_to_routes_over_it() {
    let mut world = Blocks::default();
    world.floor([-20.0, -4.0], [20.0, 4.0], 0.0);
    let mut ground = Ground::new(BODY);
    let (from, to) = ([-15.0, 0.0, 0.0], near([15.0, 0.0, 0.0], 0.3));
    let go = |ground: &mut Ground, world: &mut Blocks| {
        Search::new(Start::Feet(from), to, rules()).advance(ground, world, usize::MAX)
    };
    let route = found(go(&mut ground, &mut world));
    let (built, held) = (ground.built, ground.tiles());
    // Far from the route.
    ground.changed([0.0, 30.0], [1.0, 31.0]);
    assert!(!ground.stale(&route.over, route.revision));
    found(go(&mut ground, &mut world));
    assert_eq!(ground.built, built);
    // A wall right across it.
    world.add([0.0, 0.0, -4.0], [0.3, 3.0, 4.0]);
    ground.changed([0.0, -4.0], [0.3, 4.0]);
    let gone = held - ground.tiles();
    assert!(ground.stale(&route.over, route.revision));
    assert_eq!(go(&mut ground, &mut world), Outcome::NoWay);
    let wide = (TILE as f32 * ground.cell()).recip();
    let most = ((0.3 + 2.0) * wide).ceil() + 1.0;
    let deep = ((8.0 + 2.0) * wide).ceil() + 1.0;
    assert!((1..=(most * deep) as usize).contains(&gone), "{gone}");
    // A search it lands in the middle of starts over.
    world.all.pop();
    ground.changed([0.0, -4.0], [0.3, 4.0]);
    let mut search = Search::new(Start::Feet(from), to, rules());
    while search.places < 60 {
        assert_eq!(
            search.advance(&mut ground, &mut world, 10),
            Outcome::Looking
        );
    }
    world.add([-13.0, 0.0, -4.0], [-12.7, 3.0, 4.0]);
    ground.changed([-13.0, -4.0], [-12.7, 4.0]);
    assert_eq!(
        search.advance(&mut ground, &mut world, usize::MAX),
        Outcome::NoWay
    );
}

#[test]
fn places_shut_and_dear_ground_are_gone_round() {
    let mut world = Blocks::default();
    world.floor([-10.0, -10.0], [10.0, 10.0], 0.0);
    let (from, to) = ([-6.0, 0.0, 0.0], near([6.0, 0.0, 0.0], 0.3));
    let shaft = Rules {
        shut: vec![Zone {
            lo: [-1.0, -1.0, -3.0],
            hi: [1.0, 5.0, 3.0],
        }],
        ..rules()
    };
    let round = found(seek(&mut world, BODY, from, to, shaft));
    assert!(length(from, &round) > 12.8, "{}", length(from, &round));
    let mud = |cost| Rules {
        areas: vec![
            NavArea {
                center: [0.0, 0.0],
                size: [2.0, 6.0],
                cost,
                layers: 0,
            },
            NavArea {
                center: [0.0, 0.0],
                size: [2.0, 6.0],
                cost: 0.5,
                layers: 0,
            },
        ],
        ..rules()
    };
    let dry = found(seek(&mut world, BODY, from, to, mud(8.0)));
    assert!(length(from, &dry) > 12.8, "the dearest of two counts");
    let wet = found(seek(&mut world, BODY, from, to, mud(1.05)));
    assert!(length(from, &wet) < 12.5);
}

#[test]
fn numbers_that_make_no_sense_are_turned_away() {
    let mut world = Blocks::default();
    world.floor([-5.0, -5.0], [5.0, 5.0], 0.0);
    let bad = Rules {
        links: vec![
            Link {
                id: 0,
                from: End::Floor([0.0; 3]),
                to: End::Floor([f32::NAN, 0.0, 0.0]),
                cost: 1.0,
            },
            Link {
                id: 1,
                from: End::Floor([0.0; 3]),
                to: End::Floor([4.0, 0.0, 0.0]),
                cost: -9.0,
            },
        ],
        ..rules()
    };
    let route = found(seek(
        &mut world,
        BODY,
        [0.0; 3],
        near([4.0, 0.0, 0.0], 0.3),
        bad,
    ));
    assert!(matches!(&route.legs[..], [Leg::Walk(_)]));
    let lost = seek(
        &mut world,
        BODY,
        [f32::INFINITY, 0.0, 0.0],
        near([0.0; 3], 0.3),
        rules(),
    );
    assert_eq!(lost, Outcome::OffGround);
    assert!(
        Body {
            radius: 0.0,
            ..BODY
        }
        .checked()
        .is_none()
    );
    assert!(
        Body {
            height: f32::NAN,
            ..BODY
        }
        .checked()
        .is_none()
    );
    assert_eq!(
        Ground::new(BODY).locate([1e38, 0.0, 0.0], &mut world),
        Located::Nowhere
    );
}

mod random {
    use super::*;
    use crate::nav::far::{FarOutcome, FarSearch};
    use crate::nav::ground::Closed;
    use crate::nav::wayfinder::Wayfinder;
    use std::collections::BTreeMap;

    struct Dice(u64);
    impl Dice {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            (self.next() >> 11) % n
        }
        fn one_in(&mut self, n: u64) -> bool {
            self.below(n) == 0
        }
    }

    /// Whole-cell worlds: a body one cell wide, on a grid of cells `C` across
    /// with a floor or two in each.
    const C: f32 = 0.6;
    const SIDE: i32 = 9;
    const WALKER: Body = Body {
        radius: 1.0,
        height: 1.8,
        step: 0.3,
        slope: 0.0,
        drop: 1.5,
    };

    /// The floors of each cell, by index of height, and whether it's loaded.
    struct Plan {
        floors: BTreeMap<(i32, i32), Vec<(f32, u16)>>,
        lost: Option<(i32, i32)>,
    }

    /// The same world as the search sees it: a survey that says a body fits
    /// wherever there is headroom, so the oracle needs no shapes.
    impl Survey for Plan {
        fn open(&mut self, lo: [f32; 2], _: [f32; 2], _: f32) -> bool {
            let wide = TILE as f32 * C;
            self.lost.is_none_or(|(x, z)| {
                (lo[0] / wide).round() as i32 != x || (lo[1] / wide).round() as i32 != z
            })
        }
        fn column(&mut self, x: f32, z: f32, out: &mut Vec<Face>) {
            let key = ((x / C).floor() as i32, (z / C).floor() as i32);
            for &(y, owner) in self.floors.get(&key).into_iter().flatten() {
                out.push(Face {
                    y,
                    level: 1.0,
                    up: true,
                    owner,
                });
                out.push(Face {
                    y: y - 0.1,
                    level: 1.0,
                    up: false,
                    owner,
                });
            }
        }
        fn fits(&mut self, _: [f32; 3], _: &Body, _: f32) -> bool {
            true
        }
        fn free(&mut self, _: [f32; 3], _: &Body) -> bool {
            true
        }
    }

    type At = (i32, i32, usize);

    impl Plan {
        fn loaded(&self, x: i32, z: i32) -> bool {
            self.lost != Some((x.div_euclid(TILE), z.div_euclid(TILE)))
        }
        fn of(&self, x: i32, z: i32) -> &[(f32, u16)] {
            if !self.loaded(x, z) {
                return &[];
            }
            self.floors.get(&(x, z)).map_or(&[], Vec::as_slice)
        }
        fn head(&self, x: i32, z: i32, i: usize) -> f32 {
            self.of(x, z)
                .get(i + 1)
                .map_or(f32::INFINITY, |next| next.0 - 0.1 - self.of(x, z)[i].0)
        }
        fn stands(&self, (x, z, i): At) -> bool {
            self.head(x, z, i) >= WALKER.height
        }
        /// Free from `y` up for a body, by looking at every floor there.
        fn clear(&self, x: i32, z: i32, y: f32) -> bool {
            let floors = self.of(x, z);
            let covered = floors
                .iter()
                .any(|f| f.0 > y + WALKER.step && f.0 - 0.1 < y + WALKER.height);
            // A slab with nothing under it hides how thick it is.
            !covered && (floors.is_empty() || floors.iter().any(|f| f.0 <= y + WALKER.step))
        }

        /// Where a move leads, the seconds it takes and those a ledge adds.
        fn moves(&self, at: At) -> Vec<(At, f32, f32)> {
            let (x, z, i) = at;
            let y = self.of(x, z)[i].0;
            let mut out = Vec::new();
            for (dx, dz) in [
                (1, 0),
                (-1, 0),
                (0, 1),
                (0, -1),
                (1, 1),
                (1, -1),
                (-1, 1),
                (-1, -1),
            ] {
                let straight = dx == 0 || dz == 0;
                let apart = C * if straight { 1.0 } else { 2f32.sqrt() };
                let step = (0..self.of(x + dx, z + dz).len()).find(|&j| {
                    let to = (x + dx, z + dz, j);
                    let rise = self.of(to.0, to.1)[j].0 - y;
                    self.stands(to)
                        && rise.abs() <= WALKER.step + 1e-3
                        && self.head(x, z, i) >= WALKER.height + rise.max(0.0)
                        && self.head(to.0, to.1, j) >= WALKER.height + (-rise).max(0.0)
                });
                if let Some(j) = step {
                    let rise = self.of(x + dx, z + dz)[j].0 - y;
                    out.push(((x + dx, z + dz, j), apart.hypot(rise) / 2.0, 0.0));
                    continue;
                }
                let level = |f: &(f32, u16)| (f.0 - y).abs() <= WALKER.step;
                if !straight
                    || !self.loaded(x + dx, z + dz)
                    || self.of(x + dx, z + dz).iter().any(level)
                    || !self.clear(x + dx, z + dz, y)
                {
                    continue;
                }
                for k in 2..=4 {
                    let (nx, nz) = (x + dx * k, z + dz * k);
                    if !self.loaded(nx, nz) {
                        break;
                    }
                    let floors = self.of(nx, nz);
                    let under = (0..floors.len())
                        .rev()
                        .find(|&j| floors[j].0 <= y + WALKER.step);
                    if let Some(j) = under {
                        let fall = y - floors[j].0;
                        let fine = self.stands((nx, nz, j))
                            && self.head(nx, nz, j) >= WALKER.height + fall.max(0.0);
                        if level(&floors[j]) {
                            if fine && k == 2 {
                                out.push(((nx, nz, j), C * 2.0 / 2.0, 0.0));
                            }
                            break;
                        }
                        if fine && fall <= WALKER.drop {
                            out.push(((nx, nz, j), (C * k as f32).hypot(fall) / 2.0, 0.3));
                            break;
                        }
                    }
                    if !self.clear(nx, nz, y) {
                        break;
                    }
                }
            }
            out
        }

        fn middle(&self, (x, z, i): At) -> [f32; 3] {
            [
                (x as f32 + 0.5) * C,
                self.of(x, z)[i].0,
                (z as f32 + 0.5) * C,
            ]
        }
    }

    fn world(dice: &mut Dice) -> Plan {
        let mut floors = BTreeMap::new();
        let holes = 3 + dice.below(5);
        for x in -SIDE..SIDE {
            for z in -SIDE..SIDE {
                if dice.one_in(holes) {
                    continue;
                }
                let low = dice.below(5) as f32 * 0.25;
                let mut here = vec![(low, u16::from(dice.one_in(12)) * 4)];
                if dice.one_in(3) {
                    here.push((low + 1.2 + dice.below(5) as f32 * 0.4, 0));
                }
                floors.insert((x, z), here);
            }
        }
        Plan {
            floors,
            lost: dice
                .one_in(3)
                .then(|| (dice.below(2) as i32 - 1, dice.below(2) as i32 - 1)),
        }
    }

    #[test]
    fn every_answer_is_the_one_found_by_trying_everything() {
        let rounds: u64 = std::env::var("NAV_WORLDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(400);
        let (mut routes, mut nones, mut unsure, mut linked, mut bracketed) = (0, 0, 0, 0, 0);
        let (mut roundabout, mut lines) = (0.0, 0);
        for seed in 1..=rounds {
            let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let mut plan = world(&mut dice);
            let all: Vec<At> = plan
                .floors
                .keys()
                .flat_map(|&(x, z)| (0..plan.of(x, z).len()).map(move |i| (x, z, i)))
                .filter(|at| plan.stands(*at))
                .collect();
            if all.len() < 10 {
                continue;
            }
            let pick = |dice: &mut Dice| all[dice.below(all.len() as u64) as usize];
            let (from, to) = (pick(&mut dice), pick(&mut dice));
            let mut links = Vec::new();
            for id in 0..dice.below(4) as u32 {
                let (a, b) = (pick(&mut dice), pick(&mut dice));
                links.push((id, a, b, dice.below(12) as f32 * 0.25));
            }
            // Owner 4 is a deck: walked over by nobody, ridden by link.
            let deck_links: Vec<(At, f32, bool)> = (0..dice.below(4))
                .map(|i| (pick(&mut dice), 1.0, i % 2 == 0))
                .collect();
            let muddy = dice.one_in(2);
            let area = NavArea {
                center: [0.0, 0.0],
                size: [5.0 * C, 40.0],
                cost: [0.5, 3.0][dice.below(2) as usize],
                layers: 0,
            };
            let factor = |p: [f32; 3]| {
                if muddy && p[0].abs() <= 2.5 * C {
                    area.cost
                } else {
                    1.0
                }
            };
            let allowed = |at: &At| plan.of(at.0, at.1)[at.2].1 != 4;
            // Every cost, until nothing gets cheaper. The deck is one place.
            let mut cost: BTreeMap<At, f32> = BTreeMap::from([(from, 0.0)]);
            let mut deck = f32::INFINITY;
            loop {
                let mut better = false;
                for (at, c) in cost.clone() {
                    let mut relax = |to: At, c: f32| {
                        if allowed(&to) && cost.get(&to).is_none_or(|was| c < was - 1e-5) {
                            cost.insert(to, c);
                            better = true;
                        }
                    };
                    for (next, long, ledge) in plan.moves(at) {
                        relax(next, c + long * factor(plan.middle(next)) + ledge);
                    }
                    for &(_, a, b, long) in &links {
                        if a == at {
                            relax(b, c + long);
                        }
                    }
                    for &(stop, long, on) in &deck_links {
                        if on && stop == at && c + long < deck - 1e-5 {
                            deck = c + long;
                            better = true;
                        }
                    }
                }
                for &(stop, long, on) in &deck_links {
                    if !on && deck.is_finite() && allowed(&stop) {
                        let c = deck + long;
                        if cost.get(&stop).is_none_or(|was| c < was - 1e-5) {
                            cost.insert(stop, c);
                            better = true;
                        }
                    }
                }
                if !better {
                    break;
                }
            }
            let floor = |at: At| End::Floor(plan.middle(at));
            let mut all_links: Vec<Link> = links
                .iter()
                .map(|&(id, a, b, cost)| Link {
                    id,
                    from: floor(a),
                    to: floor(b),
                    cost,
                })
                .collect();
            for (i, &(stop, cost, on)) in deck_links.iter().enumerate() {
                let (from, to) = if on {
                    (floor(stop), End::Deck(4))
                } else {
                    (End::Deck(4), floor(stop))
                };
                all_links.push(Link {
                    id: 100 + i as u32,
                    from,
                    to,
                    cost,
                });
            }
            let rules = Rules {
                speed: 2.0,
                areas: if muddy {
                    vec![area.clone()]
                } else {
                    Vec::new()
                },
                layer: 1,
                links: all_links,
                decks: vec![4],
                ..Rules::default()
            };
            let (start, goal) = (plan.middle(from), plan.middle(to));
            let mut ground = Ground::new(WALKER);
            assert!((ground.cell() - C).abs() < 1e-6);
            let deck_rules = rules.clone();
            let mut far =
                FarSearch::new(Start::Feet(start), start, near(goal, 0.1), rules.clone()).unwrap();
            let mut search = Search::new(Start::Feet(start), near(goal, 0.1), rules);
            // In helpings of any size.
            let bite = 1 + dice.below(3000) as usize;
            let outcome = loop {
                match search.advance(&mut ground, &mut plan, bite) {
                    Outcome::Looking => {}
                    done => break done,
                }
            };
            // A storey is half a metre, so a floor just under it counts too.
            let best = cost
                .iter()
                .filter(|(at, _)| {
                    let y = plan.of(at.0, at.1)[at.2].0;
                    (at.0, at.1) == (to.0, to.1)
                        && (y - goal[1]).max(goal[1] - (y + WALKER.height)) <= 0.5
                })
                .map(|(_, c)| *c)
                .reduce(f32::min);
            // Over the regions there is a way in the very same worlds.
            let mut regions = Ground::new(WALKER);
            regions.close(Closed {
                decks: vec![4],
                shut: Vec::new(),
            });
            let across = loop {
                match far.advance(&mut regions, &mut plan, bite) {
                    FarOutcome::Looking => {}
                    done => break done,
                }
            };
            // And following that line comes to the goal, a stretch at a time.
            if let (FarOutcome::Found(route), Some(best)) = (&across, best) {
                let (mut feet, mut spent) = (start, 0.0);
                let mut line = Some(route.clone().into());
                for stretch in 0.. {
                    let Some(rest) = line else { break };
                    assert!(stretch < 100, "world {seed} never ends");
                    let mut way = Wayfinder::new(
                        Start::Feet(feet),
                        feet,
                        near(goal, 0.1),
                        deck_rules.clone(),
                        Some(rest),
                    );
                    let route = loop {
                        match way.advance(&mut regions, &mut plan, bite) {
                            Outcome::Looking => {}
                            Outcome::Found(route) => break route,
                            other => panic!("world {seed}: {other:?}"),
                        }
                    };
                    spent += route.cost;
                    feet = match route.legs.last() {
                        Some(Leg::Walk(ways)) => ways.last().map_or(feet, |way| way.at),
                        Some(Leg::Link(_, End::Floor(at))) => *at,
                        _ => feet,
                    };
                    line = way.line();
                }
                assert!(spent > best - 1e-2, "world {seed}: {spent} for {best}");
                roundabout += spent.max(0.1) / best.max(0.1);
                lines += 1;
            }
            match (&across, best) {
                (FarOutcome::Found(_), Some(_)) | (FarOutcome::NoWay, None) => {}
                (FarOutcome::Unknown, None) => assert!(plan.lost.is_some(), "world {seed}"),
                // It stands on the deck, which is in no region.
                (FarOutcome::Astray, _) => {
                    assert_eq!(plan.of(from.0, from.1)[from.2].1, 4, "world {seed}")
                }
                (got, best) => panic!("world {seed}: {got:?} against {best:?}"),
            }
            match (outcome, best) {
                (Outcome::Found(route), Some(best)) => {
                    assert!(
                        (route.cost - best).abs() < 1e-2,
                        "world {seed}: {} against {best}",
                        route.cost
                    );
                    assert!(route.least <= best + 1e-2, "world {seed}");
                    routes += 1;
                    linked += usize::from(route.legs.iter().any(|l| matches!(l, Leg::Link(..))));
                    bracketed += usize::from(route.least < route.cost);
                }
                (Outcome::NoWay, None) => {
                    nones += 1;
                }
                (Outcome::Unknown, None) => {
                    assert!(plan.lost.is_some(), "world {seed}");
                    unsure += 1;
                }
                (got, best) => panic!("world {seed}: {got:?} against {best:?}"),
            }
        }
        println!(
            "{routes} routes ({linked} by a link, {bracketed} maybe not the best), {nones} none, {unsure} unknown"
        );
        let roundabout = roundabout / lines as f32;
        println!("by the regions {roundabout} times as long");
        assert!(roundabout < 1.1, "{roundabout}");
        assert!(routes > 100 && nones > 20 && unsure > 5 && linked > 5 && bracketed > 5);
    }
}

mod far {
    use super::*;
    use crate::nav::far::{FarOutcome, FarRoute, FarSearch};
    use crate::nav::ground::Closed;
    use crate::nav::wayfinder::Wayfinder;

    fn seek_far(
        ground: &mut Ground,
        world: &mut Blocks,
        from: [f32; 3],
        goal: Goal,
        rules: Rules,
    ) -> FarOutcome {
        let mut search = FarSearch::new(Start::Feet(from), from, goal, rules).unwrap();
        loop {
            match search.advance(ground, world, 2_000) {
                FarOutcome::Looking => {}
                done => return done,
            }
        }
    }

    fn long(from: [f32; 3], route: &FarRoute) -> f32 {
        let mut at = from;
        let mut long = 0.0;
        for stage in &route.stages {
            if stage.link.is_none() {
                long += (stage.at[0] - at[0]).hypot(stage.at[2] - at[2]);
            }
            at = stage.at;
        }
        long
    }

    #[test]
    fn a_far_way_is_nearly_the_near_ones_length() {
        let mut world = Blocks::default();
        world.floor([-60.0, -60.0], [60.0, 60.0], 0.0);
        for x in -5..5 {
            for z in -5..5 {
                let (x, z) = (x as f32 * 11.0, z as f32 * 11.0);
                world.add([x + 2.0, 0.0, z + 2.0], [x + 9.5, 4.0, z + 9.0]);
            }
        }
        let mut ground = Ground::new(BODY);
        for (from, to) in [
            ([-54.0, 0.0, -55.0], [54.0, 0.0, 56.0]),
            ([-54.0, 0.0, 0.5], [56.0, 0.0, -3.0]),
            ([0.5, 0.0, 50.0], [1.0, 0.0, -40.0]),
        ] {
            let goal = near(to, 0.5);
            let FarOutcome::Found(far) = seek_far(&mut ground, &mut world, from, goal, rules())
            else {
                panic!("no way")
            };
            let exact = length(from, &found(seek(&mut world, BODY, from, goal, rules())));
            let far = long(from, &far);
            assert!(far < exact * 1.25 + 2.0, "{far} for {exact}");
        }
    }

    #[test]
    fn it_says_no_way_exactly_when_there_is_none() {
        let mut world = Blocks::default();
        world.floor([-20.0, -20.0], [20.0, 20.0], 0.0);
        let wall = world.add([-20.0, 0.0, -0.25], [20.0, 3.0, 0.25]);
        let _ = wall;
        let mut ground = Ground::new(BODY);
        let (from, goal) = ([0.0, 0.0, -10.0], near([0.0, 0.0, 10.0], 0.5));
        let ask = |ground: &mut Ground, world: &mut Blocks, rules| {
            seek_far(ground, world, from, goal, rules)
        };
        assert_eq!(ask(&mut ground, &mut world, rules()), FarOutcome::NoWay);
        // A link through it is a way, one way only.
        let link = Link {
            id: 7,
            from: End::Floor([5.0, 0.0, -2.0]),
            to: End::Floor([5.0, 0.0, 2.0]),
            cost: 1.0,
        };
        let through = Rules {
            links: vec![link],
            ..rules()
        };
        let FarOutcome::Found(route) = ask(&mut ground, &mut world, through.clone()) else {
            panic!("no way by the link")
        };
        assert_eq!(route.stages.iter().filter(|s| s.link.is_some()).count(), 1);
        let back = seek_far(
            &mut ground,
            &mut world,
            [0.0, 0.0, 10.0],
            near([0.0, 0.0, -10.0], 0.5),
            through,
        );
        assert_eq!(back, FarOutcome::NoWay);
        // Somewhere nobody can stand is no way, without a look at the rest.
        let before = ground.sorted;
        let inside = near([0.0, 0.0, 0.0], 0.2);
        assert_eq!(
            seek_far(&mut ground, &mut world, from, inside, rules()),
            FarOutcome::NoWay
        );
        assert!(ground.sorted <= before + 1);
    }

    #[test]
    fn a_place_that_never_rests_does_not_hold_the_search_up() {
        let mut world = Blocks::default();
        world.floor([-40.0, -40.0], [40.0, 40.0], 0.0);
        let mut ground = Ground::new(BODY);
        let (from, goal) = ([-35.0, 0.0, 0.0], near([35.0, 0.0, 0.0], 0.5));
        let mut search = FarSearch::new(Start::Feet(from), from, goal, rules()).unwrap();
        for tick in 0.. {
            // A gate halfway that opens or shuts every tick.
            ground.changed([-0.5, -2.0], [0.5, 2.0]);
            match search.advance(&mut ground, &mut world, 500) {
                FarOutcome::Looking => assert!(tick < 1000),
                FarOutcome::Found(route) => {
                    let clear = |at: [f32; 3]| at[0].abs() > 0.5 || at[2].abs() > 2.0;
                    assert!(route.stages.iter().all(|stage| clear(stage.at)));
                    break;
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn what_is_closed_is_left_out_and_let_in_again() {
        let mut world = Blocks::default();
        world.floor([-20.0, -20.0], [20.0, 20.0], 0.0);
        let mut ground = Ground::new(BODY);
        let (from, goal) = ([0.0, 0.0, -10.0], near([0.0, 0.0, 10.0], 0.5));
        let across = Zone {
            lo: [-30.0, -1.0, -1.0],
            hi: [30.0, 3.0, 1.0],
        };
        let way = |ground: &mut Ground, world: &mut Blocks| {
            matches!(
                seek_far(ground, world, from, goal, rules()),
                FarOutcome::Found(_)
            )
        };
        assert!(way(&mut ground, &mut world));
        ground.close(Closed {
            decks: Vec::new(),
            shut: vec![across],
        });
        assert!(!way(&mut ground, &mut world));
        ground.close(Closed::default());
        assert!(way(&mut ground, &mut world));
    }
    /// Walks as a journey does: half of each stretch, then on to the next.
    fn follow(
        ground: &mut Ground,
        world: &mut Blocks,
        from: [f32; 3],
        goal: Goal,
        mut change: impl FnMut(usize, &mut Ground, &mut Blocks),
    ) -> Result<(f32, usize), Outcome> {
        let (mut feet, mut walked, mut most) = (from, 0.0, 0);
        let mut line = None;
        for stretch in 0..200 {
            let mut way = Wayfinder::new(Start::Feet(feet), feet, goal, rules(), line);
            let route = loop {
                match way.advance(ground, world, 500) {
                    Outcome::Looking => {}
                    Outcome::Found(route) => break route,
                    other => return Err(other),
                }
            };
            most = most.max(way.places);
            line = way.line();
            let whole = length(feet, &route);
            let mut left = if line.is_some() { whole * 0.5 } else { whole };
            for leg in &route.legs {
                let Leg::Walk(ways) = leg else {
                    panic!("a link")
                };
                for way in ways {
                    let far = (way.at[0] - feet[0]).hypot(way.at[2] - feet[2]);
                    let part = (left / far.max(1e-6)).min(1.0);
                    feet = [0, 1, 2].map(|a| feet[a] + (way.at[a] - feet[a]) * part);
                    (walked, left) = (walked + far * part, left - far * part);
                }
            }
            if line.is_none() {
                return Ok((walked, most));
            }
            change(stretch, ground, world);
        }
        panic!("it never came there")
    }

    #[test]
    fn a_far_walk_goes_by_stretches_and_is_nearly_the_shortest() {
        let mut world = Blocks::default();
        world.floor([-60.0, -60.0], [60.0, 60.0], 0.0);
        for x in -5..5 {
            for z in -5..5 {
                let (x, z) = (x as f32 * 11.0, z as f32 * 11.0);
                world.add([x + 2.0, 0.0, z + 2.0], [x + 9.5, 4.0, z + 9.0]);
            }
        }
        let mut ground = Ground::new(BODY);
        for (from, to) in [
            ([-54.0, 0.0, -55.0], [54.0, 0.0, 56.0]),
            ([-54.0, 0.0, 0.5], [56.0, 0.0, -3.0]),
            ([0.5, 0.0, 50.0], [1.0, 0.0, -40.0]),
        ] {
            let goal = near(to, 0.5);
            let mut search = Search::new(Start::Feet(from), goal, rules());
            let route = loop {
                match search.advance(&mut ground, &mut world, 5_000) {
                    Outcome::Looking => {}
                    Outcome::Found(route) => break route,
                    other => panic!("{other:?}"),
                }
            };
            let exact = length(from, &route);
            // Once with the ground new, once with it known.
            follow(&mut ground, &mut world, from, goal, |_, _, _| {}).unwrap();
            let (walked, most) = follow(&mut ground, &mut world, from, goal, |_, _, _| {}).unwrap();
            println!(
                "{walked} for {exact}, {most} places at most for {}",
                search.places
            );
            assert!(walked < exact * 1.08, "{walked} for {exact}");
            assert!(most < 6_000, "{most} for {}", search.places);
        }
    }

    #[test]
    fn a_wall_put_across_the_line_sends_it_round() {
        let mut world = Blocks::default();
        world.floor([-60.0, -20.0], [60.0, 20.0], 0.0);
        let mut ground = Ground::new(BODY);
        let goal = near([55.0, 0.0, 0.0], 0.5);
        let wall = ([20.0, 0.0, -20.0], [21.0, 3.0, 15.0]);
        let (walked, _) = follow(
            &mut ground,
            &mut world,
            [-55.0, 0.0, 0.0],
            goal,
            |stretch, ground, world| {
                if stretch == 1 {
                    world.add(wall.0, wall.1);
                    ground.changed([20.0, -20.0], [21.0, 15.0]);
                }
            },
        )
        .unwrap();
        assert!((116.0..140.0).contains(&walked), "{walked}");
        world.add([20.0, 0.0, 14.0], [21.0, 3.0, 20.0]);
        ground.changed([20.0, 14.0], [21.0, 20.0]);
        assert_eq!(
            follow(
                &mut ground,
                &mut world,
                [-55.0, 0.0, 0.0],
                goal,
                |_, _, _| {}
            ),
            Err(Outcome::NoWay)
        );
    }
}
