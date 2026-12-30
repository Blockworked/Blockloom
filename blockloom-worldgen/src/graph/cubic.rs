//! Cubic pages: one signed 32-cell cube of a worldgen graph, generated without
//! the columns above or below it, so a deep cave costs what a surface page does.
//!
//! The biome plan is read once per XZ; density is sampled only through the
//! cube plus the reach its depth providers and props need. Props stand on
//! every floor (a solid cell under air), not just a column's highest one.

use super::bounds::Proof;
use super::{Cache, Chest, Graph, Here, M, P, Plan, PropRule, hash, name_seed, unit};
use crate::{Matter, SIDE};

/// The farthest a page may read past its own cells, in cells.
pub const MAX_REACH: i32 = 1024;
/// The farthest a prop may reach above or below its anchor in a cubic world.
pub const MAX_PROP_HEIGHT: i32 = 64;

/// Stretches of a column this short are read cell by cell.
const PROVEN: i32 = 10;

/// How far past a page its material providers read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reach {
    /// Deepest floor stack: the sum of one depth provider's layers.
    pub floor: i32,
    /// Largest `min_space` a floor stack asks for.
    pub space: i32,
    /// Deepest ceiling stack.
    pub ceiling: i32,
}

impl Reach {
    /// Cells read above a page.
    pub fn above(&self) -> i32 {
        if self.floor == 0 {
            0
        } else {
            self.floor + (self.space - 1).max(0)
        }
    }

    /// Cells read below a page.
    pub fn below(&self) -> i32 {
        self.ceiling
    }
}

/// One generated cube.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Signed page coordinates: page -1 covers cells -32 to -1.
    pub page: [i32; 3],
    /// Laid out like a grid section, `(z * 32 + y) * 32 + x`.
    pub blocks: Vec<Matter>,
    /// Terrain density samples taken, the cube's own included.
    pub samples: u64,
    /// Chests that structures placed in this page, each with its owner.
    pub chests: Vec<Chest>,
}

impl Page {
    /// The first cell this page covers.
    pub fn origin(&self) -> [i32; 3] {
        self.page.map(|p| p * SIDE)
    }

    /// A cell by its offset inside the page.
    pub fn local(&self, [x, y, z]: [i32; 3]) -> Matter {
        self.blocks[index(x, y, z)]
    }

    /// A cell by world coordinates, or `None` outside this page.
    pub fn get(&self, cell: [i32; 3]) -> Option<Matter> {
        let o = self.origin();
        let l = [0, 1, 2].map(|a| i64::from(cell[a]) - i64::from(o[a]));
        l.iter()
            .all(|c| (0..i64::from(SIDE)).contains(c))
            .then(|| self.local(l.map(|c| c as i32)))
    }
}

fn index(x: i32, y: i32, z: i32) -> usize {
    ((z * SIDE + y) * SIDE + x) as usize
}

/// What a page reads past its own cells.
#[derive(Debug, Clone, Copy)]
pub(super) struct Bounds {
    pub reach: Reach,
    /// Lowest and highest cell any prop writes, relative to its anchor.
    pub props: (i32, i32),
    /// Extra cells searched for anchors in every direction (tests only).
    pub pad: i32,
    pub with_props: bool,
}

/// Cells being filled: a page, or a box read every `stride` cells across.
pub struct Canvas {
    lo: [i32; 3],
    /// Samples on each axis.
    n: [i32; 3],
    stride: i32,
    pub blocks: Vec<Matter>,
    /// Cells a structure wrote, air included.
    claimed: Vec<bool>,
}

impl Canvas {
    pub fn new(lo: [i32; 3], n: [i32; 3], stride: i32) -> Canvas {
        let cells = n.iter().map(|n| *n as usize).product();
        Canvas {
            lo,
            n,
            stride,
            blocks: vec![0; cells],
            claimed: vec![false; cells],
        }
    }

    /// The lowest and highest cell it samples.
    pub fn bounds(&self) -> ([i32; 3], [i32; 3]) {
        let step = [self.stride, 1, self.stride];
        (
            self.lo,
            [0, 1, 2].map(|a| self.lo[a] + (self.n[a] - 1) * step[a]),
        )
    }

    fn index(&self, x: i32, y: i32, z: i32) -> usize {
        ((z * self.n[1] + y) * self.n[0] + x) as usize
    }

    /// Where a cell is kept, if it is sampled.
    fn at(&self, cell: [i32; 3]) -> Option<usize> {
        let [mut x, y, mut z] = [0, 1, 2].map(|a| cell[a].wrapping_sub(self.lo[a]));
        if self.stride > 1 {
            if x % self.stride != 0 || z % self.stride != 0 {
                return None;
            }
            x /= self.stride;
            z /= self.stride;
        }
        ((0..self.n[0]).contains(&x) && (0..self.n[1]).contains(&y) && (0..self.n[2]).contains(&z))
            .then(|| self.index(x, y, z))
    }

    /// Each plane at a fixed z, with rows of x from the bottom up.
    pub fn planes(&self) -> impl Iterator<Item = std::slice::ChunksExact<'_, Matter>> {
        let [nx, ny, _] = self.n.map(|n| n as usize);
        self.blocks
            .chunks_exact(nx * ny)
            .map(move |cells| cells.chunks_exact(nx))
    }

    /// Runs `write` for every sampled cell of the box `lo..=hi`.
    pub fn each(
        &mut self,
        lo: [i64; 3],
        hi: [i64; 3],
        mut write: impl FnMut(&mut Canvas, [i32; 3]),
    ) {
        let (first, last) = self.bounds();
        let step = [self.stride, 1, self.stride];
        let from = [0, 1, 2].map(|a| {
            let o = i64::from(first[a]);
            let past = (lo[a].max(o) - o) as i32;
            first[a] + (past + step[a] - 1) / step[a] * step[a]
        });
        let to = [0, 1, 2].map(|a| hi[a].min(i64::from(last[a])));
        for x in (i64::from(from[0])..=to[0]).step_by(step[0] as usize) {
            for z in (i64::from(from[2])..=to[2]).step_by(step[2] as usize) {
                for y in i64::from(from[1])..=to[1] {
                    write(self, [x as i32, y as i32, z as i32]);
                }
            }
        }
    }

    /// Writes a structure's cell unless another has it, or it would replace
    /// terrain that must stay.
    pub fn claim(&mut self, cell: [i32; 3], block: Matter, replace: bool) -> bool {
        let Some(i) = self.at(cell) else {
            return false;
        };
        if self.claimed[i] || (!replace && self.blocks[i] != 0) {
            return false;
        }
        self.blocks[i] = block;
        self.claimed[i] = true;
        true
    }

    /// Writes a prop's cell into open air.
    fn grow(&mut self, cell: [i32; 3], block: Matter) {
        if let Some(i) = self.at(cell)
            && self.blocks[i] == 0
            && !self.claimed[i]
        {
            self.blocks[i] = block;
        }
    }
}

/// One column's terrain over a window of cells.
pub(super) struct Strip {
    from: i32,
    below: i32,
    /// Each domain's centre biome and biome weights.
    plan: super::Plan,
    owner: Vec<Option<usize>>,
    blocks: Vec<Matter>,
}

impl Strip {
    pub(super) fn plan(&self) -> &super::Plan {
        &self.plan
    }

    /// The domain that owns the cell, if it is solid.
    pub(super) fn owner(&self, y: i32) -> Option<usize> {
        self.owner[(y - self.from + self.below) as usize]
    }

    pub(super) fn block(&self, y: i32) -> Matter {
        self.blocks[(y - self.from) as usize]
    }
}

impl Graph {
    /// How far past a page this graph's material providers read.
    pub fn reach(&self) -> Reach {
        let mut r = Reach::default();
        for m in &self.m {
            if let M::Depth {
                layers,
                min_space,
                ceiling,
            } = m
            {
                let total = layers.iter().map(|(t, _)| i64::from(*t)).sum::<i64>();
                let total = total.min(i64::from(i32::MAX / 4)) as i32;
                if *ceiling {
                    r.ceiling = r.ceiling.max(total);
                } else {
                    r.floor = r.floor.max(total);
                    r.space = r.space.max((*min_space).max(0));
                }
            }
        }
        r
    }

