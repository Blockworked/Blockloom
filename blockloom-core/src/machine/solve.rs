//! Works through every state a machine can get into with a player at it, to
//! say whether they can get through, how, and where they could be stuck.
//!
//! It has its own small model of a machine at rest, apart from
//! [`super::run`]: one that jumps from event to event. What it finds is then
//! played through the real thing step by step with [`confirm`], so an
//! answer rests on both.
//!
//! What it takes for granted: movers get where they are sent, people wait
//! for things to come to rest, and nobody else is there. Whether a crate
//! fits or a jump can be made is for [`super::survey`] and a real play.

use super::check::{Cond, Feed, Is, MAX_PARTS, Out, Plan, Trouble};
use super::run::{Act, Ask, Ideal, in_turn};
use super::spec::*;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};

/// How far it looks before it says it doesn't know.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Budget {
    pub states: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self { states: 120_000 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Known {
    Yes,
    No,
    /// It looked as far as it was allowed to and can't say.
    #[default]
    Unknown,
}

impl Known {
    fn is(so: bool) -> Self {
        if so { Known::Yes } else { Known::No }
    }
}

/// What came of looking at a whole machine.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Verdict {
    /// Whether a player can get through. Unknown without a goal.
    pub through: Known,
    /// The shortest way through.
    pub steps: Vec<Step>,
    /// Whether they can always still get through, whatever they did.
    pub never_stuck: Known,
    /// The shortest way to get stuck, if there is one.
    pub trap: Option<Vec<Step>>,
    /// The author's wants, in their order, and why one doesn't hold.
    pub wants: Vec<(Known, String)>,
    /// How many states were looked at, and whether that was all of them.
    pub states: usize,
    pub complete: bool,
    /// Parts that never change in any of it.
    pub idle: Vec<String>,
    /// Parts whose outcome hangs on which of them is quicker.
    pub races: Vec<String>,
}

impl Verdict {
    /// Everything there is to complain about.
    pub fn troubles(&self, plan: &Plan) -> Vec<Trouble> {
        let mut out = Vec::new();
        if plan.goal.is_empty() {
            return out;
        }
        match self.through {
            Known::No => out.push(Trouble::new(
                "",
                "Nobody can get through: no order of steps reaches the goal",
            )),
            Known::Unknown => out.push(Trouble::warn(
                "",
                format!(
                    "Nobody can say whether it can be got through: {} states weren't enough",
                    self.states
                ),
            )),
            Known::Yes => {}
        }
        for (known, why) in &self.wants {
            match known {
                Known::Yes => {}
                Known::No => out.push(Trouble::new("", why.clone())),
                Known::Unknown => out.push(Trouble::warn("", why.clone())),
            }
        }
        let asked = plan
            .spec
            .wants
            .iter()
            .any(|w| matches!(w, Want::NeverStuck));
        if let Some(trap) = &self.trap
            && !asked
            && self.through == Known::Yes
        {
            out.push(Trouble::warn(
                "",
                format!("Someone can get stuck: {}", tell(plan, trap)),
            ));
        }
        if self.through == Known::Yes && self.complete {
            for id in &self.idle {
                out.push(Trouble::warn(
                    id,
                    format!("{} never does anything in it", plan.spec.title(id)),
                ));
            }
        }
        for id in &self.races {
            out.push(Trouble::warn(
                id,
                format!(
                    "What becomes of {} hangs on what is quicker: put a rule or a Delay in",
                    plan.spec.title(id)
                ),
            ));
        }
        out
    }

    /// Whether anything the author insists on is known not to hold.
    pub fn fails(&self) -> bool {
        self.through == Known::No || self.wants.iter().any(|(k, _)| *k == Known::No)
    }

    /// Whether everything that was asked is known to hold.
    pub fn holds(&self) -> bool {
        self.through == Known::Yes && self.wants.iter().all(|(k, _)| *k == Known::Yes)
    }
}

/// One step in words.
pub fn tell_step(plan: &Plan, step: &Step) -> String {
    let title = |id: &str| plan.spec.title(id).to_string();
    match step {
        Step::Work { part } => format!("work {}", title(part)),
        Step::Walk { to, .. } => format!("go to {}", title(to)),
        Step::StandOn { part } => format!("stand on {}", title(part)),
        Step::StepOff => "step off".into(),
        Step::Take { cargo } => format!("take {}", title(cargo)),
        Step::Put { cargo, on } if on.is_empty() => format!("put {} down", title(cargo)),
        Step::Put { cargo, on } => format!("put {} on {}", title(cargo), title(on)),
        Step::Wait => "wait".into(),
    }
}

pub fn tell(plan: &Plan, steps: &[Step]) -> String {
    if steps.is_empty() {
        return "right at the start".into();
    }
    let words: Vec<String> = steps.iter().map(|s| tell_step(plan, s)).collect();
    words.join(", ")
}

// ─── The machine alone ──────────────────────────────────────────────────────

const NONE: u8 = u8::MAX;
/// A pulse this short is over before anyone does anything else.
const SHORT: f32 = 1.0;

/// A machine at a calm moment. Nothing in it is on its way.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Calm {
    /// Controls, plates and logic that remembers.
    on: Vec<bool>,
    /// How far an Order is, what its inputs were, what Go inputs were.
    done: Vec<u8>,
    was: Vec<u32>,
    at: Vec<u8>,
    want: Vec<u8>,
    amount: Vec<u32>,
}

/// One on the way between two calm moments.
struct Busy<'a> {
    plan: &'a Plan,
    calm: Calm,
    /// Where a mover goes, when it gets there, and where it left.
    to: Vec<u8>,
    due: Vec<f32>,
    from: Vec<f32>,
    left: Vec<f32>,
    paid: Vec<u32>,
    now: f32,
    /// What logic said when the moment began, while it is being worked out.
    logic: Vec<bool>,
    /// How much slower each part is than it says, to look for races.
    slow: &'a dyn Fn(usize) -> f32,
    /// Parts that did anything since it began, even if only for a moment.
    did: Vec<bool>,
}

/// What became of a machine left to itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rest {
    /// Nothing more will happen.
    Still,
    /// It goes on by itself, round and round.
    Turning,
    Never,
}

impl<'a> Busy<'a> {
    fn new(plan: &'a Plan, calm: Calm, slow: &'a dyn Fn(usize) -> f32) -> Self {
        let n = plan.spec.parts.len();
        Self {
            to: calm.at.clone(),
            due: vec![f32::INFINITY; n],
            from: vec![0.0; n],
            left: vec![0.0; n],
            paid: vec![0; n],
            now: 0.0,
            logic: Vec::new(),
            did: vec![false; n],
            plan,
            calm,
            slow,
        }
    }

