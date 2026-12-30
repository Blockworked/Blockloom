//! A graph's land as a surface, for a world made of meshes: overhangs,
//! caves, arches and floating islands with their undersides, none of which
//! one height a spot could say.
//!
//! The lattice is the graph's own whole cells, so a cube world and a mesh of
//! the same graph hold the same land. Each edge between a solid cell and an
//! open one is halved until the surface on it is found, and one vertex a cell
//! is the middle of what its edges found (surface nets), which keeps slopes
//! smooth and a flat floor flat.

use super::field::rows;
use super::{Cache, Graph, Near, Plan};
use crate::Matter;
use std::collections::BTreeMap;

/// The most cells one shell is read from.
pub const MAX_CELLS: i64 = 12_000_000;
/// Halvings of an edge: a two hundredth of a cell.
const NARROW: usize = 8;

/// The surface of a box of a graph's land, closed at the box's sides.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shell {
    /// In the graph's own cells.
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// What lies under each vertex, and how much of it each is, most first.
    /// 0 is unused.
    pub covers: Vec<[(Matter, f32); 3]>,
    /// Wound to face out of the ground.
    pub triangles: Vec<[u32; 3]>,
    /// Columns with water under a roof, which the open water over the land
    /// doesn't reach.
    pub flooded: usize,
}

/// Whether a box of this many cells can be read at all.
pub fn fits(size: [i64; 3]) -> Result<(), String> {
    if size.iter().all(|s| *s > 0) && size.iter().product::<i64>() <= MAX_CELLS {
        return Ok(());
    }
    Err(format!(
        "a solid of {} by {} by {} steps is too big: keep it under {} million, with a longer step or a smaller size",
        size[0],
        size[1],
        size[2],
        MAX_CELLS / 1_000_000
    ))
}

/// A surface moved after the graph made it. What lies under it follows less
/// and less.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shift {
    /// How high it was.
    pub at: f64,
    /// How far up it went.
    pub by: f64,
    /// It has open sky over it. A floor with a roof leaves that in place.
    pub top: bool,
}

/// The surfaces moved at a spot: the highest ground, then a floor under it.
pub type Lift<'a> = &'a (dyn Fn(f64, f64) -> [Option<Shift>; 2] + Sync);

/// The graph's own height that a lifted column shows at `y`.
fn beneath(y: f64, lift: [Option<Shift>; 2]) -> f64 {
    lift.iter().flatten().fold(y, |y, shift| {
        let off = shift.at + shift.by - y;
        let off = if shift.top { off.max(0.0) } else { off.abs() };
        let t = (1.0 - off / (4.0 * shift.by.abs()).max(6.0)).clamp(0.0, 1.0);
        y - shift.by * t * t * (3.0 - 2.0 * t)
    })
}

/// The cells of a box with one more of open air all round.
struct Lattice {
    /// The box itself, last cell included.
    lo: [i32; 3],
    /// Cells a side, the air included.
    n: [usize; 3],
    matter: Vec<Matter>,
}

impl Lattice {
    fn index(&self, [i, j, k]: [usize; 3]) -> usize {
        (k * self.n[1] + j) * self.n[0] + i
    }

    /// The cell at a place of the lattice.
    fn cell(&self, at: [usize; 3]) -> [i32; 3] {
        [0, 1, 2].map(|a| self.lo[a] - 1 + at[a] as i32)
    }

    fn on_edge(&self, at: [usize; 3]) -> bool {
        (0..3).any(|a| at[a] == 0 || at[a] + 1 == self.n[a])
    }
}

/// Asks about points one after another, keeping what neighbours share.
struct Probe<'a> {
    graph: &'a Graph,
    lift: Option<Lift<'a>>,
    whole: [i32; 2],
    plan: Plan,
    spot: [f64; 2],
    near: Near,
    moved: [Option<Shift>; 2],
    cache: Cache,
}

impl<'a> Probe<'a> {
    fn new(graph: &'a Graph, lift: Option<Lift<'a>>) -> Self {
        Self {
            graph,
            lift,
            whole: [i32::MIN; 2],
            plan: Plan::new(),
            spot: [f64::NAN; 2],
            near: graph.near_point(0.0, 0.0),
            moved: [None; 2],
            cache: Cache::new(graph.d.len()),
        }
    }

