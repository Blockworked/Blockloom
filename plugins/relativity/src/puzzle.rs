//! Questions, and whether what reached an observer settles them.
//!
//! [`Case`] holds only what the observer could write down: where the lamps
//! stand, when each signal got here, and what the record covers. The flash
//! beats the creator typed are never in it, so an answer can't rest on them.

use crate::exact::{Ratio, TooFine};
use crate::model::{Ask, Chart, Model, Question, show, show_f};
use crate::path::{Event, Path, together};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Signal(usize),
    Together,
    Clock(usize),
    Same,
    CantKnow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Known(Choice),
    /// Something that could still come would change it. `gap` when something
    /// may also have come while there was no record.
    Waiting {
        gap: bool,
    },
    /// Nothing still to come can settle it from this record.
    CantKnow,
}

/// How far back a record goes at `now`, and what it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Log {
    pub observer: usize,
    pub now: Ratio,
    /// Nothing before this beat is in it.
    pub from: Ratio,
    /// The signals in it, in the order they came.
    pub seen: Vec<(usize, Event)>,
}

pub fn log(model: &Model, observer: usize, now: Ratio) -> Result<Log, TooFine> {
    let who = &model.observers[observer];
    let from = match who.log_keeps {
        Some(keeps) => now.minus(keeps)?.max(who.log_from),
        None => who.log_from,
    };
    let mut seen: Vec<(usize, Event)> = model
        .signals
        .iter()
        .enumerate()
        .map(|(i, s)| (i, s.arrives[observer]))
        .filter(|(_, at)| from <= at.t && at.t <= now)
        .collect();
    seen.sort_by(|a, b| a.1.t.cmp(&b.1.t).then(a.0.cmp(&b.0)));
    Ok(Log {
        observer,
        now,
        from,
        seen,
    })
}

/// One signal as the observer knows it: its lamp's place, and the moment it
/// came if that is on record.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Clue {
    signal: usize,
    place: Ratio,
    /// The last beat its lamp may flash at all.
    latest: Ratio,
    came: Option<Event>,
}

/// Everything an answer may rest on.
struct Case<'a> {
    ask: Ask,
    chart: Chart,
    clues: Vec<Clue>,
    path: &'a Path,
    now: Ratio,
    from: Ratio,
}

/// The least and the most something can be. Open ends aren't reached.
#[derive(Debug, Clone, Copy)]
struct Room {
    low: Ratio,
    low_open: bool,
    high: Ratio,
    high_open: bool,
    /// It may still come.
    late: bool,
    /// It may have come off the record.
    early: bool,
}

