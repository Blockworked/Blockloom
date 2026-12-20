//! One project-runtime build at a time, with progress and a stale-completion
//! check before anything is published into the project.

use crate::project_runtime::{self, EngineCrate, PreparedRuntime};
use blockloom_core::build_control::BuildControl;
use serde::Serialize;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RuntimeBuildStatus {
    pub id: u64,
    pub state: String,
    pub step: String,
    pub detail: String,
    pub error: Option<String>,
    pub binary: Option<String>,
    pub plugins: Vec<String>,
    pub project: String,
}

struct Job {
    status: RuntimeBuildStatus,
    control: BuildControl,
    worker: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
struct Jobs {
    job: Option<Job>,
    previous: VecDeque<RuntimeBuildStatus>,
    next_id: u64,
}

#[derive(Clone, Default)]
pub(crate) struct RuntimeBuilds(Arc<Mutex<Jobs>>);

impl RuntimeBuilds {
    pub(crate) fn running(&self) -> Result<bool, String> {
        let jobs = self.0.lock().map_err(|e| e.to_string())?;
        Ok(jobs
            .job
            .as_ref()
            .is_some_and(|job| job.status.state == "running"))
    }

    /// Starts a build worker. `commit` runs after compilation and owns the
    /// final state check and publish, so stale work never marks a project
    /// ready.
    pub(crate) fn start<F>(
        &self,
        project: &Path,
        crates: Vec<EngineCrate>,
        commit: F,
    ) -> Result<RuntimeBuildStatus, String>
    where
        F: FnOnce(&Path, &[EngineCrate], &PreparedRuntime) -> Result<PathBuf, String>
            + Send
            + 'static,
    {
        let dir = project.to_path_buf();
        let worker_crates = crates.clone();
        self.start_with(project, crates, move || {
            // Test hook for deterministic stale-completion cases.
            if let Ok(ms) = std::env::var("BLOCKLOOM_TEST_RUNTIME_BUILD_DELAY_MS")
                && let Ok(ms) = ms.parse::<u64>()
                && ms > 0
            {
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }
            let prepared = project_runtime::prepare(&worker_crates)?;
            blockloom_core::build_control::step("Publishing project runtime")?;
            commit(&dir, &worker_crates, &prepared)
        })
    }

