//! The VR starter: a small place that has a bit of everything a VR game
//! starts from. Things to pick up and throw, a tool that answers the trigger,
//! a frame to climb and a menu on the wrist, played with the usual sticks.
//! What is particular to a game (shooting, climbing, scoring) is blocks here,
//! to change or delete, and it plays flat with a keyboard as well.

use super::genres::{
    GUESTS, TINTS, actor_at, add_guests, body, cuboid, finish, global, lobby_keys, num, op, place,
    start, strand, var,
};
use super::presets::PlayerPreset;
use super::spec::{BodyType, CollisionDetection, MassSource, RigidbodySpec};
use super::{controller::MoveMode, motor, query};
use crate::blocks::{InstructionKind as K, Strand, VariableDef};
use crate::components::ActorComponent;
use crate::grab::{GrabPhase, GrabbableSpec, Hand, OtherHand, VrPart, VrWornSpec};
use crate::project::{Actor, Project};
use crate::quality::{Setting, VrMode};
use crate::scene::{BodyKind, Mode, Visual};
use crate::ui::{UiAnchor, UiBinding, UiConverter, UiKind, UiProp, UiSource};
use crate::ui_layers::UiLayer;
use crate::ui_space::{UiPlace, UiSpace};
use crate::ui_tree::{LayoutItem, Placement, Spacing, UiNode, UiScreen, Widget};
use crate::value::{Evaluated, Op, Value};
use crate::vr_player::{TurnMode, VrPlayerSpec, VrSticksSpec};

pub const WRIST: &str = "assets/ui/wrist.blockui";
pub const SIGN: &str = "assets/ui/sign.blockui";
/// How many cans stand on the shelf.
pub const CANS: usize = 6;

const HANDS: [&str; 2] = ["left hand", "right hand"];
const AXES: [&str; 3] = ["x", "y", "z"];
const MODES: [VrMode; 4] = [
    VrMode::Battery,
    VrMode::Clarity,
    VrMode::Balanced,
    VrMode::Performance,
];
/// How far the toy's muzzle is from its middle, which sets a dart's speed.
const BARREL: f32 = 0.2;

fn word(text: &str) -> Value {
    Value::text(text)
}

fn ext(name: &str, args: Vec<Value>) -> Value {
    op(Op::Ext(name.into()), args)
}

/// A reporter declared as a verb.
fn ask(verb: &str, args: Vec<Value>) -> Value {
    let args = std::iter::once(word(verb)).chain(args);
    ext(crate::verbs::OPERATOR, args.collect())
}

fn act(verb: &str, args: Vec<Value>) -> K {
    K::Verb {
        verb: verb.into(),
        args,
    }
}

fn set(name: &str, value: Value) -> K {
    K::SetVariable {
        name: name.into(),
        value,
    }
}

fn when(condition: Value, then: Vec<K>) -> K {
    K::If {
        condition,
        body: body(then),
    }
}

fn is(name: &str, value: Value) -> Value {
    op(Op::Eq, vec![var(name), value])
}

fn both(a: Value, b: Value) -> Value {
    op(Op::And, vec![a, b])
}

fn minus(a: Value, b: Value) -> Value {
    op(Op::Sub, vec![a, b])
}

fn hand_at(axis: &str, hand: Value) -> Value {
    ask("vr_position", vec![word(axis), hand])
}

fn forever(kinds: Vec<K>) -> Strand {
    strand(0, vec![K::WhenStarted, K::Forever { body: body(kinds) }])
}

fn on_message(x: i32, name: &str, then: Vec<K>) -> Strand {
    let mut kinds = vec![K::WhenMessage { name: name.into() }];
    kinds.extend(then);
    strand(x, kinds)
}

fn give(actor: &mut Actor, strands: Vec<Strand>) {
    actor.graph.strands = strands.into_iter().map(std::sync::Arc::new).collect();
}

fn own(actor: &mut Actor, name: &str, value: Evaluated) {
    actor.graph.variables.push(VariableDef {
        name: name.into(),
        value,
    });
}

