//! The editor side of the built-in MCP server: one opt-in local endpoint per
//! editor process (a Unix socket, or a token-guarded loopback port),
//! connected-client tracking and the settings/status actions the AI dialog
//! drives.

use super::quick;
use super::tools;
use super::transport::{self, Conn, Kind};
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
    /// The discovery file: the socket itself, or the `.port` file.
    endpoint: PathBuf,
    kind: Kind,
    /// The TCP token while listening over TCP.
    token: Mutex<Option<String>>,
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

struct Listener {
    stop: Arc<std::sync::atomic::AtomicBool>,
    handle: std::thread::JoinHandle<()>,
    /// Connecting here unblocks the accept loop so it sees `stop`.
    wake: Wake,
}

enum Wake {
    #[cfg(unix)]
    Unix(PathBuf),
    Tcp(u16),
}

impl Wake {
    fn poke(&self) {
        match self {
            #[cfg(unix)]
            Wake::Unix(path) => {
                let _ = std::os::unix::net::UnixStream::connect(path);
            }
            Wake::Tcp(port) => {
                let _ = std::net::TcpStream::connect_timeout(
                    &(std::net::Ipv4Addr::LOCALHOST, *port).into(),
                    std::time::Duration::from_secs(1),
                );
            }
        }
    }
}

fn prepare_dir() -> Result<PathBuf, String> {
    let dir = socket_dir();
    std::fs::create_dir_all(&dir).map_err(|error| {
        format!(
            "Couldn't create the MCP socket folder {}: check folder permissions. {error}",
            dir.display()
        )
    })?;
    transport::cleanup_stale(&dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

/// Runs `accept` until `stop` is set, handing each connection its own thread.
fn accept_loop(
    inner: Arc<Inner>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    mut accept: impl FnMut() -> std::io::Result<Conn>,
) {
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match accept() {
            Ok(conn) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let inner = inner.clone();
                let id = inner.next_client.fetch_add(1, Ordering::SeqCst);
                let _ = std::thread::Builder::new()
                    .name("blockloom-mcp-client".into())
                    .spawn(move || serve_conn(inner, conn, id));
            }
            Err(_) if stop.load(Ordering::SeqCst) => break,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    }
}

fn spawn_listener(inner: Arc<Inner>) -> Result<Listener, String> {
    prepare_dir()?;
    let path = inner.endpoint.clone();
    let _ = std::fs::remove_file(&path);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let thread_stop = stop.clone();
    let thread_path = path.clone();
    let (wake, run): (Wake, Box<dyn FnOnce() + Send>) = match inner.kind {
        #[cfg(unix)]
        Kind::Unix => {
            let listener = std::os::unix::net::UnixListener::bind(&path).map_err(|error| {
                format!(
                    "Couldn't listen for MCP clients on {}: {error}",
                    path.display()
                )
            })?;
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
            let inner = inner.clone();
            (
                Wake::Unix(path.clone()),
                Box::new(move || {
                    accept_loop(inner, thread_stop, || {
                        listener.accept().map(|(stream, _)| Conn::Unix(stream))
                    });
                    drop(listener);
                    let _ = std::fs::remove_file(&thread_path);
                }),
            )
        }
        Kind::Tcp => {
            let listener = transport::bind_loopback()?;
            let port = listener
                .local_addr()
                .map_err(|error| format!("Couldn't read the MCP port: {error}"))?
                .port();
            let token = transport::new_token();
            transport::PortFile {
                port,
                token: token.clone(),
            }
            .write(&path, &inner.studio_id)?;
            if let Ok(mut slot) = inner.token.lock() {
                *slot = Some(token);
            }
            let inner = inner.clone();
            (
                Wake::Tcp(port),
                Box::new(move || {
                    accept_loop(inner, thread_stop, || {
                        listener.accept().map(|(stream, _)| {
                            let _ = stream.set_nodelay(true);
                            Conn::Tcp(stream)
                        })
                    });
                    drop(listener);
                    let _ = std::fs::remove_file(&thread_path);
                }),
            )
        }
    };
    let handle = std::thread::Builder::new()
        .name("blockloom-mcp-server".into())
        .spawn(run)
        .map_err(|error| {
            let _ = std::fs::remove_file(&path);
            format!("Couldn't start the MCP server thread: {error}")
        })?;
    Ok(Listener { stop, handle, wake })
}

/// A TCP connection's first frame must carry this editor's token; anything
/// else is answered once and closed.
fn authenticate(inner: &Inner, reader: &mut impl BufRead, writer: &mut impl Write) -> bool {
    let expected = inner.token.lock().ok().and_then(|token| token.clone());
    let frame = match read_frame(reader) {
        Ok(Some(frame)) => frame,
        _ => return false,
    };
    let given = serde_json::from_str::<Value>(&frame)
        .ok()
        .and_then(|request| {
            (request.get("op").and_then(Value::as_str) == Some("auth"))
                .then(|| {
                    request
                        .get("token")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .flatten()
        });
    let ok = matches!((&expected, &given), (Some(expected), Some(given)) if transport::token_matches(expected, given));
    let reply = if ok {
        json!({"ok": true})
    } else {
        json!({"ok": false, "error": "MCP token refused: restart blockloom-mcp so it reads the editor's current port file."})
    };
    let _ = write_line(writer, &reply);
    ok
}

fn serve_conn(inner: Arc<Inner>, stream: Conn, conn_id: u64) {
    let Ok(reader_stream) = stream.try_clone() else {
        return;
    };
    let tcp = matches!(stream, Conn::Tcp(_));
    let mut reader = BufReader::new(reader_stream);
    let mut writer = stream;
    if tcp {
        // A peer that never speaks must not hold a thread forever.
        let _ = writer.set_read_timeout(Some(std::time::Duration::from_secs(10)));
        if !authenticate(&inner, &mut reader, &mut writer) {
            return;
        }
        let _ = writer.set_read_timeout(None);
    }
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
        let kind = transport::kind();
        let endpoint = transport::endpoint_path(&socket_dir(), &studio_id, kind);
        let inner = Arc::new(Inner {
            backend,
            settings: Mutex::new(settings.clone()),
            clients: Mutex::new(BTreeMap::new()),
            next_client: AtomicU64::new(1),
            studio_id,
            endpoint,
            kind,
            token: Mutex::new(None),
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
        if let Some(listener) = self.listener.take() {
            listener.stop.store(true, Ordering::SeqCst);
            listener.wake.poke();
            let _ = listener.handle.join();
            let _ = std::fs::remove_file(&self.inner.endpoint);
            if let Ok(mut token) = self.inner.token.lock() {
                *token = None;
            }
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
            "socket": self.inner.endpoint.to_string_lossy(),
            "transport": match self.inner.kind {
                #[cfg(unix)]
                Kind::Unix => "unix",
                Kind::Tcp => "tcp",
            },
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
