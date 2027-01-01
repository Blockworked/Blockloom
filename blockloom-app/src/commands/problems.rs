//! The Problems panel: everything that stops Play or Build, or will surprise
//! somebody later, gathered from the checks that already exist.

use super::{lock, plugins};
use crate::state::{BlockRun, SharedState};
use blockloom_core::pipeline;
use blockloom_core::project::Project;
use blockloom_core::scene::Visual;
use blockloom_core::skeleton::Skeleton;
use blockloom_plugin_host::imports::{self, ImportState};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct Problem {
    /// `plugins`, `scripts`, `blocks`, `imports`, `assets`, `project` or
    /// `screens`.
    pub source: &'static str,
    /// `error` stops Play or Build, `warning` doesn't.
    pub severity: &'static str,
    pub message: String,
    /// A project file the problem is about, for "open" or "reimport".
    pub path: Option<String>,
    pub line: Option<u32>,
    /// The block it is about, for "show block".
    pub block: Option<BlockAt>,
}

/// A block on an actor's canvas.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct BlockAt {
    pub actor: String,
    pub id: String,
}

impl Problem {
    pub(super) fn new(source: &'static str, severity: &'static str, message: String) -> Self {
        Self {
            source,
            severity,
            message,
            path: None,
            line: None,
            block: None,
        }
    }
    pub(super) fn at(mut self, path: &str, line: Option<u32>) -> Self {
        self.path = Some(path.to_string());
        self.line = line;
        self
    }
}

/// `problems`: errors first, then warnings, each group in source order.
pub(crate) fn problems(state: &SharedState) -> Result<Vec<Problem>, String> {
    let s = lock(state)?;
    let (Some(open), Some(project)) = (s.open.as_ref(), s.project()) else {
        return Ok(Vec::new());
    };
    let mut out: Vec<Problem> = plugins::preflight_lines(&open.plugins, project)
        .into_iter()
        .map(|line| Problem::new("plugins", "error", line))
        .collect();
    out.extend(
        open.plugins
            .audit(project.plugin_records())
            .iter()
            .filter(|i| !i.blocks_run)
            .map(|i| Problem::new("plugins", "warning", plugins::describe(i))),
    );
    out.extend(
        open.plugins
            .conflicts()
            .into_iter()
            .filter(|c| !c.blocks_run)
            .map(|c| Problem::new("plugins", "warning", c.message)),
    );
    for (path, status) in &open.script_statuses {
        if let Some(error) = &status.error {
            let what = if status.stage == "load_failed" {
                "didn't load"
            } else {
                "didn't build"
            };
            out.push(
                Problem::new(
                    "scripts",
                    "error",
                    format!("{path} {what}: {}", first_line(error)),
                )
                .at(path, line_in(error, path)),
            );
        }
    }
    out.extend(failed_blocks(&s.block_run, project));
    for import in imports::status(&open.dir) {
        let why = match &import.state {
            ImportState::Fresh => continue,
            ImportState::SourceChanged => "changed since it was imported; reimport it".to_string(),
            ImportState::DependencyChanged { path } => {
                format!("reads {path}, which changed; reimport it")
            }
            ImportState::OutputMissing { path } => {
                format!("made {path}, which is gone; reimport it")
            }
            ImportState::OutputEdited { path } => format!("made {path}, which was edited by hand"),
            ImportState::SourceMissing => "is gone, but its import is still remembered".to_string(),
        };
        out.push(
            Problem::new("imports", "warning", format!("{} {why}", import.source))
                .at(&import.source, None),
        );
        for warning in import.warnings {
            out.push(
                Problem::new(
                    "imports",
                    "warning",
                    format!("{}: {warning}", import.source),
                )
                .at(&import.source, None),
            );
        }
    }
    for report in pipeline::scan_project(&open.dir) {
        for warning in &report.warnings {
            out.push(
                Problem::new("assets", "warning", format!("{}: {warning}", report.path))
                    .at(&report.path, None),
            );
        }
    }
    // Each scene's screens, composed the way the world will.
    for scene in &project.scenes {
        let composed = blockloom_core::ui_layers::scene_interface(
            Some(&open.dir),
            &scene.world,
            &project.settings,
        );
        for widget in &composed.document.widgets {
            let input = &project.settings.input;
            if let Some(message) = blockloom_core::touch_controls::problem(&widget.touch, input) {
                let message = format!("{}: {}: {message}", scene.name, widget.element.id);
                out.push(Problem::new("screens", "warning", message));
            }
        }
        for message in composed.errors {
            let path = message.split(": ").next().unwrap_or_default().to_string();
            let problem = Problem::new("screens", "warning", format!("{}: {message}", scene.name));
            out.push(if blockloom_core::ui_layers::is_screen(&path) {
                problem.at(&path, None)
            } else {
                problem
            });
        }
    }
    out.extend(body_parts(&open.dir, project));
    out.extend(missing_maps(&open.dir, project));
    for scene in &project.scenes {
        for wrong in blockloom_core::nav::agent::problems(&scene.actors) {
            let message = format!("{}: {wrong}", scene.name);
            out.push(Problem::new("project", "warning", message));
        }
    }
    out.extend(
        super::corridors::drafts(project)
            .into_iter()
            .map(|line| Problem::new("corridors", "warning", line)),
    );
    out.extend(
        super::worldgen::stale(project, &open.dir)
            .into_iter()
            .map(|line| Problem::new("worldgen", "warning", line)),
    );
    if let Some(dir) = s.project_dir() {
        out.extend(
            super::captures::troubles(project, dir)
                .into_iter()
                .map(|(severity, line)| Problem::new("captures", severity, line)),
        );
    }
    out.extend(
        super::machines::troubles(project)
            .into_iter()
            .map(|(severity, line)| Problem::new("machines", severity, line)),
    );
    for action in &project.settings.input.actions {
        let path = &action.touch_image;
        let missing = !path.is_empty()
            && !blockloom_core::assets::resolve(&open.dir, path).is_some_and(|p| p.is_file());
        if missing {
            out.push(Problem::new(
                "assets",
                "warning",
                format!(
                    "The touch picture of \"{}\", {path}, isn't there, so its button shows words: pick another in Project settings",
                    action.name
                ),
            ));
        }
    }
    out.sort_by_key(|p| p.severity != "error");
    Ok(out)
}

