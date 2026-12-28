//! Routes for walking mobs: a search over the walk graph first, then a cell
//! search kept to the components it found.
//!
//! A goal no chain of links reaches costs no cell search at all. A route
//! that finds the chain too narrow, as past a one-way drop, widens until it
//! reaches exactly where a plain cell search would.

use crate::grid::Grid;
use crate::walk::{Cell, Node, Profile, Walk};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    /// Standing cells from the start, one move apart.
    pub path: Vec<Cell>,
    /// Whether the path ends at the goal; else it ends as near as it got.
    pub reached: bool,
    /// Cells taken off the open list, in every search tried.
    pub expanded: usize,
}

/// Distance across, ignoring height: no move costs less.
fn across(a: Cell, b: Cell) -> f64 {
    let (dx, dz) = ((a[0] - b[0]).abs(), (a[2] - b[2]).abs());
    let (lo, hi) = (dx.min(dz), dx.max(dz));
    f64::from(hi) + (std::f64::consts::SQRT_2 - 1.0) * f64::from(lo)
}

/// A plain cell A* with the mob's moves.
pub fn cells(grid: &Grid, p: &Profile, from: Cell, to: Cell, budget: usize) -> Route {
    search(grid, p, from, to, budget, |c| Some(across(c, to)))
}

/// A cell A* that asks `guess` how far each cell is from the goal; it
/// never enters a cell `guess` leaves out.
fn search(
    grid: &Grid,
    p: &Profile,
    from: Cell,
    to: Cell,
    budget: usize,
    guess: impl Fn(Cell) -> Option<f64>,
) -> Route {
    let mut open = BinaryHeap::new();
    let mut cost: BTreeMap<Cell, f64> = BTreeMap::new();
    let mut back: BTreeMap<Cell, Cell> = BTreeMap::new();
    let mut done = BTreeSet::new();
    let mut best = (across(from, to), from);
    cost.insert(from, 0.0);
    // Costs are never negative, so their bits sort as they do. Ties go to
    // the cell further along, which keeps a search from fanning out.
    open.push(Reverse((across(from, to).to_bits(), u64::MAX, from)));
    let mut expanded = 0;
    let walk = |back: &BTreeMap<Cell, Cell>, mut c: Cell| {
        let mut path = vec![c];
        while let Some(&b) = back.get(&c) {
            path.push(b);
            c = b;
        }
        path.reverse();
        path
    };
    while let Some(Reverse((_, _, c))) = open.pop() {
        if !done.insert(c) {
            continue;
        }
        if c == to {
            return Route {
                path: walk(&back, c),
                reached: true,
                expanded,
            };
        }
        if expanded >= budget {
            break;
        }
        expanded += 1;
        let h = across(c, to);
        if h < best.0 {
            best = (h, c);
        }
        let g = cost[&c];
        for (n, step) in p.moves(grid, c) {
            if done.contains(&n) {
                continue;
            }
            let Some(h) = guess(n) else { continue };
            let ng = g + step;
            if cost.get(&n).is_none_or(|&old| ng < old) {
                cost.insert(n, ng);
                back.insert(n, c);
                open.push(Reverse(((ng + h).to_bits(), u64::MAX - ng.to_bits(), n)));
            }
        }
    }
    Route {
        path: walk(&back, best.1),
        reached: false,
        expanded,
    }
}

