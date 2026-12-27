//! Optional release signing credentials in the user's system keyring.
#[cfg(not(any(windows, target_os = "macos")))]
use std::path::PathBuf;

/// The credential store label every entry is kept under.
pub const SERVICE: &str = "Blockloom";

/// Which password an entry holds: the keystore's, or the key's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Store,
    Key,
}

impl Purpose {
    fn suffix(self) -> &'static str {
        match self {
            Purpose::Store => "store",
            Purpose::Key => "key",
        }
    }
}

/// The account an entry is kept under: which key file, which alias inside
/// it, and which of its two passwords. Keyed tightly enough that two games
/// sharing one keystore file never read each other's passwords.
pub fn account_for(keystore: &str, alias: &str, purpose: Purpose) -> String {
    format!(
        "android-release-{}:{}@{}",
        purpose.suffix(),
        alias.trim(),
        keystore.trim()
    )
}

/// Signing secrets go through the OS API or a pipe, never a command argument.
#[derive(Debug, Clone)]
pub enum Keyring {
    #[cfg(target_os = "macos")]
    Keychain,
    #[cfg(windows)]
    CredentialManager,
    #[cfg(any(not(any(windows, target_os = "macos")), all(test, unix)))]
    SecretTool(std::path::PathBuf),
}

#[cfg(windows)]
#[path = "android_keyring/windows.rs"]
mod windows;

#[cfg(target_os = "macos")]
use security_framework::passwords;

