//! A machine at work. [`Run::step`] is the one place its state changes: it
//! takes what was asked and what was measured, settles everything once, and
//! says what to do. Whatever is outside can ask, and can't reach in.
//!
//! Three things are kept apart. A mover is *told* to go when its signal,
//! the rules and its store allow it. It is *carried out* by physics. It has
//! *arrived* only once a measurement made after physics finds it there, so
//! a timer that ran out or a target that was set is never taken for it.

use super::check::{Bound, Cond, Feed, Is, Out, Plan};
use super::spec::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Answers kept for each sender. An older number is turned down unread.
const ANSWERS: usize = 64;
/// Senders whose numbers are remembered.
const SENDERS: usize = 4096;

/// On, off, or nobody can say.
pub type Signal = Option<bool>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Nobody has measured where it is yet.
    #[default]
    Unsure,
    /// At a stop, seen there.
    Rest,
    Going,
    /// On the way back to where it came from, after giving in.
    Back,
    /// Gave in for good. Only a reset gets it going.
    Stuck,
}

/// Goes a mover makes for one ask before it wants to be asked again.
const TRIES: u32 = 3;

/// How one mover stands.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MoverState {
    pub phase: Phase,
    /// The stop it was last seen at.
    pub at: usize,
    pub to: usize,
    /// Where somebody wants it, until it is there.
    pub want: Option<usize>,
    /// The number of the go it is on. No two goes share one.
    pub go: u64,
    /// Where its motor aims, and how fast that moves.
    pub set: f32,
    pace: f32,
    /// Where it was last measured.
    pub seen: f32,
    /// Seconds it has been held up, still, and out of sight.
    held: f32,
    still: f32,
    lost: f32,
    /// How often it gave in running, and seconds until it may try again.
    tries: u32,
    rest: f32,
    /// Set aside for this go, and used up when it arrives.
    pub paid: u32,
    /// Why it isn't going, or gave in.
    pub why: String,
    /// What each Go input last said.
    told: Vec<Signal>,
}

/// What the other kinds of part remember.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub on: bool,
    /// Seconds a pulse has left, a delay has waited or a flow has run.
    pub clock: f32,
    /// How far an Order has come.
    pub done: usize,
    was: Vec<bool>,
    pub amount: u32,
    /// Set aside by movers on their way.
    pub held: u32,
    /// Came out of an endless store here, and was used up from it.
    pub made: u64,
    pub used: u64,
    /// Why a flow isn't flowing.
    pub why: String,
}

/// Whether an ask went through.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Answer {
    pub ok: bool,
    /// Why not. Empty when it did.
    pub why: String,
}

impl Answer {
    fn yes() -> Self {
        Self {
            ok: true,
            why: String::new(),
        }
    }

    fn no(why: impl Into<String>) -> Self {
        Self {
            ok: false,
            why: why.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
struct Sender {
    /// Everything up to here is too old to answer.
    floor: u64,
    kept: BTreeMap<u64, (Act, Answer)>,
}

/// What somebody asks of a machine.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    /// Works a control.
    Work { part: String },
    /// Sends a mover that no signal drives.
    Send { part: String, to: String },
    /// Calls back a mover on its way.
    Cancel { part: String },
    /// Gets a stuck part going, or all of them.
    Reset { part: String },
    /// Cuts a wire or mends it.
    Wire { wire: String, cut: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    /// Who asks, by id.
    pub by: String,
    pub act: Act,
    /// The sender's own number for it. The same one again gets the first
    /// answer and does nothing.
    pub ticket: Option<u64>,
    /// The wiring it was worked out from, see [`Run::wiring`].
    pub seen: Option<u64>,
    /// Whether they may, as the world stands now, or why not.
    pub may: Result<(), String>,
}

/// Where a mover is, measured after physics this step.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Measure {
    pub at: f32,
    pub speed: f32,
    /// What stands in its way, if a mover moved by hand looked.
    pub blocked: Option<String>,
}

/// What a machine is told each step.
#[derive(Debug, Clone, Default)]
pub struct Told {
    pub seconds: f32,
    pub asks: Vec<Ask>,
    /// By part: what is on each plate enough, and where each mover is.
    pub plates: BTreeMap<usize, Signal>,
    pub movers: BTreeMap<usize, Measure>,
    /// Parts whose actor isn't there.
    pub gone: BTreeSet<usize>,
}

/// What to do with a mover's motor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Motor {
    /// Aim for this, in the mover's own units.
    Aim(f32),
    /// Stand here at once: a saved machine is put back up.
    Put(f32),
    LetGo,
}

/// Something that happened, once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Happened {
    pub part: String,
    pub what: What,
    /// In words.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// A part says something else than before: its new state.
    Changed(String),
    Left {
        to: String,
        go: u64,
    },
    /// Seen at a stop, by measurement, at the end of this go.
    Arrived {
        at: String,
        go: u64,
    },
    Refused,
    /// A rule was broken by something it can't hold back.
    Broken,
    /// Held up too long.
    GaveIn,
    Stuck,
}

/// What a step came to.
#[derive(Debug, Clone, Default)]
pub struct Did {
    pub motors: Vec<(usize, Motor)>,
    pub answers: Vec<(String, Answer)>,
    pub events: Vec<Happened>,
    /// Something worth writing down changed.
    pub changed: bool,
}

/// A machine's state while a game runs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Run {
    pub movers: BTreeMap<usize, MoverState>,
    pub memory: Vec<Memory>,
    pub cut: Vec<bool>,
    signals: Vec<Signal>,
    plates: BTreeMap<usize, Signal>,
    gone: BTreeSet<usize>,
    senders: BTreeMap<String, Sender>,
    goes: u64,
    wired: u64,
    /// Whose turn it is where flows compete.
    turn: usize,
    /// Rules that are broken now.
    broken: BTreeSet<usize>,
    /// Movers to be put back where a save had them.
    put: BTreeSet<usize>,
    pub steps: u64,
}

/// A run as it is kept in a save, by part id, so a machine that was edited
/// since takes back what still fits.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub format: u32,
    pub digest: u64,
    movers: BTreeMap<String, SavedMover>,
    memory: BTreeMap<String, Memory>,
    cut: BTreeMap<String, bool>,
    senders: BTreeMap<String, Sender>,
    goes: u64,
    wired: u64,
    turn: usize,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