/// Puts an actor back where it started, at rest.
fn back_to([x, y, z]: [f32; 3]) -> Vec<K> {
    let number = |v: f32| num((f64::from(v) * 1000.0).round() / 1000.0);
    let mut kinds = vec![
        K::GoTo {
            x: number(x),
            y: number(y),
            z: number(z),
        },
        K::SetVelocity {
            x: num(0.0),
            y: num(0.0),
            z: num(0.0),
        },
    ];
    for axis in [
        crate::scene::Axis::X,
        crate::scene::Axis::Y,
        crate::scene::Axis::Z,
    ] {
        kinds.push(K::SetRotation {
            axis,
            degrees: num(0.0),
        });
    }
    kinds
}

/// Climbing, all of it: a hand that closes on the frame keeps its place in
/// the world, and the body moves so that it does. The other hand can take
/// over, and letting go throws the player the way they were pulling.
fn climbing() -> Strand {
    let keep = |hand: &str| -> Vec<K> {
        AXES.iter()
            .map(|axis| set(&format!("hold {axis}"), hand_at(axis, word(hand))))
            .collect()
    };
    let motor_on = |on: f64| K::SetMotor {
        property: motor::MotorProperty::Enabled,
        value: num(on),
    };
    let mut steps = Vec::new();
    for (hand, other) in [(HANDS[0], HANDS[1]), (HANDS[1], HANDS[0])] {
        let squeeze = || ask("vr_squeeze", vec![word(hand), word("grip")]);
        let closed = format!("{hand} closed");
        let mut take = vec![set("climbing with", word(hand))];
        take.extend(keep(hand));
        take.push(motor_on(0.0));
        let mut pass_over = vec![set("climbing with", word(other))];
        pass_over.extend(keep(other));
        // Each hand's `closed` is 0 open, 1 closed on nothing, 2 on the frame.
        let let_go = vec![
            set("climbing with", word("")),
            motor_on(1.0),
            K::MotorAct {
                action: motor::MotorAction::Push,
                x: minus(num(0.0), ask("vr_velocity", vec![word("x"), word(hand)])),
                y: minus(num(0.0), ask("vr_velocity", vec![word("y"), word(hand)])),
                z: minus(num(0.0), ask("vr_velocity", vec![word("z"), word(hand)])),
            },
        ];
        let mut grab = vec![set(&closed, num(2.0))];
        grab.extend(take);
        steps.push(when(
            both(op(Op::Gt, vec![squeeze(), num(0.7)]), is(&closed, num(0.0))),
            vec![
                set(&closed, num(1.0)),
                K::OverlapBall {
                    triggers: query::TriggerPolicy::Ignore,
                    radius: num(0.1),
                    x: hand_at("x", word(hand)),
                    y: hand_at("y", word(hand)),
                    z: hand_at("z", word(hand)),
                },
                // Every piece of the frame has that in its name.
                when(
                    op(
                        Op::Eq,
                        vec![
                            op(
                                Op::IndexOf,
                                vec![
                                    word("Climbing frame"),
                                    ext("QueryText", vec![num(1.0), word("actor")]),
                                ],
                            ),
                            num(1.0),
                        ],
                    ),
                    grab,
                ),
            ],
        ));
        steps.push(when(
            both(
                op(Op::Lt, vec![squeeze(), num(0.4)]),
                op(Op::Gt, vec![var(&closed), num(0.0)]),
            ),
            vec![
                set(&closed, num(0.0)),
                when(
                    is("climbing with", word(hand)),
                    vec![K::IfElse {
                        condition: is(&format!("{other} closed"), num(2.0)),
                        then_body: body(pass_over),
                        else_body: body(let_go),
                    }],
                ),
            ],
        ));
    }
    let gap = |axis: &str| {
        minus(
            var(&format!("hold {axis}")),
            hand_at(axis, var("climbing with")),
        )
    };
    steps.push(when(
        op(Op::Neq, vec![var("climbing with"), word("")]),
        vec![K::ControllerMove {
            mode: MoveMode::Move,
            x: gap("x"),
            y: gap("y"),
            z: gap("z"),
        }],
    ));
    forever(steps)
}