    fn moving(&self, part: usize) -> bool {
        match self.plan.inputs[part].follow {
            Some((wire, from)) if !self.plan.spec.wires[wire].cut => {
                self.moving(from) || self.calm.at[part] == NONE
            }
            _ => self.to[part] != self.calm.at[part],
        }
    }

    fn signal(&self, part: usize, out: Out) -> bool {
        let calm = &self.calm;
        match &self.plan.spec.parts[part].does {
            Does::Mover(_) => match out {
                Out::At(stop) => !self.moving(part) && usize::from(calm.at[part]) == stop,
                Out::Moving => self.moving(part),
                _ => false,
            },
            Does::Store(store) => match out {
                Out::Full => store.endless || calm.amount[part] >= store.capacity,
                Out::Empty => !store.endless && calm.amount[part] == 0,
                _ => store.endless || calm.amount[part] > 0,
            },
            Does::Logic(_) if !self.logic.is_empty() => self.logic[part],
            Does::Logic(logic) => {
                let mut inputs = self.plan.inputs[part].main.iter().map(|f| self.feed(f));
                match logic.op {
                    LogicOp::All => inputs.all(|on| on),
                    LogicOp::Any => inputs.any(|on| on),
                    LogicOp::Not => !inputs.any(|on| on),
                    _ => calm.on[part],
                }
            }
            _ => calm.on[part],
        }
    }

    /// What logic puts out now, part by part.
    fn says(&self) -> Vec<bool> {
        let parts = self.plan.spec.parts.iter().enumerate();
        parts
            .map(|(i, p)| matches!(p.does, Does::Logic(_)) && self.signal(i, Out::On))
            .collect()
    }

    fn is(&self, is: Is) -> bool {
        match is {
            Is::So(part, out) => self.signal(part, out),
            Is::Off(part) => !self.signal(part, Out::On),
            Is::Here(_) => false,
        }
    }

    fn feed(&self, feed: &Feed) -> bool {
        !self.plan.spec.wires[feed.wire].cut && self.signal(feed.part, feed.out)
    }

    /// Whether `cond` may be so while things move.
    fn could(&self, cond: &Cond) -> bool {
        let is = match cond.is {
            Is::So(part, Out::At(stop)) if self.moving(part) => {
                return cond.not
                    || usize::from(self.calm.at[part]) == stop
                    || usize::from(self.to[part]) == stop;
            }
            Is::So(part, out) => self.signal(part, out),
            Is::Off(part) => !self.signal(part, Out::On),
            Is::Here(_) => return true,
        };
        is != cond.not
    }

    /// Whether a rule forbids `part` to go to `stop`, or to be on or off.
    fn forbidden(&self, part: usize, stop: Option<usize>, on: bool) -> bool {
        self.plan.rules.iter().any(|never| {
            let speaks = |c: &Cond| matches!(c.is, Is::So(p, _) | Is::Off(p) if p == part);
            never.iter().any(speaks)
                && never.iter().all(|c| {
                    if !speaks(c) {
                        return self.could(c);
                    }
                    let is = match (c.is, stop) {
                        (Is::So(_, Out::At(this)), Some(stop)) => this == stop,
                        (Is::So(_, Out::Moving), Some(_)) => return !c.not,
                        (Is::So(..), Some(_)) => false,
                        (Is::Off(_), _) => !on,
                        (_, None) => on,
                        _ => false,
                    };
                    is != c.not
                })
        })
    }

    fn refused(&self, part: usize, stop: usize) -> bool {
        let inputs = &self.plan.inputs[part];
        if inputs.main.first().is_some_and(|allow| !self.feed(allow))
            || self.forbidden(part, Some(stop), false)
        {
            return true;
        }
        let cost = self.plan.cost(part, stop);
        let Some((wire, store)) = inputs.from.filter(|_| cost > self.paid[part]) else {
            return false;
        };
        let endless = matches!(&self.plan.spec.parts[store].does, Does::Store(s) if s.endless);
        self.plan.spec.wires[wire].cut || (!endless && self.free(store) < cost - self.paid[part])
    }

    /// What a store has that nobody has set aside.
    fn free(&self, store: usize) -> u32 {
        let set_aside: u32 = (self.plan.movers())
            .filter(|(m, _)| self.plan.inputs[*m].from.is_some_and(|(_, s)| s == store))
            .map(|(m, _)| self.paid[m])
            .sum();
        self.calm.amount[store].saturating_sub(set_aside)
    }

    fn place(&self, part: usize) -> f32 {
        let mover = self.plan.mover(part).expect("a mover");
        let goal = mover.stops[usize::from(self.to[part])].at;
        if !self.due[part].is_finite() {
            return goal;
        }
        let whole = (self.due[part] - self.left[part]).max(1e-6);
        let part_way = ((self.now - self.left[part]) / whole).clamp(0.0, 1.0);
        self.from[part] + (goal - self.from[part]) * part_way
    }

    /// Whatever happens at once. True when anything did.
    fn react(&mut self) -> bool {
        let plan = self.plan;
        let mut any = false;
        // Logic reads what was so when the moment began, and so does whoever
        // reads the logic.
        self.logic.clear();
        self.logic = (0..plan.spec.parts.len())
            .map(|i| matches!(plan.spec.parts[i].does, Does::Logic(_)) && self.signal(i, Out::On))
            .collect();
        for (i, part) in plan.spec.parts.iter().enumerate() {
            let inputs = &plan.inputs[i];
            let Does::Logic(logic) = &part.does else {
                continue;
            };
            match logic.op {
                LogicOp::Latch => {
                    let set = inputs.main.first().is_some_and(|f| self.feed(f));
                    let reset = inputs.reset.is_some_and(|f| self.feed(&f));
                    let on = !reset && (set || self.calm.on[i]);
                    any |= on != self.calm.on[i];
                    self.calm.on[i] = on;
                }
                LogicOp::Order => {
                    for (n, feed) in inputs.main.iter().enumerate() {
                        let now = self.feed(feed);
                        let bit = 1 << n;
                        if now == (self.calm.was[i] & bit != 0) {
                            continue;
                        }
                        any = true;
                        self.calm.was[i] ^= bit;
                        if now {
                            let done = usize::from(self.calm.done[i]);
                            self.calm.done[i] = in_turn(done, n, inputs.main.len()) as u8;
                        }
                    }
                    self.calm.on[i] = usize::from(self.calm.done[i]) == inputs.main.len();
                }
                LogicOp::Delay => {
                    let on = inputs.main.first().is_some_and(|f| self.feed(f));
                    if on == self.calm.on[i] {
                        self.due[i] = f32::INFINITY;
                    } else if !self.due[i].is_finite() {
                        self.due[i] = self.now + logic.seconds * (self.slow)(i);
                    }
                }
                _ => {}
            }
        }
        for (i, mover) in plan.movers() {
            any |= self.decide(i, mover);
        }
        for (i, part) in plan.spec.parts.iter().enumerate() {
            if let Does::Flow(flow) = &part.does {
                let runs = plan.inputs[i].main.first().is_none_or(|f| self.feed(f));
                if runs && self.can_flow(i, flow) {
                    if !self.due[i].is_finite() {
                        self.due[i] = self.now + flow.seconds * (self.slow)(i);
                    }
                } else {
                    self.due[i] = f32::INFINITY;
                }
            }
        }
        self.logic.clear();
        any
    }

