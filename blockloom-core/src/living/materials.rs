//! The living world owns the material field. Controls are ordinary integer
//! region fields. Blocks can inspect inventories, never overwrite them.

use super::checkpoint::{CargoChange, PendingCargo};
use super::id::Id;
use super::rules::{Problem, Tables};
use super::spec::{Datum, LivingSpec};
use super::state::{FORMAT, MATERIAL_FORMAT, MaterialState, Region, State, field_of};
use super::world::World;
use crate::matter::{Field, Stepper};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(super) fn problem(message: String) -> Problem {
    Problem {
        place: "materials".to_string(),
        message,
        warning: false,
    }
}

/// Resolve the authored keys once. Field aliases follow the living world's rules.
#[derive(Default, Clone)]
pub(super) struct Controls(Option<Box<Resolved>>);

#[derive(Clone)]
struct Resolved {
    stepper: Stepper,
    carried: Option<(usize, String, u32, u32)>,
    region: String,
    at: u32,
    names: BTreeMap<String, u32>,
    words: BTreeSet<u32>,
}

impl Controls {
    pub fn compile(spec: &LivingSpec, tables: &mut Tables) -> Result<Self, String> {
        let Some(field) = &spec.materials else {
            return Ok(Self::default());
        };
        if !field.checkpoint_plugin.is_empty()
            && (spec.saves != super::spec::SavePolicy::Asked
                || spec.clock.policy != super::spec::TimePolicy::Play
                || spec.clock.away)
        {
            return Err("Shared material saves need a common step: save only when asked, use Play time and turn off time away".into());
        }
        let stepper = Stepper::new(field)?;
        let id = Id::parse(&field.region)?;
        let found = spec
            .regions
            .iter()
            .find(|r| Id::parse(&r.id).as_ref() == Ok(&id));
        let Some((at, place)) = tables.regions.find(&id).zip(found) else {
            return Err(format!(
                "Unknown material region {id}: add it to the living world"
            ));
        };
        let mut values = BTreeMap::new();
        for (name, value) in &place.fields {
            if values.insert(Id::parse(name)?, value).is_some() {
                return Err(format!("Duplicate field {name} in {id}: define it once"));
            }
        }
        let mut controls = Resolved {
            carried: field
                .carried()
                .map(|(i, cell)| (i, cell.id.clone(), cell.capacity, field.grams_per_drop)),
            region: field.region.clone(),
            at,
            names: BTreeMap::new(),
            words: BTreeSet::new(),
            stepper,
        };
        for (_, key) in field.controls() {
            if controls.names.contains_key(key) {
                continue;
            }
            let word = Id::parse(key)?;
            if !matches!(values.get(&word), Some(Datum::Number(_))) {
                return Err(format!(
                    "Invalid control {key} in {id}: define it as a whole number"
                ));
            }
            let index = tables.words.add(&word);
            controls.names.insert(key.to_string(), index);
            controls.words.insert(index);
        }
        Ok(Self(Some(Box::new(controls))))
    }

    pub fn contains(&self, region: u32, field: u32) -> bool {
        self.0
            .as_ref()
            .is_some_and(|c| c.at == region && c.words.contains(&field))
    }

    pub fn read(&self, regions: &[Region], region: &str, key: &str) -> Option<i64> {
        let c = self.0.as_ref()?;
        if c.region != region {
            return None;
        }
        let word = c.names.get(key)?;
        match field_of(&regions.get(c.at as usize)?.fields, *word)? {
            Datum::Number(n) => Some(*n),
            Datum::Text(_) => None,
        }
    }
}

pub(super) fn format(spec: &LivingSpec) -> u32 {
    if spec
        .materials
        .as_ref()
        .is_some_and(|m| !m.checkpoint_plugin.is_empty())
    {
        super::state::PAIRED_FORMAT
    } else if spec.materials.is_some() {
        MATERIAL_FORMAT
    } else {
        FORMAT
    }
}

pub(super) fn start(spec: &LivingSpec) -> Result<Option<Arc<MaterialState>>, Vec<Problem>> {
    spec.materials
        .as_ref()
        .map(|spec| {
            Field::new(spec)
                .map(|field| Arc::new(MaterialState { field, cursor: 0 }))
                .map_err(|why| vec![problem(why)])
        })
        .transpose()
}

impl State {
    pub(super) fn cursor(&self) -> Option<u64> {
        self.materials.as_ref().map(|state| state.cursor)
    }

