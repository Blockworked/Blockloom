//! One run of an exhibit: how far it has got, and what was answered.
//!
//! [`Run`] is the record: nothing a player looks at changes it. [`View`] is
//! who they look from and where a replay is, and it is kept apart so a switch
//! can't touch the record even by mistake.

use crate::exact::{Ratio, TooFine};
use crate::model::{Chart, Model, What, show};
use crate::puzzle::{Choice, Log, Verdict, because, choices, judge, log, settles};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// How many answers a run keeps.
pub const MAX_FILINGS: usize = 256;
pub const FORMAT: u32 = 1;
const MILLION: i64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    Right,
    Wrong,
    /// It could have been told once, and the record has lost it since.
    TooLate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filing {
    pub question: String,
    /// The choice's number on the question's list, from 1.
    pub choice: usize,
    /// When it was given, in millionths of a beat.
    pub at: i64,
    pub mark: Mark,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// Millionths of a beat since the start.
    now: i64,
    /// How many of the planned events have happened.
    accepted: usize,
    filings: Vec<Filing>,
    /// What a step leaves over, under a millionth of a beat.
    spare: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub from: usize,
    pub running: bool,
    /// A replay's own beat, which never passes the run's.
    pub replay: Option<i64>,
    /// Whose "same moment" the floor shows, when one was picked.
    pub chart: Option<Chart>,
}

/// What filing an answer led to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answered {
    Filed {
        mark: Mark,
        why: String,
    },
    /// Nothing was filed, and here is why.
    Refused(String),
}

/// A save. Everything in it but the beat and the answers can be worked out
/// again, and is, before it is believed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Save {
    pub format: u32,
    pub exhibit: String,
    pub variant: u32,
    pub now: i64,
    pub accepted: usize,
    /// Every signal that had come by then, and when, to check against.
    pub came: Vec<Came>,
    pub filings: Vec<Filing>,
    /// Who it was watched from. A look, so a save without it still opens.
    #[serde(default)]
    pub view: Option<String>,
    pub check: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Came {
    pub signal: usize,
    pub observer: usize,
    pub at: String,
}

impl Run {
    pub fn new(model: &Model) -> Run {
        let mut run = Run {
            now: 0,
            accepted: 0,
            filings: vec![],
            spare: 0,
        };
        // What happens on beat 0 has happened once it starts.
        run.take(model);
        run
    }

    pub fn now(&self) -> Ratio {
        Ratio::millionths(self.now)
    }

    pub fn micro(&self) -> i64 {
        self.now
    }

    pub fn accepted(&self) -> usize {
        self.accepted
    }

    pub fn filings(&self) -> &[Filing] {
        &self.filings
    }

    pub fn is_over(&self, model: &Model) -> bool {
        self.now >= end(model)
    }

    /// Every byte the run rests on, for a test to compare.
    pub fn fingerprint(&self) -> String {
        format!("{self:?}")
    }

    fn take(&mut self, model: &Model) -> std::ops::Range<usize> {
        let (now, before) = (self.now(), self.accepted);
        while model
            .planned
            .get(self.accepted)
            .is_some_and(|planned| planned.at.t <= now)
        {
            self.accepted += 1;
        }
        before..self.accepted
    }

    /// Moves on, and answers which planned events that took in.
    pub fn advance(&mut self, model: &Model, by: i64) -> std::ops::Range<usize> {
        self.now = self.now.saturating_add(by.max(0)).min(end(model));
        self.take(model)
    }

    /// A step of game time at the exhibit's pace. What doesn't make a whole
    /// millionth waits for the next one, so nothing drifts.
    pub fn step(&mut self, model: &Model, seconds: f64, pace: u32) -> std::ops::Range<usize> {
        if !seconds.is_finite() || seconds <= 0.0 {
            return self.accepted..self.accepted;
        }
        let nanos = (seconds.min(1.0) * 1e9).round() as i64;
        let total = nanos * i64::from(pace) + self.spare;
        self.spare = total % 100_000;
        self.advance(model, total / 100_000)
    }

