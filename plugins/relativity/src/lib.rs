//! A clock gallery with a signal speed of its own.
//!
//! Lamps, clocks and observers stand on ordinary actors. One exhibit keeps
//! its own beat, apart from the game's clock, and sorts four things the
//! player would otherwise mix up: when a flash happened, when its light came,
//! what each carried clock counts, and what an observer can know by now.
//!
//! With no exhibit in the scene this does nothing at all.

pub mod draw;
pub mod exact;
pub mod glyph;
pub mod model;
pub mod path;
pub mod picture;
pub mod puzzle;
pub mod run;
pub mod space;

use blockloom_plugin_sdk::{Error, Host, Plugin, Value, export_plugin, json};
use exact::{Ratio, TooFine};
use model::{Ask, Chart, Model, Problem, What, read, read_variant, show, show_f};
use puzzle::{Choice, Verdict, choices, wording};
use run::{Answered, Mark, Run, Save, View, micros};
use space::play::{self, Play};
use space::setup;
use space::voyage::Voyage;

/// Seconds between two drawings while it runs.
const FRAME: f64 = 1.0 / 30.0;
/// Seconds between two saves while it runs.
const SAVE_EVERY: f64 = 2.0;

/// An exhibit under way.
struct Hall {
    model: Model,
    run: Run,
    view: View,
    pace: u32,
    /// The last thing it told the player.
    message: String,
    dirty: bool,
    unsaved: bool,
    since_frame: f64,
    since_save: f64,
}

#[derive(Default)]
enum Stage {
    /// No exhibit here.
    #[default]
    Empty,
    Broken(Vec<Problem>),
    Open(Box<Hall>),
}

#[derive(Default)]
pub struct Relativity {
    stage: Stage,
    /// The scene's records, to read again for another puzzle.
    records: Value,
    shown: draw::Shown,
    /// A trip through space, apart from any exhibit.
    play: Option<Box<Play>>,
}

/// Every hat with fitting names hears it, whatever actor it is on.
fn event(name: &str, args: Vec<Value>) -> Value {
    json!({"effect": "event", "name": name, "args": args})
}

fn trouble(text: impl std::fmt::Display) -> Value {
    json!({"effect": "error", "message": text.to_string()})
}

fn fine(_: TooFine) -> Error {
    Error::new("This setup's numbers are too fine to keep exact: use rounder ones")
}

fn text<'a>(args: &'a Value, name: &str) -> &'a str {
    args[name].as_str().unwrap_or_default().trim()
}

/// A slot that takes a name or a place on the list, such as "Bell" or 2.
fn pick(
    given: &Value,
    what: &str,
    count: usize,
    named: impl Fn(&str) -> Option<usize>,
) -> Result<usize, String> {
    let number =
        |n: f64| (n.fract() == 0.0 && n >= 1.0 && n <= count as f64).then(|| n as usize - 1);
    let found = match given {
        Value::Number(n) => n.as_f64().and_then(number),
        Value::String(s) => named(s).or_else(|| s.trim().parse().ok().and_then(number)),
        _ => None,
    };
    found.ok_or_else(|| {
        let given = match given {
            Value::String(s) => format!("{s:?}"),
            other => other.to_string(),
        };
        format!("There's no {what} {given} here: use a name or 1 to {count}")
    })
}

impl Hall {
    fn new(model: Model) -> Hall {
        Hall {
            run: Run::new(&model),
            view: View::new(&model),
            pace: model.pace,
            message: String::new(),
            dirty: true,
            unsaved: false,
            since_frame: 0.0,
            since_save: 0.0,
            model,
        }
    }

    fn observer(&self, given: &Value) -> Result<usize, String> {
        // Blank is whoever is looked from.
        if given.as_str().is_some_and(|s| s.trim().is_empty()) || given.is_null() {
            return Ok(self.view.from);
        }
        pick(given, "observer", self.model.observers.len(), |name| {
            self.model.observer_named(name)
        })
    }

    fn question(&self, given: &Value) -> Result<usize, String> {
        pick(given, "question", self.model.questions.len(), |name| {
            self.model.question_named(name)
        })
    }

