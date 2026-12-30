//! River networks for version 2 graphs: streams that run downhill from
//! every lattice cell to the sea, joining as they go, carved into terrain
//! a page at a time.
//!
//! Each network lays a jittered node in every square cell `spacing` cells
//! across and reads its `height` there. A node drains to the neighbour of
//! the eight around it that it falls to most steeply, so every path runs
//! strictly downhill and ends at the sea or in a hollow with no lower
//! neighbour; a stream never climbs over a divide. How wide a stretch is
//! grows with the nodes that drain through it from a fixed number of steps
//! upstream. Everything a stretch needs comes from the nodes a few cells
//! around it, so any page draws its part without the land in between.

use super::{Cache, Graph, Id, hash, unit};
use crate::Matter;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const MAX_RIVERS: usize = 4;
/// How many steps upstream a stretch counts the nodes that feed it.
const LOOK_BACK: i32 = 6;
/// Nodes, drains and stretches kept between pages, per kind.
const CACHED: usize = 1 << 15;

#[derive(Debug)]
pub struct Rule {
    height: Id,
    sea: f64,
    spacing: i32,
    seed: u32,
    /// Half widths at the source and at full flow.
    half: (f64, f64),
    /// Nodes draining through a stretch for its full width.
    flow: f64,
    depth: f64,
    water: Option<(f64, Matter)>,
    bank: f64,
    cut: f64,
    bed: Option<Matter>,
    wander: f64,
}

impl Rule {
    /// How far sideways a stretch can carve from its line.
    fn reach(&self) -> f64 {
        self.half.1 + self.bank * self.cut
    }
}

/// One straight stretch of river: `a` and `b` are `[x, bed, z]`.
#[derive(Clone, Debug)]
pub struct Stretch {
    rule: usize,
    a: [f64; 3],
    b: [f64; 3],
    half: (f64, f64),
    lo: [f64; 2],
    hi: [f64; 2],
}

/// What the rivers do to one solid cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    Rock,
    Bed(Matter),
    Air,
    Water(Matter),
}

/// A river from where it starts to where it ends or joins a bigger one.
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    /// Where its bed lies, downstream in order.
    pub bed: Vec<[f64; 3]>,
    /// Half the width of its bed at each.
    pub half: Vec<f64>,
    /// How far its water stands over the bed, and what it is.
    pub water: Option<(f64, Matter)>,
    /// How far out its banks go for each one up.
    pub bank: f64,
}

type Key = (usize, i32, i32);

#[derive(Debug, Default)]
pub struct Rivers {
    rules: Vec<Rule>,
    heights: Mutex<BTreeMap<Key, f64>>,
    drains: Mutex<BTreeMap<Key, Option<[i32; 2]>>>,
    stretches: Mutex<BTreeMap<Key, Arc<Vec<Stretch>>>>,
}

fn remember<V: Clone>(map: &Mutex<BTreeMap<Key, V>>, key: Key, make: impl FnOnce() -> V) -> V {
    if let Some(v) = map.lock().unwrap().get(&key) {
        return v.clone();
    }
    let v = make();
    let mut map = map.lock().unwrap();
    if map.len() >= CACHED {
        map.pop_first();
    }
    map.insert(key, v.clone());
    v
}

impl Rivers {
    pub(super) fn push(&mut self, rule: Rule) -> Result<(), String> {
        if self.rules.len() >= MAX_RIVERS {
            return Err(format!("rivers lists 1 to {MAX_RIVERS} networks"));
        }
        self.rules.push(rule);
        Ok(())
    }

