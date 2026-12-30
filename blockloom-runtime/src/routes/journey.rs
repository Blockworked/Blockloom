//! One Pathfinder's way to where it was asked to go: what it plans, where it
//! has got to and the one step it takes this tick. It only ever asks for a
//! step. Whether the step worked it reads next tick, from where physics left
//! it and what holds it up.

use super::network::{BESIDE, Network, Tie, wide};
use super::solids::{Solids, Walkable};
use bevy::prelude::*;
use blockloom_core::nav::agent::{CrossingKind, PathfinderSpec, Progress};
use blockloom_core::nav::deck::{Board, Ride, Turns};
use blockloom_core::nav::ground::{Ground, Located, Node, TileKey};
use blockloom_core::nav::search::{
    End, Goal, Leg, Outcome, Route, Rules, Search, Start, Way, Zone,
};
use blockloom_core::nav::wayfinder::{Line, Wayfinder};
use std::collections::{BTreeMap, BTreeSet};

/// A walker as physics left it.
pub(crate) struct Agent<'a> {
    pub id: &'a str,
    pub entity: Entity,
    pub spec: &'a PathfinderSpec,
    /// The soles of its feet.
    pub feet: Vec3,
    /// From its feet to where the actor is.
    pub origin: Vec3,
    pub grounded: bool,
    /// The deck it stands on.
    pub deck: Option<String>,
    pub speed: f32,
    /// Where it was asked to go.
    pub target: Vec3,
    pub goal: Goal,
    pub able: super::network::Able,
    /// How near other Brains it likes to be, and the cost layer it walks.
    pub separation: f32,
    pub layer: u32,
}

/// Someone else on their feet.
pub(crate) struct Other<'a> {
    pub id: &'a str,
    pub feet: Vec3,
    pub radius: f32,
    pub brain: bool,
}

/// The world a walker thinks in.
pub(crate) struct Around<'a, 'q, 's> {
    pub ground: &'a mut Ground,
    pub survey: Walkable<'s, 'q>,
    pub solids: &'a Solids,
    pub network: &'a mut Network,
    pub boards: &'a mut BTreeMap<String, Board>,
    pub seats: &'a mut BTreeMap<String, BTreeMap<String, Vec3>>,
    pub turns: &'a mut BTreeMap<String, Turns>,
    /// Everyone on their feet, by x.
    pub others: &'a [Other<'a>],
    pub areas: &'a [blockloom_core::nav::NavArea],
    /// Where each deck's body is.
    pub poses: &'a BTreeMap<String, Transform>,
    pub tick: u64,
    pub rate: f32,
    /// Crossings called finished this tick.
    pub finished: &'a BTreeSet<String>,
}

/// The one thing a walker does this tick.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum Step {
    /// Stands still.
    #[default]
    Hold,
    /// Walks at this velocity.
    Walk(Vec3),
    /// Jumps, at this velocity along the ground.
    Jump(Vec3),
    /// Is put there.
    Place(Vec3),
    /// Something else moves it.
    Leave,
}

/// Said to the game on the walker's behalf.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Say {
    pub actor: String,
    pub message: String,
}

/// What it was last told, so an answer isn't looked for again until
/// something it rests on changes.
struct Verdict {
    state: Progress,
    looked: BTreeSet<TileKey>,
    revision: u64,
    network: u64,
    from: Vec3,
    tick: u64,
}

struct Riding {
    deck: String,
    from: Option<String>,
    to: String,
    /// Its place on the deck, from the deck's own middle.
    seat: Option<Vec3>,
    ways: Vec<Way>,
    way: usize,
    /// Which part the ways are for.
    part: Option<Ride>,
    /// Where it stands while it waits, for its place in line.
    aside: Option<(usize, Option<Vec3>)>,
    since: u64,
}

struct Across {
    link: u32,
    crossing: String,
    kind: CrossingKind,
    to: Vec3,
    /// When it set out, once it has.
    out: Option<u64>,
    since: u64,
    limit: u64,
    /// It has left the ground since.
    flown: bool,
}

pub(crate) struct Journey {
    pub entity: Entity,
    pub asked: u64,
    pub target: Vec3,
    pub goal: Goal,
    pub state: Progress,
    pub step: Step,
    /// The number of its latest arrival.
    pub arrival: u64,
    /// That arrival is the one for where it is going now.
    pub counted: bool,
    /// It stands where it was going, on ground, as of this tick's plan.
    pub there: bool,
    pub search: Option<Wayfinder>,
    pub since: u64,
    pub ground: usize,
    route: Option<Route>,
    /// Where the way goes on once the route is walked, for one too far to
    /// work out whole.
    line: Option<Line>,
    /// How much of the route may be left before the next stretch is looked
    /// for.
    ahead: f32,
    leg: usize,
    way: usize,
    /// The ground's revision the route was last known good at.
    checked: u64,
    replan: bool,
    /// The route is new, and hasn't been set out on.
    fresh: bool,
    verdict: Option<Verdict>,
    riding: Option<Riding>,
    across: Option<Across>,
    /// Links it won't take again yet, and until when.
    banned: BTreeMap<u32, u64>,
    /// How near the next way it has come, and for how long it came no nearer.
    nearest: f32,
    stuck: u32,
    /// A step round someone in the way, and until when.
    round: Option<(Vec3, u64)>,
    tries: u32,
    /// The last place it stood on ground it knows.
    home: Option<Vec3>,
    /// Ticks since its feet were on anything.
    air: u32,
}

fn flat(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.z - b.z)
}

/// Whether a body with its feet at `feet` is where `goal` asks.
pub(crate) fn within(goal: &Goal, feet: Vec3, height: f32) -> bool {
    let Goal::Near {
        at,
        low,
        high,
        reach,
    } = *goal
    else {
        return false;
    };
    (feet.x - at[0]).hypot(feet.z - at[1]) <= reach
        && (feet.y - high).max(low - (feet.y + height)) <= blockloom_core::ai::approach::STOREY
}

