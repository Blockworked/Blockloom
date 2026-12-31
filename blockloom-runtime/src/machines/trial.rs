//! Plays a way through a machine in a world of its own: real bodies, real
//! joints, and a body the size of the player's that walks there by itself.
//!
//! Nothing here can make a machine say it worked. The walker goes by where
//! things are measured to be, works controls through the same asks blocks
//! use, and has got through only when it stands at the end.

use super::Machines;
use crate::engine::{ActorId, Engine, PendingEffects};
use crate::simulation::SimStep;
use bevy::prelude::*;
use blockloom_core::components::ActorComponent;
use blockloom_core::machine::check::{Bound, Is, bind, compile};
use blockloom_core::machine::run::{Happened, What};
use blockloom_core::machine::solve::tell_step;
use blockloom_core::machine::spec::{Does, MachineSpec, Step};
use blockloom_core::machine::{Plan, kits};
use blockloom_core::nav::agent::PathfinderSpec;
use blockloom_core::physics::motor::{self, MotorOwner};
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::Mode;
use blockloom_core::vm::Effect;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Metres a second the walker goes at, and seconds before a step has failed.
const PACE: f32 = 3.5;
const PATIENCE: f32 = 25.0;
/// How fast something held goes to where it is held, a second.
const GRIP: f32 = 15.0;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Tried {
    pub step: String,
    pub ok: bool,
    pub why: String,
    pub seconds: f32,
}

/// How a way through went.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Trial {
    pub through: bool,
    pub why: String,
    pub steps: Vec<Tried>,
    pub seconds: f32,
    /// Everything the machine said happened, in order.
    pub events: Vec<String>,
    /// Rules that were broken on the way.
    pub broken: u32,
}

/// What the walker does this tick.
#[derive(Resource, Default)]
pub(crate) struct Walker {
    id: String,
    /// Somewhere to find its own way to.
    seek: Option<Vec3>,
    /// Straight there, for getting on and off things that move.
    pub(crate) steer: Option<Vec3>,
    ask: Option<Effect>,
    /// A crate it holds in front of it, and where.
    carry: Option<(String, Vec3)>,
}

pub(crate) fn drive(
    engine: NonSend<Engine>,
    mut walker: ResMut<Walker>,
    mut effects: ResMut<PendingEffects>,
    places: Query<&Transform, With<ActorId>>,
    mut speeds: Query<&mut bevy_rapier3d::prelude::Velocity>,
) {
    let at = |id: &str| Some(places.get(*engine.entities.get(id)?).ok()?.translation);
    effects.0.extend(walker.ask.take());
    if let Some(to) = walker.seek {
        effects.0.push(Effect::NavigateTo {
            actor: walker.id.clone(),
            target: to.to_array(),
            speed: PACE,
        });
    } else if let (Some(to), Some(here)) = (walker.steer, at(&walker.id)) {
        let way = (to - here).with_y(0.0);
        let speed = PACE.min(way.length() * 6.0);
        motor::walk(&walker.id, (way.normalize_or_zero() * speed).to_array());
    }
    // It is held by its body, so whatever it hits still stops it.
    if let Some((held, to)) = &walker.carry
        && let Some(here) = at(held)
        && let Some(entity) = engine.entities.get(held)
        && let Ok(mut speed) = speeds.get_mut(*entity)
    {
        speed.linear = ((*to - here) * GRIP).clamp_length_max(8.0);
        speed.angular = Vec3::ZERO;
    }
}

impl Walker {
    pub(crate) fn of(id: &str) -> Self {
        Self {
            id: id.into(),
            ..default()
        }
    }
}

struct World {
    app: App,
    plan: Plan,
    bound: Bound,
    machine: String,
    walker: String,
    held: Option<String>,
    events: Vec<Happened>,
    ticks: u32,
    /// Which mover's floor it stands on.
    on: Option<usize>,
    /// The actor of the place it is at.
    here: String,
    /// Where it was a tick ago.
    was: Vec3,
    /// Where each mover stood before anything moved.
    stood: BTreeMap<usize, Vec3>,
}

