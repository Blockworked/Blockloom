use super::*;
use crate::vr_player::{VrStand, VrStands};
use blockloom_core::components::ActorComponent;
use blockloom_core::input::ActionSense;
use blockloom_core::physics::controller::{self, CharacterControllerSpec};
use blockloom_core::physics::motor::{self, CharacterMotorSpec, MoveSpace};
use blockloom_core::scene::{BodyKind, Physics};
use blockloom_core::sense::{Sensors, VrPoseSense, VrSense};
use blockloom_core::vm::Effect;
use blockloom_core::vr_player::{TurnMode, VrPlayerSpec, VrSticksSpec};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

fn block(id: &str, at: [f32; 3], size: [f32; 3]) -> Actor {
    let mut actor = Actor::new(
        id,
        Visual::Cuboid {
            color: "#ffffff".into(),
            size,
        },
    );
    actor.id = id.into();
    actor.components.placement_mut().position = at;
    actor.components.set_physics(Physics {
        body: BodyKind::Static,
        ..default()
    });
    actor
}

fn player(sticks: Option<VrSticksSpec>) -> Actor {
    let mut actor = Actor::new(
        "player",
        Visual::Cuboid {
            color: "#ffffff".into(),
            size: [0.4, 1.8, 0.4],
        },
    );
    actor.id = "player".into();
    actor.components.placement_mut().position = [0.0, 1.0, 0.0];
    let parts = &mut actor.components;
    parts.insert(ActorComponent::CharacterController {
        controller: CharacterControllerSpec {
            radius: 0.25,
            height: 1.8,
            ..default()
        },
    });
    parts.insert(ActorComponent::CharacterMotor {
        motor: CharacterMotorSpec {
            space: MoveSpace::World,
            crouch_height: 1.0,
            ..default()
        },
    });
    parts.insert(ActorComponent::VrPlayer {
        vr_player: VrPlayerSpec::default(),
    });
    if let Some(vr_sticks) = sticks {
        parts.insert(ActorComponent::VrSticks { vr_sticks });
    }
    actor
}

/// What the headset says this tick, in the player's own room: a metre is a
/// metre, and the room's middle is where they started.
#[derive(Clone, Copy)]
pub struct Headset {
    pub walked: [f32; 2],
    pub height: f32,
    pub left: [f32; 2],
    pub right: [f32; 2],
    pub hand: [f32; 3],
    pub points: [f32; 3],
    pub grip: f32,
    pub trigger: f32,
    /// Which way up the hand is held.
    pub held: Quat,
    pub crouch: bool,
}

pub const RESTING: Headset = Headset {
    walked: [0.0; 2],
    height: 1.68,
    left: [0.0; 2],
    right: [0.0; 2],
    hand: [0.0, 1.2, -0.3],
    points: [0.0, 0.0, -1.0],
    grip: 0.0,
    trigger: 0.0,
    held: Quat::IDENTITY,
    crouch: false,
};

/// How many ticks behind a headset draws, so what it sends is of then.
const LATE: usize = 3;

pub struct Game {
    pub app: App,
    pub player: String,
    /// Every actor's name and id, for a project that made its own ids.
    pub names: Vec<(String, String)>,
    /// The wrist menu's widgets, as the client last sent them.
    pub ui: HashMap<String, blockloom_core::sense::UiSense>,
    /// Where the headset's client had the player, tick by tick.
    pub seen: VecDeque<VrStand>,
}

impl Game {
    fn new(player: Actor, mut others: Vec<Actor>) -> Self {
        let mut project = Project::starter("vr", Mode::ThreeD);
        project.actors = vec![block("ground", [0.0, -0.5, 0.0], [60.0, 1.0, 60.0]), player];
        project.actors.append(&mut others);
        Self::play(project, "player")
    }

    pub fn play(project: Project, player: &str) -> Self {
        let names = project
            .actors
            .iter()
            .map(|actor| (actor.name.clone(), actor.id.clone()))
            .collect();
        let mut game = Self {
            names,
            ui: HashMap::new(),
            app: headless_built(project, Mode::ThreeD, None),
            player: player.into(),
            seen: VecDeque::new(),
        };
        for _ in 0..40 {
            game.tick(RESTING);
        }
        game
    }

    fn sticks() -> Self {
        Self::new(player(Some(VrSticksSpec::default())), vec![])
    }