impl Journey {
    pub fn new(agent: &Agent, ground: usize, tick: u64) -> Self {
        Self {
            entity: agent.entity,
            asked: tick,
            target: agent.target,
            goal: agent.goal,
            state: Progress::Planning,
            step: Step::Hold,
            arrival: 0,
            counted: false,
            there: false,
            search: None,
            since: tick,
            ground,
            route: None,
            line: None,
            ahead: 0.0,
            leg: 0,
            way: 0,
            checked: 0,
            replan: true,
            fresh: false,
            verdict: None,
            riding: None,
            across: None,
            banned: BTreeMap::new(),
            nearest: f32::INFINITY,
            stuck: 0,
            round: None,
            tries: 0,
            home: None,
            air: 0,
        }
    }

    /// The deck or crossing it is busy with.
    pub fn at(&self) -> &str {
        match (&self.riding, &self.across) {
            (Some(riding), _) => &riding.deck,
            (_, Some(across)) => &across.crossing,
            _ => "",
        }
    }

    pub fn crossing(&self) -> Option<&str> {
        self.across.as_ref().map(|a| a.crossing.as_str())
    }

    /// The deck it rides or waits for, and the stops it gets on and off at.
    pub fn ride(&self) -> Option<(&str, Option<&str>, &str)> {
        let riding = self.riding.as_ref()?;
        Some((&riding.deck, riding.from.as_deref(), &riding.to))
    }

    /// It has walked onto its place on the deck.
    pub fn settled(&self, agent: &Agent, poses: &BTreeMap<String, Transform>) -> bool {
        self.riding.as_ref().is_some_and(|riding| {
            riding.seat.is_some_and(|seat| {
                poses.get(&riding.deck).is_some_and(|pose| {
                    flat(pose.rotation * seat + pose.translation, agent.feet) < 0.2
                })
            })
        })
    }

    /// The rest of the walk it is on, for the passages it may go through.
    pub fn path(&self) -> Vec<Vec3> {
        let Some(Leg::Walk(ways)) = self.route.as_ref().and_then(|r| r.legs.get(self.leg)) else {
            return Vec::new();
        };
        ways[self.way.min(ways.len())..]
            .iter()
            .map(|way| Vec3::from(way.at))
            .collect()
    }

    /// Nobody has asked it anywhere for a while. What it last came to stays.
    pub fn rest(&mut self) {
        if self.state != Progress::Arrived {
            self.state = Progress::Resting;
        }
        self.counted = false;
        self.there = false;
        self.stop_looking();
        self.step = Step::Hold;
        (self.riding, self.across, self.round) = (None, None, None);
        self.banned.clear();
    }

    /// Takes in what it was asked this tick.
    pub fn ask(&mut self, agent: &Agent, ground: usize, tick: u64) {
        // Farther off, a target has to go further before the way there is
        // worth another look.
        let reach = match agent.goal {
            Goal::Near { reach, .. } => reach,
            Goal::Deck(_) => 0.0,
        };
        let planned = match self.goal {
            Goal::Near { at, low, .. } => Vec3::new(at[0], low, at[1]),
            Goal::Deck(_) => self.target,
        };
        let now = match agent.goal {
            Goal::Near { at, low, .. } => Vec3::new(at[0], low, at[1]),
            Goal::Deck(_) => agent.target,
        };
        let slack = (reach * 0.5).max(agent.feet.distance(now) * 0.05).min(4.0);
        if planned.distance(now) > slack || self.reach() != Some(reach) || self.ground != ground {
            // A search under way is let finish: a target that never stands
            // still would otherwise never be found a way to.
            self.goal = agent.goal;
            self.line = None;
            self.counted = false;
            self.replan = true;
            self.verdict = None;
            self.tries = 0;
        }
        if self.ground != ground {
            (self.route, self.search, self.line) = (None, None, None);
            self.ground = ground;
        }
        self.target = agent.target;
        self.asked = tick;
    }

    fn reach(&self) -> Option<f32> {
        match self.goal {
            Goal::Near { reach, .. } => Some(reach),
            Goal::Deck(_) => None,
        }
    }

    /// Decides this tick's step.
    pub fn think(&mut self, agent: &Agent, around: &mut Around, say: &mut Vec<Say>) {
        self.step = Step::Hold;
        self.there = false;
        self.air = if agent.grounded { 0 } else { self.air + 1 };
        let bans = self.banned.len();
        self.banned.retain(|_, until| *until > around.tick);
        if self.banned.len() != bans && self.verdict.take().is_some() {
            self.replan = true;
        }
        if self.across.is_some() && self.cross(agent, around, say) {
            return;
        }
        if self.riding.is_some() && self.board(agent, around) {
            return;
        }
        // Standing on a deck with no ride made: it needs one to get off.
        if let Some(deck) = agent.deck.clone() {
            let off = self.route.as_ref().and_then(|r| match r.legs.first() {
                Some(Leg::Link(id, _)) => around.network.tie(*id).cloned(),
                _ => None,
            });
            match off {
                Some(Tie::Alight { deck: from, stop }) if from == deck => {
                    self.riding = Some(Riding::new(deck, None, stop, around.tick));
                    self.leg = 0;
                    self.board(agent, around);
                }
                _ => {
                    self.route = None;
                    self.replan |= self.verdict.is_none();
                    self.recheck(agent, around);
                    self.look(agent, around);
                }
            }
            return;
        }
        if !agent.grounded {
            // Off a ledge, or dropped: it goes on the way it was going.
            if self.air > 3 && !self.dropping() {
                self.state = Progress::OffGround;
                return;
            }
            if let Some(way) = self.next_way() {
                self.state = Progress::Walking;
                self.step = Step::Walk(self.towards(agent, way, around.rate));
            }
            return;
        }
        let here = match around
            .ground
            .locate(agent.feet.to_array(), &mut around.survey)
        {
            Located::At(node) => node,
            Located::Unknown => {
                self.state = Progress::Unknown;
                return;
            }
            Located::Nowhere => {
                self.state = Progress::OffGround;
                // Up on something that isn't ground, such as a crate still
                // rolling: back to the last floor it knew.
                if let Some(home) = self.home.filter(|h| flat(*h, agent.feet) > 0.05) {
                    self.step = Step::Walk(self.towards(agent, home, around.rate));
                }
                return;
            }
        };
        self.home = Some(agent.feet);
        if within(&agent.goal, agent.feet, around.ground.body.height) {
            self.there = true;
            self.state = Progress::Walking;
            self.round = None;
            self.stop_looking();
            self.finish(agent, around, here);
            return;
        }
        self.recheck(agent, around);
        self.look(agent, around);
        if self.route.is_some() {
            self.follow(agent, around, here, say);
        }
    }