/// Plays `steps` through the machine on the actor `machine`. `dir` is the
/// project's folder, for what is baked there, such as rails. It takes a
/// thread of its own, because a running game keeps its bodies by thread.
pub fn play(
    project: &Project,
    dir: Option<&Path>,
    machine: &str,
    steps: &[Step],
) -> Result<Trial, String> {
    let (project, machine, steps) = (project.clone(), machine.to_string(), steps.to_vec());
    let dir = dir.map(Path::to_path_buf);
    std::thread::Builder::new()
        .name("machine trial".into())
        .stack_size(16 << 20)
        .spawn(move || play_here(project, dir, &machine, &steps))
        .map_err(|e| format!("The trial couldn't begin: {e}"))?
        .join()
        .map_err(|_| "The trial broke off: play it by hand to see why".to_string())?
}

/// `blockloom-runtime --try-machine <pack file> <actor id> [project folder]`:
/// works out the way through that machine, plays it, and prints how it went
/// as one JSON line.
pub fn main(args: &[String]) -> i32 {
    use blockloom_core::machine::solve::{Budget, Tags, solve};
    let (Some(file), Some(machine)) = (args.get(2), args.get(3)) else {
        eprintln!("--try-machine needs a pack file and a machine's id");
        return 2;
    };
    let dir = args.get(4).map(Path::new);
    let played = std::fs::read_to_string(file)
        .map_err(|e| e.to_string())
        .and_then(|text| blockloom_core::pack::GamePack::from_json(&text, file))
        .and_then(|pack| {
            let actor = pack.project.actor(machine);
            let spec = actor.and_then(|a| a.components.machine());
            let spec = spec.ok_or("That machine isn't in the open scene")?;
            let (plan, _) = compile(spec).map_err(first)?;
            let verdict = solve(&plan, Tags::of(spec), Budget::default());
            if verdict.steps.is_empty() {
                return Err("There is no way through it to try: check it first".into());
            }
            play(&pack.project, dir, machine, &verdict.steps)
        });
    match played {
        Ok(trial) => {
            println!("{}", serde_json::to_string(&trial).unwrap_or_default());
            i32::from(!trial.through)
        }
        Err(why) => {
            eprintln!("{why}");
            2
        }
    }
}

fn play_here(
    project: Project,
    dir: Option<PathBuf>,
    machine: &str,
    steps: &[Step],
) -> Result<Trial, String> {
    let mut world = World::new(project, dir, machine)?;
    let mut out = Trial::default();
    // Everything comes to rest first, as it does for a player.
    world.wait(0.8);
    for step in steps {
        let began = world.ticks;
        let done = world.take(step);
        let ok = done.is_ok();
        out.steps.push(Tried {
            step: tell_step(&world.plan, step),
            ok,
            why: done.err().unwrap_or_default(),
            seconds: (world.ticks - began) as f32 / 60.0,
        });
        if !ok {
            break;
        }
    }
    out.seconds = world.ticks as f32 / 60.0;
    out.through = out.steps.iter().all(|s| s.ok) && out.steps.len() == steps.len();
    if let Some(failed) = out.steps.iter().find(|s| !s.ok) {
        out.why = format!("It stops at \"{}\": {}", failed.step, failed.why);
    }
    let broken = world.events.iter().filter(|e| e.what == What::Broken);
    out.broken = broken.count() as u32;
    out.events = world.events.into_iter().map(|e| e.text).collect();
    Ok(out)
}