    /// The hats for what just happened.
    fn tell(&self, range: std::ops::Range<usize>, effects: &mut Vec<Value>) {
        let m = &self.model;
        let mut i = range.start;
        while i < range.end {
            let planned = &m.planned[i];
            match planned.what {
                What::Sent { signal } => {
                    let lamp = &m.lamps[m.signals[signal].lamp];
                    effects.push(event("flashed", vec![json!(lamp.name)]));
                }
                What::Arrived { signal, observer } => {
                    let who = &m.observers[observer];
                    let lamp = &m.lamps[m.signals[signal].lamp];
                    effects.push(event("received", vec![json!(who.name), json!(lamp.name)]));
                    // Two at one observer on one beat came together, in no
                    // order: said once, after the last of them.
                    let same = |p: &&model::Planned| {
                        p.at.t == planned.at.t
                            && matches!(p.what, What::Arrived { observer: o, .. } if o == observer)
                    };
                    let (before, after) = (&m.planned[..i], &m.planned[i + 1..]);
                    if before.iter().rev().any(|p| same(&p)) && !after.iter().any(|p| same(&p)) {
                        effects.push(event("together", vec![json!(who.name)]));
                    }
                }
                What::Met { a, b } => {
                    let (a, b) = (&m.observers[a], &m.observers[b]);
                    for (one, two) in [(a, b), (b, a)] {
                        effects.push(event("met", vec![json!(one.name), json!(two.name)]));
                    }
                }
            }
            i += 1;
        }
    }

    /// Takes in what a move of the beat brought.
    fn moved(&mut self, range: std::ops::Range<usize>, effects: &mut Vec<Value>) {
        self.dirty = true;
        self.unsaved = true;
        let mine = self.model.planned[range.clone()].iter().any(
            |p| matches!(p.what, What::Arrived { observer, .. } if observer == self.view.from),
        );
        self.tell(range, effects);
        if self.model.stop_on_arrival && mine {
            self.view.running = false;
        }
        if self.run.is_over(&self.model) && self.view.running {
            self.view.running = false;
            effects.push(event("ended", vec![]));
        }
    }

    fn advance(&mut self, by: i64, effects: &mut Vec<Value>) {
        let was_over = self.run.is_over(&self.model);
        let range = self.run.advance(&self.model, by);
        self.moved(range, effects);
        if self.run.is_over(&self.model)
            && !was_over
            && !effects.iter().any(|e| e["name"] == "ended")
        {
            effects.push(event("ended", vec![]));
        }
    }

    fn look(&mut self, from: usize, effects: &mut Vec<Value>) {
        if self.view.from == from {
            return;
        }
        self.view.from = from;
        self.view.chart = None;
        self.dirty = true;
        let who = &self.model.observers[from];
        effects.push(event("view_changed", vec![json!(who.name)]));
    }

    fn answer(&mut self, args: &Value, effects: &mut Vec<Value>) -> Result<Value, TooFine> {
        let question = match self.question(&args["question"]) {
            Ok(question) => question,
            Err(err) => {
                effects.push(trouble(err));
                return Ok(Value::Null);
            }
        };
        let asked = self.model.questions[question].clone();
        let options = choices(&self.model, &asked);
        let choice = pick(&args["answer"], "answer", options.len(), |name| {
            options
                .iter()
                .position(|(_, label)| label.eq_ignore_ascii_case(name.trim()))
        });
        let choice = match choice {
            Ok(choice) => choice + 1,
            Err(err) => {
                effects.push(trouble(err));
                return Ok(Value::Null);
            }
        };
        let (result, said) = match self.run.answer(&self.model, &self.view, question, choice)? {
            Answered::Filed { mark, why } => {
                self.unsaved = true;
                let (result, open) = match mark {
                    Mark::Right => ("right", "Right. "),
                    Mark::Wrong => ("wrong", "Not that. "),
                    Mark::TooLate => ("too late", ""),
                };
                (result, format!("{open}{why}"))
            }
            Answered::Refused(why) => ("not yet", why),
        };
        self.message = said.clone();
        self.dirty = true;
        effects.push(event("answered", vec![json!(asked.title), json!(result)]));
        if result == "right" && self.run.solved(&self.model) == self.model.questions.len() {
            effects.push(event("all_solved", vec![]));
        }
        Ok(json!({"result": result, "message": said}))
    }

    fn save(&self, host: &Host, slot: &str) -> Result<(), String> {
        let save = self.run.save(&self.model, &self.view);
        let text = serde_json::to_string(&save).map_err(|e| e.to_string())?;
        host.call_json("save.write", &json!({"key": key(slot), "text": text}))
            .map_err(|_| {
                "This couldn't be saved: check there's room and that the plugin may save"
                    .to_string()
            })?;
        Ok(())
    }

