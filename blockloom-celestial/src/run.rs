//! A star system as it goes: the one owner of its clock and its state.
//!
//! The solver works ahead in steps of its own. The clock follows over what
//! is worked out and never jumps over anything. Light and climate are
//! settled one beat at a time, on a grid of the clock that has nothing to do
//! with frames or with how fast time goes. Looking moves nothing.

use crate::climate::{self, State, way};
use crate::doc::{Body, Start, System, Touch};
use crate::field::{Energy, Matter};
use crate::light::{self, Got, Moments, Spot};
use crate::meet::{self, Apart, Merged};
use crate::orbit;
use crate::path::{Front, Path, energy, momentum};
use crate::solve::{self, Stuck, Work};
use crate::star::{Course, Turn};
use crate::time::{self, Fine, PARTS, RATE, fine, long};
use blockloom_planet::motion::{Answer, Epoch, Mover, Sample};
use blockloom_planet::place::Place;
use glam::DVec3;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

/// Beats that are kept for whoever reads them late.
pub const BEATS: usize = 256;
/// Things that happened that are kept to be read.
const EVENTS: usize = 128;
/// Answers kept for commands that come again, for each who asks.
const ANSWERS: usize = 64;
/// Work of settling one post or climate over one stretch, next to one pair
/// of bodies in the solver.
const LIGHT_WORK: Work = 400;
/// Work that going on from a save may take.
const AGAIN: Work = 4_000_000_000;
/// Seconds back that can still be asked for.
const BACK: i64 = 2;

/// A body of a run, whether it is still there or not.
#[derive(Debug, Clone)]
pub struct Entry {
    pub body: Body,
    /// When it came into the run, from which its age counts.
    pub since: Fine,
    pub course: Option<Arc<Course>>,
}

/// One step of the solver as far as it holds, and who was in it.
#[derive(Debug, Clone)]
pub(crate) struct Stretch {
    pub path: Path,
    /// It holds up to here, which may be before its end.
    pub until: Fine,
    /// Entries, in the order of the path.
    pub who: Arc<Vec<usize>>,
    pub matter: Arc<Vec<Matter>>,
}

/// What happened, and when.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// On the solver's grid. Text in JSON, so no reader rounds it.
    #[serde(with = "text")]
    pub at: Fine,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum What {
    Merged(Merged),
    /// A star began another phase of its life.
    Phase {
        star: String,
        phase: String,
    },
    Changed {
        change: Change,
        energy: f64,
    },
    /// Ice came to or went from some bands.
    Ice {
        body: String,
        bands: u32,
    },
}

pub(crate) mod text {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &i64, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_str(&v.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<i64, D::Error> {
        String::deserialize(from)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// Why a system stands still though nobody paused it.
#[derive(Debug, Clone, PartialEq)]
pub struct Halt {
    pub at: Fine,
    pub why: String,
}

/// What can be changed while it goes, by blocks or in the editor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Change {
    Mass {
        body: String,
        kilograms: f64,
    },
    /// Watts. A star's life goes on at as many times as much.
    Power {
        body: String,
        watts: f64,
    },
    /// Metres a second more, in the system's axes.
    Push {
        body: String,
        by: [f64; 3],
    },
    Add {
        body: Box<Body>,
    },
    Remove {
        body: String,
    },
}

/// A change somebody asks for, to be done once however often it arrives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    pub from: String,
    /// Goes up with each new one of the same sender.
    pub number: u64,
    /// The generation it was worked out from, when that matters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<u64>,
    pub change: Change,
}

/// What became of a command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub number: u64,
    /// The clock's step it was done at, and the generation since.
    #[serde(with = "text")]
    pub step: i64,
    pub generation: u64,
    change: u64,
}

/// One settled beat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Beat {
    /// Counted from 1. Never given twice in a run.
    #[serde(with = "text")]
    pub number: i64,
    /// Light at each post, by its id.
    pub posts: BTreeMap<String, Got>,
    /// Degrees Celsius at each post that stands in a climate.
    pub warm: BTreeMap<String, f64>,
}

/// Where a system's energy is against where it ought to be.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Books {
    /// All of it at the start.
    pub first: f64,
    /// What commands put in or took out.
    pub given: f64,
    /// What merging moved out of what is counted.
    pub merged: f64,
}

/// How well a run keeps what has to be kept.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Health {
    pub energy: Energy,
    /// Joules its books can't explain, as a share of its motion.
    pub amiss: f64,
    pub drift: DVec3,
    pub round: DVec3,
    pub steps: u64,
    pub work: Work,
}

/// Where everything is, what it is made of, and which entry is which.
pub type Now = (Front, Arc<Vec<Matter>>, Arc<Vec<usize>>);

/// How far one call got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Went {
    pub steps: i64,
    pub wanted: i64,
    pub work: Work,
}

