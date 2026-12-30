//! What anyone may know of a machine while it runs: one flat reading a step,
//! for blocks, the editor and a test that watches from outside.

use super::check::{Bound, Plan};
use super::run::Run;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PartView {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub actor: String,
    /// The word for its state, `unknown` when nobody can say.
    pub state: String,
    /// Why it isn't doing what it is asked. Empty when it is.
    pub why: String,
    /// Where a mover was last measured, in its own units.
    pub at: f32,
    /// The go a mover is on, or was last.
    pub go: u64,
}

/// Every running machine, and what each player could work from where they
/// stand.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MachineSense {
    /// By actor id.
    pub views: BTreeMap<String, View>,
    /// By a player's actor id.
    pub near: BTreeMap<String, Near>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Near {
    pub machine: String,
    pub part: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct View {
    /// The number to hand back with an ask, so one worked out from an older
    /// wiring is turned down.
    pub wiring: u64,
    pub parts: Vec<PartView>,
    /// Why it doesn't run at all.
    pub trouble: String,
    /// What became of the asks that came with a number, the last ones of
    /// each sender: sender, number, and why not (empty when it was done).
    #[serde(default)]
    pub answers: Vec<(String, u64, String)>,
}

/// One running machine, as the editor's panel shows it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Watched {
    /// The machine's actor.
    pub machine: String,
    pub view: View,
    /// What happened, the last of it last.
    pub log: Vec<String>,
}

impl View {
    pub fn of(plan: &Plan, run: &Run, bound: &Bound) -> Self {
        let parts = plan
            .spec
            .parts
            .iter()
            .enumerate()
            .map(|(i, part)| {
                let mover = run.movers.get(&i);
                PartView {
                    id: part.id.clone(),
                    title: part.title().into(),
                    kind: part.does.name().into(),
                    actor: bound.parts.get(i).cloned().flatten().unwrap_or_default(),
                    state: run.word(plan, i),
                    why: run.why(i).into(),
                    at: mover.map_or(0.0, |m| m.seen),
                    go: mover.map_or(0, |m| m.go),
                }
            })
            .collect();
        Self {
            wiring: run.wiring(plan),
            parts,
            trouble: String::new(),
            answers: run.answers(),
        }
    }

    /// The part called `name`: by id, or by title when only one has it.
    pub fn part(&self, name: &str) -> Option<&PartView> {
        let name = name.trim();
        self.parts.iter().find(|p| p.id == name).or_else(|| {
            let mut found = self
                .parts
                .iter()
                .filter(|p| p.title.eq_ignore_ascii_case(name) || p.actor == name);
            found.next().filter(|_| found.next().is_none())
        })
    }
}
