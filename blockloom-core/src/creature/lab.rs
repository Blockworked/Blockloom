//! Measures ways of finding variants against each other. A trial is the real
//! living world with one creature in it: it walks for its food by the speed
//! its parts give it, pays for its weight, grows, is hurt, mends and has
//! young. Every way gets the same number of trials, and what it picked is
//! then judged in places and with dice it never saw.
//!
//! This says how a design does under these rules. It says nothing about
//! physics, and nothing about real animals or plants.

use super::plan::Plan;
use super::propose::{How, Measure, Wish, genes, measures};
use super::recipe::{CreatureSpec, Family, Founders, Recipe};
use super::state::Creature;
use crate::living::World;
use crate::living::provider::Providers;
use crate::living::rng::Dice;
use crate::living::spec::LivingSpec;
use crate::living::state::Place as Whereabouts;
use serde_json::json;
use std::collections::BTreeMap;

/// Ticks of one trial.
const LONG: i64 = 600;
/// Ticks a line is followed for.
pub const AGES: i64 = 6000;
/// Young that make a trial a success, when it also lives to the end.
const YOUNG: i64 = 3;
/// How many of its finds a way may try out again in a new place.
const KEPT: usize = 8;

/// A made-up place to live in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Site {
    pub light: i64,
    /// Metres to its food.
    pub far: i64,
    /// Millimetres up its food hangs.
    pub high: i64,
    /// Grams it carries for each nectar a turn costs it.
    pub warmth: i64,
    /// Times in a hundred it is hurt when something comes by.
    pub harm: i64,
}

/// What came of one trial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Came {
    pub lived: bool,
    pub young: i64,
}

impl Came {
    pub fn good(self) -> bool {
        self.lived && self.young >= YOUNG
    }

    fn points(self) -> i64 {
        self.young * 10 + i64::from(self.lived) * 15 + i64::from(self.good()) * 50
    }
}

/// Lets one creature with these genes live in a place. A body that can't be
/// is nothing, and still counts as a trial.
pub fn trial(recipe: &Recipe, genes: &[i64], food: [&str; 2], site: &Site, seed: u64) -> Came {
    let Some(mut world) = place(recipe, genes, food, site, seed, None) else {
        return Came::default();
    };
    pass(&mut world, LONG);
    let young = (world.creatures())
        .and_then(|all| all.all.get(&0))
        .map_or(0, |c: &std::sync::Arc<Creature>| i64::from(c.children));
    Came {
        lived: !matches!(world.state().entities[0].place, Whereabouts::Gone(_)),
        young,
    }
}

/// Hundredths of a percent of sealed places in which a line that begins with
/// the recipe as written still lives after [`AGES`] ticks, when each gene
/// changes so often, in a thousand.
pub fn lines(recipe: &Recipe, food: [&str; 2], change: u32, seeds: u64) -> i64 {
    let (mut lived, mut all) = (0, 0);
    for (at, site) in sites(0x5ea1, 24).iter().enumerate() {
        for seed in 1..=seeds {
            let dice = Dice::new(0xa9e5, &[seed, at as u64]).draw();
            let genes = recipe.genes();
            let world = place(recipe, &genes, food, site, dice, Some(change));
            let mut world = world.expect("the recipe as written grows");
            pass(&mut world, AGES);
            let s = world.state();
            lived += i64::from(
                s.entities
                    .iter()
                    .any(|e| !matches!(e.place, Whereabouts::Gone(_))),
            );
            all += 1;
        }
    }
    lived * 10_000 / all.max(1)
}

fn pass(world: &mut World, ticks: i64) {
    let mut left = ticks;
    while left > 0 {
        left -= world.pass(left);
        world.catch_up();
    }
}

