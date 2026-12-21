//! Loom sign-in through the system browser with loopback PKCE.
//! The rotating refresh token lives in the OS credential store, the access token in memory.
mod store;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use store::Vault;
use url::Url;

const CLIENT: &str = "loom-desktop";
const SCOPE: &str = "loom:drafts loom:submissions";
const SIGNED_OUT: &str = "Signed out: sign in again to publish.";
const OFFLINE: &str = "Could not reach Loom: check your connection and retry.";
const LOOPBACK: &str = "Cannot receive browser sign-in: allow local connections and retry.";
const NO_STORE: &str =
    "No secure credential store found: you will sign in again after restarting Blockloom.";
const NOT_SAVED: &str = "Could not save sign-in to the credential store: you will sign in again after restarting Blockloom.";
/// Overrides the saved server choice, for development and canary testing.
pub const SERVER_ENV: &str = "BLOCKLOOM_LOOM_SERVER";
static ATTEMPT: AtomicU64 = AtomicU64::new(0);

/// Which Loom a sign-in, its stored token and its draft links belong to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Server {
    Production,
    Canary,
    #[cfg(debug_assertions)]
    #[serde(skip)]
    Local,
}

#[derive(Serialize, Deserialize)]
struct Choice {
    server: Server,
}

impl Server {
    pub fn origin(self) -> &'static str {
        match self {
            Server::Production => "https://loom.blockworked.com",
            Server::Canary => "https://loom.canary.blockworked.com",
            #[cfg(debug_assertions)]
            Server::Local => "http://127.0.0.1:8816",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Server::Production => "Loom",
            Server::Canary => "Loom canary",
            #[cfg(debug_assertions)]
            Server::Local => "Local Loom",
        }
    }

    pub fn other(self) -> Server {
        match self {
            Server::Production => Server::Canary,
            Server::Canary => Server::Production,
            #[cfg(debug_assertions)]
            Server::Local => Server::Local,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Server::Production => "production",
            Server::Canary => "canary",
            #[cfg(debug_assertions)]
            Server::Local => "local",
        }
    }

    fn parse(text: &str) -> Option<Server> {
        match text.trim() {
            "production" => Some(Server::Production),
            "canary" => Some(Server::Canary),
            #[cfg(debug_assertions)]
            "local" => Some(Server::Local),
            _ => None,
        }
    }

    fn choice_file() -> PathBuf {
        blockloom_core::project::data_dir().join("loom-server.json")
    }

    /// Set by `BLOCKLOOM_LOOM_SERVER`, so the editor can't switch it.
    pub fn fixed() -> Option<Server> {
        Server::parse(&std::env::var(SERVER_ENV).ok()?)
    }

    /// The override, else the saved choice. Canary until production Loom is deployed.
    pub fn current() -> Server {
        Server::fixed()
            .or_else(|| {
                let bytes = std::fs::read(Server::choice_file()).ok()?;
                Some(serde_json::from_slice::<Choice>(&bytes).ok()?.server)
            })
            .unwrap_or(Server::Canary)
    }

    /// Remembers the choice for later launches. Other servers' sign-ins stay stored.
    pub fn choose(self) -> Result<(), String> {
        if Server::fixed().is_some_and(|fixed| fixed != self) {
            return Err(format!("{SERVER_ENV} sets the server: unset it to switch."));
        }
        let path = Server::choice_file();
        let saved = || -> std::io::Result<()> {
            std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
            let temp = path.with_extension("tmp");
            std::fs::write(&temp, serde_json::to_vec(&Choice { server: self })?)?;
            std::fs::rename(temp, &path)
        };
        saved().map_err(|_| "Cannot save the server choice: check Blockloom's data folder.".into())
    }
}

/// Where one server's refresh token is kept, shared by every editor on this computer.
#[derive(Clone)]
struct Keep {
    vault: Option<Arc<dyn Vault>>,
    account: String,
    label: String,
    lock: PathBuf,
    note: Arc<Mutex<Option<String>>>,
}

