//! Quick connect writes the stdio bridge entry into AI client config files.
//! Merges preserve every other server and setting, and removing only takes
//! back the `blockloom` entry.

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub struct QuickClient {
    pub id: &'static str,
    pub label: &'static str,
}

pub const CLIENTS: &[QuickClient] = &[
    QuickClient {
        id: "claude-code",
        label: "Claude Code",
    },
    QuickClient {
        id: "codex",
        label: "Codex CLI",
    },
    QuickClient {
        id: "cursor",
        label: "Cursor",
    },
    QuickClient {
        id: "claude-desktop",
        label: "Claude Desktop",
    },
    QuickClient {
        id: "vscode",
        label: "VS Code",
    },
];

#[derive(Clone, Copy, PartialEq)]
enum Format {
    JsonMcpServers,
    JsonVscodeServers,
    CodexToml,
}

fn format(id: &str) -> Option<Format> {
    match id {
        "claude-code" | "cursor" | "claude-desktop" => Some(Format::JsonMcpServers),
        "vscode" => Some(Format::JsonVscodeServers),
        "codex" => Some(Format::CodexToml),
        _ => None,
    }
}

fn client_path(id: &str, home: &Path, config: &Path) -> Option<PathBuf> {
    Some(match id {
        "claude-code" => home.join(".claude.json"),
        "codex" => home.join(".codex").join("config.toml"),
        "cursor" => home.join(".cursor").join("mcp.json"),
        "claude-desktop" => config.join("Claude").join("claude_desktop_config.json"),
        "vscode" => config.join("Code").join("User").join("mcp.json"),
        _ => return None,
    })
}

fn detected(id: &str, home: &Path, config: &Path) -> bool {
    let has_file = client_path(id, home, config).is_some_and(|path| path.is_file());
    has_file
        || match id {
            "claude-code" => home.join(".claude.json").exists() || home.join(".claude").is_dir(),
            "codex" => home.join(".codex").is_dir(),
            "cursor" => home.join(".cursor").is_dir(),
            "claude-desktop" => config.join("Claude").is_dir(),
            "vscode" => config.join("Code").is_dir(),
            _ => false,
        }
}

/// Where the bundled stdio bridge lives.
pub fn bridge_path() -> PathBuf {
    if let Some(path) = std::env::var_os("BLOCKLOOM_MCP_BIN").filter(|path| !path.is_empty()) {
        return PathBuf::from(path);
    }
    let name = if cfg!(windows) {
        "blockloom-mcp.exe"
    } else {
        "blockloom-mcp"
    };
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

pub(super) fn data_dir_env() -> Option<String> {
    std::env::var("BLOCKLOOM_DATA_DIR")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn entry(bridge: &Path, data_env: Option<&str>, vscode: bool) -> Value {
    let mut entry = Map::new();
    if vscode {
        entry.insert("type".into(), json!("stdio"));
    }
    entry.insert(
        "command".into(),
        json!(bridge.to_string_lossy().into_owned()),
    );
    entry.insert("args".into(), json!([]));
    if let Some(dir) = data_env {
        entry.insert("env".into(), json!({"BLOCKLOOM_DATA_DIR": dir}));
    }
    Value::Object(entry)
}

/// The JSON snippet shown in the AI dialog and copied by hand.
pub fn config_snippet(bridge: &Path, data_env: Option<&str>) -> Value {
    json!({
        "mcpServers": {
            "blockloom": entry(bridge, data_env, false)
        }
    })
}

fn read_json(path: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(json!({})),
        Ok(text) => serde_json::from_str(&text).map_err(|error| {
            format!(
                "{} isn't valid JSON ({error}): fix it or add the blockloom entry by hand.",
                path.display()
            )
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(error) => Err(format!("Couldn't read {}: {error}", path.display())),
    }
}

fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())? + "\n";
    blockloom_core::hub::write_file_atomic(path, &text)
        .map_err(|error| format!("Couldn't write {}: {error}", path.display()))
}

fn json_configured(path: &Path, root: &str, expected: &Value) -> bool {
    let Ok(value) = read_json(path) else {
        return false;
    };
    let Some(existing) = value.get(root).and_then(|servers| servers.get("blockloom")) else {
        return false;
    };
    if existing.get("command") != expected.get("command")
        || existing.get("args") != expected.get("args")
    {
        return false;
    }
    match expected.get("env") {
        Some(env) => existing.get("env") == Some(env),
        None => true,
    }
}

fn json_apply(path: &Path, root: &str, connect: bool, expected: &Value) -> Result<(), String> {
    if connect {
        let mut value = read_json(path)?;
        let Some(object) = value.as_object_mut() else {
            return Err(format!(
                "{} isn't a JSON object: fix it or add the blockloom entry by hand.",
                path.display()
            ));
        };
        let servers = object.entry(root.to_string()).or_insert_with(|| json!({}));
        let Some(servers) = servers.as_object_mut() else {
            return Err(format!(
                "{} has a non-object \"{root}\" entry: fix it or add the blockloom entry by hand.",
                path.display()
            ));
        };
        servers.insert("blockloom".into(), expected.clone());
        write_json(path, &value)
    } else {
        if !path.is_file() {
            return Ok(());
        }
        let mut value = read_json(path)?;
        let Some(object) = value.as_object_mut() else {
            return Err(format!(
                "{} isn't a JSON object: fix it by hand.",
                path.display()
            ));
        };
        if let Some(servers) = object.get_mut(root).and_then(Value::as_object_mut) {
            servers.remove("blockloom");
        }
        write_json(path, &value)
    }
}

fn toml_string(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn toml_section(bridge: &Path, data_env: Option<&str>) -> Vec<String> {
    let mut lines = vec!["[mcp_servers.blockloom]".to_string()];
    lines.push(format!(
        "command = {}",
        toml_string(&bridge.to_string_lossy())
    ));
    lines.push("args = []".to_string());
    if let Some(dir) = data_env {
        lines.push(format!(
            "env = {{ BLOCKLOOM_DATA_DIR = {} }}",
            toml_string(dir)
        ));
    }
    lines
}

fn toml_range(lines: &[String]) -> Option<(usize, usize)> {
    let start = lines
        .iter()
        .position(|line| line.trim() == "[mcp_servers.blockloom]")?;
    let end = lines
        .iter()
        .enumerate()
        .skip(start + 1)
        .find(|(_, line)| line.trim_start().starts_with('['))
        .map(|(index, _)| index)
        .unwrap_or(lines.len());
    Some((start, end))
}

fn toml_configured(path: &Path, expected: &[String]) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let Some((start, end)) = toml_range(&lines) else {
        return false;
    };
    let section: Vec<&str> = lines[start..end].iter().map(|line| line.trim()).collect();
    expected
        .iter()
        .all(|line| section.iter().any(|existing| *existing == line.trim()))
}

fn toml_apply(path: &Path, connect: bool, expected: &[String]) -> Result<(), String> {
    let existing = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("Couldn't read {}: {error}", path.display())),
    };
    let mut lines: Vec<String> = existing.lines().map(str::to_string).collect();
    if connect {
        if let Some((start, end)) = toml_range(&lines) {
            lines.splice(start..end, expected.iter().cloned());
        } else {
            if lines.iter().any(|line| !line.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.extend(expected.iter().cloned());
        }
    } else if let Some((start, end)) = toml_range(&lines) {
        lines.splice(start..end, std::iter::empty());
    } else {
        return Ok(());
    }
    let mut text = lines.join("\n");
    if !text.trim().is_empty() {
        text.push('\n');
    }
    blockloom_core::hub::write_file_atomic(path, &text)
        .map_err(|error| format!("Couldn't write {}: {error}", path.display()))
}