    fn decide(&mut self, i: usize, mover: &Mover) -> bool {
        let inputs = &self.plan.inputs[i];
        if inputs.follow.is_some() {
            return false;
        }
        let mut any = false;
        for (n, go) in inputs.go.iter().enumerate() {
            let Some(go) = go else { continue };
            let (now, bit) = (self.feed(go), 1u32 << n);
            if now != (self.calm.was[i] & bit != 0) {
                any = true;
                self.calm.was[i] ^= bit;
                if now {
                    self.calm.want[i] = n as u8;
                }
            }
        }
        if let Some(drive) = &inputs.drive {
            self.calm.want[i] = if self.feed(drive) {
                mover.stops.len() as u8 - 1
            } else {
                0
            };
        }
        let want = self.calm.want[i];
        let away = self.due[i].is_finite();
        if want == NONE || (away && want == self.to[i]) {
            return any;
        }
        if !away && want == self.calm.at[i] {
            self.calm.want[i] = NONE;
            return any;
        }
        if self.refused(i, usize::from(want)) {
            return any;
        }
        let from = self.place(i);
        (self.from[i], self.left[i], self.to[i]) = (from, self.now, want);
        self.paid[i] = self.plan.cost(i, usize::from(want));
        let far = mover.stops[usize::from(want)].at - from;
        self.due[i] = self.now + mover.seconds(far) * (self.slow)(i);
        true
    }

    fn can_flow(&self, i: usize, flow: &Flow) -> bool {
        let inputs = &self.plan.inputs[i];
        let (Some((w, from)), Some((v, to))) = (inputs.from, inputs.to) else {
            return false;
        };
        let wires = &self.plan.spec.wires;
        let store = |i: usize| match &self.plan.spec.parts[i].does {
            Does::Store(store) => store,
            _ => unreachable!("checked when it was compiled"),
        };
        !wires[w].cut
            && !wires[v].cut
            && (store(from).endless || self.free(from) >= flow.amount)
            && (store(to).endless || self.calm.amount[to] + flow.amount <= store(to).capacity)
    }

    /// Goes on to the next thing that takes time. False when there is none.
    fn next(&mut self) -> bool {
        let next = self.due.iter().copied().fold(f32::INFINITY, f32::min);
        if !next.is_finite() {
            return false;
        }
        self.now = next;
        let plan = self.plan;
        for i in 0..self.due.len() {
            if self.due[i] > next + 1e-4 {
                continue;
            }
            self.due[i] = f32::INFINITY;
            match &plan.spec.parts[i].does {
                Does::Mover(_) => {
                    self.calm.at[i] = self.to[i];
                    if self.calm.want[i] == self.to[i] {
                        self.calm.want[i] = NONE;
                    }
                    let paid = std::mem::take(&mut self.paid[i]);
                    if let Some((_, store)) = plan.inputs[i].from
                        && !matches!(&plan.spec.parts[store].does, Does::Store(s) if s.endless)
                    {
                        self.calm.amount[store] = self.calm.amount[store].saturating_sub(paid);
                    }
                    self.turn(i);
                }
                Does::Logic(_) => self.calm.on[i] = !self.calm.on[i],
                Does::Flow(flow) => {
                    // Two may be due at once and only one be served.
                    if !self.can_flow(i, flow) {
                        continue;
                    }
                    let inputs = &plan.inputs[i];
                    let endless =
                        |p: usize| matches!(&plan.spec.parts[p].does, Does::Store(s) if s.endless);
                    if let (Some((_, from)), Some((_, to))) = (inputs.from, inputs.to) {
                        if !endless(from) {
                            self.calm.amount[from] -= flow.amount;
                        }
                        if !endless(to) {
                            self.calm.amount[to] += flow.amount;
                        }
                    }
                }
                _ => {}
            }
        }
        true
    }

    /// Says where everything on a shaft with `part` now is.
    fn turn(&mut self, part: usize) {
        let plan = self.plan;
        let base = |i: usize| {
            plan.mover(i)
                .map_or(0.0, |m| m.stops[plan.first_stop(i)].at)
        };
        let mut at: HashMap<usize, f32> = HashMap::from([(part, self.place(part))]);
        for _ in 0..plan.spec.parts.len() {
            let mut more = false;
            for (i, mover) in plan.movers() {
                let Some((wire, from)) = plan.inputs[i].follow else {
                    continue;
                };
                let wire = &plan.spec.wires[wire];
                if wire.cut || at.contains_key(&i) {
                    continue;
                }
                let Some(&lead) = at.get(&from) else { continue };
                let here = base(i) + (lead - base(from)) * wire.ratio;
                at.insert(i, here);
                more = true;
                let stop = mover
                    .stops
                    .iter()
                    .position(|s| (s.at - here).abs() <= mover.within);
                self.calm.at[i] = stop.map_or(NONE, |s| s as u8);
                self.to[i] = self.calm.at[i];
            }
            if !more {
                break;
            }
        }
    }