struct SavedMover {
    at: String,
    to: String,
    want: String,
    state: MoverState,
}

impl Run {
    pub fn new(plan: &Plan) -> Self {
        let spec = &plan.spec;
        let memory = spec
            .parts
            .iter()
            .map(|part| Memory {
                amount: match &part.does {
                    Does::Store(store) => store.amount.min(store.capacity),
                    _ => 0,
                },
                ..Memory::default()
            })
            .collect();
        let movers = plan
            .movers()
            .map(|(i, mover)| {
                let at = plan.first_stop(i);
                let set = mover.stops[at].at;
                let state = MoverState {
                    at,
                    to: at,
                    set,
                    seen: set,
                    told: vec![None; mover.stops.len()],
                    ..MoverState::default()
                };
                (i, state)
            })
            .collect();
        Self {
            movers,
            memory,
            cut: spec.wires.iter().map(|w| w.cut).collect(),
            signals: vec![None; spec.parts.len()],
            ..Self::default()
        }
    }

    /// The number of the wiring as it is now. It changes with every edit of
    /// the machine and every wire cut or mended while the game runs.
    pub fn wiring(&self, plan: &Plan) -> u64 {
        plan.spec.revision * 1_000_000 + self.wired
    }

    pub fn save(&self, plan: &Plan) -> Saved {
        let id = |i: usize| plan.spec.parts[i].id.clone();
        let stop = |part: usize, stop: usize| {
            let mover = plan.mover(part).expect("it is a mover");
            mover.stops[stop].id.clone()
        };
        Saved {
            format: FORMAT,
            digest: plan.digest,
            movers: self
                .movers
                .iter()
                .map(|(&i, m)| {
                    let saved = SavedMover {
                        at: stop(i, m.at),
                        to: stop(i, m.to),
                        want: m.want.map(|w| stop(i, w)).unwrap_or_default(),
                        state: m.clone(),
                    };
                    (id(i), saved)
                })
                .collect(),
            memory: (self.memory.iter().enumerate())
                .filter(|(i, m)| **m != Memory::default() || self.memory[*i].amount > 0)
                .map(|(i, m)| (id(i), m.clone()))
                .collect(),
            cut: (plan.spec.wires.iter().zip(&self.cut))
                .filter(|(wire, cut)| wire.cut != **cut)
                .map(|(wire, cut)| (wire.id.clone(), *cut))
                .collect(),
            senders: self.senders.clone(),
            goes: self.goes,
            wired: self.wired,
            turn: self.turn,
        }
    }

    /// Takes a save up again. Measurements are never restored: every mover
    /// is put back where it was and has to be seen there, and one that was
    /// on its way sets out again under a new number.
    pub fn resume(plan: &Plan, saved: Saved) -> Result<Self, String> {
        if saved.format > FORMAT {
            return Err(
                "This machine was saved by a newer Blockloom: update to go on with it".into(),
            );
        }
        let mut run = Self::new(plan);
        for (id, mut kept) in saved.movers {
            let Some(i) = plan.part(&id) else { continue };
            let Some(mover) = plan.mover(i) else { continue };
            let stop = |id: &str| mover.stops.iter().position(|s| s.id == id);
            let (Some(at), Some(to)) = (stop(&kept.at), stop(&kept.to)) else {
                continue;
            };
            kept.state.told.resize(mover.stops.len(), None);
            let same = saved.digest == plan.digest;
            run.movers.insert(
                i,
                MoverState {
                    phase: match kept.state.phase {
                        Phase::Stuck => Phase::Stuck,
                        _ => Phase::Unsure,
                    },
                    at,
                    to,
                    want: stop(&kept.want),
                    set: kept.state.seen,
                    seen: kept.state.seen,
                    paid: if same { kept.state.paid } else { 0 },
                    why: kept.state.why,
                    go: kept.state.go,
                    told: kept.state.told,
                    ..MoverState::default()
                },
            );
            run.put.insert(i);
        }
        for (id, mut kept) in saved.memory {
            let Some(i) = plan.part(&id) else { continue };
            if let Does::Store(store) = &plan.spec.parts[i].does {
                kept.amount = kept.amount.min(store.capacity);
            }
            if saved.digest != plan.digest {
                (kept.held, kept.done) = (0, 0);
                kept.was.clear();
            }
            run.memory[i] = kept;
        }
        for (n, wire) in plan.spec.wires.iter().enumerate() {
            if let Some(cut) = saved.cut.get(&wire.id) {
                run.cut[n] = *cut;
            }
        }
        (run.senders, run.goes) = (saved.senders, saved.goes);
        (run.wired, run.turn) = (saved.wired, saved.turn);
        Ok(run)
    }

    /// The answers it still has, see [`super::sense::View::answers`].
    pub fn answers(&self) -> Vec<(String, u64, String)> {
        let told = |who: &String, (n, (_, answer)): (&u64, &(Act, Answer))| {
            (who.clone(), *n, answer.why.clone())
        };
        let each = |(who, sender): (&String, &Sender)| -> Vec<_> {
            sender
                .kept
                .iter()
                .rev()
                .take(16)
                .map(|kept| told(who, kept))
                .collect()
        };
        self.senders.iter().flat_map(each).collect()
    }

    // ─── Reading ────────────────────────────────────────────────────────

    /// What `part` puts out at `out`.
    pub fn signal(&self, plan: &Plan, part: usize, out: Out) -> Signal {
        if self.gone.contains(&part) {
            return None;
        }
        match (&plan.spec.parts[part].does, out) {
            (Does::Mover(_), _) => {
                let mover = &self.movers[&part];
                match (out, mover.phase) {
                    (Out::Stuck, phase) => Some(phase == Phase::Stuck),
                    (_, Phase::Unsure) => None,
                    (Out::At(stop), phase) => Some(phase == Phase::Rest && mover.at == stop),
                    (_, phase) => Some(matches!(phase, Phase::Going | Phase::Back)),
                }
            }
            (Does::Store(store), _) => {
                let amount = self.memory[part].amount;
                Some(match out {
                    Out::Full => store.endless || amount >= store.capacity,
                    Out::Empty => !store.endless && amount == 0,
                    _ => store.endless || amount > 0,
                })
            }
            (Does::Plate(_), _) => self.plates.get(&part).copied().flatten(),
            _ => self.signals[part],
        }
    }