    /// Opens a slot over this run. `None` when nothing was ever saved there.
    fn load(&mut self, host: &Host, slot: &str) -> Result<Option<()>, String> {
        let found = host
            .call_json("save.read", &json!({"key": key(slot), "as": "text"}))
            .map_err(|_| "Saves can't be read here".to_string())?;
        if found["found"] != true {
            return Ok(None);
        }
        let save: Save = serde_json::from_str(found["text"].as_str().unwrap_or_default())
            .map_err(|_| "This save is damaged: start again".to_string())?;
        let (run, view) = Run::open(&self.model, &save)?;
        self.run = run;
        self.view = view;
        self.message.clear();
        self.dirty = true;
        self.unsaved = false;
        Ok(Some(()))
    }

    /// What one observer has to go on, in words, for a screen reader or a
    /// screen's text box.
    fn transcript(&self, observer: usize) -> Result<String, TooFine> {
        let who = &self.model.observers[observer];
        let now = self.view.beat(&self.run);
        let record = puzzle::log(&self.model, observer, now)?;
        let mut lines = vec![format!(
            "{} at beat {}. Own clock {}.",
            who.name,
            show(now),
            show_f(who.path.gained(Ratio::ZERO, now)?.approx())
        )];
        if record.from > now {
            lines.push(format!("The record starts at beat {}.", show(record.from)));
        } else if record.from.sign() > 0 {
            lines.push(format!("No record before beat {}.", show(record.from)));
        }
        for (signal, at) in &record.seen {
            let far =
                at.x.minus(self.model.lamps[self.model.signals[*signal].lamp].x)?;
            lines.push(format!(
                "{} came at beat {} from {} beats {}.",
                self.model.signal_name(*signal),
                show(at.t),
                show(far.abs()),
                match far.sign() {
                    1 => "left",
                    -1 => "right",
                    _ => "away",
                }
            ));
        }
        if record.seen.is_empty() {
            lines.push("No signal has come.".into());
        }
        let eye = who.path.event(now)?;
        for (i, other) in self.model.observers.iter().enumerate() {
            if i == observer {
                continue;
            }
            let seen = other.path.seen_from(eye)?;
            lines.push(if seen.t.sign() < 0 {
                format!("{}'s clock can't be seen yet.", other.name)
            } else {
                format!(
                    "{}'s clock is seen reading {}.",
                    other.name,
                    show_f(other.path.gained(Ratio::ZERO, seen.t)?.approx())
                )
            });
        }
        Ok(lines.join("\n"))
    }