    pub(super) fn audit_materials(
        &self,
        spec: &LivingSpec,
        controls: &Controls,
    ) -> Result<(), String> {
        match (&self.materials, &spec.materials) {
            (None, None) => Ok(()),
            (Some(state), Some(field)) => {
                if self.tick < 0
                    || self.tick > self.clock
                    || self.clock > i64::MAX / 4
                    || self.done == u64::MAX
                    || self.last.0 != self.tick
                    || state.field.tick != self.tick as u64
                    || state.cursor < state.field.tick
                    || state.cursor > self.done
                {
                    return Err(
                        "Material and living clocks disagree: restore a complete save".into(),
                    );
                }
                for (region, key) in field.controls() {
                    if controls.read(&self.regions, region, key).is_none() {
                        return Err(format!(
                            "Missing control {key} in {region}: restore a complete save"
                        ));
                    }
                }
                state.field.validate(field)
            }
            _ => Err("Missing material rules or inventory: restore a complete save".into()),
        }
    }

    pub(super) fn accepted(&mut self) {
        self.done += 1;
        if let Some(state) = self.materials.as_mut() {
            Arc::make_mut(state).cursor += 1;
        }
    }

    /// All of tick N is settled. Sample its controls before any rule of N + 1.
    pub(super) fn advance_field(
        &mut self,
        controls: &mut Controls,
        sites: Option<u32>,
    ) -> Result<Option<Box<PendingCargo>>, String> {
        let state = Arc::make_mut(self.materials.as_mut().expect("material world"));
        let c = controls.0.as_mut().expect("material rules");
        let fields = &self.regions[c.at as usize].fields;
        let read = |region: &str, key: &str| {
            debug_assert_eq!(region, c.region);
            field_of(fields, c.names[key])
                .expect("controls checked on open and write")
                .number()
        };
        if let Some((i, owner, capacity, grams)) = &c.carried {
            let before = state.field.inventories()[*i].water;
            let mut trial = state.field.clone();
            c.stepper.observed(&mut trial, read, sites)?;
            let after = trial.inventories()[*i].water;
            if before != after {
                return Ok(Some(Box::new(PendingCargo {
                    change: CargoChange {
                        owner: owner.clone(),
                        tick: trial.tick,
                        site_mask: trial.site_mask(),
                        before,
                        after,
                        capacity: *capacity,
                        grams_per_unit: *grams,
                    },
                    trial,
                })));
            }
            state.field = trial;
        } else {
            c.stepper.observed(&mut state.field, read, sites)?;
        }
        self.publish_interval();
        Ok(None)
    }

    pub(super) fn publish_interval(&mut self) {
        self.tick += 1;
        self.last = (self.tick, 0);
        self.accepted();
    }
}

impl World {
    /// An accepted field is owned by this save, even when old rules are retained.
    pub fn check_materials(&self, spec: &LivingSpec) -> Result<(), String> {
        if spec
            .materials
            .as_ref()
            .is_some_and(|m| !m.checkpoint_plugin.is_empty())
            && spec.saves != super::spec::SavePolicy::Asked
        {
            return Err(
                "Shared material save cannot run automatically: save only when asked".into(),
            );
        }
        if self.spec.materials != spec.materials
            || (spec.materials.is_some() && self.spec.clock != spec.clock)
        {
            return Err("The material field or clock changed: restore the saved settings or start a new world".into());
        }
        Ok(())
    }

    /// If an interval was refused, world time waits here until it can advance.
    pub fn material_trouble(&self) -> &str {
        &self.material_trouble
    }

    pub fn materials(&self) -> Option<&Field> {
        self.s.materials.as_ref().map(|state| &state.field)
    }

    /// Only for a host driving actors in the same solve as a staged mass change.
    /// Ordinary reporters always use the accepted field.
    pub fn staged_drive(
        &self,
        change: &CargoChange,
        drive: &crate::matter::Binding,
    ) -> Option<i64> {
        if self.pending_cargo() != Some(change) {
            return None;
        }
        self.rules.controls.0.as_ref()?.stepper.read(
            self.pending_field()?,
            &drive.cell,
            &drive.property,
        )
    }

    pub fn material_value(&self, cell: &str, property: &str) -> Result<i64, String> {
        if property == "waiting"
            && self
                .spec
                .materials
                .as_ref()
                .is_some_and(|f| !cell.is_empty() && cell == f.carried_cell)
        {
            return Ok(i64::from(self.pending_cargo().is_some()));
        }
        let Some((field, plan)) = self.materials().zip(self.rules.controls.0.as_ref()) else {
            return Err("This world has no material field: add one in Living world".into());
        };
        plan.stepper.read(field, cell, property).ok_or_else(|| {
            format!("No {property} on @{cell}: check the material cell and property")
        })
    }
}