impl Case<'_> {
    /// When this signal can have left.
    fn left(&self, clue: &Clue) -> Result<Room, TooFine> {
        let away = |at: Event| at.t.minus(at.x.minus(clue.place)?.abs());
        if let Some(came) = clue.came {
            let t = away(came)?;
            return Ok(point(t));
        }
        if self.now < self.from {
            // No record yet, so it can have left at any beat.
            return Ok(Room {
                low: Ratio::ZERO,
                low_open: false,
                high: clue.latest,
                high_open: false,
                late: true,
                early: true,
            });
        }
        let before = away(self.path.event(self.from)?)?;
        let since = away(self.path.event(self.now)?)?;
        let early = before.sign() > 0;
        let late = since < clue.latest;
        Ok(Room {
            low: if early {
                Ratio::ZERO
            } else {
                since.max(Ratio::ZERO)
            },
            low_open: !early && since.sign() >= 0,
            high: if late { clue.latest } else { before },
            high_open: !late,
            late,
            early,
        })
    }

    /// When this signal can have come.
    fn came(&self, clue: &Clue) -> Result<Room, TooFine> {
        if let Some(came) = clue.came {
            return Ok(point(came.t));
        }
        let first = self.path.reached_by(Event::new(Ratio::ZERO, clue.place))?.t;
        let last = self.path.reached_by(Event::new(clue.latest, clue.place))?.t;
        let early = first < self.from;
        let late = last > self.now || self.now < self.from;
        Ok(Room {
            low: if early { first } else { self.now.max(first) },
            low_open: !early && self.now >= first,
            high: if late { last } else { self.from },
            high_open: !late,
            late,
            early,
        })
    }

    fn judge(&self) -> Result<Verdict, TooFine> {
        let mut rooms = Vec::with_capacity(self.clues.len());
        for clue in &self.clues {
            let mut room = match self.ask {
                Ask::SentFirst => self.left(clue)?,
                _ => self.came(clue)?,
            };
            if self.ask == Ask::SentFirst {
                let shift = |t: Ratio| self.chart.key(Event::new(t, clue.place));
                room.low = shift(room.low)?;
                room.high = shift(room.high)?;
            }
            rooms.push(room);
        }
        let under = |a: &Room, b: &Room| match a.high.cmp(&b.low) {
            Ordering::Less => true,
            Ordering::Equal => a.high_open || b.low_open,
            Ordering::Greater => false,
        };
        for (i, room) in rooms.iter().enumerate() {
            let first = rooms
                .iter()
                .enumerate()
                .all(|(j, other)| i == j || under(room, other));
            if first {
                return Ok(Verdict::Known(Choice::Signal(self.clues[i].signal)));
            }
        }
        // A tie needs at least two that are on record at the same moment.
        let least = rooms
            .iter()
            .zip(&self.clues)
            .filter(|(_, clue)| clue.came.is_some())
            .map(|(room, _)| room.low)
            .min();
        if let Some(least) = least {
            let (tied, rest): (Vec<_>, Vec<_>) = rooms
                .iter()
                .zip(&self.clues)
                .partition(|(room, clue)| clue.came.is_some() && room.low == least);
            if tied.len() > 1 && rest.iter().all(|(room, _)| under(&point(least), room)) {
                return Ok(Verdict::Known(Choice::Together));
            }
        }
        Ok(if rooms.iter().any(|room| room.late) {
            Verdict::Waiting {
                gap: rooms.iter().any(|room| room.early),
            }
        } else {
            Verdict::CantKnow
        })
    }
}

fn point(at: Ratio) -> Room {
    Room {
        low: at,
        low_open: false,
        high: at,
        high_open: false,
        late: false,
        early: false,
    }
}

/// The last beat two observers are first together, and the beat they are
/// together for the last time, when that is a second meeting.
pub fn trip(model: &Model, a: usize, b: usize) -> Result<Option<(Ratio, Ratio)>, TooFine> {
    let met = together(
        &model.observers[a].path,
        &model.observers[b].path,
        model.length,
    )?;
    Ok(match (met.first(), met.last()) {
        (Some(first), Some(last)) if met.len() > 1 => Some((first.1, last.0)),
        _ => None,
    })
}

/// What the record settles about a question.
pub fn judge(model: &Model, question: &Question, log: &Log) -> Result<Verdict, TooFine> {
    if log.observer != question.at {
        return Ok(Verdict::Waiting { gap: false });
    }
    if let Some(other) = question.other {
        let Some((from, to)) = trip(model, question.at, other)? else {
            return Ok(Verdict::CantKnow);
        };
        if log.now < to {
            return Ok(Verdict::Waiting {
                gap: from < log.from,
            });
        }
        if from < log.from {
            return Ok(Verdict::CantKnow);
        }
        let (one, two) = (&model.observers[question.at], &model.observers[other]);
        return Ok(match one.path.gains_on(&two.path, from, to)? {
            Some(Ordering::Greater) => Verdict::Known(Choice::Clock(question.at)),
            Some(Ordering::Less) => Verdict::Known(Choice::Clock(other)),
            Some(Ordering::Equal) => Verdict::Known(Choice::Same),
            None => Verdict::CantKnow,
        });
    }
    let clues = question
        .about
        .iter()
        .map(|signal| (*signal, &model.lamps[model.signals[*signal].lamp]))
        .map(|(signal, lamp)| Clue {
            signal,
            place: lamp.x,
            latest: lamp.latest,
            came: log
                .seen
                .iter()
                .find(|(s, _)| *s == signal)
                .map(|(_, at)| *at),
        })
        .collect();
    Case {
        ask: question.ask,
        chart: question.chart,
        clues,
        path: &model.observers[question.at].path,
        now: log.now,
        from: log.from,
    }
    .judge()
}

