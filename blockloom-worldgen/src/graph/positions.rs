//! Positions trees: fields of points that density nodes, props and
//! structures share, after Hytale's Positions Providers.
//!
//! A tree answers for any box of columns alone, so a page finds the same
//! points whatever loaded before it. Points are whole cells.

use super::{Builder, Cache, D, Graph, Id, MAX_NODES, cells, hash, num, unit};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// The farthest one step may move or gather a point, in cells.
const MAX_SPREAD: f64 = 4096.0;
/// Density nodes keep the points around tiles this wide.
const TILE: i32 = 64;
const CACHED_TILES: usize = 1024;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Q {
    Grid {
        spacing: i32,
        jitter: f64,
        seed: u32,
        triangular: bool,
    },
    /// Along the X axis alone, for a world seen from the side.
    Row {
        spacing: i32,
        jitter: f64,
        seed: u32,
    },
    List(Vec<[i32; 3]>),
    /// Moves each point by up to this much on each axis.
    Jitter(usize, [f64; 3], u32),
    Offset(usize, [i32; 3]),
    /// The second tree again around every point of the first.
    Clusters {
        around: usize,
        cluster: usize,
        reach: i32,
    },
    /// Keeps points where the density is from `min` up to `max`.
    Field {
        of: usize,
        density: Id,
        min: f64,
        max: f64,
    },
    /// Keeps each point with the density as its chance.
    Occurrence {
        of: usize,
        density: Id,
        seed: u32,
    },
    Union(Vec<usize>),
}

/// What a `positions_cell` answers with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Cell {
    Distance,
    Distance2,
    Distance2Sub,
    /// A density read at the cell's point: one value a cell.
    Value(Id),
    /// A density read here, with the cell's point as its anchor.
    Density(Id),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Cells {
    pub of: usize,
    pub reach: f64,
    pub returns: Cell,
    pub default: f64,
    /// Measures across x and z only, so a cell runs a column's full height.
    pub flat: bool,
}

/// One point of a cell node and its value there.
#[derive(Debug, Clone, Copy)]
pub(super) struct Core {
    pub at: [f64; 3],
    pub value: f64,
}

/// Where a cluster's tree is laid, and its own shuffle.
#[derive(Clone, Copy)]
struct Around {
    at: [i32; 3],
    salt: u32,
    anchored: bool,
}

