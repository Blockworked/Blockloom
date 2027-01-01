//! One firing of one rule, or one command. Its steps change the world as
//! they go and keep what was there before, so either all of them stand or
//! none of them ever happened.

use super::expr::{self, Expr, MathFault};
use super::id::Id;
use super::rng::Dice;
use super::rules::{Carrier, Compiled, Footprint, Formula, Step, Whom, Written};
use super::spec::{Datum, Limits, Phase};
use super::state::*;
use serde::{Deserialize, Serialize};
use std::fmt::Write;
use std::sync::Arc;

mod creatures;

pub(super) use creatures::role_field;

/// How many rounds in one tick may set each other off.
pub const DEEPEST: u16 = 64;
/// The most separate tries one `successes` makes.
const MOST_TRIES: i64 = 1_000_000;

/// Why a firing did nothing. The world is as it was before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    Short {
        of: Holder,
        resource: u32,
        has: i64,
        needs: i64,
    },
    NoRoom {
        region: u32,
        resource: u32,
    },
    Nothing {
        resource: u32,
    },
    NoRoute {
        from: u32,
        to: u32,
    },
    Shut {
        route: u32,
    },
    NobodyHere {
        kind: u32,
    },
    Elsewhere {
        who: u32,
    },
    Travelling {
        who: u32,
    },
    NotTravelling {
        who: u32,
    },
    Gone {
        who: u32,
    },
    Unknown {
        who: Id,
    },
    Taken {
        id: Id,
    },
    AlreadyThere {
        who: u32,
    },
    Stale,
    /// A formula or a loop went wrong: the rule needs fixing.
    TooBig,
    DivideByZero,
    Negative,
    Loop,
    TooMany,
    Undeclared {
        what: String,
    },
    Said(String),
}

impl Refusal {
    /// Whether the rule itself is at fault, rather than the world saying no.
    pub fn is_fault(&self) -> bool {
        matches!(
            self,
            Refusal::TooBig
                | Refusal::DivideByZero
                | Refusal::Negative
                | Refusal::Loop
                | Refusal::TooMany
                | Refusal::Undeclared { .. }
        )
    }

    pub fn explain(&self, s: &State) -> String {
        let region = |r: &u32| s.tables.regions.get(*r).readable();
        let who = |e: &u32| s.entities[*e as usize].name.clone();
        let resource = |r: &u32| s.tables.resources.get(*r).lower();
        match self {
            Refusal::Short {
                of,
                resource: r,
                has,
                needs,
            } => {
                let holder = match of {
                    Holder::Region(at) => region(at),
                    Holder::Entity(e) => who(e),
                };
                format!("{holder} has {has} {} and it takes {needs}", resource(r))
            }
            Refusal::NoRoom {
                region: at,
                resource: r,
            } => format!("{} has no room for more {}", region(at), resource(r)),
            Refusal::Nothing { resource: r } => format!("There is no {} to send", resource(r)),
            Refusal::NoRoute { from, to } => format!(
                "No route goes from {} to {}: add one",
                region(from),
                region(to)
            ),
            Refusal::Shut { route } => {
                format!(
                    "The route {} is closed",
                    s.tables.routes.get(*route).readable()
                )
            }
            Refusal::NobodyHere { kind } => {
                format!(
                    "No {} is here to take it",
                    s.tables.kinds.get(*kind).lower()
                )
            }
            Refusal::Elsewhere { who: e } => format!("{} is somewhere else", who(e)),
            Refusal::Travelling { who: e } => format!("{} is on the road", who(e)),
            Refusal::NotTravelling { who: e } => format!("{} isn't travelling", who(e)),
            Refusal::Gone { who: e } => format!("{} is gone", who(e)),
            Refusal::Unknown { who } => format!("Nobody is called \"{who}\""),
            Refusal::Taken { id } => format!("Somebody is called \"{id}\" already"),
            Refusal::AlreadyThere { who: e } => format!("{} is there already", who(e)),
            Refusal::Stale => {
                "The world moved on since this was asked: look again and ask again".to_string()
            }
            Refusal::TooBig => MathFault::TooBig.to_string(),
            Refusal::DivideByZero => MathFault::DivideByZero.to_string(),
            Refusal::Negative => {
                "An amount came out less than nothing: use max(0, ...)".to_string()
            }
            Refusal::Loop => format!(
                "Rules set each other off {DEEPEST} times in one tick: make one of the signals wait"
            ),
            Refusal::TooMany => {
                "Too many events are waiting: send fewer, or raise the world's limit".to_string()
            }
            Refusal::Undeclared { what } => {
                format!("Its provider reached for {what} without declaring it: fix the plugin")
            }
            Refusal::Said(why) => why.clone(),
        }
    }
}

impl From<MathFault> for Refusal {
    fn from(fault: MathFault) -> Self {
        match fault {
            MathFault::TooBig => Refusal::TooBig,
            MathFault::DivideByZero => Refusal::DivideByZero,
        }
    }
}

enum Undo {
    Stock(Holder, u32, i64),
    Field(Holder, u32, Option<Datum>),
    /// How much, not what the books said before: steady rules may have been
    /// counted in since, and that stands.
    Made(u32, i64),
    Used(u32, i64),
    Added(u32),
    Taken(u32, Box<Event>),
    Trip(u32, Key, Trip),
    Counter(u32, u64),
    Place(u32, Place, u64),
    Spawned,
    Died(u32),
    Relation(u32, (u32, u32), Option<i64>),
    Known(u32, Vec<Known>),
    Route(u32, bool),
    Creatures(creatures::Undone),
}

/// Buffers one transaction fills, kept between them so a busy world doesn't
/// allocate for each.
#[derive(Default)]
pub(super) struct Scratch {
    undo: Vec<Undo>,
    pub changes: Vec<Change>,
    /// New and moved events, for the calendar.
    pub fresh: Vec<u32>,
    pub moved: Vec<u32>,
    pub freed: Vec<u32>,
    pub regions: Vec<u32>,
    pub entities: Vec<u32>,
    /// (region, resource, what it was) for stocks a rule watches.
    pub watched: Vec<(u32, u32, i64)>,
    pub ungate: Vec<(EventId, Trip)>,
    pub routes: Vec<u32>,
    pub notices: Vec<String>,
}

