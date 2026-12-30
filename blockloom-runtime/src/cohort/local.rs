//! Same host, admission and two separate players as a remote match.
use blockloom_core::process::background_command;
use std::{
    io::{self, Read},
    os::{fd::OwnedFd, unix::net::UnixDatagram},
    path::Path,
    process::{Child, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub fn stop_on_close(quit: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let _ = io::stdin().read(&mut [0]);
        quit.store(true, Ordering::Release);
    });
}

#[derive(Default)]
pub(super) struct Clients(Vec<Child>);

impl Clients {
    pub fn launch(&mut self, project: &Path, dir: &Path) -> io::Result<()> {
        let exe = std::env::current_exe()?;
        let (left, right) = UnixDatagram::pair()?;
        for (i, keys) in [left, right].into_iter().enumerate() {
            let child = background_command(&exe)
                .arg("--cohort-join")
                .arg(project)
                .arg(dir.join(format!("player{}.invite", i + 1)))
                .arg("--shared-keys")
                .stdin(Stdio::from(OwnedFd::from(keys)))
                .spawn()?;
            self.0.push(child);
        }
        Ok(())
    }

    pub fn closed(&mut self) -> Result<bool, String> {
        for child in &mut self.0 {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                if status.success() {
                    return Ok(true);
                }
                return Err(format!(
                    "A player quit ({status}): check the runtime log and reopen both windows"
                ));
            }
        }
        Ok(false)
    }
}

impl Drop for Clients {
    fn drop(&mut self) {
        for child in &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
