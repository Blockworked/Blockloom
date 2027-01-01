//! Runs the project's living world (`blockloom_core::living`) inside a game:
//! moves its clock with the fixed step, gives it a slice of each one, keeps
//! it in the save the game is on, carries what blocks ask to it and what it
//! tells back, and has actors stand in for who is near.
//!
//! Only the world with the authority runs it. A LAN guest sees the actors
//! and hears the broadcasts like anything else of the host's, and is sent
//! nothing of the world itself.

pub(crate) mod bodies;
mod kept;
mod near;
mod shared;
#[cfg(test)]
mod tests;
pub(crate) mod watch;

use crate::bridge;
use crate::engine::{Engine, PendingEffects};
use crate::planet::system::{Stars, keeps_time};
use crate::simulation::{SimStep, is_authority};
use bevy::platform::time::Instant;
use bevy::prelude::*;
use blockloom_core::creature::body::Wardrobe;
use blockloom_core::creature::wardrobe;
use blockloom_core::living::provider::{Provider, Providers};
use blockloom_core::living::sense;
use blockloom_core::living::spec::{CommandSpec, RuleChanges, SavePolicy, StepSpec, TimePolicy};
use blockloom_core::living::state::Notice;
use blockloom_core::living::{Answer, World as LivingWorld};
use blockloom_core::vm::{Effect, Event};
use blockloom_protocol::RuntimeMessage;
use kept::Kept;
use near::Near;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

/// Seconds between notes of where the world has got to.
const MARK_EVERY: f64 = 5.0;
/// Seconds after which a whole new copy is due.
const COPY_EVERY: f64 = 120.0;
/// Seconds before another try when only a whole copy will do.
const RETRY: f64 = 10.0;
/// A step this many seconds after the one before means the machine slept or
/// the game was put away: that is time away, not play.
const ASLEEP: u64 = 30;
/// Beats of the star system told in one step at most, and the time for it.
const BEATS: usize = 64;
const BEAT_TIME: std::time::Duration = std::time::Duration::from_millis(1);
/// Answers kept, for actors that are long gone.
const ANSWERS: usize = 4096;

/// Rules written in Rust by engine plugins, for worlds that name them.
#[derive(Resource, Default)]
pub struct LivingProviders(pub Providers);

pub trait AddLivingRule {
    /// Adds code a living world's rules can run by its id. Call it from a
    /// module's `build`.
    fn add_living_rule(&mut self, provider: impl Provider + 'static) -> &mut Self;
}

impl AddLivingRule for App {
    fn add_living_rule(&mut self, provider: impl Provider + 'static) -> &mut Self {
        self.world_mut()
            .get_resource_or_init::<LivingProviders>()
            .0
            .add(provider);
        self
    }
}

/// Which save a world belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Key {
    project: String,
    branch: Option<String>,
    slot: String,
    serial: u64,
}

impl Key {
    fn of(engine: &Engine) -> Self {
        Self {
            project: engine.project.id.clone(),
            branch: engine.save_branch.clone(),
            slot: engine.save_slot.clone(),
            serial: engine.save_serial,
        }
    }

    fn matches(&self, engine: &Engine) -> bool {
        self.serial == engine.save_serial
            && self.slot == engine.save_slot
            && self.branch == engine.save_branch
            && self.project == engine.project.id
    }
}

/// The run's living world, if the project has one.
#[derive(Resource, Default)]
pub struct Living {
    /// The save it was opened for, also when that failed.
    key: Option<Key>,
    open: Option<Open>,
    /// Why it isn't running or can't be saved.
    pub trouble: String,
    /// What the last start had to put right.
    pub repaired: String,
    /// Actors of bodies whose world was closed, to take off the screen.
    left: Vec<String>,
    /// Looks a test makes up, instead of the project's own.
    #[cfg(test)]
    wardrobe: Option<Clothes>,
}

type Clothes = Arc<dyn Wardrobe + Send + Sync>;