impl Scratch {
    pub fn clear(&mut self) {
        self.undo.clear();
        self.changes.clear();
        self.fresh.clear();
        self.moved.clear();
        self.freed.clear();
        self.regions.clear();
        self.entities.clear();
        self.watched.clear();
        self.ungate.clear();
        self.routes.clear();
        self.notices.clear();
    }
}

/// What a firing starts from.
#[derive(Debug, Clone, Copy)]
pub(super) struct Start {
    pub key: Key,
    pub region: u32,
    pub them: Option<u32>,
    pub amount: i64,
    pub depth: u16,
    pub cause: Option<EventId>,
    /// Keys the dice: the rule's own number.
    pub hash: u64,
}

pub struct Tx<'w> {
    pub(super) s: &'w mut State,
    pub(super) rules: &'w Compiled,
    pub(super) limits: &'w Limits,
    pub(super) start: Start,
    pub(super) b: &'w mut Scratch,
    short: i64,
    dice: Option<Dice>,
    /// What a provider said it touches.
    pub(super) held_to: Option<&'w Footprint>,
}

/// Counts a steady rule's unseen firings into a region's stock, up to `key`.
/// It never changes what anyone reads, only when the sum is done.
pub(super) fn settle(s: &mut State, region: u32, resource: u32, key: &Key) {
    let at = region as usize;
    let Some(which) = s.regions[at]
        .steady
        .iter()
        .position(|steady| steady.resource == resource)
    else {
        return;
    };
    let steady = s.regions[at].steady[which];
    // The last tick whose firing comes before `key`.
    let mine = (0, steady.phase, region, TIMER, steady.place);
    let last = if mine < (key.round, key.phase, key.region, key.class, key.from) {
        key.tick
    } else {
        key.tick - 1
    };
    if last < steady.next {
        return;
    }
    let runs = (last - steady.next) / steady.every + 1;
    s.regions[at].steady[which].next = steady.next + runs * steady.every;
    let (had, room) = (
        s.regions[at].stock[resource as usize],
        s.regions[at].room[resource as usize],
    );
    let total = i128::from(steady.change) * i128::from(runs);
    let has = if steady.change >= 0 {
        (i128::from(had) + total)
            .min(i128::from(room))
            .max(i128::from(had)) as i64
    } else {
        (i128::from(had) + total).max(0) as i64
    };
    s.regions[at].stock[resource as usize] = has;
    if has >= had {
        let made = &mut s.ledger.made[resource as usize];
        *made = made.saturating_add(has - had);
    } else {
        let used = &mut s.ledger.used[resource as usize];
        *used = used.saturating_add(had - has);
    }
    s.done += runs as u64;
}

impl<'w> Tx<'w> {
    pub(super) fn new(
        s: &'w mut State,
        rules: &'w Compiled,
        limits: &'w Limits,
        b: &'w mut Scratch,
        start: Start,
    ) -> Self {
        b.clear();
        Self {
            s,
            rules,
            limits,
            start,
            b,
            short: 0,
            dice: None,
            held_to: None,
        }
    }

    // ── Reading ─────────────────────────────────────────────────────────

    pub fn tick(&self) -> i64 {
        self.start.key.tick
    }

    pub fn amount(&self) -> i64 {
        self.start.amount
    }

    pub fn region_id(&self) -> Id {
        self.s.tables.regions.get(self.start.region).clone()
    }

    pub fn them_id(&self) -> Option<Id> {
        Some(self.s.entities[self.start.them? as usize].id.clone())
    }

    fn holder(&self, whom: &Whom) -> Result<Holder, Refusal> {
        Ok(match whom {
            Whom::Here => Holder::Region(self.start.region),
            Whom::Region(region) => Holder::Region(*region),
            somebody => Holder::Entity(self.somebody(somebody)?),
        })
    }

    /// A living entity.
    fn somebody(&self, whom: &Whom) -> Result<u32, Refusal> {
        let who = match whom {
            Whom::Them => self
                .start
                .them
                .ok_or_else(|| Refusal::Said("This event is about nobody".to_string()))?,
            Whom::Entity(id) => self
                .s
                .entity(id)
                .ok_or_else(|| Refusal::Unknown { who: id.clone() })?,
            Whom::Here | Whom::Region(_) => {
                return Err(Refusal::Said("A place can't do that".to_string()));
            }
        };
        match self.s.entities[who as usize].place {
            Place::Gone(_) => Err(Refusal::Gone { who }),
            _ => Ok(who),
        }
    }

    /// A living entity in this region.
    fn present(&self, whom: &Whom) -> Result<u32, Refusal> {
        let who = self.somebody(whom)?;
        self.in_region(who, self.start.region)?;
        Ok(who)
    }

    fn in_region(&self, who: u32, region: u32) -> Result<(), Refusal> {
        match self.s.entities[who as usize].place {
            Place::In(at) if at == region => Ok(()),
            Place::In(_) => Err(Refusal::Elsewhere { who }),
            Place::Road(_) => Err(Refusal::Travelling { who }),
            Place::Gone(_) => Err(Refusal::Gone { who }),
        }
    }

    fn stock(&mut self, of: Holder, resource: u32) -> i64 {
        match of {
            Holder::Region(region) => {
                if !self.s.regions[region as usize].steady.is_empty() {
                    settle(self.s, region, resource, &self.start.key);
                }
                self.s.regions[region as usize].stock[resource as usize]
            }
            Holder::Entity(who) => held(&self.s.entities[who as usize].stock, resource),
        }
    }

    fn field(&self, of: Holder, field: u32) -> Option<&Datum> {
        let fields = match of {
            Holder::Region(region) => &self.s.regions[region as usize].fields,
            Holder::Entity(who) => &self.s.entities[who as usize].fields,
        };
        field_of(fields, field)
    }

    fn dice(&mut self) -> &mut Dice {
        let start = self.start;
        let s = &*self.s;
        self.dice.get_or_insert_with(|| {
            let cause = start.cause.unwrap_or_default();
            Dice::new(
                s.seed,
                &[
                    start.hash,
                    s.tables.regions.get(start.region).stable_hash(),
                    start.key.tick as u64,
                    u64::from(start.key.round),
                    start
                        .them
                        .map_or(0, |who| s.entities[who as usize].id.stable_hash()),
                    u64::from(cause.from),
                    cause.number,
                ],
            )
        })
    }

