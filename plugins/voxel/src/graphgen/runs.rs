//! Sparse columns of a graph's cells, for ground seen from far off: only the
//! heights that might hold something are generated.

use super::cubic::{Bounds, Canvas};
use super::{Cache, Graph};
use crate::grid::Block;

/// Columns sampled together, in cells across.
const TILE: i32 = 32;
/// Heights are proven empty down to stretches this tall.
const SLAB: i32 = 16;

/// Cells `lo..=hi` of one block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub lo: i32,
    pub hi: i32,
    pub id: Block,
}

/// One column's blocks from the bottom up, air left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Runs {
    pub runs: Vec<Run>,
    /// How packed terrain tints its leaves, 0 for their own look.
    pub foliage: Block,
}

impl Runs {
    fn add(&mut self, y: i32, id: Block) {
        match self.runs.last_mut() {
            Some(run) if run.id == id && run.hi == y - 1 => run.hi = y,
            _ => self.runs.push(Run { lo: y, hi: y, id }),
        }
    }

    pub fn sample(&self, y: i32) -> Block {
        self.runs
            .iter()
            .find(|r| r.lo <= y && y <= r.hi)
            .map_or(0, |r| r.id)
    }

    pub fn top(&self) -> Option<i32> {
        self.runs.last().map(|r| r.hi)
    }

    /// Writes one cell, air included.
    pub fn edit(&mut self, y: i32, id: Block) {
        let runs = &mut self.runs;
        let i = runs.partition_point(|r| r.hi < y);
        if let Some(&run) = runs.get(i).filter(|r| r.lo <= y) {
            runs.remove(i);
            if y < run.hi {
                runs.insert(i, Run { lo: y + 1, ..run });
            }
            if y > run.lo {
                runs.insert(i, Run { hi: y - 1, ..run });
            }
        }
        if id != 0 {
            let i = runs.partition_point(|r| r.hi < y);
            runs.insert(i, Run { lo: y, hi: y, id });
        }
    }
}

