//! Looks for the settings that bring the game closest to the learning trials,
//! within a set number of goes, and then for how far each could be off with
//! the trials none the wiser.
//!
//! It is handed the learning trials alone. Those that are kept to check with
//! never get here.

use crate::direct::{self, Body, Ground};
use crate::example::Follows;
use crate::hold::{Against, Case};
use crate::{Quantity, Reach, Recipe, Run, Stage, round};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Recipes it may have played before it has to stop.
pub const MOST: usize = 900;
/// What was read off is left at that when it is this near, of what passes.
/// Otherwise it is worth going downhill from it.
const ENOUGH: f64 = 0.2;
/// Settings that move nothing by this share of what still passes show
/// nothing.
const STILL: f64 = 0.02;
/// Two recipes this far apart, of the whole reach, are two answers.
const OTHER: f64 = 0.12;
/// One that goes by times is loose when it could be twice as much.
const LOOSE_TIMES: f64 = 2.0;
/// One that goes by steps is loose when it could be anywhere in so much of
/// its reach.
const LOOSE_SHARE: f64 = 0.15;

#[derive(Debug, Clone, Default)]
pub struct Job {
    pub follows: Follows,
    /// What the prop has now, looked for or not.
    pub now: Recipe,
    /// What somebody tries by hand.
    pub hand: Option<Recipe>,
    pub sought: Vec<(Quantity, Reach)>,
    pub learn: Vec<Case>,
    /// For each of those.
    pub bodies: Vec<Body>,
    pub ground: Ground,
    /// Of gravity, when nobody looks for it.
    pub share: f64,
    /// Linear damping, when nobody looks for it.
    pub drag: f64,
    /// Looks even when what was read off is near enough.
    pub always: bool,
    /// Recipes it may play. 0 is [`MOST`].
    pub most: usize,
}

/// Where a recipe comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Origin {
    /// As the project has it.
    #[default]
    Now,
    /// Somebody's own try.
    Hand,
    /// Read off the trials without playing any.
    Direct,
    /// Looked for.
    Fitted,
    /// One that passes as well and is far from the others.
    Other,
}

/// A recipe and how it does.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Candidate {
    pub id: String,
    pub from: Origin,
    pub recipe: Recipe,
    pub learn: Vec<Against>,
    /// Filled in once nothing is looked for any more.
    pub check: Vec<Against>,
}

impl Candidate {
    /// Nothing in the learning trials disagrees.
    pub fn bears(&self) -> bool {
        !self.learn.is_empty() && self.learn.iter().all(Against::bears)
    }
}

/// What the trials say of a setting.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is")]
pub enum Known {
    /// It is in here.
    Within { lo: f64, hi: f64 },
    /// It could be anywhere in here, and that is a lot.
    Loose { lo: f64, hi: f64 },
    /// It makes no difference to them.
    Nothing,
    /// There were no goes left to tell.
    Unasked,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Found {
    pub candidates: Vec<Candidate>,
    /// Which of them is put forward.
    pub pick: usize,
    pub known: BTreeMap<Quantity, Known>,
    /// Recipes it played, and how many of those to look for the best.
    pub plays: usize,
    pub looked: usize,
    /// It had to stop before it was through.
    pub spent: bool,
    /// Settings whose best value sits at the end of where they were looked
    /// for.
    pub at_end: Vec<Quantity>,
}

impl Found {
    pub fn picked(&self) -> Option<&Candidate> {
        self.candidates.get(self.pick)
    }
}

/// What it is at, for whoever waits. Giving back false stops it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    pub plays: usize,
    pub most: usize,
    /// Of how far off passes; 1 and under is near enough.
    pub best: f64,
}

/// A recipe as it does in all the trials.
#[derive(Debug, Clone)]
struct Tried {
    at: Vec<f64>,
    misses: Vec<f64>,
    held: Vec<Against>,
}

impl Tried {
    fn bears(&self) -> bool {
        self.held.iter().all(Against::bears)
    }

    fn sum(&self) -> f64 {
        self.misses.iter().map(|m| m * m).sum()
    }