/// What a player can pick for a question.
pub fn choices(model: &Model, question: &Question) -> Vec<(Choice, String)> {
    let mut all: Vec<(Choice, String)> = Vec::new();
    match question.other {
        Some(other) => {
            for observer in [question.at, other] {
                all.push((
                    Choice::Clock(observer),
                    model.observers[observer].name.clone(),
                ));
            }
            all.push((Choice::Same, "The same".into()));
        }
        None => {
            for signal in &question.about {
                all.push((Choice::Signal(*signal), model.signal_name(*signal)));
            }
            all.push((Choice::Together, "Together".into()));
        }
    }
    // Offered whenever the record has an edge, whether or not it matters.
    let who = &model.observers[question.at];
    if who.log_from.sign() > 0 || who.log_keeps.is_some() {
        all.push((Choice::CantKnow, "No record can tell".into()));
    }
    all
}

/// What the question asks, as a sentence.
pub fn wording(model: &Model, question: &Question) -> String {
    let who = &model.observers[question.at].name;
    match (question.ask, question.other) {
        (Ask::ClockAhead, Some(other)) => format!(
            "When {who} and {} met again, whose clock had counted more?",
            model.observers[other].name
        ),
        (Ask::ArrivedFirst, _) => format!("Which signal reached {who} first?"),
        _ => match question.chart.of {
            None => "Which lamp flashed first, by the hall's clocks?".to_string(),
            Some(_) => format!(
                "Which lamp flashed first, for {}?",
                model.chart_name(question.chart)
            ),
        },
    }
}

/// When an observer can first settle a question, if ever.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settles {
    pub known: Option<(Ratio, Choice)>,
    /// What the record says once the exhibit is over.
    pub end: Verdict,
}

pub fn settles(model: &Model, question: &Question) -> Result<Settles, TooFine> {
    let who = &model.observers[question.at];
    let mut beats = vec![Ratio::ZERO, who.log_from, model.length];
    if let Some(other) = question.other {
        beats.extend(trip(model, question.at, other)?.map(|(_, to)| to));
    }
    let place = |signal: usize| model.lamps[model.signals[signal].lamp].x;
    for signal in &question.about {
        let s = &model.signals[*signal];
        beats.push(s.arrives[question.at].t);
        // Once a flash from there would have come by now, it can't be sooner.
        beats.push(
            who.path
                .reached_by(Event::new(model.lamps[s.lamp].latest, s.sent.x))?
                .t,
        );
        if question.ask == Ask::SentFirst {
            let key = question.chart.key(s.sent)?;
            for other in &question.about {
                let x = place(*other);
                let t = key.plus(question.chart.speed.times(x)?)?;
                if t.sign() >= 0 {
                    beats.push(who.path.reached_by(Event::new(t, x))?.t);
                }
            }
        }
    }
    beats.retain(|t| t.sign() >= 0 && *t <= model.length);
    beats.sort();
    beats.dedup();
    let mut known = None;
    for beat in beats {
        if let Verdict::Known(choice) = judge(model, question, &log(model, question.at, beat)?)? {
            known = Some((beat, choice));
            break;
        }
    }
    Ok(Settles {
        known,
        end: judge(model, question, &log(model, question.at, model.length)?)?,
    })
}