    fn stop_looking(&mut self) {
        self.search = None;
        self.verdict = None;
        (self.route, self.line) = (None, None);
        self.replan = true;
        self.tries = 0;
        self.stuck = 0;
        self.nearest = f32::INFINITY;
    }

    /// Within reach: right up to the place itself when nothing is in the way.
    fn finish(&mut self, agent: &Agent, around: &mut Around, here: Node) {
        if flat(agent.feet, agent.target) < 0.02 {
            return;
        }
        let to = agent.target.with_y(agent.feet.y);
        let next = agent.feet + self.towards(agent, to, around.rate) / around.rate;
        if self.clear(around, here, next, false) {
            self.step = Step::Walk(self.towards(agent, to, around.rate));
        }
    }

    /// Whether a straight walk from `here` to `to` stays on ground this body
    /// fits, out of the way of anything moving.
    fn clear(&self, around: &mut Around, here: Node, to: Vec3, roomy: bool) -> bool {
        let decks: Vec<u16> = around.network.decks.values().map(|d| d.number).collect();
        around
            .ground
            .line(here, to.to_array(), roomy, &mut around.survey, |_, spot| {
                !decks.contains(&spot.owner)
            })
            .is_some()
    }

    fn dropping(&self) -> bool {
        let Some(Leg::Walk(ways)) = self.route.as_ref().and_then(|r| r.legs.get(self.leg)) else {
            return false;
        };
        ways.get(self.way).is_some_and(|way| way.drop)
            || self.way > 0 && ways.get(self.way - 1).is_some_and(|way| way.drop)
    }

    fn next_way(&self) -> Option<Vec3> {
        match self.route.as_ref()?.legs.get(self.leg)? {
            Leg::Walk(ways) => ways.get(self.way).map(|way| Vec3::from(way.at)),
            Leg::Link(..) => None,
        }
    }

    /// The velocity that walks to `to`, no faster than gets there this tick.
    fn towards(&self, agent: &Agent, to: Vec3, rate: f32) -> Vec3 {
        let way = (to - agent.feet).with_y(0.0);
        let far = way.length();
        if far < 1e-4 {
            return Vec3::ZERO;
        }
        way / far * agent.speed.min(far * rate)
    }

    /// Drops what no longer holds.
    fn recheck(&mut self, agent: &Agent, around: &mut Around) {
        let revision = around.ground.revision();
        if let Some(route) = &self.route {
            if self.checked != revision {
                self.checked = revision;
                if around.ground.stale(&route.over, route.revision) {
                    self.replan = true;
                }
                if let Some(line) = &self.line
                    && around.ground.stale(&line.far.over, line.far.revision)
                {
                    self.line = None;
                    self.replan = true;
                }
            }
            let shut = route.legs[self.leg.min(route.legs.len())..]
                .iter()
                .any(|leg| matches!(leg, Leg::Link(id, _) if !around.network.open(*id)));
            if shut {
                self.route = None;
                self.replan = true;
            }
            if let Some(line) = &self.line {
                if line
                    .links()
                    .any(|id| self.banned.contains_key(&id) || !around.network.open(id))
                {
                    self.line = None;
                    self.replan = true;
                } else if self.search.is_none() && self.left() < self.ahead {
                    self.replan = true;
                }
            }
        }
        if let Some(verdict) = &self.verdict {
            // "No way" stands until something it was worked out from changes;
            // anything less sure is asked again after a while.
            let sure = verdict.state == Progress::NoWay;
            let waited = around.tick.saturating_sub(verdict.tick);
            if verdict.network != around.network.revision
                || around.ground.stale(&verdict.looked, verdict.revision)
                || flat(verdict.from, agent.feet) > around.ground.body.radius * 2.0
                || !sure && waited as f32 > around.rate * 0.5
            {
                self.verdict = None;
                self.replan = true;
            }
        }
    }

    /// Starts looking for a way when it needs one.
    fn look(&mut self, agent: &Agent, around: &mut Around) {
        if self.verdict.is_none() && self.replan && self.search.is_none() {
            let body = around.ground.body;
            let banned = std::mem::take(&mut self.banned);
            let mut rules =
                around
                    .network
                    .rules(agent.spec, &body, agent.speed.max(0.05), agent.able, |id| {
                        banned.contains_key(&id)
                    });
            self.banned = banned;
            rules.areas = around.areas.to_vec();
            rules.layer = agent.layer;
            rules.busy = around
                .solids
                .moving
                .iter()
                .map(|zone| wide(zone, &body))
                .collect();
            let start = agent
                .deck
                .as_ref()
                .and_then(|deck| around.solids.deck(deck))
                .map_or(Start::Feet(agent.feet.to_array()), Start::Deck);
            // Nearer than the ground is cut, the last of it is walked straight.
            let mut goal = self.goal;
            if let Goal::Near { reach, .. } = &mut goal {
                *reach = reach.max(around.ground.cell() * 0.75);
            }
            let line = self
                .line
                .clone()
                .filter(|line| !line.links().any(|id| self.banned.contains_key(&id)));
            let round = self.crowded(agent, around);
            if let Some(within) = round {
                // Whoever stands there may go again, so it is never "no way".
                rules.busy.extend(people(agent, around));
                rules.within = Some(within);
            }
            let line = line.filter(|_| round.is_none());
            let feet = agent.feet.to_array();
            self.search = Some(Wayfinder::new(start, feet, goal, rules, line));
            self.since = around.tick;
            self.replan = false;
        }
        if let Some(verdict) = &self.verdict {
            self.state = verdict.state;
        } else if self.route.is_none() {
            self.state = Progress::Planning;
        }
    }

    /// Where to look for a way round the people it got stuck on, every other
    /// time it gets stuck near where it is going.
    fn crowded(&self, agent: &Agent, around: &Around) -> Option<Zone> {
        let Goal::Near {
            at,
            low,
            high,
            reach,
        } = self.goal
        else {
            return None;
        };
        let (feet, body) = (agent.feet, around.ground.body);
        let off = (feet.x - at[0]).hypot(feet.z - at[1]) - reach;
        if self.tries.is_multiple_of(2) || off > body.radius * 12.0 {
            return None;
        }
        let room = off.max(0.0) + reach + body.radius * 6.0;
        Some(Zone {
            lo: [
                at[0] - room,
                low.min(feet.y) - body.height * 2.0,
                at[1] - room,
            ],
            hi: [at[0] + room, high.max(feet.y) + body.height, at[1] + room],
        })
    }

