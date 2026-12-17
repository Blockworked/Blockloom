//! Cave networks for version 2 graphs: a chamber in every 64-cell cube of
//! some layers, joined by tunnels to its neighbours. Whether two cubes are
//! joined, and how the tunnel between them bends, comes from the lower cube
//! alone, so both sides agree and any page carves its part without
//! generating the volume around it.
//!
//! Every chamber reaches every other. In each layer, rows of cubes run
//! unbroken along x every fourth z; every other cube is joined to the cube
//! below it in z, so it drains into a row; and every fourth x those links
//! also cross from one row's band to the next. Cubes where a row meets such
//! a crossing are joined up and down to the layers next to them. `links`
//! adds tunnels beyond that, which close loops.

use super::caves::{CELL, Piece, water};
use super::{hash, unit};
use crate::grid::Block;
use blockloom_plugin_sdk::serde_json::Value;

const MAX_LAYERS: i64 = 16;
const MAX_NETWORKS: usize = 8;
/// Authored heights stay this far inside the 32-bit range.
const MAX_COORD: i64 = 1 << 24;

#[derive(Debug)]
pub struct Network {
    seed: u32,
    /// Lowest and highest layer of cubes, in cube units.
    layers: (i32, i32),
    radius: (f64, f64),
    chambers: (f64, f64),
    links: f64,
    wander: f64,
    entrances: f64,
    entrance_top: f64,
    water: Option<(f64, Block)>,
    /// Where the lattice of guaranteed rows starts, 0 to 3 in x and z.
    offset: [i32; 2],
}

/// Reads `cave_networks`: up to 8 networks.
pub fn parse(
    list: &Value,
    seed: &dyn Fn(&Value) -> u32,
    block: &dyn Fn(&Value) -> Result<Block, String>,
) -> Result<Vec<Network>, String> {
    let list = list
        .as_array()
        .filter(|l| l.len() <= MAX_NETWORKS)
        .ok_or("cave_networks lists up to 8 networks")?;
    list.iter()
        .enumerate()
        .map(|(n, v)| {
            Network::parse(v, seed(v), block).map_err(|e| format!("cave network {}: {e}", n + 1))
        })
        .collect()
}

/// `[low, high]` or one number for both, inside `lo..=hi`.
fn range(
    v: &Value,
    key: &str,
    default: (f64, f64),
    lo: f64,
    hi: f64,
) -> Result<(f64, f64), String> {
    let pair = match v.get(key) {
        None | Some(Value::Null) => default,
        Some(Value::Array(a)) if a.len() == 2 => match (a[0].as_f64(), a[1].as_f64()) {
            (Some(a), Some(b)) => (a, b),
            _ => return Err(format!("{key} is [low, high]")),
        },
        Some(x) => {
            let x = x
                .as_f64()
                .ok_or_else(|| format!("{key} is a number or [low, high]"))?;
            (x, x)
        }
    };
    if !(lo <= pair.0 && pair.0 <= pair.1 && pair.1 <= hi) {
        return Err(format!("{key} is {lo} to {hi}, low first"));
    }
    Ok(pair)
}

fn share(v: &Value, key: &str, default: f64) -> Result<f64, String> {
    let x = match v.get(key) {
        None | Some(Value::Null) => default,
        Some(x) => x.as_f64().ok_or_else(|| format!("{key} is a number"))?,
    };
    if !(0.0..=1.0).contains(&x) {
        return Err(format!("{key} is 0 to 1"));
    }
    Ok(x)
}

fn height(v: &Value, key: &str) -> Result<Option<i64>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x
            .as_i64()
            .filter(|y| y.abs() <= MAX_COORD)
            .map(Some)
            .ok_or_else(|| format!("{key} is a height in whole cells")),
    }
}

