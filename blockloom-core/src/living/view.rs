//! A living world put into words: what is going on, what somebody is up to,
//! and why something isn't happening. For the editor, the console and tests.
//! Looking never changes anything.

use super::rules::{Body, Compiled, Trigger};
use super::state::*;
use super::world::World;
use serde::{Deserialize, Serialize};

mod creatures;
pub use creatures::{CreatureView, FamilyLine, MemberLine, PartLine};

/// The whole world at a glance.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overview {
    pub tick: i64,
    /// Ticks it still has to work out.
    pub behind: i64,
    /// Ticks its clock waited for it since it was opened.
    pub held: i64,
    pub day_ticks: i64,
    /// Events done, ever.
    pub done: u64,
    /// Events waiting for their time.
    pub waiting: usize,
    /// Bytes that knowing what is due takes.
    pub queue_bytes: usize,
    pub regions: Vec<RegionLine>,
    pub people: Vec<PersonLine>,
    pub trips: Vec<TripLine>,
    pub blocked: Vec<Blocked>,
    /// Rules changes and time away, newest first.
    pub epochs: Vec<(i64, String)>,
    /// Refuses to run or save: why, and what to do.
    pub trouble: String,
    /// Something the last start had to put right.
    pub repaired: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegionLine {
    pub id: String,
    pub name: String,
    pub people: usize,
    pub stock: Vec<(String, i64)>,
    pub blocked: usize,
    /// Its people are on screen as actors.
    pub near: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersonLine {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub place: String,
    pub gone: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TripLine {
    pub id: String,
    pub from: String,
    pub to: String,
    pub who: String,
    pub cargo: String,
    /// When it set out, and when it gets there.
    pub left: i64,
    pub arrives: i64,
    pub back: bool,
    /// Why it can't get in, when it is at the gate.
    pub waits: String,
}

/// Something that wants to happen and can't.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Blocked {
    pub region: String,
    /// The rule or trip.
    pub what: String,
    pub why: String,
    pub since: i64,
    pub times: u64,
    /// The rule itself is wrong, rather than the world not letting it.
    pub fault: bool,
}

/// One region up close.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegionView {
    pub id: String,
    pub name: String,
    pub revision: u64,
    pub stock: Vec<StockLine>,
    pub fields: Vec<(String, String)>,
    pub people: Vec<PersonLine>,
    pub rules: Vec<RuleLine>,
    /// Signals on their way here: what, when, about whom.
    pub signals: Vec<(String, i64, String)>,
    pub history: Vec<Line>,
    /// Entries let go of to stay in the limit.
    pub forgotten: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StockLine {
    pub resource: String,
    pub amount: i64,
    /// Nothing means no limit.
    pub room: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleLine {
    pub id: String,
    pub name: String,
    /// When it runs next, if that is known.
    pub next: Option<i64>,
    /// What it waits for, when it isn't a time.
    pub waits_for: String,
    /// Worked out in one go, or why it has to be run each time.
    pub at_once: bool,
    pub each_time: String,
}

/// One entity up close.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersonView {
    pub line: PersonLine,
    pub home: String,
    /// Goes up each time it changes hands.
    pub owner: u64,
    pub revision: u64,
    pub born: i64,
    pub died: Option<i64>,
    pub trip: Option<TripLine>,
    pub stock: Vec<(String, i64)>,
    pub fields: Vec<(String, String)>,
    pub relations: Vec<(String, String, i64)>,
    /// Field, whose, value, and the tick they heard it.
    pub known: Vec<(String, String, String, i64)>,
    pub life: Vec<Line>,
    /// Its body and its line, when it belongs to a family.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creature: Option<Box<CreatureView>>,
}

/// One line of history.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub tick: i64,
    pub region: String,
    /// The rule or person behind it.
    pub by: String,
    pub text: String,
    /// The event it was, for following what set it off.
    pub event: String,
}

/// What the one looking wants to see up close, by id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Focus {
    pub region: String,
    pub person: String,
}

