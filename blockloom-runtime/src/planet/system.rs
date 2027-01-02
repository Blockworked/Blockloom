//! The star system that moves a running project's planets
//! (`blockloom_core::celestial`).
//!
//! [`Stars`] is its one owner, in the world with the authority. Each fixed
//! step it lets one tick go by, and only then is the sky taken from it, so
//! the picture, the pull and the blocks of a step all see that one moment.
//! Everybody else asks [`Planets`], which a world that follows fills from
//! what it is told.

use super::Planets;
use crate::bridge;
use crate::engine::{Engine, PendingEffects};
use crate::simulation::SimStep;
use crate::verbs::calls;
use bevy::prelude::*;
use blockloom_core::celestial::kernel::motion::{Answer, Epoch, Mover};
use blockloom_core::celestial::kernel::run::{Beat, Change, Command, Run};
use blockloom_core::celestial::kernel::save::Unfit;
use blockloom_core::celestial::kernel::time;
use blockloom_core::celestial::sense::{About, Heard, Pace};
use blockloom_core::celestial::view::{self, Ask, Kind, Report};
use blockloom_core::celestial::{self, System};
use blockloom_protocol::RuntimeMessage;
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// Pairs of bodies looked at in one tick at most, some 2 ms of work. What
/// doesn't fit makes time go slower and leaves nothing out.
const CAP: u64 = 150_000;
/// Fixed steps between two writes of where it has got to.
const WRITE_EVERY: u32 = 120;
/// Beats that may wait for the living world before the system waits too.
const WAITING: usize = 128;
/// Frames between two reports to the editor.
const REPORT_EVERY: u32 = 8;
/// Who blocks and the editor ask as.
const BLOCKS: &str = "blocks";
const EDITOR: &str = "editor";

/// The run, where whoever asks for a body can read it.
#[derive(Clone)]
struct Shared(Arc<RwLock<Run>>);

impl Shared {
    fn read(&self) -> RwLockReadGuard<'_, Run> {
        self.0.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> RwLockWriteGuard<'_, Run> {
        self.0.write().unwrap_or_else(|e| e.into_inner())
    }
}

/// Looking through this moves nothing.
impl Mover for Shared {
    fn generation(&self) -> u64 {
        self.read().generation()
    }

    fn bodies(&self) -> Vec<String> {
        self.read().bodies()
    }

    fn sample(&self, body: &str, epoch: Epoch) -> Answer {
        self.read().sample(body, epoch)
    }
}

/// What a run belongs to: a save, or the document of a stopped project.
#[derive(Debug, Clone, PartialEq)]
enum Key {
    Play { project: String, save: u64 },
    Stopped { document: u64, ahead: u64 },
}

struct Open {
    run: Shared,
    system: Arc<System>,
    /// How many runs of this save began from the start.
    life: u64,
    saves: bool,
    /// Steps of its clock that somebody asked for at once.
    owed: i64,
    /// How fast it got to lately.
    reached: f64,
    /// Events seen so far, and the last one in words.
    happened: u64,
    news: String,
    seen_event: Option<(i64, u64)>,
    since_write: u32,
    work: u64,
    /// The first beat the living world may not have heard of.
    fed: i64,
}

/// Whether the system says how much time goes by in the living world. It
/// still does while it can't run: no time goes by then.
pub(crate) fn keeps_time(project: &blockloom_core::project::Project) -> bool {
    let system = project.celestial.as_ref();
    system.is_some_and(|s| s.on && s.calendar && !s.regions.is_empty())
}

#[derive(Resource, Default)]
pub struct Stars {
    key: Option<Key>,
    open: Option<Open>,
    /// Why there is none though there should be.
    pub trouble: String,
    /// Something was asked of it that the editor should see at once.
    news: bool,
    /// What the panel should read about that: why it was not done, or why
    /// this run began from the start.
    answer: String,
    /// The highest generation anybody has heard of.
    generation: u64,
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<Stars>()
        .add_systems(
            Update,
            ready
                .after(crate::world::rebuild_world)
                .before(super::stand),
        )
        .add_systems(
            FixedUpdate,
            (ready, obey, step)
                .chain()
                .after(SimStep::Lifetimes)
                .before(super::turn)
                .in_set(crate::world::SimulationSet),
        )
        .add_systems(Last, tell_watch);
}

fn complain(actor: &str, message: impl Into<String>) {
    bridge::send(&RuntimeMessage::Error {
        actor: actor.to_string(),
        message: message.into(),
    });
}