    /// Hears how its search came out.
    pub fn told(
        &mut self,
        outcome: Outcome,
        ground: &Ground,
        network: &Network,
        feet: Vec3,
        tick: u64,
    ) {
        if outcome == Outcome::Looking {
            return;
        }
        if self.riding.is_some() || self.across.is_some() {
            let line = self.search.take().and_then(Wayfinder::line);
            if let Outcome::Found(route) = outcome {
                self.swap(route, line, network);
            }
            return;
        }
        let state = match outcome {
            Outcome::Looking => return,
            Outcome::Found(route) => {
                let line = self.search.take().and_then(Wayfinder::line);
                self.take(route, line);
                return;
            }
            Outcome::NoWay => Progress::NoWay,
            Outcome::Unknown => Progress::Unknown,
            Outcome::TooFar => Progress::TooFar,
            Outcome::OffGround => Progress::OffGround,
        };
        let search = self.search.take();
        if !self.tries.is_multiple_of(2) {
            // Only the way round someone, so on with the one it has.
            self.tries += 1;
            self.replan = true;
            return;
        }
        (self.route, self.line) = (None, None);
        // Its goal has moved since: the answer is to an old question.
        if self.replan {
            return;
        }
        self.state = state;
        self.verdict = Some(Verdict {
            state,
            looked: search
                .as_ref()
                .map(Wayfinder::looked_at)
                .unwrap_or_default(),
            revision: search.map_or(ground.revision(), |s| s.revision()),
            network: network.revision,
            from: feet,
            tick,
        });
    }

    fn take(&mut self, route: Route, line: Option<Line>) {
        self.checked = 0;
        (self.route, self.line) = (Some(route), line);
        (self.leg, self.way) = (0, 0);
        self.nearest = f32::INFINITY;
        self.stuck = 0;
        self.verdict = None;
        self.fresh = true;
        self.ahead = 0.0;
        self.ahead = self.left() * 0.5;
    }

    /// How much walking the route has left. No end of it while a link is
    /// still to come, since the next stretch only starts past that.
    fn left(&self) -> f32 {
        let Some(route) = &self.route else { return 0.0 };
        let mut left = 0.0;
        let mut from: Option<Vec3> = None;
        for (i, leg) in route.legs.iter().enumerate().skip(self.leg) {
            let Leg::Walk(ways) = leg else {
                return f32::INFINITY;
            };
            let skip = if i == self.leg { self.way } else { 0 };
            for way in ways.iter().skip(skip) {
                let at = Vec3::from(way.at);
                left += from.map_or(0.0, |from| flat(from, at));
                from = Some(at);
            }
        }
        left
    }

    /// A way found while it waits or rides. One that uses the same deck from
    /// the same stop keeps its place in line; any other is taken only by
    /// someone who is still waiting.
    fn swap(&mut self, route: Route, line: Option<Line>, network: &Network) {
        let stop_of = |leg: usize| match route.legs.get(leg) {
            Some(Leg::Link(id, _)) => match network.tie(*id) {
                Some(Tie::Alight { deck, stop }) => Some((deck.clone(), stop.clone())),
                _ => None,
            },
            _ => None,
        };
        if let Some(riding) = &mut self.riding {
            let on = (0..2).find(|leg| match route.legs.get(*leg) {
                Some(Leg::Link(id, _)) => matches!(
                    network.tie(*id),
                    Some(Tie::Board { deck, stop })
                        if *deck == riding.deck && Some(stop) == riding.from.as_ref()
                ),
                _ => false,
            });
            let (leg, off) = match self.state {
                Progress::Riding => (0, stop_of(0)),
                Progress::Waiting => match on {
                    Some(leg) => (leg, stop_of(leg + 1)),
                    None => (0, None),
                },
                _ => {
                    self.replan = true;
                    return;
                }
            };
            if let Some((_, stop)) = off.filter(|(deck, _)| *deck == riding.deck) {
                riding.to = stop;
                self.take(route, line);
                self.leg = leg;
                return;
            }
        }
        if self.state == Progress::Waiting {
            (self.riding, self.across) = (None, None);
            self.take(route, line);
        }
    }

    /// It has waited long enough to look for another way. It keeps its place
    /// meanwhile, and goes on waiting when there is none.
    fn look_elsewhere(&mut self, link: Option<u32>, agent: &Agent, around: &mut Around) {
        if self.search.is_some() {
            return;
        }
        if let Some(link) = link {
            self.banned.insert(link, u64::MAX);
        }
        self.replan = true;
        self.verdict = None;
        let state = self.state;
        self.look(agent, around);
        self.state = state;
        if let Some(link) = link {
            self.banned.remove(&link);
        }
    }

    /// Walks the leg it is on, or starts the way across it has come to.
    fn follow(&mut self, agent: &Agent, around: &mut Around, here: Node, say: &mut Vec<Say>) {
        let cell = around.ground.cell();
        loop {
            let Some(route) = &self.route else { return };
            match route.legs.get(self.leg) {
                None => {
                    // The last of it is shorter than the ground is cut.
                    let close = |goal: &Goal| match *goal {
                        Goal::Near {
                            at,
                            low,
                            high,
                            reach,
                        } => Goal::Near {
                            at,
                            low,
                            high,
                            reach: reach + cell * 1.5,
                        },
                        deck => deck,
                    };
                    if within(&close(&agent.goal), agent.feet, around.ground.body.height) {
                        self.finish(agent, around, here);
                        if self.step != Step::Hold {
                            self.state = Progress::Walking;
                            return;
                        }
                    }
                    // The goal has moved off since.
                    self.route = None;
                    self.replan = true;
                    self.state = Progress::Planning;
                    return;
                }
                Some(Leg::Link(id, end)) => {
                    let (id, end) = (*id, *end);
                    let next = route.legs.get(self.leg + 1).cloned();
                    self.set_out(agent, around, id, end, next);
                    if self.across.is_some() {
                        self.cross(agent, around, say);
                    } else if self.riding.is_some() {
                        self.board(agent, around);
                    }
                    return;
                }
                Some(Leg::Walk(ways)) => {
                    let Some(way) = ways.get(self.way).copied() else {
                        self.leg += 1;
                        self.way = 0;
                        self.nearest = f32::INFINITY;
                        continue;
                    };
                    let at = Vec3::from(way.at);
                    // It may have walked on since the search set out.
                    if std::mem::take(&mut self.fresh)
                        && !way.drop
                        && !self.clear(around, here, at, false)
                    {
                        self.route = None;
                        self.replan = true;
                        self.state = Progress::Planning;
                        return;
                    }
                    let last = self.way + 1 == ways.len() && self.leg + 1 == route.legs.len();
                    let near = flat(agent.feet, at) < if last { 0.03 } else { cell * 0.4 }
                        && (at.y - agent.feet.y).abs()
                            <= around.ground.body.step + 0.1 * around.ground.body.height;
                    if near {
                        self.way += 1;
                        self.nearest = f32::INFINITY;
                        self.stuck = 0;
                        continue;
                    }
                    let to = self.round(agent, around, here).unwrap_or(at);
                    self.walk(agent, around, here, to, way.drop);
                    return;
                }
            }
        }
    }