/// Everything the inspector shows at once.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub overview: Overview,
    pub region: Option<RegionView>,
    pub person: Option<PersonView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub materials: Option<MaterialReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub families: Vec<FamilyLine>,
}

/// Bounded, read-only inspection. Actors and clients never own these quantities.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MaterialReport {
    pub tick: u64,
    pub rows: Vec<(String, String)>,
    pub trouble: String,
}

/// People and trips listed before the rest is left to the search.
const MANY: usize = 200;

struct Words<'a> {
    s: &'a State,
    names: &'a super::spec::LivingSpec,
}

impl Words<'_> {
    fn region(&self, at: u32) -> String {
        let id = self.s.tables.regions.get(at);
        named(id, self.names.regions.iter().map(|r| (&r.id, &r.name)))
    }

    fn resource(&self, at: u32) -> String {
        // Like any other word in a sentence, unless the creator says how.
        let id = self.s.tables.resources.get(at);
        self.names
            .resources
            .iter()
            .filter(|r| !r.name.trim().is_empty())
            .find(|r| super::id::Id::parse(&r.id).as_ref() == Ok(id))
            .map_or_else(|| id.lower(), |r| r.name.trim().to_string())
    }

    fn rule(&self, at: u32) -> String {
        let id = self.s.tables.rules.get(at);
        named(id, self.names.rules.iter().map(|r| (&r.id, &r.name)))
    }

    fn word(&self, at: u32) -> String {
        self.s.tables.words.get(at).lower()
    }

    fn who(&self, at: u32) -> String {
        self.s.entities[at as usize].name.clone()
    }

    fn whose(&self, of: Holder) -> String {
        match of {
            Holder::Region(at) => self.region(at),
            Holder::Entity(who) => self.who(who),
        }
    }

    fn goods(&self, cargo: Option<(u32, i64)>) -> String {
        cargo.map_or(String::new(), |(resource, amount)| {
            format!("{amount} {}", self.resource(resource))
        })
    }

    fn place(&self, place: Place) -> String {
        match place {
            Place::In(at) => self.region(at),
            Place::Road(trip) => match self.s.events.trip(trip) {
                Some((_, trip)) if trip.stopped(self.s.tick) => format!(
                    "held between {} and {}",
                    self.region(trip.from),
                    self.region(trip.to)
                ),
                Some((_, trip)) if trip.waits.is_some() => {
                    format!("at the gate of {}", self.region(trip.to))
                }
                Some((_, trip)) => {
                    format!("{} to {}", self.region(trip.from), self.region(trip.to))
                }
                None => "on the road".to_string(),
            },
            Place::Gone(at) => format!("gone, last in {}", self.region(at)),
        }
    }

    fn person(&self, who: u32) -> PersonLine {
        let e = &self.s.entities[who as usize];
        PersonLine {
            id: e.id.short().to_string(),
            name: e.name.clone(),
            kind: named(
                self.s.tables.kinds.get(e.kind),
                self.names.kinds.iter().map(|k| (&k.id, &k.name)),
            ),
            place: self.place(e.place),
            gone: matches!(e.place, Place::Gone(_)),
        }
    }

    fn trip(&self, event: &Event, trip: &Trip) -> TripLine {
        TripLine {
            id: event.id.to_string(),
            from: self.region(trip.from),
            to: self.region(trip.to),
            who: trip.who.map(|who| self.who(who)).unwrap_or_default(),
            cargo: self.goods(trip.cargo),
            left: trip.left,
            arrives: trip.arrives,
            back: trip.back,
            waits: match trip.waits {
                None if trip.stopped(self.s.tick) => format!(
                    "Held until {}",
                    trip.held.and_then(|held| held.until).unwrap_or_default()
                ),
                None => String::new(),
                Some(Wait::Held) => "Held until somebody lets them go".to_string(),
                Some(Wait::Route) => format!(
                    "The route {} is closed",
                    self.s.tables.routes.get(trip.route).readable()
                ),
                Some(Wait::Room) => format!(
                    "{} has no room for {}",
                    self.region(trip.to),
                    self.goods(trip.cargo)
                ),
            },
        }
    }

    /// A change as part of a sentence: `42 grain to Brook with Tobin`.
    fn change(&self, change: &Change, here: u32) -> String {
        let at = |of: Holder| match of {
            Holder::Region(region) if region == here => String::new(),
            of => format!(" ({})", self.whose(of)),
        };
        let load = |who: Option<u32>, cargo| {
            let goods = self.goods(cargo);
            match (who, goods.is_empty()) {
                (Some(who), true) => self.who(who),
                (Some(who), false) => format!("{} with {goods}", self.who(who)),
                (None, _) => goods,
            }
        };
        match change {
            Change::Stock { of, resource, by } => {
                format!("{by:+} {}{}", self.resource(*resource), at(*of))
            }
            Change::Left {
                who,
                cargo,
                to,
                arrives,
                ..
            } => format!(
                "{} left for {}, there at {arrives}",
                load(*who, *cargo),
                self.region(*to)
            ),
            Change::Arrived {
                who,
                cargo,
                from,
                back,
                ..
            } => format!(
                "{} {} {}",
                load(*who, *cargo),
                if *back {
                    "came back without reaching"
                } else {
                    "arrived from"
                },
                self.region(*from)
            ),
            Change::TurnedBack { arrives, .. } => {
                format!("turned back, home at {arrives}")
            }
            Change::Held { until: None, .. } => "held on the road".to_string(),
            Change::Held {
                until: Some(until), ..
            } => format!("held on the road until {until}"),
            Change::LetGo { arrives, .. } => format!("let go, there at {arrives}"),
            Change::Field { of, field, value } => {
                format!("{} is {value}{}", self.word(*field), at(*of))
            }
            Change::Signalled { signal, to, at, .. } => {
                let signal = self.word(*signal);
                if *to == here {
                    format!("{signal} at {at}")
                } else {
                    format!("{signal} in {} at {at}", self.region(*to))
                }
            }
            Change::CalledOff { signal, .. } => format!("{} called off", self.word(*signal)),
            Change::TooLate { signal, who } => format!(
                "{} came to nothing: {} is gone",
                self.word(*signal),
                self.who(*who)
            ),
            Change::GaveUp { why } => format!("Gave up: {}", why.explain(self.s)),
            Change::Route { route, open } => format!(
                "{} {}",
                self.s.tables.routes.get(*route).readable(),
                if *open { "opened" } else { "closed" }
            ),
            Change::Spawned { who } => format!("{} came to be", self.who(*who)),
            Change::Retired { who, why } if why.is_empty() => format!("{} is gone", self.who(*who)),
            Change::Retired { who, why } => format!("{} is gone: {why}", self.who(*who)),
            Change::Related {
                who,
                to,
                relation,
                value,
            } => format!(
                "{}'s {} in {} is {value}",
                self.who(*who),
                self.word(*relation),
                self.who(*to)
            ),
            Change::Learned {
                who,
                field,
                of,
                value,
            } => format!(
                "{} heard {} in {} is {value}",
                self.who(*who),
                self.word(*field),
                self.whose(*of)
            ),
            Change::Told { message } => format!("told the game \"{message}\""),
            Change::Note { text } => text.clone(),
            Change::Body { who, what } => self.body(*who, what),
        }
    }

    /// A part by what its recipe calls it, or by its path when the recipe
    /// it grew under is another by now.
    fn part(&self, who: u32, path: &str) -> String {
        let found = self.s.creatures.as_ref().and_then(|all| {
            let creature = all.all.get(&who)?;
            let part = creature.plan.parts.get(creature.plan.find(path)?)?;
            let recipe = &all.version(creature).recipe;
            Some(recipe.parts[part.part].title().to_string())
        });
        found.unwrap_or_else(|| path.to_string())
    }

    fn body(&self, who: u32, what: &Bodily) -> String {
        let name = self.who(who);
        let parts = |paths: &[String]| {
            let mut count: Vec<(String, usize)> = Vec::new();
            for path in paths {
                let title = self.part(who, path);
                match count.iter_mut().find(|(t, _)| *t == title) {
                    Some((_, n)) => *n += 1,
                    None => count.push((title, 1)),
                }
            }
            let list: Vec<String> = count
                .into_iter()
                .map(|(title, n)| {
                    if n == 1 {
                        title
                    } else {
                        format!("{n} x {title}")
                    }
                })
                .collect();
            list.join(" and ")
        };
        match what {
            Bodily::Born { parents } if parents.is_empty() => format!("{name} hatched"),
            Bodily::Born { parents } => {
                let parents: Vec<String> = parents.iter().map(|p| self.who(*p)).collect();
                format!("{name} was born to {}", parents.join(" and "))
            }
            Bodily::Grew { parts: grew, again } => format!(
                "{name} grew {}{}",
                parts(grew),
                if *again { " again" } else { "" }
            ),
            Bodily::Mended { parts: whole } => format!("{name} mended {}", parts(whole)),
            Bodily::Hurt { part, amount } => {
                format!("{name}'s {} was hurt by {amount}", self.part(who, part))
            }
            Bodily::Lost { parts: lost } => format!("{name} lost {}", parts(lost)),
            Bodily::Salvaged { what } => format!("{what} was taken up from what {name} left"),
            Bodily::Remodelled { version } => {
                format!("{name} went over to version {} of its recipe", version + 1)
            }
            Bodily::Balked { part, why } => {
                format!("{name} couldn't grow {}: {why}", self.part(who, part))
            }
        }
    }

    fn line(&self, entry: &Entry) -> Line {
        let changes: Vec<String> = entry
            .changes
            .iter()
            .map(|change| self.change(change, entry.region))
            .collect();
        let mut text = changes.join(", ");
        if let Some(them) = entry.them
            && !text.contains(&self.who(them))
        {
            text = format!("{}: {text}", self.who(them));
        }
        Line {
            tick: entry.tick,
            region: self.region(entry.region),
            by: match &entry.by {
                By::Rule(rule) => self.rule(*rule),
                By::Arrival => "Arrival".to_string(),
                By::Command(from) => format!("Asked by {from}"),
                By::World => "The world".to_string(),
            },
            text,
            event: entry.event.map(|e| e.to_string()).unwrap_or_default(),
        }
    }
}

