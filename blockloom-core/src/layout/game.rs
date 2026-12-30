//! Compile the garden rules into editable actor canvases and a scene interface.
//! The checker reads the instructions lowered for the VM and native compiler.

pub(super) mod directions;
pub(super) mod requirement;

use super::{AccessChecks, Ids, Issue, Link, OPENING, SIZE, Spec, WALL};
use crate::blocks::{Instruction, InstructionKind as K, Strand, VariableDef};
use crate::input::InputConfig;
use crate::physics::{
    ColliderSpec, ContactPhase, ContactScope, MaterialLibrary, presets::PlayerPreset,
};
use crate::project::{Actor, Project, Scene};
use crate::scene::{BodyKind, Mode, Physics, Visual};
use crate::ui::{UiAnchor, UiDocument, UiKind, UiLayout, UiLength, UiProp, UiRole, UiWidget};
use crate::ui_tree::UiScreen;
use crate::value::{Evaluated, Op, Value};
use crate::vm::{self, Action, Step, Trigger};
use std::collections::BTreeSet;

const FLOWERS: &str = "flowers";
const FINISHED: &str = "finished";
const WON: &str = "You rang the bell!";
const GOLD: &str = "#FFCD54";
const INK: &str = "#102234";
const LIGHT: &str = "#F4FAFF";
const LOCK: [&str; 5] = ["shackle", "inset", "lock", "keyhole", "stem"];
const PETALS: [[f32; 2]; 6] = [
    [0., 13.],
    [11., 6.5],
    [11., -6.5],
    [0., -13.],
    [-11., -6.5],
    [-11., 6.5],
];

pub(super) fn actor_count(spec: &Spec) -> usize {
    8 + spec.pickups.len() * (1 + PETALS.len())
        + spec.links.iter().filter(|l| l.gate).count() * (1 + LOCK.len())
}

fn gate_key(link: &Link) -> String {
    let [a, b] = if link.a < link.b {
        [&link.a, &link.b]
    } else {
        [&link.b, &link.a]
    };
    format!("gate/{a}/{b}")
}

fn ready(spec: &Spec) -> &'static str {
    match spec.links.iter().filter(|link| link.gate).count() {
        0 => "Reach the bell.",
        1 => "Gate open. Reach the bell.",
        _ => "Gates open. Reach the bell.",
    }
}

fn objective(spec: &Spec) -> String {
    let n = spec.required;
    if n == 0 {
        return ready(spec).to_string();
    }
    let noun = if n == 1 { "flower" } else { "flowers" };
    match spec.links.iter().filter(|link| link.gate).count() {
        0 => format!("Pick {n} {noun}, then ring the bell."),
        1 => format!("Pick {n} {noun} to open the gate."),
        _ => format!("Pick {n} {noun} to open the gates."),
    }
}

fn hud(spec: &Spec) -> UiScreen {
    let mut doc = UiDocument::default();
    let corner = |id: &str, kind: UiKind, top: bool| {
        let mut widget = UiWidget::default();
        widget.element.id = id.into();
        widget.element.kind = kind;
        widget.element.anchor = if top {
            UiAnchor::TopLeft
        } else {
            UiAnchor::BottomLeft
        };
        widget.element.offset = [12., if top { 12. } else { -12. }];
        let paint = &mut widget.style.normal;
        paint.background = Some("#142439".into());
        paint.text_color = Some("#FFFFFF".into());
        paint.radius = Some(8.);
        widget.layout = Some(UiLayout {
            width: UiLength::Percent(92.),
            max_size: [if top { 375. } else { 320. }, 0.],
            padding: [12., 8., 12., 8.],
            gap: 2.,
            ..Default::default()
        });
        widget
    };
    doc.widgets.push(corner("objective", UiKind::Panel, true));
    let mut line = |id: &str, text: String, size: f32, color: &str| {
        let mut label = UiWidget::default();
        label.element.id = id.into();
        label.element.kind = UiKind::Label;
        label.element.parent = "objective".into();
        label.element.content = text;
        label.access.role = Some(UiRole::Status);
        label.style.normal.text_color = Some(color.into());
        label.style.normal.text_size = Some(size);
        doc.widgets.push(label);
    };
    line("goal", objective(spec), 18., "#FFFFFF");
    if !spec.pickups.is_empty() {
        line(
            "progress",
            format!("Flowers 0 of {}", spec.pickups.len()),
            16.,
            "#FFEA94",
        );
    }
    doc.widgets.push(corner("navigation", UiKind::Panel, false));
    let mut controls = UiWidget::default();
    controls.element.kind = UiKind::Label;
    controls.element.id = "controls".into();
    controls.element.parent = "navigation".into();
    controls.element.content = "Move with WASD or arrow keys".into();
    controls.style.normal.text_color = Some("#FFFFFF".into());
    controls.style.normal.text_size = Some(16.);
    controls.access.role = Some(UiRole::Text);
    doc.widgets.push(controls);
    let mut hint = UiWidget::default();
    hint.element.kind = UiKind::Label;
    hint.element.id = "hint".into();
    hint.element.parent = "navigation".into();
    hint.element.content = directions::HELP.into();
    hint.access.role = Some(UiRole::Status);
    hint.style.normal.text_size = Some(16.);
    hint.style.normal.text_color = Some("#FFEA94".into());
    doc.widgets.push(hint);
    UiScreen::from_document(&doc)
}

fn variable(name: &str) -> Value {
    Value::Var { name: name.into() }
}

fn threshold(required: u8) -> Value {
    Value::op(
        Op::Gte,
        vec![variable(FLOWERS), Value::number(required.into())],
    )
}

fn write(id: &str, text: Value) -> K {
    K::SetUiProp {
        prop: UiProp::Text,
        element: Value::text(id),
        value: text,
    }
}