    pub(super) fn eval(&mut self, formula: &Formula) -> Result<i64, Refusal> {
        Ok(match formula {
            Expr::Number(n) => *n,
            Expr::Stock(resource, whom) => {
                let of = self.holder(whom)?;
                self.stock(of, *resource)
            }
            Expr::Free(resource, whom) => match self.holder(whom)? {
                Holder::Region(region) => {
                    let has = self.stock(Holder::Region(region), *resource);
                    (self.s.regions[region as usize].room[*resource as usize] - has).max(0)
                }
                Holder::Entity(_) => NO_LIMIT,
            },
            Expr::Count(kind, whom) => match self.holder(whom)? {
                Holder::Region(region) => i64::from(
                    self.s.regions[region as usize]
                        .kinds
                        .get(*kind as usize)
                        .copied()
                        .unwrap_or(0),
                ),
                Holder::Entity(_) => 0,
            },
            Expr::Field(field, whom) => {
                let of = self.holder(whom)?;
                self.field(of, *field).map_or(0, Datum::number)
            }
            Expr::FieldIs(field, whom, text, is) => {
                let of = self.holder(whom)?;
                let same = matches!(self.field(of, *field), Some(Datum::Text(t)) if t == text);
                i64::from(same == *is)
            }
            Expr::Relation(relation, whom) => {
                let who = self.somebody(&Whom::Them)?;
                let to = self.somebody(whom)?;
                relation_of(&self.s.entities[who as usize], to, *relation)
            }
            Expr::RouteOpen(route) => i64::from(self.s.routes[*route as usize].open),
            Expr::Known(field) => {
                let who = self.somebody(&Whom::Them)?;
                self.s.entities[who as usize]
                    .known
                    .iter()
                    .filter(|known| known.field == *field)
                    .max_by_key(|known| known.tick)
                    .map_or(0, |known| known.value.number())
            }
            Expr::Tick => self.tick(),
            Expr::Day => self.tick().div_euclid(self.rules.day),
            Expr::Hour => self.tick().rem_euclid(self.rules.day),
            Expr::Amount => self.start.amount,
            Expr::Short => self.short,
            Expr::Neg(a) => self.eval(a)?.checked_neg().ok_or(Refusal::TooBig)?,
            Expr::Not(a) => i64::from(self.eval(a)? == 0),
            Expr::Math(op, a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                expr::math(*op, a, b)?
            }
            Expr::Test(op, a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                i64::from(expr::test(*op, a, b))
            }
            Expr::And(a, b) => i64::from(self.eval(a)? != 0 && self.eval(b)? != 0),
            Expr::Or(a, b) => i64::from(self.eval(a)? != 0 || self.eval(b)? != 0),
            Expr::Chance(n, d) => {
                let (n, d) = (self.eval(n)?, self.eval(d)?);
                i64::from(self.dice().chance(n, d))
            }
            Expr::Roll(sides) => {
                let sides = self.eval(sides)?;
                if sides < 1 {
                    return Err(Refusal::Negative);
                }
                self.dice().below(sides as u64) as i64 + 1
            }
            Expr::Successes(tries, n, d) => {
                let (tries, n, d) = (self.eval(tries)?, self.eval(n)?, self.eval(d)?);
                if tries < 0 {
                    return Err(Refusal::Negative);
                }
                if tries > MOST_TRIES {
                    return Err(Refusal::TooBig);
                }
                self.dice().successes(tries as u64, n, d) as i64
            }
        })
    }

    fn eval_amount(&mut self, formula: &Formula) -> Result<i64, Refusal> {
        match self.eval(formula)? {
            n if n < 0 => Err(Refusal::Negative),
            n => Ok(n),
        }
    }

    // ── Changing ────────────────────────────────────────────────────────

    fn touch(&mut self, of: Holder) {
        match of {
            Holder::Region(region) => {
                if !self.b.regions.contains(&region) {
                    self.b.regions.push(region);
                }
            }
            Holder::Entity(who) => {
                if !self.b.entities.contains(&who) {
                    self.b.entities.push(who);
                }
                if let Place::In(region) = self.s.entities[who as usize].place {
                    self.touch(Holder::Region(region));
                }
            }
        }
    }

    fn put(&mut self, of: Holder, resource: u32, amount: i64) {
        let had = self.stock(of, resource);
        if had == amount {
            return;
        }
        self.b.undo.push(Undo::Stock(of, resource, had));
        match of {
            Holder::Region(region) => {
                let listens = &self.rules.listens[region as usize];
                if !listens.stock.is_empty()
                    && listens.stock.iter().any(|(r, _)| *r == resource)
                    && !self
                        .b
                        .watched
                        .iter()
                        .any(|(at, r, _)| (*at, *r) == (region, resource))
                {
                    self.b.watched.push((region, resource, had));
                }
                self.s.regions[region as usize].stock[resource as usize] = amount;
            }
            Holder::Entity(who) => put_held(&mut self.s.change(who).stock, resource, amount),
        }
        self.b.changes.push(Change::Stock {
            of,
            resource,
            by: amount - had,
        });
        self.touch(of);
    }

    fn room(&mut self, of: Holder, resource: u32) -> i64 {
        match of {
            Holder::Region(region) => {
                let has = self.stock(of, resource);
                (self.s.regions[region as usize].room[resource as usize] - has).max(0)
            }
            Holder::Entity(who) => NO_LIMIT - held(&self.s.entities[who as usize].stock, resource),
        }
    }

    fn make(&mut self, of: Holder, resource: u32, amount: i64) -> Result<i64, Refusal> {
        let made = amount.min(self.room(of, resource));
        self.short = amount - made;
        let before = self.s.ledger.made[resource as usize];
        self.s.ledger.made[resource as usize] = before.checked_add(made).ok_or(Refusal::TooBig)?;
        self.b.undo.push(Undo::Made(resource, made));
        let has = self.stock(of, resource);
        self.put(of, resource, has.checked_add(made).ok_or(Refusal::TooBig)?);
        Ok(made)
    }