    /// What the stretches in `near` do to solid cell `p`: water wins, then
    /// air, then a bed block.
    pub fn at(&self, near: &[Stretch], p: [f64; 3]) -> Cut {
        let mut cut = Cut::Rock;
        for s in near {
            let r = &self.rules[s.rule];
            let (dx, dz) = (s.b[0] - s.a[0], s.b[2] - s.a[2]);
            let len2 = dx * dx + dz * dz;
            let t = if len2 == 0.0 {
                0.0
            } else {
                (((p[0] - s.a[0]) * dx + (p[2] - s.a[2]) * dz) / len2).clamp(0.0, 1.0)
            };
            let side = ((p[0] - s.a[0] - dx * t).powi(2) + (p[2] - s.a[2] - dz * t).powi(2)).sqrt();
            let bed = s.a[1] + (s.b[1] - s.a[1]) * t;
            let half = s.half.0 + (s.half.1 - s.half.0) * t;
            let up = p[1] - bed;
            if up > 0.0 && up <= r.cut && side <= half + r.bank * up {
                match r.water {
                    Some((depth, fluid)) if up <= depth => return Cut::Water(fluid),
                    _ => cut = Cut::Air,
                }
            } else if let Some(b) = r.bed
                && up > -2.0
                && up <= 0.0
                && side <= half
                && cut == Cut::Rock
            {
                cut = Cut::Bed(b);
            }
        }
        cut
    }
}

impl Graph {
    /// Reads `rivers`.
    pub(super) fn river_rule(
        v: &serde_json::Value,
        height: Id,
        seed: u32,
        block: &dyn Fn(&serde_json::Value) -> Result<Matter, String>,
    ) -> Result<Rule, String> {
        let num = |key: &str, default: f64, lo: f64, hi: f64, what: &str| -> Result<f64, String> {
            match v.get(key) {
                None => Ok(default),
                Some(n) => n
                    .as_f64()
                    .filter(|n| (lo..=hi).contains(n))
                    .ok_or_else(|| format!("{key} is {what}")),
            }
        };
        let sea = v["sea"]
            .as_f64()
            .filter(|s| s.abs() <= f64::from(1 << 24))
            .ok_or("give it a sea level in cells")?;
        let spacing = num("spacing", 64.0, 16.0, 512.0, "16 to 512 cells")?.round() as i32;
        let width = match v.get("width") {
            None => (2.0, 8.0),
            Some(w) => {
                let pair = w
                    .as_array()
                    .filter(|w| w.len() == 2)
                    .and_then(|w| Some((w[0].as_f64()?, w[1].as_f64()?)));
                match pair {
                    Some((a, b)) if 1.0 <= a && a <= b && b <= 32.0 => (a, b),
                    _ => return Err("width is [narrowest, widest], 1 to 32 cells".into()),
                }
            }
        };
        let depth = num("depth", 3.0, 1.0, 32.0, "1 to 32 cells")?;
        let water = match v.get("water") {
            None | Some(serde_json::Value::Null) => None,
            Some(w) => {
                let d = w["depth"]
                    .as_f64()
                    .filter(|d| (0.0..=depth).contains(d))
                    .ok_or("water depth is 0 cells to the river's depth")?;
                let fluid = match w.get("block") {
                    None => block(&"water".into())?,
                    Some(b) => block(b)?,
                };
                Some((d, fluid))
            }
        };
        let bed = match v.get("bed") {
            None | Some(serde_json::Value::Null) => None,
            Some(b) => Some(block(b)?),
        };
        Ok(Rule {
            height,
            sea,
            spacing,
            seed,
            half: (width.0 / 2.0, width.1 / 2.0),
            flow: num("flow", 32.0, 2.0, 160.0, "2 to 160 nodes")?,
            depth,
            water,
            bank: num("bank", 1.0, 0.0, 4.0, "0 to 4 cells out for each cell up")?,
            cut: num("cut", 24.0, 1.0, 64.0, "1 to 64 cells")?,
            bed,
            wander: num("wander", 0.5, 0.0, 1.0, "0 to 1")?,
        })
    }

    fn river_node(&self, n: usize, [cx, cz]: [i32; 2]) -> [f64; 2] {
        let r = &self.rivers.rules[n];
        let s = f64::from(r.spacing);
        let jitter = |salt| 0.2 + 0.6 * unit(hash(r.seed, cx, cz, salt));
        [
            (f64::from(cx) + jitter(0)) * s,
            (f64::from(cz) + jitter(1)) * s,
        ]
    }

    fn river_height(&self, n: usize, c: [i32; 2]) -> f64 {
        remember(&self.rivers.heights, (n, c[0], c[1]), || {
            let [x, z] = self.river_node(n, c);
            let mut cache = Cache::new(self.d.len());
            self.eval(self.rivers.rules[n].height, [x, 0.0, z], &mut cache)
        })
    }

