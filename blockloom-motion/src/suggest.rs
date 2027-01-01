//! Which trial to do next: among some that could be recorded, the one where
//! recipes that all pass so far come out farthest apart.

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

/// Plays the recipes through the trials on the stage and picks the one that
/// tells every two of them apart best. None if none of them does.
pub fn best(
    asks: &[Ask],
    recipes: &[Recipe],
    follows: Follows,
    near: f64,
    stage: &mut dyn Stage,
) -> Result<Option<Ask>, String> {
    if recipes.len() < 2 || asks.is_empty() {
        return Ok(None);
    }
    let runs = stage.play(recipes)?;
    let gap = |n: usize| {
        let mut least = f64::MAX;
        for (i, a) in runs.iter().enumerate() {
            for b in &runs[i + 1..] {
                let (Some(a), Some(b)) = (a.get(n), b.get(n)) else {
                    return 0.0;
                };
                if a.trouble.is_some() || b.trouble.is_some() {
                    return 0.0;
                }
                let both = a.values.iter().zip(&b.values);
                let most = both
                    .map(|(a, b)| apart(follows, f64::from(*a), f64::from(*b)).abs())
                    .fold(0.0, f64::max);
                least = least.min(most / near);
            }
        }
        least
    };
    let all = asks.iter().enumerate().map(|(n, ask)| Ask {
        gap: gap(n),
        ..ask.clone()
    });
    Ok(all
        .filter(|a| a.gap.is_finite() && a.gap > 2.0)
        .reduce(|a, b| if b.gap > a.gap { b } else { a }))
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
            ..Ask::default()
        };
        let asks = [ask("plain"), ask("weight")];
        let recipes = [recipe(1.0), recipe(3.0)];
        let mut pick = |asks: &[Ask]| best(asks, &recipes, Follows::Turn, 2.0, &mut toy).unwrap();
        assert_eq!(pick(&asks).unwrap().what, "weight");
        assert_eq!(pick(&asks[..1]), None);
    }
}