    /// Whether the ground is solid at any point, props and structures aside.
    fn solid(&mut self, [x, y, z]: [f64; 3]) -> bool {
        if self.spot != [x, z] {
            self.spot = [x, z];
            self.near = self.graph.near_point(x, z);
            self.cache = Cache::new(self.graph.d.len());
            self.moved = self.lift.map_or([None; 2], |lift| lift(x, z));
            let whole = [x, z].map(|v| v.round() as i32);
            if self.whole != whole {
                self.whole = whole;
                self.plan = self.graph.plan(whole[0], whole[1]);
            }
        }
        let p = [x, beneath(y, self.moved), z];
        let owner = self.graph.owner(&self.plan, &self.near, p, &mut self.cache);
        owner.0.is_some()
    }

    /// Where between two neighbouring cells the ground ends, from the solid
    /// one: 0 to 1.
    fn crossing(&mut self, solid: [i32; 3], open: [i32; 3]) -> f32 {
        self.between(solid.map(f64::from), open.map(f64::from)) as f32
    }

    fn between(&mut self, solid: [f64; 3], open: [f64; 3]) -> f64 {
        let at = |t: f64| [0, 1, 2].map(|a| solid[a] + (open[a] - solid[a]) * t);
        let (mut near, mut far) = (0.0, 1.0);
        for _ in 0..NARROW {
            let mid = (near + far) / 2.0;
            if self.solid(at(mid)) {
                near = mid;
            } else {
                far = mid;
            }
        }
        (near + far) / 2.0
    }
}

impl Graph {
    /// The floor nearest a height at a spot, no further off than `within`.
    pub fn floor_near(&self, [x, z]: [f64; 2], y: f64, within: i32) -> Option<f64> {
        let mut probe = Probe::new(self, None);
        let from = y.floor() as i32;
        let mut floor = |below: i32| {
            let [lo, hi] = [below, below + 1].map(f64::from);
            (probe.solid([x, lo, z]) && !probe.solid([x, hi, z]))
                .then(|| lo + probe.between([x, lo, z], [x, hi, z]))
        };
        (0..=within).find_map(|d| floor(from - d).or_else(|| floor(from + d)))
    }

    /// How high the ground under an open cell reaches.
    pub fn rest(&self, [x, y, z]: [i32; 3]) -> f64 {
        let middle = f64::from(y) - 0.5;
        let spot = [x, z].map(f64::from);
        self.floor_near(spot, middle, 0).unwrap_or(middle)
    }

    /// The surface of the land in the cells `lo..=hi`. `flows` tells water
    /// from ground, and `lift` moves the land's top.
    pub fn shell(
        &self,
        lo: [i32; 3],
        hi: [i32; 3],
        flows: &(dyn Fn(Matter) -> bool + Sync),
        lift: Option<Lift>,
    ) -> Result<Shell, String> {
        let size = [0, 1, 2].map(|a| i64::from(hi[a]) - i64::from(lo[a]) + 1);
        fits(size)?;
        let reach = self.page_bounds()?.reach;
        let [sx, sy, sz] = size.map(|s| s as usize);
        // Planes along Z, each on its own, with its flooded columns.
        let planes: Vec<(Vec<Matter>, usize)> = rows(sz, |k| {
            let z = lo[2] + k as i32;
            let mut probe = Probe::new(self, lift);
            let mut plane = vec![0; sx * sy];
            let mut flooded = 0;
            for i in 0..sx {
                let x = lo[0] + i as i32;
                let moved = lift.map_or([None; 2], |lift| lift(f64::from(x), f64::from(z)));
                let by: f64 = moved.iter().flatten().map(|m| m.by.abs()).sum();
                let pad = if by > 0.0 { by.ceil() as i32 + 1 } else { 0 };
                let (from, to) = (lo[1] - pad, hi[1] + 1 + pad);
                let strip = self.strip(x, z, from, to, reach, &mut 0);
                let ground = |y: i32| Some(strip.block(y)).filter(|m| *m != 0 && !flows(*m));
                let mut roof = false;
                let mut wet = false;
                for j in (0..sy).rev() {
                    let y = lo[1] + j as i32;
                    let here = match moved {
                        [None, None] => strip.owner(y).and_then(|_| ground(y)),
                        _ if probe.solid([x, y, z].map(f64::from)) => {
                            let at = beneath(f64::from(y), moved).round() as i32;
                            let at = at.clamp(from + 1, to - 2);
                            // Between two cells it takes whichever is ground.
                            [at, at - 1, at + 1].into_iter().find_map(ground)
                        }
                        _ => None,
                    };
                    roof |= here.is_some();
                    wet |= roof && here.is_none() && flows(strip.block(y));
                    plane[j * sx + i] = here.unwrap_or(0);
                }
                flooded += usize::from(wet);
            }
            vec![(plane, flooded)]
        });
        let mut lattice = Lattice {
            lo,
            n: [sx + 2, sy + 2, sz + 2],
            matter: vec![0; (sx + 2) * (sy + 2) * (sz + 2)],
        };
        for (k, (plane, _)) in planes.iter().enumerate() {
            for (j, line) in plane.chunks_exact(sx).enumerate() {
                let from = lattice.index([1, j + 1, k + 1]);
                lattice.matter[from..from + sx].copy_from_slice(line);
            }
        }
        let mut shell = self.net(&lattice, lift);
        shell.flooded = planes.iter().map(|(_, n)| n).sum();
        Ok(shell)
    }

