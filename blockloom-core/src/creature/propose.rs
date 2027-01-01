//! Variants of a family to look at, edit and turn down. Nothing here changes
//! a project: an offer is only genes, what they would make and how that
//! measures up. It is tied to the recipe it was made from, so it can't be
//! taken once that has changed.

use super::body::{SPEED, speed, stance};
use super::heredity::nudge;
use super::plan::Plan;
use super::recipe::{Recipe, Role};
use crate::living::id::stable_hash;
use crate::living::rng::Dice;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What the finding about a try on real physics is called.
pub const REAL: &str = "real body";
/// The most variants looked at for one wish.
pub const MOST_LOOKS: u32 = 4096;
/// The most offered at once.
pub const MOST_OFFERS: u32 = 12;

/// How new genes are come by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// Anywhere in each gene's range.
    #[default]
    Sample,
    /// A few small changes from the recipe as it is.
    Nudge,
}

/// Something a variant can be held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    Parts,
    Feet,
    Eyes,
    Leaves,
    /// Millimetres.
    Height,
    Width,
    Length,
    Grams,
    /// Millimetres a second.
    Speed,
    /// Everything growing it takes, all resources together.
    Cost,
}

impl Measure {
    pub const ALL: [Measure; 10] = [
        Measure::Parts,
        Measure::Feet,
        Measure::Eyes,
        Measure::Leaves,
        Measure::Height,
        Measure::Width,
        Measure::Length,
        Measure::Grams,
        Measure::Speed,
        Measure::Cost,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Measure::Parts => "parts",
            Measure::Feet => "feet",
            Measure::Eyes => "eyes",
            Measure::Leaves => "leaves",
            Measure::Height => "height",
            Measure::Width => "width",
            Measure::Length => "length",
            Measure::Grams => "grams",
            Measure::Speed => "speed",
            Measure::Cost => "cost",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|m| m.word() == text)
    }
}

/// A limit a variant has to keep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bound {
    pub measure: Measure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub least: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub most: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wish {
    pub how: How,
    /// How many to offer.
    pub count: u32,
    pub seed: u64,
    /// Genes that stay as they are, besides the locked ones.
    pub keep: Vec<String>,
    pub bounds: Vec<Bound>,
    /// Of those that keep every limit, the ones with the most of this come
    /// first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefer: Option<Measure>,
}

impl Default for Wish {
    fn default() -> Self {
        Self {
            how: How::default(),
            count: 4,
            seed: 1,
            keep: Vec::new(),
            bounds: Vec::new(),
            prefer: None,
        }
    }
}

/// How one thing that was looked at came out. What wasn't looked at is
/// unknown, never fine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    Pass,
    Fail,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub what: String,
    pub is: Is,
    pub why: String,
}

/// One variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub id: String,
    /// [`Recipe::digest`] of what it was made from.
    pub from: String,
    pub genes: Vec<i64>,
    /// Gene, what it was, what it would be.
    pub changes: Vec<(String, i64, i64)>,
    pub measures: BTreeMap<Measure, i64>,
    pub findings: Vec<Finding>,
    /// Nobody edited it by hand since it was offered.
    pub untouched: bool,
}

impl Offer {
    pub fn fits(&self) -> bool {
        self.findings.iter().all(|f| f.is != Is::Fail)
    }
}

/// What the whole body these genes make comes to.
pub fn measures(recipe: &Recipe, plan: &Plan) -> BTreeMap<Measure, i64> {
    let all: Vec<usize> = (0..plan.parts.len()).collect();
    let poses = plan.poses();
    let (mut low, mut high) = (glam::Vec3::MAX, glam::Vec3::MIN);
    for (part, pose) in plan.parts.iter().zip(&poses) {
        let (half, middle) = (part.half(), pose.point(part.middle()));
        let reach = (pose.turn * glam::Vec3::X).abs() * half.x
            + (pose.turn * glam::Vec3::Y).abs() * half.y
            + (pose.turn * glam::Vec3::Z).abs() * half.z;
        low = low.min(middle - reach);
        high = high.max(middle + reach);
    }
    let size = (high - low) * 1000.0;
    let count = |role| plan.count(recipe, role, all.iter().copied()) as i64;
    let cost: i64 = plan.cost(recipe).values().sum();
    BTreeMap::from([
        (Measure::Parts, plan.parts.len() as i64),
        (Measure::Feet, count(Role::Foot)),
        (Measure::Eyes, count(Role::Eye)),
        (Measure::Leaves, count(Role::Leaf)),
        (Measure::Height, size.y.round() as i64),
        (Measure::Width, size.x.round() as i64),
        (Measure::Length, size.z.round() as i64),
        (Measure::Grams, plan.grams(recipe)),
        (
            Measure::Speed,
            (speed(plan, recipe, &all) * 1000.0).round() as i64,
        ),
        (Measure::Cost, cost),
    ])
}