/// Why an answer is what it is, from the same record the answer rests on.
pub fn because(model: &Model, question: &Question, log: &Log) -> Result<String, TooFine> {
    let who = &model.observers[question.at];
    if let Some(other) = question.other {
        let two = &model.observers[other];
        let Some((from, to)) = trip(model, question.at, other)? else {
            return Ok(String::new());
        };
        if from < log.from {
            return Ok(format!(
                "{}'s record starts at beat {}, after they parted at {}.",
                who.name,
                show(log.from),
                show(from)
            ));
        }
        return Ok(format!(
            "Between parting at beat {} and meeting at {}, {}'s clock counted {} and {}'s {}. Each clock counts its own way there.",
            show(from),
            show(to),
            who.name,
            show_f(who.path.gained(from, to)?.approx()),
            two.name,
            show_f(two.path.gained(from, to)?.approx()),
        ));
    }
    let mut said = Vec::new();
    for signal in &question.about {
        let name = model.signal_name(*signal);
        let Some((_, at)) = log.seen.iter().find(|(s, _)| s == signal) else {
            said.push(format!("{name} isn't on {}'s record.", who.name));
            continue;
        };
        if question.ask == Ask::ArrivedFirst {
            said.push(format!("{name} came at beat {}.", show(at.t)));
            continue;
        }
        let far =
            at.x.minus(model.lamps[model.signals[*signal].lamp].x)?
                .abs();
        said.push(format!(
            "{name} came at beat {} from {} beats away, so it left at {}.",
            show(at.t),
            show(far),
            show(at.t.minus(far)?)
        ));
    }
    if let (Ask::SentFirst, Some((of, _))) = (question.ask, question.chart.of)
        && question.chart.speed.sign() != 0
    {
        said.push(format!(
            "{} moves {} signal speeds {}, so what it calls the same moment slants across the rail.",
            model.observers[of].name,
            show(question.chart.speed.abs()),
            if question.chart.speed.sign() > 0 { "right" } else { "left" },
        ));
    }
    Ok(said.join(" "))
}

/// What a creator should hear about one question.
#[derive(Debug, Clone, PartialEq)]
pub struct Review {
    pub title: String,
    pub settles: Settles,
    pub answer: String,
    /// It can't be solved.
    pub wrong: Option<String>,
    /// It works, but something about it is worth knowing.
    pub notes: Vec<String>,
}

pub fn review(model: &Model, question: &Question) -> Result<Review, TooFine> {
    let settles = settles(model, question)?;
    let who = &model.observers[question.at].name;
    let label = |choice: Choice| {
        choices(model, question)
            .into_iter()
            .find(|(c, _)| *c == choice)
            .map_or_else(String::new, |(_, label)| label)
    };
    let mut notes = Vec::new();
    let mut wrong = None;
    let answer = match (settles.known, settles.end) {
        (Some((at, choice)), end) => {
            if end != Verdict::Known(choice) {
                notes.push(format!(
                    "{who} can tell from beat {}, but its record loses it before the end.",
                    show(at)
                ));
            }
            if question.ask == Ask::SentFirst {
                if first_to_come(model, question) == Some(choice) {
                    notes.push("The one that came first also left first, so reading the order they came gets it right.".into());
                }
                if nearest(model, question)? == Some(choice) {
                    notes.push(
                        "The nearest lamp is the answer, so picking the nearest gets it right."
                            .into(),
                    );
                }
            }
            label(choice)
        }
        (None, Verdict::CantKnow) => {
            notes.push(format!(
                "{who} misses something it needs, so the answer is that no record can tell."
            ));
            label(Choice::CantKnow)
        }
        (None, _) => {
            wrong = Some(format!(
                "{who} can't settle {:?} by beat {}: make the exhibit longer, or flash sooner",
                question.title,
                show(model.length)
            ));
            String::new()
        }
    };
    Ok(Review {
        title: question.title.clone(),
        settles,
        answer,
        wrong,
        notes,
    })
}

/// What taking arrival order for sending order would answer.
fn first_to_come(model: &Model, question: &Question) -> Option<Choice> {
    let came = |s: usize| model.signals[s].arrives[question.at].t;
    let least = question.about.iter().map(|s| came(*s)).min()?;
    let mut first = question.about.iter().filter(|s| came(**s) == least);
    let one = first.next()?;
    Some(if first.next().is_some() {
        Choice::Together
    } else {
        Choice::Signal(*one)
    })
}