    /// Takes some off a holder, without saying where it goes.
    fn take(
        &mut self,
        of: Holder,
        resource: u32,
        amount: i64,
        up_to: bool,
    ) -> Result<i64, Refusal> {
        let has = self.stock(of, resource);
        if has < amount && !up_to {
            return Err(Refusal::Short {
                of,
                resource,
                has,
                needs: amount,
            });
        }
        let taken = amount.min(has);
        self.short = amount - taken;
        self.put(of, resource, has - taken);
        Ok(taken)
    }

    fn consume(
        &mut self,
        of: Holder,
        resource: u32,
        amount: i64,
        up_to: bool,
    ) -> Result<(), Refusal> {
        let taken = self.take(of, resource, amount, up_to)?;
        let before = self.s.ledger.used[resource as usize];
        self.s.ledger.used[resource as usize] = before.checked_add(taken).ok_or(Refusal::TooBig)?;
        self.b.undo.push(Undo::Used(resource, taken));
        Ok(())
    }

    fn set(&mut self, of: Holder, field: u32, value: Datum) -> Result<(), Refusal> {
        if let Holder::Region(region) = of
            && matches!(value, Datum::Text(_))
            && self.rules.controls.contains(region, field)
        {
            return Err(Refusal::Said(format!(
                "{} controls a material field: use a whole number",
                self.s.tables.words.get(field)
            )));
        }
        if self.is_bodily(of, field) {
            return Err(Refusal::Said(format!(
                "{} says what its body is like, and only its body changes that: use another field",
                self.s.tables.words.get(field)
            )));
        }
        if self.field(of, field) == Some(&value) {
            return Ok(());
        }
        let fields = match of {
            Holder::Region(region) => &mut self.s.regions[region as usize].fields,
            Holder::Entity(who) => &mut self.s.change(who).fields,
        };
        let was = put_field(fields, field, Some(value.clone()));
        self.b.undo.push(Undo::Field(of, field, was));
        self.b.changes.push(Change::Field { of, field, value });
        self.touch(of);
        Ok(())
    }

    fn next_event(&mut self) -> EventId {
        let from = self.start.region;
        let made = &mut self.s.regions[from as usize].made;
        self.b.undo.push(Undo::Counter(from, *made));
        *made += 1;
        EventId {
            from,
            number: *made,
        }
    }

    fn schedule(
        &mut self,
        id: EventId,
        region: u32,
        phase: Phase,
        after: i64,
        what: What,
    ) -> Result<i64, Refusal> {
        if self.s.events.len() >= self.limits.pending {
            return Err(Refusal::TooMany);
        }
        let tick = self.tick().checked_add(after).ok_or(Refusal::TooBig)?;
        let (round, depth) = if after == 0 {
            if self.start.depth >= DEEPEST {
                return Err(Refusal::Loop);
            }
            (self.start.key.round + 1, self.start.depth + 1)
        } else {
            (0, 0)
        };
        let (slot, _) = self.s.events.add(Event {
            id,
            key: Key {
                tick,
                round,
                phase,
                region,
                class: EVENT,
                from: id.from,
                number: id.number,
            },
            what,
            cause: self.start.cause,
            depth,
        });
        self.b.undo.push(Undo::Added(slot));
        self.b.fresh.push(slot);
        Ok(tick)
    }

    /// The quickest open way there.
    fn way(&self, to: u32) -> Result<(u32, i64), Refusal> {
        let from = self.start.region;
        let mut shut = None;
        let mut best: Option<(i64, u32)> = None;
        for at in &self.rules.ways[from as usize] {
            let route = &self.s.routes[*at as usize];
            let goes = (route.from == from && route.to == to)
                || (route.both_ways && route.to == from && route.from == to);
            if !goes || route.kept {
                continue;
            }
            if !route.open {
                shut.get_or_insert(*at);
            } else if best.is_none_or(|b| (route.ticks, *at) < b) {
                best = Some((route.ticks, *at));
            }
        }
        match (best, shut) {
            (Some((ticks, route)), _) => Ok((route, ticks)),
            (None, Some(route)) => Err(Refusal::Shut { route }),
            (None, None) => Err(Refusal::NoRoute { from, to }),
        }
    }

    fn set_out(
        &mut self,
        to: u32,
        who: Option<u32>,
        cargo: Option<(u32, i64)>,
    ) -> Result<(), Refusal> {
        if let Some(who) = who
            && to == self.start.region
        {
            return Err(Refusal::AlreadyThere { who });
        }
        let (route, ticks) = self.way(to)?;
        let trip = self.next_event();
        let from = self.start.region;
        let left = self.tick();
        let arrives = self.schedule(
            trip,
            to,
            Phase::Arrive,
            ticks,
            What::Trip(Trip {
                from,
                to,
                route,
                who,
                cargo,
                left,
                arrives: left.saturating_add(ticks),
                back: false,
                waits: None,
                held: None,
            }),
        )?;
        if let Some(who) = who {
            self.place(who, Place::Road(trip));
        }
        self.touch(Holder::Region(from));
        self.b.changes.push(Change::Left {
            who,
            cargo,
            to,
            arrives,
            trip,
        });
        Ok(())
    }

    /// Puts somebody somewhere else. Every move is a new owner.
    fn place(&mut self, who: u32, place: Place) {
        self.touch(Holder::Entity(who));
        let entity = self.s.change(who);
        self.b
            .undo
            .push(Undo::Place(who, entity.place, entity.owner));
        let (was, kind) = (entity.place, entity.kind);
        entity.place = place;
        entity.owner += 1;
        stand(self.s, who, kind, was, place);
        self.touch(Holder::Entity(who));
    }

    // ── Steps ───────────────────────────────────────────────────────────

