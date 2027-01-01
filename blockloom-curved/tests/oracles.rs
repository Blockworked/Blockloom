//! The kernel against answers worked out another way: textbook triangle laws,
//! the disc and half-plane models, plain rotations of a ball, small-step
//! integration and the numbers study 527's own probes printed. None of the
//! oracles calls the code it checks.

use blockloom_curved::{Outline, Place, Sight, Solid, Space, View, Way, round, wrap};
use std::f64::consts::{FRAC_PI_2, PI};

/// The same numbers every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn within(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.roll()
    }
}

fn spaces() -> Vec<Space> {
    vec![
        Space::FLAT,
        Space::sphere(9.0),
        Space::sphere(40.0),
        Space::hyperbolic(9.0),
        Space::hyperbolic(40.0),
    ]
}

fn polar(r: f64, bearing: f64) -> [f64; 2] {
    [r * bearing.cos(), -r * bearing.sin()]
}

/// The side opposite an angle, by the law of cosines of each geometry.
fn third_side(space: &Space, a: f64, b: f64, angle: f64) -> f64 {
    let r = space.radius();
    if space.is_flat() {
        (a * a + b * b - 2.0 * a * b * angle.cos()).sqrt()
    } else if space.is_sphere() {
        let (a, b) = (a / r, b / r);
        // The haversine form, steady for near points.
        let h = ((a - b) * 0.5).sin().powi(2) + a.sin() * b.sin() * (angle * 0.5).sin().powi(2);
        2.0 * r * h.sqrt().min(1.0).asin()
    } else {
        let (a, b) = (a / r, b / r);
        let h = ((a - b) * 0.5).sinh().powi(2) + a.sinh() * b.sinh() * (angle * 0.5).sin().powi(2);
        2.0 * r * h.sqrt().asinh()
    }
}

/// An angle of a triangle from its three sides.
fn angle_of(space: &Space, near: f64, side: f64, opposite: f64) -> f64 {
    let r = space.radius();
    let c = if space.is_flat() {
        (near * near + side * side - opposite * opposite) / (2.0 * near * side)
    } else if space.is_sphere() {
        ((opposite / r).cos() - (near / r).cos() * (side / r).cos())
            / ((near / r).sin() * (side / r).sin())
    } else {
        ((near / r).cosh() * (side / r).cosh() - (opposite / r).cosh())
            / ((near / r).sinh() * (side / r).sinh())
    };
    c.clamp(-1.0, 1.0).acos()
}

#[test]
fn distance_agrees_with_the_law_of_cosines() {
    let mut dice = Dice(527);
    for space in spaces() {
        let most = if space.is_sphere() {
            space.half_turn() * 0.98
        } else {
            space.radius().min(20.0) * 3.0
        };
        for _ in 0..4000 {
            let (a, b) = (dice.within(0.01, most), dice.within(0.01, most));
            let (s, t) = (dice.within(-PI, PI), dice.within(-PI, PI));
            let got = space.distance(space.point(polar(a, s)), space.point(polar(b, t)));
            let want = third_side(&space, a, b, wrap(s - t));
            assert!(
                (got - want).abs() < 2e-7 * (1.0 + want),
                "{space:?} {a} {b}: {got} {want}"
            );
        }
    }
}

#[test]
fn near_points_stay_apart_far_from_the_middle() {
    // R02's trap: one pair of global coordinates whose distance rounds away.
    for space in [Space::hyperbolic(9.0), Space::sphere(9.0)] {
        for r in [0.0, 5.0, 20.0, 27.0] {
            for gap in [1e-3, 1e-2, 0.1] {
                let (a, b) = (space.point([r, 0.0]), space.point([r + gap, 0.0]));
                let got = space.distance(a, b);
                assert!((got - gap).abs() < gap * 2e-4, "{space:?} {r} {gap}: {got}");
            }
        }
    }
}

