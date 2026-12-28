//! Where a mob can stand in a voxel world, how it moves between cells, and
//! the walk graph that routes search before they search cells.
//!
//! The graph joins each small cluster's standing cells into components and
//! links components one move apart. Clusters build lazily and rebuild only
//! after an edit in reach, so an edit costs a few clusters, not the world.

use crate::grid::{Grid, SECTION, Shape};
use crate::subcell::N;
use std::collections::BTreeMap;
#[cfg(test)]
use std::collections::BTreeSet;

/// Cells across one cluster of the walk graph on each axis.
pub const CLUSTER: i32 = 4;
const NONE: u16 = u16::MAX;
const DIRS: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];

pub type Cell = [i32; 3];
pub type Key = [i32; 3];
/// One component of one cluster: a node of the walk graph.
pub type Node = (Key, u16);

/// The size and reach of one kind of mob.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Profile {
    /// Empty cells it needs from its feet up.
    pub height: i32,
    /// Cells it climbs in one move.
    pub step: i32,
    /// Cells it drops in one move.
    pub drop: i32,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            height: 2,
            step: 1,
            drop: 3,
        }
    }
}

/// Height under the centre of a standing cell, in cell units.
pub(crate) fn floor(grid: &Grid, feet: Cell) -> Option<f32> {
    let at = [feet[0], feet[1] - 1, feet[2]];
    if !grid.contains(at) || !grid.resident_at(at) {
        return None;
    }
    let id = grid.get(at);
    let shape = grid.shape_of(at, id);
    if shape == Shape::Carved {
        let mask = grid.contents(at)?.blocking(grid, id);
        let top = (0..N).rev().find(|&y| mask.get(N / 2, y, N / 2))?;
        return Some((top + 1) as f32 / N as f32);
    }
    if !grid.block_stops(id) {
        return None;
    }
    if shape == Shape::Cube {
        return Some(1.);
    }
    grid.geometry(id, shape)?
        .cast([0.5, 1.5, 0.5], [0., -1., 0.], 0., 1.5, 1.5)
        .map(|(depth, _)| 1.5 - depth)
}

fn open(grid: &Grid, at: Cell) -> bool {
    if !grid.contains(at) {
        return true;
    }
    if !grid.resident_at(at) {
        return false;
    }
    let id = grid.get(at);
    if let Some(parts) = grid.contents(at) {
        return parts.blocking(grid, id).is_empty();
    }
    !grid.block_stops(id)
}

impl Profile {
    fn clear(&self, grid: &Grid, x: i32, z: i32, lo: i32, hi: i32) -> bool {
        (lo..hi).all(|y| open(grid, [x, y, z]))
    }

    /// Whether the mob can stand with its feet in `c`.
    pub fn stands(&self, grid: &Grid, c: Cell) -> bool {
        floor(grid, c).is_some() && self.clear(grid, c[0], c[2], c[1], c[1] + self.height)
    }

    /// Every cell one move from `c`, with what the move costs: its length
    /// across, plus a half for each cell climbed and a quarter for each
    /// dropped. A move never costs less than its length across.
    pub fn moves(&self, grid: &Grid, c: Cell) -> Vec<(Cell, f64)> {
        let [x, y, z] = c;
        let h = self.height;
        let mut out = Vec::new();
        for (dx, dz) in DIRS {
            let (nx, nz) = (x + dx, z + dz);
            if dx != 0 && dz != 0 {
                let corners =
                    self.clear(grid, nx, z, y, y + h) && self.clear(grid, x, nz, y, y + h);
                if corners && self.stands(grid, [nx, y, nz]) {
                    out.push(([nx, y, nz], std::f64::consts::SQRT_2));
                }
                continue;
            }
            if self.stands(grid, [nx, y, nz]) {
                out.push(([nx, y, nz], 1.0));
                continue;
            }
            // At most one floor in reach: a cell clear to stand in has no
            // floor in its own cells, and a drop lands on the first one.
            let up = (1..=self.step).find(|k| {
                self.clear(grid, x, z, y + h, y + h + k) && self.stands(grid, [nx, y + k, nz])
            });
            if let Some(k) = up {
                out.push(([nx, y + k, nz], 1.0 + 0.5 * f64::from(k)));
                continue;
            }
            if !self.clear(grid, nx, nz, y, y + h) {
                continue;
            }
            let landing = (1..=self.drop)
                .take_while(|k| open(grid, [nx, y - k, nz]))
                .last()
                .filter(|k| self.stands(grid, [nx, y - k, nz]));
            if let Some(k) = landing {
                out.push(([nx, y - k, nz], 1.0 + 0.25 * f64::from(k)));
            }
        }
        out
    }
}

/// The components of one cluster's standing cells.
#[derive(Debug)]
pub struct Cluster {
    /// Each cell's component, `NONE` where nothing stands.
    comp: Vec<u16>,
    /// Each component's mean cell.
    reps: Vec<[f64; 3]>,
}

fn key(c: Cell) -> Key {
    c.map(|v| v.div_euclid(CLUSTER))
}

