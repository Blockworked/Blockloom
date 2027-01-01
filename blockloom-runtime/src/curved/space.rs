//! Runs a scene whose whole space curves (`blockloom_core::curved::space`)
//! inside a game.
//!
//! The space keeps everyone's true pose. An actor's Transform is only what an
//! author would type for it: how far and which way from the scene's middle.
//! Rapier holds nothing of such a scene, and nothing is asked flat.

use super::{complain, saved_ok};
use crate::engine::{ActorId, Engine, PendingEffects};
use crate::physics_install::PlannedCollider;
use crate::simulation::{SimStep, is_authority};
use bevy::prelude::*;
use blockloom_core::curved::CurvedSense;
use blockloom_core::curved::frame::Frame;
use blockloom_core::curved::free::Moves;
use blockloom_core::curved::kernel::volume::{Pose, about};
use blockloom_core::curved::motion::{Saved, Steer};
use blockloom_core::curved::space::SpaceWorld;
use blockloom_core::physics::{ContactPayload, PhysicsPlan};
use blockloom_core::project::Project;
use blockloom_core::scene::Axis;
use blockloom_core::sense;
use blockloom_core::vm::Effect;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// The space of the scene that runs, or nothing in any other scene.
#[derive(Resource, Default)]
pub struct CurvedSpace(pub Option<SpaceWorld>);

impl CurvedSpace {
    pub fn get(&self) -> Option<&SpaceWorld> {
        self.0.as_ref()
    }
}

/// What the run keeps about its space beside the space itself.
#[derive(Resource, Default)]
pub struct SpaceRun {
    /// Where the scene has everyone, for starting over.
    home: Saved,
    fresh: bool,
    serial: u64,
    scene: String,
    /// The collider of each of the space's things, in its order.
    bodies: Vec<Entity>,
    touching: BTreeSet<(usize, usize)>,
    since: u32,
    said: HashSet<String>,
    /// Everyone who left the place the scene gave them.
    moved: HashMap<String, Pose>,
    /// What was last written to each Transform, to know when somebody else
    /// wrote one.
    written: HashMap<String, (Vec3, Quat)>,
    cuts: u64,
    /// How far the pointer had been moved when it was last read.
    looked: Option<[f64; 2]>,
    jumped: bool,
    pub trouble: BTreeMap<String, &'static str>,
}

/// The last two steps, for a picture in between.
#[derive(Resource, Default)]
pub struct SpaceSeen {
    pub before: Option<Arc<Frame>>,
    pub now: Option<Arc<Frame>>,
}

impl SpaceSeen {
    pub(crate) fn push(&mut self, frame: Arc<Frame>) {
        self.before = self.now.replace(frame);
    }
}

/// True in a scene whose whole space curves.
pub fn is_space(space: Option<Res<CurvedSpace>>) -> bool {
    space.is_some_and(|s| s.0.is_some())
}

pub(super) fn register_simulation(app: &mut App) {
    app.init_resource::<CurvedSpace>()
        .init_resource::<SpaceRun>()
        .init_resource::<SpaceSeen>()
        .add_systems(
            FixedUpdate,
            begin
                .after(SimStep::Sample)
                .before(SimStep::PluginInput)
                .in_set(crate::world::SimulationSet)
                .run_if(is_space)
                .run_if(is_authority),
        )
        .add_systems(
            FixedUpdate,
            ask.after(SimStep::Lifetimes)
                .before(SimStep::Common)
                .in_set(crate::world::SimulationSet)
                .run_if(is_space)
                .run_if(is_authority),
        );
}

/// Puts a scene in its space in place of the ordinary physics.
pub(crate) fn install(
    commands: &mut Commands,
    project: &Project,
    entities: &HashMap<String, Entity, impl std::hash::BuildHasher>,
    plan: &PhysicsPlan,
) {
    let mut space = SpaceWorld::new(
        &project.world.geometry,
        &project.actors,
        plan,
        &project.physics.layers,
    );
    space.gravity = f64::from(-project.world.gravity[1]);
    let bodies = (space.things().iter())
        .map(|thing| match entities.get(&thing.actor) {
            Some(&owner) => commands
                .spawn((
                    ChildOf(owner),
                    PlannedCollider {
                        id: thing.id.clone(),
                        actor: thing.actor.clone(),
                        body: thing.body.clone(),
                        filter: thing.filter,
                        trigger: thing.trigger,
                        queryable: thing.queryable,
                    },
                ))
                .id(),
            None => Entity::PLACEHOLDER,
        })
        .collect();
    let run = SpaceRun {
        home: space.save(),
        fresh: true,
        scene: project.active_scene.clone(),
        bodies,
        ..SpaceRun::default()
    };
    // Blocks that run before the first step ask about it too.
    let frame = Arc::new(Frame::of(&space, &HashMap::new(), 0));
    publish(Some(frame.clone()));
    commands.insert_resource(SpaceSeen {
        before: None,
        now: Some(frame),
    });
    commands.insert_resource(run);
    commands.insert_resource(CurvedSpace(Some(space)));
}