struct Open {
    world: Arc<Mutex<LivingWorld>>,
    shared: Option<shared::Save>,
    kept: Kept,
    saves: SavePolicy,
    /// Time that passed and isn't a whole tick yet, in millionths of a
    /// fixed step, so a step that is no whole number of nanoseconds adds up.
    owed: u64,
    /// A world tick in the same.
    tick: u64,
    /// Fixed steps in a thousand seconds.
    rate: u64,
    near: Near,
    bodies: bodies::Bodies,
    wardrobe: Clothes,
    /// The machine's time and the time on the wall at the last step.
    last: Option<(std::time::Duration, i64)>,
    /// Why it last wouldn't take the star system's light.
    sunless: String,
    /// The last notice taken from the world.
    heard: u64,
    news: VecDeque<Notice>,
    since_mark: f64,
    since_copy: f64,
    /// The clock at the last mark: a world nothing happened to isn't noted.
    marked: i64,
}

pub(crate) fn lock(world: &Mutex<LivingWorld>) -> MutexGuard<'_, LivingWorld> {
    world.lock().unwrap_or_else(|e| e.into_inner())
}

/// The machine's own clock, for a server: its engine counts steps, and the
/// ones it was too busy or asleep for never come.
#[derive(Resource)]
pub(crate) struct MachineClock(Instant);

impl Default for MachineClock {
    fn default() -> Self {
        Self(Instant::now())
    }
}

/// The clock on the wall, in seconds.
fn wall() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

pub(crate) fn register_simulation(app: &mut App) {
    app.init_resource::<Living>()
        .init_resource::<watch::LivingReport>()
        .init_resource::<LivingProviders>()
        .add_systems(FixedLast, shared::finish.run_if(is_authority))
        .add_systems(
            FixedUpdate,
            (
                ready.in_set(SimStep::Timestep).run_if(is_authority),
                step.in_set(SimStep::Verbs).run_if(is_authority),
                bodies::stage
                    .after(SimStep::Lifetimes)
                    .before(SimStep::Common)
                    .before(crate::ai::approach::drive)
                    .in_set(crate::world::SimulationSet)
                    .run_if(is_authority),
                watch::report
                    .in_set(SimStep::FinishStep)
                    .run_if(is_authority),
            ),
        )
        .add_systems(
            FixedPostUpdate,
            bodies::measure
                .after(crate::dim3::record_poses)
                .run_if(is_authority),
        );
}

impl Living {
    fn current(&self, engine: &Engine) -> bool {
        self.key.as_ref().is_some_and(|key| key.matches(engine))
    }

    /// A block can change slots after the world opened for this step.
    pub(crate) fn world_for(&self, engine: &Engine) -> Option<&Arc<Mutex<LivingWorld>>> {
        self.world().filter(|_| self.current(engine))
    }

    pub(crate) fn world(&self) -> Option<&Arc<Mutex<LivingWorld>>> {
        self.open.as_ref().map(|open| &open.world)
    }

    /// Actors on screen, by who they stand in for, and how many had no room.
    #[cfg(test)]
    fn near(&self) -> Option<&Near> {
        self.open.as_ref().map(|open| &open.near)
    }

    /// Dresses everybody anew out of another wardrobe.
    #[cfg(test)]
    pub(crate) fn dress(&mut self, wardrobe: Clothes) {
        if let Some(open) = &mut self.open {
            self.left.extend(open.bodies.leave());
            open.wardrobe = wardrobe.clone();
        }
        self.wardrobe = Some(wardrobe);
    }

    #[cfg(test)]
    fn look_again(&mut self) {
        let open = self.open.as_mut().expect("it runs");
        open.near = Near::new(&lock(&open.world), false);
    }

    /// Writes the world down and lets go of it.
    fn close(&mut self) {
        if let Some(mut open) = self.open.take() {
            self.left.extend(open.bodies.leave());
            if open.saves == SavePolicy::Always {
                open.copy();
            }
            if let Err(why) = open.kept.finish() {
                report("", &why);
            }
        }
        self.key = None;
        self.trouble.clear();
        self.repaired.clear();
        sense::update(|sense| *sense = Default::default());
    }