    /// The neighbour node `c` drains to: the steepest fall of the eight,
    /// none at the sea or in a hollow.
    fn river_drain(&self, n: usize, c: [i32; 2]) -> Option<[i32; 2]> {
        remember(&self.rivers.drains, (n, c[0], c[1]), || {
            let h = self.river_height(n, c);
            if h <= self.rivers.rules[n].sea {
                return None;
            }
            let [x, z] = self.river_node(n, c);
            let mut best: Option<([i32; 2], f64)> = None;
            for dz in -1..=1 {
                for dx in -1..=1 {
                    if dx == 0 && dz == 0 {
                        continue;
                    }
                    let o = [c[0] + dx, c[1] + dz];
                    let [ox, oz] = self.river_node(n, o);
                    let fall = (h - self.river_height(n, o)) / (ox - x).hypot(oz - z);
                    if fall > 0.0 && best.is_none_or(|(_, f)| fall > f) {
                        best = Some((o, fall));
                    }
                }
            }
            best.map(|(o, _)| o)
        })
    }

    /// The nodes, `c` included, whose water reaches `c` within
    /// `LOOK_BACK` steps.
    fn river_flow(&self, n: usize, c: [i32; 2]) -> u32 {
        let mut count = 0;
        for dz in -LOOK_BACK..=LOOK_BACK {
            for dx in -LOOK_BACK..=LOOK_BACK {
                let mut at = [c[0] + dx, c[1] + dz];
                for _ in 0..=LOOK_BACK {
                    if at == c {
                        count += 1;
                        break;
                    }
                    match self.river_drain(n, at) {
                        // A path moves one cell a step: it can't come back
                        // in time once it is further than the steps left.
                        Some(next) => at = next,
                        None => break,
                    }
                }
            }
        }
        count
    }

    /// The stretches leaving node `c`, bent once in the middle.
    fn river_stretches(&self, n: usize, c: [i32; 2]) -> Arc<Vec<Stretch>> {
        remember(&self.rivers.stretches, (n, c[0], c[1]), || {
            let r = &self.rivers.rules[n];
            let Some(d) = self.river_drain(n, c) else {
                return Arc::new(Vec::new());
            };
            let (fc, fd) = (self.river_flow(n, c), self.river_flow(n, d));
            let half = |f: u32| {
                let t = ((f64::from(f) - 1.0) / (r.flow - 1.0))
                    .clamp(0.0, 1.0)
                    .sqrt();
                r.half.0 + (r.half.1 - r.half.0) * t
            };
            let (ha, hb) = (half(fc), half(fd).max(half(fc)));
            let [ax, az] = self.river_node(n, c);
            let [bx, bz] = self.river_node(n, d);
            let a = [ax, self.river_height(n, c) - r.depth, az];
            let b = [bx, self.river_height(n, d) - r.depth, bz];
            let bend = r.wander * (unit(hash(r.seed, c[0], c[1], 2)) - 0.5);
            let mid = [
                (ax + bx) / 2.0 - (bz - az) * bend,
                (a[1] + b[1]) / 2.0,
                (az + bz) / 2.0 + (bx - ax) * bend,
            ];
            let hm = (ha + hb) / 2.0;
            let pad = r.reach().max(hb + r.bank * r.cut);
            let stretch = |a: [f64; 3], b: [f64; 3], half: (f64, f64)| Stretch {
                rule: n,
                a,
                b,
                half,
                lo: [a[0].min(b[0]) - pad, a[2].min(b[2]) - pad],
                hi: [a[0].max(b[0]) + pad, a[2].max(b[2]) + pad],
            };
            let mut out = Vec::with_capacity(2);
            // A source starts halfway down its first stretch, not on the
            // node at the top of its hill.
            if fc > 1 {
                out.push(stretch(a, mid, (ha, hm)));
            }
            out.push(stretch(mid, b, (hm, hb)));
            Arc::new(out)
        })
    }

