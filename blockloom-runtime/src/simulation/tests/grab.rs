use super::*;
use bevy_rapier3d::prelude::Velocity;
use blockloom_core::components::ActorComponent;
use blockloom_core::grab::{self, GrabPhase, GrabbableSpec, Hand, HoldMode, OtherHand};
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

fn held(hand: Hand) -> String {
    grab::held((0, hand))
}

/// The right hand at `at`, squeezing its grip by `grip`.
fn hand(at: Vec3, grip: f32) {
    both((Vec3::splat(9.0), 0.0), (at, grip));
}

/// The left and right hand, each where it is and how far it squeezes.
/// Both point along -Z.
fn both(left: (Vec3, f32), right: (Vec3, f32)) {
    let pose = |(at, grip): (Vec3, f32)| VrPoseSense {
        tracked: true,
        position: at.to_array(),
        forward: [0.0, 0.0, -1.0],
        grip,
        ..Default::default()
    };
    blockloom_core::sense::publish(Sensors {
        vr: VrSense {
            on: true,
            left: pose(left),
            right: pose(right),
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

/// A box between two hands that have both closed on its sides.
fn in_both_hands(other_hand: OtherHand) -> (App, Vec3) {
    let spec = GrabbableSpec {
        other_hand,
        ..Default::default()
    };
    let mut app = world(vec![crate_at("box", [0.0, 1.0, 0.0], spec)]);
    settle(&mut app);
    let (start, _) = place(&mut app, "box");
    let side = Vec3::new(0.15, 0.0, 0.0);
    both((start - side, 1.0), (start + side, 0.0));
    app.update();
    both((start - side, 1.0), (start + side, 1.0));
    app.update();
    (app, start)
}

#[test]
fn a_shared_box_goes_where_both_hands_take_it() {
    let (mut app, start) = in_both_hands(OtherHand::Shares);
    assert_eq!(
        (held(Hand::Left), held(Hand::Right)),
        ("box".into(), "box".into())
    );
    // Up, and turned a quarter: the right hand goes round to the front.
    let middle = start + Vec3::Y * 0.4;
    for i in 1..=60 {
        let angle = std::f32::consts::FRAC_PI_2 * (i as f32 / 40.0).min(1.0);
        let up = start + Vec3::Y * 0.4 * (i as f32 / 40.0).min(1.0);
        let side = Quat::from_rotation_y(angle) * Vec3::new(0.15, 0.0, 0.0);
        both((up - side, 1.0), (up + side, 1.0));
        app.update();
    }
    let (at, _) = place(&mut app, "box");
    assert!(at.distance(middle) < 0.03, "{at} vs {middle}");
    let entity = app.world().non_send::<Engine>().entities["box"];
    let turn = app.world().get::<Transform>(entity).unwrap().rotation;
    let x = turn * Vec3::X;
    assert!(x.abs_diff_eq(Vec3::NEG_Z, 0.05), "{x}");

    // One hand opens: the other has it, just where it was.
    let side = Vec3::new(0.0, 0.0, -0.15);
    for _ in 0..10 {
        both((middle - side, 1.0), (middle + side, 0.0));
        app.update();
    }
    assert_eq!(
        (held(Hand::Left), held(Hand::Right)),
        ("box".into(), String::new())
    );
    let (still, _) = place(&mut app, "box");
    assert!(still.distance(middle) < 0.03, "{still} vs {middle}");
}

#[test]
fn a_second_hand_takes_an_actor_unless_it_says_otherwise() {
    let (_app, _) = in_both_hands(OtherHand::Takes);
    assert_eq!(
        (held(Hand::Left), held(Hand::Right)),
        (String::new(), "box".into())
    );
}

#[test]
fn a_box_from_afar_flies_into_a_hand_that_points_and_squeezes() {
    let far = |far| GrabbableSpec {
        far,
        ..Default::default()
    };
    let mut app = world(vec![
        crate_at("near", [0.0, 1.0, -4.0], far(6.0)),
        crate_at("stays", [1.0, 1.0, 0.0], far(0.0)),
    ]);
    settle(&mut app);
    for id in ["near", "stays"] {
        let entity = app.world().non_send::<Engine>().entities[id];
        app.world_mut()
            .entity_mut(entity)
            .insert(bevy_rapier3d::prelude::GravityScale(0.0));
    }
    let (there, _) = place(&mut app, "near");
    let from = there.with_z(0.0);
    hand(from, 0.0);
    app.update();
    let reachable = |hand| grab::reachable((0, hand));
    assert_eq!(reachable(Hand::Right), "near");
    hand(from, 1.0);
    app.update();
    assert_eq!(held(Hand::Right), "", "still on its way");
    let mut ticks = 0;
    while held(Hand::Right).is_empty() {
        hand(from, 1.0);
        app.update();
        ticks += 1;
        assert!(ticks < 120, "it never came: {:?}", place(&mut app, "near"));
    }
    assert!(ticks > 20, "it came in {ticks} ticks");
    // Something that takes a touch doesn't come at all.
    let (still, _) = place(&mut app, "stays");
    hand(still + Vec3::Z * 3.0, 0.0);
    app.update();
    assert_eq!(reachable(Hand::Right), "");
}

#[test]
fn a_wall_hides_what_is_behind_it_from_a_pointing_hand() {
    let spec = GrabbableSpec {
        far: 6.0,
        ..Default::default()
    };
    let mut wall = Actor::new(
        "wall",
        Visual::Cuboid {
            color: "#ffffff".into(),
            size: [4.0, 4.0, 0.2],
        },
    );
    wall.id = "wall".into();
    wall.components.placement_mut().position = [0.0, 1.0, -2.0];
    wall.components.set_physics(Physics {
        body: BodyKind::Static,
        ..default()
    });
    let mut app = world(vec![crate_at("box", [0.0, 1.0, -4.0], spec), wall]);
    settle(&mut app);
    let (there, _) = place(&mut app, "box");
    hand(there.with_z(0.0), 0.0);
    app.update();
    assert_eq!(grab::reachable((0, Hand::Right)), "");
    hand(there.with_z(-2.5), 0.0);
    app.update();
    assert_eq!(grab::reachable((0, Hand::Right)), "box");
}

#[test]
fn an_actor_hears_that_a_hand_could_take_it_and_took_it() {
    use blockloom_core::blocks::{Instruction, InstructionKind as K, Strand, VariableDef};
    use blockloom_core::value::Value;
    let mut actor = crate_at("box", [0.0, 1.0, 0.0], GrabbableSpec::default());
    let phases = [
        GrabPhase::InReach,
        GrabPhase::OutOfReach,
        GrabPhase::Grabbed,
        GrabPhase::Released,
    ];
    actor.graph.strands = phases
        .iter()
        .enumerate()
        .map(|(i, phase)| {
            let kinds = [
                K::WhenGrabbed { phase: *phase },
                K::ChangeVariable {
                    name: format!("heard {i}"),
                    value: Value::number(1.0),
                },
            ];
            let kinds = kinds.into_iter().map(Instruction::new).collect::<Vec<_>>();
            std::sync::Arc::new(Strand::with_instructions(0, 0, kinds))
        })
        .collect();
    for i in 0..4 {
        actor.graph.variables.push(VariableDef {
            name: format!("heard {i}"),
            value: blockloom_core::value::Evaluated::Number(0.0),
        });
    }
    let mut app = world(vec![actor]);
    settle(&mut app);
    let (start, _) = place(&mut app, "box");
    let away = start + Vec3::X * 3.0;
    // Held long enough that it isn't thrown at the speed the hand came.
    for (at, grip, ticks) in [
        (start, 0.0, 2),
        (start, 1.0, 10),
        (start, 0.0, 2),
        (away, 0.0, 2),
    ] {
        for _ in 0..ticks {
            hand(at, grip);
            app.update();
        }
    }
    app.update();
    let heard: Vec<f64> = (0..4)
        .map(|i| {
            let engine = app.world().non_send::<Engine>();
            let heard = engine.variables.read("box", &format!("heard {i}"));
            heard.as_number().unwrap()
        })
        .collect();
    // In reach once before the hand took it and once after it let go.
    assert_eq!(heard, [2.0, 2.0, 1.0, 1.0]);
}

/// Two people in headsets, each with hands of their own.
#[test]
fn two_players_hold_and_hand_over() {
    let mut app = world(vec![
        crate_at("mine", [0.0, 1.0, 0.0], GrabbableSpec::default()),
        crate_at("theirs", [2.0, 1.0, 0.0], GrabbableSpec::default()),
    ]);
    settle(&mut app);
    let other = |at: Vec3, grip: f32| {
        let right = VrPoseSense {
            tracked: true,
            position: at.to_array(),
            grip,
            ..Default::default()
        };
        blockloom_core::sense::publish_vr(
            1,
            VrSense {
                on: true,
                right,
                ..Default::default()
            },
        );
    };
    let (mine, theirs) = (place(&mut app, "mine").0, place(&mut app, "theirs").0);
    hand(mine, 1.0);
    other(theirs, 1.0);
    app.update();
    assert_eq!(held(Hand::Right), "mine");
    assert_eq!(grab::held((1, Hand::Right)), "theirs");
    assert_eq!(grab::holder("theirs"), Some((1, Hand::Right)));

    // They let theirs go and take mine out of my hand.
    hand(mine, 1.0);
    other(mine, 0.0);
    app.update();
    hand(mine, 1.0);
    other(mine, 1.0);
    app.update();
    assert_eq!(held(Hand::Right), "");
    assert_eq!(grab::holder("mine"), Some((1, Hand::Right)));
}