/// A Transform as the pose its author would mean by it.
pub(crate) fn pose_of(space: &SpaceWorld, at: &Transform) -> Pose {
    space.space().typed(
        at.translation.to_array().map(f64::from),
        at.rotation.to_array().map(f64::from),
    )
}

/// What to type for a pose.
pub(crate) fn typed(space: &SpaceWorld, pose: &Pose) -> (Vec3, Quat) {
    let (at, turn) = space.space().type_out(pose);
    (
        Vec3::from_array(at.map(|v| v as f32)),
        Quat::from_array(turn.map(|v| v as f32)).normalize(),
    )
}

/// Before the first step of a run, or after another save was opened: puts
/// everyone where the save left them. Every step: takes in what else moved.
fn begin(
    engine: NonSend<Engine>,
    time: Res<Time<Fixed>>,
    mut space: ResMut<CurvedSpace>,
    mut run: ResMut<SpaceRun>,
    places: Query<(&ActorId, &Transform), Changed<Transform>>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let Some(space) = space.0.as_mut() else {
        return;
    };
    let run = &mut *run;
    space.timestep = f64::from(time.timestep().as_secs_f32());
    space.begin();
    if run.fresh || run.serial != engine.save_serial {
        let again = !run.fresh;
        run.fresh = false;
        run.serial = engine.save_serial;
        let saved = (space.geometry.remembers)
            .then(|| engine.save_data.spaces.get(&run.scene).cloned())
            .flatten();
        let mut put = false;
        if let Some(saved) = saved {
            match space.load(&saved) {
                Ok(()) => put = true,
                Err(why) => complain(
                    "",
                    format!(
                        "The places saved in {} weren't used: {why}. Everyone starts where the scene has them",
                        run.scene
                    ),
                ),
            }
        }
        if !put && again {
            let _ = space.load(&run.home.clone());
            put = true;
        }
        if put {
            run.cuts += 1;
            for (id, pose) in space.actors() {
                run.moved.insert(id.clone(), *pose);
            }
        }
        return;
    }
    for (id, at) in &places {
        let now = (at.translation, at.rotation);
        let Some(was) = run.written.get(&id.0) else {
            run.written.insert(id.0.clone(), now);
            continue;
        };
        if *was != now {
            let pose = pose_of(space, at);
            space.put(&id.0, pose, true);
            run.moved.insert(id.0.clone(), pose);
            run.written.insert(id.0.clone(), now);
        }
    }
}

/// What the player asks of a mover, from the same actions every other player
/// preset uses.
fn steer(run: &mut SpaceRun, spec: &blockloom_core::curved::free::MoverSpec, dt: f64) -> Steer {
    let jumped = &mut run.jumped;
    let looked = &mut run.looked;
    sense::read(|s| {
        let action = |name: &str| s.actions.get(name).copied().unwrap_or_default();
        let held = |name: &str| f64::from(u8::from(action(name).held));
        let stick = action("Move").vector.map(f64::from);
        let jump = action("Jump").held;
        let flies = spec.moves == Moves::Fly;
        let rise = if flies {
            held("Jump") - held("Crouch")
        } else {
            0.0
        };
        let was = looked.replace(s.look).unwrap_or(s.look);
        let per = f64::from(spec.look).to_radians() / 100.0;
        let axis = |name: &str| {
            let v = f64::from(s.gamepad_axes.get(name).copied().unwrap_or(0.0));
            if v.abs() < 0.12 { 0.0 } else { v }
        };
        let pad = 2.6 * dt;
        let look = [
            (s.look[0] - was[0]) * per + axis("rightstickx") * pad,
            (was[1] - s.look[1]) * per + axis("rightsticky") * pad,
        ];
        let now = Steer {
            wish: [stick[0], rise, -stick[1]],
            sprint: action("Sprint").held,
            jump: jump && !*jumped,
            look: if spec.camera { look } else { [0.0; 2] },
            roll: f64::from(action("Roll").vector[0]),
        };
        *jumped = jump;
        now
    })
}

