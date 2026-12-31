//! The one authority over a living world. It hands events out in a single
//! order, runs each to the end or not at all, and stops wherever it is told
//! to with nothing half done. Who is watching is not among its inputs.

use super::calendar::{Calendar, Due, Strategy};
use super::expr::Expr;
use super::id::Id;
use super::materials;
use super::provider::{Call, Providers};
use super::rng::{self, Dice};
use super::rules::*;
use super::spec::*;
use super::state::*;
use super::tx::{DEEPEST, Refusal, Scratch, Start, Tx, settle};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Notices kept for the game to pick up.
const NOTICES: usize = 256;
/// The most often a random rule can come up, per million ticks.
const MOST_RATE: i64 = 1_000_000_000;
/// Events done on the spot to answer a command.
const AT_ONCE: usize = 256;
/// One unit of an exponential wait, in what a rate of one uses per tick.
const PER_MILLION: u64 = 1_000_000;

/// A world as it is written to disk: the state, and the exact rules it has
/// been running, so what came after it can be worked out again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Saved {
    pub state: State,
    pub spec: Arc<LivingSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) participant: Option<Box<super::checkpoint::Participant>>,
}

/// What the world accepted from outside, in order. With a save it is enough
/// to get back to exactly where it was.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "log", rename_all = "snake_case")]
pub enum Logged {
    /// A command, and the moment it runs at.
    Command {
        tick: i64,
        round: u32,
        number: u64,
        command: CommandSpec,
    },
    /// The clock moved on, and the world followed it to `tick`.
    Clock {
        clock: i64,
        tick: i64,
        /// A material step may be followed by same-tick work still in the queue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cursor: Option<u64>,
        /// Something in `tick` was still to be done.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        half: bool,
        /// [`World::digest`] at the end of `tick`, when it was worked out.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        digest: String,
        /// The clock on the wall, as [`State::seen`].
        #[serde(default)]
        seen: i64,
    },
    Away {
        tick: i64,
        ticks: i64,
        dropped: i64,
        /// As in `clock`, so the same time away can't count twice.
        #[serde(default)]
        seen: i64,
    },
    /// The project's rules changed once `tick` was over.
    Rules { tick: i64, spec: Box<LivingSpec> },
}

/// What the world says to a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Did(Receipt),
    /// The same command came before: what came of it then. Nothing changed.
    Again(Receipt),
    /// This number was used for something else. Nothing changed.
    Reused,
    /// Too old to tell whether it ran, so it doesn't. Nothing changed.
    Expired,
    /// It makes no sense as written. Nothing changed and no number was used.
    Invalid(String),
}

/// How an advance went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Progress {
    pub events: u64,
    /// Ticks the world is behind its clock.
    pub behind: i64,
}

pub struct World {
    pub(super) spec: Arc<LivingSpec>,
    pub(super) rules: Compiled,
    providers: Providers,
    warnings: Vec<Problem>,
    pub(super) s: State,
    limits: Limits,
    calendar: Calendar,
    strategy: Strategy,
    /// Publish quiet stocks at each accepted material cut.
    material_laws: bool,
    /// Which use of each timer and wait the calendar's entry is for.
    waiting_gen: Vec<u32>,
    /// Random waits to look at again when a region changes.
    rates: Vec<Vec<u32>>,
    scratch: Scratch,
    log: Vec<Logged>,
    /// Ticks the clock didn't take because the world was too far behind.
    held: i64,
    pub(super) material_trouble: String,
    pub(super) restored: Option<Box<super::checkpoint::Participant>>,
    pending_cargo: Option<Box<super::checkpoint::PendingCargo>>,
}

impl World {
    /// A new world, at tick 0, holding what the project says it starts with.
    pub fn new(spec: &LivingSpec, providers: &Providers) -> Result<Self, Vec<Problem>> {
        let mut tables = Tables::default();
        let (rules, warnings) = compile(spec, &mut tables, providers)?;
        let resources = tables.resources.len();
        let regions = tables.regions.len();
        let state = State {
            format: super::creatures::format(materials::format(spec), spec.creatures.is_some()),
            materials: materials::start(spec)?,
            creatures: super::creatures::start(spec),
            dice: rng::VERSION,
            seed: spec.clock.seed,
            rules: rules.digest.clone(),
            tables,
            tick: 0,
            last: (0, 0),
            clock: 0,
            regions: Vec::new(),
            routes: Vec::new(),
            entities: Vec::new(),
            events: Events::default(),
            timers: Vec::new(),
            waiting: Vec::new(),
            commands: 0,
            senders: BTreeMap::new(),
            once: BTreeMap::new(),
            ledger: Ledger {
                start: vec![0; resources],
                made: vec![0; resources],
                used: vec![0; resources],
            },
            history: vec![Default::default(); regions],
            forgotten: vec![0; regions],
            refused: BTreeMap::new(),
            notices: Default::default(),
            noticed: 0,
            epochs: Vec::new(),
            done: 0,
            seen: 0,
            by_id: FxHashMap::default(),
        };
        let mut world = Self::around(
            state,
            Arc::new(spec.clone()),
            rules,
            warnings,
            providers.clone(),
        );
        world.settle_in().map_err(|why| {
            vec![Problem {
                place: "creatures".into(),
                message: why,
                warning: false,
            }]
        })?;
        world.fill_calendar();
        Ok(world)
    }

    /// A saved world, going on with the rules it was saved with.
    pub fn open(saved: Saved, providers: &Providers) -> Result<Self, String> {
        saved.check_participant()?;
        let Saved {
            mut state,
            spec,
            participant,
        } = saved;
        let expected =
            super::creatures::format(materials::format(&spec), state.creatures.is_some());
        if state.format != expected || (spec.creatures.is_some() && state.creatures.is_none()) {
            return Err(format!(
                "this world was saved in format {} and its rules need {expected}: restore a matching world",
                state.format
            ));
        }
        if state.dice != rng::VERSION {
            return Err(format!(
                "this world rolls dice version {} and this version has {}: start a new world",
                state.dice,
                rng::VERSION
            ));
        }
        let mut tables = state.tables.clone();
        let (rules, warnings) = compile(&spec, &mut tables, providers).map_err(|problems| {
            let list: Vec<String> = problems
                .iter()
                .filter(|p| !p.warning)
                .map(ToString::to_string)
                .collect();
            format!("its own rules don't run any more: {}", list.join("; "))
        })?;
        if rules.digest != state.rules {
            return Err(
                "its rules came out differently than when it was saved: an engine plugin it uses changed. Put that version back, or start a new world"
                    .to_string(),
            );
        }
        state.tables = tables;
        state.events = state.events.filed();
        if let Some(creatures) = &mut state.creatures {
            Arc::make_mut(creatures).open(
                state.entities.len(),
                state.regions.len(),
                state.tables.resources.len(),
            )?;
        }
        state.check()?;
        state.audit()?;
        state.audit_materials(&spec, &rules.controls)?;
        if state.materials.is_some() && !material_receipts_match(&state) {
            return Err("Material commands and receipts disagree: restore a complete save".into());
        }
        state.index();
        let mut world = Self::around(state, spec, rules, warnings, providers.clone());
        world.restored = participant;
        world.rules.creatures = super::creatures::families(&world.spec, &mut world.s)?;
        world.fill_calendar();
        Ok(world)
    }

    fn around(
        s: State,
        spec: Arc<LivingSpec>,
        rules: Compiled,
        warnings: Vec<Problem>,
        providers: Providers,
    ) -> Self {
        let limits = spec.limits.clone();
        let strategy = Strategy::default();
        Self {
            calendar: Calendar::new(strategy, s.tick),
            strategy,
            material_laws: false,
            spec,
            rules,
            providers,
            warnings,
            s,
            limits,
            waiting_gen: Vec::new(),
            rates: Vec::new(),
            scratch: Scratch::default(),
            log: Vec::new(),
            held: 0,
            material_trouble: String::new(),
            restored: None,
            pending_cargo: None,
        }
    }

    // ── Setting up ──────────────────────────────────────────────────────

