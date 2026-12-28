//! Mobs walking voxel routes: each keeps its route between calls and plans
//! again only when the goal moves, it strays, or an edit lands on the way.

use crate::grid::{Grid, SECTION};
use crate::route::route;
use crate::walk::{CLUSTER, Cell, Key, Profile, Walk};
use std::collections::{BTreeMap, BTreeSet};

mod service;

/// Cells a route may search before it settles for the nearest it got.
const BUDGET: usize = 20_000;
/// Plans kept at once; more than this starts over.
const PLANS: usize = 4096;
/// How far down the path a mob that cut a corner may have got.
const LOOKAHEAD: usize = 32;

struct Plan {
    height: i32,
    goal: Cell,
    /// Standing cells still ahead, the one the mob stands in first.
    path: Vec<Cell>,
    reached: bool,
    /// The clusters an edit in would change the path.
    near: BTreeSet<Key>,
}

/// Where a mob walks next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    /// The next standing cell, or the goal once there.
    pub next: Cell,
    /// Whether the route ends at the goal.
    pub reached: bool,
}

#[derive(Default)]
pub struct Navigator {
    walks: BTreeMap<i32, Walk>,
    plans: BTreeMap<String, Plan>,
    supported: BTreeMap<String, Cell>,
    /// Routes planned, for tests.
    pub planned: usize,
}

fn near(path: &[Cell], height: i32) -> BTreeSet<Key> {
    let mut keys = BTreeSet::new();
    for c in path {
        let k = c.map(|v| v.div_euclid(CLUSTER));
        for dx in -1..=1 {
            for dy in -1..=(height + CLUSTER - 1) / CLUSTER {
                for dz in -1..=1 {
                    keys.insert([k[0] + dx, k[1] + dy, k[2] + dz]);
                }
            }
        }
    }
    keys
}

/// The standing cell nearest below `c`, or one up.
fn feet(grid: &Grid, p: &Profile, c: Cell) -> Option<Cell> {
    (-1..=p.height + 1)
        .map(|d| [c[0], c[1] - d, c[2]])
        .find(|&c| p.stands(grid, c))
}

impl Navigator {
    /// The next step for `actor` from `from` toward `to`, or `None` when it
    /// does not stand on voxel ground or no route leads anywhere.
    pub fn step(
        &mut self,
        grid: &mut Grid,
        actor: &str,
        from: Cell,
        to: Cell,
        height: i32,
    ) -> Option<Step> {
        self.catch_up(grid);
        let profile = Profile {
            height,
            ..Profile::default()
        };
        let here = feet(grid, &profile, from)?;
        let goal = feet(grid, &profile, to).unwrap_or(to);
        if let Some(plan) = self.plans.get_mut(actor)
            && plan.height == height
            && plan.goal == goal
            && let Some(at) = Self::find(&plan.path, here)
            && (plan.path[at] == here
                || plan
                    .path
                    .get(at + 1)
                    .is_some_and(|next| profile.moves(grid, here).iter().any(|(c, _)| c == next)))
        {
            plan.path.drain(..at);
            return Self::next(plan);
        }
        if self.plans.len() >= PLANS {
            self.plans.clear();
        }
        let walk = self
            .walks
            .entry(height)
            .or_insert_with(|| Walk::new(profile));
        let found = route(grid, walk, here, goal, BUDGET)?;
        self.planned += 1;
        let plan = Plan {
            height,
            goal,
            near: near(&found.path, height),
            path: found.path,
            reached: found.reached,
        };
        let step = Self::next(&plan);
        self.plans.insert(actor.to_string(), plan);
        step
    }

    /// Where `here` stands on the path: its own cell, else the furthest
    /// cell a step away, as when it cut a corner.
    fn find(path: &[Cell], here: Cell) -> Option<usize> {
        let ahead = &path[..path.len().min(LOOKAHEAD)];
        ahead.iter().position(|&c| c == here).or_else(|| {
            ahead.iter().rposition(|c| {
                (c[0] - here[0]).abs() <= 1 && (c[2] - here[2]).abs() <= 1 && c[1] == here[1]
            })
        })
    }

    fn next(plan: &Plan) -> Option<Step> {
        match plan.path.get(1) {
            Some(&next) => Some(Step {
                next,
                reached: plan.reached,
            }),
            None => plan.reached.then(|| Step {
                next: plan.path[0],
                reached: true,
            }),
        }
    }

    /// Takes in the edits since the last call.
    fn catch_up(&mut self, grid: &mut Grid) {
        let pages = grid.take_walk_pages();
        let Some(edits) = grid.take_walk_edits() else {
            self.walks.clear();
            self.plans.clear();
            return;
        };
        if edits.is_empty() && pages.is_empty() {
            return;
        }
        for walk in self.walks.values_mut() {
            for &page in &pages {
                walk.changed_page(page);
            }
            for &k in &edits {
                if !pages.contains(&page_of(k)) {
                    walk.edited_cluster(k);
                }
            }
        }
        // A path that fell short may get through now; a whole one only
        // changes if an edit lands next to it.
        self.plans.retain(|_, plan| {
            plan.reached
                && plan.near.is_disjoint(&edits)
                && (pages.is_empty() || !plan.near.iter().any(|&k| pages.contains(&page_of(k))))
        });
    }
}

