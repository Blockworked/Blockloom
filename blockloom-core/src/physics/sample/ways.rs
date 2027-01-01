//! Three places to watch characters find their way: a tower whose only way
//! up is a lift, a valley whose bridge and road come and go, and a river
//! crossed by a ferry. Nobody in them is told a route. The lift, the bridge
//! and the ferry are ordinary actors moved by ordinary blocks.

use super::super::controller::CharacterControllerSpec;
use super::super::genres::{actor_at, body, cuboid, finish, num, op, place, start, strand, var};
use super::super::motor::{CharacterMotorSpec, MotorOwner};
use super::super::presets::PlayerPreset;
use super::super::{MaterialLibrary, spec::BodyType};
use super::living::{act, join, key, label, read, say, write};
use crate::animation::TweenEasing;
use crate::blocks::{InstructionKind as K, Strand};
use crate::components::ActorComponent;
use crate::nav::agent::{CrossingKind, CrossingSpec, DeckStopSpec, MovingDeckSpec, PathfinderSpec};
use crate::project::{Actor, Project, Scene};
use crate::scene::{Axis, Mode, Visual};
use crate::ui::UiAnchor;
use crate::value::{Op, Value};
use std::sync::Arc;

type Made = Result<(), String>;

pub(super) fn forever(kinds: Vec<K>) -> K {
    K::Forever { body: body(kinds) }
}

pub(super) fn when(condition: Value, then: Vec<K>) -> K {
    K::If {
        condition,
        body: body(then),
    }
}

pub(super) fn not(value: Value) -> Value {
    op(Op::Not, vec![value])
}

pub(super) fn wait(seconds: f64) -> K {
    K::Wait {
        duration: num(seconds),
    }
}

fn glide(seconds: f64, at: [f64; 3], easing: TweenEasing) -> K {
    K::Glide {
        seconds: num(seconds),
        x: num(at[0]),
        y: num(at[1]),
        z: num(at[2]),
        easing,
    }
}

pub(super) fn scripts(actor: &mut Actor, strands: Vec<Strand>) {
    actor.graph.strands = strands.into_iter().map(Arc::new).collect();
}

/// A marker with one component and, if it is to be seen, a plate on the floor.
pub(super) fn mark(name: &str, at: [f32; 3], color: &str, component: ActorComponent) -> Actor {
    let mut actor = actor_at(name, cuboid(color, [0.7, 0.04, 0.7]), at);
    actor.components.insert(component);
    actor
}

fn stop(name: &str, at: [f32; 3], deck: &str) -> Actor {
    mark(
        name,
        at,
        "#F2C14E",
        ActorComponent::DeckStop {
            deck_stop: DeckStopSpec {
                deck: deck.to_string(),
                closed: false,
            },
        },
    )
}

/// Someone who goes between places by themselves, for ever, and says how it
/// is going over their head.
pub(super) fn courier(
    scene: &mut Scene,
    library: &MaterialLibrary,
    (name, color): (&str, &str),
    at: [f32; 3],
    places: &[&str],
    within: f64,
    pathfinder: PathfinderSpec,
) -> Made {
    let mut actor = actor_at(
        name,
        Visual::Capsule {
            color: color.into(),
            radius: 0.35,
            height: 1.7,
        },
        [at[0], at[1] + 0.9, at[2]],
    );
    actor
        .components
        .insert(ActorComponent::Pathfinder { pathfinder });
    let mut rounds = Vec::new();
    for place in places {
        rounds.push(act(
            "approach",
            vec![Value::text(*place), num(3.0), num(within), num(600.0)],
        ));
        rounds.push(when(
            read("arrived_at", &[place]),
            vec![K::ChangeVariable {
                name: "errands".to_string(),
                value: num(1.0),
            }],
        ));
        rounds.push(wait(1.5));
    }
    let mut telling = strand(
        360,
        vec![
            K::WhenStarted,
            forever(vec![
                // Between errands the last word stands.
                when(
                    not(op(
                        Op::Eq,
                        vec![read("route_state", &["myself"]), Value::text("resting")],
                    )),
                    vec![say(read("route_state", &["myself"]))],
                ),
                wait(0.2),
            ]),
        ],
    );
    telling.y = 0;
    scripts(
        &mut actor,
        vec![strand(0, vec![K::WhenStarted, forever(rounds)]), telling],
    );
    let id = scene.add_actor(actor);
    let controller = CharacterControllerSpec {
        radius: 0.35,
        height: 1.7,
        ..CharacterControllerSpec::for_mode(Mode::ThreeD)
    };
    scene.set_character_controller(&id, controller, library)?;
    let motor = CharacterMotorSpec {
        owner: MotorOwner::Ai,
        ..CharacterMotorSpec::for_mode(Mode::ThreeD)
    };
    scene.set_character_motor(&id, motor, library)?;
    Ok(())
}

