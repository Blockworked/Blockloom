//! Rules for hand-built stamps, read off where a creator stood them. The
//! rule says how much room each gets, how evenly they are spread and what
//! they stand on, so new land gets new huts in the same manner; the
//! example's own spots are never copied.
//!
//! What a handful of huts can tell is little, and the answer says so.

use super::evidence::Stamped;
use super::land::{Land, WATER};
use super::measure::nearest;
use super::search::{Ground, Place};
use crate::Matter;
use crate::graph;
use crate::graph::prefab::Prefab;
use crate::seed32;
use crate::source;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The farthest a prop may reach from where it stands.
const PROP_REACH: i32 = 16;
const PROP_TALL: i32 = 64;
/// Steps a building's level ground takes to run back into the land.
const BED: i32 = 5;
/// Fewer stamps than this say how one looks, not how they are spread.
pub const ENOUGH: usize = 3;

/// One stamp's rule, before it goes into a graph.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    /// The rule's own name, taken from the stamp's file.
    pub id: String,
    pub stamp: String,
    pub on: Vec<String>,
    pub spacing: i32,
    pub jitter: f64,
    pub chance: f64,
    /// Quarter turns the example shows.
    pub turns: BTreeSet<u8>,
    /// The lowest and highest ground it was seen on, where the new land has
    /// the example's heights.
    pub floor: Option<(i32, i32)>,
    /// How many cells of it stand below the ground around it.
    pub sunk: i32,
    /// Its lowest cell, counted from its pivot.
    pub low: i32,
    /// Too big, or cuts into the ground: placed as a structure.
    pub structure: bool,
    /// Steps around it over which its ground is levelled, on land that isn't
    /// made of blocks.
    pub bed: Option<i32>,
    pub seen: usize,
    /// How many a stretch as big as the example should hold, likely.
    pub likely: (f64, f64),
}

/// A file name as a rule's name.
fn stem(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.split('.').next().unwrap_or(file).to_string()
}

/// How a scatter looks: how many for its room, and how far the mean and the
/// closest pair stand apart, both against that room.
fn shape(at: &[[i32; 2]], room: f64) -> [f64; 3] {
    let each = (room / at.len().max(1) as f64).sqrt();
    let mut closest = f64::INFINITY;
    for (n, a) in at.iter().enumerate() {
        for b in &at[n + 1..] {
            let d = [0, 1].map(|k| f64::from(a[k] - b[k]));
            closest = closest.min((d[0] * d[0] + d[1] * d[1]).sqrt());
        }
    }
    [
        at.len() as f64,
        nearest(at) / each,
        if closest.is_finite() {
            closest / each
        } else {
            1.0
        },
    ]
}

/// The spread that looks most like `want` in a stretch this size:
/// spacing, jitter and chance. Each guess is really rolled out, on many
/// stretches, because a short row of numbers for so few points says less
/// than the points a rule would give.
fn spread(want: [f64; 3], size: [i32; 2], share: f64, least: i32) -> (i32, f64, f64) {
    let room = f64::from(size[0]) * f64::from(size[1]) * share;
    let mut best = (f64::INFINITY, (least, 0.7, 1.0));
    for chance in [1.0, 0.75, 0.5, 0.3] {
        let spacing = ((room * chance / want[0]).sqrt().round() as i32).clamp(least, 4096);
        for jitter in [0.0f64, 0.25, 0.5, 0.75, 1.0] {
            let (mut far, mut rolled) = ([0.0; 3], 0.0);
            for turn in 0..24 {
                let at = graph::survey::scatter(
                    spacing,
                    jitter,
                    chance,
                    0x51f1_5e1d_u32.wrapping_mul(turn + 1),
                    [0, 0],
                    [size[0] - 1, size[1] - 1],
                );
                if at.len() < 2 {
                    continue;
                }
                // Points on the wrong ground fall away at random here.
                let got = shape(&at, f64::from(size[0]) * f64::from(size[1]));
                for (f, g) in far.iter_mut().zip(got) {
                    *f += g;
                }
                rolled += 1.0;
            }
            if rolled == 0.0 {
                continue;
            }
            let got = far.map(|f| f / rolled);
            let count = (got[0] * share / want[0]).ln().abs();
            let even = (got[1] - want[1]).abs();
            let close = (got[2] - want[2]).abs() * 0.5;
            // Plainer rules win near ties.
            let plain = (1.0 - chance) * 0.02 + (jitter - 0.5f64).abs() * 0.01;
            let off = count + even + close + plain;
            if off < best.0 {
                best = (off, (spacing, jitter, chance));
            }
        }
    }
    best.1
}

