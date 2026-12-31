//! The evaluation manifest is frozen before practice. No held-out label enters fit.
use crate::{
    Result,
    model::*,
    runner::{Trace, episode},
};
use Choice::*;
use Fault::*;
use serde::Serialize;
use std::path::Path;

pub const NAMES: [&str; 4] = ["Stock", "Rule", "Manual", "Fit"];

#[derive(Serialize)]
pub struct Comparison {
    pub practice: Vec<(Case, Choice, Trace)>,
    pub arms: [Policy; 4],
    pub rows: Vec<(Case, [Trace; 4])>,
}

fn plan(w: &Workshop) -> Vec<Case> {
    w.evaluation
        .iter()
        .flat_map(|f| {
            [
                (0, Clear),
                (1, Clear),
                (2, Clear),
                (3, Clear),
                (0, Blocked),
                (1, Closed),
                (2, Stale),
                (3, Interrupt),
                (1, WrongParcel),
                (0, Retry),
                (0, Unmarked),
                (0, Concealed),
            ]
            .map(|(signal, fault)| Case {
                family: f.clone(),
                signal,
                fault,
            })
        })
        .collect()
}

fn fit(w: &Workshop, practice: &[(Case, Choice, Trace)]) -> Policy {
    let mut table = [w.fallback; 4];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut best = 0;
        for action in [Left, Right] {
            let wins = practice
                .iter()
                .filter(|(case, c, t)| w.observed(case) == Some(i) && *c == action && t.success)
                .count();
            if wins > best {
                *slot = action;
                best = wins
            } else if wins == best {
                *slot = w.fallback
            }
        }
    }
    Policy::Table(table)
}

pub fn practice(player: &Path, w: &Workshop) -> Result<Comparison> {
    let frozen = plan(w);
    println!(
        "Frozen evaluation: {} families, {} paired rows. Running practice in fresh worlds.",
        w.evaluation.len(),
        frozen.len()
    );
    let mut practice = Vec::new();
    for f in &w.practice {
        for signal in 0..4 {
            let c = Case {
                family: f.clone(),
                signal,
                fault: Clear,
            };
            for action in [Left, Right].into_iter().filter(|a| w.allows(*a)) {
                let t = episode(player, w, &c, Policy::Table([action; 4]))?;
                practice.push((c.clone(), action, t));
            }
        }
    }
    let arms = [
        Policy::Stock,
        Policy::Rule,
        Policy::Table(w.manual),
        fit(w, &practice),
    ];
    let mut rows = Vec::new();
    for c in frozen {
        if c.signal == 0 && c.fault == Clear {
            println!("Evaluating {}", c.family.lineage)
        }
        let run = |i: usize| episode(player, w, &c, arms[i]);
        let traces = [run(0)?, run(1)?, run(2)?, run(3)?];
        rows.push((c, traces));
    }
    Ok(Comparison {
        practice,
        arms,
        rows,
    })
}

impl Comparison {
    fn wins(&self, i: usize) -> usize {
        self.rows.iter().filter(|(_, r)| r[i].success).count()
    }
    pub fn veto(&self) -> Option<&'static str> {
        for (_, r) in &self.rows {
            if !r[3].success && r[..3].iter().any(|t| t.success) {
                return Some("A control succeeded where Fit failed. Keep authored behavior.");
            }
        }
        if (0..3).any(|i| self.wins(i) >= self.wins(3)) {
            return Some("No gain over the best cheap control. Keep authored behavior.");
        }
        None
    }
    pub fn panel(&self, w: &Workshop) {
        println!(
            "\nHeld-out deliveries across {} worlds. Costs in fixed ticks.",
            self.rows.len()
        );
        for (i, name) in NAMES.iter().enumerate() {
            let ticks: u64 = self.rows.iter().map(|(_, r)| r[i].ticks).sum();
            println!(
                "{name:7} {}/{}  {ticks} ticks  {:?}",
                self.wins(i),
                self.rows.len(),
                self.arms[i]
            );
        }
        println!(
            "\n #  Scene           Case         Seen         Stock       Rule        Manual      Fit"
        );
        for (j, (c, arms)) in self.rows.iter().enumerate() {
            print!(
                "{j:2}  {:15} {:12} {:12}",
                c.family.lineage,
                format!("{:?}", c.fault),
                arms[0].observed
            );
            for a in arms {
                print!(
                    " {:5} {} {:3}",
                    a.choice,
                    if a.success { "yes" } else { " no" },
                    a.ticks
                );
            }
            println!();
        }
        for f in &w.evaluation {
            let group: Vec<_> = self.rows.iter().filter(|(c, _)| c.family == *f).collect();
            let wins = [0, 1, 2, 3].map(|i| group.iter().filter(|(_, r)| r[i].success).count());
            println!("{}  {wins:?} of {}", f.lineage, group.len());
        }
        println!("\nManual to Fit changes");
        let mut different = false;
        for i in 0..=4 {
            let input = w.observed(&Case {
                family: w.play.clone(),
                fault: Clear,
                signal: i,
            });
            let old = w.choose(self.arms[2], input);
            let new = w.choose(self.arms[3], input);
            if old != new {
                println!("Signal {i}  {old:?} -> {new:?}");
                different = true
            }
        }
        if !different {
            println!("No changes")
        }
        println!("{}", self.veto().unwrap_or("Eligible for explicit review"));
    }
    pub fn replay(&self, player: &Path, w: &Workshop, index: usize) -> Result<()> {
        let (c, row) = self
            .rows
            .get(index)
            .ok_or("Unknown row: use a listed number")?;
        println!("{c:?}");
        for (i, t) in row.iter().enumerate() {
            let actual = episode(player, w, c, self.arms[i])?;
            println!("{} {actual:?}", NAMES[i]);
            if actual != *t {
                return Err("Replay changed: discard this review".into());
            }
        }
        Ok(())
    }
}
