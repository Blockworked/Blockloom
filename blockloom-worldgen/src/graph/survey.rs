//! What a graph leaves for somebody standing on its land: each column's
//! highest ground, the water over it, and where its props and structures
//! stand. Read straight from the rules, by the same proofs and rolls pages
//! are filled with, so nothing here can disagree with Play and no page has
//! to be generated to find out.

use super::bounds::Proof;
use super::cubic::{Canvas, Floor, classify};
use super::{Cache, Graph, Near, Plan, name_seed};
use crate::Matter;
use std::collections::BTreeMap;

/// Stretches of a column this short are read cell by cell.
const PROVEN: i32 = 10;

/// The most cells a slice holds.
const MAX_SLICE: i64 = 4_000_000;

/// The ground of one column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ground {
    /// The highest solid terrain cell.
    pub top: i32,
    pub block: Matter,
    /// The cell right over it: air (0), or what fills the low ground.
    pub over: Matter,
    /// How many cells of `over` stand on it.
    pub deep: i32,
}

/// One prop where the rules stand it.
#[derive(Clone, Debug, PartialEq)]
pub struct Stand {
    /// The rule's place in the graph's order, across biomes.
    pub rule: usize,
    /// The prop's first cell, one above its floor.
    pub at: [i32; 3],
    /// The floor it stands on.
    pub on: Matter,
    /// The block it puts on that floor, or 0 when it leaves the spot open.
    pub foot: Matter,
    /// Nothing, water included, covers the floor.
    pub dry: bool,
    /// How many cells of `foot` stand on one another there.
    pub tall: i32,
    /// The block that caps it, when another does, and how far that
    /// reaches from the foot.
    pub crown: Option<(Matter, i32)>,
    /// What stands there instead of blocks.
    pub thing: Option<Thing>,
}

/// A prop the world has its own model for: a name, how big it may be and
/// how much room it needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub name: String,
    pub scale: (f64, f64),
    pub radius: f64,
}

impl Object {
    pub(super) fn read(v: &serde_json::Value) -> Result<Object, String> {
        let name = v["name"].as_str().map(str::trim).unwrap_or_default();
        if name.is_empty() {
            return Err("an object names what stands there".into());
        }
        let scale = match v.get("scale") {
            None | Some(serde_json::Value::Null) => (1.0, 1.0),
            Some(s) => {
                let ends = match s.as_array().map(Vec::as_slice) {
                    Some([a, b]) => a.as_f64().zip(b.as_f64()),
                    _ => s.as_f64().map(|n| (n, n)),
                };
                ends.filter(|(a, b)| 0.01 <= *a && a <= b && *b <= 100.0)
                    .ok_or("an object's scale is a number or [least, most], 0.01 to 100")?
            }
        };
        let radius = super::num(v, "radius", 0.5)?;
        if !(0.0..=16.0).contains(&radius) {
            return Err("an object's radius is 0 to 16".into());
        }
        Ok(Object {
            name: name.into(),
            scale,
            radius,
        })
    }
}

/// One object where a rule stands it.
#[derive(Clone, Debug, PartialEq)]
pub struct Thing {
    pub name: String,
    pub scale: f64,
    /// Turned about y, 0 to 1 of a full turn.
    pub turn: f64,
    pub radius: f64,
}

/// One placed structure, by its anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    pub rule: usize,
    pub at: [i64; 3],
    pub turn: u8,
}

/// Where a solid cell was found, with what its column holds.
struct Found {
    ground: Ground,
    owner: usize,
    plan: Plan,
}

impl Graph {
    /// The highest solid terrain of the column at `x`, `z` between `from`
    /// and `to` and what stands on it, before props and structures.
    pub fn ground(&self, x: i32, z: i32, [from, to]: [i32; 2]) -> Option<Ground> {
        self.crown(x, z, [from, to]).map(|found| found.ground)
    }

