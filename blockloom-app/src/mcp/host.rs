//! The editor side of the built-in MCP server: one opt-in local socket per
//! editor process, connected-client tracking and the settings/status actions
//! the AI dialog drives.

use super::quick;
use super::tools;
use super::{Access, Settings, call_tool, settings_path, socket_dir};
use crate::Backend;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const MAX_FRAME: usize = 8 * 1024 * 1024;

struct ClientEntry {
    name: String,
    version: String,
    connected_at: u64,
}

struct Inner {
    backend: Backend,
    settings: Mutex<Settings>,
    clients: Mutex<BTreeMap<u64, ClientEntry>>,
    next_client: AtomicU64,
    studio_id: String,
    socket: PathBuf,
}

impl Inner {
    fn enabled(&self) -> bool {
        self.settings
            .lock()
            .map(|settings| settings.enabled)
            .unwrap_or(false)
    }

    fn settings(&self) -> Settings {
        self.settings
            .lock()
            .map(|settings| settings.clone())
            .unwrap_or_default()
    }
}

/// A running editor's MCP server host. Kept for the lifetime of the editor's
/// backend thread; dropping it closes and removes the socket.
pub struct Host {
    inner: Arc<Inner>,
    listener: Option<Listener>,
}

#[cfg(unix)]
struct Listener {
    stop: Arc<std::sync::atomic::AtomicBool>,
    handle: std::thread::JoinHandle<()>,
}

#[cfg(unix)]
fn cleanup_stale(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("sock") {
            continue;
        }
        if std::os::unix::net::UnixStream::connect(&path).is_err() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(unix)]
fn spawn_listener(inner: Arc<Inner>) -> Result<Listener, String> {
    use std::os::unix::net::UnixListener;
    let dir = socket_dir();
    std::fs::create_dir_all(&dir).map_err(|error| {
        format!(
            "Couldn't create the MCP socket folder {}: check folder permissions. {error}",
            dir.display()
        )
    })?;
    cleanup_stale(&dir);
    let path = inner.socket.clone();
    let _ = std::fs::remove_file(&path);
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let listener = UnixListener::bind(&path).map_err(|error| {
        format!(
            "Couldn't listen for MCP clients on {}: {error}",
            path.display()
        )
    })?;
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let thread_stop = stop.clone();
    let thread_path = path.clone();
    let handle = std::thread::Builder::new()
        .name("blockloom-mcp-server".into())
        .spawn(move || {
            loop {
                if thread_stop.load(Ordering::SeqCst) {
                    break;
                }
                match listener.accept() {
                    Ok((stream, _)) => {
                        if thread_stop.load(Ordering::SeqCst) {
                            break;
                        }
                        let inner = inner.clone();
                        let id = inner.next_client.fetch_add(1, Ordering::SeqCst);
                        let _ = std::thread::Builder::new()
                            .name("blockloom-mcp-client".into())
                            .spawn(move || serve_conn(inner, stream, id));
                    }
                    Err(_) if thread_stop.load(Ordering::SeqCst) => break,
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                }
            }
            drop(listener);
            let _ = std::fs::remove_file(&thread_path);
        })
        .map_err(|error| format!("Couldn't start the MCP server thread: {error}"))?;
    Ok(Listener { stop, handle })
}

#[cfg(unix)]
fn serve_conn(inner: Arc<Inner>, stream: std::os::unix::net::UnixStream, conn_id: u64) {
    let Ok(reader_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader_stream);
    let mut writer = stream;
    let mut registered = false;
    loop {
        let frame = match read_frame(&mut reader) {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) => {
                let reply = json!({"ok": false, "error": error});
                let _ = write_line(&mut writer, &reply);
                break;
            }
        };
        let request: Value = match serde_json::from_str(&frame) {
            Ok(value) => value,
            Err(error) => {
                let reply = json!({"ok": false, "error": format!("Bad MCP request JSON: {error}")});
                if write_line(&mut writer, &reply).is_err() {
                    break;
                }
                continue;
            }
        };
        let reply = handle_request(&inner, &request, conn_id, &mut registered);
        if write_line(&mut writer, &reply).is_err() {
            break;
        }
    }
    if registered {
        if let Ok(mut clients) = inner.clients.lock() {
            clients.remove(&conn_id);
        }
    }
}

fn clean_text(value: Option<&Value>, max: usize, fallback: &str) -> String {
    let text: String = value
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(max)
        .collect();
    let text = text.trim().to_string();
    if text.is_empty() {
        fallback.to_string()
    } else {
        text
    }
}