/// Moves everything by a step: what was sent somewhere, then movers, then what
/// they carry and what drifts.
pub(crate) fn step(
    engine: NonSend<Engine>,
    mut space: ResMut<CurvedSpace>,
    mut run: ResMut<SpaceRun>,
    mut places: Query<(&mut Transform, &mut GlobalTransform), With<ActorId>>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let Some(space) = space.0.as_mut() else {
        return;
    };
    let run = &mut *run;
    let dt = space.timestep;
    space.glide();
    let mut wishes = BTreeMap::new();
    for (id, mover) in space.movers().clone() {
        wishes.insert(id, steer(run, &mover.spec, dt));
    }
    space.step(&wishes);
    run.trouble = (space.movers().iter())
        .filter_map(|(id, m)| Some((id.clone(), m.trouble?)))
        .collect();
    let ids: Vec<(String, Pose)> = space.actors().map(|(id, p)| (id.clone(), *p)).collect();
    for (id, pose) in ids {
        let Some(&entity) = engine.entities.get(&id) else {
            continue;
        };
        let changed = run.moved.get(&id) != Some(&pose);
        let free = space.movers().contains_key(&id) || space.props().contains_key(&id);
        if !changed || (!free && !run.moved.contains_key(&id) && !space.is_taken(&id)) {
            continue;
        }
        let Ok((mut at, mut global)) = places.get_mut(entity) else {
            continue;
        };
        run.moved.insert(id.clone(), pose);
        let (to, turn) = typed(space, &pose);
        at.translation = to;
        at.rotation = turn;
        run.written.insert(id, (to, turn));
        *global = GlobalTransform::from(*at);
    }
}

/// Does what blocks asked of anyone's place, in the order they asked, and
/// turns down what only works in flat space.
fn ask(
    engine: NonSend<Engine>,
    mut space: ResMut<CurvedSpace>,
    mut run: ResMut<SpaceRun>,
    mut effects: ResMut<PendingEffects>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let Some(space) = space.0.as_mut() else {
        return;
    };
    let run = &mut *run;
    let mut kept = Vec::with_capacity(effects.0.len());
    for effect in std::mem::take(&mut effects.0) {
        if let Effect::SetGravity { gravity } = &effect {
            space.gravity = f64::from(-gravity[1]);
        }
        if let Effect::Verb {
            actor, verb, args, ..
        } = &effect
            && verb.starts_with("space_")
        {
            if let Err(why) = verb_of(space, run, actor, verb, args)
                && run.said.insert(format!("{actor}: {why}"))
            {
                complain(actor, why);
            }
            continue;
        }
        let Some(actor) = crate::world::effect_actor(&effect).cloned() else {
            kept.push(effect);
            continue;
        };
        match moved(&engine, space, &actor, &effect) {
            Some(Ok((pose, seconds))) => {
                let done = if seconds > 0.0 {
                    space.send(&actor, pose, seconds)
                } else {
                    let jump = matches!(effect, Effect::GoTo { .. });
                    if jump {
                        run.cuts += 1;
                    }
                    space.put(&actor, pose, !jump);
                    Ok(())
                };
                run.moved.entry(actor.clone()).or_insert(Pose::MIDDLE);
                if let Err(why) = done
                    && run.said.insert(format!("{actor}: {why}"))
                {
                    complain(&actor, why);
                }
            }
            Some(Err(why)) => {
                if run.said.insert(format!("{actor}: {why}")) {
                    complain(&actor, why);
                }
            }
            None => kept.push(effect),
        }
    }
    effects.0 = kept;
}

/// One of a verb's numbers, and nothing where it was left out.
fn number(args: &[serde_json::Value], i: usize) -> Result<f64, String> {
    args.get(i).map_or(Ok(0.0), |a| {
        a.as_f64()
            .ok_or_else(|| format!("{a} isn't a number: give one"))
    })
}