/// The name a creator gave it, or its id made readable.
fn named<'a>(id: &super::id::Id, list: impl Iterator<Item = (&'a String, &'a String)>) -> String {
    list.filter(|(_, name)| !name.trim().is_empty())
        .find(|(text, _)| super::id::Id::parse(text).as_ref() == Ok(id))
        .map_or_else(|| id.readable(), |(_, name)| name.trim().to_string())
}

impl World {
    /// What the inspector shows, with one region or entity up close.
    pub fn report(&mut self, focus: &Focus) -> Report {
        let behind = self.behind();
        let queue_bytes = self.queue_bytes();
        let region = super::id::Id::parse(&focus.region)
            .ok()
            .and_then(|id| self.s.region(&id));
        let person = super::id::Id::parse(&focus.person)
            .ok()
            .and_then(|id| self.s.entity(&id));
        let next = region.map(|at| self.rule_lines(at)).unwrap_or_default();
        self.look();
        let blocked = blocked(self.state(), self.spec());
        let w = Words {
            s: self.state(),
            names: self.spec(),
        };
        let overview = Overview {
            tick: w.s.tick,
            behind,
            held: self.held(),
            day_ticks: self.rules().day,
            done: w.s.done,
            waiting: w.s.events.len(),
            queue_bytes,
            regions: (0..w.s.regions.len() as u32)
                .map(|at| {
                    let here = &w.s.regions[at as usize];
                    let name = w.region(at);
                    RegionLine {
                        id: w.s.tables.regions.get(at).short().to_string(),
                        people: here.here.len(),
                        stock: amounts(&w, here.stock.iter().enumerate()),
                        blocked: blocked.iter().filter(|b| b.region == name).count(),
                        name,
                        near: false,
                    }
                })
                .collect(),
            people: (0..w.s.entities.len() as u32)
                .take(MANY)
                .map(|who| w.person(who))
                .collect(),
            trips: {
                let mut trips: Vec<&Event> =
                    w.s.events
                        .iter()
                        .filter(|e| matches!(e.what, What::Trip(_)))
                        .collect();
                trips.sort_unstable_by_key(|e| e.key);
                trips
                    .into_iter()
                    .take(MANY)
                    .filter_map(|e| match &e.what {
                        What::Trip(trip) => Some(w.trip(e, trip)),
                        _ => None,
                    })
                    .collect()
            },
            blocked,
            epochs: w
                .s
                .epochs
                .iter()
                .rev()
                .take(20)
                .map(|epoch| {
                    let text = match &epoch.what {
                        Turn::NewRules { .. } => "The rules changed".to_string(),
                        Turn::Away { ticks, dropped: 0 } => {
                            format!("{ticks} ticks went by with the game closed")
                        }
                        Turn::Away { ticks, dropped } => format!(
                            "{ticks} ticks went by with the game closed, and {dropped} more were past the limit"
                        ),
                    };
                    (epoch.tick, text)
                })
                .collect(),
            trouble: String::new(),
            repaired: String::new(),
        };
        Report {
            overview,
            materials: self.material_report(),
            families: w.families(),
            region: region.map(|at| region_view(&w, at, next)),
            person: person.map(|who| person_view(&w, who)),
        }
    }

