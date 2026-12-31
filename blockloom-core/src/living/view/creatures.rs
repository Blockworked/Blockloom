//! Families and bodies put into words, for the Creatures panel.

use super::*;
use crate::creature::draw::{Outline, outlines};
use crate::creature::state::{TRIES, Wanted};

/// Kin listed before the rest is only counted.
const KIN: usize = 24;

/// One family at a glance.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FamilyLine {
    pub id: String,
    pub alive: usize,
    /// Everybody there ever was, those let go of among them.
    pub ever: u64,
    /// The furthest generation reached.
    pub generation: u32,
    /// How many live under each version of its recipe, the first first.
    pub versions: Vec<usize>,
    /// Waiting for a real body: to be born, or to grow a part.
    pub waiting: usize,
    /// Heaps of what fell off, lying about.
    pub remains: usize,
    /// Slots of its kit that bodies on screen can't wear, and why.
    pub plain: Vec<String>,
    pub members: Vec<MemberLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemberLine {
    pub id: String,
    pub name: String,
    pub place: String,
    pub gone: bool,
    pub generation: u32,
    /// Which version of the recipe it was born under, from 1.
    pub version: u32,
    /// Percent of its whole body.
    pub grown: i64,
    /// What it is doing, when it has a body on screen.
    pub mood: String,
    /// Why it has none, or what physics didn't like about it.
    pub trouble: String,
    /// Physics holds the body it should have.
    pub sound: bool,
}

/// Somebody's body and line up close.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CreatureView {
    pub family: String,
    pub line: MemberLine,
    /// Goes up with every change of its body.
    pub body: u64,
    /// The recipe version's own name.
    pub digest: String,
    /// Gene, value, and what its recipe begins with.
    pub genes: Vec<(String, i64, i64)>,
    pub parents: Vec<MemberLine>,
    pub children: Vec<MemberLine>,
    /// How many it had, also those not listed.
    pub young: u32,
    /// Its first parent's first parent and so on, the nearest first.
    pub line_back: Vec<MemberLine>,
    pub parts: Vec<PartLine>,
    pub waits: String,
    pub outlines: Vec<Outline>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PartLine {
    pub path: String,
    pub title: String,
    pub role: String,
    /// 0 when it isn't there.
    pub number: u64,
    pub health: i64,
    pub most: i64,
    /// How often it was lost, and how often it may still come back.
    pub lost: u32,
    pub left: u32,
    /// Why physics wouldn't have it.
    pub trouble: String,
    /// Why it wears its plain solid, when it should wear its kit.
    pub plain: String,
}

impl Words<'_> {
    fn member(&self, who: u32) -> MemberLine {
        let person = self.person(who);
        let creature = self.s.creatures.as_ref().and_then(|all| all.all.get(&who));
        MemberLine {
            id: person.id,
            name: person.name,
            place: person.place,
            gone: person.gone,
            generation: creature.map_or(0, |c| c.generation),
            version: creature.map_or(0, |c| c.version + 1),
            grown: creature.map_or(0, |c| c.grown()),
            ..Default::default()
        }
    }

    pub(super) fn families(&self) -> Vec<FamilyLine> {
        let Some(all) = &self.s.creatures else {
            return Vec::new();
        };
        let mut out: Vec<FamilyLine> = (all.lines.iter())
            .map(|line| FamilyLine {
                id: line.id.clone(),
                ever: line.forgotten,
                versions: vec![0; line.versions.len()],
                ..Default::default()
            })
            .collect();
        for (who, creature) in &all.all {
            let family = &mut out[creature.family as usize];
            family.ever += 1;
            family.generation = family.generation.max(creature.generation);
            family.waiting += usize::from(creature.want.is_some());
            if matches!(self.s.entities[*who as usize].place, Place::Gone(_)) {
                continue;
            }
            family.alive += 1;
            family.versions[creature.version as usize] += 1;
            if family.members.len() < MANY {
                family.members.push(self.member(*who));
            }
        }
        for remains in all.remains.values() {
            if let Some(creature) = all.all.get(&remains.who) {
                out[creature.family as usize].remains += 1;
            }
        }
        out
    }

    pub(super) fn creature(&self, who: u32) -> Option<CreatureView> {
        let all = self.s.creatures.as_ref()?;
        let creature = all.all.get(&who)?;
        let version = all.version(creature);
        let recipe = &version.recipe;
        let mut line_back = Vec::new();
        let mut next = creature.parents.first().map(|p| p.who);
        while let Some(parent) = next.filter(|_| line_back.len() < KIN) {
            line_back.push(self.member(parent));
            next = all
                .all
                .get(&parent)
                .and_then(|c| c.parents.first())
                .map(|p| p.who);
        }
        let has: Vec<usize> = creature.has().collect();
        Some(CreatureView {
            family: all.lines[creature.family as usize].id.clone(),
            line: self.member(who),
            body: creature.revision,
            digest: version.digest.clone(),
            genes: (recipe.genes.iter())
                .zip(&creature.genes)
                .map(|(gene, value)| (gene.title().to_string(), *value, gene.value))
                .collect(),
            parents: creature
                .parents
                .iter()
                .map(|p| self.member(p.who))
                .collect(),
            children: (all.all.iter())
                .filter(|(_, c)| c.parents.iter().any(|p| p.who == who))
                .take(KIN)
                .map(|(child, _)| self.member(*child))
                .collect(),
            young: creature.children,
            line_back,
            parts: (creature.plan.parts.iter())
                .map(|place| {
                    let spec = &recipe.parts[place.part];
                    let part = creature.part(&place.path);
                    let lost = creature.lost.get(&place.path).copied().unwrap_or(0);
                    let balked = (creature.balked.as_ref()).filter(|b| b.path == place.path);
                    PartLine {
                        path: place.path.clone(),
                        title: spec.title().to_string(),
                        role: spec.role.word().to_string(),
                        number: part.map_or(0, |p| p.number),
                        health: part.map_or(0, |p| p.health),
                        most: spec.health,
                        lost,
                        left: spec.regrows.saturating_sub(lost.saturating_sub(1)),
                        trouble: balked.map_or(String::new(), |b| {
                            let over = if b.times >= TRIES {
                                ", given up on"
                            } else {
                                ""
                            };
                            format!("{}{over}", b.why)
                        }),
                        plain: String::new(),
                    }
                })
                .collect(),
            waits: creature
                .want
                .and_then(|at| all.wants.get(&at))
                .map_or(String::new(), |want| match &want.what {
                    Wanted::Part { path, .. } => {
                        format!("a real body for its {}", self.part(who, path))
                    }
                    Wanted::Birth(_) => "a real body for its young".into(),
                }),
            outlines: outlines(recipe, &creature.plan, Some(&has), 35.0),
        })
    }
}
