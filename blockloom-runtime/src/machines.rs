//! Runs the machines of a scene (`blockloom_core::machine`) inside a game.
//!
//! The reducer decides; what is here only carries. Each fixed step it reads
//! where physics left every mover, gathers what blocks asked, hands both to
//! the reducer, and does what that says: aims the motor of a stock joint, or
//! moves a kinematic body along. A mover is where its body was measured to
//! be, never where it was told to go.
//!
//! Only the world with the authority runs any of it. A LAN guest's keys
//! reach the host's blocks like all input does, and what those ask is
//! checked there against where the guest's own actor stands.
//!
//! One day a coupled material solver may carry some of these parts. It would
//! come in where [`measure`] reads and [`carry`] writes, and the reducer
//! wouldn't know the difference.

use crate::bridge;
use crate::engine::{ActorId, Dimension, Engine, PendingEffects};
use crate::grab::{from_core, quat_from_core, quat_to_core, to_core};
use crate::queries::d3::World3;
use crate::simulation::{SimStep, is_authority};
use bevy::prelude::*;
use blockloom_core::components::ActorComponent;
use blockloom_core::machine::check::{Bound, bind, claimed, compile};
use blockloom_core::machine::run::{Act, Ask, Happened, Measure, Motor, Phase, Run, Told, What};
use blockloom_core::machine::sense::{MachineSense, Near, View};
use blockloom_core::machine::spec::{Control, Does, Drive, MachineSpec, Mover, allows, tags};
use blockloom_core::machine::survey::{Ground, home_of, posed};
use blockloom_core::machine::{Plan, solve};
use blockloom_core::physics::joints;
use blockloom_core::physics::query::{QueryFilter, QueryRequest, QueryService, QueryShape};
use blockloom_core::physics::spec::BodyType;
use blockloom_core::physics::{PhysicsSettings, motor};
use blockloom_core::project::Actor;
use blockloom_core::scene::Mode;
use blockloom_core::sense;
use blockloom_core::vm::{Effect, Event};
use blockloom_protocol::RuntimeMessage;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

#[cfg(test)]
mod tests;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub mod trial;
pub(crate) mod watch;

/// How long a saved machine may go unwritten after something changed.
const WRITE_EVERY: u32 = 30;

/// Every machine of the running game.
#[derive(Resource, Default)]
pub struct Machines {
    all: BTreeMap<String, Live>,
    serial: u64,
    /// Asks from outside the blocks: the editor, or a test.
    pub asks: Vec<(String, Ask)>,
    /// What is still to be told once the engine can be written to.
    told: Vec<(String, Happened)>,
    /// What happened lately, newest last, for whoever looks on.
    pub log: Vec<(String, Happened)>,
    /// Goes up whenever `log` or a view changes.
    pub revision: u64,
    shown: Option<Arc<MachineSense>>,
}

/// One machine at work.
struct Live {
    spec: MachineSpec,
    plan: Option<(Plan, Run)>,
    bound: Bound,
    trouble: String,
    carried: BTreeMap<usize, Carried>,
    motors: Vec<(usize, Motor)>,
    /// Colors its lights were last given.
    lit: BTreeMap<usize, String>,
    dirty: Option<u32>,
}

/// A mover moved by hand: where it stands at its first stop, and its shape.
struct Carried {
    entity: Entity,
    home: (Vec3, Quat),
    blocks: Vec<Shape>,
    /// It and everything that hangs off it.
    family: Vec<String>,
}

/// One box of a mover, where it is at its first stop.
struct Shape {
    at: Vec3,
    turn: Quat,
    half: Vec3,
}

impl Machines {
    /// The run of the machine on `actor`, to look at.
    pub fn run(&self, actor: &str) -> Option<(&Plan, &Run)> {
        self.all
            .get(actor)?
            .plan
            .as_ref()
            .map(|(plan, run)| (plan, run))
    }
}

