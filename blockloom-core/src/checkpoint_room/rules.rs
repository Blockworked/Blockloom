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
    let mut project = Project::starter(name, Mode::TwoD);
    let mut actor = Actor::blank("Controls", Mode::TwoD);
    for (key, command) in [("q", "save"), ("w", "fork"), ("e", "switch")] {
        bind(&mut actor, key, command);
    }
    project.actors = vec![actor];
    project.checkpoint = Some(spec);
    validate(&project)?;
    Ok(project)
}

fn bind(actor: &mut Actor, key: &str, command: &str) {
    let y = 24 + 150 * actor.graph.strands.len() as i32;
    let mut strand = Strand::with_instructions(
        24,
        y,
        vec![
            Instruction::new(K::WhenKeyPressed { key: key.into() }),
            Instruction::new(K::Verb {
                verb: "checkpoint_command".into(),
                args: vec![Value::text(command)],
            }),
        ],
    );
    strand.id = format!("checkpoint-{key}");
    for (i, instruction) in strand.instructions.iter_mut().enumerate() {
        instruction.id = format!("checkpoint-{key}-{i}");
    }
    actor.push_strand(strand);
}

pub fn validate(project: &Project) -> Result<(), String> {
    bindings(project).map(drop)
}

pub fn bindings(project: &Project) -> Result<BTreeMap<String, String>, String> {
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
    let invalid =
        "Unsupported strand: follow a single letter key press with one literal checkpoint command";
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
        let [Value::Text { value }] = args.as_slice() else {
            return Err(invalid.into());
        };
        if verb != "checkpoint_command"
            || !COMMANDS.contains(&value.as_str())
            || key.len() != 1
            || !key.as_bytes()[0].is_ascii_lowercase()
        {
            return Err(invalid.into());
        }
        if !shortcut(char::from(key.as_bytes()[0])) {
            return Err(format!(
                "Key {key} is reserved: use a free letter outside C D F H I N P S T X"
            ));
        }
        if value == "advance" && spec.scenario != Scenario::Supply {
            return Err("No shipments: use advance in a Supply room".into());
        }
        if keys.insert(key.clone(), value.clone()).is_some() {
            return Err(format!("Duplicate key {key}: use a different letter"));
        }
    }
    Ok(keys)
}

/// The one supported system is a straight-line Rust input binding. Reject residual code.
pub fn prepare(project: &Project, dir: &Path) -> Result<Project, String> {
    validate(project)?;
    let mut prepared = project.clone();
    if let Some(system) = prepared.systems.pop() {
        let path = dir.join(system.path);
        let invalid = "Unsupported checkpoint script: use a literal Event::Key handler with checkpoint_command";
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
            let (key, command) = action
                .trim()
                .strip_prefix(r#"if key == ""#)
                .and_then(|s| s.strip_suffix(r#""); }"#))
                .and_then(|s| s.split_once(r#"" { game.checkpoint_command(""#))
                .ok_or(invalid)?;
            bind(&mut prepared.actors[0], key, command);
        }
        validate(&prepared)?;
    }
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_room_blocks_and_key_script_compile_to_the_same_table() {
        let mut p = create("Crossing", Spec::default()).unwrap();
        assert_eq!(bindings(&p).unwrap()["q"], "save");
        let temp = tempfile::tempdir().unwrap();
        let file = "assets/scripts/controls.rs";
        p.systems
            .push(crate::systems::GameSystem::new("controls", file));
        std::fs::create_dir_all(temp.path().join("assets/scripts")).unwrap();
        let source = r#"use blockloom::*;
fn event(game: &System, event: &Event) {
    if let Event::Key(key) = event {
        if key == "j" { game.checkpoint_command("save"); }
    }
}
blockloom::export_system!(event = event);"#;
        std::fs::write(temp.path().join(file), source).unwrap();
        let ready = prepare(&p, temp.path()).unwrap();
        assert!(ready.systems.is_empty());
        assert_eq!(bindings(&ready).unwrap()["j"], "save");
        let multiline = source
            .replace("{ game.", "{\n            game.")
            .replace("; }", ";\n        }");
        std::fs::write(temp.path().join(file), &multiline).unwrap();
        assert_eq!(prepare(&p, temp.path()).unwrap(), ready);
        for bad in [
            source.replace("\"j\"", "\"s\""),
            source.replace("\"j\"", "\"q\""),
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
