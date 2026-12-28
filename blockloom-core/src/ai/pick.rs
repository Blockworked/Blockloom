//! Picking the nearest target a character can really see out of every actor
//! that shares a name. The answer is only ever one that was proven: a nearer
//! candidate nobody managed to check makes it `Unsure`, never "the best so
//! far" and never "nobody there".

use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// Which actor a Brain's target name stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum TargetPick {
    /// The one with that id or name, wherever it is.
    #[default]
    Named,
    /// Of all the actors with that name, the nearest one it can see. By name
    /// only, and nobody while none is in sight.
    NearestVisible,
}

/// More of one name than this in range is not searched at all.
pub const MAX_CANDIDATES: usize = 256;
/// The most sight lines one Brain checks in a tick.
pub const MAX_LOOKS: usize = 24;

/// Someone of the right name, in range and in the field of view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate<'a> {
    pub id: &'a str,
    /// Squared distance on the movement plane.
    pub distance: f32,
}

/// What one sight line found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Clear,
    Blocked,
    /// The physics world couldn't answer.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pick<'a> {
    Found(&'a str),
    /// Everyone was checked and nobody is in sight.
    #[default]
    Nobody,
    Unsure(Unsure),
}

/// Why a search proved nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsure {
    TooMany,
    TooManyHidden,
    NoAnswer,
}

impl Unsure {
    /// What the inspector says, with what to do about it.
    pub fn why(self) -> &'static str {
        match self {
            Unsure::TooMany => "too many share the name in range: shorten the sight range",
            Unsure::TooManyHidden => {
                "too many nearer ones are hidden to check in one tick: shorten the sight range"
            }
            Unsure::NoAnswer => "physics can't answer yet",
        }
    }
}

/// Nearest first, ties by id, so the order they were spawned in never counts.
fn order(a: &Candidate, b: &Candidate) -> Ordering {
    a.distance
        .total_cmp(&b.distance)
        .then_with(|| a.id.cmp(b.id))
}

/// The nearest candidate with a clear line. Looks in order and stops at the
/// first clear one, so a near target costs one ray.
pub fn nearest_visible<'a>(
    candidates: &mut [Candidate<'a>],
    max_looks: usize,
    mut look: impl FnMut(&Candidate<'a>) -> Look,
) -> Pick<'a> {
    if candidates.len() > MAX_CANDIDATES {
        return Pick::Unsure(Unsure::TooMany);
    }
    candidates.sort_unstable_by(order);
    for (looks, candidate) in candidates.iter().enumerate() {
        if looks >= max_looks {
            return Pick::Unsure(Unsure::TooManyHidden);
        }
        match look(candidate) {
            Look::Clear => return Pick::Found(candidate.id),
            Look::Blocked => {}
            Look::Failed => return Pick::Unsure(Unsure::NoAnswer),
        }
    }
    Pick::Nobody
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every order, budget and mix of three candidates' looks, held to the
    /// answer worked out by looking at all of them.
    #[test]
    fn only_a_proven_nearest_is_ever_found() {
        let looks = [Look::Clear, Look::Blocked, Look::Failed];
        let ranked = [("b", 1.0), ("c", 1.0), ("a", 4.0)];
        let orders = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        for code in 0..27 {
            let of = [looks[code % 3], looks[code / 3 % 3], looks[code / 9]];
            for budget in 0..=4 {
                let settled = of.iter().position(|look| *look != Look::Blocked);
                let expected = match settled {
                    Some(i) if i < budget && of[i] == Look::Clear => Pick::Found(ranked[i].0),
                    Some(i) if i < budget => Pick::Unsure(Unsure::NoAnswer),
                    None if budget >= 3 => Pick::Nobody,
                    _ => Pick::Unsure(Unsure::TooManyHidden),
                };
                for order in orders {
                    let mut candidates = order.map(|i| Candidate {
                        id: ranked[i].0,
                        distance: ranked[i].1,
                    });
                    let mut asked = 0;
                    let pick = nearest_visible(&mut candidates, budget, |c| {
                        asked += 1;
                        of[ranked.iter().position(|(id, _)| *id == c.id).unwrap()]
                    });
                    assert_eq!(pick, expected, "{of:?} with {budget} looks");
                    assert!(asked <= budget);
                }
            }
        }
    }

    #[test]
    fn a_crowd_past_the_cap_is_unsure_without_a_look() {
        let mut crowd = vec![
            Candidate {
                id: "x",
                distance: 1.0
            };
            MAX_CANDIDATES + 1
        ];
        let pick = nearest_visible(&mut crowd, MAX_LOOKS, |_| panic!("looked anyway"));
        assert_eq!(pick, Pick::Unsure(Unsure::TooMany));
        assert_eq!(nearest_visible(&mut [], 0, |_| Look::Clear), Pick::Nobody);
    }
}