pub(crate) fn register_simulation(app: &mut App) {
    app.init_resource::<Machines>()
        .init_resource::<watch::MachineReport>()
        .add_systems(Update, forget.after(crate::world::rebuild_world))
        .add_systems(
            FixedUpdate,
            begin
                .before(SimStep::Scripts)
                .in_set(crate::world::SimulationSet)
                .run_if(is_authority),
        )
        .add_systems(
            FixedUpdate,
            step.after(SimStep::Lifetimes)
                .before(SimStep::Common)
                .in_set(crate::world::SimulationSet)
                .run_if(is_authority),
        )
        .add_systems(
            FixedUpdate,
            (
                carry.in_set(SimStep::Animation),
                (tell, watch::report).chain().in_set(SimStep::ClearEffects),
            )
                .run_if(is_authority),
        );
}

/// A new run begins every machine anew, or where its save left it.
fn forget(mut rebuilt: MessageReader<crate::module::WorldRebuilt>, mut machines: ResMut<Machines>) {
    if rebuilt.read().count() > 0 {
        *machines = Machines {
            revision: machines.revision + 1,
            ..default()
        };
        sense::publish_machines(Arc::default());
    }
}

impl Live {
    fn new(engine: &Engine, id: &str, spec: &MachineSpec, was: Option<Live>) -> Self {
        let mut live = Self {
            spec: spec.clone(),
            plan: None,
            bound: Bound::default(),
            trouble: String::new(),
            carried: BTreeMap::new(),
            motors: Vec::new(),
            lit: BTreeMap::new(),
            dirty: None,
        };
        let Some(root) = engine.actor(id) else {
            return live;
        };
        let actors: Vec<Actor> = (engine.entities.keys())
            .filter_map(|id| engine.actor(id).cloned())
            .collect();
        let plan = match compile(spec) {
            Ok((plan, _)) => plan,
            Err(troubles) => {
                let first = troubles.into_iter().find(|t| !t.warning);
                live.trouble = first.map_or(String::new(), |t| t.message);
                return live;
            }
        };
        let (bound, mut troubles) = bind(spec, root, &actors);
        troubles.extend(claimed(spec, &bound, &engine.project.living));
        live.bound = bound;
        if let Some(trouble) = troubles.into_iter().find(|t| !t.warning) {
            live.trouble = trouble.message;
            return live;
        }
        // One edited while it runs goes on from where it was, as far as the
        // edit leaves the same parts.
        let saved = match was.as_ref().and_then(|w| w.plan.as_ref()) {
            Some((plan, run)) => Some(run.save(plan)),
            None if spec.saves => engine.save_data.machines.get(id).cloned(),
            None => None,
        };
        let run = match saved.map(|saved| Run::resume(&plan, saved)) {
            Some(Ok(run)) => run,
            Some(Err(why)) => {
                live.trouble = why;
                return live;
            }
            None => Run::new(&plan),
        };
        if let Some(was) = was {
            live.carried = was.carried;
        }
        live.plan = Some((plan, run));
        live
    }

    fn actor(&self, part: usize) -> Option<&str> {
        self.bound.parts.get(part)?.as_deref()
    }
}

/// Reads where a mover's body is, in the mover's own units.
fn measure(
    live: &Live,
    part: usize,
    mover: &Mover,
    actor: &str,
    at: Option<&Transform>,
    seen: f32,
) -> Option<Measure> {
    match &mover.drive {
        Drive::Joint { constraint } => {
            let status = joints::status(actor, constraint)?;
            // Until physics has been read once, its 0 is nobody's reading.
            (status.measured && !status.broken && status.enabled).then_some(Measure {
                at: status.position,
                speed: status.speed,
                blocked: None,
            })
        }
        Drive::Slide { axis } => {
            let (home, turn) = live.carried.get(&part)?.home;
            let axis = turn * Vec3::from(*axis).normalize_or_zero();
            let along = (at?.translation - home).dot(axis);
            Some(Measure {
                at: home_of(mover) + along,
                ..default()
            })
        }
        Drive::Turn { axis } => {
            let (_, turn) = live.carried.get(&part)?.home;
            let axis = Vec3::from(*axis).normalize_or_zero();
            let by = turn.inverse() * at?.rotation;
            let angle = 2.0 * by.xyz().dot(axis).atan2(by.w).to_degrees();
            // A whole turn looks like none, so go by where it was.
            let now = home_of(mover) + angle;
            Some(Measure {
                at: now + ((seen - now) / 360.0).round() * 360.0,
                ..default()
            })
        }
        Drive::Rail { .. } => {
            let rail = live.bound.rails.get(part)?.as_deref()?;
            let to = blockloom_core::corridor::measure::at(rail, "0", f64::from(seen), 0.0).ok()?;
            let there = Vec3::from_array(to.place.to_array().map(|v| v as f32));
            let ahead = Vec3::from_array(to.forward.to_array().map(|v| v as f32));
            Some(Measure {
                at: seen + (at?.translation - there).dot(ahead),
                ..default()
            })
        }
    }
}