    pub(super) fn run(&mut self, step: &Step) -> Result<(), Refusal> {
        match step {
            Step::Make {
                resource,
                amount,
                to,
            } => {
                let amount = self.eval_amount(amount)?;
                let to = self.holder(to)?;
                self.make(to, *resource, amount)?;
            }
            Step::Use {
                resource,
                amount,
                from,
                up_to,
            } => {
                let amount = self.eval_amount(amount)?;
                let from = self.holder(from)?;
                self.consume(from, *resource, amount, *up_to)?;
            }
            Step::Move {
                resource,
                amount,
                from,
                to,
                up_to,
            } => {
                let mut amount = self.eval_amount(amount)?;
                let (from, to) = (self.near(from)?, self.near(to)?);
                let room = self.room(to, *resource);
                let mut left_out = 0;
                if room < amount {
                    if !up_to {
                        return Err(Refusal::NoRoom {
                            region: self.start.region,
                            resource: *resource,
                        });
                    }
                    left_out = amount - room;
                    amount = room;
                }
                let moved = self.take(from, *resource, amount, *up_to)?;
                self.short += left_out;
                let has = self.stock(to, *resource);
                self.put(to, *resource, has + moved);
            }
            Step::Send {
                resource,
                amount,
                to,
                with,
                up_to,
            } => {
                let amount = self.eval_amount(amount)?;
                let who = match with {
                    Carrier::Nobody => None,
                    Carrier::One(whom) => Some(self.present(whom)?),
                    Carrier::Any(kind) => {
                        let region = &self.s.regions[self.start.region as usize];
                        Some(
                            region
                                .here
                                .iter()
                                .copied()
                                .find(|who| self.s.entities[*who as usize].kind == *kind)
                                .ok_or(Refusal::NobodyHere { kind: *kind })?,
                        )
                    }
                };
                // Says a shut road before it says an empty shelf.
                self.way(*to)?;
                let sent =
                    self.take(Holder::Region(self.start.region), *resource, amount, *up_to)?;
                if sent == 0 {
                    return Err(Refusal::Nothing {
                        resource: *resource,
                    });
                }
                self.set_out(*to, who, Some((*resource, sent)))?;
            }
            Step::Travel { who, to } => {
                let who = self.present(who)?;
                self.set_out(*to, Some(who), None)?;
            }
            Step::Set { field, of, value } => {
                let of = self.holder(of)?;
                let value = match value {
                    Written::Number(formula) => Datum::Number(self.eval(formula)?),
                    Written::Text(text) => Datum::Text(text.clone()),
                };
                self.set(of, *field, value)?;
            }
            Step::Signal {
                signal,
                after,
                to,
                about,
                amount,
            } => {
                let after = self.eval_amount(after)?;
                let amount = self.eval(amount)?;
                let about = match about {
                    Some(whom) => Some(self.somebody(whom)?),
                    None => None,
                };
                self.signal(
                    *signal,
                    to.unwrap_or(self.start.region),
                    after,
                    about,
                    amount,
                )?;
            }
            Step::Cancel { signal, to, about } => {
                let about = match about {
                    Some(whom) => Some(self.somebody(whom)?),
                    None => None,
                };
                let region = to.unwrap_or(self.start.region);
                for slot in self.s.events.signals(region, *signal) {
                    let matches = self.s.events.at(slot).is_some_and(|event| {
                        event.key > self.start.key
                            && matches!(&event.what, What::Signal { about: of, .. }
                                if about.is_none() || *of == about)
                    });
                    if matches && let Some(event) = self.s.events.take(slot) {
                        self.b.changes.push(Change::CalledOff {
                            signal: *signal,
                            event: event.id,
                        });
                        self.b.undo.push(Undo::Taken(slot, event.into()));
                        self.b.freed.push(slot);
                        self.touch(Holder::Region(region));
                    }
                }
            }
            Step::Recall { who } => {
                let who = self.somebody(who)?;
                self.recall(who)?;
            }
            Step::Hold { who, ticks } => {
                let who = self.somebody(who)?;
                let ticks = self.eval(ticks)?;
                self.hold(who, ticks)?;
            }
            Step::Release { who } => {
                let who = self.somebody(who)?;
                self.release(who)?;
            }
            Step::Route { route, open } => {
                let was = self.s.routes[*route as usize].open;
                if was != *open {
                    self.b.undo.push(Undo::Route(*route, was));
                    self.s.routes[*route as usize].open = *open;
                    self.b.routes.push(*route);
                    self.b.changes.push(Change::Route {
                        route: *route,
                        open: *open,
                    });
                    let (from, to) = {
                        let route = &self.s.routes[*route as usize];
                        (route.from, route.to)
                    };
                    self.touch(Holder::Region(from));
                    self.touch(Holder::Region(to));
                }
            }
            Step::Spawn { kind, id, name } => self.spawn(*kind, id.as_ref(), name)?,
            Step::Retire { who, why } => {
                let who = self.somebody(who)?;
                self.retire(who, why)?;
            }
            Step::Relate {
                who,
                to,
                relation,
                by,
            } => {
                let (who, to) = (self.somebody(who)?, self.somebody(to)?);
                let by = self.eval(by)?;
                let entity = self.s.change(who);
                let was = relation_at(entity, to, *relation).map(|at| entity.relations[at].1);
                let value = was.unwrap_or(0).checked_add(by).ok_or(Refusal::TooBig)?;
                put_relation(entity, (to, *relation), Some(value));
                self.b.undo.push(Undo::Relation(who, (to, *relation), was));
                self.b.changes.push(Change::Related {
                    who,
                    to,
                    relation: *relation,
                    value,
                });
                self.touch(Holder::Entity(who));
            }
            Step::Learn { who, field, of } => {
                let who = self.somebody(who)?;
                let of = self.holder(of)?;
                // Nobody knows what happens where they aren't.
                match (self.s.entities[who as usize].place, of) {
                    (Place::In(at), Holder::Region(region)) if at == region => {}
                    (Place::In(at), Holder::Entity(other)) => self.in_region(other, at)?,
                    (Place::Road(_), _) => return Err(Refusal::Travelling { who }),
                    _ => return Err(Refusal::Elsewhere { who }),
                }
                let value = self.field(of, *field).cloned().unwrap_or_default();
                let tick = self.tick();
                let known = &mut self.s.change(who).known;
                self.b.undo.push(Undo::Known(who, known.clone()));
                let fact = Known {
                    field: *field,
                    of,
                    value: value.clone(),
                    tick,
                };
                match known.iter_mut().find(|k| (k.field, k.of) == (*field, of)) {
                    Some(old) => *old = fact,
                    None => known.push(fact),
                }
                self.b.changes.push(Change::Learned {
                    who,
                    field: *field,
                    of,
                    value,
                });
                self.touch(Holder::Entity(who));
            }
            Step::Hatch {
                family,
                from,
                id,
                name,
            } => {
                let line = self.s.creatures.as_ref().and_then(|c| c.line(family));
                let line = line.ok_or_else(|| {
                    Refusal::Said(format!(
                        "There's no creature family called \"{family}\": add it or pick another"
                    ))
                })?;
                let from = match from {
                    Some(from) => Some(self.near(from)?),
                    None => None,
                };
                self.hatch(line, from, id.as_ref(), name)?;
            }
            Step::Breed { who, with } => self.breed(who, with.as_ref())?,
            Step::Grow { who, parts } => {
                let many = self.eval_amount(parts)?;
                self.grow(who, many, false)?;
            }
            Step::Mend { who, health } => {
                let health = self.eval_amount(health)?;
                self.mend(who, health)?;
            }
            Step::Hurt {
                who,
                part,
                amount,
                why,
            } => {
                let amount = self.eval_amount(amount)?;
                let why = self.fill(why);
                self.hurt(who, part, amount, &why)?;
            }
            Step::Salvage { heaps, to } => {
                let heaps = self.eval_amount(heaps)?;
                self.salvage(heaps, to)?;
            }
            Step::Remodel { who } => self.remodel(who)?,
            Step::Admit { want } => self.admit(*want)?,
            Step::Balk { want, why } => self.balk(*want, why)?,
            Step::Tell { message } => {
                let message = self.fill(message);
                self.b.notices.push(message.clone());
                self.b.changes.push(Change::Told { message });
            }
            Step::Note { text } => {
                let text = self.fill(text);
                self.b.changes.push(Change::Note { text });
            }
        }
        Ok(())
    }

