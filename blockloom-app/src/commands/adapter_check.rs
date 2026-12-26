//! Check the in-memory project's resources with its selected adapter player.

use super::{AppState, plugins, project_runtime_for, require_engine_trust};
use blockloom_plugin_api::manifest::Capability;
use serde_json::{Value, json};
use std::{
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

/// Returns the already verified native player for Play or a native build.
pub(super) fn validate(s: &AppState, target: &str) -> Result<Option<PathBuf>, String> {
    let Some(open) = &s.open else { return Ok(None) };
    let mut checks = Vec::new();
    for (id, loaded) in &open.plugins.plugins {
        let package = &loaded.package;
        if !open
            .project
            .plugin_resources
            .iter()
            .any(|r| r.plugin == *id && package.contributions.preflight.contains(&r.type_id))
        {
            continue;
        }
        if package.manifest.runtime.adapter.is_none() {
            return Err(format!(
                "{id} requires adapter preflight: install its engine package or remove the preflight declaration"
            ));
        }
        let mut project = plugins::project_resources(&open.project, id);
        project["target"] = json!(target);
        checks.push((
            id,
            json!({"plugin":id,"hash":package.content_hash,
            "assets":package.manifest.capabilities.contains(&Capability::ProjectStorage),
            "root":open.dir,"project":project}),
        ));
    }
    if checks.is_empty() {
        return Ok(None);
    }
    require_engine_trust(&crate::project_runtime::engine_crates(&open.plugins)?)?;
    let player = project_runtime_for(s)?
        .ok_or("Missing project validator: build the project runtime in Plugins")?;
    for (id, request) in checks {
        let answer = check_player(&player, &request).map_err(|e| {
            format!("Cannot check {id} ({e}): update Blockloom and rebuild the project runtime")
        })?;
        validate_answer(id, &answer)?;
    }
    Ok(Some(player))
}

fn validate_answer(id: &str, answer: &Value) -> Result<(), String> {
    if let Some(why) = answer["error"].as_str() {
        return Err(format!("{id}: {why}"));
    }
    if answer["valid"] != true || answer["plugin"] != id {
        return Err(format!(
            "Missing project check from {id}: rebuild the project runtime in Plugins"
        ));
    }
    Ok(())
}

// Anonymous files avoid pipe backpressure if a plugin hangs or logs a long error.
fn check_player(player: &Path, request: &Value) -> std::io::Result<Value> {
    let mut input = tempfile::tempfile()?;
    let mut output = tempfile::tempfile()?;
    serde_json::to_writer(&mut input, request)?;
    input.rewind()?;
    let mut child = blockloom_core::process::background_command(player)
        .args(["--test", "--check-adapter"])
        .stdin(input)
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(status)) => return Err(std::io::Error::other(status.to_string())),
            Ok(None) if start.elapsed() < Duration::from_secs(20) => {
                std::thread::sleep(Duration::from_millis(10))
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(result.err().unwrap_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::TimedOut, "adapter check timed out")
                }));
            }
        }
    }
    output.rewind()?;
    Ok(serde_json::from_reader(output.take(1024 * 1024))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_check_requires_a_positive_answer_for_the_named_module() {
        for bad in [
            json!(null),
            json!({"valid":true}),
            json!({"valid":false,"plugin":"one"}),
            json!({"valid":true,"plugin":"two"}),
            json!({"valid":true,"plugin":"one","error":"bad geometry"}),
        ] {
            assert!(validate_answer("one", &bad).is_err());
        }
        assert!(validate_answer("one", &json!({"valid":true,"plugin":"one"})).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn the_check_channel_passes_a_large_document_and_rejects_failed_processes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("test-player");
        let input = json!({"data":"v".repeat(256*1024)});
        std::fs::write(
            &exe,
            "#!/bin/sh\ntest \"$1\" = --test && test \"$2\" = --check-adapter && cat\n",
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(check_player(&exe, &input).unwrap(), input);
        for script in ["exit 1", "echo broken"] {
            std::fs::write(&exe, format!("#!/bin/sh\n{script}\n")).unwrap();
            assert!(check_player(&exe, &input).is_err());
        }
    }
}
