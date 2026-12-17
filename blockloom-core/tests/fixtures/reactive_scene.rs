//! The authored reactive project used by both the codegen and player tests.

use blockloom_core::blocks::{Body, Instruction, InstructionKind as K, Strand, VariableDef};
use blockloom_core::components::ActorComponent;
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::{BodyKind, Mode, Physics, Visual};
use blockloom_core::value::{Evaluated, Op, Value};

pub const STEP_SECONDS: f64 = 0.125;

fn number(value: f64) -> Value {
    Value::number(value)
}

fn op(name: &str, args: Vec<Value>) -> Value {
    Value::op(Op::from_name(name), args)
}

fn body(kinds: Vec<K>) -> Body {
    kinds.into_iter().map(Instruction::new).collect()
}

fn say(text: &str) -> K {
    say_value(Value::text(text))
}

fn say_value(text: Value) -> K {
    K::Say { text }
}

pub fn project() -> Project {
    let wait = |ticks: f64| K::Wait {
        duration: number(ticks * STEP_SECONDS),
    };
    let velocity = |x, y| K::SetVelocity {
        x: number(x),
        y: number(y),
        z: number(0.0),
    };
    let time = || op("Timer", vec![]);
    let beacon = |axis: &str| {
        op(
            "ActorPosition",
            vec![Value::text("Beacon"), Value::text(axis)],
        )
    };
    let neutral_time = || Value::Var {
        name: "neutral time".into(),
    };
    let fresh_goal = || op("Gt", vec![beacon("Y"), neutral_time()]);
    let project_strands = vec![
        (
            K::WhenStarted,
            vec![
                velocity(8.0, 0.0),
                K::WaitUntil {
                    condition: op("Gte", vec![beacon("X"), number(0.0)]),
                },
                velocity(0.0, 0.0),
                K::If {
                    condition: op(
                        "Gt",
                        vec![op("Sub", vec![time(), beacon("X")]), number(STEP_SECONDS)],
                    ),
                    body: body(vec![say("late cue"), K::StopAll]),
                },
                velocity(0.0, 8.0),
                wait(2.0),
                velocity(0.0, 0.0),
                K::SetVariable {
                    name: "neutral time".into(),
                    value: time(),
                },
                K::WaitUntil {
                    condition: op(
                        "Or",
                        vec![
                            fresh_goal(),
                            op(
                                "Gte",
                                vec![
                                    op("Sub", vec![time(), neutral_time()]),
                                    number(3.0 * STEP_SECONDS),
                                ],
                            ),
                        ],
                    ),
                },
                K::IfElse {
                    condition: fresh_goal(),
                    then_body: body(vec![
                        say("reacquired"),
                        velocity(8.0, 0.0),
                        K::WaitUntil {
                            condition: op(
                                "Gte",
                                vec![op("MyPosition", vec![Value::text("X")]), number(4.0)],
                            ),
                        },
                        velocity(0.0, 0.0),
                        say("arrived"),
                    ]),
                    else_body: body(vec![say("goal expired"), K::StopAll]),
                },
            ],
        ),
        (
            K::WhenUiClicked {
                element: "pause".into(),
            },
            vec![K::PauseGame, wait(2.0), say_value(time()), K::ResumeGame],
        ),
        (
            K::WhenUiClicked {
                element: "cancel".into(),
            },
            vec![velocity(0.0, 0.0), say("canceled"), K::StopAll],
        ),
    ];
    let mut project = Project::starter("Reactive lifecycle", Mode::TwoD);
    project.world.fixed_rate = (1.0 / STEP_SECONDS) as f32;
    project.globals = vec![VariableDef {
        name: "neutral time".into(),
        value: Evaluated::Number(0.0),
    }];
    let rect = || Visual::Rect {
        color: "#FFFFFF".into(),
        size: [1.0, 1.0],
    };
    let mut player = Actor::new("Player", rect());
    player.id = "a1".into();
    player.components.insert(ActorComponent::Body {
        physics: Physics {
            body: BodyKind::Dynamic,
            gravity_scale: 0.0,
            ..Default::default()
        },
    });
    player.graph.strands = project_strands
        .into_iter()
        .map(|(header, body)| {
            Strand::with_instructions(
                0,
                0,
                std::iter::once(header)
                    .chain(body)
                    .map(Instruction::new)
                    .collect::<Vec<_>>(),
            )
        })
        .map(std::sync::Arc::new)
        .collect();
    let mut watcher = Actor::new("Watcher", rect());
    watcher.id = "watcher".into();
    watcher.graph.push_strand(Strand::with_instructions(
        0,
        0,
        body(vec![
            K::WhenClicked,
            say("watching"),
            wait(3.0),
            say("watcher tick"),
        ]),
    ));
    let mut beacon_actor = Actor::new("Beacon", rect());
    beacon_actor.id = "beacon".into();
    project.actors = vec![player, watcher, beacon_actor];
    project
}