    fn net(&self, lattice: &Lattice, lift: Option<Lift>) -> Shell {
        let [nx, ny, nz] = lattice.n;
        let solid = |at: [usize; 3]| lattice.matter[lattice.index(at)] != 0;
        // One slice of cells at a time: where each edge from a cell along an
        // axis is crossed.
        let crossed: Vec<(u64, f32)> = rows(nz, |k| {
            let mut probe = Probe::new(self, lift);
            let mut out = Vec::new();
            for j in 0..ny {
                for i in 0..nx {
                    let at = [i, j, k];
                    let here = solid(at);
                    for axis in 0..3 {
                        let mut to = at;
                        to[axis] += 1;
                        if to[axis] >= lattice.n[axis] || solid(to) == here {
                            continue;
                        }
                        let (from, open) = if here { (at, to) } else { (to, at) };
                        // The box's sides are cut straight.
                        let t = match lattice.on_edge(open) {
                            true => 0.0,
                            false => probe.crossing(lattice.cell(from), lattice.cell(open)),
                        };
                        let t = if here { t } else { 1.0 - t };
                        out.push(((lattice.index(at) * 3 + axis) as u64, t));
                    }
                }
            }
            out
        });

        // The cube with its lowest corner at a cell holds one vertex.
        let mut sums: BTreeMap<usize, ([f32; 3], f32)> = BTreeMap::new();
        let step = [1, nx, nx * ny];
        for (edge, t) in &crossed {
            let (at, axis) = ((edge / 3) as usize, (edge % 3) as usize);
            let place = [at % nx, at / nx % ny, at / (nx * ny)];
            let mut p = place.map(|v| v as f32);
            p[axis] += t;
            let [b, c] = [(axis + 1) % 3, (axis + 2) % 3];
            for (db, dc) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                if place[b] < db || place[c] < dc {
                    continue;
                }
                let cube = at - db * step[b] - dc * step[c];
                let (sum, count) = sums.entry(cube).or_default();
                for a in 0..3 {
                    sum[a] += p[a];
                }
                *count += 1.0;
            }
        }
        let numbers: BTreeMap<usize, u32> = sums.keys().copied().zip(0..).collect();
        let origin = lattice.lo.map(|v| v as f32 - 1.0);
        let mut shell = Shell::default();
        for (cube, (sum, count)) in &sums {
            shell
                .positions
                .push([0, 1, 2].map(|a| origin[a] + sum[a] / count));
            shell.covers.push(lattice.covers(*cube));
        }
        for (edge, _) in &crossed {
            let (at, axis) = ((edge / 3) as usize, (edge % 3) as usize);
            let [b, c] = [(axis + 1) % 3, (axis + 2) % 3];
            let around = [(1, 1), (0, 1), (0, 0), (1, 0)].map(|(db, dc)| {
                let back = db * step[b] + dc * step[c];
                at.checked_sub(back).and_then(|cube| numbers.get(&cube))
            });
            let [Some(p), Some(q), Some(r), Some(s)] = around else {
                continue;
            };
            let mut quad = [*p, *q, *r, *s];
            if lattice.matter[at] == 0 {
                quad.reverse();
            }
            // Split along the shorter way across, which folds less.
            let far = |a: u32, b: u32| {
                let [a, b] = [a, b].map(|v| shell.positions[v as usize]);
                (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>()
            };
            let [p, q, r, s] = quad;
            let split = if far(p, r) <= far(q, s) {
                [[p, q, r], [p, r, s]]
            } else {
                [[q, r, s], [q, s, p]]
            };
            shell.triangles.extend(split);
        }
        shell.normals = normals(&shell.positions, &shell.triangles);
        shell
    }
}

