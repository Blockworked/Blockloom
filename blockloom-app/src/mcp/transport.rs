//! How the bridge reaches an editor: a Unix socket where there is one, or a
//! loopback TCP port guarded by a per-editor token everywhere else (Windows).
//!
//! Each listening editor drops one discovery file in [`super::socket_dir`]:
//! `<studio_id>.sock` is the socket itself, `<studio_id>.port` is JSON naming
//! the port and token. A TCP connection must send `{"op":"auth","token"}`
//! first; anything else closes it, so a stray browser request goes nowhere.

use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Which transport this editor listens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    #[cfg(unix)]
    Unix,
    Tcp,
}

/// TCP on Windows; elsewhere TCP only when `BLOCKLOOM_MCP_TRANSPORT=tcp`,
/// which is how tests drive the Windows path from Linux.
pub fn kind() -> Kind {
    #[cfg(unix)]
    {
        let wanted = std::env::var("BLOCKLOOM_MCP_TRANSPORT").unwrap_or_default();
        if wanted.trim().eq_ignore_ascii_case("tcp") {
            Kind::Tcp
        } else {
            Kind::Unix
        }
    }
    #[cfg(not(unix))]
    {
        Kind::Tcp
    }
}

/// The discovery file an editor with this id publishes.
pub fn endpoint_path(dir: &Path, studio_id: &str, kind: Kind) -> PathBuf {
    match kind {
        #[cfg(unix)]
        Kind::Unix => dir.join(format!("{studio_id}.sock")),
        Kind::Tcp => dir.join(format!("{studio_id}.port")),
    }
}

/// A fresh secret for one listening editor.
pub fn new_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// Compares tokens without stopping at the first differing byte.
pub fn token_matches(expected: &str, given: &str) -> bool {
    let (a, b) = (expected.as_bytes(), given.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// What a `.port` file holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortFile {
    pub port: u16,
    pub token: String,
}

impl PortFile {
    pub fn read(path: &Path) -> Option<PortFile> {
        let text = std::fs::read_to_string(path).ok()?;
        let value: Value = serde_json::from_str(&text).ok()?;
        let port = u16::try_from(value.get("port")?.as_u64()?).ok()?;
        let token = value.get("token")?.as_str()?.to_string();
        (port != 0 && !token.is_empty()).then_some(PortFile { port, token })
    }

    /// Writes the file readable by this user only, where the platform lets
    /// us say so. On Windows the per-user data folder's ACL does that.
    pub fn write(&self, path: &Path, studio_id: &str) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&json!({
            "studio_id": studio_id,
            "port": self.port,
            "token": self.token,
            "pid": std::process::id(),
        }))
        .map_err(|e| e.to_string())?;
        blockloom_core::hub::write_file_atomic(path, &(text + "\n")).map_err(|error| {
            format!(
                "Couldn't publish the MCP port file {}: check folder permissions. {error}",
                path.display()
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }
}

/// Binds loopback on an ephemeral port.
pub fn bind_loopback() -> Result<TcpListener, String> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|error| format!("Couldn't listen for MCP clients on 127.0.0.1: {error}"))
}

/// One connection to an editor, whichever transport carries it.
pub enum Conn {
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixStream),
    Tcp(TcpStream),
}

impl Conn {
    pub fn try_clone(&self) -> std::io::Result<Conn> {
        Ok(match self {
            #[cfg(unix)]
            Conn::Unix(stream) => Conn::Unix(stream.try_clone()?),
            Conn::Tcp(stream) => Conn::Tcp(stream.try_clone()?),
        })
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self {
            #[cfg(unix)]
            Conn::Unix(stream) => stream.set_read_timeout(timeout),
            Conn::Tcp(stream) => stream.set_read_timeout(timeout),
        }
    }

    pub fn set_write_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self {
            #[cfg(unix)]
            Conn::Unix(stream) => stream.set_write_timeout(timeout),
            Conn::Tcp(stream) => stream.set_write_timeout(timeout),
        }
    }
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            #[cfg(unix)]
            Conn::Unix(stream) => stream.read(buf),
            Conn::Tcp(stream) => stream.read(buf),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            #[cfg(unix)]
            Conn::Unix(stream) => stream.write(buf),
            Conn::Tcp(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            #[cfg(unix)]
            Conn::Unix(stream) => stream.flush(),
            Conn::Tcp(stream) => stream.flush(),
        }
    }
}

