//! The cheapest way over the ground and the links across it, looked for a
//! little at a time.
//!
//! An answer says what it rests on. Ground that isn't loaded is never taken
//! for a wall: a search that ran out of loaded ground before it found the
//! goal answers [`Outcome::Unknown`], and only one that saw every way out
//! answers [`Outcome::NoWay`].

use super::ground::{
    Body, Ground, Located, Move, Node, QuickMap, QuickSet, Spot, Survey, TileKey, tile,
};
use super::{NavArea, applies};
use std::cmp::Ordering;
use std::collections::{BTreeSet, BinaryHeap};
use std::sync::Arc;

/// Places one search looks at before it answers [`Outcome::TooFar`].
pub const MOST_PLACES: usize = 400_000;
/// Seconds a step off a ledge costs besides its length.
pub(super) const LEDGE: f32 = 0.3;

/// One end of a link.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum End {
    /// On the ground, feet here.
    Floor([f32; 3]),
    /// Aboard a moving deck, by its owner number.
    Deck(u16),
}

/// A way from one place to another that isn't walked: which one it is, never
/// guessed again from where it ends.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// What the caller knows it by.
    pub id: u32,
    pub from: End,
    pub to: End,
    /// Seconds it takes.
    pub cost: f32,
}

/// What a search looks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Goal {
    /// Standing within `reach` across the ground of a place, with less than
    /// a storey between the body and what reaches from `low` to `high`.
    Near {
        at: [f32; 2],
        low: f32,
        high: f32,
        reach: f32,
    },
    /// Anywhere to stand on a deck, clear of its edge and of `taken`.
    Deck(u16),
}

/// A place nobody may walk, such as under a lift: corners of the XZ plane and
/// the heights between.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zone {
    pub lo: [f32; 3],
    pub hi: [f32; 3],
}

impl Zone {
    pub fn holds(&self, at: [f32; 3]) -> bool {
        (0..3).all(|a| (self.lo[a]..=self.hi[a]).contains(&at[a]))
    }
}

/// Everything a search is held to besides the ground itself. Fixed when it
/// starts, so one answer never mixes two versions of the rules.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rules {
    /// Metres a second.
    pub speed: f32,
    pub areas: Vec<NavArea>,
    pub layer: u32,
    pub links: Vec<Link>,
    pub shut: Vec<Zone>,
    /// Places something is moving through now, so whether they can be walked
    /// isn't known.
    pub busy: Vec<Zone>,
    /// Decks, by owner number: ground only for whoever is boarding.
    pub decks: Vec<u16>,
    /// The one deck this walker may stand on now.
    pub aboard: Option<u16>,
    /// Places on it that are taken, and how far apart riders stand.
    pub taken: Vec<[f32; 3]>,
    pub apart: f32,
    /// How far under a link's end its floor may be, for ends that were placed
    /// by hand.
    pub below: f32,
    /// Nowhere outside this is looked at.
    pub within: Option<Zone>,
    /// Nor outside these tiles.
    pub only: Option<Arc<QuickSet<TileKey>>>,
    /// Places it looks at before it gives up. 0 is [`MOST_PLACES`].
    pub most: usize,
}

impl Rules {
    /// Whether this walker may be on `spot`, which is at `at`.
    fn allows(&self, spot: &Spot) -> bool {
        spot.owner == 0 || self.aboard == Some(spot.owner) || !self.decks.contains(&spot.owner)
    }

    /// What a metre costs there against one on plain ground. Where areas
    /// overlap the dearest counts.
    pub(super) fn factor(&self, at: [f32; 3]) -> f32 {
        self.areas
            .iter()
            .filter(|a| {
                applies(a.layers, self.layer)
                    && a.cost.is_finite()
                    && a.cost >= 0.0
                    && (at[0] - a.center[0]).abs() <= a.size[0].abs() * 0.5
                    && (at[2] - a.center[1]).abs() <= a.size[1].abs() * 0.5
            })
            .map(|a| a.cost)
            .reduce(f32::max)
            .unwrap_or(1.0)
    }

    /// The least a metre can cost anywhere.
    pub(super) fn least(&self) -> f32 {
        self.areas
            .iter()
            .filter(|a| applies(a.layers, self.layer) && a.cost.is_finite() && a.cost >= 0.0)
            .map(|a| a.cost)
            .fold(1.0, f32::min)
    }
}