    /// Lowest and highest cell a prop may write, relative to its anchor.
    fn prop_span(&self, id: usize) -> (i64, i64) {
        let w = |v: i32| i64::from(v);
        match &self.p[id] {
            P::Cuboid(lo, hi, _) => (w(lo[1]), w(hi[1])),
            P::Sphere(r, offset, _) => {
                let r = r.ceil().min(f64::from(i32::MAX)) as i64;
                (w(offset[1]) - r, w(offset[1]) + r)
            }
            P::Tree { height, .. } => ((w(height.0) - 2).min(0), (w(height.1) + 1).max(0)),
            P::Prefab(pick) => {
                let (lo, hi) = pick.bounds();
                (w(lo[1]), w(hi[1]))
            }
            P::Column(_, height) => (0, (w(height.1) - 1).max(0)),
            P::Object(_) => (0, 0),
            P::Weighted(entries) => entries
                .iter()
                .map(|(_, p)| self.prop_span(*p))
                .fold((0, 0), |a, b| (a.0.min(b.0), a.1.max(b.1))),
        }
    }

    /// Lowest and highest cell any of this graph's props writes.
    pub(super) fn props_span(&self) -> (i64, i64) {
        self.biomes
            .iter()
            .flat_map(|b| &b.props)
            .map(|r| self.prop_span(r.prop))
            .fold((0, 0), |a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// One signed 32-cell page, props included.
    pub fn page(&self, seed: u32, page: [i32; 3]) -> Result<Page, String> {
        self.page_with(seed, page, self.page_bounds()?)
    }

    pub(super) fn page_bounds(&self) -> Result<Bounds, String> {
        let reach = self.reach();
        let far = reach.above().max(reach.below());
        if far > MAX_REACH {
            return Err(format!(
                "depth layers read {far} cells past a page: keep a depth provider's layers and min_space within {MAX_REACH} cells"
            ));
        }
        let (lo, hi) = self.props_span();
        let tall = (-lo).max(hi);
        if tall > i64::from(MAX_PROP_HEIGHT) {
            return Err(format!(
                "a prop reaches {tall} cells up or down: keep props within {MAX_PROP_HEIGHT} cells of their anchor"
            ));
        }
        Ok(Bounds {
            reach,
            props: (lo as i32, hi as i32),
            pad: 0,
            with_props: true,
        })
    }

    /// One bit per height where a square of columns holds any generated block.
    pub fn occupied_heights(&self, seed: u32, origin: [i32; 3], width: i32) -> u32 {
        const { assert!(SIDE == u32::BITS as i32) };
        let Ok(bounds) = self.page_bounds() else {
            return u32::MAX;
        };
        let mut canvas = Canvas::new(origin, [width, SIDE, width], 1);
        self.fill(seed, &mut canvas, bounds, &mut 0);
        let mut mask = 0;
        for plane in canvas.planes() {
            for (y, row) in plane.enumerate() {
                if row.iter().any(|id| *id != 0) {
                    mask |= 1 << y;
                }
            }
        }
        mask
    }

    /// `page` with explicit bounds, so tests can pad or starve them.
    pub(super) fn page_with(&self, seed: u32, page: [i32; 3], b: Bounds) -> Result<Page, String> {
        let reach = b.reach;
        let origin = page.map(|p| i64::from(p) * i64::from(SIDE));
        // Room for the page, its props' anchors and their reads.
        let margin = i64::from(SIDE + MAX_PROP_HEIGHT + b.pad.abs() + 2)
            + i64::from(reach.above().max(reach.below()));
        let fits = |v: i64| (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&v);
        if !origin.iter().all(|o| fits(o - margin) && fits(o + margin)) {
            return Err(format!(
                "page {page:?} is outside the world: keep cells within the 32-bit range"
            ));
        }
        let [ox, oy, oz] = origin.map(|o| o as i32);
        let mut samples = 0u64;
        let mut canvas = Canvas::new([ox, oy, oz], [SIDE; 3], 1);
        let chests = self.fill(seed, &mut canvas, b, &mut samples);
        if let Some(inspection) = &self.inspection {
            inspection.lock().unwrap().generated(samples);
        }
        Ok(Page {
            page,
            blocks: canvas.blocks,
            samples,
            chests,
        })
    }

    /// Terrain, then structures over it, then props around both. Returns the
    /// chests the structures placed.
    pub(super) fn fill(
        &self,
        seed: u32,
        canvas: &mut Canvas,
        b: Bounds,
        samples: &mut u64,
    ) -> Vec<Chest> {
        let ([ox, oy, oz], [nx, ny, nz], s) = (canvas.lo, canvas.n, canvas.stride);
        for lz in 0..nz {
            for lx in 0..nx {
                let strip = self.strip(ox + lx * s, oz + lz * s, oy, oy + ny, b.reach, samples);
                for ly in 0..ny {
                    let i = canvas.index(lx, ly, lz);
                    canvas.blocks[i] = strip.block(oy + ly);
                }
            }
        }
        // Props keep out of the cells structures claim.
        let chests = if self.structures.is_empty() {
            Vec::new()
        } else {
            self.stamp_structures(canvas)
        };
        if b.with_props {
            self.grow_props(seed, canvas, b, samples);
        }
        chests
    }

    /// Terrain for cells `from..to` of one column, with solidity one cell
    /// past each end at least.
    pub(super) fn strip(
        &self,
        x: i32,
        z: i32,
        from: i32,
        to: i32,
        reach: Reach,
        samples: &mut u64,
    ) -> Strip {
        let below = reach.below().max(1);
        let above = reach.above().max(1);
        let mut cache = Cache::new(self.d.len());
        let plan = self.plan_in(x, z, &mut cache);
        let near = self.near(x, z);
        let first = from - below;
        let n = (to + above - first) as usize;
        let (mut owner, mut wet) = (vec![None; n], vec![None; n]);
        // Cells no material can fill.
        let mut bare = vec![false; n];
        // Child stretches only need the domains their parent couldn't rule out.
        let mut open = vec![(first, to + above, 0)];
        while let Some((a, b, domain)) = open.pop() {
            let cells = (a - first) as usize..(b - first) as usize;
            match self.prove(
                &plan,
                &near,
                [x, z].map(f64::from),
                [a, b],
                &mut cache,
                domain,
            ) {
                Proof::Air { bare: true } => bare[cells].fill(true),
                Proof::Air { .. } => {}
                Proof::Solid(d) => owner[cells].fill(Some(d)),
                Proof::SampleFrom(d) if b - a > PROVEN => {
                    let mid = a + (b - a) / 2;
                    open.extend([(a, mid, d), (mid, b, d)]);
                }
                Proof::SampleFrom(d) => {
                    for (y, i) in (a..b).zip(cells) {
                        let p = [f64::from(x), f64::from(y), f64::from(z)];
                        (owner[i], wet[i]) = self.owner_from(&plan, &near, p, &mut cache, d);
                    }
                }
            }
        }
        *samples += n as u64;
        let blocks = (from..to)
            .map(|y| {
                let i = (y - from + below) as usize;
                if bare[i] {
                    return 0;
                }
                let here = classify(&owner, i, reach, [x, y, z]);
                // Air takes the lowest domain's materials, such as its sea.
                let o = owner[i].unwrap_or(plan.len() - 1);
                let material =
                    self.biomes[self.cell_biome(o, plan[o].0, here.p, &mut cache)].material;
                wet[i].unwrap_or_else(|| self.material(material, &here, &mut cache).unwrap_or(0))
            })
            .collect();
        Strip {
            from,
            below,
            plan,
            owner,
            blocks,
        }
    }

    /// Props from every anchor that can reach the canvas, written into air.
    /// Rules go in order, anchors sorted, floors top down: first write wins.
    fn grow_props(&self, seed: u32, canvas: &mut Canvas, b: Bounds, samples: &mut u64) {
        let rules = self.prop_rules(seed);
        if rules.is_empty() {
            return;
        }
        let (lo, hi) = (b.props.0 - b.pad, b.props.1 + b.pad);
        // Anchors sit one above a floor; floors between these heights can reach.
        let (first, last) = canvas.bounds();
        let (floor_lo, floor_hi) = (first[1] - hi.max(0) - 1, last[1] + 1 - lo.min(0));
        let mut strips = std::collections::BTreeMap::new();
        // The biomes a column could have, which rule most props out.
        let mut may = std::collections::BTreeMap::new();
        let mut write = |cell: [i32; 3], block: Matter| canvas.grow(cell, block);
        let props_seed = name_seed(seed, "props");
        for (rolls, rule) in rules {
            let e = rule.extent + b.pad;
            for [ax, az] in rule.anchors(
                self,
                rolls.seed,
                [first[0] - e, first[2] - e],
                [last[0] + e, last[2] + e],
            ) {
                if !may
                    .entry([ax, az])
                    .or_insert_with(|| {
                        self.plan(ax, az)
                            .iter()
                            .enumerate()
                            .flat_map(|(d, (_, weights))| {
                                let over = self.domains[d].overlays.iter().map(|o| o.biome);
                                weights.iter().map(|(b, _)| *b).chain(over)
                            })
                            .collect::<Vec<_>>()
                    })
                    .iter()
                    .any(|b| self.biomes[*b].props.iter().any(|r| std::ptr::eq(r, rule)))
                {
                    continue;
                }
                let strip = strips
                    .entry([ax, az])
                    .or_insert_with(|| self.strip(ax, az, floor_lo, floor_hi, b.reach, samples));
                for fy in (floor_lo..floor_hi).rev() {
                    // A floor is a solid cell under air; its prop belongs to
                    // the biome of the domain that owns it.
                    let Some(o) = strip.owner(fy).filter(|_| strip.owner(fy + 1).is_none()) else {
                        continue;
                    };
                    let floor = Floor {
                        cell: [ax, fy, az],
                        block: strip.block(fy),
                        owner: o,
                    };
                    let Some(h) = self.accepts(rule, props_seed, rolls.salt, floor, &strip.plan)
                    else {
                        continue;
                    };
                    let anchor = [ax, fy + 1, az];
                    self.prop(rule.prop, anchor, h, &mut write);
                }
            }
        }
    }
}

/// A solid cell under air that a prop may stand on.
#[derive(Debug, Clone, Copy)]
pub(super) struct Floor {
    pub cell: [i32; 3],
    pub block: Matter,
    /// The domain that owns it.
    pub owner: usize,
}

impl Graph {
    /// The roll `rule` places with when it stands on `floor`, or `None`
    /// where its chance, biome, ground or gate keeps it away.
    pub(super) fn accepts(
        &self,
        rule: &PropRule,
        props_seed: u32,
        salt: i32,
        floor: Floor,
        plan: &Plan,
    ) -> Option<u32> {
        let [ax, fy, az] = floor.cell;
        let (centre, weights) = &plan[floor.owner];
        let at = floor.cell.map(f64::from);
        let biome = self.cell_biome(floor.owner, *centre, at, &mut Cache::new(self.d.len()));
        let h = hash(
            props_seed ^ (fy as u32).wrapping_mul(0x9e37_79b9),
            ax,
            salt,
            az,
        );
        if unit(h) >= rule.chance || !self.grows(rule, biome, *centre, weights, h) {
            return None;
        }
        if !rule.on.is_empty() && !rule.on.contains(&floor.block) {
            return None;
        }
        if let Some(gate) = rule.gate {
            let p = [ax, fy + 1, az].map(f64::from);
            if self.eval(gate, p, &mut Cache::new(self.d.len())) <= 0.0 {
                return None;
            }
        }
        Some(h)
    }
}

/// Depth, ceiling depth and clearance for one cell from bounded reads.
/// A count past what any provider asks is clamped: it can't change a result.
/// Depth runs through one domain's cells only.
pub(super) fn classify(
    owner: &[Option<usize>],
    i: usize,
    reach: Reach,
    [x, y, z]: [i32; 3],
) -> Here {
    let p = [f64::from(x), f64::from(y), f64::from(z)];
    let Some(o) = owner[i] else {
        return Here {
            p,
            solid: false,
            depth: 0,
            depth_up: 0,
            space: 0,
        };
    };
    let same = |j: usize| owner[j] == Some(o);
    let depth = (1..=reach.floor)
        .find(|k| !same(i + *k as usize))
        .unwrap_or(reach.floor + 1);
    let space = if depth <= reach.floor {
        let top = i + depth as usize;
        (0..reach.space)
            .take_while(|j| owner[top + *j as usize].is_none())
            .count() as i32
    } else {
        0
    };
    let depth_up = (1..=reach.ceiling)
        .find(|k| !same(i - *k as usize))
        .unwrap_or(reach.ceiling + 1);
    Here {
        p,
        solid: true,
        depth,
        depth_up,
        space,
    }
}

#[cfg(test)]
mod tests {
    use super::super::caves::CELL;
    use super::super::parse;
    use super::super::tests::{PLAINS, blocks};
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    fn terrain(reach: Reach) -> Bounds {
        Bounds {
            reach,
            props: (0, 0),
            pad: 0,
            with_props: false,
        }
    }

    /// Interior pages of a v1 world match its full columns cell for cell.
    #[test]
    fn interior_pages_match_full_columns() {
        let g = parse(PLAINS, 42, &blocks).unwrap();
        let height = 96;
        let reach = g.reach();
        assert_eq!(reach.above(), 4);
        let mut grass = 0;
        for page in [[0, 0, 0], [-1, 0, 2], [3, 1, -2]] {
            let cube = g.page_with(1, page, terrain(reach)).unwrap();
            let o = cube.origin();
            for lz in 0..SIDE {
                for lx in 0..SIDE {
                    let col = g.terrain_column(1, o[0] + lx, o[2] + lz, height);
                    for ly in 0..SIDE {
                        let y = o[1] + ly;
                        if y < reach.below() || y + reach.above() >= height {
                            continue;
                        }
                        assert_eq!(
                            cube.local([lx, ly, lz]),
                            col.blocks[y as usize],
                            "page {page:?} cell {:?}",
                            [o[0] + lx, y, o[2] + lz]
                        );
                        grass += usize::from(col.blocks[y as usize] == 3);
                    }
                }
            }
        }
        assert!(grass > 500, "the surface was compared: {grass}");
    }

    // Floating island at 96..104, ground with its surface at -1, a cave
    // pocket at -4100..-4090, and nothing in between.
    const STACKED: &str = r#"{
      "biome_map": 0, "transition": 0,
      "biomes": [{"name": "all",
        "terrain": {"type": "max", "inputs": [
          {"type": "less", "inputs": [{"type": "y"}, 0]},
          {"type": "multiply", "inputs": [
            {"type": "greater", "inputs": [{"type": "y"}, 95]},
            {"type": "less", "inputs": [{"type": "y"}, 104]}]}]},
        "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
          {"type": "depth", "layers": [{"thickness": 1, "material": "grass"}, {"thickness": 2, "material": "dirt"}], "min_space": 4},
          {"type": "depth", "from": "ceiling", "layers": [{"thickness": 1, "material": "sand"}]},
          "stone"]}}}]
    }"#;

    #[test]
    fn negative_pages_find_a_surface_at_minus_one() {
        let g = parse(STACKED, 1, &blocks).unwrap();
        let ground = g.page(1, [0, -1, 0]).unwrap();
        assert_eq!(ground.get([5, -1, 5]), Some(3), "grass at -1");
        assert_eq!(ground.get([5, -2, 5]), Some(2));
        assert_eq!(ground.get([5, -3, 5]), Some(2));
        assert_eq!(ground.get([5, -4, 5]), Some(1));
        assert_eq!(ground.get([5, 0, 5]), None, "page -1 ends at -1");
        let above = g.page(1, [0, 0, 0]).unwrap();
        assert!(above.blocks.iter().all(|b| *b == 0));
        let island = g.page(1, [0, 3, 0]).unwrap();
        assert_eq!(island.get([0, 103, 0]), Some(3));
        assert_eq!(island.get([0, 96, 0]), Some(4), "sand under the island");
    }

    /// Clearance is read exactly as far as the providers need: a starved
    /// reach changes cells, a padded one changes nothing.
    #[test]
    fn reach_is_exactly_what_the_providers_need() {
        // Solid below 0 except a two-cell air gap at -10 and -9. The floor
        // under the gap has 2 cells of space against min_space 3.
        let gap = r#"{
          "biome_map": 0, "transition": 0,
          "biomes": [{"name": "all",
            "terrain": {"type": "sum", "inputs": [
              {"type": "less", "inputs": [{"type": "y"}, 0]},
              {"type": "multiply", "inputs": [-2, {"type": "greater", "inputs": [{"type": "y"}, -11]},
                {"type": "less", "inputs": [{"type": "y"}, -8]}]}]},
            "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
              {"type": "depth", "layers": [{"thickness": 2, "material": "grass"}], "min_space": 3},
              "stone"]}}}]
        }"#;
        let g = parse(gap, 1, &blocks).unwrap();
        let reach = g.reach();
        assert_eq!(
            reach,
            Reach {
                floor: 2,
                space: 3,
                ceiling: 0
            }
        );
        assert_eq!(reach.above(), 4);
        let exact = g.page(1, [0, -1, 0]).unwrap();
        assert_eq!(
            exact.get([0, -11, 0]),
            Some(1),
            "too little space for grass"
        );
        assert_eq!(exact.get([0, -1, 0]), Some(3), "open sky above -1");
        let padded = Reach {
            floor: 40,
            space: 40,
            ceiling: 40,
        };
        // Padding must not change any cell of any page near the gap.
        for py in [-2, -1, 0] {
            assert_eq!(
                g.page(1, [0, py, 0]).unwrap().blocks,
                g.page_with(1, [0, py, 0], terrain(padded)).unwrap().blocks
            );
        }
        // Reading one cell too few above the page's top cells must show:
        // the top grass cell at -1 needs the sky at 0..2 checked.
        let starved = Reach { space: 2, ..reach };
        assert_ne!(
            g.page_with(1, [0, -1, 0], terrain(reach)).unwrap().blocks,
            g.page_with(1, [0, -1, 0], terrain(starved)).unwrap().blocks
        );
    }

    #[test]
    fn a_deep_cave_costs_what_a_surface_page_costs() {
        let cave = r#"{
          "biome_map": 0, "transition": 0,
          "biomes": [{"name": "all",
            "terrain": {"type": "greater", "inputs": [
              {"type": "abs", "input": {"type": "sum", "inputs": [{"type": "y"}, CENTRE]}}, 5]},
            "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
              {"type": "depth", "layers": [{"thickness": 1, "material": "grass"}], "min_space": 2},
              {"type": "depth", "from": "ceiling", "layers": [{"thickness": 1, "material": "sand"}]},
              "stone"]}}}]
        }"#;
        let mut found = Vec::new();
        for centre in [4096_i32, 4096 + 32_768] {
            let g = parse(&cave.replace("CENTRE", &centre.to_string()), 1, &blocks).unwrap();
            // The air pocket spans -centre-5 ..= -centre+5.
            let page = (-centre).div_euclid(SIDE);
            let cube = g.page(1, [2, page, -3]).unwrap();
            let floor = -centre - 6;
            let roof = -centre + 6;
            let at = |y: i32| {
                g.page(1, [2, y.div_euclid(SIDE), -3])
                    .unwrap()
                    .get([70, y, -90])
            };
            assert_eq!(at(floor), Some(3), "grass on the cave floor");
            assert_eq!(at(roof), Some(4), "sand on the cave ceiling");
            assert_eq!(at(-centre), Some(0));
            found.push(cube.samples);
        }
        let surface = parse(STACKED, 1, &blocks)
            .unwrap()
            .page(1, [0, -1, 0])
            .unwrap();
        assert_eq!(found[0], found[1], "depth costs nothing");
        // The cave reads 2 cells above and 1 below, the stacked graph 6 and 1.
        assert_eq!(found[0], 32 * 32 * (32 + 2 + 1));
        assert_eq!(surface.samples, 32 * 32 * (32 + 6 + 1));
    }

    #[test]
    fn pages_agree_whatever_order_they_are_asked_in() {
        let a = parse(PLAINS, 9, &blocks).unwrap();
        let b = parse(PLAINS, 9, &blocks).unwrap();
        let pages: Vec<[i32; 3]> = (-1..=1)
            .flat_map(|x| (-1..=1).map(move |y| [x, y, 0]))
            .collect();
        let first: Vec<Page> = pages.iter().map(|p| a.page(1, *p).unwrap()).collect();
        for (p, page) in pages.iter().zip(&first).rev() {
            assert_eq!(&b.page(1, *p).unwrap(), page);
        }
    }

    #[test]
    fn far_pages_and_deep_stacks_say_what_is_wrong() {
        let g = parse(PLAINS, 1, &blocks).unwrap();
        let err = g.page(1, [0, i32::MAX / 32, 0]).unwrap_err();
        assert!(err.contains("outside the world"), "{err}");
        assert!(g.page(1, [0, -(1 << 25), 0]).is_ok());
        let layers = (0..5)
            .map(|_| r#"{"thickness": 256, "material": "dirt"}"#)
            .collect::<Vec<_>>()
            .join(",");
        let deep = format!(
            r#"{{"biomes": [{{"name": "a", "terrain": 1,
               "materials": {{"type": "depth", "layers": [{layers}]}}}}]}}"#
        );
        let tall = r#"{"biomes": [{"name": "a", "terrain": 1, "materials": "stone",
            "props": [{"prop": {"type": "column", "material": "wood", "height": 100}}]}]}"#;
        let err = parse(tall, 1, &blocks)
            .unwrap()
            .page(1, [0, 0, 0])
            .unwrap_err();
        assert!(err.contains("99 cells"), "{err}");
        let err = parse(&deep, 1, &blocks)
            .unwrap()
            .page(1, [0, 0, 0])
            .unwrap_err();
        assert!(err.contains("1280 cells"), "{err}");
    }

    const FLAT_TREE: &str = r#"{
      "biome_map": 0, "transition": 0,
      "biomes": [{"name": "all",
        "terrain": {"type": "less", "inputs": [{"type": "y"}, 0]},
        "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
          {"type": "depth", "layers": [{"thickness": 1, "material": "grass"}]}, "stone"]}},
        "props": [{"positions": {"type": "list", "points": [[1, 0]]}, "on": ["grass"], "chance": 1,
                   "prop": {"type": "tree", "trunk": "wood", "leaves": "leaves", "height": 4, "radius": 2}}]}]
    }"#;

    #[test]
    fn occupied_heights_match_full_pages_across_a_tree_and_its_floor() {
        let graph = parse(FLAT_TREE, 1, &blocks).unwrap();
        for origin in [[-8i32, 0, -8], [0, 0, 0], [8, 0, 0], [-8, -32, 0]] {
            let [x, y, z] = origin;
            let page = graph.page(1, origin.map(|v| v.div_euclid(SIDE))).unwrap();
            let mask = graph.occupied_heights(1, origin, 8);
            for h in 0..SIDE {
                let occupied =
                    (z..z + 8).any(|z| (x..x + 8).any(|x| page.get([x, y + h, z]).unwrap() != 0));
                assert_eq!(mask & (1 << h) != 0, occupied, "{origin:?} at {h}");
            }
        }
    }

    /// A tree across the corner of eight pages comes out the same from
    /// isolated pages as from a padded search, and a starved one misses it.
    #[test]
    fn a_tree_across_page_corners_is_whole() {
        let g = parse(FLAT_TREE, 1, &blocks).unwrap();
        let padded = |page: [i32; 3]| {
            let mut b = Bounds {
                reach: g.reach(),
                props: (-2, 5),
                pad: 8,
                with_props: true,
            };
            let exact = g.page(1, page).unwrap();
            assert_eq!(exact.blocks, g.page_with(1, page, b).unwrap().blocks);
            b.pad = -1;
            (exact, g.page_with(1, page, b).unwrap())
        };
        for x in [-1, 0] {
            for y in [-1, 0] {
                for z in [-1, 0] {
                    padded([x, y, z]);
                }
            }
        }
        let (corner, starved) = padded([-1, 0, -1]);
        assert_eq!(corner.get([-1, 2, -1]), Some(6), "leaves cross into x -1");
        assert_ne!(
            corner.blocks, starved.blocks,
            "one cell short misses the tree"
        );
        let trunk = g.page(1, [0, 0, 0]).unwrap();
        assert_eq!(trunk.get([1, 0, 0]), Some(5));
        assert_eq!(trunk.get([1, 3, 0]), Some(5));
        assert_eq!(trunk.get([1, 5, 0]), Some(6), "crown");
        assert_eq!(trunk.get([1, 6, 0]), Some(0));
    }

    /// Props stand on every floor, so an island, the ground under it and a
    /// deep cave at the same XZ each grow their own tree.
    #[test]
    fn every_floor_grows_its_own_props() {
        let g = parse(
            r#"{
              "biome_map": 0, "transition": 0,
              "biomes": [{"name": "all",
                "terrain": {"type": "max", "inputs": [
                  {"type": "multiply", "inputs": [
                    {"type": "less", "inputs": [{"type": "y"}, 0]},
                    {"type": "greater", "inputs": [
                      {"type": "abs", "input": {"type": "sum", "inputs": [{"type": "y"}, 4096]}}, 5]}]},
                  {"type": "multiply", "inputs": [
                    {"type": "greater", "inputs": [{"type": "y"}, 95]},
                    {"type": "less", "inputs": [{"type": "y"}, 104]}]}]},
                "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
                  {"type": "depth", "layers": [{"thickness": 1, "material": "grass"}], "min_space": 8}, "stone"]}},
                "props": [{"positions": {"type": "list", "points": [[5, 5]]}, "on": ["grass"], "chance": 1,
                           "prop": {"type": "column", "material": "wood", "height": 3}}]}]
            }"#,
            1,
            &blocks,
        )
        .unwrap();
        let at = |y: i32| {
            g.page(1, [0, y.div_euclid(SIDE), 0])
                .unwrap()
                .get([5, y, 5])
                .unwrap()
        };
        for floor in [-1, 103, -4096 - 6] {
            assert_eq!(at(floor), 3, "grass at {floor}");
            assert_eq!(at(floor + 1), 5, "a post on {floor}");
            assert_eq!(at(floor + 3), 5);
            assert_eq!(at(floor + 4), 0);
        }
        // Not under the island: the ground's post stops long before it.
        assert_eq!(at(95), 0);
    }

    /// Study 063's shape: three named surfaces at one XZ. Ground is solid
    /// 26..60 with a climate that runs with x; caverns are solid below 30
    /// around a hollow at 11..19 and win the overlap at 26..29; a cold
    /// island floats at 96..104 with a climate of its own.
    const DOMAINS: &str = r#"{
      "version": 2,
      "domains": [
        {"name": "ground", "priority": 0, "transition": 0,
         "climate": {"temperature": {"type": "x"}, "moisture": 0},
         "biomes": [
           {"name": "meadow", "temperature": [-1000, 50],
            "terrain": {"type": "multiply", "inputs": [
              {"type": "less", "inputs": [{"type": "y"}, 60]},
              {"type": "greater", "inputs": [{"type": "y"}, 25]}]},
            "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
              {"type": "depth", "layers": [{"thickness": 1, "material": "grass"}, {"thickness": 3, "material": "dirt"}], "min_space": 4},
              "stone"]}},
            "props": [{"positions": {"type": "list", "points": [[5, 5]]}, "on": ["grass", "snow", "moss"], "chance": 1,
                       "prop": {"type": "column", "material": "wood", "height": 3}}]},
           {"name": "dunes", "temperature": [50, 1000],
            "terrain": {"type": "multiply", "inputs": [
              {"type": "less", "inputs": [{"type": "y"}, 60]},
              {"type": "greater", "inputs": [{"type": "y"}, 25]}]},
            "materials": {"type": "solidity", "solid": "sand"}}]},
        {"name": "caverns", "priority": 1, "transition": 0,
         "climate": {"temperature": 0, "moisture": 0},
         "biomes": [
           {"name": "glow",
            "terrain": {"type": "multiply", "inputs": [
              {"type": "less", "inputs": [{"type": "y"}, 30]},
              {"type": "greater", "inputs": [
                {"type": "abs", "input": {"type": "sum", "inputs": [{"type": "y"}, -15]}}, 4]}]},
            "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
              {"type": "depth", "layers": [{"thickness": 1, "material": "moss"}], "min_space": 4},
              "basalt"]}},
            "props": [{"positions": {"type": "list", "points": [[5, 5]]}, "on": ["moss"], "chance": 1,
                       "prop": {"type": "column", "material": "wood", "height": 2}}]}]},
        {"name": "island", "priority": 2, "transition": 0,
         "climate": {"temperature": -50, "moisture": 0},
         "biomes": [
           {"name": "frost", "temperature": [-1000, 0],
            "terrain": {"type": "multiply", "inputs": [
              {"type": "greater", "inputs": [{"type": "y"}, 95]},
              {"type": "less", "inputs": [{"type": "y"}, 104]}]},
            "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
              {"type": "depth", "layers": [{"thickness": 1, "material": "snow"}]}, "stone"]}},
            "props": [{"positions": {"type": "list", "points": [[5, 5]]}, "on": ["snow"], "chance": 1,
                       "prop": {"type": "column", "material": "leaves", "height": 2}}]},
           {"name": "thaw", "temperature": [0, 1000],
            "terrain": 0, "materials": "sand"}]}
      ]
    }"#;

    #[test]
    fn stacked_domains_keep_their_own_climate_materials_and_props() {
        let g = parse(DOMAINS, 1, &blocks).unwrap();
        let col = |x: i32| g.column(1, x, 5, 128);
        let (cold, warm) = (col(5), col(100));
        for c in [&cold, &warm] {
            // The island's own climate is always cold, even where the
            // ground below has turned to dunes.
            assert_eq!(c[103], 7, "snow caps the island");
            assert_eq!(c[96], 1, "stone under the snow");
            // Caverns: basalt, a hollow, and moss only on the open floor.
            assert_eq!(c[10], 8, "moss on the cavern floor");
            assert_eq!(c[9], 9);
            assert_eq!(c[20], 9, "the roof is basalt");
            assert!(c[11..=19].iter().all(|&b| b == 0), "the hollow");
            // Caverns outrank the ground where both are solid, and the
            // ground counts its depth from its own top.
            for y in 26..30 {
                assert_eq!(c[y], 9, "caverns own {y}");
            }
            assert_eq!(c[30], if std::ptr::eq(c, &cold) { 1 } else { 4 });
        }
        assert_eq!(cold[59], 3, "meadow grass");
        assert_eq!(cold[56], 2);
        assert_eq!(cold[55], 1);
        assert_eq!(warm[59], 4, "dunes");
        // Full columns grow props on the top floor only: the island's.
        assert_eq!(&cold[104..107], &[6, 6, 0], "leaves on the island");
        assert_eq!(cold[60], 0);
        assert_eq!(
            g.biome_at(100, 5),
            "frost",
            "biome_at reads the highest priority domain"
        );
        // Pages agree with the columns cell for cell.
        let height = 128;
        let reach = g.reach();
        for page in [[0, 0, 0], [3, 0, 0], [0, 1, 0], [3, 1, 0], [0, 3, 0]] {
            let cube = g.page_with(1, page, terrain(reach)).unwrap();
            let o = cube.origin();
            for lz in 0..SIDE {
                for lx in 0..SIDE {
                    let col = g.terrain_column(1, o[0] + lx, o[2] + lz, height);
                    for ly in 0..SIDE {
                        let y = o[1] + ly;
                        if y < reach.below() || y + reach.above() >= height {
                            continue;
                        }
                        assert_eq!(
                            cube.local([lx, ly, lz]),
                            col.blocks[y as usize],
                            "page {page:?} cell {:?}",
                            [o[0] + lx, y, o[2] + lz]
                        );
                    }
                }
            }
        }
        // Pages grow props on every floor, each from the domain whose floor
        // it is: the ground's rule would plant wood on snow and moss too.
        let at = |x: i32, y: i32| {
            g.page(1, [x.div_euclid(SIDE), y.div_euclid(SIDE), 0])
                .unwrap()
                .get([x, y, 5])
                .unwrap()
        };
        assert_eq!(at(100, 60), 0, "nothing grows on the dunes");
        for (y, block) in [
            (10, 8),
            (11, 5),
            (12, 5),
            (13, 0),
            (60, 5),
            (62, 5),
            (63, 0),
            (103, 7),
            (104, 6),
            (105, 6),
            (106, 0),
        ] {
            assert_eq!(at(5, y), block, "page cell at {y}");
        }
    }

    /// Study 060's scene: a ridge whose surface peaks at 85 over x 48, a
    /// pillar at x 100..104 reaching 75 from low ground, and a tunnel at
    /// y 24..36 along z 20.
    const OVERLAYS: &str = r#"{
      "version": 2, "transition": 0,
      "climate": {"temperature": 0, "moisture": 0},
      "exports": {"h": {"type": "sum", "inputs": [85,
        {"type": "multiply", "inputs": [{"type": "abs", "input": {"type": "sum", "inputs": [{"type": "x"}, -48]}}, -1]}]}},
      "surface": {"type": "import", "name": "h"},
      "overlays": [
        {"name": "summit", "altitude": [72, null], "height": [62, null],
         "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
           {"type": "depth", "layers": [{"thickness": 1, "material": "snow"}]}, "stone"]}}},
        {"name": "lush", "altitude": [20, 40], "depth": [32, null],
         "materials": {"type": "solidity", "solid": "moss"}}
      ],
      "biomes": [{"name": "dry",
        "terrain": {"type": "max", "inputs": [
          {"type": "multiply", "inputs": [
            {"type": "less", "inputs": [{"type": "y"}, {"type": "import", "name": "h"}]},
            {"type": "sum", "inputs": [1, {"type": "multiply", "inputs": [-1,
              {"type": "multiply", "inputs": [
                {"type": "less", "inputs": [{"type": "abs", "input": {"type": "sum", "inputs": [{"type": "y"}, -30]}}, 7]},
                {"type": "less", "inputs": [{"type": "abs", "input": {"type": "sum", "inputs": [{"type": "z"}, -20]}}, 4]}]}]}]}]},
          {"type": "multiply", "inputs": [
            {"type": "greater", "inputs": [{"type": "x"}, 99]},
            {"type": "less", "inputs": [{"type": "x"}, 104]},
            {"type": "less", "inputs": [{"type": "y"}, 76]}]}]},
        "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
          {"type": "depth", "layers": [{"thickness": 1, "material": "grass"}, {"thickness": 3, "material": "dirt"}]},
          "stone"]}},
        "props": [{"positions": {"type": "list", "points": [[20, 5], [48, 5], [102, 5]]}, "chance": 1,
                   "prop": {"type": "column", "material": "wood", "height": 3}}]}]
    }"#;

    #[test]
    fn overlays_put_snow_on_high_land_and_lush_walls_deep_under_it() {
        let g = parse(OVERLAYS, 1, &blocks).unwrap();
        let col = |x: i32, z: i32| g.column(1, x, z, 96);
        // The summit: snow on top, stone under it, and no tree, since the
        // summit has no props of its own.
        let summit = col(48, 5);
        assert_eq!(summit[84], 7, "snow");
        assert_eq!(summit[83], 1);
        assert_eq!(summit[85], 0, "no tree on the summit");
        // Lower on the ridge the land is grass with a tree.
        let slope = col(20, 5);
        assert_eq!(slope[56], 3);
        assert_eq!(slope[55], 2);
        assert_eq!(&slope[57..61], &[5, 5, 5, 0]);
        // The pillar reaches 75 from low ground: high, but not high land,
        // so it keeps grass and grows its tree.
        let pillar = col(102, 5);
        assert_eq!(pillar[75], 3, "grass, not snow, on the pillar");
        assert_eq!(pillar[76], 5);
        // The tunnel under the summit has lush walls; the stone above the
        // band and the summit's snow stay as they were.
        let deep = col(48, 20);
        assert!(deep[24..=36].iter().all(|&b| b == 0), "the tunnel");
        assert_eq!(deep[23], 8, "lush floor");
        assert_eq!(deep[37], 8, "lush roof");
        assert_eq!(deep[45], 1, "stone above the band");
        assert_eq!(deep[84], 7);
        // Where the land is too shallow over it, the tunnel floor is grass.
        let shallow = col(10, 20);
        assert_eq!(shallow[23], 3, "{:?}", &shallow[20..40]);
        assert!(!shallow.contains(&8), "no lush cells under shallow land");
        // Pages agree with the columns cell for cell.
        let reach = g.reach();
        for page in [[1, 0, 0], [1, 1, 0], [1, 2, 0], [0, 0, 0], [3, 2, 0]] {
            let cube = g.page_with(1, page, terrain(reach)).unwrap();
            let o = cube.origin();
            for lz in 0..SIDE {
                for lx in 0..SIDE {
                    let col = g.terrain_column(1, o[0] + lx, o[2] + lz, 96);
                    for ly in 0..SIDE {
                        let y = o[1] + ly;
                        if y < reach.below() || y + reach.above() >= 96 {
                            continue;
                        }
                        assert_eq!(
                            cube.local([lx, ly, lz]),
                            col.blocks[y as usize],
                            "page {page:?} cell {:?}",
                            [o[0] + lx, y, o[2] + lz]
                        );
                    }
                }
            }
        }
        // Page props follow overlays too: a tree on the slope, none on snow.
        let at = |c: [i32; 3]| {
            g.page(1, c.map(|v| v.div_euclid(SIDE)))
                .unwrap()
                .get(c)
                .unwrap()
        };
        assert_eq!(at([20, 57, 5]), 5);
        assert_eq!(at([48, 85, 5]), 0);
    }

    #[test]
    fn bad_overlays_say_what_is_wrong() {
        let bad = |text: &str| parse(text, 1, &blocks).err().unwrap();
        let graph = |extra: &str| {
            format!(
                r#"{{"version": 2, "climate": {{"temperature": 0, "moisture": 0}}, {extra}
                   "biomes": [{{"name": "a", "terrain": 1, "materials": "stone"}}]}}"#
            )
        };
        let snow = r#"{"name": "snow", "depth": [0, 4], "materials": "snow"}"#;
        assert!(
            parse(
                &graph(
                    r#""overlays": [{"name": "s", "altitude": [72, null], "materials": "snow"}],"#
                ),
                1,
                &blocks
            )
            .is_ok()
        );
        assert!(
            bad(&graph(&format!(r#""overlays": [{snow}],"#)))
                .contains("give the domain a surface density")
        );
        assert!(
            bad(&graph(&format!(
                r#""surface": {{"type": "y"}}, "overlays": [{snow}],"#
            )))
            .contains("does not read y")
        );
        assert!(
            bad(&graph(
                r#""overlays": [{"name": "a", "materials": "snow"}],"#
            ))
            .contains("two biomes are named a")
        );
        assert!(
            bad(&graph(
                r#""overlays": [{"name": "s", "altitude": [9, 2], "materials": "snow"}],"#
            ))
            .contains("altitude is [low, high]")
        );
        assert!(
            bad(
                r#"{"overlays": [], "biomes": [{"name": "a", "terrain": 1, "materials": "stone"}]}"#
            )
            .contains("set version to 2")
        );
        assert!(
            bad(r#"{"version": 2, "overlays": [], "domains": [{"name": "d", "climate": {"temperature": 0, "moisture": 0},
                    "biomes": [{"name": "a", "terrain": 1, "materials": "stone"}]}]}"#)
                .contains("move it into a domain")
        );
    }

    #[test]
    fn bad_domains_say_what_is_wrong() {
        let bad = |text: &str| parse(text, 1, &blocks).err().unwrap();
        let one = |name: &str, priority: i32| {
            format!(
                r#"{{"name": "{name}", "priority": {priority}, "climate": {{"temperature": 0, "moisture": 0}},
                   "biomes": [{{"name": "{name}_b", "terrain": 1, "materials": "stone"}}]}}"#
            )
        };
        let graph = |list: &str| format!(r#"{{"version": 2, "domains": [{list}]}}"#);
        assert!(parse(&graph(&one("a", 0)), 1, &blocks).is_ok());
        assert!(
            bad(&graph(&format!("{}, {}", one("a", 1), one("b", 1))))
                .contains("domains a and b share priority 1")
        );
        assert!(
            bad(&graph(&format!("{}, {}", one("a", 1), one("a", 2))))
                .contains("two domains are named a")
        );
        assert!(bad(&graph("")).contains("1 to 8"));
        assert!(bad(&format!(r#"{{"domains": [{}]}}"#, one("a", 0))).contains("set version to 2"));
        assert!(
            bad(&graph(&one("a", 0)).replace(
                r#"{"version": 2,"#,
                r#"{"version": 2, "climate": {"temperature": 0, "moisture": 0},"#
            ))
            .contains("move it into a domain")
        );
        assert!(
            bad(&graph(
                r#"{"name": "a", "biomes": [{"name": "b", "terrain": 1, "materials": "stone"}]}"#
            ))
            .starts_with("domain a: version 2 needs a climate")
        );
        assert!(
            bad(&graph(r#"{"climate": {"temperature": 0, "moisture": 0}, "biomes": [{"name": "b", "terrain": 1, "materials": "stone"}]}"#))
                .contains("domain 1 needs a name")
        );
    }

    /// The page above a tree still gets the crown that pokes into it.
    #[test]
    fn a_crown_reaching_up_into_the_next_page_is_kept() {
        let sunk = FLAT_TREE.replace(r#"{"type": "y"}, 0]"#, r#"{"type": "y"}, -5]"#);
        let g = parse(&sunk, 1, &blocks).unwrap();
        let below = g.page(1, [0, -1, 0]).unwrap();
        assert_eq!(below.get([1, -5, 0]), Some(5), "trunk from the floor at -6");
        let above = g.page(1, [0, 0, 0]).unwrap();
        assert_eq!(above.get([1, 0, 0]), Some(6), "the crown's top layer");
        assert_eq!(above.get([1, 1, 0]), Some(0));
    }

    /// Study 066's shape: a sink at the surface, a shaft across the x 63/64
    /// and z -1/0 seams, a wet upper passage to a spring, and a spill down
    /// past page -5/-4 to a second outlet far below.
    fn karst(spill: &str) -> String {
        format!(
            r#"{{"version": 2, "transition": 0,
                "climate": {{"temperature": 0, "moisture": 0}},
                "caves": [
                  {{"points": [[63, 48, -1], [63, -70, -1], [127, -70, 65]],
                    "radius": 3, "seed": "upper", "water": {{"level": -72}}}},
                  {{"points": {spill}, "radius": 2.5, "seed": "spill"}}],
                "biomes": [{{"name": "rock",
                  "terrain": {{"type": "less", "inputs": [{{"type": "y"}}, 48]}},
                  "materials": {{"type": "solidity", "solid": "stone"}}}}]}}"#
        )
    }

    const SPILL: &str = "[[63, -70, -1], [70, -129, 0], [-129, -190, -65]]";

    /// Floods cave cells (air or water under the surface at 48) from `from`,
    /// generating only the pages it walks into.
    fn flood(g: &Graph, from: [i32; 3]) -> (BTreeSet<[i32; 3]>, usize) {
        let mut pages: BTreeMap<[i32; 3], Page> = BTreeMap::new();
        let mut cell = |c: [i32; 3]| {
            let page = c.map(|v| v.div_euclid(SIDE));
            pages
                .entry(page)
                .or_insert_with(|| g.page(3, page).unwrap())
                .get(c)
                .unwrap()
        };
        let open = |b: Matter| b == 0 || b == 20;
        let mut seen = BTreeSet::from([from]);
        let mut todo = vec![from];
        assert!(open(cell(from)), "start in the cave");
        while let Some(c) = todo.pop() {
            for d in [
                [1, 0, 0],
                [-1, 0, 0],
                [0, 1, 0],
                [0, -1, 0],
                [0, 0, 1],
                [0, 0, -1],
            ] {
                let n = [c[0] + d[0], c[1] + d[1], c[2] + d[2]];
                if n[1] < 48 && !seen.contains(&n) && open(cell(n)) {
                    seen.insert(n);
                    todo.push(n);
                }
            }
        }
        let touched = pages.len();
        (seen, touched)
    }

    #[test]
    fn a_sink_reaches_both_outlets_through_isolated_pages() {
        let g = parse(&karst(SPILL), 9, &blocks).unwrap();
        let (cave, touched) = flood(&g, [63, 47, -1]);
        assert!(cave.contains(&[127, -70, 65]), "the upper spring");
        assert!(cave.contains(&[-129, -190, -65]), "the lower outlet");
        // Only pages along the routes were made, not the volume between.
        assert!(touched < 120, "{touched} pages");
        // A fresh graph asked for one seam page alone agrees cell for cell.
        let alone = parse(&karst(SPILL), 9, &blocks).unwrap();
        let seam = g.page(3, [1, -3, -1]).unwrap();
        assert_eq!(seam.blocks, alone.page(3, [1, -3, -1]).unwrap().blocks);
    }

    #[test]
    fn a_gap_in_the_spill_cuts_the_lower_outlet_off() {
        // Two routes that stop 40 cells apart never meet.
        let broken = karst(SPILL).replace(
            &format!(r#"{{"points": {SPILL}, "radius": 2.5, "seed": "spill"}}"#),
            r#"{"points": [[63, -70, -1], [63, -100, 0]], "radius": 2.5, "seed": "a"},
               {"points": [[63, -140, 0], [-129, -190, -65]], "radius": 2.5, "seed": "b"}"#,
        );
        let g = parse(&broken, 9, &blocks).unwrap();
        let (cave, _) = flood(&g, [63, 47, -1]);
        assert!(cave.contains(&[127, -70, 65]));
        assert!(!cave.contains(&[-129, -190, -65]));
    }

    #[test]
    fn water_fills_a_route_below_its_level_and_only_inside_rock() {
        let g = parse(&karst(SPILL), 9, &blocks).unwrap();
        let at = |c: [i32; 3]| {
            g.page(3, c.map(|v| v.div_euclid(SIDE)))
                .unwrap()
                .get(c)
                .unwrap()
        };
        // The route's end is fixed whatever the wander: its spring is wet
        // under level -72 and dry above it.
        assert_eq!(at([127, -73, 65]), 20);
        assert_eq!(at([127, -70, 65]), 0);
        // The spill route has no water.
        assert_eq!(at([-129, -190, -65]), 0);
        // Rock away from every route, and open sky above the sink.
        assert_eq!(at([127, -70, -60]), 1);
        assert_eq!(at([63, 50, -1]), 0);
        // Full v1 columns see the shaft's mouth too.
        let col = g.column(3, 63, -1, 64);
        assert_eq!((col[45], col[46], col[47]), (0, 0, 0));
        assert_eq!(g.column(3, 20, 20, 64)[30], 1);
    }

    #[test]
    fn a_wet_route_leaves_open_sky_alone() {
        let g = parse(
            r#"{"version": 2, "climate": {"temperature": 0, "moisture": 0},
                "caves": [{"points": [[0, 2, 0], [0, 30, 0]], "wander": 0,
                           "water": {"level": 100}}],
                "biomes": [{"name": "a",
                  "terrain": {"type": "less", "inputs": [{"type": "y"}, 10]},
                  "materials": {"type": "solidity", "solid": "stone"}}]}"#,
            1,
            &blocks,
        )
        .unwrap();
        let page = g.page(1, [0, 0, 0]).unwrap();
        assert_eq!(page.get([0, 5, 0]), Some(20), "the shaft in rock fills");
        assert_eq!(page.get([0, 20, 0]), Some(0), "the sky stays air");
        assert_eq!(page.get([9, 5, 0]), Some(1));
    }

    /// Solid rock below 48 with a network three layers deep under it.
    fn network(extra: &str) -> Graph {
        let text = format!(
            r#"{{"version": 2, "transition": 0,
                "climate": {{"temperature": 0, "moisture": 0}},
                "cave_networks": [{{"top": -1, "bottom": -192, "seed": "net", "links": 0{extra}}}],
                "biomes": [{{"name": "rock",
                  "terrain": {{"type": "less", "inputs": [{{"type": "y"}}, 48]}},
                  "materials": {{"type": "solidity", "solid": "stone"}}}}]}}"#
        );
        parse(&text, 9, &blocks).unwrap()
    }

    fn chamber(g: &Graph, c: [i32; 3]) -> [i32; 3] {
        g.caves.network(0).node(c).map(|v| v as i32)
    }

    #[test]
    fn a_cave_network_joins_its_chambers_through_isolated_pages() {
        let g = network("");
        // Walk from one chamber, generating only the pages the walk enters,
        // and keep to a box of 4 by 4 cubes on the lattice.
        let [ox, oz] = g.caves.network(0).lattice();
        let lo = [ox * CELL, -192, oz * CELL];
        let hi = [(ox + 4) * CELL, 0, (oz + 4) * CELL];
        let mut pages: BTreeMap<[i32; 3], Page> = BTreeMap::new();
        let mut open = |c: [i32; 3]| {
            let page = c.map(|v| v.div_euclid(SIDE));
            pages
                .entry(page)
                .or_insert_with(|| g.page(3, page).unwrap())
                .get(c)
                .unwrap()
                == 0
        };
        let from = chamber(&g, [ox, -2, oz]);
        assert!(open(from), "start in a chamber");
        let mut seen = BTreeSet::from([from]);
        let mut todo = vec![from];
        while let Some(c) = todo.pop() {
            for d in [
                [1, 0, 0],
                [-1, 0, 0],
                [0, 1, 0],
                [0, -1, 0],
                [0, 0, 1],
                [0, 0, -1],
            ] {
                let n = [c[0] + d[0], c[1] + d[1], c[2] + d[2]];
                if (0..3).all(|i| lo[i] <= n[i] && n[i] < hi[i]) && !seen.contains(&n) && open(n) {
                    seen.insert(n);
                    todo.push(n);
                }
            }
        }
        for x in ox..ox + 4 {
            for y in -3..=-1 {
                for z in oz..oz + 4 {
                    assert!(
                        seen.contains(&chamber(&g, [x, y, z])),
                        "chamber {x} {y} {z}"
                    );
                }
            }
        }
        // The box is 4 by 3 by 4 cubes, 384 pages; the walk keeps to the
        // tunnels and the pages beside them.
        assert!(pages.len() < 256, "{} pages", pages.len());
        // A fresh graph asked for one page alone agrees cell for cell.
        let page = from.map(|v| v.div_euclid(SIDE));
        assert_eq!(
            g.page(3, page).unwrap().blocks,
            network("").page(3, page).unwrap().blocks
        );
        // No entrances: the rock above the network is whole.
        assert!((0..48).all(|y| {
            g.page(3, [0, y / SIDE, 0])
                .unwrap()
                .get([from[0], y, from[2]])
                != Some(0)
        }));
    }

    #[test]
    fn network_entrances_open_to_the_sky_and_water_fills_below_its_level() {
        let g = network(r#", "entrances": 1, "entrance_top": 60, "water": {"level": -100}"#);
        let at = |c: [i32; 3]| {
            g.page(3, c.map(|v| v.div_euclid(SIDE)))
                .unwrap()
                .get(c)
                .unwrap()
        };
        let top = chamber(&g, [0, -1, 0]);
        // The shaft climbs from the top layer's chamber through the surface.
        for y in [top[1], -1, 0, 47] {
            assert_eq!(at([top[0], y, top[2]]), 0, "shaft at {y}");
        }
        assert_eq!(at([top[0] + 20, 47, top[2]]), 1, "rock beside it");
        // Chambers below the level hold water; above it, air.
        let deep = chamber(&g, [0, -3, 0]);
        assert!(deep[1] <= -100);
        assert_eq!(at(deep), 20);
        assert_eq!(at(top), 0);
    }

    #[test]
    fn cave_networks_need_version_2() {
        let text = r#"{"biomes": [{"name": "a", "terrain": 1, "materials": "stone"}],
            "cave_networks": [{"top": -1, "bottom": -64}]}"#;
        assert!(
            parse(text, 1, &blocks)
                .err()
                .unwrap()
                .contains("set version to 2")
        );
        let text = r#"{"version": 2, "climate": {"temperature": 0, "moisture": 0},
            "biomes": [{"name": "a", "terrain": 1, "materials": "stone"}],
            "cave_networks": [{"top": -1}]}"#;
        assert!(
            parse(text, 1, &blocks)
                .err()
                .unwrap()
                .starts_with("cave network 1: give it a top and a bottom")
        );
    }

    #[test]
    fn bad_caves_say_what_is_wrong() {
        let bad = |caves: &str| {
            let text = format!(
                r#"{{"version": 2, "climate": {{"temperature": 0, "moisture": 0}}, "caves": {caves},
                    "biomes": [{{"name": "a", "terrain": 1, "materials": "stone"}}]}}"#
            );
            parse(&text, 1, &blocks).err().unwrap()
        };
        assert!(bad(r#"[{"points": [[0, 0, 0]]}]"#).contains("2 to 64 points"));
        assert!(bad(r#"[{"points": [[0, 0.5, 0], [1, 1, 1]]}]"#).contains("whole cells"));
        assert!(bad(r#"[{"points": [[0, 0, 0], [9, 9, 9]], "radius": 1}]"#).contains("2 to 16"));
        assert!(
            bad(r#"[{"points": [[0, 0, 0], [9, 9, 9]], "water": {"level": 0, "block": "air"}}]"#)
                .contains("not air")
        );
        assert!(bad(r#"[{"points": [[-16000000, 0, 0], [16000000, 0, 0]]}]"#).contains("too many"));
        let v1 = r#"{"caves": [], "biomes": [{"name": "a", "terrain": 1, "materials": "stone"}]}"#;
        assert!(
            parse(v1, 1, &blocks)
                .err()
                .unwrap()
                .contains("set version to 2")
        );
    }

    /// Forest below x 0 and desert above it on flat ground, with a 32-cell
    /// transition, each growing a one-cell column at every cell.
    fn ecotone(blend: bool) -> String {
        format!(
            r#"{{"version": 2, "transition": 32,
              "climate": {{"temperature": {{"type": "x"}}, "moisture": 0}},
              "biomes": [
                {{"name": "forest", "temperature": [-1000, 0],
                  "terrain": {{"type": "less", "inputs": [{{"type": "y"}}, 4]}}, "materials": {{"type": "solidity", "solid": "grass"}},
                  "props": [{{"positions": {{"type": "grid", "spacing": 1}}, "chance": 1, "blend": {blend},
                             "prop": {{"type": "column", "material": "wood", "height": 1}}}}]}},
                {{"name": "desert", "temperature": [0, 1000],
                  "terrain": {{"type": "less", "inputs": [{{"type": "y"}}, 4]}}, "materials": {{"type": "solidity", "solid": "sand"}},
                  "props": [{{"positions": {{"type": "grid", "spacing": 1}}, "chance": 1, "blend": {blend},
                             "prop": {{"type": "column", "material": "leaves", "height": 1}}}}]}}]}}"#
        )
    }

    /// Wood and leaves in each 8-cell band of x from -64 to 63.
    fn bands(g: &Graph) -> Vec<(usize, usize)> {
        let mut bands = vec![(0, 0); 16];
        for px in -2..2 {
            for pz in 0..2 {
                let page = g.page(1, [px, 0, pz]).unwrap();
                for x in 0..SIDE {
                    for z in 0..SIDE {
                        let band = ((px * SIDE + x + 64) / 8) as usize;
                        match page.local([x, 4, z]) {
                            5 => bands[band].0 += 1,
                            6 => bands[band].1 += 1,
                            _ => {}
                        }
                    }
                }
            }
        }
        bands
    }

    #[test]
    fn blended_props_thin_out_through_a_biome_edge() {
        let hard = bands(&parse(&ecotone(false), 1, &blocks).unwrap());
        let soft = bands(&parse(&ecotone(true), 1, &blocks).unwrap());
        let cells = 8 * 64;
        // Hard rules stop where the centre biome changes.
        for (n, (wood, leaves)) in hard.iter().enumerate() {
            assert_eq!(
                (*wood, *leaves),
                if n < 8 { (cells, 0) } else { (0, cells) }
            );
        }
        // Blended ones keep to their own side past the transition and mix
        // across it, each thinning toward the other side.
        assert_eq!(soft[0], (cells, 0));
        assert_eq!(soft[15], (0, cells));
        for n in 1..16 {
            assert!(soft[n].0 <= soft[n - 1].0 + 20, "wood thins {soft:?}");
            assert!(soft[n].1 + 20 >= soft[n - 1].1, "leaves thicken {soft:?}");
        }
        let mixed = soft.iter().filter(|(w, l)| *w > 0 && *l > 0).count();
        assert!(mixed >= 4, "{mixed} bands grow both: {soft:?}");
        assert!(
            soft[7].1 > 0 && soft[8].0 > 0,
            "each crosses the line: {soft:?}"
        );
        // The ground itself still follows the centre biome.
        let g = parse(&ecotone(true), 1, &blocks).unwrap();
        let page = g.page(1, [-1, 0, 0]).unwrap();
        assert_eq!(page.local([31, 3, 0]), 3, "grass at x -1");
        let page = g.page(1, [0, 0, 0]).unwrap();
        assert_eq!(page.local([0, 3, 0]), 4, "sand at x 0");
    }
}