fn nearest(model: &Model, question: &Question) -> Result<Option<Choice>, TooFine> {
    let here = model.observers[question.at].path.place(Ratio::ZERO)?;
    let mut far = Vec::new();
    for signal in &question.about {
        far.push((model.signals[*signal].sent.x.minus(here)?.abs(), *signal));
    }
    far.sort();
    Ok(match far.as_slice() {
        [(a, one), (b, _), ..] if a < b => Some(Choice::Signal(*one)),
        [_, _, ..] => Some(Choice::Together),
        _ => None,
    })
}

/// How many sets of flashes are tried for one puzzle number.
const TRIES: u32 = 48;

/// Whole numbers that are the same every time for the same puzzle.
struct Dice {
    seed: u32,
    turn: u32,
}

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.turn += 1;
        let mut text = Sha256::new();
        text.update(b"relativity puzzle");
        text.update(self.seed.to_le_bytes());
        text.update(self.turn.to_le_bytes());
        let bytes = text.finalize();
        let n = u64::from_le_bytes(bytes[..8].try_into().unwrap_or([0; 8]));
        n % sides.max(1)
    }
}

/// A different set of flashes that still makes every question work. The
/// lamps, the observers and the questions stay as the creator placed them.
pub fn variant(base: &Model, number: u32) -> Option<Model> {
    let before: Vec<Settles> = base
        .questions
        .iter()
        .map(|q| settles(base, q).ok())
        .collect::<Option<_>>()?;
    let twisted = |model: &Model, settled: &[Settles]| {
        model.questions.iter().zip(settled).any(|(q, s)| {
            q.ask == Ask::SentFirst && s.known.map(|(_, c)| c) != first_to_come(model, q)
        })
    };
    let want_twist = twisted(base, &before);
    let movable = base.questions.iter().any(|q| q.ask != Ask::ClockAhead);
    let mut dice = Dice {
        seed: number,
        turn: 0,
    };
    let mut spare = None;
    for _ in 0..TRIES {
        let mut flashes: Vec<Vec<Ratio>> = Vec::new();
        for lamp in &base.lamps {
            let mut beats: Vec<Ratio> = Vec::new();
            for _ in 0..200 {
                if beats.len() == lamp.flashes.len() {
                    break;
                }
                // Half beats, none so late that it can't reach everyone.
                let halves = (lamp.latest.approx() * 2.0).floor() as u64;
                let t = Ratio::new(i128::from(dice.roll(halves + 1)), 2).ok()?;
                if !beats.contains(&t) {
                    beats.push(t);
                }
            }
            if beats.len() < lamp.flashes.len() {
                return None;
            }
            beats.sort();
            flashes.push(beats);
        }
        // Now and then two are sent together, so a tie stays a live answer.
        if let Some(q) = base.questions.iter().find(|q| q.ask == Ask::SentFirst)
            && dice.roll(4) == 0
        {
            let (one, two) = (&base.signals[q.about[0]], &base.signals[q.about[1]]);
            let key = q
                .chart
                .key(Event::new(flashes[one.lamp][one.number], one.sent.x));
            let t = key
                .and_then(|k| k.plus(q.chart.speed.times(two.sent.x)?))
                .ok()?;
            let room = &flashes[two.lamp];
            let low = two.number.checked_sub(1).map(|n| room[n]);
            let high = room.get(two.number + 1).copied();
            if t.sign() >= 0
                && t <= base.lamps[two.lamp].latest
                && low.is_none_or(|low| low < t)
                && high.is_none_or(|high| t < high)
            {
                flashes[two.lamp][two.number] = t;
            }
        }
        let Ok(made) = base.with_flashes(flashes, number) else {
            continue;
        };
        let Some(after) = made
            .questions
            .iter()
            .map(|q| settles(&made, q).ok())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let works = before.iter().zip(&after).all(|(b, a)| {
            a.known.is_some() == b.known.is_some()
                && (a.known.is_some() || a.end == Verdict::CantKnow)
        });
        if !works {
            continue;
        }
        let changed = before
            .iter()
            .zip(&after)
            .any(|(b, a)| b.known.map(|k| k.1) != a.known.map(|k| k.1));
        if changed && (!want_twist || twisted(&made, &after)) {
            return Some(made);
        }
        if !movable || changed {
            spare = spare.or(Some(made));
        }
    }
    spare
}
