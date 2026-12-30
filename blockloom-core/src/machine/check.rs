//! What can be joined to what, what is wrong with a machine, and the plan a
//! sound one is run by.

use super::spec::*;
use crate::components::ActorComponent as C;
use crate::physics::joints::ConstraintKind;
use crate::physics::spec::BodyType;
use crate::project::Actor;
use crate::scene::BodyKind;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The most parts one machine has, and stops or wires one part has.
pub const MAX_PARTS: usize = 250;
pub const MAX_ENDS: usize = 32;

/// What goes through a wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortType {
    /// On, off or unknown. Any number of parts may listen to one.
    Signal,
    /// A counted resource. What leaves one store is what the other gets.
    Stock,
    /// A turning or sliding shaft: the far end goes as the near one does.
    Shaft,
}

impl PortType {
    pub fn name(self) -> &'static str {
        match self {
            PortType::Signal => "signal",
            PortType::Stock => "stock",
            PortType::Shaft => "shaft",
        }
    }
}

/// One place on a part where a wire goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Port {
    pub name: String,
    pub kind: PortType,
    pub output: bool,
    /// Whether an input takes several wires. An output always does.
    pub many: bool,
}

/// Every port of a part that does `does`, inputs first.
pub fn ports(does: &Does) -> Vec<Port> {
    let port = |name: &str, kind, output, many| Port {
        name: name.to_string(),
        kind,
        output,
        many,
    };
    use PortType::{Shaft, Signal, Stock};
    let input = |name: &str, kind| port(name, kind, false, false);
    let out = |name: &str, kind| port(name, kind, true, true);
    match does {
        Does::Control(_) | Does::Plate(_) => vec![out("on", Signal)],
        Does::Mover(mover) => {
            let mut all = vec![input("allow", Signal), input("drive", Signal)];
            for stop in &mover.stops {
                all.push(input(&format!("go:{}", stop.id), Signal));
            }
            if mover.cost.amount > 0 {
                all.push(input("power", Stock));
            }
            all.push(input("follow", Shaft));
            for stop in &mover.stops {
                all.push(out(&format!("at:{}", stop.id), Signal));
            }
            all.extend([out("moving", Signal), out("stuck", Signal)]);
            all.push(out("shaft", Shaft));
            all
        }
        Does::Logic(logic) => {
            let mut all = match logic.op {
                LogicOp::All | LogicOp::Any | LogicOp::Order => {
                    vec![port("in", Signal, false, true)]
                }
                LogicOp::Not | LogicOp::Delay => vec![input("in", Signal)],
                LogicOp::Latch => vec![input("set", Signal), input("reset", Signal)],
            };
            all.push(out("out", Signal));
            all
        }
        Does::Light(_) => vec![input("in", Signal)],
        Does::Store(_) => vec![
            port("fill", Stock, false, true),
            out("take", Stock),
            out("full", Signal),
            out("some", Signal),
            out("empty", Signal),
        ],
        Does::Flow(_) => vec![input("run", Signal), input("from", Stock), out("to", Stock)],
    }
}

/// The states a part can be said to be in.
pub fn states(does: &Does) -> Vec<String> {
    let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect();
    match does {
        Does::Mover(mover) => mover.stops.iter().map(|s| s.id.clone()).collect(),
        Does::Store(_) => words(&["full", "some", "empty"]),
        Does::Light(_) | Does::Flow(_) => Vec::new(),
        _ => words(&["on", "off"]),
    }
}

/// Something wrong, with what to do about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trouble {
    /// The part, wire, rule, place or way it is about. Empty for all of it.
    pub at: String,
    pub message: String,
    /// It works all the same, and may not be what was meant.
    #[serde(default)]
    pub warning: bool,
}

impl Trouble {
    pub fn new(at: &str, message: impl Into<String>) -> Self {
        Self {
            at: at.into(),
            message: message.into(),
            warning: false,
        }
    }

    pub fn warn(at: &str, message: impl Into<String>) -> Self {
        Self {
            warning: true,
            ..Self::new(at, message)
        }
    }
}

/// A signal some part puts out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Out {
    On,
    At(usize),
    Moving,
    Stuck,
    Full,
    Some,
    Empty,
}

/// Where an input gets its signal: the wire and what is at its other end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Feed {
    pub wire: usize,
    pub part: usize,
    pub out: Out,
}

/// What a [`Term`] comes down to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Is {
    /// Part and signal.
    So(usize, Out),
    /// Part whose signal is off.
    Off(usize),
    /// Someone at a place.
    Here(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cond {
    pub is: Is,
    pub not: bool,
}

/// A part's inputs, by what they are for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inputs {
    /// `in`, or `set`; `run` for a flow and `allow` for a mover.
    pub main: Vec<Feed>,
    pub reset: Option<Feed>,
    pub drive: Option<Feed>,
    /// Per stop.
    pub go: Vec<Option<Feed>>,
    /// Wire and store.
    pub from: Option<(usize, usize)>,
    pub to: Option<(usize, usize)>,
    /// Wire and mover that turns this one.
    pub follow: Option<(usize, usize)>,
}