    /// What comes in through a wire. A cut one carries nothing.
    fn feed(&self, plan: &Plan, feed: &Feed) -> Signal {
        if self.cut[feed.wire] {
            return Some(false);
        }
        self.signal(plan, feed.part, feed.out)
    }

    /// Whether `cond` is so now.
    pub fn so(&self, plan: &Plan, cond: &Cond) -> Signal {
        let is = match cond.is {
            Is::So(part, out) => self.signal(plan, part, out)?,
            Is::Off(part) => !self.signal(plan, part, Out::On)?,
            Is::Here(_) => return None,
        };
        Some(is != cond.not)
    }

    /// The word for a part's state.
    pub fn word(&self, plan: &Plan, part: usize) -> String {
        if self.gone.contains(&part) {
            return "gone".into();
        }
        match &plan.spec.parts[part].does {
            Does::Mover(mover) => {
                let state = &self.movers[&part];
                match state.phase {
                    Phase::Unsure => "unknown".into(),
                    Phase::Rest => mover.stops[state.at].id.clone(),
                    Phase::Going | Phase::Back => "moving".into(),
                    Phase::Stuck => "stuck".into(),
                }
            }
            Does::Store(store) if store.endless => "endless".into(),
            Does::Store(_) => self.memory[part].amount.to_string(),
            Does::Flow(_) if self.memory[part].on => "running".into(),
            Does::Flow(_) => "still".into(),
            Does::Light(_) => match self.signals[part] {
                Some(true) => "on".into(),
                Some(false) => "off".into(),
                None => "unknown".into(),
            },
            _ => match self.signal(plan, part, Out::On) {
                Some(true) => "on".into(),
                Some(false) => "off".into(),
                None => "unknown".into(),
            },
        }
    }

    /// Why a part isn't doing what it is asked, if so.
    pub fn why(&self, part: usize) -> &str {
        match self.movers.get(&part) {
            Some(mover) => &mover.why,
            None => &self.memory[part].why,
        }
    }

    // ─── Rules ──────────────────────────────────────────────────────────

    /// Whether `cond` could be so, with movers on their way counted as being
    /// at both ends and `part` counted as already at `then`.
    fn could(&self, plan: &Plan, cond: &Cond, part: usize, then: Then) -> bool {
        if let Is::So(at, out) = cond.is
            && at == part
        {
            let is = match (then, out) {
                (Then::At(stop), Out::At(this)) => stop == this,
                (Then::On(on), Out::On) => on,
                // On its way it moves, and won't be stuck.
                (Then::At(_), Out::Moving) => !cond.not,
                (Then::At(_), Out::Stuck) => false,
                _ => return true,
            };
            return is != cond.not;
        }
        if let (Is::Off(at), Then::On(on)) = (cond.is, then)
            && at == part
        {
            return on == cond.not;
        }
        if let Is::So(at, Out::At(stop)) = cond.is
            && let Some(mover) = self.movers.get(&at)
        {
            let resting = mover.phase == Phase::Rest && !self.gone.contains(&at);
            return match (resting, cond.not) {
                (true, not) => (mover.at == stop) != not,
                (false, true) => true,
                (false, false) if mover.phase == Phase::Unsure => true,
                (false, false) => mover.at == stop || mover.to == stop,
            };
        }
        self.so(plan, cond).unwrap_or(true)
    }

    /// The rule that would be broken if `part` were `then`.
    fn against(&self, plan: &Plan, part: usize, then: Then) -> Option<String> {
        let speaks = |c: &Cond| matches!(c.is, Is::So(p, _) | Is::Off(p) if p == part);
        plan.rules.iter().enumerate().find_map(|(n, never)| {
            let broken =
                never.iter().any(speaks) && never.iter().all(|c| self.could(plan, c, part, then));
            broken.then(|| {
                let rest: Vec<String> = never
                    .iter()
                    .filter(|c| !speaks(c))
                    .map(|c| plan.say(c))
                    .collect();
                let rule = &plan.spec.rules[n];
                match (rule.label.is_empty(), rest.is_empty()) {
                    (false, _) => rule.label.clone(),
                    (true, true) => format!("the rule {} forbids it", rule.id),
                    (true, false) => format!("not while {}", rest.join(" and ")),
                }
            })
        })
    }

    // ─── Asking ─────────────────────────────────────────────────────────

    fn answer(&mut self, plan: &Plan, ask: &Ask, did: &mut Did) -> Answer {
        const NOT_YOU: &str = "You can't do that here";
        if let Some(ticket) = ask.ticket {
            if let Some(sender) = self.senders.get(&ask.by) {
                if let Some((act, first)) = sender.kept.get(&ticket) {
                    // Whoever may no longer ask isn't told what became of it.
                    if ask.may.is_err() {
                        return Answer::no(NOT_YOU);
                    }
                    if *act != ask.act {
                        return Answer::no(format!(
                            "The number {ticket} was used for something else: use a new one"
                        ));
                    }
                    return first.clone();
                }
                if ticket <= sender.floor {
                    return Answer::no(format!(
                        "The number {ticket} is too old to say what became of it: ask again with a new one"
                    ));
                }
            } else if self.senders.len() >= SENDERS {
                return Answer::no("Too many have asked with numbers here: ask without one");
            }
        }
        let answer = match (&ask.may, ask.seen) {
            (Err(why), _) => Answer::no(why.clone()),
            (_, Some(seen)) if seen != self.wiring(plan) => {
                Answer::no("The wiring changed since: look again and ask again")
            }
            _ => self.act(plan, &ask.act, did),
        };
        if let Some(ticket) = ask.ticket {
            let sender = self.senders.entry(ask.by.clone()).or_default();
            sender
                .kept
                .insert(ticket, (ask.act.clone(), answer.clone()));
            while sender.kept.len() > ANSWERS {
                if let Some((oldest, _)) = sender.kept.pop_first() {
                    sender.floor = sender.floor.max(oldest);
                }
            }
            did.changed = true;
        }
        answer
    }