    pub fn tick(&mut self, headset: Headset) {
        let seen = self.seen.front().copied().filter(|seen| seen.on);
        let origin = Vec3::from(seen.unwrap_or_default().origin);
        let mut sensors = Sensors {
            vr: VrSense {
                on: true,
                head: VrPoseSense {
                    tracked: true,
                    position: (origin
                        + Vec3::new(headset.walked[0], headset.height, headset.walked[1]))
                    .to_array(),
                    ..Default::default()
                },
                right: VrPoseSense {
                    tracked: true,
                    position: (origin + Vec3::from(headset.hand)).to_array(),
                    forward: headset.points,
                    grip: headset.grip,
                    trigger: headset.trigger,
                    // As a controller has them.
                    fingers: [
                        headset.grip,
                        headset.trigger,
                        headset.grip,
                        headset.grip,
                        headset.grip,
                    ],
                    rotation: headset.held.to_array(),
                    ..Default::default()
                },
                walked: headset.walked,
                height: headset.height,
                origin: seen.map(|seen| seen.origin),
                ..Default::default()
            },
            ..Default::default()
        };
        for (name, value) in [
            ("leftstickx", headset.left[0]),
            ("leftsticky", headset.left[1]),
            ("rightstickx", headset.right[0]),
            ("rightsticky", headset.right[1]),
        ] {
            sensors.gamepad_axes.insert(name.into(), value);
        }
        sensors.vr.left.stick = headset.left;
        sensors.vr.right.stick = headset.right;
        sensors.actions.insert(
            "Move".into(),
            ActionSense {
                vector: headset.left,
                ..Default::default()
            },
        );
        sensors.actions.insert(
            "Crouch".into(),
            ActionSense {
                held: headset.crouch,
                ..Default::default()
            },
        );
        sensors.ui = self.ui.clone();
        blockloom_core::sense::publish(sensors);
        self.app.update();
        self.seen.push_back(self.stand());
        if self.seen.len() > LATE {
            self.seen.pop_front();
        }
    }

    fn body(&self) -> Vec3 {
        self.place(&self.player)
    }

    pub fn place(&self, id: &str) -> Vec3 {
        let entity = self.app.world().non_send::<Engine>().entities[id];
        self.app
            .world()
            .get::<Transform>(entity)
            .unwrap()
            .translation
    }

    fn stand(&self) -> VrStand {
        let stands = &self.app.world().resource::<VrStands>().0;
        stands.get(&0).copied().unwrap_or_default()
    }

    pub fn origin(&self) -> Vec3 {
        Vec3::from(self.stand().origin)
    }

    pub fn named(&self, name: &str) -> String {
        let found = self.names.iter().find(|(named, _)| named == name);
        found.unwrap().1.clone()
    }

    pub fn number(&self, name: &str) -> f64 {
        let engine = self.app.world().non_send::<Engine>();
        engine.variables.read("", name).as_number().unwrap()
    }
}

#[test]
fn a_player_stands_with_their_floor_on_the_games() {
    let game = Game::sticks();
    let stand = game.stand();
    assert!(stand.on);
    // A controller comes to rest up to a centimetre or so over its skin.
    assert!(stand.origin[1].abs() < 0.015, "{stand:?}");
    assert_eq!(stand.epoch, 1);
}

#[test]
fn a_step_in_the_room_walks_the_body_and_never_moves_the_room() {
    // A wall 1 m ahead, which the head goes through and the body doesn't.
    let wall = block("wall", [1.1, 1.0, 0.0], [0.2, 4.0, 4.0]);
    let mut game = Game::new(player(None), vec![wall]);
    let (start, origin) = (game.body(), game.origin());
    let mut walked = 0.0;
    let mut half = None;
    for _ in 0..100 {
        walked += 0.015;
        game.tick(Headset {
            walked: [walked, 0.0],
            ..RESTING
        });
        let moved = game.origin() - origin;
        assert!(moved.xz().length() < 1e-3, "{moved}");
        assert!(moved.y.abs() < 0.01, "{moved}");
        if walked >= 0.5 && half.is_none() {
            half = Some((game.body().x - start.x, walked));
        }
    }
    let (went, walked) = half.unwrap();
    assert!((went - walked).abs() < 0.005, "{went} of {walked}");
    // Stopped by the wall: its face less the capsule and its skin.
    let stopped = game.body().x;
    assert!(stopped > 0.6 && stopped < 0.76, "{stopped}");
    // Coming back, the body waits until the head is back over it.
    game.tick(Headset {
        walked: [1.0, 0.0],
        ..RESTING
    });
    assert!((game.body().x - stopped).abs() < 0.01);
    game.tick(Headset {
        walked: [0.2, 0.0],
        ..RESTING
    });
    assert!(
        (game.body().x - start.x - 0.2).abs() < 0.02,
        "{}",
        game.body()
    );
}