    /// The reporters. None of them changes anything.
    fn read(&self, op: &str, args: &Value) -> Option<Result<Value, String>> {
        let m = &self.model;
        let fine = |_: TooFine| "too fine".to_string();
        let value = |v: Value| Some(Ok(v));
        let round = |v: f64| json!((v * 1e6).round() / 1e6);
        match op {
            "beat" => value(round(self.view.beat(&self.run).approx())),
            "length" => value(round(m.length.approx())),
            "running" => value(json!(self.view.running)),
            "replaying" => value(json!(self.view.replay.is_some())),
            "looking_from" => value(json!(m.observers[self.view.from].name)),
            "message" => value(json!(self.message)),
            "solved" => value(json!(self.run.solved(m))),
            "questions" => value(json!(m.questions.len())),
            "variant_number" => value(json!(m.variant)),
            "clock" => Some(self.observer(&args["observer"]).and_then(|o| {
                let now = self.view.beat(&self.run);
                let gained = m.observers[o].path.gained(Ratio::ZERO, now).map_err(fine)?;
                Ok(round(gained.approx()))
            })),
            "clock_seen" => Some(self.observer(&args["observer"]).and_then(|o| {
                let by = self.observer(&args["by"])?;
                let now = self.view.beat(&self.run);
                let eye = m.observers[by].path.event(now).map_err(fine)?;
                let seen = m.observers[o].path.seen_from(eye).map_err(fine)?;
                if seen.t.sign() < 0 {
                    return Ok(json!(-1));
                }
                let gained = m.observers[o]
                    .path
                    .gained(Ratio::ZERO, seen.t)
                    .map_err(fine)?;
                Ok(round(gained.approx()))
            })),
            "arrival" => Some(self.observer(&args["observer"]).and_then(|o| {
                let lamp = pick(&args["lamp"], "lamp", m.lamps.len(), |n| m.lamp_named(n))?;
                let now = self.view.beat(&self.run);
                let record = puzzle::log(m, o, now).map_err(fine)?;
                let came = record
                    .seen
                    .iter()
                    .find(|(signal, _)| m.signals[*signal].lamp == lamp);
                Ok(came.map_or(json!(-1), |(_, at)| round(at.t.approx())))
            })),
            "transcript" => Some(
                self.observer(&args["observer"])
                    .and_then(|o| self.transcript(o).map_err(fine))
                    .map(|t| json!(t)),
            ),
            "question_text" => Some(
                self.question(&args["question"])
                    .map(|q| json!(wording(m, &m.questions[q]))),
            ),
            "question_title" => Some(
                self.question(&args["question"])
                    .map(|q| json!(m.questions[q].title)),
            ),
            "question_observer" => Some(
                self.question(&args["question"])
                    .map(|q| json!(m.observers[m.questions[q].at].name)),
            ),
            "question_state" => Some(self.question(&args["question"]).map(|q| {
                let title = &m.questions[q].title;
                json!(if self.run.is_solved(title) {
                    "solved"
                } else {
                    match self.run.answered(title).map(|f| f.mark) {
                        Some(Mark::TooLate) => "too late",
                        Some(_) => "wrong",
                        None => "open",
                    }
                })
            })),
            "option" => Some(self.question(&args["question"]).map(|q| {
                let options = choices(m, &m.questions[q]);
                let at = args["number"].as_f64().unwrap_or(0.0);
                let label = (at >= 1.0)
                    .then(|| options.get(at as usize - 1))
                    .flatten()
                    .map_or("", |(_, label)| label.as_str());
                json!(label)
            })),
            _ => None,
        }
    }
}

fn key(slot: &str) -> String {
    format!("runs/{slot}.json")
}

/// What the reporters answer where there is no exhibit to ask.
fn nothing(op: &str) -> Option<Value> {
    Some(match op {
        "beat" | "length" | "solved" | "questions" | "variant_number" => json!(0),
        "clock" | "clock_seen" | "arrival" => json!(-1),
        "running" | "replaying" => json!(false),
        "looking_from" | "message" | "transcript" | "question_text" | "question_title"
        | "question_observer" | "question_state" | "option" => json!(""),
        _ => return None,
    })
}

const ACTIONS: &[&str] = &[
    "run",
    "pause",
    "restart",
    "advance",
    "next_arrival",
    "look_from",
    "look_next",
    "compare_by",
    "answer",
    "replay",
    "replay_to",
    "end_replay",
    "save",
    "load",
    "erase",
    "set_pace",
    "set_puzzle",
];

impl Relativity {
    fn open(&mut self, variant: Option<u32>) {
        let found = match variant {
            Some(_) => read_variant(&self.records, variant),
            None => read(&self.records),
        };
        self.stage = match found {
            Ok(None) => Stage::Empty,
            Ok(Some(model)) => Stage::Open(Box::new(Hall::new(model))),
            Err(problems) => Stage::Broken(problems),
        };
    }

    fn begin(&mut self, host: &Host, args: &Value) -> Result<Vec<Value>, TooFine> {
        self.records = args["records"].clone();
        self.shown.forget();
        self.open(None);
        let preview = args["preview"] == true;
        let mut effects = Vec::new();
        match &mut self.stage {
            Stage::Empty => {}
            Stage::Broken(problems) => {
                effects.extend(problems.iter().map(|p| trouble(&p.text)));
            }
            Stage::Open(hall) if preview => {
                hall.dirty = false;
                effects.extend(draw::plan(&hall.model, &mut self.shown)?);
            }
            Stage::Open(hall) => {
                let mut fresh = true;
                if hall.model.autosave {
                    let slot = hall.model.slot.clone();
                    match hall.load(host, &slot) {
                        Ok(found) => fresh = found.is_none(),
                        Err(err) => effects.push(trouble(err)),
                    }
                }
                if fresh {
                    hall.tell(0..hall.run.accepted(), &mut effects);
                }
                hall.view.running = hall.model.autoplay && !hall.run.is_over(&hall.model);
                self.redraw(&mut effects)?;
            }
        }
        self.launch(host, preview, &mut effects);
        Ok(effects)
    }

