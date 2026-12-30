//! Looks for a way across the regions of the ground instead of its columns,
//! so a town is a few hundred steps and not a few hundred thousand.
//!
//! What it finds is a line of regions to walk through, not the walk itself:
//! [`Search`](super::search::Search) works that out a stretch at a time. When
//! it finds none there is none.

use super::ground::{Ground, Located, QuickMap, Region, Survey, TileKey, tile};
use super::search::{End, Goal, LEDGE, Link, Rules, Start};
use std::cmp::Ordering;
use std::collections::{BTreeSet, BinaryHeap};

/// Regions one search looks at before it gives up.
const MOST_REGIONS: usize = 60_000;
/// What leaving one takes, in places a near search looks at.
const STEP_WORK: usize = 3;
/// How much more what is left counts than what is behind. Its ways are at
/// most this much longer than the best, and over a town under a hundredth,
/// for a fifth of the regions.
const EAGER: f32 = 1.2;

/// One more region on the way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stage {
    /// Where the way comes into it.
    pub at: [f32; 3],
    /// `None` aboard a deck.
    pub region: Option<Region>,
    /// The link it is come to by, and where that lets off.
    pub link: Option<(u32, End)>,
}

/// The line of regions a far way leads through. The last stage is the goal.
#[derive(Debug, Clone, PartialEq)]
pub struct FarRoute {
    pub stages: Vec<Stage>,
    /// Seconds it should take, near enough.
    pub cost: f32,
    /// The tiles it leads through, which it rests on.
    pub over: BTreeSet<TileKey>,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FarOutcome {
    Looking,
    Found(FarRoute),
    /// There is no way over the ground as it is.
    NoWay,
    /// None is known, and ground that isn't loaded may hold one.
    Unknown,
    TooFar,
    /// Where it stands is in no region, such as under a lift. A search over
    /// the ground itself can still lead out.
    Astray,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Spot {
    Region(Region),
    Deck(u16),
    Goal,
}

#[derive(Debug, Clone, Copy)]
struct Reached {
    cost: f32,
    at: [f32; 3],
    from: Spot,
    link: Option<u32>,
    done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Open {
    whole: f32,
    cost: f32,
    spot: Spot,
}

impl Eq for Open {}
impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .whole
            .total_cmp(&self.whole)
            .then(self.cost.total_cmp(&other.cost))
            .then(other.spot.cmp(&self.spot))
    }
}
impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub struct FarSearch {
    start: Start,
    feet: [f32; 3],
    goal: ([f32; 2], f32, f32, f32),
    rules: Rules,
    begun: bool,
    open: BinaryHeap<Open>,
    reached: QuickMap<Spot, Reached>,
    /// The nearest place to the goal in each region that has one.
    goals: QuickMap<Region, [f32; 3]>,
    by_tile: QuickMap<TileKey, Vec<usize>>,
    /// Where links start, and the least a way through one costs from its
    /// exit on.
    entries: Vec<[f32; 3]>,
    beyond: f32,
    met: BTreeSet<TileKey>,
    /// The ground's revision when it first came to each tile, whose regions
    /// have the numbers of that time.
    came: QuickMap<TileKey, u64>,
    /// It left out ground that changed under it.
    changed: bool,
    unknown: bool,
    revision: u64,
    pub regions: usize,
    /// All it has done so far, in places' worth.
    pub spent: usize,
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

impl FarSearch {
    /// `feet` is where it stands now, also when it starts from a deck. `None`
    /// for a goal that is a deck: those are looked for close up.
    pub fn new(start: Start, feet: [f32; 3], goal: Goal, rules: Rules) -> Option<Self> {
        let Goal::Near {
            at,
            low,
            high,
            reach,
        } = goal
        else {
            return None;
        };
        Some(Self {
            start,
            feet,
            goal: (at, low, high, reach),
            rules,
            entries: Vec::new(),
            beyond: f32::INFINITY,
            spent: 0,
            begun: false,
            open: BinaryHeap::new(),
            reached: QuickMap::default(),
            goals: QuickMap::default(),
            by_tile: QuickMap::default(),
            met: BTreeSet::new(),
            came: QuickMap::default(),
            changed: false,
            unknown: false,
            revision: 0,
            regions: 0,
        })
    }

    pub fn looked_at(&self) -> &BTreeSet<TileKey> {
        &self.met
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The least the rest of the way from `at` can cost: straight there, or
    /// to some link and on from some exit.
    fn rest(&self, spot: Spot, at: [f32; 3]) -> f32 {
        let pace = self.rules.least() / self.rules.speed.max(1e-3);
        let direct = self.direct(at) * pace;
        match spot {
            Spot::Goal => 0.0,
            Spot::Deck(_) => self.beyond.min(1e9) * pace,
            Spot::Region(_) => self
                .entries
                .iter()
                .map(|to| ((at[0] - to[0]).hypot(at[2] - to[2]) + self.beyond) * pace)
                .fold(direct, f32::min),
        }
    }

    fn direct(&self, at: [f32; 3]) -> f32 {
        let ([x, z], _, _, reach) = self.goal;
        ((at[0] - x).hypot(at[2] - z) - reach).max(0.0)
    }

    /// Notes that the answer rests on a tile. `false` when that has changed
    /// since it was first met, so its regions are not the ones known here.
    fn meet(&mut self, ground: &Ground, key: TileKey) -> bool {
        self.met.insert(key);
        let now = ground.touched(key);
        let same = *self.came.entry(key).or_insert(now) == now;
        self.changed |= !same;
        same
    }

    fn again(&mut self) {
        let goal = Goal::Near {
            at: self.goal.0,
            low: self.goal.1,
            high: self.goal.2,
            reach: self.goal.3,
        };
        let (regions, spent) = (self.regions, self.spent);
        let rules = std::mem::take(&mut self.rules);
        *self = Self::new(self.start, self.feet, goal, rules).expect("it was one before");
        (self.regions, self.spent) = (regions, spent);
    }

    fn relax(&mut self, spot: Spot, reached: Reached) {
        if self
            .reached
            .get(&spot)
            .is_some_and(|was| was.cost <= reached.cost)
        {
            return;
        }
        let rest = self.rest(spot, reached.at);
        self.reached.insert(spot, reached);
        self.open.push(Open {
            whole: reached.cost + rest * EAGER,
            cost: reached.cost,
            spot,
        });
    }

    fn walk(&self, from: [f32; 3], to: [f32; 3]) -> f32 {
        let middle = [0, 1, 2].map(|a| (from[a] + to[a]) * 0.5);
        apart(from, to) * self.rules.factor(middle) / self.rules.speed.max(1e-3)
    }

    fn settle(
        &self,
        ground: &mut Ground,
        at: [f32; 3],
        survey: &mut impl Survey,
    ) -> Result<Option<(Region, [f32; 3])>, ()> {
        let usual = ground.body.step + 0.1 * ground.body.height;
        match ground.stand(at, usual.max(self.rules.below), survey) {
            Located::At(node) => {
                let place = ground.spot(node).copied();
                let region = ground.region(node, survey);
                Ok(region.zip(place).map(|(region, spot)| {
                    let at = ground.place(node.column, &spot);
                    (region, at)
                }))
            }
            Located::Unknown => Err(()),
            Located::Nowhere => Ok(None),
        }
    }

    /// Looks at about as much as `budget` places' worth.
    pub fn advance(
        &mut self,
        ground: &mut Ground,
        survey: &mut impl Survey,
        budget: usize,
    ) -> FarOutcome {
        let before = (ground.work, self.regions);
        let outcome = self.search(ground, survey, budget);
        self.spent += self.cost(ground, before);
        outcome
    }

    fn cost(&self, ground: &Ground, (work, regions): (usize, usize)) -> usize {
        (self.regions - regions) * STEP_WORK + ground.work - work
    }

    fn search(
        &mut self,
        ground: &mut Ground,
        survey: &mut impl Survey,
        budget: usize,
    ) -> FarOutcome {
        let before = (ground.work, self.regions);
        if !self.begun {
            self.begun = true;
            self.revision = ground.revision();
            if let Some(early) = self.set_out(ground, survey) {
                return early;
            }
        }
        let mut exits = Vec::new();
        while let Some(open) = self.open.pop() {
            let Some(here) = self.reached.get_mut(&open.spot) else {
                continue;
            };
            if here.done || open.cost > here.cost {
                continue;
            }
            here.done = true;
            let here = *here;
            self.regions += 1;
            match open.spot {
                Spot::Goal => {
                    let route = self.route(open.cost, ground.revision());
                    if route.over.iter().all(|key| self.meet(ground, *key)) {
                        return FarOutcome::Found(route);
                    }
                    self.again();
                    return FarOutcome::Looking;
                }
                Spot::Deck(deck) => {
                    for i in 0..self.rules.links.len() {
                        if self.rules.links[i].from == End::Deck(deck) {
                            self.cross(ground, survey, i, open.spot, here);
                        }
                    }
                }
                // Where things keep changing it looks elsewhere first.
                Spot::Region(region) if !self.meet(ground, region.0) => {}
                Spot::Region(region) => {
                    if let Some(at) = self.goals.get(&region).copied() {
                        let cost = here.cost + self.walk(here.at, at);
                        self.relax(
                            Spot::Goal,
                            Reached {
                                cost,
                                at,
                                from: open.spot,
                                link: None,
                                done: false,
                            },
                        );
                    }
                    for i in self.by_tile.get(&region.0).cloned().unwrap_or_default() {
                        let End::Floor(at) = self.rules.links[i].from else {
                            continue;
                        };
                        match self.settle(ground, at, survey) {
                            Ok(Some((from, at))) if from == region => {
                                let cost = here.cost + self.walk(here.at, at);
                                self.cross(ground, survey, i, open.spot, Reached { cost, ..here });
                            }
                            Ok(_) => {}
                            Err(()) => self.unknown = true,
                        }
                    }
                    exits.clear();
                    self.unknown |= ground.exits(region, survey, &mut exits);
                    for exit in &exits {
                        if !self.meet(ground, exit.to.0) {
                            continue;
                        }
                        let ledge = if exit.drop { LEDGE } else { 0.0 };
                        let cost = here.cost + self.walk(here.at, exit.at) + ledge;
                        self.relax(
                            Spot::Region(exit.to),
                            Reached {
                                cost,
                                at: exit.at,
                                from: open.spot,
                                link: None,
                                done: false,
                            },
                        );
                    }
                }
            }
            if self.regions >= MOST_REGIONS {
                return FarOutcome::TooFar;
            }
            if self.cost(ground, before) >= budget {
                return FarOutcome::Looking;
            }
        }
        if self.changed {
            self.again();
            FarOutcome::Looking
        } else if self.unknown {
            FarOutcome::Unknown
        } else {
            FarOutcome::NoWay
        }
    }

    /// Finds where it stands and where the goal is. Answers at once when
    /// either settles it.
    fn set_out(&mut self, ground: &mut Ground, survey: &mut impl Survey) -> Option<FarOutcome> {
        let spot = match self.start {
            Start::Deck(deck) => Spot::Deck(deck),
            Start::Feet(feet) => {
                let node = match ground.locate(feet, survey) {
                    Located::At(node) => node,
                    Located::Unknown => return Some(FarOutcome::Unknown),
                    Located::Nowhere => return Some(FarOutcome::Astray),
                };
                self.meet(ground, tile(node));
                match ground.region(node, survey) {
                    Some(region) => Spot::Region(region),
                    None => return Some(FarOutcome::Astray),
                }
            }
        };
        let (at, low, high, reach) = self.goal;
        let height = ground.body.height;
        let mut places = Vec::new();
        let known = ground.around(
            at,
            reach,
            survey,
            |p| (p[1] - high).max(low - (p[1] + height)) <= crate::ai::approach::STOREY,
            &mut places,
        );
        // Whatever changes round the goal can change the answer.
        let corner = |ground: &Ground, by: f32| {
            ground
                .column_at(at[0] + by, at[1] + by)
                .map(|v| v.div_euclid(super::ground::TILE))
        };
        let (lo, hi) = (corner(ground, -reach), corner(ground, reach));
        for x in lo[0]..=hi[0] {
            for z in lo[1]..=hi[1] {
                self.meet(ground, [x, z]);
            }
        }
        for (_, node) in places {
            let Some(region) = ground.region(node, survey) else {
                continue;
            };
            if let Some(spot) = ground.spot(node).copied() {
                let place = ground.place(node.column, &spot);
                self.goals.entry(region).or_insert(place);
            }
        }
        if self.goals.is_empty() {
            return Some(if known {
                FarOutcome::NoWay
            } else {
                FarOutcome::Unknown
            });
        }
        self.unknown = !known;
        for (i, link) in self.rules.links.iter().enumerate() {
            if let End::Floor(at) = link.to {
                self.beyond = self.beyond.min(self.direct(at));
            }
            if let End::Floor(at @ [x, _, z]) = link.from {
                self.entries.push(at);
                // Its floor may be a column over, in the next tile.
                let [cx, cz] = ground.column_at(x, z);
                let mut near: Vec<TileKey> = Vec::new();
                for (dx, dz) in [(0, 0), (4, 0), (-4, 0), (0, 4), (0, -4)] {
                    let key = [cx + dx, cz + dz].map(|v| v.div_euclid(super::ground::TILE));
                    if !near.contains(&key) {
                        near.push(key);
                    }
                }
                for key in near {
                    self.by_tile.entry(key).or_default().push(i);
                }
            }
        }
        self.relax(
            spot,
            Reached {
                cost: 0.0,
                at: self.feet,
                from: spot,
                link: None,
                done: false,
            },
        );
        None
    }

    fn cross(
        &mut self,
        ground: &mut Ground,
        survey: &mut impl Survey,
        i: usize,
        from: Spot,
        here: Reached,
    ) {
        let Link { id, to, cost, .. } = self.rules.links[i];
        let cost = here.cost + cost;
        let (spot, at) = match to {
            End::Deck(deck) => (Spot::Deck(deck), here.at),
            End::Floor(at) => match self.settle(ground, at, survey) {
                Ok(Some((region, at))) if self.meet(ground, region.0) => (Spot::Region(region), at),
                Ok(Some(_)) => return,
                Ok(None) => return,
                Err(()) => {
                    self.unknown = true;
                    return;
                }
            },
        };
        self.relax(
            spot,
            Reached {
                cost,
                at,
                from,
                link: Some(id),
                done: false,
            },
        );
    }

    fn route(&self, cost: f32, revision: u64) -> FarRoute {
        let mut stages = Vec::new();
        let mut at = Spot::Goal;
        loop {
            let reached = self.reached[&at];
            if reached.from == at {
                break;
            }
            let region = match (at, reached.from) {
                (Spot::Region(region), _) | (Spot::Goal, Spot::Region(region)) => Some(region),
                _ => None,
            };
            let end = match at {
                Spot::Deck(deck) => End::Deck(deck),
                _ => End::Floor(reached.at),
            };
            stages.push(Stage {
                at: reached.at,
                region,
                link: reached.link.map(|id| (id, end)),
            });
            at = reached.from;
        }
        stages.reverse();
        let mut over: BTreeSet<TileKey> = stages
            .iter()
            .filter_map(|s| s.region)
            .map(|r| r.0)
            .collect();
        if let Spot::Region((tile, _)) = at {
            over.insert(tile);
        }
        FarRoute {
            stages,
            cost,
            over,
            revision,
        }
    }
}