#[test]
fn the_stick_walks_the_room_along_unless_it_is_off() {
    let ahead = Headset {
        left: [0.0, 1.0],
        ..RESTING
    };
    let mut game = Game::sticks();
    let origin = game.origin();
    for _ in 0..30 {
        game.tick(ahead);
    }
    let moved = game.origin() - origin;
    assert!(moved.z < -0.5 && moved.x.abs() < 1e-3, "{moved}");
    assert!((game.body().z - moved.z).abs() < 1e-3);

    let still = VrSticksSpec {
        walk: false,
        ..default()
    };
    let mut game = Game::new(player(Some(still)), vec![]);
    let origin = game.origin();
    for _ in 0..30 {
        game.tick(ahead);
    }
    assert!(game.origin().distance(origin) < 1e-3);
}

#[test]
fn letting_the_stick_go_teleports_to_where_it_pointed() {
    let mut game = Game::sticks();
    let aiming = Headset {
        // They stand half a metre from where they began.
        walked: [0.5, 0.0],
        right: [0.0, 1.0],
        points: [0.0, 0.7, -0.7],
        hand: [0.5, 1.2, -0.3],
        ..RESTING
    };
    for _ in 0..5 {
        game.tick(aiming);
    }
    let before = game.stand();
    assert_eq!(before.jumps, 0);
    for _ in 0..3 {
        game.tick(Headset {
            right: [0.0; 2],
            ..aiming
        });
    }
    let after = game.stand();
    assert_eq!(after.jumps, 1);
    let body = game.body();
    assert!((body.x - 0.5).abs() < 0.05, "{body}");
    // Eight metres from the hand, and a bit for starting a metre up.
    assert!(body.z < -8.0 && body.z > -10.5, "{body}");
    assert!((body.y - Vec3::from(before.body).y).abs() < 0.02);
    // The head is over the body, with the room round it.
    assert!((after.origin[0] + 0.5 - body.x).abs() < 1e-3);
    assert!((after.origin[2] - body.z).abs() < 1e-3);
}

#[test]
fn a_teleport_into_a_wall_or_a_low_gap_goes_nowhere() {
    let roof = block("roof", [0.0, 1.6, -8.0], [20.0, 0.2, 10.0]);
    let mut game = Game::new(player(Some(VrSticksSpec::default())), vec![roof]);
    for points in [[0.0, -0.1, -1.0], [0.0, 0.3, -1.0]] {
        for right in [[0.0, 1.0], [0.0, 1.0], [0.0, 0.0], [0.0, 0.0]] {
            game.tick(Headset {
                right,
                points,
                ..RESTING
            });
        }
    }
    assert_eq!(game.stand().jumps, 0);
    assert!(game.body().z.abs() < 0.01);
}

#[test]
fn ducking_shortens_the_body_and_a_stick_crouch_lowers_the_view() {
    let mut game = Game::sticks();
    let height = || controller::spec_of("player").unwrap().height;
    assert!((height() - 1.8).abs() < 0.04, "{}", height());
    for _ in 0..30 {
        game.tick(Headset {
            height: 1.0,
            ..RESTING
        });
    }
    assert!((height() - 1.12).abs() < 0.04, "{}", height());
    assert!(motor::read_number("player", "crouching") > 0.5);
    // Their floor stays where it is.
    assert!(game.origin().y.abs() < 0.02, "{}", game.origin());
    for _ in 0..30 {
        game.tick(RESTING);
    }
    assert!((height() - 1.8).abs() < 0.04, "{}", height());
    for _ in 0..40 {
        game.tick(Headset {
            crouch: true,
            ..RESTING
        });
    }
    assert!((height() - 1.0).abs() < 0.04, "{}", height());
    assert!((game.origin().y + 0.8).abs() < 0.04, "{}", game.origin());
}