impl Keyring {
    pub fn probe() -> Option<Self> {
        #[cfg(all(test, unix))]
        if let Some(path) = std::env::var_os("BLOCKLOOM_ANDROID_SECRET_TOOL")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_file())
        {
            return Some(Self::SecretTool(path));
        }
        #[cfg(windows)]
        {
            Some(Self::CredentialManager)
        }
        #[cfg(target_os = "macos")]
        {
            Some(Self::Keychain)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            secret_tool_path().map(Self::SecretTool)
        }
    }

    pub fn has(&self, account: &str) -> Result<bool, String> {
        Ok(self.read(account)?.is_some())
    }

    pub fn read(&self, account: &str) -> Result<Option<String>, String> {
        match self {
            #[cfg(windows)]
            Self::CredentialManager => windows::read(account),
            #[cfg(target_os = "macos")]
            Self::Keychain => match passwords::get_generic_password(SERVICE, account) {
                Ok(value) => String::from_utf8(value).map(Some).map_err(|_| {
                    "Invalid signing entry: forget it and enter the password again".into()
                }),
                Err(e) if e.code() == -25300 => Ok(None), // errSecItemNotFound
                Err(_) => Err(
                    "Keychain unavailable: unlock your login keychain or enter the password manually"
                        .into(),
                ),
            },
            #[cfg(any(not(any(windows, target_os = "macos")), all(test, unix)))]
            Self::SecretTool(tool) => {
                let output = std::process::Command::new(tool)
                    .args(["lookup", "service", SERVICE, "account", account])
                    .output()
                    .map_err(|e| {
                        format!("Cannot access Secret Service ({e}): check secret-tool")
                    })?;
                if !output.status.success() {
                    return Ok(None);
                }
                let secret = String::from_utf8(output.stdout)
                    .map_err(|_| "Invalid signing entry: forget it and re-enter the password")?;
                let secret = secret.trim_end_matches(['\r', '\n']);
                Ok((!secret.is_empty()).then(|| secret.to_owned()))
            }
        }
    }

    pub fn write(&self, account: &str, secret: &str) -> Result<(), String> {
        if secret.is_empty() {
            return Err("Empty signing password: enter the password before saving".into());
        }
        match self {
            #[cfg(windows)]
            Self::CredentialManager => windows::write(account, secret),
            #[cfg(target_os = "macos")]
            Self::Keychain => passwords::set_generic_password(SERVICE, account, secret.as_bytes())
                .map_err(|_| {
                    "Could not save the signing password: unlock the login keychain and try again"
                        .into()
                }),
            #[cfg(any(not(any(windows, target_os = "macos")), all(test, unix)))]
            Self::SecretTool(tool) => {
                use std::io::Write;
                use std::process::Stdio;
                let mut child = std::process::Command::new(tool)
                    .args([
                        "store",
                        &format!("--label=Blockloom release key ({account})"),
                        "service",
                        SERVICE,
                        "account",
                        account,
                    ])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| {
                        format!("Cannot access Secret Service ({e}): check secret-tool")
                    })?;
                let sent = child
                    .stdin
                    .take()
                    .is_some_and(|mut pipe| pipe.write_all(secret.as_bytes()).is_ok());
                let ok = child.wait().is_ok_and(|status| status.success());
                if !ok || !sent {
                    return Err("Could not save the signing password: unlock Secret Service or enter it on each build".into());
                }
                Ok(())
            }
        }
    }

    pub fn delete(&self, account: &str) -> Result<bool, String> {
        match self {
            #[cfg(windows)]
            Self::CredentialManager => windows::delete(account),
            #[cfg(target_os = "macos")]
            Self::Keychain => match passwords::delete_generic_password(SERVICE, account) {
                Ok(()) => Ok(true),
                Err(e) if e.code() == -25300 => Ok(false), // errSecItemNotFound
                Err(_) => Err(
                    "Could not remove the signing password: unlock the login keychain and try again"
                        .into(),
                ),
            },
            #[cfg(any(not(any(windows, target_os = "macos")), all(test, unix)))]
            Self::SecretTool(tool) => {
                if !self.has(account)? {
                    return Ok(false);
                }
                let output = std::process::Command::new(tool)
                    .args(["clear", "service", SERVICE, "account", account])
                    .output()
                    .map_err(|e| {
                        format!("Cannot access Secret Service ({e}): check secret-tool")
                    })?;
                if !output.status.success() {
                    return Err(
                        "Could not remove the signing password: unlock Secret Service and try again"
                            .into(),
                    );
                }
                Ok(true)
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
/// Where `secret-tool` lives: `BLOCKLOOM_ANDROID_SECRET_TOOL` wins when it
/// names a runnable file (a custom install, or a test stub), else the PATH
/// lookup. Empty clears back to the lookup.
fn secret_tool_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("BLOCKLOOM_ANDROID_SECRET_TOOL") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    // A bare name runs through PATH; only accept it when it exists there.
    if std::process::Command::new("secret-tool")
        .arg("--help")
        .output()
        .is_ok()
    {
        return Some(PathBuf::from("secret-tool"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::path::{Path, PathBuf};

    /// A fake `secret-tool`: `store` appends `account secret` lines to a
    /// file, `lookup` prints the last secret for the account, `clear` drops
    /// its lines. Argv-shaped like the real one, so the protocol is what's
    /// tested, not the stub.
    #[cfg(unix)]
    fn stub_secret_tool(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let db = dir.join("entries.txt");
        let path = dir.join("secret-tool");
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\ndb=\"{}\"\nset -- \"$@\"\ncmd=\"$1\"; shift\nacc=\"\"\nprev=\"\"\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"account\" ]; then acc=\"$a\"; fi\n  prev=\"$a\"\ndone\ncase \"$cmd\" in\nstore) IFS= read -r secret; touch \"$db\"; grep -v \"^$acc \" \"$db\" 2>/dev/null > \"$db.tmp\" || true; mv \"$db.tmp\" \"$db\"; echo \"$acc $secret\" >> \"$db\";;\nlookup) touch \"$db\"; grep \"^$acc \" \"$db\" 2>/dev/null | tail -1 | cut -d' ' -f2-;;\nclear) touch \"$db\"; grep -v \"^$acc \" \"$db\" 2>/dev/null > \"$db.tmp\" || true; mv \"$db.tmp\" \"$db\";;\n*) exit 1;;\nesac\n",
                db.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn accounts_name_the_file_alias_and_purpose() {
        let store = account_for("/keys/r.keystore", "upload", Purpose::Store);
        let key = account_for("/keys/r.keystore", "upload", Purpose::Key);
        assert_ne!(store, key);
        assert!(store.contains("upload"));
        assert!(store.contains("/keys/r.keystore"));
        assert_eq!(
            account_for(" /keys/r.keystore ", " upload ", Purpose::Store),
            store
        );
    }

    #[test]
    #[cfg(unix)]
    fn the_secret_tool_round_trip_replaces_and_forgets() {
        let root = std::env::temp_dir().join(format!("blockloom-keyring-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let tool = stub_secret_tool(&root);
        let ring = Keyring::SecretTool(tool);
        assert_eq!(ring.read("pond-store").unwrap(), None);
        assert!(!ring.has("pond-store").unwrap());
        ring.write("pond-store", "secret1").unwrap();
        assert_eq!(ring.read("pond-store").unwrap().as_deref(), Some("secret1"));
        // A second write replaces rather than piling up.
        ring.write("pond-store", "secret2").unwrap();
        assert_eq!(ring.read("pond-store").unwrap().as_deref(), Some("secret2"));
        assert!(ring.delete("pond-store").unwrap());
        assert_eq!(ring.read("pond-store").unwrap(), None);
        // Deleting twice is quiet, not an error.
        assert!(!ring.delete("pond-store").unwrap());
        // Empty secrets never reach the store.
        assert!(ring.write("pond-store", "").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_live_probe_never_errors_on_read() {
        // No assertion on the answer: headless CI has no Secret Service
        // daemon, a desktop does. What matters is a probed store answers
        // Ok (missing entries read as None), never Err or a panic.
        if let Some(ring) = Keyring::probe() {
            assert!(ring.read("blockloom-probe-nobody").is_ok());
        }
    }
}
