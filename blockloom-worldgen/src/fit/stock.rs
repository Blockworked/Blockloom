//! Kinds of land to start from when a creator has no graph of their own yet.
//! Each writes an ordinary `.blockgen` a person could have written: named
//! numbers on top, one height, one surface, and what grows on it. The
//! example decides which blocks fill it and where its numbers start; the
//! ranges are this tool's own and are said to be.

use super::land::Model;
use super::land::{Land, Spot, WATER};
use super::measure::nearest;
use super::search::Ground;
use serde_json::Value;
use std::collections::BTreeMap;

/// The shapes the ground can take, and how a creator would say them.
pub const KINDS: [(&str, &str); 6] = [
    ("hills", "rolling hills"),
    ("peaks", "mountains standing out of low country"),
    ("ridges", "sharp ridges"),
    ("mesas", "flat tops with steep sides"),
    ("isles", "separate isles or mounds"),
    ("dunes", "long dunes"),
];

/// Where one kind of ground shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Low,
    High,
    Steep,
    Patch,
}

/// What an example says about the blocks its land is made of.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Blocks {
    pub ground: String,
    pub others: Vec<(Role, String)>,
    /// The layer under the ground and how thick it is.
    pub soil: Option<(String, i32)>,
    /// What lies under that; empty for land that is only a surface.
    pub rock: String,
    pub water: Option<String>,
}

/// Where a kind's numbers start, read off the example.
#[derive(Clone, Debug, PartialEq)]
pub struct Hints {
    /// Nothing told how the land rises and falls, or how high it lies.
    unseen: bool,
    floating: bool,
    middle: f64,
    relief: f64,
    width: f64,
    stretch: f64,
    sea: Option<f64>,
    /// Where each kind of ground starts or ends, by role.
    edges: BTreeMap<Role, f64>,
    /// How much of the land is under water, and how much is what lies lowest
    /// and highest on it.
    shares: [f64; 3],
    patch: (f64, f64),
    things: Vec<Thing>,
}

#[derive(Clone, Debug, PartialEq)]
struct Thing {
    block: String,
    tall: (i32, i32),
    crown: Option<(String, i32)>,
    model: Option<Model>,
    on: Vec<String>,
    apart: f64,
    chance: f64,
}

fn mean(v: impl Iterator<Item = f64>) -> Option<f64> {
    let (mut sum, mut n) = (0.0, 0usize);
    for x in v {
        sum += x;
        n += 1;
    }
    (n > 0).then(|| sum / n as f64)
}

/// What is known of one cover: how high it lies, how steep it is there and
/// how much of the land it takes.
struct Cover {
    name: String,
    share: f64,
    height: Option<f64>,
    steep: Option<f64>,
    heights: Vec<f64>,
}

fn covers(land: &Land) -> Vec<Cover> {
    let [w, d] = land.size;
    let mut out: Vec<(usize, Vec<f64>, Vec<f64>)> = vec![Default::default(); land.names.len()];
    let mut known = 0usize;
    for z in 0..d {
        for x in 0..w {
            let s = land.at(x, z);
            let Some(c) = s.cover else { continue };
            known += 1;
            let of = &mut out[c as usize];
            of.0 += 1;
            if let Some(h) = s.height {
                of.1.push(h);
                let near = |x: usize, z: usize| land.at(x, z).height;
                let run = [
                    (x + 1 < w).then(|| near(x + 1, z)).flatten(),
                    (z + 1 < d).then(|| near(x, z + 1)).flatten(),
                    x.checked_sub(1).and_then(|x| near(x, z)),
                    z.checked_sub(1).and_then(|z| near(x, z)),
                ];
                if let Some(most) = run
                    .into_iter()
                    .flatten()
                    .map(|n| (n - h).abs())
                    .reduce(f64::max)
                {
                    of.2.push(most);
                }
            }
        }
    }
    out.into_iter()
        .zip(&land.names)
        .map(|((n, heights, steep), name)| Cover {
            name: name.clone(),
            share: n as f64 / known.max(1) as f64,
            height: mean(heights.iter().copied()),
            steep: mean(steep.into_iter()),
            heights,
        })
        .collect()
}