#[test]
fn taking_the_headset_off_gives_the_body_its_own_height_back() {
    let mut game = Game::sticks();
    for _ in 0..30 {
        game.tick(Headset {
            height: 1.0,
            ..RESTING
        });
    }
    for _ in 0..30 {
        blockloom_core::sense::publish(Sensors::default());
        game.app.update();
    }
    assert!(!game.stand().on);
    assert!((controller::spec_of("player").unwrap().height - 1.8).abs() < 1e-3);
    game.tick(RESTING);
    assert_eq!(game.stand().epoch, 2);
}

#[test]
fn a_game_without_the_sticks_component_is_moved_by_nothing() {
    let mut game = Game::new(player(None), vec![]);
    let (body, stand) = (game.body(), game.stand());
    for right in [[0.0, 1.0], [0.0, 0.0], [1.0, 0.0], [0.0, 0.0]] {
        for _ in 0..20 {
            game.tick(Headset {
                left: [0.7, 0.7],
                right,
                crouch: true,
                ..RESTING
            });
        }
    }
    assert!(game.body().distance(body) < 1e-3, "{}", game.body());
    assert!(game.origin().distance(Vec3::from(stand.origin)) < 1e-3);
    assert_eq!(game.stand().jumps, 0);
    assert!(motor::read_number("player", "crouching") < 0.5);
}

// The movement below is all blocks on the player, the way a game makes it.

fn n(value: f64) -> Value {
    Value::number(value)
}

fn word(text: &str) -> Value {
    Value::text(text)
}

fn var(name: &str) -> Value {
    Value::Var { name: name.into() }
}

fn op(op: Op, args: Vec<Value>) -> Value {
    Value::op(op, args)
}

fn ext(name: &str, args: Vec<Value>) -> Value {
    Value::op(Op::Ext(name.into()), args)
}

/// A reporter declared as a verb.
fn ask(verb: &str, args: &[&str]) -> Value {
    let args = std::iter::once(verb).chain(args.iter().copied());
    ext(blockloom_core::verbs::OPERATOR, args.map(word).collect())
}

fn at(axis: &str) -> Value {
    ask("vr_position", &[axis, "right hand"])
}

fn minus(a: Value, b: Value) -> Value {
    op(Op::Sub, vec![a, b])
}

fn set(name: &str, value: Value) -> InstructionKind {
    InstructionKind::SetVariable {
        name: name.into(),
        value,
    }
}

fn body(kinds: Vec<InstructionKind>) -> blockloom_core::blocks::Body {
    kinds.into_iter().map(Instruction::new).collect()
}

fn when(condition: Value, then: Vec<InstructionKind>) -> InstructionKind {
    InstructionKind::If {
        condition,
        body: body(then),
    }
}

fn shift([x, y, z]: [Value; 3]) -> InstructionKind {
    InstructionKind::ControllerMove {
        mode: controller::MoveMode::Move,
        x,
        y,
        z,
    }
}

fn motor_on(on: f64) -> InstructionKind {
    InstructionKind::SetMotor {
        property: motor::MotorProperty::Enabled,
        value: n(on),
    }
}

fn motor_act(action: motor::MotorAction, [x, y, z]: [Value; 3]) -> InstructionKind {
    InstructionKind::MotorAct { action, x, y, z }
}

/// Leaves the way the hand was pulling.
fn fling() -> InstructionKind {
    motor_act(
        motor::MotorAction::Push,
        ["x", "y", "z"].map(|axis| minus(n(0.0), ask("vr_velocity", &[axis, "right hand"]))),
    )
}

fn every_tick(mut actor: Actor, kinds: Vec<InstructionKind>) -> Actor {
    for name in ["touching", "x", "y", "z", "push x", "push y", "push z"] {
        actor
            .graph
            .variables
            .push(blockloom_core::blocks::VariableDef {
                name: name.into(),
                value: blockloom_core::value::Evaluated::Number(0.0),
            });
    }
    actor.graph.strands = vec![Arc::new(Strand::with_instructions(
        0,
        0,
        vec![
            Instruction::new(InstructionKind::WhenStarted),
            Instruction::new(InstructionKind::Forever { body: body(kinds) }),
        ],
    ))];
    actor
}

