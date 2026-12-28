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

fn game_pid(adb: &Path, device: Option<&str>, app: &str) -> Result<Option<u32>, String> {
    let result = command(adb, device)
        .args(["shell", "pidof", "-s", app])
        .adb_output(5)
        .map_err(|e| format!("Could not locate the game ({e}): check adb"))?;
    if !result.status.success() {
        return Ok(None);
    }
    String::from_utf8_lossy(&result.stdout)
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|pid| *pid > 0)
        .map(Some)
        .ok_or_else(|| "Unknown game process: check adb shell pidof on the selected device".into())
}

// Android 17 can clear the task and open the updated game again during am start.
fn system_relaunch(messages: &str, app: &str) -> bool {
    let component = format!("cmp={app}/android.app.NativeActivity");
    messages.lines().any(|line| {
        line.starts_with("START u")
            && line.contains(" (com.android.systemui) ")
            && line.contains("result code=0")
            && line
                .split_ascii_whitespace()
                .any(|word| word.trim_end_matches('}') == component)
            && line.split_ascii_whitespace().any(|word| {
                word.trim_start_matches('{')
                    .strip_prefix("flg=0x")
                    .and_then(|s| u32::from_str_radix(s, 16).ok())
                    .is_some_and(|flags| flags & 0x8000 != 0)
            })
    })
}

fn clean_exit(history: &str, app: &str, pid: u32) -> bool {
    let process = format!("process={app} reason=1 (EXIT_SELF) ");
    let id = format!("pid={pid}");
    history
        .split("ApplicationExitInfo #")
        .skip(1)
        .find(|entry| entry.split_ascii_whitespace().any(|field| field == id))
        .is_some_and(|entry| {
            entry.lines().any(|line| {
                line.trim_start().starts_with(&process)
                    && line
                        .split_ascii_whitespace()
                        .any(|field| field == "status=0")
            })
        })
}

