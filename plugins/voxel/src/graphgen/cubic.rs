//! Cubic pages: one signed 32-cell cube of a worldgen graph, generated without
//! the columns above or below it, so a deep cave costs what a surface page does.
//!
//! The biome plan is read once per XZ; density is sampled only through the
//! cube plus the reach its depth providers need. Props are not placed yet.

use super::{Cache, Graph, Here, M};
use crate::grid::{Block, SECTION, SECTION_CELLS};

/// The farthest a page may read past its own cells, in cells.
pub const MAX_REACH: i32 = 1024;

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

    /// Terrain for one signed 32-cell page.
    pub fn page(&self, page: [i32; 3]) -> Result<Page, String> {
        let reach = self.reach();
        let far = reach.above().max(reach.below());
        if far > MAX_REACH {
            return Err(format!(
                "depth layers read {far} cells past a page: keep a depth provider's layers and min_space within {MAX_REACH} cells"
            ));
        }
        self.page_with(page, reach)
    }

    /// `page` with an explicit reach, so tests can pad or starve it.
    pub(super) fn page_with(&self, page: [i32; 3], reach: Reach) -> Result<Page, String> {
        let (above, below) = (reach.above(), reach.below());
        let origin = page.map(|p| i64::from(p) * i64::from(SECTION));
        let low = origin[1] - i64::from(below);
        let high = origin[1] + i64::from(SECTION + above);
        let fits = |v: i64| (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&v);
        if !origin
            .iter()
            .all(|o| fits(*o) && fits(o + i64::from(SECTION)))
            || !fits(low)
            || !fits(high)
        {
            return Err(format!(
                "page {page:?} is outside the world: keep cells within the 32-bit range"
            ));
        }
        let [ox, oy, oz] = origin.map(|o| o as i32);
        let span = (SECTION + above + below) as usize;
        let mut blocks = vec![0 as Block; SECTION_CELLS];
        let mut samples = 0u64;
        let mut solid = vec![false; span];
        for lz in 0..SECTION {
            for lx in 0..SECTION {
                let (x, z) = (ox + lx, oz + lz);
                let (centre, weights) = self.biome_weights(x, z);
                let mut cache = Cache::new(self.d.len());
                for (i, s) in solid.iter_mut().enumerate() {
                    let y = f64::from(oy - below) + i as f64;
                    let p = [f64::from(x), y, f64::from(z)];
                    *s = weights
                        .iter()
                        .map(|(b, w)| w * self.eval(self.biomes[*b].terrain, p, &mut cache))
                        .sum::<f64>()
                        > 0.0;
                }
                samples += span as u64;
                let material = self.biomes[centre].material;
                for ly in 0..SECTION {
                    let i = (below + ly) as usize;
                    let here = classify(&solid, i, reach, [x, oy + ly, z]);
                    blocks[index(lx, ly, lz)] =
                        self.material(material, &here, &mut cache).unwrap_or(0);
                }
            }
        }
        Ok(Page {
            page,
            blocks,
            samples,
        })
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

    /// Interior pages of a v1 world match its full columns cell for cell.
    #[test]
    fn interior_pages_match_full_columns() {
        let g = parse(PLAINS, 42, &blocks).unwrap();
        let height = 96;
        let reach = g.reach();
        assert_eq!(reach.above(), 4);
        let mut grass = 0;
        for page in [[0, 0, 0], [-1, 0, 2], [3, 1, -2]] {
            let cube = g.page(page).unwrap();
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
        let ground = g.page([0, -1, 0]).unwrap();
        assert_eq!(ground.get([5, -1, 5]), Some(3), "grass at -1");
        assert_eq!(ground.get([5, -2, 5]), Some(2));
        assert_eq!(ground.get([5, -3, 5]), Some(2));
        assert_eq!(ground.get([5, -4, 5]), Some(1));
        assert_eq!(ground.get([5, 0, 5]), None, "page -1 ends at -1");
        let above = g.page([0, 0, 0]).unwrap();
        assert!(above.blocks.iter().all(|b| *b == 0));
        let island = g.page([0, 3, 0]).unwrap();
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
        let exact = g.page([0, -1, 0]).unwrap();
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
                g.page([0, py, 0]).unwrap().blocks,
                g.page_with([0, py, 0], padded).unwrap().blocks
            );
        }
        // Reading one cell too few above the page's top cells must show:
        // the top grass cell at -1 needs the sky at 0..2 checked.
        let starved = Reach { space: 2, ..reach };
        assert_ne!(
            g.page_with([0, -1, 0], reach).unwrap().blocks,
            g.page_with([0, -1, 0], starved).unwrap().blocks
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
            let cube = g.page([2, page, -3]).unwrap();
            let floor = -centre - 6;
            let roof = -centre + 6;
            let at = |y: i32| {
                g.page([2, y.div_euclid(SECTION), -3])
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
            .page([0, -1, 0])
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
        let first: Vec<Page> = pages.iter().map(|p| a.page(*p).unwrap()).collect();
        for (p, page) in pages.iter().zip(&first).rev() {
            assert_eq!(&b.page(*p).unwrap(), page);
        }
    }

    #[test]
    fn far_pages_and_deep_stacks_say_what_is_wrong() {
        let g = parse(PLAINS, 1, &blocks).unwrap();
        let err = g.page([0, i32::MAX / 32, 0]).unwrap_err();
        assert!(err.contains("outside the world"), "{err}");
        assert!(g.page([0, -(1 << 26), 0]).is_ok());
        let layers = (0..5)
            .map(|_| r#"{"thickness": 256, "material": "dirt"}"#)
            .collect::<Vec<_>>()
            .join(",");
        let deep = format!(
            r#"{{"biomes": [{{"name": "a", "terrain": 1,
               "materials": {{"type": "depth", "layers": [{layers}]}}}}]}}"#
        );
        let err = parse(&deep, 1, &blocks)
            .unwrap()
            .page([0, 0, 0])
            .unwrap_err();
        assert!(err.contains("1280 cells"), "{err}");
    }
}
