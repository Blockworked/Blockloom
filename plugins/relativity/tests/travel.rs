//! The motion and light model against answers worked out another way.

use blockloom_relativity::space::body::Body;
use blockloom_relativity::space::course::{Course, Way, free_period};
use blockloom_relativity::space::light::{path, strength};
use blockloom_relativity::space::river::Space;
use blockloom_relativity::space::vector::{V3, v3};
use std::f64::consts::{PI, TAU};

fn close(got: f64, want: f64, within: f64, what: &str) {
    assert!(
        (got - want).abs() <= within * want.abs().max(1.0),
        "{what}: {got} is not {want}, off by {:e}",
        got - want
    );
}

const C: f64 = 20.0;

/// Burning steadily, a clock reads `c/a asinh(a T / c)` after `T`.
#[test]
fn a_steady_burn_in_flat_space_follows_the_closed_form() {
    let space = Space::flat(C);
    let burn = v3(3.0, 4.0, 0.0);
    let a = burn.length();
    for own in [0.1, 1.0, 5.0, 20.0] {
        let mut ship = Body::at_rest(&space, V3::ZERO, 0.0).unwrap();
        ship.fly(&space, own, burn);
        let t = C / a * (a * own / C).sinh();
        let far = C * C / a * ((a * own / C).cosh() - 1.0);
        close(ship.own, own, 1e-13, "own clock");
        close(ship.t, t, 1e-9, "time");
        close(ship.x.length(), far, 1e-9, "distance");
        close(ship.x.0[1] / ship.x.0[0], 4.0 / 3.0, 1e-9, "way");
    }
}

/// Out, a stop, and home again, against the closed form for its four burns.
#[test]
fn a_round_trip_reunites_with_the_clock_that_stayed() {
    let space = Space::flat(C);
    let (a, burn, coast) = (8.0, 3.0, 4.0);
    let mut ship = Body::at_rest(&space, V3::ZERO, 0.0).unwrap();
    let way = v3(1.0, 2.0, -2.0).unit().unwrap();
    for (ahead, own) in [
        (1.0, burn),
        (0.0, coast),
        (-1.0, burn),
        (0.0, 2.0),
        (-1.0, burn),
        (0.0, coast),
        (1.0, burn),
    ] {
        // In pieces, as the game steps.
        for _ in 0..60 {
            ship.fly(&space, own / 60.0, way * (a * ahead));
        }
    }
    let top = a * burn / C;
    let home = 4.0 * C / a * top.sinh() + 2.0 * coast * top.cosh() + 2.0;
    close(ship.x.length(), 0.0, 1e-7, "back where it began");
    close(ship.velocity(&space).length(), 0.0, 1e-7, "and still");
    close(ship.t, home, 1e-9, "the station's clock");
    close(
        ship.own,
        4.0 * burn + 2.0 * coast + 2.0,
        1e-12,
        "the ship's",
    );
    close(ship.lost_to_depth, 0.0, 1e-12, "nothing to depth");
    close(ship.lost_to_speed, ship.t - ship.own, 1e-8, "all to speed");
}

/// Two ways between the same two meetings that count differently.
#[test]
fn the_same_endpoints_by_another_way_count_differently() {
    let space = Space::flat(1.0);
    let clock = |turns: &[V3]| {
        turns
            .windows(2)
            .map(|w| {
                let v = (w[1] - w[0]) * (1.0 / 5.0);
                5.0 * space.rate(V3::ZERO, v).unwrap()
            })
            .sum::<f64>()
    };
    close(clock(&[V3::ZERO; 3]), 10.0, 1e-15, "stays");
    close(
        clock(&[V3::ZERO, v3(3.0, 0.0, 0.0), V3::ZERO]),
        8.0,
        1e-14,
        "out and back",
    );
    close(
        clock(&[V3::ZERO, v3(0.0, 0.0, 4.0), V3::ZERO]),
        6.0,
        1e-14,
        "farther",
    );
}

