//! Pathfinders in whole headless worlds: real colliders, real motors and the
//! steps a game takes.

use super::*;
use crate::simulation::SimStep;
use blockloom_core::components::ActorComponent;
use blockloom_core::nav::agent::{
    CrossingKind, CrossingSpec, DeckStopSpec, MovingDeckSpec, PathfinderSpec,
};
use blockloom_core::physics::controller::CharacterControllerSpec;
use blockloom_core::physics::motor::{CharacterMotorSpec, MotorOwner};
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::{BodyKind, Physics, Visual};

mod decks;
mod demos;
mod ground;
mod measure;

/// Who is walking where, asked again every tick.
#[derive(Resource, Default)]
struct Orders(BTreeMap<String, ([f32; 3], f32)>);

/// One-off effects for the next tick.
#[derive(Resource, Default)]
struct Once(Vec<Effect>);

fn issue(orders: Res<Orders>, mut once: ResMut<Once>, mut effects: ResMut<PendingEffects>) {
    effects.0.append(&mut once.0);
    for (actor, (target, speed)) in &orders.0 {
        effects.0.push(Effect::NavigateTo {
            actor: actor.clone(),
            target: *target,
            speed: *speed,
        });
    }
}

fn block(id: &str, at: [f32; 3], size: [f32; 3], body: BodyKind) -> Actor {
    let mut actor = Actor::new(
        id,
        Visual::Cuboid {
            size,
            color: "#888888".into(),
        },
    );
    actor.id = id.into();
    actor.components.placement_mut().position = at;
    actor.components.set_physics(Physics {
        body,
        ..Physics::default()
    });
    actor
}

/// A floor or a wall, by its lowest and highest corners.
fn solid(id: &str, lo: [f32; 3], hi: [f32; 3]) -> Actor {
    let at = std::array::from_fn(|a| (lo[a] + hi[a]) * 0.5);
    let size = std::array::from_fn(|a| hi[a] - lo[a]);
    block(id, at, size, BodyKind::Static)
}

fn with(mut actor: Actor, component: ActorComponent) -> Actor {
    actor.components.insert(component);
    actor
}

/// A place and nothing else.
fn mark(id: &str, at: [f32; 3]) -> Actor {
    let mut actor = Actor::blank(id, Mode::ThreeD);
    actor.id = id.into();
    actor.components.placement_mut().position = at;
    actor
}

fn finder(id: &str, feet: [f32; 3], spec: PathfinderSpec) -> Actor {
    sized(id, feet, [0.4, 1.8], spec)
}

/// Someone who walks by itself, `[radius, height]` big.
fn sized(id: &str, feet: [f32; 3], [radius, height]: [f32; 2], spec: PathfinderSpec) -> Actor {
    let controller = CharacterControllerSpec {
        radius,
        height,
        ..CharacterControllerSpec::for_mode(Mode::ThreeD)
    };
    let motor = CharacterMotorSpec {
        owner: MotorOwner::Ai,
        ..CharacterMotorSpec::for_mode(Mode::ThreeD)
    };
    let up = height * 0.5 + controller.skin_width;
    let mut actor = mark(id, [feet[0], feet[1] + up, feet[2]]);
    actor
        .components
        .insert(ActorComponent::CharacterController { controller });
    actor
        .components
        .insert(ActorComponent::CharacterMotor { motor });
    actor
        .components
        .insert(ActorComponent::Pathfinder { pathfinder: spec });
    actor
}

fn world(actors: Vec<Actor>) -> App {
    blockloom_core::init();
    let mut project = Project::starter("Routes", Mode::ThreeD);
    project.world.fixed_rate = 60.0;
    project.actors = actors;
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut engine = Engine::new(rx, Mode::ThreeD);
    engine.vm.load(&project);
    engine.project = project;
    let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
    app.init_resource::<Orders>()
        .init_resource::<Once>()
        .add_systems(FixedUpdate, issue.in_set(SimStep::Scripts));
    app.update();
    app
}

fn send(app: &mut App, id: &str, to: [f32; 3]) {
    let mut orders = app.world_mut().resource_mut::<Orders>();
    orders.0.insert(id.into(), (to, 3.0));
}

fn entity(app: &App, id: &str) -> Entity {
    app.world().non_send::<Engine>().entities[id]
}

fn at(app: &App, id: &str) -> Vec3 {
    app.world()
        .get::<crate::engine::PhysicsPose>(entity(app, id))
        .map(|pose| pose.0.translation)
        .unwrap_or_else(|| {
            app.world()
                .get::<Transform>(entity(app, id))
                .unwrap()
                .translation
        })
}

/// Its feet.
fn feet(app: &App, id: &str) -> Vec3 {
    let engine = app.world().non_send::<Engine>();
    let spec = engine
        .actor(id)
        .unwrap()
        .components
        .character_controller()
        .unwrap()
        .clone();
    at(app, id) + soles(&spec)
}

fn put(app: &mut App, id: &str, to: [f32; 3]) {
    let entity = entity(app, id);
    let mut entity = app.world_mut().entity_mut(entity);
    let mut pose = *entity.get::<Transform>().unwrap();
    pose.translation = to.into();
    entity.insert((pose, crate::engine::PhysicsPose(pose)));
}

fn state(id: &str) -> Progress {
    sense::read(|s| s.npcs.routes.get(id).map(|r| r.state).unwrap_or_default())
}

fn arrival(id: &str) -> u64 {
    sense::read(|s| s.npcs.routes.get(id).map_or(0, |r| r.arrival))
}

/// Runs until `done` or `most` ticks, and says how many it took.
fn until(app: &mut App, most: usize, mut done: impl FnMut(&App) -> bool) -> Option<usize> {
    for tick in 0..most {
        app.update();
        if done(app) {
            return Some(tick);
        }
    }
    None
}

fn arrives(app: &mut App, id: &str, most: usize) -> usize {
    until(app, most, |_| state(id) == Progress::Arrived).unwrap_or_else(|| {
        panic!(
            "{id} is {} at {} after {most} ticks",
            state(id).name(),
            feet(app, id)
        )
    })
}
