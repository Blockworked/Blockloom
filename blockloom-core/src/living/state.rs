//! What the world is, in one place: regions, named entities, and everything
//! that is still going to happen. Every number here is exact, every list has
//! a fixed order and nothing refers to an actor, a frame or a file.

use super::id::Id;
use super::rules::Tables;
use super::spec::{CommandSpec, Datum, Phase};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

/// Goes up when a saved world is written differently.
pub const FORMAT: u32 = 1;

/// An older engine must refuse a coupled save before it can drop the ledger.
pub const MATERIAL_FORMAT: u32 = 2;
/// Whole snapshots with a required plugin participant, never a journal alone.
pub const PAIRED_FORMAT: u32 = 3;
/// Added to any of those by a world with creatures.
pub const CREATURE_FORMATS: u32 = 3;

/// Room nobody set a limit on. Far under what an i64 holds, so a few of them
/// still add up.
pub const NO_LIMIT: i64 = 1 << 60;

/// Who made an event: a region, or the game's commands.
pub const COMMANDS: u32 = u32::MAX;

/// An event's name for good: the region that made it and that region's own
/// count, so it doesn't depend on what the rest of the world was doing.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub struct EventId {
    pub from: u32,
    pub number: u64,
}

impl std::fmt::Display for EventId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.from == COMMANDS {
            write!(f, "command {}", self.number)
        } else {
            write!(f, "{}-{}", self.from, self.number)
        }
    }
}

/// When something happens. The whole world runs in this order and no other:
/// tick, then the round inside it, then phase, region, and who comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Key {
    pub tick: i64,
    /// 0 for what was due this tick already. What it sets off right away
    /// comes a round later, so nothing lands before its cause.
    pub round: u32,
    pub phase: Phase,
    pub region: u32,
    /// Timers, then random waits, then events.
    pub class: u8,
    pub from: u32,
    pub number: u64,
}

pub const TIMER: u8 = 0;
pub const RANDOM: u8 = 1;
pub const EVENT: u8 = 2;

/// Whose stock or field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Holder {
    Region(u32),
    Entity(u32),
}

/// A steady rule being worked out by its law: nothing is due until someone
/// looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Steady {
    /// The rule's index in [`Tables::rules`].
    pub rule: u32,
    /// Its place in the running order.
    pub place: u32,
    pub resource: u32,
    pub change: i64,
    pub every: i64,
    pub phase: Phase,
    /// The first firing not counted into the stock yet.
    pub next: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Region {
    /// By resource index.
    pub stock: Vec<i64>,
    pub room: Vec<i64>,
    /// By field index, in order.
    pub fields: Vec<(u32, Datum)>,
    /// Goes up with every change anyone could notice.
    pub revision: u64,
    /// How many events it has made.
    pub made: u64,
    pub steady: Vec<Steady>,
    /// Shipments at the gate, waiting for room.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gate: Vec<EventId>,
    /// The project no longer has it, but something here still matters.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
    /// Who is here, in order. Worked out from the entities.
    #[serde(skip)]
    pub here: Vec<u32>,
    /// How many of each kind are here.
    #[serde(skip)]
    pub kinds: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    In(u32),
    /// On the way, as the event that ends the trip.
    Road(EventId),
    /// Gone for good, and where it was.
    Gone(u32),
}

/// What somebody heard, which stays as it was when they heard it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Known {
    pub field: u32,
    pub of: Holder,
    pub value: Datum,
    pub tick: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub id: Id,
    pub name: String,
    pub kind: u32,
    pub home: u32,
    pub place: Place,
    /// Goes up each time it changes hands, even back to where it was, so
    /// work done for an earlier owner can't be mistaken for current.
    pub owner: u64,
    pub revision: u64,
    pub born: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub died: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stock: Vec<(u32, i64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<(u32, Datum)>,
    /// (other entity, relation) and how strong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relations: Vec<((u32, u32), i64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known: Vec<Known>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    pub life: VecDeque<Arc<Entry>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    pub from: u32,
    pub to: u32,
    pub ticks: i64,
    pub both_ways: bool,
    pub open: bool,
    /// Who got to the end and found it shut.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gate: Vec<EventId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
}

