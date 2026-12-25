use super::*;
use bevy_rapier3d::prelude::Velocity;
use blockloom_core::components::ActorComponent;
use blockloom_core::grab::{GrabbableSpec, Hand, HoldMode, held};
use blockloom_core::scene::{BodyKind, Physics};
use blockloom_core::sense::{Sensors, VrPoseSense, VrSense};

fn crate_at(id: &str, at: [f32; 3], spec: GrabbableSpec) -> Actor {
    let mut actor = Actor::new(
        id,
        Visual::Cuboid {
            color: "#ffffff".into(),
            size: [0.2, 0.2, 0.2],
        },
    );
    actor.id = id.into();
    actor.components.placement_mut().position = at;
    actor.components.set_physics(Physics {
        body: BodyKind::Dynamic,
        ..default()
    });
    actor
        .components
        .insert(ActorComponent::Grabbable { grabbable: spec });
    actor
}

fn world(actors: Vec<Actor>) -> App {
    let mut project = Project::starter("grab", Mode::ThreeD);
    project.actors = actors;
    headless_built(project, Mode::ThreeD, None)
}

/// The right hand at `at`, squeezing its grip by `grip`.
fn hand(at: Vec3, grip: f32) {
    let pose = VrPoseSense {
        tracked: true,
        position: at.to_array(),
        grip,
        ..Default::default()
    };
    blockloom_core::sense::publish(Sensors {
        vr: VrSense {
            on: true,
            right: pose,
            head: VrPoseSense {
                tracked: true,
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    });
}

fn place(app: &mut App, id: &str) -> (Vec3, Vec3) {
    let entity = app.world().non_send::<Engine>().entities[id];
    let at = app.world().get::<Transform>(entity).unwrap().translation;
    let velocity = app
        .world()
        .get::<Velocity>(entity)
        .map_or(Vec3::ZERO, |v| v.linear);
    (at, velocity)
}

fn settle(app: &mut App) {
    for _ in 0..3 {
        hand(Vec3::new(5.0, 5.0, 5.0), 0.0);
        app.update();
    }
}

#[test]
fn a_closing_hand_picks_up_carries_and_throws_a_crate() {
    let mut app = world(vec![crate_at(
        "box",
        [0.0, 1.0, 0.0],
        GrabbableSpec::default(),
    )]);
    settle(&mut app);
    let (start, _) = place(&mut app, "box");
    // The hand closes just over the crate's top face.
    hand(start + Vec3::new(0.0, 0.15, 0.0), 1.0);
    app.update();
    assert_eq!(held(Hand::Right), "box");
    // Carried along, and held up against gravity.
    let mut at = start + Vec3::new(0.0, 0.15, 0.0);
    for _ in 0..30 {
        at += Vec3::new(0.05, 0.0, 0.0);
        hand(at, 1.0);
        app.update();
    }
    let (carried, _) = place(&mut app, "box");
    let wanted = at - Vec3::new(0.0, 0.15, 0.0);
    assert!(carried.distance(wanted) < 0.06, "{carried} vs {wanted}");
    // Let go still moving 3 m/s: it leaves at the hand's speed.
    hand(at + Vec3::new(0.05, 0.0, 0.0), 0.0);
    app.update();
    assert_eq!(held(Hand::Right), "");
    let (_, thrown) = place(&mut app, "box");
    assert!((thrown.x - 3.0).abs() < 0.3, "{thrown}");
}

#[test]
fn a_hand_out_of_reach_or_an_open_grip_picks_nothing_up() {
    let mut app = world(vec![crate_at(
        "box",
        [0.0, 1.0, 0.0],
        GrabbableSpec::default(),
    )]);
    settle(&mut app);
    let (start, _) = place(&mut app, "box");
    hand(start + Vec3::new(0.0, 0.5, 0.0), 1.0);
    app.update();
    assert_eq!(held(Hand::Right), "");
    // Already closed when it arrives: grabbing takes a fresh squeeze.
    hand(start, 1.0);
    app.update();
    assert_eq!(held(Hand::Right), "");
    hand(start, 0.5);
    app.update();
    assert_eq!(held(Hand::Right), "");
}

#[test]
fn a_disabled_grabbable_stays_put() {
    let mut app = world(vec![crate_at(
        "box",
        [0.0, 1.0, 0.0],
        GrabbableSpec {
            enabled: false,
            ..Default::default()
        },
    )]);
    settle(&mut app);
    let (start, _) = place(&mut app, "box");
    hand(start, 0.0);
    app.update();
    hand(start, 1.0);
    app.update();
    assert_eq!(held(Hand::Right), "");
}

#[test]
fn an_exact_hold_follows_the_hand_on_the_tick() {
    let mut app = world(vec![crate_at(
        "box",
        [0.0, 1.0, 0.0],
        GrabbableSpec {
            hold: HoldMode::Exact,
            snap: true,
            ..Default::default()
        },
    )]);
    settle(&mut app);
    let (start, _) = place(&mut app, "box");
    hand(start, 0.0);
    app.update();
    hand(start, 1.0);
    app.update();
    assert_eq!(held(Hand::Right), "box");
    let goal = start + Vec3::new(0.3, 0.2, -0.1);
    hand(goal, 1.0);
    app.update();
    app.update();
    let (at, _) = place(&mut app, "box");
    assert!(at.distance(goal) < 1e-3, "{at} vs {goal}");
    hand(goal, 0.0);
    app.update();
    let entity = app.world().non_send::<Engine>().entities["box"];
    assert_eq!(
        app.world().get::<bevy_rapier3d::prelude::RigidBody>(entity),
        Some(&bevy_rapier3d::prelude::RigidBody::Dynamic)
    );
}