impl Keep {
    fn system(server: Server) -> Keep {
        Keep {
            vault: match server {
                #[cfg(debug_assertions)]
                Server::Local => None,
                _ => store::system(),
            },
            account: format!("loom-desktop-{}", server.key()),
            label: format!("Blockloom sign-in for {}", server.label()),
            lock: blockloom_core::project::data_dir()
                .join("loom-sign-in")
                .join(format!("{}.lock", server.key())),
            note: Default::default(),
        }
    }

    /// Serializes rotation across editor processes, so none replays a rotated token.
    fn guard(&self) -> Option<File> {
        std::fs::create_dir_all(self.lock.parent()?).ok()?;
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.lock)
            .ok()?;
        file.lock().ok()?;
        Some(file)
    }

    fn read(&self) -> Option<String> {
        let vault = self.vault.as_ref()?;
        match vault.read(&self.account) {
            Ok(secret) => secret.filter(|s| valid_secret(s)),
            Err(e) => {
                self.set_note(Some(e));
                None
            }
        }
    }

    fn save(&self, refresh: &str) {
        let Some(vault) = &self.vault else {
            return self.set_note(Some(NO_STORE.into()));
        };
        let saved =
            valid_secret(refresh) && vault.write(&self.account, &self.label, refresh).is_ok();
        self.set_note((!saved).then(|| NOT_SAVED.into()));
    }

    fn forget(&self) {
        if let Some(vault) = &self.vault {
            let _ = vault.delete(&self.account);
        }
    }

    fn set_note(&self, note: Option<String>) {
        if let Ok(mut slot) = self.note.lock() {
            *slot = note;
        }
    }
}

#[derive(Clone)]
pub struct Session {
    pub name: String,
    pub owner_id: String,
    server: Server,
    origin: String,
    keep: Keep,
    credentials: Arc<Mutex<Option<Credentials>>>,
}

struct Credentials {
    access: String,
    refresh: String,
    until: Instant,
}

#[derive(Deserialize)]
struct Exchange {
    name: String,
    owner_id: String,
    access_token: String,
    refresh_token: String,
    token_type: String,
    scope: String,
    expires_in: u64,
}

/// Why a token request failed: only a refusal ends the stored sign-in.
#[derive(Debug, PartialEq)]
enum Fail {
    Offline,
    Refused,
}

impl Fail {
    fn message(&self) -> String {
        match self {
            Fail::Offline => OFFLINE.into(),
            Fail::Refused => SIGNED_OUT.into(),
        }
    }
}

fn post(origin: &str, path: &str, fields: &[(&str, &str)]) -> Result<String, Fail> {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(20)))
        .build();
    let mut response = ureq::Agent::new_with_config(config)
        .post(format!("{origin}/{path}"))
        .header("Cache-Control", "no-store")
        .send_form(fields.iter().copied())
        .map_err(|_| Fail::Offline)?;
    let status = response.status();
    // A server or rate-limit error says nothing about the grant: keep it for a retry.
    if status.is_server_error() || status.as_u16() == 429 {
        return Err(Fail::Offline);
    }
    if !status.is_success() {
        return Err(Fail::Refused);
    }
    response
        .body_mut()
        .with_config()
        .limit(8192)
        .read_to_string()
        .map_err(|_| Fail::Offline)
}

fn exchange(origin: &str, fields: &[(&str, &str)]) -> Result<(String, String, Credentials), Fail> {
    let start = Instant::now();
    let resource = format!("{origin}/api");
    let mut form = vec![("client_id", CLIENT), ("resource", resource.as_str())];
    form.extend_from_slice(fields);
    let result: Exchange =
        serde_json::from_str(&post(origin, "token", &form)?).map_err(|_| Fail::Refused)?;
    if result.scope != SCOPE
        || result.token_type != "Bearer"
        || !(1..=900).contains(&result.expires_in)
        || result.owner_id.len() != 64
        || !valid_secret(&result.access_token)
        || !valid_secret(&result.refresh_token)
    {
        return Err(Fail::Refused);
    }
    Ok((
        result.name,
        result.owner_id,
        Credentials {
            access: result.access_token,
            refresh: result.refresh_token,
            until: start + Duration::from_secs(result.expires_in.saturating_sub(10)),
        },
    ))
}