    /// The stretches that can touch column `x`, `z`.
    pub(super) fn rivers_near(&self, x: f64, z: f64) -> Vec<Stretch> {
        let mut near = Vec::new();
        for (n, r) in self.rivers.rules.iter().enumerate() {
            // A stretch stays within its two cells and half a cell of bend.
            let around = (r.reach() / f64::from(r.spacing)).ceil() as i32 + 2;
            let [cx, cz] = [x, z].map(|v| (v.floor() as i32).div_euclid(r.spacing));
            for dz in -around..=around {
                for dx in -around..=around {
                    for s in self.river_stretches(n, [cx + dx, cz + dz]).iter() {
                        if (s.lo[0]..=s.hi[0]).contains(&x) && (s.lo[1]..=s.hi[1]).contains(&z) {
                            near.push(s.clone());
                        }
                    }
                }
            }
        }
        near
    }

    /// Every river with a part between `lo` and `hi`, each whole.
    pub fn streams(&self, lo: [f64; 2], hi: [f64; 2]) -> Vec<Stream> {
        let mut out = Vec::new();
        for (n, r) in self.rivers.rules.iter().enumerate() {
            let cell = |v: f64| (v.floor() as i32).div_euclid(r.spacing);
            let (from, to) = (lo.map(|v| cell(v) - 1), hi.map(|v| cell(v) + 1));
            // The one that brings a node most water runs on through it.
            let main = |c: [i32; 2]| {
                let mut best: Option<([i32; 2], u32)> = None;
                for dz in -1..=1 {
                    for dx in -1..=1 {
                        let o = [c[0] + dx, c[1] + dz];
                        if o == c || self.river_drain(n, o) != Some(c) {
                            continue;
                        }
                        let flow = self.river_flow(n, o);
                        if best.is_none_or(|(_, f)| flow > f) {
                            best = Some((o, flow));
                        }
                    }
                }
                best.map(|(o, _)| o)
            };
            let inside = |c: [i32; 2]| (0..2).all(|a| (from[a]..=to[a]).contains(&c[a]));
            for z in from[1]..=to[1] {
                for x in from[0]..=to[0] {
                    let start = [x, z];
                    // Not its first node in view: another one goes through it.
                    if self.river_drain(n, start).is_none() || main(start).is_some_and(inside) {
                        continue;
                    }
                    let mut stream = Stream {
                        bed: Vec::new(),
                        half: Vec::new(),
                        water: r.water,
                        bank: r.bank,
                    };
                    let mut at = start;
                    while let Some(next) = self.river_drain(n, at) {
                        for s in self.river_stretches(n, at).iter() {
                            if stream.bed.is_empty() {
                                stream.bed.push(s.a);
                                stream.half.push(s.half.0);
                            }
                            stream.bed.push(s.b);
                            stream.half.push(s.half.1);
                        }
                        if main(next) != Some(at) || !inside(next) {
                            break;
                        }
                        at = next;
                    }
                    out.push(stream);
                }
            }
        }
        out
    }

    /// What rivers do to cell `p`, solid before them.
    pub(super) fn river_cut(&self, near: &[Stretch], p: [f64; 3]) -> Cut {
        if near.is_empty() {
            Cut::Rock
        } else {
            self.rivers.at(near, p)
        }
    }

