//! A graph's land for a world without cells: how high the ground lies at any
//! point, to a fraction of a cell, what covers it and the water over it.
//!
//! A cube world blends biomes from a ring of samples around each column,
//! which is plenty once heights are rounded to whole cells and shows as
//! terraces where they aren't. Here a whole grid is read at once, so biomes
//! are blended by smoothing the map of them instead.

use super::{Cache, Graph, Here, Near, Plan, Proof};
use crate::Matter;
use std::collections::BTreeSet;

/// Stretches this short are read cell by cell.
const PROVEN: i32 = 6;
/// Steps of the search for where the ground ends inside a cell.
const NARROW: usize = 14;
/// How far over the ground its water is looked for.
const FILM: f64 = 1e-3;

/// A grid of points to read, west to east and then north to south.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub origin: [f64; 2],
    pub step: [f64; 2],
    pub size: [usize; 2],
}

impl Frame {
    pub fn at(&self, i: usize, j: usize) -> [f64; 2] {
        [
            self.origin[0] + i as f64 * self.step[0],
            self.origin[1] + j as f64 * self.step[1],
        ]
    }
}

/// The land at one point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    /// Where the ground ends.
    pub height: f64,
    /// What covers it and how much of it each is, most first. 0 is unused.
    pub cover: [(Matter, f32); 3],
    /// What lies over the ground, 0 for air, and how high that reaches.
    pub over: Matter,
    pub level: f64,
    /// Another domain's ground, or its own again, lies under open space
    /// here, which one height a point can't say.
    pub hollow: bool,
}

/// Which parts of a graph to read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// The lowest height looked at, and one past the highest.
    pub within: [i32; 2],
    /// Whether caves cut the ground open where they reach it.
    pub caves: bool,
    /// Whether to look for ground under open space, which costs as much as
    /// finding the ground itself.
    pub hollows: bool,
}

/// How much of each biome is around every point of a grid, one domain.
struct Weights {
    centre: Vec<u16>,
    /// Each biome met, with its share at every point.
    of: Vec<(usize, Vec<f32>)>,
}

impl Weights {
    fn at(&self, k: usize) -> (usize, Vec<(usize, f64)>) {
        let own = usize::from(self.centre[k]);
        if self.of.is_empty() {
            return (own, vec![(own, 1.0)]);
        }
        let near = self.of.iter().map(|(b, w)| (*b, f64::from(w[k])));
        (own, near.filter(|(_, w)| *w > 1e-4).collect())
    }
}

/// Running mean over `2 r + 1` points of each line of `n`, the ends held.
fn smooth(
    values: &mut [f32],
    n: usize,
    stride: usize,
    lines: impl Iterator<Item = usize>,
    r: usize,
) {
    if r == 0 {
        return;
    }
    let mut line = vec![0.0f64; n];
    for start in lines {
        for (k, v) in line.iter_mut().enumerate() {
            *v = f64::from(values[start + k * stride]);
        }
        let held = |k: isize| line[k.clamp(0, n as isize - 1) as usize];
        let r = r as isize;
        let mut sum: f64 = (-r..=r).map(held).sum();
        for k in 0..n {
            values[start + k * stride] = (sum / (2 * r + 1) as f64) as f32;
            let k = k as isize;
            sum += held(k + r + 1) - held(k - r);
        }
    }
}

/// Runs `row` over `0..rows` on every core and joins the answers in order.
pub(crate) fn rows<T: Send>(rows: usize, row: impl Fn(usize) -> Vec<T> + Sync) -> Vec<T> {
    #[cfg(target_arch = "wasm32")]
    let workers = 1;
    #[cfg(not(target_arch = "wasm32"))]
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(16));
    if workers < 2 || rows < 2 {
        return (0..rows).flat_map(row).collect();
    }
    // Rows are dealt out in turn, as one corner can cost more than another.
    let mut dealt: Vec<Vec<Vec<T>>> = std::thread::scope(|scope| {
        let row = &row;
        let hands: Vec<_> = (0..workers)
            .map(|w| scope.spawn(move || (w..rows).step_by(workers).map(row).collect::<Vec<_>>()))
            .collect();
        hands
            .into_iter()
            .map(|hand| hand.join().expect("a row of land can always be read"))
            .collect()
    });
    let mut each: Vec<_> = dealt.iter_mut().map(|hand| hand.drain(..)).collect();
    (0..rows)
        .flat_map(|j| each[j % workers].next().expect("every row was dealt"))
        .collect()
}