/// Goods, somebody, or both, between two regions. While it is on the way
/// this is the only place they are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trip {
    pub from: u32,
    pub to: u32,
    pub route: u32,
    pub who: Option<u32>,
    pub cargo: Option<(u32, i64)>,
    pub left: i64,
    pub arrives: i64,
    /// Turned around on the way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub back: bool,
    /// Got there and has to wait, or can't go on: what for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<Wait>,
    /// Stopped on the road, or was: `arrives` counts it in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Held>,
}

/// A stop on the road.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub since: i64,
    /// Nothing is until somebody lets them go.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// Ticks they had left to go when they stopped.
    pub rest: i64,
}

impl Trip {
    /// Ticks of road still ahead at `tick`.
    pub fn ahead(&self, tick: i64) -> i64 {
        match self.held {
            Some(held) if held.until.is_none_or(|until| tick < until) => held.rest,
            _ => (self.arrives - tick).max(0),
        }
    }

    /// Whether it stands still at `tick`, somewhere on the way.
    pub fn stopped(&self, tick: i64) -> bool {
        self.held
            .is_some_and(|held| held.until.is_none_or(|until| tick < until))
    }

    /// Lets it go on at `tick`, as if it had set out later by as long as it
    /// stood.
    pub(super) fn go_on(&mut self, tick: i64) {
        if self.stopped(tick) {
            self.arrives = tick + self.ahead(tick);
        }
        if let Some(held) = self.held.take() {
            self.left += tick.min(held.until.unwrap_or(tick)) - held.since;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wait {
    Route,
    Room,
    /// Held on the way there, until somebody lets it go.
    Held,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Trip(Trip),
    Signal {
        signal: u32,
        about: Option<u32>,
        amount: i64,
    },
    /// A stock crossed the line this rule watches, by [`Tables::rules`] index.
    Crossed {
        rule: u32,
    },
    /// Another go at a rule whose steps couldn't happen.
    Again {
        rule: u32,
        them: Option<u32>,
        amount: i64,
        /// Goes left after this one.
        left: u32,
    },
    Command(Box<CommandSpec>),
}

/// Something that is going to happen. It leaves the list in the same
/// transaction that does it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: EventId,
    pub key: Key,
    pub what: What,
    /// The event that set this off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<EventId>,
    /// How many rounds of setting each other off led here in one tick.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub depth: u16,
}

fn is_zero(n: &u16) -> bool {
    *n == 0
}

/// An every-so-often rule in one region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timer {
    pub rule: u32,
    pub place: u32,
    pub region: u32,
    pub next: i64,
    pub every: i64,
}

/// A random rule waiting in one region. `left` is used up by the rate as
/// ticks pass, so a rate that changes halfway keeps the odds right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub rule: u32,
    pub place: u32,
    pub region: u32,
    pub rate: i64,
    pub left: u64,
    pub since: i64,
    pub runs: u64,
}

/// What came of a command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Outcome {
    Done {
        tick: i64,
    },
    Refused {
        tick: i64,
        why: String,
    },
    /// Accepted, and will run when the world has caught up.
    Waiting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub event: EventId,
    /// What was asked, so the same number can't ask for something else.
    pub asked: String,
    pub outcome: Outcome,
}

/// One sender's receipts, newest kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sender {
    pub next: u64,
    /// Numbers up to here are too old to answer for, and never run.
    pub floor: u64,
    pub receipts: BTreeMap<u64, Receipt>,
}

/// Everything ever brought in and used up, so nothing can go missing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    pub start: Vec<i64>,
    pub made: Vec<i64>,
    pub used: Vec<i64>,
}

/// Why a rule last did nothing, and since when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    pub since: i64,
    pub last: i64,
    pub times: u64,
    pub why: super::tx::Refusal,
}