/// The chain of walk graph nodes from `a` to `b`, if links join them.
fn chain(grid: &Grid, walk: &mut Walk, a: Node, b: Node, budget: usize) -> Option<Vec<Node>> {
    let goal = walk.rep(b);
    let guess = |walk: &Walk, n: Node| {
        let r = walk.rep(n);
        (0..3).map(|j| (r[j] - goal[j]).powi(2)).sum::<f64>().sqrt()
    };
    let mut open = BinaryHeap::new();
    let mut cost: BTreeMap<Node, f64> = BTreeMap::from([(a, 0.0)]);
    let mut back: BTreeMap<Node, Node> = BTreeMap::new();
    let mut done = BTreeSet::new();
    open.push(Reverse((guess(walk, a).to_bits(), a)));
    while let Some(Reverse((_, n))) = open.pop() {
        if !done.insert(n) {
            continue;
        }
        if n == b {
            let mut path = vec![n];
            let mut at = n;
            while let Some(&p) = back.get(&at) {
                path.push(p);
                at = p;
            }
            return Some(path);
        }
        if done.len() > budget {
            return None;
        }
        let g = cost[&n];
        for (m, d) in walk.links(grid, n) {
            let ng = g + d;
            if !done.contains(&m) && cost.get(&m).is_none_or(|&old| ng < old) {
                cost.insert(m, ng);
                back.insert(m, n);
                open.push(Reverse(((ng + guess(walk, m)).to_bits(), m)));
            }
        }
    }
    None
}

