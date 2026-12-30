//! Finds a walker its way, near or far.
//!
//! Somewhere near is looked for straight over the ground. Anywhere farther
//! goes by the regions first, which gives the line to take; then the walk
//! itself is worked out along that line one stretch at a time, the next one
//! while the last is being walked. Only when that goes wrong, as it can where
//! things are on the move, is the whole of the ground looked over.

use super::far::{FarOutcome, FarRoute, FarSearch};
use super::ground::{Ground, Located, QuickSet, Region, Survey, TileKey};
use super::search::{Goal, Outcome, Rules, Search, Start};
use std::collections::BTreeSet;
use std::sync::Arc;

/// Columns across that count as near, and the places looked at before a near
/// goal is taken for a far one, with a wall in between.
const NEAR: f32 = 70.0;
const NEAR_PLACES: usize = 2_500;
/// Regions one stretch leads through.
const STRETCH: usize = 6;

/// The regions a far way still leads through.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub far: FarRoute,
    /// The stage it is to come to next.
    at: usize,
}

impl From<FarRoute> for Line {
    fn from(far: FarRoute) -> Self {
        Self { far, at: 0 }
    }
}

impl Line {
    /// The links it still takes.
    pub fn links(&self) -> impl Iterator<Item = u32> {
        self.far.stages[self.at.min(self.far.stages.len())..]
            .iter()
            .filter_map(|stage| stage.link.map(|(id, _)| id))
    }

    /// Leaves out what lies behind someone at `feet`, in the region `here`.
    fn pass(&mut self, here: Option<Region>, feet: [f32; 3], near: f32) {
        let end = self.end();
        let ahead = &self.far.stages[self.at..=end];
        let inside = |i: usize| here.is_some() && ahead[i].region == here;
        // It may have stopped a pace short of the region a stretch ends in.
        let beside = |i: usize| {
            let at = ahead[i].at;
            ahead[i].region.is_some() && (0..3).all(|a| (at[a] - feet[a]).abs() <= near)
        };
        let last = ahead.len() - 1;
        let passed = (0..=last)
            .rev()
            .find(|i| inside(*i))
            .or_else(|| beside(last).then_some(last));
        if let Some(i) = passed {
            self.at = (self.at + i + 1).min(self.far.stages.len() - 1);
        }
    }

    /// The stage one stretch on.
    fn end(&self) -> usize {
        let stages = &self.far.stages;
        let mut end = (self.at + STRETCH - 1).min(stages.len() - 1);
        while stages[end].region.is_none() && end + 1 < stages.len() {
            end += 1;
        }
        end
    }
}

enum Look {
    /// Straight over the ground, a little way or all of it.
    Near(Search),
    Whole(Search),
    Far(FarSearch),
    /// Along the line, as far as this stage. `true` for a line found before.
    Along(Search, usize, bool),
}

pub struct Wayfinder {
    start: Start,
    feet: [f32; 3],
    goal: Goal,
    rules: Rules,
    look: Option<Look>,
    line: Option<Line>,
    /// Places it has looked at, or work that comes to as much.
    pub places: usize,
}

impl Wayfinder {
    /// `line` is what is left of a way found before, to go on along it.
    pub fn new(start: Start, feet: [f32; 3], goal: Goal, rules: Rules, line: Option<Line>) -> Self {
        Self {
            start,
            feet,
            goal,
            rules,
            look: None,
            line,
            places: 0,
        }
    }

    /// The tiles its answer rests on.
    pub fn looked_at(&self) -> BTreeSet<TileKey> {
        match &self.look {
            Some(Look::Near(s) | Look::Whole(s) | Look::Along(s, ..)) => s.looked_at().clone(),
            Some(Look::Far(far)) => far.looked_at().clone(),
            None => BTreeSet::new(),
        }
    }

    pub fn revision(&self) -> u64 {
        match &self.look {
            Some(Look::Near(s) | Look::Whole(s) | Look::Along(s, ..)) => s.revision(),
            Some(Look::Far(far)) => far.revision(),
            None => 0,
        }
    }

    /// Once it has found a way: the rest of the line, when that way only goes
    /// along the first stretch of it.
    pub fn line(self) -> Option<Line> {
        self.line
    }

    fn begin(&self, ground: &Ground) -> Look {
        let Goal::Near { at, reach, .. } = self.goal else {
            return self.whole();
        };
        let off = (self.feet[0] - at[0]).hypot(self.feet[2] - at[1]) - reach;
        if off > NEAR * ground.cell() {
            return self.far();
        }
        let rules = Rules {
            most: NEAR_PLACES,
            ..self.rules.clone()
        };
        Look::Near(Search::new(self.start, self.goal, rules))
    }

