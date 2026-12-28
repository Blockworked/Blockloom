//! Where a character last saw its target. One sighting per Brain: a place, a
//! tick and who it was, taken only from a look that got through. It never
//! follows the target, so what a hidden target does next can't change it.

/// Someone seen at a place on a tick.
#[derive(Debug, Clone, PartialEq)]
pub struct Sighting {
    /// Their actor id, for the inspector. Not a handle: they may be gone.
    pub who: String,
    pub at: [f32; 3],
    pub tick: u64,
}

/// How many fixed ticks a memory of `seconds` lasts at `rate` ticks a second.
pub fn lasts(seconds: f32, rate: f32) -> u64 {
    let ticks = (f64::from(seconds) * f64::from(rate)).ceil();
    if ticks.is_finite() && ticks > 0.0 {
        ticks.min(1e15) as u64
    } else {
        0
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Memory {
    sighting: Option<Sighting>,
}

impl Memory {
    /// Files a look that reached `who`, over whatever was remembered.
    pub fn saw(&mut self, who: &str, at: [f32; 3], tick: u64) {
        match &mut self.sighting {
            Some(seen) => {
                if seen.who != who {
                    who.clone_into(&mut seen.who);
                }
                seen.at = at;
                seen.tick = tick;
            }
            None => {
                self.sighting = Some(Sighting {
                    who: who.to_string(),
                    at,
                    tick,
                });
            }
        }
    }

    pub fn forget(&mut self) {
        self.sighting = None;
    }

    /// What is still remembered on `tick`, dropping it once it is `lasts`
    /// ticks old.
    pub fn recall(&mut self, tick: u64, lasts: u64) -> Option<&Sighting> {
        if self
            .sighting
            .as_ref()
            .is_some_and(|seen| tick.saturating_sub(seen.tick) >= lasts)
        {
            self.sighting = None;
        }
        self.sighting.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sighting_stands_still_until_its_time_is_up() {
        let mut memory = Memory::default();
        assert!(memory.recall(0, 20).is_none());
        memory.saw("a", [1.0, 0.0, 2.0], 10);
        for tick in 11..30 {
            assert_eq!(memory.recall(tick, 20).unwrap().at, [1.0, 0.0, 2.0]);
        }
        assert!(memory.recall(30, 20).is_none());
        // Gone for good, not only out of sight of a longer question.
        assert!(memory.recall(30, 1000).is_none());
    }

    #[test]
    fn a_new_sighting_replaces_the_old_and_zero_seconds_keeps_nothing() {
        let mut memory = Memory::default();
        memory.saw("a", [1.0; 3], 1);
        memory.saw("b", [2.0; 3], 5);
        let seen = memory.recall(6, 100).unwrap();
        assert_eq!((seen.who.as_str(), seen.at, seen.tick), ("b", [2.0; 3], 5));
        assert!(memory.recall(6, 0).is_none());
        assert_eq!(lasts(0.0, 60.0), 0);
        assert_eq!(lasts(-1.0, 60.0), 0);
        assert_eq!(lasts(f32::NAN, 60.0), 0);
        assert_eq!(lasts(0.5, 60.0), 30);
    }
}