    /// Opens the scene's space, if it has one.
    fn launch(&mut self, host: &Host, preview: bool, effects: &mut Vec<Value>) {
        self.play = None;
        match setup::read(&self.records) {
            Ok(None) => {}
            Ok(Some(_)) if preview => {}
            Ok(Some(found)) => {
                let mut play = Box::new(Play::new(found));
                play.begin(host, effects);
                self.play = Some(play);
            }
            Err(problems) => effects.extend(problems.iter().map(|p| trouble(&p.text))),
        }
    }

    fn redraw(&mut self, effects: &mut Vec<Value>) -> Result<(), TooFine> {
        if let Stage::Open(hall) = &mut self.stage
            && hall.dirty
        {
            hall.dirty = false;
            hall.since_frame = 0.0;
            effects.extend(draw::play(
                &hall.model,
                &hall.run,
                &hall.view,
                &mut self.shown,
            )?);
        }
        Ok(())
    }

    /// One fixed step of the game. A paused game sends none.
    fn step(&mut self, host: &Host, dt: f64) -> Vec<Value> {
        let mut effects = Vec::new();
        let Stage::Open(hall) = &mut self.stage else {
            return effects;
        };
        hall.since_frame += dt;
        if hall.view.replay.is_some() {
            if hall.view.running {
                hall.view.replay_step(&hall.run, dt, hall.pace);
                hall.dirty = true;
                if hall.view.replay.is_none() {
                    hall.view.running = false;
                }
            }
        } else if hall.view.running {
            let range = hall.run.step(&hall.model, dt, hall.pace);
            hall.moved(range, &mut effects);
        }
        hall.since_save += dt;
        if hall.model.autosave
            && hall.unsaved
            && (hall.since_save >= SAVE_EVERY || !hall.view.running)
        {
            hall.since_save = 0.0;
            hall.unsaved = false;
            let slot = hall.model.slot.clone();
            if let Err(err) = hall.save(host, &slot) {
                effects.push(trouble(err));
            }
        }
        effects
    }