impl Graph {
    fn weights(&self, d: usize, frame: &Frame) -> Weights {
        let domain = &self.domains[d];
        let [nx, nz] = frame.size;
        if domain.transition == 0 || domain.biomes.len() < 2 {
            let centre = rows(nz, |j| {
                (0..nx)
                    .map(|i| {
                        let [x, z] = frame.at(i, j);
                        self.pick(d, x, z) as u16
                    })
                    .collect()
            });
            return Weights {
                centre,
                of: Vec::new(),
            };
        }
        // Two running means of half the reach each fall off evenly over
        // all of it.
        let reach = [0, 1].map(|a| {
            let cells = f64::from(domain.transition) / frame.step[a].abs().max(1e-6) / 2.0;
            (cells.round() as usize).min(512)
        });
        let pad = reach.map(|r| 2 * r);
        let wide = Frame {
            origin: [0, 1].map(|a| frame.origin[a] - pad[a] as f64 * frame.step[a]),
            size: [nx + 2 * pad[0], nz + 2 * pad[1]],
            ..*frame
        };
        let [wx, wz] = wide.size;
        let picks: Vec<u16> = rows(wz, |j| {
            (0..wx)
                .map(|i| {
                    let [x, z] = wide.at(i, j);
                    self.pick(d, x, z) as u16
                })
                .collect()
        });
        let inner = |j: usize| (j + pad[1]) * wx + pad[0]..(j + pad[1]) * wx + pad[0] + nx;
        let centre = (0..nz).flat_map(|j| picks[inner(j)].iter().copied());
        let met: BTreeSet<u16> = picks.iter().copied().collect();
        let mut of = Vec::new();
        if met.len() > 1 {
            for b in met {
                let mut share: Vec<f32> = picks.iter().map(|p| f32::from(*p == b)).collect();
                for _ in 0..2 {
                    smooth(&mut share, wx, 1, (0..wz).map(|j| j * wx), reach[0]);
                    smooth(&mut share, wz, wx, 0..wx, reach[1]);
                }
                let share = (0..nz).flat_map(|j| share[inner(j)].iter().copied());
                of.push((usize::from(b), share.collect()));
            }
        }
        Weights {
            centre: centre.collect(),
            of,
        }
    }

    /// The land at every point of `frame`, or nothing where no ground is.
    pub fn field(&self, frame: &Frame, reading: &Reading) -> Vec<Option<Spot>> {
        let weights: Vec<Weights> = (0..self.domains.len())
            .map(|d| self.weights(d, frame))
            .collect();
        rows(frame.size[1], |j| {
            (0..frame.size[0])
                .map(|i| {
                    let k = j * frame.size[0] + i;
                    let plan: Plan = weights.iter().map(|w| w.at(k)).collect();
                    self.spot(frame.at(i, j), &plan, reading)
                })
                .collect()
        })
    }

    /// The land at one point on its own. Where biomes meet they are blended
    /// from the few samples a cube world takes, as smoothing the map of them
    /// for each lone point would cost hundreds.
    pub fn land_at(&self, x: f64, z: f64, reading: &Reading) -> Option<Spot> {
        let whole = |v: f64| v.round() as i32;
        self.spot([x, z], &self.plan(whole(x), whole(z)), reading)
    }