    /// Gives the world everything in the spec it doesn't have yet. What it
    /// has already keeps what happened to it.
    fn settle_in(&mut self) -> Result<(), String> {
        let find = |names: &super::id::Names, text: &str| {
            names
                .find(&Id::parse(text).expect("checked"))
                .expect("compiled")
        };
        let s = &mut self.s;
        let resources = s.tables.resources.len();
        let old_resources = s.ledger.start.len();
        for list in [&mut s.ledger.start, &mut s.ledger.made, &mut s.ledger.used] {
            list.resize(resources, 0);
        }
        let old_regions = s.regions.len();
        s.regions
            .resize_with(s.tables.regions.len(), Region::default);
        s.history
            .resize_with(s.tables.regions.len(), Default::default);
        s.forgotten.resize(s.tables.regions.len(), 0);
        for region in &mut s.regions {
            region.stock.resize(resources, 0);
            region.kept = true;
        }
        for spec in &self.spec.regions {
            let at = find(&s.tables.regions, &spec.id) as usize;
            s.regions[at].kept = false;
            s.regions[at].room = vec![NO_LIMIT; resources];
            for (resource, room) in &spec.room {
                let resource = find(&s.tables.resources, resource) as usize;
                s.regions[at].room[resource] = (*room).min(NO_LIMIT);
            }
            for (resource, amount) in &spec.stock {
                let resource = find(&s.tables.resources, resource) as usize;
                if at >= old_regions || resource >= old_resources {
                    s.regions[at].stock[resource] += amount;
                    s.ledger.start[resource] += amount;
                }
            }
            for (field, value) in &spec.fields {
                let field = s.tables.words.add(&Id::parse(field).expect("checked"));
                if field_of(&s.regions[at].fields, field).is_none() {
                    put_field(&mut s.regions[at].fields, field, Some(value.clone()));
                }
            }
        }
        for region in &mut s.regions {
            region.room.resize(resources, NO_LIMIT);
        }
        for route in &mut s.routes {
            route.kept = true;
        }
        for spec in &self.spec.routes {
            let at = find(&s.tables.routes, &spec.id) as usize;
            let (from, to) = (
                find(&s.tables.regions, &spec.from),
                find(&s.tables.regions, &spec.to),
            );
            match s.routes.get_mut(at) {
                // Whether it is open is the world's to say by now.
                Some(route) => {
                    (route.from, route.to) = (from, to);
                    (route.ticks, route.both_ways) = (spec.ticks, spec.both_ways);
                    route.kept = false;
                }
                None => s.routes.push(Route {
                    from,
                    to,
                    ticks: spec.ticks,
                    both_ways: spec.both_ways,
                    open: spec.open,
                    gate: Vec::new(),
                    kept: false,
                }),
            }
        }
        s.index();
        let mut added = Vec::new();
        for spec in &self.spec.entities {
            let id = Id::parse(&spec.id).expect("checked");
            if s.by_id.contains_key(&id) {
                continue;
            }
            let mut stock = Vec::new();
            for (resource, amount) in &spec.stock {
                let resource = find(&s.tables.resources, resource);
                put_held(&mut stock, resource, held(&[], resource) + amount);
                s.ledger.start[resource as usize] += amount;
            }
            let mut fields = Vec::new();
            for (field, value) in &spec.fields {
                let field = s.tables.words.add(&Id::parse(field).expect("checked"));
                put_field(&mut fields, field, Some(value.clone()));
            }
            let home = find(&s.tables.regions, &spec.home);
            s.by_id.insert(id.clone(), s.entities.len() as u32);
            added.push((s.entities.len(), spec));
            s.entities.push(Arc::new(Entity {
                name: match spec.name.trim() {
                    "" => id.readable(),
                    name => name.to_string(),
                },
                id,
                kind: find(&s.tables.kinds, &spec.kind),
                home,
                place: Place::In(home),
                owner: 1,
                revision: 0,
                born: s.tick,
                died: None,
                stock,
                fields,
                relations: Vec::new(),
                known: Vec::new(),
                life: Default::default(),
            }));
        }
        for (at, spec) in added {
            for relation in &spec.relations {
                let to = s.by_id[&Id::parse(&relation.to).expect("checked")];
                let word = s
                    .tables
                    .words
                    .add(&Id::parse(&relation.relation).expect("checked"));
                s.change(at as u32)
                    .relations
                    .push(((to, word), relation.value));
            }
            let relations = &mut s.change(at as u32).relations;
            relations.sort_unstable();
            relations.dedup_by_key(|(key, _)| *key);
        }
        s.index();
        self.settle_creatures()?;
        self.start_rules();
        Ok(())
    }

    /// Sets each rule going in each of its regions. One that was running
    /// already keeps its place in its wait.
    fn start_rules(&mut self) {
        let now = self.s.tick;
        let old_timers: FxHashMap<(u32, u32), (i64, i64)> = self
            .s
            .timers
            .iter()
            .map(|t| ((t.rule, t.region), (t.every, t.next)))
            .chain(self.s.regions.iter().enumerate().flat_map(|(at, r)| {
                r.steady
                    .iter()
                    .map(move |steady| ((steady.rule, at as u32), (steady.every, steady.next)))
            }))
            .collect();
        let old_waits: FxHashMap<(u32, u32), Waiting> = self
            .s
            .waiting
            .iter()
            .map(|w| ((w.rule, w.region), *w))
            .collect();
        self.s.timers.clear();
        self.s.waiting.clear();
        for region in 0..self.rules.listens.len() {
            self.s.regions[region].steady.clear();
            let at = region as u32;
            for place in self.rules.listens[region].every.clone() {
                let rule = &self.rules.rules[place as usize];
                let Trigger::Every { ticks, offset } = rule.trigger else {
                    continue;
                };
                let next = match old_timers.get(&(rule.id, at)) {
                    Some((every, next)) if *every == ticks && *next > now => *next,
                    _ => {
                        let first = if offset > 0 { offset } else { ticks };
                        if first > now {
                            first
                        } else {
                            first + ((now - first) / ticks + 1) * ticks
                        }
                    }
                };
                if self.rules.listens[region].laws.contains(&place) {
                    let law = rule.law.expect("only steady rules are laws");
                    self.s.regions[region].steady.push(Steady {
                        rule: rule.id,
                        place,
                        resource: law.resource,
                        change: law.change,
                        every: ticks,
                        phase: rule.phase,
                        next,
                    });
                } else {
                    self.s.timers.push(Timer {
                        rule: rule.id,
                        place,
                        region: at,
                        next,
                        every: ticks,
                    });
                }
            }
            for place in self.rules.listens[region].random.clone() {
                let rule = &self.rules.rules[place as usize];
                let wait = match old_waits.get(&(rule.id, at)) {
                    Some(old) => Waiting { place, ..*old },
                    None => Waiting {
                        rule: rule.id,
                        place,
                        region: at,
                        rate: 0,
                        left: first_wait(self.s.seed, rule.hash, self.s.tables.regions.get(at), 0),
                        since: now,
                        runs: 0,
                    },
                };
                self.s.waiting.push(wait);
            }
        }
        self.watch_rates();
        for wait in 0..self.s.waiting.len() {
            self.rate(wait as u32, now, false);
        }
    }

    /// Files each random wait under the regions its rate reads.
    fn watch_rates(&mut self) {
        self.rates = vec![Vec::new(); self.s.regions.len()];
        self.waiting_gen.resize(self.s.waiting.len(), 0);
        for (at, wait) in self.s.waiting.iter().enumerate() {
            let rule = &self.rules.rules[wait.place as usize];
            if let Trigger::Random(rate) = &rule.trigger
                && rate.constant().is_some()
            {
                continue;
            }
            self.rates[wait.region as usize].push(at as u32);
            for region in &rule.footprint.regions {
                if *region != wait.region {
                    self.rates[*region as usize].push(at as u32);
                }
            }
        }
    }

    fn fill_calendar(&mut self) {
        self.calendar = Calendar::new(self.strategy, self.s.tick);
        self.material_laws =
            self.s.materials.is_some() && self.rules.listens.iter().any(|r| !r.laws.is_empty());
        self.watch_rates();
        for slot in 0..self.s.timers.len() {
            self.calendar
                .push(timer_due(&self.s.timers, &self.rules, slot));
        }
        for wait in 0..self.s.waiting.len() {
            self.push_wait(wait as u32);
        }
        for (slot, gen_, event) in self.s.events.slots() {
            if !matches!(&event.what, What::Trip(trip) if trip.waits.is_some()) {
                self.calendar.push(Due {
                    key: event.key,
                    slot,
                    gen_,
                });
            }
        }
    }

    /// Which way the calendar is kept. It costs differently and changes
    /// nothing else.
    pub fn use_strategy(&mut self, strategy: Strategy) {
        self.strategy = strategy;
        self.fill_calendar();
    }

    // ── Rules that change ───────────────────────────────────────────────