    fn walk(&mut self, agent: &Agent, around: &mut Around, here: Node, to: Vec3, drop: bool) {
        self.state = Progress::Walking;
        let velocity = self.towards(agent, to, around.rate);
        let next = agent.feet + velocity / around.rate;
        // Never into something on the move, or where one is about to be.
        let body = around.ground.body;
        let busy = |at: Vec3| {
            around
                .solids
                .moving
                .iter()
                .any(|zone| wide(zone, &body).holds(at.to_array()))
        };
        let ahead = agent.feet + velocity.normalize_or_zero() * body.radius;
        if !busy(agent.feet) && (busy(next) || busy(ahead)) {
            self.state = Progress::Waiting;
            return;
        }
        if self.replan || self.search.is_some() {
            // The way may be out of date: only as far as it still holds.
            let far = agent.feet + (to - agent.feet).clamp_length_max(body.radius * 3.0);
            if !drop && !self.clear(around, here, far, false) {
                self.state = Progress::Planning;
                return;
            }
        }
        let mut step = velocity;
        if agent.separation > 0.0 {
            let apart = self.apart(agent, around.others, velocity);
            if apart != velocity
                && self.clear(around, here, agent.feet + apart / around.rate, false)
            {
                step = apart;
            }
        }
        self.step = Step::Walk(step);
        if !self.nearer(flat(agent.feet, to), agent, around.rate) {
            self.tries += 1;
            self.aside(agent, around, here, to);
            self.replan = true;
        }
    }

    /// Notes how near it has come to what it walks at. `false` once it has
    /// come no nearer for half a second, and it counts anew.
    fn nearer(&mut self, far: f32, agent: &Agent, rate: f32) -> bool {
        if far < self.nearest - agent.speed / rate * 0.1 {
            self.nearest = far;
            self.stuck = self.stuck.saturating_sub(1);
        } else {
            self.stuck += 1;
        }
        let near = self.stuck as f32 <= rate * 0.5;
        if !near {
            self.stuck = 0;
            self.nearest = f32::INFINITY;
        }
        near
    }

    /// The step round someone it is taking, while it lasts.
    fn round(&mut self, agent: &Agent, around: &mut Around, here: Node) -> Option<Vec3> {
        let (at, until) = self.round?;
        if around.tick >= until
            || flat(agent.feet, at) < around.ground.cell() * 0.5
            || !self.clear(around, here, at, false)
        {
            self.round = None;
            self.nearest = f32::INFINITY;
            return None;
        }
        Some(at)
    }

    /// Someone, or something no map shows, is in the way: a pace to one side,
    /// then the other.
    fn aside(&mut self, agent: &Agent, around: &mut Around, here: Node, to: Vec3) {
        let ahead = (to - agent.feet).with_y(0.0).normalize_or_zero();
        let side = Vec3::new(-ahead.z, 0.0, ahead.x);
        let wide = around.ground.body.radius * 2.4;
        let hash = agent
            .id
            .bytes()
            .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
        let first = if hash.wrapping_add(self.tries).is_multiple_of(2) {
            1.0
        } else {
            -1.0
        };
        for (over, on) in [(first, 0.6), (-first, 0.6), (first, -0.6), (-first, -0.6)] {
            let at = agent.feet + side * wide * over + ahead * wide * on;
            if self.clear(around, here, at, false) {
                self.round = Some((at, around.tick + around.rate as u64));
                return;
            }
        }
    }

    /// `velocity` leaning away from the Brains around it.
    fn apart(&self, agent: &Agent, others: &[Other], velocity: Vec3) -> Vec3 {
        let radius = agent.separation;
        let most = velocity.length();
        let from = others.partition_point(|o| o.feet.x <= agent.feet.x - radius);
        let mut away = Vec3::ZERO;
        for other in others[from..]
            .iter()
            .take_while(|o| o.feet.x < agent.feet.x + radius)
        {
            if !other.brain
                || other.id == agent.id
                || flat(other.feet, agent.target) < radius * 0.5
                || (other.feet.y - agent.feet.y).abs() > 2.0
            {
                continue;
            }
            let offset = (agent.feet - other.feet).with_y(0.0);
            let distance = offset.length();
            if distance > 1e-4 && distance < radius {
                away += offset / distance * (1.0 - distance / radius);
            }
        }
        (velocity + away * most).clamp_length_max(most)
    }

    /// Comes to a way across and takes it on.
    fn set_out(
        &mut self,
        agent: &Agent,
        around: &mut Around,
        id: u32,
        end: End,
        next: Option<Leg>,
    ) {
        self.search = None;
        match around.network.tie(id).cloned() {
            Some(Tie::Cross { id: crossing, .. }) => {
                let (Some(now), End::Floor(to)) = (around.network.crossings.get(&crossing), end)
                else {
                    self.give_up(id, around);
                    return;
                };
                self.across = Some(Across {
                    link: id,
                    kind: now.spec.kind,
                    to: Vec3::from(to),
                    out: None,
                    since: around.tick,
                    limit: ((now.spec.seconds * 3.0 + 3.0) * around.rate) as u64,
                    flown: false,
                    crossing,
                });
            }
            Some(Tie::Board { deck, stop }) => {
                let Some(Leg::Link(off, _)) = next else {
                    self.give_up(id, around);
                    return;
                };
                let Some(Tie::Alight { stop: to, .. }) = around.network.tie(off) else {
                    self.give_up(id, around);
                    return;
                };
                self.riding = Some(Riding::new(deck, Some(stop), to.clone(), around.tick));
            }
            Some(Tie::Alight { deck, stop }) if agent.deck.as_deref() == Some(&deck) => {
                self.riding = Some(Riding::new(deck, None, stop, around.tick));
            }
            _ => self.give_up(id, around),
        }
    }