/// A world with one creature in it. With `line`, its young stay and theirs
/// too, and each lives only so long.
fn place(
    recipe: &Recipe,
    genes: &[i64],
    food: [&str; 2],
    site: &Site,
    seed: u64,
    line: Option<u32>,
) -> Option<World> {
    let plan = Plan::grown(recipe, genes).ok()?;
    let measures = measures(recipe, &plan);
    let mut recipe = recipe.clone();
    for (gene, value) in recipe.genes.iter_mut().zip(genes) {
        gene.value = *value;
    }
    recipe.breeding.parents = 1;
    recipe.breeding.rest = 40;
    recipe.breeding.change = line.unwrap_or(0);
    recipe.mind = Default::default();
    // Those of a line pay for the parts they really have. The rest is as it
    // is for the one it began with, since rules read parts and not metres.
    let own = line.is_some();
    // What it can't reach it only gets the fallen part of.
    let high = measures[&Measure::Height].min(site.high);
    let bite = 6 + 26 * high / site.high.max(1);
    let grams = measures[&Measure::Grams];
    let keep = if own {
        let each = grams / measures[&Measure::Parts].max(1);
        format!("1 + field.parts@them * {each} / {}", site.warmth.max(1))
    } else {
        (1 + grams / site.warmth.max(1)).to_string()
    };
    // A child of a line goes, or everybody does after a while.
    let over = if own {
        "field.age@them > 30 and chance(1, 4)"
    } else {
        "field.generation@them > 0"
    };
    let [soft, hard] = food;
    let spec: LivingSpec = serde_json::from_value(json!({
        "enabled": true,
        "clock": {"tick_millis": 100, "seed": seed},
        "resources": [{"id": soft}, {"id": hard}],
        "kinds": [{"id": "one"}],
        "regions": [{"id": "place", "stock": {soft: 100_000, hard: 100_000}, "fields": {"light": site.light}}],
        "rules": [
            // Nobody young finds its own food, so a line has some everywhere.
            {"id": "graze", "enabled": own, "trigger": {"on": "every", "ticks": 20}, "each": "one", "phase": "use",
             "steps": [{"do": "move", "resource": soft, "amount": "2", "to": "them"}]},
            {"id": "walk", "trigger": {"on": "every", "ticks": 10}, "each": "one", "phase": "make",
             "steps": [{"do": "set", "field": "walked", "of": "them", "value": "field.walked@them + field.trait_speed@them"}]},
            {"id": "eat", "trigger": {"on": "every", "ticks": 10}, "each": "one", "phase": "use",
             "if": format!("field.walked@them >= {}", site.far * 2000),
             "steps": [{"do": "move", "resource": soft, "amount": bite.to_string(), "to": "them"},
                       {"do": "move", "resource": hard, "amount": "1", "to": "them"},
                       {"do": "set", "field": "walked", "of": "them", "value": "0"}]},
            {"id": "keep", "trigger": {"on": "every", "ticks": 20}, "each": "one", "phase": "finish",
             "if": format!("stock.{soft}@them >= ({keep})"),
             "steps": [{"do": "use", "resource": soft, "amount": keep, "from": "them"},
                       {"do": "set", "field": "age", "of": "them", "value": "field.age@them + 1"}]},
            {"id": "starve", "trigger": {"on": "every", "ticks": 20}, "each": "one", "phase": "interrupt",
             "if": format!("stock.{soft}@them < ({keep})"),
             "steps": [{"do": "retire", "why": "hunger"}]},
            {"id": "harm", "trigger": {"on": "every", "ticks": 30}, "each": "one", "phase": "interrupt",
             "if": format!("chance(max(0, {} - 4 * field.marks@them), 100)", site.harm),
             "steps": [{"do": "hurt", "amount": "2 + roll(9)"}]},
            {"id": "mend", "trigger": {"on": "every", "ticks": 20}, "each": "one", "phase": "finish",
             "if": "field.lost@them > 0", "steps": [{"do": "mend", "health": "2"}]},
            {"id": "grow", "trigger": {"on": "every", "ticks": 10}, "each": "one", "phase": "finish",
             "steps": [{"do": "grow"}]},
            {"id": "breed", "trigger": {"on": "every", "ticks": 20}, "each": "one", "phase": "finish",
             "steps": [{"do": "breed"}]},
            {"id": "leave", "trigger": {"on": "every", "ticks": if own { 20 } else { 1 }}, "each": "one", "phase": "make",
             "if": over, "steps": [{"do": "retire", "why": "it moved on"}]},
        ],
    }))
    .expect("the trial is written right");
    let spec = LivingSpec {
        creatures: Some(Box::new(CreatureSpec {
            families: vec![Family {
                id: "one".into(),
                kind: "one".into(),
                recipe,
                starts: vec![Founders {
                    id: "first".into(),
                    region: "place".into(),
                    stock: [(soft.to_string(), 40)].into(),
                    // It can walk from the start.
                    grown: 10,
                    ..Default::default()
                }],
                most: 8,
                ..Default::default()
            }],
            ..Default::default()
        })),
        ..spec
    };
    let world = match World::new(&spec, &Providers::default()) {
        Ok(world) => world,
        Err(why) => panic!("the trial is sound: {why:?}"),
    };
    Some(world)
}