    /// Goes on under the project's rules as they are now, from the end of
    /// the current tick. Nothing before it is touched. Answers whether they
    /// were different.
    pub fn adopt(&mut self, spec: &LivingSpec) -> Result<bool, Vec<Problem>> {
        if self.pending_cargo.is_some() {
            return Err(vec![materials::problem(
                "Moving load in progress: wait for solver readback before changing rules".into(),
            )]);
        }
        if self.restored.is_some() {
            return Err(vec![materials::problem(
                "Shared save is still opening: restore the plugin before changing rules".into(),
            )]);
        }
        self.check_materials(spec)
            .map_err(|why| vec![materials::problem(why)])?;
        let words = self.s.tables.words.len();
        let mut tables = self.s.tables.clone();
        let (mut rules, warnings) = compile(spec, &mut tables, &self.providers)?;
        self.warnings = warnings;
        if rules.digest == self.s.rules && *spec == *self.spec {
            return Ok(false);
        }
        // Nobody changes the rules halfway through a tick.
        self.run_to(self.s.last.0);
        // A waiting command can introduce a field after the preflight.
        if self.s.materials.is_some() && self.s.tables.words.len() != words {
            tables = self.s.tables.clone();
            (rules, self.warnings) = compile(spec, &mut tables, &self.providers)?;
        }
        self.note_cut();
        self.log.push(Logged::Rules {
            tick: self.s.tick,
            spec: Box::new(spec.clone()),
        });
        if rules.digest == self.s.rules {
            // Names and limits, which change nothing that happens.
            self.limits = spec.limits.clone();
            self.spec = Arc::new(spec.clone());
            return Ok(false);
        }
        self.settle_all();
        self.s.tables = tables;
        let from = std::mem::replace(&mut self.s.rules, rules.digest.clone());
        self.s.epochs.push(Epoch {
            tick: self.s.tick,
            what: Turn::NewRules {
                from,
                to: rules.digest.clone(),
            },
        });
        self.rules = rules;
        self.limits = spec.limits.clone();
        self.spec = Arc::new(spec.clone());
        self.s.refused.clear();
        if let Err(why) = self.settle_in() {
            // Everything it could trip over was checked when it compiled.
            self.material_trouble = why;
        }
        self.fill_calendar();
        // A gate may have more room than it did.
        for region in 0..self.s.regions.len() {
            let ids = std::mem::take(&mut self.s.regions[region].gate);
            let now = Key {
                tick: self.s.tick,
                round: self.s.last.1,
                phase: Phase::Tell,
                region: region as u32,
                class: u8::MAX,
                from: 0,
                number: 0,
            };
            self.wake(ids, &now);
        }
        Ok(true)
    }

    // ── Time ────────────────────────────────────────────────────────────

    pub fn tick(&self) -> i64 {
        self.s.tick
    }

    pub fn clock(&self) -> i64 {
        self.s.clock
    }

    pub fn behind(&self) -> i64 {
        self.s.clock - self.s.tick
    }

    /// Nothing is left to do before the clock moves on.
    pub fn settled(&mut self) -> bool {
        self.behind() == 0 && !self.calendar.waits(self.s.clock)
    }

    /// Moves the clock on. The world catches up in [`World::run`]. Refuses
    /// past the limit it may fall behind, so time slows down instead of
    /// piling up. Answers how many of the ticks it took.
    pub fn pass(&mut self, ticks: i64) -> i64 {
        self.pass_with_limit(ticks, self.limits.behind)
    }

    /// A coupled provider can commit at most one boundary per solve. While
    /// one waits, count subsequent intervals as held instead of permanent debt.
    pub fn pass_fixed(&mut self, ticks: i64) -> i64 {
        let paired = self
            .spec
            .materials
            .as_ref()
            .is_some_and(|f| !f.checkpoint_plugin.is_empty());
        self.pass_with_limit(ticks, if paired { 1 } else { self.limits.behind })
    }

    fn pass_with_limit(&mut self, ticks: i64, limit: i64) -> i64 {
        if self.restored.is_some() {
            return 0;
        }
        let room = (limit - self.behind()).max(0);
        let taken = ticks.clamp(0, room).min(i64::MAX / 4 - self.s.clock);
        self.s.clock += taken;
        self.held = self.held.saturating_add((ticks - taken).max(0));
        taken
    }

    /// How many ticks the clock waited for the world since it was opened.
    pub fn held(&self) -> i64 {
        self.held
    }

    /// Counts time spent away, as far as the project lets it. Tell it the
    /// time on the wall first, with [`World::see`].
    pub fn away(&mut self, ticks: i64) -> i64 {
        let clock = &self.spec.clock;
        if !clock.away || ticks <= 0 {
            return 0;
        }
        let owed = if self.s.materials.is_some() {
            self.behind()
        } else {
            0
        };
        let taken = ticks
            .min((clock.away_limit - owed).max(0))
            .min((i64::MAX / 4 - self.s.clock).max(0));
        let dropped = ticks - taken;
        self.note_cut();
        self.go_away(self.s.tick, taken, dropped);
        self.log.push(Logged::Away {
            tick: self.s.tick,
            ticks: taken,
            dropped,
            seen: self.s.seen,
        });
        taken
    }

    /// Notes the time on the wall, in seconds, and answers how many passed
    /// since the last note. A clock set back counts as none.
    pub fn see(&mut self, now: i64) -> i64 {
        let was = std::mem::replace(&mut self.s.seen, now);
        if was == 0 {
            0
        } else {
            now.saturating_sub(was).max(0)
        }
    }

    fn go_away(&mut self, tick: i64, ticks: i64, dropped: i64) {
        self.s.clock += ticks;
        self.s.epochs.push(Epoch {
            tick,
            what: Turn::Away { ticks, dropped },
        });
    }

    /// Runs what is due, in order, until the world reaches its clock or
    /// `go_on` says stop. It asks between events, never inside one, and
    /// stopping early changes when things are worked out and nothing else.
    pub fn run(&mut self, go_on: impl FnMut(u64) -> bool) -> Progress {
        self.run_through(self.s.clock, Ok(None), go_on)
    }

    /// Bound drives need a physics step for every accepted interval. Events
    /// at the same tick may still run while the budget allows.
    pub fn run_fixed_step(&mut self, playing: bool, go_on: impl FnMut(u64) -> bool) -> Progress {
        self.run_fixed_at_sites(playing, Ok(None), go_on)
    }

    /// For the fixed-step host only. Observe all terrain sites at the installed
    /// frontier before a step. A missing observation holds the whole interval.
    pub fn run_fixed_at_sites(
        &mut self,
        playing: bool,
        sites: Result<Option<u32>, String>,
        go_on: impl FnMut(u64) -> bool,
    ) -> Progress {
        let end = if self
            .spec
            .materials
            .as_ref()
            .is_some_and(|f| !f.bindings.is_empty() || !f.checkpoint_plugin.is_empty())
        {
            self.s.clock.min(self.s.tick + i64::from(playing))
        } else {
            self.s.clock
        };
        if playing
            && self
                .spec
                .materials
                .as_ref()
                .is_some_and(|f| !f.sites.is_empty())
            && self
                .pending_cargo
                .as_ref()
                .is_some_and(|p| sites.as_ref().ok().copied().flatten() != Some(p.change.site_mask))
        {
            // Nothing moved while waiting for the body. Re-plan from the old cut.
            self.pending_cargo = None;
        }
        self.run_through(end, sites, go_on)
    }

    fn run_through(
        &mut self,
        end: i64,
        sites: Result<Option<u32>, String>,
        mut go_on: impl FnMut(u64) -> bool,
    ) -> Progress {
        let mut events = 0;
        loop {
            if self.pending_cargo.is_some() || !go_on(events) {
                break;
            }
            // Coupled worlds cross one interval at a time, before the next Weather phase.
            let through = if self.s.materials.is_some() {
                self.s.tick
            } else {
                end
            };
            let Some(due) = self.pop(through) else {
                if self.s.materials.is_some() && self.s.tick < end {
                    let sample = match &sites {
                        Ok(mask) => *mask,
                        Err(why) => {
                            self.material_trouble.clone_from(why);
                            break;
                        }
                    };
                    match self.s.advance_field(&mut self.rules.controls, sample) {
                        Ok(Some(proposal)) => {
                            self.pending_cargo = Some(proposal);
                            self.material_trouble.clear();
                        }
                        Ok(None) => {
                            self.material_trouble.clear();
                            events += 1;
                            continue;
                        }
                        Err(why) => self.material_trouble = why,
                    }
                    break;
                }
                if self.s.tick < end {
                    self.s.tick = end;
                }
                break;
            };
            if self.handle(due) {
                events += 1;
            }
        }
        if self.material_laws && events != 0 {
            self.settle_all();
        }
        Progress {
            events,
            behind: self.behind(),
        }
    }

    pub fn pending_cargo(&self) -> Option<&super::checkpoint::CargoChange> {
        self.pending_cargo.as_ref().map(|p| &p.change)
    }

    pub(super) fn pending_field(&self) -> Option<&crate::matter::Field> {
        self.pending_cargo.as_ref().map(|p| &p.trial)
    }

    /// Only the fixed-step host may call this after checking the installed member receipt.
    pub fn accept_cargo(&mut self, change: &super::checkpoint::CargoChange) -> Result<(), String> {
        if self.pending_cargo() != Some(change) || self.s.tick as u64 + 1 != change.tick {
            return Err("Stale moving load: confirm only the currently pending interval".into());
        }
        let pending = self.pending_cargo.take().unwrap();
        Arc::make_mut(self.s.materials.as_mut().unwrap()).field = pending.trial;
        self.s.publish_interval();
        if self.material_laws {
            self.settle_all();
        }
        Ok(())
    }

