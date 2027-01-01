//! Walking, clearance and laying things down, and the same cases study 527's
//! probes worked out.

use blockloom_curved::{
    Body, Outline, Place, Sight, Solid, Space, Stand, Stopped, drop_onto, round, walk, wrap,
};
use std::f64::consts::{FRAC_PI_2, PI};

const BODY: Body = Body {
    radius: 0.3,
    height: 1.8,
    step: 0.3,
    skin: 0.01,
};

fn no(_: usize) -> bool {
    false
}

fn spaces() -> [Space; 3] {
    [Space::FLAT, Space::sphere(9.0), Space::hyperbolic(9.0)]
}

fn block(space: &Space, x: f64, z: f64, yaw: f64, size: [f64; 3]) -> Solid {
    Solid {
        place: Place::new(space, [x, z], yaw),
        outline: Outline::of_box(size[0] / 2.0, size[2] / 2.0),
        low: 0.0,
        high: size[1],
    }
}

fn post(space: &Space, x: f64, z: f64, radius: f64) -> Solid {
    Solid {
        place: Place::new(space, [x, z], 0.0),
        outline: Outline::Disc { radius },
        low: 0.0,
        high: 2.0,
    }
}

fn floor(space: &Space) -> Solid {
    Solid {
        place: Place::new(space, [0.0, 0.0], 0.0),
        outline: Outline::Disc { radius: 27.0 },
        low: -1.0,
        high: 0.0,
    }
}

fn standing(space: &Space, x: f64, z: f64) -> Stand {
    Stand {
        at: space.point([x, z]),
        feet: 0.0,
        grounded: true,
    }
}

fn go(space: &Space, solids: &[Solid], stand: Stand, along: [f64; 2]) -> blockloom_curved::Step {
    walk(space, solids, &no, 1e9, &BODY, stand, along, -0.01)
}

#[test]
fn no_wall_is_ever_jumped_over_however_long_the_step() {
    for space in spaces() {
        let solids = [
            floor(&space),
            block(&space, 0.0, -4.0, 0.0, [6.0, 2.0, 0.02]),
        ];
        for length in [0.05, 1.0, 5.0, 12.0] {
            let mut stand = standing(&space, 0.2, 0.0);
            for _ in 0..(12.0 / length) as usize + 1 {
                stand = go(&space, &solids, stand, [0.0, length]).stand;
            }
            let gap = solids[1].gap(&space, stand.at).distance;
            assert!(
                (BODY.radius..BODY.radius + 0.02).contains(&gap),
                "{space:?} {length}: {gap}"
            );
            assert!(space.chart(stand.at)[1] > -4.0);
        }
    }
}

#[test]
fn a_body_goes_through_a_gap_just_wider_than_it_and_no_narrower() {
    // Two posts whose edges are this far apart over the ground.
    for space in spaces() {
        for (gap, fits) in [(0.58, false), (0.66, true)] {
            let middle = Place::new(&space, [0.0, -5.0], 0.0);
            let side = |s: f64| Solid {
                place: middle.moved(&space, [s * (gap / 2.0 + 0.4), 0.0]),
                outline: Outline::Disc { radius: 0.4 },
                low: 0.0,
                high: 2.0,
            };
            let solids = [floor(&space), side(-1.0), side(1.0)];
            let mut stand = standing(&space, 0.0, 0.0);
            for _ in 0..240 {
                stand = go(&space, &solids, stand, [0.0, 0.05]).stand;
            }
            let through = space.chart(stand.at)[1] < -6.0;
            assert_eq!(through, fits, "{space:?} {gap}");
        }
    }
}