/// What the wrist menu's widgets do.
fn menu_strands() -> Vec<Strand> {
    let changed = |element: &str, then: Vec<K>| {
        let mut kinds = vec![K::WhenUiChanged {
            element: element.into(),
        }];
        kinds.extend(then);
        kinds
    };
    let value = |element: &str| ext("UiValue", vec![word(element)]);
    let choose = |setting: &str, to: Value| act("vr_set", vec![word(setting), to]);
    let mut graphics = vec![K::SetRenderSetting {
        setting: Setting::VrRefreshHz,
        value: num(0.0),
    }];
    for (index, mode) in MODES.iter().enumerate() {
        graphics.push(when(
            op(
                Op::Eq,
                vec![value("graphics mode"), num((index + 1) as f64)],
            ),
            vec![K::SetRenderSetting {
                setting: Setting::VrMode,
                value: word(&format!("{mode:?}")),
            }],
        ));
    }
    let reading = |name| op(Op::Round, vec![ask("vr_performance", vec![word(name)])]);
    let join = |first, rest| op(Op::Join, vec![first, rest]);
    let stats = join(
        reading("refresh Hz"),
        join(word(" Hz   "), join(reading("FPS"), word(" FPS"))),
    );
    vec![
        strand(
            900,
            changed("seated", vec![choose("seated", value("seated"))]),
        ),
        strand(
            1200,
            changed(
                "smooth turning",
                vec![K::IfElse {
                    condition: op(Op::Gt, vec![value("smooth turning"), num(0.0)]),
                    then_body: body(vec![choose("smooth turning", num(1.0))]),
                    else_body: body(vec![choose("snap turning", num(1.0))]),
                }],
            ),
        ),
        strand(
            1500,
            changed("vignette", vec![choose("vignette", value("vignette"))]),
        ),
        strand(
            2100,
            changed("real room", vec![choose("real room", value("real room"))]),
        ),
        strand(2400, changed("graphics mode", graphics)),
        strand(
            3000,
            vec![
                K::WhenStarted,
                K::Forever {
                    body: body(vec![
                        K::Wait { duration: num(1.0) },
                        when(
                            op(Op::Gt, vec![reading("refresh Hz"), num(0.0)]),
                            vec![K::SetUiProp {
                                prop: UiProp::Text,
                                element: word("display stats"),
                                value: stats,
                            }],
                        ),
                    ]),
                },
            ],
        ),
        strand(
            1800,
            vec![
                K::WhenUiClicked {
                    element: "tidy up".into(),
                },
                set("cans down", num(0.0)),
                K::Broadcast {
                    name: "tidy up".into(),
                },
            ],
        ),
    ]
}

/// A hand to wear: a palm, a thumb, and fingers that close with the grip.
/// Swap its look for a model of your own, or delete it for plain controllers.
fn glove(scene: &mut crate::project::Scene, player: u8, hand: Hand, skin: &str) {
    let (side, name) = match hand {
        Hand::Left => (-1.0, "Left"),
        Hand::Right => (1.0, "Right"),
    };
    let name = match player {
        0 => name.to_string(),
        _ => format!("Player {} {}", player + 1, name.to_lowercase()),
    };
    // The palm lies beside the fist's middle, the knuckles ahead of it.
    let mut palm = actor_at(
        &format!("{name} glove"),
        cuboid(skin, [0.026, 0.085, 0.08]),
        [side * 0.3, 1.0, -0.4],
    );
    palm.components.insert(ActorComponent::VrWorn {
        vr_worn: VrWornSpec {
            player,
            part: hand.into(),
            position: [side * 0.028, 0.02, 0.0],
            ..VrWornSpec::default()
        },
    });
    let palm = scene.add_actor(palm);
    let hang = |scene: &mut crate::project::Scene, mut part: Actor, on: &str, offset| {
        part.components.set_parent(on);
        part.components.set_parent_offset(Some(offset));
        scene.add_actor(part)
    };
    let thumb = actor_at(
        &format!("{name} thumb"),
        cuboid(skin, [0.05, 0.022, 0.022]),
        [0.0; 3],
    );
    hang(scene, thumb, &palm, [side * -0.03, -0.02, -0.045]);

    let mut knuckles = actor_at(
        &format!("{name} knuckles"),
        cuboid("#CBD5E1", [0.024; 3]),
        [0.0; 3],
    );
    own(&mut knuckles, "curl", Evaluated::Number(0.0));
    let grip = ask("vr_finger", vec![word(hand.name()), word("middle")]);
    let goal = op(Op::Add, vec![num(15.0), op(Op::Mul, vec![grip, num(75.0)])]);
    // Turning by the difference keeps up with the hand they hang off.
    let by = op(
        Op::Mul,
        vec![minus(var("goal"), var("curl")), num(f64::from(-side))],
    );
    own(&mut knuckles, "goal", Evaluated::Number(0.0));
    give(
        &mut knuckles,
        vec![forever(vec![
            set("goal", goal),
            K::Turn {
                axis: crate::scene::Axis::Z,
                degrees: by,
            },
            set("curl", var("goal")),
        ])],
    );
    let knuckles = hang(scene, knuckles, &palm, [0.0, -0.045, 0.0]);
    let fingers = actor_at(
        &format!("{name} fingers"),
        cuboid(skin, [0.022, 0.07, 0.078]),
        [0.0; 3],
    );
    hang(scene, fingers, &knuckles, [0.0, -0.036, 0.0]);
}

