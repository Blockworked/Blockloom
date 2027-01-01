//! Lower key handlers to a closed input table. No script or VM state survives a keypress.

use super::{Scenario, Spec};
use crate::blocks::{Instruction, InstructionKind as K, Strand};
use crate::project::{Actor, Project};
use crate::scene::Mode;
use crate::value::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// Built-in controls always remain available even when a project adds shortcuts.
pub fn shortcut(key: char) -> bool {
    key.is_ascii_lowercase() && !"cdfhinpstx".contains(key)
}

pub const FACTS: &[&str] = &["bridge_intact", "cart_delivered", "depot_full"];
pub const ACTIONS: &[&str] = &["left", "right", "cut", "advance"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Binding {
    Command(String),
    Scene(super::scene::Input),
    Decision {
        fact: String,
        yes: String,
        no: String,
    },
}

impl Binding {
    pub fn command(&self) -> Option<&str> {
        match self {
            Self::Command(cmd) => Some(cmd),
            Self::Decision { .. } | Self::Scene(_) => None,
        }
    }
}

pub const COMMANDS: &[&str] = &[
    "save",
    "fork",
    "switch",
    "previous_point",
    "next_point",
    "delete",
    "archive",
    "import",
    "evidence",
    "close",
    "left",
    "right",
    "cut",
    "advance",
    "bind",
    "depart",
    "ready",
    "activate",
    "acknowledge",
    "cancel",
    "spend",
];

pub fn create(name: &str, spec: Spec) -> Result<Project, String> {
    if spec.scenario == Scenario::Scene {
        return Err("Authored scene: enable checkpoints on an existing 2D project".into());
    }
    let mut project = Project::starter(name, Mode::TwoD);
    let mut actor = Actor::blank("Controls", Mode::TwoD);
    for (key, command) in [("q", "save"), ("w", "fork"), ("e", "switch")] {
        bind(
            &mut actor,
            "checkpoint",
            key,
            "checkpoint_command",
            &[command],
        );
    }
    if spec.scenario == Scenario::Supply {
        bind(
            &mut actor,
            "checkpoint",
            "v",
            "checkpoint_decision",
            &["bridge_intact", "advance", "left"],
        );
    }
    project.actors = vec![actor];
    project.checkpoint = Some(spec);
    validate(&project)?;
    Ok(project)
}

fn bind(actor: &mut Actor, namespace: &str, key: &str, verb: &str, args: &[&str]) {
    let y = 24 + 150 * actor.graph.strands.len() as i32;
    let mut strand = Strand::with_instructions(
        24,
        y,
        vec![
            Instruction::new(K::WhenKeyPressed { key: key.into() }),
            Instruction::new(K::Verb {
                verb: verb.into(),
                args: args.iter().map(|arg| Value::text(*arg)).collect(),
            }),
        ],
    );
    strand.id = format!("{namespace}-{key}");
    for (i, instruction) in strand.instructions.iter_mut().enumerate() {
        instruction.id = format!("{}-{i}", strand.id);
    }
    actor.push_strand(strand);
}

pub fn validate(project: &Project) -> Result<(), String> {
    bindings(project).map(drop)
}

pub fn bindings(project: &Project) -> Result<BTreeMap<String, Binding>, String> {
    let spec = project
        .checkpoint
        .as_ref()
        .ok_or("Missing checkpoint rules: create a checkpoint room")?;
    if !spec.archive && (spec.import || spec.export_archive) {
        return Err(
            "Archive is off: enable it before allowing observation import or export".into(),
        );
    }
    if !uuid::Uuid::parse_str(&project.id).is_ok_and(|id| id.simple().to_string() == project.id)
        || project.scenes.len() != 1
        || project.active_scene != project.scenes[0].id
        || project.default_scene != project.active_scene
        || project.world != Project::starter("", Mode::TwoD).world
        || project.physics != Default::default()
        || project.settings != crate::settings::GameSettings::starter()
        || project.localization != Default::default()
        || project.android != Default::default()
        || project.multiplayer != Default::default()
        || project.workbench != Default::default()
        || !project.plugin_resources.is_empty()
        || project.living != Default::default()
        || project.simulation.is_some()
        || !project.globals.is_empty()
        || !project.global_lists.is_empty()
        || !project.global_dicts.is_empty()
    {
        return Err("Unsupported room state: use one stock 2D scene without physics, variables, plugins or other simulations".into());
    }
    if spec.scenario == Scenario::Scene {
        return super::scene::bindings(project, spec);
    }
    if let [system] = project.systems.as_slice() {
        if !system.enabled
            || !system.scenes.is_empty()
            || system.id.is_empty()
            || !system
                .path
                .strip_prefix("assets/scripts/")
                .and_then(|p| p.strip_suffix(".rs"))
                .is_some_and(|name| {
                    !name.is_empty()
                        && name
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                })
        {
            return Err(
                "Unsupported input system: enable one project-wide Rust file under assets/scripts"
                    .into(),
            );
        }
    } else if !project.systems.is_empty() {
        return Err("Multiple systems: keep at most one input script".into());
    }
    let [actor] = project.actors.as_slice() else {
        return Err("Unsupported actor count: keep only the Controls actor".into());
    };
    let graph = &actor.graph;
    if actor.id.is_empty()
        || actor.components != Actor::blank("", Mode::TwoD).components
        || !graph.variables.is_empty()
        || !graph.lists.is_empty()
        || !graph.dicts.is_empty()
        || !graph.block_defs.is_empty()
        || !graph.floating_values.is_empty()
    {
        return Err(
            "Unsupported Controls state: keep the original components and only key handlers".into(),
        );
    }
    let invalid = "Unsupported strand: follow a single letter key press with one literal checkpoint command or decision";
    let mut keys = BTreeMap::new();
    let mut ids = std::collections::HashSet::new();
    for strand in &graph.strands {
        if strand.id.is_empty()
            || !ids.insert(&strand.id)
            || strand
                .instructions
                .iter()
                .any(|i| i.id.is_empty() || !ids.insert(&i.id))
        {
            return Err("Duplicate or missing block identity: recreate the key handler".into());
        }
        if strand.instructions.len() != 2 {
            return Err(invalid.into());
        }
        let (hat, call) = (&strand.instructions[0], &strand.instructions[1]);
        let K::WhenKeyPressed { key } = &hat.kind else {
            return Err(invalid.into());
        };
        let K::Verb { verb, args } = &call.kind else {
            return Err(invalid.into());
        };
        if key.len() != 1 || !key.as_bytes()[0].is_ascii_lowercase() {
            return Err(invalid.into());
        }
        if !shortcut(char::from(key.as_bytes()[0])) {
            return Err(format!(
                "Key {key} is reserved: use a free letter outside C D F H I N P S T X"
            ));
        }
        let binding = match (verb.as_str(), args.as_slice()) {
            ("checkpoint_command", [Value::Text { value }])
                if COMMANDS.contains(&value.as_str()) =>
            {
                if value == "advance" && spec.scenario != Scenario::Supply {
                    return Err("No shipments: use advance in a Supply room".into());
                }
                Binding::Command(value.clone())
            }
            (
                "checkpoint_decision",
                [
                    Value::Text { value: fact },
                    Value::Text { value: yes },
                    Value::Text { value: no },
                ],
            ) if FACTS.contains(&fact.as_str())
                && ACTIONS.contains(&yes.as_str())
                && ACTIONS.contains(&no.as_str()) =>
            {
                if spec.scenario != Scenario::Supply
                    && (fact == "depot_full" || yes == "advance" || no == "advance")
                {
                    return Err("No depot: use shipment facts and actions in a Supply room".into());
                }
                Binding::Decision {
                    fact: fact.clone(),
                    yes: yes.clone(),
                    no: no.clone(),
                }
            }
            _ => return Err(invalid.into()),
        };
        if keys.insert(key.clone(), binding).is_some() {
            return Err(format!("Duplicate key {key}: use a different letter"));
        }
    }
    Ok(keys)
}

/// The one supported system is a straight-line Rust input binding. Reject residual code.
pub fn prepare(project: &Project, dir: &Path) -> Result<Project, String> {
    validate(project)?;
    if project.actors.is_empty() {
        return Err("Empty scene: add a square or ball before Play or Build".into());
    }
    let mut prepared = project.clone();
    if let Some(system) = prepared.systems.pop() {
        let path = dir.join(system.path);
        let invalid = "Unsupported checkpoint script: use a literal Event::Key handler with a checkpoint command or decision";
        for part in [dir.join("assets"), dir.join("assets/scripts"), path.clone()] {
            let meta = part
                .symlink_metadata()
                .map_err(|e| format!("Missing input script ({e}): restore it"))?;
            if meta.is_symlink() || (part == path && (!meta.is_file() || meta.len() > 4096)) {
                return Err(invalid.into());
            }
        }
        let source = std::fs::read_to_string(path).map_err(|_| invalid)?;
        let lines = source
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with("//"))
            .collect::<Vec<_>>();
        let [
            "use blockloom::*;",
            "fn event(game: &System, event: &Event) {",
            "if let Event::Key(key) = event {",
            actions @ ..,
            "}",
            "}",
            "blockloom::export_system!(event = event);",
        ] = lines.as_slice()
        else {
            return Err(invalid.into());
        };
        if actions.is_empty() {
            return Err(invalid.into());
        }
        let body = actions.join(" ");
        for action in body.split_inclusive(" }") {
            let (key, call) = action
                .trim()
                .strip_prefix(r#"if key == ""#)
                .and_then(|s| s.strip_suffix(r#""); }"#))
                .and_then(|s| s.split_once(r#"" { game."#))
                .ok_or(invalid)?;
            let (verb, values) = call.split_once(r#"(""#).ok_or(invalid)?;
            let args = values.split(r#"", ""#).collect::<Vec<_>>();
            // A remapped starter keeps its block IDs even when the script takes its old key.
            bind(
                &mut prepared.actors[0],
                "checkpoint-script",
                key,
                verb,
                &args,
            );
        }
        validate(&prepared)?;
    }
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decisions_require_a_known_fact_and_two_safe_local_actions() {
        let supply = create(
            "Freight",
            Spec {
                scenario: Scenario::Supply,
                ..Spec::default()
            },
        )
        .unwrap();
        assert!(matches!(
            bindings(&supply).unwrap()["v"],
            Binding::Decision { .. }
        ));
        for args in [
            ["unknown", "left", "right"],
            ["bridge_intact", "spend", "right"],
            ["cart_delivered", "left", "bind"],
            ["depot_full", "left", "right"],
            ["bridge_intact", "advance", "right"],
        ] {
            let mut room = create("Post", Spec::default()).unwrap();
            bind(
                &mut room.actors[0],
                "checkpoint",
                "v",
                "checkpoint_decision",
                &args,
            );
            assert!(validate(&room).is_err(), "{args:?}");
        }
    }

    #[test]
    fn checkpoint_room_blocks_and_key_script_compile_to_the_same_table() {
        let mut p = create("Crossing", Spec::default()).unwrap();
        assert_eq!(bindings(&p).unwrap()["q"].command(), Some("save"));
        let temp = tempfile::tempdir().unwrap();
        let file = "assets/scripts/controls.rs";
        p.systems
            .push(crate::systems::GameSystem::new("controls", file));
        std::fs::create_dir_all(temp.path().join("assets/scripts")).unwrap();
        let source = r#"use blockloom::*;
fn event(game: &System, event: &Event) {
    if let Event::Key(key) = event {
        if key == "j" { game.checkpoint_command("save"); }
        if key == "v" { game.checkpoint_decision("cart_delivered", "left", "right"); }
    }
}
blockloom::export_system!(event = event);"#;
        std::fs::write(temp.path().join(file), source).unwrap();
        let ready = prepare(&p, temp.path()).unwrap();
        assert!(ready.systems.is_empty());
        assert_eq!(bindings(&ready).unwrap()["j"].command(), Some("save"));
        assert_eq!(
            bindings(&ready).unwrap()["v"],
            Binding::Decision {
                fact: "cart_delivered".into(),
                yes: "left".into(),
                no: "right".into(),
            }
        );
        let multiline = source
            .replace("{ game.", "{\n            game.")
            .replace("; }", ";\n        }");
        std::fs::write(temp.path().join(file), &multiline).unwrap();
        assert_eq!(prepare(&p, temp.path()).unwrap(), ready);
        let mut remapped = p.clone();
        let strand = std::sync::Arc::make_mut(&mut remapped.actors[0].graph.strands[1]);
        strand.instructions[0].kind = K::WhenKeyPressed { key: "b".into() };
        std::fs::write(temp.path().join(file), source.replace("\"j\"", "\"w\"")).unwrap();
        assert!(prepare(&p, temp.path()).is_err());
        let lowered = prepare(&remapped, temp.path()).unwrap();
        assert_eq!(lowered, prepare(&remapped, temp.path()).unwrap());
        let inputs = bindings(&lowered).unwrap();
        assert_eq!(inputs["b"].command(), Some("fork"));
        assert_eq!(inputs["w"].command(), Some("save"));
        assert_eq!(remapped.actors[0].graph.strands[1].id, "checkpoint-w");
        for bad in [
            source.replace("\"j\"", "\"s\""),
            source.replace("\"j\"", "\"q\""),
            source.replace("cart_delivered", "invented"),
            source.replace("left", "spend"),
            source.replace("save", "other"),
            format!("{source}\nfn tick() {{}}"),
        ] {
            std::fs::write(temp.path().join(file), bad).unwrap();
            assert!(prepare(&p, temp.path()).is_err());
        }
        p.create_global("money").unwrap();
        assert!(validate(&p).is_err());
    }
}
