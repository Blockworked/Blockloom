//! Package operations are frozen at preview time. A review never reads live text fields.
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn rows(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub(super) fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub(super) fn names(value: &Value) -> String {
    rows(value)
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Change {
    Install {
        source: String,
        id: String,
        package: Option<Value>,
    },
    Update(Option<String>),
    Remove(String),
    Sync,
    Undo,
}

impl Change {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Install { .. } => "Install",
            Self::Update(Some(_)) => "Update",
            Self::Update(None) => "Update all",
            Self::Remove(_) => "Remove",
            Self::Sync => "Sync packages",
            Self::Undo => "Undo last change",
        }
    }

    pub(super) fn command(&self, preview: bool) -> (&'static str, Value) {
        match self {
            Self::Install { source, id, .. } => (
                "plugin_install",
                json!({"id":id,"source":source,"dryRun":preview}),
            ),
            Self::Remove(id) => ("plugin_remove", json!({"id":id,"dryRun":preview})),
            Self::Update(id) => (
                "plugin_update",
                json!({"ids":id.iter().collect::<Vec<_>>(),"dryRun":preview}),
            ),
            Self::Sync => ("plugin_sync", json!({"dryRun":preview})),
            Self::Undo => {
                assert!(!preview, "rollback has no dry run");
                ("plugin_rollback", json!({}))
            }
        }
    }

    pub(super) fn description(&self) -> String {
        match self {
            Self::Install {source, id, ..} => format!("Install {id} from {}", if source.is_empty() {"the project registries"} else {source}),
            Self::Update(Some(id)) => format!("Update {id}"),
            Self::Remove(id) => format!("Remove {id}"),
            Self::Update(None) => "Update all project packages and dependencies".into(),
            Self::Sync => "Restore the packages listed in the project lockfile.".into(),
            Self::Undo => "Restore the project’s plugin files from before the last change. This also changes which plugins load.".into(),
        }
    }
}

#[derive(Debug)]
pub(super) enum Request {
    Record(super::records::Change),
    Panel(super::panels::Call),
    Create(super::create::NewPlugin),
    List,
    Check,
    Commands,
    Diagnostics,
    Inspect {
        path: String,
        confirm: Option<Change>,
    },
    Preview(Change),
    Apply(Change),
    /// Save a board's draft over its file.
    WriteText {
        board: String,
        path: String,
        text: String,
    },
}

impl Request {
    pub(super) fn current(&self, state: &Value) -> bool {
        match self {
            Self::Record(change) => change.current(state),
            Self::Panel(call) => call.current(state),
            _ => true,
        }
    }

    pub(super) fn command(&self) -> (&'static str, Value) {
        match self {
            Self::Record(change) => change.command(),
            Self::Panel(call) => call.command(),
            Self::Create(plugin) => plugin.command(),
            Self::List => ("plugin_list", json!({})),
            Self::Check => ("plugin_check", json!({})),
            Self::Commands => ("plugin_commands", json!({})),
            Self::Diagnostics => ("plugin_diagnostics", json!({})),
            Self::Inspect { path, .. } => ("plugin_inspect", json!({"path":path})),
            Self::Preview(change) => change.command(true),
            Self::Apply(change) => change.command(false),
            Self::WriteText { path, text, .. } => {
                ("write_text_asset", json!({"path": path, "text": text}))
            }
        }
    }

    pub(super) fn add(dir: &Path, source: &str, id: &str) -> Result<Self, String> {
        let source = source.trim();
        let id = id.trim();
        if source.is_empty()
            || ["registry:", "archive:", "git:"]
                .iter()
                .any(|prefix| source.starts_with(prefix))
        {
            if id.is_empty() {
                return Err("Choose a package folder or enter the plugin ID.".into());
            }
            return Ok(Self::Preview(Change::Install {
                id: id.into(),
                source: source.into(),
                package: None,
            }));
        }
        let path = source.strip_prefix("path:").unwrap_or(source);
        if path.trim().is_empty() {
            return Err("Choose a folder containing plugin.json.".into());
        }
        let path = dir.join(path);
        let path = path
            .to_str()
            .ok_or("Choose a package folder with a UTF-8 path.")?;
        Ok(Self::Inspect {
            path: path.into(),
            confirm: None,
        })
    }