fn count(total: usize) -> Value {
    Value::op(
        Op::Join,
        vec![
            Value::text("Flowers "),
            Value::op(
                Op::Join,
                vec![variable(FLOWERS), Value::text(format!(" of {total}"))],
            ),
        ],
    )
}

fn touch(player_id: &str) -> K {
    K::WhenCollision {
        with: player_id.into(),
        phase: ContactPhase::Enter,
        scope: ContactScope::Trigger,
    }
}

fn script(actor: &mut Actor, steps: impl IntoIterator<Item = K>) {
    actor.graph.push_strand(Strand::with_instructions(
        24,
        24,
        steps.into_iter().map(Instruction::new).collect::<Vec<_>>(),
    ));
}

fn rect(color: &str, width: f32, height: f32) -> Visual {
    Visual::Rect {
        color: color.into(),
        size: [width, height],
    }
}

fn circle(color: &str, radius: f32) -> Visual {
    Visual::Circle {
        color: color.into(),
        radius,
    }
}

fn at(name: impl Into<String>, look: Visual, [x, y]: [f32; 2], z: f32) -> Actor {
    let mut actor = Actor::new(name, look);
    actor.components.placement_mut().position = [x, y, z];
    actor
}

struct Bake<'a> {
    scene: &'a mut Scene,
    ids: &'a mut Ids,
    materials: &'a MaterialLibrary,
}

impl Bake<'_> {
    fn add(&mut self, key: &str, actor: Actor) -> String {
        let id = self.scene.add_actor(actor);
        self.ids.insert(key.to_string(), id.clone());
        id
    }

    fn trigger(&mut self, key: &str, actor: Actor) -> Result<(), Issue> {
        let id = self.add(key, actor);
        let mut collider = ColliderSpec::from_look();
        collider.trigger = true;
        self.scene
            .add_collider(&id, collider, self.materials)
            .map_err(|why| Issue::invalid(key, why))?;
        Ok(())
    }

    fn art(
        &mut self,
        key: &str,
        owner: &Actor,
        part: &str,
        look: Visual,
        [dx, dy, dz]: [f32; 3],
    ) -> String {
        let [x, y, z] = owner.placement().position;
        let mut actor = at(
            format!("{} {part}", owner.name),
            look,
            [x + dx, y + dy],
            z + dz,
        );
        actor.components.set_parent(&owner.id);
        self.add(&format!("art/{key}/{part}"), actor)
    }
}

/// Only used on detached candidates. No existing camera, UI or variable is displaced.
pub(super) fn install(spec: &Spec, project: &mut Project, ids: &mut Ids) -> Result<(), Issue> {
    if project.world.mode != Mode::TwoD
        || project
            .actors
            .iter()
            .any(|a| a.components.camera().is_some())
        || project.world.interface != UiScreen::default()
        || project
            .globals
            .iter()
            .any(|g| matches!(g.name.as_str(), FLOWERS | FINISHED))
    {
        return Err(Issue::invalid(
            "scene",
            "This game needs its own camera, interface and counters: choose a fresh 2D scene",
        ));
    }
    let center = |slot: &str| {
        spec.rooms
            .iter()
            .find(|r| r.id == slot)
            .map(|r| r.cell.map(|n| n as f32 * SIZE))
            .ok_or_else(|| {
                Issue::invalid(slot, "Missing game location: choose a room in this layout")
            })
    };
    for name in [FLOWERS, FINISHED] {
        project.globals.push(VariableDef {
            name: name.into(),
            value: Evaluated::Number(0.),
        });
    }
    directions::add_signs(project, spec);
    project.physics.stamp();
    let materials = project.physics.materials.clone();
    let (scene, settings) = project.active_scene_and_settings();
    scene.world.gravity = [0.; 3];
    scene.world.navigation.agent_radius = super::WALKER_RADIUS;
    scene.world.interface = hud(spec);
    let mut bake = Bake {
        scene,
        ids,
        materials: &materials,
    };

    let mut player = at("Player", circle("#FFF7D8", 16.), center(&spec.start)?, 8.);
    bake.art(
        "player",
        &player,
        "left eye",
        circle("#142439", 2.5),
        [-5., 3., 1.],
    );
    bake.art(
        "player",
        &player,
        "right eye",
        circle("#142439", 2.5),
        [5., 3., 1.],
    );
    bake.art(
        "player",
        &player,
        "scarf",
        rect("#CC4162", 30., 6.),
        [0., -8., 1.],
    );
    script(
        &mut player,
        [
            K::WhenStarted,
            K::WaitUntil {
                condition: threshold(spec.required),
            },
            write("goal", Value::text(ready(spec))),
            K::WaitUntil {
                condition: Value::op(Op::Eq, vec![variable(FINISHED), Value::number(1.)]),
            },
            write("goal", Value::text(WON)),
        ],
    );
    directions::install(spec, bake.ids, &mut player)?;
    let player = bake.add("player", player);
    let preset = PlayerPreset::TopDown2d;
    let mut parts = preset.parts();
    parts.controller.height = 32.;
    parts.controller.step_offset = 0.;
    let preview = bake
        .scene
        .preview_player_preset(&settings.input, &player, preset);
    bake.scene
        .install_player(
            &mut settings.input,
            &player,
            parts,
            &preview,
            false,
            &materials,
        )
        .map_err(|why| Issue::invalid("player", why))?;

    for slot in &spec.pickups {
        let key = format!("pickup/{slot}");
        let mut flower = at(
            format!("Flower {slot}"),
            circle(GOLD, 12.),
            center(slot)?,
            4.,
        );
        let mut steps = vec![
            touch(&player),
            K::ChangeVariable {
                name: FLOWERS.into(),
                value: Value::number(1.),
            },
            write("progress", count(spec.pickups.len())),
        ];
        // Removing a parent releases its children, so remove the petals first.
        for (i, [x, y]) in PETALS.into_iter().enumerate() {
            let part = format!("petal {}", i + 1);
            let id = bake.art(&key, &flower, &part, circle("#FF9AB3", 9.), [x, y, -1.]);
            steps.push(K::DeleteActor {
                target: Value::text(id),
            });
        }
        steps.push(K::DeleteActor {
            target: Value::text(""),
        });
        script(&mut flower, steps);
        bake.trigger(&key, flower)?;
    }

    for link in spec.links.iter().filter(|l| l.gate) {
        let [x, y] = center(&link.a)?;
        let [u, v] = center(&link.b)?;
        let (w, h) = if x == u {
            (OPENING, 2. * WALL)
        } else {
            (2. * WALL, OPENING)
        };
        let mut gate = at(
            format!("Gate {} to {}", link.a, link.b),
            rect("#EC7656", w, h),
            [(x + u) / 2., (y + v) / 2.],
            2.,
        );
        gate.components.set_physics(Physics {
            body: BodyKind::Static,
            ..Default::default()
        });
        let key = gate_key(link);
        let mut steps = vec![
            K::WhenStarted,
            K::WaitUntil {
                condition: threshold(spec.required),
            },
        ];
        // Keep an upright lock on both orientations, even when the gate is recolored.
        let parts = [
            (circle(INK, 10.), [0., 6., 1.]),
            (circle(LIGHT, 5.5), [0., 6., 2.]),
            (rect(INK, 26., 18.), [0., -5., 3.]),
            (circle(LIGHT, 3.5), [0., -3., 4.]),
            (rect(LIGHT, 3., 6.), [0., -7., 4.]),
        ];
        for (part, (shape, offset)) in LOCK.into_iter().zip(parts) {
            let id = bake.art(&key, &gate, part, shape, offset);
            steps.push(K::DeleteActor {
                target: Value::text(id),
            });
        }
        steps.push(K::DeleteActor {
            target: Value::text(""),
        });
        script(&mut gate, steps);
        bake.add(&key, gate);
    }

    let mut bell = at("Bell", rect(GOLD, 32., 32.), center(&spec.exit)?, 4.);
    bake.art("bell", &bell, "crown", circle(GOLD, 16.), [0., 10., -1.]);
    bake.art(
        "bell",
        &bell,
        "clapper",
        circle("#E08B36", 6.),
        [0., -17., -1.],
    );
    bake.art(
        "bell",
        &bell,
        "rim",
        rect("#FFEA94", 42., 7.),
        [0., -13., 1.],
    );
    script(
        &mut bell,
        [
            touch(&player),
            K::If {
                condition: threshold(spec.required),
                body: vec![Instruction::new(K::SetVariable {
                    name: FINISHED.into(),
                    value: Value::number(1.),
                })]
                .into(),
            },
        ],
    );
    bake.trigger("bell", bell)
}