#[test]
fn the_same_two_bridges_are_wider_apart_where_lines_fan_out() {
    // Two rails that set out alongside each other, 0.9 apart. Farther on a body
    // fits between posts on them only where the ground let them spread.
    let apart = |space: &Space| {
        let start = Place::new(space, [0.0, 0.0], 0.0);
        let rail = |s: f64| {
            start
                .moved(space, [s * 0.45, 0.0])
                .moved(space, [0.0, -9.0])
        };
        let (a, b) = (rail(-1.0), rail(1.0));
        let solid = |place: Place| Solid {
            place,
            outline: Outline::Disc { radius: 0.2 },
            low: 0.0,
            high: 2.0,
        };
        solid(a).clearance(space, &solid(b))
    };
    let (flat, wide, near) = (
        apart(&Space::FLAT),
        apart(&Space::hyperbolic(9.0)),
        apart(&Space::sphere(9.0)),
    );
    assert!((flat - 0.5).abs() < 1e-9);
    // 2R asinh(sinh(a/2R) cosh(s/R)) - 0.4, and its sphere.
    let want = 18.0 * ((0.45f64 / 9.0).sinh() * 1f64.cosh()).asinh() - 0.4;
    assert!((wide - want).abs() < 1e-9, "{wide} {want}");
    let want = 18.0 * ((0.45f64 / 9.0).sin() * 1f64.cos()).asin() - 0.4;
    assert!((near - want).abs() < 1e-9);
    assert!(wide > 0.6 && flat < 0.6 && near < flat);
}

#[test]
fn walking_into_a_wall_slides_along_it_and_keeps_its_distance() {
    for space in spaces() {
        let wall = block(&space, 0.0, -2.0, 0.0, [14.0, 2.0, 0.4]);
        let solids = [floor(&space), wall];
        let mut stand = standing(&space, -2.0, 0.0);
        let (mut least, mut turned) = (f64::INFINITY, 0.0);
        let mut path = vec![stand.at];
        for _ in 0..240 {
            // Always the same way against the ground, as a held key is.
            let step = go(&space, &solids, stand, [0.03, 0.03]);
            turned += step.turned;
            stand = step.stand;
            path.push(stand.at);
            least = least.min(wall.gap(&space, stand.at).distance);
        }
        assert!(least > BODY.radius, "{space:?} {least}");
        let end = space.chart(stand.at);
        assert!(end[0] > 3.0, "{space:?} {end:?}");
        // What it carried turned by the path it took, not by how it was asked.
        // The corner cut within a step is all that is missing here.
        assert!(wrap(turned - round(&space, &path).turned).abs() < 1e-4);
    }
}

#[test]
fn corners_hold_and_stairs_climb() {
    for space in spaces() {
        let solids = [
            floor(&space),
            block(&space, 0.0, -3.0, 0.0, [6.0, 2.0, 0.4]),
            block(&space, 3.0, 0.0, 0.0, [0.4, 2.0, 7.0]),
        ];
        let mut stand = standing(&space, 0.0, 0.0);
        for _ in 0..400 {
            stand = go(&space, &solids, stand, [0.05, 0.05]).stand;
        }
        let settled = stand.at;
        for _ in 0..50 {
            stand = go(&space, &solids, stand, [0.05, 0.05]).stand;
        }
        assert!(space.distance(settled, stand.at) < 1e-3);
        for s in &solids[1..] {
            assert!(s.gap(&space, stand.at).distance >= BODY.radius - 1e-9);
        }
        // Four steps up, and a fifth too tall.
        let mut stairs = vec![floor(&space)];
        for (i, top) in [0.25, 0.5, 0.75, 1.0, 1.5].into_iter().enumerate() {
            stairs.push(block(&space, 0.0, -2.0 - i as f64, 0.0, [3.0, top, 1.0]));
        }
        let mut stand = standing(&space, 0.0, 0.0);
        let mut steps = 0;
        for _ in 0..200 {
            let step = go(&space, &stairs, stand, [0.0, 0.05]);
            steps += usize::from(step.stepped);
            stand = step.stand;
        }
        assert_eq!((stand.feet, steps), (1.0, 4), "{space:?}");
        // And off the side of it, down.
        for _ in 0..200 {
            stand = walk(&space, &stairs, &no, 1e9, &BODY, stand, [0.05, 0.0], -0.05).stand;
        }
        assert_eq!(stand.feet, 0.0);
    }
}