    fn act(&mut self, plan: &Plan, act: &Act, did: &mut Did) -> Answer {
        let find = |id: &str| {
            plan.part(id)
                .ok_or_else(|| Answer::no(format!("There is no part \"{id}\" here: use its id")))
        };
        let done = match act {
            Act::Work { part } => find(part).and_then(|i| self.work(plan, i)),
            Act::Send { part, to } => find(part).and_then(|i| self.send(plan, i, to)),
            Act::Cancel { part } => find(part).and_then(|i| self.cancel(plan, i)),
            Act::Reset { part } if part.is_empty() => {
                let all: Vec<usize> = self.movers.keys().copied().collect();
                all.into_iter().for_each(|i| self.reset(i));
                Ok(())
            }
            Act::Reset { part } => find(part).map(|i| self.reset(i)),
            Act::Wire { wire, cut } => match plan.spec.wires.iter().position(|w| w.id == *wire) {
                _ if !plan.spec.live_wires => Err(Answer::no(
                    "This machine's wires stay as they are: turn on Wires can change",
                )),
                None => Err(Answer::no(format!("There is no wire \"{wire}\" here"))),
                Some(n) => {
                    if self.cut[n] != *cut {
                        self.cut[n] = *cut;
                        self.wired += 1;
                    }
                    Ok(())
                }
            },
        };
        match done {
            Ok(()) => {
                did.changed = true;
                Answer::yes()
            }
            Err(no) => no,
        }
    }

    fn work(&mut self, plan: &Plan, part: usize) -> Result<(), Answer> {
        let title = plan.spec.parts[part].title();
        let Does::Control(control) = &plan.spec.parts[part].does else {
            return Err(Answer::no(format!("{title} isn't worked by hand")));
        };
        if self.gone.contains(&part) {
            return Err(Answer::no(format!("{title} isn't there")));
        }
        let on = self.memory[part].on;
        let next = match control.press {
            Press::Toggle => !on,
            Press::Once if on => return Err(Answer::no(format!("{title} is already on"))),
            _ => true,
        };
        if let Some(why) = self.against(plan, part, Then::On(next)) {
            return Err(Answer::no(why));
        }
        let memory = &mut self.memory[part];
        memory.on = next;
        memory.clock = if control.press == Press::Pulse {
            control.seconds
        } else {
            0.0
        };
        self.signals[part] = Some(next);
        Ok(())
    }

    fn send(&mut self, plan: &Plan, part: usize, to: &str) -> Result<(), Answer> {
        let title = plan.spec.parts[part].title();
        let Some(mover) = plan.mover(part) else {
            return Err(Answer::no(format!("{title} doesn't go anywhere")));
        };
        let Some(stop) = mover.stops.iter().position(|s| s.id == to.trim()) else {
            return Err(Answer::no(format!("{title} has no stop \"{to}\"")));
        };
        if self.driven(plan, part) {
            return Err(Answer::no(format!(
                "{title} goes by its signal: change that instead"
            )));
        }
        let state = &self.movers[&part];
        if state.phase == Phase::Stuck {
            return Err(Answer::no(format!("{title} is stuck: reset it first")));
        }
        if self.gone.contains(&part) {
            return Err(Answer::no(format!("{title} isn't there")));
        }
        if !(state.phase == Phase::Rest && state.at == stop)
            && let Some(why) = self.refuses(plan, part, stop)
        {
            return Err(Answer::no(why));
        }
        let state = self.movers.get_mut(&part).expect("it is a mover");
        (state.tries, state.rest) = (0, 0.0);
        state.want = Some(stop);
        Ok(())
    }

    fn driven(&self, plan: &Plan, part: usize) -> bool {
        plan.inputs[part].drive.is_some() || plan.inputs[part].follow.is_some()
    }

    fn cancel(&mut self, plan: &Plan, part: usize) -> Result<(), Answer> {
        let title = plan.spec.parts[part].title();
        if self.driven(plan, part) {
            return Err(Answer::no(format!(
                "{title} goes by its signal: change that instead"
            )));
        }
        match self.movers.get_mut(&part) {
            Some(state) => {
                state.want = (state.phase == Phase::Going).then_some(state.at);
                Ok(())
            }
            None => Err(Answer::no(format!("{title} doesn't go anywhere"))),
        }
    }

    fn reset(&mut self, part: usize) {
        if let Some(state) = self.movers.get_mut(&part)
            && state.phase == Phase::Stuck
        {
            state.phase = Phase::Unsure;
            state.to = state.at;
            (state.tries, state.rest) = (0, 0.0);
            state.want = None;
            (state.held, state.still, state.lost) = (0.0, 0.0, 0.0);
            state.why.clear();
        }
    }

    // ─── A step ─────────────────────────────────────────────────────────

    /// Everything that happens in one fixed step, in one order: what was
    /// measured, what was asked, the signals, who sets out, the stores.
    pub fn step(&mut self, plan: &Plan, told: &Told) -> Did {
        let mut did = Did::default();
        let dt = told.seconds.clamp(0.0, 0.25);
        self.steps += 1;
        let words: Vec<String> = self.words(plan);
        self.gone = told.gone.clone();
        self.plates = told.plates.clone();
        for (part, mover) in plan.movers() {
            let measured = told
                .movers
                .get(&part)
                .filter(|_| !self.gone.contains(&part));
            self.watch(plan, part, mover, measured, dt, &mut did);
        }
        for ask in &told.asks {
            let answer = self.answer(plan, ask, &mut did);
            did.answers.push((ask.by.clone(), answer));
        }
        self.think(plan, dt);
        for (part, _) in plan.movers() {
            self.decide(plan, part, &mut did);
        }
        for (part, mover) in plan.movers() {
            self.drive(plan, part, mover, told.movers.get(&part), dt, &mut did);
        }
        self.flow(plan, dt, &mut did);
        for (n, never) in plan.rules.iter().enumerate() {
            let broken = never.iter().all(|c| self.so(plan, c) == Some(true));
            if !broken {
                self.broken.remove(&n);
            } else if self.broken.insert(n) {
                let rule = &plan.spec.rules[n];
                let name = if rule.label.is_empty() {
                    &rule.id
                } else {
                    &rule.label
                };
                did.events.push(Happened {
                    part: rule.id.clone(),
                    what: What::Broken,
                    text: format!("The rule {name} is broken"),
                });
            }
        }
        for (i, (was, now)) in words.iter().zip(self.words(plan)).enumerate() {
            if *was != now {
                let part = &plan.spec.parts[i];
                did.changed |= !matches!(part.does, Does::Light(_));
                did.events.push(Happened {
                    part: part.id.clone(),
                    text: format!("{} is {now}", part.title()),
                    what: What::Changed(now),
                });
            }
        }
        did
    }

