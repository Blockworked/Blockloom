//! How a star shines at any moment, from the life its author wrote.
//!
//! Each row is pinned to a moment of the solver's own clock when a run
//! begins, so a phase begins at one moment for everybody. Nothing is filled
//! in between two phases, or after the last row.

use crate::doc::{Body, Star};
use crate::time::{Fine, floor, long};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Shine {
    /// Watts.
    pub power: f64,
    pub radius: f64,
    /// Kelvin.
    pub heat: f64,
}

#[derive(Debug, Clone, PartialEq)]
struct Knot {
    at: Fine,
    shine: Shine,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Course {
    phases: Vec<(String, Vec<Knot>)>,
    stays: bool,
}

/// What a moment is to a star.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// It begins to change at another pace.
    Bend,
    /// Another phase begins, perhaps with a jump.
    Phase,
    /// Nothing is written past this.
    End,
}

impl Course {
    /// `since` is the moment its age is counted from.
    pub fn new(body: &Body, star: &Star, since: Fine) -> Result<Self, String> {
        let steady = Shine {
            power: star.power,
            radius: body.radius,
            heat: star.heat,
        };
        let Some(life) = &star.life else {
            return Ok(Self::steady(steady));
        };
        let mut phases = Vec::new();
        for phase in &life.phases {
            let knots = (phase.rows.iter())
                .map(|row| {
                    Some(Knot {
                        at: floor(row.age - life.age)?.checked_add(since)?,
                        shine: Shine {
                            power: row.power,
                            radius: row.radius,
                            heat: row.heat,
                        },
                    })
                })
                .collect::<Option<Vec<_>>>()
                .ok_or("its life is longer than the clock can count: shorten it")?;
            phases.push((phase.name.clone(), knots));
        }
        if phases.iter().all(|(_, knots)| knots.is_empty()) {
            return Ok(Self::steady(steady));
        }
        Ok(Self {
            phases,
            stays: life.stays,
        })
    }

    pub fn steady(shine: Shine) -> Self {
        Self {
            phases: vec![(
                String::new(),
                vec![Knot {
                    at: Fine::MIN,
                    shine,
                }],
            )],
            stays: true,
        }
    }

    /// The phase a moment is in. One that begins right then has begun.
    fn phase(&self, at: Fine) -> Option<&(String, Vec<Knot>)> {
        (self.phases.iter().rev()).find(|(_, knots)| knots.first().is_some_and(|k| k.at <= at))
    }

    pub fn name(&self, at: Fine) -> &str {
        self.phase(at).map_or("", |(name, _)| name)
    }

    /// None before the first row and after the last one.
    pub fn at(&self, at: Fine) -> Option<Shine> {
        let (_, knots) = self.phase(at)?;
        let next = knots.iter().position(|k| k.at > at);
        let Some(next) = next else {
            let last = knots.last()?;
            let ends = self.end().is_some_and(|end| at > end);
            return (!ends).then_some(last.shine);
        };
        let (a, b) = (&knots[next - 1], &knots[next]);
        let t = (at - a.at) as f64 / (b.at - a.at) as f64;
        let mix = |a: f64, b: f64| a + (b - a) * t;
        Some(Shine {
            power: mix(a.shine.power, b.shine.power),
            radius: mix(a.shine.radius, b.shine.radius),
            heat: mix(a.shine.heat, b.shine.heat),
        })
    }

    /// The same as `at` from the side of the past: at the moment a phase
    /// begins this is still the one before.
    pub fn until(&self, at: Fine) -> Option<Shine> {
        let begins = (self.phases.iter()).any(|(_, k)| k.first().is_some_and(|k| k.at == at));
        if !begins {
            return self.at(at);
        }
        let before =
            (self.phases.iter().rev()).find(|(_, knots)| knots.first().is_some_and(|k| k.at < at));
        match before {
            Some((_, knots)) => knots.iter().rev().find(|k| k.at <= at).map(|k| k.shine),
            None => self.at(at),
        }
    }

    /// The last moment anything is known of. None when it goes on for good.
    pub fn end(&self) -> Option<Fine> {
        if self.stays {
            return None;
        }
        self.phases.last()?.1.last().map(|k| k.at)
    }