#[test]
fn the_numbers_of_the_studys_probes_come_out() {
    // R15: two legs of 2 from one stake, 0.2 apart in heading.
    let h = Space::hyperbolic(1.0);
    let ends = [h.point(polar(2.0, 0.1)), h.point(polar(2.0, -0.1))];
    assert!((h.distance(ends[0], ends[1]) - 0.709207).abs() < 1e-6);
    let flat = Space::FLAT;
    let ends = [flat.point(polar(2.0, 0.1)), flat.point(polar(2.0, -0.1))];
    assert!((flat.distance(ends[0], ends[1]) - 0.399334).abs() < 1e-6);
    // V6: two rails that set out alongside each other.
    let (a, s) = (0.2, 2.0);
    let middle = Place {
        at: h.middle(),
        yaw: 0.0,
    };
    let left = middle.moved(&h, [-a / 2.0, 0.0]).moved(&h, [0.0, -s]);
    let right = middle.moved(&h, [a / 2.0, 0.0]).moved(&h, [0.0, -s]);
    let gap = h.distance(left.at, right.at);
    assert!((gap - 0.7369067987).abs() < 1e-9, "{gap}");
    assert!((gap - 2.0 * ((a / 2.0f64).sinh() * s.cosh()).asinh()).abs() < 1e-12);
}

/// Turning by angle defect: nothing here carries a direction.
fn defect(space: &Space, a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    let side = |p: [f64; 2], q: [f64; 2]| {
        let (rp, rq) = (p[0].hypot(p[1]), q[0].hypot(q[1]));
        let (bp, bq) = ((-p[1]).atan2(p[0]), (-q[1]).atan2(q[0]));
        third_side(space, rp, rq, wrap(bp - bq))
    };
    let (ab, bc, ca) = (side(a, b), side(b, c), side(c, a));
    let sum =
        angle_of(space, ca, ab, bc) + angle_of(space, ab, bc, ca) + angle_of(space, bc, ca, ab);
    sum - PI
}

#[test]
fn a_loop_turns_what_it_carries_by_its_angle_defect() {
    let mut dice = Dice(3);
    for space in spaces() {
        let most = if space.is_sphere() {
            space.radius() * 1.2
        } else {
            space.radius().min(20.0) * 2.0
        };
        let mut worst = 0.0f64;
        for _ in 0..3000 {
            let p: Vec<[f64; 2]> = (0..3)
                .map(|_| polar(dice.within(0.5, most), dice.within(-PI, PI)))
                .collect();
            let stops: Vec<_> = [0, 1, 2, 0].map(|i| space.point(p[i])).to_vec();
            // Seen from above, which way round the corners go. Straight lines
            // keep their sides, so the middle's own view of them will do.
            let log = [space.log(stops[0], stops[1]), space.log(stops[0], stops[2])];
            let side = log[0].along[0] * log[1].along[1] - log[0].along[1] * log[1].along[0];
            if log[0].distance < 0.3 || log[1].distance < 0.3 || side.abs() < 0.2 {
                continue;
            }
            let got = round(&space, &stops);
            let want = defect(&space, p[0], p[1], p[2]) * side.signum();
            let off = wrap(got.turned - want).abs();
            worst = worst.max(off);
            let back: Vec<_> = stops.iter().rev().copied().collect();
            assert!(wrap(round(&space, &back).turned + got.turned).abs() < 1e-12);
        }
        assert!(worst < 2e-6, "{space:?}: {worst}");
    }
}