#[derive(Debug, Clone)]
pub struct Run {
    pub(crate) system: Arc<System>,
    pub(crate) digest: u64,
    pub(crate) entries: Vec<Entry>,
    /// Entries whose ground can be stood on, so nothing swallows them.
    pub(crate) grounded: Vec<String>,
    pub(crate) front: Arc<Front>,
    pub(crate) who: Arc<Vec<usize>>,
    pub(crate) matter: Arc<Vec<Matter>>,
    pub(crate) paths: VecDeque<Stretch>,
    pub(crate) clock: i64,
    /// What a tick left over, in parts of the play's own rate.
    pub(crate) part: u64,
    pub(crate) speed: u32,
    pub(crate) paused: bool,
    pub(crate) generation: u64,
    pub(crate) halt: Option<Halt>,
    /// Light and climate are worked out up to here.
    pub(crate) settled: Fine,
    pub(crate) open: Vec<Got>,
    pub(crate) climates: BTreeMap<usize, State>,
    pub(crate) beats: VecDeque<Beat>,
    pub(crate) events: VecDeque<Event>,
    pub(crate) answers: BTreeMap<String, VecDeque<Receipt>>,
    pub(crate) books: Books,
    steps: u64,
    work: Work,
}

/// The steps in one beat, at least one.
fn beat_of(system: &System) -> i64 {
    time::step(system.beat).unwrap_or(1).max(1)
}

impl Run {
    /// A run from its first moment. `grounded` are the bodies somebody can
    /// stand on.
    pub fn new(system: Arc<System>, grounded: Vec<String>) -> Result<Self, String> {
        if let Some(why) = crate::check::stops(&system) {
            return Err(why);
        }
        let front = Arc::new(orbit::begin(&system)?);
        let entries = (system.bodies.iter())
            .map(|b| entry(b, 0))
            .collect::<Result<Vec<_>, _>>()?;
        let matter: Vec<Matter> = system.bodies.iter().map(orbit::matter).collect();
        let first = energy(&matter, &front).all();
        let climates = (system.bodies.iter().enumerate())
            .filter_map(|(k, b)| Some((k, State::new(b.climate.as_ref()?))))
            .collect();
        Ok(Self {
            digest: system.digest(),
            who: Arc::new((0..entries.len()).collect()),
            open: vec![Got::default(); system.posts.len()],
            speed: system.speed,
            entries,
            grounded,
            front,
            matter: Arc::new(matter),
            paths: VecDeque::new(),
            clock: 0,
            part: 0,
            paused: false,
            generation: 1,
            halt: None,
            settled: 0,
            climates,
            beats: VecDeque::new(),
            events: VecDeque::new(),
            answers: BTreeMap::new(),
            books: Books {
                first,
                ..Books::default()
            },
            steps: 0,
            work: 0,
            system,
        })
    }

    pub fn system(&self) -> &Arc<System> {
        &self.system
    }

    /// The system it was made from, as a number.
    pub fn digest(&self) -> u64 {
        self.digest
    }

    /// The moment everybody is at.
    pub fn epoch(&self) -> Epoch {
        time::epoch(self.clock)
    }

    /// The same moment on the solver's grid.
    pub fn fine_now(&self) -> Fine {
        self.clock * PARTS
    }

