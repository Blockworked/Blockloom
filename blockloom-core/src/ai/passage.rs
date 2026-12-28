//! Taking turns through an opening one body wide. Two characters that walk
//! at each other in one, or a few that reach it at once, wedge there for
//! good. A [`PassageSpec`] marks such an opening, and its [`Gate`] lets one
//! through at a time, whoever came first, while the rest stand beside it and
//! leave the way out clear.

use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

/// Marks a doorway or gap that characters walk through one at a time. The
/// actor stands in the middle of it, turned so its X runs across the opening.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct PassageSpec {
    /// How wide the opening is.
    #[schema(min = 0.01)]
    pub across: f32,
    /// How far the way through runs, with room on both sides to walk out
    /// into. Nobody else goes in while someone is there.
    #[schema(min = 0.01)]
    pub through: f32,
}

impl Default for PassageSpec {
    fn default() -> Self {
        Self {
            across: 1.5,
            through: 4.0,
        }
    }
}

impl PassageSpec {
    pub fn normalize(&mut self) {
        let fallback = Self::default();
        for (value, usual) in [
            (&mut self.across, fallback.across),
            (&mut self.through, fallback.through),
        ] {
            *value = if value.is_finite() {
                value.max(0.01)
            } else {
                usual
            };
        }
    }

    fn holds(&self, [across, through]: [f32; 2]) -> bool {
        across.abs() < self.across * 0.5 && through.abs() < self.through * 0.5
    }

    /// Whether `at` is close enough to line up, with characters `gap` apart.
    pub fn near(&self, [across, through]: [f32; 2], gap: f32) -> bool {
        across.abs() < self.across * 0.5 + gap * 2.0
            && through.abs() < self.through * 0.5 + gap * 2.0
    }

    /// Whether a walk along `path` goes through the opening. Both are in the
    /// opening's own frame: across it, then through it.
    pub fn crossed(&self, from: [f32; 2], path: &[[f32; 2]]) -> bool {
        let mut a = from;
        path.iter().any(|&b| {
            let crosses = (a[1] < 0.0) != (b[1] < 0.0) && {
                let t = a[1] / (a[1] - b[1]);
                (a[0] + (b[0] - a[0]) * t).abs() < self.across * 0.5
            };
            a = b;
            crosses
        })
    }
}

/// Someone at a passage this tick, in its own frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Walker<'a> {
    pub id: &'a str,
    pub at: [f32; 2],
    /// Its way goes through the opening.
    pub wants: bool,
}

/// Who is going through one passage, and who is waiting.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gate {
    going: Option<String>,
    queue: Vec<Waiter>,
}

#[derive(Debug, Clone, PartialEq)]
struct Waiter {
    id: String,
    /// Which end of the opening it lines up at, kept until its turn.
    right: bool,
}

impl Gate {
    pub fn going(&self) -> Option<&str> {
        self.going.as_deref()
    }

    /// Who waits, oldest first.
    pub fn queue(&self) -> impl Iterator<Item = &str> {
        self.queue.iter().map(|w| w.id.as_str())
    }