// Read the actual Move map through the same per-key processors as playback.
fn keyboard(input: &InputConfig, checks: &mut AccessChecks) -> Result<(), Issue> {
    let Some(action) = input.find("Move") else {
        return Err(Issue::invalid(
            "Move",
            "No movement action: apply the top-down 2D player preset",
        ));
    };
    // The motor indexes the live action table by its exact name.
    if action.name != "Move"
        || action.player != 0
        || action.kind != crate::input::ActionType::Vector2
        || input
            .actions
            .iter()
            .filter(|a| a.name.eq_ignore_ascii_case("Move"))
            .count()
            != 1
    {
        return Err(Issue::invalid(
            "Move",
            "Missing or ambiguous movement: name one player 0 vector action Move with a capital M",
        ));
    }
    let mut still = crate::input::LiveInput::default();
    for key in ["", "h"] {
        if !key.is_empty() {
            still.keys.insert(key.into());
        }
        if still.action_vector(action) != [0.; 2] {
            return Err(Issue::invalid(
                "Move",
                "The player moves while reading directions: keep H separate from movement and center the input",
            ));
        }
        if !key.is_empty() {
            checks.keyboard.insert(key.to_owned(), [0, 0]);
        }
    }
    for (keys, direction) in [
        (["a", "left arrow"], [-1., 0.]),
        (["d", "right arrow"], [1., 0.]),
        (["w", "up arrow"], [0., 1.]),
        (["s", "down arrow"], [0., -1.]),
    ] {
        for key in keys {
            let mut input = crate::input::LiveInput::default();
            input.keys.insert(key.into());
            let vector = input.action_vector(action);
            if vector != direction {
                return Err(Issue::invalid(
                    "Move",
                    format!(
                        "The {key} key does not move as shown: restore its direction in the Move action"
                    ),
                ));
            }
            checks
                .keyboard
                .insert(key.to_owned(), vector.map(|v| v as i8));
        }
    }
    Ok(())
}

fn check_steps(actor: &Actor, event: &Trigger, expected: &[Step], fix: &str) -> Result<(), Issue> {
    check_program(actor, &[(event.clone(), 0)], expected, fix)
}