    /// Leaves a link alone for a while and looks for another way.
    fn give_up(&mut self, link: u32, around: &Around) {
        self.banned
            .insert(link, around.tick + (around.rate * 10.0) as u64);
        self.route = None;
        self.replan = true;
        self.state = Progress::Planning;
    }

    /// Goes across the crossing it is at. `false` once that is over.
    fn cross(&mut self, agent: &Agent, around: &mut Around, say: &mut Vec<Say>) -> bool {
        let Some(across) = &mut self.across else {
            return false;
        };
        let link = across.link;
        let now = around.network.crossings.get(&across.crossing);
        let Some(now) = now else {
            self.across = None;
            self.give_up(link, around);
            return false;
        };
        let body = around.ground.body;
        let height = body.step + 0.1 * body.height;
        let there = |feet: Vec3| {
            flat(feet, across.to) <= (body.radius * 2.0).max(0.6)
                && (feet.y - across.to.y).abs() <= height
        };
        let Some(out) = across.out else {
            let turns = around.turns.entry(across.crossing.clone()).or_default();
            let free = across.kind != CrossingKind::Teleport
                || !around.others.iter().any(|o| {
                    o.id != agent.id
                        && flat(o.feet, across.to) < o.radius + body.radius
                        && (o.feet.y - across.to.y).abs() < body.height
                });
            let before = turns.ask(agent.id, now.spec.at_once, now.spec.closed || !free);
            if before > 0 {
                self.state = Progress::Waiting;
                if now.spec.closed {
                    self.across = None;
                    self.give_up(link, around);
                    return false;
                }
                if out_of_patience(across.since, agent, around) {
                    across.since = around.tick;
                    self.look_elsewhere(Some(link), agent, around);
                }
                return true;
            }
            across.out = Some(around.tick);
            self.state = Progress::Crossing;
            let ahead = (across.to - agent.feet).with_y(0.0).normalize_or_zero() * agent.speed;
            self.step = match across.kind {
                CrossingKind::Drop => Step::Walk(ahead),
                CrossingKind::Jump => Step::Jump(ahead),
                CrossingKind::Teleport => Step::Place(across.to + agent.origin),
                CrossingKind::Action => {
                    if !now.spec.message.is_empty() {
                        say.push(Say {
                            actor: across.crossing.clone(),
                            message: now.spec.message.clone(),
                        });
                    }
                    Step::Leave
                }
            };
            return true;
        };
        self.state = Progress::Crossing;
        across.flown |= !agent.grounded;
        let over = around.tick.saturating_sub(out);
        let landed = match across.kind {
            CrossingKind::Drop | CrossingKind::Jump => agent.grounded && there(agent.feet),
            CrossingKind::Teleport => over >= 1 && there(agent.feet),
            CrossingKind::Action => around.finished.contains(agent.id),
        };
        // Down short of the far end, or not there in good time: it didn't
        // work, and saying otherwise would send it on from the wrong place.
        let short = match across.kind {
            CrossingKind::Drop | CrossingKind::Jump => {
                across.flown
                    && agent.grounded
                    && !there(agent.feet)
                    && over > 5
                    && (agent.feet.y - across.to.y).abs() > height
            }
            CrossingKind::Teleport => over > 5,
            CrossingKind::Action => landed && !there(agent.feet),
        };
        if landed && !short {
            self.across = None;
            self.leg += 1;
            self.way = 0;
            self.nearest = f32::INFINITY;
            return false;
        }
        if short || over > across.limit {
            self.across = None;
            self.give_up(link, around);
            return false;
        }
        self.step = match across.kind {
            CrossingKind::Drop | CrossingKind::Jump => {
                let to = across.to;
                Step::Walk(self.towards(agent, to, around.rate))
            }
            CrossingKind::Teleport => Step::Hold,
            CrossingKind::Action => Step::Leave,
        };
        true
    }