/// A sound machine, with every name looked up.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub spec: MachineSpec,
    pub inputs: Vec<Inputs>,
    /// Logic that answers at once, each after what it reads.
    pub order: Vec<usize>,
    pub rules: Vec<Vec<Cond>>,
    pub ways: Vec<Vec<Cond>>,
    pub goal: Vec<Cond>,
    /// Names what is joined to what. Two plans with the same one behave alike.
    pub digest: u64,
    index: HashMap<String, usize>,
}

impl Plan {
    pub fn part(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    pub fn place(&self, id: &str) -> Option<usize> {
        self.spec.places.iter().position(|p| p.id == id)
    }

    pub fn mover(&self, part: usize) -> Option<&Mover> {
        match &self.spec.parts[part].does {
            Does::Mover(mover) => Some(mover),
            _ => None,
        }
    }

    /// Every mover, by part.
    pub fn movers(&self) -> impl Iterator<Item = (usize, &Mover)> {
        (0..self.spec.parts.len()).filter_map(|i| Some((i, self.mover(i)?)))
    }

    /// The stop a mover begins at.
    pub fn first_stop(&self, part: usize) -> usize {
        self.mover(part)
            .and_then(|m| m.stops.iter().position(|s| s.id == m.start))
            .unwrap_or(0)
    }

    /// What a mover pays for going to `stop`.
    pub fn cost(&self, part: usize, stop: usize) -> u32 {
        let Some(mover) = self.mover(part) else {
            return 0;
        };
        let asked = mover.cost.to.is_empty()
            || mover
                .stops
                .get(stop)
                .is_some_and(|s| mover.cost.to.contains(&s.id));
        if asked { mover.cost.amount } else { 0 }
    }

    /// A condition in words.
    pub fn say(&self, cond: &Cond) -> String {
        let title = |part: usize| self.spec.parts[part].title().to_string();
        let no = if cond.not { "not " } else { "" };
        match cond.is {
            Is::Here(place) => {
                let place = &self.spec.places[place];
                format!("someone {no}at {}", self.spec.title(&place.id))
            }
            Is::Off(part) => format!("{} {no}off", title(part)),
            Is::So(part, out) => format!("{} {no}{}", title(part), self.word(part, out)),
        }
    }

    /// That `cond` doesn't hold, as a sentence.
    pub fn deny(&self, cond: &Cond) -> String {
        let is = if cond.not { "is" } else { "isn't" };
        let title = |part: usize| self.spec.parts[part].title();
        match cond.is {
            Is::Here(place) => {
                let who = if cond.not { "Someone" } else { "Nobody" };
                let place = self.spec.title(&self.spec.places[place].id);
                format!("{who} is at {place}")
            }
            Is::Off(part) => format!("{} {is} off", title(part)),
            Is::So(part, out) => format!("{} {is} {}", title(part), self.word(part, out)),
        }
    }

    pub fn word(&self, part: usize, out: Out) -> String {
        match out {
            Out::On => "on".into(),
            Out::At(stop) => self
                .mover(part)
                .and_then(|m| m.stops.get(stop))
                .map_or_else(String::new, |s| s.id.clone()),
            Out::Moving => "moving".into(),
            Out::Stuck => "stuck".into(),
            Out::Full => "full".into(),
            Out::Some => "some".into(),
            Out::Empty => "empty".into(),
        }
    }
}

/// FNV-1a, so a digest is the same on every machine and in every version.
pub fn digest_of(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The digest of everything that changes how a machine behaves. Labels,
/// messages and the revision don't.
pub fn digest(spec: &MachineSpec) -> u64 {
    let mut bare = spec.clone();
    (bare.revision, bare.version) = (0, 0);
    bare.wants.clear();
    for part in &mut bare.parts {
        part.label.clear();
        part.tell.clear();
    }
    bare.rules.iter_mut().for_each(|r| r.label.clear());
    bare.places.iter_mut().for_each(|p| p.label.clear());
    bare.cargo.iter_mut().for_each(|c| c.label.clear());
    digest_of(serde_json::to_string(&bare).unwrap_or_default().as_bytes())
}

fn cond_of(
    spec: &MachineSpec,
    index: &HashMap<String, usize>,
    term: &Term,
) -> Result<Cond, String> {
    let done = |is| Ok(Cond { is, not: term.not });
    if let Some(place) = spec.places.iter().position(|p| p.id == term.part) {
        return done(Is::Here(place));
    }
    let Some(&part) = index.get(&term.part) else {
        return Err(format!(
            "speaks of \"{}\", which isn't here: pick a part or a place",
            term.part
        ));
    };
    let does = &spec.parts[part].does;
    let word = term.is.trim();
    let wrong = || {
        let known = states(does);
        let title = spec.parts[part].title();
        if known.is_empty() {
            format!("speaks of the state of {title}, which has none: pick another part")
        } else {
            format!("says {title} is \"{word}\": it can be {}", known.join(", "))
        }
    };
    match does {
        Does::Mover(mover) => match mover.stops.iter().position(|s| s.id == word) {
            Some(stop) => done(Is::So(part, Out::At(stop))),
            None => Err(wrong()),
        },
        Does::Store(_) => match word {
            "full" => done(Is::So(part, Out::Full)),
            "some" => done(Is::So(part, Out::Some)),
            "empty" => done(Is::So(part, Out::Empty)),
            _ => Err(wrong()),
        },
        Does::Light(_) | Does::Flow(_) => Err(wrong()),
        _ => match word {
            "on" => done(Is::So(part, Out::On)),
            "off" => done(Is::Off(part)),
            _ => Err(wrong()),
        },
    }
}

/// What `term` comes down to in `plan`.
pub fn cond(plan: &Plan, term: &Term) -> Result<Cond, String> {
    cond_of(&plan.spec, &plan.index, term)
}

fn out_of(does: &Does, port: &str) -> Option<Out> {
    Some(match (does, port) {
        (Does::Mover(mover), _) if port.starts_with("at:") => {
            Out::At(mover.stops.iter().position(|s| s.id == port[3..])?)
        }
        (_, "on" | "out") => Out::On,
        (_, "moving") => Out::Moving,
        (_, "stuck") => Out::Stuck,
        (_, "full") => Out::Full,
        (_, "some") => Out::Some,
        (_, "empty") => Out::Empty,
        _ => return None,
    })
}

/// Everything wrong with `spec` on its own, whatever scene it is in.
pub fn troubles(spec: &MachineSpec) -> Vec<Trouble> {
    match compile(spec) {
        Ok((_, warnings)) => warnings,
        Err(troubles) => troubles,
    }
}

/// The plan for `spec` and what is odd about it, or what is wrong with it.
pub fn compile(spec: &MachineSpec) -> Result<(Plan, Vec<Trouble>), Vec<Trouble>> {
    let mut out: Vec<Trouble> = Vec::new();
    if spec.version > FORMAT {
        return Err(vec![Trouble::new(
            "",
            format!(
                "This machine was made by a newer Blockloom (format {}): update to use it",
                spec.version
            ),
        )]);
    }
    let mut seen: HashSet<&str> = HashSet::new();
    let ids = (spec.parts.iter().map(|p| &p.id))
        .chain(spec.wires.iter().map(|w| &w.id))
        .chain(spec.rules.iter().map(|r| &r.id))
        .chain(spec.places.iter().map(|p| &p.id))
        .chain(spec.ways.iter().map(|w| &w.id))
        .chain(spec.cargo.iter().map(|c| &c.id));
    for id in ids {
        if id.trim().is_empty() {
            out.push(Trouble::new("", "Something here has no id: give it one"));
        } else if !seen.insert(id) {
            out.push(Trouble::new(
                id,
                format!("Two things have the id \"{id}\": give one of them another"),
            ));
        }
    }
    let index: HashMap<String, usize> = spec
        .parts
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.clone(), i))
        .collect();
    if spec.parts.len() > MAX_PARTS {
        out.push(Trouble::new(
            "",
            format!("This machine has more than {MAX_PARTS} parts: split it into several"),
        ));
        return Err(out);
    }
    parts(spec, &mut out);
    let inputs = wires(spec, &index, &mut out);
    let order = in_order(spec, &inputs, &mut out);
    let conds = |at: &str, terms: &[Term], out: &mut Vec<Trouble>| -> Vec<Cond> {
        let mut found = Vec::new();
        for term in terms {
            match cond_of(spec, &index, term) {
                Ok(cond) => found.push(cond),
                Err(why) => out.push(Trouble::new(at, format!("{} {why}", spec.title(at)))),
            }
        }
        found
    };
    let mut rules = Vec::new();
    for rule in &spec.rules {
        let never = conds(&rule.id, &rule.never, &mut out);
        let name = if rule.label.is_empty() {
            &rule.id
        } else {
            &rule.label
        };
        let holds = |c: &Cond| match c.is {
            Is::So(part, _) | Is::Off(part) => {
                matches!(spec.parts[part].does, Does::Mover(_) | Does::Control(_))
            }
            Is::Here(_) => false,
        };
        if rule.never.is_empty() {
            out.push(Trouble::new(
                &rule.id,
                format!("The rule {name} forbids nothing: say what must never be so"),
            ));
        } else if never.iter().any(|c| matches!(c.is, Is::Here(_))) {
            out.push(Trouble::new(
                &rule.id,
                format!("The rule {name} speaks of a place, and people can't be held back: speak of parts"),
            ));
        } else if !never.is_empty() && !never.iter().any(holds) {
            out.push(Trouble::new(
                &rule.id,
                format!(
                    "Nothing in the rule {name} can be held back: put a mover or a control in it"
                ),
            ));
        }
        let part_of = |c: &Cond| match c.is {
            Is::So(part, _) | Is::Off(part) => Some(part),
            Is::Here(_) => None,
        };
        let turned = never
            .iter()
            .filter_map(part_of)
            .find(|p| inputs[*p].follow.is_some());
        if let Some(part) = turned {
            out.push(Trouble::new(
                &rule.id,
                format!(
                    "The rule {name} speaks of {}, which goes as its shaft does: speak of what turns it",
                    spec.parts[part].title()
                ),
            ));
        } else if never.iter().any(holds)
            && let Some(part) = never.iter().filter(|c| !holds(c)).find_map(part_of)
        {
            out.push(Trouble::warn(
                &rule.id,
                format!(
                    "Nothing holds back {}, so the rule {name} is broken if it changes last: give the others another way out",
                    spec.parts[part].title()
                ),
            ));
        }
        rules.push(never);
    }
    out.extend(contradictions(spec, &rules));
    for place in &spec.places {
        if !place.on.is_empty()
            && !index
                .get(&place.on)
                .is_some_and(|&p| matches!(spec.parts[p].does, Does::Mover(_)))
        {
            out.push(Trouble::new(
                &place.id,
                format!(
                    "{} goes along with \"{}\", which isn't a mover: pick one",
                    spec.title(&place.id),
                    place.on
                ),
            ));
        }
    }
    let place = |id: &str| spec.places.iter().any(|p| p.id == id);
    let mut ways = Vec::new();
    for way in &spec.ways {
        for end in [&way.from, &way.to] {
            if !place(end) {
                out.push(Trouble::new(
                    &way.id,
                    format!(
                        "The way {} leads to \"{end}\", which is no place here: pick one",
                        way.id
                    ),
                ));
            }
        }
        ways.push(conds(&way.id, &way.when, &mut out));
    }
    for part in &spec.parts {
        let at = match &part.does {
            Does::Control(c) => &c.place,
            Does::Plate(p) => &p.place,
            _ => continue,
        };
        if !at.is_empty() && !place(at) {
            out.push(Trouble::new(
                &part.id,
                format!(
                    "{} is at \"{at}\", which is no place here: pick one",
                    part.title()
                ),
            ));
        }
    }
    for cargo in &spec.cargo {
        if !place(&cargo.place) {
            out.push(Trouble::new(
                &cargo.id,
                format!(
                    "{} begins nowhere: say at which place",
                    spec.title(&cargo.id)
                ),
            ));
        }
    }
    if !spec.goal.is_empty() && !place(&spec.start) {
        out.push(Trouble::new(
            "",
            "There is a goal and nowhere to begin: say which place a player starts at",
        ));
    }
    let goal = conds("", &spec.goal, &mut out);
    for want in &spec.wants {
        match want {
            Want::Needs { part } if !index.contains_key(part) => out.push(Trouble::new(
                "",
                format!("Something is wanted of \"{part}\", which isn't here: pick a part"),
            )),
            Want::Before { first, then } => {
                conds("", std::slice::from_ref(first), &mut out);
                conds("", std::slice::from_ref(then), &mut out);
            }
            _ => {}
        }
    }
    if out.iter().any(|t| !t.warning) {
        return Err(out);
    }
    Ok((
        Plan {
            spec: spec.clone(),
            inputs,
            order,
            rules,
            ways,
            goal,
            digest: digest(spec),
            index,
        },
        out,
    ))
}