    /// The statement blocks.
    fn act(&mut self, host: &Host, op: &str, args: &Value) -> Result<Value, TooFine> {
        let mut effects = Vec::new();
        let mut answer = Value::Null;
        if op == "set_puzzle" {
            return self.set_puzzle(args);
        }
        let Stage::Open(hall) = &mut self.stage else {
            return Ok(json!({"effects": [trouble(
                "There's no exhibit running in this scene: add Relativity exhibit to an actor, or fix the one here"
            )]}));
        };
        match op {
            "run" => {
                // Nothing is left to run, except a replay.
                hall.view.running = hall.view.replay.is_some() || !hall.run.is_over(&hall.model);
            }
            "pause" => hall.view.running = false,
            "restart" => {
                let (from, model) = (hall.view.from, hall.model.clone());
                **hall = Hall::new(model);
                hall.view.from = from;
                hall.unsaved = true;
                hall.tell(0..hall.run.accepted(), &mut effects);
            }
            "advance" => match args["beats"].as_f64().and_then(micros) {
                Some(by) if hall.view.replay.is_none() => hall.advance(by, &mut effects),
                Some(by) => {
                    let at = hall.view.replay.unwrap_or(0).saturating_add(by);
                    hall.view.replay = (at < hall.run.micro()).then_some(at);
                    hall.dirty = true;
                }
                None => effects.push(trouble(format!(
                    "Can't go on by {} beats: use 0 to 1000",
                    args["beats"]
                ))),
            },
            "next_arrival" => {
                if hall.view.replay.is_none() {
                    let to = hall
                        .run
                        .next_for(&hall.model, hall.view.from)
                        .unwrap_or_else(|| run::up(hall.model.length));
                    hall.advance(to - hall.run.micro(), &mut effects);
                    hall.view.running = false;
                }
            }
            "look_from" => match hall.observer(&args["observer"]) {
                Ok(from) => hall.look(from, &mut effects),
                Err(err) => effects.push(trouble(err)),
            },
            "look_next" => {
                let next = (hall.view.from + 1) % hall.model.observers.len();
                hall.look(next, &mut effects);
            }
            "compare_by" => match text(args, "observer") {
                "" => {
                    hall.view.chart = Some(Chart::HALL);
                    hall.dirty = true;
                }
                _ => match hall.observer(&args["observer"]) {
                    Ok(of) => {
                        let now = hall.view.beat(&hall.run);
                        let legs = hall.model.observers[of].path.legs();
                        // Their leg at this beat, or how they stand.
                        let leg = legs.iter().position(|l| l.from.t <= now && now < l.to.t);
                        hall.view.chart = Some(Chart {
                            of: Some((of, leg.unwrap_or(0))),
                            speed: leg.map_or(Ratio::ZERO, |leg| legs[leg].speed),
                        });
                        hall.dirty = true;
                    }
                    Err(err) => effects.push(trouble(err)),
                },
            },
            "answer" => answer = hall.answer(args, &mut effects)?,
            "replay" => {
                hall.view.replay = (hall.run.micro() > 0).then_some(0);
                hall.view.running = hall.view.replay.is_some();
                hall.dirty = true;
            }
            "replay_to" => match args["beat"].as_f64().and_then(micros) {
                Some(at) => {
                    hall.view.replay = (at < hall.run.micro()).then_some(at);
                    hall.view.running = false;
                    hall.dirty = true;
                }
                None => effects.push(trouble(format!(
                    "There's no beat {}: use 0 to {}",
                    args["beat"],
                    show(hall.model.length)
                ))),
            },
            "end_replay" => {
                hall.view.replay = None;
                hall.view.running = false;
                hall.dirty = true;
            }
            "save" | "load" | "erase" => {
                let slot = match text(args, "slot") {
                    "" => hall.model.slot.clone(),
                    given => given.to_string(),
                };
                if model::slot_is_plain(&slot) {
                    let done = match op {
                        "save" => hall.save(host, &slot).map(|()| "Saved"),
                        "load" => hall.load(host, &slot).map(|found| match found {
                            Some(()) => "Opened",
                            None => "Nothing is saved there",
                        }),
                        _ => host
                            .call_json("save.delete", &json!({"key": key(&slot)}))
                            .map(|_| "Erased")
                            .map_err(|e| e.message),
                    };
                    match done {
                        Ok(said) => {
                            hall.message = said.to_string();
                            let name = match said {
                                "Saved" => "saved",
                                "Opened" => "opened",
                                _ => "",
                            };
                            if !name.is_empty() {
                                effects.push(event(name, vec![json!(slot)]));
                            }
                        }
                        Err(err) => {
                            hall.message = err.clone();
                            effects.push(trouble(err));
                        }
                    }
                } else {
                    effects.push(trouble(format!(
                        "Save slot {slot:?} won't do: use 1 to 40 letters, numbers, dashes or underscores"
                    )));
                }
            }
            "set_pace" => match args["pace"].as_f64() {
                Some(pace) if (0.1..=20.0).contains(&pace) => {
                    hall.pace = (pace * 100.0).round() as u32;
                }
                _ => effects.push(trouble(format!(
                    "The pace can't be {}: use 0.1 to 20 beats a second",
                    args["pace"]
                ))),
            },
            _ => {}
        }
        self.redraw(&mut effects)?;
        let mut out = json!({"effects": effects});
        if let Some(fields) = answer.as_object() {
            for (name, field) in fields {
                out[name] = field.clone();
            }
        }
        Ok(out)
    }

    fn set_puzzle(&mut self, args: &Value) -> Result<Value, TooFine> {
        let mut effects = Vec::new();
        let number = args["number"]
            .as_f64()
            .filter(|n| n.fract() == 0.0 && (0.0..=9999.0).contains(n));
        let Some(number) = number else {
            return Ok(json!({"effects": [trouble(format!(
                "There's no puzzle {}: use a whole number, 0 to 9999", args["number"]
            ))]}));
        };
        let from = match &self.stage {
            Stage::Open(hall) => hall.view.from,
            _ => 0,
        };
        match read_variant(&self.records, Some(number as u32)) {
            Ok(Some(model)) => {
                let mut hall = Hall::new(model);
                hall.view.from = from.min(hall.model.observers.len() - 1);
                hall.unsaved = true;
                hall.tell(0..hall.run.accepted(), &mut effects);
                self.stage = Stage::Open(Box::new(hall));
                self.shown.redraw();
                self.redraw(&mut effects)?;
            }
            Ok(None) => effects.push(trouble(
                "There's no exhibit in this scene: add Relativity exhibit to an actor",
            )),
            Err(problems) => effects.extend(problems.iter().map(|p| trouble(&p.text))),
        }
        Ok(json!({"effects": effects}))
    }