    fn spot(&self, [x, z]: [f64; 2], plan: &Plan, reading: &Reading) -> Option<Spot> {
        let mut cache = Cache::new(self.d.len());
        let mut near = self.near_point(x, z);
        if !reading.caves {
            near.caves.clear();
        }
        let [from, to] = reading.within;
        let (top, owner) = self.highest([x, z], plan, &near, [from, to], &mut cache)?;
        let height = self.edge([x, z], top, plan, &near, &mut cache);
        let mut cover = [(0, 0.0f32); 3];
        let wet = (!near.rivers.is_empty())
            .then(|| self.owner(plan, &near, [x, height - FILM, z], &mut cache).1)
            .flatten();
        match wet {
            Some(bed) => cover[0] = (bed, 1.0),
            None => self.covers([x, height, z], owner, plan, &mut cache, &mut cover),
        }
        let (over, level) = self.fill_over([x, height, z], to, plan, &near, &mut cache);
        let hollow = reading.hollows && {
            // Down through this run of ground, then whether more lies below.
            let mut y = top;
            while y > from
                && self
                    .owner(plan, &near, [x, f64::from(y), z], &mut cache)
                    .0
                    .is_some()
            {
                y -= 1;
            }
            y > from
                && self
                    .highest([x, z], plan, &near, [from, y], &mut cache)
                    .is_some()
        };
        Some(Spot {
            height,
            cover,
            over,
            level,
            hollow,
        })
    }

    /// The highest whole height that is solid, and the domain it is in.
    fn highest(
        &self,
        [x, z]: [f64; 2],
        plan: &Plan,
        near: &Near,
        [from, to]: [i32; 2],
        cache: &mut Cache,
    ) -> Option<(i32, usize)> {
        let mut open = vec![(from, to, 0)];
        while let Some((a, b, domain)) = open.pop() {
            if a >= b {
                continue;
            }
            match self.prove(plan, near, [x, z], [a, b], cache, domain) {
                Proof::Air { .. } => {}
                Proof::Solid(d) => return Some((b - 1, d)),
                Proof::SampleFrom(d) if b - a > PROVEN => {
                    let mid = a + (b - a) / 2;
                    open.extend([(a, mid, d), (mid, b, d)]);
                }
                Proof::SampleFrom(d) => {
                    let hit = (a..b).rev().find_map(|y| {
                        let p = [x, f64::from(y), z];
                        Some((y, self.owner_from(plan, near, p, cache, d).0?))
                    });
                    if hit.is_some() {
                        return hit;
                    }
                }
            }
        }
        None
    }