/// Looks at one set of genes: whether there is a body at all, whether it
/// keeps to the limits, and whether it could stand and walk.
pub fn look(
    recipe: &Recipe,
    genes: &[i64],
    bounds: &[Bound],
) -> (BTreeMap<Measure, i64>, Vec<Finding>) {
    let mut out = Vec::new();
    let mut find = |what: &str, is: Is, why: String| {
        out.push(Finding {
            what: what.into(),
            is,
            why,
        })
    };
    for (gene, value) in recipe.genes.iter().zip(genes) {
        if !(gene.least..=gene.most).contains(value) {
            find(
                "genes",
                Is::Fail,
                format!(
                    "{} is {value}, outside {} to {}",
                    gene.title(),
                    gene.least,
                    gene.most
                ),
            );
        }
        if gene.locked && gene.value != *value {
            find(
                "locked",
                Is::Fail,
                format!("{} is locked at {}", gene.title(), gene.value),
            );
        }
    }
    let plan = match Plan::grown(recipe, genes) {
        Ok(plan) => plan,
        Err(why) => {
            find("body", Is::Fail, why);
            return (BTreeMap::new(), out);
        }
    };
    let measures = measures(recipe, &plan);
    find(
        "body",
        Is::Pass,
        format!("{} parts", measures[&Measure::Parts]),
    );
    for bound in bounds {
        let has = measures[&bound.measure];
        let word = bound.measure.word();
        let under = bound.least.is_some_and(|least| has < least);
        let over = bound.most.is_some_and(|most| has > most);
        let limit = match (bound.least, bound.most) {
            (Some(least), Some(most)) => format!("{least} to {most}"),
            (Some(least), None) => format!("at least {least}"),
            (None, Some(most)) => format!("at most {most}"),
            (None, None) => "anything".into(),
        };
        find(
            word,
            if under || over { Is::Fail } else { Is::Pass },
            format!("{has}, asked for {limit}"),
        );
    }
    let walks = recipe.mind.moods.iter().any(|m| m.does.walks());
    if walks {
        let all: Vec<usize> = (0..plan.parts.len()).collect();
        let feet: Vec<usize> = all
            .iter()
            .copied()
            .filter(|at| recipe.parts[plan.parts[*at].part].role == Role::Foot)
            .collect();
        let fast = measures[&Measure::Speed];
        let (is, why) = if fast <= 0 {
            (
                Is::Fail,
                format!("Its mind walks and no part gives it {SPEED}"),
            )
        } else if !feet.is_empty() && !stands(&plan, &feet) {
            (
                Is::Fail,
                "Its feet are all to one side of it: it would only slide along".into(),
            )
        } else {
            (Is::Pass, format!("{fast} mm a second"))
        };
        find("walks", is, why);
    }
    let low = stance(&plan, &(0..plan.parts.len()).collect::<Vec<_>>());
    if low.below > 6.0 {
        find("stands", Is::Fail, "It stands over 6 metres high".into());
    }
    find(
        REAL,
        Is::Unknown,
        "Nobody has walked it in a real world yet: try it".into(),
    );
    (measures, out)
}

/// Whether the ground under the first part lies between the feet.
fn stands(plan: &Plan, feet: &[usize]) -> bool {
    let poses = plan.poses();
    let mut spread = [
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ];
    for at in feet {
        let p = poses[*at].point(plan.parts[*at].middle());
        let half = plan.parts[*at].half().max_element();
        spread = [
            spread[0].min(p.x - half),
            spread[1].max(p.x + half),
            spread[2].min(p.z - half),
            spread[3].max(p.z + half),
        ];
    }
    spread[0] <= 0.0 && spread[1] >= 0.0 && spread[2] <= 0.0 && spread[3] >= 0.0
}