    /// `here`, or somebody who is here.
    fn near(&self, whom: &Whom) -> Result<Holder, Refusal> {
        match whom {
            Whom::Here => Ok(Holder::Region(self.start.region)),
            somebody => Ok(Holder::Entity(self.present(somebody)?)),
        }
    }

    fn signal(
        &mut self,
        signal: u32,
        to: u32,
        after: i64,
        about: Option<u32>,
        amount: i64,
    ) -> Result<(), Refusal> {
        let phase = self.rules.listens[to as usize]
            .signal
            .iter()
            .filter(|(s, _)| *s == signal)
            .map(|(_, rule)| self.rules.rules[*rule as usize].phase)
            .min()
            .unwrap_or(Phase::Tell);
        let event = self.next_event();
        let at = self.schedule(
            event,
            to,
            phase,
            after,
            What::Signal {
                signal,
                about,
                amount,
            },
        )?;
        self.b.changes.push(Change::Signalled {
            signal,
            to,
            at,
            event,
        });
        Ok(())
    }

    /// Changes somebody's trip. `change` answers what to call it.
    fn reroute(
        &mut self,
        who: u32,
        change: impl FnOnce(&mut Trip, EventId, i64) -> Result<Change, Refusal>,
    ) -> Result<(), Refusal> {
        let Place::Road(id) = self.s.entities[who as usize].place else {
            return Err(Refusal::NotTravelling { who });
        };
        let slot = self
            .s
            .events
            .slot_of_trip(id)
            .ok_or(Refusal::NotTravelling { who })?;
        let now = self.tick();
        let event = self.s.events.at_mut(slot).expect("a trip has a slot");
        let old = event.key;
        let What::Trip(trip) = &mut event.what else {
            return Err(Refusal::NotTravelling { who });
        };
        let was = trip.clone();
        let change = change(trip, id, now)?;
        let to = trip.to;
        event.key = Key {
            tick: trip.arrives,
            round: 0,
            phase: Phase::Arrive,
            region: to,
            ..old
        };
        if matches!(was.waits, Some(Wait::Route | Wait::Room)) {
            self.b.ungate.push((id, was.clone()));
        }
        self.b.undo.push(Undo::Trip(slot, old, was));
        self.b.moved.push(slot);
        self.b.changes.push(change);
        self.touch(Holder::Entity(who));
        self.touch(Holder::Region(to));
        Ok(())
    }

    fn recall(&mut self, who: u32) -> Result<(), Refusal> {
        self.reroute(who, |trip, id, now| {
            if trip.back {
                return Err(Refusal::Said(
                    "They are on the way back already".to_string(),
                ));
            }
            // It takes as long to go back as it took to get this far.
            trip.go_on(now);
            let far = (now - trip.left).clamp(1, (trip.arrives - trip.left).max(1));
            std::mem::swap(&mut trip.from, &mut trip.to);
            trip.back = true;
            trip.left = now;
            trip.arrives = now.saturating_add(far);
            trip.waits = None;
            Ok(Change::TurnedBack {
                trip: id,
                arrives: trip.arrives,
            })
        })
    }

    /// Stops a traveller where they are. Held again, it counts from now.
    fn hold(&mut self, who: u32, ticks: i64) -> Result<(), Refusal> {
        self.reroute(who, |trip, id, now| {
            let rest = trip.ahead(now);
            if rest == 0 {
                return Err(Refusal::Said("They got there already".to_string()));
            }
            trip.go_on(now);
            let until = (ticks > 0).then(|| now.saturating_add(ticks));
            trip.held = Some(Held {
                since: now,
                until,
                rest,
            });
            trip.waits = until.is_none().then_some(Wait::Held);
            trip.arrives = until.unwrap_or(now).saturating_add(rest);
            Ok(Change::Held { trip: id, until })
        })
    }

    fn release(&mut self, who: u32) -> Result<(), Refusal> {
        self.reroute(who, |trip, id, now| {
            if !trip.stopped(now) {
                return Err(Refusal::Said("Nobody is holding them".to_string()));
            }
            trip.go_on(now);
            trip.waits = None;
            Ok(Change::LetGo {
                trip: id,
                arrives: trip.arrives,
            })
        })
    }