impl Stars {
    /// The next beat the living world hasn't heard of, and how long it was
    /// in milliseconds.
    pub(crate) fn next_beat(&self) -> Option<(Beat, u64)> {
        let open = self
            .open
            .as_ref()
            .filter(|o| !o.system.regions.is_empty())?;
        let run = open.run.read();
        let beat = run.beats().iter().find(|b| b.number >= open.fed)?.clone();
        Some((beat, (open.system.beat * 1000.0).round() as u64))
    }

    pub(crate) fn heard_of(&mut self, number: i64) {
        if let Some(open) = &mut self.open {
            open.fed = number + 1;
        }
    }

    /// What one beat is to each region: who says so, where, and the fields.
    pub(crate) fn words(&self, beat: &Beat) -> Vec<(String, String, Vec<(String, i64)>)> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        (open.system.regions.iter())
            .map(|region| {
                let got = beat.posts.get(&region.post).copied().unwrap_or_default();
                let shade = if got.clear > 0.0 {
                    1.0 - got.light / got.clear
                } else {
                    0.0
                };
                let mut fields = vec![
                    (region.light.clone(), got.light),
                    (region.shade.clone(), shade * 1000.0),
                ];
                if let Some(warm) = beat.warm.get(&region.post) {
                    fields.push((region.warmth.clone(), warm * 100.0));
                }
                let fields = (fields.into_iter())
                    .filter(|(name, _)| !name.is_empty())
                    .map(|(name, v)| (name, v.round() as i64))
                    .collect();
                let from = format!("{}-{}-{}", celestial::SENDER, open.life, region.region);
                (from, region.region.clone(), fields)
            })
            .collect()
    }

    /// Lets go of it. What a run was at is written down first.
    fn close(&mut self, engine: &mut Engine) {
        if let Some(open) = self.open.take() {
            self.generation = self.generation.max(open.run.read().generation());
            if matches!(&self.key, Some(Key::Play { save, .. }) if *save == engine.save_serial) {
                open.write(engine);
            }
        }
        self.key = None;
        self.trouble.clear();
        self.answer.clear();
    }

    /// Begins one from the start, or goes on where the save was.
    fn begin(&mut self, engine: &mut Engine, fresh: bool) -> Result<(), String> {
        let project = &engine.project;
        celestial::validate(project)?;
        let Some(system) = celestial::resolved(project) else {
            return Ok(());
        };
        let system = Arc::new(system);
        let grounded = celestial::grounded(project);
        let playing = engine.running;
        let kept = (engine.save_data.celestial.as_ref())
            .filter(|_| playing && !fresh && system.saves)
            .cloned();
        let mut found = None;
        if let Some(kept) = kept {
            match Run::restore(system.clone(), grounded.clone(), *kept) {
                Ok(run) => found = Some(run),
                Err(Unfit::Another) => {
                    engine.save_data.celestial_before = engine.save_data.celestial.take();
                    self.answer = "Started over: the system was changed since it was saved".into();
                    bridge::send(&RuntimeMessage::Say {
                        actor: String::new(),
                        text: "The star system was changed since it was saved, so it starts over"
                            .into(),
                    });
                }
                Err(why) => {
                    return Err(format!(
                        "{why}. Use 'start over the star system' to begin it again"
                    ));
                }
            }
        }
        let goes_on = found.is_some();
        if let Some(run) = &mut found {
            // Nobody comes back to a sky that races or stands still because
            // it did when they left.
            run.set_speed(system.speed);
            run.pause(false);
        }
        let mut run = match found {
            Some(run) => run,
            None => Run::new(system.clone(), grounded)?,
        };
        run.catch_up();
        if playing && !goes_on {
            engine.save_data.celestial_runs += 1;
        }
        // Somebody may have seen changes that were never written down.
        let before = if goes_on {
            run.generation() | 0xffff
        } else {
            0
        };
        run.follow_on(self.generation.max(before));
        self.generation = run.generation();
        let mut open = Open {
            life: engine.save_data.celestial_runs,
            saves: playing && system.saves,
            owed: 0,
            reached: f64::from(run.speed()),
            happened: 0,
            news: String::new(),
            seen_event: None,
            since_write: 0,
            work: 0,
            fed: 0,
            run: Shared(Arc::new(RwLock::new(run))),
            system,
        };
        open.look();
        self.open = Some(open);
        Ok(())
    }

    /// What goes to everybody beside where the bodies are.
    fn heard(&self) -> Option<Heard> {
        let open = self.open.as_ref()?;
        let run = open.run.read();
        Some(Heard {
            generation: run.generation(),
            pace: open.pace(&run),
            bodies: about(&run),
        })
    }
}