    /// Lets things run until nothing more happens, or until a calm moment
    /// when they never stop.
    fn settle(&mut self) -> Rest {
        let mut calm: Vec<Calm> = Vec::new();
        let begun = self.calm.clone();
        let mut before = self.says();
        for _ in 0..4000 {
            let mut rounds = 0;
            loop {
                let now = self.says();
                for i in 0..now.len() {
                    self.did[i] |= now[i] != before[i]
                        || self.moving(i)
                        || self.calm.on[i] != begun.on[i]
                        || self.calm.at[i] != begun.at[i]
                        || self.calm.amount[i] != begun.amount[i];
                }
                before = now;
                if !self.react() {
                    break;
                }
                rounds += 1;
                if rounds > 4 * self.due.len() + 16 {
                    return Rest::Never;
                }
            }
            let going = (0..self.due.len())
                .any(|i| self.due[i].is_finite() && self.plan.mover(i).is_some());
            if !going && !calm.is_empty() || (!going && self.now > 0.0) {
                if let Some(round) = calm.iter().position(|c| *c == self.calm) {
                    // Any moment of what goes round is as good as another, so
                    // it is always the same one.
                    let round = calm.drain(round..);
                    self.calm = round.min().unwrap_or_else(|| self.calm.clone());
                    return Rest::Turning;
                }
                calm.push(self.calm.clone());
            }
            if !self.next() {
                return Rest::Still;
            }
        }
        Rest::Never
    }
}

fn first_calm(plan: &Plan) -> Calm {
    let parts = &plan.spec.parts;
    Calm {
        on: vec![false; parts.len()],
        done: vec![0; parts.len()],
        was: vec![0; parts.len()],
        at: (0..parts.len()).map(|i| plan.first_stop(i) as u8).collect(),
        want: vec![NONE; parts.len()],
        amount: parts
            .iter()
            .map(|p| match &p.does {
                Does::Store(store) => store.amount.min(store.capacity),
                _ => 0,
            })
            .collect(),
    }
}

// ─── With a player ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Spot {
    Place(u8),
    Plate(u8),
    Held,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct State {
    machine: u32,
    place: u8,
    plate: u8,
    cargo: Vec<Spot>,
}

/// Where cargo and players count.
#[derive(Debug, Clone, Default)]
pub struct Tags {
    pub player: Vec<String>,
    pub cargo: Vec<Vec<String>>,
}

impl Tags {
    /// Going by what the machine says alone.
    pub fn of(spec: &MachineSpec) -> Self {
        let cargo = spec
            .cargo
            .iter()
            .map(|c| {
                if c.counts_as.is_empty() {
                    vec![c.id.clone(), c.label.clone(), c.actor.clone()]
                } else {
                    vec![c.counts_as.clone()]
                }
            })
            .collect();
        Self {
            player: vec!["player".into()],
            cargo,
        }
    }
}

/// A part going on or off, or `None` for waiting.
type Change = Option<(usize, bool)>;

/// A state, and which of the moves goes between it and another.
type Edge = (u32, u16);
/// One bit for each part.
type Parts = [u64; MAX_PARTS.div_ceil(64)];

fn has(parts: &Parts, part: usize) -> bool {
    parts[part / 64] & 1 << (part % 64) != 0
}

/// Every state that can be got to, and how.
struct Graph<'a> {
    plan: &'a Plan,
    tags: Tags,
    machines: Vec<(Calm, Rest)>,
    known: HashMap<Calm, u32>,
    /// What becomes of a machine when one part goes on or off. `None` for
    /// the part stands for waiting.
    after: HashMap<(u32, Change), (Option<u32>, Parts)>,
    /// What did anything in the step being taken.
    did: Parts,
    races: Vec<bool>,
    states: Vec<State>,
    index: HashMap<State, usize>,
    /// For each state: who can be got to, and by what.
    next: Vec<Vec<Edge>>,
    /// For each of those: the parts that do anything in it.
    does: Vec<Vec<Parts>>,
    came: Vec<Option<Edge>>,
    /// Everything worth trying anywhere, which edges point into.
    moves: Vec<Step>,
    complete: bool,
    /// Something never comes to a calm moment at all.
    lost: bool,
    /// Whether what goes off by itself is off again one step later, rather
    /// than when somebody waits.
    brief: bool,
    /// What ways and the goal go by, and whether it is so in each machine.
    asked: Vec<Is>,
    facts: Vec<Vec<bool>>,
}

impl<'a> Graph<'a> {
    fn new(plan: &'a Plan, tags: Tags, brief: bool) -> Self {
        let mut asked: Vec<Is> = Vec::new();
        for cond in plan.ways.iter().flatten().chain(&plan.goal) {
            if !matches!(cond.is, Is::Here(_)) && !asked.contains(&cond.is) {
                asked.push(cond.is);
            }
        }
        Self {
            brief,
            asked,
            facts: Vec::new(),
            plan,
            moves: moves(plan, &tags),
            tags,
            machines: Vec::new(),
            known: HashMap::new(),
            after: HashMap::new(),
            races: vec![false; plan.spec.parts.len()],
            states: Vec::new(),
            index: HashMap::new(),
            next: Vec::new(),
            does: Vec::new(),
            did: Parts::default(),
            came: Vec::new(),
            complete: true,
            lost: false,
        }
    }

    fn intern(&mut self, calm: Calm, rest: Rest) -> u32 {
        if let Some(&at) = self.known.get(&calm) {
            return at;
        }
        let at = self.machines.len() as u32;
        let steady = |_: usize| 1.0;
        let busy = Busy::new(self.plan, calm.clone(), &steady);
        self.facts
            .push(self.asked.iter().map(|is| busy.is(*is)).collect());
        self.known.insert(calm.clone(), at);
        self.machines.push((calm, rest));
        at
    }

    fn run(&mut self, calm: Calm) -> Option<u32> {
        let plan = self.plan;
        let steady = |_: usize| 1.0;
        let mut busy = Busy::new(plan, calm.clone(), &steady);
        let rest = busy.settle();
        for (i, did) in busy.did.iter().enumerate() {
            self.did[i / 64] |= u64::from(*did) << (i % 64);
        }
        if rest == Rest::Never {
            self.lost = true;
            return None;
        }
        // Again with some of it slower, to see whether that matters.
        if rest == Rest::Still {
            for odd in [0, 1] {
                let slow = move |i: usize| if i % 2 == odd { 1.6 } else { 1.0 };
                let mut other = Busy::new(plan, calm.clone(), &slow);
                other.settle();
                for i in 0..self.races.len() {
                    let (a, b) = (&busy.calm, &other.calm);
                    self.races[i] |=
                        a.at[i] != b.at[i] || a.on[i] != b.on[i] || a.amount[i] != b.amount[i];
                }
            }
        }
        Some(self.intern(busy.calm, rest))
    }