/// Holding on to anything solid with the grip pulls the player by the hand.
fn climber() -> Actor {
    let near = InstructionKind::OverlapBall {
        triggers: Default::default(),
        radius: n(0.1),
        x: at("x"),
        y: at("y"),
        z: at("z"),
    };
    let squeezed = || {
        op(
            Op::Gt,
            vec![ask("vr_squeeze", &["right hand", "grip"]), n(0.7)],
        )
    };
    let touching = |value: f64| op(Op::Eq, vec![var("touching"), n(value)]);
    let found = op(
        Op::Gt,
        vec![ext("QueryNumber", vec![n(1.0), word("count")]), n(0.0)],
    );
    let steps = vec![
        when(
            op(Op::And, vec![squeezed(), touching(0.0)]),
            vec![
                near,
                when(
                    found,
                    vec![
                        set("touching", n(1.0)),
                        set("x", at("x")),
                        set("y", at("y")),
                        set("z", at("z")),
                        motor_on(0.0),
                    ],
                ),
            ],
        ),
        when(
            op(Op::And, vec![op(Op::Not, vec![squeezed()]), touching(1.0)]),
            vec![set("touching", n(0.0)), motor_on(1.0), fling()],
        ),
        when(
            touching(1.0),
            vec![shift(
                ["x", "y", "z"].map(|axis| minus(var(axis), at(axis))),
            )],
        ),
    ];
    every_tick(player(None), steps)
}

#[test]
fn a_game_can_climb_with_blocks_alone() {
    // A cliff just ahead of them, 4 m tall.
    let cliff = block("cliff", [0.0, 2.0, -1.0], [4.0, 4.0, 1.0]);
    let mut game = Game::new(climber(), vec![cliff]);
    let start = game.origin();
    let hold = |y: f32, grip: f32| Headset {
        hand: [0.0, y, -0.48],
        grip,
        ..RESTING
    };
    // Reach up, close the grip and pull down half a metre in half a second.
    game.tick(hold(1.7, 0.0));
    game.tick(hold(1.7, 1.0));
    for step in 1..=30 {
        game.tick(hold(1.7 - 0.5 * step as f32 / 30.0, 1.0));
    }
    let up = game.origin().y - start.y;
    assert!((up - 0.5).abs() < 0.03, "{up}");
    // Hanging still for a second neither slips nor shakes, however late the
    // headset draws.
    let hung = game.origin();
    for _ in 0..60 {
        game.tick(hold(1.2, 1.0));
        assert!(game.origin().distance(hung) < 0.02, "{}", game.origin());
    }
    // Let go mid-pull and they fly on up, then fall back to the ground.
    for step in 1..=10 {
        game.tick(hold(1.2 - 0.05 * step as f32, 1.0));
    }
    let left = game.origin().y;
    let mut top = left;
    for _ in 0..240 {
        game.tick(hold(0.7, 0.0));
        top = top.max(game.origin().y);
    }
    assert!(top > left + 0.1, "{top} from {left}");
    assert!(
        (game.origin().y - start.y).abs() < 0.02,
        "{}",
        game.origin()
    );
}

/// The hand is solid: pushing it into something pushes the player away, and
/// taking it off fast launches them.
fn gorilla() -> Actor {
    let sweep = InstructionKind::CastBall {
        triggers: Default::default(),
        radius: n(0.05),
        from_x: var("x"),
        from_y: var("y"),
        from_z: var("z"),
        to_x: at("x"),
        to_y: at("y"),
        to_z: at("z"),
    };
    let hit = |field: &str| ext("QueryNumber", vec![n(1.0), word(field)]);
    // Where the hand got to on its way: last plus the way times the fraction,
    // a hair off what it hit so it can leave again.
    let reach = |axis: &str| {
        let way = op(Op::Mul, vec![minus(at(axis), var(axis)), hit("fraction")]);
        let off = op(Op::Mul, vec![hit(&format!("normal {axis}")), n(0.005)]);
        op(Op::Add, vec![var(axis), op(Op::Add, vec![way, off])])
    };
    let speed = |axis: &str| minus(n(0.0), ask("vr_velocity", &[axis, "right hand"]));
    // The hand is already on its way up by the time it is off, so what counts
    // is how it pushed while it touched.
    let launch = motor_act(
        motor::MotorAction::Push,
        ["push x", "push y", "push z"].map(var),
    );
    let steps = vec![
        sweep,
        InstructionKind::IfElse {
            condition: op(Op::Gt, vec![hit("count"), n(0.0)]),
            then_body: body(vec![
                set("touching", n(1.0)),
                motor_on(0.0),
                set("x", reach("x")),
                set("y", reach("y")),
                set("z", reach("z")),
                set("push x", speed("x")),
                set("push y", speed("y")),
                set("push z", speed("z")),
                shift(["x", "y", "z"].map(|axis| minus(var(axis), at(axis)))),
            ]),
            else_body: body(vec![
                when(
                    op(Op::Eq, vec![var("touching"), n(1.0)]),
                    vec![set("touching", n(0.0)), motor_on(1.0), launch],
                ),
                set("x", at("x")),
                set("y", at("y")),
                set("z", at("z")),
            ]),
        },
    ];
    every_tick(player(None), steps)
}