/// What there is to know of each body now.
fn about(run: &Run) -> Vec<About> {
    let now = run.fine_now();
    (run.present().into_iter())
        .map(|(entry, matter)| About {
            id: entry.body.id.clone(),
            name: entry.body.name.clone(),
            mass: matter.mass,
            radius: matter.radius,
            color: entry.body.color,
            shine: (entry.course.as_ref())
                .and_then(|c| c.at(now).or_else(|| c.until(now)))
                .map(|s| [s.power, matter.radius, s.heat]),
            warm: (run.climate(&entry.body.id)).map_or_else(Vec::new, |c| c.warm.clone()),
        })
        .collect()
}

impl Open {
    fn pace(&self, run: &Run) -> Pace {
        Pace {
            speed: run.speed(),
            reached: (self.reached * 100.0).round() / 100.0,
            paused: run.paused(),
            stopped: run.halted().map_or(String::new(), |h| h.why.clone()),
            news: self.news.clone(),
            happened: self.happened,
            beat: run.beats().back().map_or(0, |b| b.number),
        }
    }

    /// Takes note of what happened since the last look.
    fn look(&mut self) {
        let run = self.run.read();
        // Events of one moment go by how many of them there were.
        let mut here = (i64::MIN, 0);
        let mut last = None;
        for event in run.events() {
            here = if event.at == here.0 {
                (event.at, here.1 + 1)
            } else {
                (event.at, 1)
            };
            if self.seen_event.is_none_or(|seen| here > seen) {
                self.happened += 1;
                last = Some((here, view::say(&run, &event.what)));
            }
        }
        if let Some((at, say)) = last {
            (self.seen_event, self.news) = (Some(at), say);
        }
    }

    fn write(&self, engine: &mut Engine) {
        if !self.saves {
            return;
        }
        let kept = self.run.read().keep();
        if (engine.save_data.celestial.as_deref()) == Some(&kept) {
            return;
        }
        engine.save_data.celestial = Some(Box::new(kept));
        if let Err(why) = crate::world::persist_save_data(engine) {
            complain("", format!("The star system couldn't be saved: {why}"));
        }
    }

    fn report(&self, kind: Kind) -> Report {
        let run = self.run.read();
        Report {
            owed: time::seconds(self.owed),
            work: self.work,
            ..view::report(&run, self.pace(&run), kind)
        }
    }
}

/// Has the right one open before anybody takes the sky.
pub(super) fn ready(
    mut stars: ResMut<Stars>,
    mut planets: ResMut<Planets>,
    mut engine: NonSendMut<Engine>,
    following: Option<Res<crate::server::Following>>,
) {
    // A world that follows is told.
    let tells = if engine.running {
        engine.authority
    } else {
        following.is_none() || !engine.starting
    };
    let wanted = (tells && celestial::used(&engine.project)).then(|| {
        if engine.running {
            Key::Play {
                project: engine.project.id.clone(),
                save: engine.save_serial,
            }
        } else {
            Key::Stopped {
                document: engine.document,
                ahead: engine.system_watch.ahead.to_bits(),
            }
        }
    });
    // The one it follows says where everybody is, and nobody else does.
    if engine.running && !tells && planets.led() != celestial::used(&engine.project) {
        planets.led_by(None, None);
        if celestial::used(&engine.project) {
            planets.lost = Some("the game's own world hasn't told yet".into());
        }
    }
    if stars.key == wanted {
        return;
    }
    stars.close(&mut engine);
    stars.key = wanted;
    if stars.key.is_none() {
        planets.led_by(None, None);
        return;
    }
    if let Err(why) = stars.begin(&mut engine, false) {
        if engine.running {
            complain("", format!("The star system can't run: {why}"));
        }
        stars.trouble = why;
    }
    if !engine.running {
        look_ahead(&mut stars, engine.system_watch.ahead);
    }
    stars.show(&mut planets);
    planets.report = None;
}

/// Lets a stopped project's system go by on its own for a look. Nothing of
/// it stays.
fn look_ahead(stars: &mut Stars, seconds: f64) {
    let Some(open) = &mut stars.open else { return };
    let Some(steps) = time::step(seconds).filter(|s| *s > 0) else {
        return;
    };
    let went = open.run.write().go(steps, CAP * 200);
    open.look();
    if went.steps < went.wanted && open.run.read().halted().is_none() {
        stars.trouble = format!(
            "That is too far ahead to show: this is {} seconds in",
            time::seconds(went.steps).round()
        );
    }
}

