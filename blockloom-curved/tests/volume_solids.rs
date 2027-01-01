//! Solids, sight and moving bodies in space that curves, against samples,
//! closed forms and tiny steps.

use blockloom_curved::volume::{
    Body, Core, Other, Pose, Ray, Shape, Stuck, V3, V4, Volume, World, about, gap,
};
use std::f64::consts::{FRAC_PI_2, PI};

const R: f64 = 8.0;

fn all() -> [Volume; 3] {
    [Volume::flat(), Volume::sphere(R), Volume::hyperbolic(R)]
}

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn within(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next()
    }

    fn way(&mut self) -> V3 {
        loop {
            let v = [0; 3].map(|_| self.within(-1.0, 1.0));
            let n = len(v);
            if (0.1..1.0).contains(&n) {
                return v.map(|c| c / n);
            }
        }
    }

    fn pose(&mut self, space: &Volume, far: f64) -> Pose {
        let p = times(self.way(), self.within(0.0, far));
        space.typed(p, about(self.way(), self.within(0.0, PI)))
    }
}

fn len(v: V3) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn times(v: V3, by: f64) -> V3 {
    v.map(|c| c * by)
}

/// A spot of a block, `u` from -1 to 1 along each axis, where straight is
/// drawn straight.
fn spot(space: &Volume, half: V3, u: V3) -> V4 {
    let k = half.map(|h| space.tn(h / space.radius()));
    space.settle([u[0] * k[0], u[1] * k[1], u[2] * k[2], 1.0])
}

#[test]
fn the_nearest_spot_of_a_block_is_nearer_than_every_sampled_one() {
    let mut dice = Dice(5);
    for space in all() {
        for _ in 0..120 {
            let half = [0; 3].map(|_| dice.within(0.1, 3.0));
            let on = dice.pose(&space, 5.0);
            let p = dice.pose(&space, 10.0);
            let found = gap(&space, &Shape::ball(1e-9), &p, &Shape::block(half), &on);
            let n = 14;
            let mut least = f64::INFINITY;
            for i in 0..=n {
                for j in 0..=n {
                    for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                        for side in [-1.0, 1.0] {
                            let mut u = [side; 3];
                            u[a] = f64::from(i) / f64::from(n) * 2.0 - 1.0;
                            u[b] = f64::from(j) / f64::from(n) * 2.0 - 1.0;
                            let q = on.of(spot(&space, half, u));
                            least = least.min(space.distance(p.at(), q));
                        }
                    }
                }
            }
            if found.distance > 0.0 {
                assert!(found.distance <= least + 1e-7, "{} {least}", found.distance);
                assert!(least - found.distance < 0.25, "{} {least}", found.distance);
                // What it says is the nearest spot is one, and is that far.
                let d = space.distance(p.at(), found.at);
                assert!((d - found.distance).abs() < 1e-6);
            } else {
                assert!(-found.distance <= least + 1e-6);
            }
        }
    }
}

/// Two blocks, two capsules and mixtures, against the least over many pairs.
#[test]
fn two_solids_are_as_near_as_their_nearest_spots() {
    let mut dice = Dice(9);
    for space in all() {
        for round in 0..60 {
            let make = |dice: &mut Dice, kind: usize| match kind {
                0 => Shape::block([0; 3].map(|_| dice.within(0.2, 1.5))),
                1 => Shape::capsule(0.3, 1.8),
                _ => Shape::ball(0.4),
            };
            let (a, b) = (make(&mut dice, round % 3), make(&mut dice, round % 2));
            let (at, on) = (dice.pose(&space, 4.0), dice.pose(&space, 4.0));
            let found = gap(&space, &a, &at, &b, &on).distance;
            let turned = gap(&space, &b, &on, &a, &at).distance;
            assert!(
                (found - turned).abs() < 2e-5 || found < 0.0,
                "{found} {turned}"
            );
            if found < 0.0 {
                continue;
            }
            let any = |dice: &mut Dice, s: &Shape| match s.core {
                Core::Block(h) => spot(&space, h, [0; 3].map(|_| dice.within(-1.0, 1.0))),
                Core::Line(h) => space.go([0.0, dice.within(-h, h), 0.0]).at(),
                Core::Point => [0.0, 0.0, 0.0, 1.0],
            };
            for _ in 0..3000 {
                let (p, q) = (at.of(any(&mut dice, &a)), on.of(any(&mut dice, &b)));
                let d = space.distance(p, q) - a.skin - b.skin;
                assert!(d >= found - 1e-6, "{d} {found}");
            }
        }
    }
}

