//! Things that go on by the clock of wherever they are: a garden, someone's
//! day, a battery, a machine.
//!
//! Nothing here is stepped. What a process has come to is worked out from
//! when it was last started, by its own place's clock, so it is the same
//! however often anyone looks and however the trip between was cut up.

use serde::{Deserialize, Serialize};

/// How many starts are kept, for those who still see the past.
pub const MOST_STARTS: usize = 8;
pub const MOST_STAGES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Goes through its stages once and stays at the last until collected.
    Grows,
    /// Goes through its stages over and over.
    Repeats,
    /// Runs down from full to empty until charged.
    Drains,
    /// Makes one thing after another until it is full.
    Makes,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    pub name: String,
    /// How long it lasts. The last stage of something that grows has none.
    pub seconds: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub actor: String,
    pub name: String,
    /// Whose clock it goes by.
    pub on: usize,
    pub kind: Kind,
    pub stages: Vec<Stage>,
    /// How long it runs from full, or how long one thing takes.
    pub seconds: f64,
    /// The most it holds.
    pub most: f64,
}

/// A start: at `at` by the clock it goes by, it was set as if it had been
/// running since `from`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub at: f64,
    pub from: f64,
}

/// What a process has come to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    /// Which stage it is in, from 0.
    pub stage: usize,
    /// How far through that stage, 0 to 1.
    pub part: f64,
    /// What there is to take: 1 for something ripe, the things made, or the
    /// charge left.
    pub holds: f64,
}

/// A stretch of its own time where its value goes straight, for drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Piece {
    pub from: f64,
    pub value: f64,
    pub slope: f64,
    /// How big something that grows with it is as the piece begins: how far
    /// through its stages, or how full.
    pub share: f64,
}

/// A battery's stages.
pub const CHARGE: [&str; 3] = ["charged", "low", "empty"];
/// A battery is low from this share down.
pub const LOW: f64 = 0.2;
/// A machine's stages.
pub const MACHINE: [&str; 2] = ["working", "full"];

impl Process {
    pub fn stage_name(&self, stage: usize) -> &str {
        match self.kind {
            Kind::Drains => CHARGE[stage.min(2)],
            Kind::Makes => MACHINE[stage.min(1)],
            _ => self.stages.get(stage).map_or("", |s| s.name.as_str()),
        }
    }

    pub fn stage_count(&self) -> usize {
        match self.kind {
            Kind::Drains => 3,
            Kind::Makes => 2,
            _ => self.stages.len(),
        }
    }

    fn whole(&self) -> f64 {
        self.stages.iter().map(|s| s.seconds).sum()
    }

    /// What it has come to after running for `ran` seconds.
    pub fn after(&self, ran: f64) -> Found {
        let ran = ran.max(0.0);
        match self.kind {
            Kind::Grows | Kind::Repeats => {
                let repeats = self.kind == Kind::Repeats;
                let mut left = if repeats { ran % self.whole() } else { ran };
                let last = self.stages.len() - 1;
                for (stage, s) in self.stages.iter().enumerate() {
                    if (stage == last && !repeats) || left < s.seconds {
                        let part = if s.seconds > 0.0 && repeats | (stage < last) {
                            left / s.seconds
                        } else {
                            0.0
                        };
                        return Found {
                            stage,
                            part,
                            holds: f64::from(u8::from(stage == last && !repeats)),
                        };
                    }
                    left -= s.seconds;
                }
                // Rounding at the very end of a round.
                Found {
                    stage: last,
                    part: 1.0,
                    holds: 0.0,
                }
            }
            Kind::Drains => {
                let share = (1.0 - ran / self.seconds).max(0.0);
                Found {
                    stage: if share <= 0.0 {
                        2
                    } else {
                        usize::from(share <= LOW)
                    },
                    part: 1.0 - share,
                    holds: share * self.most,
                }
            }
            Kind::Makes => {
                let made = (ran / self.seconds).floor().min(self.most);
                let full = made >= self.most;
                Found {
                    stage: usize::from(full),
                    part: if full {
                        0.0
                    } else {
                        (ran / self.seconds).fract()
                    },
                    holds: made,
                }
            }
        }
    }