fn refresh_grant(origin: &str, refresh: &str) -> Result<(String, String, Credentials), Fail> {
    exchange(
        origin,
        &[("grant_type", "refresh_token"), ("refresh_token", refresh)],
    )
}

impl Session {
    pub fn server(&self) -> Server {
        self.server
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Why this sign-in won't outlast a restart, when it won't.
    pub fn note(&self) -> Option<String> {
        self.keep.note.lock().ok()?.clone()
    }

    pub fn signed_in(&self) -> bool {
        self.credentials.lock().is_ok_and(|slot| slot.is_some())
    }

    pub fn token(&self) -> Result<String, String> {
        // Serialize rotation so two publish jobs never replay the same refresh token.
        let mut slot = self.credentials.lock().map_err(|_| SIGNED_OUT)?;
        let current = slot.as_ref().ok_or(SIGNED_OUT)?;
        if Instant::now() < current.until {
            return Ok(current.access.clone());
        }
        let _guard = self.keep.guard();
        // Another editor may already have rotated the stored token.
        let refresh = self.keep.read().unwrap_or_else(|| current.refresh.clone());
        match refresh_grant(&self.origin, &refresh) {
            Ok((_, owner, fresh)) => {
                self.keep.save(&fresh.refresh);
                if owner != self.owner_id {
                    // The store now holds another account's sign-in from another editor.
                    *slot = None;
                    return Err(SIGNED_OUT.into());
                }
                let access = fresh.access.clone();
                *slot = Some(fresh);
                Ok(access)
            }
            Err(Fail::Offline) => Err(OFFLINE.into()),
            Err(Fail::Refused) => {
                self.keep.forget();
                *slot = None;
                Err(SIGNED_OUT.into())
            }
        }
    }

    /// Forgets this computer's sign-in locally first, then revokes it on Loom.
    pub fn sign_out(&self) -> Result<(), String> {
        let current = self.credentials.lock().map_err(|_| SIGNED_OUT)?.take();
        let stored = {
            let _guard = self.keep.guard();
            let stored = self.keep.read();
            self.keep.forget();
            stored
        };
        let Some(token) = stored.or(current.map(|c| c.refresh)) else {
            return Ok(());
        };
        post(
            &self.origin,
            "revoke",
            &[("client_id", CLIENT), ("token", &token)],
        )
        .map_err(|_| {
            format!(
                "Signed out locally: revoke this computer in {} Connections.",
                self.server.label()
            )
        })?;
        Ok(())
    }

    /// Drops this sign-in from the editor only. It stays stored for next time.
    pub fn set_aside(&self) {
        if let Ok(mut slot) = self.credentials.lock() {
            *slot = None;
        }
    }
}

/// Signs back in from the stored token, if there is one, without opening a browser.
pub fn restore(server: Server) -> Result<Option<Session>, String> {
    restore_at(server, server.origin().into(), Keep::system(server))
}

fn restore_at(server: Server, origin: String, keep: Keep) -> Result<Option<Session>, String> {
    let _guard = keep.guard();
    let Some(refresh) = keep.read() else {
        return match keep.vault {
            None => Ok(None),
            Some(_) => keep
                .note
                .lock()
                .ok()
                .and_then(|n| n.clone())
                .map_or(Ok(None), Err),
        };
    };
    let (name, owner_id, credentials) = refresh_grant(&origin, &refresh).map_err(|fail| {
        if fail == Fail::Refused {
            keep.forget();
        }
        fail.message()
    })?;
    keep.save(&credentials.refresh);
    Ok(Some(Session {
        name,
        owner_id,
        server,
        origin,
        keep: keep.clone(),
        credentials: Arc::new(Mutex::new(Some(credentials))),
    }))
}

fn random() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Cannot start secure sign-in: retry.")?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn valid_secret(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn callback(request: &str, host: &str, state: &str) -> Option<Result<String, String>> {
    let mut lines = request.split("\r\n");
    let target = lines
        .next()?
        .strip_prefix("GET /callback?")?
        .strip_suffix(" HTTP/1.1")?;
    let mut hosts = lines.filter_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case("host").then_some(value.trim())
    });
    if hosts.next() != Some(host) || hosts.next().is_some() {
        return None;
    }
    let pairs: Vec<_> = url::form_urlencoded::parse(target.as_bytes()).collect();
    if pairs.len() != 2 || !pairs.iter().any(|(k, v)| k == "state" && v == state) {
        return None;
    }
    for (key, value) in pairs {
        if key == "code" && valid_secret(&value) {
            return Some(Ok(value.into_owned()));
        }
        if key == "error" {
            return Some(Err("Sign-in canceled: try again when ready.".into()));
        }
    }
    None
}