/// Genes for the `nth` variant of a wish.
pub fn genes(recipe: &Recipe, wish: &Wish, nth: u64) -> Vec<i64> {
    let kept = |id: &str| wish.keep.iter().any(|k| k == id);
    let free = recipe
        .genes
        .iter()
        .filter(|g| !g.locked && !kept(&g.id) && g.least < g.most)
        .count() as i64;
    recipe
        .genes
        .iter()
        .enumerate()
        .map(|(at, gene)| {
            if gene.locked || kept(&gene.id) || gene.least >= gene.most {
                return gene.value;
            }
            let mut dice = Dice::new(wish.seed, &[nth, stable_hash(&gene.id)]);
            match wish.how {
                How::Sample => gene.least + dice.below((gene.most - gene.least + 1) as u64) as i64,
                // About three of them move.
                How::Nudge if dice.chance(3, free.max(3)) => {
                    nudge(recipe, at, gene.value, &mut dice)
                }
                How::Nudge => gene.value,
            }
        })
        .collect()
}

/// One variant, looked at.
pub fn offer(recipe: &Recipe, from: &str, genes: Vec<i64>, bounds: &[Bound]) -> Offer {
    let (measures, findings) = look(recipe, &genes, bounds);
    let changes = recipe
        .genes
        .iter()
        .zip(&genes)
        .filter(|(gene, value)| gene.value != **value)
        .map(|(gene, value)| (gene.id.clone(), gene.value, *value))
        .collect();
    // Its name is what it is, so looking twice finds the same one.
    let text: Vec<String> = genes.iter().map(i64::to_string).collect();
    Offer {
        id: format!(
            "{:08x}",
            stable_hash(&format!("{from}|{}", text.join(","))) as u32
        ),
        from: from.to_string(),
        genes,
        changes,
        measures,
        findings,
        untouched: true,
    }
}

/// What a wish came to: the offers, how many were looked at, and what most
/// of the others failed on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Offers {
    pub offers: Vec<Offer>,
    pub looked: u32,
    /// How many failed on each thing.
    pub failed: BTreeMap<String, u32>,
}

/// Looks for variants that keep every limit. When none do in so many looks,
/// that is said, and what they failed on, rather than one offered that
/// doesn't.
pub fn propose(recipe: &Recipe, wish: &Wish) -> Result<Offers, String> {
    propose_but(recipe, wish, &[])
}

/// The same, without those somebody turned down before.
pub fn propose_but(recipe: &Recipe, wish: &Wish, not: &[Vec<i64>]) -> Result<Offers, String> {
    if let Some((place, why)) = recipe.check().into_iter().next() {
        return Err(format!("{place}: {why}"));
    }
    for id in &wish.keep {
        if recipe.gene(id).is_none() {
            return Err(format!("There is no gene \"{id}\" to keep: check its id"));
        }
    }
    for bound in &wish.bounds {
        if let (Some(least), Some(most)) = (bound.least, bound.most)
            && least > most
        {
            return Err(format!(
                "No {} is both at least {least} and at most {most}: change one of them",
                bound.measure.word()
            ));
        }
    }
    let count = wish.count.clamp(1, MOST_OFFERS) as usize;
    let from = recipe.digest();
    let mut out = Offers::default();
    // Without a preference the first that fit will do.
    let looks = if wish.prefer.is_some() {
        MOST_LOOKS / 8
    } else {
        MOST_LOOKS
    };
    for nth in 0..looks {
        if wish.prefer.is_none() && out.offers.len() >= count {
            break;
        }
        out.looked += 1;
        let genes = genes(recipe, wish, u64::from(nth));
        if genes == recipe.genes()
            || not.contains(&genes)
            || out.offers.iter().any(|o| o.genes == genes)
        {
            continue;
        }
        let offer = offer(recipe, &from, genes, &wish.bounds);
        if offer.fits() {
            out.offers.push(offer);
        } else {
            for finding in offer.findings.iter().filter(|f| f.is == Is::Fail) {
                *out.failed.entry(finding.what.clone()).or_default() += 1;
            }
        }
    }
    if let Some(prefer) = wish.prefer {
        out.offers
            .sort_by_key(|o| std::cmp::Reverse(o.measures.get(&prefer).copied()));
    }
    out.offers.truncate(count);
    Ok(out)
}