    fn start(&mut self, engine: &mut Engine, providers: &Providers, fresh: bool) {
        self.key = Some(Key::of(engine));
        match open(engine, providers, fresh) {
            Ok((open, repaired)) => {
                #[cfg(test)]
                let open = match self.wardrobe.clone() {
                    Some(wardrobe) => Open { wardrobe, ..open },
                    None => open,
                };
                if !repaired.is_empty() {
                    report("", &repaired);
                }
                self.repaired = repaired;
                self.trouble.clear();
                sense::update(|sense| {
                    *sense = sense::LivingSense {
                        world: Some(open.world.clone()),
                        saved_tick: open.shared.as_ref().and_then(|s| s.saved_tick),
                        ..Default::default()
                    }
                });
                self.open = Some(open);
            }
            Err(why) => {
                report("", &why);
                if shared::configured(engine) {
                    engine.plugins.start_error = Some(why.clone());
                    engine.running = false;
                }
                sense::update(|sense| {
                    *sense = sense::LivingSense {
                        trouble: why.clone(),
                        ..Default::default()
                    }
                });
                self.trouble = why;
            }
        }
    }
}

impl Drop for Living {
    fn drop(&mut self) {
        self.close();
    }
}

fn report(actor: &str, message: &str) {
    bridge::send_here(&RuntimeMessage::Error {
        actor: actor.to_string(),
        message: message.to_string(),
    });
}

fn ticks_in(seconds: u64, tick_millis: u64) -> i64 {
    (seconds.saturating_mul(1000) / tick_millis).min(i64::MAX as u64) as i64
}

/// Opens the save's living world, or begins one where there is none.
fn open(engine: &mut Engine, providers: &Providers, fresh: bool) -> Result<(Open, String), String> {
    let spec = &engine.project.living;
    let (mut kept, found) = Kept::open(engine, providers, fresh)?;
    let reopening = found.is_some();
    let mut repaired = String::new();
    let mut world = match found {
        Some(opened) => {
            repaired = opened.repaired.unwrap_or_default();
            opened.world
        }
        None => LivingWorld::new(spec, providers).map_err(|problems| {
            let list: Vec<String> = problems
                .iter()
                .filter(|p| !p.warning)
                .map(ToString::to_string)
                .collect();
            format!("The living world can't start: {}", list.join("; "))
        })?,
    };
    world.check_materials(spec)?;
    let participant = world.take_participant();
    if spec.changes == RuleChanges::Adopt {
        world.adopt(spec).map_err(|problems| {
            let list: Vec<String> = problems.iter().map(ToString::to_string).collect();
            format!(
                "The living world can't take up its new rules: {}",
                list.join("; ")
            )
        })?;
    }
    let tick_millis = u64::from(world.spec().clock.tick_millis.max(1));
    let gone = world.see(wall());
    world.away(ticks_in(gone as u64, tick_millis));
    let saves = spec.saves;
    if saves == SavePolicy::Always {
        // The first copy, or one that holds the new rules and time away.
        let lines = world.take_log();
        kept.copy(lines, &mut world);
    }
    let flat = engine.project.world.mode == blockloom_core::scene::Mode::TwoD;
    let near = Near::new(&world, flat);
    let rate =
        blockloom_core::living::spec::Clock::fixed_millihertz(engine.project.world.fixed_rate);
    let owed = participant.as_ref().map_or(0, |p| p.remainder);
    if owed >= tick_millis * rate {
        return Err("Invalid saved step fraction: restore a matching material checkpoint".into());
    }
    let shared = shared::begin(engine, &world, reopening, participant.as_deref())?;
    Ok((
        Open {
            shared,
            // What it told before was told to somebody else.
            heard: world.state().noticed,
            marked: world.clock(),
            world: Arc::new(Mutex::new(world)),
            kept,
            saves,
            owed,
            tick: tick_millis * rate,
            rate,
            near,
            bodies: Default::default(),
            wardrobe: wardrobe::open(engine.project_dir.as_deref()),
            last: None,
            sunless: String::new(),
            news: VecDeque::new(),
            since_mark: 0.0,
            since_copy: 0.0,
        },
        repaired,
    ))
}

