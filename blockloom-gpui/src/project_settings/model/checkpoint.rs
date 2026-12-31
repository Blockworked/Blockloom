//! A fixed room supports permissions and one project-wide input script.
use super::{Command, Kind, Page, Setting};
use blockloom_core::systems::GameSystem;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone)]
pub(super) struct Expected {
    spec: Value,
    systems: Value,
}

pub(super) fn pages(project: &Value) -> Vec<Page> {
    let spec = &project["checkpoint"];
    let mut policy = Page::new(
        "checkpoint",
        if spec["scenario"] == "Supply" {
            "Supply checkpoints"
        } else {
            "Bridge checkpoints"
        },
        "Play opens a separate offline window. In Code, follow a single letter key press with one checkpoint command or decision. Turning off the archive also disables observation imports and archive access in builds. Player saves stay local.",
        vec![
            Setting::new(
                "archive",
                "View the archive",
                Kind::Toggle,
                &spec["archive"],
            ),
            Setting::new(
                "import",
                "Import observations",
                Kind::Toggle,
                &spec["import"],
            ),
            Setting::new(
                "export_archive",
                "Archive in builds",
                Kind::Toggle,
                &spec["export_archive"],
            ),
            Setting::new(
                "travel",
                "Travel with one item",
                Kind::Toggle,
                &spec["travel"],
            ),
        ],
    );
    let systems = &project["systems"];
    let choices = if let Some(path) = systems[0]["path"].as_str() {
        vec![
            ("keep".into(), format!("Use {path}")),
            ("detach".into(), "Detach and keep the file".into()),
        ]
    } else {
        vec![
            ("keep".into(), "Blocks only".into()),
            ("create".into(), "Create example controls.rs".into()),
            ("attach".into(), "Attach existing controls.rs".into()),
        ]
    };
    let mut input = Page::new(
        "checkpoint_script",
        "Input script",
        "Apply to create or attach assets/scripts/controls.rs in the project. Edit the file in your text editor. Keep the Rust Event::Key handler and use a different lowercase letter for each command or decision, including keys bound in Code. C D F H I N P S T X are reserved. Play and Build check every binding.",
        vec![Setting::new(
            "script",
            "Rust input",
            Kind::Choice(choices),
            &json!("keep"),
        )],
    );
    let expected = Expected {
        spec: spec.clone(),
        systems: systems.clone(),
    };
    policy.checkpoint = Some(expected.clone());
    input.checkpoint = Some(expected);
    vec![policy, input]
}

pub(super) fn command(
    page: &Page,
    project: &Value,
    changes: BTreeMap<String, Value>,
    folder: &Path,
) -> Result<Command, String> {
    let before = page
        .checkpoint
        .as_ref()
        .filter(|original| {
            original.spec == project["checkpoint"] && original.systems == project["systems"]
        })
        .ok_or("Checkpoint settings changed: reopen Project settings.")?;
    if page.group == "checkpoint_script" {
        return match changes["script"].as_str() {
            Some("create") => Ok(("create_system", json!({"id":"controls"}))),
            Some("attach") => Ok((
                "set_systems",
                json!({
                    "systems":[GameSystem::new("controls", "assets/scripts/controls.rs")]
                }),
            )),
            Some("detach") => Ok(("set_systems", json!({"systems":[]}))),
            _ => Err("Unknown script option: reopen Project settings.".into()),
        };
    }
    let mut next = before.spec.clone();
    for (key, value) in changes {
        next[key] = value;
    }
    if next["archive"] != true {
        next["import"] = false.into();
        next["export_archive"] = false.into();
    }
    Ok((
        "set_checkpoint_room",
        json!({"path":folder, "expected": before.spec, "spec":next}),
    ))
}