    /// How far through its stages, or how full, 0 to 1.
    pub fn share(&self, found: Found) -> f64 {
        match self.kind {
            Kind::Grows | Kind::Repeats => {
                let most = (self.stages.len() - 1).max(1) as f64;
                ((found.stage as f64 + found.part) / most).min(1.0)
            }
            Kind::Drains | Kind::Makes => found.holds / self.most,
        }
    }

    pub fn at(&self, starts: &[Start], own: f64) -> Option<Found> {
        let start = starts.iter().rev().find(|s| s.at <= own)?;
        Some(self.after(own - start.from))
    }

    /// Takes what there is, or charges it. Answers how much, and the start
    /// it goes on from.
    pub fn take(&self, starts: &[Start], own: f64) -> Result<(f64, Start), &'static str> {
        let last = starts.last().ok_or("hasn't started")?;
        let found = self.after(own - last.from);
        let fresh = Start { at: own, from: own };
        match self.kind {
            Kind::Repeats => Err("has nothing to collect"),
            Kind::Grows if found.holds < 1.0 => Err("isn't ready yet"),
            Kind::Grows => Ok((1.0, fresh)),
            Kind::Drains => Ok((self.most - found.holds, fresh)),
            Kind::Makes if found.holds < 1.0 => Err("has nothing ready yet"),
            // What it was in the middle of goes on, unless it stood full.
            Kind::Makes if found.stage == 1 => Ok((found.holds, fresh)),
            Kind::Makes => Ok((
                found.holds,
                Start {
                    at: own,
                    from: last.from + found.holds * self.seconds,
                },
            )),
        }
    }

    /// Its value between two readings of its clock as straight pieces:
    /// the stage and how far through it, as one number. At most `most`
    /// pieces, the newest ones.
    pub fn pieces(&self, starts: &[Start], from: f64, to: f64, most: usize) -> Vec<Piece> {
        let mut out = Vec::new();
        for (i, start) in starts.iter().enumerate() {
            let begin = start.at.max(from);
            let end = starts.get(i + 1).map_or(to, |next| next.at.min(to));
            if begin >= end {
                continue;
            }
            let mut push = |at: f64| {
                // From just inside, so it reads the stage that begins here.
                let found = self.after(at + 1e-9 - start.from);
                out.push(Piece {
                    from: at,
                    value: found.stage as f64 + found.part,
                    slope: 0.0,
                    share: self.share(found),
                });
            };
            push(begin);
            let mut edges = self.edges(begin - start.from, end - start.from, most);
            edges.retain(|e| *e + start.from > begin && *e + start.from < end);
            for edge in edges {
                push(edge + start.from);
            }
        }
        if out.len() > most {
            out.drain(..out.len() - most);
        }
        let ends: Vec<f64> = out.iter().skip(1).map(|p| p.from).chain([to]).collect();
        for (piece, end) in out.iter_mut().zip(ends) {
            let long = end - piece.from;
            if long > 1e-6 {
                let start = starts.iter().rev().find(|s| s.at <= piece.from);
                let from = start.map_or(0.0, |s| s.from);
                let last = self.after(end - 1e-7 * long.max(1.0) - from);
                let value = last.stage as f64 + last.part;
                piece.slope = (value - piece.value) / long;
            }
        }
        out
    }

    /// When its value bends, after running this long to this long.
    fn edges(&self, from: f64, to: f64, most: usize) -> Vec<f64> {
        let mut out = Vec::new();
        match self.kind {
            Kind::Grows | Kind::Repeats => {
                let whole = self.whole();
                let mut base = 0.0;
                if self.kind == Kind::Repeats {
                    // Only the newest rounds can matter.
                    let rounds = (most / self.stages.len() + 2) as f64;
                    base = ((to / whole).floor() - rounds)
                        .max((from / whole).floor())
                        .max(0.0)
                        * whole;
                }
                while base <= to {
                    let mut at = base;
                    for s in &self.stages {
                        out.push(at);
                        at += s.seconds;
                    }
                    if self.kind == Kind::Grows {
                        break;
                    }
                    base += whole;
                }
            }
            Kind::Drains => out.extend([self.seconds * (1.0 - LOW), self.seconds]),
            Kind::Makes => {
                let first = ((to / self.seconds).floor() - most as f64)
                    .max((from / self.seconds).floor())
                    .max(1.0);
                let last = (to / self.seconds).floor().min(self.most);
                let mut n = first;
                while n <= last {
                    out.push(n * self.seconds);
                    n += 1.0;
                }
            }
        }
        out.retain(|e| *e >= from && *e <= to);
        out
    }

    /// How much its clock has to count from `ran` until something new: the
    /// next stage, or the next thing made.
    pub fn until_next(&self, ran: f64) -> Option<f64> {
        let found = self.after(ran);
        match self.kind {
            Kind::Grows if found.holds >= 1.0 => None,
            Kind::Grows | Kind::Repeats => {
                Some(self.stages[found.stage].seconds * (1.0 - found.part))
            }
            Kind::Drains => match found.stage {
                0 => Some(self.seconds * (1.0 - LOW) - ran),
                1 => Some(self.seconds - ran),
                _ => None,
            },
            Kind::Makes if found.stage == 1 => None,
            Kind::Makes => Some(self.seconds * (1.0 - found.part)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(kind: Kind, seconds: &[f64]) -> Process {
        Process {
            actor: "a".into(),
            name: "p".into(),
            on: 0,
            kind,
            stages: seconds
                .iter()
                .enumerate()
                .map(|(i, s)| Stage {
                    name: format!("s{i}"),
                    seconds: *s,
                })
                .collect(),
            seconds: 10.0,
            most: 4.0,
        }
    }

    const START: Start = Start { at: 0.0, from: 0.0 };

    #[test]
    fn each_kind_comes_to_what_its_own_seconds_say() {
        let garden = with(Kind::Grows, &[10.0, 20.0, 0.0]);
        assert_eq!(garden.after(5.0).stage, 0);
        assert_eq!(garden.after(10.0).stage, 1);
        assert_eq!(garden.after(25.0).part, 0.75);
        assert_eq!(garden.after(1e6), garden.after(30.0));
        let day = with(Kind::Repeats, &[10.0, 20.0]);
        assert_eq!(day.after(35.0), day.after(5.0));
        assert_eq!(day.after(3010.0).stage, 1);
        let battery = with(Kind::Drains, &[]);
        assert_eq!(battery.after(5.0).holds, 2.0);
        assert_eq!(battery.stage_name(battery.after(9.0).stage), "low");
        assert_eq!(battery.stage_name(battery.after(99.0).stage), "empty");
        let machine = with(Kind::Makes, &[]);
        assert_eq!(machine.after(29.0).holds, 2.0);
        assert_eq!(machine.after(1e9).holds, 4.0);
    }

    #[test]
    fn what_is_taken_is_taken_once_and_loses_nothing() {
        let machine = with(Kind::Makes, &[]);
        let mut starts = vec![START];
        let (got, next) = machine.take(&starts, 25.0).unwrap();
        assert_eq!(got, 2.0);
        starts.push(next);
        assert!(machine.take(&starts, 25.0).is_err());
        // The half-made one goes on.
        assert_eq!(machine.take(&starts, 30.0).unwrap().0, 1.0);
        let garden = with(Kind::Grows, &[10.0, 0.0]);
        assert!(garden.take(&[START], 9.9).is_err());
        assert_eq!(garden.take(&[START], 500.0).unwrap().1.from, 500.0);
    }

    #[test]
    fn the_pieces_follow_the_value_and_the_past_stays_as_it_was() {
        for process in [
            with(Kind::Grows, &[10.0, 20.0, 0.0]),
            with(Kind::Repeats, &[3.0, 7.0]),
            with(Kind::Makes, &[]),
        ] {
            let starts = [
                START,
                Start {
                    at: 45.0,
                    from: 45.0,
                },
            ];
            let pieces = process.pieces(&starts, 0.0, 70.0, 64);
            for n in 0..699 {
                let own = f64::from(n) * 0.1 + 0.05;
                let found = process.at(&starts, own).unwrap();
                let piece = pieces.iter().rev().find(|p| p.from <= own).unwrap();
                let drawn = piece.value + piece.slope * (own - piece.from);
                let value = found.stage as f64 + found.part;
                assert!(
                    (drawn - value).abs() < 1e-4,
                    "{:?} at {own}: {drawn} or {value}",
                    process.kind
                );
            }
        }
    }
}
