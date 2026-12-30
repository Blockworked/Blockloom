//! Check resources and answer editor queries with the selected adapter player.

use super::{AppState, plugins, project_runtime_for, require_engine_trust, worldgen};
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

/// Who answers a query.
#[derive(PartialEq)]
enum By {
    Player(PathBuf),
    /// This editor, for its own worldgen tools.
    Here,
}

#[derive(PartialEq)]
pub(super) struct Query {
    by: By,
    request: Value,
    pub(super) output: Option<blockloom_plugin_api::schema::EditorOutput>,
}

impl Query {
    /// Called under the project lock after command and argument validation.
    pub(super) fn prepare(
        s: &AppState,
        id: &str,
        name: &str,
        op: &str,
        args: &mut Value,
    ) -> Result<Option<Self>, String> {
        let Some(open) = &s.open else { return Ok(None) };
        if id == worldgen::ID {
            let command = worldgen::command(&format!("{id}/{name}"));
            return Ok(Some(Self {
                by: By::Here,
                request: json!({"plugin":id, "root":open.dir,
                    "project":worldgen::scene_of(&open.project),
                    "query":{"op":op,"args":args.take()}}),
                output: command.and_then(|c| c.editor_output.clone()),
            }));
        }
        let package = &open.plugins.plugins[id].package;
        if package.manifest.runtime.adapter.is_none()
            || !package
                .contributions
                .editor_queries
                .iter()
                .any(|q| q == name)
        {
            return Ok(None);
        }
        require_engine_trust(&crate::project_runtime::engine_crates(&open.plugins)?)?;
        let player = project_runtime_for(s)?
            .ok_or("Missing editor query player: build the project runtime in Plugins")?;
        let request = json!({
            "plugin":id, "hash":package.content_hash, "root":open.dir,
            "assets":package.manifest.capabilities.contains(&Capability::ProjectStorage),
            "project":plugins::project_resources(&open.project,id),
            "query":{"op":op,"args":args.take()}
        });
        let output = package
            .contributions
            .command(name)
            .and_then(|c| c.editor_output.clone());
        Ok(Some(Self {
            by: By::Player(player),
            request,
            output,
        }))
    }

    pub(super) fn run(&self) -> Result<Value, String> {
        let id = self.request["plugin"].as_str().unwrap();
        let op = self.request["query"]["op"].as_str().unwrap();
        let value = match &self.by {
            By::Player(player) => {
                let answer = check_player(player, &self.request).map_err(|e| {
                    format!(
                        "Cannot query {id} ({e}): update Blockloom and rebuild the project runtime"
                    )
                })?;
                query_result(id, op, answer)?
            }
            By::Here => {
                let root = Path::new(self.request["root"].as_str().unwrap_or_default());
                worldgen::answer(
                    root,
                    &self.request["project"],
                    op,
                    &self.request["query"]["args"],
                )?
            }
        };
        match &self.output {
            Some(spec) => plugins::output::present(spec, &self.request, value),
            None => Ok(value),
        }
    }
}

fn query_result(id: &str, op: &str, mut answer: Value) -> Result<Value, String> {
    validate_answer(id, &answer)?;
    if answer["op"] != op || answer.get("result").is_none() {
        return Err(format!(
            "Missing editor reply for {id} ({op}): update Blockloom and rebuild the project runtime"
        ));
    }
    Ok(answer["result"].take())
}

// Anonymous files avoid pipe backpressure if a plugin hangs or logs a long error.
fn check_player(player: &Path, request: &Value) -> std::io::Result<Value> {
    let mut input = tempfile::tempfile()?;
    let mut output = tempfile::tempfile()?;
    serde_json::to_writer(&mut input, request)?;
    if input.stream_position()? > 32 * 1024 * 1024 {
        return Err(std::io::Error::other(
            "Editor request too large: reduce project data below 32 MiB",
        ));
    }
    input.rewind()?;
    let mut child = blockloom_core::process::background_command(player)
        .args(["--test", "--check-adapter"])
        .stdin(input)
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()?;
    // A question may set real work going; a check before Play may not.
    let patience = Duration::from_secs(if request.get("query").is_some() {
        90
    } else {
        20
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(status)) => return Err(std::io::Error::other(status.to_string())),
            Ok(None) if start.elapsed() < patience => std::thread::sleep(Duration::from_millis(10)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(result.err().unwrap_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::TimedOut, "adapter check timed out")
                }));
            }
        }
    }
    let limit = if request.get("query").is_some() {
        16
    } else {
        1
    } * 1024
        * 1024;
    if output.metadata()?.len() > limit {
        return Err(std::io::Error::other(
            "Editor reply too large: request a smaller result",
        ));
    }
    output.rewind()?;
    Ok(serde_json::from_reader(output.take(limit))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_successful_preflight_or_different_query_cannot_be_a_result() {
        for bad in [
            json!({"valid":true,"plugin":"one"}),
            json!({"valid":true,"plugin":"one","op":"view"}),
            json!({"valid":true,"plugin":"two","op":"view","result":3}),
            json!({"valid":true,"plugin":"one","op":"other","result":3}),
            json!({"error":"asset missing"}),
        ] {
            assert!(query_result("one", "view", bad).is_err());
        }
        let good = json!({"valid":true,"plugin":"one","op":"view","result":{"valid":false}});
        assert_eq!(
            query_result("one", "view", good).unwrap(),
            json!({"valid":false})
        );
    }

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
        let large = json!({"data":"x".repeat(1024*1024)});
        assert!(check_player(&exe, &large).is_err());
        let larger = json!({"query":large});
        assert_eq!(check_player(&exe, &larger).unwrap(), larger);
        for script in ["exit 1", "echo broken"] {
            std::fs::write(&exe, format!("#!/bin/sh\n{script}\n")).unwrap();
            assert!(check_player(&exe, &input).is_err());
        }
    }
}