    fn crown(&self, x: i32, z: i32, [from, to]: [i32; 2]) -> Option<Found> {
        let mut cache = Cache::new(self.d.len());
        let plan = self.plan_in(x, z, &mut cache);
        let near = self.near(x, z);
        // Highest stretch last, so it is read first.
        let mut open = vec![(from, to, 0)];
        let mut found = None;
        while let Some((a, b, domain)) = open.pop() {
            match self.prove(
                &plan,
                &near,
                [x, z].map(f64::from),
                [a, b],
                &mut cache,
                domain,
            ) {
                Proof::Air { .. } => {}
                Proof::Solid(d) => {
                    found = Some((b - 1, d, None));
                    break;
                }
                Proof::SampleFrom(d) if b - a > PROVEN => {
                    let mid = a + (b - a) / 2;
                    open.extend([(a, mid, d), (mid, b, d)]);
                }
                Proof::SampleFrom(d) => {
                    let hit = (a..b).rev().find_map(|y| {
                        let p = [f64::from(x), f64::from(y), f64::from(z)];
                        let (owner, wet) = self.owner_from(&plan, &near, p, &mut cache, d);
                        owner.map(|o| (y, o, wet))
                    });
                    if hit.is_some() {
                        found = hit;
                        break;
                    }
                }
            }
        }
        let (top, owner, wet) = found?;
        let block = match wet {
            Some(bed) => bed,
            None => self.crown_block([x, top, z], owner, &plan, &near, &mut cache),
        };
        let (mut over, mut deep) = (0, 0);
        for y in top + 1..to {
            let fill = self.fill_at([x, y, z], &plan, &near, &mut cache);
            if deep == 0 {
                over = fill;
            }
            if fill == 0 || fill != over {
                break;
            }
            deep += 1;
        }
        Some(Found {
            ground: Ground {
                top,
                block,
                over,
                deep,
            },
            owner,
            plan,
        })
    }

    /// The block of a column's highest solid cell: open sky stands over it.
    fn crown_block(
        &self,
        [x, y, z]: [i32; 3],
        owner: usize,
        plan: &Plan,
        near: &Near,
        cache: &mut Cache,
    ) -> Matter {
        let reach = self.reach();
        let below = reach.below().max(1) as usize;
        let above = reach.above().max(1) as usize;
        let mut cells = vec![None; below + 1 + above];
        cells[below] = Some(owner);
        // Only a ceiling stack counts what is under it.
        if reach.below() > 0 {
            for (k, cell) in cells[..below].iter_mut().enumerate() {
                let p = [x, y - (below - k) as i32, z].map(f64::from);
                *cell = self.owner(plan, near, p, cache).0;
            }
        }
        let here = classify(&cells, below, reach, [x, y, z]);
        let biome = self.cell_biome(owner, plan[owner].0, here.p, cache);
        self.material(self.biomes[biome].material, &here, cache)
            .unwrap_or(0)
    }

    /// What fills an open cell over the ground.
    fn fill_at(&self, cell: [i32; 3], plan: &Plan, near: &Near, cache: &mut Cache) -> Matter {
        self.fill_point(cell.map(f64::from), plan, near, cache)
    }

    /// What fills an open point, between cells too.
    pub(super) fn fill_point(
        &self,
        p: [f64; 3],
        plan: &Plan,
        near: &Near,
        cache: &mut Cache,
    ) -> Matter {
        if let (_, Some(wet)) = self.owner(plan, near, p, cache) {
            return wet;
        }
        let here = super::Here {
            p,
            solid: false,
            depth: 0,
            depth_up: 0,
            space: 0,
        };
        let last = plan.len() - 1;
        let biome = self.cell_biome(last, plan[last].0, p, cache);
        self.material(self.biomes[biome].material, &here, cache)
            .unwrap_or(0)
    }