fn parts(spec: &MachineSpec, out: &mut Vec<Trouble>) {
    for part in &spec.parts {
        let (id, title) = (part.id.as_str(), part.title());
        match &part.does {
            Does::Mover(mover) => {
                if mover.stops.is_empty() {
                    out.push(Trouble::new(
                        id,
                        format!("{title} has nowhere to go: give it stops"),
                    ));
                }
                if mover.stops.len() > MAX_ENDS {
                    out.push(Trouble::new(
                        id,
                        format!("{title} has more than {MAX_ENDS} stops: use several movers"),
                    ));
                }
                let mut names = HashSet::new();
                for (i, stop) in mover.stops.iter().enumerate() {
                    if stop.id.is_empty() || stop.id.contains(':') {
                        out.push(Trouble::new(
                            id,
                            format!("A stop of {title} has no good name: use a word such as open"),
                        ));
                    } else if !names.insert(&stop.id) {
                        out.push(Trouble::new(
                            id,
                            format!("{title} has two stops called {}: rename one", stop.id),
                        ));
                    }
                    let close = mover.stops[..i]
                        .iter()
                        .find(|s| (s.at - stop.at).abs() <= mover.within * 2.0);
                    if let Some(other) = close {
                        out.push(Trouble::new(
                            id,
                            format!(
                                "The stops {} and {} of {title} are too close to tell apart: move one or make Within smaller",
                                other.id, stop.id
                            ),
                        ));
                    }
                }
                if !mover.start.is_empty() && !mover.stops.iter().any(|s| s.id == mover.start) {
                    out.push(Trouble::new(
                        id,
                        format!(
                            "{title} begins at \"{}\", which is no stop of it: pick one",
                            mover.start
                        ),
                    ));
                }
                if let Drive::Slide { axis } | Drive::Turn { axis } = &mover.drive {
                    let long: f32 = axis.iter().map(|v| v * v).sum();
                    if !long.is_finite() || long < 1e-8 {
                        out.push(Trouble::new(
                            id,
                            format!("{title} has no direction to go in: set its axis"),
                        ));
                    }
                }
                if let Drive::Joint { constraint } = &mover.drive
                    && constraint.trim().is_empty()
                {
                    out.push(Trouble::new(
                        id,
                        format!("{title} names no constraint: pick a hinge or slider of its actor"),
                    ));
                }
                if let Some(to) = mover
                    .cost
                    .to
                    .iter()
                    .find(|to| !mover.stops.iter().any(|s| s.id == **to))
                {
                    out.push(Trouble::new(
                        id,
                        format!(
                            "{title} pays for going to \"{to}\", which is no stop of it: pick one"
                        ),
                    ));
                }
            }
            Does::Store(store) if store.resource.is_empty() => out.push(Trouble::new(
                id,
                format!("{title} holds nothing in particular: name its resource"),
            )),
            _ => {}
        }
    }
}