/// Dropped from rest at `start`, everything follows the cycloid.
#[test]
fn a_fall_from_rest_follows_the_cycloid_through_to_the_horizon() {
    for (size, start) in [(4.0, 40.0), (1.0, 6.0), (10.0, 15.0)] {
        let space = Space::with_hole(C, v3(5.0, -2.0, 1.0), size);
        let way = v3(2.0, 1.0, -2.0).unit().unwrap();
        let at = space.hole.unwrap().at;
        let mut ship = Body::at_rest(&space, at + way * start, 0.0).unwrap();
        let energy = space.energy(ship.x, ship.p);
        // The clock of the one who falls, from rest at `start` to `r`.
        let falls = |r: f64| {
            let turn = (2.0 * r / start - 1.0).acos();
            start / 2.0 * (start / size).sqrt() / C * (turn + turn.sin())
        };
        for share in [0.9, 0.5, 0.2] {
            let r = size + (start - size) * share;
            ship.fly(&space, falls(r) - ship.own, V3::ZERO);
            close(space.radius(ship.x), r, 1e-7, "how deep");
            close(space.energy(ship.x, ship.p), energy, 1e-8, "energy kept");
        }
        let took = ship.fly(&space, 1e4, V3::ZERO);
        close(ship.own, falls(size), 1e-8, "its clock at the horizon");
        assert!(took < 1e4, "it stopped there");
        close(space.radius(ship.x), size, 1e-9, "at the horizon");
        assert!(ship.t.is_finite() && ship.p.is_finite());
    }
}

/// Floating in from far away, a clock reads `T` itself.
#[test]
fn whoever_floats_in_from_far_counts_the_common_time() {
    let space = Space::with_hole(C, V3::ZERO, 3.0);
    let mut ship = Body {
        t: 0.0,
        x: v3(50.0, 0.0, 0.0),
        p: V3::ZERO,
        own: 0.0,
        lost_to_depth: 0.0,
        lost_to_speed: 0.0,
    };
    let want = |from: f64, to: f64| 2.0 / (3.0 * C * 3f64.sqrt()) * (from.powf(1.5) - to.powf(1.5));
    ship.fly(&space, want(50.0, 10.0), V3::ZERO);
    close(space.radius(ship.x), 10.0, 1e-8, "how deep");
    close(ship.t, ship.own, 1e-12, "the two times");
}

#[test]
fn hovering_takes_what_the_formula_says_and_counts_slower() {
    let space = Space::with_hole(C, V3::ZERO, 6.0);
    for r in [6.6, 9.0, 18.0, 300.0] {
        let x = v3(0.0, r, 0.0);
        let mut ship = Body::at_rest(&space, x, 0.0).unwrap();
        ship.fly(&space, 3.0, v3(0.0, space.hover(r), 0.0));
        close((ship.x - x).length(), 0.0, 1e-5, "stays");
        close(ship.own / ship.t, (1.0 - 6.0 / r).sqrt(), 1e-6, "its clock");
        close(ship.lost_to_speed, 0.0, 1e-6, "nothing to speed");
        close(ship.lost_to_depth, ship.t - ship.own, 1e-6, "all to depth");
        let c2 = C * C;
        close(
            space.hover(r),
            c2 * 6.0 / (2.0 * r * r) / (1.0 - 6.0 / r).sqrt(),
            1e-12,
            "the burn",
        );
        // Letting go is another thing: it falls.
        ship.fly(&space, 0.5, V3::ZERO);
        assert!(space.radius(ship.x) < r);
    }
}

/// A free circle keeps its distance and its clock runs at `sqrt(1 - 3m/r)`.
#[test]
fn a_free_round_stays_round_and_keeps_its_rate() {
    let space = Space::with_hole(C, V3::ZERO, 4.0);
    let r = 24.0;
    let period = free_period(&space, r).unwrap();
    let axle = v3(0.0, 1.0, 0.0);
    let way = Way::Round {
        middle: V3::ZERO,
        axle,
        period,
    };
    let moon = Course::new(&space, v3(r, 0.0, 0.0), way, 0.0).unwrap();
    close(moon.rate, (1.0 - 1.5 * 4.0 / r).sqrt(), 1e-12, "its rate");
    let p = space.momentum(moon.place(0.0), moon.velocity(0.0)).unwrap();
    let mut ship = Body::at_rest(&space, moon.place(0.0), 0.0).unwrap();
    ship.p = p;
    ship.fly(&space, moon.own(period), V3::ZERO);
    close(ship.t, period, 1e-8, "once round");
    close(
        (ship.x - moon.place(period)).length(),
        0.0,
        1e-6,
        "with the moon",
    );
}

/// Halving the step a game takes hardly changes where it ends.
#[test]
fn the_end_does_not_hang_on_the_game_step() {
    let space = Space::with_hole(C, V3::ZERO, 5.0);
    let fly = |steps: u32| {
        let mut ship = Body::at_rest(&space, v3(60.0, 3.0, 0.0), 0.0).unwrap();
        for i in 0..steps {
            let now = f64::from(i) / f64::from(steps) * 12.0;
            let burn = if now < 4.0 {
                v3(-6.0, 1.0, 0.0)
            } else {
                v3(0.0, 9.0, 2.0)
            };
            ship.fly(&space, 12.0 / f64::from(steps), burn);
        }
        ship
    };
    let fine = fly(7200);
    for steps in [360, 720, 1440] {
        let got = fly(steps);
        close((got.x - fine.x).length(), 0.0, 1e-6, "place");
        close(got.t, fine.t, 1e-8, "time");
    }
}