#[test]
fn a_sphere_turns_things_the_way_a_ball_does() {
    // Three right angles: an eighth of a ball turns an arrow a quarter round.
    let s = Space::sphere(10.0);
    let quarter = s.half_turn() / 2.0;
    let stops = [
        s.middle(),
        s.point(polar(quarter, 0.0)),
        s.point(polar(quarter, FRAC_PI_2)),
        s.middle(),
    ];
    assert!((round(&s, &stops).turned - FRAC_PI_2).abs() < 1e-12);
    // Rolling the same legs as plain rotations of a ball.
    let mut dice = Dice(11);
    for _ in 0..400 {
        let mut at = Place {
            at: s.middle(),
            yaw: 0.0,
        };
        // Columns: right, back, up, as the ball under somebody's feet.
        let mut ball = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        for _ in 0..6 {
            let (x, z) = (dice.within(-6.0, 6.0), dice.within(-6.0, 6.0));
            at = at.moved(&s, [x, z]);
            let d = x.hypot(z);
            let (c, n) = ((d / 10.0).cos(), (d / 10.0).sin());
            let way = [0, 1, 2].map(|i| (ball[0][i] * x + ball[1][i] * z) / d);
            let up = ball[2];
            let side = |v: [f64; 3]| (0..3).map(|i| v[i] * way[i]).sum::<f64>();
            let roll = |v: [f64; 3]| {
                let (w, u) = (side(v), (0..3).map(|i| v[i] * up[i]).sum::<f64>());
                [0, 1, 2].map(|i| {
                    v[i] + way[i] * (w * (c - 1.0) + u * n) + up[i] * (u * (c - 1.0) - w * n)
                })
            };
            ball = ball.map(roll);
        }
        let up = ball[2];
        let r = 10.0 * up[2].clamp(-1.0, 1.0).acos();
        let chart = s.chart(at.at);
        assert!((chart[0].hypot(chart[1]) - r).abs() < 1e-5);
        let spot = [up[0], up[1]];
        let n = spot[0].hypot(spot[1]).max(1e-12);
        assert!(
            (chart[0] - r * spot[0] / n).abs() < 1e-5,
            "{chart:?} {spot:?}"
        );
        assert!((chart[1] - r * spot[1] / n).abs() < 1e-5);
    }
}

/// The disc model's own steps, as R15 wrote them.
mod disc {
    pub type C = [f64; 2];
    fn mul(a: C, b: C) -> C {
        [a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]]
    }
    fn div(a: C, b: C) -> C {
        let m = b[0] * b[0] + b[1] * b[1];
        let c = mul(a, [b[0], -b[1]]);
        [c[0] / m, c[1] / m]
    }
    pub fn step(p: C, heading: f64, d: f64) -> C {
        let t = (d / 2.0).tanh();
        let v = [t * heading.cos(), t * heading.sin()];
        let n = [p[0] + v[0], p[1] + v[1]];
        div(
            n,
            mul([1.0, 0.0], {
                let c = mul([p[0], -p[1]], v);
                [1.0 + c[0], c[1]]
            }),
        )
    }
    pub fn turn(a: C, b: C) -> f64 {
        2.0 * (a[1] * b[0] - a[0] * b[1]).atan2(1.0 - a[0] * b[0] - a[1] * b[1])
    }
}

#[test]
fn walks_agree_with_the_disc_model() {
    let h = Space::hyperbolic(1.0);
    let mut dice = Dice(15);
    for _ in 0..500 {
        let mut at = h.middle();
        let mut p = [0.0, 0.0];
        let (mut ours, mut theirs) = (0.0, 0.0);
        for _ in 0..12 {
            let (heading, d) = (dice.within(-PI, PI), dice.within(0.0, 0.5));
            let (next, turned) = h.travel(at, [d * heading.cos(), d * heading.sin()]);
            let q = disc::step(p, heading, d);
            ours += turned;
            theirs += disc::turn(p, q);
            (at, p) = (next, q);
        }
        let r = 2.0 * p[0].hypot(p[1]).atanh();
        let chart = h.chart(at);
        assert!((chart[0].hypot(chart[1]) - r).abs() < 1e-9);
        // The disc's frame is the same one: straight out from the middle.
        assert!(wrap(ours - theirs).abs() < 1e-9, "{ours} {theirs}");
    }
}