    /// What becomes of machine `at` when `part` goes on or off. `None` when
    /// it isn't let, or never comes to rest.
    fn change(&mut self, at: u32, change: Change) -> Option<u32> {
        if let Some((known, did)) = self.after.get(&(at, change)) {
            (self.did.iter_mut().zip(did)).for_each(|(all, did)| *all |= did);
            return *known;
        }
        let so_far = std::mem::take(&mut self.did);
        if let Some((part, _)) = change {
            self.did[part / 64] |= 1 << (part % 64);
        }
        let mut calm = self.machines[at as usize].0.clone();
        let result = match change {
            Some((part, on)) => {
                let held = matches!(self.plan.spec.parts[part].does, Does::Control(_)) && {
                    let steady = |_: usize| 1.0;
                    Busy::new(self.plan, calm.clone(), &steady).forbidden(part, None, on)
                };
                if held {
                    None
                } else {
                    let was = Busy::new(self.plan, calm.clone(), &|_| 1.0).says();
                    calm.on[part] = on;
                    let now = Busy::new(self.plan, calm.clone(), &|_| 1.0).says();
                    for i in (0..now.len()).filter(|i| was[*i] != now[*i]) {
                        self.did[i / 64] |= 1 << (i % 64);
                    }
                    let next = self.run(calm);
                    let short = matches!(&self.plan.spec.parts[part].does,
                        Does::Control(c) if c.press == Press::Pulse && c.seconds <= SHORT);
                    match next {
                        Some(next) if on && short => {
                            let mut calm = self.machines[next as usize].0.clone();
                            calm.on[part] = false;
                            self.run(calm)
                        }
                        next => next,
                    }
                }
            }
            None => {
                // Pulses run out, and what goes round goes on.
                let mut ran_out = false;
                for (i, part) in self.plan.spec.parts.iter().enumerate() {
                    let pulse = matches!(&part.does, Does::Control(c) if c.press == Press::Pulse);
                    if pulse && calm.on[i] {
                        (calm.on[i], ran_out) = (false, true);
                    }
                }
                let turning = self.machines[at as usize].1 == Rest::Turning;
                if ran_out {
                    self.run(calm)
                } else if turning {
                    self.next_moment(calm)
                } else {
                    None
                }
            }
        };
        self.after.insert((at, change), (result, self.did));
        (self.did.iter_mut().zip(so_far)).for_each(|(all, did)| *all |= did);
        result
    }

    /// The next calm moment of a machine that never stops.
    fn next_moment(&mut self, calm: Calm) -> Option<u32> {
        let steady = |_: usize| 1.0;
        let mut busy = Busy::new(self.plan, calm.clone(), &steady);
        for _ in 0..4000 {
            for _ in 0..1000 {
                if !busy.react() {
                    break;
                }
            }
            let going = (0..busy.due.len())
                .any(|i| busy.due[i].is_finite() && self.plan.mover(i).is_some());
            if !going && busy.calm != calm {
                return Some(self.intern(busy.calm, Rest::Turning));
            }
            if !busy.next() {
                return None;
            }
        }
        None
    }

    fn holds(&self, state: &State, cond: &Cond) -> bool {
        let machine = state.machine as usize;
        let is = match (cond.is, self.asked.iter().position(|a| *a == cond.is)) {
            (Is::Here(place), _) => usize::from(state.place) == place,
            (_, Some(n)) => self.facts[machine][n],
            (is, None) => {
                let steady = |_: usize| 1.0;
                Busy::new(self.plan, self.machines[machine].0.clone(), &steady).is(is)
            }
        };
        is != cond.not
    }

    fn all(&self, state: &State, conds: &[Cond]) -> bool {
        conds.iter().all(|c| self.holds(state, c))
    }

    /// How much counts on `plate` in `state`.
    fn load(&self, state: &State, plate: usize) -> bool {
        let Does::Plate(spec) = &self.plan.spec.parts[plate].does else {
            return false;
        };
        let mut count = 0;
        if usize::from(state.plate) == plate && allows(&spec.takes, &self.tags.player) {
            count += 1;
        }
        for (i, spot) in state.cargo.iter().enumerate() {
            if *spot == Spot::Plate(plate as u8) && allows(&spec.takes, &self.tags.cargo[i]) {
                count += 1;
            }
        }
        count >= spec.count
    }

    /// The state once whatever rests on `plate` is what `state` says.
    fn weigh(&mut self, mut state: State, plate: usize) -> Option<State> {
        let on = self.load(&state, plate);
        if self.machines[state.machine as usize].0.on[plate] != on {
            state.machine = self.change(state.machine, Some((plate, on)))?;
        }
        Some(state)
    }

    fn place_of(&self, id: &str) -> u8 {
        self.plan.place(id).map_or(NONE, |p| p as u8)
    }

    /// What `step` leads to from `state`, or `None` when it can't be done.
    fn take(&mut self, state: &State, step: &Step) -> Option<State> {
        let plan = self.plan;
        let mut next = state.clone();
        match step {
            Step::Work { part } => {
                let part = plan.part(part)?;
                let Does::Control(control) = &plan.spec.parts[part].does else {
                    return None;
                };
                if !control.place.is_empty() && self.place_of(&control.place) != state.place
                    || !allows(&control.who, &self.tags.player)
                {
                    return None;
                }
                let on = self.machines[state.machine as usize].0.on[part];
                let to = match control.press {
                    Press::Toggle => !on,
                    _ if on => return None,
                    _ => true,
                };
                next.machine = self.change(state.machine, Some((part, to)))?;
            }
            Step::Walk { way, to } => {
                let n = plan.spec.ways.iter().position(|w| w.id == *way)?;
                let way = &plan.spec.ways[n];
                let (from, end) = (self.place_of(&way.from), self.place_of(&way.to));
                let to = self.place_of(to);
                let along = state.place == from && to == end
                    || way.both && state.place == end && to == from;
                let held = state.cargo.contains(&Spot::Held);
                if !along
                    || state.plate != NONE
                    || way.no_cargo && held
                    || !self.all(state, &plan.ways[n])
                {
                    return None;
                }
                next.place = to;
            }
            Step::StandOn { part } => {
                let part = plan.part(part)?;
                let Does::Plate(plate) = &plan.spec.parts[part].does else {
                    return None;
                };
                if state.plate != NONE || self.place_of(&plate.place) != state.place {
                    return None;
                }
                next.plate = part as u8;
                next = self.weigh(next, part)?;
            }
            Step::StepOff => {
                if state.plate == NONE {
                    return None;
                }
                next.plate = NONE;
                next = self.weigh(next, usize::from(state.plate))?;
            }
            Step::Take { cargo } => {
                let n = plan.spec.cargo.iter().position(|c| c.id == *cargo)?;
                if state.cargo.contains(&Spot::Held) {
                    return None;
                }
                let spot = std::mem::replace(&mut next.cargo[n], Spot::Held);
                match spot {
                    Spot::Place(at) if at == state.place => {}
                    Spot::Plate(at) => {
                        let Does::Plate(plate) = &plan.spec.parts[usize::from(at)].does else {
                            return None;
                        };
                        if self.place_of(&plate.place) != state.place {
                            return None;
                        }
                        next = self.weigh(next, usize::from(at))?;
                    }
                    _ => return None,
                }
            }
            Step::Put { cargo, on } => {
                let n = plan.spec.cargo.iter().position(|c| c.id == *cargo)?;
                if state.cargo[n] != Spot::Held {
                    return None;
                }
                if on.is_empty() {
                    next.cargo[n] = Spot::Place(state.place);
                } else {
                    let part = plan.part(on)?;
                    let Does::Plate(plate) = &plan.spec.parts[part].does else {
                        return None;
                    };
                    if self.place_of(&plate.place) != state.place {
                        return None;
                    }
                    next.cargo[n] = Spot::Plate(part as u8);
                    next = self.weigh(next, part)?;
                }
            }
            Step::Wait => next.machine = self.change(state.machine, None)?,
        }
        if self.brief && *step != Step::Wait && self.pulsing(state.machine) {
            next.machine = self.change(next.machine, None).unwrap_or(next.machine);
        }
        Some(next)
    }