    /// The next moment after this one that is something to the star.
    pub fn next(&self, after: Fine) -> Option<(Fine, Turn)> {
        let mut best: Option<(Fine, Turn)> = None;
        for (p, (_, knots)) in self.phases.iter().enumerate() {
            for (k, knot) in knots.iter().enumerate() {
                if knot.at <= after || best.is_some_and(|(at, _)| knot.at > at) {
                    continue;
                }
                let last = p + 1 == self.phases.len() && k + 1 == knots.len() && !self.stays;
                let turn = match (last, k) {
                    (true, _) => Turn::End,
                    (_, 0) => Turn::Phase,
                    _ => Turn::Bend,
                };
                // Where one phase ends and the next begins it is a phase.
                if best.is_none_or(|(at, _)| knot.at < at) || turn == Turn::Phase {
                    best = Some((knot.at, turn));
                }
            }
        }
        best
    }

    /// Joules sent out between two moments, exactly.
    pub fn sent(&self, from: Fine, to: Fine) -> Option<f64> {
        let (mut at, mut sum) = (from, 0.0);
        while at < to {
            let end = self.next(at).map_or(to, |(t, _)| t.min(to));
            let (a, b) = (self.at(at)?, self.until(end)?);
            sum += (a.power + b.power) * 0.5 * long(end - at);
            at = end;
        }
        Some(sum)
    }
}

/// The color of a glowing surface, linear, its brightest part 1. A fit by
/// eye to the usual tables, for the picture alone.
pub fn color(heat: f64) -> [f32; 3] {
    let t = heat.clamp(1000.0, 30_000.0) / 100.0;
    let red = if t <= 66.0 {
        255.0
    } else {
        329.7 * libm::pow(t - 60.0, -0.133_2)
    };
    let green = if t <= 66.0 {
        99.47 * libm::log(t) - 161.12
    } else {
        288.12 * libm::pow(t - 60.0, -0.075_5)
    };
    let blue = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.52 * libm::log(t - 10.0) - 305.04
    };
    let linear = [red, green, blue].map(|c| libm::pow((c / 255.0f64).clamp(0.0, 1.0), 2.2) as f32);
    let most = linear.iter().copied().fold(1e-6, f32::max);
    linear.map(|c| c / most)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Life, Phase, Row};

    fn row(age: f64, power: f64) -> Row {
        Row {
            age,
            power,
            radius: 100.0 + age,
            heat: 5000.0,
        }
    }

    fn course(stays: bool) -> Course {
        let star = Star {
            life: Some(Life {
                age: 10.0,
                phases: vec![
                    Phase {
                        name: "young".into(),
                        rows: vec![row(0.0, 10.0), row(20.0, 30.0), row(30.0, 30.0)],
                    },
                    Phase {
                        name: "old".into(),
                        rows: vec![row(30.0, 300.0), row(40.0, 100.0)],
                    },
                ],
                stays,
            }),
            ..Star::default()
        };
        Course::new(&Body::default(), &star, 0).unwrap()
    }

    fn at(seconds: f64) -> Fine {
        floor(seconds).unwrap()
    }

    #[test]
    fn a_phase_begins_at_one_moment_with_its_jump() {
        let star = course(false);
        assert_eq!(star.at(0).unwrap().power, 20.0);
        assert_eq!(star.at(at(20.0)).unwrap().power, 300.0);
        assert_eq!(star.until(at(20.0)).unwrap().power, 30.0);
        assert_eq!(star.at(at(20.0) - 1).unwrap().power, 30.0);
        assert_eq!(star.name(at(20.0) - 1), "young");
        assert_eq!(star.name(at(20.0)), "old");
        assert_eq!(star.next(0), Some((at(10.0), Turn::Bend)));
        assert_eq!(star.next(at(10.0)), Some((at(20.0), Turn::Phase)));
        assert_eq!(star.next(at(20.0)), Some((at(30.0), Turn::End)));
    }

    #[test]
    fn nothing_is_made_up_past_the_last_row() {
        let star = course(false);
        assert!(star.at(at(30.0)).is_some());
        assert_eq!(star.at(at(30.0) + 1), None);
        assert_eq!(star.sent(0, at(31.0)), None);
        let stays = course(true);
        assert_eq!(stays.at(at(1e6)).unwrap().power, 100.0);
        assert_eq!(stays.next(at(30.0)), None);
    }

    #[test]
    fn what_it_sends_is_added_up_across_a_jump() {
        let star = course(false);
        // 20 to 30 over ten seconds, 30 for ten, then 300 to 100 for ten.
        let want = 250.0 + 300.0 + 2000.0;
        let got = star.sent(0, at(30.0)).unwrap();
        assert!((got - want).abs() < 1e-6, "{got}");
        // From both ends alone it would be 1800, and nothing would tell.
        let parts: f64 = (0..30)
            .map(|k| star.sent(at(f64::from(k)), at(f64::from(k) + 1.0)).unwrap())
            .sum();
        assert!((parts - want).abs() < 1e-6, "{parts}");
    }
}
