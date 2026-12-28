//! Progress and cancellation for a build and its child tools.

use std::cell::RefCell;
use std::io::{self, BufRead, BufReader};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
pub struct BuildControl {
    cancelled: Arc<AtomicBool>,
    progress: Arc<Mutex<(String, String)>>,
}

thread_local! {
    static ACTIVE: RefCell<Option<BuildControl>> = const { RefCell::new(None) };
}

impl BuildControl {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
    pub fn progress(&self) -> (String, String) {
        self.progress.lock().unwrap().clone()
    }
    pub fn detail(&self, text: &str) {
        self.progress.lock().unwrap().1 = text.to_string();
    }
    pub fn run<T>(&self, work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        struct Scope(Option<BuildControl>);
        impl Drop for Scope {
            fn drop(&mut self) {
                ACTIVE.with(|active| active.replace(self.0.take()));
            }
        }
        let _scope = Scope(ACTIVE.with(|active| active.replace(Some(self.clone()))));
        check()?;
        let result = work();
        check()?;
        result
    }
}

/// The build this thread is working for, to report from another thread.
pub fn current() -> Option<BuildControl> {
    ACTIVE.with(|active| active.borrow().clone())
}

pub fn check() -> Result<(), String> {
    if ACTIVE.with(|active| {
        active
            .borrow()
            .as_ref()
            .is_some_and(BuildControl::cancelled)
    }) {
        Err("Build cancelled.".to_string())
    } else {
        Ok(())
    }
}

pub fn step(text: &str) -> Result<(), String> {
    check()?;
    ACTIVE.with(|active| {
        if let Some(control) = active.borrow().as_ref() {
            *control.progress.lock().unwrap() = (text.to_string(), String::new());
        }
    });
    Ok(())
}

/// Says how far the current step is.
pub fn detail(text: &str) {
    if let Some(control) = current() {
        control.detail(text);
    }
}

/// Drains both pipes while waiting, so long compiler output cannot block Cancel.
pub fn output(command: &mut Command) -> io::Result<Output> {
    output_with_timeout(command, None)
}

pub(crate) fn output_with_timeout(
    command: &mut Command,
    limit: Option<Duration>,
) -> io::Result<Output> {
    crate::process::protect_signing_environment(command);
    let control = current();
    if control.is_none() && limit.is_none() {
        return command.output();
    }
    let control = control.unwrap_or_default();
    check().map_err(io::Error::other)?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn()?;
    let started = Instant::now();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let out = std::thread::spawn(move || read_pipe(stdout, None));
    let detail = control.clone();
    let err = std::thread::spawn(move || read_pipe(stderr, Some(detail)));
    let mut status = None;
    loop {
        if status.is_none() {
            status = child.try_wait()?;
        }
        if status.is_some() && out.is_finished() && err.is_finished() {
            break;
        }
        let timed_out = limit.is_some_and(|limit| started.elapsed() >= limit);
        if control.cancelled() || timed_out {
            // Compilers spawn linkers and workers; cancel their whole process tree.
            #[cfg(unix)]
            let _ = Command::new("kill")
                .args(["-KILL", "--", &format!("-{}", child.id())])
                .status();
            #[cfg(windows)]
            let _ = Command::new("taskkill")
                .args(["/F", "/T", "/PID", &child.id().to_string()])
                .status();
            let _ = child.kill();
            let _ = child.wait();
            if timed_out {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Tool did not respond before the time limit",
                ));
            }
            return Err(io::Error::other("Build cancelled."));
        }
        std::thread::sleep(Duration::from_millis(if limit.is_some() { 10 } else { 75 }));
    }
    let status = status.unwrap();
    let stdout = out
        .join()
        .map_err(|_| io::Error::other("Couldn't read tool output"))??;
    let stderr = err
        .join()
        .map_err(|_| io::Error::other("Couldn't read tool output"))??;
    if control.cancelled() {
        return Err(io::Error::other("Build cancelled."));
    }
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn read_pipe(pipe: impl io::Read, control: Option<BuildControl>) -> io::Result<Vec<u8>> {
    let mut reader = BufReader::new(pipe);
    let mut bytes = Vec::new();
    loop {
        let mut line = Vec::new();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if let Some(control) = &control {
            let text = String::from_utf8_lossy(&line);
            let text = text.trim();
            if !text.is_empty() {
                control.progress.lock().unwrap().1 = text.chars().take(300).collect();
            }
        }
        bytes.extend(line);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_commands_only_get_explicit_signing_variables() {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.arg("--list")
            .env(crate::android::STORE_PASS_ENV, "explicit");
        output(&mut cmd).unwrap();
        let variable = |name: &str| {
            cmd.get_envs()
                .find(|(key, _)| key == &name)
                .map(|(_, value)| value)
        };
        assert_eq!(
            variable(crate::android::STORE_PASS_ENV),
            Some(Some(std::ffi::OsStr::new("explicit")))
        );
        assert_eq!(variable(crate::android::KEY_PASS_ENV), Some(None));
        assert_eq!(variable("BLOCKLOOM_PLAY_ACCESS_TOKEN"), Some(None));
    }

    #[test]
    fn progress_and_cancellation_are_scoped() {
        let control = BuildControl::default();
        control
            .run(|| {
                step("Packing assets")?;
                Ok(())
            })
            .unwrap();
        assert_eq!(control.progress().0, "Packing assets");
        control.cancel();
        assert!(control.run(|| Ok(())).is_err());
        assert!(check().is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_timed_out_probe_reaps_the_child_without_an_active_build() {
        let started = Instant::now();
        let error = output_with_timeout(
            Command::new("sh").args(["-c", "echo ready; sleep 30 & wait"]),
            Some(Duration::from_millis(125)),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(4));
        let result = output_with_timeout(
            Command::new("sh").args(["-c", "printf recovered"]),
            Some(Duration::from_secs(5)),
        )
        .unwrap();
        assert_eq!(result.stdout, b"recovered");
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_stops_a_tool_and_its_children() {
        let control = BuildControl::default();
        let worker = control.clone();
        let thread = std::thread::spawn(move || {
            worker.run(|| {
                output(Command::new("sh").args(["-c", "echo running >&2; sleep 30 & wait"]))
                    .map_err(|e| e.to_string())
            })
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while control.progress().1 != "running" {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        control.cancel();
        assert!(thread.join().unwrap().unwrap_err().contains("cancelled"));
        assert!(std::time::Instant::now() < deadline);
    }
}