impl Network {
    fn parse(
        v: &Value,
        seed: u32,
        block: &dyn Fn(&Value) -> Result<Block, String>,
    ) -> Result<Network, String> {
        let (Some(top), Some(bottom)) = (height(v, "top")?, height(v, "bottom")?) else {
            return Err("give it a top and a bottom height".into());
        };
        let cell = i64::from(CELL);
        // Only whole cubes between the two heights hold chambers.
        let lo = bottom.div_euclid(cell) + i64::from(bottom.rem_euclid(cell) != 0);
        let hi = (top + 1).div_euclid(cell) - 1;
        if hi < lo || hi - lo + 1 > MAX_LAYERS {
            return Err(format!(
                "from {bottom} to {top} holds {} whole 64-cell layers: keep it to 1 to {MAX_LAYERS}",
                (hi - lo + 1).max(0)
            ));
        }
        let radius = range(v, "radius", (2.0, 4.0), 2.0, 8.0)?;
        let chambers = range(v, "chambers", (0.0, 6.0), 0.0, 12.0)?;
        let entrances = share(v, "entrances", 0.0)?;
        let entrance_top = match height(v, "entrance_top")? {
            Some(y) if y < top => {
                return Err("entrance_top is above top: shafts climb from the network".into());
            }
            Some(y) => y as f64,
            None if entrances > 0.0 => {
                return Err("entrances need entrance_top: the height their shafts climb to".into());
            }
            None => top as f64,
        };
        Ok(Network {
            seed,
            layers: (lo as i32, hi as i32),
            radius,
            chambers,
            links: share(v, "links", 0.3)?,
            wander: share(v, "wander", 0.5)?,
            entrances,
            entrance_top,
            water: water(v, block)?,
            offset: [hash(seed, 1, 0, 0) % 4, hash(seed, 2, 0, 0) % 4].map(|o| o as i32),
        })
    }

    /// The cube where the lattice's rows and crossings meet, nearest 0.
    #[cfg(test)]
    pub fn lattice(&self) -> [i32; 2] {
        self.offset
    }

    /// How far chambers and bends keep from the faces of their cube, so a
    /// tunnel never leaves the two cubes it joins.
    fn margin(&self) -> f64 {
        self.radius.1.max(self.chambers.1) + 1.0
    }

    fn has(&self, c: [i32; 3]) -> bool {
        (self.layers.0..=self.layers.1).contains(&c[1])
    }

    /// The chamber of cube `c`, somewhere inside it.
    pub fn node(&self, c: [i32; 3]) -> [f64; 3] {
        let key = hash(self.seed, c[0], c[1], c[2]);
        let m = self.margin();
        let span = f64::from(CELL) - 2.0 * m;
        [0, 1, 2]
            .map(|i| f64::from(c[i] * CELL) + m + (unit(hash(key, i as i32, 3, 0)) * span).floor())
    }

    /// Whether cube `c` is joined to the next cube along `axis` (0 x, 1 y,
    /// 2 z), decided by `c` alone.
    pub fn joined(&self, c: [i32; 3], axis: usize) -> bool {
        let next = {
            let mut n = c;
            n[axis] += 1;
            n
        };
        if !self.has(c) || !self.has(next) {
            return false;
        }
        let x = (c[0] - self.offset[0]).rem_euclid(4);
        let z = (c[2] - self.offset[1]).rem_euclid(4);
        let sure = match axis {
            0 => z == 0,
            2 => z != 3 || x == 0,
            _ => x == 0 && z == 0,
        };
        let chance = if axis == 1 {
            self.links / 2.0
        } else {
            self.links
        };
        let salt = (axis as u32 + 1).wrapping_mul(0x9e37_79b9);
        sure || unit(hash(self.seed ^ 0x51ed_270b ^ salt, c[0], c[1], c[2])) < chance
    }

    /// The tunnel from cube `c` to the next along `axis`, when they are joined.
    fn tunnel(&self, c: [i32; 3], axis: usize) -> Option<[Piece; 2]> {
        if !self.joined(c, axis) {
            return None;
        }
        let mut next = c;
        next[axis] += 1;
        let (a, b) = (self.node(c), self.node(next));
        let salt = (axis as u32 + 1).wrapping_mul(0x9e37_79b9);
        let key = hash(self.seed ^ 0x2f5a_ac31 ^ salt, c[0], c[1], c[2]);
        let r = self.radius.0 + (self.radius.1 - self.radius.0) * unit(hash(key, 7, 0, 0));
        // The bend stays inside both cubes, as far from their faces as the
        // chambers are, so the tunnel stays inside too.
        let m = self.margin();
        let mid = [0, 1, 2].map(|i| (a[i] + b[i]) / 2.0);
        let bend = [0, 1, 2].map(|i| {
            let lo = f64::from(c[i] * CELL) + m;
            let hi = f64::from((next[i] + 1) * CELL) - m;
            let q = lo + (hi - lo) * unit(hash(key, i as i32, 1, 0));
            mid[i] + (q - mid[i]) * self.wander
        });
        Some([
            Piece::new(a, bend, r, self.water),
            Piece::new(bend, b, r, self.water),
        ])
    }