/// One line of history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub tick: i64,
    pub round: u32,
    pub region: u32,
    pub by: By,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub them: Option<u32>,
    /// The event it was, and what set that off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<EventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<EventId>,
    pub changes: Box<[Change]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    Rule(u32),
    Arrival,
    Command(String),
    World,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Stock {
        of: Holder,
        resource: u32,
        by: i64,
    },
    Left {
        who: Option<u32>,
        cargo: Option<(u32, i64)>,
        to: u32,
        arrives: i64,
        trip: EventId,
    },
    Arrived {
        who: Option<u32>,
        cargo: Option<(u32, i64)>,
        from: u32,
        back: bool,
        trip: EventId,
    },
    TurnedBack {
        trip: EventId,
        arrives: i64,
    },
    /// Stopped on the road, until a tick or for as long as it takes.
    Held {
        trip: EventId,
        until: Option<i64>,
    },
    LetGo {
        trip: EventId,
        arrives: i64,
    },
    Field {
        of: Holder,
        field: u32,
        value: Datum,
    },
    Signalled {
        signal: u32,
        to: u32,
        at: i64,
        event: EventId,
    },
    CalledOff {
        signal: u32,
        event: EventId,
    },
    /// A signal came for somebody who is gone.
    TooLate {
        signal: u32,
        who: u32,
    },
    /// A rule stopped trying again.
    GaveUp {
        why: Box<super::tx::Refusal>,
    },
    Route {
        route: u32,
        open: bool,
    },
    Spawned {
        who: u32,
    },
    Retired {
        who: u32,
        why: String,
    },
    Related {
        who: u32,
        to: u32,
        relation: u32,
        value: i64,
    },
    Learned {
        who: u32,
        field: u32,
        of: Holder,
        value: Datum,
    },
    Told {
        message: String,
    },
    Note {
        text: String,
    },
    /// Something about a creature's body.
    Body {
        who: u32,
        what: Bodily,
    },
}

/// What happened to a creature's body. Parts go by their paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bodily {
    Born {
        parents: Vec<u32>,
    },
    Grew {
        parts: Vec<String>,
        again: bool,
    },
    Mended {
        parts: Vec<String>,
    },
    Hurt {
        part: String,
        amount: i64,
    },
    Lost {
        parts: Vec<String>,
    },
    /// What fell off it was taken up.
    Salvaged {
        what: String,
    },
    Remodelled {
        version: u32,
    },
    /// Physics wouldn't have a part.
    Balked {
        part: String,
        why: String,
    },
}

/// A turning point for the whole world.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Epoch {
    pub tick: i64,
    pub what: Turn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turn {
    /// The project's rules changed. What happened before stays as it was.
    NewRules { from: String, to: String },
    /// Time went by with the game closed, `dropped` of it past the limit.
    Away { ticks: i64, dropped: i64 },
}

/// Something the running game should hear about. Information only: hearing
/// it twice or never changes nothing here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub number: u64,
    pub tick: i64,
    pub region: u32,
    pub message: String,
    pub them: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Slot {
    pub gen_: u32,
    pub event: Option<Event>,
}

/// Every waiting event, by a slot number the calendar can hold.
#[derive(Debug, Clone, Default)]
pub struct Events {
    pub(super) slots: Vec<Slot>,
    free: Vec<u32>,
    count: usize,
    trips: FxHashMap<EventId, u32>,
    /// Waiting signals by region and name. A city can have thousands of one.
    signals: FxHashMap<(u32, u32), BTreeMap<EventId, u32>>,
}

impl Events {
    /// The events alone, for writing down. [`Events::filed`] makes it work
    /// again.
    pub(super) fn bare(&self) -> Self {
        Self {
            slots: self
                .slots
                .iter()
                .filter(|slot| slot.event.is_some())
                .cloned()
                .collect(),
            count: self.count,
            ..Default::default()
        }
    }

