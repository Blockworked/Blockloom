//! Exercise the project script's rules without loading any native plugin.
#[path = "../samples/hex-crossing/board.rs"]
mod board;
use board::*;
use std::collections::BTreeMap;

#[test]
fn rotated_edges_vertices_and_holes_do_not_snap_inward() {
    let b = Board::new_game();
    assert_eq!(cells().count(), 61);
    let mut checked = 0;
    for (origin, yaw, radius) in [
        ([0., 0.], 0., 1.),
        ([-2., -3.], -0.84, 2.),
        ([0., 0.1], 0.262, 0.9),
    ] {
        let plane = Plane {
            origin,
            yaw,
            radius,
        };
        let oracle = |hit: [f64; 2]| {
            let mut best = f64::INFINITY;
            let mut winner = None;
            for q in -6..=6 {
                for r in -6..=6 {
                    let [x, z] = plane.center((q, r));
                    let dist = ((hit[0] - x).powi(2) + (hit[1] - z).powi(2)) / radius.powi(2);
                    if dist + 0.00001 < best {
                        best = dist;
                        winner = Some((q, r));
                    }
                }
            }
            winner
        };
        for cell in cells() {
            let [x, z] = plane.center(cell);
            let mut points = vec![[x, z]];
            for i in 0..6 {
                let angle = yaw + f64::from(i) * std::f64::consts::FRAC_PI_3;
                let corner = angle + std::f64::consts::FRAC_PI_6;
                points.push([x + radius * corner.cos(), z + radius * corner.sin()]);
                for d in [-0.0001, 0., 0.0001] {
                    let len = radius * (3f64.sqrt() / 2. + d);
                    points.push([x + len * angle.cos(), z + len * angle.sin()]);
                }
            }
            for point in points {
                let hit = point.map(|v| f64::from(v as f32));
                let expected = oracle(hit);
                assert_eq!(plane.nearest(hit), expected);
                let pick = b.pick(plane, hit, [hit[0], 9., hit[1]], false);
                let blocked = (1.0..=2.).contains(&hit[0]) && (0.0..=1.).contains(&hit[1]);
                assert_eq!(
                    pick,
                    expected.filter(|key| !blocked && b.costs.contains_key(key))
                );
                checked += 1;
            }
        }
        assert_eq!(b.pick(plane, plane.center(HOLE), [0., 9., 0.], false), None);
        assert_eq!(b.pick(plane, plane.center(START), [0., 9., 0.], true), None);
        assert_eq!(plane.nearest([f64::NAN, 0.]), None);
        assert_eq!(plane.nearest([0., 1e20]), None);
    }
    assert_eq!(checked, 4575);
    let lo = [1., -0.25, 0.];
    let hi = [2., 1.75, 1.];
    assert!(occluded([1.5, 3., 3.], [1.5, -0.5], lo, hi));
    assert!(!occluded([1.5, 3., 3.], [1.5, 2.], lo, hi));
    assert!(occluded([1.5, 3., 3.], [1., 1.], lo, hi));
}