/// Where on the way a search stands: on a floor, or aboard a deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Place {
    Floor(Node),
    Deck(u16),
}

/// How a place was reached.
#[derive(Debug, Clone, Copy, PartialEq)]
enum By {
    Start,
    Move(Move),
    Link(u32),
}

#[derive(Debug, Clone, Copy)]
struct Reached {
    cost: f32,
    from: Place,
    by: By,
    done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Open {
    /// The least the whole way through here can cost.
    whole: f32,
    cost: f32,
    place: Place,
}

impl Eq for Open {}
impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        // A heap gives its greatest: the cheapest, then the furthest along,
        // then the lowest place, so ties go the same way every time.
        other
            .whole
            .total_cmp(&self.whole)
            .then(self.cost.total_cmp(&other.cost))
            .then(other.place.cmp(&self.place))
    }
}
impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A place to walk to in a straight line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Way {
    pub at: [f32; 3],
    /// Getting here goes off a ledge.
    pub drop: bool,
}

/// One part of a route.
#[derive(Debug, Clone, PartialEq)]
pub enum Leg {
    Walk(Vec<Way>),
    /// The link by its id, and where it lets off.
    Link(u32, End),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub legs: Vec<Leg>,
    /// Seconds it should take.
    pub cost: f32,
    /// No way is quicker than this, whatever the ground not loaded yet holds.
    /// Equal to `cost`, there is no better one.
    pub least: f32,
    /// The tiles walked over and those beside them, which it rests on.
    pub over: BTreeSet<TileKey>,
    /// The ground's revision when it was found.
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// More to look at.
    Looking,
    Found(Route),
    /// Every way out was seen and none leads there.
    NoWay,
    /// None is known, and ground that isn't loaded may hold one.
    Unknown,
    /// It gave up after [`MOST_PLACES`].
    TooFar,
    /// It doesn't stand on anything.
    OffGround,
}

/// Where a search sets out from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Start {
    Feet([f32; 3]),
    Deck(u16),
}

/// A search under way.
pub struct Search {
    start: Start,
    goal: Goal,
    rules: Rules,
    begun: bool,
    open: BinaryHeap<Open>,
    reached: QuickMap<Place, Reached>,
    /// Links by the tile they start in, until that tile is walked into.
    by_tile: QuickMap<TileKey, Vec<usize>>,
    /// Which of the shut and busy zones reach into each tile.
    zones: QuickMap<TileKey, Vec<(bool, Zone)>>,
    /// Links by the floor they start at.
    by_node: QuickMap<Node, Vec<usize>>,
    met: BTreeSet<TileKey>,
    /// The least a way through ground not loaded could cost.
    loose: f32,
    unknown: bool,
    revision: u64,
    /// Places settled so far.
    pub places: usize,
    pace: f32,
    /// The least a way through a link costs from its exit on.
    beyond: f32,
    entries: Vec<[f32; 3]>,
}

fn flat(a: [f32; 3], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[2] - b[1])
}

/// The least a walk by columns and corners goes from `a` to within `reach` of
/// `b`.
fn stepped(a: [f32; 3], b: [f32; 2], reach: f32) -> f32 {
    let (x, z) = ((a[0] - b[0]).abs(), (a[2] - b[1]).abs());
    // Going so to somewhere `reach` off is at most this much longer than it
    // is straight.
    const MOST: f32 = 1.0824;
    (x.max(z) + (std::f32::consts::SQRT_2 - 1.0) * x.min(z) - reach * MOST).max(0.0)
}

impl Search {
    pub fn new(start: Start, goal: Goal, rules: Rules) -> Self {
        let speed = if rules.speed.is_finite() && rules.speed > 1e-3 {
            rules.speed
        } else {
            1e-3
        };
        let links = |l: &&Link| {
            let real = |end: &End| match end {
                End::Floor(at) => at.iter().all(|v| v.is_finite()),
                End::Deck(_) => true,
            };
            l.cost.is_finite() && l.cost >= 0.0 && real(&l.from) && real(&l.to)
        };
        let rules = Rules {
            links: rules.links.iter().filter(links).cloned().collect(),
            ..rules
        };
        let mut search = Self {
            start,
            goal,
            begun: false,
            open: BinaryHeap::new(),
            reached: QuickMap::default(),
            by_tile: QuickMap::default(),
            by_node: QuickMap::default(),
            zones: QuickMap::default(),
            met: BTreeSet::new(),
            loose: f32::INFINITY,
            unknown: false,
            revision: 0,
            places: 0,
            pace: rules.least() / speed,
            beyond: f32::INFINITY,
            entries: Vec::new(),
            rules,
        };
        search.reset(0);
        search
    }