fn check_program(
    actor: &Actor,
    triggers: &[(Trigger, usize)],
    expected: &[Step],
    fix: &str,
) -> Result<(), Issue> {
    if actor.graph.strands.len() != triggers.len()
        || !actor.graph.block_defs.is_empty()
        || actor
            .graph
            .variables
            .iter()
            .any(|v| matches!(v.name.as_str(), FLOWERS | FINISHED))
    {
        return Err(Issue::unknown(
            &actor.name,
            "Extra rules or a local counter change this behavior: restore the original strands and shared counters",
        ));
    }
    let program = vm::compile(&actor.graph);
    if program.entries.len() != triggers.len()
        || !program
            .entries
            .iter()
            .zip(triggers)
            .all(|(entry, (event, start))| entry.trigger == *event && entry.pc == *start)
        || program.steps != expected
    {
        return Err(Issue::unknown(
            &actor.name,
            format!("The blocks differ from the verified rules: {fix}"),
        ));
    }
    Ok(())
}

fn text_effect(id: &str, value: Value) -> Step {
    Step::Action(Action::SetUiProp {
        prop: UiProp::Text,
        id: Value::text(id),
        value,
    })
}

fn delete(id: &str) -> Step {
    Step::Action(Action::DeleteActor(Value::text(id)))
}

fn visible_shape(actor: &Actor) -> bool {
    let Some(color) = actor.visual().and_then(Visual::color) else {
        return false;
    };
    let hex = color.strip_prefix('#').unwrap_or(color);
    actor.visible()
        && actor.components.layer() == 0
        && hex.bytes().all(|c| c.is_ascii_hexdigit())
        && match hex.len() {
            3 | 6 => true,
            4 => hex[3..].eq_ignore_ascii_case("f"),
            8 => hex[6..].eq_ignore_ascii_case("ff"),
            _ => false,
        }
}

// Physics alone cannot rule out an invisible player or art covering the scene.
fn cue_fits(role: &str, actor: &Actor, project: &Project) -> bool {
    let place = actor.placement();
    if !visible_shape(actor) || place.rotation != [0.; 3] || place.scale3() != [1.; 3] {
        return false;
    }
    let [x, y, z] = place.position;
    let shape = actor.visual();
    let disc = |r| matches!(shape, Some(Visual::Circle { radius, .. }) if *radius == r);
    let box_of = |w, h| matches!(shape, Some(Visual::Rect { size, .. }) if *size == [w,h]);
    if !role.starts_with("art/") {
        return match role {
            "player" => disc(16.) && z == 8.,
            "bell" => box_of(32., 32.) && z == 4.,
            _ if role.starts_with("pickup/") => disc(12.) && z == 4.,
            _ if role.starts_with("gate/") => {
                z == 2. && (box_of(OPENING, 2. * WALL) || box_of(2. * WALL, OPENING))
            }
            _ => false,
        };
    }
    let Some(parent) = actor.parent().and_then(|id| project.actor(id)) else {
        return false;
    };
    let [u, v, w] = parent.placement().position;
    let offset = [x - u, y - v, z - w];
    // Play resolves explicit child offsets before the first frame.
    if actor.parent_offset().is_some_and(|local| local != offset) {
        return false;
    }
    match role {
        "art/player/left eye" => disc(2.5) && offset == [-5., 3., 1.],
        "art/player/right eye" => disc(2.5) && offset == [5., 3., 1.],
        "art/player/scarf" => box_of(30., 6.) && offset == [0., -8., 1.],
        "art/bell/crown" => disc(16.) && offset == [0., 10., -1.],
        "art/bell/clapper" => disc(6.) && offset == [0., -17., -1.],
        "art/bell/rim" => box_of(42., 7.) && offset == [0., -13., 1.],
        _ if role.starts_with("art/gate/") => {
            let color = shape.and_then(Visual::color);
            match role.rsplit('/').next() {
                Some("shackle") => color == Some(INK) && disc(10.) && offset == [0., 6., 1.],
                Some("inset") => color == Some(LIGHT) && disc(5.5) && offset == [0., 6., 2.],
                Some("lock") => color == Some(INK) && box_of(26., 18.) && offset == [0., -5., 3.],
                Some("keyhole") => color == Some(LIGHT) && disc(3.5) && offset == [0., -3., 4.],
                Some("stem") => color == Some(LIGHT) && box_of(3., 6.) && offset == [0., -7., 4.],
                _ => false,
            }
        }
        _ => role
            .rsplit_once("/petal ")
            .and_then(|(_, n)| n.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| PETALS.get(i))
            .is_some_and(|&[dx, dy]| disc(9.) && offset == [dx, dy, -1.]),
    }
}

fn scenery_clear(actor: &Actor, spec: &Spec) -> bool {
    let place = actor.placement();
    let [x, y, z] = place.position;
    if actor.physics().body == BodyKind::Static {
        return visible_shape(actor) && z == -1.;
    }
    if !actor.visible() || actor.visual().is_none() {
        return true;
    }
    if actor.parent().is_some() || actor.components.layer() > 0 || z >= 2. {
        return false;
    }
    if z < -1. {
        return true;
    }
    // Scenery in front of walls must fit inside the clear part of one room.
    let [sx, sy, _] = place.scale3();
    let radius = match actor.visual() {
        Some(Visual::Circle { radius, .. }) => radius * sx.abs().max(sy.abs()),
        Some(Visual::Rect { size: [w, h], .. }) => (w * sx).hypot(h * sy) / 2.,
        _ => return false,
    };
    spec.rooms.iter().any(|room| {
        let [u, v] = room.cell.map(|n| n as f32 * SIZE);
        (x - u).abs().max((y - v).abs()) + radius < SIZE * 0.5 - WALL
    })
}