#[test]
fn the_edge_of_the_ground_stops_a_body_and_says_so() {
    let space = Space::hyperbolic(9.0);
    let solids = [floor(&space)];
    let mut stand = standing(&space, 0.0, 0.0);
    let mut stopped = Stopped::Done;
    for _ in 0..400 {
        let step = walk(&space, &solids, &no, 10.0, &BODY, stand, [0.05, 0.0], -0.01);
        stopped = step.stopped;
        stand = step.stand;
    }
    assert_eq!(stopped, Stopped::Edge);
    assert!((space.chart(stand.at)[0] - 9.7).abs() < 0.02);
}

#[test]
fn short_steps_and_long_ones_carry_an_arrow_to_the_same_heading() {
    for space in [Space::sphere(9.0), Space::hyperbolic(9.0)] {
        let solids = [floor(&space)];
        let stops = [[0.0, 0.0], [6.0, 0.0], [6.0, -5.0], [0.0, 0.0]].map(|c| space.point(c));
        let want = round(&space, &stops).turned;
        for pace in [0.02, 0.05, 0.4, 3.0] {
            let mut stand = standing(&space, 0.0, 0.0);
            let mut turned = 0.0;
            for stop in &stops[1..] {
                loop {
                    let log = space.log(stand.at, *stop);
                    if log.distance < 1e-9 {
                        break;
                    }
                    let d = log.distance.min(pace) / log.distance;
                    let step = go(&space, &solids, stand, [log.along[0] * d, log.along[1] * d]);
                    turned += step.turned;
                    stand = step.stand;
                }
            }
            assert!(
                wrap(turned - want).abs() < 1e-7,
                "{space:?} {pace}: {turned} {want}"
            );
            assert!(turned.abs() > 0.1 && turned.signum() == want.signum());
        }
    }
}

#[test]
fn a_plank_lies_on_what_holds_its_middle() {
    for space in spaces() {
        let solids = [floor(&space), {
            let mut mound = post(&space, 0.0, 0.0, 1.0);
            mound.high = 1.2;
            mound
        }];
        let plank = |x: f64, low: f64| Solid {
            place: Place::new(&space, [x, 0.0], 0.4),
            outline: Outline::of_box(3.0, 0.25),
            low,
            high: low + 0.15,
        };
        let rest = drop_onto(&space, &solids, &no, &plank(0.3, 2.0)).unwrap();
        assert_eq!((rest.low, rest.steady, rest.clash), (1.2, true, None));
        let rest = drop_onto(&space, &solids, &no, &plank(2.2, 2.0)).unwrap();
        assert!(!rest.steady, "{rest:?}");
        // A post standing in its way.
        let with = [
            solids[0],
            solids[1],
            Solid {
                place: Place::new(&space, [0.3, 0.0], 0.4).moved(&space, [2.0, 0.0]),
                high: 2.5,
                ..post(&space, 0.0, 0.0, 0.1)
            },
        ];
        assert_eq!(
            drop_onto(&space, &with, &no, &plank(0.3, 2.0))
                .unwrap()
                .clash,
            Some(2)
        );
        assert!(drop_onto(&space, &[], &no, &plank(0.0, 2.0)).is_none());
    }
}

#[test]
fn strips_clear_each_other_by_what_their_edges_do() {
    for space in spaces() {
        let a = block(&space, 0.0, 0.0, 0.3, [4.0, 1.0, 0.5]);
        for (x, z, yaw) in [
            (4.0, 1.0, 1.0),
            (0.0, -2.0, 0.3),
            (-3.0, 2.0, -0.7),
            (1.0, 0.3, 1.2),
        ] {
            let b = block(&space, x, z, yaw, [3.0, 1.0, 0.4]);
            let got = a.clearance(&space, &b);
            let back = b.clearance(&space, &a);
            let mut want = f64::INFINITY;
            for i in 0..=300 {
                let t = i as f64 / 150.0 - 1.0;
                for (u, v) in [(t, 1.0), (t, -1.0), (1.0, t), (-1.0, t)] {
                    want = want.min(
                        b.gap(&space, space.beside(&a.place, u * 2.0, v * 0.25))
                            .distance,
                    );
                }
            }
            if want > 0.0 {
                assert!(
                    (got - want).abs() < 0.01 && (back - want).abs() < 0.01,
                    "{space:?} {got} {back} {want}"
                );
            } else {
                assert!(got <= 0.0 && back <= 0.0);
            }
        }
    }
}

