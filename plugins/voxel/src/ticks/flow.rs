//! Water moving between carved cells and the cells around them.
//!
//! Pockets joined through open subcell faces across cells form one body.
//! Its water rests in the body's lowest subcells, counted exactly, so
//! joined hollows share it like connected vessels. Where a body opens onto
//! an ordinary cell it trades with ordinary water: a source or a falling
//! column beside it fills it up to that water's surface, water above an
//! open top pours in, and water standing at an opening into air or flowing
//! water runs out one subcell per open face subcell each tick, feeding a
//! stream there. Flowing water carries no amount, so what runs out leaves
//! the count, and a stream a hollow feeds dries up once it is empty.

use super::{Cell, Stepped, TickRules, Ticks, add, require};
use crate::grid::{Block, Grid, Mask, Pool};
use crate::shape::Shape;
use crate::subcell::N;
use std::collections::{BTreeMap, BTreeSet};

/// Cells one body may span; a bigger one keeps its water where it is.
pub const MAX_BODY: usize = 256;

/// The six faces as (axis, high side).
const DIRS: [(usize, bool); 6] = [
    (0, true),
    (0, false),
    (1, true),
    (1, false),
    (2, true),
    (2, false),
];

fn toward(cell: [i32; 3], axis: usize, high: bool) -> [i32; 3] {
    let mut n = cell;
    n[axis] += if high { 1 } else { -1 };
    n
}

/// A cell's subcells on its face toward `high` along `axis`.
fn face(axis: usize, high: bool) -> Mask {
    Mask::layer(axis, if high { N - 1 } else { 0 })
}

/// A subcell's place in the whole world, in eighths.
fn global(cell: [i32; 3], sub: [usize; 3]) -> [i64; 3] {
    [0, 1, 2].map(|a| i64::from(cell[a]) * N as i64 + sub[a] as i64)
}

/// One pocket of one carved cell.
struct Node {
    cell: [i32; 3],
    pocket: Mask,
}

/// What lies past an opening onto an ordinary cell.
#[derive(Clone, Copy)]
enum Past {
    /// Air, something water replaces, or flowing water (of `family`):
    /// water leaving runs out into it.
    Open(Option<usize>),
    /// Water that stays put, a source or a falling column, standing to
    /// `surface` (world height in eighths). Below it water comes in, above
    /// it water goes out.
    Full { family: usize, surface: f32 },
}

struct Opening {
    node: usize,
    axis: usize,
    high: bool,
    /// The pocket's subcells on that face.
    subs: Mask,
    cell: [i32; 3],
    past: Past,
}

/// The free room of a carved cell in pieces, cached for one body walk.
fn pieces<'a>(
    cache: &'a mut BTreeMap<[i32; 3], Vec<Mask>>,
    grid: &Grid,
    cell: [i32; 3],
) -> &'a [Mask] {
    cache.entry(cell).or_insert_with(|| {
        grid.contents(cell)
            .map_or(Vec::new(), |c| c.free().pieces())
    })
}

/// A fluid's family when its water is kept as `pool`.
fn family_of(rules: &TickRules, pool: &Pool) -> Option<usize> {
    rules.base_of.get(&pool.family).copied()
}

/// When a carved cell should next tick on its own: when it holds water,
/// or ordinary water lies against it. Its rate is that fluid's.
pub(super) fn wakes(rules: &TickRules, grid: &Grid, cell: [i32; 3]) -> Option<u32> {
    if rules.fluid_of.is_empty() || grid.carved_cells() == 0 {
        return None;
    }
    let contents = grid.contents(cell)?;
    if let Some(pool) = contents.water {
        return family_of(rules, &pool).map(|f| rules.fluids[f].rate);
    }
    DIRS.iter()
        .filter_map(|&(axis, high)| {
            let next = toward(cell, axis, high);
            if require(grid, next).is_err() {
                return Some(1);
            }
            let &(family, _) = rules.fluid_of.get(&grid.get(next))?;
            Some(rules.fluids[family].rate)
        })
        .min()
}

/// Whether a carved cell next to `cell` (at `side`) holds water of
/// `family` against their shared face, so it feeds a stream in `cell`.
pub(super) fn feeds(
    rules: &TickRules,
    grid: &Grid,
    cell: [i32; 3],
    side: [i32; 3],
    family: usize,
) -> bool {
    if grid.carved_cells() == 0 {
        return false;
    }
    let from = add(cell, side);
    let Some(pool) = grid.contents(from).and_then(|c| c.water) else {
        return false;
    };
    let axis = (0..3).find(|&a| side[a] != 0).unwrap_or(1);
    // The neighbour's face toward `cell` is its low side when it sits on
    // the high side of it.
    family_of(rules, &pool) == Some(family) && pool.wet.overlaps(&face(axis, side[axis] < 0))
}