    fn material_report(&self) -> Option<MaterialReport> {
        const SHOW: usize = 24;
        let field = self.materials()?;
        let spec = self.spec().materials.as_ref()?;
        let mut rows = Vec::new();
        if let Some((i, cell)) = spec.carried() {
            let drops = field.inventories()[i].water;
            let grams = drops * spec.grams_per_drop;
            rows.push((
                "Carried water".into(),
                format!("{} / {drops} drops / {grams} g", cell.id),
            ));
            if let Some(p) = self.pending_cargo() {
                rows.push((
                    "Waiting for body".into(),
                    format!("{} to {} drops at tick {}", p.before, p.after, p.tick),
                ));
            }
        }
        rows.push((
            "Owner".into(),
            format!(
                "{} / schema {} / topology {}",
                spec.region, spec.version, field.topology
            ),
        ));
        let water: u64 = field
            .inventories()
            .iter()
            .map(|cell| u64::from(cell.water))
            .sum();
        let energy: u128 = field
            .inventories()
            .iter()
            .map(|cell| u128::from(cell.heat))
            .sum();
        rows.push((
            "Water".into(),
            format!("{water} tokens in {} stores", spec.cells.len()),
        ));
        rows.push((
            "Heat".into(),
            format!(
                "{energy} tokens, {} added, {} removed",
                field.supplied, field.removed
            ),
        ));
        rows.push((
            "Work".into(),
            format!(
                "{} ticks pending, {} changes this tick",
                self.behind(),
                field.transitions().len()
            ),
        ));
        for (i, site) in spec.sites.iter().enumerate() {
            let moved = field.site_mask() & (1 << i) != 0;
            let (position, palette, gate) = if moved {
                (site.to, site.after, "permits")
            } else {
                (site.from, site.before, "blocks")
            };
            rows.push((
                format!("@{} site", site.cell),
                format!("{position:?} / ID {palette} / {gate} {}", site.valve),
            ));
        }
        for (cell, inventory) in spec.cells.iter().zip(field.inventories()).take(SHOW) {
            let mut values = format!(
                "{}/{} water, {} heat",
                inventory.water, cell.capacity, inventory.heat
            );
            for property in ["wet", "hot", "failed"] {
                if self.material_value(&cell.id, property) == Ok(1) {
                    values.push_str(", ");
                    values.push_str(property);
                }
            }
            if let Some(tick) = inventory.first_wet {
                values.push_str(&format!(", first wet at {tick}"));
            }
            rows.push((format!("@{}", cell.id), values));
        }
        if spec.cells.len() > SHOW {
            rows.push((
                "Other stores".into(),
                format!(
                    "{} more. Read each with a field block.",
                    spec.cells.len() - SHOW
                ),
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for (region, key) in spec.controls() {
            if !seen.insert(key) {
                continue;
            }
            if seen.len() > SHOW {
                rows.push(("Other controls".into(), "See the region fields".into()));
                break;
            }
            let value = self.rules().controls.read(&self.s.regions, region, key)?;
            rows.push((format!("{region} / {key}"), value.to_string()));
        }
        Some(MaterialReport {
            tick: field.tick,
            rows,
            trouble: self.material_trouble().to_string(),
        })
    }

    fn rule_lines(&self, region: u32) -> Vec<RuleLine> {
        let s = self.state();
        let w = Words {
            s,
            names: self.spec(),
        };
        let compiled: &Compiled = self.rules();
        let listens = &compiled.listens[region as usize];
        compiled
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.regions.contains(&region))
            .map(|(place, rule)| {
                let place = place as u32;
                let at_once = listens.laws.contains(&place);
                let next = if at_once {
                    s.regions[region as usize]
                        .steady
                        .iter()
                        .find(|steady| steady.place == place)
                        .map(|steady| {
                            // Counted up to where somebody last looked.
                            let late = (s.tick - steady.next).max(-1) / steady.every + 1;
                            if s.tick < steady.next {
                                steady.next
                            } else {
                                steady.next + late * steady.every
                            }
                        })
                } else {
                    s.timers
                        .iter()
                        .find(|t| t.place == place && t.region == region)
                        .map(|t| t.next)
                };
                RuleLine {
                    id: s.tables.rules.get(rule.id).short().to_string(),
                    name: w.rule(rule.id),
                    next,
                    waits_for: match &rule.trigger {
                        Trigger::Every { .. } => String::new(),
                        Trigger::Signal(signal) => w.word(*signal),
                        Trigger::Arrival(None) => "an arrival".to_string(),
                        Trigger::Arrival(Some(resource)) => {
                            format!("{} to arrive", w.resource(*resource))
                        }
                        Trigger::Stock {
                            resource,
                            below,
                            amount,
                        } => format!(
                            "{} to {} {amount}",
                            w.resource(*resource),
                            if *below { "fall below" } else { "reach" }
                        ),
                        Trigger::Random(_) => "chance".to_string(),
                    },
                    at_once,
                    each_time: listens
                        .not_laws
                        .iter()
                        .find(|(p, _)| *p == place)
                        .map(|(_, why)| why.clone())
                        .or_else(|| {
                            matches!(rule.body, Body::Provider { .. })
                                .then(|| "It runs a plugin's own code".to_string())
                        })
                        .unwrap_or_default(),
                }
            })
            .collect()
    }

    /// How much of the way a trip still has to go, 1 to 0, now and `part`
    /// of a tick later. While the world is behind, that is where it has got
    /// to, not where its clock is.
    pub fn way_left(&self, trip: &Trip, part: f64) -> f64 {
        if matches!(trip.waits, Some(Wait::Route | Wait::Room)) {
            return 0.0;
        }
        let s = self.state();
        let ahead = if s.tick < s.clock || trip.stopped(s.tick) {
            trip.ahead(s.tick) as f64
        } else {
            trip.ahead(s.tick) as f64 - part
        };
        (ahead / s.routes[trip.route as usize].ticks.max(1) as f64).clamp(0.0, 1.0)
    }
}

fn amounts<'a>(w: &Words, list: impl Iterator<Item = (usize, &'a i64)>) -> Vec<(String, i64)> {
    list.filter(|(_, n)| **n != 0)
        .map(|(resource, n)| (w.resource(resource as u32), *n))
        .collect()
}

