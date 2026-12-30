//! Authored cave routes for version 2 graphs: a tunnel from point to point
//! that winds inside each 64-cell region but always meets its neighbours, so
//! any page carves it alone without asking for the volume in between.

use super::network::{self, Network};
use super::{hash, unit};
use crate::Matter;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Routes bend once inside each cube of this size.
pub const CELL: i32 = 64;
const MAX_ROUTES: usize = 64;
const MAX_POINTS: usize = 64;
const MAX_PIECES: usize = 4096;
/// Authored points stay this far inside the 32-bit range.
const MAX_COORD: i64 = 1 << 24;

/// What a cave does to one cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carve {
    Rock,
    Air,
    Water(Matter),
}

/// One straight stretch of tunnel, or a round chamber when both ends meet.
#[derive(Clone, Debug)]
pub struct Piece {
    a: [f64; 3],
    b: [f64; 3],
    r2: f64,
    water: Option<(f64, Matter)>,
    lo: [f64; 3],
    hi: [f64; 3],
}

impl Piece {
    pub(super) fn new(
        a: [f64; 3],
        b: [f64; 3],
        radius: f64,
        water: Option<(f64, Matter)>,
    ) -> Piece {
        let lo = [0, 1, 2].map(|i| a[i].min(b[i]) - radius);
        let hi = [0, 1, 2].map(|i| a[i].max(b[i]) + radius);
        Piece {
            a,
            b,
            r2: radius * radius,
            water,
            lo,
            hi,
        }
    }

    #[cfg(test)]
    pub(super) fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        (self.lo, self.hi)
    }

    fn holds(&self, p: [f64; 3]) -> bool {
        let ab = [0, 1, 2].map(|i| self.b[i] - self.a[i]);
        let ap = [0, 1, 2].map(|i| p[i] - self.a[i]);
        let len2: f64 = ab.iter().map(|v| v * v).sum();
        let t = if len2 == 0.0 {
            0.0
        } else {
            ((0..3).map(|i| ab[i] * ap[i]).sum::<f64>() / len2).clamp(0.0, 1.0)
        };
        (0..3).map(|i| (ap[i] - ab[i] * t).powi(2)).sum::<f64>() <= self.r2
    }
}

/// An optional `water` level and block: cells of a tunnel at or below the
/// level are that block.
pub(super) fn water(
    v: &Value,
    block: &dyn Fn(&Value) -> Result<Matter, String>,
) -> Result<Option<(f64, Matter)>, String> {
    match v.get("water") {
        None | Some(Value::Null) => Ok(None),
        Some(w) => {
            let level = w["level"]
                .as_f64()
                .filter(|l| l.is_finite())
                .ok_or("water needs a level")?;
            let fluid = match w.get("block") {
                None | Some(Value::Null) => block(&Value::from("water")),
                Some(b) => block(b),
            }?;
            if fluid == 0 {
                return Err("water fills with a block: name one that is not air".into());
            }
            Ok(Some((level, fluid)))
        }
    }
}

/// Columns of cubes whose network pieces are kept.
const CACHED_CUBES: usize = 1024;

/// Network pieces by network and column of cubes.
type Cubes = BTreeMap<(usize, i32, i32), Arc<Vec<Piece>>>;

/// Every route of a graph, cut into pieces when it is read, and every
/// network, whose pieces are made for each column of cubes as it is asked.
#[derive(Debug, Default)]
pub struct Caves {
    pieces: Vec<Piece>,
    networks: Vec<Network>,
    cubes: Mutex<Cubes>,
}

impl Caves {
    /// Reads `caves`: a list of routes, each `points` plus `radius`,
    /// `wander`, `seed` and an optional `water` level.
    pub fn parse(
        list: &Value,
        seed: &dyn Fn(&Value) -> u32,
        block: &dyn Fn(&Value) -> Result<Matter, String>,
    ) -> Result<Caves, String> {
        let routes = list
            .as_array()
            .filter(|l| l.len() <= MAX_ROUTES)
            .ok_or("caves lists up to 64 routes")?;
        let mut pieces = Vec::new();
        for (n, route) in routes.iter().enumerate() {
            let at = |e: &str| format!("cave route {}: {e}", n + 1);
            let points = route["points"]
                .as_array()
                .filter(|p| (2..=MAX_POINTS).contains(&p.len()))
                .ok_or_else(|| at("give it 2 to 64 points"))?
                .iter()
                .map(|p| point(p).ok_or_else(|| at("a point is [x, y, z] in whole cells")))
                .collect::<Result<Vec<_>, _>>()?;
            let radius = route["radius"].as_f64().unwrap_or(3.0);
            if !(2.0..=16.0).contains(&radius) {
                return Err(at("radius is 2 to 16 cells"));
            }
            let wander = route["wander"].as_f64().unwrap_or(0.5);
            if !(0.0..=1.0).contains(&wander) {
                return Err(at("wander is 0 to 1"));
            }
            let water = water(route, block).map_err(|e| at(&e))?;
            let route_seed = seed(route);
            for (k, pair) in points.windows(2).enumerate() {
                for (a, b) in split(pair[0], pair[1]) {
                    let mid = bend(route_seed, k as i32, a, b, wander);
                    pieces.push(Piece::new(a, mid, radius, water));
                    pieces.push(Piece::new(mid, b, radius, water));
                    if pieces.len() > MAX_PIECES {
                        return Err(
                            "caves cross too many 64-cell regions: keep routes shorter or fewer"
                                .into(),
                        );
                    }
                }
            }
        }
        Ok(Caves {
            pieces,
            ..Caves::default()
        })
    }

