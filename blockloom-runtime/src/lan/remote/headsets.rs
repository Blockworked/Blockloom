//! A guest in a headset playing a host's game over loopback.

use super::tests::{host_playing, host_thread};
use super::*;
use crate::engine::Engine;
use crate::grab::HeldNow;
use crate::vr_seen::Everybody;
use blockloom_core::components::ActorComponent;
use blockloom_core::grab::{GrabbableSpec, Hand, VrPart, VrWornSpec};
use blockloom_core::physics::controller::CharacterControllerSpec;
use blockloom_core::physics::motor::CharacterMotorSpec;
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::{BodyKind, Mode, Physics, Visual};
use blockloom_core::sense::{Sensors, VrPoseSense, VrSense};
use blockloom_core::vr_player::VrPlayerSpec;
use std::time::{Duration, Instant};

fn cube(id: &str, at: [f32; 3], size: [f32; 3], body: BodyKind) -> Actor {
    let mut actor = Actor::new(
        id,
        Visual::Cuboid {
            color: "#ffffff".into(),
            size,
        },
    );
    actor.id = id.into();
    actor.components.placement_mut().position = at;
    actor.components.set_physics(Physics { body, ..default() });
    actor
}

/// Somebody to play for the player in `seat`, by headset or not.
fn player(id: &str, seat: u8, x: f32) -> Actor {
    let mut actor = cube(id, [x, 1.0, 0.0], [0.4, 1.8, 0.4], BodyKind::Kinematic);
    let parts = &mut actor.components;
    parts.remove("Rigidbody");
    parts.insert(ActorComponent::CharacterController {
        controller: CharacterControllerSpec {
            radius: 0.25,
            height: 1.8,
            ..default()
        },
    });
    parts.insert(ActorComponent::CharacterMotor {
        motor: CharacterMotorSpec {
            player: seat,
            ..default()
        },
    });
    parts.insert(ActorComponent::VrPlayer {
        vr_player: VrPlayerSpec::default(),
    });
    actor
}

/// A guest at x 3 who has walked `walked`, their right hand half out.
fn headset(walked: f32, grip: f32) -> Sensors {
    wearing([3.0, 0.0], walked, [0.3, 1.0, -0.4], grip)
}

/// A headset on somebody at `at` who walked `walked` along X, with the right
/// hand `hand` from the floor under them.
fn wearing(at: [f32; 2], walked: f32, hand: [f32; 3], grip: f32) -> Sensors {
    let part = |x: f32, y: f32, z: f32| VrPoseSense {
        tracked: true,
        position: [at[0] + walked + x, y, at[1] + z],
        forward: [0.0, 0.0, -1.0],
        ..default()
    };
    Sensors {
        vr: VrSense {
            on: true,
            head: part(0.0, 1.7, 0.0),
            right: VrPoseSense {
                grip,
                ..part(hand[0], hand[1], hand[2])
            },
            walked: [walked, 0.0],
            origin: Some([at[0], 0.0, at[1]]),
            height: 1.7,
            ..default()
        },
        ..default()
    }
}

type Worn<'a> = &'a dyn Fn(u32) -> Sensors;
type Done<'a> = &'a dyn Fn(&mut App) -> bool;

fn join(project: Project, target: &JoinTarget) -> App {
    let remote = RemoteServer::connect(target).unwrap();
    let (_editor, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::ThreeD);
    engine.project = project;
    let mut guest = crate::simulation::headless(engine, Mode::ThreeD, true);
    crate::server::follow(&mut guest, remote);
    guest
}

fn place(guest: &App, id: &str) -> Vec3 {
    let entity = guest.world().non_send::<Engine>().entities[id];
    guest
        .world()
        .get::<Transform>(entity)
        .map_or(Vec3::ZERO, |at| at.translation)
}

fn shown(guest: &App, id: &str) -> bool {
    let entity = guest.world().non_send::<Engine>().entities[id];
    guest.world().get::<Visibility>(entity) != Some(&Visibility::Hidden)
}

fn until(guest: &mut App, what: &str, sensors: Worn, done: Done) {
    let end = Instant::now() + Duration::from_secs(20);
    for i in 0.. {
        blockloom_core::sense::publish(sensors(i));
        guest.update();
        if done(guest) {
            return;
        }
        assert!(Instant::now() < end, "{what} never happened");
        std::thread::sleep(Duration::from_millis(4));
    }
}