fn page_of(key: Key) -> Cell {
    key.map(|v| v.div_euclid(SECTION / CLUSTER))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor() -> Grid {
        let mut grid = Grid::new([48, 16, 48]);
        for x in 0..48 {
            for z in 0..48 {
                grid.set([x, 0, z], 1);
            }
        }
        // A wall across x = 20 with a gap at z 40.
        for z in 0..48 {
            if z != 40 {
                for y in 1..4 {
                    grid.set([20, y, z], 1);
                }
            }
        }
        grid
    }

    fn walk(nav: &mut Navigator, grid: &mut Grid, from: Cell, to: Cell) -> (Vec<Cell>, bool) {
        let mut at = from;
        let mut trail = vec![at];
        for _ in 0..400 {
            let Some(step) = nav.step(grid, "mob", at, to, 2) else {
                return (trail, false);
            };
            if step.next == at {
                return (trail, step.reached);
            }
            at = step.next;
            trail.push(at);
        }
        (trail, false)
    }

    #[test]
    fn a_mob_walks_round_a_wall_planning_once_and_again_after_an_edit_on_its_way() {
        let mut grid = floor();
        let mut nav = Navigator::default();
        let (trail, reached) = walk(&mut nav, &mut grid, [5, 1, 5], [35, 1, 5]);
        assert!(reached);
        assert_eq!(trail.last(), Some(&[35, 1, 5]));
        assert!(trail.iter().any(|c| c[0] == 20 && c[2] == 40));
        assert_eq!(nav.planned, 1);

        // A new goal plans once, then the mob follows.
        let (trail, _) = walk(&mut nav, &mut grid, [35, 1, 5], [5, 1, 5]);
        let back = trail.len();
        assert_eq!(nav.planned, 2);
        nav.step(&mut grid, "mob", [35, 1, 5], [5, 1, 5], 2);
        assert_eq!(nav.planned, 3, "a mob put back at the start plans again");
        grid.set([45, 1, 46], 1);
        nav.step(&mut grid, "mob", [35, 1, 5], [5, 1, 5], 2);
        assert_eq!(nav.planned, 3, "an edit off the path keeps it");
        for z in 0..48 {
            for y in 1..4 {
                grid.set([20, y, z], 0);
            }
        }
        let (trail, reached) = walk(&mut nav, &mut grid, [35, 1, 5], [5, 1, 5]);
        assert!(reached);
        assert_eq!(nav.planned, 4, "an edit on the path plans again");
        assert!(trail.len() < back / 2, "{} {back}", trail.len());
    }

    #[test]
    fn a_bridge_waits_for_loaded_pages_and_recovers_without_a_new_goal() {
        let mut grid = Grid::with_bounds([-32, 0, 0], [64, 32, 32]);
        grid.stream("empty", 18);
        for x in -5..=5 {
            grid.set([x, 0, 2], 1);
        }
        let mut nav = Navigator::default();
        let step = |nav: &mut Navigator, grid: &mut Grid| {
            nav.step(grid, "walker", [-1, 1, 2], [4, 1, 2], 2)
        };
        grid.load_page([-1, 0, 0]);
        assert_eq!(step(&mut nav, &mut grid), None);
        assert_eq!(grid.resident_pages(), 1);
        for _ in 0..2 {
            grid.load_page([0; 3]);
            assert_eq!(step(&mut nav, &mut grid).unwrap().next, [0, 1, 2]);
            grid.retain_pages(&BTreeSet::from([[-1, 0, 0]]));
            assert_eq!(step(&mut nav, &mut grid), None);
            let count = nav.planned;
            assert_eq!(step(&mut nav, &mut grid), None);
            assert_eq!(nav.planned, count);
        }
    }

    #[test]
    fn a_cached_walk_cannot_skip_a_missing_step_after_drifting_sideways() {
        let mut grid = Grid::new([32; 3]);
        let mut nav = Navigator::default();
        for x in 0..10 {
            grid.set([x, 0, 1], 1);
        }
        grid.set([2, 0, 2], 1);
        let goal = [9, 1, 1];
        assert_eq!(
            nav.step(&mut grid, "mob", [1, 1, 1], goal, 2).unwrap().next,
            [2, 1, 1]
        );
        let next = nav.step(&mut grid, "mob", [2, 1, 2], goal, 2).unwrap().next;
        assert_eq!(next, [3, 1, 1]);
        grid.set([3, 2, 2], 1);
        assert_eq!(
            nav.step(&mut grid, "mob", [2, 1, 1], goal, 2).unwrap().next,
            [3, 1, 1]
        );
        assert_eq!(
            nav.step(&mut grid, "mob", [2, 1, 2], goal, 2).unwrap().next,
            [2, 1, 1]
        );
    }

    #[test]
    fn a_mob_off_voxel_ground_or_walled_in_gets_no_step() {
        let mut grid = floor();
        let mut nav = Navigator::default();
        assert_eq!(nav.step(&mut grid, "mob", [5, 12, 5], [35, 1, 5], 2), None);
        for (x, z) in [
            (4, 5),
            (6, 5),
            (5, 4),
            (5, 6),
            (4, 4),
            (6, 6),
            (4, 6),
            (6, 4),
        ] {
            for y in 1..4 {
                grid.set([x, y, z], 1);
            }
        }
        assert_eq!(nav.step(&mut grid, "mob", [5, 1, 5], [35, 1, 5], 2), None);
        // Standing a little above the floor still finds its feet.
        grid.set([4, 1, 5], 0);
        grid.set([4, 2, 5], 0);
        grid.set([4, 3, 5], 0);
        let step = nav
            .step(&mut grid, "mob", [5, 2, 5], [35, 1, 5], 2)
            .unwrap();
        assert_eq!(step.next, [4, 1, 5]);
    }
}