    fn whole(&self) -> Look {
        Look::Whole(Search::new(self.start, self.goal, self.rules.clone()))
    }

    fn far(&self) -> Look {
        FarSearch::new(self.start, self.feet, self.goal, self.rules.clone())
            .map_or_else(|| self.whole(), Look::Far)
    }

    /// Sets out along the line's next stretch.
    fn along(&mut self, ground: &mut Ground, survey: &mut impl Survey, before: bool) -> Look {
        let Some(mut line) = self.line.take().filter(|line| !line.far.stages.is_empty()) else {
            return self.far();
        };
        let here = match ground.locate(self.feet, survey) {
            Located::At(node) => ground.region(node, survey),
            _ => None,
        };
        line.pass(here, self.feet, ground.cell() * 2.0);
        let end = line.end();
        let stages = &line.far.stages[line.at..=end];
        let [x, z] = ground.column_at(self.feet[0], self.feet[2]);
        let mut only: QuickSet<TileKey> = QuickSet::default();
        let first = [x, z].map(|v| v.div_euclid(super::ground::TILE));
        let tiles = stages.iter().filter_map(|stage| Some(stage.region?.0));
        for [x, z] in tiles.chain([first]) {
            for dx in -1..=1 {
                for dz in -1..=1 {
                    only.insert([x + dx, z + dz]);
                }
            }
        }
        let takes = |id| stages.iter().any(|s| s.link.is_some_and(|(l, _)| l == id));
        let mut rules = self.rules.clone();
        rules.links.retain(|link| takes(link.id));
        rules.only = Some(Arc::new(only));
        let goal = if end + 1 == line.far.stages.len() {
            self.goal
        } else {
            let at = stages[stages.len() - 1].at;
            Goal::Near {
                at: [at[0], at[2]],
                low: at[1],
                high: at[1],
                reach: ground.cell() * 0.5,
            }
        };
        self.line = Some(line);
        Look::Along(Search::new(self.start, goal, rules), end, before)
    }

    /// Looks at about `budget` more places.
    pub fn advance(
        &mut self,
        ground: &mut Ground,
        survey: &mut impl Survey,
        budget: usize,
    ) -> Outcome {
        let most = self.places + budget;
        loop {
            let look = match self.look.take() {
                Some(look) => look,
                None if self.line.is_some() => self.along(ground, survey, true),
                None => self.begin(ground),
            };
            let left = most.saturating_sub(self.places);
            if left == 0 {
                self.look = Some(look);
                return Outcome::Looking;
            }
            let outcome = match self.look.insert(look) {
                Look::Far(far) => {
                    let spent = far.spent;
                    let outcome = far.advance(ground, survey, left);
                    self.places += far.spent - spent;
                    match outcome {
                        FarOutcome::Looking => Outcome::Looking,
                        FarOutcome::Found(far) => {
                            self.line = Some(far.into());
                            self.look = Some(self.along(ground, survey, false));
                            continue;
                        }
                        FarOutcome::NoWay => Outcome::NoWay,
                        FarOutcome::Unknown => Outcome::Unknown,
                        FarOutcome::TooFar => Outcome::TooFar,
                        FarOutcome::Astray => {
                            self.look = Some(self.whole());
                            continue;
                        }
                    }
                }
                Look::Near(search) => {
                    match walked(search, &mut self.places, ground, survey, left) {
                        Outcome::TooFar => {
                            self.look = Some(self.far());
                            continue;
                        }
                        outcome => outcome,
                    }
                }
                Look::Whole(search) => walked(search, &mut self.places, ground, survey, left),
                Look::Along(search, end, before) => {
                    let (end, before) = (*end, *before);
                    match walked(search, &mut self.places, ground, survey, left) {
                        Outcome::Found(mut route) => {
                            // Quicker ones may lead another way altogether.
                            route.least = 0.0;
                            let line = self.line.take();
                            self.line = line.filter(|l| end + 1 < l.far.stages.len());
                            Outcome::Found(route)
                        }
                        Outcome::NoWay | Outcome::Unknown | Outcome::TooFar => {
                            self.line = None;
                            self.look = Some(if before { self.far() } else { self.whole() });
                            continue;
                        }
                        outcome => outcome,
                    }
                }
            };
            return outcome;
        }
    }
}

fn walked(
    search: &mut Search,
    places: &mut usize,
    ground: &mut Ground,
    survey: &mut impl Survey,
    budget: usize,
) -> Outcome {
    let before = (search.places, ground.work);
    let outcome = search.advance(ground, survey, budget);
    *places += search.places.saturating_sub(before.0) + (ground.work - before.1);
    outcome
}