/// The VR co-op template's second player, in a headset and then at a desk.
#[test]
fn the_vr_co_op_template_gives_a_guest_player_two() {
    let project =
        blockloom_core::physics::sample::build("vr-co-op", "Co-op", Mode::ThreeD).unwrap();
    let id = |name: &str| {
        let found = project.actors.iter().find(|actor| actor.name == name);
        found.unwrap().id.clone()
    };
    let (body, visor, glove, crate_, hosts) = (
        id("Player 2"),
        id("Player 2 visor"),
        id("Player 2 right glove"),
        id("Crate"),
        id("Player 1 visor"),
    );
    let (_host, target) = host_thread(&project);
    let mut guest = join(project, &target);

    // The crate stands on the floor at -1.6, -1.4.
    let near = |grip: f32| move |_| wearing([-1.6, -0.9], 0.0, [0.0, 0.42, -0.5], grip);
    until(&mut guest, "player 2", &near(0.0), &|guest| {
        shown(guest, &body) && shown(guest, &visor) && shown(guest, &glove)
    });
    // Nobody at the host wears a headset, so nobody has the first visor on.
    assert!(!shown(&guest, &hosts));
    // They are stood where player 2 starts, wherever their headset thought.
    until(&mut guest, "standing", &near(0.0), &|guest| {
        guest.world().resource::<Everybody>().0.iter().any(|seen| {
            let head = seen.parts[0].unwrap();
            seen.seat == 1 && (head[0] + 0.5).abs() < 0.1 && (head[2] - 1.4).abs() < 0.1
        })
    });
    let lying = place(&guest, &crate_);
    let hand = move |grip: f32| {
        let from = lying - Vec3::new(-0.5, 0.0, 1.4);
        move |_| wearing([-0.5, 1.4], 0.0, from.to_array(), grip)
    };
    until(&mut guest, "reaching", &hand(0.0), &|guest| {
        place(guest, &glove).distance(lying) < 0.3
    });
    until(&mut guest, "the grab", &hand(1.0), &|guest| {
        let held = &guest.world().resource::<HeldNow>().0;
        held.iter()
            .any(|held| held.actor == crate_ && held.hands[0].0 == (1, Hand::Right))
    });

    // With the headset off they play on by keyboard, in the same body.
    until(
        &mut guest,
        "taking it off",
        &|_| Sensors::default(),
        &|guest| !shown(guest, &visor) && guest.world().resource::<HeldNow>().0.is_empty(),
    );
    let start = place(&guest, &body);
    let walk = |_| {
        let mut sensors = Sensors::default();
        let ahead = blockloom_core::input::ActionSense {
            held: true,
            value: 1.0,
            vector: [0.0, 1.0],
            ..default()
        };
        sensors.actions.insert("Move".into(), ahead);
        sensors
    };
    until(&mut guest, "walking", &walk, &|guest| {
        place(guest, &body).xz().distance(start.xz()) > 0.5
    });
}

/// The other way round: the host has the headset, and a guest at a desk sees
/// their face, their hands and what they hold.
#[test]
fn a_guest_at_a_desk_sees_the_host_in_a_headset() {
    let project =
        blockloom_core::physics::sample::build("vr-co-op", "Co-op", Mode::ThreeD).unwrap();
    let id = |name: &str| {
        let found = project.actors.iter().find(|actor| actor.name == name);
        found.unwrap().id.clone()
    };
    let [visor, glove, mine, crate_] =
        ["Player 1 visor", "Right glove", "Player 2 visor", "Crate"].map(id);
    // Held out over the crate from wherever the host's player starts.
    let start = project.actors.iter().find(|a| a.name == "Player").unwrap();
    let [x, _, z] = start.components.placement().position;
    let hand = [-1.6 - x, 0.3, -1.4 - z];
    let (_host, target) = host_playing(&project, Some(wearing([x, z], 0.0, hand, 1.0)));
    let mut guest = join(project, &target);
    until(&mut guest, "the host", &|_| Sensors::default(), &|guest| {
        let held = &guest.world().resource::<HeldNow>().0;
        shown(guest, &visor) && shown(guest, &glove) && held.iter().any(|held| held.actor == crate_)
    });
    assert!(!shown(&guest, &mine));
    let everybody = &guest.world().resource::<Everybody>().0;
    assert_eq!(everybody.len(), 1);
    assert_eq!(everybody[0].seat, 0);
}