impl Lattice {
    /// What the solid corners of a cube are made of.
    fn covers(&self, cube: usize) -> [(Matter, f32); 3] {
        let [nx, ny, _] = self.n;
        let mut found: Vec<(Matter, f32)> = Vec::new();
        for corner in 0..8 {
            let at = cube + (corner & 1) + ((corner >> 1) & 1) * nx + (corner >> 2) * nx * ny;
            let m = self.matter.get(at).copied().unwrap_or(0);
            // Only the ground's own skin shows: a cell with more of the
            // same land over it is under it.
            let buried = self.matter.get(at + nx).is_some_and(|up| *up != 0);
            if m == 0 {
                continue;
            }
            let share = if buried { 0.15 } else { 1.0 };
            match found.iter_mut().find(|(f, _)| *f == m) {
                Some((_, n)) => *n += share,
                None => found.push((m, share)),
            }
        }
        found.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let sum: f32 = found.iter().take(3).map(|(_, n)| n).sum();
        let mut out = [(0, 0.0); 3];
        for (slot, (m, n)) in out.iter_mut().zip(found) {
            *slot = (m, n / sum.max(1e-6));
        }
        out
    }
}

/// Each vertex's normal, from the faces around it by how big they are.
fn normals(positions: &[[f32; 3]], triangles: &[[u32; 3]]) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0f32; 3]; positions.len()];
    for t in triangles {
        let [a, b, c] = t.map(|v| positions[v as usize]);
        let (u, v) = (
            [0, 1, 2].map(|k| b[k] - a[k]),
            [0, 1, 2].map(|k| c[k] - a[k]),
        );
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        for v in t {
            for k in 0..3 {
                out[*v as usize][k] += n[k];
            }
        }
    }
    for n in &mut out {
        let long = n.iter().map(|v| v * v).sum::<f32>().sqrt();
        *n = if long > 1e-12 {
            n.map(|v| v / long)
        } else {
            [0.0, 1.0, 0.0]
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::parse;
    use super::super::tests::blocks;
    use super::*;

    fn shell(text: &str, lo: [i32; 3], hi: [i32; 3]) -> Shell {
        let water = blocks("water").unwrap();
        parse(text, 3, &blocks)
            .unwrap()
            .shell(lo, hi, &|m| m == water, None)
            .unwrap()
    }

    /// Every edge of a closed surface is walked once each way.
    fn open_edges(shell: &Shell) -> usize {
        let mut edges: BTreeMap<(u32, u32), i32> = BTreeMap::new();
        for [a, b, c] in &shell.triangles {
            for (p, q) in [(a, b), (b, c), (c, a)] {
                *edges.entry((*p.min(q), *p.max(q))).or_default() += if p < q { 1 } else { -1 };
            }
        }
        edges.values().filter(|n| **n != 0).count()
    }

    fn volume(shell: &Shell) -> f64 {
        let six = shell.triangles.iter().map(|t| {
            let [a, b, c] = t.map(|v| shell.positions[v as usize].map(f64::from));
            a[0] * (b[1] * c[2] - b[2] * c[1])
                + a[1] * (b[2] * c[0] - b[0] * c[2])
                + a[2] * (b[0] * c[1] - b[1] * c[0])
        });
        six.sum::<f64>() / 6.0
    }

    /// A ball, 9.3 across the middle each way.
    const BALL: &str = r#"{"version": 2, "climate": {"temperature": 0, "moisture": 0},
      "biomes": [{"name": "ball", "materials": "stone", "terrain": {"type": "sum", "inputs": [9.3,
        {"type": "multiply", "inputs": [-1, {"type": "distance", "point": [0, 0, 0]}]}]}}]}"#;

    #[test]
    fn a_ball_is_round_closed_and_faces_out() {
        let text = BALL.replace(
            r#"{"type": "distance", "point": [0, 0, 0]}"#,
            r#"{"type": "positions_cell", "positions": {"type": "list", "points": [[0, 0, 0]]}, "max_distance": 32, "default": 32}"#,
        );
        let ball = shell(&text, [-14; 3], [14; 3]);
        for (p, n) in ball.positions.iter().zip(&ball.normals) {
            let r = p.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!((r - 9.3).abs() < 0.12, "{r} at {p:?}");
            let out: f32 = (0..3).map(|k| p[k] * n[k] / r).sum();
            assert!(out > 0.97, "{out} at {p:?}");
        }
        assert_eq!(open_edges(&ball), 0);
        let true_volume = 4.0 / 3.0 * std::f64::consts::PI * 9.3f64.powi(3);
        assert!(
            (volume(&ball) / true_volume - 1.0).abs() < 0.02,
            "{}",
            volume(&ball)
        );
        assert!(
            ball.covers
                .iter()
                .all(|c| c[0] == (blocks("stone").unwrap(), 1.0))
        );
    }

    /// A flat land at 10.4 with a slab of rock over it from 18 to 24, grass
    /// on top of either, and water to 12.
    const SHELF: &str = r#"{"version": 2, "climate": {"temperature": 0, "moisture": 0},
      "biomes": [{"name": "shelf",
        "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
            {"type": "depth", "layers": [{"thickness": 2, "material": "grass"}]}, "stone"]},
          "empty": {"type": "horizontal", "top": 12.25, "material": "water"}},
        "terrain": {"type": "max", "inputs": [
          {"type": "sum", "inputs": [10.4, {"type": "multiply", "inputs": [-1, {"type": "y"}]}]},
          {"type": "min", "inputs": [
             {"type": "sum", "inputs": [{"type": "y"}, -18]},
             {"type": "sum", "inputs": [24, {"type": "multiply", "inputs": [-1, {"type": "y"}]}]},
             {"type": "sum", "inputs": [{"type": "x"}, -8]}]}]}}]}"#;

    #[test]
    fn an_overhang_keeps_its_underside() {
        let land = shell(SHELF, [0, 0, 0], [31, 31, 15]);
        assert_eq!(open_edges(&land), 0);
        let at = |y: f32| {
            let inner = |p: &&[f32; 3]| p[0] > 12.0 && p[0] < 28.0 && p[2] > 3.0 && p[2] < 12.0;
            let near = land.positions.iter().filter(inner);
            near.filter(|p| (p[1] - y).abs() < 0.02).count()
        };
        assert!(at(10.4) > 50 && at(18.0) > 50 && at(24.0) > 50);
        let grass = blocks("grass").unwrap();
        for (p, c) in land.positions.iter().zip(&land.covers) {
            let inner = p[0] > 12.0 && p[0] < 28.0 && p[2] > 3.0 && p[2] < 12.0;
            if inner && ((p[1] - 24.0).abs() < 0.02 || (p[1] - 10.4).abs() < 0.02) {
                assert_eq!(c[0].0, grass, "{p:?} {c:?}");
            }
        }
        // The low ground is wet under the shelf as beside it.
        assert_eq!(land.flooded, 23 * 16);
        // The same seed is the same surface, and too much of it is refused.
        assert_eq!(shell(SHELF, [0, 0, 0], [31, 31, 15]), land);
        let huge = parse(SHELF, 3, &blocks).unwrap();
        assert!(
            huge.shell([0; 3], [999; 3], &|_| false, None)
                .unwrap_err()
                .contains("too big")
        );
    }

    #[test]
    fn a_lifted_top_leaves_what_is_deep_alone() {
        let graph = parse(SHELF, 3, &blocks).unwrap();
        // The shelf's top, moved up 2.5 in one half of the box.
        let lift = |x: f64, z: f64| {
            let up = (x > 12.0 && z > 7.5).then_some(Shift {
                at: 24.0,
                by: 2.5,
                top: true,
            });
            // The floor under it, dug in the other half.
            let down = (x > 12.0 && z < 7.5).then_some(Shift {
                at: 10.4,
                by: -1.5,
                top: false,
            });
            [up, down]
        };
        let water = blocks("water").unwrap();
        let land = graph
            .shell([0; 3], [31, 31, 15], &|m| m == water, Some(&lift))
            .unwrap();
        assert_eq!(open_edges(&land), 0);
        let near = |y: f32, z: [f32; 2]| {
            let inner = |p: &&[f32; 3]| p[0] > 16.0 && p[0] < 28.0 && p[2] > z[0] && p[2] < z[1];
            let near = land.positions.iter().filter(inner);
            near.filter(|p| (p[1] - y).abs() < 0.02).count()
        };
        assert!(near(26.5, [9.0, 13.0]) > 30 && near(24.0, [2.0, 6.0]) > 30);
        assert_eq!(near(24.0, [9.0, 13.0]), 0);
        // The ground far under it doesn't follow, and one floor dug out
        // leaves the roof over it.
        assert!(near(10.4, [9.0, 13.0]) > 30 && near(8.9, [2.0, 6.0]) > 30);
        assert!(near(18.0, [2.0, 6.0]) > 30);
        assert_eq!(
            graph.floor_near([20.0, 3.0], 12.0, 4).unwrap().round(),
            10.0
        );
        assert!((graph.rest([20, 24, 3]) - 24.0).abs() < 0.01);
        assert_eq!(graph.floor_near([20.0, 3.0], 15.0, 2), None);
    }
}