fn receive(
    stream: &mut TcpStream,
    host: &str,
    state: &str,
    deadline: Instant,
) -> Option<Result<String, String>> {
    let end = deadline.min(Instant::now() + Duration::from_secs(2));
    let mut buf = [0; 8192];
    let mut len = 0;
    loop {
        stream
            .set_read_timeout(Some(end.checked_duration_since(Instant::now())?))
            .ok()?;
        let count = stream.read(&mut buf[len..]).ok()?;
        if count == 0 {
            return None;
        }
        len += count;
        if buf[..len].windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let request = std::str::from_utf8(&buf[..len])
        .ok()?
        .split_once("\r\n\r\n")?
        .0;
    let result = callback(request, host, state);
    let (status, message) = match &result {
        Some(Ok(_)) => ("200 OK", "You can return to Blockloom."),
        Some(Err(_)) => ("200 OK", "Sign-in canceled. You can return to Blockloom."),
        None => (
            "400 Bad Request",
            "Invalid callback. Retry sign-in from Blockloom.",
        ),
    };
    if stream
        .set_write_timeout(Some(Duration::from_secs(1)))
        .is_ok()
    {
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{message}"
        );
    }
    result
}

fn wait(
    listener: TcpListener,
    host: &str,
    state: &str,
    attempt: u64,
    deadline: Instant,
) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(|_| LOOPBACK)?;
    while Instant::now() < deadline {
        if attempt != ATTEMPT.load(Ordering::SeqCst) {
            return Err("Another sign-in started: use the latest tab.".into());
        }
        match listener.accept() {
            Ok((mut socket, _)) => {
                if let Some(result) = receive(&mut socket, host, state, deadline)
                    && attempt == ATTEMPT.load(Ordering::SeqCst)
                {
                    return result;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50))
            }
            Err(_) => return Err(LOOPBACK.into()),
        }
    }
    Err("Sign-in timed out: start again in Blockloom.".into())
}