fn wires(
    spec: &MachineSpec,
    index: &HashMap<String, usize>,
    out: &mut Vec<Trouble>,
) -> Vec<Inputs> {
    let mut inputs: Vec<Inputs> = spec
        .parts
        .iter()
        .map(|p| Inputs {
            go: match &p.does {
                Does::Mover(m) => vec![None; m.stops.len()],
                _ => Vec::new(),
            },
            ..Inputs::default()
        })
        .collect();
    let mut taken: HashSet<(usize, &str)> = HashSet::new();
    for (n, wire) in spec.wires.iter().enumerate() {
        let id = wire.id.as_str();
        let end = |end: &End, output: bool| -> Result<(usize, Port), String> {
            let &part = index.get(&end.part).ok_or_else(|| {
                format!("The wire {id} goes to \"{}\", which isn't here: join it to a part or delete it", end.part)
            })?;
            let does = &spec.parts[part].does;
            let port = ports(does)
                .into_iter()
                .find(|p| p.name == end.port && p.output == output);
            port.map(|port| (part, port)).ok_or_else(|| {
                let known: Vec<String> = ports(does)
                    .into_iter()
                    .filter(|p| p.output == output)
                    .map(|p| p.name)
                    .collect();
                let side = if output { "output" } else { "input" };
                format!(
                    "{} has no {side} called \"{}\": it has {}",
                    spec.parts[part].title(),
                    end.port,
                    if known.is_empty() {
                        "none".into()
                    } else {
                        known.join(", ")
                    }
                )
            })
        };
        let (from, to) = match (end(&wire.from, true), end(&wire.to, false)) {
            (Ok(from), Ok(to)) => (from, to),
            (from, to) => {
                for why in [from.err(), to.err()].into_iter().flatten() {
                    out.push(Trouble::new(id, why));
                }
                continue;
            }
        };
        if from.1.kind != to.1.kind {
            out.push(Trouble::new(
                id,
                format!(
                    "The wire {id} joins a {} to a {}: join ports of one type",
                    from.1.kind.name(),
                    to.1.kind.name()
                ),
            ));
            continue;
        }
        if !to.1.many && !taken.insert((to.0, wire.to.port.as_str())) {
            out.push(Trouble::new(
                id,
                format!(
                    "Two wires go into {} of {}: put an Any or All part between",
                    to.1.name,
                    spec.parts[to.0].title()
                ),
            ));
            continue;
        }
        let part = &mut inputs[to.0];
        match to.1.kind {
            PortType::Signal => {
                let Some(put) = out_of(&spec.parts[from.0].does, &wire.from.port) else {
                    continue;
                };
                let feed = Feed {
                    wire: n,
                    part: from.0,
                    out: put,
                };
                match to.1.name.as_str() {
                    "reset" => part.reset = Some(feed),
                    "drive" => part.drive = Some(feed),
                    name if name.starts_with("go:") => {
                        if let Does::Mover(mover) = &spec.parts[to.0].does
                            && let Some(stop) = mover.stops.iter().position(|s| s.id == name[3..])
                        {
                            part.go[stop] = Some(feed);
                        }
                    }
                    _ => part.main.push(feed),
                }
            }
            PortType::Stock => match to.1.name.as_str() {
                "fill" => {
                    let flow = &mut inputs[from.0];
                    if flow.to.is_some() {
                        out.push(Trouble::new(
                            id,
                            format!(
                                "{} fills two stores: use one Flow for each",
                                spec.parts[from.0].title()
                            ),
                        ));
                    }
                    flow.to = Some((n, to.0));
                }
                _ => part.from = Some((n, from.0)),
            },
            PortType::Shaft => part.follow = Some((n, from.0)),
        }
    }
    stocks(spec, &inputs, out);
    shafts(spec, &inputs, out);
    for (part, input) in spec.parts.iter().zip(&inputs) {
        let (id, title) = (part.id.as_str(), part.title());
        match &part.does {
            Does::Mover(mover) => {
                let asked = input.drive.is_some() || input.go.iter().any(Option::is_some);
                if input.drive.is_some() && input.go.iter().any(Option::is_some) {
                    out.push(Trouble::new(
                        id,
                        format!("{title} is told where to go by Drive and by Go: use one of them"),
                    ));
                }
                if input.follow.is_some() && asked {
                    out.push(Trouble::new(
                        id,
                        format!(
                            "{title} is on a shaft and told where to go as well: take one away"
                        ),
                    ));
                }
                if input.drive.is_some() && mover.stops.len() < 2 {
                    out.push(Trouble::new(
                        id,
                        format!(
                            "Drive takes {title} between two stops, and it has one: add another"
                        ),
                    ));
                }
                if mover.cost.amount > 0 && input.from.is_none() {
                    out.push(Trouble::new(
                        id,
                        format!(
                            "{title} uses something up and is joined to no store: wire one to Power"
                        ),
                    ));
                }
            }
            Does::Logic(logic) => {
                let count = input.main.len();
                if count > MAX_ENDS {
                    out.push(Trouble::new(
                        id,
                        format!("More than {MAX_ENDS} wires go into {title}: join some first"),
                    ));
                } else if count == 0 {
                    out.push(Trouble::new(
                        id,
                        format!("Nothing goes into {title}: wire something to it"),
                    ));
                } else if count == 1 && matches!(logic.op, LogicOp::Order) {
                    out.push(Trouble::warn(
                        id,
                        format!("{title} puts one thing in order: wire more to it"),
                    ));
                }
            }
            Does::Light(_) if input.main.is_empty() => out.push(Trouble::warn(
                id,
                format!("{title} shows nothing: wire a signal to it"),
            )),
            _ => {}
        }
    }
    inputs
}