/// A route from `from` to `to`, or `None` when the mob cannot stand at
/// `from`.
pub fn route(grid: &Grid, walk: &mut Walk, from: Cell, to: Cell, budget: usize) -> Option<Route> {
    let p = walk.profile;
    let start = walk.node(grid, from)?;
    let nowhere = Route {
        path: vec![from],
        reached: false,
        expanded: 0,
    };
    let Some(goal) = walk.node(grid, to) else {
        return Some(nowhere);
    };
    let Some(path) = chain(grid, walk, start, goal, budget) else {
        return Some(nowhere);
    };
    // Where each node of the chain heads next, and how far the goal lies
    // along the chain from there.
    let goal_at = to.map(f64::from);
    let mut ahead: BTreeMap<Node, ([f64; 3], f64)> = BTreeMap::new();
    let mut far = 0.0;
    let mut next = (goal_at, 0.0);
    for (i, &n) in path.iter().enumerate() {
        if i > 0 {
            let (a, b) = (walk.rep(n), walk.rep(path[i - 1]));
            next = (b, far);
            far += (0..3).map(|j| (a[j] - b[j]).powi(2)).sum::<f64>().sqrt();
        }
        ahead.insert(n, next);
    }
    let mut expanded = 0;
    for widen in 0..2 {
        if widen > 0 {
            let near: Vec<(Node, ([f64; 3], f64))> = ahead
                .iter()
                .flat_map(|(&n, &t)| walk.links(grid, n).into_iter().map(move |(m, _)| (m, t)))
                .collect();
            for (m, t) in near {
                ahead.entry(m).or_insert(t);
            }
        }
        let left = budget.saturating_sub(expanded);
        let w: &Walk = walk;
        let r = search(grid, &p, from, to, left, |c| {
            let (at, rest) = ahead.get(&w.built_node(c)?)?;
            let d = (0..3)
                .map(|j| (f64::from(c[j]) - at[j]).powi(2))
                .sum::<f64>()
                .sqrt();
            Some(2.0 * across(c, to).max(d + rest))
        });
        expanded += r.expanded;
        if r.reached {
            return Some(Route { expanded, ..r });
        }
    }
    let r = cells(grid, &p, from, to, budget.saturating_sub(expanded));
    Some(Route {
        expanded: expanded + r.expanded,
        ..r
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::SECTION;

    const STONE: u16 = 1;
    const BIG: usize = 1 << 22;

    /// A seeded maze of 2x2 rooms joined by 1-wide passages, carved 3 tall
    /// with feet at `y`.
    fn maze(g: &mut Grid, y: i32, seed: u64) {
        let n = 24;
        let mut rng = seed;
        let mut next = |m: usize| {
            rng = rng
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (rng >> 33) as usize % m
        };
        let carve = |g: &mut Grid, x: i32, z: i32| {
            for dy in 0..3 {
                g.set([x, y + dy, z], 0);
            }
        };
        let mut seen = vec![false; n * n];
        let mut stack = vec![(0usize, 0usize)];
        seen[0] = true;
        while let Some(&(i, j)) = stack.last() {
            for (a, b) in [(1, 1), (1, 2), (2, 1), (2, 2)] {
                carve(g, 4 * i as i32 + a, 4 * j as i32 + b);
            }
            let options: Vec<(usize, usize)> = [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .map(|(di, dj)| (i as i32 + di, j as i32 + dj))
                .filter(|&(a, b)| a >= 0 && b >= 0 && a < n as i32 && b < n as i32)
                .map(|(a, b)| (a as usize, b as usize))
                .filter(|&(a, b)| !seen[a * n + b])
                .collect();
            if options.is_empty() {
                stack.pop();
                continue;
            }
            let (a, b) = options[next(options.len())];
            seen[a * n + b] = true;
            // The passage: two cells between the rooms, one wide.
            let (x0, z0) = (4 * i.min(a) as i32, 4 * j.min(b) as i32);
            if a != i {
                carve(g, x0 + 3, z0 + 1);
                carve(g, x0 + 4, z0 + 1);
            } else {
                carve(g, x0 + 1, z0 + 3);
                carve(g, x0 + 1, z0 + 4);
            }
            stack.push((a, b));
        }
    }

    /// Two maze levels with feet at 5 and 15, joined by a one-block
    /// staircase across x = 32; a ten-block shaft between them; a room
    /// sunk two blocks that a mob drops into and cannot climb out of; and
    /// a sealed room on its own.
    fn cave() -> Grid {
        let mut g = Grid::new([96, 32, 96]);
        for x in 0..96 {
            for y in 0..32 {
                for z in 0..96 {
                    g.set([x, y, z], STONE);
                }
            }
        }
        maze(&mut g, 5, 7);
        maze(&mut g, 15, 11);
        // The stairs run along the solid row at z = 0, beside both levels'
        // first row of rooms.
        for k in 0..=10 {
            for y in 5 + k..9 + k {
                g.set([28 + k, y, 0], 0);
            }
        }
        for x in 49..=50 {
            for z in 49..=50 {
                for y in 8..15 {
                    g.set([x, y, z], 0);
                }
            }
        }
        for x in 73..=74 {
            for z in 73..=74 {
                for y in 13..15 {
                    g.set([x, y, z], 0);
                }
            }
        }
        for x in 90..=91 {
            for z in 90..=91 {
                for y in 25..28 {
                    g.set([x, y, z], 0);
                }
            }
        }
        g
    }

    fn standing(g: &Grid, p: &Profile) -> Vec<Cell> {
        let mut out = Vec::new();
        for x in 0..96 {
            for y in 1..31 {
                for z in 0..96 {
                    if p.stands(g, [x, y, z]) {
                        out.push([x, y, z]);
                    }
                }
            }
        }
        out
    }

    /// The path's cost, after checking every step is a move the mob has.
    fn cost(g: &Grid, p: &Profile, path: &[Cell]) -> f64 {
        path.windows(2)
            .map(|w| {
                p.moves(g, w[0])
                    .into_iter()
                    .find(|(c, _)| *c == w[1])
                    .unwrap_or_else(|| panic!("{:?} to {:?} is not a move", w[0], w[1]))
                    .1
            })
            .sum()
    }

    /// Cells the plain search and the route searched, on paths over 64.
    struct Tally {
        far: (usize, usize),
    }

    /// 200 seeded queries, each checked against the plain cell search.
    fn queries(g: &Grid, walk: &mut Walk, seed: u64, tally: &mut Tally) {
        let p = walk.profile;
        let cells_ = standing(g, &p);
        let mut rng = seed;
        let mut pick = || {
            rng = rng
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            cells_[(rng >> 33) as usize % cells_.len()]
        };
        for _ in 0..200 {
            let (a, b) = (pick(), pick());
            let plain = cells(g, &p, a, b, BIG);
            let r = route(g, walk, a, b, BIG).unwrap();
            assert_eq!(r.reached, plain.reached, "{a:?} to {b:?}");
            if !r.reached {
                continue;
            }
            let (ours, best) = (cost(g, &p, &r.path), cost(g, &p, &plain.path));
            assert!(
                ours <= best * 1.05 + 1e-9,
                "{a:?} to {b:?}: {ours} against {best}"
            );
            if best > 64.0 {
                tally.far.0 += plain.expanded;
                tally.far.1 += r.expanded;
            }
        }
    }

    #[test]
    fn routes_match_a_plain_search_through_edits_and_search_far_fewer_cells() {
        let mut g = cave();
        let mut walk = Walk::new(Profile::default());
        let mut tally = Tally { far: (0, 0) };
        queries(&g, &mut walk, 1, &mut tally);
        // Wall the first lower passage along x shut with three blocks.
        let [x, z] = (1..24)
            .flat_map(|i| (0..24).map(move |j| [4 * i, 4 * j + 1]))
            .find(|&[x, z]| g.get([x, 5, z]) == 0)
            .unwrap();
        let wall = [[x, 5, z], [x, 6, z], [x, 7, z]];
        walk.rebuilt.clear();
        for c in wall {
            g.set(c, STONE);
            walk.edited(c);
        }
        queries(&g, &mut walk, 2, &mut tally);
        // Only clusters inside the walled section or the six around it
        // filled again.
        let section = wall[0].map(|v| v.div_euclid(SECTION));
        for k in &walk.rebuilt {
            let s = k.map(|v| (v * crate::walk::CLUSTER).div_euclid(SECTION));
            let off: i32 = (0..3).map(|a| (s[a] - section[a]).abs()).sum();
            assert!(off <= 1, "cluster {k:?} in section {s:?}");
        }
        assert!(!walk.rebuilt.is_empty());
        for c in wall {
            g.set(c, 0);
            walk.edited(c);
        }
        queries(&g, &mut walk, 3, &mut tally);
        let (plain, ours) = tally.far;
        assert!(plain >= 3 * ours, "plain {plain} cells against {ours}");
    }

    #[test]
    fn mobs_climb_steps_and_short_drops_but_not_shafts() {
        let g = cave();
        let p = Profile::default();
        let mut walk = Walk::new(p);
        // Up the staircase across the section edge, one block at a time.
        let r = route(&g, &mut walk, [29, 5, 1], [37, 15, 1], BIG).unwrap();
        assert!(r.reached);
        let rises: Vec<i32> = r.path.windows(2).map(|w| w[1][1] - w[0][1]).collect();
        assert!(rises.iter().all(|&d| (-3..=1).contains(&d)), "{rises:?}");
        // Beside the shaft, the lower floor below is ten blocks down: the
        // way there is the stairs, never the drop.
        let shaft = |c: &Cell| (49..=50).contains(&c[0]) && (49..=50).contains(&c[2]);
        let rim: Vec<Cell> = (48..=51)
            .flat_map(|x| (48..=51).map(move |z| [x, 15, z]))
            .filter(|c| !shaft(c) && p.stands(&g, *c))
            .collect();
        assert!(!rim.is_empty());
        for c in rim {
            assert!(p.moves(&g, c).iter().all(|(to, _)| !shaft(to)), "{c:?}");
        }
        // The sunk room takes a two-block drop in and has no way out.
        assert!(p.stands(&g, [73, 13, 73]));
        let out = route(&g, &mut walk, [73, 13, 73], [37, 15, 1], BIG).unwrap();
        assert!(!out.reached);
    }

    #[test]
    fn a_sealed_goal_is_out_of_reach_before_any_cell_is_searched() {
        let g = cave();
        let p = Profile::default();
        let mut walk = Walk::new(p);
        let island = [90, 25, 90];
        assert!(p.stands(&g, island));
        let r = route(&g, &mut walk, [29, 5, 1], island, BIG).unwrap();
        assert_eq!((r.reached, r.expanded), (false, 0));
        let plain = cells(&g, &p, [29, 5, 1], island, BIG);
        assert!(!plain.reached && plain.expanded > 1000);
        // A start where nothing stands has no route at all.
        assert!(route(&g, &mut walk, [0, 0, 0], island, BIG).is_none());
    }
}