#[test]
fn flat_ground_is_what_a_wide_radius_comes_to() {
    let mut dice = Dice(7);
    let steps: Vec<[f64; 2]> = (0..40)
        .map(|_| [dice.within(-3.0, 3.0), dice.within(-3.0, 3.0)])
        .collect();
    let end = |space: &Space| {
        let mut at = Place {
            at: space.middle(),
            yaw: 0.3,
        };
        for s in &steps {
            at = at.moved(space, *s);
        }
        (space.chart(at.at), at.yaw)
    };
    let (flat, yaw) = end(&Space::FLAT);
    let mut last = f64::INFINITY;
    for r in [1e2, 1e3, 1e4, 1e5] {
        for space in [Space::sphere(r), Space::hyperbolic(r)] {
            let (got, turned) = end(&space);
            let off = (got[0] - flat[0]).hypot(got[1] - flat[1]) + wrap(turned - yaw).abs();
            // A hundredth of the curvature, a hundredth of the difference.
            assert!(off < 3e3 / (r * r), "{r}: {off}");
            last = last.min(off);
        }
    }
    assert!(last < 1e-6);
    // And no jump where the formulas meet: K just off zero either way.
    for r in [1e7, 1e9] {
        for space in [Space::sphere(r), Space::hyperbolic(r)] {
            let (got, _) = end(&space);
            assert!((got[0] - flat[0]).hypot(got[1] - flat[1]) < 1e-6);
        }
    }
}

#[test]
fn smaller_steps_along_one_line_end_in_the_same_place() {
    for space in spaces() {
        let start = Place::new(&space, [3.0, -4.0], 0.7);
        let whole = start.moved(&space, [5.0, -9.0]);
        for n in [2, 7, 60, 2000] {
            let mut at = start;
            for _ in 0..n {
                at = at.moved(&space, [5.0 / n as f64, -9.0 / n as f64]);
            }
            assert!(space.distance(at.at, whole.at) < 1e-6, "{space:?} {n}");
            assert!(wrap(at.yaw - whole.yaw).abs() < 1e-9);
        }
    }
}

#[test]
fn opposite_points_have_no_one_way_and_near_ones_do() {
    let s = Space::sphere(8.0);
    let p = s.point([2.0, 1.0]);
    let far = Place { at: p, yaw: 0.2 }
        .moved(&s, [0.0, -s.half_turn()])
        .at;
    let log = s.log(p, far);
    assert_eq!(log.way, Way::Every);
    assert!((log.distance - s.half_turn()).abs() < 1e-6);
    let nearly = Place { at: p, yaw: 0.2 }
        .moved(&s, [0.0, -s.half_turn() + 0.01])
        .at;
    let log = s.log(p, nearly);
    assert_eq!(log.way, Way::One);
    assert!((log.along[1].atan2(log.along[0]) - (0.2 + FRAC_PI_2)).abs() < 1e-6);
    assert!(Sight::between(&s, (p, 1.0), (far, 1.0)).is_none());
}

#[test]
fn walking_over_the_far_pole_keeps_going_straight() {
    // The chart tears there, the ground doesn't.
    let s = Space::sphere(6.0);
    let half = s.half_turn();
    for side in [0.0, 1e-9, 1e-4, 0.3] {
        let start = Place::new(&s, [side, half - 1.0], 0.0);
        // Facing the pole: straight away from the middle.
        let start = Place { yaw: PI, ..start };
        let mut at = start;
        for _ in 0..200 {
            at = at.moved(&s, [0.0, -0.01]);
        }
        let once = start.moved(&s, [0.0, -2.0]);
        assert!(s.distance(at.at, once.at) < 1e-6, "{side}");
        assert!(
            wrap(at.yaw - once.yaw).abs() < 1e-6,
            "{side}: {} {}",
            at.yaw,
            once.yaw
        );
        // And back again undoes all of it.
        let back = at.moved(&s, [0.0, 2.0]);
        assert!(s.distance(back.at, start.at) < 1e-6);
        assert!(wrap(back.yaw - start.yaw).abs() < 1e-6, "{side}");
    }
    // All the way round comes home unturned.
    let start = Place::new(&s, [1.0, 2.0], 0.4);
    let home = start.moved(&s, [0.0, -2.0 * half]);
    assert!(s.distance(home.at, start.at) < 1e-6);
    assert!(wrap(home.yaw - start.yaw).abs() < 1e-6);
}