#[test]
fn a_game_can_move_by_pushing_off_with_solid_hands() {
    let mut game = Game::new(gorilla(), vec![]);
    let start = game.origin();
    let hand = |y: f32, z: f32| Headset {
        hand: [0.3, y, z],
        ..RESTING
    };
    // Down to the floor beside them, then push down and back.
    for step in 0..=20 {
        game.tick(hand(1.0 - 0.94 * step as f32 / 20.0, -0.4));
    }
    assert!(game.origin().distance(start) < 0.03, "{}", game.origin());
    let mut top = 0f32;
    for step in 1..=12 {
        game.tick(hand(0.06 - 0.03 * step as f32, -0.4 + 0.04 * step as f32));
        top = top.max(game.origin().y);
    }
    // The floor held the hand up, so they went up and forward.
    assert!(top > 0.25, "{top}");
    let pushed = game.origin();
    assert!(pushed.z < start.z - 0.3, "{pushed}");
    for step in 1..=60 {
        game.tick(hand((-0.3 + 0.1 * step as f32).min(1.0), 0.0));
        top = top.max(game.origin().y);
    }
    for _ in 0..120 {
        game.tick(hand(1.0, 0.0));
    }
    // And flew on, and landed further on.
    assert!(top > pushed.y + 0.02, "{top} from {pushed}");
    assert!(game.origin().z < pushed.z - 0.1, "{}", game.origin());
    assert!(
        (game.origin().y - start.y).abs() < 0.02,
        "{}",
        game.origin()
    );
}

#[test]
fn a_game_can_read_the_joystick_itself() {
    let axis = |name: &str| ext("GamepadAxis", vec![word(name)]);
    let walk = motor_act(
        motor::MotorAction::Intent,
        [
            axis("LeftStickX"),
            n(0.0),
            minus(n(0.0), axis("LeftStickY")),
        ],
    );
    let mut game = Game::new(every_tick(player(None), vec![walk]), vec![]);
    let start = game.origin();
    for _ in 0..60 {
        game.tick(Headset {
            left: [0.0, 1.0],
            ..RESTING
        });
    }
    let moved = game.origin() - start;
    assert!(moved.z < -1.5, "{moved}");
}

#[test]
fn a_game_can_aim_and_make_a_teleport_itself() {
    let mut game = Game::new(player(None), vec![]);
    let aiming = Headset {
        points: [0.0, 0.7, -0.7],
        ..RESTING
    };
    let ask = |game: &mut Game, verb: &str, args: Vec<serde_json::Value>| {
        let mut effects = game.app.world_mut().resource_mut::<PendingEffects>();
        effects.0.push(Effect::Verb {
            actor: "player".into(),
            verb: verb.into(),
            args,
        });
    };
    ask(
        &mut game,
        "vr_aim_teleport",
        vec!["right hand".into(), 4.0.into()],
    );
    game.tick(aiming);
    game.tick(aiming);
    let landing = blockloom_core::vr_player::landing(0).unwrap();
    assert!(landing[2] < -4.0 && landing[2] > -6.5, "{landing:?}");
    ask(&mut game, "vr_stop_aiming", vec![]);
    game.tick(aiming);
    assert_eq!(blockloom_core::vr_player::landing(0), None);
    ask(&mut game, "vr_teleport", vec![]);
    game.tick(aiming);
    assert_eq!(game.stand().jumps, 0);
    ask(
        &mut game,
        "vr_aim_teleport",
        vec!["right hand".into(), 4.0.into()],
    );
    ask(&mut game, "vr_teleport", vec![]);
    game.tick(aiming);
    assert_eq!(game.stand().jumps, 1);
    assert!((game.body().z - landing[2]).abs() < 0.05);
}