    /// Whether something is on that goes off by itself.
    fn pulsing(&self, machine: u32) -> bool {
        let calm = &self.machines[machine as usize].0;
        (self.plan.spec.parts.iter().zip(&calm.on)).any(|(part, on)| {
            *on && matches!(&part.does, Does::Control(c) if c.press == Press::Pulse)
        })
    }

    fn start(&mut self) -> Option<State> {
        let spec = &self.plan.spec;
        let machine = self.run(first_calm(self.plan))?;
        Some(State {
            machine,
            place: self.place_of(&spec.start),
            plate: NONE,
            cargo: (spec.cargo.iter())
                .map(|c| Spot::Place(self.place_of(&c.place)))
                .collect(),
        })
    }

    /// Goes through every state, nearest first.
    fn explore(&mut self, budget: Budget) {
        let Some(start) = self.start() else {
            self.complete = false;
            return;
        };
        let moves = self.moves.clone();
        self.index.insert(start.clone(), 0);
        self.states.push(start);
        self.came.push(None);
        let mut at = 0;
        while at < self.states.len() {
            let state = self.states[at].clone();
            let (mut next, mut does) = (Vec::new(), Vec::new());
            // Getting through ends it.
            let done = !self.plan.goal.is_empty() && self.all(&state, &self.plan.goal);
            for (by, step) in moves.iter().enumerate().filter(|_| !done) {
                self.did = Parts::default();
                let Some(to) = self.take(&state, step) else {
                    continue;
                };
                if to == state {
                    continue;
                }
                let n = match self.index.get(&to) {
                    Some(&n) => n,
                    None if self.states.len() >= budget.states => {
                        self.complete = false;
                        continue;
                    }
                    None => {
                        let n = self.states.len();
                        self.index.insert(to.clone(), n);
                        self.states.push(to);
                        self.came.push(Some((at as u32, by as u16)));
                        n
                    }
                };
                next.push((n as u32, by as u16));
                does.push(self.did);
            }
            self.next.push(next);
            self.does.push(does);
            at += 1;
        }
        self.complete &= !self.lost;
    }

    fn path(&self, mut at: usize, came: &[Option<Edge>]) -> Vec<Step> {
        let mut steps = Vec::new();
        while let Some((from, by)) = came[at] {
            steps.push(self.moves[usize::from(by)].clone());
            at = from as usize;
        }
        steps.reverse();
        steps
    }

    /// The way through with the least to do in it, and then the fewest
    /// waits: the shortest one may work something only to pass the time.
    fn unhurried(&self) -> Vec<Step> {
        let cost = |step: &Step| if *step == Step::Wait { 1 } else { 1000 };
        let mut came: Vec<Option<Edge>> = vec![None; self.states.len()];
        let mut best = vec![u32::MAX; self.states.len()];
        let mut open = BinaryHeap::from([Reverse((0u32, 0u32))]);
        best[0] = 0;
        while let Some(Reverse((so_far, at))) = open.pop() {
            let at = at as usize;
            if so_far > best[at] {
                continue;
            }
            if self.all(&self.states[at], &self.plan.goal) {
                return self.path(at, &came);
            }
            for &(to, by) in &self.next[at] {
                let whole = so_far + cost(&self.moves[usize::from(by)]);
                if whole < best[to as usize] {
                    best[to as usize] = whole;
                    came[to as usize] = Some((at as u32, by));
                    open.push(Reverse((whole, to)));
                }
            }
        }
        Vec::new()
    }

    /// The nearest state that `wanted` picks, by states and steps that aren't
    /// `barred`.
    fn reach(
        &self,
        wanted: impl Fn(&State) -> bool,
        barred: impl Fn(&State, Option<&Parts>) -> bool,
    ) -> Option<Vec<Step>> {
        let mut came: Vec<Option<Edge>> = vec![None; self.states.len()];
        let mut seen = vec![false; self.states.len()];
        let mut queue = VecDeque::from([0]);
        *seen.first_mut()? = true;
        while let Some(at) = queue.pop_front() {
            let state = &self.states[at];
            if barred(state, None) {
                continue;
            }
            if wanted(state) {
                return Some(self.path(at, &came));
            }
            for (&(to, by), does) in self.next[at].iter().zip(&self.does[at]) {
                let to = to as usize;
                if barred(state, Some(does)) {
                    continue;
                }
                if !std::mem::replace(&mut seen[to], true) {
                    came[to] = Some((at as u32, by));
                    queue.push_back(to);
                }
            }
        }
        None
    }
}

