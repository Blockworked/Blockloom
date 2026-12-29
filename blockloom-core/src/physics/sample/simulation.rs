//! Three paths over a decorative simulation. Only the pads decide where a player can go.

use super::super::genres::{actor_at, body, global, num, op, strand, var};
use crate::blocks::{InstructionKind as K, Strand, VariableDef};
use crate::components::ActorComponent;
use crate::project::{Actor, Project};
use crate::scene::{Mode, Visual};
use crate::simulation::{Graph, Preset};
use crate::sprite2d::SpriteSpec;
use crate::ui::{UiAnchor, UiProp};
use crate::value::{Evaluated, Op, Value};

struct Board {
    rows: [&'static str; 3],
    color: &'static str,
    noun: &'static str,
    route: &'static str,
}

fn board(preset: Preset) -> Board {
    match preset {
        Preset::Fireflies => Board {
            rows: ["ooo", "o@o", "ooo"],
            color: "#FFCD58",
            noun: "light",
            route: "wdssaaww",
        },
        Preset::Ink => Board {
            rows: [" @oo", "oooo", "ooo "],
            color: "#FF89B4",
            noun: "drop",
            route: "ddsaaasdd",
        },
        Preset::Islands => Board {
            rows: ["ooooo", "o @ o", "ooooo"],
            color: "#FF874C",
            noun: "port",
            route: "waassddddwwa",
        },
    }
}

const STEP: i32 = 80;
const USED: &str = "#37465B";
const DIRECTIONS: [(char, &str, i32, i32); 4] = [
    ('w', "Up", 0, STEP),
    ('a', "Left", -STEP, 0),
    ('s', "Down", 0, -STEP),
    ('d', "Right", STEP, 0),
];

fn set(name: &str, value: Value) -> K {
    K::SetVariable {
        name: name.into(),
        value,
    }
}

fn is(name: &str, value: Value) -> Value {
    op(Op::Eq, vec![var(name), value])
}

fn tell(name: &str) -> K {
    K::Broadcast { name: name.into() }
}

fn hear(name: &str) -> K {
    K::WhenMessage { name: name.into() }
}

fn label(name: &str, anchor: UiAnchor, y: f64, text: Value) -> Vec<K> {
    vec![
        K::ShowLabel {
            element: Value::text(name),
            text,
            anchor,
            x: num(0.),
            y: num(y),
            width: num(296.),
            height: num(36.),
            parent: Value::text(""),
        },
        K::SetUiProp {
            prop: UiProp::Background,
            element: Value::text(name),
            value: Value::text("#0B172BEA"),
        },
        K::SetUiProp {
            prop: UiProp::TextColor,
            element: Value::text(name),
            value: Value::text("#FFFFFF"),
        },
        K::SetUiProp {
            prop: UiProp::TextSize,
            element: Value::text(name),
            value: num(15.),
        },
        K::SetUiProp {
            prop: UiProp::Padding,
            element: Value::text(name),
            value: num(8.),
        },
    ]
}

fn status(text: Value) -> K {
    K::SetUiProp {
        prop: UiProp::Text,
        element: Value::text("goal"),
        value: text,
    }
}

fn outline(actor: &mut Actor, width: f32) {
    actor.components.insert(ActorComponent::Sprite {
        sprite: SpriteSpec {
            outline_color: "#0B172B".into(),
            outline_width: width,
            ..Default::default()
        },
    });
}

fn pad(board: &Board, x: i32, y: i32, start: bool) -> Actor {
    let initial = if start { USED } else { board.color };
    let mut actor = actor_at(
        board.noun,
        Visual::Circle {
            color: initial.into(),
            radius: 17.,
        },
        [x as f32, y as f32, 1.],
    );
    outline(&mut actor, 3.);
    let seen = if start { 1. } else { 0. };
    actor.variables.push(VariableDef {
        name: "seen".into(),
        value: Evaluated::Number(seen),
    });
    actor.push_strand(strand(
        0,
        vec![
            hear("reset"),
            set("seen", num(seen)),
            K::SetColor {
                color: Value::text(initial),
            },
        ],
    ));
    let here = op(
        Op::And,
        vec![is("next x", num(x.into())), is("next y", num(y.into()))],
    );
    actor.push_strand(strand(
        300,
        vec![
            hear("check pad"),
            K::If {
                condition: op(Op::And, vec![is("trail", Value::text("checking")), here]),
                body: body(vec![K::IfElse {
                    condition: is("seen", num(1.)),
                    then_body: body(vec![
                        set("trail", Value::text("lost")),
                        K::SetColor {
                            color: Value::text("#FF515A"),
                        },
                        status(Value::text("Already visited. R to retry.")),
                    ]),
                    else_body: body(vec![
                        set("seen", num(1.)),
                        K::SetColor {
                            color: Value::text(USED),
                        },
                        K::ChangeVariable {
                            name: "visits".into(),
                            value: num(1.),
                        },
                        set("trail", Value::text("moving")),
                    ]),
                }]),
            },
        ],
    ));
    actor
}

fn player(board: &Board, x: i32, y: i32, count: usize) -> Actor {
    let mut actor = actor_at(
        "Player",
        Visual::Rect {
            color: "#FFFFFF".into(),
            size: [15.; 2],
        },
        [x as f32, y as f32, 2.],
    );
    actor.components.placement_mut().rotation[2] = 45.;
    outline(&mut actor, 3.);
    let goal = || {
        op(
            Op::Join,
            vec![
                Value::text(format!("Visit every {} once.  ", board.noun)),
                var("visits"),
                Value::text(format!("/{count}")),
            ],
        )
    };
    let go = || K::GoTo {
        x: var("pad x"),
        y: var("pad y"),
        z: num(2.),
    };
    let mut intro = vec![K::WhenStarted];
    intro.extend(label("goal", UiAnchor::Top, 14., goal()));
    intro.extend(label(
        "keys",
        UiAnchor::Bottom,
        -14.,
        Value::text("Arrows or WASD. R to reset."),
    ));
    actor.push_strand(strand(0, intro));
    actor.push_strand(strand(
        520,
        vec![K::WhenKeyPressed { key: "r".into() }, tell("reset")],
    ));
    actor.push_strand(strand(
        800,
        vec![
            K::WhenActionPressed {
                action: "Jump".into(),
            },
            tell("reset"),
        ],
    ));
    actor.push_strand(strand(
        1080,
        vec![
            hear("reset"),
            set("trail", Value::text("ready")),
            set("pad x", num(x.into())),
            set("pad y", num(y.into())),
            set("visits", num(1.)),
            go(),
            status(goal()),
        ],
    ));
    for (i, (_, name, dx, dy)) in DIRECTIONS.into_iter().enumerate() {
        let column = i as i32 * 420;
        let mut keys = strand(
            column,
            vec![
                K::WhenActionPressed {
                    action: name.into(),
                },
                tell(name),
            ],
        );
        keys.y = 600;
        actor.push_strand(keys);
        let mut step = strand(
            column,
            vec![
                hear(name),
                K::If {
                    condition: is("trail", Value::text("ready")),
                    body: body(vec![
                        set("trail", Value::text("checking")),
                        set("next x", op(Op::Add, vec![var("pad x"), num(dx.into())])),
                        set("next y", op(Op::Add, vec![var("pad y"), num(dy.into())])),
                        tell("check pad"),
                    ]),
                },
            ],
        );
        step.y = 730;
        actor.push_strand(step);
    }
    // Finish on the next tick, after every pad has heard the request.
    actor.push_strand(strand(1600, vec![hear("check pad"), tell("finish hop")]));
    actor.push_strand(strand(
        1920,
        vec![
            hear("finish hop"),
            K::If {
                condition: is("trail", Value::text("checking")),
                body: body(vec![set("trail", Value::text("ready"))]),
            },
            K::If {
                condition: is("trail", Value::text("moving")),
                body: body(vec![
                    set("pad x", var("next x")),
                    set("pad y", var("next y")),
                    go(),
                    K::IfElse {
                        condition: is("visits", num(count as f64)),
                        then_body: body(vec![
                            set("trail", Value::text("won")),
                            status(Value::text("Trail complete! R to replay.")),
                        ]),
                        else_body: body(vec![set("trail", Value::text("ready")), status(goal())]),
                    },
                ]),
            },
        ],
    ));
    actor.push_strand(playtest(board.route));
    actor
}

fn playtest(route: &str) -> Strand {
    let mut moves = vec![K::WhenTestRuns {
        name: "Complete the trail".into(),
    }];
    for key in route.chars() {
        let (_, name, ..) = DIRECTIONS.iter().find(|d| d.0 == key).unwrap();
        moves.push(tell(name));
        moves.push(K::Wait {
            duration: num(0.15),
        });
    }
    moves.push(K::Verb {
        verb: "expect".into(),
        args: vec![
            is("trail", Value::text("won")),
            Value::text("The trail was incomplete"),
        ],
    });
    moves.push(K::Verb {
        verb: "pass_test".into(),
        args: vec![],
    });
    strand(2600, moves)
}

pub(super) fn build(name: &str, mode: Mode, preset: Preset) -> Result<Project, String> {
    if mode.is_3d() {
        return Err("This puzzle uses sprites: create a 2D project".into());
    }
    let board = board(preset);
    let mut project = Project::starter(name, mode);
    project.simulation = Some(Graph::preset(preset));
    project.world.gravity = [0.; 3];
    project.world.background = "#101F34".into();
    project.world.camera2d.zoom_height = 400.;
    project.actors.clear();
    let mut positions = Vec::new();
    let mut start = None;
    for (row, line) in board.rows.iter().enumerate() {
        for (col, c) in line.chars().enumerate() {
            if c == ' ' {
                continue;
            }
            let x = (2 * col as i32 + 1 - line.len() as i32) * STEP / 2;
            let y = (1 - row as i32) * STEP;
            if c == '@' {
                start = Some((x, y));
            }
            positions.push((x, y));
        }
    }
    let start = start.expect("each board has a starting pad");
    project.globals.push(VariableDef {
        name: "trail".into(),
        value: Evaluated::Text("ready".into()),
    });
    global(&mut project, "visits", 1.);
    for (axis, v) in [
        ("pad x", start.0),
        ("pad y", start.1),
        ("next x", 0),
        ("next y", 0),
    ] {
        global(&mut project, axis, v.into());
    }
    project.add_actor(player(&board, start.0, start.1, positions.len()));
    for &(x, y) in &positions {
        project.add_actor(pad(&board, x, y, (x, y) == start));
        for (dx, dy) in [(STEP, 0), (0, STEP)] {
            if positions.contains(&(x + dx, y + dy)) {
                let size = [dx.max(3) as f32, dy.max(3) as f32];
                let at = [(x + dx / 2) as f32, (y + dy / 2) as f32, 0.];
                let mut path = actor_at(
                    "Path",
                    Visual::Rect {
                        color: "#A6B8CD".into(),
                        size,
                    },
                    at,
                );
                outline(&mut path, 1.);
                project.add_actor(path);
            }
        }
    }
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::LiveInput;
    use crate::pack::GamePack;
    use crate::vm::{Effect, Event, Vm};

    fn play(project: &Project, preset: Preset, arrows: bool) {
        let mut vm = Vm::new();
        vm.load(project);
        vm.fire(Event::Started);
        let mut tick = 0;
        let mut press = |key: &str| {
            let mut input = LiveInput::default();
            input.keys.insert(key.to_string());
            vm.fire(Event::Key(key.to_string()));
            for action in &project.settings.input.actions {
                if input.action_held(action) {
                    vm.fire(Event::Action(action.name.to_lowercase()));
                }
            }
            for _ in 0..5 {
                tick += 1;
                let mut effects = Vec::new();
                vm.tick(tick as f64 / 60., &mut effects);
                assert!(
                    !effects
                        .iter()
                        .any(|effect| matches!(effect, Effect::Error { .. })),
                    "{effects:?}"
                );
            }
            let vars = vm.variables().globals;
            (
                vars["trail"].as_text(),
                vars["visits"].as_number().unwrap() as usize,
            )
        };
        // Every board allows a first step down and a return to the starting pad.
        assert_eq!(press("s"), ("ready".into(), 2));
        assert_eq!(press("w"), ("lost".into(), 2));
        assert_eq!(press("r"), ("ready".into(), 1));

        let route = board(preset).route;
        for (i, key) in route.chars().enumerate() {
            let key = if arrows {
                let (_, name, ..) = DIRECTIONS.iter().find(|d| d.0 == key).unwrap();
                format!("{} arrow", name.to_lowercase())
            } else {
                key.to_string()
            };
            let state = if i + 1 == route.len() { "won" } else { "ready" };
            assert_eq!(press(&key), (state.into(), i + 2), "{preset:?} step {i}");
        }
        assert_eq!(press("space"), ("ready".into(), 1));
    }

    #[test]
    fn simulation_puzzles_play_the_same_with_or_without_the_backdrop() {
        crate::init();
        for (key, preset) in [
            ("firefly-trail", Preset::Fireflies),
            ("ink-drift", Preset::Ink),
            ("island-hopper", Preset::Islands),
        ] {
            let project = super::super::build(key, key, Mode::TwoD).unwrap();
            let json = serde_json::to_string(&GamePack::new(project)).unwrap();
            let mut loaded = GamePack::from_json(&json, key).unwrap().project;
            assert_eq!(loaded.simulation, Some(Graph::preset(preset)));
            play(&loaded, preset, true);
            loaded.simulation.as_mut().unwrap().gpu = false;
            play(&loaded, preset, false);
            loaded.simulation = None;
            play(&loaded, preset, true);
        }
    }
}