    fn reset(&mut self, revision: u64) {
        self.begun = false;
        self.open.clear();
        self.reached.clear();
        self.by_tile.clear();
        self.by_node.clear();
        self.zones.clear();
        self.met.clear();
        self.loose = f32::INFINITY;
        self.unknown = false;
        self.revision = revision;
        self.places = 0;
        self.entries.clear();
        self.beyond = f32::INFINITY;
        for link in &self.rules.links {
            if let End::Floor(at) = link.from {
                self.entries.push(at);
            }
            // Whatever comes before it, a way out of a link ends with a walk
            // from its exit or another link's.
            if let (End::Floor(at), Goal::Near { at: to, reach, .. }) = (link.to, self.goal) {
                self.beyond = self.beyond.min(stepped(at, to, reach) * self.pace);
            } else if matches!(self.goal, Goal::Deck(_)) {
                self.beyond = 0.0;
            }
        }
    }

    /// The least the rest of the way from `at` can cost: straight there, or
    /// to some link and on from some exit.
    fn rest(&self, at: [f32; 3]) -> f32 {
        let Goal::Near { at: to, reach, .. } = self.goal else {
            return 0.0;
        };
        let direct = stepped(at, to, reach) * self.pace;
        if !self.beyond.is_finite() {
            return direct;
        }
        self.entries
            .iter()
            .map(|entry| stepped(at, [entry[0], entry[2]], 0.0) * self.pace + self.beyond)
            .fold(direct, f32::min)
    }

    fn done(&self, ground: &Ground, node: Node) -> bool {
        let Some(spot) = ground.spot(node) else {
            return false;
        };
        let at = ground.place(node.column, spot);
        match self.goal {
            Goal::Near {
                at: to,
                low,
                high,
                reach,
            } => {
                flat(at, to) <= reach
                    && (at[1] - high).max(low - (at[1] + ground.body.height))
                        <= crate::ai::approach::STOREY
            }
            Goal::Deck(deck) => {
                spot.owner == deck
                    && self
                        .rules
                        .taken
                        .iter()
                        .all(|t| flat(at, [t[0], t[2]]) >= self.rules.apart)
                    && inset(ground, node, deck)
            }
        }
    }

    fn relax(&mut self, place: Place, reached: Reached, rest: f32) {
        if self
            .reached
            .get(&place)
            .is_some_and(|was| was.cost <= reached.cost)
        {
            return;
        }
        self.reached.insert(place, reached);
        self.open.push(Open {
            whole: reached.cost + rest,
            cost: reached.cost,
            place,
        });
    }

    /// Whether a zone holds `at`: `true` for a shut one, `false` for a busy
    /// one.
    fn zone(&self, key: TileKey, at: [f32; 3]) -> Option<bool> {
        if let Some(within) = &self.rules.within
            && !within.holds(at)
        {
            return Some(true);
        }
        if self
            .rules
            .only
            .as_ref()
            .is_some_and(|only| !only.contains(&key))
        {
            return Some(true);
        }
        self.zones
            .get(&key)?
            .iter()
            .filter(|(_, zone)| zone.holds(at))
            .map(|(shut, _)| *shut)
            .max()
    }

    /// Sorts the zones by the tiles they reach into, so a place asks only
    /// those near it.
    fn sort_zones(&mut self, ground: &Ground) {
        let all = [(true, &self.rules.shut), (false, &self.rules.busy)];
        for (shut, zones) in all {
            for zone in zones {
                let key = |at: [f32; 3]| {
                    ground
                        .column_at(at[0], at[2])
                        .map(|v| v.div_euclid(super::ground::TILE))
                };
                let (lo, hi) = (key(zone.lo), key(zone.hi));
                // One over the whole world would be sorted for ever.
                for x in lo[0]..=hi[0].min(lo[0].saturating_add(255)) {
                    for z in lo[1]..=hi[1].min(lo[1].saturating_add(255)) {
                        self.zones.entry([x, z]).or_default().push((shut, *zone));
                    }
                }
            }
        }
    }