/// How much of the ground beside open water is each cover's.
fn shore(land: &Land) -> Vec<f64> {
    let [w, d] = land.size;
    let mut out = vec![0usize; land.names.len()];
    let wet = land.names.iter().position(|n| n == WATER);
    for z in 0..d {
        for x in 0..w {
            let next = [
                (x + 1 < w).then(|| land.at(x + 1, z)),
                (z + 1 < d).then(|| land.at(x, z + 1)),
                x.checked_sub(1).map(|x| land.at(x, z)),
                z.checked_sub(1).map(|z| land.at(x, z)),
            ];
            let near = |s: &Spot| s.cover.is_some_and(|c| Some(c as usize) == wet);
            if let Some(c) = land.at(x, z).cover
                && next.into_iter().flatten().any(|s| near(&s))
            {
                out[c as usize] += 1;
            }
        }
    }
    if let Some(wet) = wet {
        out[wet] = 0;
    }
    let all = out.iter().sum::<usize>().max(1) as f64;
    out.into_iter().map(|n| n as f64 / all).collect()
}

/// How many spreads from the middle a share of the land ends, taking its
/// heights to lie as a bell curve's do.
fn spreads(share: f64) -> f64 {
    let p = share.clamp(0.005, 0.995);
    (p / (1.0 - p)).ln() / 1.7
}

/// The height that best tells two sets apart, with `low` under it.
fn edge(low: &[f64], high: &[f64]) -> f64 {
    let mut all: Vec<(f64, bool)> = low
        .iter()
        .map(|h| (*h, true))
        .chain(high.iter().map(|h| (*h, false)))
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut under, mut best) = (0.0, (f64::MIN, 0.0));
    let (l, h) = (low.len().max(1) as f64, high.len().max(1) as f64);
    for (n, (at, is_low)) in all.iter().enumerate() {
        under += if *is_low { 1.0 / l } else { -1.0 / h };
        // Only between two different heights.
        if all.get(n + 1).is_none_or(|next| next.0 > *at) && under > best.0 {
            best = (under, *at);
        }
    }
    best.1
}

