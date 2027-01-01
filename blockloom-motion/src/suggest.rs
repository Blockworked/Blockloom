//! Which trial to do next: among some that could be recorded, the shortest in
//! which recipes that all pass so far come apart for everybody to see.

use crate::example::{Load, Start};
use crate::hold::apart;
use crate::{Recipe, Stage, example::Follows};
use serde::{Deserialize, Serialize};

/// A trial somebody could record.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ask {
    /// How to do it, in words.
    pub what: String,
    pub start: Start,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load: Option<Load>,
    pub seconds: f64,
    /// How many times what still passes they come apart.
    pub gap: f64,
}

/// How many times what still passes two of them have to be apart before a
/// trial is said to tell them from each other.
const TELLS: f64 = 2.0;
/// What a weight to hang on it costs, in seconds more to record.
const TROUBLE: f64 = 1.0;

/// How far two runs come apart, in times what passes, and the step from which
/// on they have been far enough apart at least once.
fn between(a: &crate::Run, b: &crate::Run, follows: Follows, near: f64) -> (f64, Option<usize>) {
    let both = a.values.iter().zip(&b.values);
    let gaps = both.map(|(a, b)| apart(follows, f64::from(*a), f64::from(*b)).abs() / near);
    let (mut most, mut first) = (0.0f64, None);
    for (n, gap) in gaps.enumerate().filter(|(_, g)| g.is_finite()) {
        most = most.max(gap);
        if gap > TELLS && first.is_none() {
            first = Some(n);
        }
    }
    (most, first)
}

/// Plays the recipes through the trials on the stage and picks the least of
/// them that tells every two apart, cut to as long as it takes for that. None
/// if none of them does.
pub fn best(
    asks: &[Ask],
    recipes: &[Recipe],
    follows: Follows,
    (near, rate): (f64, f64),
    stage: &mut dyn Stage,
) -> Result<Option<Ask>, String> {
    if recipes.len() < 2 || asks.is_empty() {
        return Ok(None);
    }
    let runs = stage.play(recipes)?;
    let mut all = Vec::new();
    for (n, ask) in asks.iter().enumerate() {
        let (mut gap, mut steps) = (f64::MAX, Some(0));
        for (i, a) in runs.iter().enumerate() {
            for b in &runs[i + 1..] {
                let (Some(a), Some(b)) = (a.get(n), b.get(n)) else {
                    steps = None;
                    continue;
                };
                if a.trouble.is_some() || b.trouble.is_some() {
                    steps = None;
                    continue;
                }
                let (most, first) = between(a, b, follows, near);
                gap = gap.min(most);
                steps = steps.zip(first).map(|(a, b)| a.max(b));
            }
        }
        let Some(steps) = steps else { continue };
        // A little longer than it takes, in halves of a second.
        let least = ((steps as f64 / rate + 0.5) * 2.0).ceil() / 2.0;
        let seconds = least.max(1.0).min(ask.seconds);
        let load = ask.load.map_or(0.0, |_| TROUBLE);
        all.push((
            seconds + load,
            Ask {
                gap,
                seconds,
                ..ask.clone()
            },
        ));
    }
    let least = all.into_iter().min_by(|a, b| a.0.total_cmp(&b.0));
    Ok(least.map(|(_, ask)| ask))
}

/// What recipes that match alike do when something new happens to them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Probe {
    /// What happens to it, in words.
    pub what: String,
    /// How far they come apart, in units or degrees, and when.
    pub gap: f64,
    pub when: f64,
    /// By candidate: how far it goes at most, and the whole of it.
    pub ways: Vec<Way>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Way {
    pub id: String,
    pub most: f64,
    pub values: Vec<f32>,
}

/// Puts what some candidates did after the same push beside each other.
pub fn probe(
    what: &str,
    ids: &[String],
    runs: &[crate::Run],
    follows: Follows,
    rate: f64,
) -> Probe {
    let mut out = Probe {
        what: what.into(),
        ..Probe::default()
    };
    for (id, run) in ids.iter().zip(runs) {
        let first = run.values.first().copied().unwrap_or_default();
        let gone = run.values.iter().filter(|v| v.is_finite());
        out.ways.push(Way {
            id: id.clone(),
            most: gone
                .map(|v| f64::from((v - first).abs()))
                .fold(0.0, f64::max),
            values: run.values.clone(),
        });
        for other in &out.ways {
            for (n, (a, b)) in other.values.iter().zip(&run.values).enumerate() {
                let gap = apart(follows, f64::from(*a), f64::from(*b)).abs();
                if gap > out.gap {
                    (out.gap, out.when) = (gap, n as f64 / rate);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Quantity;
    use crate::toy::{self, Toy};

    #[test]
    fn a_known_weight_tells_heavy_from_light() {
        let job = toy::swing(&[], &[(12.0, 0.0), (20.0, 1.5)], 3.0);
        let mut toy = Toy::of(&job, &[]);
        let recipe = |m: f64| {
            Recipe::from([
                (Quantity::Mass, m),
                (Quantity::Stiffness, 3.0 * m),
                (Quantity::Damping, 0.1 * m),
            ])
        };
        let ask = |what: &str| Ask {
            what: what.into(),
            seconds: 3.0,
            load: (what == "weight").then_some(Load {
                mass: 1.5,
                at: [0.0; 3],
            }),
            ..Ask::default()
        };
        let asks = [ask("plain"), ask("weight")];
        let recipes = [recipe(1.0), recipe(3.0)];
        let mut pick =
            |asks: &[Ask]| best(asks, &recipes, Follows::Turn, (2.0, 60.0), &mut toy).unwrap();
        let least = pick(&asks).unwrap();
        assert!(least.what == "weight" && least.seconds < 3.0, "{least:?}");
        assert_eq!(pick(&asks[..1]), None);
    }
}