/// Where a mover moved by hand stands at `at`.
fn place(live: &Live, part: usize, mover: &Mover, at: f32) -> Option<(Vec3, Quat)> {
    if let Drive::Rail { up, .. } = &mover.drive {
        let rail = live.bound.rails.get(part)?.as_deref()?;
        let to = blockloom_core::corridor::measure::at(rail, "0", f64::from(at), 0.0).ok()?;
        let turn = Quat::from_array(to.turn().map(|v| v as f32));
        let on = Vec3::from_array(to.place.to_array().map(|v| v as f32));
        return Some((on + turn * Vec3::Y * *up, turn));
    }
    let carried = live.carried.get(&part)?;
    let (home, turn) = carried.home;
    // Only joints look at the actor.
    let nobody = Actor::blank("", Mode::ThreeD);
    let (to, turn) = posed(mover, &nobody, at, (to_core(home), quat_to_core(turn)))?;
    Some((from_core(to), quat_from_core(turn)))
}

/// Something that would be crushed if the mover went to `next`: a person or
/// a loose thing that isn't riding on it.
fn in_way(
    engine: &Engine,
    world: &dyn QueryService,
    places: &Query<&Transform, With<ActorId>>,
    carried: &Carried,
    next: (Vec3, Quat),
) -> Option<String> {
    let filter = QueryFilter {
        exclude_actors: carried.family.clone(),
        triggers: blockloom_core::physics::query::TriggerPolicy::Ignore,
        ..QueryFilter::default()
    };
    let by = next.1 * carried.home.1.inverse();
    for block in &carried.blocks {
        let at = next.0 + by * (block.at - carried.home.0);
        let request = QueryRequest::Overlap {
            shape: QueryShape::Box {
                half: (block.half - Vec3::splat(0.03))
                    .max(Vec3::splat(0.01))
                    .to_array(),
                rotation: (by * block.turn).normalize().to_array(),
            },
            at: at.to_array(),
        };
        for hit in world.run(&request, &filter, 16).hits {
            let id = hit.body.as_ref().unwrap_or(&hit.actor);
            let Some(actor) = engine.actor(id) else {
                continue;
            };
            let loose = actor.components.character_controller().is_some()
                || (actor.components.rigidbody()).is_some_and(|b| b.body_type == BodyType::Dynamic);
            let top = at.y + block.half.y * 0.8;
            let rides = motor::support_of(id).is_some_and(|s| carried.family.contains(&s))
                || (engine.entities.get(id))
                    .and_then(|e| places.get(*e).ok())
                    .is_some_and(|p| p.translation.y > top);
            if loose && !rides {
                return Some(actor.name.clone());
            }
        }
    }
    None
}

/// Everything that hangs off `id`, and it.
fn family(engine: &Engine, id: &str) -> Vec<String> {
    let mut all = vec![id.to_string()];
    let mut at = 0;
    while at < all.len() {
        let above = all[at].clone();
        let more: Vec<String> = (engine.parents.iter())
            .filter(|(child, parent)| **parent == above && !all.contains(child))
            .map(|(child, _)| child.clone())
            .collect();
        all.extend(more);
        at += 1;
    }
    all
}

/// Whether `by` may work or send something, as the world stands now.
fn may(
    engine: &Engine,
    places: &Query<&Transform, With<ActorId>>,
    by: &str,
    who: &str,
    reach: Option<(f32, &str)>,
) -> Result<(), String> {
    let actor = engine
        .actor(by)
        .ok_or("Whoever asked isn't in the game any more")?;
    if !allows(who, &tags(actor)) {
        return Err(format!("{} may not do that", actor.name));
    }
    let Some((reach, control)) = reach.filter(|(reach, _)| *reach > 0.0) else {
        return Ok(());
    };
    let at = |id: &str| Some(places.get(*engine.entities.get(id)?).ok()?.translation);
    let (Some(here), Some(there)) = (at(by), at(control)) else {
        return Err("Nobody can say how near it is".into());
    };
    let off = there - here;
    if Vec2::new(off.x, off.z).length() > reach + 0.35 || off.y.abs() > 2.2 {
        return Err(format!("{} is too far away from it", actor.name));
    }
    Ok(())
}

