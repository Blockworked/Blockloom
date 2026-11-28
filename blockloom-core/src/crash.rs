//! Crash reports: a panic in the editor or the runtime it started writes a
//! report under the data dir, and the editor sends it to Blockworked only
//! when the user has opted in (or says so for that report). Built games never
//! install this: their players aren't ours to report on.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Where reports go unless `BLOCKLOOM_CRASH_URL` says otherwise.
pub const DEFAULT_URL: &str = "https://community.blockworked.com/api/v1/crash-reports";

/// Log lines a report carries, newest last.
const LOG_LINES: usize = 200;
/// What the site takes; a longer field is cut, never refused.
const FIELD_LIMIT: usize = 4000;
const BACKTRACE_LIMIT: usize = 60_000;
const LINE_LIMIT: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// `editor` or `runtime`.
    pub app: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    /// `panic` for now; native crashes would be another kind.
    pub kind: String,
    pub message: String,
    /// `file:line` of the panic.
    pub location: String,
    pub thread: String,
    pub backtrace: String,
    pub log: Vec<String>,
    /// Unix seconds.
    pub at: u64,
}

/// A report waiting on disk, as the editor lists it.
#[derive(Debug, Clone, Serialize)]
pub struct Pending {
    pub path: String,
    pub app: String,
    pub message: String,
    pub at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Send every new report without asking.
    pub send: bool,
}

static LOG: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static WROTE: AtomicBool = AtomicBool::new(false);

/// Remembers a log line for the next report.
pub fn note(line: &str) {
    let mut line = line.to_string();
    truncate(&mut line, LINE_LIMIT);
    if let Ok(mut log) = LOG.lock() {
        if log.len() == LOG_LINES {
            log.pop_front();
        }
        log.push_back(line);
    }
}

pub fn dir() -> PathBuf {
    crate::project::data_dir().join("crashes")
}

fn settings_path() -> PathBuf {
    crate::project::data_dir().join("crash-reports.json")
}

pub fn settings() -> Settings {
    std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn set_settings(settings: &Settings) -> Result<(), String> {
    let text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    let path = settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    crate::files::replace_file(&path, text.as_bytes())
        .map_err(|e| format!("Couldn't save the crash report setting: {e}"))
}

/// Writes a report for the first panic in this process, then lets the
/// previous hook print it as before.
pub fn install(app: &'static str) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !WROTE.swap(true, Ordering::SeqCst) {
            let report = from_panic(app, info);
            let _ = write(&dir(), &report);
        }
        previous(info);
    }));
}

fn from_panic(app: &str, info: &std::panic::PanicHookInfo) -> Report {
    let message = info
        .payload()
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without a message".into());
    let location = info
        .location()
        .map(|l| format!("{}:{}", l.file(), l.line()))
        .unwrap_or_default();
    let thread = std::thread::current()
        .name()
        .unwrap_or("unnamed")
        .to_string();
    let backtrace = std::backtrace::Backtrace::force_capture().to_string();
    let log = LOG
        .lock()
        .map(|l| l.iter().cloned().collect())
        .unwrap_or_default();
    report(app, message, location, thread, backtrace, log)
}

fn report(
    app: &str,
    mut message: String,
    mut location: String,
    thread: String,
    mut backtrace: String,
    log: Vec<String>,
) -> Report {
    // The user's own folder names stay on their machine.
    let home = dirs::home_dir().map(|h| h.to_string_lossy().into_owned());
    let scrub = |text: String| match &home {
        Some(home) if home.len() > 1 => text.replace(home.as_str(), "~"),
        _ => text,
    };
    message = scrub(message);
    let log: Vec<String> = log.into_iter().map(scrub).collect();
    truncate(&mut message, FIELD_LIMIT);
    truncate(&mut location, FIELD_LIMIT);
    truncate(&mut backtrace, BACKTRACE_LIMIT);
    Report {
        app: app.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        kind: "panic".into(),
        message,
        location,
        thread,
        backtrace,
        log,
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    }
}

fn truncate(text: &mut String, limit: usize) {
    if text.len() > limit {
        let mut end = limit;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

fn write(dir: &Path, report: &Report) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{}-{}.json", report.at, std::process::id()));
    std::fs::write(&path, serde_json::to_vec_pretty(report)?)?;
    Ok(path)
}

/// Every report waiting in `dir`, oldest first. Unreadable files are left
/// out rather than failing the list.
pub fn pending_in(dir: &Path) -> Vec<Pending> {
    let mut found: Vec<Pending> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .filter_map(|path| {
            let report: Report = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
            Some(Pending {
                path: path.to_string_lossy().into_owned(),
                app: report.app,
                message: report.message,
                at: report.at,
            })
        })
        .collect();
    found.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.path.cmp(&b.path)));
    found
}

pub fn pending() -> Vec<Pending> {
    pending_in(&dir())
}

fn url() -> String {
    std::env::var("BLOCKLOOM_CRASH_URL").unwrap_or_else(|_| DEFAULT_URL.into())
}

/// Sends one waiting report and deletes it once the site has it.
#[cfg(not(target_arch = "wasm32"))]
pub fn send(path: &Path) -> Result<(), String> {
    let body = std::fs::read_to_string(path)
        .map_err(|e| format!("Couldn't read the crash report {}: {e}", path.display()))?;
    let url = url();
    ureq::post(&url)
        .header("Content-Type", "application/json")
        .send(body.as_str())
        .map_err(|e| {
            format!("Couldn't send the crash report to {url}: {e}. It stays saved: try again later")
        })?;
    std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Deletes waiting reports without sending them.
pub fn discard(paths: &[PathBuf]) -> Result<(), String> {
    for path in paths {
        if path.parent() != Some(dir().as_path()) {
            return Err(format!(
                "{} isn't a crash report: pick one from the list",
                path.display()
            ));
        }
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_written_listed_and_capped() {
        let dir = std::env::temp_dir().join(format!("blockloom-crash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let long = "x".repeat(FIELD_LIMIT + 10);
        let r = report(
            "editor",
            long,
            "src/a.rs:3".into(),
            "main".into(),
            "bt".into(),
            vec!["hello".into()],
        );
        assert_eq!(r.message.len(), FIELD_LIMIT);
        assert_eq!(r.version, env!("CARGO_PKG_VERSION"));
        let path = write(&dir, &r).unwrap();
        let listed = pending_in(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path, path.to_string_lossy());
        assert_eq!(listed[0].app, "editor");
        let back: Report = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(back, r);
        std::fs::write(dir.join("junk.json"), "{").unwrap();
        assert_eq!(pending_in(&dir).len(), 1, "a broken file is skipped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_home_folder_is_left_out() {
        let Some(home) = dirs::home_dir() else { return };
        let home = home.to_string_lossy().into_owned();
        if home.len() < 2 {
            return;
        }
        let r = report(
            "editor",
            format!("no file {home}/game/a.png"),
            String::new(),
            "main".into(),
            String::new(),
            vec![format!("opened {home}/game")],
        );
        assert_eq!(r.message, "no file ~/game/a.png");
        assert_eq!(r.log, ["opened ~/game"]);
    }

    #[test]
    fn notes_keep_only_the_newest_lines() {
        for i in 0..LOG_LINES + 5 {
            note(&format!("line {i}"));
        }
        let log = LOG.lock().unwrap();
        assert_eq!(log.len(), LOG_LINES);
        assert_eq!(log.back().unwrap(), &format!("line {}", LOG_LINES + 4));
    }

    #[test]
    fn only_a_report_can_be_discarded() {
        assert!(discard(&[PathBuf::from("/etc/passwd")]).is_err());
    }
}
