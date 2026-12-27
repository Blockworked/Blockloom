//! Follow a device without clearing other apps' log buffers.
use super::{ApkInstall, Logcat, adb_binary, install_apk, play, validate_application_id};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

#[derive(Default, Clone)]
struct Cursor {
    since: String,
    count: usize,
}

type Key = (PathBuf, String);
static CURSORS: LazyLock<Mutex<HashMap<Key, Cursor>>> = LazyLock::new(Default::default);

fn key(adb: &Path, device: Option<&str>) -> Key {
    (adb.to_owned(), device.unwrap_or_default().into())
}

fn command(adb: &Path, device: Option<&str>) -> std::process::Command {
    let mut cmd = crate::process::background_command(adb);
    if let Some(serial) = device {
        cmd.args(["-s", serial]);
    }
    cmd
}

fn timestamp(stamp: &str) -> bool {
    stamp.split_once('.').is_some_and(|(secs, nanos)| {
        (9..=12).contains(&secs.len())
            && (1..=9).contains(&nanos.len())
            && secs
                .bytes()
                .chain(nanos.bytes())
                .all(|c| c.is_ascii_digit())
    })
}

/// The device and the desktop can have different clocks.
pub(super) fn before_launch(adb: &Path, device: Option<&str>) -> String {
    let Ok(output) = command(adb, device)
        .args(["shell", "date", "+%s.%N"])
        .output()
    else {
        return String::new();
    };
    let value = String::from_utf8_lossy(&output.stdout);
    let since = value.trim();
    if !output.status.success() || !timestamp(since) {
        return String::new();
    }
    CURSORS.lock().unwrap_or_else(|p| p.into_inner()).insert(
        key(adb, device),
        Cursor {
            since: since.into(),
            count: 0,
        },
    );
    since.into()
}

