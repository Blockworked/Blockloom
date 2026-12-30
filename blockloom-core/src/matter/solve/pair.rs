//! Lossless two-store encoding for a fixed-rate pump and return.
use super::*;

/// One drop per interval. The receiver gets wet halfway to capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PumpPair {
    water: [u16; 2],
    filling: bool,
    topology: u64,
    changed: u64,
    first_wet: Option<u64>,
}

impl PumpPair {
    pub(crate) fn new(half: u8) -> Self {
        Self {
            water: [u16::from(half) * 2, 0],
            filling: false,
            topology: 0,
            changed: 0,
            first_wet: None,
        }
    }

    pub fn water(&self) -> [u16; 2] {
        self.water
    }

    pub fn topology(&self) -> u64 {
        self.topology
    }

    pub fn changed(&self) -> u64 {
        self.changed
    }

    pub fn first_wet(&self) -> Option<u64> {
        self.first_wet
    }

    /// A later checkpoint can skip inputs, but cannot undo an accepted edge.
    pub(crate) fn follows(
        self,
        mut prior: Self,
        mut at: u64,
        mut elapsed: u64,
        half: u8,
        mut effects: u64,
        fill: bool,
    ) -> bool {
        // The old pad position fixes the first step. No further direction change
        // means the sequence is known, including saturation after one tankful.
        for _ in 0..elapsed.min(2 * u64::from(half)) {
            match prior.step(at, half, fill) {
                Ok(None) => (),
                Ok(Some(_)) if effects > 0 => effects -= 1,
                _ => return false,
            }
            at += 1;
            elapsed -= 1;
            if self.topology != prior.topology {
                break;
            }
        }
        if elapsed == 0 || self.topology == prior.topology {
            return self == prior;
        }
        let Some(turns) = self.topology.checked_sub(prior.topology) else {
            return false;
        };
        if turns > elapsed
            || (self.filling != prior.filling) != (turns % 2 == 1)
            || u64::from(self.water[1].abs_diff(prior.water[1])) > elapsed
            || self.first_wet != prior.first_wet
                && (prior.first_wet.is_some() || self.first_wet.is_none_or(|t| t <= at))
        {
            return false;
        }
        let half = u16::from(half);
        let flipped = (self.water[1] >= half) != (prior.water[1] >= half);
        if self.changed == prior.changed {
            !flipped
        } else {
            self.changed > at && effects >= if flipped { 1 } else { 2 }
        }
    }

    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        for amount in self.water {
            out.extend(amount.to_le_bytes());
        }
        out.push(self.filling.into());
        out.extend(self.topology.to_le_bytes());
        out.extend(self.changed.to_le_bytes());
        out.extend(self.first_wet.unwrap_or(u64::MAX).to_le_bytes());
    }

    fn recipe(half: u8) -> FieldSpec {
        let capacity = u32::from(half) * 2;
        let pump = |from, to, valve: &str| Link {
            from,
            to,
            valve: valve.into(),
            pump: true,
            rate: 1,
            ..Default::default()
        };
        FieldSpec {
            region: "pair".into(),
            cells: vec![
                CellSpec {
                    id: "source".into(),
                    capacity,
                    water: capacity,
                    ..Default::default()
                },
                CellSpec {
                    id: "receiver".into(),
                    capacity,
                    wet_at: half.into(),
                    ..Default::default()
                },
            ],
            links: vec![pump(0, 1, "fill"), pump(1, 0, "drain")],
            ..Default::default()
        }
    }

    // The enclosing checkpoint owns the tick. Only the receiver can transition.
    fn expand(&self, tick: u64, half: u8, recipe: [u8; 32]) -> Field {
        let mut cells = self.water.map(|n| Inventory {
            water: n.into(),
            ..Default::default()
        });
        cells[1].changed = self.changed;
        cells[1].first_wet = self.first_wet;
        let mut events = vec![];
        if tick != 0 && self.changed == tick {
            let wet = self.water[1] >= u16::from(half);
            events.push(Transition {
                cell: 1,
                before: (!wet).into(),
                after: wet.into(),
            });
        }
        Field {
            recipe,
            tick,
            topology: self.topology,
            supplied: 0,
            removed: 0,
            sites: 0,
            cells: cells.into(),
            gates: vec![self.filling, tick > 0 && !self.filling],
            events,
        }
    }

    pub(crate) fn valid(&self, tick: u64, half: u8) -> bool {
        if half == 0 {
            return false;
        }
        if tick == 0 {
            return *self == Self::new(half);
        }
        let [supply, stored] = self.water;
        if self.topology == 0
            || self.filling && stored == 0
            || !self.filling && supply == 0
            || u64::from(stored) > tick
            || self.first_wet.is_none() != (self.changed == 0)
            || self.first_wet.is_some_and(|t| t < u64::from(half))
        {
            return false;
        }
        if self.changed == tick {
            let n = u16::from(half);
            if stored != if self.filling { n } else { n - 1 } {
                return false;
            }
        }
        let spec = Self::recipe(half);
        self.expand(tick, half, spec.identity())
            .validate(&spec)
            .is_ok()
    }

    pub(crate) fn step(&mut self, tick: u64, half: u8, fill: bool) -> Result<Option<bool>, String> {
        // Only the compiled plan is reusable. All history travels in the cut.
        use std::sync::OnceLock;
        static PLANS: [OnceLock<Result<Stepper, String>>; 90] = [const { OnceLock::new() }; 90];
        let plan = half
            .checked_sub(1)
            .and_then(|i| PLANS.get(i as usize))
            .ok_or("Invalid pump period: use 1 to 90 ticks")?;
        let mut plan = plan
            .get_or_init(|| Stepper::new(&Self::recipe(half)))
            .clone()?;
        let mut field = self.expand(tick, half, plan.recipe);
        plan.step(&mut field, |_, key| i64::from((key == "fill") == fill))?;
        let receiver = field.cells[1];
        self.water = [field.cells[0].water as u16, receiver.water as u16];
        self.topology = field.topology;
        self.changed = receiver.changed;
        self.first_wet = receiver.first_wet;
        self.filling = field.gates[0];
        Ok(field.events.first().map(|e| e.after == 1))
    }
}