/// Every editor endpoint published in `dir`, sorted by path.
pub fn discover(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| match path.extension().and_then(|ext| ext.to_str()) {
            #[cfg(unix)]
            Some("sock") => true,
            Some("port") => true,
            _ => false,
        })
        .collect();
    paths.sort();
    paths
}

/// Opens a connection to the endpoint `path` names. A TCP endpoint is
/// authenticated before this returns.
pub fn connect(path: &Path, timeout: Duration) -> Result<Conn, String> {
    match path.extension().and_then(|ext| ext.to_str()) {
        #[cfg(unix)]
        Some("sock") => std::os::unix::net::UnixStream::connect(path)
            .map(Conn::Unix)
            .map_err(|e| e.to_string()),
        Some("port") => {
            let file = PortFile::read(path)
                .ok_or_else(|| format!("{} isn't a Blockloom MCP port file", path.display()))?;
            let stream = TcpStream::connect_timeout(
                &(Ipv4Addr::LOCALHOST, file.port).into(),
                timeout.min(Duration::from_secs(5)),
            )
            .map_err(|e| e.to_string())?;
            let _ = stream.set_nodelay(true);
            let mut conn = Conn::Tcp(stream);
            conn.set_read_timeout(Some(timeout)).ok();
            conn.set_write_timeout(Some(Duration::from_secs(10))).ok();
            let auth = json!({"op": "auth", "token": file.token}).to_string() + "\n";
            conn.write_all(auth.as_bytes())
                .and_then(|_| conn.flush())
                .map_err(|e| e.to_string())?;
            let mut reader = std::io::BufReader::new(conn.try_clone().map_err(|e| e.to_string())?);
            let mut line = String::new();
            std::io::BufRead::read_line(&mut reader, &mut line).map_err(|e| e.to_string())?;
            let reply: Value = serde_json::from_str(line.trim())
                .map_err(|_| "The Blockloom editor refused the MCP token.".to_string())?;
            if reply.get("ok") != Some(&Value::Bool(true)) {
                return Err(reply
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("The Blockloom editor refused the MCP token.")
                    .to_string());
            }
            Ok(conn)
        }
        _ => Err(format!(
            "{} isn't a Blockloom MCP endpoint on this platform",
            path.display()
        )),
    }
}

/// Whether anything still answers at `path`. Used to sweep files a crashed
/// editor left behind.
pub fn is_live(path: &Path) -> bool {
    match path.extension().and_then(|ext| ext.to_str()) {
        #[cfg(unix)]
        Some("sock") => std::os::unix::net::UnixStream::connect(path).is_ok(),
        Some("port") => PortFile::read(path).is_some_and(|file| {
            TcpStream::connect_timeout(
                &(Ipv4Addr::LOCALHOST, file.port).into(),
                Duration::from_millis(300),
            )
            .is_ok()
        }),
        _ => true,
    }
}

/// Removes endpoint files nothing answers at.
pub fn cleanup_stale(dir: &Path) {
    for path in discover(dir) {
        if !is_live(&path) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_compare_whole() {
        let token = new_token();
        assert_eq!(token.len(), 64);
        assert!(token_matches(&token, &token.clone()));
        assert!(!token_matches(&token, &token[..63]));
        let mut other = token.clone().into_bytes();
        other[63] ^= 1;
        assert!(!token_matches(&token, &String::from_utf8(other).unwrap()));
        assert_ne!(new_token(), token);
    }

    #[test]
    fn port_files_round_trip_and_reject_junk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bloom-1.port");
        let file = PortFile {
            port: 4242,
            token: "abc".into(),
        };
        file.write(&path, "bloom-1").unwrap();
        assert_eq!(PortFile::read(&path), Some(file));
        std::fs::write(&path, "{\"port\":0,\"token\":\"x\"}").unwrap();
        assert_eq!(PortFile::read(&path), None);
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(PortFile::read(&path), None);
    }

    #[test]
    fn stale_port_files_are_swept() {
        let dir = tempfile::tempdir().unwrap();
        let listener = bind_loopback().unwrap();
        let live = PortFile {
            port: listener.local_addr().unwrap().port(),
            token: "t".into(),
        };
        live.write(&dir.path().join("live.port"), "live").unwrap();
        // A port nothing listens on: bind, note it and close.
        let dead_port = bind_loopback().unwrap().local_addr().unwrap().port();
        PortFile {
            port: dead_port,
            token: "t".into(),
        }
        .write(&dir.path().join("dead.port"), "dead")
        .unwrap();
        cleanup_stale(dir.path());
        assert!(dir.path().join("live.port").exists());
        assert!(!dir.path().join("dead.port").exists());
    }
}