fn grabbable(actor: &mut Actor, grabbable: GrabbableSpec) {
    actor
        .components
        .insert(ActorComponent::Grabbable { grabbable });
}

/// A thing to pick up: from across the room as well, and it lights up while
/// a hand would take it.
fn prop(actor: &mut Actor, at: [f32; 3]) {
    grabbable(
        actor,
        GrabbableSpec {
            far: 6.0,
            ..GrabbableSpec::default()
        },
    );
    let glow = |phase, strength| {
        vec![
            K::WhenGrabbed { phase },
            K::SetEmissiveStrength {
                strength: num(strength),
            },
        ]
    };
    give(
        actor,
        vec![
            on_message(0, "tidy up", back_to(at)),
            strand(700, glow(GrabPhase::InReach, 0.4)),
            strand(1000, glow(GrabPhase::OutOfReach, 0.0)),
        ],
    );
}

fn tune(scene: &mut crate::project::Scene, id: &str, change: impl Fn(&mut RigidbodySpec)) {
    if let Some(actor) = scene.actor_mut(id)
        && let Some(mut rigidbody) = actor.components.rigidbody().cloned()
    {
        change(&mut rigidbody);
        actor
            .components
            .insert(ActorComponent::Rigidbody { rigidbody });
    }
}

/// Makes a placed body one that a fast throw doesn't tunnel through. Two of
/// these pass through each other, so what they are aimed at isn't one.
fn swift(scene: &mut crate::project::Scene, id: &str) {
    tune(scene, id, |body| {
        body.collision_detection = CollisionDetection::ContinuousDynamic;
    });
}

/// How heavy a placed body is, in kilograms.
fn weigh(scene: &mut crate::project::Scene, id: &str, mass: f32) {
    tune(scene, id, |body| body.mass = MassSource::Explicit { mass });
}

