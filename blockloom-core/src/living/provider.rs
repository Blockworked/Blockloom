//! Background rules written in Rust by an engine plugin, for what steps and
//! formulas can't say. A provider says up front what it touches, runs inside
//! the same all-or-nothing transaction as any rule, and is refused the moment
//! it reaches past what it said.

use super::id::Id;
use super::spec::Datum;
use super::tx::{Refusal, Tx};
use std::collections::BTreeMap;
use std::sync::Arc;

pub trait Provider: Send + Sync {
    /// The name rules pick it by: `tides:pull`.
    fn id(&self) -> &str;

    /// Goes up when the same event would come out differently, so a saved
    /// world knows its rules changed.
    fn version(&self) -> u32;

    /// Checks the settings and names everything `run` may touch.
    fn declare(&self, settings: &serde_json::Value, touches: &mut Declared) -> Result<(), String>;

    /// Handles one event. It has to come out the same every time from the
    /// same world: no clocks, no global state, dice only from `call`.
    fn run(&self, settings: &serde_json::Value, call: &mut Call) -> Result<(), Refusal>;
}

/// The providers this build of the engine has, by id.
#[derive(Clone, Default)]
pub struct Providers(BTreeMap<String, Arc<dyn Provider>>);

impl Providers {
    pub fn add(&mut self, provider: impl Provider + 'static) {
        self.0.insert(provider.id().to_string(), Arc::new(provider));
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn Provider>> {
        self.0.get(id.trim()).cloned()
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
}

/// How a declaration looks names up in the world being compiled.
pub(super) trait Lookup {
    fn reads(&mut self, resource: &str) -> Result<(), String>;
    fn writes(&mut self, resource: &str) -> Result<(), String>;
    fn reaches(&mut self, region: &str) -> Result<(), String>;
    fn dice(&mut self);
}

/// Collects what a provider touches.
pub struct Declared<'a>(&'a mut dyn Lookup);

impl<'a> Declared<'a> {
    pub(super) fn new(lookup: &'a mut dyn Lookup) -> Self {
        Self(lookup)
    }

    pub fn reads(&mut self, resource: &str) -> Result<&mut Self, String> {
        self.0.reads(resource)?;
        Ok(self)
    }

    /// Changing a resource counts as reading it too.
    pub fn writes(&mut self, resource: &str) -> Result<&mut Self, String> {
        self.0.writes(resource)?;
        self.0.reads(resource)?;
        Ok(self)
    }

    /// Another region it looks at or sends to.
    pub fn reaches(&mut self, region: &str) -> Result<&mut Self, String> {
        self.0.reaches(region)?;
        Ok(self)
    }

    pub fn dice(&mut self) -> &mut Self {
        self.0.dice();
        self
    }
}

/// One event, as a provider sees it.
pub struct Call<'a, 'w> {
    pub(super) tx: &'a mut Tx<'w>,
}

impl Call<'_, '_> {
    pub fn tick(&self) -> i64 {
        self.tx.tick()
    }

    /// The region it runs in, by id.
    pub fn region(&self) -> Id {
        self.tx.region_id()
    }

    /// Who the event is about, by id.
    pub fn them(&self) -> Option<Id> {
        self.tx.them_id()
    }

    /// What the event carried.
    pub fn amount(&self) -> i64 {
        self.tx.amount()
    }

    /// `of` is `here`, `them`, a region it declared, or an entity.
    pub fn stock(&mut self, resource: &str, of: &str) -> Result<i64, Refusal> {
        self.tx.named_stock(resource, of)
    }

    pub fn field(&mut self, field: &str, of: &str) -> Result<Datum, Refusal> {
        self.tx.named_field(field, of)
    }

    pub fn make(&mut self, resource: &str, amount: i64, to: &str) -> Result<i64, Refusal> {
        self.tx.named_make(resource, amount, to)
    }

    pub fn take(&mut self, resource: &str, amount: i64, from: &str) -> Result<(), Refusal> {
        self.tx.named_use(resource, amount, from)
    }

    pub fn send(&mut self, resource: &str, amount: i64, to: &str) -> Result<(), Refusal> {
        self.tx.named_send(resource, amount, to)
    }

    pub fn set(&mut self, field: &str, of: &str, value: Datum) -> Result<(), Refusal> {
        self.tx.named_set(field, of, value)
    }

    pub fn signal(&mut self, signal: &str, after: i64, amount: i64) -> Result<(), Refusal> {
        self.tx.named_signal(signal, after, amount)
    }

    pub fn note(&mut self, text: &str) {
        self.tx.note(text);
    }

    /// 0 to `sides - 1`, the same for this event every time.
    pub fn roll(&mut self, sides: u64) -> Result<u64, Refusal> {
        self.tx.named_roll(sides)
    }

    /// Calls the whole thing off, saying why.
    pub fn refuse(&self, why: impl Into<String>) -> Refusal {
        Refusal::Said(why.into())
    }
}