pub(super) fn solid(
    scene: &mut Scene,
    library: &MaterialLibrary,
    name: &str,
    color: &str,
    lo: [f32; 3],
    hi: [f32; 3],
) -> Made {
    let at = std::array::from_fn(|a| (lo[a] + hi[a]) * 0.5);
    let size = std::array::from_fn(|a| hi[a] - lo[a]);
    place(
        scene,
        library,
        actor_at(name, cuboid(color, size), at),
        None,
        false,
    )?;
    Ok(())
}

/// Something blocks move about, solid the whole way.
fn mover(scene: &mut Scene, library: &MaterialLibrary, actor: Actor) -> Result<String, String> {
    place(scene, library, actor, Some(BodyType::Kinematic), false)
}

fn signs(name: &str, lines: &str, count: &str) -> Strand {
    let mut kinds = vec![K::WhenStarted];
    kinds.extend(label("hint", UiAnchor::TopLeft, 16.0, 16.0, 470.0, 92.0));
    kinds.extend(label("count", UiAnchor::TopRight, -16.0, 16.0, 220.0, 44.0));
    kinds.push(write("hint", Value::text(format!("{name}\n{lines}"))));
    kinds.push(forever(vec![
        write("count", join(vec![Value::text(count), var("errands")])),
        wait(0.25),
    ]));
    strand(0, kinds)
}

pub(super) fn begin(
    name: &str,
    mode: Mode,
    what: &str,
    player: [f32; 3],
) -> Result<(Project, MaterialLibrary), String> {
    if !mode.is_3d() {
        return Err(format!("the {what} template is 3D only"));
    }
    let (mut project, library, id) = start(name, mode, PlayerPreset::ThirdPerson3d, |scene| {
        scene.actors.retain(|a| a.name != "Ground");
        if let Some(at) = scene.actors.iter_mut().find(|a| a.name == "Player") {
            at.components.placement_mut().position = player;
            at.components.set_visual(Visual::Capsule {
                color: "#7FB2FF".into(),
                radius: 0.35,
                height: 1.7,
            });
        }
    })?;
    // Far enough back to see everyone from where the player starts.
    let scene = project.active_scene_mut();
    if let Some(player) = scene.actors.iter_mut().find(|a| a.id == id)
        && let Some(ActorComponent::Camera { camera }) = player.components.get_mut("Camera")
    {
        (camera.distance, camera.pitch) = (13.0, 24.0);
    }
    super::super::genres::global(&mut project, "errands", 0.0);
    Ok((project, library))
}

const STOREYS: [f32; 3] = [0.0, 4.0, 8.0];

