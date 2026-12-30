//! Block animation for decorations on an eight-second shuttle at 60 Hz.
use super::script;
use blockloom_core::{
    blocks::{Body, Instruction, InstructionKind as K, VariableDef},
    project::Actor,
    scene::{Axis, Mode},
    value::{Evaluated, Op, Value},
};

pub(super) fn body(steps: Vec<K>) -> Body {
    steps.into_iter().map(Instruction::new).collect()
}

pub(super) fn n(x: f64) -> Value {
    Value::number(x)
}

pub(super) fn var(name: &str) -> Value {
    Value::Var { name: name.into() }
}

pub(super) fn op(operator: Op, a: Value, b: Value) -> Value {
    Value::op(operator, vec![a, b])
}

pub(super) fn set(name: &str, value: Value) -> K {
    K::SetVariable {
        name: name.into(),
        value,
    }
}

pub(super) fn local(actor: &mut Actor, name: &str, value: f64) {
    actor.graph.variables.push(VariableDef {
        name: name.into(),
        value: Evaluated::Number(value),
    });
}

// A Forever strand runs once per fixed step. Count integers so long sessions stay in phase.
pub(super) fn cycle(actor: &mut Actor, mut steps: Vec<K>) {
    local(actor, "Beat", 0.);
    steps.insert(
        0,
        set(
            "Beat",
            op(Op::Mod, op(Op::Add, var("Beat"), n(1.)), n(480.)),
        ),
    );
    script(
        actor,
        vec![K::WhenStarted, K::Forever { body: body(steps) }],
    );
}

// Only decorations follow this block strand. The Room owns the aperture.
pub(super) fn marker(name: &str, [x, y, z]: [f32; 3], velocity: f32, degrees: f32) -> Actor {
    let mut gate = Actor::blank(name, Mode::ThreeD);
    gate.components.remove("Look");
    gate.components.placement_mut().position = [x, y, z];
    local(&mut gate, "Stroke", 0.);
    // Fold each four-second leg onto [-2, 2], then round its turning point.
    let seconds = op(Op::Div, var("Beat"), n(60.));
    let shifted = op(Op::Mod, op(Op::Add, seconds, n(2.)), n(8.));
    let triangle = op(
        Op::Sub,
        n(2.),
        op(Op::Math, Value::text("Abs"), op(Op::Sub, shifted, n(4.))),
    );
    let brake = |sign: f64| {
        let distance = op(Op::Mul, n(sign), var("Stroke"));
        let end = op(Op::Sub, n(2.), distance.clone());
        let half_square = op(Op::Mul, n(0.5), op(Op::Mul, end.clone(), end));
        K::If {
            condition: op(Op::Gt, distance, n(1.)),
            body: body(vec![set(
                "Stroke",
                op(Op::Mul, n(sign), op(Op::Sub, n(1.5), half_square)),
            )]),
        }
    };
    let mut steps = vec![
        set("Stroke", triangle),
        brake(1.),
        brake(-1.),
        K::GoTo {
            x: op(
                Op::Add,
                n(x.into()),
                op(Op::Mul, n(velocity.into()), var("Stroke")),
            ),
            y: n(y.into()),
            z: n(z.into()),
        },
    ];
    if degrees != 0. {
        steps.push(K::SetRotation {
            axis: Axis::Y,
            degrees: op(Op::Mul, n(degrees.into()), var("Stroke")),
        });
    }
    cycle(&mut gate, steps);
    gate
}