impl World {
    fn new(mut project: Project, dir: Option<PathBuf>, machine: &str) -> Result<Self, String> {
        if project.world.mode != Mode::ThreeD {
            return Err("Machines are 3D only: open a 3D project".into());
        }
        // It keeps its hands off the game's own saves.
        project.id = Project::starter("Trial", Mode::ThreeD).id;
        project.world.fixed_rate = 60.0;
        let root = project
            .actor(machine)
            .ok_or("That machine isn't in the open scene")?
            .clone();
        let spec = root.components.machine();
        let mut spec: MachineSpec = spec.ok_or("That actor carries no Machine")?.clone();
        (spec.saves, spec.enabled) = (false, true);
        let (plan, _) = compile(&spec).map_err(first)?;
        let actors: Vec<Actor> = project.actors.clone();
        let (bound, troubles) = bind(&spec, &root, &actors);
        if troubles.iter().any(|t| !t.warning) {
            return Err(first(troubles));
        }
        if let Some(slot) = project
            .actor_mut(machine)
            .and_then(|a| a.components.machine_mut())
        {
            *slot = spec.clone();
        }
        let start = plan
            .place(&spec.start)
            .and_then(|p| bound.places[p].clone())
            .and_then(|id| project.actor(&id).map(|a| a.placement().position))
            .ok_or("Its start has no actor to stand at: give the place one")?;
        let walker = walker(&mut project, start)?;
        shapes(&project, dir.as_deref())?;
        blockloom_core::value::register_blockloom_operators();
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.vm.load(&project);
        engine.project = project;
        (engine.project_dir, engine.cooks) = (dir, true);
        let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
        app.insert_resource(Walker {
            id: walker.clone(),
            ..default()
        });
        app.add_systems(FixedUpdate, drive.in_set(SimStep::Scripts));
        app.update();
        let mut world = Self {
            app,
            plan,
            bound,
            machine: machine.to_string(),
            walker,
            held: None,
            events: Vec::new(),
            ticks: 0,
            on: None,
            here: String::new(),
            was: Vec3::ZERO,
            stood: BTreeMap::new(),
        };
        let movers: Vec<usize> = world.plan.movers().map(|(i, _)| i).collect();
        let start = world.plan.place(&world.plan.spec.start);
        world.here = start
            .and_then(|p| world.bound.places[p].clone())
            .unwrap_or_default();
        for i in movers {
            let at = world.bound.parts[i].as_deref().and_then(|a| world.at(a));
            world.stood.extend(at.map(|at| (i, at)));
        }
        Ok(world)
    }

    fn at(&self, actor: &str) -> Option<Vec3> {
        let entity = *self.app.world().non_send::<Engine>().entities.get(actor)?;
        Some(self.app.world().get::<Transform>(entity)?.translation)
    }

    fn me(&self) -> Vec3 {
        self.at(&self.walker).unwrap_or(Vec3::NAN)
    }

    fn tick(&mut self) {
        let carry = self.held.clone().map(|held| {
            let world = self.app.world();
            let entity = world.non_send::<Engine>().entities.get(&self.walker);
            let turn = entity
                .and_then(|e| world.get::<Transform>(*e))
                .map_or(Quat::IDENTITY, |t| t.rotation);
            // Ahead by as much as it trails behind someone walking.
            let trail = (self.me() - self.was) * (60.0 / GRIP);
            (held, self.me() + trail + turn * Vec3::new(0.0, 0.7, -1.05))
        });
        self.was = self.me();
        self.app.world_mut().resource_mut::<Walker>().carry = carry;
        self.step();
    }

    fn step(&mut self) {
        self.app.update();
        self.ticks += 1;
        let log = &mut self.app.world_mut().resource_mut::<Machines>().log;
        self.events.extend(log.drain(..).map(|(_, event)| event));
    }

    fn wait(&mut self, seconds: f32) {
        for _ in 0..(seconds * 60.0) as u32 {
            self.tick();
        }
    }

    fn head(&mut self, seek: Option<Vec3>, steer: Option<Vec3>) {
        let mut walker = self.app.world_mut().resource_mut::<Walker>();
        (walker.seek, walker.steer) = (seek, steer);
    }

    /// Walks until it stands within `near` of what `to` says, which may move.
    fn walk(
        &mut self,
        near: f32,
        direct: bool,
        to: impl Fn(&Self) -> Option<Vec3>,
    ) -> Result<(), String> {
        let mut still = 0;
        for _ in 0..(PATIENCE * 60.0) as u32 {
            let goal = to(self).ok_or("where it leads isn't there any more")?;
            let off = goal - self.me();
            let there = off.with_y(0.0).length() <= near && off.y.abs() < 1.4;
            still = if there { still + 1 } else { 0 };
            if still > 6 {
                self.head(None, None);
                return Ok(());
            }
            if direct {
                self.head(None, Some(goal));
            } else {
                self.head(Some(goal), None);
            }
            self.tick();
        }
        self.head(None, None);
        let off = to(self).map_or(f32::NAN, |goal| (goal - self.me()).length());
        Err(format!("nobody gets there on foot, it is {off:.1} m short"))
    }