fn handle_request(inner: &Inner, request: &Value, conn_id: u64, registered: &mut bool) -> Value {
    let op = request.get("op").and_then(Value::as_str).unwrap_or("");
    match op {
        "hello" => {
            let client = request.get("client");
            let name = clean_text(client.and_then(|c| c.get("name")), 64, "unknown client");
            let version = clean_text(client.and_then(|c| c.get("version")), 32, "");
            if let Ok(mut clients) = inner.clients.lock() {
                clients.insert(
                    conn_id,
                    ClientEntry {
                        name,
                        version,
                        connected_at: blockloom_core::sync::now_secs(),
                    },
                );
            }
            *registered = true;
            json!({"ok": true, "studio_id": inner.studio_id})
        }
        "info" => {
            if !inner.enabled() {
                return json!({
                    "ok": false,
                    "error": "Blockloom's MCP server is turned off. Turn on Enable Blockloom as MCP server in Blockloom's AI dialog."
                });
            }
            let settings = inner.settings();
            match tools::studio_info(&inner.backend, &settings) {
                Ok(info) => json!({"ok": true, "studio": info}),
                Err(error) => json!({"ok": false, "error": error}),
            }
        }
        "call" => {
            if !inner.enabled() {
                return json!({
                    "ok": false,
                    "error": "Blockloom's MCP server is turned off. Turn on Enable Blockloom as MCP server in Blockloom's AI dialog."
                });
            }
            let settings = inner.settings();
            let Some(tool) = request.get("tool").and_then(Value::as_str) else {
                return json!({"ok": false, "error": "Missing tool name in MCP call."});
            };
            let args = request.get("args").cloned().unwrap_or_else(|| json!({}));
            match call_tool(&inner.backend, &settings, tool, &args) {
                Ok(result) => json!({"ok": true, "result": result}),
                Err(error) => json!({"ok": false, "error": error}),
            }
        }
        "ping" => json!({"ok": true}),
        other => json!({
            "ok": false,
            "error": format!("Unknown MCP host request \"{other}\": use hello, info, call or ping.")
        }),
    }
}

fn write_line(stream: &mut impl Write, value: &Value) -> std::io::Result<()> {
    let text = serde_json::to_string(value).map_err(std::io::Error::other)?;
    stream.write_all(text.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()
}

fn read_frame(reader: &mut impl BufRead) -> Result<Option<String>, String> {
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf().map_err(|e| e.to_string())?;
        if available.is_empty() {
            if bytes.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            bytes.extend_from_slice(&available[..pos]);
            reader.consume(pos + 1);
            break;
        }
        let len = available.len();
        bytes.extend_from_slice(available);
        reader.consume(len);
        if bytes.len() > MAX_FRAME {
            return Err(
                "MCP request is over 8 MiB: split large scripts or edits into smaller calls."
                    .into(),
            );
        }
    }
    if bytes.len() > MAX_FRAME {
        return Err(
            "MCP request is over 8 MiB: split large scripts or edits into smaller calls.".into(),
        );
    }
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| "MCP request isn't UTF-8 text.".to_string())
}

#[cfg(not(unix))]
struct Listener;

#[cfg(not(unix))]
fn spawn_listener(_inner: Arc<Inner>) -> Result<Listener, String> {
    Err("The MCP server needs a local socket, which isn't available on this platform yet: run Blockloom on Linux or macOS.".into())
}

impl Host {
    /// Starts the editor's MCP host with its saved settings. Disabled settings
    /// leave no socket behind.
    pub fn start(backend: Backend) -> Host {
        let settings = Settings::load();
        let studio_id = backend
            .state
            .lock()
            .map(|state| super::studio_id_for(&state))
            .unwrap_or_else(|_| format!("bloom-{:08x}", std::process::id()));
        let socket = socket_dir().join(format!("{studio_id}.sock"));
        let inner = Arc::new(Inner {
            backend,
            settings: Mutex::new(settings.clone()),
            clients: Mutex::new(BTreeMap::new()),
            next_client: AtomicU64::new(1),
            studio_id,
            socket,
        });
        let mut host = Host {
            inner,
            listener: None,
        };
        if settings.enabled {
            if let Err(error) = host.start_listener() {
                eprintln!("blockloom MCP server: {error}");
                if let Ok(mut stored) = host.inner.settings.lock() {
                    stored.enabled = false;
                    let _ = stored.save();
                }
            }
        }
        host
    }