    /// The editor's panel: reads the project as it stands, runs nothing.
    fn check(&self, host: &Host, args: &Value) -> Result<Value, TooFine> {
        let number = args["puzzle"].as_u64().map(|n| n as u32);
        match read_variant(&args["$project"]["records"], number) {
            Ok(None) => {
                let problem = Problem {
                    actor: None,
                    text: "There's no exhibit in this scene: add Relativity exhibit to an actor"
                        .into(),
                };
                host.info(&problem.text);
                Ok(json!({
                    "ok": false,
                    "problems": [problem.text],
                    "picture": picture::problems(&[problem]),
                }))
            }
            Err(problems) => {
                for problem in &problems {
                    host.warn(&problem.text);
                }
                Ok(json!({
                    "ok": false,
                    "problems": problems.iter().map(|p| &p.text).collect::<Vec<_>>(),
                    "picture": picture::problems(&problems),
                }))
            }
            Ok(Some(model)) => {
                let reviews = (model.questions.iter())
                    .map(|q| puzzle::review(&model, q))
                    .collect::<Result<Vec<_>, TooFine>>()?;
                let lines = picture::lines(&model, &reviews);
                for (line, wrong) in &lines {
                    if *wrong {
                        host.warn(line);
                    } else {
                        host.info(line);
                    }
                }
                Ok(json!({
                    "ok": !lines.iter().any(|(_, wrong)| *wrong),
                    "puzzle": model.variant,
                    "digest": model.digest,
                    "flashes": model.lamps.iter().map(|lamp| json!({
                        "lamp": lamp.name,
                        "beats": lamp.flashes.iter().map(|t| t.approx()).collect::<Vec<_>>(),
                    })).collect::<Vec<_>>(),
                    "questions": reviews.iter().map(|found| json!({
                        "title": found.title,
                        "answer": found.answer,
                        "from_beat": found.settles.known.map(|(at, _)| at.approx()),
                        "notes": found.notes,
                        "wrong": found.wrong,
                    })).collect::<Vec<_>>(),
                    "picture": picture::chart(&model, &lines)?,
                }))
            }
        }
    }
}

impl Relativity {
    /// The panel's look at the scene's space: what is there, in numbers a
    /// creator can plan with.
    fn check_trip(&self, host: &Host, args: &Value) -> Value {
        let found = match setup::read(&args["$project"]["records"]) {
            Ok(Some(found)) => found,
            Ok(None) => {
                let problem = Problem {
                    actor: None,
                    text: "There's no space in this scene: add a Space with signals to an actor"
                        .into(),
                };
                host.info(&problem.text);
                return json!({
                    "ok": false,
                    "problems": [problem.text],
                    "picture": picture::problems(&[problem]),
                });
            }
            Err(problems) => {
                for problem in &problems {
                    host.warn(&problem.text);
                }
                let sheet = picture::problems(&problems);
                let problems: Vec<&str> = problems.iter().map(|p| p.text.as_str()).collect();
                return json!({"ok": false, "problems": problems, "picture": sheet});
            }
        };
        let lines = space::report::lines(&found);
        for line in &lines {
            host.info(line);
        }
        let sheet = picture::space(&found, &lines);
        json!({"ok": true, "lines": lines, "picture": sheet})
    }
}

impl Plugin for Relativity {
    fn start(_host: &Host) -> Result<Self, Error> {
        Ok(Relativity::default())
    }