/// Walks the pockets joined to `start` through open subcell faces, or
/// `None` when they span more than `MAX_BODY` cells.
fn body(
    rules: &TickRules,
    grid: &Grid,
    start: [i32; 3],
    index: usize,
    cache: &mut BTreeMap<[i32; 3], Vec<Mask>>,
    seen: &mut BTreeSet<([i32; 3], usize)>,
) -> Result<Option<Vec<Node>>, Cell> {
    let mut nodes = Vec::new();
    let mut stack = vec![(start, index)];
    let mut cells = BTreeSet::new();
    seen.insert((start, index));
    while let Some((cell, i)) = stack.pop() {
        let pocket = pieces(cache, grid, cell)[i];
        cells.insert(cell);
        if cells.len() > MAX_BODY {
            return Ok(None);
        }
        nodes.push(Node { cell, pocket });
        for (axis, high) in DIRS {
            let side = pocket.and(face(axis, high));
            if side.is_empty() {
                continue;
            }
            let n = toward(cell, axis, high);
            require(grid, n)?;
            if grid.contents(n).is_none() {
                if axis != 1 && rules.fluid_of.contains_key(&grid.get(n)) {
                    require(grid, add(n, [0, 1, 0]))?;
                }
                continue;
            }
            let across = side.flipped(axis);
            for (j, piece) in pieces(cache, grid, n).iter().enumerate() {
                if piece.overlaps(&across) && seen.insert((n, j)) {
                    stack.push((n, j));
                }
            }
        }
    }
    // The same body whichever pocket it was found from.
    nodes.sort_by_key(|node| (node.cell, node.pocket.cells().next()));
    Ok(Some(nodes))
}

impl Ticks {
    /// A carved cell's tick: settles every body of pockets it is part of,
    /// along with the other cells of those bodies due this step.
    pub(super) fn pockets(
        &mut self,
        rules: &TickRules,
        grid: &mut Grid,
        cell: [i32; 3],
        deadline: u64,
        set: &mut impl FnMut(&mut Ticks, &mut Grid, [i32; 3], Block, &mut Stepped),
        out: &mut Stepped,
    ) {
        let mut cache = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut work = vec![(cell, deadline)];
        while let Some((at, due_at)) = work.pop() {
            for i in 0..pieces(&mut cache, grid, at).len() {
                if seen.contains(&(at, i)) {
                    continue;
                }
                let nodes = match body(rules, grid, at, i, &mut cache, &mut seen) {
                    Err(page) => {
                        self.queue.park((due_at, at), page);
                        break;
                    }
                    Ok(None) => continue,
                    Ok(Some(nodes)) => nodes,
                };
                let cells: BTreeSet<[i32; 3]> = nodes.iter().map(|n| n.cell).collect();
                // Its other cells due now are handled here, once, so a body
                // moves the same however many of its cells were queued.
                for &other in &cells {
                    if other != at
                        && let Some(&due) = self.queue.due.get(&other)
                        && due <= self.now
                    {
                        self.queue.remove(other);
                        work.push((other, due));
                    }
                }
                if let Some(rate) = self.settle_body(rules, grid, &nodes, set, out) {
                    for &c in &cells {
                        self.schedule(c, rate);
                    }
                }
            }
        }
    }