    /// The next beat something new reaches this observer.
    pub fn next_for(&self, model: &Model, observer: usize) -> Option<i64> {
        model.planned[self.accepted..]
            .iter()
            .find(|planned| match planned.what {
                What::Arrived { observer: who, .. } => who == observer,
                What::Met { a, b } => a == observer || b == observer,
                What::Sent { .. } => false,
            })
            .map(|planned| up(planned.at.t))
    }

    pub fn answered(&self, title: &str) -> Option<&Filing> {
        self.filings.iter().rev().find(|f| f.question == title)
    }

    pub fn is_solved(&self, title: &str) -> bool {
        self.filings
            .iter()
            .any(|f| f.question == title && f.mark == Mark::Right)
    }

    pub fn solved(&self, model: &Model) -> usize {
        model
            .questions
            .iter()
            .filter(|q| self.is_solved(&q.title))
            .count()
    }

    /// Files an answer from what its observer has on record now.
    pub fn answer(
        &mut self,
        model: &Model,
        view: &View,
        question: usize,
        choice: usize,
    ) -> Result<Answered, TooFine> {
        let refuse = |text: String| Ok(Answered::Refused(text));
        let Some(asked) = model.questions.get(question) else {
            return refuse("There's no such question here".into());
        };
        let who = &model.observers[asked.at].name;
        if view.replay.is_some() {
            return refuse("This is a replay: go back to now to answer".into());
        }
        if view.from != asked.at {
            return refuse(format!("This is {who}'s to answer: look from {who} first"));
        }
        let options = choices(model, asked);
        let Some((picked, _)) = choice.checked_sub(1).and_then(|i| options.get(i)) else {
            return refuse(format!(
                "There's no answer {choice}: pick 1 to {}",
                options.len()
            ));
        };
        if self.is_solved(&asked.title) {
            return refuse("This one is already solved".into());
        }
        let record = log(model, asked.at, self.now())?;
        let mark = match judge(model, asked, &record)? {
            // Saying which it is now would give away more than came.
            Verdict::Waiting { .. } => {
                return refuse(format!("Nothing that has reached {who} settles that yet"));
            }
            Verdict::Known(right) => {
                if *picked == right {
                    Mark::Right
                } else {
                    Mark::Wrong
                }
            }
            Verdict::CantKnow if *picked != Choice::CantKnow => Mark::Wrong,
            Verdict::CantKnow => match settles(model, asked)?.known {
                Some(_) => Mark::TooLate,
                None => Mark::Right,
            },
        };
        if self.filings.len() >= MAX_FILINGS {
            return refuse("The answer book is full: start the exhibit again".into());
        }
        self.filings.push(Filing {
            question: asked.title.clone(),
            choice,
            at: self.now,
            mark,
        });
        let why = match mark {
            Mark::Right => because(model, asked, &record)?,
            Mark::TooLate => format!(
                "{who}'s record held enough at beat {}, and has lost it since. Start again to catch it.",
                settles(model, asked)?
                    .known
                    .map_or_else(String::new, |(at, _)| show(at))
            ),
            Mark::Wrong => {
                "What's on record says otherwise. Follow each trail back to its lamp.".to_string()
            }
        };
        Ok(Answered::Filed { mark, why })
    }

    pub fn save(&self, model: &Model, view: &View) -> Save {
        let mut save = Save {
            format: FORMAT,
            exhibit: model.digest.clone(),
            variant: model.variant,
            now: self.now,
            accepted: self.accepted,
            came: came(model, self.accepted),
            filings: self.filings.clone(),
            view: Some(model.observers[view.from].name.clone()),
            check: String::new(),
        };
        save.check = save.sum();
        save
    }