    /// [`World::run`] to the end, or to the next required external receipt.
    pub fn catch_up(&mut self) -> Progress {
        self.run(|_| true)
    }

    /// Works out everything up to the end of `tick`, wherever the clock is.
    fn run_to(&mut self, tick: i64) {
        let to = tick.max(self.s.tick);
        let clock = std::mem::replace(&mut self.s.clock, to);
        self.catch_up();
        self.s.clock = clock.max(to);
    }

    /// Canceled entries don't count against a material command's budget on replay.
    fn pop(&mut self, through: i64) -> Option<Due> {
        loop {
            let due = self.calendar.pop(through)?;
            if self.s.materials.is_none()
                || match due.key.class {
                    TIMER => true,
                    RANDOM => self.waiting_gen[due.slot as usize] == due.gen_,
                    _ => self.s.events.get(due.slot, due.gen_).is_some(),
                }
            {
                return Some(due);
            }
        }
    }

    fn handle(&mut self, due: Due) -> bool {
        let key = due.key;
        match key.class {
            TIMER => {
                let timer = self.s.timers[due.slot as usize];
                self.reached(&key);
                self.fire(timer.place, timer.region, &key, None, 0, 0, None);
                self.s.timers[due.slot as usize].next += timer.every;
                self.calendar
                    .push(timer_due(&self.s.timers, &self.rules, due.slot as usize));
            }
            RANDOM => {
                if self.waiting_gen[due.slot as usize] != due.gen_ {
                    return false;
                }
                let wait = self.s.waiting[due.slot as usize];
                self.reached(&key);
                let rule = &self.rules.rules[wait.place as usize];
                let runs = wait.runs + 1;
                let left = first_wait(
                    self.s.seed,
                    rule.hash,
                    self.s.tables.regions.get(wait.region),
                    runs,
                );
                let slot = &mut self.s.waiting[due.slot as usize];
                (slot.runs, slot.left, slot.since) = (runs, left, key.tick);
                // The next wait is on the calendar before its rule runs, so
                // a rate it changes is taken up like any other.
                self.waiting_gen[due.slot as usize] += 1;
                self.push_wait(due.slot);
                self.rate(due.slot, key.tick, true);
                self.fire(wait.place, wait.region, &key, None, 0, 0, None);
            }
            _ => {
                if self.s.events.get(due.slot, due.gen_).is_none() {
                    return false;
                }
                self.reached(&key);
                self.happen(due.slot, &key);
            }
        }
        self.s.accepted();
        true
    }

    fn reached(&mut self, key: &Key) {
        self.s.last = (key.tick, key.round);
        // Everything before this tick is over.
        self.s.tick = self.s.tick.max(key.tick - 1);
    }

    fn happen(&mut self, slot: u32, key: &Key) {
        let event = self.s.events.at(slot).expect("checked");
        let (id, depth) = (event.id, event.depth);
        match &event.what {
            What::Trip(trip) => {
                let (who, cargo, to) = (trip.who, trip.cargo, trip.to);
                let start = Start {
                    key: *key,
                    region: to,
                    them: who,
                    amount: cargo.map_or(0, |(_, amount)| amount),
                    depth,
                    cause: Some(id),
                    hash: 0,
                };
                let mut tx = Tx::new(
                    &mut self.s,
                    &self.rules,
                    &self.limits,
                    &mut self.scratch,
                    start,
                );
                match tx.arrive(slot) {
                    Some(wait) => {
                        tx.undo();
                        self.hold(slot, wait);
                    }
                    None => {
                        self.commit(&start, By::Arrival, false);
                        for place in self.rules.listens[to as usize].arrival.clone() {
                            let wanted = match self.rules.rules[place as usize].trigger {
                                Trigger::Arrival(Some(resource)) => {
                                    cargo.is_some_and(|(r, _)| r == resource)
                                }
                                _ => true,
                            };
                            if wanted {
                                self.fire(place, to, key, who, start.amount, depth, Some(id));
                            }
                        }
                    }
                }
            }
            What::Signal {
                signal,
                about,
                amount,
            } => {
                let (signal, about, amount) = (*signal, *about, *amount);
                self.finish(slot);
                let region = key.region;
                if let Some(who) = about
                    && matches!(self.s.entities[who as usize].place, Place::Gone(_))
                {
                    self.remember(
                        Entry {
                            tick: key.tick,
                            round: key.round,
                            region,
                            by: By::World,
                            them: None,
                            event: Some(id),
                            cause: None,
                            changes: [Change::TooLate { signal, who }].into(),
                        },
                        &[who],
                    );
                    return;
                }
                let heard: Vec<u32> = self.rules.listens[region as usize]
                    .signal
                    .iter()
                    .filter(|(s, _)| *s == signal)
                    .map(|(_, place)| *place)
                    .collect();
                for place in heard {
                    self.fire(place, region, key, about, amount, depth, Some(id));
                }
            }
            What::Crossed { rule } => {
                let rule = *rule;
                self.finish(slot);
                let place = self.rules.listens[key.region as usize]
                    .stock
                    .iter()
                    .map(|(_, place)| *place)
                    .find(|place| self.rules.rules[*place as usize].id == rule);
                if let Some(place) = place {
                    self.fire(place, key.region, key, None, 0, depth, Some(id));
                }
            }
            What::Again {
                rule,
                them,
                amount,
                left,
            } => {
                let (rule, them, amount, left) = (*rule, *them, *amount, *left);
                self.finish(slot);
                let Some(place) = self
                    .rules
                    .rules
                    .iter()
                    .position(|r| r.id == rule && r.regions.contains(&key.region))
                else {
                    return;
                };
                let start = Start {
                    key: *key,
                    region: key.region,
                    them,
                    amount,
                    depth,
                    cause: Some(id),
                    hash: self.rules.rules[place].hash,
                };
                match them {
                    Some(who) if matches!(self.s.entities[who as usize].place, Place::Gone(_)) => {
                        self.give_up(rule, &start, Refusal::Gone { who });
                    }
                    _ => self.fire_once(place as u32, start, left),
                }
            }
            What::Command(command) => {
                let command = command.clone();
                self.finish(slot);
                self.obey(&command, id, key);
            }
        }
    }

    /// Takes an event that is happening off the list.
    fn finish(&mut self, slot: u32) {
        self.s.events.take(slot);
        self.s.events.release(slot);
    }

    /// Keeps a trip at the gate until what it waits for changes.
    fn hold(&mut self, slot: u32, wait: Wait) {
        let event = self.s.events.at_mut(slot).expect("checked");
        let id = event.id;
        let What::Trip(trip) = &mut event.what else {
            return;
        };
        trip.waits = Some(wait);
        match wait {
            Wait::Route => self.s.routes[trip.route as usize].gate.push(id),
            Wait::Room => self.s.regions[trip.to as usize].gate.push(id),
            // Only a step does that, and only a step undoes it.
            Wait::Held => {}
        }
    }

    /// Lets the trips that can get in now do so, right after `at`. The rest
    /// stay where they are held up: a look that leads nowhere is not a round
    /// of its own.
    fn wake(&mut self, trips: Vec<EventId>, at: &Key) {
        for id in trips {
            let Some(slot) = self.s.events.slot_of_trip(id) else {
                continue;
            };
            let event = self.s.events.at(slot).expect("a trip has a slot");
            let What::Trip(trip) = event.what.clone() else {
                continue;
            };
            if let Some((resource, _)) = trip.cargo {
                settle(&mut self.s, trip.to, resource, at);
            }
            if let Some(wait) = self.s.held_up(&trip) {
                self.hold(slot, wait);
                continue;
            }
            let gen_ = self.s.events.slots[slot as usize].gen_;
            let event = self.s.events.at_mut(slot).expect("a trip has a slot");
            if let What::Trip(trip) = &mut event.what {
                trip.waits = None;
            }
            (event.key.tick, event.key.round) = (at.tick, at.round + 1);
            self.calendar.push(Due {
                key: event.key,
                slot,
                gen_,
            });
        }
    }

    // ── Rules ───────────────────────────────────────────────────────────

    /// Runs a rule in a region: once, or once for each it is for.
    #[allow(clippy::too_many_arguments)]
    fn fire(
        &mut self,
        place: u32,
        region: u32,
        key: &Key,
        them: Option<u32>,
        amount: i64,
        depth: u16,
        cause: Option<EventId>,
    ) {
        let rule = &self.rules.rules[place as usize];
        let start = Start {
            key: *key,
            region,
            them,
            amount,
            depth,
            cause,
            hash: rule.hash,
        };
        let tries = rule.retry.1;
        let Some(kind) = rule.each else {
            self.fire_once(place, start, tries);
            return;
        };
        let crowd: Vec<u32> = self.s.regions[region as usize]
            .here
            .iter()
            .copied()
            .filter(|who| self.s.entities[*who as usize].kind == kind)
            .collect();
        for who in crowd {
            // An earlier one's turn may have sent this one away.
            if self.s.entities[who as usize].place == Place::In(region) {
                self.fire_once(
                    place,
                    Start {
                        them: Some(who),
                        ..start
                    },
                    tries,
                );
            }
        }
    }