/// A way of finding genes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Way {
    /// The recipe as its author wrote it.
    Fixed,
    /// Anywhere in the ranges, the best kept.
    Sample,
    /// Small changes to the best so far.
    Nudge,
    /// Samples, the best of each kind of body kept.
    Archive,
    /// Small changes to the best of each kind of body (MAP-Elites).
    Elites,
}

impl Way {
    pub const ALL: [Way; 5] = [
        Way::Fixed,
        Way::Sample,
        Way::Nudge,
        Way::Archive,
        Way::Elites,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Way::Fixed => "As written",
            Way::Sample => "Random samples",
            Way::Nudge => "Small changes",
            Way::Archive => "Random archive",
            Way::Elites => "MAP-Elites",
        }
    }
}

/// Which kind of body it is: how many feet, and how high.
fn cell(recipe: &Recipe, genes: &[i64]) -> Option<(i64, i64)> {
    let plan = Plan::grown(recipe, genes).ok()?;
    let has = measures(recipe, &plan);
    Some((has[&Measure::Feet] / 2, has[&Measure::Height] / 200))
}

/// What a way found.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Found {
    /// Its best first, no more than [`KEPT`].
    pub kept: Vec<Vec<i64>>,
    pub trials: u32,
    /// Kinds of body it has one of.
    pub kinds: usize,
}

/// Spends so many looks on finding genes that do well in these places. One
/// look is one trial in each.
pub fn find(
    recipe: &Recipe,
    food: [&str; 2],
    way: Way,
    sites: &[Site],
    looks: u32,
    seed: u64,
) -> Found {
    let mut trials = 0;
    let mut points = |genes: &[i64], nth: u64| -> i64 {
        trials += sites.len() as u32;
        (sites.iter().enumerate())
            .map(|(at, site)| {
                // Everybody meets the same dice on the same look.
                let dice = Dice::new(seed, &[1, nth, at as u64]).draw();
                trial(recipe, genes, food, site, dice).points()
            })
            .sum()
    };
    let own = recipe.genes();
    let wish = |how, salt| Wish {
        how,
        seed: seed ^ salt,
        ..Default::default()
    };
    let changed = |from: &[i64], nth: u64| {
        let mut recipe = recipe.clone();
        for (gene, value) in recipe.genes.iter_mut().zip(from) {
            gene.value = *value;
        }
        genes(&recipe, &wish(How::Nudge, 77), nth)
    };
    // Every one that was looked at, and what it came to.
    let mut seen: Vec<(i64, Vec<i64>)> = Vec::new();
    let mut cells: BTreeMap<(i64, i64), (i64, Vec<i64>)> = BTreeMap::new();
    let first = if way == Way::Fixed { 1 } else { looks };
    for nth in 0..u64::from(first) {
        let next = match way {
            _ if nth == 0 => own.clone(),
            Way::Fixed => break,
            Way::Sample | Way::Archive => genes(recipe, &wish(How::Sample, 0), nth),
            Way::Nudge => {
                let best = seen.iter().max_by_key(|(points, _)| *points);
                changed(&best.expect("one was looked at").1, nth)
            }
            Way::Elites if nth < u64::from(looks / 4) => genes(recipe, &wish(How::Sample, 0), nth),
            Way::Elites => {
                let pick = Dice::new(seed, &[2, nth]).below(cells.len().max(1) as u64);
                match cells.values().nth(pick as usize) {
                    Some((_, from)) => changed(from, nth),
                    None => own.clone(),
                }
            }
        };
        let came = points(&next, nth);
        if let Some(cell) = cell(recipe, &next)
            && cells.get(&cell).is_none_or(|(had, _)| came > *had)
        {
            cells.insert(cell, (came, next.clone()));
        }
        seen.push((came, next));
    }
    let kinds = cells.len();
    let mut kept: Vec<(i64, Vec<i64>)> = match way {
        Way::Archive | Way::Elites => cells.into_values().collect(),
        _ => seen,
    };
    kept.sort_by(|a, b| b.cmp(a));
    let mut out: Vec<Vec<i64>> = Vec::new();
    for (_, genes) in kept {
        if out.len() < KEPT && !out.contains(&genes) {
            out.push(genes);
        }
    }
    Found {
        kept: out,
        trials,
        kinds,
    }
}