// The study's probes, case for case.

fn half_tan(space: &Space, h: f64) -> f64 {
    if space.is_sphere() {
        2.0 * h.atan()
    } else {
        2.0 * h.atanh()
    }
}

#[test]
fn balls_overlap_where_probe_r04_says() {
    let answers: Vec<char> = include_str!("probes/r04-balls.txt")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let h = Space::hyperbolic(1.0);
    let points = [
        [0.0, 0.0, 20.0],
        [1.0, 0.0, 20.0],
        [4.0, 0.0, 20.0],
        [9.0, 3.0, 20.0],
        [19.0, 0.0, 20.0],
        [-16.0, 8.0, 20.0],
        [0.0, 17.0, 20.0],
        [7.0, 9.0, 20.0],
        [12.0, 12.0, 20.0],
        [199.0, 0.0, 200.0],
        [0.0, 199.0, 200.0],
        [-19.0, 0.0, 20.0],
    ];
    // Disc coordinates: the tangent of half the distance.
    let at = |p: [f64; 3]| {
        let (x, y) = (p[0] / p[2], p[1] / p[2]);
        let r = x.hypot(y);
        let far = if r > 0.0 { half_tan(&h, r) / r } else { 0.0 };
        h.point([x * far, -y * far])
    };
    let radii = [0.0, 1.0, 3.0, 4.0, 8.0, 14.0].map(|t: f64| half_tan(&h, t / 20.0));
    let mut i = 0;
    let mut wrong = 0;
    for a in points {
        for b in points {
            for t in radii {
                for u in radii {
                    let gap = h.distance(at(a), at(b)) - t - u;
                    let want = answers[i];
                    i += 1;
                    let got = if gap.abs() < 1e-9 {
                        '0'
                    } else if gap < 0.0 {
                        '-'
                    } else {
                        '+'
                    };
                    wrong += usize::from(got != want);
                }
            }
        }
    }
    assert_eq!((i, wrong), (5184, 0));
}

#[test]
fn sight_enters_balls_where_probe_r06_says() {
    let mut n = 0;
    for line in include_str!("probes/r06-rays.txt").lines() {
        let parts: Vec<&str> = line.split(' ').collect();
        let number = |i: usize| parts[i].parse::<f64>().unwrap();
        let space = if parts[0] == "S" {
            Space::sphere(1.0)
        } else {
            Space::hyperbolic(1.0)
        };
        let (d, r, a) = (number(2), number(3), number(4));
        // Their look runs from 0.015 on.
        let far = if parts[0] == "S" { 6.9 } else { 3.1 };
        let eye = Place {
            at: space.middle(),
            yaw: 0.0,
        };
        let sight = Sight {
            from: eye.at,
            height: 1.0,
            along: [1.0, 0.0],
            climb: 0.0,
            reach: far,
        };
        let ball = Solid {
            place: Place {
                at: space.step(space.middle(), [d * a.cos(), d * a.sin()]),
                yaw: 0.0,
            },
            outline: Outline::Disc { radius: r },
            low: 0.0,
            high: 2.0,
        };
        let met = sight.meets(&space, 0, &ball);
        match (parts[6], met) {
            ("none", None) => {}
            (_, Some(met)) => assert!((met.over - number(6)).abs() < 1e-9, "{line}: {}", met.over),
            other => panic!("{line}: {other:?}"),
        }
        n += 1;
    }
    assert_eq!(n, 84);
}

