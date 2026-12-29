//! The rail waits for the probe's return stroke before retracting the ribbon.
use super::*;
use blockloom_core::{
    animation::TweenEasing,
    blocks::{Body, VariableDef},
    ui::{UiAnchor, UiProp},
    value::Evaluated,
};

fn body(steps: Vec<K>) -> Body {
    steps.into_iter().map(Instruction::new).collect()
}

fn glide(to: [f32; 3], seconds: f32) -> K {
    let [x, y, z] = to.map(n);
    K::Glide {
        seconds: n(seconds),
        x,
        y,
        z,
        easing: TweenEasing::EaseInOut,
    }
}

fn set(name: &str, value: bool) -> K {
    K::SetVariable {
        name: name.into(),
        value: Value::op(if value { Op::True } else { Op::False }, vec![]),
    }
}

fn flag(name: &str) -> Value {
    Value::Var { name: name.into() }
}

fn until(condition: Value) -> K {
    K::WaitUntil { condition }
}

fn not(condition: Value) -> Value {
    Value::op(Op::Not, vec![condition])
}

fn send(name: &str) -> K {
    K::Broadcast { name: name.into() }
}

fn receive(name: &str) -> K {
    K::WhenMessage { name: name.into() }
}

fn caption(phase: &str) -> Value {
    Value::text(format!(
        "{phase}      F Feed   B Return   P Press   W Withdraw   R Home"
    ))
}

fn status(phase: &str) -> K {
    K::SetUiProp {
        prop: UiProp::Text,
        element: Value::text("Controls"),
        value: caption(phase),
    }
}

fn labels(actor: &mut Actor) {
    for (name, anchor, y, text) in [
        ("Controls", UiAnchor::Top, 19., caption("Ready")),
        (
            "Views",
            UiAnchor::Bottom,
            -19.,
            Value::text("1 Both   2 A front   3 A back   4 B front   5 B back   6 Profile"),
        ),
    ] {
        script(
            actor,
            vec![
                K::WhenStarted,
                K::ShowLabel {
                    element: Value::text(name),
                    text,
                    anchor,
                    x: n(0.),
                    y: n(y),
                    width: n(650.),
                    height: n(40.),
                    parent: Value::text(""),
                },
                K::SetUiProp {
                    prop: UiProp::Background,
                    element: Value::text(name),
                    value: Value::text("#0A1121DF"),
                },
                K::SetUiProp {
                    prop: UiProp::Padding,
                    element: Value::text(name),
                    value: n(12.),
                },
            ],
        );
    }
}

pub(super) fn probe(actor: &mut Actor, home: [f32; 3], press: [f32; 3]) {
    script(
        actor,
        vec![receive("Advance"), glide(press, 2.), send("Held")],
    );
    script(
        actor,
        vec![receive("Release"), glide(home, 2.), send("Clear")],
    );
}

pub(super) fn rail(actor: &mut Actor) {
    labels(actor);
    for name in ["Feed", "Press", "Engaged"] {
        actor.graph.variables.push(VariableDef {
            name: name.into(),
            value: Evaluated::Bool(false),
        });
    }
    script(actor, vec![key("f"), set("Feed", true)]);
    script(actor, vec![key("p"), set("Press", true)]);
    script(actor, vec![key("w"), set("Press", false)]);
    for button in ["b", "r"] {
        script(
            actor,
            vec![key(button), set("Press", false), set("Feed", false)],
        );
    }
    script(actor, vec![receive("Held"), set("Engaged", true)]);
    script(actor, vec![receive("Clear"), set("Engaged", false)]);
    let start = actor.placement().position;
    let mut end = start;
    end[0] += TRAVEL;
    let hold = Value::op(Op::And, vec![flag("Feed"), flag("Press")]);
    let contact = K::If {
        condition: hold.clone(),
        body: body(vec![
            status("Pressing"),
            send("Advance"),
            until(flag("Engaged")),
            status("Holding"),
            until(not(hold)),
            status("Releasing"),
            send("Release"),
            until(not(flag("Engaged"))),
        ]),
    };
    let pause = K::While {
        condition: flag("Feed"),
        body: body(vec![
            status("Across"),
            until(Value::op(Op::Or, vec![flag("Press"), not(flag("Feed"))])),
            contact,
        ]),
    };
    let motion = body(vec![
        until(flag("Feed")),
        status("Feeding"),
        glide(end, 3.),
        pause,
        status("Returning"),
        glide(start, 3.),
        status("Ready"),
    ]);
    script(actor, vec![K::WhenStarted, K::Forever { body: motion }]);
}

// Only the decorative clips read the motor position. Each stays on its own guide.
pub(super) fn clip(actor: &mut Actor, dx: f32, exit: bool, moving: bool) {
    let rail = Value::op(
        Op::from_name("ActorPosition"),
        vec![Value::text("Rail"), Value::text("X")],
    );
    let d = Value::op(Op::Add, vec![rail, n(OFFSET + dx)]);
    let before = Value::op(Op::Lt, vec![d.clone(), n(0.)]);
    let (x, z) = if moving && exit {
        let centre = Value::op(
            Op::from_name("ActorPosition"),
            vec![Value::text(SWIVEL), Value::text("X")],
        );
        let angle = Value::op(
            Op::Mul,
            vec![
                Value::op(Op::Sub, vec![centre.clone(), n(EXIT)]),
                n(TURN / SLIDE),
            ],
        );
        let along = |axis: &str| {
            Value::op(
                Op::Mul,
                vec![
                    d.clone(),
                    Value::op(Op::Math, vec![Value::text(axis), angle.clone()]),
                ],
            )
        };
        (Value::op(Op::Add, vec![centre, along("Sin")]), along("Cos"))
    } else if exit {
        (n(EXIT), d)
    } else {
        (d, n(0.))
    };
    let y = n(actor.placement().position[1]);
    let follow = K::IfElse {
        condition: if exit { not(before) } else { before },
        then_body: body(vec![K::GoTo { x, y, z }, K::SetVisible { visible: true }]),
        else_body: body(vec![K::SetVisible { visible: false }]),
    };
    actor.components.set_visible(!exit);
    script(
        actor,
        vec![
            K::WhenStarted,
            K::Forever {
                body: body(vec![follow]),
            },
        ],
    );
}