    /// Waits for, gets on, rides and gets off a deck. `false` once it is off.
    fn board(&mut self, agent: &Agent, around: &mut Around) -> bool {
        let Some(mut riding) = self.riding.take() else {
            return false;
        };
        let ride = around
            .boards
            .get(&riding.deck)
            .and_then(|board| board.ride(agent.id));
        let usable = around.network.decks.contains_key(&riding.deck)
            && around.network.stops.contains_key(&riding.to);
        if !usable {
            self.route = None;
            self.replan = true;
            return false;
        }
        match ride {
            // Put on the board next tick.
            None => {
                self.state = if agent.deck.is_some() {
                    Progress::Riding
                } else {
                    Progress::Waiting
                };
            }
            Some(Ride::Waiting(line)) => {
                self.state = Progress::Waiting;
                riding.part = None;
                let from = riding.from.clone().unwrap_or_default();
                let shut = around.network.stops.get(&from).is_none_or(|s| s.closed);
                if shut {
                    self.route = None;
                    self.replan = true;
                    return false;
                }
                if self.replan {
                    // It has been sent somewhere else.
                    self.look_elsewhere(None, agent, around);
                } else if out_of_patience(riding.since, agent, around) {
                    riding.since = around.tick;
                    let tie = Tie::Board {
                        deck: riding.deck.clone(),
                        stop: from.clone(),
                    };
                    let link = around.network.known(&tie);
                    self.look_elsewhere(link, agent, around);
                }
                if riding.aside.as_ref().is_none_or(|(n, _)| *n != line) {
                    riding.aside = Some((line, wait_at(&riding.deck, &from, line, around)));
                }
                if let Some((_, Some(at))) = riding.aside
                    && flat(agent.feet, at) > 0.05
                    && let Located::At(here) = around
                        .ground
                        .locate(agent.feet.to_array(), &mut around.survey)
                {
                    let next = self.towards(agent, at, around.rate);
                    if self.clear(around, here, agent.feet + next / around.rate, false) {
                        self.step = Step::Walk(next);
                    }
                }
            }
            Some(part @ (Ride::Boarding | Ride::Leaving)) => {
                self.state = if part == Ride::Boarding {
                    Progress::Boarding
                } else {
                    Progress::Leaving
                };
                if riding.part != Some(part) {
                    let ways = riding.plan(part, agent, around);
                    match ways {
                        Some(ways) => {
                            (riding.ways, riding.way) = (ways, 0);
                            riding.part = Some(part);
                            (self.stuck, self.nearest) = (0, f32::INFINITY);
                        }
                        None if part == Ride::Boarding => {
                            if let Some(board) = around.boards.get_mut(&riding.deck) {
                                board.refuse(agent.id);
                            }
                        }
                        None => {}
                    }
                }
                while let Some(way) = riding.ways.get(riding.way) {
                    let last = riding.way + 1 == riding.ways.len();
                    let near = if last {
                        0.03
                    } else {
                        around.ground.cell() * 0.4
                    };
                    let far = flat(agent.feet, Vec3::from(way.at));
                    if far >= near {
                        self.step = Step::Walk(self.towards(agent, way.at.into(), around.rate));
                        // Something is in the way: it looks again.
                        if !self.nearer(far, agent, around.rate) {
                            riding.part = None;
                        }
                        break;
                    }
                    riding.way += 1;
                    self.nearest = f32::INFINITY;
                }
            }
            Some(Ride::Aboard) => {
                self.state = Progress::Riding;
                riding.part = None;
                riding.aside = None;
                if self.replan {
                    self.look_elsewhere(None, agent, around);
                }
                // The deck carries it; this only undoes being nudged about.
                if let Some(seat) = riding.seat
                    && let Some(pose) = around.poses.get(&riding.deck)
                    && agent.deck.is_some()
                {
                    let at = pose.rotation * seat + pose.translation;
                    if flat(at, agent.feet) > 0.15 {
                        self.step = Step::Walk(self.towards(agent, at, around.rate) * 0.5);
                    }
                }
            }
            Some(Ride::Off) => {
                // On from the landing, past the leg it got on with too.
                let legs = self.route.as_ref().map_or(0, |r| r.legs.len());
                while self.leg < legs {
                    let link = matches!(
                        self.route.as_ref().and_then(|r| r.legs.get(self.leg)),
                        Some(Leg::Link(id, _)) if matches!(
                            around.network.tie(*id),
                            Some(Tie::Board { deck, .. } | Tie::Alight { deck, .. }) if *deck == riding.deck
                        )
                    );
                    if !link {
                        break;
                    }
                    self.leg += 1;
                }
                self.way = 0;
                self.checked = 0;
                self.nearest = f32::INFINITY;
                return false;
            }
        }
        self.riding = Some(riding);
        true
    }
}

/// Where the body of anyone near leaves no room for this one.
fn people<'a>(agent: &Agent<'a>, around: &'a Around) -> impl Iterator<Item = Zone> + 'a {
    let (own, feet, body) = (agent.id, agent.feet, around.ground.body);
    let near = move |o: &&Other| o.id != own && flat(o.feet, feet) < 12.0;
    around.others.iter().filter(near).map(move |o| {
        let room = (o.radius + body.radius) * 0.95;
        Zone {
            lo: [o.feet.x - room, o.feet.y - body.height, o.feet.z - room],
            hi: [o.feet.x + room, o.feet.y + body.height, o.feet.z + room],
        }
    })
}

fn out_of_patience(since: u64, agent: &Agent, around: &Around) -> bool {
    let waited = around.tick.saturating_sub(since) as f32 / around.rate;
    waited > agent.spec.patience
}

/// The box a boarding, a landing or a dock is looked for in.
fn beside(deck: &super::solids::DeckBox, stop: Vec3, height: f32) -> Option<Zone> {
    let off = (deck.lo - stop).max(stop - deck.hi).max(Vec3::ZERO);
    let gap = off.x.hypot(off.z);
    if gap > BESIDE {
        return None;
    }
    let room = gap + 3.0;
    Some(Zone {
        lo: [stop.x - room, stop.y - height - 1.0, stop.z - room],
        hi: [stop.x + room, stop.y + height + 1.0, stop.z + room],
    })
}

/// Runs a search that a small box holds to its end.
fn at_once(search: &mut Search, around: &mut Around) -> Option<Vec<Way>> {
    for _ in 0..64 {
        match search.advance(around.ground, &mut around.survey, 4000) {
            Outcome::Looking => {}
            Outcome::Found(route) => {
                return route.legs.into_iter().next().and_then(|leg| match leg {
                    Leg::Walk(ways) => Some(ways),
                    Leg::Link(..) => None,
                });
            }
            _ => return None,
        }
    }
    None
}

/// Whether the deck, at rest, can be walked onto from `stop`.
pub(crate) fn docked(deck: &str, stop: &str, around: &mut Around) -> bool {
    let resting = around
        .network
        .decks
        .get(deck)
        .and_then(|d| d.shape)
        .is_some_and(|shape| shape.resting);
    if !resting {
        return false;
    }
    let key = (deck.to_string(), stop.to_string());
    let (body, revision) = (around.ground.body, around.ground.revision());
    if let Some((for_body, at, there)) = around.network.docks.get(&key)
        && *for_body == body
        && *at == revision
    {
        return *there;
    }
    let there = reaches(deck, stop, around);
    around.network.docks.insert(key, (body, revision, there));
    there
}