    fn spawn(&mut self, kind: u32, id: Option<&Id>, name: &str) -> Result<(), Refusal> {
        let id = match id {
            Some(id) => {
                if self.s.entity(id).is_some() || self.s.region(id).is_some() {
                    return Err(Refusal::Taken { id: id.clone() });
                }
                id.clone()
            }
            None => {
                let kind = self.s.tables.kinds.get(kind).as_str().to_string();
                (self.s.entities.len() + 1..)
                    .find_map(|n| {
                        let id = Id::parse(&format!("{kind}_{n}")).ok()?;
                        (self.s.entity(&id).is_none() && self.s.region(&id).is_none()).then_some(id)
                    })
                    .expect("a free number always exists")
            }
        };
        let region = self.start.region;
        let who = self.s.entities.len() as u32;
        let name = match name.trim() {
            "" => id.readable(),
            name => self.fill(name),
        };
        self.s.by_id.insert(id.clone(), who);
        self.s.entities.push(Arc::new(Entity {
            id,
            name,
            kind,
            home: region,
            place: Place::In(region),
            owner: 1,
            revision: 0,
            born: self.tick(),
            died: None,
            stock: Vec::new(),
            fields: Vec::new(),
            relations: Vec::new(),
            known: Vec::new(),
            life: Default::default(),
        }));
        let here = &mut self.s.regions[region as usize];
        // The newest entity has the highest number, so the list stays in order.
        here.here.push(who);
        here.kinds[kind as usize] += 1;
        self.b.undo.push(Undo::Spawned);
        self.b.changes.push(Change::Spawned { who });
        self.touch(Holder::Entity(who));
        Ok(())
    }

    fn retire(&mut self, who: u32, why: &str) -> Result<(), Refusal> {
        let Place::In(region) = self.s.entities[who as usize].place else {
            return Err(Refusal::Travelling { who });
        };
        // Nothing they owned leaves the world with them, room or no room.
        for (resource, amount) in self.s.entities[who as usize].stock.clone() {
            self.put(Holder::Entity(who), resource, 0);
            let has = self.stock(Holder::Region(region), resource);
            self.put(
                Holder::Region(region),
                resource,
                has.checked_add(amount).ok_or(Refusal::TooBig)?,
            );
        }
        self.lay_to_rest(who)?;
        self.place(who, Place::Gone(region));
        self.b.undo.push(Undo::Died(who));
        self.s.change(who).died = Some(self.tick());
        self.b.changes.push(Change::Retired {
            who,
            why: self.fill(why),
        });
        Ok(())
    }

    /// Puts `{them}`, `{here}` and `{amount}` into a line of text.
    fn fill(&self, text: &str) -> String {
        if !text.contains('{') {
            return text.to_string();
        }
        let them = self
            .start
            .them
            .map_or("nobody", |who| &self.s.entities[who as usize].name);
        let here = self.s.tables.regions.get(self.start.region).short();
        let mut amount = String::new();
        let _ = write!(amount, "{}", self.start.amount);
        text.replace("{them}", them)
            .replace("{here}", here)
            .replace("{amount}", &amount)
    }

    pub(super) fn note(&mut self, text: &str) {
        self.b.changes.push(Change::Note {
            text: text.to_string(),
        });
    }

    /// A trip gets where it was going, or says what it has to wait for.
    pub(super) fn arrive(&mut self, slot: u32) -> Option<Wait> {
        let event = self.s.events.at(slot).expect("due events exist");
        let id = event.id;
        let What::Trip(trip) = event.what.clone() else {
            return None;
        };
        let to = Holder::Region(trip.to);
        if let Some((resource, _)) = trip.cargo {
            self.stock(to, resource); // Counts steady rules up to now.
        }
        if let Some(wait) = self.s.held_up(&trip) {
            return Some(wait);
        }
        if let Some((resource, amount)) = trip.cargo {
            let has = self.stock(to, resource);
            self.put(to, resource, has.saturating_add(amount));
        }
        let event = self.s.events.take(slot).expect("due events exist");
        self.b.undo.push(Undo::Taken(slot, event.into()));
        self.b.freed.push(slot);
        if let Some(who) = trip.who {
            self.place(who, Place::In(trip.to));
        }
        self.touch(to);
        self.b.changes.push(Change::Arrived {
            who: trip.who,
            cargo: trip.cargo,
            from: trip.from,
            back: trip.back,
            trip: id,
        });
        None
    }

    pub(super) fn undo(&mut self) {
        while let Some(undo) = self.b.undo.pop() {
            match undo {
                Undo::Stock(Holder::Region(region), resource, had) => {
                    self.s.regions[region as usize].stock[resource as usize] = had;
                }
                Undo::Stock(Holder::Entity(who), resource, had) => {
                    put_held(&mut self.s.change(who).stock, resource, had)
                }
                Undo::Field(of, field, was) => {
                    let fields = match of {
                        Holder::Region(region) => &mut self.s.regions[region as usize].fields,
                        Holder::Entity(who) => &mut self.s.change(who).fields,
                    };
                    put_field(fields, field, was);
                }
                Undo::Made(resource, much) => self.s.ledger.made[resource as usize] -= much,
                Undo::Used(resource, much) => self.s.ledger.used[resource as usize] -= much,
                Undo::Added(slot) => {
                    self.s.events.take(slot);
                    self.s.events.release(slot);
                }
                Undo::Taken(slot, event) => self.s.events.put(slot, *event),
                Undo::Trip(slot, key, trip) => {
                    if let Some(event) = self.s.events.at_mut(slot) {
                        event.key = key;
                        event.what = What::Trip(trip);
                    }
                }
                Undo::Counter(region, was) => self.s.regions[region as usize].made = was,
                Undo::Place(who, place, owner) => {
                    let entity = self.s.change(who);
                    let (now, kind) = (entity.place, entity.kind);
                    entity.place = place;
                    entity.owner = owner;
                    stand(self.s, who, kind, now, place);
                }
                Undo::Spawned => {
                    let who = self.s.entities.len() as u32 - 1;
                    let gone = self.s.entities.pop().expect("it was just added");
                    self.s.by_id.remove(&gone.id);
                    if let Place::In(region) = gone.place {
                        let region = &mut self.s.regions[region as usize];
                        region.here.retain(|e| *e != who);
                        region.kinds[gone.kind as usize] -= 1;
                    }
                }
                Undo::Died(who) => self.s.change(who).died = None,
                Undo::Relation(who, key, was) => put_relation(self.s.change(who), key, was),
                Undo::Known(who, was) => self.s.change(who).known = was,
                Undo::Route(route, was) => self.s.routes[route as usize].open = was,
                Undo::Creatures(undone) => self.undo_creatures(undone),
            }
        }
        self.b.clear();
    }

    // ── What a provider calls, by name ──────────────────────────────────