    pub(super) fn filed(self) -> Self {
        let mut events = Self::default();
        for event in self.slots.into_iter().filter_map(|slot| slot.event) {
            events.add(event);
        }
        events
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = &Event> {
        self.slots.iter().filter_map(|slot| slot.event.as_ref())
    }

    pub fn trip(&self, id: EventId) -> Option<(&Event, &Trip)> {
        let event = self.slots[*self.trips.get(&id)? as usize].event.as_ref()?;
        match &event.what {
            What::Trip(trip) => Some((event, trip)),
            _ => None,
        }
    }

    pub(super) fn slot_of_trip(&self, id: EventId) -> Option<u32> {
        self.trips.get(&id).copied()
    }

    /// Waiting signals by this name in a region, oldest first.
    pub(super) fn signals(&self, region: u32, signal: u32) -> Vec<u32> {
        let waiting = self.signals.get(&(region, signal));
        waiting
            .map(|list| list.values().copied().collect())
            .unwrap_or_default()
    }

    pub(super) fn add(&mut self, event: Event) -> (u32, u32) {
        let slot = match self.free.pop() {
            Some(slot) => slot,
            None => {
                self.slots.push(Slot::default());
                (self.slots.len() - 1) as u32
            }
        };
        self.put(slot, event);
        (slot, self.slots[slot as usize].gen_)
    }

    /// Fills a slot that was just emptied, for undoing.
    pub(super) fn put(&mut self, slot: u32, event: Event) {
        match &event.what {
            What::Trip(_) => {
                self.trips.insert(event.id, slot);
            }
            What::Signal { signal, .. } => {
                self.signals
                    .entry((event.key.region, *signal))
                    .or_default()
                    .insert(event.id, slot);
            }
            _ => {}
        }
        self.count += 1;
        self.slots[slot as usize].event = Some(event);
    }

    /// Empties a slot without letting anything else have it yet.
    pub(super) fn take(&mut self, slot: u32) -> Option<Event> {
        let event = self.slots[slot as usize].event.take()?;
        self.count -= 1;
        match &event.what {
            What::Trip(_) => {
                self.trips.remove(&event.id);
            }
            What::Signal { signal, .. } => {
                let key = (event.key.region, *signal);
                if let Some(list) = self.signals.get_mut(&key) {
                    list.remove(&event.id);
                    if list.is_empty() {
                        self.signals.remove(&key);
                    }
                }
            }
            _ => {}
        }
        Some(event)
    }

    /// Hands an emptied slot back. Anything still pointing at it is stale.
    pub(super) fn release(&mut self, slot: u32) {
        self.slots[slot as usize].gen_ = self.slots[slot as usize].gen_.wrapping_add(1);
        self.free.push(slot);
    }

    pub(super) fn get(&self, slot: u32, gen_: u32) -> Option<&Event> {
        let slot = self.slots.get(slot as usize)?;
        (slot.gen_ == gen_).then_some(slot.event.as_ref()).flatten()
    }

    pub(super) fn at(&self, slot: u32) -> Option<&Event> {
        self.slots.get(slot as usize)?.event.as_ref()
    }

    pub(super) fn at_mut(&mut self, slot: u32) -> Option<&mut Event> {
        self.slots.get_mut(slot as usize)?.event.as_mut()
    }

    pub(super) fn slots(&self) -> impl Iterator<Item = (u32, u32, &Event)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| Some((i as u32, slot.gen_, slot.event.as_ref()?)))
    }

    /// Bytes the waiting events and their lists take, roughly.
    pub fn bytes(&self) -> usize {
        self.slots.capacity() * size_of::<Slot>()
            + self.free.capacity() * 4
            + self.trips.capacity() * (size_of::<EventId>() + 8)
            + self
                .signals
                .values()
                .map(|list| list.len() * size_of::<(EventId, u32)>() * 3 / 2 + 40)
                .sum::<usize>()
    }
}

impl Serialize for Events {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut events: Vec<&Event> = self.iter().collect();
        events.sort_unstable_by_key(|event| event.id);
        events.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Events {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut events = Self::default();
        for event in Vec::<Event>::deserialize(d)? {
            events.add(event);
        }
        Ok(events)
    }
}

/// The ledger and the exact cut through the world's ordered events.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MaterialState {
    pub field: crate::matter::Field,
    /// Includes commands and discrete events, excludes lazily evaluated laws.
    pub cursor: u64,
}