/// The nearest control `by` may work from where it stands.
fn nearest(
    engine: &Engine,
    places: &Query<&Transform, With<ActorId>>,
    machines: &BTreeMap<String, Live>,
    by: &str,
) -> Option<Near> {
    let here = places.get(*engine.entities.get(by)?).ok()?.translation;
    let mut best: Option<(f32, Near)> = None;
    for (machine, live) in machines {
        for (i, part) in live.spec.parts.iter().enumerate() {
            let Does::Control(Control { reach, who, .. }) = &part.does else {
                continue;
            };
            let Some(actor) = live.actor(i).filter(|_| live.plan.is_some()) else {
                continue;
            };
            // One that is worked from anywhere is no control to walk up to.
            if *reach <= 0.0 || may(engine, places, by, who, Some((*reach, actor))).is_err() {
                continue;
            }
            let at = engine.entities.get(actor).and_then(|e| places.get(*e).ok());
            let far = at.map_or(f32::INFINITY, |t| t.translation.distance(here));
            if best.as_ref().is_none_or(|(was, _)| far < *was) {
                best = Some((
                    far,
                    Near {
                        machine: machine.clone(),
                        part: part.id.clone(),
                        title: part.title().into(),
                    },
                ));
            }
        }
    }
    best.map(|(_, near)| near)
}

fn complain(actor: &str, message: impl Into<String>) {
    bridge::send(&RuntimeMessage::Error {
        actor: actor.to_string(),
        message: message.into(),
    });
}

/// What blocks asked of machines this step, by machine.
fn asked(
    engine: &Engine,
    places: &Query<&Transform, With<ActorId>>,
    machines: &BTreeMap<String, Live>,
    effects: &PendingEffects,
) -> Vec<(String, Ask, bool)> {
    let mut out = Vec::new();
    let mut ask = |by: &str, machine: &str, act: Act, number: f64, wiring: f64| {
        let Some(live) = machines.get(machine) else {
            complain(
                by,
                "That actor is no running machine: pick one with a Machine",
            );
            return;
        };
        // Parts go by id, and by title where only one has it.
        let named = |name: &str| -> String {
            let parts = &live.spec.parts;
            if parts.iter().any(|p| p.id == name) {
                return name.into();
            }
            let mut found = parts
                .iter()
                .filter(|p| p.title().eq_ignore_ascii_case(name.trim()));
            match (found.next(), found.next()) {
                (Some(part), None) => part.id.clone(),
                _ => name.into(),
            }
        };
        let act = match act {
            Act::Work { part } => Act::Work { part: named(&part) },
            Act::Send { part, to } => Act::Send {
                part: named(&part),
                to,
            },
            Act::Cancel { part } => Act::Cancel { part: named(&part) },
            Act::Reset { part } if !part.is_empty() => Act::Reset { part: named(&part) },
            other => other,
        };
        let may = match &act {
            Act::Work { part } => {
                let i = live.spec.parts.iter().position(|p| p.id == *part);
                match i.map(|i| (&live.spec.parts[i].does, live.actor(i))) {
                    Some((Does::Control(control), Some(actor))) => may(
                        engine,
                        places,
                        by,
                        &control.who,
                        Some((control.reach, actor)),
                    ),
                    // The reducer says what is wrong with it.
                    _ => Ok(()),
                }
            }
            _ => may(engine, places, by, &live.spec.who, None),
        };
        out.push((
            machine.to_string(),
            Ask {
                by: by.to_string(),
                act,
                ticket: (number > 0.0).then_some(number as u64),
                seen: (wiring > 0.0).then_some(wiring as u64),
                may,
            },
            number > 0.0,
        ));
    };
    for effect in &effects.0 {
        let Effect::Verb {
            actor: by,
            verb,
            args,
        } = effect
        else {
            continue;
        };
        let text = |i: usize| {
            args.get(i)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let number = |i: usize| args.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0);
        match verb.as_str() {
            "use_control" => {
                if let Some(near) = nearest(engine, places, machines, by) {
                    ask(by, &near.machine, Act::Work { part: near.part }, 0.0, 0.0);
                }
            }
            "work_control" => ask(by, &text(1), Act::Work { part: text(0) }, 0.0, 0.0),
            "send_part" => {
                let act = Act::Send {
                    part: text(0),
                    to: text(2),
                };
                ask(by, &text(1), act, 0.0, 0.0);
            }
            "call_back_part" => ask(by, &text(1), Act::Cancel { part: text(0) }, 0.0, 0.0),
            "reset_part" => ask(by, &text(1), Act::Reset { part: text(0) }, 0.0, 0.0),
            "set_wire" => {
                let act = Act::Wire {
                    wire: text(1),
                    cut: text(0) == "cut",
                };
                ask(by, &text(2), act, 0.0, 0.0);
            }
            "ask_machine" => {
                let part = text(2);
                let act = match text(1).as_str() {
                    "send" => Act::Send { part, to: text(3) },
                    "call back" => Act::Cancel { part },
                    "reset" => Act::Reset { part },
                    _ => Act::Work { part },
                };
                ask(by, &text(0), act, number(4), number(5));
            }
            _ => {}
        }
    }
    out
}

