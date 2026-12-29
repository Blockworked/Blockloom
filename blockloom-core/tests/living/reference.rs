//! The slow, obvious living world the real one is held to. It walks every
//! tick, looks at every rule in every region, copies the whole world before
//! each firing and puts the copy back when a step fails. It shares no code
//! with the engine but the dice, which are part of what a world is, and it
//! reads rules as the JSON a project file holds.

use blockloom_core::living::rng::Dice;
use serde_json::Value;
use std::collections::BTreeMap;

pub const NONE: usize = usize::MAX;

#[derive(Clone, Debug, PartialEq)]
pub enum At {
    In(usize),
    Road,
    Gone,
}

#[derive(Clone, Debug)]
pub struct Person {
    pub id: String,
    pub kind: String,
    pub at: At,
    pub owner: u64,
    pub stock: BTreeMap<String, i64>,
    pub fields: BTreeMap<String, Value>,
    pub relations: BTreeMap<(String, String), i64>,
    pub known: BTreeMap<(String, String), (Value, i64)>,
}

#[derive(Clone, Debug)]
pub struct Place {
    pub stock: BTreeMap<String, i64>,
    pub fields: BTreeMap<String, Value>,
    pub made: u64,
}

#[derive(Clone, Debug)]
pub struct Trip {
    pub id: (usize, u64),
    pub from: usize,
    pub to: usize,
    pub route: usize,
    pub who: usize,
    pub cargo: Option<(String, i64)>,
    /// Ticks of road behind and ahead.
    pub walked: i64,
    pub ahead: i64,
    /// Stands still up to and with this tick.
    pub held: Option<i64>,
    pub back: bool,
    pub waits: bool,
}

#[derive(Clone, Debug)]
enum Next {
    Trip((usize, u64)),
    Signal {
        name: String,
        about: usize,
        amount: i64,
    },
    Crossed(usize),
    Again(usize, usize, i64, u64),
}

#[derive(Clone, Debug)]
struct Later {
    tick: i64,
    round: u32,
    phase: usize,
    region: usize,
    id: (usize, u64),
    depth: u32,
    what: Next,
}

#[derive(Clone, Debug)]
pub struct World {
    pub tick: i64,
    pub places: Vec<Place>,
    pub people: Vec<Person>,
    pub trips: Vec<Trip>,
    pub open: Vec<bool>,
    pub made: BTreeMap<String, i64>,
    pub used: BTreeMap<String, i64>,
    pub told: Vec<String>,
    later: Vec<Later>,
    /// Ticks of rate left for each (rule, region) random wait.
    waits: BTreeMap<(usize, usize), (u128, u64)>,
}

pub struct Reference {
    spec: Value,
    pub w: World,
    names: Vec<String>,
    last_round: u32,
}

struct Firing {
    tick: i64,
    round: u32,
    region: usize,
    them: usize,
    amount: i64,
    depth: u32,
    event: (usize, u64),
    hash: u64,
    drawn: u64,
    short: i64,
    changed: Vec<(usize, String, i64)>,
}

struct No;

fn full(id: &str) -> String {
    if id.contains(':') {
        id.to_string()
    } else {
        format!("game:{id}")
    }
}