fn solids(space: &Space, dice: &mut Dice, n: usize) -> Vec<Solid> {
    let wide = if space.is_sphere() {
        space.half_turn() * 0.9
    } else {
        22.0
    };
    (0..n)
        .map(|i| Solid {
            place: Place::new(
                space,
                polar(dice.within(3.0, wide), dice.within(-PI, PI)),
                dice.within(-PI, PI),
            ),
            outline: if i % 2 == 0 {
                Outline::Disc {
                    radius: dice.within(0.1, 1.5),
                }
            } else {
                Outline::of_box(dice.within(0.1, 3.5), dice.within(0.1, 3.5))
            },
            low: 0.0,
            high: dice.within(0.5, 3.0),
        })
        .collect()
}

/// How far a point is from a solid by looking at a great many points of it.
fn sampled_gap(space: &Space, solid: &Solid, q: blockloom_curved::Point) -> (f64, bool) {
    let n = 220;
    let mut least = f64::INFINITY;
    let mut inside = false;
    match solid.outline {
        Outline::Disc { radius } => {
            inside = space.distance(solid.place.at, q) < radius;
            for i in 0..4 * n {
                let a = i as f64 / (4 * n) as f64 * 2.0 * PI;
                let p = solid
                    .place
                    .moved(space, [radius * a.cos(), radius * a.sin()])
                    .at;
                least = least.min(space.distance(p, q));
            }
        }
        Outline::Strip { half, across } => {
            let line = Place {
                yaw: solid.place.yaw + if across { FRAC_PI_2 } else { 0.0 },
                ..solid.place
            };
            for i in 0..=n {
                let t = i as f64 / n as f64 * 2.0 - 1.0;
                for (u, v) in [(t, 1.0), (t, -1.0), (1.0, t), (-1.0, t)] {
                    // Along the line, a square turn, and off it.
                    let p = line
                        .moved(space, [u * half[0], 0.0])
                        .moved(space, [0.0, -v * half[1]])
                        .at;
                    least = least.min(space.distance(p, q));
                }
            }
        }
    }
    (least, inside)
}

#[test]
fn gaps_agree_with_points_sampled_along_every_edge() {
    let mut dice = Dice(4);
    for space in spaces() {
        for solid in solids(&space, &mut dice, 24) {
            for _ in 0..12 {
                let q = solid
                    .place
                    .moved(&space, [dice.within(-6.0, 6.0), dice.within(-6.0, 6.0)])
                    .at;
                let gap = solid.gap(&space, q);
                let (want, inside) = sampled_gap(&space, &solid, q);
                if gap.distance > 0.02 {
                    assert!(!inside);
                    assert!(
                        (gap.distance - want).abs() < 2e-3,
                        "{space:?} {solid:?}: {} {want}",
                        gap.distance
                    );
                    // Walking away from it by any amount gains all of it.
                    let (on, _) = space.travel(q, [gap.away[0] * 0.01, gap.away[1] * 0.01]);
                    let gained = solid.gap(&space, on).distance - gap.distance;
                    assert!((gained - 0.01).abs() < 1e-4, "{space:?} {solid:?} {gained}");
                } else if gap.distance < -0.02 {
                    assert!(
                        (gap.distance + want).abs() < 2e-3 || want < -gap.distance + 2e-3,
                        "{space:?} {solid:?}: {} {want}",
                        gap.distance
                    );
                }
            }
        }
    }
}

