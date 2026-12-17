//! Cubic pages: one signed 32-cell cube of a worldgen graph, generated without
//! the columns above or below it, so a deep cave costs what a surface page does.
//!
//! The biome plan is read once per XZ; density is sampled only through the
//! cube plus the reach its depth providers and props need. Props stand on
//! every floor (a solid cell under air), not just a column's highest one.

use super::{Cache, Graph, Here, M, P, hash, name_seed, unit};
use crate::grid::{Block, SECTION, SECTION_CELLS};

/// The farthest a page may read past its own cells, in cells.
pub const MAX_REACH: i32 = 1024;
/// The farthest a prop may reach above or below its anchor in a cubic world.
pub const MAX_PROP_HEIGHT: i32 = 64;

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
    pub blocks: Vec<Block>,
    /// Terrain density samples taken, the cube's own included.
    pub samples: u64,
}

impl Page {
    /// The first cell this page covers.
    pub fn origin(&self) -> [i32; 3] {
        self.page.map(|p| p * SECTION)
    }

    /// A cell by its offset inside the page.
    pub fn local(&self, [x, y, z]: [i32; 3]) -> Block {
        self.blocks[index(x, y, z)]
    }

    /// A cell by world coordinates, or `None` outside this page.
    pub fn get(&self, cell: [i32; 3]) -> Option<Block> {
        let o = self.origin();
        let l = [0, 1, 2].map(|a| i64::from(cell[a]) - i64::from(o[a]));
        l.iter()
            .all(|c| (0..i64::from(SECTION)).contains(c))
            .then(|| self.local(l.map(|c| c as i32)))
    }
}