    /// `left` is how many more goes it gets if its steps can't happen.
    fn fire_once(&mut self, place: u32, start: Start, left: u32) {
        let rule = &self.rules.rules[place as usize];
        let mut tx = Tx::new(
            &mut self.s,
            &self.rules,
            &self.limits,
            &mut self.scratch,
            start,
        );
        let result = match &rule.body {
            Body::Steps {
                only_if,
                steps,
                otherwise,
            } => run_steps(&mut tx, only_if.as_ref(), steps, otherwise),
            Body::Provider { code, settings } => {
                tx.held_to = Some(&rule.footprint);
                code.run(settings, &mut Call { tx: &mut tx })
            }
        };
        let (id, quiet) = (rule.id, rule.quiet);
        match result {
            Ok(()) => {
                if !self.s.refused.is_empty() {
                    self.s.refused.remove(&(id, start.region));
                }
                self.commit(&start, By::Rule(id), quiet);
            }
            Err(why) => {
                tx.undo();
                let ((after, _), phase) = (rule.retry, rule.phase);
                if after > 0 && left > 0 {
                    self.again(id, phase, &start, after, left - 1);
                } else if after > 0 {
                    self.give_up(id, &start, why.clone());
                }
                self.refuse(id, start.region, start.key.tick, why);
            }
        }
    }

    fn again(&mut self, rule: u32, phase: Phase, start: &Start, after: i64, left: u32) {
        let made = &mut self.s.regions[start.region as usize].made;
        *made += 1;
        let id = EventId {
            from: start.region,
            number: *made,
        };
        let key = Key {
            tick: start.key.tick.saturating_add(after),
            round: 0,
            phase,
            region: start.region,
            class: EVENT,
            from: id.from,
            number: id.number,
        };
        let (slot, gen_) = self.s.events.add(Event {
            id,
            key,
            what: What::Again {
                rule,
                them: start.them,
                amount: start.amount,
                left,
            },
            cause: start.cause,
            depth: 0,
        });
        self.calendar.push(Due { key, slot, gen_ });
    }

    fn give_up(&mut self, rule: u32, start: &Start, why: Refusal) {
        let them = start.them.as_slice().to_vec();
        self.remember(
            Entry {
                tick: start.key.tick,
                round: start.key.round,
                region: start.region,
                by: By::Rule(rule),
                them: start.them,
                event: start.cause,
                cause: None,
                changes: [Change::GaveUp { why: why.into() }].into(),
            },
            &them,
        );
    }

    fn refuse(&mut self, rule: u32, region: u32, tick: i64, why: Refusal) {
        let refused = self
            .s
            .refused
            .entry((rule, region))
            .or_insert_with(|| Refused {
                since: tick,
                last: tick,
                times: 0,
                why: why.clone(),
            });
        refused.last = tick;
        refused.times += 1;
        if refused.why != why {
            refused.why = why;
        }
    }

    /// Makes a transaction's changes final and lets out what they set off.
    fn commit(&mut self, start: &Start, by: By, quiet: bool) {
        let at = (start.key.tick, start.key.round);
        let mut b = std::mem::take(&mut self.scratch);
        for slot in b.moved.drain(..) {
            let gen_ = &mut self.s.events.slots[slot as usize].gen_;
            *gen_ = gen_.wrapping_add(1);
            b.fresh.push(slot);
        }
        // Somebody sent off, stopped and let go in one go sets out once.
        b.fresh.sort_unstable();
        b.fresh.dedup();
        for slot in b.fresh.drain(..) {
            // A step may have called off what an earlier one scheduled.
            if let Some(event) = self.s.events.at(slot)
                && !matches!(&event.what, What::Trip(trip) if trip.waits.is_some())
            {
                self.calendar.push(Due {
                    key: event.key,
                    slot,
                    gen_: self.s.events.slots[slot as usize].gen_,
                });
            }
        }
        for slot in b.freed.drain(..) {
            self.s.events.release(slot);
        }
        for (id, trip) in b.ungate.drain(..) {
            self.s.routes[trip.route as usize]
                .gate
                .retain(|other| *other != id);
            self.s.regions[trip.to as usize]
                .gate
                .retain(|other| *other != id);
        }
        for who in b.entities.drain(..) {
            self.s.change(who).revision += 1;
        }
        for message in b.notices.drain(..) {
            self.s.noticed += 1;
            self.s.notices.push_back(Notice {
                number: self.s.noticed,
                tick: at.0,
                region: start.region,
                message,
                them: start.them,
            });
            if self.s.notices.len() > NOTICES {
                self.s.notices.pop_front();
            }
        }
        if !quiet && !b.changes.is_empty() && self.limits.history > 0 {
            let mut about: Vec<u32> = start.them.into_iter().collect();
            for change in &b.changes {
                about.extend(match change {
                    Change::Stock {
                        of: Holder::Entity(who),
                        ..
                    }
                    | Change::Field {
                        of: Holder::Entity(who),
                        ..
                    } => Some(*who),
                    Change::Left { who, .. } | Change::Arrived { who, .. } => *who,
                    Change::Spawned { who }
                    | Change::Body { who, .. }
                    | Change::Retired { who, .. }
                    | Change::Learned { who, .. }
                    | Change::Related { who, .. } => Some(*who),
                    _ => None,
                });
            }
            about.sort_unstable();
            about.dedup();
            self.remember(
                Entry {
                    tick: at.0,
                    round: at.1,
                    region: start.region,
                    by,
                    them: start.them,
                    event: start.cause,
                    cause: None,
                    changes: b.changes.drain(..).collect(),
                },
                &about,
            );
        }
        for route in b.routes.drain(..) {
            if self.s.routes[route as usize].open {
                let ids = std::mem::take(&mut self.s.routes[route as usize].gate);
                self.wake(ids, &start.key);
            }
        }
        for (region, resource, was) in b.watched.drain(..) {
            self.crossed(start, region, resource, was);
        }
        for region in b.regions.drain(..) {
            let here = &mut self.s.regions[region as usize];
            here.revision += 1;
            if !here.gate.is_empty() {
                let ids = std::mem::take(&mut here.gate);
                self.wake(ids, &start.key);
            }
            for i in 0..self.rates[region as usize].len() {
                let wait = self.rates[region as usize][i];
                self.rate(wait, at.0, true);
            }
        }
        self.scratch = b;
    }

    /// Lets the rules that watch a stock know it crossed their line.
    fn crossed(&mut self, start: &Start, region: u32, resource: u32, was: i64) {
        let now = self.s.regions[region as usize].stock[resource as usize];
        for i in 0..self.rules.listens[region as usize].stock.len() {
            let (watched, place) = self.rules.listens[region as usize].stock[i];
            let rule = &self.rules.rules[place as usize];
            let Trigger::Stock { below, amount, .. } = rule.trigger else {
                continue;
            };
            let past = |stock: i64| {
                if below {
                    stock < amount
                } else {
                    stock >= amount
                }
            };
            if watched != resource || past(was) || !past(now) {
                continue;
            }
            if start.depth >= DEEPEST {
                let id = rule.id;
                self.refuse(id, region, start.key.tick, Refusal::Loop);
                continue;
            }
            let (id, phase) = (rule.id, rule.phase);
            let made = &mut self.s.regions[region as usize].made;
            *made += 1;
            let event = EventId {
                from: region,
                number: *made,
            };
            let key = Key {
                tick: start.key.tick,
                round: start.key.round + 1,
                phase,
                region,
                class: EVENT,
                from: event.from,
                number: event.number,
            };
            let (slot, gen_) = self.s.events.add(Event {
                id: event,
                key,
                what: What::Crossed { rule: id },
                cause: start.cause,
                depth: start.depth + 1,
            });
            self.calendar.push(Due { key, slot, gen_ });
        }
    }