    /// Whatever passes comes first, and then whatever is less far off.
    fn beats(&self, other: &Self) -> bool {
        let (a, b) = (!self.bears(), !other.bears());
        a.cmp(&b).then(self.sum().total_cmp(&other.sum())).is_lt()
    }

    fn worst(&self) -> f64 {
        let all = self.held.iter().map(|h| h.worst / h.near);
        all.fold(0.0, f64::max)
    }
}

/// How much farther off, in times what still passes, a simpler answer may be
/// and still be as good.
const SIMPLER: f64 = 0.1;

/// How far off a recipe is, number by number and trial by trial.
type Off = (Vec<f64>, Vec<Against>);

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// A spot a little to one side, or to the other where there is no room.
fn side(at: &[f64], n: usize, by: f64) -> Vec<f64> {
    let mut at = at.to_vec();
    at[n] = if at[n] + by > 1.0 {
        at[n] - by
    } else {
        at[n] + by
    };
    at
}

/// How far to move along each slope to take the most off some misses.
fn downhill(slopes: &[&Vec<f64>], misses: &[f64], ease: f64) -> Option<Vec<f64>> {
    let square = slopes.iter().enumerate().map(|(i, a)| {
        let all = slopes.iter().enumerate().map(|(j, b)| {
            let own = dot(a, b);
            own + if i == j { ease * (own + 1e-6) } else { 0.0 }
        });
        all.collect()
    });
    let pull = slopes.iter().map(|s| -dot(s, misses)).collect();
    direct::solve(square.collect(), pull)
}

struct Search<'a> {
    job: &'a Job,
    /// Those that are still looked for.
    sought: Vec<(Quantity, Reach)>,
    stage: &'a mut dyn Stage,
    say: &'a mut dyn FnMut(Progress) -> bool,
    plays: usize,
    best: f64,
    /// Every spot that passed, whatever it was tried for.
    passed: Vec<Vec<f64>>,
}

fn to(reach: Reach, v: f64) -> f64 {
    let v = v.clamp(reach.lo, reach.hi);
    if reach.times {
        (v / reach.lo).ln() / (reach.hi / reach.lo).ln()
    } else {
        (v - reach.lo) / (reach.hi - reach.lo)
    }
}

fn from(reach: Reach, at: f64) -> f64 {
    let at = at.clamp(0.0, 1.0);
    if reach.times {
        reach.lo * (reach.hi / reach.lo).powf(at)
    } else {
        reach.lo + (reach.hi - reach.lo) * at
    }
}

/// Spots that fill a space evenly, the same every time.
fn halton(n: usize, base: usize) -> f64 {
    let (mut n, mut by, mut out) = (n, 1.0, 0.0);
    while n > 0 {
        by /= base as f64;
        out += by * (n % base) as f64;
        n /= base;
    }
    out
}

fn far(a: &[f64], b: &[f64]) -> f64 {
    let all = a.iter().zip(b).map(|(a, b)| (a - b).abs());
    all.fold(0.0, f64::max)
}