    fn named_resource(&self, resource: &str, write: bool) -> Result<u32, Refusal> {
        let undeclared = || Refusal::Undeclared {
            what: resource.to_string(),
        };
        let at = Id::parse(resource)
            .ok()
            .and_then(|id| self.s.tables.resources.find(&id))
            .ok_or_else(undeclared)?;
        match self.held_to {
            Some(footprint) if write && !footprint.writes.contains(&at) => Err(undeclared()),
            Some(footprint) if !write && !footprint.reads.contains(&at) => Err(undeclared()),
            _ => Ok(at),
        }
    }

    fn named_region(&self, region: &str) -> Result<u32, Refusal> {
        let undeclared = || Refusal::Undeclared {
            what: region.to_string(),
        };
        let at = Id::parse(region)
            .ok()
            .and_then(|id| self.s.tables.regions.find(&id))
            .ok_or_else(undeclared)?;
        match self.held_to {
            Some(footprint) if at != self.start.region && !footprint.regions.contains(&at) => {
                Err(undeclared())
            }
            _ => Ok(at),
        }
    }

    /// `here`, `them`, a declared region, or an entity in this one.
    fn named_holder(&self, of: &str) -> Result<Holder, Refusal> {
        match of.trim() {
            "" | "here" => Ok(Holder::Region(self.start.region)),
            "them" => Ok(Holder::Entity(self.somebody(&Whom::Them)?)),
            name => {
                let id = Id::parse(name).map_err(Refusal::Said)?;
                if self.s.region(&id).is_some() {
                    return Ok(Holder::Region(self.named_region(name)?));
                }
                Ok(Holder::Entity(self.present(&Whom::Entity(id))?))
            }
        }
    }

    pub(super) fn named_stock(&mut self, resource: &str, of: &str) -> Result<i64, Refusal> {
        let resource = self.named_resource(resource, false)?;
        let of = self.named_holder(of)?;
        Ok(self.stock(of, resource))
    }

    /// Fields are looked up by name and never added: a provider sets one
    /// that rules read by naming it in its settings or theirs.
    pub(super) fn named_field(&mut self, field: &str, of: &str) -> Result<Datum, Refusal> {
        let of = self.named_holder(of)?;
        let id = Id::parse(field).map_err(Refusal::Said)?;
        Ok(self
            .s
            .tables
            .words
            .find(&id)
            .and_then(|word| self.field(of, word))
            .cloned()
            .unwrap_or_default())
    }

    fn unsigned(amount: i64) -> Result<i64, Refusal> {
        if amount < 0 {
            Err(Refusal::Negative)
        } else {
            Ok(amount)
        }
    }

    pub(super) fn named_make(
        &mut self,
        resource: &str,
        amount: i64,
        to: &str,
    ) -> Result<i64, Refusal> {
        let resource = self.named_resource(resource, true)?;
        let to = self.named_holder(to)?;
        self.make(to, resource, Self::unsigned(amount)?)
    }

    pub(super) fn named_use(
        &mut self,
        resource: &str,
        amount: i64,
        from: &str,
    ) -> Result<(), Refusal> {
        let resource = self.named_resource(resource, true)?;
        let from = self.named_holder(from)?;
        self.consume(from, resource, Self::unsigned(amount)?, false)
    }

    pub(super) fn named_send(
        &mut self,
        resource: &str,
        amount: i64,
        to: &str,
    ) -> Result<(), Refusal> {
        let resource = self.named_resource(resource, true)?;
        let to = self.named_region(to)?;
        self.way(to)?;
        let here = Holder::Region(self.start.region);
        if self.take(here, resource, Self::unsigned(amount)?, false)? == 0 {
            return Err(Refusal::Nothing { resource });
        }
        self.set_out(to, None, Some((resource, amount)))
    }

    pub(super) fn named_set(&mut self, field: &str, of: &str, value: Datum) -> Result<(), Refusal> {
        let of = self.named_holder(of)?;
        let word = self.word(field)?;
        self.set(of, word, value)
    }

    /// Words are only ever added, so an undone transaction may leave one
    /// behind. Every replay adds it at the same point.
    fn word(&mut self, text: &str) -> Result<u32, Refusal> {
        let id = Id::parse(text).map_err(Refusal::Said)?;
        Ok(self.s.tables.words.add(&id))
    }

    pub(super) fn named_signal(
        &mut self,
        signal: &str,
        after: i64,
        amount: i64,
    ) -> Result<(), Refusal> {
        let word = self.word(signal)?;
        let (region, them) = (self.start.region, self.start.them);
        self.signal(word, region, Self::unsigned(after)?, them, amount)
    }

    pub(super) fn named_roll(&mut self, sides: u64) -> Result<u64, Refusal> {
        if self.held_to.is_some_and(|footprint| !footprint.dice) {
            return Err(Refusal::Undeclared {
                what: "dice".to_string(),
            });
        }
        Ok(self.dice().below(sides))
    }
}

/// Keeps each region's list of who is there in step with where they are.
fn stand(s: &mut State, who: u32, kind: u32, was: Place, now: Place) {
    if let Place::In(region) = was {
        let region = &mut s.regions[region as usize];
        if let Ok(at) = region.here.binary_search(&who) {
            region.here.remove(at);
            region.kinds[kind as usize] -= 1;
        }
    }
    if let Place::In(region) = now {
        let region = &mut s.regions[region as usize];
        if let Err(at) = region.here.binary_search(&who) {
            region.here.insert(at, who);
            region.kinds[kind as usize] += 1;
        }
    }
}

fn relation_at(entity: &Entity, to: u32, relation: u32) -> Option<usize> {
    entity
        .relations
        .binary_search_by_key(&(to, relation), |(key, _)| *key)
        .ok()
}

pub fn relation_of(entity: &Entity, to: u32, relation: u32) -> i64 {
    relation_at(entity, to, relation).map_or(0, |at| entity.relations[at].1)
}

fn put_relation(entity: &mut Entity, key: (u32, u32), value: Option<i64>) {
    match (
        entity.relations.binary_search_by_key(&key, |(k, _)| *k),
        value,
    ) {
        (Ok(at), Some(value)) => entity.relations[at].1 = value,
        (Ok(at), None) => {
            entity.relations.remove(at);
        }
        (Err(at), Some(value)) => entity.relations.insert(at, (key, value)),
        (Err(_), None) => {}
    }
}