    /// Up to something at the place it is at, by way of its middle, which is
    /// kept free.
    fn go_up_to(&mut self, actor: &str, near: f32) -> Result<(), String> {
        let here = self.here.clone();
        let flat = |at: Option<Vec3>, me: Vec3| at.map(|at| (at - me).with_y(0.0).length());
        if flat(self.at(actor), self.me()).is_some_and(|far| far > near) {
            let middle = flat(self.at(&here), self.me());
            if middle.is_some_and(|far| far > 0.5) {
                self.walk(0.4, true, |w| w.at(&here))?;
            }
        }
        self.walk(near, true, |w| w.at(actor))
    }

    /// Where people get on and off the deck of a mover, on the side of `by`.
    fn edge(&self, mover: usize, by: Vec3) -> Option<Vec3> {
        let engine = self.app.world().non_send::<Engine>();
        let deck = &engine.actor(self.bound.parts[mover].as_deref()?)?.name;
        let stops = engine.attached.carriers("DeckStop").filter(|id| {
            let stop = engine.actor(id).and_then(|a| a.components.deck_stop());
            stop.is_some_and(|stop| stop.deck == *deck)
        });
        let places = stops.filter_map(|id| self.at(id));
        let far = |at: &Vec3| (*at - by).length() + 4.0 * (at.y - by.y).abs();
        places.min_by(|a, b| far(a).total_cmp(&far(b)))
    }

    /// Whether every condition of a way holds now, by what was measured.
    fn open(&self, way: usize) -> Result<(), String> {
        let machines = self.app.world().resource::<Machines>();
        let run = machines.run(&self.machine);
        let (_, run) = run.ok_or("the machine doesn't run")?;
        let shut = self.plan.ways[way]
            .iter()
            .find(|cond| run.so(&self.plan, cond) != Some(true));
        match shut {
            Some(cond) => {
                let mut why = self.plan.deny(cond);
                if let Is::So(part, _) | Is::Off(part) = cond.is
                    && !run.why(part).is_empty()
                {
                    why = format!("{why} ({})", run.why(part));
                }
                Err(why)
            }
            None => Ok(()),
        }
    }