impl Search<'_> {
    fn recipe(&self, at: &[f64]) -> Recipe {
        let all = self.sought.iter().zip(at);
        all.map(|((q, reach), at)| (*q, from(*reach, *at)))
            .collect()
    }

    fn spot(&self, recipe: &Recipe) -> Vec<f64> {
        let all = self.sought.iter();
        all.map(|(q, reach)| {
            let own = recipe.get(q).or_else(|| self.job.now.get(q));
            to(*reach, own.copied().unwrap_or(reach.lo))
        })
        .collect()
    }

    fn left(&self) -> usize {
        let most = if self.job.most == 0 {
            MOST
        } else {
            self.job.most
        };
        most.saturating_sub(self.plays)
    }

    fn held(&self, runs: &[Run]) -> Off {
        let all = || self.job.learn.iter().zip(runs);
        (
            all().flat_map(|(case, run)| case.misses(run)).collect(),
            all().map(|(case, run)| case.hold(run)).collect(),
        )
    }

    fn play(&mut self, recipes: &[Recipe]) -> Result<Vec<Off>, String> {
        let most = if self.job.most == 0 {
            MOST
        } else {
            self.job.most
        };
        let (plays, best) = (self.plays, self.best);
        if !(self.say)(Progress { plays, most, best }) {
            return Err("Stopped".into());
        }
        self.plays += recipes.len();
        let runs = self.stage.play(recipes)?;
        if runs.len() != recipes.len() || runs.iter().any(|r| r.len() != self.job.learn.len()) {
            return Err("The game didn't answer for every trial: try it again".into());
        }
        Ok(runs.iter().map(|runs| self.held(runs)).collect())
    }

    fn try_all(&mut self, spots: Vec<Vec<f64>>) -> Result<Vec<Tried>, String> {
        let recipes: Vec<Recipe> = spots.iter().map(|at| self.recipe(at)).collect();
        let held = self.play(&recipes)?;
        let out: Vec<Tried> = spots
            .into_iter()
            .zip(held)
            .map(|(at, (misses, held))| Tried { at, misses, held })
            .collect();
        for one in &out {
            self.best = self.best.min(one.worst());
            if one.bears() {
                self.passed.push(one.at.clone());
            }
        }
        Ok(out)
    }

    /// How every miss changes with each free setting, felt out, and what was
    /// seen on the way.
    fn slopes(
        &mut self,
        at: &Tried,
        free: &[usize],
    ) -> Result<(Vec<Tried>, Vec<Vec<f64>>), String> {
        let near = free.iter().map(|n| side(&at.at, *n, 0.004)).collect();
        let near = self.try_all(near)?;
        let slopes = free.iter().zip(&near).map(|(n, one)| {
            let by = one.at[*n] - at.at[*n];
            let both = one.misses.iter().zip(&at.misses);
            both.map(|(a, b)| (a - b) / by).collect()
        });
        let slopes = slopes.collect();
        Ok((near, slopes))
    }

    /// Goes downhill from a spot: which way the misses shrink, how far to
    /// follow that, and feeling around when neither helps. `held` is a
    /// setting that stays where it is.
    fn down(&mut self, from: Tried, held: Option<usize>, turns: usize) -> Result<Tried, String> {
        let free: Vec<usize> = (0..self.sought.len())
            .filter(|n| Some(*n) != held)
            .collect();
        let (mut best, mut ease, mut feel) = (from, 1e-2, 0.04);
        if free.is_empty() {
            return Ok(best);
        }
        for _ in 0..turns {
            if self.left() < free.len() + 4 {
                break;
            }
            let (near, slopes) = self.slopes(&best, &free)?;
            let eases: Vec<f64> = [0.01, 1.0, 30.0, 1000.0].map(|by| ease * by).into();
            let mut steps = vec![];
            for ease in &eases {
                let all: Vec<&Vec<f64>> = slopes.iter().collect();
                let Some(by) = downhill(&all, &best.misses, *ease) else {
                    continue;
                };
                let mut at = best.at.clone();
                for (n, by) in free.iter().zip(&by) {
                    at[*n] = (at[*n] + by.clamp(-0.3, 0.3)).clamp(0.0, 1.0);
                }
                steps.push((at, *ease));
            }
            let (spots, eases): (Vec<_>, Vec<_>) = steps.into_iter().unzip();
            let went = self.try_all(spots)?;
            let was = best.sum();
            let mut moved = false;
            for (one, own) in went
                .into_iter()
                .zip(eases)
                .chain(near.into_iter().map(move |n| (n, ease)))
            {
                if one.beats(&best) {
                    (best, ease, moved) = (one, own.clamp(1e-6, 1e3), true);
                }
            }
            if moved && best.sum() < was * 0.999 {
                continue;
            }
            // Landings jump, and a slope says nothing of a jump.
            if self.left() < 2 * free.len() {
                break;
            }
            let around = free
                .iter()
                .flat_map(|n| [side(&best.at, *n, feel), side(&best.at, *n, -feel)])
                .map(|at| at.into_iter().map(|v| v.clamp(0.0, 1.0)).collect())
                .collect();
            let mut better = false;
            for one in self.try_all(around)? {
                if one.beats(&best) {
                    (best, better) = (one, true);
                }
            }
            if !better {
                feel /= 3.0;
                ease = 1e-2;
                if feel < 0.001 {
                    break;
                }
            }
        }
        Ok(best)
    }

    /// How something comes back from a hit jumps with how exactly it was met,
    /// so next to one that passes there can be a much better one with no slope
    /// that leads there. Goes through all bounces around it in small steps.
    fn comb(&mut self, best: Tried) -> Result<Tried, String> {
        let hits = |c: &Case| c.landed.as_ref().is_some_and(|l| !l.is_empty());
        let n = self.sought.iter().position(|(q, _)| *q == Quantity::Bounce);
        let Some(n) = n.filter(|_| best.worst() > ENOUGH) else {
            return Ok(best);
        };
        if !self.job.follows.held() || !self.job.learn.iter().any(hits) {
            return Ok(best);
        }
        let mut best = best;
        for (wide, count) in [(0.15, 15), (0.02, 4)] {
            let all = (-count..=count).filter(|k| *k != 0).map(|k| {
                let mut at = best.at.clone();
                at[n] = (at[n] + wide * f64::from(k) / f64::from(count)).clamp(0.0, 1.0);
                at
            });
            let mut all = self.try_all(all.collect())?;
            all.sort_by(|a, b| a.sum().total_cmp(&b.sum()));
            all.truncate(3);
            for one in all {
                let one = self.down(one, Some(n), 2)?;
                if one.beats(&best) {
                    best = one;
                }
            }
            best = self.down(best, None, 2)?;
        }
        Ok(best)
    }

    /// Looks all over, and goes downhill from the best three that are apart.
    fn wide(&mut self, mut seeds: Vec<Tried>, others: &mut Vec<Tried>) -> Result<Tried, String> {
        let wide = self.sought.len();
        let bases = [2, 3, 5, 7, 11, 13, 17, 19];
        let coarse = (1..=16 * wide.min(4))
            .map(|n| {
                (0..wide)
                    .map(|d| halton(n, bases[d % bases.len()]))
                    .collect()
            })
            .collect();
        seeds.extend(self.try_all(coarse)?);
        seeds.sort_by(|a, b| a.sum().total_cmp(&b.sum()));
        let mut from: Vec<Tried> = vec![];
        for seed in seeds {
            if from.len() < 3 && from.iter().all(|f| far(&f.at, &seed.at) > 0.1) {
                from.push(seed);
            }
        }
        let mut best: Option<Tried> = None;
        for seed in from {
            let one = self.down(seed, None, 12)?;
            others.extend(match &best {
                Some(was) if !one.beats(was) => Some(one),
                _ => best.replace(one),
            });
        }
        best.ok_or_else(|| "There was nothing to start from".into())
    }

    /// How far a setting can go one way before the trials notice, with all
    /// the others free to make up for it. Gives the last spot that passes, the
    /// first value that doesn't, and whether it got to the end of it.
    fn reach(
        &mut self,
        best: &Tried,
        slopes: &[Vec<f64>],
        n: usize,
        way: f64,
    ) -> Result<(Tried, f64, bool), String> {
        let rest: Vec<usize> = (0..slopes.len()).filter(|i| *i != n).collect();
        let others: Vec<&Vec<f64>> = rest.iter().map(|i| &slopes[*i]).collect();
        // What makes up for a step of it, as the slopes have it.
        let mend = |at: &mut [f64], misses: &[f64]| {
            let by = downhill(&others, misses, 1e-4).unwrap_or_default();
            for (i, by) in rest.iter().zip(by) {
                at[*i] = (at[*i] + by.clamp(-0.5, 0.5)).clamp(0.0, 1.0);
            }
        };
        let (mut good, mut before) = (best.clone(), None::<Tried>);
        let (mut step, mut bad) = (0.02f64, None::<f64>);
        for _ in 0..14 {
            let edge = if way > 0.0 { 1.0 } else { 0.0 };
            if (good.at[n] - edge).abs() < 1e-9 {
                break;
            }
            if let Some(bad) = bad
                && (bad - good.at[n]).abs() < (0.2 * (bad - best.at[n]).abs()).max(0.001)
            {
                break;
            }
            if self.left() < 5 {
                let to = good.at[n];
                return Ok((good, to, false));
            }
            let to = match bad {
                Some(bad) => (good.at[n] + bad) / 2.0,
                None => (good.at[n] + way * step).clamp(0.0, 1.0),
            };
            let by = to - good.at[n];
            let mut at = good.at.clone();
            match &before {
                // What made up for it so far goes on making up for it.
                Some(before) => {
                    let by = by / (good.at[n] - before.at[n]);
                    for (a, b) in at.iter_mut().zip(&before.at) {
                        *a = (*a + (*a - b) * by).clamp(0.0, 1.0);
                    }
                }
                None => {
                    let moved: Vec<f64> = slopes[n].iter().map(|s| s * by).collect();
                    mend(&mut at, &moved);
                }
            }
            at[n] = to;
            let mut stay = good.at.clone();
            stay[n] = to;
            let tried = self.try_all(vec![at, stay])?;
            let first = tried
                .into_iter()
                .reduce(|a, b| if b.beats(&a) { b } else { a });
            let Some(mut one) = first else { break };
            for _ in 0..2 {
                if one.bears() || rest.is_empty() {
                    break;
                }
                let mut at = one.at.clone();
                mend(&mut at, &one.misses);
                let next = self.try_all(vec![at])?.swap_remove(0);
                if !next.beats(&one) {
                    break;
                }
                one = next;
            }
            // Before it is taken for the end, it is looked at properly.
            if !one.bears() && bad.is_none() {
                one = self.down(one, Some(n), 3)?;
            }
            if one.bears() {
                before = Some(std::mem::replace(&mut good, one));
                step *= 2.0;
            } else {
                bad = Some(to);
            }
        }
        let to = bad.unwrap_or(good.at[n]);
        Ok((good, to, true))
    }
}