    pub(super) fn confirm(change: Change) -> Self {
        if let Change::Install {
            package: Some(package),
            ..
        } = &change
            && let Some(path) = text(&package["source"]).strip_prefix("path:")
        {
            return Self::Inspect {
                path: path.to_owned(),
                confirm: Some(change),
            };
        }
        Self::Apply(change)
    }
}

pub(super) fn inspected(
    dir: &Path,
    path: String,
    result: Value,
    confirm: Option<Change>,
) -> Result<Request, String> {
    let id = text(&result["id"]);
    if id.is_empty()
        || text(&result["version"]).is_empty()
        || result["source"] != format!("path:{path}")
    {
        return Err("The package details are incomplete. Choose a verified package folder.".into());
    }
    // A package in the project must keep working after the folder moves.
    let source = Path::new(&path)
        .strip_prefix(dir)
        .ok()
        .and_then(Path::to_str)
        .filter(|relative| !relative.is_empty())
        .unwrap_or(&path);
    let change = Change::Install {
        source: format!("path:{source}"),
        id: id.into(),
        package: Some(result),
    };
    match confirm {
        None => Ok(Request::Preview(change)),
        Some(before) if before == change => Ok(Request::Apply(change)),
        Some(_) => Err("The package changed. Preview it again before installing.".into()),
    }
}

pub(super) fn changes(result: &Value) -> Vec<String> {
    let mut lines: Vec<_> = rows(&result["changes"])
        .iter()
        .map(|item| {
            let id = text(&item["id"]);
            let version = text(&item["version"]);
            match text(&item["change"]) {
                "added" => format!("+ {id} {version}"),
                "removed" => format!("- {id} {version}"),
                _ => format!("{id}   {} → {}", text(&item["from"]), text(&item["to"])),
            }
        })
        .collect();
    if lines.is_empty() {
        lines.push("No package version changes.".into());
    }
    lines
}

pub(super) fn issue(row: &Value) -> String {
    let why = match text(&row["status"]) {
        "missing" => format!("Missing plugin. {}", text(&row["reason"])),
        "unknown_type" => "This type is no longer available.".into(),
        "needs_migration" => format!(
            "Migrate schema {} to {} with plugin-migrate.",
            row["from"], row["to"]
        ),
        "schema_too_new" => format!(
            "Schema {} needs a newer plugin. This version supports {}.",
            row["found"], row["supported"]
        ),
        "invalid" => "The data does not match the plugin schema.".into(),
        reason => reason.into(),
    };
    format!(
        "{} ({})   {why}",
        text(&row["record"]),
        text(&row["location"])
    )
}

pub(super) fn diagnostics(value: &Value) -> Vec<String> {
    let mut output = vec![];
    for (key, side) in [("editor", "Editor"), ("runtime", "Game")] {
        let Some(entries) = value[key]["plugins"].as_object() else {
            continue;
        };
        for (id, data) in entries {
            let total = data["totalMs"].as_f64().unwrap_or_default();
            let errors = data["errors"].as_u64().unwrap_or_default();
            let mut line = format!("{side} · {id}   {total:.1} ms in calls, {errors} errors");
            if let Some((op, ms, count)) = data["calls"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(op, call)| {
                    Some((op, call["maxMs"].as_f64()?, call["count"].as_u64()?))
                })
                .max_by(|a, b| a.1.total_cmp(&b.1))
            {
                line.push_str(&format!("\nSlowest   {op}   {ms:.2} ms over {count} calls"));
            }
            for (name, number) in data["counters"].as_object().into_iter().flatten() {
                line.push_str(&format!("\n{name}   {number}"));
            }
            output.push(line);
        }
    }
    output
}
