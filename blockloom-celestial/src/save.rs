//! A run written down so that it goes on exactly as it would have.
//!
//! What the solver goes on from is kept, not what it shows: the start of the
//! step that light is settled in, with every number whole. Reading it works
//! that step out again and comes to the same bits.

use crate::LAW;
use crate::climate::State;
use crate::doc::{Body, System};
use crate::field::{EXTRA, Matter, PLACE};
use crate::light::Got;
use crate::path::Front;
use crate::run::{Beat, Books, Event, Receipt, Run, What, entry, text};
use crate::time::{Fine, PARTS, RATE};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Kept {
    pub format: u32,
    /// How bodies move, which has to be the same to go on.
    pub law: u32,
    pub rate: u32,
    /// The system it began from, as its author had it.
    #[serde(with = "text")]
    digest: i64,
    #[serde(with = "text")]
    pub clock: i64,
    part: u64,
    speed: u32,
    paused: bool,
    generation: u64,
    bodies: Vec<(Body, Fine)>,
    grounded: Vec<String>,
    front: Front,
    who: Vec<usize>,
    /// Mass, radius, inertia and drag of each body that is there.
    matter: Vec<[f64; 4]>,
    settled: Fine,
    open: Vec<Got>,
    climates: BTreeMap<usize, State>,
    beats: VecDeque<Beat>,
    events: VecDeque<Event>,
    answers: BTreeMap<String, VecDeque<Receipt>>,
    books: Books,
}

/// Why a kept run can't go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unfit {
    /// Its author changed the system since.
    Another,
    /// A newer Blockloom wrote it, or one that moves bodies differently.
    Version(String),
    Broken(String),
}

impl std::fmt::Display for Unfit {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Another => write!(f, "the star system was changed since this was saved"),
            Self::Version(why) | Self::Broken(why) => write!(f, "{why}"),
        }
    }
}

impl Run {
    pub fn keep(&self) -> Kept {
        let (front, who, matter) = match self.stretch(self.settled) {
            Some(s) if self.settled != self.front.at => (&s.path.start, &s.who, &s.matter),
            _ => (&self.front, &self.who, &self.matter),
        };
        // What the solver finds again by itself isn't written down twice.
        let again =
            |e: &&Event| e.at > front.at && matches!(e.what, What::Merged(_) | What::Phase { .. });
        let early: f64 = (self.events.iter().filter(again))
            .filter_map(|e| match &e.what {
                What::Merged(m) => Some(m.moved - m.inside),
                _ => None,
            })
            .sum();
        Kept {
            format: FORMAT,
            law: LAW,
            rate: RATE,
            digest: self.digest as i64,
            clock: self.clock,
            part: self.part,
            speed: self.speed,
            paused: self.paused,
            generation: self.generation,
            bodies: (self.entries.iter())
                .map(|e| (e.body.clone(), e.since))
                .collect(),
            grounded: self.grounded.clone(),
            front: (**front).clone(),
            who: (**who).clone(),
            matter: (matter.iter())
                .map(|m| [m.mass, m.radius, m.inertia, m.drag])
                .collect(),
            settled: self.settled,
            open: self.open.clone(),
            climates: self.climates.clone(),
            beats: self.beats.clone(),
            events: (self.events.iter())
                .filter(|e| !again(e))
                .cloned()
                .collect(),
            answers: self.answers.clone(),
            books: Books {
                merged: self.books.merged - early,
                ..self.books
            },
        }
    }

    /// Goes on from where `kept` was, for the system its author has now.
    pub fn restore(system: Arc<System>, grounded: Vec<String>, kept: Kept) -> Result<Self, Unfit> {
        let broken = |why: &str| Unfit::Broken(format!("the saved star system is damaged: {why}"));
        if kept.format != FORMAT || kept.law != LAW || kept.rate != RATE {
            return Err(Unfit::Version(format!(
                "the saved star system is of format {} and law {}, and this Blockloom has {FORMAT} and {LAW}: open it with the version that saved it",
                kept.format, kept.law
            )));
        }
        let mut run = Self::new(system, grounded).map_err(Unfit::Broken)?;
        if run.digest as i64 != kept.digest {
            return Err(Unfit::Another);
        }
        let (n, entries) = (kept.who.len(), kept.bodies.len());
        let front = &kept.front;
        let tides = kept.matter.iter().any(|m| m[3] != 0.0);
        let numbers = n * if tides { PLACE + EXTRA } else { PLACE };
        let whole = kept.matter.len() == n
            && front.places.len() == n
            && front.turns.len() == n
            && front.speed.len() == n * 3
            && front.slip.len() == n * 3
            && front.extra.len() == n * 4
            && kept.who.iter().all(|k| *k < entries)
            && kept.climates.keys().all(|k| *k < entries)
            && kept.open.len() == run.system.posts.len()
            && (front.last.iter())
                .all(|l| l.long > 0 && l.terms.iter().all(|t| t.len() == numbers))
            && front.at <= kept.settled
            && kept.settled <= kept.clock.saturating_mul(PARTS)
            && n > 0;
        if !whole {
            return Err(broken("its parts don't fit together"));
        }
        let bands = (kept.climates.iter()).all(|(k, state)| {
            let wanted = kept.bodies[*k].0.climate.as_ref().map(|c| c.bands as usize);
            wanted == Some(state.warm.len())
                && state.ice.len() == state.warm.len()
                && state.books.len() == state.warm.len()
        });
        if !bands {
            return Err(broken("a climate has other bands"));
        }
        run.entries = (kept.bodies.iter())
            .map(|(body, since)| entry(body, *since))
            .collect::<Result<_, _>>()
            .map_err(Unfit::Broken)?;
        run.matter = Arc::new(
            (kept.matter.iter())
                .map(|[mass, radius, inertia, drag]| Matter {
                    mass: *mass,
                    radius: *radius,
                    inertia: *inertia,
                    drag: *drag,
                })
                .collect(),
        );
        run.who = Arc::new(kept.who);
        run.front = Arc::new(kept.front);
        (run.clock, run.part, run.settled) = (kept.clock, kept.part, kept.settled);
        (run.speed, run.paused) = (kept.speed, kept.paused);
        run.generation = kept.generation;
        (run.open, run.climates) = (kept.open, kept.climates);
        (run.beats, run.events) = (kept.beats, kept.events);
        (run.answers, run.books) = (kept.answers, kept.books);
        // Worked out again up to the moment it was at, which is never much:
        // a file that says otherwise doesn't get to hold anybody up.
        run.catch_up();
        if run.front.at < run.clock * PARTS && run.halted().is_none_or(|h| h.at < run.clock * PARTS)
        {
            return Err(broken("it can't be followed to its own clock"));
        }
        Ok(run)
    }

    /// One number for everything that says how it goes on. Two runs with the
    /// same one stay the same.
    pub fn fingerprint(&self) -> u64 {
        let text = serde_json::to_string(&self.keep()).expect("plain data");
        blockloom_planet::doc::text_digest(&text)
    }
}