/// Everything worth trying anywhere, walking first so ways read well. Cargo
/// that counts on no plate changes nothing, wherever it is.
fn moves(plan: &Plan, tags: &Tags) -> Vec<Step> {
    let spec = &plan.spec;
    let mut out = Vec::new();
    for way in &spec.ways {
        let walk = |to: &str| Step::Walk {
            way: way.id.clone(),
            to: to.to_string(),
        };
        out.push(walk(&way.to));
        if way.both {
            out.push(walk(&way.from));
        }
    }
    for part in &spec.parts {
        match part.does {
            Does::Control(_) => out.push(Step::Work {
                part: part.id.clone(),
            }),
            Does::Plate(_) => out.push(Step::StandOn {
                part: part.id.clone(),
            }),
            _ => {}
        }
    }
    if out.iter().any(|s| matches!(s, Step::StandOn { .. })) {
        out.push(Step::StepOff);
    }
    let counts = |n: usize| {
        (spec.parts.iter())
            .any(|p| matches!(&p.does, Does::Plate(plate) if allows(&plate.takes, &tags.cargo[n])))
    };
    for (_, cargo) in (spec.cargo.iter().enumerate()).filter(|(n, _)| counts(*n)) {
        out.push(Step::Take {
            cargo: cargo.id.clone(),
        });
        for part in &spec.parts {
            if matches!(part.does, Does::Plate(_)) {
                out.push(Step::Put {
                    cargo: cargo.id.clone(),
                    on: part.id.clone(),
                });
            }
        }
        out.push(Step::Put {
            cargo: cargo.id.clone(),
            on: String::new(),
        });
    }
    out.push(Step::Wait);
    out
}

/// Looks at everything a player could do with a machine.
pub fn solve(plan: &Plan, tags: Tags, budget: Budget) -> Verdict {
    let mut graph = Graph::new(plan, tags.clone(), false);
    graph.explore(budget);
    let mut out = Verdict {
        states: graph.states.len(),
        complete: graph.complete,
        ..Verdict::default()
    };
    out.races = (graph.races.iter().enumerate())
        .filter(|(_, race)| **race)
        .map(|(i, _)| plan.spec.parts[i].id.clone())
        .collect();
    if graph.states.is_empty() {
        out.wants = vec![
            (
                Known::Unknown,
                "It never comes to rest, so nobody can say".into()
            );
            plan.spec.wants.len()
        ];
        return out;
    }
    let sure = graph.complete && out.races.is_empty();
    // A no only counts when everything was looked at.
    let no = |found: bool| {
        if found {
            Known::Yes
        } else if sure {
            Known::No
        } else {
            Known::Unknown
        }
    };
    let goal: Vec<bool> = (graph.states.iter())
        .map(|s| !plan.goal.is_empty() && graph.all(s, &plan.goal))
        .collect();
    let first = goal.iter().position(|g| *g);
    if !plan.goal.is_empty() {
        out.through = no(first.is_some());
        if let Some(at) = first {
            out.steps = graph.path(at, &graph.came);
        }
        // Back from the goal: whatever isn't met is a trap.
        let mut back: Vec<Vec<usize>> = vec![Vec::new(); graph.states.len()];
        for (from, next) in graph.next.iter().enumerate() {
            next.iter()
                .for_each(|(to, _)| back[*to as usize].push(from));
        }
        let mut free = goal.clone();
        let mut queue: VecDeque<usize> = (0..goal.len()).filter(|i| goal[*i]).collect();
        while let Some(at) = queue.pop_front() {
            for &from in &back[at] {
                if !std::mem::replace(&mut free[from], true) {
                    queue.push_back(from);
                }
            }
        }
        let trap = free.iter().position(|f| !f);
        out.never_stuck = match trap {
            None if sure => Known::Yes,
            Some(_) if sure => Known::No,
            _ => Known::Unknown,
        };
        if sure {
            out.trap = trap.map(|at| graph.path(at, &graph.came));
        }
    }
    let shortest = out.steps.len();
    let timed = (plan.spec.parts.iter())
        .any(|p| matches!(&p.does, Does::Control(c) if c.press == Press::Pulse));
    if timed && first.is_some() {
        // A way that hurries nobody is a better one to tell, if there is one.
        let mut calm = Graph::new(plan, tags, true);
        calm.explore(budget);
        if calm.states.iter().any(|s| calm.all(s, &plan.goal)) {
            out.steps = calm.unhurried();
        }
    }
    if graph.complete {
        out.idle = (0..plan.spec.parts.len())
            .filter(|i| {
                let part = &plan.spec.parts[*i];
                let counts = !matches!(part.does, Does::Light(_) | Does::Flow(_))
                    && !matches!(&part.does, Does::Store(s) if s.endless);
                counts && !graph.does.iter().flatten().any(|d| has(d, *i))
            })
            .map(|i| plan.spec.parts[i].id.clone())
            .collect();
    }
    let mut wants = Vec::new();
    for want in &plan.spec.wants {
        let (known, why) = match want {
            Want::NeverStuck => (
                out.never_stuck,
                match &out.trap {
                    Some(trap) => format!("Someone can get stuck: {}", tell(plan, trap)),
                    None => "Nobody can say whether someone gets stuck".into(),
                },
            ),
            Want::Needs { part } => {
                let i = plan.part(part).expect("checked when it was compiled");
                let round = graph.reach(
                    |s| graph.all(s, &plan.goal),
                    |_, does| does.is_some_and(|does| has(does, i)),
                );
                let why = match &round {
                    Some(way) => format!(
                        "It can be got through without {}: {}",
                        plan.spec.title(part),
                        tell(plan, way)
                    ),
                    None => format!("Nobody can say whether {} is needed", plan.spec.title(part)),
                };
                (
                    if round.is_some() {
                        Known::No
                    } else {
                        Known::is(true).if_sure(sure)
                    },
                    why,
                )
            }
            Want::Before { first, then } => match (cond(plan, first), cond(plan, then)) {
                (Some(a), Some(b)) => {
                    let early = graph.reach(|s| graph.holds(s, &b), |s, _| graph.holds(s, &a));
                    let words = (plan.say(&a), plan.say(&b));
                    match early {
                        Some(way) => (
                            Known::No,
                            format!(
                                "{} without {} first: {}",
                                words.1,
                                words.0,
                                tell(plan, &way)
                            ),
                        ),
                        None => (
                            Known::Yes.if_sure(sure),
                            format!("Nobody can say whether {} comes first", words.0),
                        ),
                    }
                }
                _ => (Known::Unknown, "Something it speaks of isn't here".into()),
            },
            Want::AtLeast { steps } => (
                match first {
                    Some(_) => Known::is(shortest >= *steps as usize),
                    None => Known::Unknown,
                },
                format!("It takes {shortest} steps, and {steps} are wanted"),
            ),
            Want::Keep { steps } => {
                let mut state = graph.states[0].clone();
                let stops = steps.iter().find(|step| match graph.take(&state, step) {
                    Some(next) => {
                        state = next;
                        false
                    }
                    None => true,
                });
                match stops {
                    Some(step) => (
                        Known::No,
                        format!(
                            "A way that has to work stops at \"{}\"",
                            tell_step(plan, step)
                        ),
                    ),
                    None => (
                        Known::is(plan.goal.is_empty() || graph.all(&state, &plan.goal)),
                        "A way that has to work doesn't get there any more".into(),
                    ),
                }
            }
        };
        wants.push((
            known,
            if known == Known::Yes {
                String::new()
            } else {
                why
            },
        ));
    }
    out.wants = wants;
    out
}