fn configured(id: &str, home: &Path, config: &Path, bridge: &Path, data_env: Option<&str>) -> bool {
    let Some(path) = client_path(id, home, config) else {
        return false;
    };
    match format(id) {
        Some(Format::JsonMcpServers) => {
            json_configured(&path, "mcpServers", &entry(bridge, data_env, false))
        }
        Some(Format::JsonVscodeServers) => {
            json_configured(&path, "servers", &entry(bridge, data_env, true))
        }
        Some(Format::CodexToml) => toml_configured(&path, &toml_section(bridge, data_env)),
        None => false,
    }
}

/// Per-client detection and connection state for the AI dialog.
pub fn quick_status(home: &Path, config: &Path, bridge: &Path, data_env: Option<&str>) -> Value {
    let rows: Vec<Value> = CLIENTS
        .iter()
        .map(|client| {
            let path = client_path(client.id, home, config);
            json!({
                "id": client.id,
                "label": client.label,
                "path": path.as_ref().map(|path| path.to_string_lossy().into_owned()),
                "detected": detected(client.id, home, config),
                "configured": configured(client.id, home, config, bridge, data_env),
            })
        })
        .collect();
    Value::Array(rows)
}

/// Adds or removes the blockloom entry in one client's config.
pub fn quick_apply(
    id: &str,
    connect: bool,
    home: &Path,
    config: &Path,
    bridge: &Path,
    data_env: Option<&str>,
) -> Result<(), String> {
    let Some(client) = CLIENTS.iter().find(|client| client.id == id) else {
        let ids = CLIENTS
            .iter()
            .map(|client| client.id)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "Unknown quick connect client \"{id}\": choose one of {ids}."
        ));
    };
    let Some(path) = client_path(client.id, home, config) else {
        return Err(format!("No config file is known for {}.", client.label));
    };
    if connect && !bridge.is_file() {
        return Err(format!(
            "blockloom-mcp isn't installed at {}: build it with `cargo build -p blockloom-app --bin blockloom-mcp` or reinstall Blockloom.",
            bridge.display()
        ));
    }
    match format(client.id) {
        Some(Format::JsonMcpServers) => json_apply(
            &path,
            "mcpServers",
            connect,
            &entry(bridge, data_env, false),
        ),
        Some(Format::JsonVscodeServers) => {
            json_apply(&path, "servers", connect, &entry(bridge, data_env, true))
        }
        Some(Format::CodexToml) => toml_apply(&path, connect, &toml_section(bridge, data_env)),
        None => Err(format!("No config writer for {}.", client.label)),
    }
}