/// What the example's land is made of, best guess first. A second guess
/// follows when one cover could as well play another part.
pub fn blocks(
    land: &Land,
    soil: &BTreeMap<String, (String, i32)>,
    rock: Option<&str>,
) -> Vec<Blocks> {
    let all = covers(land);
    let mut dry: Vec<&Cover> = all
        .iter()
        .filter(|c| c.name != WATER && c.share > 0.004)
        .collect();
    dry.sort_by(|a, b| b.share.total_cmp(&a.share).then(a.name.cmp(&b.name)));
    let Some(ground) = dry.first() else {
        return Vec::new();
    };
    let water = all
        .iter()
        .any(|c| c.name == WATER && c.share > 0.0)
        .then(|| WATER.to_string());
    let deep = rock.map_or_else(|| "stone".to_string(), str::to_string);
    let mut heights: Vec<f64> = all.iter().flat_map(|c| c.heights.iter().copied()).collect();
    heights.sort_by(f64::total_cmp);
    let spread = match heights.len() {
        0 => 1.0,
        n => (heights[n * 9 / 10] - heights[n / 10]).max(1.0),
    };
    // With no heights to go by, what lines the water lies next above it.
    let shore = match heights.is_empty() {
        true => shore(land),
        false => vec![0.0; all.len()],
    };
    let lines = |c: &Cover| {
        let own = land.names.iter().position(|n| *n == c.name);
        own.is_some_and(|n| shore[n] > 0.5 && shore[n] > c.share * 2.0)
    };
    // How well each part suits each cover, surest first.
    let mut suits: Vec<(f64, usize, Role)> = Vec::new();
    for (n, c) in dry.iter().enumerate().skip(1).take(4) {
        let up = match (c.height, ground.height) {
            (Some(a), Some(b)) => (a - b) / spread,
            _ => 0.0,
        };
        let steep = match (c.steep, ground.steep) {
            (Some(a), Some(b)) => (a - b) / (b + 1.0),
            _ => 0.0,
        };
        let low = if lines(c) { 1.0 } else { -up * 2.0 };
        suits.push((low, n, Role::Low));
        suits.push((up * 2.0, n, Role::High));
        suits.push((steep, n, Role::Steep));
        suits.push((0.35, n, Role::Patch));
    }
    suits.sort_by(|a, b| b.0.total_cmp(&a.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    let assign = |skip: Option<(usize, Role)>| {
        let mut others: Vec<(usize, Role)> = Vec::new();
        for (_, n, role) in &suits {
            if Some((*n, *role)) == skip || others.iter().any(|(m, r)| m == n || r == role) {
                continue;
            }
            others.push((*n, *role));
        }
        others.sort_by_key(|(_, r)| match r {
            Role::Steep => 0,
            Role::Low => 1,
            Role::High => 2,
            Role::Patch => 3,
        });
        Blocks {
            ground: ground.name.clone(),
            others: others
                .into_iter()
                .map(|(n, r)| (r, dry[n].name.clone()))
                .collect(),
            soil: soil.get(&ground.name).cloned(),
            rock: deep.clone(),
            water: water.clone(),
        }
    };
    let first = assign(None);
    let mut out = vec![first.clone()];
    // The least sure of the picks, given another part.
    if let Some((_, n, role)) = suits
        .iter()
        .rev()
        .find(|(_, n, role)| first.others.contains(&(*role, dry[*n].name.clone())))
    {
        let second = assign(Some((*n, *role)));
        if second != first {
            out.push(second);
        }
    }
    out
}

impl Hints {
    /// `land` says how the ground lies and `map` what covers it, which may be
    /// two pictures of different places.
    pub fn new(land: &Land, map: &Land, blocks: &Blocks) -> Hints {
        let mut heights: Vec<f64> = land.spots.iter().filter_map(|s| s.height).collect();
        heights.sort_by(f64::total_cmp);
        let at = |q: f64| match heights.len() {
            0 => 0.0,
            n => heights[((n - 1) as f64 * q) as usize],
        };
        let middle = if heights.is_empty() { 32.0 } else { at(0.5) };
        let relief = if heights.is_empty() {
            8.0
        } else {
            ((at(0.95) - at(0.05)) * 0.9).max(1.5)
        };
        let sd = mean(heights.iter().map(|h| (h - middle).powi(2)))
            .unwrap_or(1.0)
            .sqrt();
        // How far apart two columns must be to differ as much as any two.
        let [w, d] = land.size;
        let reach = |axis: usize| -> f64 {
            let long = land.size[axis];
            let mut lag = 1;
            while lag * 2 < long {
                let rise = (0..d)
                    .step_by((d / 24).max(1))
                    .flat_map(|z| (0..w).step_by((w / 24).max(1)).map(move |x| [x, z]))
                    .filter_map(|p| {
                        let mut q = p;
                        q[axis] += lag;
                        if q[axis] >= long {
                            return None;
                        }
                        let a = land.at(p[0], p[1]).height?;
                        let b = land.at(q[0], q[1]).height?;
                        Some((a - b).powi(2))
                    });
                if mean(rise).is_some_and(|r| r.sqrt() >= sd) {
                    break;
                }
                lag += (lag / 4).max(1);
            }
            f64::from(land.scale) * lag as f64
        };
        let (x, z) = (reach(0), reach(1));
        let all = covers(map);
        let of = |name: &str| all.iter().find(|c| c.name == name);
        let main = of(&blocks.ground)
            .map(|c| c.heights.as_slice())
            .unwrap_or(&[]);
        let mut edges = BTreeMap::new();
        let mut patch = (40.0, 0.2);
        let share = |name: Option<&String>| name.and_then(|n| of(n)).map_or(0.0, |c| c.share);
        let part = |role| blocks.others.iter().find(|(r, _)| *r == role);
        let shares = [
            share(blocks.water.as_ref()),
            share(part(Role::Low).map(|(_, n)| n)),
            share(part(Role::High).map(|(_, n)| n)),
        ];
        for (role, name) in &blocks.others {
            let Some(c) = of(name) else { continue };
            match role {
                Role::Low => {
                    edges.insert(*role, edge(&c.heights, main) + 1.0);
                }
                Role::High => {
                    edges.insert(*role, edge(main, &c.heights) + 1.0);
                }
                Role::Steep => {
                    edges.insert(*role, 2.0);
                }
                // Noise is above 0.35 about a sixth of the time and above 0
                // half of it.
                Role::Patch => patch.1 = (0.5 - c.share) * 0.9,
            }
        }
        // A map alone still tells how much of the land lies under each line.
        let mut sea = mean(land.spots.iter().filter_map(|s| s.water));
        if !heights.is_empty() && all.iter().all(|c| c.heights.is_empty()) {
            let [wet, low, high] = shares;
            sea = sea.or((wet > 0.0).then(|| at(wet)));
            for (role, line) in &mut edges {
                match role {
                    Role::Low => *line = at(wet + low),
                    Role::High => *line = at(1.0 - high),
                    Role::Steep | Role::Patch => {}
                }
            }
        }
        let [w, d] = map.size;
        let cells = (w * d) as f64 * f64::from(map.scale).powi(2);
        let things = map
            .marks
            .iter()
            .flatten()
            .filter(|(_, m)| m.at.len() >= 3)
            .take(4)
            .map(|(block, m)| {
                let mut on = BTreeMap::new();
                for p in &m.at {
                    let s = [0, 1].map(|a| ((p[a * 2] - map.origin[a]) / map.scale) as usize);
                    if let Some(c) = map.at(s[0], s[1]).cover {
                        *on.entry(map.names[c as usize].clone()).or_insert(0usize) += 1;
                    }
                }
                on.retain(|name, n| name != WATER && *n * 20 >= m.at.len());
                let room: f64 = on
                    .keys()
                    .filter_map(|n| of(n))
                    .map(|c| c.share * cells)
                    .sum();
                let each = (room.max(cells * 0.05) / m.at.len() as f64).sqrt();
                let flat: Vec<[i32; 2]> = m.at.iter().map(|p| [p[0], p[2]]).collect();
                // Things rolled freely stand half their room apart; a grid's
                // stand all of it apart.
                let even = (nearest(&flat) / each).clamp(0.45, 0.95);
                let chance = ((even - 0.35) * 1.5).clamp(0.2, 0.9);
                Thing {
                    block: block.clone(),
                    tall: m.tall,
                    crown: m.crown.clone(),
                    model: m.model,
                    on: on.into_keys().collect(),
                    apart: (each * chance.sqrt()).clamp(2.0, 128.0),
                    chance,
                }
            })
            .collect();
        Hints {
            unseen: heights.is_empty(),
            floating: heights.is_empty() || !land.level,
            middle,
            relief,
            width: (x.min(z) * 2.6).clamp(12.0, 2048.0),
            stretch: (x.max(z) / x.min(z)).clamp(1.0, 6.0),
            sea,
            edges,
            shares,
            patch,
            things,
        }
    }
}

impl Hints {
    /// Moves land nobody gave a height for to the middle of the world.
    pub fn settle(&mut self, [lo, hi]: [i32; 2]) {
        let (lo, hi) = (f64::from(lo), f64::from(hi));
        if self.floating {
            let was = self.middle;
            self.middle = lo + ((hi - lo) * 0.4).min(48.0);
            // What was measured from the example's own zero moves with it.
            let lines = self.edges.iter_mut().filter(|(r, _)| **r != Role::Steep);
            for v in lines.map(|(_, v)| v).chain(&mut self.sea) {
                *v += self.middle - was;
            }
        }
        if self.unseen {
            self.relief = ((hi - lo) * 0.2).clamp(4.0, 24.0);
            let spread = self.relief * 0.34;
            let at = |share: f64| self.middle + spreads(share) * spread;
            let [wet, low, high] = self.shares;
            self.sea = (wet > 0.0).then(|| at(wet));
            for (role, line) in &mut self.edges {
                match role {
                    Role::Low => *line = at(wet + low),
                    Role::High => *line = at(1.0 - high),
                    Role::Steep | Role::Patch => {}
                }
            }
        }
        self.middle = self.middle.clamp(lo + 2.0, hi - 2.0);
    }
}

/// A block's name as part of a parameter's.
fn word(block: &str) -> String {
    let mut w: String = block
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    w.truncate(24);
    if !w.starts_with(|c: char| c.is_ascii_alphabetic()) {
        w.insert(0, 'b');
    }
    w
}

fn tidy(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract() == 0.0 {
        format!("{r:.0}")
    } else {
        format!("{r}")
    }
}

struct Numbers(Vec<String>);

impl Numbers {
    fn add(&mut self, name: &str, [value, lo, hi]: [f64; 3], unit: &str, help: &str) -> String {
        let value = value.clamp(lo, hi);
        self.0.push(format!(
            "    {}: {{\"value\": {}, \"min\": {}, \"max\": {}, \"unit\": {}, \"help\": {}}}",
            Value::from(name),
            tidy(value),
            tidy(lo),
            tidy(hi),
            Value::from(unit),
            Value::from(help),
        ));
        format!("{{\"parameter\": {}}}", Value::from(name))
    }
}

/// The `.blockgen` text of `kind`, made of `blocks` and starting from
/// `hints`.
pub fn write(kind: &str, blocks: &Blocks, hints: &Hints, ground: Ground) -> String {
    let units = format!("{}s", ground.unit);
    let units = units.as_str();
    let mut n = Numbers(Vec::new());
    let q = |s: &str| Value::from(s).to_string();
    let Hints {
        middle,
        relief,
        width,
        ..
    } = *hints;
    let around = |v: f64, by: f64| [v, v - by, v + by];
    let times = |v: f64, by: f64| [v, v / by, v * by];
    let room = (relief * 1.5).max(8.0);
    let middle = n.add(
        "land_height",
        around(middle.round(), room),
        units,
        "How high the land lies between its rises and falls",
    );
    let rise = |n: &mut Numbers, by: f64, help: &str| {
        n.add("relief", times((relief * by).max(1.0), 4.0), units, help)
    };
    let wide = |n: &mut Numbers, by: f64, help: &str| {
        n.add(
            "width",
            times((width * by).max(8.0).round(), 4.0),
            units,
            help,
        )
    };
    let sum = |parts: &[String]| {
        format!(
            "{{\"type\": \"sum\", \"inputs\": [\n      {}]}}",
            parts.join(",\n      ")
        )
    };
    let times_by =
        |by: &str, of: &str| format!("{{\"type\": \"multiply\", \"inputs\": [{by}, {of}]}}");
    let land = match kind {
        "ridges" => {
            let rise = rise(
                &mut n,
                1.3,
                "How far ridges stand over the valleys between them",
            );
            let wide = wide(&mut n, 1.0, "How far apart ridges run");
            let rough = n.add(
                "ruggedness",
                [0.3, 0.0, 1.0],
                "",
                "How broken the slopes are, 0 for smooth",
            );
            sum(&[
                middle,
                times_by(
                    &rise,
                    &format!(
                        "{{\"type\": \"normalize\", \"from_min\": 0, \"from_max\": 0.5, \"to_min\": 0.6, \"to_max\": -0.4,\n        \"input\": {{\"type\": \"abs\", \"input\": {{\"type\": \"noise2d\", \"scale\": {wide}, \"octaves\": 2, \"seed\": \"ridges\"}}}}}}"
                    ),
                ),
                format!(
                    "{{\"type\": \"multiply\", \"inputs\": [{rise}, {rough},\n        {{\"type\": \"scale\", \"scale\": 4, \"input\": {{\"type\": \"noise2d\", \"scale\": {wide}, \"octaves\": 3, \"seed\": \"breaks\"}}}}]}}"
                ),
            ])
        }
        "peaks" => {
            let rise = rise(&mut n, 1.6, "How far mountains stand over the low country");
            let wide = wide(&mut n, 1.4, "How far apart mountains stand");
            let share = n.add(
                "mountain_share",
                [-0.1, -0.4, 0.3],
                "",
                "Higher puts more of the land in the mountains",
            );
            let rough = n.add(
                "ruggedness",
                [0.12, 0.0, 0.6],
                "",
                "How uneven the low country is, as a share of the relief",
            );
            sum(&[
                middle,
                times_by(
                    &rise,
                    &format!(
                        "{{\"type\": \"max\", \"inputs\": [0, {{\"type\": \"sum\", \"inputs\": [{share},\n        {{\"type\": \"noise2d\", \"scale\": {wide}, \"octaves\": 4, \"persistence\": 0.45, \"seed\": \"mountains\"}}]}}]}}"
                    ),
                ),
                format!(
                    "{{\"type\": \"multiply\", \"inputs\": [{rise}, {rough},\n        {{\"type\": \"scale\", \"scale\": 3, \"input\": {{\"type\": \"noise2d\", \"scale\": {wide}, \"octaves\": 3, \"seed\": \"country\"}}}}]}}"
                ),
            ])
        }
        "mesas" => {
            let rise = rise(
                &mut n,
                1.0,
                "How high the flat tops stand over the low ground",
            );
            let wide = wide(&mut n, 1.2, "How wide a flat top and the gap beside it are");
            let share = n.add(
                "top_share",
                [0.0, -0.5, 0.5],
                "",
                "Above 0 more of the land is flat top, below 0 less",
            );
            let sharp = n.add(
                "wall_sharpness",
                [6.0, 1.5, 24.0],
                "",
                "How sudden the walls are",
            );
            let ripple = n.add(
                "ripple",
                [0.1, 0.0, 0.6],
                "",
                "How uneven the flat ground is, as a share of the relief",
            );
            sum(&[
                middle,
                times_by(
                    &rise,
                    &format!(
                        "{{\"type\": \"clamp\", \"min\": -0.5, \"max\": 0.5, \"input\": {}}}",
                        times_by(
                            &sharp,
                            &format!(
                                "{{\"type\": \"sum\", \"inputs\": [{share}, {{\"type\": \"noise2d\", \"scale\": {wide}, \"octaves\": 3, \"seed\": \"tops\"}}]}}"
                            )
                        )
                    ),
                ),
                format!(
                    "{{\"type\": \"multiply\", \"inputs\": [{rise}, {ripple},\n        {{\"type\": \"scale\", \"scale\": 3, \"input\": {{\"type\": \"noise2d\", \"scale\": {wide}, \"octaves\": 2, \"seed\": \"ripple\"}}}}]}}"
                ),
            ])
        }
        "isles" => {
            let rise = rise(
                &mut n,
                1.2,
                "How high a mound stands over the ground between",
            );
            let wide = wide(&mut n, 1.0, "How far apart mounds stand");
            let size = n.add(
                "mound_size",
                [0.6, 0.25, 1.2],
                "",
                "How much of its room a mound fills",
            );
            let rough = n.add(
                "ruggedness",
                [0.2, 0.0, 1.0],
                "",
                "How uneven the ground is, as a share of the relief",
            );
            sum(&[
                middle,
                times_by(
                    &rise,
                    &format!(
                        "{{\"type\": \"max\", \"inputs\": [-0.3, {{\"type\": \"sum\", \"inputs\": [{size},\n        {{\"type\": \"multiply\", \"inputs\": [-1, {{\"type\": \"cell2d\", \"scale\": {wide}, \"jitter\": 0.8, \"seed\": \"mounds\"}}]}}]}}]}}"
                    ),
                ),
                format!(
                    "{{\"type\": \"multiply\", \"inputs\": [{rise}, {rough},\n        {{\"type\": \"scale\", \"scale\": 2, \"input\": {{\"type\": \"noise2d\", \"scale\": {wide}, \"octaves\": 3, \"seed\": \"ground\"}}}}]}}"
                ),
            ])
        }
        "dunes" => {
            let rise = rise(
                &mut n,
                1.2,
                "How far a crest stands over the trough beside it",
            );
            let wide = wide(&mut n, 0.9, "How far apart crests run");
            let along_x = n.add(
                "shorter_along_x",
                [
                    if hints.stretch > 1.3 {
                        1.0 / hints.stretch
                    } else {
                        1.0
                    },
                    0.12,
                    1.0,
                ],
                "",
                "Below 1 the crests stretch along x",
            );
            let along_z = n.add(
                "shorter_along_z",
                [1.0, 0.12, 1.0],
                "",
                "Below 1 the crests stretch along z",
            );
            let rough = n.add(
                "ruggedness",
                [0.15, 0.0, 0.6],
                "",
                "How uneven the crests are, as a share of the relief",
            );
            sum(&[
                middle,
                times_by(
                    &rise,
                    &format!(
                        "{{\"type\": \"scale\", \"scale\": [{along_x}, 1, {along_z}], \"input\":\n        {{\"type\": \"normalize\", \"from_min\": 0, \"from_max\": 0.5, \"to_min\": 0.5, \"to_max\": -0.5,\n          \"input\": {{\"type\": \"abs\", \"input\": {{\"type\": \"noise2d\", \"scale\": {wide}, \"seed\": \"crests\"}}}}}}}}"
                    ),
                ),
                format!(
                    "{{\"type\": \"multiply\", \"inputs\": [{rise}, {rough},\n        {{\"type\": \"scale\", \"scale\": 2, \"input\": {{\"type\": \"noise2d\", \"scale\": {wide}, \"octaves\": 2, \"seed\": \"sand\"}}}}]}}"
                ),
            ])
        }
        _ => {
            let rise = rise(&mut n, 1.2, "How far hills rise and valleys fall");
            let wide = wide(&mut n, 1.0, "How wide a hill and the valley beside it are");
            let rough = n.add(
                "ruggedness",
                [0.45, 0.1, 0.9],
                "",
                "How much small bumps add, 0.1 for smooth",
            );
            sum(&[
                middle,
                times_by(
                    &rise,
                    &format!(
                        "{{\"type\": \"noise2d\", \"scale\": {wide}, \"octaves\": 5, \"persistence\": {rough}, \"seed\": \"hills\"}}"
                    ),
                ),
            ])
        }
    };
    let mut queue = Vec::new();
    for (role, name) in &blocks.others {
        let at = hints.edges.get(role).copied();
        queue.push(match role {
            Role::Steep => {
                let step = n.add(
                    &format!("{}_steepness", word(name)),
                    [at.unwrap_or(2.0), 0.5, 8.0],
                    units,
                    &format!("How much land must rise in two {units} to show {name}"),
                );
                let rise = |axis: &str| {
                    let side = |by: i32| {
                        let at = if axis == "x" { format!("[{by}, 0, 0]") } else { format!("[0, 0, {by}]") };
                        format!("{{\"type\": \"offset\", \"offset\": {at}, \"input\": {{\"type\": \"import\", \"name\": \"land\"}}}}")
                    };
                    format!(
                        "{{\"type\": \"abs\", \"input\": {{\"type\": \"sum\", \"inputs\": [{},\n                {{\"type\": \"multiply\", \"inputs\": [-1, {}]}}]}}}}",
                        side(1),
                        side(-1)
                    )
                };
                format!(
                    "{{\"type\": \"range\", \"density\": {{\"type\": \"max\", \"inputs\": [\n              {},\n              {}]}},\n            \"ranges\": [{{\"from\": {step}, \"material\": {}}}]}}",
                    rise("x"),
                    rise("z"),
                    q(name)
                )
            }
            Role::Low => {
                let line = n.add(
                    &format!("{}_top", word(name)),
                    around(at.unwrap_or(0.0).round(), (relief * 0.5).max(4.0)),
                    units,
                    &format!("Below this height the ground is {name}"),
                );
                format!("{{\"type\": \"horizontal\", \"top\": {line}, \"material\": {}}}", q(name))
            }
            Role::High => {
                let line = n.add(
                    &format!("{}_line", word(name)),
                    around(at.unwrap_or(0.0).round(), (relief * 0.5).max(4.0)),
                    units,
                    &format!("From this height up the ground is {name}"),
                );
                format!("{{\"type\": \"horizontal\", \"bottom\": {line}, \"material\": {}}}", q(name))
            }
            Role::Patch => {
                let wide = n.add(
                    &format!("{}_patch_width", word(name)),
                    [hints.patch.0, 8.0, 320.0],
                    units,
                    &format!("How wide patches of {name} are"),
                );
                let edge = n.add(
                    &format!("{}_rarity", word(name)),
                    [hints.patch.1, -0.6, 0.6],
                    "",
                    &format!("Higher leaves less {name}"),
                );
                format!(
                    "{{\"type\": \"range\", \"density\": {{\"type\": \"noise2d\", \"scale\": {wide}, \"octaves\": 2, \"seed\": {}}},\n            \"ranges\": [{{\"from\": {edge}, \"material\": {}}}]}}",
                    q(&format!("{name} patches")),
                    q(name)
                )
            }
        });
    }
    queue.push(q(&blocks.ground));
    let surface = if queue.len() == 1 {
        queue.remove(0)
    } else {
        format!(
            "{{\"type\": \"queue\", \"queue\": [\n            {}]}}",
            queue.join(",\n            ")
        )
    };
    let mut layers = vec![format!("{{\"thickness\": 1, \"material\": {surface}}}")];
    if let Some((soil, thick)) = &blocks.soil
        && *thick > 0
    {
        layers.push(format!(
            "{{\"thickness\": {thick}, \"material\": {}}}",
            q(soil)
        ));
    }
    let empty = match (&blocks.water, hints.sea) {
        (Some(water), Some(sea)) => {
            let level = n.add(
                "sea_level",
                around(sea.round(), 8.0),
                units,
                "Open ground below this height is under water",
            );
            format!(
                ",\n      \"empty\": {{\"type\": \"horizontal\", \"top\": {level}, \"material\": {}}}",
                q(water)
            )
        }
        _ => String::new(),
    };
    let mut props = Vec::new();
    for t in &hints.things {
        let w = word(&t.block);
        let apart = n.add(
            &format!("{w}_apart"),
            [
                t.apart.round(),
                (t.apart / 3.0).max(1.0).floor(),
                (t.apart * 3.0).ceil(),
            ],
            units,
            &format!("How much room each {} gets", t.block),
        );
        let chance = n.add(
            &format!("{w}_chance"),
            [t.chance, 0.02, 1.0],
            "",
            &format!("How often {} grows where it has room", t.block),
        );
        let on: Vec<String> = t.on.iter().map(|b| q(b)).collect();
        let tall = format!("[{}, {}]", t.tall.0.max(1), t.tall.1.max(1));
        let prop = match (&t.model, &t.crown) {
            (Some(m), _) => format!(
                "{{\"type\": \"object\", \"name\": {}, \"scale\": [{}, {}], \"radius\": {}}}",
                q(&t.block),
                tidy(m.scale.0),
                tidy(m.scale.1.max(m.scale.0)),
                tidy(m.radius)
            ),
            (None, Some((leaves, r))) => format!(
                "{{\"type\": \"tree\", \"trunk\": {}, \"leaves\": {}, \"height\": {tall}, \"radius\": {r}}}",
                q(&t.block),
                q(leaves)
            ),
            (None, None) => format!(
                "{{\"type\": \"column\", \"material\": {}, \"height\": {tall}}}",
                q(&t.block)
            ),
        };
        props.push(format!(
            "      {{\"id\": {id}, \"positions\": {{\"type\": \"triangular\", \"spacing\": {apart}, \"jitter\": 0.7, \"seed\": {id}}},\n       \"on\": [{}], \"chance\": {chance},\n       \"prop\": {prop}}}",
            on.join(", "),
            id = q(&t.block),
        ));
    }
    let props = if props.is_empty() {
        String::new()
    } else {
        format!(",\n    \"props\": [\n{}]", props.join(",\n"))
    };
    let solid = match blocks.rock.is_empty() {
        true => surface,
        false => format!(
            "{{\"type\": \"queue\", \"queue\": [\n        {{\"type\": \"depth\", \"layers\": [\n          {}]}},\n        {}]}}",
            layers.join(",\n          "),
            q(&blocks.rock),
        ),
    };
    format!(
        "{{\n  \"version\": 2,\n  \"parameters\": {{\n{}\n  }},\n  \"exports\": {{\n    \"land\": {land}\n  }},\n  \"climate\": {{\"temperature\": 0, \"moisture\": 0}},\n  \"biomes\": [{{\"name\": \"land\",\n    \"terrain\": {{\"type\": \"sum\", \"inputs\": [{{\"type\": \"import\", \"name\": \"land\"}},\n      {{\"type\": \"multiply\", \"inputs\": [-1, {{\"type\": \"y\"}}]}}]}},\n    \"materials\": {{\"type\": \"solidity\",\n      \"solid\": {solid}{empty}}}{props}}}]\n}}\n",
        n.0.join(",\n"),
    )
}