    fn take(&mut self, step: &Step) -> Result<(), String> {
        let spec = self.plan.spec.clone();
        match step {
            Step::Walk { way, to } => {
                let n = spec.ways.iter().position(|w| w.id == *way);
                let n = n.ok_or("there is no such way")?;
                let mut shut = self.open(n);
                for _ in 0..(PATIENCE * 60.0) as u32 {
                    if shut.is_ok() {
                        break;
                    }
                    self.tick();
                    shut = self.open(n);
                }
                shut?;
                let place = self.plan.place(to).ok_or("it leads nowhere")?;
                let actor = self.bound.places[place].clone();
                let actor = actor.ok_or("the place has no actor")?;
                let deck = self.plan.part(&spec.places[place].on);
                // A crate held out in front would look like a wall to someone
                // finding their way, so then it goes by the doorway itself.
                let laden = self.held.is_some();
                if laden && self.on.is_none() && deck.is_none() {
                    let door = spec.ways[n]
                        .when
                        .iter()
                        .find_map(|t| self.plan.part(&t.part));
                    if let Some(at) = door.and_then(|door| self.stood.get(&door).copied()) {
                        self.walk(0.5, true, |_| Some(at))?;
                    }
                }
                // On and off a deck by the edge that is nearest the way.
                let edge = match (self.on, deck) {
                    (None, Some(deck)) => self.edge(deck, self.me()),
                    (Some(deck), None) => {
                        let there = self.at(&actor).ok_or("the place is gone")?;
                        self.edge(deck, there)
                    }
                    _ => None,
                };
                if let Some(edge) = edge {
                    let direct = laden || self.on.is_some();
                    self.walk(0.45, direct, |_| Some(edge))?;
                }
                let near = if deck.is_some() { 0.35 } else { 0.7 };
                self.walk(near, deck.is_some() || laden, |w| w.at(&actor))?;
                self.on = deck;
                self.here = actor;
                Ok(())
            }
            Step::Work { part } => self.work(&spec, part),
            Step::StandOn { part } => {
                let i = self.plan.part(part).ok_or("there is no such plate")?;
                let actor = self.bound.parts[i].clone();
                let actor = actor.ok_or("the plate has no actor")?;
                self.go_up_to(&actor, 0.2)?;
                self.on_plate(i)
            }
            Step::StepOff => {
                let from = self.me();
                self.walk(0.2, true, |_| Some(from + Vec3::X * 1.6))
            }
            Step::Take { cargo } => {
                let n = spec.cargo.iter().position(|c| c.id == *cargo);
                let actor = self.bound.cargo[n.ok_or("no such cargo")?].clone();
                let actor = actor.ok_or("the cargo has no actor")?;
                self.go_up_to(&actor, 1.6)?;
                self.held = Some(actor);
                self.wait(0.8);
                Ok(())
            }
            Step::Put { on, .. } => {
                let Some(i) = self.plan.part(on) else {
                    let here = self.me();
                    return self.lower(here + Vec3::new(1.1, -0.8, 0.0));
                };
                let plate = self.bound.parts[i].clone();
                let plate = plate.ok_or("the plate has no actor")?;
                // Up to it, so that what it holds is over it.
                self.go_up_to(&plate, 1.3)?;
                let over = self.at(&plate).ok_or("the plate is gone")?;
                self.lower(over)?;
                self.on_plate(i)
            }
            Step::Wait => {
                self.wait(4.0);
                Ok(())
            }
        }
    }

    fn work(&mut self, spec: &MachineSpec, part: &str) -> Result<(), String> {
        let i = self.plan.part(part).ok_or("there is no such part")?;
        let actor = self.bound.parts[i].clone();
        let actor = actor.ok_or("the control has no actor")?;
        let Does::Control(control) = &spec.parts[i].does else {
            return Err("it isn't worked by hand".into());
        };
        if control.reach > 0.0 {
            self.go_up_to(&actor, control.reach.max(0.9))?;
        }
        let number = self.asked() + 1;
        self.app.world_mut().resource_mut::<Walker>().ask = Some(Effect::Verb {
            actor: self.walker.clone(),
            verb: "ask_machine".into(),
            args: vec![
                self.machine.clone().into(),
                "work".into(),
                part.into(),
                "".into(),
                number.into(),
                0.into(),
            ],
        });
        self.tick();
        self.tick();
        let machines = self.app.world().resource::<Machines>();
        let run = machines.run(&self.machine);
        let (_, run) = run.ok_or("the machine doesn't run")?;
        let answers = run.answers();
        let mine = answers
            .into_iter()
            .find(|(who, n, _)| *who == self.walker && *n == number);
        match mine {
            Some((_, _, why)) if why.is_empty() => {
                self.wait(0.7);
                Ok(())
            }
            Some((_, _, why)) => Err(why),
            None => Err("nobody answered".into()),
        }
    }

    /// Sets down what it holds at `over`, and lets go.
    fn lower(&mut self, over: Vec3) -> Result<(), String> {
        let held = self.held.take().ok_or("it holds nothing")?;
        for tick in 0..90 {
            let up = (1.0 - tick as f32 / 60.0).max(0.0) * 0.6;
            let to = over + Vec3::Y * (kits::CRATE / 2.0 + 0.04 + up);
            let mut walker = self.app.world_mut().resource_mut::<Walker>();
            walker.carry = Some((held.clone(), to));
            self.step();
        }
        self.wait(0.6);
        let at = self.at(&held);
        let off = at.map_or(f32::NAN, |at| (at - over).with_y(0.0).length());
        if off < 0.6 {
            Ok(())
        } else {
            Err(format!("it ended up {off:.1} m away from where it was put"))
        }
    }