    /// Opens a save: checks that it fits this exhibit, runs the exhibit to
    /// the same beat, gives every answer again and compares it all.
    pub fn open(model: &Model, save: &Save) -> Result<(Run, View), String> {
        if save.format != FORMAT {
            return Err(format!(
                "This save is format {}, and this exhibit reads {FORMAT}: start again",
                save.format
            ));
        }
        if save.exhibit != model.digest || save.variant != model.variant {
            return Err("This save is from another setup of the exhibit: start again, or put the setup back".into());
        }
        if save.check != save.sum() {
            return Err("This save is damaged: start again".into());
        }
        if save.now < 0 || save.now > end(model) || save.filings.len() > MAX_FILINGS {
            return Err("This save holds a beat the exhibit doesn't have: start again".into());
        }
        let fine = |_: TooFine| "This save's numbers are too fine: start again".to_string();
        let mut run = Run::new(model);
        for filing in &save.filings {
            if filing.at < run.now || filing.at > save.now {
                return Err("This save's answers are out of order: start again".into());
            }
            run.advance(model, filing.at - run.now);
            let question = model
                .question_named(&filing.question)
                .ok_or("This save answers a question that isn't here: start again")?;
            let view = View {
                from: model.questions[question].at,
                running: false,
                replay: None,
                chart: None,
            };
            let again = run
                .answer(model, &view, question, filing.choice)
                .map_err(fine)?;
            if !matches!(again, Answered::Filed { mark, .. } if mark == filing.mark) {
                return Err("This save's answers don't follow from what came: start again".into());
            }
        }
        run.advance(model, save.now - run.now);
        if run.accepted != save.accepted
            || run.filings != save.filings
            || save.came != came(model, run.accepted)
        {
            return Err(
                "This save's record doesn't match what the exhibit does: start again".into(),
            );
        }
        let from = save
            .view
            .as_deref()
            .and_then(|name| model.observer_named(name))
            .unwrap_or(model.start_view);
        Ok((
            run,
            View {
                from,
                running: false,
                replay: None,
                chart: None,
            },
        ))
    }
}

impl View {
    pub fn new(model: &Model) -> View {
        View {
            from: model.start_view,
            running: false,
            replay: None,
            chart: None,
        }
    }

    /// The beat on show: the replay's while there is one, else the run's.
    pub fn beat(&self, run: &Run) -> Ratio {
        Ratio::millionths(self.replay.unwrap_or(run.now).min(run.now))
    }

    /// What the observer looked from had on record at the beat on show.
    pub fn log(&self, model: &Model, run: &Run) -> Result<Log, TooFine> {
        log(model, self.from, self.beat(run))
    }

    /// Moves a replay along, and ends it when it catches up.
    pub fn replay_step(&mut self, run: &Run, seconds: f64, pace: u32) {
        if let Some(at) = self.replay
            && seconds.is_finite()
        {
            let on = (seconds.clamp(0.0, 1.0) * f64::from(pace) * 10_000.0).round() as i64;
            let at = at.saturating_add(on);
            self.replay = (at < run.now).then_some(at.max(0));
        }
    }
}

impl Save {
    fn sum(&self) -> String {
        let bare = Save {
            check: String::new(),
            ..self.clone()
        };
        let text = serde_json::to_string(&bare).unwrap_or_default();
        crate::model::hex(&Sha256::digest(text.as_bytes()))
    }
}

fn came(model: &Model, accepted: usize) -> Vec<Came> {
    model.planned[..accepted]
        .iter()
        .filter_map(|planned| match planned.what {
            What::Arrived { signal, observer } => Some(Came {
                signal,
                observer,
                at: planned.at.t.to_string(),
            }),
            _ => None,
        })
        .collect()
}

fn end(model: &Model) -> i64 {
    up(model.length)
}

/// Beats in millionths, rounded up so the moment itself is inside.
pub fn up(beats: Ratio) -> i64 {
    let scaled = beats.num() * i128::from(MILLION);
    i64::try_from(-((-scaled).div_euclid(beats.den()))).unwrap_or(i64::MAX)
}

pub fn micros(beats: f64) -> Option<i64> {
    (beats.is_finite() && (0.0..=1000.0).contains(&beats))
        .then(|| (beats * MILLION as f64).round() as i64)
}