#[test]
fn sight_enters_where_small_steps_do() {
    let mut dice = Dice(17);
    for space in all() {
        let mut hits = 0;
        for round in 0..400 {
            let half = [0; 3].map(|_| dice.within(0.1, 2.0));
            let shape = match round % 3 {
                0 => Shape::ball(1.0),
                1 => Shape::capsule(0.4, 2.2),
                _ => Shape::block(half),
            };
            let on = dice.pose(&space, 5.0);
            let eye = dice.pose(&space, 9.0);
            if gap(&space, &Shape::ball(1e-9), &eye, &shape, &on).distance < 0.05 {
                continue;
            }
            // Half of them look about where the thing is.
            let ahead = if round % 2 == 0 {
                let way = space.way(&eye, on.at()).along;
                let aim = times(way, 1.0 / len(way));
                let off = times(dice.way(), 0.12);
                [aim[0] + off[0], aim[1] + off[1], aim[2] + off[2]]
            } else {
                dice.way()
            };
            let ray = Ray::of(&eye, ahead);
            let reach = 20.0;
            let met = ray.meets(&space, &shape, &on, reach);
            let inside = |t: f64| {
                let p = space.go(space_log(&space, ray.at(&space, t)));
                gap(&space, &Shape::ball(1e-9), &p, &shape, &on).distance
            };
            let n = 1500;
            let least = (0..=n)
                .map(|i| reach * f64::from(i) / f64::from(n))
                .map(|t| (t, inside(t)))
                .find(|(_, d)| *d <= 0.0);
            match (met.first(), least) {
                (Some(met), Some((t, _))) => {
                    hits += 1;
                    assert!(
                        (-1e-6..reach / f64::from(n) + 1e-6).contains(&(t - met.distance)),
                        "{} {t}",
                        met.distance
                    );
                    assert!(inside(met.distance).abs() < 1e-5);
                }
                (Some(met), None) => assert!(inside(met.distance).abs() < 1e-5),
                (None, Some((t, d))) => panic!("went through one at {t}: {d}"),
                (None, None) => {}
            }
        }
        assert!(hits > 60, "{hits}");
    }
}

fn space_log(space: &Volume, p: V4) -> V3 {
    space.log(p).along
}

#[test]
fn on_a_sphere_a_thing_is_seen_both_ways_round() {
    let space = Volume::sphere(R);
    let on = space.go([0.0, 0.0, -6.0]);
    for shape in [Shape::ball(0.5), Shape::block([0.5; 3])] {
        let seen = |ahead: V3| {
            Ray::of(&Pose::MIDDLE, ahead).meets(&space, &shape, &on, 2.0 * PI * R - 0.01)
        };
        let near = seen([0.0, 0.0, -1.0]);
        let far = seen([0.0, 0.0, 1.0]);
        assert!((near[0].distance - 5.5).abs() < 1e-5 && near[0].pass == 0);
        let round = 2.0 * PI * R - 6.5;
        assert!(
            (far[0].distance - round).abs() < 1e-5 && far[0].pass == 1,
            "{far:?}"
        );
    }
}

const BODY: Body = Body {
    shape: Shape {
        core: Core::Point,
        skin: 0.3,
    },
    clear: 0.01,
};

fn no(_: usize) -> bool {
    false
}