fn index(x: i32, y: i32, z: i32) -> usize {
    ((z * SECTION + y) * SECTION + x) as usize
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

/// One column's terrain over a window of cells.
struct Strip {
    from: i32,
    below: i32,
    centre: usize,
    solid: Vec<bool>,
    blocks: Vec<Block>,
}

impl Strip {
    fn solid(&self, y: i32) -> bool {
        self.solid[(y - self.from + self.below) as usize]
    }

    fn block(&self, y: i32) -> Block {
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
            P::Column(_, height) => (0, (w(height.1) - 1).max(0)),
            P::Weighted(entries) => entries
                .iter()
                .map(|(_, p)| self.prop_span(*p))
                .fold((0, 0), |a, b| (a.0.min(b.0), a.1.max(b.1))),
        }
    }

    /// Lowest and highest cell any of this graph's props writes.
    fn props_span(&self) -> (i64, i64) {
        self.biomes
            .iter()
            .flat_map(|b| &b.props)
            .map(|r| self.prop_span(r.prop))
            .fold((0, 0), |a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// One signed 32-cell page, props included.
    pub fn page(&self, seed: u32, page: [i32; 3]) -> Result<Page, String> {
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
        let bounds = Bounds {
            reach,
            props: (lo as i32, hi as i32),
            pad: 0,
            with_props: true,
        };
        self.page_with(seed, page, bounds)
    }

    /// `page` with explicit bounds, so tests can pad or starve them.
    pub(super) fn page_with(&self, seed: u32, page: [i32; 3], b: Bounds) -> Result<Page, String> {
        let reach = b.reach;
        let origin = page.map(|p| i64::from(p) * i64::from(SECTION));
        // Room for the page, its props' anchors and their reads.
        let margin = i64::from(SECTION + MAX_PROP_HEIGHT + b.pad.abs() + 2)
            + i64::from(reach.above().max(reach.below()));
        let fits = |v: i64| (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&v);
        if !origin.iter().all(|o| fits(o - margin) && fits(o + margin)) {
            return Err(format!(
                "page {page:?} is outside the world: keep cells within the 32-bit range"
            ));
        }
        let [ox, oy, oz] = origin.map(|o| o as i32);
        let mut blocks = vec![0 as Block; SECTION_CELLS];
        let mut samples = 0u64;
        for lz in 0..SECTION {
            for lx in 0..SECTION {
                let strip = self.strip(ox + lx, oz + lz, oy, oy + SECTION, reach, &mut samples);
                for ly in 0..SECTION {
                    blocks[index(lx, ly, lz)] = strip.block(oy + ly);
                }
            }
        }
        if b.with_props {
            self.page_props(seed, [ox, oy, oz], b, &mut blocks, &mut samples);
        }
        Ok(Page {
            page,
            blocks,
            samples,
        })
    }

    /// Terrain for cells `from..to` of one column, with solidity one cell
    /// past each end at least.
    fn strip(&self, x: i32, z: i32, from: i32, to: i32, reach: Reach, samples: &mut u64) -> Strip {
        let below = reach.below().max(1);
        let above = reach.above().max(1);
        let (centre, weights) = self.biome_weights(x, z);
        let mut cache = Cache::new(self.d.len());
        let near = self.caves.near(x, z);
        let (solid, wet): (Vec<bool>, Vec<Option<Block>>) = (from - below..to + above)
            .map(|y| {
                let p = [f64::from(x), f64::from(y), f64::from(z)];
                let solid = weights
                    .iter()
                    .map(|(b, w)| w * self.eval(self.biomes[*b].terrain, p, &mut cache))
                    .sum::<f64>()
                    > 0.0;
                self.after_caves(&near, p, solid)
            })
            .unzip();
        *samples += solid.len() as u64;
        let material = self.biomes[centre].material;
        let blocks = (from..to)
            .map(|y| {
                let i = (y - from + below) as usize;
                let here = classify(&solid, i, reach, [x, y, z]);
                wet[i].unwrap_or_else(|| self.material(material, &here, &mut cache).unwrap_or(0))
            })
            .collect();
        Strip {
            from,
            below,
            centre,
            solid,
            blocks,
        }
    }

    /// Props from every anchor that can reach this page, written into air.
    /// Rules go in order, anchors sorted, floors top down: first write wins.
    fn page_props(
        &self,
        seed: u32,
        [ox, oy, oz]: [i32; 3],
        b: Bounds,
        blocks: &mut [Block],
        samples: &mut u64,
    ) {
        let rules: Vec<_> = self.biomes.iter().flat_map(|b| &b.props).collect();
        if rules.is_empty() {
            return;
        }
        let (lo, hi) = (b.props.0 - b.pad, b.props.1 + b.pad);
        // Anchors sit one above a floor; floors between these heights can reach.
        let (floor_lo, floor_hi) = (oy - hi.max(0) - 1, oy + SECTION - lo.min(0));
        let mut strips = std::collections::BTreeMap::new();
        let mut write = |cell: [i32; 3], block: Block| {
            let l = [cell[0] - ox, cell[1] - oy, cell[2] - oz];
            if l.iter().all(|c| (0..SECTION).contains(c)) {
                let at = index(l[0], l[1], l[2]);
                if blocks[at] == 0 {
                    blocks[at] = block;
                }
            }
        };
        let props_seed = name_seed(seed, "props");
        for (n, rule) in rules.into_iter().enumerate() {
            let rule_seed = name_seed(seed, &format!("prop{n}"));
            let e = rule.extent + b.pad;
            for [ax, az] in rule.anchors(
                rule_seed,
                ox - e,
                oz - e,
                ox + SECTION - 1 + e,
                oz + SECTION - 1 + e,
            ) {
                let strip = strips
                    .entry([ax, az])
                    .or_insert_with(|| self.strip(ax, az, floor_lo, floor_hi, b.reach, samples));
                // A prop belongs to the biome at its anchor.
                if !self.biomes[strip.centre]
                    .props
                    .iter()
                    .any(|r| std::ptr::eq(r, rule))
                {
                    continue;
                }
                for fy in (floor_lo..floor_hi).rev() {
                    if !strip.solid(fy) || strip.solid(fy + 1) {
                        continue;
                    }
                    let ground = strip.block(fy);
                    if !rule.on.is_empty() && !rule.on.contains(&ground) {
                        continue;
                    }
                    let h = hash(
                        props_seed ^ (fy as u32).wrapping_mul(0x9e37_79b9),
                        ax,
                        n as i32,
                        az,
                    );
                    if unit(h) >= rule.chance {
                        continue;
                    }
                    let anchor = [ax, fy + 1, az];
                    if let Some(gate) = rule.gate {
                        let p = anchor.map(f64::from);
                        if self.eval(gate, p, &mut Cache::new(self.d.len())) <= 0.0 {
                            continue;
                        }
                    }
                    self.prop(rule.prop, anchor, h, &mut write);
                }
            }
        }
    }
}

/// Depth, ceiling depth and clearance for one cell from bounded reads.
/// A count past what any provider asks is clamped: it can't change a result.
fn classify(solid: &[bool], i: usize, reach: Reach, [x, y, z]: [i32; 3]) -> Here {
    let p = [f64::from(x), f64::from(y), f64::from(z)];
    if !solid[i] {
        return Here {
            p,
            solid: false,
            depth: 0,
            depth_up: 0,
            space: 0,
        };
    }
    let depth = (1..=reach.floor)
        .find(|k| !solid[i + *k as usize])
        .unwrap_or(reach.floor + 1);
    let space = if depth <= reach.floor {
        let top = i + depth as usize;
        (0..reach.space)
            .take_while(|j| !solid[top + *j as usize])
            .count() as i32
    } else {
        0
    };
    let depth_up = (1..=reach.ceiling)
        .find(|k| !solid[i - *k as usize])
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
            for lz in 0..SECTION {
                for lx in 0..SECTION {
                    let col = g.terrain_column(1, o[0] + lx, o[2] + lz, height);
                    for ly in 0..SECTION {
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
            let page = (-centre).div_euclid(SECTION);
            let cube = g.page(1, [2, page, -3]).unwrap();
            let floor = -centre - 6;
            let roof = -centre + 6;
            let at = |y: i32| {
                g.page(1, [2, y.div_euclid(SECTION), -3])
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
            g.page(1, [0, y.div_euclid(SECTION), 0])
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
            let page = c.map(|v| v.div_euclid(SECTION));
            pages
                .entry(page)
                .or_insert_with(|| g.page(3, page).unwrap())
                .get(c)
                .unwrap()
        };
        let open = |b: Block| b == 0 || b == 20;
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
            g.page(3, c.map(|v| v.div_euclid(SECTION)))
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
}
