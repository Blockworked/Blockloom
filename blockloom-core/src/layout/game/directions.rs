//! Optional H key directions use the stock room and position reporters.
use super::*;
use crate::layout::{Room, kit};

pub(super) const HELP: &str = "Press H for exits";
const ALIGN: &str = "To center";
const MOVING: &str = "Stop and press H for exits";

fn name(room: &Room) -> String {
    format!("Exits in {}", room.id)
}

pub(in crate::layout) fn sign(spec: &Spec, room: &Room, number: usize) -> String {
    let mut ways = Vec::new();
    let mut gates = Vec::new();
    let ports = kit::entrances(spec, room);
    for (step, word) in [
        ([0, 1], "up"),
        ([1, 0], "right"),
        ([0, -1], "down"),
        ([-1, 0], "left"),
    ] {
        match ports.get(&step) {
            Some(true) => gates.push(word),
            Some(false) => ways.push(word),
            None => {}
        }
    }
    let mut text = format!("Room {}.", number + 1);
    if room.id == spec.exit {
        text.push_str(" Bell.");
    } else if spec.pickups.contains(&room.id) {
        text.push_str(" Flower site.");
    }
    if !ways.is_empty() {
        text.push_str(&format!(" Exits {}.", ways.join(", ")));
    }
    if !gates.is_empty() {
        let noun = if gates.len() == 1 { "Gate" } else { "Gates" };
        text.push_str(&format!(" {noun} {}.", gates.join(", ")));
    }
    text
}

pub(super) fn add_signs(project: &mut Project, spec: &Spec) {
    for (index, room) in spec.rooms.iter().enumerate() {
        project.globals.push(VariableDef {
            name: name(room),
            value: Evaluated::Text(sign(spec, room, index)),
        });
    }
}

// Only the checked text changes on a turn. The actor graphs retain every block ID.
pub(in crate::layout) fn update_signs(
    project: &mut Project,
    old: &Spec,
    spec: &Spec,
) -> Result<(), Issue> {
    for (i, (prior, room)) in old.rooms.iter().zip(&spec.rooms).enumerate() {
        let key = name(prior);
        let mut vars = project.globals.iter_mut().filter(|v| v.name == key);
        let var = vars
            .next()
            .filter(|v| v.value == Evaluated::Text(sign(old, prior, i)));
        let Some(var) = var.filter(|_| vars.next().is_none() && prior.id == room.id) else {
            return Err(Issue::unknown(
                key,
                "Directions changed: keep the original signs or review the edits in Play",
            ));
        };
        var.value = Evaluated::Text(sign(spec, room, i));
    }
    Ok(())
}

fn here(floor: &str) -> Value {
    // Prefix names so the loose equality block cannot treat "01" as "1".
    let in_room = |target: &str| {
        Value::op(
            Op::Join,
            vec![
                Value::text("In "),
                Value::op(Op::from_name("RoomContaining"), vec![Value::text(target)]),
            ],
        )
    };
    Value::op(Op::Eq, vec![in_room(""), in_room(floor)])
}

fn align(axis: &str, sign: f64, toward: &str) -> (Value, Value) {
    let at = Value::op(Op::from_name("MyPosition"), vec![Value::text(axis)]);
    let size = Value::number(SIZE.into());
    let cell = Value::op(
        Op::Round,
        vec![Value::op(Op::Div, vec![at.clone(), size.clone()])],
    );
    let delta = Value::op(Op::Sub, vec![at, Value::op(Op::Mul, vec![cell, size])]);
    let pixels = Value::op(
        Op::Round,
        vec![Value::op(Op::Mul, vec![Value::number(sign), delta])],
    );
    let away = Value::op(Op::Gt, vec![pixels.clone(), Value::number(12.)]);
    let text = Value::op(
        Op::Join,
        vec![
            Value::text("To center go "),
            pixels,
            Value::text(format!(" px {toward}.")),
        ],
    );
    (away, text)
}

fn answer(room: &Room) -> Value {
    Value::op(
        Op::Join,
        vec![
            variable(&name(room)),
            Value::op(Op::NewLine, vec![]),
            variable(ALIGN),
        ],
    )
}