pub(super) fn vr_starter(name: &str, mode: Mode) -> Result<Project, String> {
    if !mode.is_3d() {
        return Err("the VR starter is 3D only".to_string());
    }
    let (mut project, library, player) = start(name, mode, PlayerPreset::FirstPerson3d, |scene| {
        if let Some(ground) = scene.actors.iter_mut().find(|a| a.name == "Ground") {
            ground.components.set_visual(Visual::Plane {
                color: "#3E4A5B".into(),
                size: [30.0, 30.0],
            });
        }
    })?;
    global(&mut project, "cans down", 0.0);
    // Late pictures are what makes people sick, so sharpness gives way first.
    project.settings.quality.dynamic_resolution = true;
    project.settings.quality.vr_mode = VrMode::Balanced;
    let scene = project.active_scene_mut();

    let actor = scene.actor_mut(&player).ok_or("the player went missing")?;
    // As slim as a person, to stand right at a table or a climbing frame.
    let (radius, height) = (0.25, 1.8);
    if let Some(mut controller) = actor.components.character_controller().cloned() {
        (controller.radius, controller.height) = (radius, height);
        controller.skin_width = 0.02;
        actor
            .components
            .insert(ActorComponent::CharacterController { controller });
    }
    actor.components.set_visual(Visual::Capsule {
        color: "#4C97FF".into(),
        radius,
        height: height - 2.0 * radius,
    });
    actor.components.insert(ActorComponent::VrPlayer {
        vr_player: VrPlayerSpec::default(),
    });
    actor.components.insert(ActorComponent::VrSticks {
        vr_sticks: VrSticksSpec {
            turn: TurnMode::Snap,
            ..VrSticksSpec::default()
        },
    });
    own(actor, "climbing with", Evaluated::Text(String::new()));
    for name in [
        "left hand closed",
        "right hand closed",
        "hold x",
        "hold y",
        "hold z",
    ] {
        own(actor, name, Evaluated::Number(0.0));
    }
    let mut strands = vec![climbing()];
    strands.extend(menu_strands());
    give(actor, strands);

    for hand in Hand::BOTH {
        glove(scene, 0, hand, "#F2F5F7");
    }

    // The table, within reach of somebody who only leans.
    let wood = "#9C6644";
    let top = 0.8;
    for (size, at) in [
        ([1.6, 0.06, 0.7], [0.0, top - 0.03, -0.9]),
        ([0.08, top - 0.06, 0.6], [-0.7, (top - 0.06) / 2.0, -0.9]),
        ([0.08, top - 0.06, 0.6], [0.7, (top - 0.06) / 2.0, -0.9]),
        // The shelf the cans stand on.
        ([2.4, 0.06, 0.4], [0.0, 1.07, -4.5]),
        ([0.08, 1.04, 0.4], [-1.1, 0.52, -4.5]),
        ([0.08, 1.04, 0.4], [1.1, 0.52, -4.5]),
        ([2.4, 1.1, 0.1], [0.0, 1.6, -5.2]),
    ] {
        place(
            scene,
            &library,
            actor_at("Table", cuboid(wood, size), at),
            None,
            false,
        )?;
    }

    // Things to pick up.
    for (i, color) in ["#EF476F", "#118AB2", "#06D6A0"].into_iter().enumerate() {
        let at = [-0.6 + 0.16 * i as f32, top + 0.06, -0.8];
        let mut cube = actor_at("Cube", cuboid(color, [0.12; 3]), at);
        prop(&mut cube, at);
        let id = place(scene, &library, cube, Some(BodyType::Dynamic), false)?;
        swift(scene, &id);
    }
    for i in 0..3 {
        let at = [-0.05 + 0.13 * i as f32, top + 0.05, -0.72];
        let mut ball = actor_at(
            "Ball",
            Visual::Sphere {
                color: "#FFD166".into(),
                radius: 0.05,
            },
            at,
        );
        prop(&mut ball, at);
        let id = place(scene, &library, ball, Some(BodyType::Dynamic), false)?;
        swift(scene, &id);
    }

    // A bat, held near its end, that the other hand helps to swing.
    let at = [0.0, top + 0.04, -1.12];
    let mut bat = actor_at("Bat", cuboid("#DDA15E", [0.8, 0.05, 0.05]), at);
    prop(&mut bat, at);
    grabbable(
        &mut bat,
        GrabbableSpec {
            snap: true,
            grip_position: [-0.32, 0.0, 0.0],
            grip_rotation: [0.0, -90.0, 0.0],
            other_hand: OtherHand::Steers,
            ..GrabbableSpec::default()
        },
    );
    let bat = place(scene, &library, bat, Some(BodyType::Dynamic), false)?;
    swift(scene, &bat);

    // A crate that takes both hands to carry well.
    let at = [-1.6, 0.2, -1.4];
    let mut crate_ = actor_at("Crate", cuboid("#BC6C25", [0.45, 0.4, 0.4]), at);
    prop(&mut crate_, at);
    grabbable(
        &mut crate_,
        GrabbableSpec {
            other_hand: OtherHand::Shares,
            ..GrabbableSpec::default()
        },
    );
    place(scene, &library, crate_, Some(BodyType::Dynamic), false)?;

    // The dart popper: held like a sword, its barrel points past the knuckles.
    let at = [0.45, top + 0.03, -0.85];
    let mut popper = actor_at("Popper", cuboid("#E4572E", [0.04, 0.05, 0.14]), at);
    prop(&mut popper, at);
    grabbable(
        &mut popper,
        GrabbableSpec {
            snap: true,
            ..GrabbableSpec::default()
        },
    );
    own(&mut popper, "pulled", Evaluated::Number(0.0));
    let holder = || ask("vr_holder", vec![word("myself")]);
    let trigger = || ask("vr_squeeze", vec![holder(), word("trigger")]);
    let mut strands: Vec<Strand> = popper.graph.strands.iter().map(|s| (**s).clone()).collect();
    strands.push(strand(
        400,
        vec![
            K::WhenStarted,
            K::Forever {
                body: body(vec![when(
                    op(Op::Neq, vec![holder(), word("")]),
                    vec![
                        when(
                            both(
                                op(Op::Gt, vec![trigger(), num(0.6)]),
                                is("pulled", num(0.0)),
                            ),
                            vec![
                                set("pulled", num(1.0)),
                                K::CreateClone { of: "Dart".into() },
                                act("vr_rumble", vec![holder(), num(60.0), num(0.08)]),
                            ],
                        ),
                        when(
                            op(Op::Lt, vec![trigger(), num(0.4)]),
                            vec![set("pulled", num(0.0))],
                        ),
                    ],
                )]),
            },
        ],
    ));
    give(&mut popper, strands);
    let popper = place(scene, &library, popper, Some(BodyType::Dynamic), false)?;
    for (name, visual, offset) in [
        (
            "Barrel",
            cuboid("#2B2D42", [0.03, 0.2, 0.03]),
            [0.0, -0.1, -0.055],
        ),
        (
            "Muzzle",
            cuboid("#FFD166", [0.034, 0.02, 0.034]),
            [0.0, -BARREL, -0.055],
        ),
    ] {
        let mut part = actor_at(name, visual, [at[0], at[1] + offset[1], at[2] + offset[2]]);
        part.components.set_parent(&popper);
        part.components.set_parent_offset(Some(offset));
        scene.add_actor(part);
    }

    // The dart every shot is a copy of, kept under the floor.
    let mut dart = actor_at("Dart", cuboid("#FFD166", [0.03; 3]), [0.0, -5.0, 0.0]);
    let muzzle = |name: &str, axis: &str| ext("ActorPosition", vec![word(name), word(axis)]);
    // Out of the barrel at 14 metres a second.
    let speed = |axis: &str| {
        let way = minus(muzzle("Muzzle", axis), muzzle("Barrel", axis));
        op(Op::Mul, vec![way, num(140.0)])
    };
    give(
        &mut dart,
        vec![strand(
            0,
            vec![
                K::WhenCloned,
                K::GoTo {
                    x: muzzle("Muzzle", "X"),
                    y: muzzle("Muzzle", "Y"),
                    z: muzzle("Muzzle", "Z"),
                },
                K::SetBody {
                    body: BodyKind::Dynamic,
                },
                // A body made here weighs what its size says: too little.
                K::SetMass { mass: num(0.1) },
                K::SetVelocity {
                    x: speed("X"),
                    y: speed("Y"),
                    z: speed("Z"),
                },
                K::Wait { duration: num(4.0) },
                K::DeleteActor { target: word("") },
            ],
        )],
    );
    let dart = place(scene, &library, dart, Some(BodyType::Kinematic), false)?;
    swift(scene, &dart);

    // Cans to knock down.
    for i in 0..CANS {
        let at = [-0.75 + 0.3 * i as f32, 1.2, -4.45];
        let mut can = actor_at("Can", cuboid("#8ECAE6", [0.12, 0.2, 0.12]), at);
        own(&mut can, "counted", Evaluated::Number(0.0));
        let fallen = op(Op::Lt, vec![ext("MyPosition", vec![word("Y")]), num(0.9)]);
        let mut again = back_to(at);
        again.push(set("counted", num(0.0)));
        give(
            &mut can,
            vec![
                forever(vec![when(
                    both(fallen, is("counted", num(0.0))),
                    vec![
                        set("counted", num(1.0)),
                        K::ChangeVariable {
                            name: "cans down".into(),
                            value: num(1.0),
                        },
                    ],
                )]),
                on_message(400, "tidy up", again),
            ],
        );
        // Light enough for a dart to send flying.
        let can = place(scene, &library, can, Some(BodyType::Dynamic), false)?;
        weigh(scene, &can, 0.05);
    }

    // A frame to climb, up to a lookout.
    let steel = "#F4A261";
    for x in [3.2, 4.8] {
        place(
            scene,
            &library,
            actor_at(
                "Climbing frame",
                cuboid(steel, [0.08, 3.2, 0.08]),
                [x, 1.6, -3.0],
            ),
            None,
            false,
        )?;
    }
    for i in 0..8 {
        place(
            scene,
            &library,
            actor_at(
                "Climbing frame",
                cuboid(steel, [1.6, 0.05, 0.05]),
                [4.0, 0.4 + 0.4 * i as f32, -3.0],
            ),
            None,
            false,
        )?;
    }
    place(
        scene,
        &library,
        actor_at(
            "Lookout",
            cuboid("#6D6875", [2.4, 0.2, 2.4]),
            [4.0, 2.9, -4.4],
        ),
        None,
        false,
    )?;

    scene.world.screens = vec![
        UiLayer {
            // Read like a watch: on the back of the left wrist, its top
            // towards the little finger.
            space: UiSpace {
                on: UiPlace::LeftHand,
                position: [-0.05, 0.1, 0.0],
                rotation: [90.0, -90.0, 0.0],
                width: 0.18,
                resolution: [360, 440],
                ..UiSpace::default()
            },
            ..UiLayer::new(WRIST)
        },
        UiLayer {
            space: UiSpace {
                on: UiPlace::World,
                position: [-2.6, 1.6, -3.4],
                rotation: [0.0, 35.0, 0.0],
                width: 1.6,
                resolution: [640, 480],
                clickable: false,
                ..UiSpace::default()
            },
            ..UiLayer::new(SIGN)
        },
    ];
    Ok(finish(project, library))
}