    /// Every prop that stands on the highest ground of columns `lo..=hi`,
    /// rule by rule. One whose cells a structure or an earlier prop took is
    /// listed too: this is where the rules put it.
    pub fn stands(&self, seed: u32, lo: [i32; 2], hi: [i32; 2], within: [i32; 2]) -> Vec<Stand> {
        let mut crowns: BTreeMap<[i32; 2], Option<Found>> = BTreeMap::new();
        let props_seed = name_seed(seed, "props");
        let mut out = Vec::new();
        for (n, (rolls, rule)) in self.prop_rules(seed).into_iter().enumerate() {
            for [x, z] in rule.anchors(self, rolls.seed, lo, hi) {
                let Some(found) = crowns
                    .entry([x, z])
                    .or_insert_with(|| self.crown(x, z, within))
                else {
                    continue;
                };
                let floor = Floor {
                    cell: [x, found.ground.top, z],
                    block: found.ground.block,
                    owner: found.owner,
                };
                let Some(h) = self.accepts(rule, props_seed, rolls.salt, floor, &found.plan) else {
                    continue;
                };
                let at = [x, found.ground.top + 1, z];
                let mut cells = Vec::new();
                self.prop(rule.prop, at, h, &mut |cell, block| {
                    cells.push((cell, block));
                });
                let block = |c: [i32; 3]| {
                    let first = cells.iter().find(|(cell, b)| *cell == c && *b != 0);
                    first.map_or(0, |(_, b)| *b)
                };
                let foot = block(at);
                let tall = (0..)
                    .take_while(|y| foot != 0 && block([x, at[1] + y, z]) == foot)
                    .count() as i32;
                let cap = block([x, at[1] + tall, z]);
                let crown = (cap != 0 && cap != foot).then(|| {
                    let far = cells
                        .iter()
                        .filter(|(_, b)| *b == cap)
                        .map(|(c, _)| (c[0] - x).abs().max((c[2] - z).abs()))
                        .max();
                    (cap, far.unwrap_or(0))
                });
                out.push(Stand {
                    rule: n,
                    at,
                    on: floor.block,
                    foot,
                    dry: found.ground.over == 0,
                    tall,
                    crown,
                    thing: self.thing(rule.prop, h),
                });
            }
        }
        out
    }

    /// Every object in the box `lo..=hi`, on any floor there: the top of the
    /// land, a ledge under it or a cave's. Answers the cell each stands in.
    pub fn stood(
        &self,
        seed: u32,
        lo: [i32; 3],
        hi: [i32; 3],
    ) -> Result<Vec<([i32; 3], Thing)>, String> {
        if self.objects().is_empty() {
            return Ok(Vec::new());
        }
        let reach = self.page_bounds()?.reach;
        let props_seed = name_seed(seed, "props");
        let mut strips = BTreeMap::new();
        let mut out = Vec::new();
        for (rolls, rule) in self.prop_rules(seed) {
            for [x, z] in rule.anchors(self, rolls.seed, [lo[0], lo[2]], [hi[0], hi[2]]) {
                let strip = strips
                    .entry([x, z])
                    .or_insert_with(|| self.strip(x, z, lo[1] - 1, hi[1] + 1, reach, &mut 0));
                for y in (lo[1]..=hi[1]).rev() {
                    let floor = strip.owner(y - 1).filter(|_| strip.owner(y).is_none());
                    let Some(owner) = floor else { continue };
                    let floor = Floor {
                        cell: [x, y - 1, z],
                        block: strip.block(y - 1),
                        owner,
                    };
                    let roll = self.accepts(rule, props_seed, rolls.salt, floor, strip.plan());
                    if let Some(thing) = roll.and_then(|h| self.thing(rule.prop, h)) {
                        out.push(([x, y, z], thing));
                    }
                }
            }
        }
        Ok(out)
    }

    /// The cells `lo..=hi` of the plane at `z`, props and structures in it,
    /// row by row from the lowest: a world seen from the side.
    pub fn slice(
        &self,
        seed: u32,
        z: i32,
        lo: [i32; 2],
        hi: [i32; 2],
    ) -> Result<Vec<Matter>, String> {
        let size = [0, 1].map(|a| i64::from(hi[a]) - i64::from(lo[a]) + 1);
        if size.iter().any(|s| *s < 1) || size[0] * size[1] > MAX_SLICE {
            return Err(format!(
                "a map of {} by {} tiles is too big: keep it under {} million",
                size[0],
                size[1],
                MAX_SLICE / 1_000_000
            ));
        }
        let n = [size[0] as i32, size[1] as i32, 1];
        let mut canvas = Canvas::new([lo[0], lo[1], z], n, 1);
        self.fill(seed, &mut canvas, self.page_bounds()?, &mut 0);
        Ok(canvas.blocks)
    }