    fn words(&self, plan: &Plan) -> Vec<String> {
        (0..plan.spec.parts.len())
            .map(|i| self.word(plan, i))
            .collect()
    }

    /// Takes this step's measurement of a mover, and only that, to say
    /// whether it is there.
    fn watch(
        &mut self,
        plan: &Plan,
        part: usize,
        mover: &Mover,
        measured: Option<&Measure>,
        dt: f32,
        did: &mut Did,
    ) {
        let follows = plan.inputs[part].follow.is_some();
        let near = |at: f32, stop: usize| (at - mover.stops[stop].at).abs();
        let id = plan.spec.parts[part].id.clone();
        let title = plan.spec.parts[part].title();
        let state = self.movers.get_mut(&part).expect("it is a mover");
        let Some(now) = measured.filter(|m| m.at.is_finite()) else {
            state.lost += dt;
            // Out of sight is not the same as at rest.
            if state.lost > mover.patience && state.phase != Phase::Stuck {
                state.phase = Phase::Stuck;
                state.why = format!("{title} can't be found");
                did.events.push(Happened {
                    part: id,
                    what: What::Stuck,
                    text: state.why.clone(),
                });
                self.refund(plan, part);
            }
            return;
        };
        state.lost = 0.0;
        state.seen = now.at;
        if self.put.contains(&part) {
            // Seen where the save had it, so the motor takes over.
            let there = (now.at - state.set).abs() <= mover.within * 2.0;
            state.still += dt;
            if !there && state.still < 1.0 {
                return;
            }
            state.still = 0.0;
            self.put.remove(&part);
        }
        let calm = now.speed.abs() <= (mover.speed * 0.25).max(mover.within * 2.0);
        if follows {
            let stop = (0..mover.stops.len()).find(|s| near(now.at, *s) <= mover.within);
            match stop {
                Some(stop) if calm => (state.phase, state.at) = (Phase::Rest, stop),
                _ => state.phase = Phase::Going,
            }
            return;
        }
        match state.phase {
            Phase::Unsure => {
                let stop = (0..mover.stops.len()).find(|s| near(now.at, *s) <= mover.within);
                state.still += dt;
                if state.still < mover.settle {
                    return;
                }
                state.still = 0.0;
                state.set = now.at;
                state.pace = 0.0;
                match stop {
                    Some(stop) if stop == state.to || state.to == state.at => {
                        // What was set aside for a go that is over goes back.
                        let owed = state.paid > 0;
                        (state.phase, state.at, state.to) = (Phase::Rest, stop, stop);
                        if owed {
                            self.refund(plan, part);
                        }
                    }
                    _ => {
                        // It was on its way, or was left between stops.
                        self.goes += 1;
                        state.go = self.goes;
                        state.phase = Phase::Going;
                        if let Some(stop) = stop {
                            state.at = stop;
                        }
                    }
                }
            }
            Phase::Rest => {
                state.rest = (state.rest - dt).max(0.0);
                if near(now.at, state.at) <= mover.within * 2.0 {
                    state.still = 0.0;
                    return;
                }
                // Somebody pushed it off its stop: it isn't there any more.
                state.still += dt;
                if state.still > 0.1 {
                    self.goes += 1;
                    (state.go, state.phase, state.to) = (self.goes, Phase::Going, state.at);
                    (state.still, state.held) = (0.0, 0.0);
                    state.set = now.at;
                    state.pace = 0.0;
                }
            }
            Phase::Going | Phase::Back => {
                let goal = mover.stops[state.to].at;
                let there =
                    (state.set - goal).abs() < 1e-4 && near(now.at, state.to) <= mover.within;
                if there && calm {
                    state.still += dt;
                    state.held = 0.0;
                    if state.still >= mover.settle {
                        let back = state.phase == Phase::Back;
                        (state.phase, state.at, state.still) = (Phase::Rest, state.to, 0.0);
                        let (at, go) = (mover.stops[state.at].id.clone(), state.go);
                        if state.want == Some(state.at) {
                            state.want = None;
                        }
                        if !back {
                            state.tries = 0;
                            state.why.clear();
                        }
                        did.events.push(Happened {
                            part: id,
                            text: format!("{title} arrived at {at}"),
                            what: What::Arrived { at, go },
                        });
                        if back {
                            self.refund(plan, part)
                        } else {
                            self.spend(plan, part)
                        }
                    }
                    return;
                }
                state.still = 0.0;
                let behind = (state.set - now.at).abs();
                let held = now.blocked.is_some()
                    || (state.set - goal).abs() < 1e-4
                    || (behind >= slack(mover) * 0.9 && now.speed.abs() < mover.speed * 0.2);
                state.held = if held {
                    state.held + dt
                } else {
                    (state.held - dt).max(0.0)
                };
                if state.held < mover.patience {
                    return;
                }
                let what = now.blocked.clone().map_or_else(
                    || format!("{title} is held up"),
                    |what| format!("{title} is held up by {what}"),
                );
                state.held = 0.0;
                state.why = what.clone();
                state.want = None;
                if state.phase == Phase::Going
                    && mover.stuck == Stuck::GoBack
                    && state.to != state.at
                {
                    self.goes += 1;
                    (state.phase, state.to, state.go) = (Phase::Back, state.at, self.goes);
                    state.tries += 1;
                    state.rest = mover.patience * state.tries as f32;
                    if state.tries >= TRIES {
                        state.why = format!("{what} each time: ask it again");
                    }
                    did.events.push(Happened {
                        part: id,
                        what: What::GaveIn,
                        text: format!("{what}, so it goes back"),
                    });
                } else {
                    state.phase = Phase::Stuck;
                    state.set = now.at;
                    did.events.push(Happened {
                        part: id,
                        what: What::Stuck,
                        text: format!("{what} and gave up: reset it"),
                    });
                    self.refund(plan, part);
                }
            }
            Phase::Stuck => {}
        }
    }