    /// The floor under a link's end.
    fn settle(&self, ground: &mut Ground, at: [f32; 3], survey: &mut impl Survey) -> Located {
        let usual = ground.body.step + 0.1 * ground.body.height;
        ground.stand(at, usual.max(self.rules.below), survey)
    }

    /// Where `end` is on the ground now.
    fn land(
        &mut self,
        ground: &mut Ground,
        end: End,
        cost: f32,
        survey: &mut impl Survey,
    ) -> Option<Place> {
        match end {
            End::Deck(deck) => Some(Place::Deck(deck)),
            End::Floor(at) => match self.settle(ground, at, survey) {
                Located::At(node) => {
                    self.met.insert(tile(node));
                    let spot = *ground.spot(node)?;
                    let at = ground.place(node.column, &spot);
                    match self.zone(tile(node), at) {
                        Some(true) => None,
                        Some(false) => {
                            self.unknown = true;
                            self.loose = self.loose.min(cost + self.rest(at));
                            None
                        }
                        None => self.rules.allows(&spot).then_some(Place::Floor(node)),
                    }
                }
                Located::Unknown => {
                    self.unknown = true;
                    self.loose = self.loose.min(cost + self.rest(at));
                    None
                }
                Located::Nowhere => None,
            },
        }
    }

    /// Looks at about `budget` more places.
    pub fn advance(
        &mut self,
        ground: &mut Ground,
        survey: &mut impl Survey,
        budget: usize,
    ) -> Outcome {
        // Ground it has crossed changed under it: none of it can be trusted.
        if self.begun && ground.unsettled(&self.met, self.revision) {
            self.reset(ground.revision());
        }
        let (mut spent, mut built) = (0usize, ground.work);
        if !self.begun {
            self.begun = true;
            self.revision = ground.revision();
            self.sort_zones(ground);
            for (i, link) in self.rules.links.iter().enumerate() {
                if let End::Floor([x, _, z]) = link.from {
                    self.by_tile
                        .entry(
                            ground
                                .column_at(x, z)
                                .map(|v| v.div_euclid(super::ground::TILE)),
                        )
                        .or_default()
                        .push(i);
                }
            }
            let place = match self.start {
                Start::Deck(deck) => Place::Deck(deck),
                Start::Feet(at) => match ground.locate(at, survey) {
                    Located::At(node) => Place::Floor(node),
                    Located::Unknown => return Outcome::Unknown,
                    Located::Nowhere => return Outcome::OffGround,
                },
            };
            let start = Reached {
                cost: 0.0,
                from: place,
                by: By::Start,
                done: false,
            };
            self.relax(place, start, 0.0);
        }
        let most = match self.rules.most {
            0 => MOST_PLACES,
            most => most,
        };
        let mut next: Vec<(Node, [f32; 3], Move, f32)> = Vec::new();
        let mut lost: Vec<[i32; 2]> = Vec::new();
        while let Some(open) = self.open.pop() {
            let Some(at) = self.reached.get_mut(&open.place) else {
                continue;
            };
            if at.done || open.cost > at.cost {
                continue;
            }
            at.done = true;
            self.places += 1;
            spent += 1;
            let cost = open.cost;
            match open.place {
                Place::Deck(deck) => {
                    for i in 0..self.rules.links.len() {
                        let link = self.rules.links[i].clone();
                        if link.from == End::Deck(deck) {
                            self.cross(ground, survey, &link, open.place, cost);
                        }
                    }
                }
                Place::Floor(node) => {
                    // Its tile may have been let go of since.
                    ground.load(tile(node), survey);
                    self.met.insert(tile(node));
                    if !self.by_tile.is_empty() {
                        self.meet(ground, survey, tile(node));
                    }
                    if self.done(ground, node) {
                        return Outcome::Found(self.route(ground, survey, open.place, cost));
                    }
                    for i in self.by_node.get(&node).cloned().unwrap_or_default() {
                        let link = self.rules.links[i].clone();
                        self.cross(ground, survey, &link, open.place, cost);
                    }
                    next.clear();
                    lost.clear();
                    let (rules, this) = (&self.rules, &*self);
                    let cell = ground.cell();
                    let mut busy = None;
                    ground.moves(
                        node,
                        survey,
                        |to, spot, how, long| {
                            let [x, z] = to.column.map(|v| (v as f32 + 0.5) * cell);
                            let at = [x, spot.y, z];
                            match this.zone(tile(to), at) {
                                Some(true) => {}
                                Some(false) => busy = Some(at),
                                None if rules.allows(&spot) => {
                                    next.push((to, at, how, long * rules.factor(at)));
                                }
                                None => {}
                            }
                        },
                        |column| lost.push(column),
                    );
                    if let Some(at) = busy {
                        self.unknown = true;
                        self.loose = self.loose.min(cost + self.rest(at));
                    }
                    let speed = self.rules.speed.max(1e-3);
                    for &(to, at, how, long) in &next {
                        self.met.insert(tile(to));
                        let extra = if how == Move::Drop { LEDGE } else { 0.0 };
                        let reached = Reached {
                            cost: cost + long / speed + extra,
                            from: open.place,
                            by: By::Move(how),
                            done: false,
                        };
                        let rest = self.rest(at);
                        self.relax(Place::Floor(to), reached, rest);
                    }
                    for column in &lost {
                        self.unknown = true;
                        let [x, z] = column.map(|v| (v as f32 + 0.5) * cell);
                        self.met
                            .insert(column.map(|v| v.div_euclid(super::ground::TILE)));
                        self.loose = self.loose.min(cost + self.rest([x, 0.0, z]));
                    }
                }
            }
            if self.places >= most {
                return Outcome::TooFar;
            }
            spent += ground.work - built;
            built = ground.work;
            if spent >= budget {
                return Outcome::Looking;
            }
        }
        if self.unknown {
            Outcome::Unknown
        } else {
            Outcome::NoWay
        }
    }