/// Points of a jittered lattice inside `lo..=hi`, sorted.
pub(super) fn lattice(
    (s, jitter, seed, triangular): (i32, f64, u32, bool),
    lo: [i32; 2],
    hi: [i32; 2],
) -> Vec<[i32; 2]> {
    let mut out = Vec::new();
    for j in (lo[1].div_euclid(s) - 1)..=(hi[1].div_euclid(s) + 1) {
        let shift = if triangular && j % 2 != 0 { s / 2 } else { 0 };
        for i in ((lo[0] - shift).div_euclid(s) - 1)..=((hi[0] - shift).div_euclid(s) + 1) {
            let h = hash(seed, i, j, 7);
            let wobble = |h: u32| ((unit(h) - 0.5) * jitter * f64::from(s)).round() as i32;
            let x = i * s + shift + wobble(h);
            let z = j * s + wobble(h.rotate_left(16));
            if (lo[0]..=hi[0]).contains(&x) && (lo[1]..=hi[1]).contains(&z) {
                out.push([x, z]);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

impl Graph {
    /// Every point of tree `q` in the columns `lo..=hi`, sorted.
    pub(super) fn positions(&self, q: usize, lo: [i32; 2], hi: [i32; 2]) -> Vec<[i32; 3]> {
        let world = Around {
            at: [0; 3],
            salt: 0,
            anchored: false,
        };
        let mut out = self.points(q, lo, hi, world);
        out.sort();
        out.dedup();
        out
    }

    /// The points of an exported positions tree in the columns `lo..=hi`,
    /// or `None` when nothing in the graph imports it.
    pub fn positions_named(&self, name: &str, lo: [i32; 2], hi: [i32; 2]) -> Option<Vec<[i32; 3]>> {
        Some(self.positions(*self.named.get(name)?, lo, hi))
    }

    fn points(&self, q: usize, lo: [i32; 2], hi: [i32; 2], a: Around) -> Vec<[i32; 3]> {
        let inside = |p: &[i32; 3]| (0..2).all(|i| (lo[i]..=hi[i]).contains(&p[i * 2]));
        let grown = |by: [f64; 2]| {
            let by = by.map(|b| b.abs().ceil() as i32);
            (
                [lo[0] - by[0], lo[1] - by[1]],
                [hi[0] + by[0], hi[1] + by[1]],
            )
        };
        let read = |density: Id, p: [i32; 3]| {
            let mut cache = Cache::new(self.d.len());
            cache.anchor = a.anchored.then(|| a.at.map(f64::from));
            let p = [0, 1, 2].map(|i| f64::from(p[i] + a.at[i]));
            self.eval(density, p, &mut cache)
        };
        match &self.q[q] {
            Q::Grid {
                spacing,
                jitter,
                seed,
                triangular,
            } => lattice((*spacing, *jitter, seed ^ a.salt, *triangular), lo, hi)
                .into_iter()
                .map(|[x, z]| [x, 0, z])
                .collect(),
            Q::Row {
                spacing,
                jitter,
                seed,
            } => {
                if !(lo[1]..=hi[1]).contains(&0) {
                    return Vec::new();
                }
                let s = *spacing;
                (lo[0].div_euclid(s) - 1..=hi[0].div_euclid(s) + 1)
                    .map(|i| {
                        let roll = unit(hash(seed ^ a.salt, i, 0, 7)) - 0.5;
                        [i * s + (roll * jitter * f64::from(s)).round() as i32, 0, 0]
                    })
                    .filter(inside)
                    .collect()
            }
            Q::List(points) => points.iter().copied().filter(inside).collect(),
            Q::Jitter(of, by, seed) => {
                let (lo, hi) = grown([by[0], by[2]]);
                let mut out = self.points(*of, lo, hi, a);
                for p in &mut out {
                    let h = hash(seed ^ a.salt, p[0], p[1], p[2]);
                    let roll = [h, hash(h, 1, 0, 0), hash(h, 0, 1, 0)];
                    for i in 0..3 {
                        p[i] += ((unit(roll[i]) * 2.0 - 1.0) * by[i]).round() as i32;
                    }
                }
                out.retain(inside);
                out
            }
            Q::Offset(of, by) => {
                let (lo, hi) = (
                    [lo[0] - by[0], lo[1] - by[2]],
                    [hi[0] - by[0], hi[1] - by[2]],
                );
                let mut out = self.points(*of, lo, hi, a);
                for p in &mut out {
                    *p = [0, 1, 2].map(|i| p[i] + by[i]);
                }
                out
            }
            Q::Clusters {
                around,
                cluster,
                reach,
            } => {
                let r = *reach;
                let (far_lo, far_hi) = grown([f64::from(r); 2]);
                let mut out = Vec::new();
                for c in self.points(*around, far_lo, far_hi, a) {
                    let own = Around {
                        at: [0, 1, 2].map(|i| a.at[i] + c[i]),
                        salt: hash(a.salt ^ 0x51ed_270b, c[0], c[1], c[2]),
                        anchored: true,
                    };
                    let near = [(lo[0] - c[0]).max(-r), (lo[1] - c[2]).max(-r)];
                    let far = [(hi[0] - c[0]).min(r), (hi[1] - c[2]).min(r)];
                    if near[0] > far[0] || near[1] > far[1] {
                        continue;
                    }
                    out.extend(
                        self.points(*cluster, near, far, own)
                            .into_iter()
                            .map(|p| [0, 1, 2].map(|i| p[i] + c[i])),
                    );
                }
                out
            }
            Q::Field {
                of,
                density,
                min,
                max,
            } => {
                let mut out = self.points(*of, lo, hi, a);
                out.retain(|p| (*min..*max).contains(&read(*density, *p)));
                out
            }
            Q::Occurrence { of, density, seed } => {
                let mut out = self.points(*of, lo, hi, a);
                out.retain(|p| {
                    let roll = hash(seed ^ a.salt, p[0], p[1], p[2]);
                    unit(roll) < read(*density, *p)
                });
                out
            }
            Q::Union(list) => list
                .iter()
                .flat_map(|q| self.points(*q, lo, hi, a))
                .collect(),
        }
    }

    /// The lowest and highest a tree's points can sit.
    pub(super) fn positions_y(&self, q: usize) -> (i64, i64) {
        match &self.q[q] {
            Q::Grid { .. } | Q::Row { .. } => (0, 0),
            Q::List(points) => {
                let ys = || points.iter().map(|p| i64::from(p[1]));
                (ys().min().unwrap_or(0), ys().max().unwrap_or(0))
            }
            Q::Jitter(of, by, _) => {
                let (lo, hi) = self.positions_y(*of);
                let by = by[1].abs().ceil() as i64;
                (lo - by, hi + by)
            }
            Q::Offset(of, by) => {
                let (lo, hi) = self.positions_y(*of);
                (lo + i64::from(by[1]), hi + i64::from(by[1]))
            }
            Q::Clusters {
                around, cluster, ..
            } => {
                let (a, b) = (self.positions_y(*around), self.positions_y(*cluster));
                (a.0 + b.0, a.1 + b.1)
            }
            Q::Field { of, .. } | Q::Occurrence { of, .. } => self.positions_y(*of),
            Q::Union(list) => list
                .iter()
                .map(|q| self.positions_y(*q))
                .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
                .unwrap_or((0, 0)),
        }
    }

    /// The points that can own a cell of the tile holding `x`, `z`, for the
    /// cell node `id`. Hundreds of cells ask for the same tile.
    pub(super) fn cores(&self, id: Id, cells: &Cells, x: f64, z: f64) -> Arc<[Core]> {
        type Tiles = HashMap<(u64, Id, i32, i32), Arc<[Core]>>;
        thread_local! {
            static TILES: RefCell<Tiles> = RefCell::default();
        }
        let tile = [x, z].map(|v| (v.floor() as i32).div_euclid(TILE));
        let key = (self.uid, id, tile[0], tile[1]);
        if let Some(found) = TILES.with_borrow(|t| t.get(&key).cloned()) {
            return found;
        }
        let r = cells.reach.ceil() as i32 + 1;
        let made: Arc<[Core]> = self.cores_in(
            cells,
            tile.map(|t| t * TILE - r),
            tile.map(|t| t * TILE + TILE + r),
        );
        TILES.with_borrow_mut(|t| {
            if t.len() >= CACHED_TILES {
                t.clear();
            }
            t.insert(key, made.clone());
        });
        made
    }

    /// A cell node's points in the columns `lo..=hi`.
    pub(super) fn cores_in(&self, cells: &Cells, lo: [i32; 2], hi: [i32; 2]) -> Arc<[Core]> {
        self.positions(cells.of, lo, hi)
            .into_iter()
            .map(|p| {
                let at = p.map(f64::from);
                let value = match cells.returns {
                    Cell::Value(d) => self.eval(d, at, &mut Cache::new(self.d.len())),
                    _ => 0.0,
                };
                Core { at, value }
            })
            .collect()
    }

    /// The nearest point within reach, its distance and the second nearest's.
    fn nearest(&self, id: Id, cells: &Cells, p: [f64; 3]) -> (Option<Core>, f64, f64) {
        let mut best = (None, cells.reach, cells.reach);
        for core in self.cores(id, cells, p[0], p[2]).iter() {
            let dy = if cells.flat { 0.0 } else { p[1] - core.at[1] };
            let d = ((p[0] - core.at[0]).powi(2) + dy * dy + (p[2] - core.at[2]).powi(2)).sqrt();
            if d < best.1 {
                best = (Some(*core), d, best.1);
            } else if d < best.2 {
                best.2 = d;
            }
        }
        best
    }

    /// A flat cell node's point: one search answers its whole column.
    pub(super) fn flat_core(
        &self,
        id: Id,
        cells: &Cells,
        p: [f64; 3],
        c: &mut Cache,
    ) -> Option<[f64; 3]> {
        let known = c
            .cells
            .iter()
            .find(|(n, x, z, _)| *n == id && *x == p[0] && *z == p[2]);
        if let Some(k) = known {
            return k.3;
        }
        let core = self.nearest(id, cells, p).0.map(|k| k.at);
        c.cells.retain(|k| k.0 != id);
        c.cells.push((id, p[0], p[2], core));
        core
    }

    pub(super) fn cell(&self, id: Id, cells: &Cells, p: [f64; 3], c: &mut Cache) -> f64 {
        let Cell::Density(inner) = cells.returns else {
            let (core, near, second) = self.nearest(id, cells, p);
            let Some(core) = core else {
                return cells.default;
            };
            return match cells.returns {
                Cell::Distance => near,
                Cell::Distance2 => second,
                Cell::Distance2Sub => second - near,
                _ => core.value,
            };
        };
        let core = if cells.flat {
            self.flat_core(id, cells, p, c)
        } else {
            self.nearest(id, cells, p).0.map(|k| k.at)
        };
        let Some(at) = core else {
            return cells.default;
        };
        let outer = c.anchor.replace(at);
        let v = self.eval(inner, p, c);
        c.anchor = outer;
        v
    }
}

fn spread(v: &Value, key: &str) -> Result<[f64; 3], String> {
    let by = super::triple(v, key, 0.0)?;
    if by.iter().any(|b| b.abs() > MAX_SPREAD) {
        return Err(format!("{key} is at most {MAX_SPREAD} cells"));
    }
    Ok(by)
}

impl Builder<'_> {
    pub(super) fn positions(&mut self, v: &Value) -> Result<usize, String> {
        let kind = v["type"]
            .as_str()
            .ok_or("positions are an object with a type")?;
        let of = |b: &mut Self, key: &str| match v.get(key) {
            Some(q) if q.is_object() => b.positions(q),
            _ => Err(format!("{kind} needs {key}: give it positions")),
        };
        let field = |b: &mut Self| match v.get("density") {
            None | Some(Value::Null) => Err(format!("{kind} needs a density")),
            Some(d) => b.density(d),
        };
        let node = match kind {
            "grid" | "triangular" => {
                let spacing = num(v, "spacing", 16.0)?;
                if !(1.0..=4096.0).contains(&spacing) {
                    return Err("positions are 1 to 4096 cells apart".into());
                }
                Q::Grid {
                    spacing: spacing as i32,
                    jitter: num(v, "jitter", 0.0)?.clamp(0.0, 1.0),
                    seed: self.seed_of(v),
                    triangular: kind == "triangular",
                }
            }
            "row" => {
                let spacing = num(v, "spacing", 16.0)?;
                if !(1.0..=4096.0).contains(&spacing) {
                    return Err("positions are 1 to 4096 cells apart".into());
                }
                Q::Row {
                    spacing: spacing as i32,
                    jitter: num(v, "jitter", 0.0)?.clamp(0.0, 1.0),
                    seed: self.seed_of(v),
                }
            }
            "list" => Q::List(points(v)?),
            "jitter" => Q::Jitter(
                of(self, "positions")?,
                spread(v, "magnitude")?,
                self.seed_of(v),
            ),
            "offset" => {
                spread(v, "offset")?;
                Q::Offset(of(self, "positions")?, cells(v, "offset")?)
            }
            "clusters" => {
                let reach = num(v, "reach", 64.0)?;
                if !(1.0..=MAX_SPREAD).contains(&reach) {
                    return Err(format!("reach is 1 to {MAX_SPREAD} cells"));
                }
                Q::Clusters {
                    around: of(self, "around")?,
                    cluster: of(self, "cluster")?,
                    reach: reach as i32,
                }
            }
            "field" => Q::Field {
                of: of(self, "positions")?,
                density: field(self)?,
                min: num(v, "min", f64::MIN)?,
                max: num(v, "max", f64::MAX)?,
            },
            "occurrence" => Q::Occurrence {
                of: of(self, "positions")?,
                density: field(self)?,
                seed: self.seed_of(v),
            },
            "union" => {
                let list = v["positions"]
                    .as_array()
                    .filter(|l| !l.is_empty())
                    .ok_or("union lists its positions")?;
                Q::Union(
                    list.iter()
                        .map(|q| self.positions(q))
                        .collect::<Result<_, _>>()?,
                )
            }
            // Every importer shares one copy, so they agree on each point.
            "import" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                let use_ = self.fanout.entry(name.clone()).or_default();
                use_.imports += 1;
                if let Some(id) = self.named.get(&name) {
                    return Ok(*id);
                }
                if self.importing.contains(&name) {
                    return Err(format!("export {name} imports itself"));
                }
                let tree = self
                    .exports
                    .get(&name)
                    .cloned()
                    .ok_or_else(|| format!("no export called {name}"))?;
                let before = self.d.len();
                self.importing.push(name.clone());
                let id = self.positions(&tree);
                self.importing.pop();
                let id = id.map_err(|e| format!("export {name}: {e}"))?;
                self.fanout.entry(name.clone()).or_default().nodes += self.d.len() - before;
                self.named.insert(name, id);
                return Ok(id);
            }
            other => return Err(format!("no positions called {other}")),
        };
        if self.q.len() >= MAX_NODES {
            return Err(format!(
                "a worldgen graph holds at most {MAX_NODES} positions"
            ));
        }
        self.q.push(node);
        Ok(self.q.len() - 1)
    }

    /// The `positions_cell` density node.
    pub(super) fn cell_node(&mut self, v: &Value) -> Result<D, String> {
        let of = match v.get("positions") {
            Some(q) if q.is_object() => self.positions(q)?,
            _ => return Err("positions_cell needs positions".into()),
        };
        let reach = num(v, "max_distance", 64.0)?;
        if !(reach > 0.0 && reach <= MAX_SPREAD) {
            return Err(format!("max_distance is above 0, up to {MAX_SPREAD} cells"));
        }
        let word = v["returns"].as_str().unwrap_or("distance");
        let inner = |b: &mut Self| match v.get("density") {
            None | Some(Value::Null) => Err(format!(
                "positions_cell needs a density when it returns {word}"
            )),
            Some(d) => b.density(d),
        };
        let returns = match word {
            "distance" => Cell::Distance,
            "distance2" => Cell::Distance2,
            "distance2_sub" => Cell::Distance2Sub,
            "cell_value" => Cell::Value(inner(self)?),
            "density" => Cell::Density(inner(self)?),
            other => return Err(format!("positions_cell can't return {other}")),
        };
        let outside = match returns {
            Cell::Value(_) | Cell::Density(_) => -1.0,
            _ => reach,
        };
        Ok(D::Cells(Cells {
            of,
            reach,
            returns,
            default: num(v, "default", outside)?,
            flat: v["flat"].as_bool().unwrap_or(false),
        }))
    }
}

/// A list's points: `[x, z]` at height 0, or `[x, y, z]`.
fn points(v: &Value) -> Result<Vec<[i32; 3]>, String> {
    let whole = |v: &Value| v.as_i64().filter(|n| n.abs() <= 1 << 24).map(|n| n as i32);
    v["points"]
        .as_array()
        .ok_or("a list names its points")?
        .iter()
        .map(|p| {
            let p: Option<Vec<i32>> = p
                .as_array()
                .and_then(|p| p.iter().map(whole).collect::<Option<_>>());
            match p.as_deref() {
                Some([x, z]) => Ok([*x, 0, *z]),
                Some([x, y, z]) => Ok([*x, *y, *z]),
                _ => Err("a point is [x, z] or [x, y, z] in whole cells".to_string()),
            }
        })
        .collect()
}