#[test]
fn the_first_dedicated_guest_can_wear_a_headset_and_grab() {
    let project =
        blockloom_core::physics::sample::build("vr-co-op", "Co-op", Mode::ThreeD).unwrap();
    let crate_id = project
        .actors
        .iter()
        .find(|a| a.name == "Crate")
        .unwrap()
        .id
        .clone();
    let start = project.actors.iter().find(|a| a.name == "Player").unwrap();
    let [x, _, z] = start.components.placement().position;
    let hand = [-1.6 - x, 0.3, -1.4 - z];
    let (_host, target) = host_playing(&project, None);
    let mut guest = join(project, &target);
    until(
        &mut guest,
        "first guest holding the crate",
        &|_| wearing([x, z], 0.0, hand, 1.0),
        &|guest| {
            let seen = &guest.world().resource::<Everybody>().0;
            let held = &guest.world().resource::<HeldNow>().0;
            seen.len() == 1
                && seen[0].seat == 0
                && held
                    .iter()
                    .any(|h| h.actor == crate_id && h.hands[0].0 == (0, Hand::Right))
        },
    );
    until(
        &mut guest,
        "removing the headset",
        &|_| Sensors::default(),
        &|guest| {
            guest.world().resource::<Everybody>().0.is_empty()
                && guest.world().resource::<HeldNow>().0.is_empty()
        },
    );
}

#[test]
fn a_guest_in_a_headset_walks_holds_and_is_seen() {
    let mut project = Project::starter("lan-vr", Mode::ThreeD);
    let mut toy = cube("toy", [3.3, 1.0, -0.4], [0.1; 3], BodyKind::Static);
    toy.components.insert(ActorComponent::Grabbable {
        grabbable: GrabbableSpec::default(),
    });
    let mut glove = cube("glove", [9.0, 1.0, 0.0], [0.05; 3], BodyKind::Static);
    glove.components.insert(ActorComponent::VrWorn {
        vr_worn: VrWornSpec {
            player: 1,
            part: VrPart::RightHand,
            ..default()
        },
    });
    project.actors = vec![
        cube(
            "ground",
            [0.0, -0.5, 0.0],
            [40.0, 1.0, 40.0],
            BodyKind::Static,
        ),
        player("host", 0, 0.0),
        player("guest", 1, 3.0),
        toy,
        glove,
    ];
    project.multiplayer.enabled = true;
    let (_host, target) = host_thread(&project);
    let mut guest = join(project, &target);
    let mut until = |what: &str, sensors: Worn, done: Done| until(&mut guest, what, sensors, done);
    until("being seen", &|_| headset(0.0, 0.0), &|guest| {
        let seen = &guest.world().resource::<Everybody>().0;
        // Only the guest has a headset on; the host's player sits at a desk.
        seen.len() == 1 && seen[0].seat == 1 && seen[0].parts[0].is_some()
    });
    until("the glove on the hand", &|_| headset(0.0, 0.0), &|guest| {
        place(guest, "glove").distance(Vec3::new(3.3, 1.0, -0.4)) < 0.05
    });
    until("the grab", &|_| headset(0.0, 1.0), &|guest| {
        let held = guest.world().resource::<HeldNow>();
        held.0.len() == 1 && held.0[0].hands[0].0 == (1, Hand::Right)
    });
    // Half a metre of their own steps takes the body and the toy along.
    let step = |i: u32| headset((i as f32 * 0.01).min(0.5), 1.0);
    until("the walk", &step, &|guest| {
        let body = place(guest, "guest").x;
        let toy = place(guest, "toy").x;
        (body - 3.5).abs() < 0.03 && (toy - 3.8).abs() < 0.05
    });
    until("taking it off", &|_| Sensors::default(), &|guest| {
        guest.world().resource::<Everybody>().0.is_empty()
            && guest.world().resource::<HeldNow>().0.is_empty()
    });
}