/// The light equations stepped by brute force on the river, to check the
/// worked-out paths against. Goes forward from `x` with momentum `p`.
fn shine(space: &Space, x: V3, p: V3, until: impl Fn(V3) -> bool) -> (V3, V3, f64) {
    let rates = |x: V3, p: V3| {
        let long = p.length();
        (space.river(x) + p * (space.c / long), space.tide(x, p))
    };
    let (mut x, mut p, mut t) = (x, p, 0.0);
    while !until(x) {
        let r = space.radius(x);
        let h = 2e-3 * (r - 0.98 * space.hole.map_or(0.0, |h| h.size)).min(r) / space.c;
        let (a, k) = rates(x, p);
        let (b, l) = rates(x + a * (h / 2.0), p + k * (h / 2.0));
        let (c, m) = rates(x + b * (h / 2.0), p + l * (h / 2.0));
        let (d, n) = rates(x + c * h, p + m * h);
        x = x + (a + b * 2.0 + c * 2.0 + d) * (h / 6.0);
        p = p + (k + l * 2.0 + m * 2.0 + n) * (h / 6.0);
        t += h;
        assert!(t < 1e6);
    }
    (x, p, t)
}

#[test]
fn light_goes_where_the_stepped_equations_take_it() {
    let size = 2.0;
    let space = Space::with_hole(C, v3(1.0, 2.0, 3.0), size);
    let at = space.hole.unwrap().at;
    let place = |r: f64, turn: f64| {
        let e = v3(0.6, 0.0, 0.8) * turn.cos() + v3(0.0, 1.0, 0.0) * turn.sin();
        at + e * (r * size)
    };
    let mut tried = 0;
    for from in [1.05, 1.3, 1.6, 3.0, 12.0, 80.0] {
        for to in [1.05, 1.3, 1.6, 3.0, 12.0, 80.0] {
            for turn in [0.0f64, 0.3, 1.0, 2.0, 2.9, PI - 1e-3] {
                if from == to && turn == 0.0 {
                    continue;
                }
                let (a, b) = (place(from, 0.4), place(to, 0.4 + turn));
                let way = path(&space, a, b)
                    .unwrap_or_else(|| panic!("no way from {from} to {to} by {turn}"));
                close(way.turns, turn, 1e-9, "round");
                // Ends when it passes the time the path says it takes.
                let mut left = way.takes;
                let (mut x, mut p) = (a, way.leaves);
                while left > 0.0 {
                    let rates =
                        |x: V3, p: V3| (space.river(x) + p * (C / p.length()), space.tide(x, p));
                    let h = (1e-3 * (space.radius(x) - 0.97 * size) / C).min(left);
                    let (k1, l1) = rates(x, p);
                    let (k2, l2) = rates(x + k1 * (h / 2.0), p + l1 * (h / 2.0));
                    let (k3, l3) = rates(x + k2 * (h / 2.0), p + l2 * (h / 2.0));
                    let (k4, l4) = rates(x + k3 * h, p + l3 * h);
                    x = x + (k1 + k2 * 2.0 + k3 * 2.0 + k4) * (h / 6.0);
                    p = p + (l1 + l2 * 2.0 + l3 * 2.0 + l4) * (h / 6.0);
                    left -= h;
                }
                let miss = (x - b).length() / size;
                let scale = 5e-5;
                assert!(miss < scale, "{from} to {to} by {turn}: misses by {miss:e}");
                close((p - way.comes).length(), 0.0, scale, "its momentum");
                // The energy it kept, which is its unit.
                let kept = |x: V3, p: V3| p.length() + p.dot(space.river(x)) / C;
                close(kept(a, way.leaves), 1.0, 1e-9, "energy");
                close(kept(b, way.comes), 1.0, 1e-9, "energy");
                tried += 1;
            }
        }
    }
    assert!(tried > 180, "{tried}");
}

/// Two still clocks see each other's beat in the ratio of their rates.
#[test]
fn still_watchers_see_the_ratio_of_their_clocks() {
    let space = Space::with_hole(C, V3::ZERO, 5.0);
    for (low, high, turn) in [(6.0, 60.0, 0.2), (8.0, 25.0, 1.4), (7.0, 500.0, 2.8f64)] {
        let a = v3(low, 0.0, 0.0);
        let b = v3(high * turn.cos(), high * turn.sin(), 0.0);
        let still = |x: V3| space.momentum(x, V3::ZERO).unwrap();
        let way = path(&space, a, b).unwrap();
        let ratio = strength(&space, still(b), way.comes) / strength(&space, still(a), way.leaves);
        let want = ((1.0 - 5.0 / low) / (1.0 - 5.0 / high)).sqrt();
        close(ratio, want, 1e-9, "redder going up");
        let back = path(&space, b, a).unwrap();
        let ratio =
            strength(&space, still(a), back.comes) / strength(&space, still(b), back.leaves);
        close(ratio, 1.0 / want, 1e-9, "bluer coming down");
    }
}