/// Validate the finite rule grammar at the common lowering boundary.
/// Other canvases remain editable, but cannot inherit this evidence.
pub(super) fn verify(spec: &Spec, project: &Project, ids: &Ids) -> Result<AccessChecks, Issue> {
    let mut checks = AccessChecks::default();
    keyboard(&project.settings.input, &mut checks)?;
    if !spec.intent.as_ref().is_some_and(|i| i.keyboard) {
        checks.keyboard.clear();
    }
    if project.world.post != Default::default()
        || project.world.post2d.is_on()
        || project.world.lighting2d.enabled
        || project.world.environment.is_some()
        || !project.world.cutscenes.is_empty()
    {
        return Err(Issue::unknown(
            "Visibility",
            "Scene effects may obscure the game: check the layout with the default 2D view",
        ));
    }
    if ids.keys().filter(|k| !k.starts_with("room/")).count() != actor_count(spec) {
        return Err(Issue::invalid(
            "Game",
            "Game roles changed: restore the original actor links",
        ));
    }
    let assigned: BTreeSet<_> = ids
        .iter()
        .filter(|(k, _)| !k.starts_with("room/"))
        .map(|(_, id)| id)
        .collect();
    for actor in &project.actors {
        if !assigned.contains(&actor.id) && !scenery_clear(actor, spec) {
            return Err(Issue::unknown(
                &actor.name,
                "The scene may hide a wall or goal: keep walls visible at z -1 and place large decorations below them",
            ));
        }
    }
    if project.world.interface != hud(spec)
        || !project.world.screens.is_empty()
        || !project.settings.screens.is_empty()
        || !project.settings.style.is_empty()
    {
        return Err(Issue::unknown(
            "Interface",
            "The text cues or screen changed: review the controls, progress and goal in Play",
        ));
    }
    let doc = project
        .world
        .interface
        .lower()
        .map_err(|why| Issue::invalid("Interface", format!("The HUD cannot load: {why}")))?;
    doc.validate()
        .map_err(|why| Issue::invalid("Interface", format!("The HUD cannot load: {why}")))?;
    if spec.intent.as_ref().is_some_and(|i| i.text_cues) {
        for (name, role) in [
            ("goal", UiRole::Status),
            ("hint", UiRole::Status),
            ("controls", UiRole::Text),
            ("progress", UiRole::Status),
        ] {
            if name == "progress" && spec.pickups.is_empty() {
                continue;
            }
            let widget = doc
                .widgets
                .iter()
                .find(|w| {
                    w.element.id == name
                        && w.element.kind == UiKind::Label
                        && w.access.role == Some(role)
                        && !w.element.content.trim().is_empty()
                })
                .ok_or_else(|| {
                    Issue::invalid(
                        "Text cues",
                        format!("Missing {name} cue: restore the label and its accessibility role"),
                    )
                })?;
            checks
                .text_cues
                .insert(name.into(), widget.element.content.clone());
        }
    }
    for name in [FLOWERS, FINISHED] {
        let mut globals = project.globals.iter().filter(|v| v.name == name);
        if !globals
            .next()
            .is_some_and(|v| v.value == Evaluated::Number(0.))
            || globals.next().is_some()
        {
            return Err(Issue::invalid(
                name,
                format!("Invalid {name} counter: keep one global value starting at zero"),
            ));
        }
    }
    let member = |role: &str| {
        let actor = ids
            .get(role)
            .and_then(|id| project.actor(id))
            .ok_or_else(|| Issue::invalid(role, "Missing game actor: restore the original role"))?;
        if !cue_fits(role, actor, project) {
            return Err(Issue::unknown(
                role,
                "A game cue may be hidden: restore its shape and position and show it on layer 0",
            ));
        }
        if uuid::Uuid::parse_str(&actor.id).is_err()
            || project
                .actors
                .iter()
                .any(|a| a.name.eq_ignore_ascii_case(&actor.id))
        {
            return Err(Issue::invalid(
                role,
                "Ambiguous actor reference: keep its original ID and rename any actor that uses it",
            ));
        }
        Ok(actor)
    };
    let player = member("player")?;
    for part in ["left eye", "right eye", "scarf"] {
        let detail = member(&format!("art/player/{part}"))?;
        if detail.parent() != Some(player.id.as_str()) {
            return Err(Issue::unknown(
                "player",
                "Player details moved: attach the eyes and scarf to the player",
            ));
        }
    }
    let preset = PlayerPreset::TopDown2d.parts();
    if player.camera() != preset.camera.as_ref()
        || player.components.player_camera() != preset.player_camera.as_ref()
        || player.components.count("Camera") != 1
        || player.components.count("PlayerCamera") != 1
        || project.world.camera2d.is_on()
        || project.world.camera.zoom != 1.
    {
        return Err(Issue::unknown(
            "player",
            "The following camera changed: restore the top-down 2D camera and default zoom",
        ));
    }
    let entered = Trigger::Collision {
        with: player.id.clone(),
        phase: ContactPhase::Enter,
        scope: ContactScope::Trigger,
    };
    let mut required = Value::op(
        Op::Gte,
        vec![variable("flowers"), Value::number(spec.required.into())],
    );
    let one = Value::number(1.);
    let mut finished = Value::op(Op::Eq, vec![variable("finished"), one.clone()]);
    // The editor stores empty boolean sockets in the displaced-value slot.
    required.migrate_bool_slots(true);
    finished.migrate_bool_slots(true);
    let bell = member("bell")?;
    for part in ["crown", "clapper", "rim"] {
        let detail = member(&format!("art/bell/{part}"))?;
        if detail.parent() != Some(bell.id.as_str()) {
            return Err(Issue::unknown(
                "bell",
                "The bell outline changed: attach its crown, clapper and rim to the bell",
            ));
        }
    }
    let mut owners = BTreeSet::from([&player.id, &bell.id]);
    directions::check(
        spec,
        project,
        ids,
        player,
        vec![
            Step::WaitUntil(required.clone()),
            text_effect("goal", Value::text(ready(spec))),
            Step::WaitUntil(finished),
            text_effect("goal", Value::text(WON)),
            Step::End,
        ],
    )?;
    check_steps(
        bell,
        &entered,
        &[
            Step::JumpUnless {
                condition: required.clone(),
                to: 2,
            },
            Step::Action(Action::SetVariable {
                name: "finished".into(),
                value: one.clone(),
            }),
            Step::End,
        ],
        "test the flower count before finishing on player entry",
    )?;
    let remove_part = |role: &str, owner: &Actor| {
        let part = member(role)?;
        if part.parent() != Some(owner.id.as_str())
            || part.physics().body != BodyKind::None
            || part.components.count("Collider") > 0
            || !part.graph.strands.is_empty()
        {
            return Err(Issue::invalid(
                &part.name,
                format!(
                    "{} would delete unrelated content: restore its decorative part",
                    owner.name
                ),
            ));
        }
        Ok(delete(&part.id))
    };
    for link in spec.links.iter().filter(|link| link.gate) {
        let key = gate_key(link);
        let gate = member(&key)?;
        owners.insert(&gate.id);
        let mut expected = vec![Step::WaitUntil(required.clone())];
        for name in LOCK {
            expected.push(remove_part(&format!("art/{key}/{name}"), gate)?);
        }
        expected.extend([delete(""), Step::End]);
        check_steps(
            gate,
            &Trigger::Started,
            &expected,
            "wait for the required flowers before removing the lock and gate",
        )?;
    }
    for slot in &spec.pickups {
        let key = format!("pickup/{slot}");
        let flower = member(&key)?;
        owners.insert(&flower.id);
        let mut expected = vec![
            Step::Action(Action::ChangeVariable {
                name: "flowers".into(),
                value: one.clone(),
            }),
            text_effect("progress", count(spec.pickups.len())),
        ];
        for i in 1..=PETALS.len() {
            expected.push(remove_part(&format!("art/{key}/petal {i}"), flower)?);
        }
        expected.extend([delete(""), Step::End]);
        check_steps(
            flower,
            &entered,
            &expected,
            "count this flower on player entry, show progress and remove only this flower",
        )?;
    }
    for actor in &project.actors {
        if (!actor.graph.strands.is_empty() && !owners.contains(&actor.id))
            || actor.components.script().is_some()
        {
            return Err(Issue::unknown(
                &actor.name,
                "Extra behavior can change progression: check the custom rules in Play",
            ));
        }
    }
    Ok(checks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Status;
    use crate::physics::ContactKind;
    use crate::vm::{Effect, Event, Vm};

    fn garden(spec: &Spec) -> (Project, Ids) {
        let mut project = Project::starter("Garden", Mode::TwoD);
        project.actors.clear();
        let mut ids = Ids::new();
        for room in &spec.rooms {
            let mut floor = at(
                room.id.clone(),
                rect("#345678", SIZE, SIZE),
                room.cell.map(|n| n as f32 * SIZE),
                -6.,
            );
            floor
                .components
                .insert(crate::components::ActorComponent::Room {
                    room: crate::tilemap::RoomSpec {
                        size: [SIZE; 2],
                        camera: false,
                        stream: false,
                        ..Default::default()
                    },
                });
            ids.insert(format!("room/{}/floor", room.id), project.add_actor(floor));
        }
        install(spec, &mut project, &mut ids).unwrap();
        project.normalize();
        assert_eq!(actor_count(spec) + spec.rooms.len(), project.actors.len());
        assert_eq!(ids.len(), project.actors.len());
        verify(spec, &project, &ids).unwrap();
        crate::codegen::compile(&project).expect("stock native logic source");
        (project, ids)
    }

    fn enter(ids: &Ids, role: &str) -> Event {
        Event::Collision {
            actor: ids[role].clone(),
            with: ids["player"].clone(),
            phase: ContactPhase::Enter,
            kind: ContactKind::Trigger,
            impulse: 0.,
            speed: 0.,
        }
    }

    fn play(project: &Project) -> Vm {
        let mut vm = Vm::new();
        vm.load(project);
        vm.fire(Event::Started);
        vm.tick_at(0., 0., &mut Vec::new());
        vm
    }

    #[test]
    fn every_four_touch_sequence_agrees_with_distinct_collection_and_permanent_unlock() {
        for required in [1, 2] {
            let mut spec = Spec {
                required,
                ..Spec::default()
            };
            spec.pickups.push("gallery".into());
            spec.optional.clear();
            let (project, ids) = garden(&spec);
            // Include touches before unlocking, repeated touches and idle slices.
            for tape in 0..256 {
                let mut vm = play(&project);
                let mut held = 0u8;
                let mut won = false;
                let mut progress = String::from("Flowers 0 of 2");
                let mut goal = objective(&spec);
                for i in 0..4 {
                    let choice = (tape >> (2 * i)) & 3;
                    if choice < 2 {
                        held |= 1 << choice;
                        let role = if choice == 0 {
                            "pickup/orchard"
                        } else {
                            "pickup/gallery"
                        };
                        vm.fire(enter(&ids, role));
                    }
                    let count = held.count_ones() as u8;
                    let unlocked = count >= required;
                    if choice == 2 {
                        won |= unlocked;
                        vm.fire(enter(&ids, "bell"));
                    }
                    let mut effects = vec![];
                    // The waiting gate and HUD can observe collection one tick later.
                    for tick in [i * 2 + 1, i * 2 + 2] {
                        let t = f64::from(tick) / 60.;
                        vm.tick_at(t, t, &mut effects);
                    }
                    for effect in effects {
                        match effect {
                            Effect::SetUiProp {
                                id,
                                prop: UiProp::Text,
                                value: Evaluated::Text(text),
                            } if id == "progress" => progress = text,
                            Effect::SetUiProp {
                                id,
                                prop: UiProp::Text,
                                value: Evaluated::Text(text),
                            } if id == "goal" => goal = text,
                            Effect::DeleteActor { .. } => {}
                            other => panic!("Unexpected effect {other:?} on tape {tape}"),
                        }
                    }
                    let vars = vm.variables().globals;
                    assert_eq!(vars["flowers"], Evaluated::Number(count.into()));
                    assert_eq!(
                        vars["finished"],
                        Evaluated::Number(if won { 1. } else { 0. })
                    );
                    assert_eq!(progress, format!("Flowers {count} of 2"));
                    assert_eq!(
                        goal,
                        if won {
                            String::from("You rang the bell!")
                        } else if unlocked {
                            String::from("Gate open. Reach the bell.")
                        } else {
                            objective(&spec)
                        }
                    );
                    for (role, id) in &ids {
                        let gone = if role.contains("pickup/orchard") {
                            held & 1 != 0
                        } else if role.contains("pickup/gallery") {
                            held & 2 != 0
                        } else {
                            (role.starts_with("gate/") || role.starts_with("art/gate/")) && unlocked
                        };
                        assert_eq!(
                            vm.actor_for("", id).is_none(),
                            gone,
                            "{role} on tape {tape}, input {i}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn only_first_player_trigger_entry_collects_even_in_a_burst() {
        let (project, ids) = garden(&Spec::default());
        let mut vm = play(&project);
        let mut effects = Vec::new();
        for (with, phase, kind) in [
            ("player", ContactPhase::Stay, ContactKind::Trigger),
            ("player", ContactPhase::Exit, ContactKind::Trigger),
            ("player", ContactPhase::Enter, ContactKind::Collision),
            ("bell", ContactPhase::Enter, ContactKind::Trigger),
        ] {
            vm.fire(Event::Collision {
                actor: ids["pickup/orchard"].clone(),
                with: ids[with].clone(),
                kind,
                phase,
                impulse: 0.,
                speed: 0.,
            });
        }
        vm.tick_at(1., 1., &mut effects);
        assert!(effects.is_empty());
        assert_eq!(vm.variables().globals["flowers"], Evaluated::Number(0.));
        vm.fire(enter(&ids, "pickup/orchard"));
        vm.fire(enter(&ids, "pickup/orchard"));
        vm.tick_at(2., 2., &mut effects);
        assert_eq!(vm.variables().globals["flowers"], Evaluated::Number(1.));
        assert_eq!(
            effects
                .iter()
                .filter(|e| matches!(e, Effect::DeleteActor { .. }))
                .count(),
            7
        );
    }

    #[test]
    fn no_flowers_requires_only_the_bell() {
        let mut spec = Spec::default();
        spec.required = 0;
        spec.pickups.clear();
        spec.protected.clear();
        for link in &mut spec.links {
            link.gate = false;
        }
        let (project, ids) = garden(&spec);
        let mut vm = play(&project);
        assert_eq!(vm.variables().globals["finished"], Evaluated::Number(0.));
        vm.fire(enter(&ids, "bell"));
        vm.tick_at(1., 1., &mut Vec::new());
        assert_eq!(vm.variables().globals["finished"], Evaluated::Number(1.));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn editable_renamed_actor_and_instruction_ids_survive_reopening() {
        use crate::project::{read_project_dir, save_project};
        let spec = Spec::default();
        let (mut project, ids) = garden(&spec);
        project.actor_mut(&ids["player"]).unwrap().name = "Scout".into();
        let dir = tempfile::tempdir().unwrap();
        save_project(&project, dir.path()).unwrap();
        let reopened = read_project_dir(dir.path()).unwrap();
        verify(&spec, &reopened, &ids).unwrap();
        assert_eq!(reopened.actor(&ids["player"]).unwrap().name, "Scout");
        for id in ids.values() {
            assert_eq!(
                serde_json::to_value(&reopened.actor(id).unwrap().graph).unwrap(),
                serde_json::to_value(&project.actor(id).unwrap().graph).unwrap()
            );
        }
    }

    #[test]
    fn a_parent_offset_cannot_hide_a_cue_after_loading() {
        let spec = Spec::default();
        let (mut project, ids) = garden(&spec);
        let role = "art/pickup/orchard/petal 1";
        let id = &ids[role];
        let [x, y] = PETALS[0];
        project
            .actor_mut(id)
            .unwrap()
            .components
            .set_parent_offset(Some([x, y, -1.]));
        verify(&spec, &project, &ids).unwrap();
        project
            .actor_mut(id)
            .unwrap()
            .components
            .set_parent_offset(Some([0., 0., -32.]));
        let issue = verify(&spec, &project, &ids).unwrap_err();
        assert_eq!(issue.subject, role);
        assert_eq!(issue.status, Status::Unknown);
    }

    #[test]
    fn required_access_uses_the_resolved_keys_and_the_lowered_game_labels() {
        let mut spec = Spec {
            intent: Some(Default::default()),
            ..Spec::default()
        };
        let (project, ids) = garden(&spec);
        let access = verify(&spec, &project, &ids).unwrap();
        assert_eq!(access.keyboard.len(), 9);
        assert_eq!(access.keyboard["w"], [0, 1]);
        assert_eq!(access.keyboard["left arrow"], [-1, 0]);
        assert_eq!(access.keyboard["h"], [0, 0]);
        assert_eq!(access.text_cues["goal"], "Pick 1 flower to open the gate.");
        assert_eq!(access.text_cues["progress"], "Flowers 0 of 1");
        assert_eq!(access.text_cues["controls"], "Move with WASD or arrow keys");
        assert_eq!(access.text_cues["hint"], "Press H for exits");
        spec.intent.as_mut().unwrap().keyboard = false;
        let text = verify(&spec, &project, &ids).unwrap();
        assert!(text.keyboard.is_empty());
        assert_eq!(text.text_cues, access.text_cues);
        spec.intent = None;
        assert_eq!(
            verify(&spec, &project, &ids).unwrap(),
            AccessChecks::default()
        );
    }

    #[test]
    fn directions_need_a_free_key_correct_text_and_the_original_reader() {
        let spec = Spec::default();
        let (project, ids) = garden(&spec);
        let mut moved = project.clone();
        moved
            .settings
            .input
            .find_mut("Move")
            .unwrap()
            .composite
            .as_mut()
            .unwrap()
            .left
            .push(crate::input::InputBinding::Key { key: "h".into() });
        assert_eq!(verify(&spec, &moved, &ids).unwrap_err().subject, "Move");

        let mut changed = project.clone();
        changed
            .globals
            .iter_mut()
            .find(|v| v.name == "Exits in entry")
            .unwrap()
            .value = Evaluated::Text("Gate up.".into());
        assert_eq!(
            verify(&spec, &changed, &ids).unwrap_err().status,
            Status::Unknown
        );

        let mut missing = project;
        missing
            .actor_mut(&ids["player"])
            .unwrap()
            .graph
            .strands
            .pop();
        assert_eq!(
            verify(&spec, &missing, &ids).unwrap_err().status,
            Status::Unknown
        );
    }

    #[test]
    fn edited_blocks_and_missing_cues_do_not_inherit_evidence() {
        let spec = Spec::default();
        let (project, ids) = garden(&spec);
        let reject = |edit: fn(&mut Project, &Ids), status: Status| {
            let mut modified = project.clone();
            edit(&mut modified, &ids);
            let snapshot = serde_json::to_value(&modified).unwrap();
            let issue = verify(&spec, &modified, &ids).unwrap_err();
            assert_eq!(issue.status, status, "{issue}");
            assert_eq!(serde_json::to_value(&modified).unwrap(), snapshot);
        };
        reject(
            |p, ids| {
                p.actor_mut(&ids["art/gate/bell/entry/keyhole"])
                    .unwrap()
                    .components
                    .set_visual(circle(INK, 3.5));
            },
            Status::Unknown,
        );
        reject(
            |p, ids| {
                let gate = p.actor_mut(&ids["gate/bell/entry"]).unwrap();
                gate.graph.strands_mut().next().unwrap().instructions[2].kind = K::DeleteActor {
                    target: Value::text(ids["player"].clone()),
                };
            },
            Status::Unknown,
        );
        reject(
            |p, ids| {
                let gate = p.actor_mut(&ids["gate/bell/entry"]).unwrap();
                gate.graph.strands_mut().next().unwrap().instructions[1].kind = K::WaitUntil {
                    condition: threshold(0),
                };
            },
            Status::Unknown,
        );
        reject(
            |p, ids| {
                let flower = p.actor_mut(&ids["pickup/orchard"]).unwrap();
                flower.graph.strands_mut().next().unwrap().instructions[3].kind = K::DeleteActor {
                    target: Value::text(ids["gate/bell/entry"].clone()),
                };
            },
            Status::Unknown,
        );
        reject(
            |p, ids| {
                p.actor_mut(&ids["bell"])
                    .unwrap()
                    .graph
                    .variables
                    .push(VariableDef {
                        name: "flowers".into(),
                        value: Evaluated::Number(99.),
                    });
            },
            Status::Unknown,
        );
        reject(
            |p, ids| {
                p.actor_mut(&ids["art/player/scarf"])
                    .unwrap()
                    .components
                    .set_visual(rect("#000000", 2000., 2000.));
            },
            Status::Unknown,
        );
        reject(
            |p, ids| {
                p.actor_mut(&ids["player"])
                    .unwrap()
                    .components
                    .placement_mut()
                    .position[2] = -100.;
            },
            Status::Unknown,
        );
        reject(
            |p, ids| p.actor_mut(&ids["bell"]).unwrap().name = ids["player"].to_ascii_uppercase(),
            Status::Invalid,
        );
        reject(
            |p, _| {
                p.settings
                    .input
                    .find_mut("Move")
                    .unwrap()
                    .composite
                    .as_mut()
                    .unwrap()
                    .up
                    .clear()
            },
            Status::Invalid,
        );
        reject(
            |p, ids| {
                p.actor_mut(&ids["bell"])
                    .unwrap()
                    .components
                    .set_visible(false)
            },
            Status::Unknown,
        );
        reject(
            |p, _| p.settings.input.find_mut("Move").unwrap().name = "move".into(),
            Status::Invalid,
        );
        reject(|p, _| p.world.camera.zoom = 100., Status::Unknown);
        reject(|p, _| p.world.post.grading.gain = [0.; 3], Status::Unknown);
        reject(
            |p, _| {
                p.add_actor(at("Curtain", rect("#EC7656", 2000., 2000.), [0.; 2], 0.));
            },
            Status::Unknown,
        );
        reject(
            |p, _| p.world.post2d.palette = vec!["#000000".into()],
            Status::Unknown,
        );
        reject(
            |p, _| {
                p.add_actor(at("Curtain", rect("#000000", 2000., 2000.), [0.; 2], 90.));
            },
            Status::Unknown,
        );
        reject(
            |p, _| {
                p.world.camera2d.bounds = Some(crate::camera2d::Bounds {
                    min: [10000.; 2],
                    max: [10100.; 2],
                })
            },
            Status::Unknown,
        );
        reject(
            |p, _| p.world.interface.nodes[0].children[0].access.role = Some(UiRole::Decoration),
            Status::Unknown,
        );
    }
}