/// Couriers between desks on three floors, with one lift for all of them.
pub(super) fn lift_tower(name: &str, mode: Mode) -> Result<Project, String> {
    let (mut project, library) = begin(name, mode, "lift tower", [4.0, 1.0, 10.5])?;
    let scene = project.active_scene_mut();
    let library = &library;
    solid(
        scene,
        library,
        "Ground",
        "#5B7F5E",
        [-22.0, -1.0, -16.0],
        [22.0, 0.0, 28.0],
    )?;
    for (i, y) in STOREYS.into_iter().enumerate().skip(1) {
        let tint = ["#B8BFC9", "#C9B8A0", "#A9C0B4"][i];
        solid(
            scene,
            library,
            &format!("Storey {}", i + 1),
            tint,
            [2.0, y - 0.3, -6.0],
            [14.0, y, 6.0],
        )?;
        for z in [-6.0, 5.8] {
            solid(
                scene,
                library,
                "Rail",
                "#7C8592",
                [2.0, y, z],
                [14.0, y + 0.9, z + 0.2],
            )?;
        }
    }
    for (x, z) in [(13.7, -5.9), (13.7, 5.6), (4.0, -5.9), (4.0, 5.6)] {
        solid(
            scene,
            library,
            "Post",
            "#6B7280",
            [x, 0.0, z],
            [x + 0.3, 8.0, z + 0.3],
        )?;
    }
    for (i, y) in STOREYS.into_iter().enumerate() {
        let desk = format!("Desk {}", i + 1);
        solid(
            scene,
            library,
            &desk,
            "#8A5A3B",
            [9.0, y, -1.0],
            [11.0, y + 0.8, 0.0],
        )?;
        let x = if i == 0 { -2.0 } else { 3.0 };
        scene.add_actor(stop(&format!("Stop {}", i + 1), [x, y + 0.02, 2.5], "Lift"));
    }

    // The lift goes where somebody wants it, and waits while anyone is
    // getting on or off. The keys send it by hand.
    let mut lift = actor_at("Lift", cuboid("#D1495B", [2.9, 0.2, 2.9]), [0.5, -0.1, 2.5]);
    lift.components.insert(ActorComponent::MovingDeck {
        moving_deck: MovingDeckSpec {
            riders: 3,
            seconds: 8.0,
        },
    });
    let mut round = Vec::new();
    for (i, y) in STOREYS.into_iter().enumerate() {
        let n = i + 1;
        let called = op(Op::Eq, vec![var("called"), num(n as f64)]);
        round.push(when(
            op(
                Op::Or,
                vec![read("stop_wanted", &[&format!("Stop {n}")]), called],
            ),
            vec![
                K::SetVariable {
                    name: "called".to_string(),
                    value: num(0.0),
                },
                glide(2.5, [0.5, f64::from(y) - 0.1, 2.5], TweenEasing::default()),
                wait(0.7),
                K::WaitUntil {
                    condition: not(read("deck_busy", &["myself"])),
                },
                wait(0.3),
            ],
        ));
    }
    round.push(wait(0.1));
    let mut strands = vec![strand(0, vec![K::WhenStarted, forever(round)])];
    for n in 1..=3 {
        strands.push(key(
            360 * n,
            &n.to_string(),
            vec![K::SetVariable {
                name: "called".to_string(),
                value: num(f64::from(n)),
            }],
        ));
    }
    strands.push(signs(
        "Lift tower",
        "Three couriers share one lift.\nRide along, or press 1, 2 or 3 to send it.",
        "Errands run: ",
    ));
    scripts(&mut lift, strands);
    mover(scene, library, lift)?;

    for (who, at, places) in [
        (("Ana", "#58B368"), [6.0, 0.0, 4.0], ["Desk 3", "Desk 1"]),
        (("Bo", "#4C97FF"), [-6.0, 0.0, -3.0], ["Desk 2", "Desk 3"]),
        (("Cy", "#EDAE49"), [7.0, 4.0, 3.0], ["Desk 1", "Desk 2"]),
    ] {
        courier(
            scene,
            library,
            who,
            at,
            &places,
            1.1,
            PathfinderSpec::default(),
        )?;
    }
    super::super::genres::global(&mut project, "called", 0.0);
    Ok(finish(project, library.clone()))
}