/// The beat of a moving source, from color and from counting arrivals.
#[test]
fn color_and_beat_shift_by_the_same_measure() {
    let space = Space::with_hole(C, V3::ZERO, 4.0);
    let watcher = v3(90.0, 10.0, 0.0);
    let r = 20.0;
    let way = Way::Round {
        middle: V3::ZERO,
        axle: v3(0.0, 0.3, 1.0).unit().unwrap(),
        period: free_period(&space, r).unwrap(),
    };
    let moon = Course::new(&space, v3(r, 0.0, 0.0), way, 0.0).unwrap();
    let still = space.momentum(watcher, V3::ZERO).unwrap();
    for i in 0..12 {
        let t = f64::from(i) * 1.7;
        let sent = |t: f64| {
            let way = path(&space, moon.place(t), watcher).unwrap();
            (t + way.takes, way)
        };
        let gap = 1e-3;
        let (one, two) = (sent(t - gap).0, sent(t + gap).0);
        let counted =
            2.0 * gap * moon.rate / ((two - one) * space.still_rate(space.radius(watcher)));
        let (_, mid) = sent(t);
        let p = space.momentum(moon.place(t), moon.velocity(t)).unwrap();
        let color = strength(&space, still, mid.comes) / strength(&space, p, mid.leaves);
        close(counted, color, 1e-5, "beat and color");
    }
}

/// With a hole of almost no size, or very far off, all of it is flat again.
#[test]
fn a_vanishing_hole_leaves_flat_space() {
    let (flat, tiny) = (
        Space::flat(C),
        Space::with_hole(C, v3(0.0, 400.0, 0.0), 1e-9),
    );
    let (a, b) = (v3(1.0, 2.0, 3.0), v3(-40.0, 8.0, 21.0));
    let (one, two) = (path(&flat, a, b).unwrap(), path(&tiny, a, b).unwrap());
    close(two.takes, one.takes, 1e-6, "light");
    close((two.comes - one.comes).length(), 0.0, 1e-5, "its way");
    let fly = |space: &Space| {
        let mut ship = Body::at_rest(space, a, 0.0).unwrap();
        ship.fly(space, 3.0, v3(5.0, 0.0, 1.0));
        ship
    };
    let (one, two) = (fly(&flat), fly(&tiny));
    close((two.x - one.x).length(), 0.0, 1e-5, "flight");
    close(two.t, one.t, 1e-6, "time");
    let weak = Space::with_hole(C, V3::ZERO, 1.0);
    // A glancing ray far out bends by twice the size over how near it came.
    let near = 1e4;
    let far = 1e9;
    let (x, p, _) = shine(&weak, v3(-3e5, near, 0.0), v3(1.0, 0.0, 0.0), |x| {
        x.0[0] > 3e5
    });
    let _ = (x, far);
    close(-p.0[1] / p.0[0] / (2.0 / near), 1.0, 3e-3, "the bend");
}

#[test]
fn a_course_that_cannot_be_is_refused() {
    let space = Space::with_hole(C, V3::ZERO, 5.0);
    let round = |period| Way::Round {
        middle: V3::ZERO,
        axle: v3(0.0, 1.0, 0.0),
        period,
    };
    assert!(Course::new(&space, v3(4.0, 0.0, 0.0), Way::Still, 0.0).is_err());
    assert!(Course::new(&space, v3(9.0, 0.0, 0.0), round(0.5), 0.0).is_err());
    assert!(Course::new(&space, v3(9.0, 0.0, 0.0), round(0.0), 0.0).is_err());
    let off = Way::Round {
        middle: v3(9.0, 0.0, 0.0),
        axle: v3(0.0, 1.0, 0.0),
        period: 90.0,
    };
    assert!(Course::new(&space, v3(20.0, 0.0, 0.0), off, 0.0).is_err());
    assert!(Course::new(&Space::flat(C), v3(20.0, 0.0, 0.0), off, 0.0).is_ok());
    // At one and a half sizes only a signal goes round freely.
    let free = free_period(&space, 7.5).unwrap();
    assert!(Course::new(&space, v3(7.5, 0.0, 0.0), round(free), 0.0).is_err());
    close(free, TAU * 7.5 * 3f64.sqrt() / C, 1e-12, "the last round");
}