fn local(c: Cell) -> usize {
    let [x, y, z] = c.map(|v| v.rem_euclid(CLUSTER) as usize);
    let n = CLUSTER as usize;
    (z * n + y) * n + x
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// The walk graph of one profile over one grid.
#[derive(Debug, Default)]
pub struct Walk {
    pub profile: Profile,
    clusters: BTreeMap<Key, Cluster>,
    /// Each built cluster's links, per component: the nodes one move reaches
    /// and how far apart the two components' mean cells sit.
    links: BTreeMap<Key, Vec<Vec<(Node, f64)>>>,
    /// Clusters flood-filled so far, and those filled more than once.
    #[cfg(test)]
    built: BTreeSet<Key>,
    #[cfg(test)]
    pub rebuilt: BTreeSet<Key>,
}

impl Walk {
    pub fn new(profile: Profile) -> Self {
        Self {
            profile,
            ..Self::default()
        }
    }

    fn build(&mut self, grid: &Grid, k: Key) {
        if self.clusters.contains_key(&k) {
            return;
        }
        #[cfg(test)]
        if !self.built.insert(k) {
            self.rebuilt.insert(k);
        }
        let n = CLUSTER as usize;
        let base = k.map(|v| v * CLUSTER);
        let cell = |i: usize| {
            [
                base[0] + (i % n) as i32,
                base[1] + (i / n % n) as i32,
                base[2] + (i / (n * n)) as i32,
            ]
        };
        let p = self.profile;
        let stands: Vec<bool> = (0..n * n * n).map(|i| p.stands(grid, cell(i))).collect();
        // Moves either way join a component, so a one-way drop still keeps
        // both ends together; a route that finds no way back searches on.
        let mut parent: Vec<usize> = (0..stands.len()).collect();
        for i in (0..stands.len()).filter(|&i| stands[i]) {
            for (to, _) in p.moves(grid, cell(i)) {
                if key(to) == k {
                    let (a, b) = (find(&mut parent, i), find(&mut parent, local(to)));
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
        let mut comp = vec![NONE; stands.len()];
        let mut ids: BTreeMap<usize, u16> = BTreeMap::new();
        let mut sums: Vec<([f64; 3], f64)> = Vec::new();
        for i in (0..stands.len()).filter(|&i| stands[i]) {
            let root = find(&mut parent, i);
            let id = *ids.entry(root).or_insert_with(|| {
                sums.push(([0.0; 3], 0.0));
                (sums.len() - 1) as u16
            });
            comp[i] = id;
            let c = cell(i);
            let s = &mut sums[id as usize];
            for a in 0..3 {
                s.0[a] += f64::from(c[a]);
            }
            s.1 += 1.0;
        }
        let reps = sums.iter().map(|(s, n)| s.map(|v| v / n)).collect();
        self.clusters.insert(k, Cluster { comp, reps });
    }

    /// The node a standing cell belongs to.
    pub fn node(&mut self, grid: &Grid, c: Cell) -> Option<Node> {
        let k = key(c);
        self.build(grid, k);
        let id = self.clusters[&k].comp[local(c)];
        (id != NONE).then_some((k, id))
    }

    /// The node of a cell in a cluster already built, without building.
    pub fn built_node(&self, c: Cell) -> Option<Node> {
        let k = key(c);
        let id = self.clusters.get(&k)?.comp[local(c)];
        (id != NONE).then_some((k, id))
    }

    pub fn rep(&self, (k, id): Node) -> [f64; 3] {
        self.clusters[&k].reps[id as usize]
    }

    /// The nodes one move from `n` reaches in other clusters.
    pub fn links(&mut self, grid: &Grid, n: Node) -> Vec<(Node, f64)> {
        let k = n.0;
        if !self.links.contains_key(&k) {
            self.build(grid, k);
            let base = k.map(|v| v * CLUSTER);
            let count = self.clusters[&k].reps.len();
            let mut out: Vec<BTreeMap<Node, f64>> = vec![BTreeMap::new(); count];
            let p = self.profile;
            for i in 0..(CLUSTER * CLUSTER * CLUSTER) as usize {
                let id = self.clusters[&k].comp[i];
                if id == NONE {
                    continue;
                }
                let n = CLUSTER as usize;
                let c = [
                    base[0] + (i % n) as i32,
                    base[1] + (i / n % n) as i32,
                    base[2] + (i / (n * n)) as i32,
                ];
                for (to, _) in p.moves(grid, c) {
                    if key(to) == k {
                        continue;
                    }
                    let other = self
                        .node(grid, to)
                        .expect("a move ends where the mob stands");
                    let (a, b) = (self.rep((k, id)), self.rep(other));
                    let d = (0..3).map(|j| (a[j] - b[j]).powi(2)).sum::<f64>().sqrt();
                    out[id as usize].insert(other, d);
                }
            }
            let list = out.into_iter().map(|m| m.into_iter().collect()).collect();
            self.links.insert(k, list);
        }
        self.links[&k][n.1 as usize].clone()
    }

    /// Forgets what an edit at `cell` may have changed: every cluster with
    /// a cell whose standing or moves read it, and the links into them.
    #[cfg(test)]
    pub fn edited(&mut self, cell: Cell) {
        self.forget(cell, cell);
    }

    /// Forgets what edits anywhere in cluster `k` may have changed.
    pub fn edited_cluster(&mut self, k: Key) {
        let lo = k.map(|v| v * CLUSTER);
        self.forget(lo, lo.map(|v| v + CLUSTER - 1));
    }

    pub(crate) fn changed_page(&mut self, page: Key) {
        let lo = page.map(|v| v * SECTION);
        self.forget(lo, lo.map(|v| v + SECTION - 1));
    }

    fn forget(&mut self, lo: Cell, hi: Cell) {
        let p = self.profile;
        let from = key([lo[0] - 1, lo[1] - p.step - p.height + 1, lo[2] - 1]);
        let to = key([hi[0] + 1, hi[1] + p.drop + 1, hi[2] + 1]);
        for x in from[0]..=to[0] {
            for y in from[1]..=to[1] {
                for z in from[2]..=to[2] {
                    self.clusters.remove(&[x, y, z]);
                }
            }
        }
        for x in from[0] - 1..=to[0] + 1 {
            for y in from[1] - 1..=to[1] + 1 {
                for z in from[2] - 1..=to[2] + 1 {
                    self.links.remove(&[x, y, z]);
                }
            }
        }
    }
}