#[test]
fn sweeps_meet_what_probe_r07_says() {
    let answers: Vec<char> = include_str!("probes/r07-sweeps.txt")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let (mut i, mut met, mut ties) = (0, 0, 0);
    for space in [Space::sphere(1.0), Space::hyperbolic(1.0)] {
        for (a, b) in [(-16, 16), (-13, 16), (16, -13), (-12, 3), (3, 12), (0, 0)] {
            for c in [-15, -8, -3, 0, 2, 7, 15] {
                for h in [0, 1, 3, 5, 8] {
                    for r in [0, 1, 3, 5, 8, 9] {
                        let want = answers[i] == '1';
                        i += 1;
                        let far = |n: i32| half_tan(&space, f64::from(n) / 32.0);
                        let line = Place {
                            at: space.middle(),
                            yaw: 0.0,
                        };
                        let ball = space.beside(&line, far(c), far(h));
                        // How near the path comes, by the body's own sweep: a
                        // body of their radius against a post of none.
                        let solid = Solid {
                            place: Place { at: ball, yaw: 0.0 },
                            outline: Outline::Disc { radius: 1e-9 },
                            low: 0.0,
                            high: 2.0,
                        };
                        let body = Body {
                            radius: far(r),
                            height: 1.0,
                            step: 0.0,
                            skin: 1e-7,
                        };
                        let start = space.beside(&line, far(a), 0.0);
                        let length = far(b) - far(a);
                        let at = Place {
                            at: start,
                            yaw: space.turn(line.at, start),
                        };
                        let along = at.outward([length, 0.0]);
                        let first = solid.gap(&space, start).distance - body.radius;
                        let nearest = {
                            let t = far(c).clamp(far(a.min(b)), far(a.max(b)));
                            space.distance(space.beside(&line, t, 0.0), ball) - far(r)
                        };
                        if nearest.abs() < 1e-6 {
                            ties += 1;
                            continue;
                        }
                        let stand = Stand {
                            at: start,
                            feet: 0.0,
                            grounded: false,
                        };
                        let step = walk(&space, &[solid], &no, 1e9, &body, stand, along, 0.0);
                        let got = first <= 0.0 || !step.touches.is_empty();
                        assert_eq!(got, want, "{space:?} {a} {b} {c} {h} {r}: {nearest}");
                        met += usize::from(got);
                    }
                }
            }
        }
    }
    assert_eq!(i, 2520);
    assert!(met > 900 && ties < 400, "{met} {ties}");
}

#[test]
fn walking_back_undoes_what_the_way_out_did() {
    let space = Space::hyperbolic(9.0);
    let solids = [floor(&space)];
    let mut stand = standing(&space, 1.0, 2.0);
    let (start, mut arrow) = (stand.at, 0.3);
    let mut facing = 0.0f64;
    let mut trail = vec![stand.at];
    for i in 0..300 {
        facing += 0.02 * (i as f64 * 0.05).sin();
        let step = go(
            &space,
            &solids,
            stand,
            [0.05 * facing.cos(), 0.05 * facing.sin()],
        );
        arrow += step.turned;
        stand = step.stand;
        trail.push(stand.at);
    }
    for at in trail.iter().rev() {
        let log = space.log(stand.at, *at);
        let step = go(&space, &solids, stand, log.along);
        arrow += step.turned;
        stand = step.stand;
    }
    assert!(space.distance(stand.at, start) < 1e-6);
    assert!(wrap(arrow - 0.3).abs() < 1e-7, "{arrow}");
    let _ = (FRAC_PI_2, PI);
}

/// Typed in a little too low, a body comes up onto the floor. It isn't thrown
/// off the side of it, however wide that is.
#[test]
fn put_down_too_deep_it_comes_up() {
    for space in [Space::hyperbolic(12.0), Space::sphere(9.0)] {
        let floor = Solid {
            place: Place::new(&space, [0.0, 0.0], 0.0),
            outline: Outline::Disc { radius: 12.0 },
            low: -0.2,
            high: 0.0,
        };
        let body = Body {
            radius: 0.35,
            height: 1.8,
            step: 0.3,
            skin: 0.01,
        };
        let at = space.point([4.0, 1.0]);
        let stand = Stand {
            at,
            feet: -0.3,
            grounded: false,
        };
        let step = walk(
            &space,
            &[floor],
            &|_| false,
            12.0,
            &body,
            stand,
            [0.0; 2],
            -0.01,
        );
        assert!(space.distance(step.stand.at, at) < 1e-9);
        assert!(
            step.stand.feet.abs() < 1e-9 && step.stand.grounded,
            "{:?}",
            step.stand
        );
    }
}