fn stocks(spec: &MachineSpec, inputs: &[Inputs], out: &mut Vec<Trouble>) {
    let store = |part: usize| match &spec.parts[part].does {
        Does::Store(store) => Some(store),
        _ => None,
    };
    for (part, input) in spec.parts.iter().zip(inputs) {
        if !matches!(part.does, Does::Flow(_)) {
            continue;
        }
        let (id, title) = (part.id.as_str(), part.title());
        let (Some((_, from)), Some((_, to))) = (input.from, input.to) else {
            out.push(Trouble::new(
                id,
                format!("{title} needs a store on both sides: wire From and To"),
            ));
            continue;
        };
        let (Some(a), Some(b)) = (store(from), store(to)) else {
            continue;
        };
        if from == to {
            out.push(Trouble::new(
                id,
                format!("{title} fills the store it takes from: join it to another"),
            ));
        } else if !a.resource.eq_ignore_ascii_case(&b.resource) {
            out.push(Trouble::new(
                id,
                format!(
                    "{title} takes {} and {} holds {}: join stores of the same thing",
                    a.resource,
                    spec.parts[to].title(),
                    b.resource
                ),
            ));
        }
    }
}

fn shafts(spec: &MachineSpec, inputs: &[Inputs], out: &mut Vec<Trouble>) {
    for (i, part) in spec.parts.iter().enumerate() {
        let mut at = i;
        for _ in 0..spec.parts.len() {
            match inputs[at].follow {
                Some((_, from)) => at = from,
                None => break,
            }
            if at == i {
                out.push(Trouble::new(
                    &part.id,
                    format!(
                        "The shaft of {} comes back to itself: take one wire away",
                        part.title()
                    ),
                ));
                break;
            }
        }
    }
}