    fn start_with<F>(
        &self,
        project: &Path,
        crates: Vec<EngineCrate>,
        run: F,
    ) -> Result<RuntimeBuildStatus, String>
    where
        F: FnOnce() -> Result<PathBuf, String> + Send + 'static,
    {
        let mut current = self.0.lock().map_err(|e| e.to_string())?;
        if let Some(job) = current
            .job
            .as_ref()
            .filter(|job| job.status.state == "running")
        {
            return Err(format!(
                "A project runtime build is already running (job {}): wait for it to finish.",
                job.status.id
            ));
        }
        current.next_id += 1;
        let id = current.next_id;
        if let Some(previous) = current.job.take() {
            current.previous.push_back(previous.status);
            if current.previous.len() > 16 {
                current.previous.pop_front();
            }
        }
        let status = RuntimeBuildStatus {
            id,
            state: "running".into(),
            step: "Preparing build".into(),
            detail: String::new(),
            error: None,
            binary: None,
            plugins: crates.iter().map(|c| c.plugin.clone()).collect(),
            project: project.to_string_lossy().into_owned(),
        };
        let control = BuildControl::default();
        current.job = Some(Job {
            status: status.clone(),
            control: control.clone(),
            worker: None,
        });
        let jobs = self.clone();
        let worker = std::thread::Builder::new()
            .name("blockloom-runtime-build".into())
            .spawn(move || {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| control.run(run)))
                        .unwrap_or_else(|_| {
                            Err("The runtime build worker stopped unexpectedly.".into())
                        });
                let mut current = jobs.0.lock().unwrap();
                let Some(job) = current.job.as_mut() else {
                    return;
                };
                if control.cancelled() {
                    job.status.state = "cancelled".into();
                    job.status.step = "Cancelled".into();
                } else {
                    match result {
                        Ok(binary) => {
                            job.status.state = "complete".into();
                            job.status.step = "Runtime ready".into();
                            job.status.binary = Some(binary.to_string_lossy().into_owned());
                        }
                        Err(error) => {
                            job.status.state = "failed".into();
                            job.status.step = "Build failed".into();
                            job.status.error = Some(error);
                        }
                    }
                }
                job.status.detail.clear();
            })
            .map_err(|e| {
                current.job = None;
                format!("Couldn't start the runtime build worker: {e}")
            })?;
        current.job.as_mut().unwrap().worker = Some(worker);
        Ok(status)
    }

    pub(crate) fn status(&self, id: u64) -> Result<RuntimeBuildStatus, String> {
        let current = self.0.lock().map_err(|e| e.to_string())?;
        if let Some(job) = current.job.as_ref().filter(|job| job.status.id == id) {
            let mut status = job.status.clone();
            if status.state == "running" {
                let (step, detail) = job.control.progress();
                if !step.is_empty() {
                    status.step = step;
                }
                status.detail = detail;
                if job.control.cancelled() {
                    status.step = "Cancelling...".into();
                }
            }
            return Ok(status);
        }
        current
            .previous
            .iter()
            .find(|status| status.id == id)
            .cloned()
            .ok_or_else(|| {
                "This project runtime build is no longer available: start a new build.".to_string()
            })
    }

    pub(crate) fn cancel(&self, id: u64) -> Result<(), String> {
        let current = self.0.lock().map_err(|e| e.to_string())?;
        if let Some(job) = current.job.as_ref().filter(|job| job.status.id == id) {
            if job.status.state == "running" {
                job.control.cancel();
            }
            return Ok(());
        }
        if current.previous.iter().any(|status| status.id == id) {
            return Ok(());
        }
        Err("This project runtime build is no longer available: start a new build.".to_string())
    }

    pub(crate) fn wait(&self, id: u64) -> Result<RuntimeBuildStatus, String> {
        loop {
            let status = self.status(id)?;
            match status.state.as_str() {
                "complete" => return Ok(status),
                "failed" => {
                    return Err(status
                        .error
                        .unwrap_or_else(|| "The project runtime build failed.".into()));
                }
                "cancelled" => return Err("Build cancelled.".into()),
                _ => std::thread::sleep(std::time::Duration::from_millis(50)),
            }
        }
    }

    pub(crate) fn shutdown(&self) {
        let worker = {
            let mut current = self.0.lock().unwrap();
            current.job.as_mut().and_then(|job| {
                job.control.cancel();
                job.worker.take()
            })
        };
        if let Some(worker) = worker {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crate_list() -> Vec<EngineCrate> {
        vec![EngineCrate {
            plugin: "com.example.tally".into(),
            dir: PathBuf::new(),
            lib: "tally".into(),
            hash: "h1".into(),
            local: true,
        }]
    }

    #[test]
    fn duplicate_builds_are_refused_and_progress_is_visible() {
        let builds = RuntimeBuilds::default();
        let project = Path::new("/tmp/project");
        let started = builds
            .start_with(project, crate_list(), || {
                blockloom_core::build_control::step("Compiling test").unwrap();
                std::thread::sleep(std::time::Duration::from_millis(150));
                blockloom_core::build_control::step("Publishing test").unwrap();
                Ok(PathBuf::from("/tmp/runtime"))
            })
            .unwrap();
        let duplicate = builds.start_with(project, crate_list(), || Ok(PathBuf::new()));
        assert!(duplicate.is_err());
        assert!(duplicate.unwrap_err().contains("already running"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut saw_step = false;
        loop {
            let status = builds.status(started.id).unwrap();
            if status.step == "Compiling test" {
                saw_step = true;
            }
            if status.state == "complete" {
                assert_eq!(status.binary.as_deref(), Some("/tmp/runtime"));
                break;
            }
            assert!(std::time::Instant::now() < deadline, "build timed out");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(saw_step);
        assert!(builds.status(started.id).unwrap().detail.is_empty());
    }

    #[test]
    fn a_failed_build_keeps_its_error_and_can_be_retried() {
        let builds = RuntimeBuilds::default();
        let project = Path::new("/tmp/project");
        let failed = builds
            .start_with(project, crate_list(), || {
                Err("Compiling com.example.tally failed: bad code".into())
            })
            .unwrap();
        let error = builds.wait(failed.id).unwrap_err();
        assert!(error.contains("bad code"));
        let retried = builds
            .start_with(project, crate_list(), || Ok(PathBuf::from("/tmp/runtime2")))
            .unwrap();
        assert_eq!(
            builds.wait(retried.id).unwrap().binary.as_deref(),
            Some("/tmp/runtime2")
        );
    }
}