    /// The store a mover pays from.
    fn purse(&self, plan: &Plan, part: usize) -> Option<usize> {
        plan.inputs[part].from.map(|(_, store)| store)
    }

    fn refund(&mut self, plan: &Plan, part: usize) {
        let paid = std::mem::take(&mut self.movers.get_mut(&part).expect("it is a mover").paid);
        if let Some(store) = self.purse(plan, part) {
            let store = &mut self.memory[store];
            store.held = store.held.saturating_sub(paid);
        }
    }

    fn spend(&mut self, plan: &Plan, part: usize) {
        let paid = std::mem::take(&mut self.movers.get_mut(&part).expect("it is a mover").paid);
        let Some(at) = self.purse(plan, part).filter(|_| paid > 0) else {
            return;
        };
        let endless = matches!(&plan.spec.parts[at].does, Does::Store(s) if s.endless);
        let store = &mut self.memory[at];
        store.held = store.held.saturating_sub(paid);
        if endless {
            store.made += u64::from(paid);
        } else {
            store.amount = store.amount.saturating_sub(paid);
        }
        store.used += u64::from(paid);
    }

    /// Works every signal out once, from what everything was at the start.
    fn think(&mut self, plan: &Plan, dt: f32) {
        let spec = &plan.spec;
        for (i, part) in spec.parts.iter().enumerate() {
            match &part.does {
                Does::Control(control) => {
                    let memory = &mut self.memory[i];
                    if control.press == Press::Pulse && memory.on {
                        memory.clock -= dt;
                        if memory.clock <= 0.0 {
                            (memory.on, memory.clock) = (false, 0.0);
                        }
                    }
                    self.signals[i] = Some(self.memory[i].on);
                }
                Does::Logic(logic)
                    if matches!(logic.op, LogicOp::Latch | LogicOp::Delay | LogicOp::Order) =>
                {
                    self.signals[i] = Some(self.memory[i].on);
                }
                _ => {}
            }
        }
        for &i in &plan.order {
            let Does::Logic(logic) = &spec.parts[i].does else {
                continue;
            };
            let inputs = plan.inputs[i].main.iter().map(|f| self.feed(plan, f));
            self.signals[i] = match logic.op {
                LogicOp::Any => any(inputs),
                LogicOp::Not => all(inputs).map(|on| !on),
                _ => all(inputs),
            };
        }
        // What takes a moment reads the signals above and answers next step.
        for (i, part) in spec.parts.iter().enumerate() {
            let inputs = &plan.inputs[i];
            match &part.does {
                Does::Light(_) => {
                    self.signals[i] = inputs.main.first().and_then(|f| self.feed(plan, f));
                }
                Does::Logic(logic) => match logic.op {
                    LogicOp::Latch => {
                        let set = inputs.main.first().and_then(|f| self.feed(plan, f));
                        let reset = inputs.reset.and_then(|f| self.feed(plan, &f));
                        if reset == Some(true) {
                            self.memory[i].on = false;
                        } else if set == Some(true) {
                            self.memory[i].on = true;
                        }
                    }
                    LogicOp::Delay => {
                        let input = inputs.main.first().and_then(|f| self.feed(plan, f));
                        let memory = &mut self.memory[i];
                        match input {
                            Some(on) if on != memory.on => {
                                memory.clock += dt;
                                if memory.clock >= logic.seconds {
                                    (memory.on, memory.clock) = (on, 0.0);
                                }
                            }
                            Some(_) => memory.clock = 0.0,
                            None => {}
                        }
                    }
                    LogicOp::Order => {
                        let now: Vec<Signal> =
                            inputs.main.iter().map(|f| self.feed(plan, f)).collect();
                        let memory = &mut self.memory[i];
                        memory.was.resize(now.len(), false);
                        for (n, on) in now.iter().enumerate() {
                            let Some(on) = *on else { continue };
                            if on && !memory.was[n] {
                                memory.done = in_turn(memory.done, n, now.len());
                            }
                            memory.was[n] = on;
                        }
                        memory.on = memory.done == now.len();
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    /// Why a mover at rest may not set out for `stop` now.
    fn refuses(&self, plan: &Plan, part: usize, stop: usize) -> Option<String> {
        if let Some(allow) = plan.inputs[part].main.first() {
            match self.feed(plan, allow) {
                Some(true) => {}
                Some(false) => {
                    let by = plan.spec.parts[allow.part].title();
                    return Some(format!("{by} doesn't allow it"));
                }
                None => return Some("nobody can say whether it may".into()),
            }
        }
        if let Some(why) = self.against(plan, part, Then::At(stop)) {
            return Some(why);
        }
        let cost = plan.cost(part, stop);
        let paid = self.movers[&part].paid;
        if cost > paid {
            let store = self.purse(plan, part)?;
            let Does::Store(spec) = &plan.spec.parts[store].does else {
                return None;
            };
            let wire = plan.inputs[part].from.map(|(wire, _)| self.cut[wire]);
            let memory = &self.memory[store];
            let free = if spec.endless {
                u32::MAX
            } else {
                memory.amount - memory.held.min(memory.amount)
            };
            if wire == Some(true) || self.gone.contains(&store) {
                return Some(format!(
                    "nothing comes from {}",
                    plan.spec.parts[store].title()
                ));
            }
            if free < cost - paid {
                return Some(format!(
                    "it needs {cost} {}, and there is {free}",
                    spec.resource
                ));
            }
        }
        None
    }

    /// Whether a mover sets out, turns round or stays.
    fn decide(&mut self, plan: &Plan, part: usize, did: &mut Did) {
        let inputs = &plan.inputs[part];
        if inputs.follow.is_some() || self.gone.contains(&part) {
            return;
        }
        let stops = plan.mover(part).map_or(0, |m| m.stops.len());
        let level = inputs.drive.map(|f| self.feed(plan, &f));
        let mut risen = None;
        for (n, go) in inputs.go.iter().enumerate() {
            let Some(go) = go else { continue };
            let now = self.feed(plan, go);
            let state = self.movers.get_mut(&part).expect("it is a mover");
            if now == Some(true) && state.told[n] != Some(true) {
                risen = Some(n);
            }
            if now.is_some() {
                state.told[n] = now;
            }
        }
        let state = self.movers.get_mut(&part).expect("it is a mover");
        match level {
            Some(Some(on)) => state.want = Some(if on { stops - 1 } else { 0 }),
            // Nobody can say, so it stays as it is.
            Some(None) => state.want = None,
            None => {}
        }
        if let Some(stop) = risen {
            state.want = Some(stop);
            (state.tries, state.rest) = (0, 0.0);
        }
        let (phase, at, to) = (state.phase, state.at, state.to);
        let Some(want) = state.want else { return };
        match phase {
            Phase::Rest if want == at => {
                state.want = None;
                state.tries = 0;
                state.why.clear();
                return;
            }
            // Held up a moment ago: a signal that stays on is no new ask.
            Phase::Rest if state.rest > 0.0 || state.tries >= TRIES => return,
            Phase::Rest => {}
            Phase::Going if want != to => {}
            // It gave in: first it goes back, then it may try again.
            _ => return,
        }
        if let Some(why) = self.refuses(plan, part, want) {
            let state = self.movers.get_mut(&part).expect("it is a mover");
            if state.why != why {
                state.why = why.clone();
                let title = plan.spec.parts[part].title();
                did.events.push(Happened {
                    part: plan.spec.parts[part].id.clone(),
                    what: What::Refused,
                    text: format!("{title} stays: {why}"),
                });
            }
            return;
        }
        let cost = plan.cost(part, want);
        let store = self.purse(plan, part);
        self.goes += 1;
        let go = self.goes;
        let state = self.movers.get_mut(&part).expect("it is a mover");
        let more = cost.saturating_sub(state.paid);
        let less = state.paid.saturating_sub(cost);
        (state.phase, state.to, state.go, state.paid) = (Phase::Going, want, go, cost);
        (state.held, state.still) = (0.0, 0.0);
        state.why.clear();
        if let Some(store) = store {
            let store = &mut self.memory[store];
            store.held = (store.held + more).saturating_sub(less);
        }
        let to = plan.word(part, Out::At(want));
        did.changed = true;
        did.events.push(Happened {
            part: plan.spec.parts[part].id.clone(),
            text: format!("{} sets out for {to}", plan.spec.parts[part].title()),
            what: What::Left { to, go },
        });
    }

    /// Moves a mover's aim on, never far ahead of where it really is.
    fn drive(
        &mut self,
        plan: &Plan,
        part: usize,
        mover: &Mover,
        measured: Option<&Measure>,
        dt: f32,
        did: &mut Did,
    ) {
        if self.gone.contains(&part) {
            return;
        }
        if self.put.contains(&part) {
            did.motors.push((part, Motor::Put(self.movers[&part].set)));
            return;
        }
        if let Some((wire, from)) = plan.inputs[part].follow {
            if self.cut[wire] {
                did.motors.push((part, Motor::Aim(self.movers[&part].set)));
                return;
            }
            let base = |i: usize| {
                let stop = plan.first_stop(i);
                plan.mover(i).map_or(0.0, |m| m.stops[stop].at)
            };
            let ratio = plan.spec.wires[wire].ratio;
            let set = base(part) + (self.movers[&from].seen - base(from)) * ratio;
            let state = self.movers.get_mut(&part).expect("it is a mover");
            state.set = set;
            did.motors.push((part, Motor::Aim(set)));
            return;
        }
        // A shaft that is held up holds up what turns it.
        let load = plan
            .inputs
            .iter()
            .enumerate()
            .filter(|(_, input)| {
                input
                    .follow
                    .is_some_and(|(wire, from)| from == part && !self.cut[wire])
            })
            .any(|(far, _)| {
                let far_mover = plan.mover(far).expect("a shaft ends at a mover");
                let state = &self.movers[&far];
                (state.set - state.seen).abs() > slack(far_mover)
            });
        let state = self.movers.get_mut(&part).expect("it is a mover");
        match state.phase {
            Phase::Unsure => {
                did.motors.push((part, Motor::Aim(state.set)));
                return;
            }
            Phase::Stuck => {
                did.motors.push(match mover.stuck {
                    Stuck::LetGo => (part, Motor::LetGo),
                    _ => (part, Motor::Aim(state.set)),
                });
                return;
            }
            Phase::Rest => {
                (state.set, state.pace) = (mover.stops[state.at].at, 0.0);
            }
            Phase::Going | Phase::Back => {
                let goal = mover.stops[state.to].at;
                let left = goal - state.set;
                let blocked = measured.is_some_and(|m| m.blocked.is_some());
                let ahead = (state.set - state.seen) * left.signum() > slack(mover);
                if blocked || ahead || load {
                    state.pace = 0.0;
                    if load {
                        state.held += dt * 2.0;
                    }
                } else {
                    // Up to speed, and down again in time to stop there.
                    let brake = (2.0 * mover.pickup * left.abs()).sqrt();
                    state.pace = (state.pace + mover.pickup * dt).min(mover.speed).min(brake);
                    let by = (state.pace * dt).max(mover.within * 0.1).min(left.abs());
                    state.set += by * left.signum();
                    if (goal - state.set).abs() < 1e-4 {
                        state.set = goal;
                    }
                }
            }
        }
        did.motors.push((part, Motor::Aim(state.set)));
    }

    /// Moves resources along. Every flow sees the stores as they were when
    /// the step began, so nothing is passed on twice in one, and where two
    /// want the same they take turns.
    fn flow(&mut self, plan: &Plan, dt: f32, did: &mut Did) {
        let flows: Vec<usize> = (0..plan.spec.parts.len())
            .filter(|i| matches!(plan.spec.parts[*i].does, Does::Flow(_)))
            .collect();
        if flows.is_empty() {
            return;
        }
        let store = |i: usize| match &plan.spec.parts[i].does {
            Does::Store(store) => store,
            _ => unreachable!("checked when it was compiled"),
        };
        let mut free: BTreeMap<usize, u32> = BTreeMap::new();
        let mut room: BTreeMap<usize, u32> = BTreeMap::new();
        for (i, part) in plan.spec.parts.iter().enumerate() {
            if let Does::Store(store) = &part.does {
                let memory = &self.memory[i];
                let has = memory.amount.saturating_sub(memory.held);
                free.insert(i, if store.endless { u32::MAX } else { has });
                let left = store.capacity.saturating_sub(memory.amount);
                room.insert(i, if store.endless { u32::MAX } else { left });
            }
        }
        let first = self.turn % flows.len();
        for n in 0..flows.len() {
            let i = flows[(first + n) % flows.len()];
            let Does::Flow(flow) = &plan.spec.parts[i].does else {
                continue;
            };
            let input = &plan.inputs[i];
            let run = match input.main.first() {
                Some(feed) => self.feed(plan, feed),
                None => Some(true),
            };
            let (Some((from_wire, from)), Some((to_wire, to))) = (input.from, input.to) else {
                continue;
            };
            let cut = self.cut[from_wire] || self.cut[to_wire];
            let lost = [i, from, to].iter().any(|p| self.gone.contains(p));
            let memory = &mut self.memory[i];
            memory.on = run == Some(true) && !cut && !lost;
            if !memory.on {
                memory.clock = 0.0;
                memory.why = match (cut || lost, run) {
                    (true, _) => "nothing comes through".into(),
                    (_, None) => "nobody can say whether it should run".into(),
                    _ => String::new(),
                };
                continue;
            }
            memory.clock = (memory.clock + dt).min(flow.seconds);
            if memory.clock + 1e-6 < flow.seconds {
                continue;
            }
            let (has, fits) = (free[&from], room[&to]);
            if has < flow.amount || fits < flow.amount {
                memory.why = if fits < flow.amount {
                    format!("{} is full", plan.spec.parts[to].title())
                } else {
                    format!("{} has run out", plan.spec.parts[from].title())
                };
                memory.on = false;
                continue;
            }
            memory.why.clear();
            memory.clock = 0.0;
            if store(from).endless {
                self.memory[from].made += u64::from(flow.amount);
            } else {
                *free.get_mut(&from).expect("a store") -= flow.amount;
                self.memory[from].amount -= flow.amount;
            }
            if store(to).endless {
                self.memory[to].used += u64::from(flow.amount);
            } else {
                *room.get_mut(&to).expect("a store") -= flow.amount;
                self.memory[to].amount += flow.amount;
            }
            self.turn = (first + n + 1) % flows.len();
            did.changed = true;
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Then {
    At(usize),
    On(bool),
}

/// How far a mover's aim may run ahead of it.
pub fn slack(mover: &Mover) -> f32 {
    (mover.speed * 0.35).max(mover.within * 4.0)
}

/// How far an Order of `len` has come when input `n` comes on.
pub fn in_turn(done: usize, n: usize, len: usize) -> usize {
    match done {
        // It stays done until something comes on out of turn again.
        _ if n == done && done < len => done + 1,
        _ if n == 0 => 1,
        _ => 0,
    }
}

/// On when all are, off when one is off, else unknown.
pub fn all(signals: impl Iterator<Item = Signal>) -> Signal {
    let mut known = true;
    for signal in signals {
        match signal {
            Some(false) => return Some(false),
            Some(true) => {}
            None => known = false,
        }
    }
    known.then_some(true)
}

pub fn any(signals: impl Iterator<Item = Signal>) -> Signal {
    let mut known = true;
    for signal in signals {
        match signal {
            Some(true) => return Some(true),
            Some(false) => {}
            None => known = false,
        }
    }
    known.then_some(false)
}

/// Runs a machine with nothing in its way: every mover goes exactly where it
/// is told. For checking a machine without a world.
pub struct Ideal<'a> {
    pub plan: &'a Plan,
    pub run: Run,
    at: BTreeMap<usize, f32>,
    pub plates: BTreeMap<usize, Signal>,
    pub events: Vec<Happened>,
}

impl<'a> Ideal<'a> {
    pub const STEP: f32 = 1.0 / 30.0;

    pub fn new(plan: &'a Plan) -> Self {
        let run = Run::new(plan);
        let at = run.movers.iter().map(|(i, m)| (*i, m.set)).collect();
        let plates = (0..plan.spec.parts.len())
            .filter(|i| matches!(plan.spec.parts[*i].does, Does::Plate(_)))
            .map(|i| (i, Some(false)))
            .collect();
        Self {
            plan,
            run,
            at,
            plates,
            events: Vec::new(),
        }
    }

    pub fn step(&mut self, asks: Vec<Ask>) -> Did {
        let movers = (self.at.iter())
            .map(|(i, at)| {
                (
                    *i,
                    Measure {
                        at: *at,
                        ..Measure::default()
                    },
                )
            })
            .collect();
        let did = self.run.step(
            self.plan,
            &Told {
                seconds: Self::STEP,
                asks,
                plates: self.plates.clone(),
                movers,
                gone: BTreeSet::new(),
            },
        );
        for (part, motor) in &did.motors {
            if let Motor::Aim(at) | Motor::Put(at) = motor {
                self.at.insert(*part, *at);
            }
        }
        self.events.extend(did.events.iter().cloned());
        did
    }

    pub fn ask(&mut self, act: Act) -> Answer {
        let did = self.step(vec![Ask {
            by: "someone".into(),
            act,
            ticket: None,
            seen: None,
            may: Ok(()),
        }]);
        did.answers[0].1.clone()
    }

    /// Steps until nothing has changed for a second. False when it never
    /// comes to rest.
    pub fn settle(&mut self, pulses_too: bool) -> bool {
        let mut quiet = 0;
        for _ in 0..20_000 {
            let did = self.step(Vec::new());
            let waits = |i: usize| {
                let (memory, does) = (&self.run.memory[i], &self.plan.spec.parts[i].does);
                match does {
                    Does::Control(_) => pulses_too && memory.on && memory.clock > 0.0,
                    Does::Logic(l) => l.op == LogicOp::Delay && memory.clock > 0.0,
                    Does::Flow(_) => memory.on,
                    _ => false,
                }
            };
            let busy = did.changed
                || !did.events.is_empty()
                || (self.run.movers.values())
                    .any(|m| !matches!(m.phase, Phase::Rest | Phase::Stuck))
                || (0..self.plan.spec.parts.len()).any(waits);
            quiet = if busy { 0 } else { quiet + 1 };
            if quiet >= 8 {
                return true;
            }
        }
        false
    }
}

/// The ids of a machine's actors, for whoever steps it.
pub fn actor_of(bound: &Bound, part: usize) -> Option<&str> {
    bound.parts.get(part)?.as_deref()
}
