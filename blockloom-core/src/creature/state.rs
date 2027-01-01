//! What the living world remembers of its creatures. Somebody is who they
//! are by their entry here, never by what their recipe says: two with the
//! same genes are still two.

use super::plan::Plan;
use super::recipe::Recipe;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Goes up when a saved creature is written differently.
pub const FORMAT: u32 = 1;
/// How often a real body may be turned down for one part before it is left
/// be until the body changes.
pub const TRIES: u32 = 5;
/// Ticks after which nobody waits for a real body any more.
pub const PATIENCE: i64 = 600;
/// The most waiting for a real body at once.
pub const MOST_WANTS: usize = 64;
/// The most heaps of remains lying about at once.
pub const MOST_REMAINS: usize = 1024;

/// One edit of a family's recipe. It is never changed once somebody could
/// have been born under it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Version {
    pub digest: String,
    /// The tick it came in.
    pub tick: i64,
    pub recipe: Arc<Recipe>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub id: String,
    pub versions: Vec<Version>,
    /// Records let go of to stay in the limit, only ever of lines with
    /// nobody left.
    #[serde(default)]
    pub forgotten: u64,
    /// Founders that were put there already.
    #[serde(default)]
    pub started: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parent {
    pub who: u32,
    /// The parent's body as it was then.
    pub revision: u64,
    pub version: u32,
}

/// One part somebody has. A part that grew back is another one: whatever
/// was meant for the old finds nothing here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub path: String,
    pub number: u64,
    pub health: i64,
    /// What went into it. Nobody can spend it while it is part of a body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<(u32, i64)>,
}

/// A part physics wouldn't have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Balked {
    pub path: String,
    pub why: String,
    pub times: u32,
    pub tick: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Creature {
    /// Its family's place in [`Creatures::lines`], and which version.
    pub family: u32,
    pub version: u32,
    pub genes: Vec<i64>,
    /// In the order of their part in it.
    pub parents: Vec<Parent>,
    pub generation: u32,
    /// Which of its first parent's young it is, from 0.
    pub nth: u32,
    /// The event it was born in.
    pub event: (u64, u64),
    pub children: u32,
    /// Goes up with every change of its body.
    pub revision: u64,
    /// In the order they grew.
    pub parts: Vec<Part>,
    pub next_part: u64,
    /// How often it lost what grew at a path.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lost: BTreeMap<String, u32>,
    /// The tick it last had young.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bred: Option<i64>,
    /// What it waits for a real body for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub want: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balked: Option<Balked>,
    /// Worked out again from the rest when it is loaded.
    #[serde(skip)]
    pub plan: Arc<Plan>,
}

impl Creature {
    pub fn part(&self, path: &str) -> Option<&Part> {
        self.parts.iter().find(|p| p.path == path)
    }

    /// Places in its plan it has a part at.
    pub fn has(&self) -> impl Iterator<Item = usize> + '_ {
        self.parts.iter().filter_map(|p| self.plan.find(&p.path))
    }

    /// Percent of its whole body.
    pub fn grown(&self) -> i64 {
        (self.parts.len() * 100 / self.plan.parts.len().max(1)) as i64
    }
}

/// What fell off somebody, lying in a region until it is taken up. It is
/// taken up whole and once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remains {
    pub region: u32,
    pub tick: i64,
    pub who: u32,
    /// The parts, and the number each had.
    pub parts: Vec<(String, u64)>,
    pub holds: Vec<(u32, i64)>,
}

/// Something that only happens once physics holds a body for it. Nothing is
/// paid and nobody is there until then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Want {
    pub since: i64,
    pub region: u32,
    #[serde(flatten)]
    pub what: Wanted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "for", rename_all = "snake_case")]
pub enum Wanted {
    Part {
        who: u32,
        revision: u64,
        path: String,
    },
    Birth(Born),
}