/// The usual height of the ground `far` blocks from `at`, on every side.
fn around(land: &Land, at: [i32; 3], far: i32) -> Option<i32> {
    let mut near = Vec::new();
    for n in -far..=far {
        for [dx, dz] in [[n, -far], [n, far], [-far, n], [far, n]] {
            let p = [at[0] + dx, at[2] + dz];
            let c = [0, 1].map(|a| (p[a] - land.origin[a]).div_euclid(land.scale));
            if (0..2).all(|a| (0..land.size[a] as i32).contains(&c[a])) {
                near.extend(land.at(c[0] as usize, c[1] as usize).height);
            }
        }
    }
    near.sort_by(f64::total_cmp);
    near.get(near.len() / 2).map(|h| h.round() as i32)
}

/// Rules for every stamp seen standing in `examples`, and what was left
/// out and why.
pub fn infer(
    examples: &[(&Land, &[Stamped])],
    prefabs: &BTreeMap<String, std::sync::Arc<Prefab>>,
    words: Ground,
) -> (Vec<Rule>, Vec<String>) {
    // A cube's top is a step over its cell; smooth ground is where it is.
    let over = i32::from(!words.smooth);
    let (mut rules, mut notes) = (Vec::new(), Vec::new());
    let paths: BTreeSet<&str> = examples
        .iter()
        .flat_map(|(_, s)| s.iter().map(|s| s.stamp.as_str()))
        .collect();
    let mut ids = BTreeSet::new();
    for path in paths {
        // The example that shows the most of it speaks for it.
        let Some((land, stamps)) = examples
            .iter()
            .map(|(land, s)| {
                let own: Vec<&Stamped> = s.iter().filter(|s| s.stamp == path).collect();
                (*land, own)
            })
            .max_by_key(|(_, s)| s.len())
        else {
            continue;
        };
        if stamps.len() < ENOUGH {
            notes.push(format!(
                "{path} stands in the example {} time{}: {ENOUGH} or more are needed to tell how they are spread, so it got no rule",
                stamps.len(),
                if stamps.len() == 1 { "" } else { "s" }
            ));
            continue;
        }
        let Some(prefab) = prefabs.get(path) else {
            notes.push(format!("{path} is not among the project's stamps any more"));
            continue;
        };
        let mut on: BTreeMap<String, usize> = BTreeMap::new();
        let wide = [0, 2]
            .iter()
            .map(|a| prefab.lo[*a].abs().max(prefab.hi[*a].abs()))
            .max()
            .unwrap_or(0);
        let (mut floors, mut sunk) = (Vec::new(), Vec::new());
        for s in &stamps {
            let base = s.at[1] + prefab.lo[1];
            let ground = around(land, s.at, wide + 1).unwrap_or(base - over);
            floors.push(ground);
            sunk.push(ground + over - base);
            let at = [0, 1].map(|a| (s.at[a * 2] - land.origin[a]).div_euclid(land.scale));
            // A stamp hides the ground under it, so its neighbours tell.
            for ring in 0..24i32 {
                let mut near = Vec::new();
                for dz in -ring..=ring {
                    for dx in -ring..=ring {
                        let p = [at[0] + dx, at[1] + dz];
                        if dx.abs().max(dz.abs()) == ring
                            && (0..2).all(|a| (0..land.size[a] as i32).contains(&p[a]))
                        {
                            near.extend(land.at(p[0] as usize, p[1] as usize).cover);
                        }
                    }
                }
                if let Some(c) = near
                    .iter()
                    .max_by_key(|c| near.iter().filter(|d| d == c).count())
                {
                    *on.entry(land.names[*c as usize].clone()).or_default() += 1;
                    break;
                }
            }
        }
        on.remove(WATER);
        let known: Vec<u16> = land.spots.iter().filter_map(|s| s.cover).collect();
        let fits = known
            .iter()
            .filter(|c| on.contains_key(&land.names[**c as usize]))
            .count();
        let share = (fits as f64 / known.len().max(1) as f64).clamp(0.05, 1.0);
        let size = land.size.map(|n| n as i32 * land.scale);
        let flat: Vec<[i32; 2]> = stamps.iter().map(|s| [s.at[0], s.at[2]]).collect();
        let area = f64::from(size[0]) * f64::from(size[1]) * share;
        sunk.sort_unstable();
        let sunk = sunk[sunk.len() / 2];
        let clears = prefab.cells.iter().any(|(_, b)| *b == 0);
        let structure =
            words.smooth || wide > PROP_REACH || prefab.hi[1] > PROP_TALL || clears || sunk != 0;
        let (spacing, jitter, chance) = spread(shape(&flat, area), size, share, wide.max(2));
        let mut id = stem(path);
        while !ids.insert(id.clone()) {
            id.push_str("_b");
        }
        let n = stamps.len() as f64;
        rules.push(Rule {
            id,
            stamp: path.to_string(),
            on: on.into_keys().collect(),
            spacing,
            jitter,
            chance,
            turns: stamps.iter().map(|s| s.turn).collect(),
            floor: floors
                .iter()
                .copied()
                .min()
                .zip(floors.iter().copied().max()),
            sunk,
            low: prefab.lo[1],
            structure,
            bed: words.smooth.then_some(BED),
            seen: stamps.len(),
            // Two spreads of a count this small.
            likely: ((n - 2.0 * n.sqrt()).max(0.0), n + 2.0 * n.sqrt()),
        });
    }
    (rules, notes)
}