fn verb_of(
    space: &mut SpaceWorld,
    run: &mut SpaceRun,
    actor: &str,
    verb: &str,
    args: &[serde_json::Value],
) -> Result<(), String> {
    let n = |i: usize| -> Result<f64, String> { number(args, i) };
    let mover = |space: &SpaceWorld| {
        (space.movers().contains_key(actor))
            .then_some(())
            .ok_or("Only an actor with a SpaceMover can do this: add one to it")
    };
    match verb {
        "space_grab" => space.grab(actor).map(|_| run.since = super::WRITE_EVERY),
        "space_drop" | "space_throw" => {
            mover(space)?;
            let speed = if verb == "space_throw" { n(0)? } else { 0.0 };
            space.release(actor, speed);
            run.since = super::WRITE_EVERY;
            Ok(())
        }
        "space_steer" => {
            mover(space)?;
            let wish = [n(0)?, n(1)?, -n(2)?];
            if let Some(mover) = space.mover_mut(actor) {
                mover.asked.wish = wish;
            }
            Ok(())
        }
        "space_push" => space
            .set_velocity(actor, [n(0)?, n(1)?, -n(2)?])
            .then_some(())
            .ok_or_else(|| "Only a SpaceMover or a SpaceProp goes by itself: add one".into()),
        "space_spin" => space
            .set_spin(actor, [n(0)?, n(1)?, n(2)?].map(f64::to_radians))
            .then_some(())
            .ok_or_else(|| "Only a SpaceProp spins by itself: add one".into()),
        "space_go" => {
            let from = *space.pose(actor).ok_or("It isn't in this space")?;
            let to = space.space().travel(&from, [n(0)?, n(1)?, -n(2)?]);
            run.moved.entry(actor.to_string()).or_insert(Pose::MIDDLE);
            space.send(actor, to, n(3)?).map_err(str::to_string)
        }
        "space_start_over" => {
            space.load(&run.home.clone())?;
            run.cuts += 1;
            run.since = super::WRITE_EVERY;
            Ok(())
        }
        _ => Err(format!("\"{verb}\" isn't something to do in curved space")),
    }
}

const FLAT_ONLY: &str = "That is worked out in flat space only";

/// Where an effect brings an actor and in how many seconds, or why it can't.
/// `None` leaves it to the rest of the engine.
fn moved(
    engine: &Engine,
    world: &SpaceWorld,
    actor: &str,
    effect: &Effect,
) -> Option<Result<(Pose, f64), &'static str>> {
    let from = *world.pose(actor)?;
    let space = world.space();
    let axis_of = |axis: &Axis| {
        let mut v = [0.0; 3];
        v[axis.index()] = 1.0;
        v
    };
    let wide = |v: &[f32; 3]| v.map(f64::from);
    Some(Ok(match effect {
        Effect::Move { steps, .. } => (space.travel(&from, [0.0, 0.0, -f64::from(*steps)]), 0.0),
        Effect::GoTo { position, .. } => {
            let (_, turn) = space.type_out(&from);
            (space.typed(wide(position), turn), 0.0)
        }
        Effect::ChangePosition { axis, by, .. } => {
            let (mut at, turn) = space.type_out(&from);
            at[axis.index()] += f64::from(*by);
            (space.typed(at, turn), 0.0)
        }
        Effect::Glide {
            target, seconds, ..
        } => {
            let (_, turn) = space.type_out(&from);
            (
                space.typed(wide(target), turn),
                f64::from(*seconds).max(1e-6),
            )
        }
        Effect::Turn { axis, degrees, .. } => {
            let by = about(axis_of(axis), f64::from(*degrees).to_radians());
            (space.times(&from, &Pose::turned(by)), 0.0)
        }
        Effect::SetRotation { axis, degrees, .. } => {
            let (at, turn) = space.type_out(&from);
            let mut angles = blockloom_core::curved::space::angles_of(turn);
            angles[axis.index()] = *degrees;
            (
                space.typed(at, blockloom_core::curved::space::turn_of(angles)),
                0.0,
            )
        }
        Effect::PointTowards { target, .. } => {
            let Some(to) = crate::world::resolve_actor(engine, target, target)
                .and_then(|id| world.pose(&id).copied())
            else {
                return Some(Err("It has nothing to point towards there"));
            };
            let way = space.way(&from, to.at());
            if way.distance < 1e-9 {
                return Some(Ok((from, 0.0)));
            }
            let along = Vec3::from_array(way.along.map(|v| (v / way.distance) as f32));
            let by = Quat::from_rotation_arc(Vec3::NEG_Z, along.normalize());
            let by = by.to_array().map(f64::from);
            (space.times(&from, &Pose::turned(by)), 0.0)
        }
        Effect::NavigateTo { .. } => {
            return Some(Err(
                "Routes are planned in flat space only: use 'take me straight' here",
            ));
        }
        Effect::SetBody { .. }
        | Effect::ApplyImpulse { .. }
        | Effect::AddForce { .. }
        | Effect::SetVelocity { .. } => {
            return Some(Err(
                "The flat physics blocks don't reach here: use 'send me' on a SpaceProp or a SpaceMover",
            ));
        }
        Effect::SetParent { .. } => {
            return Some(Err("Parents can't change in curved space while it plays"));
        }
        Effect::CreateClone { .. } | Effect::CreateActor { .. } => {
            return Some(Err(
                "New actors can't join curved space while it plays: put them in the scene and show them",
            ));
        }
        Effect::AttachComponent { .. } | Effect::DetachComponent { .. } => {
            return Some(Err(
                "Components can't change in curved space while it plays",
            ));
        }
        Effect::SetScale { .. } | Effect::TweenScale { .. } if !world.of(actor).is_empty() => {
            return Some(Err(
                "A solid keeps its size in curved space: remove its collider to grow it",
            ));
        }
        Effect::TweenRotation { .. } => {
            return Some(Err(
                "Turning smoothly isn't worked out here: turn it a little each step",
            ));
        }
        Effect::StrikeLightning { .. }
        | Effect::Fracture { .. }
        | Effect::Splash { .. }
        | Effect::PuffSmoke { .. }
        | Effect::SpawnDecal(_)
        | Effect::BurstParticles { .. }
        | Effect::Say { .. } => return Some(Err(FLAT_ONLY)),
        _ => return None,
    }))
}