    /// How far the solver has got, which nobody may see yet.
    pub fn ahead_by(&self) -> f64 {
        long(self.front.at - self.clock * PARTS)
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Has it come after every answer of an older run, for whoever heard
    /// those.
    pub fn follow_on(&mut self, generation: u64) {
        self.generation = self.generation.max(generation + 1);
    }

    /// The next number a sender hasn't used.
    pub fn next_number(&self, from: &str) -> u64 {
        let last = self.answers.get(from).and_then(|a| a.back());
        last.map_or(1, |a| a.number + 1)
    }

    pub fn speed(&self) -> u32 {
        self.speed
    }

    pub fn set_speed(&mut self, speed: u32) {
        self.speed = speed.min(crate::check::FASTEST);
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn pause(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Why it stands still at this moment, or can go no further.
    pub fn halted(&self) -> Option<&Halt> {
        (self.halt.as_ref()).filter(|h| self.clock >= h.at.div_euclid(PARTS))
    }

    pub fn beats(&self) -> &VecDeque<Beat> {
        &self.beats
    }

    /// What happened up to now.
    pub fn events(&self) -> impl DoubleEndedIterator<Item = &Event> {
        let now = self.clock * PARTS;
        self.events.iter().filter(move |e| e.at <= now)
    }

    pub fn books(&self) -> &Books {
        &self.books
    }

    pub fn climate(&self, body: &str) -> Option<&State> {
        let k = self.entries.iter().position(|e| e.body.id == body)?;
        self.climates.get(&k)
    }

    pub fn entry(&self, body: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.body.id == body)
    }

    /// Lets one tick of play go by. `rate` is how many make a second. Gives
    /// up for this tick once `cap` is worked through, which slows time down
    /// and leaves nothing out.
    pub fn tick(&mut self, rate: u32, cap: Work) -> Went {
        if self.paused || rate == 0 {
            return Went {
                steps: 0,
                wanted: 0,
                work: 0,
            };
        }
        let all = u64::from(self.speed) * u64::from(RATE) + self.part;
        self.part = all % u64::from(rate);
        self.go((all / u64::from(rate)) as i64, cap)
    }

    /// Moves the clock on by some of its steps, or as far as `cap` lets it.
    pub fn go(&mut self, steps: i64, cap: Work) -> Went {
        let (was, before) = (self.clock, self.work);
        let wanted = steps.max(0);
        let stop = before.saturating_add(cap.max(1));
        let Some((target, end)) =
            (self.clock.checked_add(wanted)).and_then(|t| Some((t, fine(t)?)))
        else {
            self.halt.get_or_insert(Halt {
                at: self.clock * PARTS,
                why: "its clock is at its end: start it over".into(),
            });
            return Went {
                steps: 0,
                wanted,
                work: 0,
            };
        };
        self.ahead(end, stop);
        let known = match &self.halt {
            Some(halt) => halt.at,
            None => self.front.at,
        };
        let mut reach = target.min(known.div_euclid(PARTS)).max(self.clock);
        let beat = beat_of(&self.system);
        loop {
            let next = (self.settled.div_euclid(beat * PARTS) + 1) * beat;
            if next > reach {
                break;
            }
            // What costs too much today is settled tomorrow, and the clock
            // waits just before it.
            let begun = self.work > before;
            if begun && self.work >= stop && self.clock_may_wait(next) {
                reach = next - 1;
                break;
            }
            if let Err(why) = self.settle(next * PARTS) {
                self.halt = Some(Halt {
                    at: self.settled,
                    why,
                });
                reach = reach.min(self.settled.div_euclid(PARTS)).max(self.clock);
                break;
            }
            self.close_beat(next / beat);
        }
        self.clock = reach.max(self.clock);
        self.prune();
        Went {
            steps: self.clock - was,
            wanted,
            work: self.work - before,
        }
    }

    fn clock_may_wait(&self, next: i64) -> bool {
        next > self.clock
    }

    /// Has the solver work up to a moment, or to where it can't go on.
    fn ahead(&mut self, to: Fine, stop: Work) {
        while self.front.at < to && self.halt.is_none() {
            self.advance_once();
            if self.work >= stop {
                break;
            }
        }
    }

    /// Has the solver reach past the clock, which stays where it is: a new
    /// run knows only where everybody begins.
    pub fn catch_up(&mut self) {
        self.ahead(self.clock * PARTS + 1, AGAIN);
        self.prune();
    }

    fn halt(&mut self, at: Fine, why: String) {
        self.halt = Some(Halt { at, why });
    }

    fn name(&self, k: usize) -> &str {
        &self.entries[self.who[k]].body.name
    }

    /// One step of the solver, and what it runs into.
    fn advance_once(&mut self) {
        let now = self.front.at;
        // A star's rows are moments of their own, so its size is a line in
        // between.
        let mut limit = Fine::MAX;
        for k in self.who.iter() {
            let Some(course) = &self.entries[*k].course else {
                continue;
            };
            if course.end().is_some_and(|end| now >= end) {
                let why = format!(
                    "nothing is written of the life of {} past this: give it another row, or let it stay as it is",
                    self.entries[*k].body.name
                );
                return self.halt(now, why);
            }
            if let Some((at, _)) = course.next(now) {
                limit = limit.min(at);
            }
        }
        if limit == Fine::MAX {
            limit = match now.checked_add(Fine::MAX / 4) {
                Some(limit) => limit,
                None => return self.halt(now, "its clock is at its end: start it over".into()),
            };
        }
        let made = solve::step(self.system.solver, &self.matter, &self.front, limit);
        let (path, next, work) = match made {
            Ok(made) => made,
            Err(stuck) => {
                let why = match stuck {
                    Stuck::Close(a, b) => format!(
                        "{} and {} are too close to work out: give them radii that touch sooner, or move one",
                        self.name(a),
                        self.name(b)
                    ),
                    Stuck::Lost => {
                        "a number got too large to count with: check its masses and distances"
                            .into()
                    }
                };
                return self.halt(now, why);
            }
        };
        self.steps += 1;
        self.work += work;
        let radii: Vec<[f64; 2]> = (self.who.iter().zip(self.matter.iter()))
            .map(|(k, m)| match &self.entries[*k].course {
                Some(course) => [course.at(now), course.until(path.to)]
                    .map(|s| s.map_or(m.radius, |s| s.radius)),
                None => [m.radius; 2],
            })
            .collect();
        let found = path
            .base()
            .ok_or(())
            .map(|base| meet::first(&path, &base, &radii, &mut self.work));
        let met = match found {
            Ok(Ok(met)) => met,
            Ok(Err(meet::Tangled(a, b))) => {
                let why = format!(
                    "{} and {} slide along each other for too long to tell if they touch: move one",
                    self.name(a),
                    self.name(b)
                );
                return self.halt(now, why);
            }
            Err(()) => {
                return self.halt(
                    now,
                    "it is too wide to count with: move its bodies closer".into(),
                );
            }
        };
        let until = met.first().map_or(path.to, |m| m.at);
        let front = if met.is_empty() {
            Some(next)
        } else {
            path.front(until)
        };
        let Some(front) = front else {
            return self.halt(
                now,
                "something went too far out to say where: move it closer".into(),
            );
        };
        if until > now {
            self.paths.push_back(Stretch {
                path,
                until,
                who: self.who.clone(),
                matter: self.matter.clone(),
            });
        }
        self.front = Arc::new(front);
        if !met.is_empty() {
            return self.touch(&met, until);
        }
        for k in self.who.iter() {
            let entry = &self.entries[*k];
            if let Some(course) = &entry.course
                && let Some((at, Turn::Phase)) = course.next(until - 1)
                && at == until
            {
                let what = What::Phase {
                    star: entry.body.id.clone(),
                    phase: course.name(at).to_string(),
                };
                self.events.push_back(Event { at, what });
            }
        }
        trim(&mut self.events, EVENTS);
    }

    /// Bodies touch: holds there, or puts them together.
    fn touch(&mut self, met: &[meet::Meeting], at: Fine) {
        // Everything that touches something that touches something is one.
        let mut groups: Vec<(Vec<usize>, bool)> = Vec::new();
        for m in met {
            let mut joined = (vec![m.a, m.b], m.sure);
            groups.retain(|(which, sure)| {
                let apart = !which.contains(&m.a) && !which.contains(&m.b);
                if !apart {
                    joined.0.extend(which);
                    joined.1 &= sure;
                }
                apart
            });
            joined.0.sort_unstable();
            joined.0.dedup();
            groups.push(joined);
        }
        let say = |run: &Self, which: &[usize]| {
            let names: Vec<_> = which.iter().map(|k| run.name(*k)).collect();
            names.join(" and ")
        };
        // By the largest index first, so that the others keep theirs.
        groups.sort_by_key(|(which, _)| std::cmp::Reverse(which.last().copied()));
        if self.system.touch == Touch::Hold {
            let (which, sure) = &groups[0];
            let how = if *sure {
                "touch"
            } else {
                "pass too close to tell apart"
            };
            let why = format!(
                "{} {how}: change one of them, or let bodies merge",
                say(self, which)
            );
            return self.halt(at, why);
        }
        if groups.len() > 1 {
            // Two collisions at one moment have nobody in common, and only
            // the first is done now: the next step begins with the other.
            groups.truncate(1);
        }
        let (which, sure) = &groups[0];
        let ids: Vec<String> = (self.who.iter())
            .map(|k| self.entries[*k].body.id.clone())
            .collect();
        let grounded: Vec<bool> = ids.iter().map(|id| self.grounded.contains(id)).collect();
        if which.iter().filter(|k| grounded[**k]).count() > 1 {
            let why = format!(
                "{} touch, and both have ground to stand on: change one of them",
                say(self, which)
            );
            return self.halt(at, why);
        }
        match meet::merge(&self.matter, &self.front, which, &ids, &grounded, *sure) {
            Ok((matter, front, merged)) => {
                self.books.merged += merged.moved - merged.inside;
                let who = (self.who.iter().zip(&ids))
                    .filter(|(_, id)| !merged.gone.contains(id))
                    .map(|(k, _)| *k)
                    .collect();
                self.who = Arc::new(who);
                self.matter = Arc::new(matter);
                self.front = Arc::new(front);
                self.events.push_back(Event {
                    at,
                    what: What::Merged(merged),
                });
                trim(&mut self.events, EVENTS);
            }
            Err(apart) => {
                let why = match apart {
                    Apart::Energy { .. } => "would turn with more energy than they have",
                    Apart::Spin => "would turn too fast to hold together",
                };
                let why = format!(
                    "{} touch, and as one they {why}: change one of them",
                    say(self, which)
                );
                self.halt(at, why);
            }
        }
    }

    /// Light and climate from where they are worked out to `to`, which the
    /// solver has to be past. Nothing is kept of it unless all of it went
    /// well.
    fn settle(&mut self, to: Fine) -> Result<(), String> {
        if to <= self.settled {
            return Ok(());
        }
        let busy = !self.system.posts.is_empty() || !self.climates.is_empty();
        if !busy {
            self.settled = to;
            return Ok(());
        }
        let (mut open, mut climates) = (self.open.clone(), self.climates.clone());
        let (mut from, mut work, mut ice) = (self.settled, 0, Vec::new());
        while from < to {
            let view = View::new(&self.paths, &self.entries, from, to)
                .ok_or("its light can't be worked out for this moment: start it over")?;
            let end = to.min(view.end);
            let lost =
                || "its light can't be worked out for this moment: start it over".to_string();
            let here = |id: &str| (view.who.iter()).position(|k| self.entries[*k].body.id == id);
            for (post, open) in self.system.posts.iter().zip(&mut open) {
                let Some(body) = here(&post.body) else {
                    continue;
                };
                let got = light::arrives(&view, body, way(post.at), from, end).ok_or_else(lost)?;
                open.light += got.light;
                open.clear += got.clear;
                work += LIGHT_WORK * view.count() as u64;
            }
            for (k, state) in &mut climates {
                let Some(body) = view.who.iter().position(|w| w == k) else {
                    continue;
                };
                let about = &self.entries[*k].body;
                let climate = about.climate.as_ref().expect("only those have one");
                let tide = |a, b| view.warmed(body, a, b);
                let (changed, cost) = climate::go_on(climate, state, &view, body, &tide, from, end)
                    .ok_or_else(lost)?;
                work += LIGHT_WORK + cost;
                if changed > 0 {
                    ice.push(Event {
                        at: end,
                        what: What::Ice {
                            body: about.id.clone(),
                            bands: changed,
                        },
                    });
                }
            }
            from = end;
        }
        (self.open, self.climates, self.settled) = (open, climates, to);
        self.work += work;
        for event in ice {
            let after = self.events.iter().rposition(|e| e.at <= event.at);
            self.events.insert(after.map_or(0, |k| k + 1), event);
        }
        trim(&mut self.events, EVENTS);
        Ok(())
    }

    fn close_beat(&mut self, number: i64) {
        let mut beat = Beat {
            number,
            posts: BTreeMap::new(),
            warm: BTreeMap::new(),
        };
        for (post, open) in self.system.posts.iter().zip(&mut self.open) {
            beat.posts.insert(post.id.clone(), std::mem::take(open));
            let k = self.entries.iter().position(|e| e.body.id == post.body);
            if let Some(state) = k.and_then(|k| self.climates.get(&k)) {
                (beat.warm).insert(post.id.clone(), climate::warm_at(state, post.at[0]));
            }
        }
        self.beats.push_back(beat);
        trim(&mut self.beats, BEATS);
    }

    fn prune(&mut self) {
        let old = (self.clock - BACK * i64::from(RATE)) * PARTS;
        let old = old.min(self.settled);
        while self.paths.len() > 1 && self.paths[0].until < old {
            self.paths.pop_front();
        }
    }

    pub(crate) fn stretch(&self, at: Fine) -> Option<&Stretch> {
        // The later one where two meet: what it begins with is how things
        // are from then on.
        let k = self.paths.partition_point(|s| s.path.start.at <= at);
        let found = self.paths.get(k.checked_sub(1)?)?;
        (at <= found.until).then_some(found)
    }

    /// Where a body is at a moment up to now. Asking moves nothing.
    pub fn sample(&self, body: &str, epoch: Epoch) -> Answer {
        let Some(entry) = self.entries.iter().position(|e| e.body.id == body) else {
            return Answer::Unknown("it isn't in the star system".into());
        };
        let known = || Answer::OutOfRange {
            from: time::epoch(
                self.paths
                    .front()
                    .map_or(self.clock, |s| s.path.start.at.div_euclid(PARTS)),
            ),
            to: self.epoch(),
        };
        let Some(step) = time::of(epoch).filter(|s| *s <= self.clock) else {
            return known();
        };
        let Some(at) = fine(step) else { return known() };
        if at == self.front.at {
            return self.of_front(entry, epoch);
        }
        let Some(stretch) = self.stretch(at) else {
            return known();
        };
        let Some(k) = stretch.who.iter().position(|w| *w == entry) else {
            return Answer::Unknown(self.what_became_of(body));
        };
        let (path, s) = (&stretch.path, stretch.path.share(at));
        match path.place(k, s) {
            Some(place) => Answer::Known(Box::new(Sample {
                body: body.into(),
                epoch,
                generation: self.generation,
                at: place,
                turn: path.turn(k, s),
                velocity: path.speed(k, s),
                spin: path.spin(k, s),
            })),
            None => Answer::Unknown("it is too far out to say where".into()),
        }
    }

    fn of_front(&self, entry: usize, epoch: Epoch) -> Answer {
        let Some(k) = self.who.iter().position(|w| *w == entry) else {
            return Answer::Unknown(self.what_became_of(&self.entries[entry].body.id));
        };
        Answer::Known(Box::new(Sample {
            body: self.entries[entry].body.id.clone(),
            epoch,
            generation: self.generation,
            at: self.front.places[k],
            turn: self.front.turns[k],
            velocity: self.front.speed_of(k),
            spin: self.front.spin_of(k),
        }))
    }

    fn what_became_of(&self, body: &str) -> String {
        for event in self.events.iter().rev() {
            if let What::Merged(m) = &event.what
                && m.gone.iter().any(|g| g == body)
            {
                let into = self.entry(&m.into).map_or("another body", |e| &e.body.name);
                return format!("it went into {into}");
            }
        }
        "it was taken out of the star system".into()
    }

    /// Entries that are there now, with what about them pulls and shines.
    pub fn present(&self) -> Vec<(&Entry, Matter)> {
        let at = self.clock * PARTS;
        let (who, matter) = match self.stretch(at) {
            Some(s) if at != self.front.at => (&s.who, &s.matter),
            _ => (&self.who, &self.matter),
        };
        (who.iter().zip(matter.iter()))
            .map(|(k, m)| (&self.entries[*k], *m))
            .collect()
    }

    /// Everything now, as the solver has it, and whose numbers are whose.
    pub fn front_now(&self) -> Option<Now> {
        let at = self.clock * PARTS;
        if at == self.front.at {
            return Some(((*self.front).clone(), self.matter.clone(), self.who.clone()));
        }
        let s = self.stretch(at)?;
        Some((s.path.front(at)?, s.matter.clone(), s.who.clone()))
    }

    /// How it does, measured now.
    pub fn health(&self) -> Option<Health> {
        let (front, matter, _) = self.front_now()?;
        let energy = energy(&matter, &front);
        let (drift, round) = momentum(&matter, &front);
        let now = self.clock * PARTS;
        // What lies ahead of the clock isn't on the books yet.
        let early: f64 = (self.events.iter().filter(|e| e.at > now))
            .filter_map(|e| match &e.what {
                What::Merged(m) => Some(m.moved - m.inside),
                _ => None,
            })
            .sum();
        let want = self.books.first + self.books.given + self.books.merged - early;
        let size = energy.motion + energy.height.abs() + energy.turning + energy.heat;
        Some(Health {
            energy,
            amiss: (energy.all() - want) / size.max(f64::MIN_POSITIVE),
            drift,
            round,
            steps: self.steps,
            work: self.work,
        })
    }

    /// The light on level ground at a post right now, watts a square metre,
    /// and what it would be with nothing before the stars.
    pub fn light_at(&self, body: &str, at: [f64; 2]) -> Option<[f64; 2]> {
        let now = self.clock * PARTS;
        let view = self.view()?;
        let k = (view.who.iter()).position(|k| self.entries[*k].body.id == body)?;
        light::now(&view, k, way(at), now)
    }

    /// Everything as it is now, for whoever works out light.
    pub fn view(&self) -> Option<View<'_>> {
        let now = self.clock * PARTS;
        View::new(&self.paths, &self.entries, now, now + 1)
            .or_else(|| View::new(&self.paths, &self.entries, now - 1, now))
    }

    /// Does what was asked at the moment the clock shows, once. All that the
    /// solver had worked out past it is worked out again.
    pub fn command(&mut self, command: &Command) -> Result<Receipt, String> {
        let text = serde_json::to_string(&command.change).map_err(|e| e.to_string())?;
        let digest = blockloom_planet::doc::text_digest(&text);
        if let Some(answers) = self.answers.get(&command.from) {
            if let Some(old) = answers.iter().find(|a| a.number == command.number) {
                return if old.change == digest {
                    Ok(old.clone())
                } else {
                    Err("that number was used for another change: count on".into())
                };
            }
            if answers
                .back()
                .is_some_and(|last| command.number < last.number)
            {
                return Err("that is older than what was done since: ask again".into());
            }
        }
        if command.seen.is_some_and(|seen| seen != self.generation) {
            return Err("the star system changed since that was worked out: look again".into());
        }
        let mut next = self.clone();
        next.change(&command.change)?;
        let receipt = Receipt {
            number: command.number,
            step: next.clock,
            generation: next.generation,
            change: digest,
        };
        let answers = next.answers.entry(command.from.clone()).or_default();
        answers.push_back(receipt.clone());
        trim(answers, ANSWERS);
        *self = next;
        Ok(receipt)
    }

    fn change(&mut self, change: &Change) -> Result<(), String> {
        let at = self.clock * PARTS;
        // A system nothing was worked out of yet is at its first front.
        if self.paths.is_empty() && self.front.at != at {
            return Err("this moment isn't worked out: try again".into());
        }
        // Light up to now came from how things were.
        self.settle(at)?;
        let (front, matter, who) = self
            .front_now()
            .ok_or("this moment isn't worked out: try again")?;
        let (mut front, mut matter, mut who) = (front, (*matter).clone(), (*who).clone());
        front.at = at;
        front.forget();
        let before = energy(&matter, &front).all();
        let place = |id: &str| -> Result<usize, String> {
            (who.iter())
                .position(|k| self.entries[*k].body.id == id)
                .ok_or_else(|| format!("there is no {id} in the star system now"))
        };
        let number = |v: f64| {
            (v.is_finite())
                .then_some(v)
                .ok_or_else(|| "that is no number".to_string())
        };
        match change {
            Change::Mass { body, kilograms } => {
                let k = place(body)?;
                if !(number(*kilograms)? > 0.0 && *kilograms <= 1e40) {
                    return Err("a mass has to be over 0: use another".into());
                }
                let share = kilograms / matter[k].mass;
                (matter[k].mass, matter[k].inertia) = (*kilograms, matter[k].inertia * share);
            }
            Change::Power { body, watts } => {
                let k = who[place(body)?];
                let entry = &mut self.entries[k];
                let star = (entry.body.star.as_mut())
                    .ok_or_else(|| format!("{} is no star", entry.body.name))?;
                if !(number(*watts)? >= 0.0 && *watts <= 1e45) {
                    return Err("a power can't be under 0: use another".into());
                }
                let was = (entry.course.as_ref())
                    .and_then(|c| c.at(at))
                    .map_or(star.power, |s| s.power);
                star.power = *watts;
                match &mut star.life {
                    Some(life) if was > 0.0 => {
                        let more = watts / was;
                        for row in life.phases.iter_mut().flat_map(|p| &mut p.rows) {
                            row.power *= more;
                        }
                    }
                    Some(_) => return Err("it has gone dark, and dark times anything is dark: change its life instead".into()),
                    None => {}
                }
                *entry = self::entry(&entry.body, entry.since)?;
            }
            Change::Push { body, by } => {
                let k = place(body)?;
                for axis in 0..3 {
                    front.speed[k * 3 + axis] += number(by[axis])?;
                }
            }
            Change::Add { body } => {
                if self.entries.iter().any(|e| e.body.id == body.id) {
                    return Err(format!(
                        "{} was in this system before: give it an id of its own",
                        body.id
                    ));
                }
                if self.entries.len() >= crate::check::MOST_BODIES {
                    return Err(format!(
                        "{} bodies is the most: take one out",
                        self.entries.len()
                    ));
                }
                let (here, speed) = self.newcomer(body, &front, &matter, &who)?;
                let (turn, spin) = orbit::turning(&body.spin);
                for (k, other) in front.places.iter().enumerate() {
                    let far = here.from(other, f64::MAX).map_or(0.0, |v| v.length());
                    if far <= matter[k].radius + body.radius {
                        return Err(format!(
                            "{} would start inside {}: put it elsewhere",
                            body.name, self.entries[who[k]].body.name
                        ));
                    }
                }
                front.places.push(here);
                front.speed.extend(speed.to_array());
                front.slip.extend([0.0; 3]);
                front.extra.extend(spin.to_array());
                front.extra.push(0.0);
                front.turns.push(turn);
                matter.push(orbit::matter(body));
                who.push(self.entries.len());
                if let Some(climate) = &body.climate {
                    (self.climates).insert(self.entries.len(), State::new(climate));
                }
                self.entries.push(entry(body, at)?);
            }
            Change::Remove { body } => {
                let k = place(body)?;
                if self.grounded.contains(body) {
                    return Err(format!(
                        "{} has ground that can be stood on: it stays",
                        self.entries[who[k]].body.name
                    ));
                }
                if who.len() == 1 {
                    return Err("it is the last one: turn the star system off instead".into());
                }
                meet::drop_body(&mut front, k);
                matter.remove(k);
                who.remove(k);
            }
        }
        let given = energy(&matter, &front).all() - before;
        if !given.is_finite() {
            return Err("that is too much to count with: use less".into());
        }
        // What was worked out past now is no longer so.
        self.books.merged -= (self.events.iter().filter(|e| e.at > at))
            .filter_map(|e| match &e.what {
                What::Merged(m) => Some(m.moved - m.inside),
                _ => None,
            })
            .sum::<f64>();
        self.events.retain(|e| e.at <= at);
        self.paths.retain(|s| s.path.start.at < at);
        if let Some(last) = self.paths.back_mut() {
            last.until = last.until.min(at);
        }
        self.books.given += given;
        self.events.push_back(Event {
            at,
            what: What::Changed {
                change: change.clone(),
                energy: given,
            },
        });
        trim(&mut self.events, EVENTS);
        self.front = Arc::new(front);
        (self.matter, self.who) = (Arc::new(matter), Arc::new(who));
        self.halt = None;
        self.generation += 1;
        // Something can be asked for at once, before the next step.
        self.ahead(at + 1, self.work.saturating_add(1));
        Ok(())
    }

    /// Where a body that comes in later begins.
    fn newcomer(
        &self,
        body: &Body,
        front: &Front,
        matter: &[Matter],
        who: &[usize],
    ) -> Result<(Place, DVec3), String> {
        let lone = System {
            bodies: vec![Body {
                start: Start::default(),
                ..body.clone()
            }],
            ..System::default()
        };
        if let Some(why) = crate::check::stops(&lone) {
            return Err(why);
        }
        match &body.start {
            Start::Placed { at, velocity } => {
                let place = Place::from_metres(DVec3::from_array(*at))
                    .ok_or("that is too far out to say where: put it closer")?;
                Ok((place, DVec3::from_array(*velocity)))
            }
            Start::Orbit(orbit) => {
                let k = (who.iter())
                    .position(|k| self.entries[*k].body.id == orbit.around)
                    .ok_or("what it goes round isn't there now: pick another")?;
                if !(orbit.size > 0.0 && (0.0..1.0).contains(&orbit.stretch)) {
                    return Err("its orbit needs a size over 0 and a stretch under 1".into());
                }
                let pull = crate::doc::G * (matter[k].mass + body.mass);
                let (way, speed) = orbit::state(orbit, pull);
                let place = (front.places[k].offset(way))
                    .ok_or("that is too far out to say where: put it closer")?;
                Ok((place, front.speed_of(k) + speed))
            }
        }
    }

    /// Runs on from here without anybody else seeing it.
    pub fn imagine(&self) -> Self {
        self.clone()
    }
}

pub(crate) fn entry(body: &Body, since: Fine) -> Result<Entry, String> {
    Ok(Entry {
        course: match &body.star {
            Some(star) => Some(Arc::new(Course::new(body, star, since)?)),
            None => None,
        },
        body: body.clone(),
        since,
    })
}

fn trim<T>(all: &mut VecDeque<T>, most: usize) {
    while all.len() > most {
        all.pop_front();
    }
}

impl Mover for Run {
    fn generation(&self) -> u64 {
        self.generation
    }