#[test]
fn every_preview_and_charge_agrees_with_independent_relaxation() {
    let mut b = Board::new_game();
    assert_eq!(b.step((0, 0), (1, -1)), Some(2));
    assert_eq!(b.step((0, 0), (1, 0)), None);
    assert_eq!(b.step((-1, 0), (0, 0)), None);
    for start in cells().filter(|&cell| cell != HOLE) {
        b.pawn = start;
        let all = b.routes(u16::MAX);
        let short = b.routes(BUDGET);
        let mut costs = BTreeMap::from([(start, 0)]);
        for _ in 0..61 {
            let before = costs.clone();
            for (&a, &d) in &before {
                for c in cells().filter(|&cell| cell != HOLE) {
                    let (x, z) = (a.0 - c.0, a.1 - c.1);
                    if x.abs() + z.abs() + (x + z).abs() != 2
                        || (a.1 < 0 && c.1 < 0 && (a.0 < 0) != (c.0 < 0))
                        || BRIDGE.contains(&a) && BRIDGE.contains(&c)
                    {
                        continue;
                    }
                    let candidate = d + b.costs[&c];
                    let cur = costs.entry(c).or_insert(u16::MAX);
                    *cur = (*cur).min(candidate);
                }
            }
            if costs == before {
                break;
            }
        }
        for goal in cells() {
            assert_eq!(all.get(&goal).map(|r| r.price), costs.get(&goal).copied());
            assert_eq!(
                short.get(&goal),
                all.get(&goal).filter(|r| r.price <= BUDGET)
            );
            if start != goal
                && let Some(route) = short.get(&goal)
            {
                let mut check = Board::new_game();
                check.pawn = start;
                check.apply(&route.receipt()).unwrap();
                assert_eq!((check.pawn, check.spent), (goal, costs[&goal]));
            }
        }
    }
}

#[test]
fn an_edited_route_needs_a_new_preview_even_when_the_price_would_match() {
    let mut b = Board::new_game();
    let preview = b.routes(BUDGET)[&(-3, 1)].receipt();
    b.apply("0 paint 2 1 2").unwrap();
    assert!(b.apply(&preview).is_err());
    assert_eq!((b.pawn, b.spent), (START, 0));
    let next = b.routes(BUDGET)[&(-3, 1)].receipt();
    b.apply(&next).unwrap();
    assert!(b.apply(&next).is_err());
    assert_eq!((b.pawn, b.spent), ((-3, 1), 1));
    let path = b.routes(BUDGET)[&(-2, 0)].receipt();
    b.apply("2 paint -2 0 0").unwrap();
    assert!(b.apply(&path).is_err());
    assert!(!b.routes(BUDGET).contains_key(&(-2, 0)));
    b.apply("3 paint -2 0 1").unwrap();
    b.apply("4 bridge").unwrap();
    assert_eq!(b.step((0, 0), (-1, 0)), Some(1));
    assert_eq!(Board::load(&b.log).unwrap(), b);
    let before = b.log.clone();
    for invalid in [
        "5 move 1 -3 1 4 -2",
        "5 paint -3 1 0",
        "5 paint 1 0 2",
        "5 move 1 -3 1 -2 1",
        "5 move 1 -3 1 -32768 32767",
        "5 move 2 -3 1 -2 0 -3 1",
    ] {
        assert!(b.apply(invalid).is_err());
        assert_eq!(b.log, before);
    }
    assert_eq!(Board::load(&before).unwrap(), b);
    for invalid in ["", "crossing/2", "other/1", "crossing/1|0 move 0 -4 2 -3 1"] {
        assert!(Board::load(invalid).is_err());
    }
}

#[test]
fn ties_preserve_the_chosen_edges_and_a_closed_bridge_rejects_a_pending_move() {
    let mut left = Board::new_game();
    let mut right = Board::new_game();
    let route = left.routes(3)[&(-2, 1)].receipt();
    assert_eq!(route, "0 move 3 -4 2 -3 1 -2 1");
    left.apply(&route).unwrap();
    right.apply("0 move 3 -4 2 -3 2 -2 1").unwrap();
    assert_eq!((left.pawn, left.spent), (right.pawn, right.spent));
    assert_ne!(left.log, right.log);
    assert_eq!(Board::load(&left.log).unwrap(), left);
    assert_eq!(Board::load(&right.log).unwrap(), right);
    left.apply("1 move 1 -2 1 -1 0").unwrap();
    left.apply("2 bridge").unwrap();
    let request = left.routes(3)[&(0, 0)].receipt();
    left.apply("3 bridge").unwrap();
    assert!(left.apply(&request).is_err());
    assert!(left.apply("4 move 1 -1 0 0 0").is_err());
    assert_eq!(left.spent, 4);
    assert_eq!(Board::load(&left.log).unwrap(), left);
}