    pub fn studio_id(&self) -> &str {
        &self.inner.studio_id
    }

    fn start_listener(&mut self) -> Result<(), String> {
        if self.listener.is_some() {
            return Ok(());
        }
        self.listener = Some(spawn_listener(self.inner.clone())?);
        Ok(())
    }

    fn stop_listener(&mut self) {
        #[cfg(unix)]
        if let Some(listener) = self.listener.take() {
            listener.stop.store(true, Ordering::SeqCst);
            let _ = std::os::unix::net::UnixStream::connect(&self.inner.socket);
            let _ = listener.handle.join();
            let _ = std::fs::remove_file(&self.inner.socket);
        }
        #[cfg(not(unix))]
        {
            self.listener = None;
        }
    }

    /// The full status the AI dialog and `_gpui_mcp` replies read.
    pub fn status(&self) -> Value {
        let settings = self.inner.settings();
        let studio = tools::studio_info(&self.inner.backend, &settings).unwrap_or(Value::Null);
        let enabled = settings.enabled;
        let clients: Vec<Value> = if enabled {
            self.inner
                .clients
                .lock()
                .map(|clients| {
                    clients
                        .values()
                        .map(|client| {
                            json!({
                                "name": client.name,
                                "version": client.version,
                                "connected_at": client.connected_at,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let home = dirs::home_dir().unwrap_or_default();
        let config = dirs::config_dir().unwrap_or_default();
        let bridge = quick::bridge_path();
        let data_env = quick::data_dir_env();
        json!({
            "enabled": enabled,
            "access": settings.access.key(),
            "access_label": settings.access.label(),
            "studio": studio,
            "studio_id": self.inner.studio_id,
            "socket": self.inner.socket.to_string_lossy(),
            "clients": clients,
            "bridge": bridge.to_string_lossy(),
            "bridge_found": bridge.is_file(),
            "command": bridge.to_string_lossy(),
            "config": quick::config_snippet(&bridge, data_env.as_deref()),
            "quick_connect": quick::quick_status(&home, &config, &bridge, data_env.as_deref()),
            "settings_path": settings_path().to_string_lossy(),
        })
    }

    /// Handles the AI dialog's actions: status, set and quick_connect.
    pub fn request(&mut self, args: &Value) -> Result<Value, String> {
        match args.get("op").and_then(Value::as_str).unwrap_or("status") {
            "status" => Ok(self.status()),
            "set" => {
                let previous = self
                    .inner
                    .settings
                    .lock()
                    .map_err(|e| e.to_string())?
                    .clone();
                let mut next = previous.clone();
                if let Some(enabled) = args.get("enabled").filter(|value| !value.is_null()) {
                    next.enabled = enabled
                        .as_bool()
                        .ok_or_else(|| "invalid 'enabled': pass true or false.".to_string())?;
                }
                if let Some(access) = args.get("access").and_then(Value::as_str) {
                    next.access = Access::parse(access).ok_or_else(|| {
                        format!("Unknown access level \"{access}\": use read, edit or full.")
                    })?;
                }
                next.schema = 1;
                let toggled = next.enabled != previous.enabled;
                if toggled {
                    if next.enabled {
                        self.start_listener()?;
                    } else {
                        self.stop_listener();
                    }
                }
                if let Err(error) = next.save() {
                    if toggled {
                        if previous.enabled {
                            let _ = self.start_listener();
                        } else {
                            self.stop_listener();
                        }
                    }
                    return Err(error);
                }
                if let Ok(mut settings) = self.inner.settings.lock() {
                    *settings = next;
                }
                Ok(self.status())
            }
            "quick_connect" => {
                let client = args.get("client").and_then(Value::as_str).ok_or_else(|| {
                    "Missing 'client': pass a quick connect client id.".to_string()
                })?;
                let connect = args
                    .get("connect")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| "Missing 'connect': pass true or false.".to_string())?;
                let home = dirs::home_dir().unwrap_or_default();
                let config = dirs::config_dir().unwrap_or_default();
                let bridge = quick::bridge_path();
                let data_env = quick::data_dir_env();
                quick::quick_apply(
                    client,
                    connect,
                    &home,
                    &config,
                    &bridge,
                    data_env.as_deref(),
                )?;
                Ok(self.status())
            }
            other => Err(format!(
                "Unknown MCP action \"{other}\": use status, set or quick_connect."
            )),
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop_listener();
    }
}