    /// Lays one body's water out again and trades with the ordinary cells
    /// it opens onto. Answers the rate to come back at while it is moving.
    fn settle_body(
        &mut self,
        rules: &TickRules,
        grid: &mut Grid,
        nodes: &[Node],
        set: &mut impl FnMut(&mut Ticks, &mut Grid, [i32; 3], Block, &mut Stepped),
        out: &mut Stepped,
    ) -> Option<u32> {
        // One fluid per body; two meeting stay apart.
        let mut kept: Option<Block> = None;
        for node in nodes {
            if let Some(pool) = grid.contents(node.cell).and_then(|c| c.water) {
                if kept.is_some_and(|f| f != pool.family) {
                    return None;
                }
                kept = Some(pool.family);
            }
        }
        let mut family = match kept {
            Some(block) => Some(*rules.base_of.get(&block)?),
            None => None,
        };
        let wet_now: Vec<Mask> = nodes
            .iter()
            .map(|n| {
                grid.contents(n.cell)
                    .and_then(|c| c.water)
                    .map_or(Mask::EMPTY, |p| p.wet.and(n.pocket))
            })
            .collect();
        let total: u32 = wet_now.iter().map(Mask::count).sum();

        // Every subcell of the body, lowest first across the whole world.
        let mut order: Vec<([i64; 3], usize, [usize; 3])> = Vec::new();
        for (k, node) in nodes.iter().enumerate() {
            for sub in node.pocket.cells() {
                let [x, y, z] = global(node.cell, sub);
                order.push(([y, z, x], k, sub));
            }
        }
        order.sort_unstable();
        let lay = |count: usize| {
            let mut wet = vec![Mask::EMPTY; nodes.len()];
            for &(_, k, [x, y, z]) in &order[..count.min(order.len())] {
                wet[k].insert(x, y, z);
            }
            wet
        };
        let settled = lay(total as usize);
        let top = order[..total as usize].last().map(|e| e.0[0]);

        let mut openings = Vec::new();
        for (k, node) in nodes.iter().enumerate() {
            for (axis, high) in DIRS {
                let subs = node.pocket.and(face(axis, high));
                let n = toward(node.cell, axis, high);
                if subs.is_empty() || !grid.contains(n) || grid.contents(n).is_some() {
                    continue;
                }
                let block = grid.get(n);
                let past = match rules.fluid_of.get(&block) {
                    Some(&(f, level)) => {
                        let above = axis != 1
                            && rules
                                .fluid_of
                                .get(&grid.get(add(n, [0, 1, 0])))
                                .is_some_and(|&(g, _)| g == f);
                        if axis == 1 && !high {
                            // Water under it takes what falls.
                            Past::Open(Some(f))
                        } else if axis == 1 {
                            // Any of the fluid over an open top pours in.
                            Past::Full {
                                family: f,
                                surface: f32::INFINITY,
                            }
                        } else if level == 0 || above {
                            let last = rules.fluids[f].levels.len() - 1;
                            let height = if above {
                                1.0
                            } else {
                                (last + 1 - usize::from(level)) as f32 / (last + 2) as f32
                            };
                            Past::Full {
                                family: f,
                                surface: (n[1] as f32 + height) * N as f32,
                            }
                        } else {
                            Past::Open(Some(f))
                        }
                    }
                    None if rules.replaceable(block) => Past::Open(None),
                    None => continue,
                };
                openings.push(Opening {
                    node: k,
                    axis,
                    high,
                    subs,
                    cell: n,
                    past,
                });
            }
        }

        // A dry body takes the fluid of the water filling it, if only one.
        if family.is_none() {
            let supplies: BTreeSet<usize> = openings
                .iter()
                .filter_map(|o| match o.past {
                    Past::Full { family, .. } => Some(family),
                    Past::Open(_) => None,
                })
                .collect();
            if supplies.len() == 1 {
                family = supplies.first().copied();
            }
        }

        // Subcells of the body below a height: how much it holds when its
        // water stands that high.
        let below =
            |surface: f32| order.partition_point(|e| (e.0[0] as f32 + 0.5) < surface) as u32;
        let mut gained = 0u32;
        let mut gain_cap = 0u32;
        let mut lost = 0u32;
        let mut loss_cap = 0u32;
        let mut drained = 0u32;
        let mut drain_cap = 0u32;
        let mut outlets = Vec::new();
        for opening in &openings {
            let node = &nodes[opening.node];
            let wet = settled[opening.node];
            let is_wet = |sub: [usize; 3]| wet.get(sub[0], sub[1], sub[2]);
            // The top layer lies level, so all of it reaches an opening,
            // however little of it is laid there.
            let reaches = |sub: [usize; 3]| top.is_some_and(|t| global(node.cell, sub)[1] <= t);
            // Out of the top only past the brim: some of the body's water
            // stands higher than this face.
            let pours = opening.axis == 1 && opening.high;
            let brim = global(node.cell, [0, N - 1, 0])[1];
            let over = pours && top.is_some_and(|t| t > brim);
            let past = match opening.past {
                Past::Full { family: f, .. } if over => Past::Open(Some(f)),
                past => past,
            };
            match past {
                Past::Open(f) => {
                    if f.is_some() && f != family {
                        continue;
                    }
                    if pours && !over {
                        continue;
                    }
                    let out_here = opening.subs.cells().filter(|&s| reaches(s)).count() as u32;
                    if out_here > 0 {
                        // Never below the opening's lowest edge.
                        let edge = if pours {
                            brim + 1
                        } else {
                            opening
                                .subs
                                .cells()
                                .map(|s| global(node.cell, s)[1])
                                .min()
                                .unwrap_or(0)
                        };
                        drained += out_here;
                        drain_cap = drain_cap.max(total.saturating_sub(below(edge as f32)));
                        outlets.push(opening.cell);
                    }
                }
                Past::Full { family: f, surface } => {
                    if Some(f) != family {
                        continue;
                    }
                    // The body levels with that water through the opening,
                    // as fast as the opening lets it.
                    let level = below(surface);
                    if total < level {
                        // Water over the top lands on the brim, so it gets
                        // in only where the brim isn't full yet.
                        let under = opening
                            .subs
                            .cells()
                            .filter(|&s| {
                                (global(node.cell, s)[1] as f32 + 0.5) < surface
                                    && !(pours && is_wet(s))
                            })
                            .count() as u32;
                        if under > 0 {
                            gained += under;
                            gain_cap = gain_cap.max(level - total);
                        }
                    } else if total > level {
                        let wet_here = opening.subs.cells().filter(|&s| reaches(s)).count() as u32;
                        if wet_here > 0 {
                            lost += wet_here;
                            loss_cap = loss_cap.max(total - level);
                        }
                    }
                }
            }
        }
        let gained = gained.min(gain_cap);
        let lost = lost.min(loss_cap) + drained.min(drain_cap);
        let capacity = order.len() as u32;
        let new_total = (total + gained).saturating_sub(lost).min(capacity);
        let laid = lay(new_total as usize);
        let fluid = family.map(|f| rules.fluids[f].base);
        let mut changed = false;
        let cells: BTreeSet<[i32; 3]> = nodes.iter().map(|n| n.cell).collect();
        for &cell in &cells {
            let Some(contents) = grid.contents(cell) else {
                continue;
            };
            let mut wet = contents.water.map_or(Mask::EMPTY, |p| p.wet);
            for (k, node) in nodes.iter().enumerate() {
                if node.cell == cell {
                    wet = wet.without(node.pocket).or(laid[k]);
                }
            }
            let pool = match (wet.is_empty(), contents.water.map(|p| p.family).or(fluid)) {
                (false, Some(family)) => Some(Pool { family, wet }),
                _ => None,
            };
            if pool != contents.water {
                let before = (grid.get(cell), Shape::Carved);
                grid.set_water(cell, pool);
                out.cells.push(cell);
                out.before.push(before);
                changed = true;
            }
        }

        // Streams start where water runs out into an empty cell.
        let family = family?;
        let level1 = rules.fluids[family].levels[1.min(rules.fluids[family].levels.len() - 1)];
        for cell in outlets {
            let fluid = &rules.fluids[family];
            self.spouts
                .insert(cell, (fluid.base, self.now + u64::from(fluid.rate)));
            if !rules.fluid_of.contains_key(&grid.get(cell)) {
                set(self, grid, cell, level1, out);
            }
            // Looks again once the spout stops, to dry up.
            self.schedule(cell, rules.fluids[family].rate + 1);
        }
        (changed || lost > 0 || gained > 0).then_some(rules.fluids[family].rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Registry;

    const STONE: Block = 1;
    const WATER: Block = 20;

    fn rules() -> TickRules {
        let reg = Registry::parse(&[
            r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":1}}"#.to_string(),
        ])
        .unwrap();
        TickRules::new(&reg).unwrap()
    }

    fn solid(grid: &mut Grid, lo: [i32; 3], hi: [i32; 3]) {
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    grid.set([x, y, z], STONE);
                }
            }
        }
    }

    fn volume(grid: &Grid, cells: &[[i32; 3]]) -> u32 {
        cells
            .iter()
            .map(|c| grid.contents(*c).map_or(0, |c| c.volume()))
            .sum()
    }

    fn run(ticks: &mut Ticks, rules: &TickRules, grid: &mut Grid, steps: usize, budget: usize) {
        for _ in 0..steps {
            ticks.step(rules, grid, 7, &[], 0, budget);
        }
    }

    fn wake(ticks: &mut Ticks, rules: &TickRules, grid: &Grid) {
        ticks.touch(rules, grid, [0, 0, 0], [15, 15, 15]);
    }

    /// Two carved cells side by side in a stone box, a dam between them.
    fn dammed() -> (Grid, [i32; 3], [i32; 3]) {
        let mut grid = Grid::new([16, 16, 16]);
        solid(&mut grid, [3, 1, 3], [6, 3, 5]);
        let (a, b) = ([4, 2, 4], [5, 2, 4]);
        grid.carve(a, Mask::block([1, 1, 1], [7, 5, 7]), None)
            .unwrap();
        // A sealed pocket of its own above, two rows of host between.
        grid.carve(a, Mask::block([1, 6, 1], [3, 7, 3]), None)
            .unwrap();
        grid.carve(b, Mask::block([0, 1, 1], [7, 5, 7]), None)
            .unwrap();
        grid.pour(a, [2, 1, 2], WATER, 100, None).unwrap();
        grid.pour(a, [1, 6, 1], WATER, 4, None).unwrap();
        (grid, a, b)
    }

    #[test]
    fn joined_hollows_share_their_water_without_losing_any() {
        let rules = rules();
        let mut layouts = Vec::new();
        for budget in [1, 4096] {
            let (mut grid, a, b) = dammed();
            let mut ticks = Ticks::default();
            wake(&mut ticks, &rules, &grid);
            run(&mut ticks, &rules, &mut grid, 20, budget);
            assert_eq!(volume(&grid, &[b]), 0, "the dam holds");
            assert_eq!(volume(&grid, &[a]), 104);

            // Open the dam: the last layer of the first cell.
            grid.carve(a, Mask::block([7, 1, 1], [8, 5, 7]), None)
                .unwrap();
            ticks.touch(&rules, &grid, a, a);
            run(&mut ticks, &rules, &mut grid, 20, budget);
            assert_eq!(volume(&grid, &[a, b]), 104, "every subcell kept");
            let bottom = |cell: [i32; 3], x0: usize| {
                let wet = grid.contents(cell).unwrap().water.unwrap().wet;
                (x0..x0 + 7).all(|x| (1..7).all(|z| wet.get(x, 1, z)))
            };
            assert!(bottom(a, 1) && bottom(b, 0), "the floor of both is wet");
            assert!(volume(&grid, &[b]) >= 42);
            let sealed = grid.contents(a).unwrap().water.unwrap().wet;
            assert_eq!(sealed.and(Mask::block([0, 6, 0], [8, 8, 8])).count(), 4);
            assert_eq!(ticks.len(), 0, "it settles");
            layouts.push([a, b].map(|c| grid.contents(c).unwrap().water));
        }
        assert_eq!(layouts[0], layouts[1], "the tick budget changes nothing");
    }

    #[test]
    fn water_runs_out_of_an_open_hollow_as_a_stream_that_dries_up() {
        let rules = rules();
        let mut grid = Grid::new([16, 4, 16]);
        solid(&mut grid, [0, 0, 0], [15, 0, 15]);
        let c = [8, 1, 8];
        grid.set(c, STONE);
        // Open on its low x side only, along the bottom.
        grid.carve(c, Mask::block([0, 0, 2], [6, 4, 6]), None)
            .unwrap();
        grid.pour(c, [2, 0, 3], WATER, 48, None).unwrap();
        let mut ticks = Ticks::default();
        wake(&mut ticks, &rules, &grid);
        run(&mut ticks, &rules, &mut grid, 1, 4096);
        let after = volume(&grid, &[c]);
        assert!(after < 48, "water left through the opening");
        assert_eq!(grid.get([7, 1, 8]), 21, "a stream starts beside it");
        let mut last = after;
        for _ in 0..40 {
            run(&mut ticks, &rules, &mut grid, 1, 4096);
            let now = volume(&grid, &[c]);
            assert!(now <= last, "nothing flows back in");
            last = now;
        }
        assert_eq!(last, 0, "it empties");
        run(&mut ticks, &rules, &mut grid, 100, 4096);
        assert!(
            (0..16).all(|x| (0..16).all(|z| grid.get([x, 1, z]) == 0 || [x, 1, z] == c)),
            "the stream dries up with nothing feeding it"
        );
        assert_eq!(ticks.len(), 0);
    }

    #[test]
    fn a_source_beside_fills_a_hollow_to_its_surface() {
        let rules = rules();
        let mut grid = Grid::new([16, 8, 16]);
        solid(&mut grid, [6, 0, 6], [10, 4, 10]);
        let d = [8, 2, 8];
        grid.set([7, 2, 8], WATER);
        grid.carve(d, Mask::block([0, 0, 1], [7, 8, 7]), None)
            .unwrap();
        let mut ticks = Ticks::default();
        wake(&mut ticks, &rules, &grid);
        run(&mut ticks, &rules, &mut grid, 40, 4096);
        let wet = grid.contents(d).unwrap().water.unwrap().wet;
        // A source stands 8/9 of its cell high: rows 0 to 6.
        assert_eq!(wet, Mask::block([0, 0, 1], [7, 7, 7]));
        assert_eq!(grid.get([7, 2, 8]), WATER, "the source stays");
        assert_eq!(ticks.len(), 0, "and it settles");
    }

    #[test]
    fn water_falling_onto_an_open_top_fills_the_hollow() {
        let rules = rules();
        let mut grid = Grid::new([16, 8, 16]);
        solid(&mut grid, [6, 0, 6], [10, 1, 10]);
        let e = [8, 1, 8];
        let room = Mask::block([2, 0, 2], [6, 8, 6]);
        grid.carve(e, room, None).unwrap();
        grid.set([8, 4, 8], WATER);
        let mut ticks = Ticks::default();
        wake(&mut ticks, &rules, &grid);
        run(&mut ticks, &rules, &mut grid, 60, 4096);
        assert_eq!(grid.contents(e).unwrap().water.unwrap().wet, room);
    }

    #[test]
    fn a_body_overflows_at_its_lowest_open_brim_and_no_further() {
        let rules = rules();
        let mut grid = Grid::new([16, 8, 16]);
        solid(&mut grid, [3, 0, 3], [6, 3, 5]);
        let (low, side, high) = ([4, 1, 4], [5, 1, 4], [5, 2, 4]);
        // Open over the low arm only.
        grid.set([4, 2, 4], 0);
        grid.carve(low, Mask::block([1, 0, 1], [8, 8, 7]), None)
            .unwrap();
        grid.carve(side, Mask::block([0, 0, 1], [7, 8, 7]), None)
            .unwrap();
        grid.carve(high, Mask::block([1, 0, 1], [7, 6, 7]), None)
            .unwrap();
        grid.pour(low, [2, 0, 2], WATER, 336, None).unwrap();
        grid.pour(side, [2, 0, 2], WATER, 336, None).unwrap();
        grid.pour(high, [2, 0, 2], WATER, 216, None).unwrap();
        let mut ticks = Ticks::default();
        wake(&mut ticks, &rules, &grid);
        run(&mut ticks, &rules, &mut grid, 2, 4096);
        assert_eq!(grid.get([4, 2, 4]), 21, "it spills over the brim");
        run(&mut ticks, &rules, &mut grid, 60, 4096);
        assert_eq!(volume(&grid, &[low, side]), 672, "full to the brim");
        assert_eq!(volume(&grid, &[high]), 0, "the rest ran out");
        assert_eq!(grid.get([4, 2, 4]), 0, "and the spill dried up");
        assert_eq!(ticks.len(), 0);
    }

    #[test]
    fn two_fluids_in_one_body_stay_apart() {
        let reg = Registry::parse(&[
            r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":1}}"#.to_string(),
            r#"{"name":"lava","id":40,"layer":"translucent","fluid":{"rate":1}}"#.to_string(),
        ])
        .unwrap();
        let rules = TickRules::new(&reg).unwrap();
        let (mut grid, a, b) = dammed();
        grid.pour(b, [2, 1, 2], 40, 10, None).unwrap();
        grid.carve(a, Mask::block([7, 1, 1], [8, 5, 7]), None)
            .unwrap();
        let mut ticks = Ticks::default();
        wake(&mut ticks, &rules, &grid);
        run(&mut ticks, &rules, &mut grid, 10, 4096);
        assert_eq!(volume(&grid, &[a]), 104);
        assert_eq!(volume(&grid, &[b]), 10);
    }

    #[test]
    fn a_pick_survives_water_moving() {
        let (mut grid, a, _) = dammed();
        let revision = grid.contents(a).unwrap().revision;
        grid.carve(a, Mask::block([7, 1, 1], [8, 5, 7]), None)
            .unwrap();
        let revision_after = grid.contents(a).unwrap().revision;
        assert_ne!(revision, revision_after);
        let rules = rules();
        let mut ticks = Ticks::default();
        wake(&mut ticks, &rules, &grid);
        run(&mut ticks, &rules, &mut grid, 5, 4096);
        assert_eq!(grid.contents(a).unwrap().revision, revision_after);
    }
}