    /// Works out a random rule's rate again. The wait so far counts at the
    /// rate it had, and the new one takes over from the next tick.
    fn rate(&mut self, at: u32, tick: i64, live: bool) {
        let wait = self.s.waiting[at as usize];
        let rule = &self.rules.rules[wait.place as usize];
        let Trigger::Random(formula) = &rule.trigger else {
            return;
        };
        let start = Start {
            key: Key {
                tick,
                round: u32::MAX,
                phase: Phase::Tell,
                region: wait.region,
                class: u8::MAX,
                from: 0,
                number: 0,
            },
            region: wait.region,
            them: None,
            amount: 0,
            depth: 0,
            cause: None,
            hash: rule.hash,
        };
        let id = rule.id;
        let mut scratch = Scratch::default();
        let rate =
            Tx::new(&mut self.s, &self.rules, &self.limits, &mut scratch, start).eval(formula);
        let rate = match rate {
            Ok(rate) => rate.clamp(0, MOST_RATE),
            Err(why) => {
                self.refuse(id, wait.region, tick, why);
                0
            }
        };
        if rate == wait.rate {
            return;
        }
        let used = spent(wait.rate, tick - wait.since);
        if live && used >= u128::from(wait.left) {
            // It comes up this very tick, at the old rate.
            return;
        }
        let slot = &mut self.s.waiting[at as usize];
        slot.left -= used.min(u128::from(wait.left)) as u64;
        slot.rate = rate;
        slot.since = tick;
        if live {
            self.waiting_gen[at as usize] += 1;
            self.push_wait(at);
        }
    }

    fn push_wait(&mut self, at: u32) {
        let wait = self.s.waiting[at as usize];
        if wait.rate <= 0 {
            return;
        }
        let per_tick = u128::from(wait.rate as u64) << 32;
        let ticks = u128::from(wait.left).div_ceil(per_tick).max(1);
        // Longer than any world lasts.
        if ticks > 1 << 60 {
            return;
        }
        self.calendar.push(Due {
            key: Key {
                tick: wait.since + ticks as i64,
                round: 0,
                phase: self.rules.rules[wait.place as usize].phase,
                region: wait.region,
                class: RANDOM,
                from: wait.place,
                number: 0,
            },
            slot: at,
            gen_: self.waiting_gen[at as usize],
        });
    }

    fn remember(&mut self, entry: Entry, about: &[u32]) {
        let (limit, lives) = (self.limits.history, self.limits.life);
        if limit == 0 {
            return;
        }
        let entry = Arc::new(entry);
        let region = entry.region as usize;
        for who in about.iter().filter(|_| lives > 0) {
            let life = &mut self.s.change(*who).life;
            while life.len() >= lives {
                life.pop_front();
            }
            life.push_back(entry.clone());
        }
        let history = Arc::make_mut(&mut self.s.history[region]);
        while history.len() >= limit {
            history.pop_front();
            self.s.forgotten[region] += 1;
        }
        history.push_back(entry);
    }

    // ── Commands ────────────────────────────────────────────────────────

    fn command_round(&self, tick: i64, from: &str) -> Option<u32> {
        let mut after = if self.s.last.0 == tick {
            self.s.last.1
        } else {
            0
        };
        // Region sorts before sequence. A queued valve write must precede
        // the same sender's next command even when its region sorts later.
        if self.s.materials.is_some()
            && let Some((_, previous)) = self
                .s
                .senders
                .get(from)
                .and_then(|s| s.receipts.last_key_value())
            && previous.outcome == Outcome::Waiting
        {
            let event = self.s.events.iter().find(|e| e.id == previous.event)?;
            if event.key.tick != tick {
                return None;
            }
            after = after.max(event.key.round);
        }
        after.checked_add(1)
    }

    /// Asks the world for something. It happens at the moment the world has
    /// got to, which is what whoever asks can see, however far ahead the
    /// clock is. Only in the middle of a crowded tick does it wait a turn.
    pub fn ask(&mut self, mut command: CommandSpec) -> Answer {
        if self.restored.is_some() {
            return Answer::Invalid(
                "Shared save is still opening: restore its plugin before sending commands".into(),
            );
        }
        command.from = command.from.trim().to_string();
        command.once = command.once.trim().to_string();
        if command.from.is_empty() {
            return Answer::Invalid("Nobody is asking: say who, in from".to_string());
        }
        let asked = fingerprint(&command, self.s.materials.is_some());
        let sender = self.s.senders.get(&command.from);
        if !command.once.is_empty()
            && let Some(receipt) = self.s.once.get(&command.once)
        {
            if self.s.materials.is_some()
                && (receipt.asked != asked
                    || sender
                        .and_then(|s| s.receipts.get(&command.number))
                        .is_some_and(|r| r.event != receipt.event))
            {
                return Answer::Reused;
            }
            return Answer::Again(receipt.clone());
        }
        if command.number == 0 {
            command.number = sender.map_or(1, |s| s.next.max(1));
        }
        if let Some(sender) = sender {
            if let Some(receipt) = sender.receipts.get(&command.number) {
                return if receipt.asked == asked {
                    Answer::Again(receipt.clone())
                } else {
                    Answer::Reused
                };
            }
            // A missing lower sequence cannot undo a later valve setting.
            if command.number <= sender.floor
                || (self.s.materials.is_some() && command.number < sender.next)
            {
                return Answer::Expired;
            }
        }
        if command.number == u64::MAX || self.s.commands == u64::MAX {
            return Answer::Invalid(
                "Command counter exhausted: use a new sender or start a new world".into(),
            );
        }
        if self.pending_cargo.is_some() {
            return Answer::Invalid("Moving load in progress: retry after solver readback".into());
        }
        if let Err(message) = self.check(&command) {
            return Answer::Invalid(message);
        }
        let tick = self.s.tick.max(self.s.last.0);
        let Some(round) = self.command_round(tick, &command.from) else {
            return Answer::Invalid(
                "Command order is unavailable: restore a complete world or start a new one".into(),
            );
        };
        let number = self.s.commands + 1;
        let caught_up = self.s.tick >= self.s.clock;
        self.note_cut();
        self.log.push(Logged::Command {
            tick,
            round,
            number,
            command: command.clone(),
        });
        let (from, seq, once) = (command.from.clone(), command.number, command.once.clone());
        self.queue(tick, round, number, command);
        // Whatever is left of the round before comes first, as far as an
        // answer right now is worth.
        for _ in 0..AT_ONCE {
            let Some(due) = self.pop(tick) else {
                break;
            };
            let mine = due.key.from == COMMANDS && due.key.number == number;
            self.handle(due);
            if mine {
                break;
            }
        }
        if caught_up {
            self.s.tick = self.s.clock;
        }
        if self.material_laws {
            self.settle_all();
        }
        let receipt = if once.is_empty() {
            self.s.senders[&from].receipts.get(&seq)
        } else {
            self.s.once.get(&once)
        };
        Answer::Did(receipt.expect("it was just written").clone())
    }

    fn check(&mut self, command: &CommandSpec) -> Result<(), String> {
        let region = Id::parse(&command.region)?;
        if self.s.region(&region).is_none() {
            return Err(format!(
                "There's no region called \"{region}\": add it or pick another"
            ));
        }
        if !command.who.trim().is_empty() {
            let who = Id::parse(&command.who)?;
            if self.s.entity(&who).is_none() {
                return Err(format!(
                    "There's no entity called \"{who}\": check the name"
                ));
            }
        }
        if command.steps.is_empty() {
            return Err("It asks for nothing: add a step".to_string());
        }
        let by_id = &self.s.by_id;
        compile_command(
            &mut self.s.tables,
            &|id| by_id.contains_key(id),
            command,
            false,
        )
        .map(drop)
    }

    fn queue(&mut self, tick: i64, round: u32, number: u64, command: CommandSpec) {
        self.s.commands = self.s.commands.max(number);
        let id = EventId {
            from: COMMANDS,
            number,
        };
        let region = Id::parse(&command.region)
            .ok()
            .and_then(|id| self.s.region(&id))
            .unwrap_or(0);
        self.write_receipt(
            &command,
            Receipt {
                event: id,
                asked: fingerprint(&command, self.s.materials.is_some()),
                outcome: Outcome::Waiting,
            },
        );
        let key = Key {
            tick,
            round,
            phase: Phase::Weather,
            region,
            class: EVENT,
            from: COMMANDS,
            number,
        };
        let (slot, gen_) = self.s.events.add(Event {
            id,
            key,
            what: What::Command(command.into()),
            cause: None,
            depth: 0,
        });
        self.calendar.push(Due { key, slot, gen_ });
    }

    fn write_receipt(&mut self, command: &CommandSpec, receipt: Receipt) {
        if !command.once.is_empty() {
            self.s.once.insert(command.once.clone(), receipt.clone());
        }
        let sender = self.s.senders.entry(command.from.clone()).or_default();
        sender.next = sender.next.max(command.number + 1);
        let pending = receipt.outcome == Outcome::Waiting;
        sender.receipts.insert(command.number, receipt);
        let mut keep = self.limits.receipts.max(1);
        if self.s.materials.is_some() && sender.receipts.len() > keep {
            // A backlog must not evict the last completed answer.
            if pending {
                return;
            }
            let waiting = sender
                .receipts
                .values()
                .rev()
                .take_while(|r| r.outcome == Outcome::Waiting)
                .count();
            keep = keep.saturating_add(waiting);
        }
        while sender.receipts.len() > keep {
            // One still waiting is never forgotten.
            let oldest = sender
                .receipts
                .iter()
                .find(|(_, r)| r.outcome != Outcome::Waiting)
                .map(|(number, _)| *number);
            let Some(oldest) = oldest else { break };
            sender.receipts.remove(&oldest);
            sender.floor = sender.floor.max(oldest);
        }
    }

