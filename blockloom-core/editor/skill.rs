//! Finite editor-only choices. Both hosts lower these to ordinary blocks.
use serde::{Deserialize, Serialize};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Choice {
    Left,
    Right,
    Wait,
}

impl Choice {
    pub fn key(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Wait => "wait",
        }
    }
}

/// Each example is one independently completed native attempt.
pub fn fit<const N: usize>(
    examples: impl IntoIterator<Item = (Option<usize>, Choice, bool)>,
    fallback: Choice,
) -> [Choice; N] {
    let mut wins = [[0usize; 2]; N];
    for (row, choice, success) in examples {
        if let Some(i) = row
            && i < N
            && success
            && choice != Choice::Wait
        {
            wins[i][usize::from(choice == Choice::Right)] += 1;
        }
    }
    wins.map(|[a, b]| match a.cmp(&b) {
        std::cmp::Ordering::Greater => Choice::Left,
        std::cmp::Ordering::Less => Choice::Right,
        _ => fallback,
    })
}

pub fn veto<const N: usize>(
    rows: impl IntoIterator<Item = ([bool; N], bool)>,
) -> Option<&'static str> {
    let mut gains = [0usize; N];
    for (controls, won) in rows {
        for (i, control) in controls.into_iter().enumerate() {
            if control && !won {
                return Some("A control succeeded where Fit failed. Keep authored behavior.");
            }
            gains[i] += usize::from(won && !control);
        }
    }
    gains
        .contains(&0)
        .then_some("No gain over the best cheap control. Keep authored behavior.")
}