/// Whether the trials leave so much room that it isn't settled.
fn loose(reach: Reach, lo: f64, hi: f64) -> bool {
    if reach.times {
        hi / lo.max(1e-9) > LOOSE_TIMES
    } else {
        (hi - lo) / (reach.hi - reach.lo) > LOOSE_SHARE
    }
}

fn neat(recipe: Recipe) -> Recipe {
    recipe.into_iter().map(|(q, v)| (q, round(v))).collect()
}

/// Works out what the learning trials say. The first two candidates are the
/// prop as it is and what was read off; a search comes after them, if one
/// was needed.
pub fn find(
    job: &Job,
    stage: &mut dyn Stage,
    say: &mut dyn FnMut(Progress) -> bool,
) -> Result<Found, String> {
    if job.sought.is_empty() {
        return Err("Nothing is looked for: switch on a setting to look for".into());
    }
    if job.learn.is_empty() {
        return Err("No trial is there to learn from: set one to Learn".into());
    }
    let mut out = Found::default();
    let mut search = Search {
        job,
        sought: job.sought.clone(),
        stage,
        say,
        plays: 0,
        best: f64::MAX,
        passed: vec![],
    };
    let read = direct::read(job);
    let mut first = vec![(Origin::Now, Recipe::new())];
    first.extend(job.hand.clone().map(|hand| (Origin::Hand, hand)));
    first.push((Origin::Direct, read.clone()));
    let recipes: Vec<Recipe> = first.iter().map(|(_, r)| r.clone()).collect();
    for ((from, recipe), (_, learn)) in first.into_iter().zip(search.play(&recipes)?) {
        out.candidates.push(Candidate {
            id: format!("{from:?}").to_lowercase(),
            from,
            recipe,
            learn,
            check: vec![],
        });
    }
    if let Some(why) = out.candidates[0]
        .learn
        .iter()
        .find_map(|l| l.trouble.clone())
    {
        return Err(why);
    }

    // What makes no difference stays as it is.
    let base = search.spot(&read);
    let sides = (0..base.len())
        .flat_map(|n| {
            [0.0, 0.35, 1.0].map(|to| {
                let mut at = base.clone();
                at[n] = to;
                at
            })
        })
        .collect();
    let sides = search.try_all(sides)?;
    let moves = |three: &[Tried]| {
        let both = |a: &Tried, b: &Tried| {
            let all = a.misses.iter().zip(&b.misses);
            all.map(|(a, b)| (a - b) * (a - b)).sum::<f64>().sqrt()
        };
        both(&three[0], &three[1]).max(both(&three[1], &three[2])) > STILL
    };
    let shows: Vec<bool> = sides.chunks(3).map(moves).collect();
    for ((q, _), _) in job.sought.iter().zip(&shows).filter(|(_, s)| !**s) {
        out.known.insert(*q, Known::Nothing);
    }
    let mut keep = shows.iter();
    search.sought.retain(|_| *keep.next().unwrap_or(&true));
    if search.sought.is_empty() {
        out.plays = search.plays;
        return Ok(out);
    }
    for one in &mut out.candidates {
        if one.from == Origin::Direct {
            one.recipe.retain(|q, _| !out.known.contains_key(q));
        }
    }

    let spots: Vec<Vec<f64>> = out
        .candidates
        .iter()
        .map(|c| search.spot(&c.recipe))
        .collect();
    let seeds = search.try_all(spots)?;
    let read = seeds.last().cloned();
    let enough = read
        .as_ref()
        .is_some_and(|r| r.bears() && r.worst() <= ENOUGH);
    let mut others: Vec<Tried> = vec![];
    // Most of the time a few steps downhill from there are all it takes.
    let mut near = match read.clone().filter(|_| !enough) {
        Some(read) if !job.always => Some(search.down(read, None, 5)?).filter(Tried::bears),
        _ => None,
    };
    // One that passes may still have a better one right beside it, and a trial
    // it never saw asks more of it than these do.
    if let Some(one) = near.take_if(|n| n.worst() > ENOUGH) {
        near = Some(search.down(one, None, 10)?);
    }
    let searched = !enough || job.always;
    let mut best = if let (false, Some(read)) = (searched, read) {
        read
    } else {
        match near {
            Some(near) => near,
            None => search.wide(seeds.clone(), &mut others)?,
        }
    };
    if searched {
        best = search.comb(best)?;
    }
    // Where a simpler answer does as well, that is the one: to leave it as it
    // is, then what its author tried, then what was read off.
    let well = best.worst() + SIMPLER;
    let simple = |one: &Tried| best.bears() && one.bears() && one.worst() <= well;
    let pick = seeds.iter().position(simple).filter(|_| !job.always);
    if searched {
        // And a setting that can stay as it is does.
        for n in 0..search.sought.len() {
            let Some(own) = job.now.get(&search.sought[n].0) else {
                continue;
            };
            let mut at = best.at.clone();
            at[n] = to(search.sought[n].1, *own);
            if best.bears() && far(&at, &best.at) > 1e-9 {
                let one = search.try_all(vec![at])?.swap_remove(0);
                if one.bears() && one.worst() <= well {
                    best = one;
                }
            }
        }
        out.candidates.push(Candidate {
            id: "fitted".into(),
            from: Origin::Fitted,
            recipe: neat(search.recipe(&best.at)),
            ..Candidate::default()
        });
    }
    if let Some(n) = pick {
        best = seeds[n].clone();
    }
    out.looked = search.plays;
    out.pick = pick.unwrap_or(out.candidates.len() - 1);
    for (n, (q, reach)) in search.sought.iter().enumerate() {
        let edge = best.at[n] < 0.005 || best.at[n] > 0.995;
        // Nothing at all is a value like any other for those that can be 0.
        if edge && !(best.at[n] < 0.005 && reach.lo == q.limits().0) {
            out.at_end.push(*q);
        }
    }

    // How far off each could be, if it passes at all.
    let mut ends: Vec<Tried> = vec![];
    if best.bears() {
        let every: Vec<usize> = (0..search.sought.len()).collect();
        let (_, slopes) = search.slopes(&best, &every)?;
        let mut all = vec![];
        for n in every {
            let low = search.reach(&best, &slopes, n, -1.0)?;
            all.push([low, search.reach(&best, &slopes, n, 1.0)?]);
        }
        for (n, [low, high]) in all.into_iter().enumerate() {
            let (q, span) = search.sought[n];
            let seen = || search.passed.iter().map(|at| at[n]);
            let (a, b) = (seen().fold(low.1, f64::min), seen().fold(high.1, f64::max));
            let (a, b) = (from(span, a), from(span, b));
            let sure = low.2 && high.2;
            let known = if loose(span, a, b) {
                ends.extend([low.0, high.0]);
                Known::Loose { lo: a, hi: b }
            } else if sure {
                Known::Within { lo: a, hi: b }
            } else {
                Known::Unasked
            };
            out.spent |= !sure;
            out.known.insert(q, known);
        }
    } else {
        out.known
            .extend(search.sought.iter().map(|(q, _)| (*q, Known::Unasked)));
    }

    // The ones farthest from the pick and from one another are shown too.
    let mut shown = vec![best.at.clone()];
    let mut all: Vec<Tried> = others
        .into_iter()
        .chain(ends)
        .filter(Tried::bears)
        .collect();
    while shown.len() < 4 {
        let gap = |one: &Tried| shown.iter().map(|s| far(s, &one.at)).fold(1.0, f64::min);
        let next = (0..all.len()).max_by(|a, b| gap(&all[*a]).total_cmp(&gap(&all[*b])));
        let Some(next) = next.filter(|n| gap(&all[*n]) > OTHER) else {
            break;
        };
        let one = all.swap_remove(next);
        // At the end of what passes it only just does. Kept as far away as
        // it is, the rest goes as near to the example as it can.
        let gaps = || one.at.iter().zip(&best.at).map(|(a, b)| (a - b).abs());
        let held = (0..one.at.len()).max_by(|a, b| {
            let gap = |n: &usize| gaps().nth(*n).unwrap_or(0.0);
            gap(a).total_cmp(&gap(b))
        });
        let one = search.down(one, held, 4)?;
        out.candidates.push(Candidate {
            id: format!("other{}", shown.len()),
            from: Origin::Other,
            recipe: neat(search.recipe(&one.at)),
            ..Candidate::default()
        });
        shown.push(one.at);
    }

    // As they will be written down, and not as they were found.
    let recipes: Vec<Recipe> = out.candidates.iter().map(|c| c.recipe.clone()).collect();
    for (one, (_, held)) in out.candidates.iter_mut().zip(search.play(&recipes)?) {
        one.learn = held;
    }
    let mut n = 0;
    let pick = out.pick;
    out.candidates.retain(|c| {
        n += 1;
        c.from != Origin::Other || n - 1 <= pick || c.bears()
    });
    out.plays = search.plays;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toy::{self, Toy};

    fn look(job: &Job, stop: Option<f64>) -> (Found, usize) {
        let mut toy = Toy::of(job, &[]);
        toy.stop = stop;
        let found = find(job, &mut toy, &mut |_| true).unwrap();
        (found, toy.played)
    }

    fn value(found: &Found, q: Quantity) -> f64 {
        found.picked().unwrap().recipe[&q]
    }

    #[test]
    fn a_bounce_needs_no_search_when_reading_it_off_will_do() {
        let truth = [(Quantity::Bounce, 0.72), (Quantity::Drag, 0.25)];
        let mut job = toy::bounce(&truth, &[2.0, 1.2], 3.0);
        let (found, played) = look(&job, None);
        assert_eq!(found.plays, played);
        job.always = true;
        let (fitted, _) = look(&job, None);
        let pick = fitted.picked().unwrap();
        assert!(pick.from == Origin::Fitted && pick.bears(), "{pick:#?}");
        assert!((value(&fitted, Quantity::Bounce) - 0.72).abs() < 0.01);
        assert!((value(&fitted, Quantity::Drag) - 0.25).abs() < 0.06);
        for (q, v) in truth {
            let Known::Within { lo, hi } = fitted.known[&q] else {
                panic!("{q:?} {:?}", fitted.known)
            };
            assert!(lo <= v && v <= hi, "{q:?} {lo} {hi}");
        }
        assert!(
            found.looked < fitted.looked,
            "{} {}",
            found.looked,
            fitted.looked
        );
        assert!(!found.candidates[0].bears(), "as it was it doesn't match");
    }

    #[test]
    fn a_swing_alone_doesnt_say_how_heavy_it_is() {
        let truth = [
            (Quantity::Mass, 2.0),
            (Quantity::Stiffness, 6.0),
            (Quantity::Damping, 0.25),
        ];
        let mut job = toy::swing(&truth, &[(25.0, 0.0), (12.0, 0.0)], 4.0);
        job.always = true;
        let (found, _) = look(&job, None);
        assert!(found.picked().unwrap().bears());
        assert!(
            matches!(found.known[&Quantity::Mass], Known::Loose { lo, hi } if hi / lo > 4.0),
            "{:?}",
            found.known
        );
        let others = found.candidates.iter().filter(|c| c.from == Origin::Other);
        let others: Vec<_> = others.collect();
        assert!(
            !others.is_empty() && others.iter().all(|c| c.bears()),
            "{others:#?}"
        );
        // Every one of them keeps the spring to the weight.
        for one in others {
            let r = &one.recipe;
            let per = r[&Quantity::Stiffness] / r[&Quantity::Mass];
            assert!((per - 3.0).abs() < 0.5, "{r:?}");
        }

        // A weight that is known settles it.
        let mut job = toy::swing(&truth, &[(25.0, 0.0), (20.0, 1.5)], 4.0);
        job.always = true;
        let (found, _) = look(&job, None);
        assert!(
            (value(&found, Quantity::Mass) - 2.0).abs() < 0.1,
            "{:?}",
            found.picked()
        );
        for (q, known) in &found.known {
            assert!(matches!(known, Known::Within { .. }), "{q:?} {known:?}");
        }
        assert!(found.candidates.iter().all(|c| c.from != Origin::Other));
    }

    #[test]
    fn a_law_no_setting_has_is_not_matched() {
        // Something stopped it that isn't in the scene.
        let truth = [(Quantity::Stiffness, 6.0), (Quantity::Damping, 0.25)];
        let mut job = toy::swing(&truth, &[(25.0, 0.0)], 3.0);
        let mut real = Toy::of(&job, &truth);
        real.stop = Some(-5.0);
        job.learn = toy::cases(&real);
        let (found, _) = look(&job, None);
        assert!(!found.picked().unwrap().bears());
        assert!(found.known.values().all(|k| *k == Known::Unasked));
    }

    #[test]
    fn what_never_shows_stays_as_it_is() {
        // It was cut off before it came down.
        let truth = [(Quantity::Bounce, 0.72), (Quantity::Gravity, 1.3)];
        let mut job = toy::bounce(&truth, &[2.0], 0.5);
        job.now.insert(Quantity::Gravity, 1.0);
        job.learn[0].capped = true;
        assert_eq!(job.learn[0].landed.as_deref(), Some(&[][..]));
        let (found, _) = look(&job, None);
        assert_eq!(found.known[&Quantity::Bounce], Known::Nothing);
        assert!(
            !found
                .picked()
                .unwrap()
                .recipe
                .contains_key(&Quantity::Bounce)
        );
        assert!((value(&found, Quantity::Gravity) - 1.3).abs() < 0.03);
    }

    #[test]
    fn it_stops_when_it_is_told_and_when_it_has_had_its_goes() {
        let truth = [(Quantity::Bounce, 0.72), (Quantity::Drag, 0.25)];
        let mut job = toy::bounce(&truth, &[2.0], 2.0);
        job.always = true;
        let mut toy = Toy::of(&job, &[]);
        let why = find(&job, &mut toy, &mut |p| p.plays < 20).unwrap_err();
        assert_eq!(why, "Stopped");
        job.most = 80;
        let (found, played) = look(&job, None);
        assert!(found.spent && played < 100, "{played}");
        assert!(
            !found
                .known
                .values()
                .any(|k| matches!(k, Known::Within { .. }))
        );
    }

    #[test]
    fn a_best_value_at_the_end_of_its_reach_is_said() {
        let truth = [(Quantity::Bounce, 0.72), (Quantity::Drag, 0.25)];
        let mut job = toy::bounce(&truth, &[2.0], 2.0);
        job.sought[0].1.hi = 0.5;
        let (found, _) = look(&job, None);
        assert_eq!(found.at_end, [Quantity::Bounce]);
        assert!(!found.picked().unwrap().bears());
    }
}
