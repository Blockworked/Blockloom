//! Plays one prop of a scene by itself, in a world of its own with the
//! game's real physics, and writes down what it does after every step: what
//! an editor holds against an example of how it should move.
//!
//! It plays and looks, and nothing more. What to make of it is up to who
//! asked, and a built game refuses it.

use crate::engine::{Engine, PhysicsPose, PrevPose};
use bevy::prelude::*;
use blockloom_core::physics::joints::{ConstraintKind, ConstraintPlan, ConstraintSpec};
use blockloom_core::physics::watch::{
    Ask, Cast, Facts, Load, Push, SOLID, Seen, Start, Test, Touch,
};
use blockloom_core::physics::{
    BodyType, ContactKind, ContactPhase, MassSource, PhysicsPlan, RigidbodySpec,
};
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::Mode;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Ten minutes at 60 steps a second.
const LONGEST: u32 = 36_000;
const LOAD: &str = "watched load";

/// `blockloom-runtime --watch-prop <pack file> [project folder]`: reads one
/// [`Ask`] a line and answers each with a line of what was seen, by cast and
/// then by test.
pub fn main(args: &[String]) -> i32 {
    // A game that was built has its pack beside it. It is there to be played.
    if blockloom_core::pack::beside_exe().is_some() {
        eprintln!("This is a built game: open its project in Blockloom to watch a prop");
        return 2;
    }
    let Some(file) = args.get(2) else {
        eprintln!("--watch-prop needs a pack file");
        return 2;
    };
    let pack = std::fs::read_to_string(file)
        .map_err(|e| format!("{file}: {e}"))
        .and_then(|text| blockloom_core::pack::GamePack::from_json(&text, file));
    let project = match pack {
        Ok(pack) => pack.project,
        Err(why) => {
            eprintln!("{why}");
            return 2;
        }
    };
    let dir = args.get(3).map(PathBuf::from);
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let answer = serde_json::from_str::<Ask>(&line)
            .map_err(|e| e.to_string())
            .map(|ask| watch(&project, dir.as_deref(), &ask));
        let told = match answer {
            Ok(seen) => serde_json::json!({"seen": seen}),
            Err(why) => serde_json::json!({"trouble": why}),
        };
        if writeln!(out, "{told}").and_then(|()| out.flush()).is_err() {
            break;
        }
    }
    0
}