impl Graph {
    /// Every `stride`th column of `n` by `n` from `x0`, `z0`, rows of x, for
    /// cells `lo..=hi`. Agrees with `page` cell for cell.
    pub fn columns(
        &self,
        seed: u32,
        [x0, z0]: [i32; 2],
        n: i32,
        stride: i32,
        [lo, hi]: [i32; 2],
    ) -> Vec<Runs> {
        let mut out = vec![Runs::default(); (n * n) as usize];
        let (plo, phi) = self.props_span();
        let bounds = Bounds {
            reach: self.reach(),
            props: (plo as i32, phi as i32),
            pad: 0,
            with_props: true,
        };
        let across = (TILE / stride).max(1);
        for tz in (0..n).step_by(across as usize) {
            for tx in (0..n).step_by(across as usize) {
                let (nx, nz) = (across.min(n - tx), across.min(n - tz));
                let from = [x0 + tx * stride, z0 + tz * stride];
                let to = [from[0] + (nx - 1) * stride, from[1] + (nz - 1) * stride];
                for [a, b] in self.occupied(from, to, [lo, hi]) {
                    let mut canvas =
                        Canvas::new([from[0], a, from[1]], [nx, b - a + 1, nz], stride);
                    self.fill(seed, &mut canvas, bounds, &mut 0);
                    for (z, rows) in canvas.planes().enumerate() {
                        let first = (tz as usize + z) * n as usize + tx as usize;
                        let row = &mut out[first..first + nx as usize];
                        for (y, cells) in (a..=b).zip(rows) {
                            for (runs, &id) in row.iter_mut().zip(cells) {
                                if id != 0 {
                                    runs.add(y, id);
                                }
                            }
                        }
                        for (x, runs) in row.iter_mut().enumerate() {
                            if runs.foliage == 0 && !runs.runs.is_empty() {
                                runs.foliage = self.foliage(
                                    from[0] + x as i32 * stride,
                                    from[1] + z as i32 * stride,
                                );
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// The stretches of `lo..=hi` not proven to be air over a box of columns.
    fn occupied(&self, from: [i32; 2], to: [i32; 2], [lo, hi]: [i32; 2]) -> Vec<[i32; 2]> {
        let mut out: Vec<[i32; 2]> = Vec::new();
        let mut over = self.over(from, to, [lo, hi].map(f64::from));
        let mut open = vec![[lo, hi]];
        while let Some([a, b]) = open.pop() {
            if a > b || over.air(f64::from(a), f64::from(b)) {
                continue;
            }
            if b - a < SLAB {
                match out.last_mut() {
                    Some(last) if last[1] == a - 1 => last[1] = b,
                    _ => out.push([a, b]),
                }
                continue;
            }
            let mid = a + (b - a) / 2;
            // The lower half comes off first, so stretches stay in order.
            open.push([mid + 1, b]);
            open.push([a, mid]);
        }
        out
    }

    /// The leaf look of the first domain whose biome here names one.
    fn foliage(&self, x: i32, z: i32) -> Block {
        (0..self.domains.len())
            .map(|d| self.biomes[self.pick(d, f64::from(x), f64::from(z))].foliage)
            .find(|f| *f != 0)
            .unwrap_or(0)
    }

    /// The biome a column's highest land from `lo` to `hi` belongs to.
    pub fn biome_over(&self, [x, z]: [i32; 2], [lo, hi]: [i32; 2]) -> Option<&str> {
        let plan = self.plan(x, z);
        let near = self.near(x, z);
        let mut cache = Cache::new(self.d.len());
        self.occupied([x, z], [x, z], [lo, hi])
            .into_iter()
            .rev()
            .flat_map(|[a, b]| (a..=b).rev())
            .find_map(|y| {
                let p = [x, y, z].map(f64::from);
                let owner = self.owner(&plan, &near, p, &mut cache).0?;
                let biome = self.cell_biome(owner, plan[owner].0, p, &mut cache);
                Some(self.biomes[biome].name.as_str())
            })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::prefab::{Prefab, Prefabs};
    use super::super::{parse_with, tests::blocks};
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    /// Rocks around loose points, with trees, a pool under each and a hut of
    /// a prefab on some. Only general nodes, no notion of an island.
    const ROCKS: &str = r#"{
      "version": 2,
      "exports": {
        "rocks": {"type": "union", "positions": [
          {"type": "import", "name": "big"},
          {"type": "clusters", "reach": 90, "around": {"type": "import", "name": "big"},
           "cluster": {"type": "field", "min": 50, "max": 80, "density": {"type": "anchor", "input": {"type": "distance"}},
             "positions": {"type": "jitter", "magnitude": [0, 25, 0], "positions": {"type": "grid", "spacing": 48, "jitter": 0.5}}}}]},
        "big": {"type": "jitter", "magnitude": [0, 40, 0], "seed": "up", "positions":
          {"type": "offset", "offset": [0, 700, 0], "positions":
            {"type": "occurrence", "density": 0.8, "positions": {"type": "grid", "spacing": 220, "jitter": 0.3}}}}
      },
      "domains": [{"name": "rocks", "transition": 0,
        "climate": {"moisture": 0, "temperature":
          {"type": "positions_cell", "positions": {"type": "import", "name": "rocks"}, "max_distance": 40, "flat": true,
           "returns": "cell_value", "density": {"type": "white_noise", "seed": "kind"}}},
        "biomes": [
          {"name": "wood", "temperature": [-1, 0], "foliage": "frost",
           "terrain": {"type": "import", "name": "rock"}, "materials": {"type": "solidity", "solid": "stone"},
           "props": [{"positions": {"type": "grid", "spacing": 9}, "prop": {"type": "tree", "trunk": "wood", "leaves": "leaves"}}]},
          {"name": "bare", "temperature": [0, 1],
           "terrain": {"type": "import", "name": "rock"},
           "materials": {"type": "solidity", "solid": {"type": "depth", "layers": [{"thickness": 1, "material": "grass"}, {"thickness": 200, "material": "stone"}]}}}]}],
      "structures": [{"name": "hut", "positions":
        {"type": "field", "min": 0, "density": {"type": "white_noise", "seed": "kind"}, "positions": {"type": "import", "name": "rocks"}},
        "rotate": true, "pieces": [{"type": "prefab", "file": "hut.blockworld", "at": [0, 1, 0]}]}]
    }"#;

    pub fn rocks() -> Graph {
        let (text, prefabs) = rocks_text();
        parse_with(&text, 5, &blocks, &prefabs).unwrap()
    }

    pub fn rocks_text() -> (String, Prefabs) {
        let text = ROCKS.replace(
            r#""big": {"#,
            r#""rock": {"type": "positions_cell", "positions": {"type": "import", "name": "rocks"}, "max_distance": 40, "flat": true, "returns": "density",
               "density": {"type": "min", "inputs": [
                 {"type": "sum", "inputs": [{"type": "noise2d", "scale": 20}, {"type": "normalize", "from_min": 0, "from_max": 20, "to_min": 1, "to_max": 0,
                   "input": {"type": "y_override", "value": 0, "input": {"type": "anchor", "input": {"type": "y_override", "value": 0, "input": {"type": "distance"}}}}}]},
                 {"type": "normalize", "from_min": 0, "from_max": 1, "to_min": 3, "to_max": 2, "input": {"type": "anchor", "input": {"type": "y"}}},
                 {"type": "sum", "inputs": [12, {"type": "anchor", "input": {"type": "y"}}]}]}},
            "big": {"#,
        );
        let hut = (0..4)
            .flat_map(|y| [([0, y, 0], 9), ([2, y, 1], 9)])
            .collect();
        let prefabs = Prefabs::from([(
            "hut.blockworld".to_string(),
            Arc::new(Prefab::of(hut).unwrap()),
        )]);
        (text, prefabs)
    }

    #[test]
    fn columns_agree_with_pages_and_their_proofs() {
        let g = rocks();
        let mut seen = BTreeMap::<Block, usize>::new();
        let near = g.positions_named("rocks", [0, 0], [600, 600]).unwrap();
        assert!(near.len() > 8, "{near:?}");
        for at in near.iter().step_by(near.len() / 7) {
            let from = [at[0], at[2]].map(|v| v.div_euclid(32) * 32);
            let runs = g.columns(1, from, 32, 1, [608, 831]);
            let half = g.columns(1, from, 16, 2, [608, 831]);
            for py in 19..26 {
                let page = [from[0] / 32, py, from[1] / 32];
                let made = g.page(1, page).unwrap();
                let lo = page.map(|p| p * 32);
                let clear = g.proven_air(
                    [lo[0], lo[2]],
                    [lo[0] + 31, lo[2] + 31],
                    f64::from(lo[1]),
                    f64::from(lo[1] + 31),
                );
                for x in 0..32 {
                    for y in 0..32 {
                        for z in 0..32 {
                            let block = made.local([x, y, z]);
                            assert!(!clear || block == 0);
                            *seen.entry(block).or_default() += 1;
                            let runs = &runs[(z * 32 + x) as usize];
                            assert_eq!(runs.sample(lo[1] + y), block);
                            if x % 2 == 0 && z % 2 == 0 {
                                let half = &half[(z / 2 * 16 + x / 2) as usize];
                                assert_eq!(half, runs);
                            }
                        }
                    }
                }
            }
        }
        for block in [1, 3, 5, 6, 9] {
            assert!(
                seen.get(&block).is_some_and(|n| *n > 4),
                "{block}: {seen:?}"
            );
        }
    }

    #[test]
    fn a_column_names_the_biome_on_top_and_tints_its_leaves() {
        let g = rocks();
        let mut met = std::collections::BTreeSet::new();
        for [x, _, z] in g.positions_named("rocks", [0, 0], [900, 900]).unwrap() {
            let name = g.biome_over([x, z], [512, 1023]).unwrap();
            let runs = &g.columns(1, [x, z], 1, 1, [512, 1023])[0];
            assert_eq!(runs.foliage, if name == "wood" { 37 } else { 0 });
            met.insert(name.to_string());
        }
        assert_eq!(met.len(), 2);
        assert_eq!(g.biome_over([0, 0], [512, 530]), None);
    }

    #[test]
    fn positions_are_the_same_from_any_box() {
        let g = rocks();
        let whole = g
            .positions_named("rocks", [-700, -700], [700, 700])
            .unwrap();
        assert!(whole.len() > 40);
        let mut parts = Vec::new();
        for x in (-700..700).step_by(70) {
            for z in (-700..700).step_by(70) {
                parts.extend(
                    g.positions_named("rocks", [x, z], [x + 69, z + 69])
                        .unwrap(),
                );
            }
        }
        parts.sort();
        let edge = |p: &&[i32; 3]| p[0] < 700 && p[2] < 700;
        assert_eq!(
            parts,
            whole.iter().filter(edge).copied().collect::<Vec<_>>()
        );
        // The ones around a big point stay in the ring the field keeps.
        let big = g.positions_named("big", [-900, -900], [900, 900]).unwrap();
        for p in whole.iter().filter(|p| !big.contains(p)) {
            assert!(big.iter().any(|b| {
                let d = [0, 1, 2].map(|a| f64::from(p[a] - b[a]));
                (50.0..80.5).contains(&d.iter().map(|d| d * d).sum::<f64>().sqrt())
            }));
        }
        assert_eq!(g.positions_named("nothing", [0, 0], [9, 9]), None);
    }

    #[test]
    fn another_seed_moves_the_points_and_the_same_seed_does_not() {
        let g = rocks();
        let at = |g: &Graph| g.positions_named("rocks", [0, 0], [900, 900]).unwrap();
        let same = g.reseeded(5, &blocks).unwrap();
        assert_eq!(at(&same), at(&g));
        assert_eq!(same.generator_id(), g.generator_id());
        let other = g.reseeded(6, &blocks).unwrap();
        assert_ne!(at(&other), at(&g));
        assert_ne!(other.generator_id(), g.generator_id());
    }

    #[test]
    fn an_edit_splits_and_fills_runs() {
        let mut runs = Runs {
            runs: vec![Run {
                lo: 5,
                hi: 9,
                id: 1,
            }],
            foliage: 0,
        };
        runs.edit(7, 0);
        runs.edit(12, 4);
        assert_eq!([6, 7, 8, 12].map(|y| runs.sample(y)), [1, 0, 1, 4]);
        runs.edit(5, 2);
        assert_eq!([4, 5, 6].map(|y| runs.sample(y)), [0, 2, 1]);
        assert_eq!(runs.top(), Some(12));
    }
}