/// Signs in through the browser. When it can't be opened, `unopened` gets the link to open by hand.
pub fn sign_in(server: Server, unopened: impl FnOnce(&str)) -> Result<Session, String> {
    let origin = server.origin();
    let attempt = ATTEMPT.fetch_add(1, Ordering::SeqCst) + 1;
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|_| LOOPBACK)?;
    let host = listener.local_addr().map_err(|_| LOOPBACK)?.to_string();
    let redirect = format!("http://{host}/callback");
    let state = random()?;
    let verifier = random()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let label = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
        .take(64)
        .collect::<String>();
    let mut url = Url::parse(origin).map_err(|_| SIGNED_OUT)?;
    url.set_path("/authorize");
    url.query_pairs_mut().extend_pairs([
        ("client_id", CLIENT),
        ("response_type", "code"),
        ("scope", SCOPE),
        ("resource", &format!("{origin}/api")),
        ("redirect_uri", &redirect),
        ("state", &state),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge),
        (
            "label",
            if label.is_empty() {
                "Blockloom desktop"
            } else {
                &label
            },
        ),
    ]);
    if open::that_detached_with_timeout(url.as_str(), Duration::from_secs(3)).is_err() {
        // Keep listening: the link works from any browser on this computer.
        unopened(url.as_str());
    }
    let code = wait(
        listener,
        &host,
        &state,
        attempt,
        Instant::now() + Duration::from_secs(600),
    )?;
    // The code goes back only to the origin this attempt opened.
    let (name, owner_id, credentials) = exchange(
        origin,
        &[
            ("grant_type", "authorization_code"),
            ("redirect_uri", &redirect),
            ("code", &code),
            ("code_verifier", &verifier),
        ],
    )
    .map_err(|fail| fail.message())?;
    let keep = Keep::system(server);
    {
        let _guard = keep.guard();
        keep.save(&credentials.refresh);
    }
    Ok(Session {
        name,
        owner_id,
        server,
        origin: origin.into(),
        keep,
        credentials: Arc::new(Mutex::new(Some(credentials))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::memory::Memory;

    const OWNER: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const ACCOUNT: &str = "loom-desktop-canary";

    fn secret(tag: char) -> String {
        std::iter::repeat_n(tag, 43).collect()
    }

    fn grant(owner: &str, access: &str, refresh: &str) -> (u16, String) {
        let body = serde_json::json!({
            "name": "Maya", "owner_id": owner, "access_token": access,
            "refresh_token": refresh, "token_type": "Bearer", "scope": SCOPE, "expires_in": 900,
        });
        (200, body.to_string())
    }

    /// A one-shot local token endpoint: answers each reply in turn and records request bodies.
    fn mock(replies: Vec<(u16, String)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        thread::spawn(move || {
            for (status, body) in replies {
                let (mut conn, _) = listener.accept().unwrap();
                let mut bytes = Vec::new();
                let mut buf = [0; 4096];
                let (head, length) = loop {
                    let n = conn.read(&mut buf).unwrap();
                    bytes.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&bytes).to_string();
                    if let Some((head, _)) = text.split_once("\r\n\r\n") {
                        let length = head
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        break (head.len() + 4, length);
                    }
                };
                while bytes.len() < head + length {
                    let n = conn.read(&mut buf).unwrap();
                    bytes.extend_from_slice(&buf[..n]);
                }
                let text = String::from_utf8_lossy(&bytes).to_string();
                log.lock().unwrap().push(text);
                let _ = write!(
                    conn,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (origin, seen)
    }

    fn keep(vault: &Arc<Memory>, dir: &tempfile::TempDir) -> Keep {
        Keep {
            vault: Some(vault.clone() as Arc<dyn Vault>),
            account: ACCOUNT.into(),
            label: "test".into(),
            lock: dir.path().join("canary.lock"),
            note: Default::default(),
        }
    }

    fn stored(refresh: &str) -> Arc<Memory> {
        let vault = Arc::new(Memory::default());
        vault.write(ACCOUNT, "test", refresh).unwrap();
        vault
    }

    fn expired(origin: &str, keep: Keep, refresh: &str) -> Session {
        Session {
            name: "Maya".into(),
            owner_id: OWNER.into(),
            server: Server::Canary,
            origin: origin.into(),
            keep,
            credentials: Arc::new(Mutex::new(Some(Credentials {
                access: secret('a'),
                refresh: refresh.into(),
                until: Instant::now(),
            }))),
        }
    }

    // Nothing listens here, so requests fail like a lost connection.
    fn unreachable() -> String {
        let port = TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap();
        format!("http://{port}")
    }

    #[test]
    #[ignore = "run with Loom's local desktop publishing harness"]
    fn local_hosted_release() {
        use crate::loom_publish::{Hosted, publish_build, status};
        let port: u16 = std::env::var("LOOM_TEST_PORT").unwrap().parse().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let origin = format!("http://127.0.0.1:{port}");
        let vault = stored(&std::env::var("LOOM_TEST_REFRESH").unwrap());
        let session = restore_at(Server::Canary, origin.clone(), keep(&vault, &dir))
            .unwrap()
            .unwrap();
        let build = Hosted::open(std::path::Path::new(
            &std::env::var("LOOM_TEST_BUILD").unwrap(),
        ))
        .unwrap();
        build.check(&session).unwrap();
        let upload = |title| {
            build
                .upload(&session, dir.path(), "local", title, "Test game", false)
                .unwrap()
        };
        let first = upload("Game");
        assert_eq!(first.revision, 1);
        assert!(
            status(&session, dir.path())
                .unwrap()
                .unwrap()
                .live()
                .is_none()
        );
        publish_build(&session, &first).unwrap();
        let next = upload("Update");
        assert_eq!(first.id, next.id);
        assert_eq!(next.revision, 2);
        publish_build(&session, &next).unwrap();
        let history = status(&session, dir.path()).unwrap().unwrap();
        assert_eq!(history.releases.len(), 2);
        assert_eq!(history.live().unwrap().revision, 2);
    }

    #[test]
    fn restart_restores_sign_in_and_rotates_the_stored_token() {
        let dir = tempfile::tempdir().unwrap();
        let vault = stored(&secret('1'));
        let (origin, seen) = mock(vec![grant(OWNER, &secret('A'), &secret('2'))]);
        let session = restore_at(Server::Canary, origin.clone(), keep(&vault, &dir))
            .unwrap()
            .unwrap();
        assert_eq!(
            (session.name.as_str(), session.owner_id.as_str()),
            ("Maya", OWNER)
        );
        assert_eq!(vault.get(ACCOUNT), Some(secret('2')));
        assert_eq!(session.token().unwrap(), secret('A'));
        assert!(session.note().is_none());
        let request = seen.lock().unwrap()[0].clone();
        assert!(request.starts_with("POST /token "));
        for field in [
            "grant_type=refresh_token".to_string(),
            format!("refresh_token={}", secret('1')),
            "client_id=loom-desktop".into(),
            format!(
                "resource={}",
                url::form_urlencoded::byte_serialize(format!("{origin}/api").as_bytes())
                    .collect::<String>()
            ),
        ] {
            assert!(request.contains(&field), "{field} missing from {request}");
        }
        assert!(request.contains("no-store"));
    }

    #[test]
    fn nothing_stored_stays_signed_out_without_a_request() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(Memory::default());
        assert!(
            restore_at(Server::Canary, unreachable(), keep(&vault, &dir))
                .unwrap()
                .is_none()
        );
        vault.write(ACCOUNT, "test", "not a token").unwrap();
        assert!(
            restore_at(Server::Canary, unreachable(), keep(&vault, &dir))
                .unwrap()
                .is_none()
        );
        let mut none = keep(&vault, &dir);
        none.vault = None;
        assert!(
            restore_at(Server::Canary, unreachable(), none)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_refused_token_is_forgotten_but_an_outage_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let vault = stored(&secret('1'));
        for origin in [
            unreachable(),
            mock(vec![(503, "{}".into())]).0,
            mock(vec![(429, "{}".into())]).0,
        ] {
            let result = restore_at(Server::Canary, origin, keep(&vault, &dir));
            assert_eq!(result.err().as_deref(), Some(OFFLINE));
            assert_eq!(vault.get(ACCOUNT), Some(secret('1')));
        }
        let (origin, _) = mock(vec![(400, r#"{"error":"invalid_grant"}"#.into())]);
        let result = restore_at(Server::Canary, origin, keep(&vault, &dir));
        assert_eq!(result.err().as_deref(), Some(SIGNED_OUT));
        assert_eq!(vault.get(ACCOUNT), None);
    }

    #[test]
    fn a_locked_store_is_reported_not_treated_as_signed_out() {
        let dir = tempfile::tempdir().unwrap();
        let vault = stored(&secret('1'));
        vault.broken.store(true, Ordering::SeqCst);
        assert_eq!(
            restore_at(Server::Canary, unreachable(), keep(&vault, &dir))
                .err()
                .as_deref(),
            Some("locked")
        );
    }

    #[test]
    fn editors_sharing_a_store_never_replay_a_rotated_token() {
        let dir = tempfile::tempdir().unwrap();
        let vault = stored(&secret('1'));
        let (origin, seen) = mock(vec![
            grant(OWNER, &secret('A'), &secret('2')),
            grant(OWNER, &secret('B'), &secret('3')),
        ]);
        // Both editors restored with token 1; the first rotates it to 2.
        let first = expired(&origin, keep(&vault, &dir), &secret('1'));
        let second = expired(&origin, keep(&vault, &dir), &secret('1'));
        assert_eq!(first.token().unwrap(), secret('A'));
        assert_eq!(second.token().unwrap(), secret('B'));
        let seen = seen.lock().unwrap();
        assert!(seen[0].contains(&format!("refresh_token={}", secret('1'))));
        assert!(seen[1].contains(&format!("refresh_token={}", secret('2'))));
        assert_eq!(vault.get(ACCOUNT), Some(secret('3')));
    }

    #[test]
    fn rotation_keeps_the_session_when_offline_and_ends_it_when_refused() {
        let dir = tempfile::tempdir().unwrap();
        let vault = stored(&secret('1'));
        let session = expired(&unreachable(), keep(&vault, &dir), &secret('1'));
        assert_eq!(session.token().err().as_deref(), Some(OFFLINE));
        assert!(session.signed_in());
        assert_eq!(vault.get(ACCOUNT), Some(secret('1')));

        let (origin, _) = mock(vec![(401, "{}".into())]);
        let session = expired(&origin, keep(&vault, &dir), &secret('1'));
        assert_eq!(session.token().err().as_deref(), Some(SIGNED_OUT));
        assert!(!session.signed_in());
        assert_eq!(vault.get(ACCOUNT), None);
    }

    #[test]
    fn another_account_in_the_store_signs_this_editor_out() {
        let dir = tempfile::tempdir().unwrap();
        let vault = stored(&secret('9'));
        let other = "f".repeat(64);
        let (origin, _) = mock(vec![grant(&other, &secret('A'), &secret('2'))]);
        let session = expired(&origin, keep(&vault, &dir), &secret('1'));
        assert_eq!(session.token().err().as_deref(), Some(SIGNED_OUT));
        // The other editor's rotated token is kept for it.
        assert_eq!(vault.get(ACCOUNT), Some(secret('2')));
    }

    #[test]
    fn unsaved_sign_ins_say_they_end_with_this_session() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(Memory::default());
        let keep = keep(&vault, &dir);
        vault.broken.store(true, Ordering::SeqCst);
        keep.save(&secret('1'));
        assert_eq!(keep.note.lock().unwrap().as_deref(), Some(NOT_SAVED));
        vault.broken.store(false, Ordering::SeqCst);
        keep.save(&secret('1'));
        assert!(keep.note.lock().unwrap().is_none());
        let mut none = keep.clone();
        none.vault = None;
        none.save(&secret('1'));
        assert_eq!(none.note.lock().unwrap().as_deref(), Some(NO_STORE));
    }

    #[test]
    fn sign_out_forgets_locally_even_when_revoke_fails() {
        let dir = tempfile::tempdir().unwrap();
        let vault = stored(&secret('2'));
        let session = expired(&unreachable(), keep(&vault, &dir), &secret('1'));
        let error = session.sign_out().unwrap_err();
        assert!(error.contains("Loom canary Connections"), "{error}");
        assert!(!session.signed_in());
        assert_eq!(vault.get(ACCOUNT), None);

        let vault = stored(&secret('2'));
        let (origin, seen) = mock(vec![(200, "{}".into())]);
        let session = expired(&origin, keep(&vault, &dir), &secret('1'));
        session.sign_out().unwrap();
        let request = seen.lock().unwrap()[0].clone();
        assert!(request.starts_with("POST /revoke "));
        // The newest stored token is the one revoked.
        assert!(request.contains(&format!("token={}", secret('2'))));
        assert_eq!(vault.get(ACCOUNT), None);
    }

    #[test]
    fn set_aside_keeps_the_stored_sign_in() {
        let dir = tempfile::tempdir().unwrap();
        let vault = stored(&secret('1'));
        let session = expired(&unreachable(), keep(&vault, &dir), &secret('1'));
        session.set_aside();
        assert!(!session.signed_in());
        assert_eq!(vault.get(ACCOUNT), Some(secret('1')));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn local_server_cannot_be_saved_or_use_system_credentials() {
        let server = Server::parse("local").unwrap();
        assert_eq!(server.origin(), "http://127.0.0.1:8816");
        assert!(Keep::system(server).vault.is_none());
        assert!(serde_json::to_vec(&Choice { server }).is_err());
        assert!(serde_json::from_str::<Choice>(r#"{"server":"local"}"#).is_err());
    }

    #[test]
    fn servers_keep_separate_origins_tokens_and_locks() {
        let (production, canary) = (
            Keep::system(Server::Production),
            Keep::system(Server::Canary),
        );
        assert_ne!(production.account, canary.account);
        assert_ne!(production.lock, canary.lock);
        assert_ne!(Server::Production.origin(), Server::Canary.origin());
        assert_eq!(Server::Canary.label(), "Loom canary");
        assert_eq!(Server::Production.other(), Server::Canary);
        for server in [Server::Production, Server::Canary] {
            assert_eq!(Server::parse(server.key()), Some(server));
            let json = serde_json::to_vec(&Choice { server }).unwrap();
            assert_eq!(
                serde_json::from_slice::<Choice>(&json).unwrap().server,
                server
            );
        }
        assert_eq!(Server::parse("staging"), None);
    }

    #[test]
    fn clones_share_one_session() {
        fn assert_session<T: Clone + Send + Sync>() {}
        assert_session::<Session>();
        let dir = tempfile::tempdir().unwrap();
        let vault = stored(&secret('1'));
        let (origin, _) = mock(vec![grant(OWNER, &secret('A'), &secret('2'))]);
        let session = expired(&origin, keep(&vault, &dir), &secret('1'));
        let clone = session.clone();
        assert_eq!(session.token().unwrap(), secret('A'));
        assert_eq!(clone.token().unwrap(), secret('A'));
        clone.set_aside();
        assert!(session.token().is_err());
    }

    #[test]
    fn only_the_expected_callback_completes_sign_in() {
        let state = random().unwrap();
        let code = random().unwrap();
        let request =
            format!("GET /callback?code={code}&state={state} HTTP/1.1\r\nHost: 127.0.0.1:9123");
        let parse = |s: &str| callback(s, "127.0.0.1:9123", &state);
        assert_eq!(parse(&request), Some(Ok(code.clone())));
        for invalid in [
            request.replace("GET", "POST"),
            request.replace("9123", "9124"),
            request.replace("callback", "elsewhere"),
            request.replace(&state, "other"),
            request.replace(&code, "bad"),
            request.replace("code=", "state=x&code="),
        ] {
            assert!(parse(&invalid).is_none());
        }
        assert!(
            parse(&request.replace(&format!("code={code}"), "error=access_denied"))
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn listener_ignores_unrelated_requests_and_closes() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let state = random().unwrap();
        let code = random().unwrap();
        let request =
            format!("GET /callback?state={state}&code={code} HTTP/1.1\r\nHost: {addr}\r\n\r\n");
        let client = thread::spawn(move || {
            for s in [request.replace("/callback", "/favicon.ico"), request] {
                let mut conn = TcpStream::connect(addr).unwrap();
                conn.write_all(s.as_bytes()).unwrap();
                let mut reply = String::new();
                conn.read_to_string(&mut reply).unwrap();
                assert!(reply.contains("no-store"));
            }
        });
        assert_eq!(
            wait(
                listener,
                &addr.to_string(),
                &state,
                ATTEMPT.load(Ordering::SeqCst),
                Instant::now() + Duration::from_secs(3)
            ),
            Ok(code)
        );
        client.join().unwrap();
        assert!(TcpStream::connect(addr).is_err());
    }

    #[test]
    fn timeout_and_replaced_attempt_are_bounded() {
        for (attempt, deadline) in [
            (0, Instant::now()),
            (u64::MAX, Instant::now() + Duration::from_secs(10)),
        ] {
            assert!(
                wait(
                    TcpListener::bind(("127.0.0.1", 0)).unwrap(),
                    "",
                    "",
                    attempt,
                    deadline
                )
                .is_err()
            );
        }
    }
}