/// Plays every cast through every test, a few at a time.
pub fn watch(project: &Project, dir: Option<&Path>, ask: &Ask) -> Vec<Vec<Seen>> {
    let (wide, next) = (ask.tests.len(), AtomicUsize::new(0));
    let whole = ask.casts.len() * wide;
    let hands = std::thread::available_parallelism().map_or(2, usize::from);
    let done = std::sync::Mutex::new(vec![Seen::default(); whole]);
    std::thread::scope(|scope| {
        for _ in 0..hands.min(whole) {
            scope.spawn(|| {
                loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    if n >= whole {
                        break;
                    }
                    let (cast, test) = (&ask.casts[n / wide], &ask.tests[n % wide]);
                    // A running game keeps its bodies by thread, so each go
                    // has a thread that nothing ran on before.
                    let seen = std::thread::scope(|own| {
                        let go = || one(project, dir, ask, cast, test);
                        std::thread::Builder::new()
                            .stack_size(16 << 20)
                            .spawn_scoped(own, go)
                            .map_err(|e| e.to_string())
                            .and_then(|go| go.join().map_err(|_| "It broke off".to_string()))
                    });
                    let seen = seen.and_then(|seen| seen).unwrap_or_else(|why| Seen {
                        trouble: Some(why),
                        ..Seen::default()
                    });
                    done.lock().unwrap_or_else(|e| e.into_inner())[n] = seen;
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    (0..ask.casts.len())
        .map(|_| {
            let rest = done.split_off(wide.min(done.len()));
            std::mem::replace(&mut done, rest)
        })
        .collect()
}

/// What is written down while it plays.
#[derive(Resource)]
struct Look {
    actor: String,
    hinge: Option<String>,
    most: u32,
    seen: Seen,
}

fn look(engine: NonSend<Engine>, mut look: ResMut<Look>, places: Query<&PhysicsPose>) {
    if !engine.running || engine.paused || look.seen.ticks >= look.most {
        return;
    }
    look.seen.ticks += 1;
    let tick = look.seen.ticks;
    let place = engine.entities.get(&look.actor);
    let place = place.and_then(|e| places.get(*e).ok());
    let place = place.map_or([f32::NAN; 3], |p| p.0.translation.to_array());
    look.seen.places.push(place);
    if let Some(handle) = &look.hinge {
        let status = blockloom_core::physics::joints::status(&look.actor, handle);
        let turn = status.filter(|s| s.measured && !s.broken);
        look.seen.turns.push(turn.map_or(f32::NAN, |s| s.position));
    }
    look.seen.lost = engine.contacts.unnamed();
    let own = look.actor.clone();
    for event in engine.contacts.made_in(engine.contact_ticks) {
        if event.phase == ContactPhase::Stay || !event.edge {
            continue;
        }
        let with = match (event.a.actor == own, event.b.actor == own) {
            (true, false) => &event.b.actor,
            (false, true) => &event.a.actor,
            _ => continue,
        };
        look.seen.touches.push(Touch {
            tick,
            phase: event.phase,
            with: with.clone(),
            trigger: event.kind == ContactKind::Trigger,
        });
    }
}

/// The joint a prop turns or slides by, if it has one that is on.
fn joint<'a>(actor: &'a Actor, kinds: &[ConstraintKind]) -> Option<(String, &'a ConstraintSpec)> {
    let mut all = actor.components.constraints().enumerate();
    all.find(|(_, c)| c.enabled && kinds.contains(&c.kind))
        .map(|(n, c)| (c.handle(n), c))
}

/// Which way a slider or a spring lets a prop go, in the world.
fn outward(plan: &ConstraintPlan, at: &Transform, other: Option<Transform>, mode: Mode) -> Vec3 {
    if plan.spec.kind == ConstraintKind::Spring {
        let own = *at * Vec3::from(plan.frames.position_a);
        let other = other.unwrap_or_default() * Vec3::from(plan.frames.position_b);
        return (own - other).normalize_or(Vec3::Y);
    }
    let way = at.rotation * Quat::from_array(plan.frames.rotation_a) * Vec3::X;
    match mode {
        Mode::ThreeD => way,
        Mode::TwoD => way.truncate().extend(0.0),
    }
    .normalize_or(Vec3::X)
}

/// Leaves only what physics acts on.
fn quiet(project: &mut Project) {
    for actor in &mut project.active_scene_mut().actors {
        actor.graph = Default::default();
        let own: Vec<String> = actor
            .components
            .iter()
            .map(|c| c.name().to_string())
            .filter(|name| !SOLID.contains(&name.as_str()))
            .collect();
        for name in own {
            actor.components.remove(&name);
        }
    }
    project.systems.clear();
    project.living = Default::default();
    project.simulation = None;
}

fn hang(project: &mut Project, prop: &Actor, load: &Load) -> Result<(), String> {
    if !(load.mass.is_finite() && load.mass > 0.0) {
        return Err("A weight needs to weigh something: give it a mass over 0".into());
    }
    let mode = project.world.mode;
    let mut weight = Actor::blank(LOAD, mode);
    weight.id = LOAD.into();
    for part in ["Look", "Body"] {
        weight.components.remove(part);
    }
    let spot = crate::world::transform_of(&prop.placement()) * Vec3::from(load.at);
    weight.components.placement_mut().position = spot.to_array();
    let library = project.physics.materials.clone();
    let scene = project.active_scene_mut();
    scene.actors.push(weight);
    let body = RigidbodySpec {
        mass: MassSource::Explicit { mass: load.mass },
        angular_damping: 0.0,
        ..RigidbodySpec::default()
    };
    scene.set_rigidbody(LOAD, body, &library)?;
    let pin = ConstraintSpec {
        kind: match mode {
            Mode::ThreeD => ConstraintKind::Ball,
            Mode::TwoD => ConstraintKind::Hinge,
        },
        target: prop.id.clone(),
        ..ConstraintSpec::default()
    };
    scene.add_constraint(LOAD, pin, &library).map(|_| ())
}

/// The line a prop turns about, in the world: a spot on it and its way.
fn axis(plan: &ConstraintPlan, at: &Transform, mode: Mode) -> (Vec3, Vec3) {
    let spot = at.translation + at.rotation * Vec3::from(plan.frames.position_a);
    let way = match mode {
        Mode::ThreeD => at.rotation * Quat::from_array(plan.frames.rotation_a) * Vec3::X,
        Mode::TwoD => Vec3::Z,
    };
    (spot, way.normalize_or(Vec3::Z))
}

fn one(
    project: &Project,
    dir: Option<&Path>,
    ask: &Ask,
    cast: &Cast,
    test: &Test,
) -> Result<Seen, String> {
    let id = ask.actor.as_str();
    let mut project = project.clone();
    // It keeps its hands off the game's own saves.
    project.id = Project::starter("Watch", project.world.mode).id;
    let mode = project.world.mode;
    for actor in &cast.actors {
        let own = project.actor_mut(&actor.id);
        *own.ok_or("An actor to put in isn't in the scene")? = actor.clone();
    }
    if let Some(physics) = &cast.physics {
        project.physics = physics.clone();
    }
    if !test.blocks {
        quiet(&mut project);
    }
    let prop = project
        .actor(id)
        .ok_or("That actor isn't in the open scene: pick one that is")?
        .clone();
    if test.ticks == 0 || test.ticks > LONGEST {
        return Err(format!("It can be watched for 1 to {LONGEST} steps"));
    }
    if test.start.is_some() || test.load.is_some() {
        let body = prop.components.rigidbody();
        if !body.is_some_and(|b| b.body_type == BodyType::Dynamic && b.simulated) {
            return Err("Only a Dynamic Rigidbody can be let go: give the actor one".into());
        }
        if prop.parent().is_some() {
            return Err("It hangs off another actor: take it off its parent first".into());
        }
    }
    if let Some(load) = &test.load {
        hang(&mut project, &prop, load)?;
    }
    crate::machines::trial::shapes(&project, dir)?;
    let slides = [ConstraintKind::Slider, ConstraintKind::Spring];
    let handle = joint(&prop, &[ConstraintKind::Hinge]).map(|(handle, _)| handle);
    let sledge = joint(&prop, &slides).map(|(handle, _)| handle);
    let gravity = Vec3::from(project.world.gravity);
    let plan = PhysicsPlan::build(&project.actors, mode, &project.physics);
    let planned = |handle: &Option<String>| {
        let mut all = plan.constraints.iter();
        all.find(|c| c.actor == id && Some(&c.handle) == handle.as_ref())
            .cloned()
    };
    let (joint, sledge) = (planned(&handle), planned(&sledge));

    blockloom_core::value::register_blockloom_operators();
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut engine = Engine::new(rx, mode);
    let rate = project.world.fixed_rate;
    engine.vm.load(&project);
    engine.project = project;
    (engine.project_dir, engine.cooks) = (dir.map(Path::to_path_buf), true);
    let mut app = crate::simulation::headless(engine, mode, true);
    app.insert_resource(Look {
        actor: id.into(),
        hinge: handle,
        most: test.ticks,
        seen: Seen {
            rate,
            ..Seen::default()
        },
    });
    // The first one makes the world, and no step is taken in it yet.
    app.update();
    let entity = |app: &App, id: &str| app.world().non_send::<Engine>().entities.get(id).copied();
    let own = entity(&app, id).ok_or("The world came up without it")?;
    let rest = app.world().get::<Transform>(own).copied();
    let rest = rest.ok_or("The world came up without it")?;
    let line = joint.as_ref().map(|joint| axis(joint, &rest, mode));
    let way = ask.along.map(|way| match sledge.as_ref() {
        _ if Vec3::from(way).length() > 1e-6 => Vec3::from(way).normalize(),
        Some(plan) => {
            let other = plan.target.as_deref().and_then(|id| entity(&app, id));
            let other = other.and_then(|e| app.world().get::<Transform>(e).copied());
            outward(plan, &rest, other, mode)
        }
        None => Vec3::X,
    });
    if let Some(start) = &test.start {
        let bodies = [Some(own), entity(&app, LOAD)];
        let lift = start.height.map_or(0.0, |h| h - rest.translation.y);
        for body in bodies.into_iter().flatten() {
            let_go(&mut app, body, start, lift, (line, way), mode);
        }
        if let Some(push) = &start.push {
            shove(&mut app, own, push, line, way);
        }
    }
    {
        let at = app.world().get::<Transform>(own).copied().unwrap_or(rest);
        let (speed, spin) = speed(&app, own, line);
        let mut look = app.world_mut().resource_mut::<Look>();
        (look.seen.speed, look.seen.spin) = (speed, spin);
        look.seen.places.push(at.translation.to_array());
        if look.hinge.is_some() {
            let turn = test.start.map_or(0.0, |s| s.turn);
            look.seen.turns.push(turn);
        }
        if let Some(way) = way {
            look.seen.way = way.to_array();
        }
    }
    app.add_systems(FixedPostUpdate, look.after(crate::record::record));
    // A world that stands still must not keep anybody waiting.
    for _ in 0..test.ticks + 8 {
        app.update();
        if app.world().resource::<Look>().seen.ticks >= test.ticks {
            break;
        }
    }
    let mut facts = facts(&app, own, line, &rest, gravity, test.load.as_ref());
    let mut seen = std::mem::take(&mut app.world_mut().resource_mut::<Look>().seen);
    if let Some(way) = way {
        facts.along = gravity.dot(way);
        facts.press = gravity.reject_from_normalized(way).length();
        let out = |at: &[f32; 3]| (Vec3::from(*at) - rest.translation).dot(way);
        seen.outs = seen.places.iter().map(out).collect();
    }
    seen.facts = facts;
    if seen.ticks < test.ticks {
        return Err(format!(
            "The game took {} steps of {}: play the scene to see what stops it",
            seen.ticks, test.ticks
        ));
    }
    Ok(seen)
}

fn let_go(
    app: &mut App,
    body: Entity,
    start: &Start,
    lift: f32,
    (line, way): (Option<(Vec3, Vec3)>, Option<Vec3>),
    mode: Mode,
) {
    let Some(mut at) = app.world().get::<Transform>(body).copied() else {
        return;
    };
    let (mut speed, mut spin) = (Vec3::from(start.speed), Vec3::ZERO);
    if let Some((spot, way)) = line {
        let turn = Quat::from_axis_angle(way, start.turn.to_radians());
        at.translation = spot + turn * (at.translation - spot);
        at.rotation = (turn * at.rotation).normalize();
        spin = way * start.spin.to_radians();
        speed += spin.cross(at.translation - spot);
    }
    if let Some(way) = way {
        at.translation += way * start.out;
        speed += way * start.run;
    }
    at.translation.y += lift;
    let mut entity = app.world_mut().entity_mut(body);
    entity.insert((at, GlobalTransform::from(at)));
    if let Some(mut pose) = entity.get_mut::<PhysicsPose>() {
        pose.0 = at;
    }
    if let Some(mut pose) = entity.get_mut::<PrevPose>() {
        pose.0 = at;
    }
    match mode {
        Mode::ThreeD => {
            entity.insert(bevy_rapier3d::prelude::Velocity {
                linear: speed,
                angular: spin,
            });
        }
        Mode::TwoD => {
            entity.insert(bevy_rapier2d::prelude::Velocity {
                linear: speed.truncate(),
                angular: spin.z,
            });
        }
    }
}

fn speed(app: &App, body: Entity, line: Option<(Vec3, Vec3)>) -> ([f32; 3], f32) {
    let world = app.world();
    let three = world.get::<bevy_rapier3d::prelude::Velocity>(body);
    let two = world.get::<bevy_rapier2d::prelude::Velocity>(body);
    let (linear, angular) = match (three, two) {
        (Some(v), _) => (v.linear, v.angular),
        (_, Some(v)) => (v.linear.extend(0.0), Vec3::Z * v.angular),
        _ => (Vec3::ZERO, Vec3::ZERO),
    };
    let spin = line.map_or(0.0, |(_, way)| angular.dot(way).to_degrees());
    (linear.to_array(), spin)
}

/// Gives the prop a push that the next step takes in.
fn shove(app: &mut App, body: Entity, push: &Push, line: Option<(Vec3, Vec3)>, way: Option<Vec3>) {
    let Some(at) = app.world().get::<Transform>(body).copied() else {
        return;
    };
    let middle = middle(app, body).unwrap_or_default();
    let out = at.rotation * (Vec3::from(push.at) - middle);
    let toward = match line {
        Some((spot, axis)) => axis.cross(at * Vec3::from(push.at) - spot),
        None => way.unwrap_or(Vec3::Y),
    };
    let by = toward.normalize_or_zero() * push.by;
    let turn = out.cross(by);
    let mut entity = app.world_mut().entity_mut(body);
    if let Some(mut own) = entity.get_mut::<bevy_rapier3d::prelude::ExternalImpulse>() {
        own.impulse += by;
        own.torque_impulse += turn;
    }
    if let Some(mut own) = entity.get_mut::<bevy_rapier2d::prelude::ExternalImpulse>() {
        own.impulse += by.truncate();
        own.torque_impulse += turn.z;
    }
}

/// Where a body balances, in its own frame.
fn middle(app: &App, body: Entity) -> Option<Vec3> {
    let world = app.world();
    let three = world.get::<bevy_rapier3d::prelude::ReadMassProperties>(body);
    let two = world.get::<bevy_rapier2d::prelude::ReadMassProperties>(body);
    three
        .map(|m| m.get().local_center_of_mass)
        .or_else(|| two.map(|m| m.get().local_center_of_mass.extend(0.0)))
}

/// How far something hangs from a line, and how far off straight down.
fn hangs(spot: Vec3, way: Vec3, gravity: Vec3, thing: Vec3) -> (f32, f32) {
    let out = (thing - spot).reject_from_normalized(way);
    let down = gravity.reject_from_normalized(way);
    let lean = out.cross(down).dot(way).atan2(out.dot(down));
    (
        out.length(),
        if out.length() < 1e-5 {
            0.0
        } else {
            lean.to_degrees()
        },
    )
}

fn facts(
    app: &App,
    body: Entity,
    line: Option<(Vec3, Vec3)>,
    rest: &Transform,
    gravity: Vec3,
    load: Option<&Load>,
) -> Facts {
    let world = app.world();
    let mut out = Facts {
        gravity: gravity.length(),
        ..Facts::default()
    };
    let three = world.get::<bevy_rapier3d::prelude::ReadMassProperties>(body);
    let two = world.get::<bevy_rapier2d::prelude::ReadMassProperties>(body);
    let (middle, about) = match (three, two) {
        (Some(mass), _) => {
            let mass = mass.get();
            out.mass = mass.mass;
            let own = line.map_or(Vec3::Z, |(_, way)| {
                (rest.rotation * mass.principal_inertia_local_frame).inverse() * way
            });
            let about = (own * own).dot(mass.principal_inertia);
            (mass.local_center_of_mass, about)
        }
        (_, Some(mass)) => {
            let mass = mass.get();
            out.mass = mass.mass;
            (
                mass.local_center_of_mass.extend(0.0),
                mass.principal_inertia,
            )
        }
        _ => return out,
    };
    out.inertia = about;
    if let Some((spot, way)) = line {
        let middle = rest.translation + rest.rotation * middle;
        out.gravity = gravity.reject_from_normalized(way).length();
        (out.arm, out.lean) = hangs(spot, way, gravity, middle);
        out.inertia += out.mass * out.arm * out.arm;
        if let Some(load) = load {
            let at = *rest * Vec3::from(load.at);
            (out.load_arm, out.load_lean) = hangs(spot, way, gravity, at);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::physics::material::CombineMode;
    use blockloom_core::physics::{ColliderSpec, Motor, MotorMode};
    use blockloom_core::scene::Visual;

    fn block(project: &mut Project, name: &str, look: Visual, at: [f32; 3]) -> String {
        let mut actor = Actor::new(name, look);
        actor.components.remove("Body");
        actor.components.placement_mut().position = at;
        let library = project.physics.materials.clone();
        let scene = project.active_scene_mut();
        let id = scene.add_actor(actor);
        let mut collider = ColliderSpec::from_look();
        if name == "Ball" {
            collider.material_overrides.bounciness = Some(0.8);
            collider.material_overrides.bounce_combine = Some(CombineMode::Maximum);
        }
        scene.add_collider(&id, collider, &library).unwrap();
        id
    }

    fn slab(size: [f32; 3]) -> Visual {
        Visual::Cuboid {
            color: "#808080".into(),
            size,
        }
    }

    fn yard() -> (Project, String) {
        let mut project = Project::starter("Yard", Mode::ThreeD);
        project.active_scene_mut().actors.clear();
        block(
            &mut project,
            "Floor",
            slab([8.0, 1.0, 8.0]),
            [0.0, -0.5, 0.0],
        );
        let ball = Visual::Sphere {
            color: "#FF8800".into(),
            radius: 0.25,
        };
        let id = block(&mut project, "Ball", ball, [0.0, 2.25, 0.0]);
        let library = project.physics.materials.clone();
        let scene = project.active_scene_mut();
        scene
            .set_rigidbody(&id, RigidbodySpec::default(), &library)
            .unwrap();
        (project, id)
    }

    fn sign() -> (Project, String) {
        let mut project = Project::starter("Sign", Mode::ThreeD);
        project.active_scene_mut().actors.clear();
        let id = block(
            &mut project,
            "Sign",
            slab([1.0, 0.6, 0.08]),
            [0.0, 2.0, 0.0],
        );
        let library = project.physics.materials.clone();
        let scene = project.active_scene_mut();
        let body = RigidbodySpec {
            mass: MassSource::Explicit { mass: 2.0 },
            ..RigidbodySpec::default()
        };
        scene.set_rigidbody(&id, body, &library).unwrap();
        let hinge = ConstraintSpec {
            kind: ConstraintKind::Hinge,
            anchor: [0.0, 0.4, 0.0],
            axis: [1.0, 0.0, 0.0],
            motor: Motor {
                mode: MotorMode::Position,
                stiffness: 4.0,
                damping: 0.3,
                ..Motor::default()
            },
            ..ConstraintSpec::default()
        };
        scene.add_constraint(&id, hinge, &library).unwrap();
        (project, id)
    }

    fn ask(actor: &str, tests: Vec<Test>) -> Ask {
        Ask {
            actor: actor.into(),
            along: None,
            casts: vec![Cast::default()],
            tests,
        }
    }

    #[test]
    fn a_ball_is_seen_to_land_when_it_should() {
        let (project, id) = yard();
        let test = |height| Test {
            start: Some(Start {
                height: Some(height),
                ..Start::default()
            }),
            ticks: 120,
            ..Test::default()
        };
        let all = watch(
            &project,
            None,
            &ask(&id, vec![test(2.25), test(1.25), test(2.25)]),
        );
        let [high, low, again] = &all[0][..] else {
            panic!("{all:?}")
        };
        assert_eq!(high.trouble, None);
        assert_eq!((high.ticks, high.places.len()), (120, 121));
        assert_eq!(high, again, "the same go comes out the same");
        let lands = |seen: &Seen| {
            let first = seen.touches.iter().find(|t| t.phase == ContactPhase::Enter);
            first.unwrap().tick as f32 / seen.rate
        };
        // Free fall over 2 m and 1 m.
        assert!(
            (lands(high) - (2.0f32 * 2.0 / 9.81).sqrt()).abs() < 0.04,
            "{}",
            lands(high)
        );
        assert!(
            (lands(low) - (2.0f32 / 9.81).sqrt()).abs() < 0.04,
            "{}",
            lands(low)
        );
        assert!((high.facts.mass - 1.0).abs() < 1e-3 && high.lost == 0);
    }

    #[test]
    fn a_sign_swings_about_its_hinge_and_a_weight_slows_it() {
        let (project, id) = sign();
        let start = Some(Start {
            turn: 25.0,
            ..Start::default()
        });
        let empty = Test {
            start,
            ticks: 240,
            ..Test::default()
        };
        let loaded = Test {
            load: Some(Load {
                mass: 1.5,
                at: [0.0, -0.3, 0.0],
            }),
            ..empty.clone()
        };
        let all = watch(&project, None, &ask(&id, vec![empty, loaded]));
        let [empty, loaded] = &all[0][..] else {
            panic!("{all:?}")
        };
        assert_eq!((&empty.trouble, &loaded.trouble), (&None, &None));
        assert_eq!(empty.turns[0], 25.0);
        assert!(
            (empty.turns[1] - 25.0).abs() < 1.0,
            "{:?}",
            &empty.turns[..4]
        );
        let crosses = |seen: &Seen| seen.turns.iter().position(|t| *t < 0.0).unwrap();
        assert!(crosses(loaded) != crosses(empty));
        // A box 1 by 0.6 by 0.08 about a line 0.4 over its middle.
        let about = 2.0 * (0.6f32.powi(2) + 0.08f32.powi(2)) / 12.0 + 2.0 * 0.16;
        let facts = empty.facts;
        assert!((facts.inertia - about).abs() < 0.01, "{facts:?}");
        assert!((facts.arm - 0.4).abs() < 1e-3 && facts.lean.abs() < 0.1);
        assert!(
            (loaded.facts.load_arm - 0.7).abs() < 1e-3,
            "{:?}",
            loaded.facts
        );
    }

    #[test]
    fn a_slide_is_seen_along_its_way_until_it_stops() {
        let (mut project, _) = yard();
        let crate_ = slab([0.4, 0.4, 0.4]);
        let id = block(&mut project, "Crate", crate_, [-2.0, 0.2, 0.0]);
        let library = project.physics.materials.clone();
        let scene = project.active_scene_mut();
        scene
            .set_rigidbody(&id, RigidbodySpec::default(), &library)
            .unwrap();
        let test = Test {
            start: Some(Start {
                run: 3.0,
                ..Start::default()
            }),
            ticks: 120,
            ..Test::default()
        };
        let ask = Ask {
            along: Some([1.0, 0.0, 0.0]),
            ..ask(&id, vec![test])
        };
        let all = watch(&project, None, &ask);
        let seen = &all[0][0];
        assert_eq!(seen.trouble, None);
        let last = *seen.outs.last().unwrap();
        // Half of 3 squared over 0.6 of gravity.
        assert!((last - 0.765).abs() < 0.06, "{last}");
        assert!((seen.outs[100] - last).abs() < 1e-3);
        assert!((seen.facts.press - 9.81).abs() < 0.01 && seen.facts.along.abs() < 1e-4);
    }

    #[test]
    fn a_mount_bounces_on_its_slider_and_a_push_moves_it() {
        let (mut project, _) = yard();
        let id = block(
            &mut project,
            "Mount",
            slab([0.3, 0.3, 0.3]),
            [5.0, 2.0, 0.0],
        );
        let library = project.physics.materials.clone();
        let scene = project.active_scene_mut();
        let body = RigidbodySpec {
            mass: MassSource::Explicit { mass: 2.0 },
            ..RigidbodySpec::default()
        };
        scene.set_rigidbody(&id, body, &library).unwrap();
        let slider = ConstraintSpec {
            kind: ConstraintKind::Slider,
            axis: [0.0, 1.0, 0.0],
            motor: Motor {
                mode: MotorMode::Position,
                stiffness: 200.0,
                damping: 1.0,
                ..Motor::default()
            },
            ..ConstraintSpec::default()
        };
        scene.add_constraint(&id, slider, &library).unwrap();
        let go = |start| Test {
            start: Some(start),
            ticks: 90,
            ..Test::default()
        };
        let pulled = go(Start {
            out: 0.1,
            ..Start::default()
        });
        let pushed = go(Start {
            push: Some(Push {
                by: 2.0,
                at: [0.0; 3],
            }),
            ..Start::default()
        });
        let ask = Ask {
            along: Some([0.0; 3]),
            ..ask(&id, vec![pulled, pushed])
        };
        let all = watch(&project, None, &ask);
        let [pulled, pushed] = &all[0][..] else {
            panic!("{all:?}")
        };
        assert_eq!(pulled.trouble, None);
        assert!((pulled.outs[0] - 0.1).abs() < 1e-5, "{}", pulled.outs[0]);
        assert!((pulled.way[1] - 1.0).abs() < 1e-4, "{:?}", pulled.way);
        // It hangs 10 cm lower, and swings about that in 0.63 s.
        let low = (0..40).min_by(|a, b| pulled.outs[*a].total_cmp(&pulled.outs[*b]));
        assert!((low.unwrap() as i32 - 19).abs() <= 1, "{low:?}");
        assert!((pulled.facts.along + 9.81).abs() < 0.01);
        // 2 Ns on 2 kg is a metre a second.
        let first = (pushed.outs[2] - pushed.outs[0]) * 30.0;
        assert!((first - 0.8).abs() < 0.25, "{first}");
    }

    #[test]
    fn what_cannot_be_let_go_says_so() {
        let (project, _) = yard();
        let floor = project.actors[0].id.clone();
        let test = Test {
            start: Some(Start::default()),
            ticks: 10,
            ..Test::default()
        };
        let all = watch(&project, None, &ask(&floor, vec![test]));
        assert!(all[0][0].trouble.as_ref().unwrap().contains("Rigidbody"));
    }

    #[test]
    #[ignore = "prints how long a go takes"]
    fn how_long_a_go_takes() {
        let (project, id) = yard();
        let test = Test {
            start: Some(Start::default()),
            ticks: 180,
            ..Test::default()
        };
        let many = Ask {
            casts: vec![Cast::default(); 64],
            ..ask(&id, vec![test])
        };
        let began = std::time::Instant::now();
        watch(&project, None, &many);
        eprintln!("64 goes of 180 steps: {:?}", began.elapsed());
    }
}