/// Starts what isn't running yet, before any block runs, so that a block's
/// first look at a machine finds one.
fn begin(
    engine: NonSend<Engine>,
    dimension: Res<Dimension>,
    places: Query<&Transform, With<ActorId>>,
    mut machines: ResMut<Machines>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let machines = &mut *machines;
    if dimension.0 != Mode::ThreeD || !engine.attached.any("Machine") {
        if !machines.all.is_empty() {
            machines.all.clear();
            sense::publish_machines(Arc::default());
        }
        return;
    }
    if machines.serial != engine.save_serial {
        // Another save was opened: whatever ran belongs to the last one.
        machines.serial = engine.save_serial;
        machines.all.clear();
    }
    let ids: BTreeSet<String> = engine.attached.carriers("Machine").cloned().collect();
    let had = machines.all.len();
    machines.all.retain(|id, _| ids.contains(id));
    let mut begun = machines.all.len() != had;
    for id in &ids {
        let Some(spec) = engine.actor(id).and_then(|a| a.components.machine()) else {
            continue;
        };
        if machines.all.get(id).is_some_and(|live| live.spec == *spec) {
            continue;
        }
        begun = true;
        let was = machines.all.remove(id);
        let live = Live::new(&engine, id, spec, was);
        if spec.enabled && !live.trouble.is_empty() {
            complain(id, format!("This machine doesn't run. {}", live.trouble));
        }
        if spec.enabled {
            machines.all.insert(id.clone(), live);
        }
    }
    if begun {
        publish(&engine, &places, machines);
    }
}

fn step(
    engine: NonSend<Engine>,
    time: Res<Time>,
    world: World3,
    places: Query<&Transform, With<ActorId>>,
    mut effects: ResMut<PendingEffects>,
    mut machines: ResMut<Machines>,
) {
    if !engine.running || engine.paused || machines.all.is_empty() {
        return;
    }
    let machines = &mut *machines;
    let mut asks = asked(&engine, &places, &machines.all, &effects);
    asks.extend(
        machines
            .asks
            .drain(..)
            .map(|(machine, ask)| (machine, ask, true)),
    );
    let service = world.service();
    let mut changed = false;
    for (id, live) in &mut machines.all {
        let mut told = Told {
            seconds: time.delta_secs(),
            ..default()
        };
        let mut quiet = Vec::new();
        for (machine, ask, silent) in &asks {
            if machine == id {
                told.asks.push(ask.clone());
                quiet.push(*silent);
            }
        }
        look(&engine, &service, &places, live, &mut told);
        let Some((plan, run)) = &mut live.plan else {
            continue;
        };
        let did = run.step(plan, &told);
        for ((by, answer), silent) in did.answers.iter().zip(quiet) {
            if !answer.ok && !silent {
                complain(by, answer.why.clone());
            }
        }
        live.motors = did.motors;
        if did.changed {
            live.dirty.get_or_insert(0);
        }
        changed |= did.changed || !did.events.is_empty();
        machines
            .told
            .extend(did.events.into_iter().map(|event| (id.clone(), event)));
        lights(live, &mut effects);
    }
    if changed {
        machines.revision += 1;
    }
    publish(&engine, &places, machines);
}