impl Open {
    /// Writes the whole world down as it is.
    fn copy(&mut self) {
        let mut world = lock(&self.world);
        world.see(wall());
        let lines = world.take_log();
        self.kept.copy(lines, &mut world);
        self.since_copy = 0.0;
        self.since_mark = 0.0;
        self.marked = world.clock();
    }

    /// The time since the last step, however many steps a frame has. The
    /// frame's own length would count once for each of them.
    fn since(&mut self, now: std::time::Duration, wall: i64) -> std::time::Duration {
        let (last, last_wall) = self.last.replace((now, wall)).unwrap_or((now, wall));
        let passed = now.saturating_sub(last);
        // Some machines stop their clock while they sleep.
        let gone = passed.as_secs().max((wall - last_wall).max(0) as u64);
        if gone < ASLEEP {
            return passed;
        }
        let mut world = lock(&self.world);
        let tick_millis = u64::from(world.spec().clock.tick_millis.max(1));
        world.see(wall);
        world.away(ticks_in(gone, tick_millis));
        std::time::Duration::ZERO
    }

    /// Moves the clock and does what there is time for.
    fn go(
        &mut self,
        engine: &Engine,
        passed: u64,
        playing: bool,
        profiler: Option<&mut crate::profile::Profiler>,
    ) {
        let mut world = lock(&self.world);
        self.owed += passed;
        let ticks = self.owed / self.tick;
        self.owed %= self.tick;
        if ticks > 0 {
            world.pass_fixed(ticks as i64);
        }
        if world.settled() && ticks == 0 {
            return;
        }
        let budget = std::time::Duration::from_micros(world.limits().step_micros.into());
        let before = world.tick();
        let start = Instant::now();
        let sites = match &self.shared {
            Some(owner) if playing && world.behind() > 0 => owner.sites(engine, &world),
            _ => Ok(None),
        };
        world.run_fixed_at_sites(playing, sites, |done| done == 0 || start.elapsed() < budget);
        if let Some(profiler) = profiler {
            profiler.living_step(&world, before, start.elapsed());
        }
    }

    /// Tells the world what light and warmth its regions got from the star
    /// system, a beat at a time, and lets that much time go by when the
    /// system keeps its clock. The world remembers which beats it had, so
    /// one that comes twice after a crash counts once.
    fn feed(
        &mut self,
        engine: &Engine,
        stars: &mut Stars,
        mut profiler: Option<&mut crate::profile::Profiler>,
    ) {
        let start = Instant::now();
        for _ in 0..BEATS {
            if start.elapsed() > BEAT_TIME || !lock(&self.world).settled() {
                return;
            }
            let Some((beat, long)) = stars.next_beat() else {
                return;
            };
            let mut new = false;
            for (from, region, fields) in stars.words(&beat) {
                let steps = (fields.into_iter())
                    .map(|(field, value)| StepSpec::Set {
                        field,
                        of: String::new(),
                        value: value.to_string(),
                    })
                    .collect();
                let answer = lock(&self.world).ask(CommandSpec {
                    from,
                    number: beat.number as u64,
                    region,
                    steps,
                    ..CommandSpec::default()
                });
                match answer {
                    Answer::Did(_) => new = true,
                    Answer::Again(_) | Answer::Reused | Answer::Expired => {}
                    Answer::Invalid(why) => {
                        // Comes again next step, and is said once.
                        if self.sunless != why {
                            report(
                                "",
                                &format!(
                                    "The living world doesn't take the star system's light: {why}"
                                ),
                            );
                            self.sunless = why;
                        }
                        return;
                    }
                }
            }
            self.sunless.clear();
            stars.heard_of(beat.number);
            if new && keeps_time(&engine.project) {
                self.go(engine, long * self.rate, true, profiler.as_deref_mut());
            }
        }
    }