/// A gorge with a bridge that can be drawn, and a road round that can be
/// buried. The keys do both, and nobody who walks there is told.
pub(super) fn shifting_ground(name: &str, mode: Mode) -> Result<Project, String> {
    let (mut project, library) = begin(name, mode, "shifting ground", [-4.5, 1.0, 9.0])?;
    let scene = project.active_scene_mut();
    let library = &library;
    let (grass, rock) = ("#5F8A57", "#7D7468");
    solid(
        scene,
        library,
        "West side",
        grass,
        [-24.0, -2.0, -14.0],
        [-3.0, 0.0, 28.0],
    )?;
    solid(
        scene,
        library,
        "East side",
        grass,
        [3.0, -2.0, -14.0],
        [24.0, 0.0, 28.0],
    )?;
    solid(
        scene,
        library,
        "Gorge floor",
        "#4A6B7C",
        [-3.0, -6.0, -14.0],
        [3.0, -5.8, 28.0],
    )?;
    // The long way round: a rock shelf at the north end.
    solid(
        scene,
        library,
        "Shelf",
        rock,
        [-3.0, -2.0, -14.0],
        [3.0, 0.0, -11.0],
    )?;
    solid(
        scene,
        library,
        "Farm",
        "#B5651D",
        [-18.0, 0.0, 3.0],
        [-14.0, 3.0, 7.0],
    )?;
    solid(
        scene,
        library,
        "Market",
        "#7B6D8D",
        [14.0, 0.0, 2.0],
        [18.0, 3.0, 6.0],
    )?;

    let toggled = |name: &str| {
        op(
            Op::Eq,
            vec![op(Op::Mod, vec![var(name), num(2.0)]), num(1.0)],
        )
    };
    let change = |name: &str| K::ChangeVariable {
        name: name.to_string(),
        value: num(1.0),
    };
    let either = |name: &str, on: K, off: K| K::IfElse {
        condition: toggled(name),
        then_body: body(vec![on]),
        else_body: body(vec![off]),
    };
    let mut bridge = actor_at(
        "Bridge",
        cuboid("#9C6B45", [6.4, 0.3, 2.4]),
        [0.0, -0.15, 4.0],
    );
    scripts(
        &mut bridge,
        vec![
            key(
                0,
                "b",
                vec![
                    change("drawn"),
                    either(
                        "drawn",
                        glide(1.5, [0.0, 5.0, 4.0], TweenEasing::default()),
                        glide(1.5, [0.0, -0.15, 4.0], TweenEasing::default()),
                    ),
                ],
            ),
            signs(
                "Shifting ground",
                "Press B to raise or lower the bridge.\nPress R to bury or clear the road round. Close both and they wait.",
                "Errands run: ",
            ),
        ],
    );
    mover(scene, library, bridge)?;
    let mut slide = actor_at(
        "Rockslide",
        cuboid(rock, [2.0, 3.0, 3.0]),
        [0.0, -4.0, -12.5],
    );
    scripts(
        &mut slide,
        vec![key(
            0,
            "r",
            vec![
                change("buried"),
                either(
                    "buried",
                    glide(0.8, [0.0, 1.5, -12.5], TweenEasing::default()),
                    glide(0.8, [0.0, -4.0, -12.5], TweenEasing::default()),
                ),
            ],
        )],
    );
    mover(scene, library, slide)?;

    for (who, at, places, radius) in [
        (
            ("Farmer", "#58B368"),
            [-12.0, 0.0, 2.0],
            ["Market", "Farm"],
            0.0,
        ),
        (
            ("Trader", "#EDAE49"),
            [10.0, 0.0, 4.0],
            ["Farm", "Market"],
            0.1,
        ),
    ] {
        let spec = PathfinderSpec {
            room: radius,
            ..PathfinderSpec::default()
        };
        let far = [places[0], places[1]];
        courier(scene, library, who, at, &far, 2.7, spec)?;
    }
    for name in ["drawn", "buried"] {
        super::super::genres::global(&mut project, name, 0.0);
    }
    Ok(finish(project, library.clone()))
}