/// Whether what `wire` carries comes straight back to where it is from, with
/// nothing on the way that takes a moment.
pub fn goes_round(spec: &MachineSpec, wire: &Wire) -> bool {
    let shaft = wire.to.port == "follow";
    let passes = |id: &str| {
        spec.part(id).is_some_and(|p| match &p.does {
            Does::Logic(l) => !shaft && matches!(l.op, LogicOp::All | LogicOp::Any | LogicOp::Not),
            Does::Mover(_) => shaft,
            _ => false,
        })
    };
    let mut seen = HashSet::new();
    let mut next = vec![wire.to.part.as_str()];
    while let Some(at) = next.pop() {
        if !passes(at) || !seen.insert(at) {
            continue;
        }
        if at == wire.from.part {
            return true;
        }
        let onward = spec.wires.iter().filter(|w| w.from.part == at);
        next.extend(
            onward
                .filter(|w| (w.to.port == "follow") == shaft)
                .map(|w| w.to.part.as_str()),
        );
    }
    false
}

/// Logic that answers at once, each after everything it reads. A loop with
/// nothing in it that takes a moment has no answer.
fn in_order(spec: &MachineSpec, inputs: &[Inputs], out: &mut Vec<Trouble>) -> Vec<usize> {
    let instant = |i: usize| {
        matches!(&spec.parts[i].does, Does::Logic(l)
            if matches!(l.op, LogicOp::All | LogicOp::Any | LogicOp::Not))
    };
    let mut order = Vec::new();
    // 0 not seen, 1 being looked at, 2 done.
    let mut mark = vec![0u8; spec.parts.len()];
    for start in (0..spec.parts.len()).filter(|i| instant(*i)) {
        let mut stack = vec![(start, 0usize)];
        while let Some((at, next)) = stack.pop() {
            if next == 0 {
                if mark[at] != 0 {
                    continue;
                }
                mark[at] = 1;
            }
            let Some(feed) = inputs[at].main.get(next) else {
                mark[at] = 2;
                order.push(at);
                continue;
            };
            stack.push((at, next + 1));
            if !instant(feed.part) || mark[feed.part] == 2 {
                continue;
            }
            if mark[feed.part] == 1 {
                let from = stack.iter().position(|(p, _)| *p == feed.part).unwrap_or(0);
                let loop_: Vec<&str> = stack[from..]
                    .iter()
                    .rev()
                    .map(|(p, _)| spec.parts[*p].title())
                    .collect();
                out.push(Trouble::new(
                    &spec.parts[at].id,
                    format!(
                        "{} wait for each other: put a Delay or a Latch in the loop",
                        loop_.join(" and ")
                    ),
                ));
                return order;
            }
            stack.push((feed.part, 0));
        }
    }
    order
}