#[test]
fn a_player_can_be_a_physics_body_instead() {
    let mut actor = player(None);
    actor.components.remove("CharacterMotor");
    actor.components.remove("CharacterController");
    actor.components.set_physics(Physics {
        body: BodyKind::Dynamic,
        lock_rotation: true,
        ..default()
    });
    let mut game = Game::new(actor, vec![]);
    let start = game.origin();
    assert!(game.stand().on && start.y.abs() < 0.03, "{start}");
    for step in 1..=50 {
        game.tick(Headset {
            walked: [step as f32 * 0.02, 0.0],
            ..RESTING
        });
    }
    assert!((game.body().x - 1.0).abs() < 0.05, "{}", game.body());
    assert!(game.origin().distance(start) < 0.05, "{}", game.origin());
}

#[test]
fn a_held_actor_goes_along_on_a_teleport_without_being_thrown() {
    use blockloom_core::grab::{GrabbableSpec, held};
    let mut toy = block("toy", [0.0, 1.2, -0.3], [0.1, 0.1, 0.1]);
    toy.components.set_physics(Physics {
        body: BodyKind::Dynamic,
        gravity_scale: 0.0,
        ..default()
    });
    toy.components.insert(ActorComponent::Grabbable {
        grabbable: GrabbableSpec::default(),
    });
    let mut game = Game::new(player(None), vec![toy]);
    let holding = Headset {
        grip: 1.0,
        ..RESTING
    };
    for _ in 0..3 {
        game.tick(holding);
    }
    assert_eq!(held((0, blockloom_core::grab::Hand::Right)), "toy");
    game.app
        .world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(Effect::GoTo {
            actor: "player".into(),
            position: [6.0, 1.0, -9.0],
        });
    for _ in 0..4 {
        game.tick(holding);
    }
    let toy = game.place("toy");
    let wanted = game.origin() + Vec3::from(RESTING.hand);
    assert!(toy.distance(wanted) < 0.05, "{toy} not {wanted}");
    game.tick(RESTING);
    game.tick(RESTING);
    assert!(game.place("toy").distance(toy) < 0.05);
}

#[test]
fn a_player_with_smooth_turning_keeps_their_settings_from_the_menu() {
    blockloom_core::vr_player::reset();
    let game = Game::sticks();
    blockloom_core::vr_player::choose(0, "smooth turning", 1.0);
    let engine = game.app.world().non_send::<Engine>();
    let (_, play) = crate::vr_player::player_of(engine, 0).unwrap();
    assert_eq!(play.sticks.unwrap().turn, TurnMode::Smooth);
    blockloom_core::vr_player::reset();
}

#[test]
fn held_physics_props_pass_through_their_owner_but_stop_at_walls() {
    let mut actor = player(None);
    actor.components.remove("CharacterMotor");
    actor.components.remove("CharacterController");
    actor.components.set_physics(Physics {
        body: BodyKind::Dynamic,
        lock_rotation: true,
        ..default()
    });
    let mut toy = block("toy", [0.0, 1.2, -0.6], [0.2; 3]);
    toy.components.set_physics(Physics {
        body: BodyKind::Dynamic,
        gravity_scale: 0.0,
        ..default()
    });
    toy.components.insert(ActorComponent::Grabbable {
        grabbable: default(),
    });
    let wall = block("wall", [0.0, 1.0, 0.9], [2.0, 2.0, 0.2]);
    let mut game = Game::new(actor, vec![toy, wall]);
    let start = game.body();
    for i in 0..=80 {
        game.tick(Headset {
            hand: [0.0, 1.2, -0.6 + i as f32 * 0.02],
            grip: 1.0,
            ..RESTING
        });
    }
    let z = game.place("toy").z;
    assert!((0.65..0.75).contains(&z), "{z}");
    assert!(game.body().distance(start) < 0.03, "{}", game.body());
}