    #[cfg(test)]
    pub(super) fn river_plan(&self, n: usize, c: [i32; 2]) -> (f64, Option<[i32; 2]>, u32) {
        (
            self.river_height(n, c),
            self.river_drain(n, c),
            self.river_flow(n, c),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::{parse, tests::blocks};
    use super::*;
    use crate::SIDE;

    /// Land rising 0.08 a cell toward +x with hills of 10, the sea at 0.
    const LAND: &str = r#"{"type": "sum", "inputs": [30,
        {"type": "multiply", "inputs": [{"type": "x"}, 0.08]},
        {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 90, "seed": "hills"}, 10]}]}"#;

    fn valley(rivers: &str) -> String {
        format!(
            r#"{{"version": 2, "transition": 0,
              "climate": {{"temperature": 0, "moisture": 0}},
              "biomes": [{{"name": "land",
                "terrain": {{"type": "less", "inputs": [{{"type": "y"}}, {LAND}]}},
                "materials": {{"type": "solidity", "solid": "stone"}}}}],
              "rivers": [{rivers}]}}"#
        )
    }

    fn rivers() -> String {
        format!(
            r#"{{"height": {LAND}, "sea": 0, "spacing": 64, "seed": "rivers", "width": [2, 8],
                "depth": 3, "water": {{"depth": 2}}, "bed": "sand"}}"#
        )
    }

    fn graph() -> Graph {
        parse(&valley(&rivers()), 1, &blocks).unwrap()
    }

    #[test]
    fn every_node_runs_downhill_to_the_sea_or_a_hollow_and_gathers_flow() {
        let g = graph();
        let (mut seas, mut hollows, mut widest) = (0, 0, 0);
        for cz in -4..=4 {
            for cx in -8..=4 {
                let mut at = [cx, cz];
                let (mut h, mut down, _) = g.river_plan(0, at);
                for _ in 0..64 {
                    let Some(next) = down else { break };
                    assert!((next[0] - at[0]).abs() <= 1 && (next[1] - at[1]).abs() <= 1);
                    let (nh, nd, _) = g.river_plan(0, next);
                    assert!(nh < h, "{at:?} {h} drains up to {next:?} {nh}");
                    (at, h, down) = (next, nh, nd);
                }
                assert!(down.is_none(), "a path from {cx} {cz} ended");
                if h <= 0.0 {
                    seas += 1;
                } else {
                    hollows += 1;
                }
                widest = widest.max(g.river_plan(0, at).2);
            }
        }
        assert!(seas > hollows, "{seas} reach the sea, {hollows} a hollow");
        assert!(widest >= 8, "{widest} nodes gather at a mouth");
    }

    #[test]
    fn streams_run_down_whole_and_share_no_stretch() {
        let g = graph();
        let streams = g.streams([-300.0, -200.0], [200.0, 200.0]);
        assert!(streams.len() > 4, "{}", streams.len());
        let mut seen = std::collections::BTreeSet::new();
        let mut wet = 0;
        for s in &streams {
            assert_eq!(s.bed.len(), s.half.len());
            assert!(s.bed.windows(2).all(|w| w[1][1] < w[0][1]), "it runs down");
            assert!(s.half.iter().all(|h| (1.0..=4.0).contains(h)));
            for w in s.bed.windows(2) {
                let key = [w[0][0], w[0][2], w[1][0], w[1][2]].map(f64::to_bits);
                assert!(seen.insert(key), "two streams share a stretch");
                // Its water is there wherever the land reaches up to it.
                let mid = [0, 2].map(|a| (w[0][a] + w[1][a]) / 2.0);
                let read = super::super::field::Reading {
                    within: [-64, 128],
                    caves: false,
                    hollows: false,
                };
                let spot = g.land_at(mid[0], mid[1], &read).unwrap();
                let bed = (w[0][1] + w[1][1]) / 2.0;
                assert!(spot.over != 0 || spot.height < bed, "{mid:?}");
                wet += usize::from(spot.over != 0);
            }
        }
        assert!(
            streams.iter().any(|s| s.bed.len() > 6),
            "one gathers others"
        );
        assert!(wet * 2 > seen.len(), "{wet} of {}", seen.len());
    }

    /// The highest whole cell under the river bed at `p`, and the land height.
    fn bed_at(g: &Graph, p: [f64; 2]) -> (i32, f64) {
        let mut cache = Cache::new(g.d.len());
        let h = g.eval(g.rivers.rules[0].height, [p[0], 0.0, p[1]], &mut cache);
        ((h - 3.0).ceil() as i32 - 1, h)
    }

    #[test]
    fn a_river_holds_water_over_a_sand_bed_at_every_node_down_to_the_sea() {
        let g = graph();
        // The fed node with the longest run on land before the coast.
        let run = |mut at: [i32; 2]| {
            let mut n = 0;
            while let (h, Some(next), _) = g.river_plan(0, at) {
                if h <= 4.0 {
                    break;
                }
                (at, n) = (next, n + 1);
            }
            n
        };
        let mut best = ([0, 0], 0);
        for cz in -4..=4 {
            for cx in -6..=6 {
                let (_, _, flow) = g.river_plan(0, [cx, cz]);
                let n = run([cx, cz]);
                if flow > 1 && n > best.1 {
                    best = ([cx, cz], n);
                }
            }
        }
        assert!(best.1 >= 4, "a run of {} nodes", best.1);
        let mut at = best.0;
        let mut checked = 0;
        loop {
            let (h, down, _) = g.river_plan(0, at);
            if h <= 4.0 {
                break;
            }
            let node = g.river_node(0, at);
            let [x, z] = node.map(|v| v.floor() as i32);
            let column = |y: i32| {
                let page = g.page(
                    1,
                    [x.div_euclid(SIDE), y.div_euclid(SIDE), z.div_euclid(SIDE)],
                );
                page.unwrap().get([x, y, z]).unwrap()
            };
            let (bed, _) = bed_at(&g, node);
            assert_eq!(column(bed), 4, "sand at {x} {bed} {z}");
            assert_eq!(column(bed + 1), 20, "water at {x} {} {z}", bed + 1);
            assert_eq!(column(bed + 3), 0, "air over the water at {x} {z}");
            checked += 1;
            match down {
                Some(next) => at = next,
                None => break,
            }
        }
        assert!(checked >= 3, "{checked} nodes checked");
    }

    #[test]
    fn pages_draw_the_same_river_in_any_order_and_as_full_columns() {
        let pages: Vec<[i32; 3]> = (-4..=-1)
            .flat_map(|x| (-1..=1).flat_map(move |z| (0..=1).map(move |y| [x, y, z])))
            .collect();
        let draw = |g: &Graph, order: &[[i32; 3]]| {
            let mut cells = BTreeMap::new();
            for at in order {
                let page = g.page(1, *at).unwrap();
                let o = page.origin();
                for i in 0..SIDE * SIDE * SIDE {
                    let l = [i % SIDE, i / SIDE % SIDE, i / (SIDE * SIDE)];
                    cells.insert([o[0] + l[0], o[1] + l[1], o[2] + l[2]], page.local(l));
                }
            }
            cells
        };
        let g = graph();
        let cells = draw(&g, &pages);
        let water = cells.values().filter(|b| **b == 20).count();
        assert!(water > 200, "{water} water cells");
        let mut back = pages.clone();
        back.reverse();
        assert_eq!(draw(&graph(), &back), cells);
        // The full-column path carves the same cells.
        for x in (-128..0).step_by(7) {
            for z in (-32..64).step_by(5) {
                let column = g.terrain_column(1, x, z, 64);
                for y in 0..64 {
                    assert_eq!(column.blocks[y as usize], cells[&[x, y, z]], "{x} {y} {z}");
                }
            }
        }
    }

    #[test]
    fn bad_rivers_say_what_is_wrong() {
        let err = |r: &str| parse(&valley(r), 1, &blocks).unwrap_err();
        assert_eq!(
            err(r#"{"sea": 0}"#),
            "river network 1: give it a height: the land's height in cells"
        );
        assert_eq!(
            err(r#"{"height": {"type": "y"}, "sea": 0}"#),
            "river network 1: height is read once per node: give it a density that does not read y"
        );
        assert_eq!(
            err(r#"{"height": 0}"#),
            "river network 1: give it a sea level in cells"
        );
        assert_eq!(
            err(r#"{"height": 0, "sea": 0, "spacing": 8}"#),
            "river network 1: spacing is 16 to 512 cells"
        );
        assert_eq!(
            err(r#"{"height": 0, "sea": 0, "width": [9, 4]}"#),
            "river network 1: width is [narrowest, widest], 1 to 32 cells"
        );
        assert_eq!(
            err(r#"{"height": 0, "sea": 0, "depth": 2, "water": {"depth": 3}}"#),
            "river network 1: water depth is 0 cells to the river's depth"
        );
        let five = [r#"{"height": 0, "sea": 0}"#; 5].join(", ");
        assert_eq!(err(&five), "rivers lists 1 to 4 networks");
        let v1 = r#"{"biome_map": 0, "biomes": [{"name": "a", "terrain": 0, "materials": "stone"}], "rivers": []}"#;
        assert_eq!(
            parse(v1, 1, &blocks).unwrap_err(),
            "rivers are version 2: set version to 2"
        );
    }
}
