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
    Solid(Box<super::solids::Save>),
    Create(super::create::NewPlugin),
    List,
    Check,
    Commands,
    Diagnostics,
    Catalog(String),
    Trust(String),
    BuildRuntime,
    RuntimeStatus(u64),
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
        expected: Option<String>,
    },
}

impl Request {
    pub(super) fn current(&self, state: &Value) -> bool {
        match self {
            Self::Record(change) => change.current(state),
            Self::Panel(call) => call.current(state),
            Self::WriteText { .. } => state["running"] != true && state["paused"] != true,
            Self::Solid(save) => save.current(state),
            _ => true,
        }
    }

    pub(super) fn command(&self) -> (&'static str, Value) {
        match self {
            Self::Record(change) => change.command(),
            Self::Panel(call) => call.command(),
            Self::Solid(save) => save.command(),
            Self::Create(plugin) => plugin.command(),
            Self::List => ("plugin_list", json!({})),
            Self::Check => ("plugin_check", json!({})),
            Self::Commands => ("plugin_commands", json!({})),
            Self::Diagnostics => ("plugin_diagnostics", json!({})),
            Self::Catalog(query) => ("plugin_catalog", json!({"q": query})),
            Self::Trust(id) => ("plugin_trust", json!({"id": id})),
            Self::BuildRuntime => ("start_build_project_runtime", json!({})),
            Self::RuntimeStatus(id) => ("project_runtime_build_status", json!({"id": id})),
            Self::Inspect { path, .. } => ("plugin_inspect", json!({"path":path})),
            Self::Preview(change) => change.command(true),
            Self::Apply(change) => change.command(false),
            Self::WriteText {
                path,
                text,
                expected,
                ..
            } => {
                let mut args = json!({"path": path, "text": text});
                if let Some(original) = expected {
                    args["expected"] = json!({(path):original});
                }
                ("write_text_asset", args)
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

pub(super) const CATALOG_SOURCE: &str = "registry:blockworked";
pub(super) const BUILDING_RUNTIME: &str = "Building the project runtime…";

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Catalog {
    pub loaded: bool,
    pub source: String,
    pub offline: bool,
    pub items: Vec<Value>,
    pub registries: Vec<Value>,
}

impl Catalog {
    pub(super) fn parse(value: &Value) -> Self {
        Self {
            loaded: true,
            source: text(&value["source"]).to_owned(),
            offline: value["offline"] == true,
            items: rows(&value["items"])
                .iter()
                .filter(|item| item.is_object() && !text(&item["id"]).trim().is_empty())
                .cloned()
                .collect(),
            registries: rows(&value["registries"]).to_vec(),
        }
    }

    pub(super) fn find(&self, id: &str) -> Option<&Value> {
        self.items.iter().find(|item| text(&item["id"]) == id)
    }

    pub(super) fn matching(&self, query: &str) -> Vec<&Value> {
        self.items
            .iter()
            .filter(|item| catalog_matches(item, query))
            .collect()
    }
}

pub(super) fn catalog_install(id: &str) -> Result<Change, String> {
    let id = id.trim();
    if id.is_empty() {
        return Err("Choose a plugin from the catalog first.".into());
    }
    Ok(Change::Install {
        source: CATALOG_SOURCE.into(),
        id: id.into(),
        package: None,
    })
}

fn collect_text(value: &Value, out: &mut String) {
    match value {
        Value::String(text) => {
            out.push_str(text);
            out.push(' ');
        }
        Value::Array(items) => {
            for item in items {
                collect_text(item, out);
            }
        }
        Value::Object(map) => {
            for (key, value) in map {
                if !matches!(key.as_str(), "sha256" | "contentHash" | "byteLength") {
                    collect_text(value, out);
                }
            }
        }
        _ => {}
    }
}

pub(super) fn catalog_matches(item: &Value, query: &str) -> bool {
    let query = query.trim().to_ascii_lowercase();
    if query.is_empty() {
        return true;
    }
    let mut haystack = String::new();
    collect_text(item, &mut haystack);
    let haystack = haystack.to_ascii_lowercase();
    query.split_whitespace().all(|word| haystack.contains(word))
}

pub(super) fn catalog_notice(catalog: &Catalog, error: &str) -> Option<String> {
    if !error.trim().is_empty() {
        return Some(error.trim().to_owned());
    }
    catalog.offline.then(|| {
        "Offline. Cached catalog results are shown; choose Refresh when you reconnect.".into()
    })
}

pub(super) fn catalog_error(error: &str) -> String {
    let error = error.trim();
    if error.is_empty() {
        return "Could not load the plugin catalog: choose Refresh to try again.".into();
    }
    let lower = error.to_ascii_lowercase();
    if lower.contains("offline")
        || lower.contains("network")
        || lower.contains("connection")
        || lower.contains("reach")
    {
        format!("Offline: {error}")
    } else {
        format!("Could not load the plugin catalog: {error}")
    }
}

pub(super) fn catalog_tier(tier: &str) -> &'static str {
    match tier.trim() {
        "declarative" => "Declarative, no code",
        "portable" => "Portable sandboxed module",
        "native" => "Native code on this computer",
        "adapter" => "Engine plugin built into runtime",
        _ => "Plugin",
    }
}

pub(super) fn catalog_permissions_summary(item: &Value) -> String {
    let list = names(&item["capabilities"]);
    if list.is_empty() {
        "No extra permissions".into()
    } else {
        format!("Permissions: {list}")
    }
}

pub(super) fn catalog_publisher(item: &Value) -> String {
    let name = text(&item["publisher"]["name"]).trim();
    if !name.is_empty() {
        return name.to_owned();
    }
    let id = text(&item["publisher"]["id"]).trim();
    if !id.is_empty() {
        return id.to_owned();
    }
    let plain = text(&item["publisher"]).trim();
    if plain.is_empty() {
        "Unknown publisher".into()
    } else {
        plain.to_owned()
    }
}

pub(super) fn catalog_installed(item: &Value) -> Option<&str> {
    match &item["installed"] {
        Value::String(version) if !version.trim().is_empty() => Some(version.as_str()),
        Value::String(_) | Value::Bool(true) => Some(""),
        _ => None,
    }
}

pub(super) fn catalog_update_available(item: &Value) -> bool {
    item["updateAvailable"].as_bool().unwrap_or(false)
}

pub(super) fn catalog_supported(item: &Value) -> bool {
    if let Some(flag) = item["compatible"].as_bool() {
        return flag;
    }
    match &item["support"] {
        Value::Bool(flag) => *flag,
        Value::String(kind) => {
            !matches!(kind.trim(), "unsupported" | "incompatible" | "unavailable")
        }
        Value::Object(_) => {
            if let Some(flag) = item["support"]["available"]
                .as_bool()
                .or_else(|| item["support"]["supported"].as_bool())
            {
                return flag;
            }
            !matches!(
                text(&item["support"]["kind"]).trim(),
                "unsupported" | "incompatible" | "unavailable"
            )
        }
        _ => true,
    }
}

pub(super) fn catalog_support_reason(item: &Value) -> String {
    for value in [
        &item["support"]["reason"],
        &item["support"]["message"],
        &item["reason"],
    ] {
        let reason = text(value).trim();
        if !reason.is_empty() {
            return reason.to_owned();
        }
    }
    "Not available on this machine.".into()
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum EngineAction {
    Build { label: &'static str },
    Blocked { label: &'static str, reason: String },
    Building { label: &'static str },
    UpToDate,
}

impl EngineAction {
    pub(super) fn enabled(&self) -> bool {
        matches!(self, Self::Build { .. })
    }

    pub(super) fn reason(&self) -> Option<&str> {
        match self {
            Self::Blocked { reason, .. } => Some(reason),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct EnginePlan {
    pub runtime: String,
    pub warning: Option<String>,
    pub action: EngineAction,
    pub error: Option<String>,
    pub kit_summary: Option<String>,
    pub kit_warning: Option<String>,
}

impl EnginePlan {
    /// A build warning must always come with an enabled action or a reason.
    pub(super) fn invariant_holds(&self) -> bool {
        self.warning.is_none()
            || self.action.enabled()
            || self
                .action
                .reason()
                .is_some_and(|reason| !reason.trim().is_empty())
    }
}

pub(super) fn engine_kit_summary(engine: &Value) -> Option<String> {
    let kit = &engine["kit"];
    if !kit.is_object() {
        return None;
    }
    let kind = text(&kit["kind"]).trim();
    let status = text(&kit["status"]).trim();
    let version = text(&kit["version"]).trim();
    let rustc = text(&kit["rustc"]).trim();
    Some(match kind {
        "kit" => {
            if !version.is_empty() && !rustc.is_empty() {
                format!("Engine kit / Blockloom {version} / {rustc}")
            } else if !version.is_empty() {
                format!("Engine kit / Blockloom {version}")
            } else if !rustc.is_empty() {
                format!("Engine kit / rustc {rustc}")
            } else {
                "Engine kit".into()
            }
        }
        "prelinked" => format!("Installed player / Blockloom {version}"),
        "source" => "Engine source".into(),
        _ if status == "missing" || status == "incompatible" => "Engine kit".into(),
        _ => "Engine".into(),
    })
}

pub(super) fn engine_kit_warning(engine: &Value) -> Option<String> {
    let kit = &engine["kit"];
    if !kit.is_object() {
        return None;
    }
    let status = text(&kit["status"]).trim();
    if status == "ready" {
        return None;
    }
    let reason = text(&kit["reason"]).trim();
    if status.is_empty() && reason.is_empty() {
        return None;
    }
    if !reason.is_empty() {
        return Some(reason.to_owned());
    }
    Some(
        match status {
            "missing" => {
                "The engine kit is missing: reinstall Blockloom or set BLOCKLOOM_ENGINE_SOURCE."
            }
            "incompatible" => {
                "The engine kit is incompatible with this editor: reinstall Blockloom or set BLOCKLOOM_ENGINE_SOURCE."
            }
            _ => "The engine kit is unavailable: reinstall Blockloom or set BLOCKLOOM_ENGINE_SOURCE.",
        }
        .into(),
    )
}

pub(super) fn engine_plan(engine: &Value, building: bool, runtime_error: &str) -> EnginePlan {
    let raw_runtime = text(&engine["runtime"]).trim();
    let runtime = if raw_runtime.is_empty() {
        "missing".to_owned()
    } else {
        raw_runtime.to_owned()
    };
    let kit_summary = engine_kit_summary(engine);
    let kit_warning = engine_kit_warning(engine);
    let error = {
        let error = runtime_error.trim();
        (!error.is_empty()).then(|| error.to_owned())
    };
    let prelinked = engine["kit"]["kind"] == "prelinked";
    let base = if prelinked {
        "Use installed player"
    } else if runtime == "stale" {
        "Rebuild runtime"
    } else {
        "Build runtime"
    };
    let warning = match runtime.as_str() {
        "current" => None,
        _ if prelinked => Some("Review the engine plugins before Play.".to_owned()),
        "stale" => Some("Rebuild the project runtime before Play.".to_owned()),
        _ => Some("Build the project runtime before Play.".to_owned()),
    };
    if warning.is_none() {
        return EnginePlan {
            runtime,
            warning: None,
            action: EngineAction::UpToDate,
            error,
            kit_summary,
            kit_warning,
        };
    }
    if building {
        return EnginePlan {
            runtime,
            warning: None,
            action: EngineAction::Building { label: base },
            error,
            kit_summary,
            kit_warning,
        };
    }
    let mut reasons = vec![];
    let untrusted: Vec<String> = rows(&engine["plugins"])
        .iter()
        .filter(|plugin| plugin["needsTrust"] == true)
        .filter_map(|plugin| {
            let id = text(&plugin["plugin"]).trim();
            let id = if id.is_empty() {
                text(&plugin["pluginName"]).trim()
            } else {
                id
            };
            (!id.is_empty()).then(|| id.to_owned())
        })
        .collect();
    if !untrusted.is_empty() {
        let names = untrusted.join(", ");
        reasons.push(if prelinked {
            format!("Trust {names} to use the installed player.")
        } else {
            format!("Trust {names} before building the project runtime.")
        });
    }
    if let Some(reason) = kit_warning.as_ref()
        && !reasons.contains(reason)
    {
        reasons.push(reason.clone());
    }
    if !reasons.is_empty() {
        return EnginePlan {
            runtime,
            warning,
            action: EngineAction::Blocked {
                label: base,
                reason: reasons.join(" "),
            },
            error,
            kit_summary,
            kit_warning,
        };
    }
    let label = if error.is_some() { "Retry" } else { base };
    EnginePlan {
        runtime,
        warning,
        action: EngineAction::Build { label },
        error,
        kit_summary,
        kit_warning,
    }
}

pub(super) fn built_runtime(value: &Value) -> Result<String, String> {
    if text(&value["binary"]).trim().is_empty() {
        return Err(
            "The runtime build did not produce a binary: check the engine kit and try again."
                .into(),
        );
    }
    let plugins = names(&value["plugins"]);
    if plugins.is_empty() {
        Ok("Built the project runtime.".into())
    } else {
        Ok(format!("Built the project runtime with {plugins}."))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum RuntimeProgress {
    Running {
        id: u64,
        step: String,
        detail: String,
    },
    Complete(String),
    Failed(String),
}

pub(super) fn runtime_progress(
    value: &Value,
    expected_id: Option<u64>,
) -> Result<RuntimeProgress, String> {
    let id = value["id"]
        .as_u64()
        .ok_or("The runtime build reply has no job ID: refresh and try again.")?;
    if expected_id.is_some_and(|expected| expected != id) {
        return Err(
            "The runtime build status belongs to another job: refresh and try again.".into(),
        );
    }
    match text(&value["state"]) {
        "running" => Ok(RuntimeProgress::Running {
            id,
            step: text(&value["step"]).trim().to_owned(),
            detail: text(&value["detail"]).trim().to_owned(),
        }),
        "complete" => built_runtime(value).map(RuntimeProgress::Complete),
        "failed" => {
            let error = text(&value["error"]).trim();
            Ok(RuntimeProgress::Failed(if error.is_empty() {
                "The project runtime build failed: check the engine kit and try again.".into()
            } else {
                error.to_owned()
            }))
        }
        "cancelled" => Err("The project runtime build was cancelled.".into()),
        _ => Err("The runtime build reply has an unknown state: refresh and try again.".into()),
    }
}

pub(super) fn keep_runtime_error(slot: &mut String, error: String) {
    let error = error.trim();
    if slot.is_empty() && !error.is_empty() {
        *slot = error.to_owned();
    }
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
            let mut line = format!("{side} / {id}   {total:.1} ms in calls, {errors} errors");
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