impl Rule {
    /// The rule as one entry of a biome's `props`.
    fn prop(&self, id: &str) -> String {
        let one = |turn: u8| match turn {
            0 => json!({"type": "prefab", "file": self.stamp}),
            t => json!({"type": "prefab", "file": self.stamp, "turns": t}),
        };
        let turns: Vec<Value> = self.turns.iter().map(|t| one(*t)).collect();
        let prop = match turns.as_slice() {
            [one] => one.clone(),
            many => json!({"type": "weighted", "entries": many
                .iter()
                .map(|p| json!({"weight": 1, "prop": p}))
                .collect::<Vec<_>>()}),
        };
        format!(
            "{{\"id\": {}, \"positions\": {{\"type\": \"grid\", \"spacing\": {}, \"jitter\": {}, \"seed\": {}}},\n       \"on\": {}, \"chance\": {},\n       \"prop\": {prop}}}",
            Value::from(id),
            self.spacing,
            self.jitter,
            Value::from(self.id.as_str()),
            json!(self.on),
            self.chance,
        )
    }

    /// The rule as one entry of the graph's `structures`.
    fn structure(&self, within: [i32; 2]) -> String {
        let (lo, hi) = self.floor.map_or((within[0], within[1]), |(lo, hi)| {
            let room = ((hi - lo) / 2).max(6);
            (lo - room, hi + room)
        });
        let lo = lo.max(within[0]);
        let hi = hi.min(within[1] - 1).min(lo + 511);
        let rotate = self.turns.len() > 1;
        let mut piece = json!({"type": "prefab", "file": self.stamp});
        let up = -(self.sunk + self.low);
        if up != 0 {
            piece["at"] = json!([0, up, 0]);
        }
        if !rotate && let Some(t) = self.turns.first().filter(|t| **t > 0) {
            piece["turns"] = json!(t);
        }
        let bed = match self.bed {
            Some(n) => format!(" \"bed\": {n},"),
            None => String::new(),
        };
        format!(
            "{{\"name\": {id}, \"seed\": {id},\n     \"positions\": {{\"type\": \"grid\", \"spacing\": {}, \"jitter\": {}, \"seed\": {id}}},\n     \"floor\": [{lo}, {hi}], \"chance\": {}, \"rotate\": {rotate},{bed}\n     \"pieces\": [{piece}]}}",
            self.spacing,
            self.jitter,
            self.chance,
            id = Value::from(self.id.as_str()),
        )
    }

    /// What the rule does, in a creator's words.
    pub fn say(&self, words: Ground) -> String {
        let far = f64::from(self.spacing) / self.chance.sqrt();
        format!(
            "{} from {} seen: one about every {:.0} {}s on {}, {}",
            self.id,
            self.seen,
            far,
            words.unit,
            match self.floor.filter(|_| self.structure) {
                Some((lo, hi)) if words.smooth => format!("ground {lo} to {}", words.up(hi)),
                Some((lo, hi)) => format!("ground from Y {lo} to {hi}"),
                None if self.structure || self.on.is_empty() => "dry ground".into(),
                None => self.on.join(" or "),
            },
            match self.jitter {
                j if j <= 0.25 => "in even rows",
                j if j <= 0.6 => "loosely spaced",
                _ => "scattered",
            }
        )
    }
}

/// Whether anything under `v` names one of `blocks`.
fn names(v: &Value, blocks: &[String]) -> bool {
    match v {
        Value::String(s) => blocks.iter().any(|b| b == s),
        Value::Array(list) => list.iter().any(|v| names(v, blocks)),
        Value::Object(map) => map.values().any(|v| names(v, blocks)),
        _ => false,
    }
}

