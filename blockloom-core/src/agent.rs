//! Stage an editable collectible for review. Only the host can apply it.

use crate::blocks::{Instruction, InstructionKind as K, Strand, VariableDef};
use crate::project::{Actor, Project};
use crate::scene::{Mode, Visual};
use crate::value::{Evaluated, Op, Value};
use serde::Deserialize;
use std::collections::HashSet;

const PICKED: &str = "picked up";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Proposal<'a> {
    version: u8,
    project_id: &'a str,
    base_revision: u64,
    recipe: &'a str,
    #[serde(borrow)]
    args: Args<'a>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args<'a> {
    player: &'a str,
    name: &'a str,
    counter: &'a str,
    points: u8,
    x: i16,
    y: i16,
}

fn label(s: &str) -> bool {
    s.len() <= 24
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && !s.ends_with(' ')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b' ')
}

fn parse(value: &serde_json::Value) -> Result<Args<'_>, String> {
    // Serde also accepts positional arrays for structs. This wire format is objects only.
    let invalid = "Invalid proposal: use the version 1 add-collectible object";
    if !value.get("args").is_some_and(serde_json::Value::is_object) {
        return Err(invalid.into());
    }
    let p = Proposal::deserialize(value).map_err(|_| invalid)?;
    if p.version != 1
        || p.recipe != "add-collectible"
        || p.project_id.is_empty()
        || !p
            .project_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || p.base_revision > 9_007_199_254_740_991
    {
        return Err(invalid.into());
    }
    let a = p.args;
    if a.player != "Player" || !label(a.name) || !label(a.counter) {
        return Err("Invalid names: target Player and use up to 24 letters, digits or spaces starting with a letter and ending without a space".into());
    }
    if !(1..=99).contains(&a.points) || !(-450..=450).contains(&a.x) || !(-240..=240).contains(&a.y)
    {
        return Err(
            "Out of range: use 1 to 99 points, x from -450 to 450 and y from -240 to 240".into(),
        );
    }
    Ok(a)
}

fn validate(project: &Project, args: &Args, display: &str) -> Result<(), String> {
    let unsupported = "Unsupported scene: use a single active 2D scene with one Player";
    let [scene] = project.scenes.as_slice() else {
        return Err(unsupported.into());
    };
    if scene.world.mode != Mode::TwoD
        || scene.id.is_empty()
        || scene.id != project.active_scene
        || scene.id != project.default_scene
    {
        return Err(unsupported.into());
    }
    let mut ids = HashSet::new();
    let mut player = false;
    let mut occupied = HashSet::new();
    for actor in &scene.actors {
        // DistanceTo resolves ids before names, and names ignore ASCII case.
        if actor.id.is_empty() || !ids.insert(&actor.id) || actor.id == args.player {
            return Err("Ambiguous actor ids: use unique nonempty ids distinct from Player".into());
        }
        if actor.name.eq_ignore_ascii_case(args.player) {
            if player || actor.name != args.player || actor.components.count("Place") != 1 {
                return Err(unsupported.into());
            }
            player = true;
        }
        occupied.insert(actor.id.to_ascii_lowercase());
        occupied.insert(actor.name.to_ascii_lowercase());
        occupied.extend(actor.variables.iter().map(|v| v.name.to_ascii_lowercase()));
        occupied.extend(actor.lists.iter().map(|v| v.name.to_ascii_lowercase()));
        occupied.extend(actor.dicts.iter().map(|v| v.name.to_ascii_lowercase()));
    }
    if !player {
        return Err(unsupported.into());
    }
    occupied.extend(project.globals.iter().map(|v| v.name.to_ascii_lowercase()));
    occupied.extend(
        project
            .global_lists
            .iter()
            .map(|v| v.name.to_ascii_lowercase()),
    );
    occupied.extend(
        project
            .global_dicts
            .iter()
            .map(|v| v.name.to_ascii_lowercase()),
    );
    for name in [args.name, args.counter, display, PICKED] {
        if !occupied.insert(name.to_ascii_lowercase()) {
            return Err(format!(
                "Name conflict for '{name}': choose unused names for the coin, counter, display and pickup flag"
            ));
        }
    }
    Ok(())
}

fn zero(name: &str) -> VariableDef {
    VariableDef {
        name: name.into(),
        value: Evaluated::Number(0.0),
    }
}

fn var(name: &str) -> Value {
    Value::Var { name: name.into() }
}

fn sprite(name: &str, x: f32, y: f32, radius: f32, action: K) -> Actor {
    let mut actor = Actor::new(
        name,
        Visual::Circle {
            color: "#FFD84A".into(),
            radius,
        },
    );
    actor.components.placement_mut().position = [x, y, 0.0];
    actor.components.set_layer(12);
    actor.push_strand(Strand::with_instructions(
        48,
        36,
        vec![
            Instruction::new(K::WhenStarted),
            Instruction::new(K::Forever {
                body: vec![Instruction::new(action)].into(),
            }),
        ],
    ));
    actor
}

/// Return a changed copy. The host checks identity, revision, content and consent.
pub fn stage(project: &Project, proposal: &serde_json::Value) -> Result<Project, String> {
    let a = parse(proposal)?;
    let display = format!("{} display", a.counter);
    validate(project, &a, &display)?;

    let available = Value::op(Op::Eq, vec![var(PICKED), Value::number(0.0)]);
    let distance = Value::op(Op::from_name("DistanceTo"), vec![Value::text(a.player)]);
    let nearby = Value::op(Op::Lt, vec![distance, Value::number(39.0)]);
    let pickup = K::If {
        condition: Value::op(Op::And, vec![available, nearby]),
        body: vec![
            Instruction::new(K::SetVisible { visible: false }),
            Instruction::new(K::SetVariable {
                name: PICKED.into(),
                value: Value::number(1.0),
            }),
            Instruction::new(K::ChangeVariable {
                name: a.counter.into(),
                value: Value::number(a.points.into()),
            }),
        ]
        .into(),
    };
    let mut coin = sprite(a.name, a.x.into(), a.y.into(), 15.0, pickup);
    coin.variables.push(zero(PICKED));
    let text = Value::op(
        Op::Join,
        vec![Value::text(format!("{} ", a.counter)), var(a.counter)],
    );
    let readout = sprite(&display, -308.0, 176.0, 5.0, K::Say { text });

    let mut staged = project.clone();
    staged.globals.push(zero(a.counter));
    staged.scenes[0].actors.extend([coin, readout]);
    Ok(staged)
}
