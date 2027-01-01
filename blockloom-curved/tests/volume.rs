//! Space that curves in three directions, held to answers worked out in other
//! models: laws of cosines and angle defects, pairs of unit quaternions for the
//! sphere, and two by two complex matrices for hyperbolic space.

use blockloom_curved::volume::{Pose, Quat, V3, Volume, about, angle, chain};
use blockloom_curved::{Place, Space, Way};
use std::f64::consts::{FRAC_PI_2, PI};

const R: f64 = 9.0;

fn curved() -> [Volume; 2] {
    [Volume::sphere(R), Volume::hyperbolic(R)]
}

/// Numbers that look random and are the same every time.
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
            let n = dot(v, v).sqrt();
            if (0.1..1.0).contains(&n) {
                return v.map(|c| c / n);
            }
        }
    }

    fn turn(&mut self) -> Quat {
        let axis = self.way();
        let by = self.within(0.0, PI);
        about(axis, by)
    }
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn times(a: V3, by: f64) -> V3 {
    a.map(|v| v * by)
}

fn plus(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// Two directions at right angles: a plane to do a figure in.
fn planes(dice: &mut Dice) -> Vec<(&'static str, V3, V3)> {
    let mut out = vec![
        ("XY", [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ("XZ", [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ("YZ", [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        // Tilted, as a sloping loop would be.
        (
            "tilted",
            [1.0, 0.0, 0.0],
            [0.0, 0.5f64.sqrt(), 0.5f64.sqrt()],
        ),
    ];
    for _ in 0..40 {
        let u = dice.way();
        let c = cross(u, dice.way());
        let n = dot(c, c).sqrt();
        if n > 0.1 {
            out.push(("random", u, times(c, 1.0 / n)));
        }
    }
    out
}

fn in_plane(u: V3, v: V3, by: f64) -> V3 {
    plus(times(u, by.cos()), times(v, by.sin()))
}

/// How far apart two straight ways of length `s` from one point end, by the
/// law of cosines.
fn law(space: &Volume, s: f64, between: f64) -> f64 {
    let a = s / R;
    if space.sign() < 0.0 {
        R * (a.cosh().powi(2) - a.sinh().powi(2) * between.cos()).acosh()
    } else {
        R * (a.cos().powi(2) + a.sin().powi(2) * between.cos()).acos()
    }
}

#[test]
fn straight_ways_part_the_same_in_every_plane() {
    let mut dice = Dice(7);
    for space in curved() {
        for (name, u, v) in planes(&mut dice) {
            for (s, by) in [(3.0, 0.3), (8.0, 1.1), (12.0, 2.2), (0.5, 0.01)] {
                let from = space.typed(times(dice.way(), 6.0), dice.turn());
                let a = space.travel(&from, times(u, s));
                let b = space.travel(&from, times(in_plane(u, v, by), s));
                let apart = space.distance(a.at(), b.at());
                let want = law(&space, s, by);
                assert!(
                    (apart - want).abs() < 1e-6,
                    "{name} {s} {by}: {apart} {want}"
                );
            }
        }
    }
}

/// Two rails that start side by side and as straight as each other. The
/// study's check V6.
#[test]
fn side_by_side_rails_part_or_meet_whichever_way_they_run() {
    let mut dice = Dice(11);
    for space in curved() {
        for (name, u, v) in planes(&mut dice) {
            let (a, s) = (1.8, 10.0);
            let middle = space.typed(times(dice.way(), 4.0), dice.turn());
            let rail = |side: f64| {
                let start = space.travel(&middle, times(v, a * 0.5 * side));
                space.travel(&start, times(u, s)).at()
            };
            let apart = space.distance(rail(1.0), rail(-1.0));
            let (a, s) = (a / R, s / R);
            let want = if space.sign() < 0.0 {
                2.0 * R * ((a / 2.0).sinh() * s.cosh()).asinh()
            } else {
                2.0 * R * ((a / 2.0).sin() * s.cos().abs()).asin()
            };
            assert!((apart - want).abs() < 1e-9, "{name}: {apart} {want}");
        }
    }
    // The numbers written down in the study: a .2, s 2, one metre round.
    let space = Volume::hyperbolic(1.0);
    let end = |side: f64| {
        let start = space.go([0.0, 0.1 * side, 0.0]);
        space.travel(&start, [0.0, 0.0, 2.0]).at()
    };
    assert!((space.distance(end(1.0), end(-1.0)) - 0.736_906_798_7).abs() < 1e-9);
}

/// Goes round a triangle from a corner with sides `a` and `b` and angle `by`
/// between them, and says how it comes home turned.
fn round(
    space: &Volume,
    from: &Pose,
    u: V3,
    v: V3,
    (a, b, by): (f64, f64, f64),
    pieces: u32,
) -> Quat {
    let corner = space.travel(from, times(u, a)).at();
    let last = space.travel(from, times(in_plane(u, v, by), b)).at();
    let mut at = *from;
    for to in [corner, last, from.at()] {
        for left in (1..=pieces).rev() {
            let way = space.way(&at, to).along;
            at = space.tidy(&space.travel(&at, times(way, 1.0 / f64::from(left))));
        }
    }
    space.turn_between(from, &at).unwrap()
}

/// How much a triangle's angles come to more than half a turn, by the laws of
/// cosines and sines alone.
fn excess(space: &Volume, (a, b, by): (f64, f64, f64)) -> f64 {
    let (a, b) = (a / R, b / R);
    if space.sign() < 0.0 {
        let c = (a.cosh() * b.cosh() - a.sinh() * b.sinh() * by.cos()).acosh();
        let angle = |x: f64, y: f64, z: f64| {
            ((y.cosh() * z.cosh() - x.cosh()) / (y.sinh() * z.sinh())).acos()
        };
        by + angle(a, b, c) + angle(b, a, c) - PI
    } else {
        let c = (a.cos() * b.cos() + a.sin() * b.sin() * by.cos()).acos();
        let angle =
            |x: f64, y: f64, z: f64| ((x.cos() - y.cos() * z.cos()) / (y.sin() * z.sin())).acos();
        by + angle(a, b, c) + angle(b, a, c) - PI
    }
}

#[test]
fn a_triangle_turns_what_goes_round_it_about_its_own_plane() {
    let mut dice = Dice(23);
    for space in curved() {
        for (name, u, v) in planes(&mut dice) {
            let sides = (
                dice.within(3.0, 10.0),
                dice.within(3.0, 10.0),
                dice.within(0.4, 2.0),
            );
            let from = space.typed(times(dice.way(), 5.0), dice.turn());
            let want = excess(&space, sides);
            let normal = cross(u, v);
            for pieces in [1, 7] {
                let turn = round(&space, &from, u, v, sides, pieces);
                let got = 2.0 * dot([turn[0], turn[1], turn[2]], normal).atan2(turn[3]);
                assert!((got - want).abs() < 1e-7, "{name} {pieces}: {got} {want}");
                // All of it about the plane's normal and none about anything else.
                assert!((angle(turn) - want.abs()).abs() < 1e-7, "{name}");
            }
        }
    }
}

/// The other way round the same triangle turns it back, and the two one after
/// the other leave nothing.
#[test]
fn backwards_undoes_forwards() {
    let mut dice = Dice(31);
    for space in curved() {
        for (_, u, v) in planes(&mut dice) {
            let from = space.typed(times(dice.way(), 5.0), dice.turn());
            let a = space.travel(&from, times(u, 7.0)).at();
            let b = space.travel(&from, times(in_plane(u, v, 1.0), 6.0)).at();
            let walk = |start: Pose, stops: &[[f64; 4]]| {
                stops.iter().fold(start, |at, to| {
                    space.tidy(&space.travel(&at, space.way(&at, *to).along))
                })
            };
            let out = walk(from, &[a, b, from.at()]);
            let turned = space.turn_between(&from, &out).unwrap();
            assert!(angle(turned) > 0.05);
            let home = walk(out, &[b, a, from.at()]);
            assert!(angle(space.turn_between(&from, &home).unwrap()) < 1e-9);
        }
    }
}

type C = (f64, f64);
type M2 = [[C; 2]; 2];

fn cm(a: C, b: C) -> C {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

fn mm(a: &M2, b: &M2) -> M2 {
    std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let (x, y) = (cm(a[i][0], b[0][j]), cm(a[i][1], b[1][j]));
            (x.0 + y.0, x.1 + y.1)
        })
    })
}

/// exp(v . sigma / 2): straight travel in hyperbolic space as a 2 by 2 complex
/// matrix. Nothing in the crate knows of these.
fn boost(v: V3) -> M2 {
    let d = dot(v, v).sqrt();
    let (c, s) = ((d / 2.0).cosh(), (d / 2.0).sinh() / d);
    let [x, y, z] = times(v, s);
    [[(c + z, 0.0), (x, -y)], [(x, y), (c - z, 0.0)]]
}

/// The turn that a matrix of a round trip is: cos - i sin n . sigma.
fn spun(m: &M2) -> Quat {
    [-m[0][1].1, -m[0][1].0, -m[0][0].1, m[0][0].0]
}

/// The same for the sphere: a pair of unit quaternions, `p -> a p b*`.
fn slide(v: V3) -> (Quat, Quat) {
    let d = dot(v, v).sqrt();
    let u = times(v, 1.0 / d);
    (about(u, d), about(u, -d))
}

/// What a walk in legs along one's own directions does, by the other model.
/// Each leg is radii along right, up and back.
fn other_model(space: &Volume, legs: &[V3]) -> Quat {
    if space.sign() < 0.0 {
        let one = [[(1.0, 0.0), (0.0, 0.0)], [(0.0, 0.0), (1.0, 0.0)]];
        spun(&legs.iter().fold(one, |m, leg| mm(&m, &boost(*leg))))
    } else {
        let one = [0.0, 0.0, 0.0, 1.0];
        let (a, _) = legs.iter().fold((one, one), |(a, b), leg| {
            let (l, r) = slide(*leg);
            (chain(a, l), chain(b, r))
        });
        a
    }
}

fn same_turn(a: Quat, b: Quat) -> f64 {
    let back = [-a[0], -a[1], -a[2], a[3]];
    angle(chain(back, b))
}

/// The legs, in one's own directions, of a loop through two offsets and home.
fn loop_legs(space: &Volume, from: &Pose, a: V3, b: V3) -> (Vec<V3>, Pose) {
    let stops = [
        space.travel(from, a).at(),
        space.travel(from, b).at(),
        from.at(),
    ];
    let mut at = *from;
    let mut legs = Vec::new();
    for to in stops {
        let way = space.way(&at, to).along;
        legs.push(times(way, 1.0 / R));
        at = space.travel(&at, way);
    }
    (legs, at)
}

#[test]
fn two_loops_in_other_orders_end_otherwise() {
    let first = ([9.0, 0.0, 0.0], [0.0, 9.0, 0.0]);
    let second = ([0.0, 9.0, 0.0], [0.0, 0.0, 9.0]);
    for space in curved() {
        let run = |order: [(V3, V3); 2]| {
            let (mut legs, at) = loop_legs(&space, &Pose::MIDDLE, order[0].0, order[0].1);
            let start = Pose::turned([0.0, 0.0, 0.0, 1.0]);
            // The second loop is set out in the space, not in the thing's own
            // turned directions.
            let own = |v: V3| {
                let back = space.back(&at);
                let d = back.along(v);
                [d[0], d[1], d[2]]
            };
            let (more, end) = loop_legs(&space, &at, own(order[1].0), own(order[1].1));
            legs.extend(more);
            let got = space.turn_between(&start, &end).unwrap();
            let want = other_model(&space, &legs);
            assert!(same_turn(got, want) < 1e-9, "{got:?} {want:?}");
            got
        };
        let ab = run([first, second]);
        let ba = run([second, first]);
        let apart = same_turn(ab, ba).to_degrees();
        assert!(apart > 3.0, "{apart}");
        // By hand: each loop is a turn about its own plane's normal, and two
        // turns about axes at right angles don't trade places.
        let one = excess(&space, (9.0, 9.0, FRAC_PI_2));
        let (x, z) = (about([1.0, 0.0, 0.0], one), about([0.0, 0.0, 1.0], one));
        let want = same_turn(chain(x, z), chain(z, x)).to_degrees();
        assert!((apart - want).abs() < 1e-6, "{apart} {want}");
    }
}

/// Ground that curves under an ordinary height is not this. Side by side
/// rails that climb stay as far apart as they began, where space says they
/// part, and a loop in an upright plane turns nothing.
#[test]
fn curved_ground_with_ordinary_height_fails_these() {
    let (a, s) = (1.8, 10.0);
    let ground = Space::hyperbolic(R);
    let side = |x: f64| Place::new(&ground, [x, 0.0], 0.0).at;
    // Straight up from both: the ground between them hasn't changed.
    let apart = ground.distance(side(a * 0.5), side(-a * 0.5));
    let want = 2.0 * R * ((a / R / 2.0).sinh() * (s / R).cosh()).asinh();
    assert!((apart - a).abs() < 1e-9);
    assert!((want - apart) > 1.0, "{want}");
    // Out, up, back and down: the turn is that of the ground below, nothing.
    let turned = ground.turn(side(0.0), side(6.0)) + ground.turn(side(6.0), side(0.0));
    let real = excess(&Volume::hyperbolic(R), (6.0, 6.0, FRAC_PI_2));
    assert!(turned.abs() < 1e-12 && real.abs().to_degrees() > 8.0);
}

#[test]
fn small_steps_and_one_long_one_agree() {
    let mut dice = Dice(5);
    for space in curved() {
        let from = space.typed([2.0, -3.0, 1.0], dice.turn());
        let way = times(dice.way(), 14.0);
        let once = space.travel(&from, way);
        for n in [10, 1000, 100_000] {
            let step = space.go(times(way, 1.0 / f64::from(n)));
            let mut at = from;
            for _ in 0..n {
                at = space.tidy(&space.times(&at, &step));
            }
            let apart = space.distance(at.at(), once.at());
            let turned = angle(space.turn_between(&once, &at).unwrap());
            assert!(apart < 1e-8 && turned < 1e-8, "{n}: {apart} {turned}");
            assert!(space.drift(&at) < 1e-9);
        }
    }
}

#[test]
fn a_wide_radius_comes_to_flat_space() {
    let mut dice = Dice(77);
    let flat = Volume::flat();
    for make in [Volume::sphere, Volume::hyperbolic] {
        let mut last = f64::INFINITY;
        for radius in [1e2, 1e3, 1e4] {
            let space = make(radius);
            let mut worst = 0.0f64;
            let mut d = Dice(dice.0);
            for _ in 0..50 {
                let (p, q, v) = (times(d.way(), 8.0), d.turn(), times(d.way(), 9.0));
                let (a, t) = space.type_out(&space.travel(&space.typed(p, q), v));
                let (b, u) = flat.type_out(&flat.travel(&flat.typed(p, q), v));
                let off = plus(a, times(b, -1.0));
                worst = worst.max(dot(off, off).sqrt()).max(same_turn(t, u));
            }
            // A quarter of a quarter: the difference goes with the curvature.
            assert!(worst < last / 50.0, "{radius}: {worst} after {last}");
            last = worst;
        }
        assert!(last < 1e-4);
    }
    dice.next();
}

#[test]
fn what_is_typed_comes_back_and_opposite_points_say_so() {
    let mut dice = Dice(3);
    for space in [Volume::flat(), Volume::sphere(R), Volume::hyperbolic(R)] {
        for _ in 0..400 {
            let far = if space.sign() > 0.0 {
                dice.within(0.0, PI * R * 0.999)
            } else {
                dice.within(0.0, 5.0 * R)
            };
            let (p, q) = (times(dice.way(), far), dice.turn());
            let (p2, q2) = space.type_out(&space.typed(p, q));
            let off = plus(p2, times(p, -1.0));
            assert!(dot(off, off).sqrt() < 1e-6 && same_turn(q, q2) < 1e-6);
        }
    }
    let ball = Volume::sphere(R);
    let here = ball.go([1.0, 2.0, 0.5]);
    let opposite = here.at().map(|v| -v);
    assert_eq!(ball.way(&here, opposite).way, Way::Every);
    assert!(ball.carry(here.at(), opposite).is_none());
    assert!((ball.distance(here.at(), opposite) - PI * R).abs() < 1e-9);
    // One millimetre to the side there is one way again.
    let near = ball.travel(&here, [0.0, PI * R - 0.001, 0.0]).at();
    let way = ball.way(&here, near);
    assert_eq!(way.way, Way::One);
    assert!((way.distance - (PI * R - 0.001)).abs() < 1e-9 && way.along[1] > 28.0);
}

#[test]
fn going_right_round_a_sphere_comes_home_as_it_left() {
    let mut dice = Dice(13);
    let space = Volume::sphere(R);
    for _ in 0..20 {
        let from = space.typed(times(dice.way(), 20.0), dice.turn());
        let way = times(dice.way(), 2.0 * PI * R / 360.0);
        let mut at = from;
        for _ in 0..360 {
            at = space.tidy(&space.travel(&at, way));
        }
        // Past the far point, where what is typed has no one answer, and on.
        assert!(space.distance(at.at(), from.at()) < 1e-8);
        assert!(angle(space.turn_between(&from, &at).unwrap()) < 1e-8);
    }
}

#[test]
fn up_is_up_from_the_level_and_nowhere_at_its_two_far_spots() {
    let mut dice = Dice(41);
    for space in curved() {
        for _ in 0..100 {
            let at = space.typed(times(dice.way(), 9.0), dice.turn());
            let up = space.up(&at).unwrap();
            let h = space.height(at.at());
            let over = space.travel(&at, times(up, 0.001));
            assert!((space.height(over.at()) - h - 0.001).abs() < 1e-6);
        }
    }
    let ball = Volume::sphere(R);
    assert!(ball.up(&ball.go([0.0, FRAC_PI_2 * R, 0.0])).is_none());
}