    fn call_json(&mut self, host: &Host, op: &str, args: Value) -> Result<Value, Error> {
        let effects = |effects: Vec<Value>| {
            if effects.is_empty() {
                Value::Null
            } else {
                json!({"effects": effects})
            }
        };
        match op {
            "world.start" => self.begin(host, &args).map(effects).map_err(fine),
            "world.stop" => {
                let mut left = Vec::new();
                if let Stage::Open(hall) = &self.stage
                    && hall.model.autosave
                    && hall.unsaved
                    && let Err(err) = hall.save(host, &hall.model.slot)
                {
                    left.push(trouble(err));
                }
                if let Some(mut play) = self.play.take()
                    && let Err(err) = play.save_left(host)
                {
                    left.push(trouble(err));
                }
                self.stage = Stage::Empty;
                self.shown.forget();
                Ok(effects(left))
            }
            "world.save" => Ok(json!({"state": match &self.stage {
                Stage::Open(hall) => json!({
                    "records": self.records,
                    "run": hall.run.save(&hall.model, &hall.view),
                    "running": hall.view.running,
                    "pace": hall.pace,
                    "message": hall.message,
                }),
                _ => json!({"records": self.records}),
            }, "trip": self.play.as_ref().map(|p| p.voyage.save(&p.setup))})),
            "world.restore" => {
                let state = &args["state"];
                self.records = state["records"].clone();
                self.shown.forget();
                let variant = state["run"]["variant"].as_u64().map(|n| n as u32);
                self.open(variant);
                let mut out = Vec::new();
                if let Stage::Open(hall) = &mut self.stage
                    && let Ok(save) = serde_json::from_value::<Save>(state["run"].clone())
                {
                    match Run::open(&hall.model, &save) {
                        Ok((run, view)) => {
                            hall.run = run;
                            hall.view = view;
                            hall.view.running = state["running"] == true;
                            hall.pace = state["pace"].as_u64().unwrap_or(100) as u32;
                            hall.message = state["message"].as_str().unwrap_or_default().into();
                        }
                        Err(err) => out.push(trouble(err)),
                    }
                }
                self.redraw(&mut out).map_err(fine)?;
                self.launch(host, false, &mut out);
                if let Some(play) = &mut self.play
                    && let Ok(save) = serde_json::from_value(state["trip"].clone())
                {
                    match Voyage::open(&play.setup, save) {
                        Ok(voyage) => play.voyage = voyage,
                        Err(err) => out.push(trouble(err)),
                    }
                }
                Ok(effects(out))
            }
            "hook.keep_beat" => {
                let dt = args["dt"].as_f64().unwrap_or(0.0);
                let mut out = self.step(host, dt);
                if let Some(play) = &mut self.play {
                    play.step(host, dt, &mut out);
                }
                Ok(effects(out))
            }
            "hook.show_hall" => {
                let mut out = Vec::new();
                // Full speed for a change the player made, thirty a second
                // for the beat going on, and fewer in a crowd.
                let due = match &self.stage {
                    Stage::Open(hall) => {
                        let crowd = hall.model.observers.len().max(3) as f64 / 3.0;
                        !hall.view.running || hall.since_frame >= FRAME * crowd
                    }
                    _ => false,
                };
                if due {
                    self.redraw(&mut out).map_err(fine)?;
                }
                if let Some(play) = &mut self.play {
                    play.draw(&args["view"], &mut out);
                }
                Ok(effects(out))
            }
            "check" => self.check(host, &args).map_err(fine),
            "check_trip" => Ok(self.check_trip(host, &args)),
            op if play::ACTIONS.contains(&op) => {
                let mut out = Vec::new();
                let done = match &mut self.play {
                    Some(play) => play.act(host, op, &args, &mut out),
                    None => Err(
                        "There's no trip in this scene: add a Space with signals to an actor, or fix the one here".into(),
                    ),
                };
                if let Err(err) = done {
                    out.push(trouble(err));
                }
                Ok(effects(out))
            }
            op if ACTIONS.contains(&op) => self.act(host, op, &args).map_err(fine),
            op => {
                let trip = match &self.play {
                    Some(play) => play.read(op, &args),
                    None => play::nothing(op).map(Ok),
                };
                let answer = trip.or_else(|| match &self.stage {
                    Stage::Open(hall) => hall.read(op, &args),
                    _ => nothing(op).map(Ok),
                });
                match answer {
                    Some(Ok(value)) => Ok(json!({"value": value})),
                    Some(Err(err)) => Err(Error::bad_argument(err)),
                    None => Err(Error::unsupported(op)),
                }
            }
        }
    }
}

/// What an open question comes to for a creator's own test: never shown to a
/// player.
pub fn solution(model: &Model, question: usize) -> Option<(usize, Ratio)> {
    let asked = model.questions.get(question)?;
    let found = puzzle::settles(model, asked).ok()?;
    let (choice, at) = match (found.known, found.end) {
        (Some((at, choice)), _) => (choice, at),
        (None, Verdict::CantKnow) => (Choice::CantKnow, model.length),
        _ => return None,
    };
    debug_assert!(asked.ask != Ask::ClockAhead || asked.other.is_some());
    let number = choices(model, asked)
        .iter()
        .position(|(c, _)| *c == choice)?;
    Some((number + 1, at))
}

export_plugin!(Relativity);