fn moving() -> Value {
    Value::op(Op::from_name("ActionDown"), vec![Value::text("Move")])
}

// One axis at a time. Within 12 px of both axes the player can use any exit.
const DIRECTIONS: [(&str, f64, &str); 4] = [
    ("Y", 1., "down"),
    ("Y", -1., "up"),
    ("X", 1., "left"),
    ("X", -1., "right"),
];

pub(super) fn install(spec: &Spec, ids: &Ids, player: &mut Actor) -> Result<(), Issue> {
    player.graph.variables.push(VariableDef {
        name: ALIGN.into(),
        value: Evaluated::Text(String::new()),
    });
    let set = |value| K::SetVariable {
        name: ALIGN.into(),
        value,
    };
    let when = |condition, action| K::If {
        condition,
        body: vec![Instruction::new(action)].into(),
    };
    let mut help = vec![
        K::WhenKeyPressed { key: "h".into() },
        set(Value::text("Near the center.")),
    ];
    for (axis, sign, toward) in DIRECTIONS {
        let (condition, text) = align(axis, sign, toward);
        help.push(when(condition, set(text)));
    }
    for room in &spec.rooms {
        let id = ids.get(&format!("room/{}/floor", room.id)).ok_or_else(|| {
            Issue::invalid(
                &room.id,
                "Missing floor: attach a room before adding directions",
            )
        })?;
        help.push(when(here(id), write("hint", answer(room))));
    }
    help.push(when(moving(), write("hint", Value::text(MOVING))));
    for (y, steps) in [
        (
            350,
            vec![
                K::WhenActionPressed {
                    action: "Move".into(),
                },
                write("hint", Value::text(HELP)),
            ],
        ),
        (520, help),
    ] {
        player.graph.push_strand(Strand::with_instructions(
            24,
            y,
            steps.into_iter().map(Instruction::new).collect::<Vec<_>>(),
        ));
    }
    Ok(())
}

pub(super) fn check(
    spec: &Spec,
    project: &Project,
    ids: &Ids,
    player: &Actor,
    mut steps: Vec<Step>,
) -> Result<(), Issue> {
    let vars = &player.graph.variables;
    if vars.iter().filter(|v| v.name == ALIGN).count() != 1 {
        return Err(Issue::unknown(
            ALIGN,
            "Missing direction variable: restore it on the player",
        ));
    }
    let reset = steps.len();
    steps.extend([text_effect("hint", Value::text(HELP)), Step::End]);
    let help = steps.len();
    let set = |value| {
        Step::Action(Action::SetVariable {
            name: ALIGN.into(),
            value,
        })
    };
    steps.push(set(Value::text("Near the center.")));
    let mut branch = |mut condition: Value, action| {
        condition.migrate_bool_slots(true);
        steps.push(Step::JumpUnless {
            condition,
            to: steps.len() + 2,
        });
        steps.push(action);
    };
    for (axis, sign, toward) in DIRECTIONS {
        let (condition, text) = align(axis, sign, toward);
        branch(condition, set(text));
    }
    for (i, room) in spec.rooms.iter().enumerate() {
        let key = name(room);
        let mut matching = project.globals.iter().filter(|g| g.name == key);
        if vars.iter().any(|v| v.name == key)
            || !matching
                .next()
                .is_some_and(|v| v.value == Evaluated::Text(sign(spec, room, i)))
            || matching.next().is_some()
        {
            return Err(Issue::unknown(
                key,
                "Directions differ from the exits: restore the room text and check it with H",
            ));
        }
        let id = ids
            .get(&format!("room/{}/floor", room.id))
            .ok_or_else(|| Issue::invalid(&room.id, "Missing floor: restore the linked room"))?;
        branch(here(id), text_effect("hint", answer(room)));
    }
    branch(moving(), text_effect("hint", Value::text(MOVING)));
    steps.push(Step::End);
    check_program(
        player,
        &[
            (Trigger::Started, 0),
            (Trigger::ActionPressed("move".into()), reset),
            (Trigger::KeyPressed("h".into()), help),
        ],
        &steps,
        "show the objective and result, give directions on H and clear them on movement",
    )
}