/// The whole world, as saved.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    pub format: u32,
    pub dice: u32,
    pub seed: u64,
    /// The rules it has been running, as [`super::rules::Compiled::digest`].
    pub rules: String,
    pub tables: Tables,
    /// Everything up to and including this tick has happened.
    pub tick: i64,
    /// The tick and round of the last thing that happened.
    pub last: (i64, u32),
    /// The tick the clock says it is. Past `tick` the world is behind.
    pub clock: i64,
    pub regions: Vec<Region>,
    pub routes: Vec<Route>,
    /// Shared with a copy being written to disk until one of them changes.
    pub entities: Vec<Arc<Entity>>,
    pub events: Events,
    pub timers: Vec<Timer>,
    pub waiting: Vec<Waiting>,
    /// Commands accepted, ever.
    pub commands: u64,
    pub senders: BTreeMap<String, Sender>,
    pub once: BTreeMap<String, Receipt>,
    pub ledger: Ledger,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub materials: Option<Arc<MaterialState>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creatures: Option<Arc<crate::creature::state::Creatures>>,
    pub history: Vec<Arc<VecDeque<Arc<Entry>>>>,
    /// Entries each region let go of to stay in its limit.
    pub forgotten: Vec<u64>,
    #[serde(with = "refused_list")]
    pub refused: BTreeMap<(u32, u32), Refused>,
    pub notices: VecDeque<Notice>,
    pub noticed: u64,
    pub epochs: Vec<Epoch>,
    /// Events done, ever.
    pub done: u64,
    /// The clock on the wall when it was last written down, in seconds, for
    /// time spent away. Nothing in the world can read it.
    #[serde(default)]
    pub seen: i64,
    #[serde(skip)]
    pub by_id: FxHashMap<Id, u32>,
}

/// Pairs can't be JSON keys.
mod refused_list {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        map: &BTreeMap<(u32, u32), Refused>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        s.collect_seq(map.iter())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<BTreeMap<(u32, u32), Refused>, D::Error> {
        Ok(Vec::<((u32, u32), Refused)>::deserialize(d)?
            .into_iter()
            .collect())
    }
}

/// The amount in an entity's short list.
pub fn held(stock: &[(u32, i64)], resource: u32) -> i64 {
    match stock.binary_search_by_key(&resource, |(r, _)| *r) {
        Ok(at) => stock[at].1,
        Err(_) => 0,
    }
}

pub(super) fn put_held(stock: &mut Vec<(u32, i64)>, resource: u32, amount: i64) {
    match stock.binary_search_by_key(&resource, |(r, _)| *r) {
        Ok(at) if amount == 0 => {
            stock.remove(at);
        }
        Ok(at) => stock[at].1 = amount,
        Err(_) if amount == 0 => {}
        Err(at) => stock.insert(at, (resource, amount)),
    }
}

pub fn field_of(fields: &[(u32, Datum)], field: u32) -> Option<&Datum> {
    fields
        .binary_search_by_key(&field, |(f, _)| *f)
        .ok()
        .map(|at| &fields[at].1)
}

pub(super) fn put_field(
    fields: &mut Vec<(u32, Datum)>,
    field: u32,
    value: Option<Datum>,
) -> Option<Datum> {
    match (fields.binary_search_by_key(&field, |(f, _)| *f), value) {
        (Ok(at), Some(value)) => Some(std::mem::replace(&mut fields[at].1, value)),
        (Ok(at), None) => Some(fields.remove(at).1),
        (Err(at), Some(value)) => {
            fields.insert(at, (field, value));
            None
        }
        (Err(_), None) => None,
    }
}

impl State {
    /// It is saved together with a plugin's own state, or not at all.
    pub(super) fn is_paired(&self) -> bool {
        self.format == PAIRED_FORMAT || self.format == PAIRED_FORMAT + CREATURE_FORMATS
    }

    /// What keeps a trip that got there from going in, as things stand. Its
    /// own goods always fit back where they came from.
    pub(super) fn held_up(&self, trip: &Trip) -> Option<Wait> {
        if !self.routes[trip.route as usize].open {
            return Some(Wait::Route);
        }
        let (resource, amount) = trip.cargo?;
        let to = &self.regions[trip.to as usize];
        let room = to.room[resource as usize] - to.stock[resource as usize];
        (!trip.back && room < amount).then_some(Wait::Room)
    }

    /// An entity, to change it.
    pub(super) fn change(&mut self, who: u32) -> &mut Entity {
        Arc::make_mut(&mut self.entities[who as usize])
    }