    fn on_plate(&mut self, part: usize) -> Result<(), String> {
        self.wait(0.3);
        let machines = self.app.world().resource::<Machines>();
        let run = machines.run(&self.machine);
        let (plan, run) = run.ok_or("the machine doesn't run")?;
        match run.word(plan, part).as_str() {
            "on" => Ok(()),
            _ => Err("the plate doesn't feel it".into()),
        }
    }

    /// The highest number this walker asked with.
    fn asked(&self) -> u64 {
        let machines = self.app.world().resource::<Machines>();
        let answers = machines.run(&self.machine).map(|(_, run)| run.answers());
        let mine = answers
            .unwrap_or_default()
            .into_iter()
            .filter(|(who, ..)| *who == self.walker);
        mine.map(|(_, n, _)| n).max().unwrap_or(0)
    }
}

fn first(troubles: Vec<blockloom_core::machine::Trouble>) -> String {
    let found = troubles.into_iter().find(|t| !t.warning);
    found.map_or("It doesn't work".into(), |t| t.message)
}

/// Says why the physics of a trial would be refused, since a world without
/// any only stands still. It gets the shapes of model files ready as well.
pub(crate) fn shapes(project: &Project, dir: Option<&Path>) -> Result<(), String> {
    use blockloom_core::physics::PhysicsPlan;
    use blockloom_core::physics::cook::{FolderCollision, Source};
    let Some(dir) = dir else { return Ok(()) };
    let lookup = FolderCollision::new(dir, Source::Cook);
    let (mode, physics) = (project.world.mode, &project.physics);
    let plan = PhysicsPlan::build_with(&project.actors, mode, physics, &lookup);
    match plan.errors().next() {
        Some(issue) => Err(issue.message.clone()),
        None => Ok(()),
    }
}

/// The project's player, made to find its own way, or a body like the stock
/// one where there is none.
pub(crate) fn walker(project: &mut Project, start: [f32; 3]) -> Result<String, String> {
    use blockloom_core::physics::controller::CharacterControllerSpec;
    use blockloom_core::physics::motor::CharacterMotorSpec;
    let steered = |a: &Actor| {
        a.components.iter().any(|c| {
            matches!(c, ActorComponent::CharacterMotor { motor }
                if motor.owner == MotorOwner::Player)
        })
    };
    let id = match project.actors.iter().find(|a| steered(a)) {
        Some(player) => player.id.clone(),
        None => {
            let actor = Actor::blank("Player", Mode::ThreeD);
            let id = actor.id.clone();
            project.actors.push(actor);
            id
        }
    };
    let actor = project.actor_mut(&id).ok_or("the player went missing")?;
    actor.graph.strands.clear();
    for gone in ["Camera", "PlayerCamera", "Script", "Parent"] {
        actor.components.remove(gone);
    }
    let controller = actor.components.character_controller().cloned();
    let controller = controller.unwrap_or_else(|| CharacterControllerSpec::for_mode(Mode::ThreeD));
    let up = controller.height * 0.5 + controller.skin_width + 0.02 - controller.center[1];
    actor
        .components
        .insert(ActorComponent::CharacterController { controller });
    let mut spec = CharacterMotorSpec::for_mode(Mode::ThreeD);
    for component in actor.components.iter() {
        if let ActorComponent::CharacterMotor { motor } = component {
            spec = motor.clone();
        }
    }
    spec.owner = MotorOwner::Ai;
    actor
        .components
        .insert(ActorComponent::CharacterMotor { motor: spec });
    actor.components.insert(ActorComponent::Pathfinder {
        pathfinder: PathfinderSpec::default(),
    });
    // It still counts as the player to whatever asks.
    actor.components.insert(ActorComponent::Custom {
        name: "player".into(),
        fields: Vec::new(),
    });
    actor.components.placement_mut().position = [start[0], start[1] + up, start[2]];
    Ok(id)
}