/// Closes one step: who touches whom, what blocks and the picture see next,
/// and what the save keeps.
pub(crate) fn finish(
    mut engine: NonSendMut<Engine>,
    space: Res<CurvedSpace>,
    mut run: ResMut<SpaceRun>,
    mut seen: ResMut<SpaceSeen>,
    planned: Query<&PlannedCollider>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let Some(space) = space.get() else {
        return;
    };
    let run = &mut *run;
    let mut now = BTreeSet::new();
    for (i, thing) in space.things().iter().enumerate() {
        if thing.mover || space.props().contains_key(&thing.actor) {
            now.extend(space.touching(i).into_iter().map(|j| (i.min(j), i.max(j))));
        }
    }
    let sensor = |&(a, b): &(usize, usize)| space.things()[a].trigger || space.things()[b].trigger;
    let report = |pair: &(usize, usize), started| crate::contacts::Seen {
        interval: 0,
        a: run.bodies[pair.0],
        b: run.bodies[pair.1],
        started,
        sensor: sensor(pair),
        removed: false,
    };
    let mut met: Vec<_> = run
        .touching
        .difference(&now)
        .map(|p| report(p, false))
        .collect();
    met.extend(now.difference(&run.touching).map(|p| report(p, true)));
    let who = |engine: &Engine, entity: Entity| {
        let planned = planned.get(entity).ok()?;
        Some(crate::contacts::Who {
            owner: *engine.entities.get(&planned.actor)?,
            actor: Some(planned.actor.as_str()),
            planned: Some(planned),
            moving: planned.body.is_some() || space.props().contains_key(&planned.actor),
            disabled: false,
        })
    };
    let refresh = |each: &mut crate::contacts::Refresh<'_>| {
        for pair in now.iter().filter(|p| !sensor(p)) {
            each.pair(run.bodies[pair.0], run.bodies[pair.1], false, |_| {});
        }
    };
    crate::contacts::track(
        &mut engine,
        &met,
        who,
        |_| Some(ContactPayload::default()),
        refresh,
        |_, endpoint| endpoint.body.is_some(),
    );
    run.touching = now;
    let frame = Arc::new(Frame::of(space, &run.moved, run.cuts));
    seen.push(frame.clone());
    publish(Some(frame));
    if !space.geometry.remembers {
        return;
    }
    run.since += 1;
    if run.since < super::WRITE_EVERY {
        return;
    }
    run.since = 0;
    let saved = space.save();
    if engine.save_data.spaces.get(&run.scene) == Some(&saved) {
        return;
    }
    engine.save_data.spaces.insert(run.scene.clone(), saved);
    saved_ok(&engine);
}

/// Lets blocks ask about the space.
pub(crate) fn publish(frame: Option<Arc<Frame>>) {
    sense::publish_curved(Arc::new(CurvedSense {
        frame,
        ..CurvedSense::default()
    }));
}