impl Stars {
    /// Puts it in charge of where the planets are.
    fn show(&self, planets: &mut Planets) {
        match &self.open {
            Some(open) => {
                let run = Arc::new(open.run.clone());
                planets.led_by(Some((run, open.run.read().epoch())), self.heard());
            }
            None => {
                planets.led_by(None, None);
                planets.lost = Some(self.trouble.clone());
            }
        }
    }

    fn report(&self, forecast: bool) -> Report {
        let kind = if forecast {
            Kind::Forecast
        } else {
            Kind::Played
        };
        let (trouble, answer) = (self.trouble.clone(), self.answer.clone());
        match &self.open {
            Some(open) => Report {
                trouble,
                answer,
                ..open.report(kind)
            },
            None => Report {
                trouble,
                answer,
                kind,
                ..Report::default()
            },
        }
    }
}

/// Has the editor see how it goes, now and then, or at once when something
/// was asked of it. A built game has nobody to show it to.
fn tell_watch(
    mut stars: ResMut<Stars>,
    mut planets: ResMut<Planets>,
    engine: NonSend<Engine>,
    mut since: Local<u32>,
) {
    *since += 1;
    if !engine.system_watch.on || stars.key.is_none() {
        return;
    }
    let asked = std::mem::take(&mut stars.news);
    // What is stopped stays as it is.
    let due = asked || planets.report.is_none() && !engine.running;
    if due || engine.running && *since >= REPORT_EVERY {
        *since = 0;
        planets.report = Some(Box::new(stars.report(!engine.running)));
    }
}

fn number(args: &[serde_json::Value], k: usize) -> Option<f64> {
    args.get(k)?.as_f64().filter(|v| v.is_finite())
}

fn word(args: &[serde_json::Value], k: usize) -> &str {
    args.get(k).and_then(|a| a.as_str()).unwrap_or_default()
}

/// Does what blocks and the editor asked for, in the order they did.
fn obey(
    mut stars: ResMut<Stars>,
    mut planets: ResMut<Planets>,
    mut engine: NonSendMut<Engine>,
    effects: Res<PendingEffects>,
) {
    if !engine.running || !engine.authority {
        engine.system_asks.clear();
        return;
    }
    let mut asked: Vec<(String, Ask)> = Vec::new();
    let mut changes: Vec<(String, Change)> = Vec::new();
    let any = effects.0.iter().any(|e| {
        matches!(e, blockloom_core::vm::Effect::Verb { verb, .. } if verb.starts_with("system_"))
    });
    if any {
        let used = celestial::used(&engine.project);
        let named = |name: &str| {
            let open = stars.open.as_ref()?;
            let run = open.run.read();
            let found = (run.present().into_iter())
                .find(|(e, _)| e.body.id == name || e.body.name.eq_ignore_ascii_case(name.trim()));
            found.map(|(e, _)| e.body.id.clone())
        };
        let body = |actor: &str, name: &str| {
            let found = named(name);
            if found.is_none() {
                complain(
                    actor,
                    if used {
                        format!(
                            "There is no body {name} in the star system now: use a name from its panel"
                        )
                    } else {
                        "This project has no star system: turn one on in the Star system panel"
                            .into()
                    },
                );
            }
            found
        };
        for (actor, args) in calls(&effects, "system_speed") {
            if let Some(times) = number(args, 0) {
                asked.push((
                    actor.into(),
                    Ask::Speed(times.clamp(0.0, 1e5).round() as u32),
                ));
            }
        }
        for (actor, args) in calls(&effects, "system_pause") {
            let ask = match word(args, 0) {
                "resume" => Ask::Pause(false),
                "start over" => Ask::StartOver,
                _ => Ask::Pause(true),
            };
            asked.push((actor.into(), ask));
        }
        for (actor, args) in calls(&effects, "system_step") {
            if let Some(seconds) = number(args, 0) {
                asked.push((actor.into(), Ask::Step(seconds)));
            }
        }
        for (actor, args) in calls(&effects, "system_change") {
            let (Some(id), Some(value)) = (body(actor, word(args, 1)), number(args, 2)) else {
                continue;
            };
            let change = if word(args, 0) == "mass" {
                Change::Mass {
                    body: id,
                    kilograms: value,
                }
            } else {
                Change::Power {
                    body: id,
                    watts: value,
                }
            };
            changes.push((actor.into(), change));
        }
        for (actor, args) in calls(&effects, "system_push") {
            let by = [1, 2, 3].map(|k| number(args, k).unwrap_or(0.0));
            if let Some(body) = body(actor, word(args, 0)) {
                changes.push((actor.into(), Change::Push { body, by }));
            }
        }
        for (actor, args) in calls(&effects, "system_remove") {
            if let Some(body) = body(actor, word(args, 0)) {
                changes.push((actor.into(), Change::Remove { body }));
            }
        }
        if !used {
            for (actor, _) in asked.drain(..) {
                complain(
                    &actor,
                    "This project has no star system: turn one on in the Star system panel",
                );
            }
        }
    }
    let from_editor = std::mem::take(&mut engine.system_asks);
    let news = !(asked.is_empty() && changes.is_empty() && from_editor.is_empty());
    for (actor, ask) in asked {
        if let Err(why) = stars.ask(&mut engine, ask) {
            complain(&actor, why);
        }
    }
    for (actor, change) in changes {
        if let Err(why) = stars.change(BLOCKS, None, change) {
            complain(&actor, why);
        }
    }
    for ask in from_editor {
        let done = match ask {
            Ask::Change { seen, change } => stars.change(EDITOR, Some(seen), change),
            ask => stars.ask(&mut engine, ask),
        };
        stars.answer = match done {
            Ok(()) => String::new(),
            Err(why) => {
                complain("", why.as_str());
                format!("Not done: {why}")
            }
        };
    }
    if news {
        if let Some(open) = &mut stars.open {
            open.look();
        }
        stars.news = true;
        stars.show(&mut planets);
    }
}