    /// Adds `cave_networks`.
    pub fn add_networks(
        &mut self,
        list: &Value,
        seed: &dyn Fn(&Value) -> u32,
        block: &dyn Fn(&Value) -> Result<Matter, String>,
    ) -> Result<(), String> {
        self.networks = network::parse(list, seed, block)?;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn network(&self, n: usize) -> &Network {
        &self.networks[n]
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty() && self.networks.is_empty()
    }

    /// The pieces that can touch column `x`, `z`.
    pub fn near(&self, x: f64, z: f64) -> Vec<Piece> {
        let hits =
            |p: &&Piece| (p.lo[0]..=p.hi[0]).contains(&x) && (p.lo[2]..=p.hi[2]).contains(&z);
        let cube = |v: f64| (v.floor() as i32).div_euclid(CELL);
        let mut near: Vec<Piece> = self.pieces.iter().filter(hits).cloned().collect();
        for (n, network) in self.networks.iter().enumerate() {
            let key = (n, cube(x), cube(z));
            let cached = self.cubes.lock().unwrap().get(&key).cloned();
            let pieces = cached.unwrap_or_else(|| {
                let pieces = Arc::new(network.pieces(key.1, key.2));
                let mut cubes = self.cubes.lock().unwrap();
                if cubes.len() >= CACHED_CUBES {
                    cubes.pop_first();
                }
                cubes.insert(key, pieces.clone());
                pieces
            });
            near.extend(pieces.iter().filter(hits).cloned());
        }
        near
    }

    /// What the caves in `near` do to cell `p`: water wins over air.
    pub fn at(&self, near: &[Piece], p: [f64; 3]) -> Carve {
        let mut carve = Carve::Rock;
        for piece in near {
            if !(piece.lo[1]..=piece.hi[1]).contains(&p[1]) || !piece.holds(p) {
                continue;
            }
            match piece.water {
                Some((level, fluid)) if p[1] <= level => return Carve::Water(fluid),
                _ => carve = Carve::Air,
            }
        }
        carve
    }
}

fn point(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array().filter(|a| a.len() == 3)?;
    let mut out = [0.0; 3];
    for (o, c) in out.iter_mut().zip(a) {
        let c = c.as_i64().filter(|c| c.abs() <= MAX_COORD)?;
        *o = c as f64;
    }
    Some(out)
}

/// Splits `a`..`b` where it crosses a region face. Both regions compute the
/// same crossing from the same two points, so the tunnel meets itself.
fn split(a: [f64; 3], b: [f64; 3]) -> Vec<([f64; 3], [f64; 3])> {
    let cell = f64::from(CELL);
    let mut ts = vec![0.0, 1.0];
    for i in 0..3 {
        let (lo, hi) = (a[i].min(b[i]), a[i].max(b[i]));
        let mut face = (lo / cell).floor() * cell + cell;
        while face < hi {
            ts.push((face - a[i]) / (b[i] - a[i]));
            face += cell;
        }
    }
    ts.sort_by(f64::total_cmp);
    ts.dedup();
    let at = |t: f64| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
    ts.windows(2).map(|w| (at(w[0]), at(w[1]))).collect()
}

/// The bend inside one region: the stretch's midpoint pushed sideways by up
/// to `wander` of its half length, keyed by the region it sits in.
fn bend(seed: u32, k: i32, a: [f64; 3], b: [f64; 3], wander: f64) -> [f64; 3] {
    let mid = [0, 1, 2].map(|i| (a[i] + b[i]) / 2.0);
    let cell = [0, 1, 2].map(|i| (mid[i] / f64::from(CELL)).floor() as i32);
    let half = (0..3).map(|i| (b[i] - a[i]).powi(2)).sum::<f64>().sqrt() / 2.0;
    let key = hash(
        seed ^ (k as u32).wrapping_mul(0x9e37_79b9),
        cell[0],
        cell[1],
        cell[2],
    );
    [0, 1, 2].map(|i| {
        let h = hash(key, i as i32, 0, 0);
        mid[i] + (unit(h) * 2.0 - 1.0) * wander * half
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stretch_splits_on_every_region_face_it_crosses() {
        let parts = split([-10.0, 0.0, 0.0], [130.0, 0.0, 0.0]);
        let xs: Vec<_> = parts.iter().map(|(a, b)| (a[0], b[0])).collect();
        assert_eq!(
            xs,
            [(-10.0, 0.0), (0.0, 64.0), (64.0, 128.0), (128.0, 130.0)]
        );
        // Diagonal crossings meet end to end.
        let parts = split([63.0, -1.0, -1.0], [130.0, -200.0, 70.0]);
        for w in parts.windows(2) {
            assert_eq!(w[0].1, w[1].0);
        }
        assert_eq!(parts.first().unwrap().0, [63.0, -1.0, -1.0]);
        assert_eq!(parts.last().unwrap().1, [130.0, -200.0, 70.0]);
    }

    #[test]
    fn each_bend_stays_within_its_wander() {
        let (a, b) = ([0.0, 0.0, 0.0], [40.0, 0.0, 0.0]);
        assert_eq!(bend(7, 0, a, b, 0.0), [20.0, 0.0, 0.0]);
        let m = bend(7, 0, a, b, 1.0);
        assert!((0..3).all(|i| (m[i] - [20.0, 0.0, 0.0][i]).abs() <= 20.0));
        assert_ne!(m, bend(8, 0, a, b, 1.0), "the seed moves it");
    }
}