fn fnv(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.bytes() {
        hash = (hash ^ byte as u64).wrapping_mul(0x100_0000_01b3);
    }
    hash
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

const PHASES: [&str; 8] = [
    "weather",
    "make",
    "use",
    "leave",
    "arrive",
    "interrupt",
    "finish",
    "tell",
];

impl Reference {
    pub fn new(spec: &Value) -> Self {
        let list = |key: &str| spec[key].as_array().cloned().unwrap_or_default();
        let names: Vec<String> = list("regions")
            .iter()
            .map(|r| text(r, "id").into())
            .collect();
        let amounts = |v: &Value| -> BTreeMap<String, i64> {
            v.as_object()
                .map(|m| {
                    m.iter()
                        .map(|(k, v)| (k.clone(), v.as_i64().unwrap()))
                        .filter(|(_, n)| *n != 0)
                        .collect()
                })
                .unwrap_or_default()
        };
        let fields = |v: &Value| -> BTreeMap<String, Value> {
            v.as_object()
                .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .unwrap_or_default()
        };
        let places = list("regions")
            .iter()
            .map(|r| Place {
                stock: amounts(&r["stock"]),
                fields: fields(&r["fields"]),
                made: 0,
            })
            .collect();
        let people = list("entities")
            .iter()
            .map(|e| Person {
                id: text(e, "id").into(),
                kind: text(e, "kind").into(),
                at: At::In(names.iter().position(|n| n == text(e, "home")).unwrap()),
                owner: 1,
                stock: amounts(&e["stock"]),
                fields: fields(&e["fields"]),
                relations: BTreeMap::new(),
                known: BTreeMap::new(),
            })
            .collect();
        let mut reference = Self {
            w: World {
                tick: 0,
                places,
                people,
                trips: Vec::new(),
                open: list("routes")
                    .iter()
                    .map(|r| r["open"].as_bool().unwrap_or(true))
                    .collect(),
                made: BTreeMap::new(),
                used: BTreeMap::new(),
                told: Vec::new(),
                later: Vec::new(),
                waits: BTreeMap::new(),
            },
            spec: spec.clone(),
            names,
            last_round: 0,
        };
        for rule in 0..reference.rules().len() {
            if text(&reference.rules()[rule]["trigger"], "on") == "random" {
                for region in 0..reference.names.len() {
                    if reference.applies(rule, region) {
                        reference.roll_wait(rule, region, 0);
                    }
                }
            }
        }
        reference
    }

    fn rules(&self) -> &Vec<Value> {
        self.spec["rules"].as_array().unwrap()
    }

    fn routes(&self) -> Vec<Value> {
        self.spec["routes"].as_array().cloned().unwrap_or_default()
    }

    fn applies(&self, rule: usize, region: usize) -> bool {
        let rule = &self.rules()[rule];
        if rule["enabled"] == false {
            return false;
        }
        match rule["regions"].as_array() {
            None => true,
            Some(list) if list.is_empty() => true,
            Some(list) => list.iter().any(|r| {
                let r = r.as_str().unwrap();
                match r.strip_prefix('#') {
                    Some(tag) => self.spec["regions"][region]["tags"]
                        .as_array()
                        .is_some_and(|tags| tags.iter().any(|t| t == tag)),
                    None => r == self.names[region],
                }
            }),
        }
    }

    fn roll_wait(&mut self, rule: usize, region: usize, runs: u64) {
        let id = full(text(&self.rules()[rule], "id"));
        let mut dice = Dice::new(
            self.spec["clock"]["seed"].as_u64().unwrap(),
            &[fnv(&id), fnv(&full(&self.names[region])), runs, 0x7761_6974],
        );
        let left = dice.exponential() as u128 * 1_000_000;
        self.w.waits.insert((rule, region), (left, runs));
    }

    /// Lives through every tick up to `until`.
    pub fn run(&mut self, until: i64) {
        while self.w.tick < until {
            self.w.tick += 1;
            self.tick();
        }
    }

    fn tick(&mut self) {
        let tick = self.w.tick;
        for trip in &mut self.w.trips {
            if trip.ahead > 0 && trip.held.is_none_or(|until| tick > until) {
                trip.walked += 1;
                trip.ahead -= 1;
            }
        }
        // What each random wait has left once this tick's share is gone.
        let mut up = Vec::new();
        for (rule, region) in self.w.waits.keys().copied().collect::<Vec<_>>() {
            let rate = self.rate(rule, region);
            let (left, runs) = self.w.waits[&(rule, region)];
            let share = (rate as u128) << 32;
            if rate > 0 && left <= share {
                up.push((rule, region));
            } else {
                self.w
                    .waits
                    .insert((rule, region), (left - share.min(left), runs));
            }
        }
        // (phase, region, class, place, rule)
        let mut timers: Vec<(usize, usize, u8, usize, usize)> = Vec::new();
        for rule in 0..self.rules().len() {
            let trigger = self.rules()[rule]["trigger"].clone();
            if text(&trigger, "on") != "every" {
                continue;
            }
            let every = trigger["ticks"].as_i64().unwrap();
            let offset = trigger["offset"].as_i64().unwrap_or(0);
            let first = if offset > 0 { offset } else { every };
            if tick >= first && (tick - first) % every == 0 {
                for region in 0..self.names.len() {
                    if self.applies(rule, region) {
                        timers.push((self.phase(rule), region, 0, self.order(rule), rule));
                    }
                }
            }
        }
        for (rule, region) in up {
            timers.push((self.phase(rule), region, 1, self.order(rule), rule));
        }
        timers.sort_unstable();
        timers.reverse();
        self.last_round = 0;
        self.go(timers, 0);
    }

    /// How much is still to happen.
    pub fn pending(&self) -> usize {
        self.w.later.len()
    }

    fn rounds(&mut self, from: u32) {
        self.go(Vec::new(), from);
    }

    fn go(&mut self, mut timers: Vec<(usize, usize, u8, usize, usize)>, mut round: u32) {
        let tick = self.w.tick;
        loop {
            // The first event still due this round, looked for afresh each
            // time: the one before may have called it off.
            let event = (0..self.w.later.len())
                .filter(|i| self.w.later[*i].tick == tick && self.w.later[*i].round == round)
                .min_by_key(|i| {
                    let l = &self.w.later[*i];
                    (l.phase, l.region, l.id)
                });
            let timer = timers.last().filter(|_| round == 0).copied();
            let timer_first = match (event, timer) {
                (Some(event), Some(timer)) => {
                    let l = &self.w.later[event];
                    (timer.0, timer.1) <= (l.phase, l.region)
                }
                (None, Some(_)) => true,
                _ => false,
            };
            if timer_first {
                let (_, region, class, _, rule) = timers.pop().unwrap();
                if class == 1 {
                    let runs = self.w.waits[&(rule, region)].1 + 1;
                    self.roll_wait(rule, region, runs);
                }
                self.last_round = round;
                self.fire(rule, region, round, NONE, 0, 0, (0, 0));
            } else if let Some(event) = event {
                let l = self.w.later.remove(event);
                self.last_round = round;
                self.happen(l, round);
            } else if self.w.later.iter().any(|l| l.tick == tick) {
                round += 1;
            } else {
                break;
            }
        }
    }

    /// Disabled rules don't take a place in the running order.
    fn order(&self, rule: usize) -> usize {
        self.rules()[..rule]
            .iter()
            .filter(|r| r["enabled"] != false)
            .count()
    }

    fn phase(&self, rule: usize) -> usize {
        let word = self.rules()[rule]["phase"].as_str().unwrap_or("make");
        PHASES.iter().position(|p| *p == word).unwrap()
    }

    fn rate(&mut self, rule: usize, region: usize) -> i64 {
        let formula = text(&self.rules()[rule]["trigger"], "rate").to_string();
        let mut firing = Firing {
            tick: self.w.tick,
            round: 0,
            region,
            them: NONE,
            amount: 0,
            depth: 0,
            event: (0, 0),
            hash: 0,
            drawn: 0,
            short: 0,
            changed: Vec::new(),
        };
        self.eval(&formula, &mut firing)
            .map_or(0, |n| n.clamp(0, 1_000_000_000))
    }

    fn happen(&mut self, l: Later, round: u32) {
        match l.what {
            Next::Trip(id) => {
                let Some(at) = self.w.trips.iter().position(|t| t.id == id) else {
                    return;
                };
                let trip = self.w.trips[at].clone();
                if !self.gets_in(&trip) {
                    self.w.trips[at].waits = true;
                    return;
                }
                self.w.trips.remove(at);
                let mut firing = self.firing(l.tick, round, trip.to, trip.who, 0, l.depth, id, 0);
                if let Some((resource, n)) = &trip.cargo {
                    self.add(&mut firing, trip.to, NONE, resource, *n);
                }
                if trip.who != NONE {
                    self.w.people[trip.who].at = At::In(trip.to);
                    self.w.people[trip.who].owner += 1;
                }
                self.after(firing);
                let amount = trip.cargo.as_ref().map_or(0, |c| c.1);
                for rule in 0..self.rules().len() {
                    let trigger = &self.rules()[rule]["trigger"];
                    let wanted = trigger["resource"].as_str().unwrap_or("");
                    let brings = trip.cargo.as_ref().map_or("", |c| c.0.as_str());
                    if text(trigger, "on") == "arrival"
                        && (wanted.is_empty() || wanted == brings)
                        && self.applies(rule, trip.to)
                    {
                        self.fire(rule, trip.to, round, trip.who, amount, l.depth, id);
                    }
                }
            }
            Next::Signal {
                name,
                about,
                amount,
            } => {
                if about != NONE && self.w.people[about].at == At::Gone {
                    return;
                }
                for rule in 0..self.rules().len() {
                    let trigger = &self.rules()[rule]["trigger"];
                    if text(trigger, "on") == "signal"
                        && text(trigger, "signal") == name
                        && self.applies(rule, l.region)
                    {
                        self.fire(rule, l.region, round, about, amount, l.depth, l.id);
                    }
                }
            }
            Next::Crossed(rule) => self.fire(rule, l.region, round, NONE, 0, l.depth, l.id),
            Next::Again(rule, them, amount, left) => {
                if them == NONE || self.w.people[them].at != At::Gone {
                    self.once(rule, l.region, round, them, amount, l.depth, l.id, left);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn firing(
        &self,
        tick: i64,
        round: u32,
        region: usize,
        them: usize,
        amount: i64,
        depth: u32,
        event: (usize, u64),
        hash: u64,
    ) -> Firing {
        Firing {
            tick,
            round,
            region,
            them,
            amount,
            depth,
            event,
            hash,
            drawn: 0,
            short: 0,
            changed: Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn fire(
        &mut self,
        rule: usize,
        region: usize,
        round: u32,
        them: usize,
        amount: i64,
        depth: u32,
        event: (usize, u64),
    ) {
        let each = text(&self.rules()[rule], "each").to_string();
        let tries = self.rules()[rule]["tries"].as_u64().unwrap_or(100);
        if each.is_empty() {
            self.once(rule, region, round, them, amount, depth, event, tries);
            return;
        }
        let crowd: Vec<usize> = (0..self.w.people.len())
            .filter(|p| self.w.people[*p].kind == each && self.w.people[*p].at == At::In(region))
            .collect();
        for who in crowd {
            if self.w.people[who].at == At::In(region) {
                self.once(rule, region, round, who, amount, depth, event, tries);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn once(
        &mut self,
        rule: usize,
        region: usize,
        round: u32,
        them: usize,
        amount: i64,
        depth: u32,
        event: (usize, u64),
        left: u64,
    ) {
        let spec = self.rules()[rule].clone();
        let before = self.w.clone();
        let hash = fnv(&full(text(&spec, "id")));
        let mut f = self.firing(self.w.tick, round, region, them, amount, depth, event, hash);
        let went = (|| {
            let condition = text(&spec, "if");
            let yes = condition.is_empty() || self.eval(condition, &mut f)? != 0;
            let steps = if yes { &spec["steps"] } else { &spec["else"] };
            for step in steps.as_array().cloned().unwrap_or_default() {
                self.step(&step, &mut f)?;
            }
            Ok::<_, No>(())
        })();
        match went {
            Ok(()) => self.after(f),
            Err(No) => {
                self.w = before;
                let after = spec["retry"].as_i64().unwrap_or(0);
                if after > 0 && left > 0 {
                    self.w.places[region].made += 1;
                    self.w.later.push(Later {
                        tick: self.w.tick + after,
                        round: 0,
                        phase: self.phase(rule),
                        region,
                        id: (region, self.w.places[region].made),
                        depth: 0,
                        what: Next::Again(rule, them, amount, left - 1),
                    });
                }
            }
        }
    }

    /// Rules that watch a stock hear it crossed, and whoever waits at a gate
    /// gets another try.
    fn after(&mut self, f: Firing) {
        let mut first: BTreeMap<(usize, String), i64> = BTreeMap::new();
        for (region, resource, was) in &f.changed {
            first.entry((*region, resource.clone())).or_insert(*was);
        }
        let mut order: Vec<(usize, String)> = Vec::new();
        for (region, resource, _) in &f.changed {
            let key = (*region, resource.clone());
            if !order.contains(&key) {
                order.push(key);
            }
        }
        for (region, resource) in order {
            let was = first[&(region, resource.clone())];
            let now = *self.w.places[region].stock.get(&resource).unwrap_or(&0);
            for rule in 0..self.rules().len() {
                let trigger = self.rules()[rule]["trigger"].clone();
                if text(&trigger, "on") != "stock"
                    || text(&trigger, "resource") != resource
                    || !self.applies(rule, region)
                {
                    continue;
                }
                let line = trigger["amount"].as_i64().unwrap();
                let past = |n: i64| {
                    if trigger["below"] == true {
                        n < line
                    } else {
                        n >= line
                    }
                };
                if !past(was) && past(now) && f.depth < 64 {
                    self.w.places[region].made += 1;
                    let id = (region, self.w.places[region].made);
                    self.w.later.push(Later {
                        tick: f.tick,
                        round: f.round + 1,
                        phase: self.phase(rule),
                        region,
                        id,
                        depth: f.depth + 1,
                        what: Next::Crossed(rule),
                    });
                }
            }
        }
        for trip in &self.w.trips {
            let queued = self
                .w
                .later
                .iter()
                .any(|l| l.tick == f.tick && matches!(l.what, Next::Trip(id) if id == trip.id));
            if trip.waits && !queued && self.gets_in(trip) {
                self.w.later.push(Later {
                    tick: f.tick,
                    round: f.round + 1,
                    phase: 4,
                    region: trip.to,
                    id: trip.id,
                    depth: 0,
                    what: Next::Trip(trip.id),
                });
            }
        }
    }

    /// Puts a trip's end where it is now, or nowhere while nobody knows.
    fn expect(&mut self, trip: &Trip, tick: i64) {
        self.w
            .later
            .retain(|l| !matches!(l.what, Next::Trip(id) if id == trip.id));
        if trip.held != Some(i64::MAX) {
            self.w.later.push(Later {
                tick: trip.held.unwrap_or(tick) + trip.ahead,
                round: 0,
                phase: 4,
                region: trip.to,
                id: trip.id,
                depth: 0,
                what: Next::Trip(trip.id),
            });
        }
    }

    fn gets_in(&self, trip: &Trip) -> bool {
        let fits = |(resource, n): &(String, i64)| self.space(trip.to, NONE, resource) >= *n;
        self.w.open[trip.route] && (trip.back || trip.cargo.as_ref().is_none_or(fits))
    }

    /// How much more fits.
    fn space(&self, region: usize, who: usize, resource: &str) -> i64 {
        const MOST: i64 = 1 << 60;
        let room = match who {
            NONE => self.spec["regions"][region]["room"][resource].as_i64(),
            _ => None,
        };
        (room.unwrap_or(MOST).min(MOST) - self.has(region, who, resource)).max(0)
    }

    fn holder(&self, of: &str, f: &Firing) -> Result<(usize, usize), No> {
        match of {
            "" | "here" => Ok((f.region, NONE)),
            "them" => Ok((NONE, self.alive(f.them)?)),
            name => match self.names.iter().position(|n| n == name) {
                Some(region) => Ok((region, NONE)),
                None => {
                    let who = self.w.people.iter().position(|p| p.id == name).ok_or(No)?;
                    Ok((NONE, self.alive(who)?))
                }
            },
        }
    }

    fn alive(&self, who: usize) -> Result<usize, No> {
        if who == NONE || self.w.people[who].at == At::Gone {
            return Err(No);
        }
        Ok(who)
    }

    fn has(&self, region: usize, who: usize, resource: &str) -> i64 {
        let stock = if who == NONE {
            &self.w.places[region].stock
        } else {
            &self.w.people[who].stock
        };
        *stock.get(resource).unwrap_or(&0)
    }

    fn add(&mut self, f: &mut Firing, region: usize, who: usize, resource: &str, by: i64) {
        let had = self.has(region, who, resource);
        let stock = if who == NONE {
            f.changed.push((region, resource.to_string(), had));
            &mut self.w.places[region].stock
        } else {
            &mut self.w.people[who].stock
        };
        if had + by == 0 {
            stock.remove(resource);
        } else {
            stock.insert(resource.to_string(), had + by);
        }
    }

    fn amount_of(&mut self, step: &Value, f: &mut Firing) -> Result<i64, No> {
        let n = self.eval(text(step, "amount"), f)?;
        if n < 0 { Err(No) } else { Ok(n) }
    }

    fn step(&mut self, step: &Value, f: &mut Firing) -> Result<(), No> {
        let up_to = step["up_to"] == true;
        match text(step, "do") {
            "make" => {
                let n = self.amount_of(step, f)?;
                let resource = text(step, "resource");
                let (region, who) = self.holder(text(step, "to"), f)?;
                let made = n.min(self.space(region, who, resource));
                f.short = n - made;
                self.add(f, region, who, resource, made);
                let total = self.w.made.entry(resource.into()).or_default();
                *total = total.checked_add(made).ok_or(No)?;
            }
            "use" => {
                let n = self.amount_of(step, f)?;
                let resource = text(step, "resource");
                let (region, who) = self.holder(text(step, "from"), f)?;
                let has = self.has(region, who, resource);
                if has < n && !up_to {
                    return Err(No);
                }
                let taken = n.min(has);
                f.short = n - taken;
                self.add(f, region, who, resource, -taken);
                let total = self.w.used.entry(resource.into()).or_default();
                *total = total.checked_add(taken).ok_or(No)?;
            }
            "move" => {
                let n = self.amount_of(step, f)?;
                let resource = text(step, "resource");
                let (_, from) = self.holder(text(step, "from"), f)?;
                let (_, to) = self.holder(text(step, "to"), f)?;
                for who in [from, to] {
                    if who != NONE && self.w.people[who].at != At::In(f.region) {
                        return Err(No);
                    }
                }
                let room = self.space(f.region, to, resource);
                if room < n && !up_to {
                    return Err(No);
                }
                let has = self.has(f.region, from, resource);
                let wanted = n.min(room);
                if has < wanted && !up_to {
                    return Err(No);
                }
                let moved = wanted.min(has);
                f.short = n - moved;
                self.add(f, f.region, from, resource, -moved);
                self.add(f, f.region, to, resource, moved);
            }
            "send" => {
                let n = self.amount_of(step, f)?;
                let resource = text(step, "resource").to_string();
                let to = self.region_named(text(step, "to"));
                let who = match text(step, "with") {
                    "" => NONE,
                    any if any.starts_with("any ") => (0..self.w.people.len())
                        .find(|p| {
                            self.w.people[*p].kind == any[4..]
                                && self.w.people[*p].at == At::In(f.region)
                        })
                        .ok_or(No)?,
                    one => {
                        let (_, who) = self.holder(one, f)?;
                        if self.w.people[who].at != At::In(f.region) {
                            return Err(No);
                        }
                        who
                    }
                };
                self.way(f.region, to)?;
                let has = self.has(f.region, NONE, &resource);
                if has < n && !up_to {
                    return Err(No);
                }
                let sent = n.min(has);
                f.short = n - sent;
                if sent == 0 {
                    return Err(No);
                }
                self.add(f, f.region, NONE, &resource, -sent);
                self.leave(f, to, who, Some((resource, sent)))?;
            }
            "travel" => {
                let who = match step["who"].as_str() {
                    None => "them",
                    Some(who) => who,
                };
                let (_, who) = self.holder(who, f)?;
                if self.w.people[who].at != At::In(f.region) {
                    return Err(No);
                }
                let to = self.region_named(text(step, "to"));
                self.leave(f, to, who, None)?;
            }
            "set" => {
                let (region, who) = self.holder(text(step, "of"), f)?;
                let value = text(step, "value");
                let value = match value.strip_prefix('"') {
                    Some(words) => Value::from(words.trim_end_matches('"')),
                    None => Value::from(self.eval(value, f)?),
                };
                let fields = if who == NONE {
                    &mut self.w.places[region].fields
                } else {
                    &mut self.w.people[who].fields
                };
                fields.insert(text(step, "field").into(), value);
            }
            "signal" => {
                let after = match step["after"].as_str() {
                    None => 0,
                    Some(after) => self.eval(after, f)?,
                };
                let amount = match step["amount"].as_str() {
                    None => 0,
                    Some(amount) => self.eval(amount, f)?,
                };
                if after < 0 {
                    return Err(No);
                }
                let about = match text(step, "about") {
                    "" => NONE,
                    who => self.holder(who, f)?.1,
                };
                let to = match text(step, "to") {
                    "" => f.region,
                    to => self.region_named(to),
                };
                let name = text(step, "signal").to_string();
                let phase = (0..self.rules().len())
                    .filter(|rule| {
                        let trigger = &self.rules()[*rule]["trigger"];
                        text(trigger, "on") == "signal"
                            && text(trigger, "signal") == name
                            && self.applies(*rule, to)
                    })
                    .map(|rule| self.phase(rule))
                    .min()
                    .unwrap_or(7);
                self.w.places[f.region].made += 1;
                let id = (f.region, self.w.places[f.region].made);
                if after == 0 && f.depth >= 64 {
                    return Err(No);
                }
                self.w.later.push(Later {
                    tick: f.tick + after,
                    round: if after == 0 { f.round + 1 } else { 0 },
                    phase,
                    region: to,
                    id,
                    depth: if after == 0 { f.depth + 1 } else { 0 },
                    what: Next::Signal {
                        name,
                        about,
                        amount,
                    },
                });
            }
            "cancel" => {
                let about = match text(step, "about") {
                    "" => None,
                    who => Some(self.holder(who, f)?.1),
                };
                let to = match text(step, "to") {
                    "" => f.region,
                    to => self.region_named(to),
                };
                let name = text(step, "signal");
                self.w.later.retain(|l| {
                    !(l.region == to
                        && matches!(&l.what, Next::Signal { name: n, about: a, .. }
                            if n == name && about.is_none_or(|about| about == *a)))
                });
            }
            "recall" => {
                let (_, who) = self.holder(text(step, "who"), f)?;
                let trip = self.w.trips.iter_mut().find(|t| t.who == who).ok_or(No)?;
                if trip.back {
                    return Err(No);
                }
                let far = trip.walked.clamp(1, (trip.walked + trip.ahead).max(1));
                std::mem::swap(&mut trip.from, &mut trip.to);
                trip.back = true;
                trip.waits = false;
                trip.walked = 0;
                trip.ahead = far;
                trip.held = None;
                let trip = trip.clone();
                self.expect(&trip, f.tick);
            }
            "hold" => {
                let ticks = match step["ticks"].as_str() {
                    Some(ticks) => self.eval(ticks, f)?,
                    None => 0,
                };
                let (_, who) = self.holder(step["who"].as_str().unwrap_or("them"), f)?;
                let trip = self.w.trips.iter_mut().find(|t| t.who == who).ok_or(No)?;
                if trip.ahead == 0 {
                    return Err(No);
                }
                trip.held = Some(if ticks > 0 { f.tick + ticks } else { i64::MAX });
                let trip = trip.clone();
                self.expect(&trip, f.tick);
            }
            "release" => {
                let (_, who) = self.holder(step["who"].as_str().unwrap_or("them"), f)?;
                let trip = self.w.trips.iter_mut().find(|t| t.who == who).ok_or(No)?;
                if trip.held.is_none_or(|until| f.tick >= until) {
                    return Err(No);
                }
                trip.held = None;
                let trip = trip.clone();
                self.expect(&trip, f.tick);
            }
            "route" => {
                let at = self
                    .routes()
                    .iter()
                    .position(|r| text(r, "id") == text(step, "route"))
                    .unwrap();
                self.w.open[at] = step["open"] == true;
            }
            "retire" => {
                let who = step["who"].as_str().unwrap_or("them");
                let (_, who) = self.holder(who, f)?;
                let At::In(region) = self.w.people[who].at else {
                    return Err(No);
                };
                for (resource, n) in std::mem::take(&mut self.w.people[who].stock) {
                    self.add(f, region, NONE, &resource, n);
                }
                self.w.people[who].at = At::Gone;
                self.w.people[who].owner += 1;
            }
            "relate" => {
                let who = step["who"].as_str().unwrap_or("them");
                let (_, who) = self.holder(who, f)?;
                let (_, to) = self.holder(text(step, "to"), f)?;
                let by = self.eval(text(step, "by"), f)?;
                let key = (
                    self.w.people[to].id.clone(),
                    text(step, "relation").to_string(),
                );
                *self.w.people[who].relations.entry(key).or_default() += by;
            }
            "learn" => {
                let who = step["who"].as_str().unwrap_or("them");
                let (_, who) = self.holder(who, f)?;
                let At::In(at) = self.w.people[who].at else {
                    return Err(No);
                };
                let (region, of) = self.holder(text(step, "of"), f)?;
                let there = if of == NONE {
                    region == at
                } else {
                    self.w.people[of].at == At::In(at)
                };
                if !there {
                    return Err(No);
                }
                let field = text(step, "field").to_string();
                let (fields, name) = if of == NONE {
                    (&self.w.places[region].fields, self.names[region].clone())
                } else {
                    (&self.w.people[of].fields, self.w.people[of].id.clone())
                };
                let value = fields.get(&field).cloned().unwrap_or(Value::from(0));
                let tick = f.tick;
                self.w.people[who]
                    .known
                    .insert((field, name), (value, tick));
            }
            "tell" => {
                let who = if f.them == NONE {
                    "nobody".to_string()
                } else {
                    self.w.people[f.them].id.clone()
                };
                self.w.told.push(format!(
                    "{} {} {} {who}",
                    f.tick,
                    self.names[f.region],
                    text(step, "message")
                ));
            }
            other => panic!("the reference has no step {other}"),
        }
        Ok(())
    }

    fn region_named(&self, name: &str) -> usize {
        self.names.iter().position(|n| n == name).unwrap()
    }

    fn way(&self, from: usize, to: usize) -> Result<(usize, i64), No> {
        self.routes()
            .iter()
            .enumerate()
            .filter(|(at, r)| {
                let (a, b) = (
                    self.region_named(text(r, "from")),
                    self.region_named(text(r, "to")),
                );
                self.w.open[*at]
                    && ((a, b) == (from, to) || (r["both_ways"] != false && (b, a) == (from, to)))
            })
            .map(|(at, r)| (r["ticks"].as_i64().unwrap(), at))
            .min()
            .map(|(ticks, at)| (at, ticks))
            .ok_or(No)
    }

    fn leave(
        &mut self,
        f: &mut Firing,
        to: usize,
        who: usize,
        cargo: Option<(String, i64)>,
    ) -> Result<(), No> {
        if to == f.region {
            return Err(No);
        }
        let (route, ticks) = self.way(f.region, to)?;
        self.w.places[f.region].made += 1;
        let id = (f.region, self.w.places[f.region].made);
        self.w.trips.push(Trip {
            id,
            from: f.region,
            to,
            route,
            who,
            cargo,
            walked: 0,
            ahead: ticks,
            held: None,
            back: false,
            waits: false,
        });
        self.w.later.push(Later {
            tick: f.tick + ticks,
            round: 0,
            phase: 4,
            region: to,
            id,
            depth: 0,
            what: Next::Trip(id),
        });
        if who != NONE {
            self.w.people[who].at = At::Road;
            self.w.people[who].owner += 1;
        }
        Ok(())
    }

    // ── Formulas, read a character at a time as they run ────────────────

    fn eval(&mut self, text: &str, f: &mut Firing) -> Result<i64, No> {
        let mut parts = Vec::new();
        let mut word = String::new();
        let chars: Vec<char> = text.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':') {
                word.push(c);
                i += 1;
                continue;
            }
            if !word.is_empty() {
                parts.push(std::mem::take(&mut word));
            }
            if c == '"' {
                let end = (i + 1..chars.len()).find(|j| chars[*j] == '"').unwrap();
                parts.push(chars[i..=end].iter().collect());
                i = end + 1;
                continue;
            }
            if c != ' ' {
                let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
                if ["==", "!=", "<=", ">="].contains(&two.as_str()) {
                    parts.push(two);
                    i += 2;
                    continue;
                }
                parts.push(c.to_string());
            }
            i += 1;
        }
        if !word.is_empty() {
            parts.push(word);
        }
        let mut at = 0;
        // Every side of a formula is worked out only when it counts, so the
        // dice come up in the same order.
        self.level(&parts, &mut at, 0, f, true)
    }

    /// Levels: or, and, not, comparison, sum, product, one thing.
    fn level(
        &mut self,
        p: &[String],
        at: &mut usize,
        level: u8,
        f: &mut Firing,
        live: bool,
    ) -> Result<i64, No> {
        let is = |at: usize, s: &str| p.get(at).is_some_and(|x| x == s);
        match level {
            0 | 1 => {
                let word = if level == 0 { "or" } else { "and" };
                let mut left = self.level(p, at, level + 1, f, live)?;
                while is(*at, word) {
                    *at += 1;
                    let decided = (level == 0) == (left != 0);
                    let right = self.level(p, at, level + 1, f, live && !decided)?;
                    left = i64::from(if level == 0 {
                        left != 0 || right != 0
                    } else {
                        left != 0 && right != 0
                    });
                }
                Ok(left)
            }
            2 => {
                if is(*at, "not") {
                    *at += 1;
                    return Ok(i64::from(self.level(p, at, 2, f, live)? == 0));
                }
                self.level(p, at, 3, f, live)
            }
            3 => {
                let from = *at;
                let left = self.level(p, at, 4, f, live)?;
                for op in ["==", "!=", "<=", ">=", "<", ">"] {
                    if !is(*at, op) {
                        continue;
                    }
                    *at += 1;
                    if let Some(words) = p[*at].strip_prefix('"') {
                        *at += 1;
                        if !live {
                            return Ok(0);
                        }
                        let value = self.field_at(p, from, f)?;
                        let same = value == words.trim_end_matches('"');
                        return Ok(i64::from(same == (op == "==")));
                    }
                    let right = self.level(p, at, 4, f, live)?;
                    return Ok(i64::from(match op {
                        "==" => left == right,
                        "!=" => left != right,
                        "<=" => left <= right,
                        ">=" => left >= right,
                        "<" => left < right,
                        _ => left > right,
                    }));
                }
                Ok(left)
            }
            4 => {
                let mut left = self.level(p, at, 5, f, live)?;
                while is(*at, "+") || is(*at, "-") {
                    let plus = is(*at, "+");
                    *at += 1;
                    let right = self.level(p, at, 5, f, live)?;
                    left = if plus {
                        left.checked_add(right)
                    } else {
                        left.checked_sub(right)
                    }
                    .ok_or(No)?;
                }
                Ok(left)
            }
            5 => {
                let mut left = self.level(p, at, 6, f, live)?;
                while is(*at, "*") || is(*at, "/") || is(*at, "%") {
                    let op = p[*at].clone();
                    *at += 1;
                    let right = self.level(p, at, 6, f, live)?;
                    if !live {
                        continue;
                    }
                    left = match op.as_str() {
                        "*" => left.checked_mul(right).ok_or(No)?,
                        _ if right == 0 => return Err(No),
                        "/" => (left as f64 / right as f64).floor() as i64,
                        _ => ((left % right) + right.abs()) % right.abs(),
                    };
                }
                Ok(left)
            }
            _ => self.thing(p, at, f, live),
        }
    }

    fn whose(&self, p: &[String], at: usize, f: &Firing) -> Result<(usize, usize), No> {
        if p.get(at).is_some_and(|s| s == "@") {
            self.holder(&p[at + 1], f)
        } else {
            Ok((f.region, NONE))
        }
    }

    fn field_at(&self, p: &[String], at: usize, f: &Firing) -> Result<Value, No> {
        let (region, who) = self.whose(p, at + 1, f)?;
        let fields = if who == NONE {
            &self.w.places[region].fields
        } else {
            &self.w.people[who].fields
        };
        Ok(fields
            .get(&p[at]["field.".len()..])
            .cloned()
            .unwrap_or(Value::from(0)))
    }

    fn thing(
        &mut self,
        p: &[String],
        at: &mut usize,
        f: &mut Firing,
        live: bool,
    ) -> Result<i64, No> {
        let word = p[*at].clone();
        let from = *at;
        *at += 1;
        if word == "-" {
            return Ok(-self.thing(p, at, f, live)?);
        }
        if word == "(" {
            let inner = self.level(p, at, 0, f, live)?;
            *at += 1;
            return Ok(inner);
        }
        if let Ok(n) = word.parse::<i64>() {
            return Ok(n);
        }
        if p.get(*at).is_some_and(|s| s == "(") {
            let mut args = Vec::new();
            while p[*at] != ")" {
                *at += 1;
                args.push(self.level(p, at, 0, f, live)?);
            }
            *at += 1;
            if !live {
                return Ok(0);
            }
            return match word.as_str() {
                "min" => Ok(args[0].min(args[1])),
                "max" => Ok(args[0].max(args[1])),
                "chance" | "roll" | "successes" => {
                    let mut dice = self.dice(f);
                    for _ in 0..f.drawn {
                        dice.draw();
                    }
                    match word.as_str() {
                        // One draw, or none when it is certain either way.
                        "chance" if args[0] <= 0 || args[1] <= 0 => Ok(0),
                        "chance" if args[0] >= args[1] => Ok(1),
                        "chance" => {
                            f.drawn += 1;
                            Ok(i64::from((dice.below(args[1] as u64) as i64) < args[0]))
                        }
                        "roll" if args[0] < 1 => Err(No),
                        "roll" => {
                            f.drawn += 1;
                            Ok(dice.below(args[0] as u64) as i64 + 1)
                        }
                        _ => panic!("the reference rolls no crowds"),
                    }
                }
                other => panic!("the reference has no {other}()"),
            };
        }
        if p.get(*at).is_some_and(|s| s == "@") {
            *at += 2;
        }
        if !live {
            return Ok(0);
        }
        let day = self.spec["clock"]["day_ticks"].as_i64().unwrap();
        Ok(match word.as_str() {
            "tick" => f.tick,
            "day" => f.tick / day,
            "hour" => f.tick % day,
            "amount" => f.amount,
            "short" => f.short,
            _ => {
                let (sort, name) = word.split_once('.').unwrap();
                match sort {
                    "stock" => {
                        let (region, who) = self.whose(p, from + 1, f)?;
                        self.has(region, who, name)
                    }
                    "free" => {
                        let (region, _) = self.whose(p, from + 1, f)?;
                        self.space(region, NONE, name)
                    }
                    "count" => {
                        let (region, _) = self.whose(p, from + 1, f)?;
                        self.w
                            .people
                            .iter()
                            .filter(|p| p.kind == name && p.at == At::In(region))
                            .count() as i64
                    }
                    "field" => self.field_at(p, from, f)?.as_i64().unwrap_or(0),
                    "open" => {
                        let at = self
                            .routes()
                            .iter()
                            .position(|r| text(r, "id") == name)
                            .unwrap();
                        i64::from(self.w.open[at])
                    }
                    "relation" => {
                        let who = self.alive(f.them)?;
                        let (_, to) = self.whose(p, from + 1, f)?;
                        let key = (self.w.people[to].id.clone(), name.to_string());
                        *self.w.people[who].relations.get(&key).unwrap_or(&0)
                    }
                    "known" => {
                        let who = self.alive(f.them)?;
                        self.w.people[who]
                            .known
                            .iter()
                            .filter(|((field, _), _)| field == name)
                            .max_by_key(|(_, (_, tick))| *tick)
                            .and_then(|(_, (value, _))| value.as_i64())
                            .unwrap_or(0)
                    }
                    other => panic!("the reference has no {other}."),
                }
            }
        })
    }

    fn dice(&self, f: &Firing) -> Dice {
        Dice::new(
            self.spec["clock"]["seed"].as_u64().unwrap(),
            &[
                f.hash,
                fnv(&full(&self.names[f.region])),
                f.tick as u64,
                f.round as u64,
                if f.them == NONE {
                    0
                } else {
                    fnv(&full(&self.w.people[f.them].id))
                },
                f.event.0 as u64,
                f.event.1,
            ],
        )
    }

    // ── A player's command, as one firing in its own round ──────────────

    /// Runs steps right now, after everything in this tick.
    pub fn command(&mut self, region: usize, who: usize, steps: &[Value], event: u64) {
        let round = self.last_round + 1;
        self.last_round = round;
        let before = self.w.clone();
        let mut f = self.firing(
            self.w.tick,
            round,
            region,
            who,
            0,
            0,
            (u32::MAX as usize, event),
            0x6b6e_6173,
        );
        let went = steps.iter().try_for_each(|step| self.step(step, &mut f));
        match went {
            Ok(()) => self.after(f),
            Err(No) => self.w = before,
        }
        // What it set off happens this same tick.
        self.rounds(round + 1);
    }
}