    /// Finds where the links that start in a tile really start.
    fn meet(&mut self, ground: &mut Ground, survey: &mut impl Survey, key: TileKey) {
        for i in self.by_tile.remove(&key).unwrap_or_default() {
            let End::Floor(at) = self.rules.links[i].from else {
                continue;
            };
            match self.settle(ground, at, survey) {
                Located::At(node) => {
                    self.by_node.entry(node).or_default().push(i);
                    // It may be a floor already walked over.
                    let place = Place::Floor(node);
                    if let Some(was) = self.reached.get(&place).copied().filter(|r| r.done) {
                        let link = self.rules.links[i].clone();
                        self.cross(ground, survey, &link, place, was.cost);
                    }
                }
                Located::Unknown => self.unknown = true,
                Located::Nowhere => {}
            }
        }
    }

    fn cross(
        &mut self,
        ground: &mut Ground,
        survey: &mut impl Survey,
        link: &Link,
        from: Place,
        cost: f32,
    ) {
        let cost = cost + link.cost;
        let Some(to) = self.land(ground, link.to, cost, survey) else {
            return;
        };
        let rest = match link.to {
            End::Floor(at) => self.rest(at),
            // Off it again somewhere, at no less than the walk from there.
            End::Deck(_) => match self.goal {
                Goal::Near { .. } if self.beyond.is_finite() => self.beyond,
                _ => 0.0,
            },
        };
        let reached = Reached {
            cost,
            from,
            by: By::Link(link.id),
            done: false,
        };
        self.relax(to, reached, rest);
    }

