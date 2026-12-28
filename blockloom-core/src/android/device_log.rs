//! Follow a device without clearing other apps' log buffers.
use super::{
    AdbCommand, ApkInstall, Logcat, adb_binary, install_apk, play, validate_application_id,
};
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
        .adb_output(5)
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
        .adb_output(20)
        .map_err(|e| format!("Could not read logcat ({e}): check adb"))?;
    if !output.status.success() {
        return Err(format!(
            "Device log unavailable ({}): check adb authorization",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    if let Some(pid) = pid {
        check_renderer(&text, pid)?;
    }
    Ok(parse(&text, cursor, needle))
}

// A failed shader can leave the world blank while game logic keeps running.
fn check_renderer(text: &str, pid: u32) -> Result<(), String> {
    for line in text.lines() {
        if !(line.contains("bevy_render::")
            || line.contains("bevy-render/src/")
            || line.contains("emuglGLESv2_enc:"))
        {
            continue;
        }
        for issue in [
            "failed to create shader module",
            "failed to process shader error",
            "Caught rendering error",
            "Caught DeviceLost error",
            "GL error",
        ] {
            if line.contains(issue) {
                return Err(format!(
                    "Graphics error ({issue}): check the GPU and run adb logcat -d --pid={pid} on the selected device"
                ));
            }
        }
    }
    Ok(())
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

fn memory_kill(messages: &str, app: &str, expected_pid: Option<u32>) -> bool {
    let prefix = format!("Kill '{app}' (");
    messages.lines().any(|line| {
        line.strip_prefix(&prefix)
            .and_then(|tail| tail.split_once(')'))
            .and_then(|(pid, _)| pid.parse::<u32>().ok())
            .is_some_and(|pid| pid > 0 && expected_pid.is_none_or(|expected| expected == pid))
    })
}

fn game_pid(
    adb: &Path,
    device: Option<&str>,
    app: &str,
    since: &str,
    expected_pid: Option<u32>,
) -> Result<u32, String> {
    let result = command(adb, device)
        .args(["shell", "pidof", "-s", app])
        .adb_output(5)
        .map_err(|e| format!("Could not locate the game ({e}): check adb"))?;
    if result.status.success()
        && let Ok(pid) = String::from_utf8_lossy(&result.stdout)
            .trim()
            .parse::<u32>()
        && pid > 0
    {
        return Ok(pid);
    }
    // Android reports memory kills from a system process outside the game PID.
    if let Ok(output) = command(adb, device)
        .args([
            "logcat",
            "-d",
            "-v",
            "raw",
            "-T",
            since,
            "-s",
            "lowmemorykiller:I",
        ])
        .adb_output(20)
        && output.status.success()
        && memory_kill(&String::from_utf8_lossy(&output.stdout), app, expected_pid)
    {
        return Err(format!(
            "Android closed {app} to free memory: close other apps or increase emulator RAM and retry"
        ));
    }
    Err(format!(
        "{app} stopped during startup: check android-logcat on the selected device"
    ))
}

#[derive(Default)]
struct Frames {
    started: bool,
    first: Option<String>,
}

impl Frames {
    fn read(&mut self, log: Logcat) -> Result<Option<(String, String)>, String> {
        if !log.panics.is_empty() {
            return Err(format!(
                "The game crashed: check logcat\n{}",
                log.panics.join("\n")
            ));
        }
        for line in log.lines {
            if line.contains("blockloom: run started") {
                self.started = true;
                self.first = None;
            } else if self.started
                && (line.contains("blockloom: actors {") || line.contains("blockloom: game frame"))
            {
                if let Some(first) = self.first.take() {
                    return Ok(Some((first, line)));
                }
                self.first = Some(line);
            }
        }
        Ok(None)
    }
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
    let pid = game_pid(&adb, device, app, &install.started, None)?;
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut cursor = Cursor {
        since: install.started.clone(),
        count: 0,
    };
    let mut frames = Frames::default();
    loop {
        let result = frames.read(dump(&adb, device, Some(pid), &mut cursor, "blockloom:")?)?;
        if game_pid(&adb, device, app, &install.started, Some(pid))? != pid {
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
    fn low_memory_diagnostics_match_the_launched_game_and_process() {
        let log =
            "Kill 'org.test.game.demo' (23), uid 10340\nKill 'org.test.game' (789), uid 10123";
        assert!(memory_kill(log, "org.test.game", None));
        assert!(memory_kill(log, "org.test.game", Some(789)));
        assert!(!memory_kill(log, "org.test.game", Some(23)));
        assert!(!memory_kill(log, "org.test", None));
        assert!(!memory_kill(
            "Kill 'org.test.game' (0)",
            "org.test.game",
            None
        ));
    }

    #[test]
    fn android_panic_tag_keeps_the_driver_error_after_the_source_location() {
        let log = "1790000000.100123  123  123 E RustPanic: Unable to find a GPU!";
        let error = Frames::default()
            .read(parse(log, &mut Cursor::default(), "blockloom:"))
            .unwrap_err();
        assert!(error.contains("Unable to find a GPU!"));
    }

    #[test]
    fn a_render_failure_invalidates_a_running_game() {
        for message in [
            "E event .patched-deps/bevy-render/src/render_resource/pipeline_cache.rs:936: failed to create shader module: Validation Error",
            "RustStdoutStderr: ERROR bevy_render::error_handler: Caught rendering error: Validation Error",
            "E emuglGLESv2_enc: GL2Encoder.cpp:s_glTexSubImage2D:2472 GL error 0x502",
        ] {
            let error = check_renderer(message, 123).unwrap_err();
            assert!(error.contains("Graphics error"));
            assert!(error.contains("adb logcat -d --pid=123"));
        }
        assert!(check_renderer("game chat: failed to create shader module", 123).is_ok());
        assert!(check_renderer("bevy_render::renderer: AdapterInfo", 123).is_ok());
    }

    #[test]
    fn only_new_frames_after_a_start_count_and_a_panic_fails_the_run() {
        let row =
            |text: &str| format!("1790000000.100123  123  123 I blockloom: blockloom: {text}\n");
        let first = row("game frame") + &row("run started") + &row("game frame");
        let mut cursor = Cursor::default();
        let mut frames = Frames::default();
        assert!(
            frames
                .read(parse(&first, &mut cursor, "blockloom:"))
                .unwrap()
                .is_none()
        );
        let next = first + &row("game frame");
        let latest = parse(&next, &mut cursor, "blockloom:");
        assert_eq!(latest.lines.len(), 1);
        assert!(frames.read(latest).unwrap().is_some());
        assert!(
            Frames::default()
                .read(parse(
                    &(next + &row("panic: bad state")),
                    &mut Cursor::default(),
                    "blockloom:"
                ))
                .is_err()
        );
        assert!(!timestamp("today"));
    }
}
