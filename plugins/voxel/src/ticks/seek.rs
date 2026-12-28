//! Flow seeks the closest drop, spreading across flat ground when none is in reach.

use super::{Cell, SIDES, TickRules, add, require};
use crate::grid::Grid;

/// Sideways cells a spread looks through for a drop.
pub(super) const SEEK: u8 = 4;
// All reachable offsets fit in a 9 by 9 bit mask and a radius-four diamond.
const MAX_VISIT: usize = 1 + 2 * SEEK as usize * (SEEK as usize + 1);

/// Water can fall out of `cell`: what is under it takes flowing water.
fn drops(rules: &TickRules, grid: &Grid, cell: [i32; 3], family: usize) -> bool {
    rules.flows_into(grid, add(cell, [0, -1, 0]), family, 0)
}

/// Flowing water of this family could pass through `cell` sideways.
fn passes(rules: &TickRules, grid: &Grid, cell: [i32; 3], family: usize) -> bool {
    rules.flows_into(grid, cell, family, 0)
}

/// Steps from `start` (one away from `from`) to the nearest drop, at most `reach`.
fn distance(
    rules: &TickRules,
    grid: &Grid,
    from: [i32; 3],
    start: [i32; 3],
    family: usize,
    reach: u8,
) -> Result<Option<u8>, Cell> {
    let r = i32::from(SEEK);
    let flag = |[x, _, z]: [i32; 3]| 1u128 << ((z - from[2] + r) * (2 * r + 1) + x - from[0] + r);
    let mut seen = flag(from) | flag(start);
    let mut queue = [start; MAX_VISIT];
    let (mut head, mut tail) = (0, 1);
    for d in 1..=reach {
        let end = tail;
        while head < end {
            let cell = queue[head];
            head += 1;
            require(grid, add(cell, [0, -1, 0]))?;
            if drops(rules, grid, cell, family) {
                return Ok(Some(d));
            }
            if d == reach {
                continue;
            }
            for side in SIDES {
                let n = add(cell, side);
                let bit = flag(n);
                if seen & bit != 0 {
                    continue;
                }
                seen |= bit;
                require(grid, n)?;
                if passes(rules, grid, n, family) {
                    queue[tail] = n;
                    tail += 1;
                }
            }
        }
        if head == tail {
            break;
        }
    }
    Ok(None)
}

/// Which of `SIDES` water resting at `cell` spreads to.
pub(super) fn sides(
    rules: &TickRules,
    grid: &Grid,
    cell: [i32; 3],
    family: usize,
    reach: u8,
) -> Result<[bool; 4], Cell> {
    let mut best = u8::MAX;
    let mut dist = [None; 4];
    for (i, side) in SIDES.into_iter().enumerate() {
        let at = add(cell, side);
        require(grid, at)?;
        if reach > 0 && passes(rules, grid, at, family) {
            dist[i] = distance(rules, grid, cell, at, family, reach.min(SEEK).min(best))?;
            if let Some(d) = dist[i] {
                best = best.min(d);
            }
        }
    }
    if best == u8::MAX {
        return Ok([true; 4]);
    }
    Ok(dist.map(|d| d == Some(best)))
}

#[cfg(test)]
mod tests {
    use super::super::Ticks;
    use super::*;
    use crate::registry::Registry;

    fn rules() -> TickRules {
        let reg = Registry::parse(&[
            r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":1}}"#.to_string(),
        ])
        .unwrap();
        let mut rules = TickRules::new(&reg).unwrap();
        rules.seek_drops = true;
        rules
    }

    /// A stone slab at y=2 over a floor at y=0, with a hole at `hole`.
    fn ledge(hole: [i32; 3]) -> Grid {
        let mut grid = Grid::new([32, 8, 32]);
        for x in 0..32 {
            for z in 0..32 {
                grid.set([x, 0, z], 1);
                if [x, 2, z] != hole {
                    grid.set([x, 2, z], 1);
                }
            }
        }
        grid
    }

    fn run(ticks: &mut Ticks, rules: &TickRules, grid: &mut Grid, steps: usize) {
        for _ in 0..steps {
            ticks.step(rules, grid, 7, &[], 0, 4096);
        }
    }

    #[test]
    fn water_runs_toward_a_nearby_drop_and_not_the_other_way() {
        let rules = rules();
        let mut grid = ledge([19, 2, 16]);
        let dry = grid.gather([0; 3], [32, 8, 32]);
        let mut ticks = Ticks::default();
        grid.set([16, 3, 16], 20);
        ticks.touch(&rules, &grid, [16, 3, 16], [16, 3, 16]);
        run(&mut ticks, &rules, &mut grid, 40);
        assert_eq!(grid.get([17, 3, 16]), 21);
        assert_eq!(grid.get([15, 3, 16]), 0, "no spread away from the drop");
        assert_eq!(grid.get([16, 3, 17]), 0);
        assert_ne!(grid.get([19, 2, 16]), 0, "it pours into the hole");
        assert_ne!(grid.get([19, 1, 16]), 0, "and lands below");
        assert_eq!(ticks.len(), 0, "the stream settles");

        grid.set([16, 3, 16], 0);
        ticks.touch(&rules, &grid, [16, 3, 16], [16, 3, 16]);
        run(&mut ticks, &rules, &mut grid, 200);
        assert_eq!(
            grid.gather([0; 3], [32, 8, 32]),
            dry,
            "the stream recedes once its source is gone"
        );
    }

    #[test]
    fn a_drop_past_reach_or_behind_a_wall_is_ignored() {
        let rules = rules();
        let mut far = ledge([22, 2, 16]);
        let mut ticks = Ticks::default();
        far.set([16, 3, 16], 20);
        ticks.touch(&rules, &far, [16, 3, 16], [16, 3, 16]);
        run(&mut ticks, &rules, &mut far, 40);
        assert_eq!(far.get([15, 3, 16]), 21, "spreads every way");
        assert_eq!(far.get([16, 3, 17]), 21);

        let mut walled = ledge([19, 2, 16]);
        walled.set([17, 3, 16], 1);
        walled.set([16, 3, 16], 20);
        assert_eq!(
            sides(&rules, &walled, [16, 3, 16], 0, SEEK).unwrap(),
            [true; 4],
            "the way around is past reach"
        );
    }

    #[test]
    fn the_search_is_the_same_every_run_and_ties_spread_both_ways() {
        let rules = rules();
        let mut grid = ledge([18, 2, 16]);
        grid.set([14, 2, 16], 0);
        assert_eq!(
            sides(&rules, &grid, [16, 3, 16], 0, SEEK).unwrap(),
            [true, true, false, false]
        );
        assert_eq!(
            sides(&rules, &grid, [16, 3, 16], 0, 0).unwrap(),
            [true; 4],
            "no reach looks nowhere"
        );
    }
}