/// How a way came out.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub way: Way,
    pub trials: u32,
    pub kinds: usize,
    /// Hundredths of a percent of sealed trials its best one did well in.
    pub best: i64,
    /// The same, when it may first try its finds out in each new place.
    pub tried: i64,
    pub millis: u128,
}

/// So many made-up places, always the same for a seed.
pub fn sites(seed: u64, many: usize) -> Vec<Site> {
    (0..many as u64)
        .map(|nth| {
            let mut dice = Dice::new(seed, &[3, nth]);
            let mut from =
                |least: i64, most: i64| least + dice.below((most - least + 1) as u64) as i64;
            Site {
                light: from(0, 90),
                far: from(1, 6),
                high: from(500, 1700),
                warmth: from(6_000, 40_000),
                harm: from(5, 60),
            }
        })
        .collect()
}

/// Holds every way against the others: the same looks, several seeds, and
/// sealed places at the end.
pub fn compare(recipe: &Recipe, food: [&str; 2], looks: u32, seeds: u64) -> Vec<Row> {
    let sealed = sites(0x5ea1, 24);
    Way::ALL
        .into_iter()
        .map(|way| {
            let (mut best, mut tried, mut all) = (0i64, 0i64, 0i64);
            let (mut trials, mut kinds) = (0, 0);
            let began = std::time::Instant::now();
            for seed in 1..=seeds {
                let found = find(recipe, food, way, &sites(seed, 4), looks, seed);
                trials += found.trials;
                kinds += found.kinds;
                for (at, site) in sealed.iter().enumerate() {
                    let dice = |salt: u64, nth: u64| {
                        Dice::new(0xd1ce, &[salt, seed, at as u64, nth]).draw()
                    };
                    let again = found
                        .kept
                        .iter()
                        .map(|genes| trial(recipe, genes, food, site, dice(1, 0)).points())
                        .enumerate()
                        // The first of the same, which was the better before.
                        .max_by_key(|(at, points)| (*points, std::cmp::Reverse(*at)));
                    let pick = again.map_or(0, |(at, _)| at);
                    for nth in 0..2 {
                        let good = |genes| trial(recipe, genes, food, site, dice(2, nth)).good();
                        best += i64::from(good(&found.kept[0]));
                        tried += i64::from(good(&found.kept[pick]));
                        all += 1;
                    }
                }
            }
            Row {
                way,
                trials: trials / seeds.max(1) as u32,
                kinds: kinds / seeds.max(1) as usize,
                best: best * 10_000 / all.max(1),
                tried: tried * 10_000 / all.max(1),
                millis: began.elapsed().as_millis(),
            }
        })
        .collect()
}