    /// The object a prop comes to for roll `h`, if it is one.
    fn thing(&self, prop: usize, h: u32) -> Option<Thing> {
        match &self.p[prop] {
            super::P::Object(o) => {
                let roll = |salt| super::unit(super::hash(h, salt, 0, 0));
                Some(Thing {
                    name: o.name.clone(),
                    scale: super::lerp(o.scale.0, o.scale.1, roll(1)),
                    turn: roll(2),
                    radius: o.radius,
                })
            }
            super::P::Weighted(entries) => {
                let (pick, h) = super::weigh(entries, h)?;
                self.thing(pick, h)
            }
            _ => None,
        }
    }

    /// Every object its props name, each once.
    pub fn objects(&self) -> std::collections::BTreeSet<&str> {
        let named = self.p.iter().filter_map(|p| match p {
            super::P::Object(o) => Some(o.name.as_str()),
            _ => None,
        });
        named.collect()
    }

    /// The structures whose anchors stand in columns `lo..=hi`.
    pub fn placed(&self, lo: [i32; 2], hi: [i32; 2], within: [i32; 2]) -> Vec<Placed> {
        let (a, b) = (
            [lo[0], within[0], lo[1]].map(i64::from),
            [hi[0], within[1], hi[1]].map(i64::from),
        );
        self.plans_in(a, b)
            .into_iter()
            .filter(|p| {
                (a[0]..=b[0]).contains(&p.anchor[0]) && (a[2]..=b[2]).contains(&p.anchor[2])
            })
            .map(|p| Placed {
                rule: p.rule,
                at: p.anchor,
                turn: p.turn,
            })
            .collect()
    }

    /// Whether any prop rule stands on its own, so `stands` can answer.
    pub fn has_props(&self) -> bool {
        self.biomes.iter().any(|b| !b.props.is_empty())
    }

    /// The id of prop rule `n`, in the graph's order, if it has one.
    pub fn prop_id(&self, n: usize) -> Option<&str> {
        let rule = self.biomes.iter().flat_map(|b| &b.props).nth(n)?;
        rule.id.as_deref()
    }

    /// How many structures the graph lists.
    pub fn structure_count(&self) -> usize {
        self.structures.count()
    }
}

/// The points a prop's `grid` positions give at `chance`, on ground that
/// takes them all.
pub fn scatter(
    spacing: i32,
    jitter: f64,
    chance: f64,
    seed: u32,
    lo: [i32; 2],
    hi: [i32; 2],
) -> Vec<[i32; 2]> {
    let mut at = super::positions::lattice((spacing, jitter, seed, false), lo, hi);
    at.retain(|[x, z]| super::unit(super::hash(!seed, *x, 0, *z)) < chance);
    at
}

#[cfg(test)]
mod tests {
    use super::super::parse;
    use super::super::tests::blocks;
    use super::*;