    /// Where the ground that is solid at `top` and open one above it ends.
    fn edge(&self, [x, z]: [f64; 2], top: i32, plan: &Plan, near: &Near, cache: &mut Cache) -> f64 {
        let (mut lo, mut hi) = (f64::from(top), f64::from(top) + 1.0);
        for _ in 0..NARROW {
            let mid = (lo + hi) / 2.0;
            if self.owner(plan, near, [x, mid, z], cache).0.is_some() {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo + hi) / 2.0
    }

    /// What each biome around a point puts on its ground.
    fn covers(
        &self,
        p: [f64; 3],
        owner: usize,
        plan: &Plan,
        cache: &mut Cache,
        out: &mut [(Matter, f32); 3],
    ) {
        let (centre, weights) = &plan[owner];
        let here = Here {
            p,
            solid: true,
            depth: 1,
            depth_up: i32::MAX,
            space: i32::MAX,
        };
        let mut found: Vec<(Matter, f32)> = Vec::with_capacity(weights.len());
        for (b, w) in weights {
            // An overlay takes the point whatever its neighbours are.
            let biome = self.cell_biome(
                owner,
                if weights.len() == 1 { *centre } else { *b },
                p,
                cache,
            );
            let block = self
                .material(self.biomes[biome].material, &here, cache)
                .unwrap_or(0);
            match found.iter_mut().find(|(m, _)| *m == block) {
                Some((_, share)) => *share += *w as f32,
                None => found.push((block, *w as f32)),
            }
        }
        found.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let sum: f32 = found.iter().take(3).map(|(_, w)| w).sum();
        for (slot, (block, w)) in out.iter_mut().zip(found) {
            *slot = (block, w / sum.max(1e-6));
        }
    }

    /// What lies over the ground, and how high it reaches.
    fn fill_over(
        &self,
        [x, ground, z]: [f64; 3],
        to: i32,
        plan: &Plan,
        near: &Near,
        cache: &mut Cache,
    ) -> (Matter, f64) {
        let mut fill = |y: f64| self.fill_point([x, y, z], plan, near, cache);
        let over = fill(ground + FILM);
        if over == 0 {
            return (0, ground);
        }
        // Doubling, then halving: a lake can be deep.
        let (mut wet, mut step) = (ground + FILM, 1.0);
        let top = f64::from(to);
        let mut dry = loop {
            let y = (wet + step).min(top);
            if fill(y) != over {
                break y;
            }
            wet = y;
            if y >= top {
                break top;
            }
            step *= 2.0;
        };
        while dry - wet > 1e-3 {
            let mid = (wet + dry) / 2.0;
            if fill(mid) == over {
                wet = mid;
            } else {
                dry = mid;
            }
        }
        (over, (wet + dry) / 2.0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse;
    use super::super::tests::blocks;
    use super::*;

    const READ: Reading = Reading {
        within: [0, 128],
        caves: false,
        hollows: true,
    };

    fn graph(text: &str, seed: i64) -> Graph {
        parse(text, seed, &blocks).unwrap()
    }

    /// Two lands of different height under one sea, side by side.
    const COAST: &str = r#"{"version": 2, "transition": 12,
      "climate": {"temperature": {"type": "multiply", "inputs": [{"type": "x"}, 0.01]}, "moisture": 0},
      "biomes": [
        {"name": "low", "temperature": [-9, 0], "terrain": {"type": "sum", "inputs": [20.25, {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
         "materials": {"type": "solidity", "solid": "sand", "empty": {"type": "horizontal", "top": 24, "material": "water"}}},
        {"name": "high", "temperature": [0, 9], "terrain": {"type": "sum", "inputs": [40.5, {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
         "materials": {"type": "solidity", "solid": "grass", "empty": {"type": "horizontal", "top": 24, "material": "water"}}}
      ]}"#;

    fn block(name: &str) -> Matter {
        blocks(name).unwrap()
    }

    #[test]
    fn heights_keep_their_fractions_and_water_its_level() {
        let g = graph(COAST, 1);
        let low = g.land_at(-80.0, 3.5, &READ).unwrap();
        assert!((low.height - 20.25).abs() < 1e-3, "{low:?}");
        assert_eq!(low.over, block("water"));
        assert!((low.level - 24.0).abs() < 2e-3, "{low:?}");
        assert_eq!(low.cover[0], (block("sand"), 1.0));
        let high = g.land_at(80.0, 3.5, &READ).unwrap();
        assert!((high.height - 40.5).abs() < 1e-3);
        assert_eq!((high.over, high.level), (0, high.height));
    }

    #[test]
    fn lands_meet_in_a_slope_without_steps() {
        let g = graph(COAST, 1);
        let frame = Frame {
            origin: [-20.0, 0.0],
            step: [0.5; 2],
            size: [81, 3],
        };
        let field = g.field(&frame, &READ);
        let line: Vec<Spot> = field[81..162].iter().map(|s| s.unwrap()).collect();
        assert!((line[0].height - 20.25).abs() < 1e-3 && (line[80].height - 40.5).abs() < 1e-3);
        let rises: Vec<f64> = line.windows(2).map(|w| w[1].height - w[0].height).collect();
        assert!(rises.iter().all(|r| *r >= -1e-3), "it never dips");
        // 20 metres up over 24: no single half metre takes a big part of it.
        let most = rises.iter().copied().fold(0.0, f64::max);
        assert!(most < 1.2, "{most}");
        // Both covers show where the lands meet.
        assert!(line.iter().any(|s| s.cover[1].1 > 0.3));
        for s in &line {
            assert!((s.cover.iter().map(|c| c.1).sum::<f32>() - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn a_grid_and_whole_columns_agree_on_the_ground() {
        let text = include_str!(
            "../../../plugins/voxel/samples/mini-survival/assets/worlds/survival.blockgen"
        );
        let any = |name: &str| {
            Ok(if name == "air" {
                0
            } else {
                1 + name.len() as Matter
            })
        };
        let g = parse(text, 7, &any).unwrap();
        let read = Reading {
            within: [0, 160],
            ..READ
        };
        let frame = Frame {
            origin: [-40.0, -40.0],
            step: [1.0; 2],
            size: [80; 2],
        };
        let field = g.field(&frame, &read);
        let (mut near, mut all) = (0, 0);
        for (k, spot) in field.iter().enumerate() {
            let (x, z) = ((k % 80) as i32 - 40, (k / 80) as i32 - 40);
            let (Some(spot), Some(ground)) = (spot, g.ground(x, z, read.within)) else {
                continue;
            };
            all += 1;
            near += usize::from((spot.height - f64::from(ground.top) - 0.5).abs() < 2.0);
        }
        assert!(all > 6000 && near * 100 > all * 97, "{near} of {all}");
    }

    #[test]
    fn stacked_land_is_told_apart_from_plain_ground() {
        let g = graph(
            r#"{"version": 2, "domains": [
              {"name": "isle", "priority": 1, "climate": {"temperature": 0, "moisture": 0}, "biomes": [{"name": "i",
                "terrain": {"type": "min", "inputs": [
                  {"type": "sum", "inputs": [80, {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
                  {"type": "sum", "inputs": [{"type": "y"}, -70]},
                  {"type": "sum", "inputs": [10, {"type": "multiply", "inputs": [-1, {"type": "abs", "input": {"type": "x"}}]}]}]},
                "materials": "grass"}]},
              {"name": "land", "climate": {"temperature": 0, "moisture": 0}, "biomes": [{"name": "l",
                "terrain": {"type": "sum", "inputs": [30, {"type": "multiply", "inputs": [{"type": "y"}, -1]}]}, "materials": "stone"}]}]}"#,
            1,
        );
        let under = g.land_at(0.0, 0.0, &READ).unwrap();
        assert!(
            under.hollow && (under.height - 80.0).abs() < 1e-2,
            "{under:?}"
        );
        let beside = g.land_at(40.0, 0.0, &READ).unwrap();
        assert!(!beside.hollow && (beside.height - 30.0).abs() < 1e-2);
    }

    #[test]
    fn a_river_cuts_its_bed_to_a_fraction_and_carries_water() {
        let g = graph(
            r#"{"version": 2, "transition": 0, "climate": {"temperature": 0, "moisture": 0},
              "biomes": [{"name": "l", "terrain": {"type": "sum", "inputs": [
                 {"type": "multiply", "inputs": [{"type": "x"}, 0.1]}, 60, {"type": "multiply", "inputs": [{"type": "y"}, -1]}]}, "materials": {"type": "solidity", "solid": "stone"}}],
              "rivers": [{"height": {"type": "sum", "inputs": [{"type": "multiply", "inputs": [{"type": "x"}, 0.1]}, 60]},
                 "sea": 20, "spacing": 32, "width": [4, 8], "depth": 4, "water": {"depth": 2}, "bed": "sand"}]}"#,
            3,
        );
        let frame = Frame {
            origin: [0.0; 2],
            step: [0.5; 2],
            size: [200; 2],
        };
        let field = g.field(&frame, &READ);
        let wet: Vec<&Spot> = field.iter().flatten().filter(|s| s.over != 0).collect();
        assert!(wet.len() > 500, "{}", wet.len());
        assert!(wet.iter().all(|s| s.level > s.height));
        let deep = wet
            .iter()
            .filter(|s| (s.level - s.height - 2.0).abs() < 0.02);
        assert!(deep.count() * 3 > wet.len(), "its bed is flat across");
        assert!(wet.iter().any(|s| s.cover[0].0 == block("sand")));
    }
}