/// Rules that leave a mover nowhere to be, or the machine nowhere to begin.
fn contradictions(spec: &MachineSpec, rules: &[Vec<Cond>]) -> Vec<Trouble> {
    let mut out = Vec::new();
    // Stops each mover may never be at, whatever the rest does.
    let mut barred: BTreeMap<usize, HashSet<usize>> = BTreeMap::new();
    for rule in rules {
        if let [cond] = rule.as_slice()
            && let Is::So(part, Out::At(stop)) = cond.is
            && let Does::Mover(mover) = &spec.parts[part].does
        {
            let set = barred.entry(part).or_default();
            if cond.not {
                set.extend((0..mover.stops.len()).filter(|s| *s != stop));
            } else {
                set.insert(stop);
            }
        }
    }
    for (part, stops) in barred {
        if let Does::Mover(mover) = &spec.parts[part].does
            && stops.len() >= mover.stops.len()
        {
            out.push(Trouble::new(
                &spec.parts[part].id,
                format!(
                    "The rules contradict each other: they leave {} no stop at all. Take one of them away",
                    spec.parts[part].title()
                ),
            ));
        }
    }
    for (rule, conds) in spec.rules.iter().zip(rules) {
        let so = conds.iter().all(|cond| {
            let is = match cond.is {
                Is::So(part, out) => match (&spec.parts[part].does, out) {
                    (Does::Mover(mover), Out::At(stop)) => {
                        let first = mover.stops.iter().position(|s| s.id == mover.start);
                        first.unwrap_or(0) == stop
                    }
                    (Does::Store(store), Out::Full) => {
                        store.endless || store.amount >= store.capacity
                    }
                    (Does::Store(store), Out::Some) => store.endless || store.amount > 0,
                    (Does::Store(store), Out::Empty) => !store.endless && store.amount == 0,
                    (Does::Control(_), _) => false,
                    // Only a run can say.
                    _ => return false,
                },
                Is::Off(part) if matches!(spec.parts[part].does, Does::Control(_)) => true,
                _ => return false,
            };
            is != cond.not
        });
        if so && !conds.is_empty() {
            let name = if rule.label.is_empty() {
                &rule.id
            } else {
                &rule.label
            };
            out.push(Trouble::new(
                &rule.id,
                format!(
                    "The rule {name} is broken before anything moves: change where parts begin"
                ),
            ));
        }
    }
    out
}

// ─── In its scene ───────────────────────────────────────────────────────────

/// Which actor each part, place and piece of cargo is, by index.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bound {
    pub parts: Vec<Option<String>>,
    pub places: Vec<Option<String>>,
    pub cargo: Vec<Option<String>>,
    /// The corridor each mover on rails goes along.
    pub rails: Vec<Option<String>>,
}

/// Movers whose actor the world's materials move already. Two that each say
/// where one body stands would pull it to and fro, so only one may.
pub fn claimed(
    spec: &MachineSpec,
    bound: &Bound,
    living: &crate::living::LivingSpec,
) -> Vec<Trouble> {
    let materials = living.materials.as_ref().filter(|_| living.enabled);
    let moved = |id: &String| materials.is_some_and(|m| m.bindings.iter().any(|b| b.actor == *id));
    let parts = spec.parts.iter().zip(&bound.parts);
    parts
        .filter(|(part, actor)| {
            matches!(part.does, Does::Mover(_)) && actor.as_ref().is_some_and(moved)
        })
        .map(|(part, _)| {
            let title = part.title();
            Trouble::new(
                &part.id,
                format!(
                    "{title} is moved by the world's materials already: take one of them off it"
                ),
            )
        })
        .collect()
}

