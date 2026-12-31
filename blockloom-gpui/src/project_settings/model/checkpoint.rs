//! Explicit 2D opt-in and permissions. Only fixed rooms support an input script.
use super::{Command, Kind, Page, Setting};
use blockloom_core::systems::GameSystem;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone)]
pub(super) struct Expected {
    id: Value,
    spec: Value,
    systems: Value,
}

impl Expected {
    fn read(project: &Value) -> Self {
        Self {
            id: project["id"].clone(),
            spec: project["checkpoint"].clone(),
            systems: project["systems"].clone(),
        }
    }
}

pub(super) fn enable_page(project: &Value) -> Page {
    let mut page = Page::new(
        "checkpoint_enable",
        "Checkpoints",
        "Use one 2D scene with default settings and no physics or scripts. In Empty 2D, delete Player and Ground in Actors and save. Apply this setting alone. It permanently switches this project to offline checkpoint play and clears the editor's undo history. You can then add Square or Ball actors and their blocks.",
        vec![Setting::new(
            "enable",
            "Enable offline checkpoint forks",
            Kind::Toggle,
            &json!(false),
        )],
    );
    page.checkpoint = Some(Expected::read(project));
    page
}

pub(super) fn pages(project: &Value) -> Vec<Page> {
    let spec = &project["checkpoint"];
    let scene = spec["scenario"] == "Scene";
    let mut fields = vec![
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
    ];
    if !scene {
        fields.push(Setting::new(
            "travel",
            "Travel with one item",
            Kind::Toggle,
            &spec["travel"],
        ));
    }
    let mut policy = Page::new(
        "checkpoint",
        match spec["scenario"].as_str() {
            Some("Scene") => "Checkpoints",
            Some("Supply") => "Supply checkpoints",
            _ => "Bridge checkpoints",
        },
        if scene {
            "Add a Square or Ball and select it in Actors. In Code, open Events and connect a letter key press to show, hide, set color or say. Use a different letter for each action. C D F H I N P S T X are reserved. Use the 'if recorded' block to offer a dialogue choice after importing an observation of this actor's visibility. Turning off the archive disables imports and archive access in builds."
        } else {
            "Play opens a separate offline window. In Code, follow a single letter key press with one checkpoint command or decision. Turning off the archive also disables observation imports and archive access in builds. Player saves stay local."
        },
        fields,
    );
    let expected = Expected::read(project);
    policy.checkpoint = Some(expected.clone());
    if scene {
        return vec![policy];
    }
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
            original.id == project["id"]
                && original.spec == project["checkpoint"]
                && original.systems == project["systems"]
        })
        .ok_or("Checkpoint settings changed: reopen Project settings.")?;
    if page.group == "checkpoint_enable" {
        if project["world"]["mode"] != "TwoD" || !before.spec.is_null() || changes["enable"] != true
        {
            return Err("Scene changed: reopen Project settings in a 2D project.".into());
        }
        return Ok((
            "enable_checkpoint_scene",
            json!({"path":folder, "projectId":before.id}),
        ));
    }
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