fn dump(
    adb: &Path,
    device: Option<&str>,
    pid: Option<u32>,
    cursor: &mut Cursor,
    needle: &str,
) -> Result<Logcat, String> {
    let mut cmd = command(adb, device);
    cmd.args(["logcat", "-d", "-v", "epoch", "-v", "usec"]);
    if let Some(pid) = pid {
        cmd.arg(format!("--pid={pid}"));
    }
    if !cursor.since.is_empty() {
        cmd.args(["-T", &cursor.since]);
    }
    let output = cmd
        .output()
        .map_err(|e| format!("Could not read logcat ({e}): check adb"))?;
    if !output.status.success() {
        return Err(format!(
            "Device log unavailable ({}): check adb authorization",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(parse(
        &String::from_utf8_lossy(&output.stdout),
        cursor,
        needle,
    ))
}

fn parse(text: &str, cursor: &mut Cursor, needle: &str) -> Logcat {
    let mut skip = cursor.count;
    let mut lines = Vec::new();
    let mut panics = Vec::new();
    let needle = needle.to_lowercase();
    for line in text.lines() {
        let Some(stamp) = line
            .split_ascii_whitespace()
            .next()
            .filter(|s| timestamp(s))
        else {
            continue;
        };
        // -T includes the exact starting timestamp. Several lines may share it.
        if stamp != cursor.since {
            cursor.since = stamp.into();
            cursor.count = 0;
            skip = 0;
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        cursor.count += 1;
        let mut rest = line.trim_start();
        for _ in 0..4 {
            rest = rest
                .split_once(char::is_whitespace)
                .map_or("", |(_, s)| s.trim_start());
        }
        super::collect_log_line(rest, &needle, &mut lines, &mut panics);
    }
    Logcat { lines, panics }
}

pub(super) fn tail(adb: &Path, device: Option<&str>, needle: &str) -> Result<Logcat, String> {
    let key = key(adb, device);
    let mut cursor = CURSORS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&key)
        .cloned()
        .unwrap_or_default();
    let result = dump(adb, device, None, &mut cursor, needle)?;
    CURSORS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(key, cursor);
    Ok(result)
}

#[derive(Serialize)]
pub struct Startup {
    pub install: ApkInstall,
    pub first_frame: String,
    pub later_frame: String,
}

fn game_pid(adb: &Path, device: Option<&str>, app: &str) -> Result<u32, String> {
    let result = command(adb, device)
        .args(["shell", "pidof", "-s", app])
        .output()
        .map_err(|e| format!("Could not locate the game ({e}): check adb"))?;
    if result.status.success()
        && let Ok(pid) = String::from_utf8_lossy(&result.stdout)
            .trim()
            .parse::<u32>()
        && pid > 0
    {
        return Ok(pid);
    }
    Err(format!(
        "{app} stopped during startup: check android-logcat on the selected device"
    ))
}

fn frames(log: Logcat) -> Result<Option<(String, String)>, String> {
    if !log.panics.is_empty() {
        return Err(format!(
            "The game crashed: check logcat\n{}",
            log.panics.join("\n")
        ));
    }
    let mut snapshots = log
        .lines
        .into_iter()
        .skip_while(|s| !s.contains("blockloom: run started"))
        .filter(|s| s.contains("blockloom: actors {") || s.contains("blockloom: game frame"));
    Ok(snapshots.next().zip(snapshots.next()))
}

/// Install one build and wait for two distinct markers from the same launch.
pub fn smoke(path: &Path, app: &str, device: Option<&str>) -> Result<Startup, String> {
    validate_application_id(app)?;
    let device = device.filter(|d| !d.is_empty());
    let install = match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "aab" => play::test_bundle(
            path,
            device.ok_or("Missing device: choose a serial to test this bundle")?,
            Some(app),
        )?,
        "apk" => {
            let tools = super::apk_tools()?;
            let package = super::run_tool(
                &tools.aapt2,
                &[
                    "dump".into(),
                    "packagename".into(),
                    path.to_string_lossy().into_owned(),
                ],
            )?;
            if package.trim() != app {
                return Err(format!("Unexpected APK package: choose the APK for {app}"));
            }
            install_apk(path, app, device)?
        }
        _ => return Err("Unknown Android build: choose an APK or AAB".into()),
    };
    if install.started.is_empty() {
        return Err("Could not read the device clock: check adb shell date before testing".into());
    }
    let adb = adb_binary()?;
    let pid = game_pid(&adb, device, app)?;
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let mut cursor = Cursor {
            since: install.started.clone(),
            count: 0,
        };
        let result = frames(dump(&adb, device, Some(pid), &mut cursor, "blockloom:")?)?;
        if game_pid(&adb, device, app)? != pid {
            return Err("Game restarted during startup: check android-logcat and try again".into());
        }
        if let Some((first_frame, later_frame)) = result {
            return Ok(Startup {
                install,
                first_frame,
                later_frame,
            });
        }
        if Instant::now() >= deadline {
            return Err("Timed out waiting for two game frames: open the game in front and check android-logcat".into());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_new_frames_after_a_start_count_and_a_panic_fails_the_run() {
        let row =
            |text: &str| format!("1790000000.100123  123  123 I blockloom: blockloom: {text}\n");
        let first = row("game frame") + &row("run started") + &row("game frame");
        let mut cursor = Cursor::default();
        assert!(
            frames(parse(&first, &mut cursor, "blockloom:"))
                .unwrap()
                .is_none()
        );
        let next = first + &row("game frame");
        assert_eq!(parse(&next, &mut cursor, "blockloom:").lines.len(), 1);
        assert!(
            frames(parse(&next, &mut Cursor::default(), "blockloom:"))
                .unwrap()
                .is_some()
        );
        assert!(
            frames(parse(
                &(next + &row("panic: bad state")),
                &mut Cursor::default(),
                "blockloom:"
            ))
            .is_err()
        );
        assert!(!timestamp("today"));
    }
}