/// Six walls round the middle, `a` metres away, big enough to meet.
fn room(space: Volume, a: f64) -> World {
    let mut world = World::new(space);
    let thick = 0.15;
    for axis in 0..3 {
        for side in [1.0, -1.0] {
            let mut to = [0.0; 3];
            to[axis] = side * (a + thick);
            let mut half = [a * 1.3; 3];
            half[axis] = thick;
            let pose = space.go(to);
            world.others.push(Other::still(Shape::block(half), pose));
        }
    }
    world
}

#[test]
fn nothing_gets_out_of_a_room_however_fast() {
    let mut dice = Dice(21);
    for space in all() {
        let world = room(space, 3.0);
        for far in [0.05, 1.0, 40.0, 400.0] {
            let mut at = Pose::MIDDLE;
            for _ in 0..60 {
                let moved = world.go(&BODY, &at, times(dice.way(), far), &no);
                assert!(moved.stuck != Stuck::Caught);
                at = moved.pose;
                let near = world.nearest(&BODY.shape, &at, 100.0, 1.0, &no).unwrap().1;
                assert!(near.distance > 0.008, "{far}: {near:?}");
                assert!(space.distance(at.at(), Pose::MIDDLE.at()) < 5.2);
            }
        }
    }
}

/// Up, sideways and ahead are the same to a body: the same room turned a
/// quarter gives the same walk turned a quarter.
#[test]
fn turned_a_quarter_it_all_goes_the_same() {
    for space in all() {
        let world = room(space, 3.0);
        let run = |ways: [V3; 4]| {
            let mut at = Pose::MIDDLE;
            for way in ways {
                at = world.go(&BODY, &at, way, &no).pose;
            }
            space.type_out(&at).0
        };
        let side = run([
            [2.0, 0.3, 0.1],
            [4.0, 1.0, 0.0],
            [-1.0, 3.0, 2.0],
            [0.0, 0.5, 4.0],
        ]);
        // x to y, y to z, z to x.
        let up = run([
            [0.1, 2.0, 0.3],
            [0.0, 4.0, 1.0],
            [2.0, -1.0, 3.0],
            [4.0, 0.0, 0.5],
        ]);
        for i in 0..3 {
            assert!((side[i] - up[(i + 1) % 3]).abs() < 1e-6, "{side:?} {up:?}");
        }
    }
}

#[test]
fn a_gap_a_little_wider_than_the_body_lets_it_by_and_no_narrower() {
    for space in all() {
        for (wide, passes) in [(0.64, true), (0.59, false)] {
            let mut world = World::new(space);
            for side in [1.0, -1.0] {
                let between = space.go([0.0, 0.0, -2.0]);
                let pose = space.travel(&between, [side * (1.0 + wide * 0.5), 0.0, 0.0]);
                world
                    .others
                    .push(Other::still(Shape::block([1.0, 2.5, 0.2]), pose));
            }
            let moved = world.go(&BODY, &Pose::MIDDLE, [0.0, 0.0, -4.0], &no);
            let gone = space.log(moved.pose.at()).along[2];
            assert_eq!(gone < -3.9, passes, "{wide}: {gone}");
        }
    }
}

/// Two bridges that start as far apart and climb: one further up is where
/// the study's rails say it is, so a body fits between them there or not.
#[test]
fn rails_that_climb_part_by_what_the_study_says() {
    for (space, fits) in [(Volume::hyperbolic(R), true), (Volume::flat(), false)] {
        let mut world = World::new(space);
        for side in [1.0, -1.0] {
            let start = space.go([side * 0.45, 0.0, 0.0]);
            let pose = space.travel(&start, [0.0, 7.0, 0.0]);
            world.others.push(Other::still(Shape::ball(0.2), pose));
        }
        // Through the middle of the two, from one side to the other.
        let from = space.travel(&Pose::MIDDLE, [0.0, 7.0, 0.0]);
        let from = space.travel(&from, [0.0, 0.0, 2.0]);
        let moved = world.go(&BODY, &from, [0.0, 0.0, -4.0], &no);
        assert_eq!(moved.touches.is_empty(), fits);
    }
}

