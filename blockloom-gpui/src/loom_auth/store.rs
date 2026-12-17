//! The OS credential store for Loom refresh tokens.
//! Secrets go through stdin or the platform API, never argv or plain files.
use std::sync::Arc;

/// The service every Blockloom credential entry is filed under.
const SERVICE: &str = "Blockloom";

pub(super) trait Vault: Send + Sync {
    fn read(&self, account: &str) -> Result<Option<String>, String>;
    fn write(&self, account: &str, label: &str, secret: &str) -> Result<(), String>;
    fn delete(&self, account: &str) -> Result<(), String>;
}

/// This machine's credential store, or None when it has none Blockloom can use.
pub(super) fn system() -> Option<Arc<dyn Vault>> {
    #[cfg(windows)]
    {
        Some(Arc::new(windows::Credentials))
    }
    #[cfg(target_os = "macos")]
    {
        let tool = std::path::Path::new("/usr/bin/security");
        tool.is_file()
            .then(|| Arc::new(tools::Keychain(tool.into())) as Arc<dyn Vault>)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let tool = std::env::var_os("PATH").and_then(|path| {
            std::env::split_paths(&path)
                .map(|dir| dir.join("secret-tool"))
                .find(|tool| tool.is_file())
        })?;
        Some(Arc::new(tools::SecretService(tool)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

#[cfg(unix)]
mod tools {
    use super::{SERVICE, Vault};
    use std::{
        io::{Read, Write},
        path::PathBuf,
        process::{Command, Stdio},
        thread,
        time::{Duration, Instant},
    };

    // An unlock prompt can hold the tool open, so wait a while but not forever.
    const PATIENCE: Duration = Duration::from_secs(60);
    const UNREADABLE: &str = "Cannot use the credential store: unlock it and retry.";

    // Each backend reads the fields its tool reports through.
    #[allow(dead_code)]
    pub(super) struct Run {
        pub ok: bool,
        pub code: Option<i32>,
        pub stdout: String,
        pub stderr: String,
    }

    /// Runs `command`, feeding `input` on stdin, and kills it after `PATIENCE`.
    pub(super) fn run(mut command: Command, input: Option<&str>) -> Result<Run, String> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| UNREADABLE)?;
        let mut stdin = child.stdin.take().ok_or(UNREADABLE)?;
        if let Some(input) = input {
            stdin.write_all(input.as_bytes()).map_err(|_| UNREADABLE)?;
        }
        drop(stdin);
        let drain = |pipe: Option<Box<dyn Read + Send>>| {
            thread::spawn(move || {
                let mut text = String::new();
                if let Some(pipe) = pipe {
                    let _ = pipe.take(64 << 10).read_to_string(&mut text);
                }
                text
            })
        };
        let out = drain(child.stdout.take().map(|p| Box::new(p) as _));
        let err = drain(child.stderr.take().map(|p| Box::new(p) as _));
        let deadline = Instant::now() + PATIENCE;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|_| UNREADABLE)? {
                break status;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(UNREADABLE.into());
            }
            thread::sleep(Duration::from_millis(20));
        };
        Ok(Run {
            ok: status.success(),
            code: status.code(),
            stdout: out.join().unwrap_or_default(),
            stderr: err.join().unwrap_or_default(),
        })
    }

    /// Linux and BSD Secret Service through libsecret's `secret-tool`.
    #[cfg(not(target_os = "macos"))]
    pub(super) struct SecretService(pub PathBuf);

    #[cfg(not(target_os = "macos"))]
    impl SecretService {
        fn command(&self, verb: &str, label: Option<&str>, account: &str) -> Command {
            let mut command = Command::new(&self.0);
            command.arg(verb);
            if let Some(label) = label {
                command.args(["--label", label]);
            }
            command.args(["service", SERVICE, "account", account]);
            command
        }
    }

    #[cfg(not(target_os = "macos"))]
    impl Vault for SecretService {
        fn read(&self, account: &str) -> Result<Option<String>, String> {
            let run = run(self.command("lookup", None, account), None)?;
            match (run.ok, run.stderr.trim().is_empty()) {
                (true, _) => Ok(Some(run.stdout.trim().to_owned()).filter(|s| !s.is_empty())),
                // No match exits 1 silently; a locked or missing service says why.
                (false, true) => Ok(None),
                (false, false) => Err(UNREADABLE.into()),
            }
        }

        fn write(&self, account: &str, label: &str, secret: &str) -> Result<(), String> {
            if !run(self.command("store", Some(label), account), Some(secret))?.ok {
                return Err(UNREADABLE.into());
            }
            Ok(())
        }

        fn delete(&self, account: &str) -> Result<(), String> {
            let run = run(self.command("clear", None, account), None)?;
            if !run.ok && !run.stderr.trim().is_empty() {
                return Err(UNREADABLE.into());
            }
            Ok(())
        }
    }

    /// macOS login Keychain through `/usr/bin/security`.
    #[cfg(target_os = "macos")]
    pub(super) struct Keychain(pub PathBuf);

    // `security` exits 44 when no item matches.
    #[cfg(target_os = "macos")]
    const NOT_FOUND: Option<i32> = Some(44);

    #[cfg(target_os = "macos")]
    impl Vault for Keychain {
        fn read(&self, account: &str) -> Result<Option<String>, String> {
            let mut command = Command::new(&self.0);
            command.args(["find-generic-password", "-s", SERVICE, "-a", account, "-w"]);
            let run = run(command, None)?;
            match (run.ok, run.code) {
                (true, _) => Ok(Some(run.stdout.trim().to_owned()).filter(|s| !s.is_empty())),
                (false, NOT_FOUND) => Ok(None),
                _ => Err(UNREADABLE.into()),
            }
        }

        fn write(&self, account: &str, label: &str, secret: &str) -> Result<(), String> {
            // Interactive mode reads the command on stdin, keeping the secret out of argv.
            // Every argument is checked to be quote-free by the caller.
            let mut command = Command::new(&self.0);
            command.arg("-i");
            let line = format!(
                "add-generic-password -U -s {SERVICE} -a {account} -l \"{label}\" -w {secret}\n"
            );
            run(command, Some(&line))?;
            // `-i` does not report a failed command in its exit status: read it back.
            match self.read(account)? {
                Some(stored) if stored == secret => Ok(()),
                _ => Err(UNREADABLE.into()),
            }
        }

        fn delete(&self, account: &str) -> Result<(), String> {
            let mut command = Command::new(&self.0);
            command.args(["delete-generic-password", "-s", SERVICE, "-a", account]);
            let run = run(command, None)?;
            match (run.ok, run.code) {
                (true, _) | (false, NOT_FOUND) => Ok(()),
                _ => Err(UNREADABLE.into()),
            }
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::{SERVICE, Vault};
    use windows_sys::Win32::{
        Foundation::{ERROR_NOT_FOUND, GetLastError},
        Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
            CredReadW, CredWriteW,
        },
    };

    const UNREADABLE: &str = "Cannot use Windows Credential Manager: sign in to Windows and retry.";

    /// Windows Credential Manager. Local-machine persistence keeps the token off roaming profiles.
    pub(super) struct Credentials;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    fn target(account: &str) -> Vec<u16> {
        wide(&format!("{SERVICE}/{account}"))
    }

    impl Vault for Credentials {
        fn read(&self, account: &str) -> Result<Option<String>, String> {
            let target = target(account);
            let mut found: *mut CREDENTIALW = std::ptr::null_mut();
            // SAFETY: target is NUL-terminated and found is freed below with CredFree.
            let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) };
            if ok == 0 {
                // SAFETY: reads this thread's last error.
                return match unsafe { GetLastError() } {
                    ERROR_NOT_FOUND => Ok(None),
                    _ => Err(UNREADABLE.into()),
                };
            }
            // SAFETY: CredReadW succeeded, so found points to a valid credential and blob.
            let secret = unsafe {
                let credential = &*found;
                let blob = std::slice::from_raw_parts(
                    credential.CredentialBlob,
                    credential.CredentialBlobSize as usize,
                );
                let secret = String::from_utf8(blob.to_vec()).ok();
                CredFree(found.cast());
                secret
            };
            secret.map(Some).ok_or_else(|| UNREADABLE.into())
        }

        fn write(&self, account: &str, label: &str, secret: &str) -> Result<(), String> {
            let mut target = target(account);
            let mut comment = wide(label);
            let mut user = wide(account);
            let mut blob = secret.as_bytes().to_vec();
            // SAFETY: CREDENTIALW is plain data; zeroed is its empty value.
            let mut credential: CREDENTIALW = unsafe { std::mem::zeroed() };
            credential.Type = CRED_TYPE_GENERIC;
            credential.TargetName = target.as_mut_ptr();
            credential.Comment = comment.as_mut_ptr();
            credential.UserName = user.as_mut_ptr();
            credential.CredentialBlobSize = blob.len() as u32;
            credential.CredentialBlob = blob.as_mut_ptr();
            credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
            // SAFETY: every pointer above outlives this call.
            if unsafe { CredWriteW(&credential, 0) } == 0 {
                return Err(UNREADABLE.into());
            }
            Ok(())
        }

        fn delete(&self, account: &str) -> Result<(), String> {
            let target = target(account);
            // SAFETY: target is NUL-terminated.
            if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0
                // SAFETY: reads this thread's last error.
                && unsafe { GetLastError() } != ERROR_NOT_FOUND
            {
                return Err(UNREADABLE.into());
            }
            Ok(())
        }
    }
}

#[cfg(test)]
pub(super) mod memory {
    use super::Vault;
    use std::{collections::HashMap, sync::Mutex};

    /// A stand-in store for tests. `broken` makes every call fail like a locked store.
    #[derive(Default)]
    pub struct Memory {
        pub entries: Mutex<HashMap<String, String>>,
        pub broken: std::sync::atomic::AtomicBool,
    }

    impl Memory {
        fn check(&self) -> Result<(), String> {
            if self.broken.load(std::sync::atomic::Ordering::SeqCst) {
                return Err("locked".into());
            }
            Ok(())
        }

        pub fn get(&self, account: &str) -> Option<String> {
            self.entries.lock().unwrap().get(account).cloned()
        }
    }

    impl Vault for Memory {
        fn read(&self, account: &str) -> Result<Option<String>, String> {
            self.check()?;
            Ok(self.get(account))
        }
        fn write(&self, account: &str, _: &str, secret: &str) -> Result<(), String> {
            self.check()?;
            self.entries
                .lock()
                .unwrap()
                .insert(account.into(), secret.into());
            Ok(())
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            self.check()?;
            self.entries.lock().unwrap().remove(account);
            Ok(())
        }
    }
}