fn reaches(deck: &str, stop: &str, around: &mut Around) -> bool {
    let body = around.ground.body;
    let Some(now) = around.network.decks.get(deck) else {
        return false;
    };
    let (number, Some(shape)) = (now.number, now.shape) else {
        return false;
    };
    let Some(landing) = around.network.landing(stop, &body).map(Vec3::from) else {
        return false;
    };
    let level = body.step + body.drop + 0.5;
    if landing.y + level < shape.lo.y || landing.y - 3.0 - level > shape.hi.y {
        return false;
    }
    let Some(zone) = beside(&shape, landing, body.height) else {
        return false;
    };
    let Located::At(from) = around
        .ground
        .stand(landing.to_array(), 3.0, &mut around.survey)
    else {
        return false;
    };
    let Some(spot) = around.ground.spot(from).copied() else {
        return false;
    };
    let feet = around.ground.place(from.column, &spot);
    let rules = Rules {
        speed: 1.0,
        aboard: Some(number),
        within: Some(zone),
        ..Rules::default()
    };
    at_once(
        &mut Search::new(Start::Feet(feet), Goal::Deck(number), rules),
        around,
    )
    .is_some()
}

/// Where the `line`th to wait at a stop stands: to the side of the way on and
/// off, so whoever gets off has it to themselves.
fn wait_at(deck: &str, stop: &str, line: usize, around: &mut Around) -> Option<Vec3> {
    let body = around.ground.body;
    let landing = Vec3::from(around.network.landing(stop, &body)?);
    let shape = around.network.decks.get(deck)?.shape?;
    let near = landing.clamp(shape.lo, shape.hi);
    let out = (landing - near)
        .with_y(0.0)
        .try_normalize()
        .unwrap_or(Vec3::X);
    let side = Vec3::new(-out.z, 0.0, out.x);
    let Located::At(from) = around
        .ground
        .stand(landing.to_array(), 3.0, &mut around.survey)
    else {
        return None;
    };
    let rules = around.network.rules(
        &PathfinderSpec::default(),
        &body,
        1.0,
        super::network::Able::default(),
        |_| true,
    );
    let pace = body.radius * 2.6;
    let mut left = line;
    for ring in 0..6 {
        for along in 1..=2 {
            for over in [1.0, -1.0] {
                let at = landing + side * over * pace * along as f32 + out * pace * ring as f32;
                let inside = rules
                    .shut
                    .iter()
                    .any(|zone| zone.holds([at.x, landing.y.clamp(zone.lo[1], zone.hi[1]), at.z]));
                let node = (!inside)
                    .then(|| {
                        around.ground.line(
                            from,
                            at.to_array(),
                            false,
                            &mut around.survey,
                            |_, spot| spot.owner == 0,
                        )
                    })
                    .flatten();
                let Some(node) = node else { continue };
                if left == 0 {
                    let spot = *around.ground.spot(node)?;
                    return Some(around.ground.place(node.column, &spot).into());
                }
                left -= 1;
            }
        }
    }
    None
}

impl Riding {
    fn new(deck: String, from: Option<String>, to: String, tick: u64) -> Self {
        Self {
            deck,
            from,
            to,
            seat: None,
            ways: Vec::new(),
            way: 0,
            part: None,
            aside: None,
            since: tick,
        }
    }

    /// The walk on or off, worked out while the deck is there.
    fn plan(&mut self, part: Ride, agent: &Agent, around: &mut Around) -> Option<Vec<Way>> {
        let body = around.ground.body;
        let deck = around.network.decks.get(&self.deck)?;
        let (number, shape) = (deck.number, deck.shape?);
        let stop = if part == Ride::Boarding {
            self.from.as_deref()?
        } else {
            &self.to
        };
        let landing = Vec3::from(around.network.landing(stop, &body)?);
        let mut zone = beside(&shape, landing, body.height)?;
        for a in [0, 2] {
            // Its own feet and the whole deck are part of it.
            zone.lo[a] = zone.lo[a].min(agent.feet[a] - 1.0).min(shape.lo[a] - 0.5);
            zone.hi[a] = zone.hi[a].max(agent.feet[a] + 1.0).max(shape.hi[a] + 0.5);
        }
        let pose = *around.poses.get(&self.deck)?;
        let own = agent.id;
        let given = around.seats.entry(self.deck.clone()).or_default();
        let given: Vec<[f32; 3]> = given
            .iter()
            .filter(|(id, _)| *id != own)
            .map(|(_, seat)| (pose.rotation * *seat + pose.translation).to_array())
            .collect();
        let taken: Vec<[f32; 3]> = around
            .others
            .iter()
            .filter(|o| {
                o.id != own
                    && (shape.lo.x..=shape.hi.x).contains(&o.feet.x)
                    && (shape.lo.z..=shape.hi.z).contains(&o.feet.z)
                    && (o.feet.y - agent.feet.y).abs() < body.height
            })
            .map(|o| o.feet.to_array())
            .chain(given)
            .collect();
        let goal = if part == Ride::Boarding {
            Goal::Deck(number)
        } else {
            let Located::At(node) =
                around
                    .ground
                    .stand(landing.to_array(), 3.0, &mut around.survey)
            else {
                return None;
            };
            let spot = *around.ground.spot(node)?;
            let at = Vec3::from(around.ground.place(node.column, &spot));
            // Beside the landing when someone stands on it.
            let free = |at: Vec3| {
                !around.others.iter().any(|o| {
                    o.id != own
                        && flat(o.feet, at) < o.radius + body.radius
                        && (o.feet.y - at.y).abs() < body.height
                })
            };
            let at = if free(at) {
                at
            } else {
                (0..8)
                    .find_map(|line| wait_at(&self.deck, stop, line, around).filter(|at| free(*at)))
                    .unwrap_or(at)
            };
            let [x, y, z] = at.to_array();
            Goal::Near {
                at: [x, z],
                low: y,
                high: y,
                reach: around.ground.cell(),
            }
        };
        let rules = Rules {
            speed: agent.speed.max(0.05),
            aboard: Some(number),
            within: Some(zone),
            apart: body.radius * 2.2,
            taken,
            ..Rules::default()
        };
        // Round whoever stands in between, if there is a way round.
        let round = Rules {
            shut: people(agent, around).collect(),
            ..rules.clone()
        };
        let start = Start::Feet(agent.feet.to_array());
        let ways = at_once(&mut Search::new(start, goal, round), around)
            .or_else(|| at_once(&mut Search::new(start, goal, rules), around))?;
        if part == Ride::Boarding {
            let at = Vec3::from(ways.last()?.at);
            let seat = pose.rotation.inverse() * (at - pose.translation);
            self.seat = Some(seat);
            if let Some(seats) = around.seats.get_mut(&self.deck) {
                seats.insert(own.to_string(), seat);
            }
        }
        Some(ways)
    }
}