/// `text` with `rules` added after everything it already places. Named
/// rules leave the others where they were.
pub fn write(text: &str, rules: &[Rule], within: [i32; 2]) -> Result<String, String> {
    let mut text = text.to_string();
    for rule in rules {
        let doc = source::read(&text)?.value;
        if rule.structure {
            if doc["version"].as_u64() != Some(2) {
                return Err(format!(
                    "{} needs a version 2 graph to be placed in: it is too big for a prop or cuts into the ground",
                    rule.stamp
                ));
            }
            let entry = rule.structure(within);
            text = if doc["structures"].is_array() {
                source::append_item(&text, "/structures", &entry)?
            } else {
                source::append_member(&text, "", "structures", &format!("[\n    {entry}]"))?
            };
            continue;
        }
        let (at, list) = match doc["domains"].as_array() {
            // The highest surface is the one people walk on.
            Some(d) => {
                let n = (0..d.len())
                    .max_by_key(|n| d[*n]["priority"].as_i64().unwrap_or(0))
                    .unwrap_or(0);
                (format!("/domains/{n}/biomes"), d[n]["biomes"].clone())
            }
            None => ("/biomes".to_string(), doc["biomes"].clone()),
        };
        let list = list.as_array().cloned().unwrap_or_default();
        let mut homes: Vec<usize> = (0..list.len())
            .filter(|n| rule.on.is_empty() || names(&list[*n]["materials"], &rule.on))
            .collect();
        if homes.is_empty() {
            homes = (0..list.len()).collect();
        }
        for (k, n) in homes.iter().enumerate() {
            let id = match k {
                0 => rule.id.clone(),
                _ => format!("{} {}", rule.id, k + 1),
            };
            let entry = rule.prop(&id);
            let props = format!("{at}/{n}/props");
            text = if list[*n]["props"].is_array() {
                source::append_item(&text, &props, &entry)?
            } else {
                source::append_member(
                    &text,
                    &format!("{at}/{n}"),
                    "props",
                    &format!("[\n      {entry}]"),
                )?
            };
        }
    }
    Ok(text)
}

/// How many of each rule's stamps really stand in a stretch as big as the
/// example, averaged over `seeds`.
pub fn counts(
    make: &dyn Fn(i64) -> Result<graph::Graph, String>,
    rules: &[Rule],
    size: [i32; 2],
    seeds: &[i64],
    place: &Place,
) -> Result<Vec<f64>, String> {
    let mut out = vec![0.0; rules.len()];
    let hi = size.map(|s| s - 1);
    let built: Vec<usize> = (0..rules.len()).filter(|n| rules[*n].structure).collect();
    for seed in seeds {
        let graph = make(*seed)?;
        // Structures come last, in the order they were written.
        let first = graph.structure_count() - built.len();
        let props = graph.stands(seed32(*seed), [0, 0], hi, place.within);
        let placed = graph.placed([0, 0], hi, place.within);
        for (n, rule) in rules.iter().enumerate() {
            out[n] += if rule.structure {
                placed
                    .iter()
                    .filter(|p| built.get(p.rule.wrapping_sub(first)) == Some(&n))
                    .count() as f64
            } else {
                props
                    .iter()
                    .filter(|s| {
                        s.dry
                            && graph.prop_id(s.rule).is_some_and(|id| {
                                id == rule.id
                                    || id
                                        .strip_prefix(&rule.id)
                                        .is_some_and(|r| r.starts_with(' '))
                            })
                    })
                    .count() as f64
            };
        }
    }
    for v in &mut out {
        *v /= seeds.len().max(1) as f64;
    }
    Ok(out)
}

/// Finds `prefab` standing in a box of cells, whichever way it is turned.
/// `at` answers for any cell; `lo` and `hi` bound where its pivot may be.
pub fn find(
    prefab: &Prefab,
    lo: [i32; 3],
    hi: [i32; 3],
    at: &dyn Fn([i32; 3]) -> Matter,
) -> Vec<([i32; 3], u8)> {
    let mut out: Vec<([i32; 3], u8)> = Vec::new();
    // The block it has fewest of is the quickest to rule places out by.
    let mut count: BTreeMap<Matter, usize> = BTreeMap::new();
    for (_, b) in prefab.cells.iter().filter(|(_, b)| *b != 0) {
        *count.entry(*b).or_default() += 1;
    }
    let Some((&rare, _)) = count.iter().min_by_key(|(b, n)| (**n, **b)) else {
        return out;
    };
    let mut seen: Vec<Vec<([i32; 3], Matter)>> = Vec::new();
    for turn in 0..4u8 {
        let Some(cells) = prefab.turned(turn) else {
            continue;
        };
        let mut sorted = cells.to_vec();
        sorted.sort();
        // A stamp that looks the same turned is only found once.
        if seen.contains(&sorted) {
            continue;
        }
        let Some(key) = sorted.iter().find(|(_, b)| *b == rare).map(|(c, _)| *c) else {
            continue;
        };
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                for x in lo[0]..=hi[0] {
                    if at([x + key[0], y + key[1], z + key[2]]) == rare
                        && sorted
                            .iter()
                            .all(|(c, b)| at([x + c[0], y + c[1], z + c[2]]) == *b)
                    {
                        out.push(([x, y, z], turn));
                    }
                }
            }
        }
        seen.push(sorted);
    }
    out.sort();
    out
}