/// Finds a machine's actors and says which can't do what they are there for.
pub fn bind(spec: &MachineSpec, root: &Actor, actors: &[Actor]) -> (Bound, Vec<Trouble>) {
    let finder = Finder::new(root, actors);
    let mut out = Vec::new();
    let mut bound = Bound::default();
    let mut moved: HashMap<String, &str> = HashMap::new();
    for part in &spec.parts {
        let (id, title) = (part.id.as_str(), part.title());
        let free = matches!(part.does, Does::Logic(_) | Does::Store(_) | Does::Flow(_));
        bound.rails.push(None);
        if part.actor.is_empty() && free {
            bound.parts.push(None);
            continue;
        }
        let actor = match finder.find(&part.actor) {
            Ok(actor) => actor,
            Err(why) => {
                out.push(Trouble::new(id, format!("{title} {why}")));
                bound.parts.push(None);
                continue;
            }
        };
        bound.parts.push(Some(actor.id.clone()));
        match &part.does {
            Does::Mover(mover) => {
                if let Some(other) = moved.insert(actor.id.clone(), title) {
                    out.push(Trouble::new(
                        id,
                        format!(
                            "{title} and {other} both move {}: give each its own actor",
                            actor.name
                        ),
                    ));
                }
                if let Err(why) = can_move(mover, actor) {
                    out.push(Trouble::new(id, format!("{title}: {why}")));
                }
                if let Drive::Rail { corridor, .. } = &mover.drive {
                    match finder.find(corridor) {
                        Ok(rail) if rail.components.contains("Corridor") => {
                            *bound.rails.last_mut().expect("just pushed") = Some(rail.id.clone());
                        }
                        Ok(rail) => out.push(Trouble::new(
                            id,
                            format!(
                                "{title} runs along {}, which is no corridor: pick one",
                                rail.name
                            ),
                        )),
                        Err(why) => {
                            out.push(Trouble::new(id, format!("The rail of {title} {why}")))
                        }
                    }
                }
            }
            Does::Plate(_) => {
                if !actor.components.colliders().any(|c| c.trigger) {
                    out.push(Trouble::new(
                        id,
                        format!(
                            "{title} can't feel anything: give {} a collider that is a trigger",
                            actor.name
                        ),
                    ));
                }
            }
            Does::Light(_) if !actor.components.contains("Look") => out.push(Trouble::new(
                id,
                format!("{title} can't be seen: give {} a Look", actor.name),
            )),
            _ => {}
        }
    }
    let find = |id: &str, name: &str, out: &mut Vec<Trouble>| -> Option<String> {
        if name.is_empty() {
            return None;
        }
        match finder.find(name) {
            Ok(actor) => Some(actor.id.clone()),
            Err(why) => {
                out.push(Trouble::new(id, format!("{} {why}", spec.title(id))));
                None
            }
        }
    };
    bound.places = (spec.places.iter())
        .map(|p| find(&p.id, &p.actor, &mut out))
        .collect();
    bound.cargo = (spec.cargo.iter())
        .map(|c| find(&c.id, &c.actor, &mut out))
        .collect();
    (bound, out)
}

fn can_move(mover: &Mover, actor: &Actor) -> Result<(), String> {
    let body = actor.components.rigidbody().map(|r| r.body_type);
    let legacy = actor
        .components
        .contains("Body")
        .then(|| actor.components.physics().body);
    if let Drive::Joint { constraint } = &mover.drive {
        let found = actor
            .components
            .constraints()
            .enumerate()
            .find(|(i, c)| c.handle(*i).eq_ignore_ascii_case(constraint.trim()));
        let Some((_, spec)) = found else {
            return Err(format!(
                "{} has no constraint called \"{constraint}\": add a hinge or a slider by that name",
                actor.name
            ));
        };
        if !matches!(spec.kind, ConstraintKind::Hinge | ConstraintKind::Slider) {
            return Err(format!(
                "the constraint {constraint} is a {}: use a hinge or a slider",
                spec.kind.name()
            ));
        }
        if !spec.enabled {
            return Err(format!("the constraint {constraint} is off: turn it on"));
        }
        if body != Some(BodyType::Dynamic) {
            return Err(format!(
                "{} doesn't move by physics: make its Rigidbody dynamic",
                actor.name
            ));
        }
        if spec.limit.enabled
            && let Some(stop) = mover.stops.iter().find(|s| {
                s.at < spec.limit.min - mover.within || s.at > spec.limit.max + mover.within
            })
        {
            return Err(format!(
                "its stop {} is past the limit of {constraint}: move the stop or the limit",
                stop.id
            ));
        }
        return Ok(());
    }
    if body == Some(BodyType::Kinematic) || legacy == Some(BodyKind::Kinematic) {
        Ok(())
    } else {
        Err(format!(
            "{} isn't moved by hand: make its Rigidbody kinematic",
            actor.name
        ))
    }
}

/// Everything wrong with every machine of a scene, by actor.
pub fn in_scene(actors: &[Actor], living: &crate::living::LivingSpec) -> Vec<(String, Trouble)> {
    let mut out = Vec::new();
    for actor in actors {
        for component in actor.components.iter() {
            let C::Machine { machine } = component else {
                continue;
            };
            if !machine.enabled {
                continue;
            }
            let mut found = troubles(machine);
            let (bound, wrong) = bind(machine, actor, actors);
            found.extend(wrong);
            found.extend(claimed(machine, &bound, living));
            out.extend(found.into_iter().map(|t| (actor.id.clone(), t)));
        }
    }
    out
}