/// A face for the others to look at, since nobody sees their own.
fn visor(scene: &mut crate::project::Scene, player: u8, color: &str) {
    let mut head = actor_at(
        &format!("Player {} head", player + 1),
        Visual::Sphere {
            color: "#F2F5F7".into(),
            radius: 0.12,
        },
        [0.6 * f32::from(player), 1.7, 0.6],
    );
    head.components.insert(ActorComponent::VrWorn {
        vr_worn: VrWornSpec {
            player,
            part: VrPart::Head,
            position: [0.0, 0.0, 0.08],
            ..VrWornSpec::default()
        },
    });
    let head = scene.add_actor(head);
    let mut band = actor_at(
        &format!("Player {} visor", player + 1),
        cuboid(color, [0.18, 0.08, 0.08]),
        [0.0; 3],
    );
    band.components.set_parent(&head);
    band.components.set_parent_offset(Some([0.0, 0.0, -0.09]));
    scene.add_actor(band);
}

/// The VR starter for up to four on one network, each in a headset or at a
/// desk. The host's blocks run the game for all of them; a guest's hands
/// climb, throw and shoot like the host's own.
pub(super) fn vr_co_op(name: &str, mode: Mode) -> Result<Project, String> {
    let mut project = vr_starter(name, mode)?;
    let player = project
        .actors
        .iter()
        .find(|actor| actor.name == "Player")
        .map(|actor| actor.id.clone())
        .ok_or("the player went missing")?;
    let spawn = |seat: u8| [-1.5 + 1.0 * f32::from(seat), 0.92, 1.4];
    add_guests(&mut project, &player, spawn, || {
        let mut climb = climbing();
        climb.x = 640;
        vec![climb]
    })?;
    let scene = project.active_scene_mut();
    scene.world.screens[0].space.resolution[1] = 540;
    for seat in 0..=GUESTS {
        let color = match seat {
            0 => "#4C97FF",
            _ => TINTS[usize::from(seat) - 1],
        };
        visor(scene, seat, color);
        if seat > 0 {
            for hand in Hand::BOTH {
                glove(scene, seat, hand, color);
            }
        }
    }
    let mut lobby = actor_at("Lobby", cuboid("#2B2D42", [0.01; 3]), [0.0, -1.0, 0.0]);
    let mut strands = lobby_keys();
    for (x, element, verb, args) in [
        (640, "host game", "host_lan", vec![]),
        (960, "join game", "join_lan", vec![word("1")]),
    ] {
        strands.push(strand(
            x,
            vec![
                K::WhenUiClicked {
                    element: element.into(),
                },
                act(verb, args),
            ],
        ));
    }
    give(&mut lobby, strands);
    scene.add_actor(lobby);
    Ok(project)
}