fn replacement_pid(
    adb: &Path,
    device: Option<&str>,
    app: &str,
    since: &str,
    previous: Option<u32>,
    allowed: bool,
) -> Result<u32, String> {
    let log = command(adb, device)
        .args([
            "logcat",
            "-d",
            "-v",
            "raw",
            "-T",
            since,
            "-s",
            "lowmemorykiller:I",
            "ActivityTaskManager:I",
        ])
        .adb_output(20)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    if memory_kill(&log, app, previous) {
        return Err(format!(
            "Android closed {app} to free memory: close other apps or increase emulator RAM and retry"
        ));
    }
    if allowed
        && system_relaunch(&log, app)
        && previous.is_none_or(|pid| {
            command(adb, device)
                .args(["shell", "dumpsys", "activity", "exit-info", app])
                .adb_output(5)
                .is_ok_and(|out| {
                    out.status.success()
                        && clean_exit(&String::from_utf8_lossy(&out.stdout), app, pid)
                })
        })
    {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Some(pid) = game_pid(adb, device, app)?
                && Some(pid) != previous
            {
                return Ok(pid);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    Err(format!(
        "{app} stopped or restarted during startup: check android-logcat on the selected device"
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
    wait_for_frames(&adb, device, app, install)
}

fn wait_for_frames(
    adb: &Path,
    device: Option<&str>,
    app: &str,
    install: ApkInstall,
) -> Result<Startup, String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut pid = game_pid(adb, device, app)?;
    let mut allow_relaunch = true;
    loop {
        let mut cursor = Cursor {
            since: install.started.clone(),
            count: 0,
        };
        let mut frames = Frames::default();
        if let Some(id) = pid {
            loop {
                let result = frames.read(dump(adb, device, pid, &mut cursor, "blockloom:")?)?;
                if game_pid(adb, device, app)? != Some(id) {
                    // Catch a panic or first frame logged between the dump and the exit.
                    frames.read(dump(adb, device, pid, &mut cursor, "blockloom:")?)?;
                    break;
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
        pid = Some(replacement_pid(
            adb,
            device,
            app,
            &install.started,
            pid,
            allow_relaunch && !frames.started,
        )?);
        allow_relaunch = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const RESTART: &str = "START u0 {flg=0x8000 xflg=0x5 cmp=org.test.game/android.app.NativeActivity} with LAUNCH_SINGLE_TASK from uid 10200 (com.android.systemui) (realCallingUid=1000) result code=0";
    const EXIT: &str = "ApplicationExitInfo #0:\n timestamp=now pid=4884 realUid=123\n process=org.test.game reason=1 (EXIT_SELF) subreason=0 (UNKNOWN) status=0\n";

    #[test]
    fn only_a_successful_system_task_replacement_matches() {
        let app = "org.test.game";
        assert!(system_relaunch(RESTART, app));
        assert!(system_relaunch(
            &RESTART.replace("0x8000", "0x10008000"),
            app
        ));
        for other in [
            RESTART.replace(app, "org.test.game.other"),
            RESTART.replace("systemui", "shell"),
            RESTART.replace("0x8000", "0x10000000"),
            RESTART.replace("code=0", "code=3"),
        ] {
            assert!(!system_relaunch(&other, app));
        }
        assert!(clean_exit(EXIT, app, 4884));
        assert!(!clean_exit(EXIT, "org.test", 4884));
        assert!(!clean_exit(EXIT, app, 488));
        assert!(!clean_exit(
            &EXIT.replace("status=0", "status=1"),
            app,
            4884
        ));
        let crash = EXIT.replace("1 (EXIT_SELF)", "4 (CRASH)");
        assert!(!clean_exit(
            &(crash + &EXIT.replace("4884", "9999")),
            app,
            4884
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_process_must_supply_both_frames_before_smoke_can_pass() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let adb = dir.path().join("adb");
        let run = |mode: &str| {
            let script = format!(
                r#"#!/bin/sh
cd "$(dirname "$0")" || exit 2
case "$*" in
    "shell pidof -s org.test.game")
        if [ ! -e first ]; then
            touch first
            if [ "{mode}" = "initial-gap" ]; then touch gap; exit 1; fi
            echo 4884
        elif [ ! -e gap ]; then touch gap; exit 1
        elif [ -e second ] && [ "{mode}" = twice ]; then echo 5012
        else touch second; echo 4975; fi ;;
    *"--pid=4884"*)
        case "{mode}" in
            started) echo "1790000000.1 4884 1 I blockloom: blockloom: run started" ;;
            crash) echo "1790000000.1 4884 1 E RustPanic: fatal" ;;
        esac ;;
    *"--pid=4975"*)
        if [ "{mode}" = twice ]; then exit 0; fi
        echo "1790000001.1 4975 1 I blockloom: blockloom: run started"
        echo "1790000001.2 4975 1 I blockloom: blockloom: game frame one"
        echo "1790000001.3 4975 1 I blockloom: blockloom: game frame two" ;;
    "logcat "*)
        if [ "{mode}" = killed ]; then echo "Kill 'org.test.game' (4884), uid 123"; fi
        if [ "{mode}" != stopped ]; then echo "{RESTART}"; fi ;;
    "shell dumpsys activity exit-info org.test.game") echo "{EXIT}" ;;
    *) exit 1 ;;
esac
"#
            );
            std::fs::write(&adb, script).unwrap();
            std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o700)).unwrap();
            let install = ApkInstall {
                component: "org.test.game/android.app.NativeActivity".into(),
                device: String::new(),
                started: "1790000000.0".into(),
            };
            let result =
                wait_for_frames(&adb, None, "org.test.game", install).map_err(|s| s.to_lowercase());
            for name in ["first", "gap", "second"] {
                let _ = std::fs::remove_file(dir.path().join(name));
            }
            result
        };
        for mode in ["replaced", "initial-gap"] {
            let startup = run(mode).unwrap();
            assert!(startup.first_frame.ends_with("one") && startup.later_frame.ends_with("two"));
        }
        for mode in ["stopped", "started", "twice"] {
            assert!(run(mode).is_err_and(|msg| msg.contains("stopped or restarted")));
        }
        assert!(run("killed").is_err_and(|msg| msg.contains("free memory")));
        assert!(run("crash").is_err_and(|msg| msg.contains("crashed")));
    }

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