    pub fn entity(&self, id: &Id) -> Option<u32> {
        self.by_id.get(id).copied()
    }

    pub fn region(&self, id: &Id) -> Option<u32> {
        self.tables.regions.find(id)
    }

    /// Rebuilds what isn't saved.
    pub(super) fn index(&mut self) {
        self.by_id = self
            .entities
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.clone(), i as u32))
            .collect();
        for region in &mut self.regions {
            region.here.clear();
            region.kinds = vec![0; self.tables.kinds.len()];
        }
        for (i, entity) in self.entities.iter().enumerate() {
            if let Place::In(region) = entity.place {
                let region = &mut self.regions[region as usize];
                region.here.push(i as u32);
                region.kinds[entity.kind as usize] += 1;
            }
        }
    }

    /// Checks a loaded world refers only to things it has.
    pub(super) fn check(&self) -> Result<(), String> {
        let regions = self.regions.len() as u32;
        let entities = self.entities.len() as u32;
        let resources = self.tables.resources.len();
        let broken = |what: &str| Err(format!("the saved world is damaged: {what}"));
        if self.regions.len() != self.tables.regions.len()
            || self.routes.len() != self.tables.routes.len()
            || self.history.len() != self.regions.len()
            || self.forgotten.len() != self.regions.len()
        {
            return broken("its lists don't line up");
        }
        for region in &self.regions {
            if region.stock.len() != resources
                || region.room.len() != resources
                || region.stock.iter().any(|n| *n < 0)
            {
                return broken("a region's stock doesn't add up");
            }
        }
        if self
            .routes
            .iter()
            .any(|r| r.from >= regions || r.to >= regions || r.ticks < 1)
        {
            return broken("a route goes nowhere");
        }
        for entity in &self.entities {
            if entity.kind as usize >= self.tables.kinds.len() || entity.home >= regions {
                return broken("an entity has no kind or home");
            }
            match entity.place {
                Place::In(region) | Place::Gone(region) if region >= regions => {
                    return broken("an entity is nowhere");
                }
                Place::Road(trip) if self.events.trip(trip).is_none() => {
                    return broken("an entity is on a trip nobody is making");
                }
                _ => {}
            }
        }
        for event in self.events.iter() {
            if event.key.region >= regions || event.key.tick < 0 {
                return broken("an event has no place");
            }
            if let What::Trip(trip) = &event.what
                && (trip.from >= regions
                    || trip.to >= regions
                    || trip.route as usize >= self.routes.len()
                    || trip.who.is_some_and(|who| who >= entities)
                    || trip
                        .cargo
                        .is_some_and(|(r, n)| r as usize >= resources || n < 0))
            {
                return broken("a trip leads nowhere");
            }
        }
        if self.ledger.start.len() != resources
            || self.ledger.made.len() != resources
            || self.ledger.used.len() != resources
        {
            return broken("its ledger doesn't line up");
        }
        Ok(())
    }

    /// Counts everything held anywhere and holds it to what came in and what
    /// was used. Independent of how any rule keeps its books.
    pub fn audit(&self) -> Result<(), String> {
        for resource in 0..self.tables.resources.len() {
            let name = self.tables.resources.get(resource as u32);
            let held: i128 = self
                .regions
                .iter()
                .map(|r| i128::from(r.stock[resource]))
                .chain(
                    self.entities
                        .iter()
                        .map(|e| i128::from(held(&e.stock, resource as u32))),
                )
                .chain(self.events.iter().map(|event| match &event.what {
                    What::Trip(Trip {
                        cargo: Some((r, n)),
                        ..
                    }) if *r as usize == resource => i128::from(*n),
                    _ => 0,
                }))
                .chain(self.creatures.iter().map(|c| c.held(resource as u32)))
                .sum();
            let due = i128::from(self.ledger.start[resource])
                + i128::from(self.ledger.made[resource])
                - i128::from(self.ledger.used[resource]);
            if held != due {
                return Err(format!(
                    "{held} {name} exist and the books say {due}: this is a bug in the engine"
                ));
            }
        }
        Ok(())
    }
}