fn blocked(s: &State, names: &super::spec::LivingSpec) -> Vec<Blocked> {
    let w = Words { s, names };
    let mut list: Vec<Blocked> = s
        .refused
        .iter()
        .map(|((rule, region), refused)| Blocked {
            region: w.region(*region),
            what: w.rule(*rule),
            why: refused.why.explain(s),
            since: refused.since,
            times: refused.times,
            fault: refused.why.is_fault(),
        })
        .collect();
    for event in s.events.iter() {
        if let What::Trip(trip) = &event.what
            && trip.waits.is_some()
        {
            let line = w.trip(event, trip);
            list.push(Blocked {
                region: line.to,
                what: match (line.who.as_str(), line.cargo.as_str()) {
                    ("", cargo) => cargo.to_string(),
                    (who, "") => who.to_string(),
                    (who, cargo) => format!("{who} with {cargo}"),
                },
                why: line.waits,
                since: trip.arrives,
                times: 1,
                fault: false,
            });
        }
    }
    list.sort_by(|a, b| b.fault.cmp(&a.fault).then(a.since.cmp(&b.since)));
    list
}

fn region_view(w: &Words, at: u32, rules: Vec<RuleLine>) -> RegionView {
    let here = &w.s.regions[at as usize];
    let mut signals: Vec<(String, i64, String)> =
        w.s.events
            .iter()
            .filter(|e| e.key.region == at)
            .filter_map(|e| match &e.what {
                What::Signal { signal, about, .. } => Some((
                    w.word(*signal),
                    e.key.tick,
                    about.map(|who| w.who(who)).unwrap_or_default(),
                )),
                What::Again { rule, them, .. } => Some((
                    format!("{} again", w.rule(*rule)),
                    e.key.tick,
                    them.map(|who| w.who(who)).unwrap_or_default(),
                )),
                _ => None,
            })
            .collect();
    signals.sort_by_key(|(_, tick, _)| *tick);
    RegionView {
        id: w.s.tables.regions.get(at).short().to_string(),
        name: w.region(at),
        revision: here.revision,
        stock: here
            .stock
            .iter()
            .enumerate()
            .map(|(resource, amount)| StockLine {
                resource: w.resource(resource as u32),
                amount: *amount,
                room: Some(here.room[resource]).filter(|room| *room < NO_LIMIT),
            })
            .collect(),
        fields: here
            .fields
            .iter()
            .map(|(field, value)| (w.word(*field), value.to_string()))
            .collect(),
        people: here
            .here
            .iter()
            .take(MANY)
            .map(|who| w.person(*who))
            .collect(),
        rules,
        signals,
        history: w.s.history[at as usize]
            .iter()
            .rev()
            .map(|entry| w.line(entry))
            .collect(),
        forgotten: w.s.forgotten[at as usize],
    }
}

fn person_view(w: &Words, who: u32) -> PersonView {
    let e = &w.s.entities[who as usize];
    PersonView {
        line: w.person(who),
        home: w.region(e.home),
        owner: e.owner,
        revision: e.revision,
        born: e.born,
        died: e.died,
        trip: match e.place {
            Place::Road(id) => w.s.events.trip(id).map(|(event, trip)| w.trip(event, trip)),
            _ => None,
        },
        stock: e
            .stock
            .iter()
            .map(|(resource, n)| (w.resource(*resource), *n))
            .collect(),
        fields: e
            .fields
            .iter()
            .map(|(field, value)| (w.word(*field), value.to_string()))
            .collect(),
        relations: e
            .relations
            .iter()
            .map(|((to, relation), value)| (w.who(*to), w.word(*relation), *value))
            .collect(),
        known: e
            .known
            .iter()
            .map(|k| (w.word(k.field), w.whose(k.of), k.value.to_string(), k.tick))
            .collect(),
        life: e.life.iter().rev().map(|entry| w.line(entry)).collect(),
        creature: w.creature(who).map(Box::new),
    }
}