/// A ferry that turns as it crosses, and stepping stones for whoever can jump.
pub(super) fn ferry_crossing(name: &str, mode: Mode) -> Result<Project, String> {
    let (mut project, library) = begin(name, mode, "ferry crossing", [-7.8, 1.0, 5.0])?;
    let scene = project.active_scene_mut();
    let library = &library;
    solid(
        scene,
        library,
        "West bank",
        "#5F8A57",
        [-26.0, -2.0, -14.0],
        [-7.0, 0.0, 28.0],
    )?;
    solid(
        scene,
        library,
        "East bank",
        "#6C8E68",
        [7.0, -2.0, -14.0],
        [26.0, 0.0, 28.0],
    )?;
    solid(
        scene,
        library,
        "River bed",
        "#2F6F8F",
        [-7.0, -4.0, -14.0],
        [7.0, -3.8, 28.0],
    )?;
    solid(
        scene,
        library,
        "Mill",
        "#9C6B45",
        [-20.0, 0.0, -4.0],
        [-16.0, 3.0, 0.0],
    )?;
    solid(
        scene,
        library,
        "Inn",
        "#7B6D8D",
        [16.0, 0.0, 1.0],
        [20.0, 3.0, 5.0],
    )?;

    let ends = [
        ("West quay", -5.3, -4.0, 0.0),
        ("East quay", 5.3, 4.0, 180.0),
    ];
    for (name, x, z, _) in ends {
        let side = if x < 0.0 { -8.0 } else { 8.0 };
        scene.add_actor(stop(name, [side, 0.02, z], "Ferry"));
    }
    let mut ferry = actor_at(
        "Ferry",
        cuboid("#D1495B", [3.2, 0.3, 4.0]),
        [-5.3, -0.15, -4.0],
    );
    ferry.components.insert(ActorComponent::MovingDeck {
        moving_deck: MovingDeckSpec {
            riders: 4,
            seconds: 14.0,
        },
    });
    let mut round = Vec::new();
    for (i, (name, x, z, turn)) in ends.into_iter().enumerate() {
        let elsewhere = not(op(Op::Eq, vec![var("berth"), num(i as f64)]));
        round.push(when(
            read("stop_wanted", &[name]),
            vec![
                // It comes about in midstream.
                when(
                    elsewhere,
                    vec![
                        glide(3.0, [0.0, -0.15, 0.0], TweenEasing::default()),
                        K::TweenRotation {
                            axis: Axis::Y,
                            degrees: num(turn),
                            seconds: num(3.0),
                            easing: TweenEasing::default(),
                        },
                        glide(3.0, [x, -0.15, f64::from(z)], TweenEasing::default()),
                        K::SetVariable {
                            name: "berth".to_string(),
                            value: num(i as f64),
                        },
                    ],
                ),
                wait(0.7),
                K::WaitUntil {
                    condition: not(read("deck_busy", &["myself"])),
                },
                wait(0.4),
            ],
        ));
    }
    round.push(wait(0.1));
    scripts(
        &mut ferry,
        vec![
            strand(0, vec![K::WhenStarted, forever(round)]),
            signs(
                "Ferry crossing",
                "Two travellers wait for the ferry and get off when it lands.\nThe goat can jump, so it takes the stones.",
                "Trips made: ",
            ),
        ],
    );
    let ferry = mover(scene, library, ferry)?;
    // A rail along each side, part of the ferry.
    for x in [-1.5, 1.5] {
        let mut rail = actor_at(
            "Ferry rail",
            cuboid("#F4E9CD", [0.12, 0.8, 1.0]),
            [-5.3 + x, 0.4, -5.4],
        );
        rail.components.set_parent(&ferry);
        mover(scene, library, rail)?;
    }

    // The stones, each a jump from the last.
    let stones = [-8.0f32, -4.4, 0.0, 4.4, 8.0];
    for (i, x) in stones.into_iter().enumerate() {
        if x.abs() < 7.0 {
            solid(
                scene,
                library,
                "Stone",
                "#8D8D8D",
                [x - 1.1, -2.0, -11.1],
                [x + 1.1, 0.0, -8.9],
            )?;
        }
        let Some(next) = stones.get(i + 1) else {
            break;
        };
        let (from, to) = (x + if i == 0 { 0.4 } else { 0.6 }, next - 0.6);
        let (near, far) = (
            format!("Stone jump {}", i + 1),
            format!("Stone landing {}", i + 1),
        );
        scene.add_actor(mark(
            &near,
            [from, 0.02, -10.0],
            "#C9CED6",
            ActorComponent::Crossing {
                crossing: CrossingSpec {
                    to: far.clone(),
                    kind: CrossingKind::Jump,
                    both_ways: true,
                    needs: "jump".to_string(),
                    ..CrossingSpec::default()
                },
            },
        ));
        scene.add_actor(actor_at(
            &far,
            cuboid("#C9CED6", [0.5, 0.04, 0.5]),
            [to, 0.02, -10.0],
        ));
    }

    let jumps = PathfinderSpec {
        abilities: "jump".to_string(),
        ..PathfinderSpec::default()
    };
    for (who, at, places, spec) in [
        (
            ("Miller", "#58B368"),
            [-14.0, 0.0, 2.0],
            ["Inn", "Mill"],
            PathfinderSpec::default(),
        ),
        (
            ("Singer", "#4C97FF"),
            [-12.0, 0.0, -6.0],
            ["Inn", "Mill"],
            PathfinderSpec::default(),
        ),
        (
            ("Goat", "#E6E6E6"),
            [12.0, 0.0, -8.0],
            ["Mill", "Inn"],
            jumps,
        ),
    ] {
        courier(scene, library, who, at, &places, 2.7, spec)?;
    }
    super::super::genres::global(&mut project, "berth", 0.0);
    Ok(finish(project, library.clone()))
}