    fn bodies(&self) -> Vec<String> {
        (self.present().iter())
            .map(|(e, _)| e.body.id.clone())
            .collect()
    }

    fn sample(&self, body: &str, epoch: Epoch) -> Answer {
        Self::sample(self, body, epoch)
    }
}

/// A stretch of what is worked out in which the same bodies are there.
pub struct View<'a> {
    paths: Vec<&'a Stretch>,
    entries: &'a [Entry],
    pub who: Arc<Vec<usize>>,
    matter: Arc<Vec<Matter>>,
    /// It holds up to here.
    pub end: Fine,
}

impl<'a> View<'a> {
    pub(crate) fn new(
        all: &'a VecDeque<Stretch>,
        entries: &'a [Entry],
        from: Fine,
        to: Fine,
    ) -> Option<Self> {
        let first = all
            .iter()
            .position(|s| s.path.start.at <= from && from < s.until)?;
        let start = &all[first];
        let mut paths = vec![start];
        for next in all.iter().skip(first + 1) {
            if next.path.start.at >= to
                || !Arc::ptr_eq(&next.who, &start.who)
                || !Arc::ptr_eq(&next.matter, &start.matter)
            {
                break;
            }
            paths.push(next);
        }
        Some(Self {
            end: paths.last()?.until,
            paths,
            entries,
            who: start.who.clone(),
            matter: start.matter.clone(),
        })
    }