#[test]
fn a_wall_that_comes_pushes_and_never_passes() {
    for space in all() {
        for speed in [0.02, 0.4, 3.0] {
            let mut world = World::new(space);
            let wall = |x: f64| space.go([x, 0.0, 0.0]);
            world
                .others
                .push(Other::still(Shape::block([0.1, 2.0, 2.0]), wall(-6.0)));
            let mut at = Pose::MIDDLE;
            let mut x = -6.0;
            while x < 5.0 {
                let before = world.others[0].pose;
                x += speed;
                world.others[0].pose = wall(x);
                world.others[0].before = Some(before);
                at = world.go(&BODY, &at, [0.0, 0.0, 0.0], &no).pose;
                let p = space.log(at.at()).along[0];
                assert!(p - x > 0.39 || x < -1.0, "{speed}: wall {x}, body {p}");
            }
            assert!(space.log(at.at()).along[0] > 5.0);
        }
    }
}

#[test]
fn sliding_keeps_to_the_wall_and_loses_only_what_goes_into_it() {
    for space in all() {
        let mut world = World::new(space);
        let pose = space.go([0.0, -1.0, 0.0]);
        world
            .others
            .push(Other::still(Shape::block([6.0, 0.2, 6.0]), pose));
        let mut at = Pose::MIDDLE;
        let mut v = [1.0, -1.0, 0.0];
        for _ in 0..30 {
            let moved = world.go(&BODY, &at, times(v, 0.1), &no);
            at = moved.pose;
            v = times(moved.left, 10.0);
        }
        let near = world.nearest(&BODY.shape, &at, 9.0, 1.0, &no).unwrap().1;
        assert!((0.008..0.03).contains(&near.distance), "{near:?}");
        assert!((v[0] - 1.0).abs() < 0.2, "{v:?}");
    }
    // A quarter turn about an axis is what it says, for the test's own sake.
    let q = about([0.0, 1.0, 0.0], FRAC_PI_2);
    let to = Pose::turned(q).along([0.0, 0.0, -1.0]);
    assert!((to[0] + 1.0).abs() < 1e-12);
}

/// Any way through a clutter of blocks, held to tiny looks along it.
#[test]
fn a_long_step_never_skips_over_what_tiny_looks_would_find() {
    let mut dice = Dice(0x51DE);
    for space in all() {
        let mut met = 0;
        for _ in 0..800 {
            let mut world = World::new(space);
            for _ in 0..6 {
                let half = [0; 3].map(|_| dice.within(0.03, 1.2));
                let pose = dice.pose(&space, 4.0);
                world.others.push(Other::still(Shape::block(half), pose));
            }
            let body = Body {
                shape: match dice.within(0.0, 3.0) as u32 {
                    0 => Shape::ball(0.3),
                    1 => Shape::capsule(0.3, 1.6),
                    _ => Shape::eased([0.3, 0.2, 0.4], 0.01),
                },
                clear: 0.01,
            };
            let from = dice.pose(&space, 4.0);
            let near = |pose: &Pose| {
                (world.others.iter())
                    .map(|o| gap(&space, &body.shape, pose, &o.shape, &o.pose).distance)
                    .fold(f64::INFINITY, f64::min)
            };
            if near(&from) < body.clear {
                continue;
            }
            let along = times(dice.way(), dice.within(0.05, 5.0));
            let (gone, hit) = world.meets(&body.shape, &from, along, &no);
            let looks = 150;
            for i in 0..=looks {
                let here =
                    space.travel(&from, times(along, gone * f64::from(i) / f64::from(looks)));
                let d = near(&here);
                assert!(d > -2e-5, "{:?}: {d} at {i} of {gone}", body.shape.core);
            }
            if hit.is_some() {
                met += 1;
                let here = space.travel(&from, times(along, gone));
                assert!(near(&here) < 3e-4, "stopped short by {}", near(&here));
            }
        }
        assert!(met > 60, "{met}");
    }
}