/// Blocks that failed in the last run, in actor order. One that has been
/// deleted since is no longer a problem.
fn failed_blocks(run: &BlockRun, project: &Project) -> Vec<Problem> {
    let mut out = Vec::new();
    for actor in &project.actors {
        let Some(failed) = run.failed.get(&actor.id) else {
            continue;
        };
        let program = blockloom_core::vm::compile(&actor.graph);
        let on_canvas: HashSet<&str> = program.sources.iter().flatten().map(|id| &**id).collect();
        for (id, message) in failed
            .iter()
            .filter(|(id, _)| on_canvas.contains(id.as_str()))
        {
            let mut problem = Problem::new(
                "blocks",
                "warning",
                format!("{}: a block failed in the last run: {message}", actor.name),
            );
            problem.block = Some(BlockAt {
                actor: actor.id.clone(),
                id: id.clone(),
            });
            out.push(problem);
        }
    }
    out
}

/// Maps that materials draw and that aren't there. Nothing is drawn of an
/// object until all of its maps are.
fn missing_maps(dir: &Path, project: &Project) -> Vec<Problem> {
    let mut gone: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
    for actor in project.scenes.iter().flat_map(|s| &s.actors) {
        for path in actor
            .components
            .material()
            .into_iter()
            .flat_map(|m| m.maps_named())
        {
            let there = || blockloom_core::assets::resolve(dir, path).is_some_and(|p| p.is_file());
            if gone.contains_key(path) || !there() {
                gone.entry(path).or_default().push(&actor.name);
            }
        }
    }
    let all = gone.into_iter().map(|(path, names)| {
        let others = match names.len() - 1 {
            0 => String::new(),
            1 => " and 1 other".into(),
            n => format!(" and {n} others"),
        };
        let message = format!(
            "{path} isn't there, so {}{others} can't be seen: update its texture set, or pick another map",
            names[0]
        );
        Problem::new("assets", "warning", message).at(path, None)
    });
    all.collect()
}

/// Every actor whose Animation names a bone its model doesn't have, or one
/// that can't do the job.
fn body_parts(dir: &Path, project: &Project) -> Vec<Problem> {
    let mut skeletons: HashMap<&str, Option<Skeleton>> = HashMap::new();
    let mut out = Vec::new();
    for scene in &project.scenes {
        for actor in &scene.actors {
            let ik = actor.components.animation().and_then(|a| a.ik.as_ref());
            let (Some(ik), Some(Visual::Model { path, .. })) = (ik, actor.visual()) else {
                continue;
            };
            if ik.named_parts().is_empty() {
                continue;
            }
            let model = skeletons.entry(path).or_insert_with(|| {
                blockloom_core::assets::resolve(dir, path)
                    .and_then(|file| Skeleton::bones_in(&file).ok())
            });
            // A model that is missing or can't be read is another problem.
            for wrong in model.iter().flat_map(|model| model.check(ik)) {
                let message = format!("{}: {}: {wrong}", scene.name, actor.name);
                out.push(Problem::new("project", "warning", message).at(path, None));
            }
        }
    }
    out
}

fn first_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(text)
}

/// The first `path:LINE` rustc points at in its output.
fn line_in(error: &str, path: &str) -> Option<u32> {
    let name = path.rsplit('/').next().unwrap_or(path);
    error.match_indices(name).find_map(|(at, _)| {
        let rest = error[at + name.len()..].strip_prefix(':')?;
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rustc_error_points_at_its_line() {
        let error = "error[E0425]: cannot find value `x`\n --> assets/scripts/ball.rs:12:5\n  |";
        assert_eq!(line_in(error, "assets/scripts/ball.rs"), Some(12));
        assert_eq!(line_in("no toolchain", "assets/scripts/ball.rs"), None);
        assert_eq!(first_line("\n  error: oops\nmore"), "error: oops");
    }
}