    /// Every piece that can touch a column inside cubes `cx`, `cz`: its
    /// chambers, the tunnels into and out of them, and its entrance shaft.
    pub fn pieces(&self, cx: i32, cz: i32) -> Vec<Piece> {
        let mut out = Vec::new();
        for cy in self.layers.0..=self.layers.1 {
            let c = [cx, cy, cz];
            let key = hash(self.seed ^ 0x6c8e_9cf5, cx, cy, cz);
            let room = self.chambers.0 + (self.chambers.1 - self.chambers.0) * unit(key);
            let n = self.node(c);
            if room >= 2.0 {
                out.push(Piece::new(n, n, room, self.water));
            }
            for (from, axis) in [
                (c, 0),
                ([cx - 1, cy, cz], 0),
                (c, 2),
                ([cx, cy, cz - 1], 2),
                (c, 1),
            ] {
                out.extend(self.tunnel(from, axis).into_iter().flatten());
            }
            if cy == self.layers.1 && unit(hash(key, 9, 0, 0)) < self.entrances {
                let top = [n[0], self.entrance_top, n[2]];
                out.push(Piece::new(n, top, self.radius.0, self.water));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_plugin_sdk::serde_json::json;
    use std::collections::BTreeSet;

    fn net(v: Value) -> Network {
        Network::parse(&v, 5, &|_| Ok(20)).unwrap()
    }

    #[test]
    fn every_chamber_reaches_every_other_without_extra_links() {
        let n = net(json!({"top": -1, "bottom": -192, "links": 0}));
        assert_eq!(n.layers, (-3, -1));
        // A box of whole 4 by 4 blocks of the lattice holds its own paths.
        let [ox, oz] = n.offset;
        let cubes: Vec<[i32; 3]> = (ox..ox + 8)
            .flat_map(|x| (-3..=-1).flat_map(move |y| (oz - 4..oz + 4).map(move |z| [x, y, z])))
            .collect();
        let inside: BTreeSet<_> = cubes.iter().copied().collect();
        let mut seen = BTreeSet::from([cubes[0]]);
        let mut todo = vec![cubes[0]];
        while let Some(c) = todo.pop() {
            for axis in 0..3 {
                let mut up = c;
                up[axis] += 1;
                let mut down = c;
                down[axis] -= 1;
                for (next, linked) in [(up, n.joined(c, axis)), (down, n.joined(down, axis))] {
                    if linked && inside.contains(&next) && seen.insert(next) {
                        todo.push(next);
                    }
                }
            }
        }
        assert_eq!(seen.len(), cubes.len(), "one connected network");
        // With no extra links it is a tree inside each layer's blocks, so
        // links are what close loops.
        let count = |n: &Network| {
            cubes
                .iter()
                .flat_map(|&c| (0..3).map(move |a| (c, a)))
                .filter(|&(c, a)| {
                    let mut next = c;
                    next[a] += 1;
                    n.joined(c, a) && inside.contains(&next)
                })
                .count()
        };
        let loose = net(json!({"top": -1, "bottom": -192, "links": 0.6}));
        assert!(count(&loose) > count(&n) + 20);
    }

    #[test]
    fn tunnels_stay_inside_the_two_cubes_they_join() {
        let n = net(json!({"top": -1, "bottom": -192, "links": 1, "wander": 1,
                           "radius": 8, "chambers": 12}));
        for x in -3..3 {
            for z in -3..3 {
                for p in n.pieces(x, z) {
                    let (lo, hi) = p.bounds();
                    for i in [0, 2] {
                        let c = if i == 0 { x } else { z };
                        assert!(lo[i] >= f64::from((c - 1) * CELL), "{lo:?}");
                        assert!(hi[i] <= f64::from((c + 2) * CELL), "{hi:?}");
                    }
                    assert!(lo[1] >= -192.0 && hi[1] <= 0.0, "{lo:?} {hi:?}");
                }
            }
        }
    }

    #[test]
    fn bad_networks_say_what_is_wrong() {
        let bad = |v: Value| Network::parse(&v, 5, &|_| Ok(20)).err().unwrap();
        assert!(bad(json!({"top": -1})).contains("top and a bottom"));
        assert!(bad(json!({"top": -1, "bottom": -40})).contains("0 whole 64-cell layers"));
        assert!(bad(json!({"top": 0, "bottom": -2000})).contains("1 to 16"));
        assert!(bad(json!({"top": -1, "bottom": -64, "radius": 9})).contains("radius is 2 to 8"));
        assert!(bad(json!({"top": -1, "bottom": -64, "radius": [4, 2]})).contains("low first"));
        assert!(bad(json!({"top": -1, "bottom": -64, "links": 2})).contains("links is 0 to 1"));
        assert!(bad(json!({"top": -1, "bottom": -64, "entrances": 0.5})).contains("entrance_top"));
        assert!(
            bad(json!({"top": -1, "bottom": -64, "entrances": 0.5, "entrance_top": -10}))
                .contains("above top")
        );
        assert!(bad(json!({"top": -1, "bottom": -64, "water": {}})).contains("level"));
    }
}