    fn obey(&mut self, command: &CommandSpec, id: EventId, key: &Key) {
        let outcome = match self.try_command(command, id, key) {
            Ok(()) => Outcome::Done { tick: key.tick },
            Err(why) => Outcome::Refused {
                tick: key.tick,
                why,
            },
        };
        self.write_receipt(
            command,
            Receipt {
                event: id,
                asked: fingerprint(command, self.s.materials.is_some()),
                outcome,
            },
        );
    }

    fn try_command(&mut self, command: &CommandSpec, id: EventId, key: &Key) -> Result<(), String> {
        let request = {
            let by_id = &self.s.by_id;
            compile_command(
                &mut self.s.tables,
                &|id| by_id.contains_key(id),
                command,
                true,
            )?
        };
        let them = match command.who.trim() {
            "" => None,
            who => {
                let who = Id::parse(who)?;
                Some(
                    self.s
                        .entity(&who)
                        .ok_or_else(|| format!("Nobody is called \"{who}\""))?,
                )
            }
        };
        let stale = command
            .seen_region
            .is_some_and(|seen| seen != self.s.regions[key.region as usize].revision)
            || command.seen_owner.is_some_and(|seen| {
                them.is_none_or(|who| self.s.entities[who as usize].owner != seen)
            });
        if stale {
            return Err(Refusal::Stale.explain(&self.s));
        }
        let start = Start {
            key: *key,
            region: key.region,
            them,
            amount: 0,
            depth: 0,
            cause: Some(id),
            hash: 0x6b6e_6173,
        };
        let mut tx = Tx::new(
            &mut self.s,
            &self.rules,
            &self.limits,
            &mut self.scratch,
            start,
        );
        let result = match &request.only_if {
            Some(only_if) => match tx.eval(only_if) {
                Ok(0) => Err(Refusal::Said("Its condition isn't true".to_string())),
                Ok(_) => request.steps.iter().try_for_each(|step| tx.run(step)),
                Err(why) => Err(why),
            },
            None => request.steps.iter().try_for_each(|step| tx.run(step)),
        };
        match result {
            Ok(()) => {
                self.commit(&start, By::Command(command.from.clone()), false);
                Ok(())
            }
            Err(why) => {
                tx.undo();
                Err(why.explain(&self.s))
            }
        }
    }

    // ── Saving ──────────────────────────────────────────────────────────

    /// What was accepted since the last call, for the journal.
    pub fn take_log(&mut self) -> Vec<Logged> {
        std::mem::take(&mut self.log)
    }

    /// A control can be asked between two events at the same tick.
    fn note_cut(&mut self) {
        if self.s.materials.is_some() {
            let cut = self.mark(false);
            self.log.push(cut);
        }
    }

    /// A journal line for where the world has got to.
    pub fn mark(&mut self, digest: bool) -> Logged {
        Logged::Clock {
            clock: self.s.clock,
            tick: self.s.tick,
            cursor: self.s.cursor(),
            half: self.calendar.waits(self.s.tick),
            digest: if digest && (self.s.materials.is_some() || self.settled()) {
                self.digest()
            } else {
                String::new()
            },
            seen: self.s.seen,
        }
    }

    /// Puts back what a journal says came after this save. Every line lands
    /// at the moment it had, and a digest that comes out different means
    /// something here isn't what it was.
    pub fn replay(&mut self, log: &[Logged]) -> Result<(), String> {
        if self.s.is_paired() && !log.is_empty() {
            return Err(
                "A Living journal cannot replay plugin physics: restore the full shared save"
                    .into(),
            );
        }
        for line in log {
            match line {
                Logged::Command {
                    tick,
                    round,
                    number,
                    command,
                } => {
                    if self.s.commands.checked_add(1) != Some(*number) || *tick < self.s.tick {
                        return Err(format!(
                            "command {number} doesn't follow what came before it"
                        ));
                    }
                    if self.s.materials.is_some() {
                        if command.number == 0
                            || *tick != self.s.tick
                            || self.command_round(*tick, &command.from) != Some(*round)
                            || !matches!(self.ask(command.clone()), Answer::Did(_))
                        {
                            return Err("A control doesn't follow the saved events: restore the whole world".into());
                        }
                    } else {
                        self.s.clock = self.s.clock.max(*tick);
                        self.queue(*tick, *round, *number, command.clone());
                    }
                }
                Logged::Away {
                    tick,
                    ticks,
                    dropped,
                    seen,
                } => {
                    if self.s.materials.is_some()
                        && (!self.spec.clock.away
                            || *tick != self.s.tick
                            || *ticks < 0
                            || *dropped < 0
                            || *ticks > (self.spec.clock.away_limit - self.behind()).max(0)
                            || *ticks > i64::MAX / 4 - self.s.clock)
                    {
                        return Err("Invalid time away: restore the complete journal".into());
                    }
                    self.go_away(*tick, *ticks, *dropped);
                    self.s.seen = *seen;
                }
                Logged::Rules { tick, spec } => {
                    if self.s.materials.is_some() && *tick != self.s.tick {
                        return Err(
                            "Rules do not follow the accepted tick: restore the complete journal"
                                .into(),
                        );
                    }
                    self.run_to(*tick);
                    self.adopt(spec).map_err(|_| {
                        "the rules it changed to don't run any more: an engine plugin it uses is missing"
                            .to_string()
                    })?;
                }
                Logged::Clock {
                    clock,
                    tick,
                    cursor,
                    half,
                    digest,
                    seen,
                } => {
                    if *clock < self.s.clock || tick > clock || *tick < self.s.tick {
                        return Err("its clock runs backwards".to_string());
                    }
                    match (self.s.cursor(), cursor) {
                        (Some(now), Some(end)) if *end >= now && *clock <= i64::MAX / 4 => {
                            self.s.clock = *tick;
                            self.run(|n| n < *end - now);
                            if self.s.tick != *tick || self.s.cursor() != *cursor {
                                return Err(
                                    "Missing material events: restore the complete journal".into(),
                                );
                            }
                        }
                        (None, None) => {
                            // What comes next may belong in the rest of that tick.
                            let over = tick - i64::from(*half);
                            if over > self.s.tick || !half {
                                self.run_to(over);
                            }
                        }
                        _ => {
                            return Err(
                                "Mismatched material cursor: restore the complete journal".into()
                            );
                        }
                    }
                    self.s.clock = *clock;
                    self.s.seen = *seen;
                    if !digest.is_empty() && *digest != self.digest() {
                        return Err(format!(
                            "tick {tick} comes out differently than it did: an engine plugin or this version of the engine works it out another way"
                        ));
                    }
                }
            }
        }
        self.log.clear();
        Ok(())
    }

    pub fn save(&mut self) -> Saved {
        self.settle_all();
        // What can be worked out again isn't copied: the game waits for this.
        let by_id = std::mem::take(&mut self.s.by_id);
        let events = std::mem::take(&mut self.s.events);
        let mut state = self.s.clone();
        state.events = events.bare();
        (self.s.by_id, self.s.events) = (by_id, events);
        Saved {
            state,
            spec: self.spec.clone(),
            participant: None,
        }
    }

    /// Works every steady rule out to the end of the current tick. Reading
    /// is all it is: the world is the same before and after.
    fn settle_all(&mut self) {
        let mut key = Key {
            tick: if self.behind() == 0 {
                self.s.tick
            } else {
                self.s.last.0.min(self.s.tick)
            },
            round: u32::MAX,
            phase: Phase::Tell,
            region: u32::MAX,
            class: u8::MAX,
            from: u32::MAX,
            number: u64::MAX,
        };
        // A save at the material barrier must not apply a law ahead of Weather.
        if self.s.materials.is_some()
            && let Some(next) = self.pop(self.s.tick)
        {
            key = next.key;
            self.calendar.push(next);
        }
        for region in 0..self.s.regions.len() {
            for i in 0..self.s.regions[region].steady.len() {
                let resource = self.s.regions[region].steady[i].resource;
                settle(&mut self.s, region as u32, resource, &key);
            }
        }
    }

    /// Names exactly what the world is: everything rules can see and
    /// everything still to come. Two worlds with one digest go on the same.
    pub fn digest(&mut self) -> String {
        self.settle_all();
        digest_of(&self.s)
    }

    // ── Looking ─────────────────────────────────────────────────────────

    /// The world as it is. Steady stocks are only counted up to where
    /// somebody last looked: [`World::look`] brings them up to date.
    pub fn state(&self) -> &State {
        &self.s
    }