    fn path(&self, at: Fine) -> Option<&Path> {
        let k = self.paths.partition_point(|s| s.path.start.at <= at);
        let found = self.paths[k.checked_sub(1)?];
        (at <= found.until).then_some(&found.path)
    }

    /// Joules a body's tide warms it by.
    fn warmed(&self, body: usize, from: Fine, to: Fine) -> f64 {
        let heat = |at: Fine| {
            self.path(at)
                .map_or(0.0, |path| path.heat(body, path.share(at)))
        };
        (heat(to) - heat(from)).max(0.0)
    }

    fn over(&self, from: Fine, to: Fine) -> impl Iterator<Item = &&'a Stretch> {
        (self.paths.iter()).filter(move |s| s.path.start.at < to && s.until > from)
    }

    pub fn index(&self, id: &str) -> Option<usize> {
        self.who.iter().position(|k| self.entries[*k].body.id == id)
    }

    pub fn entry(&self, k: usize) -> &Entry {
        &self.entries[self.who[k]]
    }
}

impl Moments for View<'_> {
    fn count(&self) -> usize {
        self.who.len()
    }

    fn spot(&self, body: usize, at: Fine) -> Option<Spot> {
        let path = self.path(at)?;
        let s = path.share(at);
        let shine = match &self.entries[self.who[body]].course {
            Some(course) => Some(course.at(at).or_else(|| course.until(at))?),
            None => None,
        };
        Some(Spot {
            at: path.place(body, s)?,
            turn: path.turn(body, s),
            radius: shine.map_or(self.matter[body].radius, |s| s.radius),
            shine,
        })
    }

    fn fastest(&self, a: usize, b: usize, from: Fine, to: Fine) -> Option<f64> {
        let most = (self.over(from, to))
            .map(|s| s.path.fastest_between(a, b))
            .fold(0.0, f64::max);
        Some(most)
    }

    fn turns(&self, body: usize, from: Fine, to: Fine) -> Option<f64> {
        let most = (self.over(from, to))
            .map(|s| {
                let (a, b) = (s.path.spin(body, 0.0), s.path.spin(body, 1.0));
                // A tide changes it hardly at all within one step.
                a.length().max(b.length()) * 1.001
            })
            .fold(0.0, f64::max);
        Some(most)
    }

    fn bends(&self, from: Fine, to: Fine, out: &mut Vec<Fine>) {
        for k in self.who.iter() {
            let Some(course) = &self.entries[*k].course else {
                continue;
            };
            let mut at = from;
            while let Some((next, _)) = course.next(at).filter(|(next, _)| *next < to) {
                out.push(next);
                at = next;
            }
        }
    }
}