impl Stars {
    fn ask(&mut self, engine: &mut Engine, ask: Ask) -> Result<(), String> {
        if ask == Ask::StartOver {
            // What can't be read is only given up when somebody says so.
            if let Some(kept) = engine.save_data.celestial.take() {
                engine.save_data.celestial_before = Some(kept);
            }
            if let Some(open) = self.open.take() {
                self.generation = self.generation.max(open.run.read().generation());
            }
            self.trouble.clear();
            let begun = self.begin(engine, true);
            if let Err(why) = &begun {
                self.trouble = why.clone();
            }
            return begun;
        }
        let trouble = &self.trouble;
        let Some(open) = &mut self.open else {
            return Err(format!("The star system isn't running: {trouble}"));
        };
        let mut run = open.run.write();
        match ask {
            Ask::Pause(paused) => run.pause(paused),
            Ask::Speed(speed) => {
                run.set_speed(speed);
                open.reached = f64::from(run.speed());
            }
            Ask::Step(seconds) => {
                let steps = time::step(seconds).filter(|s| *s >= 0 && seconds <= 1e8);
                let steps = steps.ok_or("Move it on by 0 to 100 million seconds")?;
                open.owed = open.owed.saturating_add(steps);
            }
            Ask::StartOver | Ask::Change { .. } => {}
        }
        Ok(())
    }

    fn change(&mut self, from: &str, seen: Option<u64>, change: Change) -> Result<(), String> {
        let trouble = &self.trouble;
        let Some(open) = &mut self.open else {
            return Err(format!("The star system isn't running: {trouble}"));
        };
        let mut run = open.run.write();
        let command = Command {
            from: from.into(),
            number: run.next_number(from),
            seen,
            change,
        };
        run.command(&command)?;
        self.generation = run.generation();
        Ok(())
    }
}

/// Lets one tick go by.
fn step(mut stars: ResMut<Stars>, mut planets: ResMut<Planets>, mut engine: NonSendMut<Engine>) {
    // Whoever flies over is put down where they were a moment ago.
    let landing = engine.crossing.is_some() && engine.pending_scene.is_none();
    let held = engine.paused || engine.rebuild || engine.scene_start_pending || landing;
    if !engine.running || !engine.authority || held {
        return;
    }
    let rate = super::rate(&engine);
    let Some(open) = &mut stars.open else { return };
    let waiting = if open.system.regions.is_empty() {
        0
    } else {
        let run = open.run.read();
        run.beats().iter().filter(|b| b.number >= open.fed).count()
    };
    let went = {
        let mut run = open.run.write();
        if waiting > WAITING {
            None
        } else if open.owed > 0 {
            let went = run.go(open.owed, CAP);
            open.owed -= went.steps;
            if run.halted().is_some() {
                open.owed = 0;
            }
            Some(went)
        } else {
            Some(run.tick(rate, CAP))
        }
    };
    if let Some(went) = went {
        open.work = went.work;
        let lately = f64::from(rate) / f64::from(time::RATE);
        open.reached += (went.steps as f64 * lately - open.reached) * 0.1;
    } else {
        open.reached *= 0.9;
    }
    open.look();
    open.since_write += 1;
    if open.since_write >= WRITE_EVERY {
        open.since_write = 0;
        open.write(&mut engine);
    }
    let epoch = open.run.read().epoch();
    let heard = stars.heard();
    planets.goes_on(epoch, heard);
}