    /// Tells the game one thing a step, so everything that hears it can ask
    /// what it was about.
    fn tell(&mut self, engine: &mut Engine) {
        {
            let world = lock(&self.world);
            if world.state().noticed != self.heard {
                let (new, _) = world.notices_since(self.heard);
                self.heard = world.state().noticed;
                self.news.extend(new);
            }
        }
        let Some(notice) = self.news.pop_front() else {
            return;
        };
        let world = lock(&self.world);
        let s = world.state();
        let about = (
            s.tables.regions.get(notice.region).short().to_string(),
            notice
                .them
                .map(|who| s.entities[who as usize].id.short().to_string())
                .unwrap_or_default(),
        );
        drop(world);
        sense::update(|sense| sense.news = about);
        engine.fire(Event::Message(notice.message));
    }

    /// Writes down what was accepted at once, and where the world is now
    /// and then.
    fn write(&mut self, passed: std::time::Duration) {
        if self.saves != SavePolicy::Always {
            let lines = lock(&self.world).take_log();
            #[cfg(not(target_arch = "wasm32"))]
            self.kept.hold(lines);
            #[cfg(target_arch = "wasm32")]
            drop(lines);
            return;
        }
        self.since_mark += passed.as_secs_f64();
        self.since_copy += passed.as_secs_f64();
        let mut world = lock(&self.world);
        let mut lines = world.take_log();
        // A slow disk is given time rather than more to do.
        let ready = !self.kept.busy();
        if ready && self.since_mark >= MARK_EVERY && world.clock() != self.marked {
            world.see(wall());
            lines.push(world.mark(false));
            self.marked = world.clock();
            self.since_mark = 0.0;
        }
        let old = self.since_copy >= COPY_EVERY && (self.kept.noted() || !lines.is_empty());
        let again = self.since_copy >= RETRY && self.kept.needs_copy();
        if ready && old || again || self.kept.full() {
            world.see(wall());
            self.kept.copy(lines, &mut world);
            self.since_copy = 0.0;
        } else if !lines.is_empty() {
            self.kept.note(lines);
        }
    }

    /// Everything blocks and scripts asked this step, in order.
    fn ask(&mut self, effects: &PendingEffects) -> bool {
        let mut over = false;
        for effect in &effects.0 {
            let Effect::Verb { actor, verb, args } = effect else {
                continue;
            };
            match verb.as_str() {
                "living_save" => {
                    if let Some(shared) = &mut self.shared {
                        shared.request();
                    } else {
                        self.copy();
                    }
                    continue;
                }
                "living_restart" => {
                    over = true;
                    continue;
                }
                verb if sense::ASKS.contains(&verb) => {}
                _ => continue,
            }
            let args = blockloom_core::verbs::args_of(args);
            let answer = {
                let mut world = lock(&self.world);
                sense::asked(&world, verb, actor, &args)
                    .map_or_else(Answer::Invalid, |command| world.ask(command))
            };
            reply(actor, answer);
        }
        over
    }
}

fn reply(actor: &str, answer: Answer) {
    if let Answer::Invalid(why) = &answer {
        report(actor, why);
    }
    let said = sense::said(&answer);
    sense::update(|sense| {
        if sense.answers.len() >= ANSWERS && !sense.answers.contains_key(actor) {
            sense.answers.clear();
        }
        sense.answers.insert(actor.to_owned(), said);
    });
}

/// How the living world is doing, for a dedicated server's status line.
#[cfg(all(
    feature = "dedicated",
    not(any(target_arch = "wasm32", target_os = "android"))
))]
pub(crate) fn summary(world: &World) -> Option<serde_json::Value> {
    let living = world.get_resource::<Living>()?;
    living.key.as_ref()?;
    let (tick, behind) = living.open.as_ref().map_or((0, 0), |open| {
        let world = lock(&open.world);
        (world.tick(), world.behind())
    });
    Some(serde_json::json!({"tick": tick, "behind": behind, "trouble": living.trouble}))
}

/// Has the save's world open before the first block or script reads it.
fn ready(
    providers: Res<LivingProviders>,
    mut living: ResMut<Living>,
    mut engine: NonSendMut<Engine>,
) {
    if !engine.running || !engine.project.living.enabled {
        if living.key.is_some() {
            living.close();
        }
    } else if !living.current(&engine) {
        if living.key.is_some() && shared::configured(&engine) {
            shared::slot_conflict(&mut living, &mut engine);
            return;
        }
        living.close();
        living.start(&mut engine, &providers.0, false);
    }
}