#[test]
fn sight_meets_what_small_steps_meet() {
    let mut dice = Dice(6);
    let (mut hits, mut behind) = (0, 0);
    for space in spaces() {
        let all = solids(&space, &mut dice, 30);
        let reach = if space.is_sphere() {
            space.half_turn() * 1.9
        } else {
            30.0
        };
        for _ in 0..120 {
            let heading = dice.within(-PI, PI);
            let sight = Sight {
                from: space.point(polar(dice.within(0.0, 2.0), dice.within(-PI, PI))),
                height: dice.within(0.2, 2.5),
                along: [heading.cos(), heading.sin()],
                climb: dice.within(-0.05, 0.05),
                reach: reach.min(60.0),
            };
            let met = sight.all(&space, &all);
            let first = met.first();
            // March a tenth of a centimetre... at a time is slow: a centimetre
            // finds everything but the barest graze.
            let mut seen = None;
            let mut t = 0.0;
            while t < sight.reach {
                let (q, y) = sight.at(&space, t);
                if let Some(i) = all
                    .iter()
                    .position(|s| y >= s.low && y <= s.high && s.gap(&space, q).distance <= 0.0)
                {
                    seen = Some((t, i));
                    break;
                }
                t += 0.01;
            }
            match (seen, first) {
                (Some((t, _)), Some(met)) => {
                    hits += 1;
                    behind += usize::from(met.pass > 0);
                    // A graze the steps jumped over may come first.
                    if (met.over - t).abs() > 0.02 {
                        let (q, _) = sight.at(&space, met.over + 0.005);
                        assert!(
                            met.over < t && all[met.solid].gap(&space, q).distance < 0.01,
                            "{space:?} {met:?} {t}"
                        );
                    }
                }
                (Some(found), None) => panic!("{space:?} missed {found:?}"),
                (None, Some(met)) => {
                    let (q, _) = sight.at(&space, met.over + 0.005);
                    assert!(
                        all[met.solid].gap(&space, q).distance.abs() < 0.02,
                        "{met:?}"
                    );
                }
                (None, None) => {}
            }
        }
    }
    assert!(hits > 200 && behind > 3, "{hits} {behind}");
}

#[test]
fn a_post_on_a_sphere_is_seen_from_both_sides() {
    let s = Space::sphere(6.0);
    let post = Solid {
        place: Place::new(&s, [0.0, -5.0], 0.0),
        outline: Outline::Disc { radius: 0.3 },
        low: 0.0,
        high: 2.0,
    };
    let look = |heading: f64| Sight {
        from: s.middle(),
        height: 1.0,
        along: [heading.cos(), heading.sin()],
        climb: 0.0,
        reach: s.half_turn() * 1.95,
    };
    let ahead = look(FRAC_PI_2).all(&s, &[post]);
    let back = look(-FRAC_PI_2).all(&s, &[post]);
    assert_eq!((ahead.len(), back.len()), (1, 1));
    assert!((ahead[0].over - 4.7).abs() < 1e-9 && ahead[0].pass == 0);
    assert!((back[0].over - (2.0 * s.half_turn() - 5.3)).abs() < 1e-9 && back[0].pass == 1);
    // The two pictures of it stand where those sights say.
    let view = View::new(&s, s.middle());
    let (front, rear) = (
        view.place(post.place.at),
        view.from_behind().place(post.place.at),
    );
    assert!((front.z + 5.0).abs() < 1e-9 && front.x.abs() < 1e-9);
    assert!((rear.z - (2.0 * s.half_turn() - 5.0)).abs() < 1e-9);
}

#[test]
fn the_paper_shows_every_point_along_its_own_line_of_sight() {
    let mut dice = Dice(8);
    for space in spaces() {
        for _ in 0..300 {
            let eye = space.point(polar(dice.within(0.0, 12.0), dice.within(-PI, PI)));
            let view = View::new(&space, eye);
            let heading = dice.within(-PI, PI);
            let t = space.tangent(eye, [heading.cos(), heading.sin()]);
            let start = space.chart(eye);
            for d in [0.3, 2.0, 7.0, 15.0] {
                let seen = view.place(space.follow(eye, t, d));
                assert!(
                    (seen.x - start[0] - d * heading.cos()).abs() < 1e-6,
                    "{space:?} {d}"
                );
                assert!((seen.z - start[1] + d * heading.sin()).abs() < 1e-6);
                assert!((seen.distance - d).abs() < 1e-6);
                // What faces the eye still does.
                let q = space.follow(eye, t, d);
                let onward = space.heading(q, space.onward(eye, t, d));
                assert!(wrap(view.heading(q, onward) - heading).abs() < 1e-6);
                assert!(space.distance(view.under(seen.x, seen.z), q) < 1e-6);
            }
        }
    }
}