    /// The world, with every number current.
    pub fn look(&mut self) -> &State {
        self.settle_all();
        &self.s
    }

    /// How much something holds right now, without changing even the sums.
    pub fn stock(&self, of: Holder, resource: u32) -> i64 {
        match of {
            Holder::Entity(who) => held(&self.s.entities[who as usize].stock, resource),
            Holder::Region(region) => {
                let region = &self.s.regions[region as usize];
                let had = region.stock[resource as usize];
                // Coupled worlds already settled to the next pending event.
                if self.material_laws {
                    return had;
                }
                let Some(steady) = region.steady.iter().find(|r| r.resource == resource) else {
                    return had;
                };
                if self.s.tick < steady.next {
                    return had;
                }
                let runs = (self.s.tick - steady.next) / steady.every + 1;
                let total = i128::from(had) + i128::from(steady.change) * i128::from(runs);
                if steady.change >= 0 {
                    total
                        .min(i128::from(region.room[resource as usize]))
                        .max(i128::from(had)) as i64
                } else {
                    total.max(0) as i64
                }
            }
        }
    }

    pub fn spec(&self) -> &LivingSpec {
        &self.spec
    }

    pub fn rules(&self) -> &Compiled {
        &self.rules
    }

    pub fn warnings(&self) -> &[Problem] {
        &self.warnings
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Bytes spent on knowing what is due, apart from the world itself.
    pub fn queue_bytes(&self) -> usize {
        self.calendar.bytes() + self.s.events.bytes()
    }

    /// Takes the notices past `seen`, and how many were lost to the limit.
    pub fn notices_since(&self, seen: u64) -> (Vec<Notice>, u64) {
        let first = self.s.noticed - self.s.notices.len() as u64;
        let list = self
            .s
            .notices
            .iter()
            .filter(|n| n.number > seen)
            .cloned()
            .collect();
        (list, first.saturating_sub(seen))
    }

    /// The ledger, checked against everything held anywhere.
    pub fn audit(&self) -> Result<(), String> {
        self.s.audit()?;
        self.s.audit_materials(&self.spec, &self.rules.controls)
    }
}

/// A journal line for where a saved world had got to, with its digest when
/// it is between two ticks.
pub fn mark_of(s: &State) -> Logged {
    let waiting = s.events.iter().any(|event| {
        event.key.tick <= s.tick && !matches!(&event.what, What::Trip(trip) if trip.waits.is_some())
    });
    Logged::Clock {
        clock: s.clock,
        tick: s.tick,
        cursor: s.cursor(),
        half: waiting,
        digest: if s.materials.is_some() || (s.clock == s.tick && !waiting) {
            digest_of(s)
        } else {
            String::new()
        },
        seen: s.seen,
    }
}

/// [`World::digest`] of a state that is counted up to date, as a saved one is.
pub fn digest_of(s: &State) -> String {
    #[derive(Serialize)]
    struct Core<'a> {
        seed: u64,
        rules: &'a str,
        tick: i64,
        last: (i64, u32),
        regions: &'a [Region],
        routes: &'a [Route],
        entities: Vec<Body<'a>>,
        events: &'a Events,
        timers: &'a [Timer],
        waiting: &'a [Waiting],
        commands: u64,
        senders: &'a BTreeMap<String, Sender>,
        once: &'a BTreeMap<String, Receipt>,
        ledger: &'a Ledger,
        #[serde(skip_serializing_if = "Option::is_none")]
        materials: Option<(i64, &'a Tables, &'a MaterialState)>,
        #[serde(skip_serializing_if = "Option::is_none")]
        creatures: Option<&'a crate::creature::state::Creatures>,
    }
    #[derive(Serialize)]
    struct Body<'a> {
        id: &'a Id,
        name: &'a str,
        place: Place,
        owner: u64,
        revision: u64,
        died: Option<i64>,
        stock: &'a [(u32, i64)],
        fields: &'a [(u32, Datum)],
        relations: &'a [((u32, u32), i64)],
        known: &'a [Known],
    }
    hash(&Core {
        seed: s.seed,
        rules: &s.rules,
        tick: s.tick,
        last: s.last,
        regions: &s.regions,
        routes: &s.routes,
        entities: s
            .entities
            .iter()
            .map(|e| Body {
                id: &e.id,
                name: &e.name,
                place: e.place,
                owner: e.owner,
                revision: e.revision,
                died: e.died,
                stock: &e.stock,
                fields: &e.fields,
                relations: &e.relations,
                known: &e.known,
            })
            .collect(),
        events: &s.events,
        timers: &s.timers,
        waiting: &s.waiting,
        commands: s.commands,
        senders: &s.senders,
        once: &s.once,
        ledger: &s.ledger,
        materials: s
            .materials
            .as_deref()
            .map(|state| (s.clock, &s.tables, state)),
        creatures: s.creatures.as_deref(),
    })
}

fn run_steps(
    tx: &mut Tx,
    only_if: Option<&Formula>,
    steps: &[Step],
    otherwise: &[Step],
) -> Result<(), Refusal> {
    let yes = match only_if {
        Some(only_if) => tx.eval(only_if)? != 0,
        None => true,
    };
    let steps = if yes { steps } else { otherwise };
    steps.iter().try_for_each(|step| tx.run(step))
}

fn timer_due(timers: &[Timer], rules: &Compiled, slot: usize) -> Due {
    let timer = timers[slot];
    Due {
        key: Key {
            tick: timer.next,
            round: 0,
            phase: rules.rules[timer.place as usize].phase,
            region: timer.region,
            class: TIMER,
            from: timer.place,
            number: 0,
        },
        slot: slot as u32,
        gen_: 0,
    }
}

/// How much of an exponential wait `ticks` at a rate use up.
fn spent(rate: i64, ticks: i64) -> u128 {
    (u128::from(rate.max(0) as u64) << 32) * u128::from(ticks.max(0) as u64)
}

fn first_wait(seed: u64, rule: u64, region: &Id, runs: u64) -> u64 {
    Dice::new(seed, &[rule, region.stable_hash(), runs, 0x7761_6974])
        .exponential()
        .saturating_mul(PER_MILLION)
}

fn hash(value: &impl Serialize) -> String {
    use sha2::Digest;
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    sha2::Sha256::digest(&bytes)
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A waiting control and its receipt must survive the same cut.
fn material_receipts_match(s: &State) -> bool {
    let mut pending = BTreeMap::new();
    for event in s.events.iter() {
        let What::Command(c) = &event.what else {
            continue;
        };
        let Some(r) = s
            .senders
            .get(&c.from)
            .and_then(|sender| sender.receipts.get(&c.number))
        else {
            return false;
        };
        if r.event != event.id
            || r.outcome != Outcome::Waiting
            || r.asked != fingerprint(c, true)
            || !c.once.is_empty() && s.once.get(&c.once) != Some(r)
            || event.key.tick != s.tick
            || event.key.from != COMMANDS
            || event.key.number != event.id.number
            || event.key.class != EVENT
            || event.key.phase != Phase::Weather
            || Id::parse(&c.region).ok().and_then(|id| s.region(&id)) != Some(event.key.region)
            || pending.insert(event.id.number, event.key.round).is_some()
        {
            return false;
        }
    }
    let mut latest = 0;
    for sender in s.senders.values() {
        let mut round = 0;
        let mut number = 0;
        let mut sequence = sender.floor;
        for (&seq, receipt) in &sender.receipts {
            if seq <= sequence || receipt.event.from != COMMANDS || receipt.event.number <= number {
                return false;
            }
            sequence = seq;
            number = receipt.event.number;
            match receipt.outcome {
                Outcome::Waiting => {
                    let Some(next) = pending.remove(&number) else {
                        return false;
                    };
                    if next <= round || next < s.last.1 {
                        return false;
                    }
                    round = next;
                }
                Outcome::Done { tick } | Outcome::Refused { tick, .. } => {
                    if round != 0 || !(0..=s.tick).contains(&tick) {
                        return false;
                    }
                }
            }
        }
        if number == 0 || sequence.checked_add(1) != Some(sender.next) {
            return false;
        }
        latest = latest.max(number);
    }
    pending.is_empty() && latest == s.commands
}

/// Names what a command asks for, apart from who asks and when.
fn fingerprint(command: &CommandSpec, bind_once: bool) -> String {
    hash(&CommandSpec {
        from: String::new(),
        number: 0,
        once: if bind_once {
            command.once.clone()
        } else {
            String::new()
        },
        ..command.clone()
    })
}

/// A formula's names, back in words, for the editor.
pub fn reads_of(formula: &Formula) -> Vec<u32> {
    let mut found = Vec::new();
    formula.walk(&mut |e| {
        if let Expr::Stock(resource, _) | Expr::Free(resource, _) = e {
            found.push(*resource);
        }
    });
    found
}
