//! A child's genes. Every draw is keyed by who is born, in which event, and
//! by the gene's own name, so adding a gene, or somebody else being born in
//! between, never changes what any other gene comes to.

use super::recipe::Recipe;
use crate::living::id::stable_hash;
use crate::living::rng::Dice;

/// Goes up when any function here answers differently.
pub const VERSION: u32 = 1;

const FROM: u64 = 0x6672_6f6d;
const CHANGE: u64 = 0x6368_616e;
const PICK: u64 = 0x7069_636b;

/// What one birth's draws are keyed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Birth {
    pub seed: u64,
    /// The event it happens in: who starts it and its number there.
    pub event: (u64, u64),
    pub parent: u64,
    /// Which of that parent's young this is.
    pub nth: u64,
}

impl Birth {
    fn dice(&self, what: u64, gene: &str) -> Dice {
        Dice::new(
            self.seed,
            &[
                u64::from(VERSION),
                self.event.0,
                self.event.1,
                self.parent,
                self.nth,
                what,
                stable_hash(gene),
            ],
        )
    }

    /// One of so many, for picking the other parent.
    pub fn one_of(&self, many: usize) -> usize {
        self.dice(PICK, "").below(many.max(1) as u64) as usize
    }
}

/// Moves a gene by up to its step, and keeps it in its range.
pub fn nudge(recipe: &Recipe, at: usize, value: i64, dice: &mut Dice) -> i64 {
    let gene = &recipe.genes[at];
    if gene.locked || gene.step <= 0 || gene.least >= gene.most {
        return value;
    }
    let step = gene.step.min(gene.most - gene.least);
    let by = dice.below(2 * step as u64) as i64 - step;
    // 0 isn't a change.
    let by = if by >= 0 { by + 1 } else { by };
    (value + by).clamp(gene.least, gene.most)
}

/// A child of one or two. Each gene comes from one parent, whole, and now
/// and then changes a little.
pub fn child(recipe: &Recipe, birth: &Birth, first: &[i64], second: Option<&[i64]>) -> Vec<i64> {
    recipe
        .genes
        .iter()
        .enumerate()
        .map(|(at, gene)| {
            let from = match second {
                Some(second) if birth.dice(FROM, &gene.id).below(2) == 1 => second,
                _ => first,
            };
            let value = from.get(at).copied().unwrap_or(gene.value);
            let value = value.clamp(gene.least, gene.most);
            let mut dice = birth.dice(CHANGE, &gene.id);
            if dice.chance(i64::from(recipe.breeding.change), 1000) {
                nudge(recipe, at, value, &mut dice)
            } else {
                value
            }
        })
        .collect()
}

/// The genes of one recipe as somebody born under another has them: by name,
/// kept in range, and as the new one says where the old has none.
pub fn carried(old: &Recipe, genes: &[i64], new: &Recipe) -> Vec<i64> {
    new.genes
        .iter()
        .map(|gene| {
            old.gene(&gene.id)
                .and_then(|at| genes.get(at))
                .map_or(gene.value, |v| (*v).clamp(gene.least, gene.most))
        })
        .collect()
}