    /// Hills over a sea, trees and tufts, and a tunnel that breaks the
    /// surface.
    const LAND: &str = r#"{
      "version": 2, "transition": 6,
      "climate": {"temperature": {"type": "noise2d", "scale": 60, "seed": "t"}, "moisture": 0},
      "caves": [{"points": [[-30, 34, -20], [0, 30, 0], [28, 26, 24]], "radius": 5}],
      "biomes": [
        {"name": "green", "temperature": [-1, 0], "terrain": {"type": "sum", "inputs": [
            {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 40, "octaves": 3, "seed": "h"}, 18]},
            30, {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
         "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
            {"type": "depth", "layers": [{"thickness": 1, "material": "grass"}, {"thickness": 3, "material": "dirt"}]}, "stone"]},
            "empty": {"type": "horizontal", "top": 28, "material": "water"}},
         "props": [
           {"positions": {"type": "triangular", "spacing": 9, "jitter": 0.6, "seed": "trees"}, "on": ["grass"], "chance": 0.6, "blend": true,
            "prop": {"type": "tree", "trunk": "wood", "leaves": "leaves", "height": [4, 6]}},
           {"id": "tufts", "positions": {"type": "grid", "spacing": 5, "jitter": 0.8, "seed": "tufts"}, "on": ["grass"], "chance": 0.4,
            "prop": {"type": "column", "material": "moss", "height": [1, 1]}}]},
        {"name": "dry", "temperature": [0, 1], "terrain": {"type": "sum", "inputs": [
            {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 25, "seed": "h"}, 6]},
            30, {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
         "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
            {"type": "depth", "layers": [{"thickness": 4, "material": "sand"}]}, "stone"]},
            "empty": {"type": "horizontal", "top": 28, "material": "water"}}}
      ]
    }"#;

    fn land(seed: i64) -> Graph {
        parse(LAND, seed, &blocks).unwrap()
    }

    #[test]
    fn the_ground_is_what_pages_hold() {
        let g = land(9);
        let bare = {
            let mut doc: super::super::Value = serde_json::from_str(LAND).unwrap();
            for biome in doc["biomes"].as_array_mut().unwrap() {
                biome.as_object_mut().unwrap().remove("props");
            }
            parse(&doc.to_string(), 9, &blocks).unwrap()
        };
        let (w, h) = (64, 64);
        let cells = bare.sample_box(9, [-32, 0, -32], [32, h, 32]).unwrap();
        let (mut wet, mut kinds) = (0, std::collections::BTreeSet::new());
        for z in 0..64 {
            for x in 0..64 {
                let at = |y: i32| cells[((y * 64 + z) * w + x) as usize];
                let ground = g.ground(x - 32, z - 32, [0, h]).unwrap();
                let top = (0..h).rev().find(|y| ![0, 20].contains(&at(*y))).unwrap();
                assert_eq!((ground.top, ground.block), (top, at(top)), "{x} {z}");
                assert_eq!(ground.over, at(top + 1));
                let deep = (top + 1..h).take_while(|y| at(*y) == 20).count() as i32;
                assert_eq!(ground.deep, deep);
                wet += deep;
                kinds.insert(ground.block);
            }
        }
        assert!(wet > 50 && kinds.len() >= 2, "{wet} {kinds:?}");
    }

    #[test]
    fn stands_are_where_pages_grow_props() {
        let g = land(9);
        let cells = g.sample_box(9, [-48, 0, -48], [48, 64, 48]).unwrap();
        let at = |[x, y, z]: [i32; 3]| cells[((y * 96 + z + 48) * 96 + x + 48) as usize];
        let stands = g.stands(9, [-48, -48], [47, 47], [0, 64]);
        let trees: Vec<_> = stands.iter().filter(|s| s.rule == 0).collect();
        let tufts: Vec<_> = stands.iter().filter(|s| s.rule == 1).collect();
        assert!(
            trees.len() > 8 && tufts.len() > 20,
            "{} {}",
            trees.len(),
            tufts.len()
        );
        // A neighbour's leaves may take the spot before a trunk does, and
        // props leave water where it is.
        for tree in &trees {
            assert_eq!(tree.foot, 5);
            let there = at(tree.at);
            assert!(if tree.dry {
                [5, 6].contains(&there)
            } else {
                there == 20
            });
        }
        // Every trunk's foot in the pages is one of them, but for one that
        // stands in the tunnel and pokes through its thin roof.
        let feet = (-48..48)
            .flat_map(|z| (-48..48).map(move |x| [x, z]))
            .filter(|&[x, z]| {
                g.ground(x, z, [0, 64])
                    .is_some_and(|c| at([x, c.top + 1, z]) == 5)
            })
            .count();
        assert_eq!(feet - 1, trees.iter().filter(|s| at(s.at) == 5).count());
    }

    #[test]
    fn a_slice_is_a_plane_of_the_pages() {
        let g = land(9);
        for z in [-20, 0, 7] {
            let slice = g.slice(9, z, [-40, 0], [39, 63]).unwrap();
            assert_eq!(
                slice,
                g.sample_box(9, [-40, 0, z], [40, 64, z + 1]).unwrap()
            );
        }
        assert!(
            g.slice(9, 0, [0, 0], [9999, 9999])
                .unwrap_err()
                .contains("too big")
        );
    }

    /// Objects along one row, on the land and in the tunnel under it.
    #[test]
    fn objects_stand_on_every_floor_of_a_row() {
        let lamps = r#""props": [
          {"id": "lamps", "positions": {"type": "row", "spacing": 4, "jitter": 1, "seed": "l"}, "chance": 1,
           "prop": {"type": "object", "name": "Lamp"}},"#;
        let text = LAND.replacen(r#""props": ["#, lamps, 1).replace(
            "[[-30, 34, -20], [0, 30, 0], [28, 26, 24]]",
            "[[-80, 18, 0], [80, 16, 0]]",
        );
        let g = parse(&text, 9, &blocks).unwrap();
        let found = g.stood(9, [-90, 0, -40], [90, 63, 40]).unwrap();
        assert!(
            found
                .iter()
                .all(|(at, thing)| at[2] == 0 && thing.name == "Lamp")
        );
        let columns: std::collections::BTreeSet<i32> = found.iter().map(|(at, _)| at[0]).collect();
        assert!(columns.len() > 8, "{columns:?}");
        let under = found
            .iter()
            .filter(|(at, _)| at[1] <= g.ground(at[0], 0, [0, 63]).unwrap().top)
            .count();
        assert!(
            under > 2 && under < found.len(),
            "{under} of {}",
            found.len()
        );
        // What a wider look finds in the same place is the same.
        let near = g.stood(9, [-10, 0, 0], [10, 63, 0]).unwrap();
        let within = |at: &[i32; 3]| (-10..=10).contains(&at[0]);
        assert_eq!(
            near,
            found
                .iter()
                .filter(|(at, _)| within(at))
                .cloned()
                .collect::<Vec<_>>()
        );
    }

    /// A rule with an id keeps its places when rules come and go around it,
    /// and never moves the others.
    #[test]
    fn a_named_rule_stays_put_and_moves_nobody() {
        let places = |text: &str, foot: Matter| -> Vec<[i32; 3]> {
            let g = parse(text, 9, &blocks).unwrap();
            g.stands(9, [-64, -64], [64, 64], [0, 64])
                .into_iter()
                .filter(|s| s.foot == foot)
                .map(|s| s.at)
                .collect()
        };
        let extra = r#""props": [
          {"id": "stones", "positions": {"type": "grid", "spacing": 12, "seed": "s"}, "chance": 0.5,
           "prop": {"type": "column", "material": "basalt", "height": [1, 1]}},"#;
        let more = LAND.replacen(r#""props": ["#, extra, 1);
        assert_ne!(more, LAND);
        assert_eq!(places(&more, 5), places(LAND, 5));
        assert_eq!(places(&more, 8), places(LAND, 8));
        assert!(!places(&more, 9).is_empty());
        let unnamed = more.replace(r#""id": "stones", "#, "");
        assert_ne!(places(&unnamed, 5), places(LAND, 5), "an unnamed one does");
        assert_eq!(places(&unnamed, 8), places(LAND, 8));
        let twice = more.replace(r#""id": "stones""#, r#""id": "tufts""#);
        assert!(
            parse(&twice, 9, &blocks)
                .unwrap_err()
                .contains("id tufts: give each its own")
        );
    }

    #[test]
    #[ignore = "timing"]
    fn survey_speed() {
        let g = land(9);
        let t = std::time::Instant::now();
        let n = (0..100)
            .flat_map(|z| (0..100).map(move |x| (x * 3, z * 3)))
            .filter(|&(x, z)| g.ground(x, z, [0, 256]).is_some())
            .count();
        println!("{n} columns in {:?}", t.elapsed());
        let sample = include_str!(
            "../../../plugins/voxel/samples/mini-survival/assets/worlds/survival.blockgen"
        );
        let g = parse(sample, 5, &|n: &str| Ok(n.len() as Matter)).unwrap();
        let t = std::time::Instant::now();
        for z in 0..100 {
            for x in 0..100 {
                g.ground(x * 3, z * 3, [0, 64]);
            }
        }
        println!("mini-survival 10000 columns in {:?}", t.elapsed());
        let t = std::time::Instant::now();
        let n = g.stands(5, [0, 0], [300, 300], [0, 64]).len();
        println!("{n} stands in {:?}", t.elapsed());
    }
}