impl Known {
    fn if_sure(self, sure: bool) -> Self {
        if sure { self } else { Known::Unknown }
    }
}

fn cond(plan: &Plan, term: &Term) -> Option<Cond> {
    super::check::cond(plan, term).ok()
}

// ─── Played through ─────────────────────────────────────────────────────────

/// How a way through went when it was played.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Played {
    /// Steps that worked. All of them, when it got through.
    pub done: usize,
    pub through: bool,
    pub why: String,
    /// Game seconds it took.
    pub seconds: f32,
}

/// Plays `steps` through the very thing a game runs, with nothing in the
/// way. `pace` is how many seconds each step takes a person: a door that
/// shuts by itself has to stay open for that long.
pub fn confirm(plan: &Plan, tags: &Tags, steps: &[Step], pace: &dyn Fn(&Step) -> f32) -> Played {
    let mut played = Played::default();
    let mut ideal = Ideal::new(plan);
    let mut place = plan.place(&plan.spec.start);
    let mut plate: Option<usize> = None;
    let mut cargo: Vec<Spot> = (plan.spec.cargo.iter())
        .map(|c| Spot::Place(plan.place(&c.place).map_or(NONE, |p| p as u8)))
        .collect();
    let so = |ideal: &Ideal, place: Option<usize>, conds: &[Cond]| {
        conds
            .iter()
            .find(|cond| match cond.is {
                Is::Here(at) => (place == Some(at)) == cond.not,
                _ => ideal.run.so(plan, cond) != Some(true),
            })
            .map(|c| plan.deny(c))
    };
    let turning = !Ideal::new(plan).settle(false);
    if !turning {
        ideal.settle(false);
    }
    for step in steps {
        let mut why = String::new();
        // What never stops has to be waited for.
        for _ in 0..if turning { 3000 } else { 1 } {
            why.clear();
            for _ in 0..(pace(step) / Ideal::STEP) as usize {
                ideal.step(Vec::new());
            }
            match step {
                Step::Work { part } => {
                    let did = ideal.step(vec![Ask {
                        by: "someone".into(),
                        act: Act::Work { part: part.clone() },
                        ticket: None,
                        seen: None,
                        may: Ok(()),
                    }]);
                    why = did.answers[0].1.why.clone();
                }
                Step::Walk { way, to } => {
                    let n = plan.spec.ways.iter().position(|w| w.id == *way);
                    match n.map(|n| so(&ideal, place, &plan.ways[n])) {
                        None => why = "there is no such way".into(),
                        Some(Some(shut)) => why = shut,
                        Some(None) => place = plan.place(to),
                    }
                }
                Step::StandOn { part } => plate = plan.part(part),
                Step::StepOff => plate = None,
                Step::Take { cargo: id } => {
                    if let Some(n) = plan.spec.cargo.iter().position(|c| c.id == *id) {
                        cargo[n] = Spot::Held;
                    }
                }
                Step::Put { cargo: id, on } => {
                    if let Some(n) = plan.spec.cargo.iter().position(|c| c.id == *id) {
                        cargo[n] = match plan.part(on) {
                            Some(part) => Spot::Plate(part as u8),
                            None => Spot::Place(place.map_or(NONE, |p| p as u8)),
                        };
                    }
                }
                // Whatever comes next waits for what goes round anyway.
                Step::Wait if turning => {}
                Step::Wait => {
                    ideal.settle(true);
                }
            }
            for (i, part) in plan.spec.parts.iter().enumerate() {
                let Does::Plate(spec) = &part.does else {
                    continue;
                };
                let me = plate == Some(i) && allows(&spec.takes, &tags.player);
                let things = cargo.iter().enumerate().filter(|(n, spot)| {
                    **spot == Spot::Plate(i as u8) && allows(&spec.takes, &tags.cargo[*n])
                });
                let count = u32::from(me) + things.count() as u32;
                ideal.plates.insert(i, Some(count >= spec.count));
            }
            if why.is_empty() || !turning {
                break;
            }
        }
        if !turning {
            ideal.settle(false);
        }
        played.seconds = ideal.run.steps as f32 * Ideal::STEP;
        if !why.is_empty() {
            played.why = format!("It stops at \"{}\": {why}", tell_step(plan, step));
            return played;
        }
        played.done += 1;
    }
    let left = so(&ideal, place, &plan.goal);
    played.through = left.is_none();
    if let Some(left) = left {
        played.why = format!("It ends too soon: {left}");
    }
    played
}

/// The state every part ends up in after `changes` were made to a machine at
/// rest, as the model here sees it. For holding it against the real thing.
#[cfg(test)]
pub(super) fn model_after(plan: &Plan, changes: &[(usize, bool)]) -> Option<Vec<String>> {
    let mut graph = Graph::new(plan, Tags::of(&plan.spec), false);
    let mut at = graph.run(first_calm(plan))?;
    for change in changes {
        // One that isn't let changes nothing.
        let now = graph.machines[at as usize].0.on[change.0];
        if now != change.1
            && let Some(next) = graph.change(at, Some(*change))
        {
            at = next;
        }
    }
    if graph.lost || graph.races.iter().any(|r| *r) || graph.machines[at as usize].1 != Rest::Still
    {
        return None;
    }
    let calm = &graph.machines[at as usize].0;
    let steady = |_: usize| 1.0;
    let busy = Busy::new(plan, calm.clone(), &steady);
    Some(
        (plan.spec.parts.iter().enumerate())
            .map(|(i, part)| match &part.does {
                Does::Mover(m) if calm.at[i] != NONE => m.stops[usize::from(calm.at[i])].id.clone(),
                Does::Mover(_) => "moving".into(),
                Does::Store(s) if s.endless => "endless".into(),
                Does::Store(_) => calm.amount[i].to_string(),
                Does::Flow(_) | Does::Light(_) => String::new(),
                _ if busy.signal(i, Out::On) => "on".into(),
                _ => "off".into(),
            })
            .collect(),
    )
}