/// Fills in what is measured this step.
fn look(
    engine: &Engine,
    world: &dyn QueryService,
    places: &Query<&Transform, With<ActorId>>,
    live: &mut Live,
    told: &mut Told,
) {
    let Some((plan, run)) = live.plan.take() else {
        return;
    };
    for (i, part) in plan.spec.parts.iter().enumerate() {
        let Some(actor) = live.actor(i).map(str::to_owned) else {
            continue;
        };
        let entity = engine.entities.get(&actor).copied();
        let at = entity.and_then(|e| places.get(e).ok());
        if at.is_none() {
            told.gone.insert(i);
            live.carried.remove(&i);
            continue;
        }
        match &part.does {
            Does::Plate(plate) => {
                // Before the first contacts are in, nobody can say.
                if run.steps < 2 {
                    told.plates.insert(i, None);
                    continue;
                }
                let own: HashSet<&str> = live.bound.parts.iter().flatten().map(|a| &**a).collect();
                let on = engine.touching.get(&actor);
                let count = on.map_or(0, |on| {
                    on.iter()
                        .filter(|id| !own.contains(id.as_str()))
                        .filter_map(|id| engine.actor(id))
                        .filter(|a| {
                            a.components.character_controller().is_some()
                                || a.components
                                    .rigidbody()
                                    .is_some_and(|b| b.body_type == BodyType::Dynamic)
                        })
                        .filter(|a| allows(&plate.takes, &tags(a)))
                        .count()
                });
                told.plates.insert(i, Some(count as u32 >= plate.count));
            }
            Does::Mover(mover) => {
                let by_hand = !matches!(mover.drive, Drive::Joint { .. });
                let entity = entity.expect("it has a place");
                if by_hand && live.carried.get(&i).is_none_or(|c| c.entity != entity) {
                    let stands = *at.expect("it has a place");
                    live.carried
                        .insert(i, taken_up(engine, &actor, entity, &stands));
                }
                let state = &run.movers[&i];
                let Some(mut now) = measure(live, i, mover, &actor, at, state.seen) else {
                    continue;
                };
                if by_hand
                    && matches!(state.phase, Phase::Going | Phase::Back)
                    && let Some(carried) = live.carried.get(&i)
                {
                    let goal = mover.stops[state.to].at;
                    let on = (mover.speed * told.seconds * 2.0).max(mover.within);
                    let next =
                        state.set + on.min((goal - state.set).abs()) * (goal - state.set).signum();
                    now.blocked = place(live, i, mover, next)
                        .and_then(|next| in_way(engine, world, places, carried, next));
                }
                told.movers.insert(i, now);
            }
            _ => {}
        }
    }
    live.plan = Some((plan, run));
}

fn taken_up(engine: &Engine, id: &str, entity: Entity, at: &Transform) -> Carried {
    let family = family(engine, id);
    let actors: Vec<Actor> = family
        .iter()
        .filter_map(|id| engine.actor(id).cloned())
        .collect();
    // Shapes are read as they stand in the document, so its place there is
    // the one to measure them from.
    let ground = Ground::of(&actors, &PhysicsSettings::default());
    let stood = ground.stands(id);
    let (stood, turned) = stood.map_or((at.translation, at.rotation), |(stood, turned)| {
        (from_core(stood), quat_from_core(turned))
    });
    let by = at.rotation * turned.inverse();
    let blocks = (ground.solids.iter())
        .filter(|s| s.body == id)
        .map(|s| Shape {
            at: at.translation + by * (from_core(s.block.at) - stood),
            turn: (by * quat_from_core(s.block.turn)).normalize(),
            half: from_core(s.block.half),
        })
        .collect();
    Carried {
        entity,
        home: (at.translation, at.rotation),
        blocks,
        family,
    }
}

fn lights(live: &mut Live, effects: &mut PendingEffects) {
    let Some((plan, run)) = &live.plan else {
        return;
    };
    for (i, part) in plan.spec.parts.iter().enumerate() {
        let Does::Light(light) = &part.does else {
            continue;
        };
        let color = match run.word(plan, i).as_str() {
            "on" => &light.on,
            "off" => &light.off,
            _ => &light.unknown,
        };
        let Some(actor) = live.bound.parts.get(i).cloned().flatten() else {
            continue;
        };
        if live.lit.get(&i) != Some(color) {
            live.lit.insert(i, color.clone());
            effects.0.push(Effect::SetColor {
                actor,
                color: color.clone(),
            });
        }
    }
}

