//! Loom canary credentials live only in this editor process.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use url::Url;

pub const ORIGIN: &str = "https://loom.canary.blockworked.com";
const CLIENT: &str = "loom-desktop";
const SCOPE: &str = "loom:drafts loom:submissions";
const SIGNED_OUT: &str = "Signed out: sign in again to publish.";
const LOOPBACK: &str = "Cannot receive browser sign-in: allow local connections and retry.";
static ATTEMPT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
pub struct Session {
    pub name: String,
    pub owner_id: String,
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

fn post(path: &str, fields: &[(&str, &str)]) -> Result<String, String> {
    let config = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(20)))
        .build();
    let mut response = ureq::Agent::new_with_config(config)
        .post(format!("{ORIGIN}/{path}"))
        .header("Cache-Control", "no-store")
        .send_form(fields.iter().copied())
        .map_err(|_| SIGNED_OUT)?;
    if !response.status().is_success() {
        return Err(SIGNED_OUT.into());
    }
    response
        .body_mut()
        .with_config()
        .limit(8192)
        .read_to_string()
        .map_err(|_| SIGNED_OUT.into())
}

fn exchange(fields: &[(&str, &str)]) -> Result<(String, String, Credentials), String> {
    let start = Instant::now();
    let resource = format!("{ORIGIN}/api");
    let mut form = vec![("client_id", CLIENT), ("resource", resource.as_str())];
    form.extend_from_slice(fields);
    let result: Exchange = serde_json::from_str(&post("token", &form)?).map_err(|_| SIGNED_OUT)?;
    if result.scope != SCOPE
        || result.token_type != "Bearer"
        || !(1..=900).contains(&result.expires_in)
        || result.owner_id.len() != 64
        || !valid_secret(&result.access_token)
        || !valid_secret(&result.refresh_token)
    {
        return Err(SIGNED_OUT.into());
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

impl Session {
    pub fn token(&self) -> Result<String, String> {
        self.token_with(|refresh| {
            let (_, owner, credentials) =
                exchange(&[("grant_type", "refresh_token"), ("refresh_token", refresh)])?;
            if owner != self.owner_id {
                return Err(SIGNED_OUT.into());
            }
            Ok(credentials)
        })
    }

    fn token_with(
        &self,
        rotate: impl FnOnce(&str) -> Result<Credentials, String>,
    ) -> Result<String, String> {
        // Serialize rotation so two publish jobs never replay the same refresh token.
        let mut slot = self.credentials.lock().map_err(|_| SIGNED_OUT)?;
        let current = slot.as_ref().ok_or(SIGNED_OUT)?;
        if Instant::now() < current.until {
            return Ok(current.access.clone());
        }
        let expired = slot.take().ok_or(SIGNED_OUT)?;
        *slot = Some(rotate(&expired.refresh)?);
        Ok(slot.as_ref().ok_or(SIGNED_OUT)?.access.clone())
    }

    pub fn sign_out(&self) -> Result<(), String> {
        let current = self.credentials.lock().map_err(|_| SIGNED_OUT)?.take();
        if let Some(old) = current {
            post("revoke", &[("client_id", CLIENT), ("token", &old.refresh)]).map_err(
                |_| "Signed out locally: revoke this computer in Loom canary Connections.",
            )?;
        }
        Ok(())
    }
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

pub fn sign_in() -> Result<Session, String> {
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
    let mut url = Url::parse(ORIGIN).map_err(|_| SIGNED_OUT)?;
    url.set_path("/authorize");
    url.query_pairs_mut().extend_pairs([
        ("client_id", CLIENT),
        ("response_type", "code"),
        ("scope", SCOPE),
        ("resource", &format!("{ORIGIN}/api")),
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
    open::that_detached_with_timeout(url.as_str(), Duration::from_secs(3))
        .map_err(|_| "Cannot open the browser: set a default browser and retry.")?;
    let code = wait(
        listener,
        &host,
        &state,
        attempt,
        Instant::now() + Duration::from_secs(600),
    )?;
    let (name, owner_id, credentials) = exchange(&[
        ("grant_type", "authorization_code"),
        ("redirect_uri", &redirect),
        ("code", &code),
        ("code_verifier", &verifier),
    ])?;
    Ok(Session {
        name,
        owner_id,
        credentials: Arc::new(Mutex::new(Some(credentials))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clones_share_rotation_and_forget_failed_credentials() {
        fn assert_session<T: Clone + Send + Sync>() {}
        assert_session::<Session>();
        let refresh = random().unwrap();
        let session = Session {
            name: "Local".into(),
            owner_id: "test".into(),
            credentials: Arc::new(Mutex::new(Some(Credentials {
                access: random().unwrap(),
                refresh: refresh.clone(),
                until: Instant::now(),
            }))),
        };
        let clone = session.clone();
        let access = session
            .token_with(|old| {
                assert_eq!(old, refresh);
                Ok(Credentials {
                    access: random()?,
                    refresh: random()?,
                    until: Instant::now() + Duration::from_secs(30),
                })
            })
            .unwrap();
        assert_eq!(clone.token().unwrap(), access);
        session.credentials.lock().unwrap().as_mut().unwrap().until = Instant::now();
        assert!(clone.token_with(|_| Err(SIGNED_OUT.into())).is_err());
        assert!(session.token().is_err());
        assert!(session.sign_out().is_ok());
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