    /// Settles one tick, and says where everyone who isn't going stands:
    /// `(who, where)` in the passage's own frame, characters `gap` apart.
    pub fn step(
        &mut self,
        spec: &PassageSpec,
        walkers: &[Walker],
        gap: f32,
    ) -> Vec<(String, [f32; 2])> {
        let find = |id: &str| walkers.iter().find(|w| w.id == id);
        // Knocked back, it still wants through and keeps its turn. Gone, off
        // elsewhere or out the other side, it is done.
        if self
            .going
            .as_deref()
            .is_some_and(|id| find(id).is_none_or(|w| !w.wants && !spec.holds(w.at)))
        {
            self.going = None;
        }
        self.queue
            .retain(|waiter| find(&waiter.id).is_some_and(|w| w.wants));
        let mut new: Vec<&Walker> = walkers
            .iter()
            .filter(|w| w.wants && self.going.as_deref() != Some(w.id))
            .filter(|w| !self.queue().any(|id| id == w.id))
            .collect();
        // Those who come at the same moment go nearest first, so nobody has
        // to get past one who stands closer.
        let far = |w: &Walker| w.at[0].hypot(w.at[1]);
        new.sort_by(|a, b| far(a).total_cmp(&far(b)));
        let first = self.going.as_deref().or(new.first().map(|w| w.id));
        let ahead = first.and_then(find).map(|w| w.at);
        for walker in new {
            // Not in the way of one still on its way in along the same wall.
            let met = ahead.is_some_and(|at| {
                (at[1] < 0.0) == (walker.at[1] < 0.0)
                    && (at[0] < 0.0) == (walker.at[0] < 0.0)
                    && at[0].abs() > walker.at[0].abs().max(spec.across * 0.5)
            });
            self.queue.push(Waiter {
                id: walker.id.to_string(),
                right: (walker.at[0] >= 0.0) != met,
            });
        }
        // Whoever stands in the way, waiting or not, shuts it for the next.
        if self.going.is_none()
            && let Some(next) = self.queue.first()
            && !walkers.iter().any(|w| w.id != next.id && spec.holds(w.at))
        {
            self.going = Some(self.queue.remove(0).id);
        }
        // Beside the opening, on the side each came from: near the wall and
        // out of the way of whoever walks out.
        let mut lines = [[0.0f32; 2]; 2];
        self.queue
            .iter()
            .filter_map(|waiter| {
                let side = usize::from(find(&waiter.id)?.at[1] >= 0.0);
                let hand = usize::from(waiter.right);
                let place = &mut lines[side][hand];
                *place += 1.0;
                let sign = |on: usize| if on == 1 { 1.0 } else { -1.0 };
                Some((
                    waiter.id.clone(),
                    [
                        sign(hand) * (spec.across * 0.5 + gap * (*place - 0.25)),
                        sign(side) * gap,
                    ],
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOOR: PassageSpec = PassageSpec {
        across: 1.3,
        through: 4.0,
    };

    fn at(id: &str, across: f32, through: f32) -> Walker<'_> {
        Walker {
            id,
            at: [across, through],
            wants: true,
        }
    }

    #[test]
    fn a_walk_through_the_opening_is_told_from_one_past_it() {
        assert!(DOOR.crossed([0.0, -3.0], &[[0.0, 3.0]]));
        assert!(DOOR.crossed([3.0, -3.0], &[[0.5, -0.1], [0.5, 0.1], [3.0, 3.0]]));
        assert!(!DOOR.crossed([2.0, -3.0], &[[2.0, 3.0]]), "another door");
        assert!(!DOOR.crossed([0.0, 1.0], &[[0.0, 3.0]]), "already through");
        assert!(!DOOR.crossed([0.0, -3.0], &[]));
    }

    #[test]
    fn one_goes_at_a_time_oldest_first_and_the_way_out_stays_clear() {
        let mut gate = Gate::default();
        let waits = gate.step(&DOOR, &[at("b", 0.1, -3.0)], 1.0);
        assert!(waits.is_empty());
        assert_eq!(gate.going(), Some("b"));
        // `a` comes from the other side later, though its id sorts first.
        let waits = gate.step(&DOOR, &[at("a", 0.1, 3.0), at("b", 0.0, -1.0)], 1.0);
        assert_eq!(waits.len(), 1);
        let (who, [across, through]) = &waits[0];
        assert_eq!(who, "a");
        assert!(
            *across > 0.65 && *through > 0.0,
            "beside it, on its own side"
        );
        // `b` is through the wall but not out yet.
        let past = |v| Walker {
            wants: false,
            ..at("b", 0.0, v)
        };
        gate.step(&DOOR, &[at("a", 1.4, 1.0), past(1.0)], 1.0);
        assert_eq!(gate.going(), Some("b"));
        gate.step(&DOOR, &[at("a", 1.4, 1.0), past(2.5)], 1.0);
        assert_eq!(gate.going(), Some("a"));
        assert_eq!(gate.queue().count(), 0);
    }

    #[test]
    fn nobody_keeps_a_turn_they_cannot_use() {
        let mut gate = Gate::default();
        gate.step(&DOOR, &[at("a", 0.0, -3.0), at("b", 1.0, -3.0)], 1.0);
        assert_eq!((gate.going(), gate.queue().count()), (Some("a"), 1));
        // Destroyed on the way.
        gate.step(&DOOR, &[at("b", 1.0, -3.0)], 1.0);
        assert_eq!(gate.going(), Some("b"));
        // Called away before it went in.
        let off = Walker {
            wants: false,
            ..at("b", 1.0, -3.0)
        };
        gate.step(&DOOR, &[off], 1.0);
        assert_eq!(gate.going(), None);
        // Someone idling in the doorway: entering would only wedge.
        let idle = Walker {
            wants: false,
            ..at("idle", 0.0, 0.5)
        };
        gate.step(&DOOR, &[at("a", 0.0, -3.0), idle], 1.0);
        assert_eq!(gate.going(), None);
        assert_eq!(gate.queue().collect::<Vec<_>>(), ["a"]);
    }
}
