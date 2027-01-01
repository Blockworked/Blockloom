use super::{Command, Kind::*, Page, Setting};
use blockloom_core::{
    multiplayer::{MultiplayerSettings, cohort::Arena},
    project::Project,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const SERVER: &str = "Authoritative";

fn settings(project: &Value) -> Value {
    if project["multiplayer"].is_null() {
        json!(MultiplayerSettings::default())
    } else {
        project["multiplayer"].clone()
    }
}

fn profile(settings: &Value) -> &str {
    settings["cohort"]["profile"].as_str().unwrap_or(SERVER)
}

pub(super) fn page(project: &Value) -> Page {
    let lan = settings(project);
    let arena = if lan["cohort"].is_null() {
        json!(Arena::default())
    } else {
        lan["cohort"]["arena"].clone()
    };
    let mut page = Page::new(
        "multiplayer",
        "Multiplayer",
        "Changes apply the next time you play. Use port 0 for a free port. Announcing lets anyone on your local network find and join your game.",
        vec![
            Setting::new(
                "profile",
                "Simulation profile",
                Choice(vec![
                    (SERVER.into(), "Server authoritative".into()),
                    ("Confirmed".into(), "Confirmed arena".into()),
                    ("Rollback".into(), "Rollback arena".into()),
                ]),
                &json!(profile(&lan)),
            ),
            Setting::new(
                "enabled",
                "LAN multiplayer",
                Toggle,
                &json!(lan["cohort"].is_null() && lan["enabled"] == true),
            ),
            Setting::new(
                "max_guests",
                "Guest limit",
                Integer(1, 16),
                &lan["max_guests"],
            ),
            Setting::new("port", "Port", Integer(0, 65535), &lan["port"]),
            Setting::new("announce", "Announce on LAN", Toggle, &lan["announce"]),
            Setting::new(
                "hide_touch_menu",
                "Hide built-in multiplayer menu",
                Toggle,
                &json!(lan["hide_touch_menu"] == true),
            ),
            Setting::new("target", "Stars to win", Integer(1, 20), &arena["target"]),
            Setting::new(
                "cooperative",
                "Cooperative play",
                Toggle,
                &arena["cooperative"],
            ),
            Setting::new(
                "gate_period",
                "Gate step (ticks)",
                Integer(1, 600),
                &arena["gate_period"],
            ),
            Setting::new("seed", "Star seed", Unsigned, &arena["seed"]),
            Setting::new(
                "sluice_ticks",
                "Fill ticks (0 for instant pads)",
                Integer(0, 90),
                &json!(arena["sluice_ticks"].as_u64().unwrap_or(0)),
            ),
            Setting::new("rows", "Arena layout", ArenaLayout, &arena["rows"]),
        ],
    );
    page.search.push_str(
        " server authoritative deterministic confirmed rollback arena prediction relay pressure pad barrier sluice pump water",
    );
    page
}

pub(super) fn layout_rows(text: &str) -> Result<Value, String> {
    let rows: Vec<_> = text.lines().take(14).collect();
    if !(5..=13).contains(&rows.len()) {
        return Err("Arena layout: use 5 to 13 lines, one per row.".into());
    }
    let width = rows[0].len();
    if !(5..=21).contains(&width) {
        return Err("Arena row 1: use 5 to 21 cells.".into());
    }
    for (index, row) in rows.iter().enumerate() {
        if row.len() != width {
            return Err(format!("Arena row {}: enter {width} cells.", index + 1));
        }
    }
    Ok(json!(rows))
}

#[derive(Clone, Copy)]
pub enum Layout {
    StarFerry,
    Relay,
    Restore,
}

impl Page {
    fn profile(&self) -> Option<&Setting> {
        if self.group != "multiplayer" {
            return None;
        }
        self.fields.iter().find(|field| field.key == "profile")
    }

    pub(super) fn multiplayer_visible(&self, key: &str) -> bool {
        let Some(profile) = self.profile() else {
            return true;
        };
        match key {
            "profile" => true,
            "target" | "cooperative" | "gate_period" | "seed" | "rows" | "sluice_ticks" => {
                profile.draft != SERVER
            }
            _ => profile.draft == SERVER,
        }
    }

    pub fn draft_layout(&mut self, preset: Layout) {
        if self.group != "multiplayer" || !self.visible("rows") {
            return;
        }
        let source = match preset {
            Layout::StarFerry => Some(Arena::default()),
            Layout::Relay => Some(Arena::relay()),
            Layout::Restore => None,
        };
        for field in &mut self.fields {
            field.draft = match (field.key.as_str(), &source) {
                ("rows", Some(layout)) => layout.rows.join("\n"),
                ("cooperative", Some(layout)) => layout.cooperative.to_string(),
                ("sluice_ticks", Some(layout)) if !layout.has_pads() => "0".into(),
                ("rows" | "cooperative" | "sluice_ticks", None) => field.initial.clone(),
                _ => continue,
            };
        }
    }

    pub fn display_note(&self) -> String {
        let Some(profile) = self.profile() else {
            return self.note.into();
        };
        let behavior = match profile.draft.as_str() {
            "Confirmed" => "Both players wait for confirmed ticks.",
            "Rollback" => "Each player predicts local moves and replays corrections.",
            _ if profile.initial != SERVER => {
                return format!(
                    "Applying removes the saved arena. LAN stays off unless you enable it. {}",
                    self.note
                );
            }
            _ => return self.note.into(),
        };
        format!(
            "{behavior} Use one empty 2D scene at 60 Hz without game systems or plugins. On Linux x64, save and press Play to open two local windows. Build and LAN announcements are unavailable."
        )
    }
}

pub(super) fn command(
    page: &Page,
    project: &Value,
    mut changes: BTreeMap<String, Value>,
) -> Result<Command, String> {
    let mut next = settings(project);
    let selected = page.profile().unwrap();
    if selected.initial != profile(&next) {
        return Err("Multiplayer profile changed: reopen Project settings.".into());
    }
    if selected.initial != SERVER
        && page
            .fields
            .iter()
            .zip(self::page(project).fields)
            .any(|(draft, current)| draft.initial != current.initial)
    {
        return Err("The saved arena changed: reopen Project settings before editing.".into());
    }
    changes.remove("profile");
    let dest = if selected.draft == SERVER {
        if selected.initial != SERVER {
            next["enabled"] = json!(false);
            next["cohort"] = Value::Null;
        }
        &mut next
    } else {
        next["enabled"] = json!(true);
        if next["cohort"].is_null() {
            next["cohort"]["arena"] = json!(Arena::default());
        }
        next["cohort"]["profile"] = json!(selected.draft);
        &mut next["cohort"]["arena"]
    };
    for (key, value) in changes {
        dest[key] = value;
    }
    let parsed: MultiplayerSettings = serde_json::from_value(next).map_err(|e| e.to_string())?;
    if let Some(rules) = &parsed.cohort {
        // Frontend scene summaries omit actors. The active list lives at project level.
        if project["actors"]
            .as_array()
            .is_some_and(|actors| !actors.is_empty())
        {
            return Err(
                "An arena needs an empty scene: remove the actors or use a new 2D project.".into(),
            );
        }
        let current = Project::deserialize(project).map_err(|e| e.to_string())?;
        rules.validate_project(&current)?;
    }
    Ok(("set_multiplayer", json!({"settings":parsed})))
}

// Apply dispatches pages separately. A later page must not invalidate a new arena.
pub fn check_batch(project: &Value, running: bool, commands: &[Command]) -> Result<(), String> {
    let change = commands.iter().find(|(name, _)| *name == "set_multiplayer");
    let active = !project["multiplayer"]["cohort"].is_null();
    let arena = change.map_or(active, |(_, args)| !args["settings"]["cohort"].is_null());
    if running && change.is_some() && (arena || active) {
        return Err("Cannot change arena rules during Play: stop playback first.".into());
    }
    if !arena {
        return Ok(());
    }
    for (name, args) in commands {
        let conflict = match *name {
            "set_property" if args["target"] == "world" => {
                args["path"] == "fixed_rate" && args["value"].as_f64() != Some(60.)
                    || args["path"] == "mode" && args["value"] != "TwoD"
            }
            "set_workbench" => args["settings"]["mode"] != "Off",
            "create_system" => true,
            _ => false,
        };
        if conflict {
            return Err("Incompatible arena settings: keep 2D at 60 Hz, turn Workbench off and remove game systems.".into());
        }
    }
    Ok(())
}