fn publish(engine: &Engine, places: &Query<&Transform, With<ActorId>>, machines: &mut Machines) {
    let mut views = BTreeMap::new();
    for (id, live) in &machines.all {
        let mut view = match &live.plan {
            Some((plan, run)) => View::of(plan, run, &live.bound),
            None => View::default(),
        };
        view.trouble.clone_from(&live.trouble);
        views.insert(id.clone(), view);
    }
    let players = engine.attached.carriers("CharacterMotor").filter(|id| {
        let motor = engine.actor(id).and_then(|a| {
            a.components.iter().find_map(|c| match c {
                ActorComponent::CharacterMotor { motor } => Some(motor.owner),
                _ => None,
            })
        });
        motor == Some(motor::MotorOwner::Player)
    });
    let near = players
        .filter_map(|id| Some((id.clone(), nearest(engine, places, &machines.all, id)?)))
        .collect();
    let now = MachineSense { views, near };
    if machines.shown.as_deref() != Some(&now) {
        let now = Arc::new(now);
        machines.shown = Some(now.clone());
        sense::publish_machines(now);
    }
}

/// Does what the reducer said to the bodies.
fn carry(
    engine: NonSend<Engine>,
    machines: Res<Machines>,
    mut places: Query<&mut Transform, With<ActorId>>,
) {
    if !engine.running || engine.paused {
        return;
    }
    for live in machines.all.values() {
        let Some((plan, _)) = &live.plan else {
            continue;
        };
        for (part, motor) in &live.motors {
            let (Some(mover), Some(actor)) = (plan.mover(*part), live.actor(*part)) else {
                continue;
            };
            if let Drive::Joint { constraint } = &mover.drive {
                let done = match motor {
                    Motor::Aim(at) | Motor::Put(at) => {
                        joints::run_op(actor, &format!("motor target|{constraint}"), *at)
                    }
                    Motor::LetGo => joints::run_op(actor, &format!("motor off|{constraint}"), 0.0),
                };
                // A joint that is gone shows up as one nobody can measure.
                let _ = done;
                continue;
            }
            let (Motor::Aim(at) | Motor::Put(at)) = motor else {
                continue;
            };
            let entity = engine.entities.get(actor);
            if let (Some(to), Some(Ok(mut now))) = (
                place(live, *part, mover, *at),
                entity.map(|e| places.get_mut(*e)),
            ) && (now.translation != to.0 || now.rotation != to.1)
            {
                (now.translation, now.rotation) = to;
            }
        }
    }
}

/// Passes on what happened, and writes down what is to be kept.
fn tell(mut engine: NonSendMut<Engine>, mut machines: ResMut<Machines>) {
    let machines = &mut *machines;
    for (id, event) in std::mem::take(&mut machines.told) {
        let part = (machines.all.get(&id)).and_then(|live| live.spec.part(&event.part));
        let say = part.map(|p| p.tell.clone()).filter(|t| !t.is_empty());
        if let (Some(name), What::Changed(_)) = (say, &event.what) {
            engine.fire(Event::Message(name));
        }
        machines.log.push((id, event));
    }
    let over = machines.log.len().saturating_sub(200);
    machines.log.drain(..over);
    let mut write = false;
    for (id, live) in &mut machines.all {
        let Some(waited) = &mut live.dirty else {
            continue;
        };
        *waited += 1;
        if *waited < WRITE_EVERY {
            continue;
        }
        live.dirty = None;
        if let Some((plan, run)) = live.plan.as_ref().filter(|_| live.spec.saves) {
            engine.save_data.machines.insert(id.clone(), run.save(plan));
            write = true;
        }
    }
    if write && let Err(why) = crate::world::persist_save_data(&engine) {
        complain("", format!("A machine couldn't be saved: {why}"));
    }
}

/// The states a machine can get into, for whoever asks while it plays.
pub fn judge(plan: &Plan) -> solve::Verdict {
    solve::solve(plan, solve::Tags::of(&plan.spec), solve::Budget::default())
}