/// Everything about a birth that is settled before it happens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Born {
    pub family: u32,
    pub version: u32,
    pub genes: Vec<i64>,
    pub parents: Vec<Parent>,
    pub generation: u32,
    pub nth: u32,
    pub event: (u64, u64),
    /// Who pays: a region, somebody, or nobody.
    pub pays: Vec<Payer>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Payer {
    Region(u32),
    Creature(u32),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Creatures {
    pub format: u32,
    pub heredity: u32,
    pub lines: Vec<Line>,
    /// By place in the world's entities, the gone among them.
    pub all: BTreeMap<u32, Arc<Creature>>,
    pub remains: BTreeMap<u64, Remains>,
    pub wants: BTreeMap<u64, Want>,
    /// The last number a want or remains were given.
    pub numbers: u64,
}

impl Creatures {
    pub fn new() -> Self {
        Self {
            format: FORMAT,
            heredity: super::heredity::VERSION,
            ..Self::default()
        }
    }

    pub fn line(&self, id: &str) -> Option<u32> {
        self.lines
            .iter()
            .position(|l| l.id == id)
            .map(|at| at as u32)
    }

    pub fn version(&self, creature: &Creature) -> &Version {
        self.at(creature.family, creature.version)
    }

    pub fn at(&self, family: u32, version: u32) -> &Version {
        &self.lines[family as usize].versions[version as usize]
    }

    /// Everything their bodies and remains hold of a resource.
    pub fn held(&self, resource: u32) -> i128 {
        let parts = self
            .all
            .values()
            .flat_map(|c| c.parts.iter().flat_map(|p| &p.holds));
        parts
            .chain(self.remains.values().flat_map(|r| &r.holds))
            .filter(|(r, _)| *r == resource)
            .map(|(_, n)| i128::from(*n))
            .sum()
    }

    /// Works out what isn't saved, and checks the rest hangs together.
    pub fn open(
        &mut self,
        entities: usize,
        regions: usize,
        resources: usize,
    ) -> Result<(), String> {
        let broken = |what: String| Err(format!("the saved creatures are damaged: {what}"));
        if self.format != FORMAT {
            return Err(format!(
                "its creatures were saved in format {} and this version reads {FORMAT}: start a new world",
                self.format
            ));
        }
        if self.heredity != super::heredity::VERSION {
            return Err(format!(
                "its creatures inherit by version {} and this version has {}: start a new world",
                self.heredity,
                super::heredity::VERSION
            ));
        }
        for line in &self.lines {
            for version in &line.versions {
                if version.recipe.digest() != version.digest || !version.recipe.check().is_empty() {
                    return broken(format!("a recipe of {} isn't what it was", line.id));
                }
            }
        }
        let holds = |holds: &[(u32, i64)]| {
            holds
                .iter()
                .all(|(r, n)| (*r as usize) < resources && *n > 0)
                && holds.is_sorted_by(|a, b| a.0 < b.0)
        };
        let mut plans = Vec::new();
        for (who, creature) in &self.all {
            let known = self
                .lines
                .get(creature.family as usize)
                .and_then(|l| l.versions.get(creature.version as usize));
            let Some(version) = known.filter(|_| (*who as usize) < entities) else {
                return broken("one belongs to no family".into());
            };
            let genes = &version.recipe.genes;
            if genes.len() != creature.genes.len()
                || (genes.iter().zip(&creature.genes)).any(|(g, v)| !(g.least..=g.most).contains(v))
            {
                return broken("one's genes don't fit its recipe".into());
            }
            let plan = Plan::grown(&version.recipe, &creature.genes)?;
            let mut there: Vec<usize> = Vec::new();
            for part in &creature.parts {
                let Some(at) = plan.find(&part.path) else {
                    return broken("one has a part its recipe doesn't".into());
                };
                let hangs = plan.parts[at].parent.is_none_or(|p| there.contains(&p));
                let sound = part.health > 0 && part.number < creature.next_part;
                if there.contains(&at) || !hangs || !sound || !holds(&part.holds) {
                    return broken("one's parts don't hang together".into());
                }
                there.push(at);
            }
            if creature.want.is_some_and(|w| !self.wants.contains_key(&w)) {
                return broken("one waits for nothing".into());
            }
            plans.push((*who, Arc::new(plan)));
        }
        let ok =
            self.remains.iter().all(|(at, r)| {
                *at <= self.numbers && (r.region as usize) < regions && holds(&r.holds)
            }) && self
                .wants
                .iter()
                .all(|(at, w)| *at <= self.numbers && (w.region as usize) < regions);
        if !ok {
            return broken("something that fell off is nowhere".into());
        }
        for (who, plan) in plans {
            Arc::make_mut(self.all.get_mut(&who).expect("just read")).plan = plan;
        }
        Ok(())
    }
}