    /// The tiles this search has looked into, which its answer rests on.
    pub fn looked_at(&self) -> &BTreeSet<TileKey> {
        &self.met
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn route(
        &self,
        ground: &mut Ground,
        survey: &mut impl Survey,
        goal: Place,
        cost: f32,
    ) -> Route {
        let mut back = vec![(goal, By::Start)];
        let mut at = goal;
        loop {
            let reached = self.reached[&at];
            back.last_mut().expect("just put there").1 = reached.by;
            if reached.by == By::Start {
                break;
            }
            at = reached.from;
            back.push((at, By::Start));
        }
        back.reverse();
        let mut route = Route {
            legs: Vec::new(),
            cost,
            least: cost.min(self.loose),
            over: BTreeSet::new(),
            revision: self.revision,
        };
        let mut walk: Vec<(Node, bool)> = Vec::new();
        for (place, by) in back {
            if let By::Link(id) = by {
                if walk.len() > 1 {
                    route.legs.push(self.straighten(ground, survey, &walk));
                }
                walk.clear();
                let end = match place {
                    Place::Deck(deck) => End::Deck(deck),
                    Place::Floor(node) => End::Floor(
                        ground
                            .spot(node)
                            .copied()
                            .map_or([0.0; 3], |s| ground.place(node.column, &s)),
                    ),
                };
                route.legs.push(Leg::Link(id, end));
            }
            if let Place::Floor(node) = place {
                walk.push((node, by == By::Move(Move::Drop)));
                let [x, z] = tile(node);
                for dx in -1..=1 {
                    for dz in -1..=1 {
                        route.over.insert([x + dx, z + dz]);
                    }
                }
            }
        }
        if walk.len() > 1 || route.legs.is_empty() {
            route.legs.push(self.straighten(ground, survey, &walk));
        }
        // Only tiles it looked into can change the answer.
        route.over.retain(|k| self.met.contains(k));
        route
    }

    /// The same walk with the corners cut wherever a straight line has room
    /// and costs no more.
    fn straighten(
        &self,
        ground: &mut Ground,
        survey: &mut impl Survey,
        walk: &[(Node, bool)],
    ) -> Leg {
        let spot = |ground: &mut Ground, survey: &mut _, node: Node| {
            ground.load(tile(node), survey);
            ground
                .spot(node)
                .copied()
                .map(|s| ground.place(node.column, &s))
                .unwrap_or_default()
        };
        let mut ways = Vec::new();
        let mut i = 0;
        while i + 1 < walk.len() {
            let mut best = i + 1;
            if !walk[i + 1].1 {
                let here = spot(ground, survey, walk[i].0);
                let factor = self.rules.factor(here);
                // Twice as far while it works, then back in halves.
                let mut far = 2;
                let clear = |ground: &mut Ground, survey: &mut _, j: usize| {
                    if walk[i + 1..=j].iter().any(|(_, drop)| *drop) {
                        return false;
                    }
                    let to = spot(ground, survey, walk[j].0);
                    let cell = ground.cell();
                    ground.line(walk[i].0, to, true, survey, |node, s| {
                        let [x, z] = node.column.map(|v| (v as f32 + 0.5) * cell);
                        let at = [x, s.y, z];
                        self.rules.allows(s)
                            && self.zone(tile(node), at).is_none()
                            && self.rules.factor(at) <= factor
                    }) == Some(walk[j].0)
                };
                let mut wall = walk.len();
                while i + far < walk.len() && clear(ground, survey, i + far) {
                    best = i + far;
                    far *= 2;
                }
                if i + far < walk.len() {
                    wall = i + far;
                } else if best < walk.len() - 1 && clear(ground, survey, walk.len() - 1) {
                    best = walk.len() - 1;
                }
                while best + 1 < wall && best < walk.len() - 1 {
                    let middle = best + (wall - best) / 2;
                    if middle < walk.len() && clear(ground, survey, middle) {
                        best = middle;
                    } else {
                        wall = middle;
                    }
                }
            }
            ways.push(Way {
                at: spot(ground, survey, walk[best].0),
                drop: walk[best].1,
            });
            i = best;
        }
        if ways.is_empty()
            && let Some((node, _)) = walk.last()
        {
            ways.push(Way {
                at: spot(ground, survey, *node),
                drop: false,
            });
        }
        Leg::Walk(ways)
    }
}

/// Whether a body at `node` stands wholly on `deck`, so its edge isn't under
/// it when the deck leaves.
fn inset(ground: &Ground, node: Node, deck: u16) -> bool {
    let k = (ground.body.radius / ground.cell()).ceil() as i32;
    [[k, 0], [-k, 0], [0, k], [0, -k]].iter().all(|d| {
        ground
            .floors([node.column[0] + d[0], node.column[1] + d[1]])
            .iter()
            .any(|s| s.owner == deck)
    })
}

/// A body from the numbers of a capsule, or `None` when they make no sense.
pub fn body(radius: f32, height: f32, step: f32, slope: f32, drop: f32) -> Option<Body> {
    Body {
        radius,
        height: height.max(radius * 2.0),
        step,
        slope,
        drop,
    }
    .checked()
}