/// One fixed step of the living world.
fn step(
    real: Res<Time<Real>>,
    mut profiler: Option<ResMut<crate::profile::Profiler>>,
    machine: Option<Res<MachineClock>>,
    providers: Res<LivingProviders>,
    mut living: ResMut<Living>,
    mut stars: ResMut<Stars>,
    mut engine: NonSendMut<Engine>,
    mut effects: ResMut<PendingEffects>,
    transforms: Query<&Transform>,
    mut rebuilt: MessageReader<crate::module::WorldRebuilt>,
) {
    let now = machine.map_or_else(|| real.elapsed(), |clock| clock.0.elapsed());
    let paused = engine.paused;
    let mut over = std::mem::take(&mut engine.living_restart);
    if engine.project.living.materials.is_some() && living.key.is_some() && !living.current(&engine)
    {
        if shared::configured(&engine) {
            shared::slot_conflict(&mut living, &mut engine);
            return;
        }
        // Reads already saw the old slot. This batch has no per-command slot.
        if let Some(open) = &mut living.open {
            open.near.leave(&mut engine, &mut effects);
        }
        living.close();
        if engine.running && engine.project.living.enabled {
            living.start(&mut engine, &providers.0, false);
        }
        let why = "Save slot changed during this step: ask the living world again next step";
        if over {
            report("", why);
        }
        for effect in &effects.0 {
            if let Effect::Verb { actor, verb, .. } = effect
                && (matches!(verb.as_str(), "living_save" | "living_restart")
                    || sense::ASKS.contains(&verb.as_str()))
            {
                reply(actor, Answer::Invalid(why.into()));
            }
        }
        return;
    }
    if let Some(open) = &mut living.open {
        over |= open.ask(&effects);
        let since = open.since(now, wall());
        let passed = match engine.project.living.clock.policy {
            _ if keeps_time(&engine.project) => 0,
            TimePolicy::Host => (since.as_nanos() * u128::from(open.rate) / 1_000_000) as u64,
            TimePolicy::Play if paused => 0,
            TimePolicy::Play => 1_000_000,
        };
        open.go(
            &engine,
            passed,
            !paused && !engine.rebuild,
            profiler.as_deref_mut(),
        );
        if !paused && !engine.rebuild {
            open.feed(&engine, &mut stars, profiler.as_deref_mut());
        }
        #[cfg(all(feature = "plugins", not(target_arch = "wasm32")))]
        if !paused
            && !engine.rebuild
            && let Err(why) = shared::stage(open, &mut engine, profiler.as_deref_mut())
        {
            shared::abort(&mut engine, why);
            return;
        }
        open.write(since);
        if rebuilt.read().count() > 0 {
            open.near.forget();
            open.bodies.forget();
        }
        if !paused && !engine.rebuild {
            open.tell(&mut engine);
            let part = open.owed as f64 / open.tick as f64;
            let world = open.world.clone();
            open.near
                .step(&lock(&world), part, &mut engine, &mut effects, &transforms);
        }
    }
    if over {
        if shared::configured(&engine) {
            report(
                "",
                "Shared save needs both owners: stop Play and choose a new Shared save slot in Finite materials",
            );
            return;
        }
        if let Some(open) = &mut living.open {
            open.near.leave(&mut engine, &mut effects);
        }
        // What is put aside is the world as it was to the last moment.
        living.close();
        living.start(&mut engine, &providers.0, true);
        return;
    }
    // A save that stops working is said once, and again when it works.
    if let Some(open) = &living.open {
        let mut trouble = open.kept.trouble();
        if trouble.is_empty() && engine.project.living.materials.is_some() {
            trouble.push_str(lock(&open.world).material_trouble());
        }
        if trouble != living.trouble {
            if !trouble.is_empty() {
                report("", &trouble);
            }
            living.trouble = trouble;
        }
    }
}
