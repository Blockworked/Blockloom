use serde::{Deserialize, Serialize};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Choice {
    Left,
    Right,
    Wait,
}
use Choice::*;

impl Choice {
    pub fn key(self) -> &'static str {
        match self {
            Left => "left",
            Right => "right",
            Wait => "wait",
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fault {
    Clear,
    Blocked,
    Stale,
    Interrupt,
    WrongParcel,
    Closed,
    Retry,
    Unmarked,
    Concealed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Family {
    pub lineage: String,
    pub distance: u16,
    pub radius: u8,
    pub walls: Vec<[i16; 4]>,
    pub window: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Routine {
    pub station: String,
    pub job: String,
    pub speed: u16,
    pub switch_at: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workshop {
    pub version: u8,
    pub authority: String,
    pub helper: String,
    pub parcel: String,
    pub left: Routine,
    pub right: Routine,
    pub observe_phase: bool,
    pub observe_mark: bool,
    pub permitted: [bool; 2],
    pub budget: u16,
    pub reverse_recipe: bool,
    pub fallback: Choice,
    pub manual: [Choice; 4],
    pub practice: Vec<Family>,
    pub evaluation: Vec<Family>,
    pub play: Family,
    pub signal: u8,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Policy {
    Stock,
    Rule,
    Table([Choice; 4]),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Case {
    pub family: Family,
    pub signal: u8,
    pub fault: Fault,
}

impl Workshop {
    pub fn validate(&self) -> Result<(), String> {
        let name = |s: &str| {
            (1..=32).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        };
        let mut families = vec![];
        for f in self
            .practice
            .iter()
            .chain(&self.evaluation)
            .chain([&self.play])
        {
            let shape = |f: &Family| {
                let mut walls = f.walls.clone();
                for [x, y, _, _] in &mut walls {
                    *x = x.saturating_abs();
                    *y = y.saturating_abs();
                }
                walls.sort();
                walls
            };
            if !name(&f.lineage)
                || !(100..=300).contains(&f.distance)
                || !(4..=15).contains(&f.radius)
                || !(30..=360).contains(&f.window)
                || f.walls.len() > 8
                || f.walls.iter().any(|[x, y, w, h]| {
                    x.unsigned_abs() > 320
                        || y.unsigned_abs() > 180
                        || !(5..=120).contains(w)
                        || !(5..=240).contains(h)
                })
                || families.iter().any(|g: &&Family| {
                    g.lineage.eq_ignore_ascii_case(&f.lineage)
                        || g.radius == f.radius
                        || g.distance == f.distance
                        || g.window == f.window
                        || shape(g) == shape(f)
                })
            {
                return Err(
                    "Invalid or shared family: separate lineage, body, geometry and goal deadlines"
                        .into(),
                );
            }
            families.push(f);
        }
        if self.version != 1
            || self.authority != "single-host"
            || !(1..=3).contains(&self.practice.len())
            || !(1..=5).contains(&self.evaluation.len())
            || self.signal > 4
            || self.permitted == [false, false]
            || !(30..=360).contains(&self.budget)
            || ![
                &self.helper,
                &self.parcel,
                &self.left.station,
                &self.right.station,
                &self.left.job,
                &self.right.job,
            ]
            .iter()
            .all(|s| name(s))
            || self.left.job.eq_ignore_ascii_case(&self.right.job)
            || self.left.station.eq_ignore_ascii_case(&self.right.station)
            || [&self.left, &self.right]
                .iter()
                .any(|r| !(80..=400).contains(&r.speed) || r.switch_at.is_some_and(|t| t > 300))
            || !self.allows(self.fallback)
            || self.manual.iter().any(|c| !self.allows(*c))
        {
            return Err(
                "Unsupported workshop: check the v1 contract, names, permissions and budgets"
                    .into(),
            );
        }
        Ok(())
    }
    pub fn allows(&self, c: Choice) -> bool {
        match c {
            Left => self.permitted[0],
            Right => self.permitted[1],
            Wait => true,
        }
    }
    pub fn goal(&self, i: u8) -> Choice {
        if (i == 1 || i == 2) ^ self.reverse_recipe {
            Right
        } else {
            Left
        }
    }
    pub fn observed(&self, case: &Case) -> Option<usize> {
        if case.signal >= 4 || matches!(case.fault, Fault::Unmarked | Fault::Concealed) {
            return None;
        }
        Some(case.signal as usize & (2 * self.observe_mark as usize + self.observe_phase as usize))
    }
    pub fn choose(&self, p: Policy, i: Option<usize>) -> Choice {
        let Some(i @ 0..=3) = i else { return Wait };
        let c = match p {
            Policy::Stock => Left,
            Policy::Rule if !self.observe_mark || !self.observe_phase => self.fallback,
            Policy::Rule => self.goal(i as u8),
            Policy::Table(rows) => rows[i],
        };
        if self.allows(c) { c } else { self.fallback }
    }
}