fn label(name: &str, text: &str) -> UiNode {
    UiNode {
        name: name.into(),
        widget: Widget::Label { text: text.into() },
        ..UiNode::default()
    }
}

/// A screen of one column, in the middle of its panel.
fn column(name: &str, children: Vec<UiNode>) -> UiScreen {
    UiScreen {
        nodes: vec![UiNode {
            name: name.into(),
            widget: Widget::blank(UiKind::Panel),
            place: LayoutItem {
                mode: Placement::at(UiAnchor::Center, [0.0, 0.0]),
                ..LayoutItem::default()
            },
            children,
            ..UiNode::default()
        }],
        ..UiScreen::default()
    }
}

/// The menu on the left wrist, worked by pointing with the right hand.
pub fn wrist() -> UiScreen {
    let mut wrist = column(
        "wrist menu",
        vec![
            label("display stats", "Display and comfort"),
            UiNode {
                name: "graphics mode".into(),
                widget: Widget::Select {
                    placeholder: "Choose graphics mode".into(),
                    items: MODES
                        .iter()
                        .map(|mode| format!("{mode:?} ({} Hz)", mode.target_hz()))
                        .collect(),
                    selected: 0.0,
                },
                place: LayoutItem {
                    size: [0.0, 40.0],
                    ..LayoutItem::default()
                },
                spacing: Spacing {
                    row_height: Some(40.0),
                    ..Spacing::default()
                },
                ..UiNode::default()
            },
            UiNode {
                name: "smooth turning".into(),
                widget: Widget::Toggle {
                    caption: "Smooth turning".into(),
                    on: false,
                },
                ..UiNode::default()
            },
            UiNode {
                name: "seated".into(),
                widget: Widget::Toggle {
                    caption: "Playing seated".into(),
                    on: false,
                },
                ..UiNode::default()
            },
            UiNode {
                name: "real room".into(),
                widget: Widget::Toggle {
                    caption: "Show my real room".into(),
                    on: false,
                },
                ..UiNode::default()
            },
            label("vignette name", "Darken the edges when moving"),
            UiNode {
                name: "vignette".into(),
                widget: Widget::Slider {
                    range: [0.0, 100.0],
                    value: 50.0,
                },
                ..UiNode::default()
            },
            UiNode {
                name: "tidy up".into(),
                widget: Widget::Button {
                    caption: "Tidy up".into(),
                },
                ..UiNode::default()
            },
        ],
    );
    wrist.nodes[0].place.size[0] = 332.0;
    wrist
}

