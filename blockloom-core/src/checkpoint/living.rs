//! A closed Living world. Two local shipments, one selected branch and no wall clock.

use crate::living::{
    Answer, LivingSpec, Providers, World,
    spec::{
        CommandSpec, Limits, RegionSpec, ResourceSpec, RouteSpec, RuleChanges, SavePolicy, StepSpec,
    },
    state::{Holder, Outcome},
};
use serde::{Deserialize, Serialize};

const LAST: u8 = 6;
const MAX_BYTES: usize = 16 * 1024;
const MAX_VISITS: usize = 2;
const INVALID: &str = "Invalid supply checkpoint: restore the complete matching room";

/// A complete Living save plus its checked presentation fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LivingRoom {
    tick: u8,
    stock: i64,
    saved: String,
}

impl LivingRoom {
    pub fn new() -> Result<Self, String> {
        Self::capture(&mut dispatch()?)
    }

    pub fn tick(&self) -> u8 {
        self.tick
    }

    pub fn pending_steps(&self) -> u8 {
        LAST.saturating_sub(self.tick)
    }

    pub fn stock(&self) -> i64 {
        self.stock
    }

    pub fn status(&self) -> String {
        let next = match self.tick {
            0..=2 => "Mill due at 3",
            3..=5 => "Farm due at 6",
            _ => "All delivered",
        };
        format!("Tick {}/6   Depot {}/5   {next}", self.tick, self.stock)
    }

    /// The fixed recipe has exactly seven possible cuts. Check all fields before
    /// opening any untrusted calendar, even fields outside the Living digest.
    pub fn validate(&self) -> Result<(), String> {
        if self.tick > LAST || self.saved.len() > MAX_BYTES {
            return Err(INVALID.into());
        }
        let mut expected = dispatch()?;
        for _ in 0..self.tick {
            step(&mut expected, MAX_VISITS)?;
        }
        if Self::capture(&mut expected)? != *self {
            return Err(INVALID.into());
        }
        Ok(())
    }

    pub fn can_retire(&self) -> Result<(), String> {
        self.validate()?;
        if self.tick < LAST {
            return Err(
                "Shipments are on the road: advance this branch through tick 6 first".into(),
            );
        }
        Ok(())
    }

    /// One explicit game action advances one tick. Opening, switching or
    /// examining a branch never grants elapsed time.
    pub fn advance(&mut self) -> Result<(), String> {
        self.advance_with_budget(MAX_VISITS)
    }

    fn advance_with_budget(&mut self, visits: usize) -> Result<(), String> {
        self.validate()?;
        if self.tick == LAST {
            return Err("All shipments arrived: choose a different action".into());
        }
        let saved = serde_json::from_str(&self.saved).map_err(|_| INVALID)?;
        let mut world = World::open(saved, &Providers::default())?;
        step(&mut world, visits)?;
        let candidate = Self::capture(&mut world)?;
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }

    fn capture(world: &mut World) -> Result<Self, String> {
        let tick = u8::try_from(world.tick()).map_err(|_| INVALID)?;
        let (stock, pending) = match tick {
            0..=2 => (0, 2),
            3..=5 => (2, 1),
            LAST => (5, 0),
            _ => return Err(INVALID.into()),
        };
        if !world.settled()
            || world.held() != 0
            || world.state().seen != 0
            || world.pending_cargo().is_some()
            || world.state().events.len() != pending
            || world.stock(Holder::Region(0), 0) != stock
        {
            return Err(INVALID.into());
        }
        world.audit()?;
        let saved = serde_json::to_string(&world.save()).map_err(|_| INVALID)?;
        if saved.len() > MAX_BYTES {
            return Err("Living checkpoint exceeds 16 KiB: use the bounded supply recipe".into());
        }
        Ok(Self { tick, stock, saved })
    }
}

fn step(world: &mut World, mut visits: usize) -> Result<(), String> {
    if !world.settled() || world.pass(1) != 1 {
        return Err("Living clock is behind: finish the previous tick".into());
    }
    // Count each poll, including stale pops and the final empty poll.
    world.run(|_| {
        let Some(left) = visits.checked_sub(1) else {
            return false;
        };
        visits = left;
        true
    });
    if !world.settled() {
        return Err("Living work limit reached: retry with the full turn budget".into());
    }
    Ok(())
}

fn dispatch() -> Result<World, String> {
    let mut spec = LivingSpec {
        enabled: true,
        changes: RuleChanges::Keep,
        saves: SavePolicy::Asked,
        resources: vec![ResourceSpec {
            id: "crates".into(),
            ..Default::default()
        }],
        regions: vec![RegionSpec {
            id: "depot".into(),
            ..Default::default()
        }],
        limits: Limits {
            pending: 4,
            receipts: 2,
            behind: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    let supplies = [("mill", 2, 3), ("farm", 3, 6)];
    for (source, count, ticks) in supplies {
        spec.regions.push(RegionSpec {
            id: source.into(),
            stock: [("crates".into(), count)].into(),
            ..Default::default()
        });
        spec.routes.push(RouteSpec {
            id: format!("{source}_road"),
            from: source.into(),
            to: "depot".into(),
            ticks,
            ..Default::default()
        });
    }
    let mut world = World::new(&spec, &Providers::default()).map_err(|_| INVALID)?;
    for (i, (source, count, _)) in supplies.into_iter().enumerate() {
        let answer = world.ask(CommandSpec {
            from: "dispatch".into(),
            number: i as u64 + 1,
            region: source.into(),
            steps: vec![StepSpec::Send {
                resource: "crates".into(),
                amount: count.to_string(),
                to: "depot".into(),
                with: String::new(),
                up_to: false,
            }],
            ..Default::default()
        });
        if !matches!(answer, Answer::Did(r) if r.outcome == (Outcome::Done { tick: 0 })) {
            return Err("Shipment refused: restore the matching supply recipe".into());
        }
    }
    Ok(world)
}

#[cfg(test)]
mod tests;