/// The wrist menu of the game for several, which opens and joins games too.
pub fn wrist_co_op() -> UiScreen {
    let mut screen = wrist();
    for (name, caption) in [
        ("host game", "Let others join"),
        ("join game", "Join a game nearby"),
    ] {
        screen.nodes[0].children.push(UiNode {
            name: name.into(),
            widget: Widget::Button {
                caption: caption.into(),
            },
            ..UiNode::default()
        });
    }
    screen
}

/// The sign of the game for several.
pub fn sign_co_op() -> UiScreen {
    let mut screen = sign();
    screen.nodes[0].children.push(label(
        "sign co-op",
        "H lets others join, J joins: so do the wrist's buttons",
    ));
    screen
}

/// The sign that says what there is to do.
pub fn sign() -> UiScreen {
    column(
        "sign",
        vec![
            UiNode {
                bindings: vec![UiBinding {
                    property: UiProp::Text,
                    source: UiSource::Variable {
                        actor: String::new(),
                        name: "cans down".into(),
                    },
                    converter: UiConverter {
                        prefix: "Cans down: ".into(),
                        suffix: format!(" of {CANS}"),
                        decimals: Some(0),
                        ..UiConverter::default()
                    },
                    two_way: false,
                }],
                ..label("sign title", "Knock down the cans")
            },
            label(
                "sign grab",
                "Squeeze the grip to pick things up, open it to throw",
            ),
            label("sign far", "Point at a toy and squeeze to call it over"),
            label("sign both", "Hold the bat or the crate with both hands"),
            label("sign popper", "Hold the popper and pull its trigger"),
            label("sign walk", "Left stick walks, right stick turns"),
            label("sign teleport", "Push the right stick forward to teleport"),
            label("sign climb", "Grip the orange frame to climb it"),
        ],
    )
}
