//! What a playing game's blocks are doing, drawn on the open canvas: the ones
//! that ran, the ones a strand waits at, and a marker with the reason on each
//! one that failed.
use crate::{Editor, workspace::Tab};
use blockloom_core::{hub, project};
use blockstitch_core::diagnostics::CanvasMarks;
use gpui::*;
use serde_json::{Value, json};
use std::path::PathBuf;

fn path() -> PathBuf {
    project::data_dir().join("editor-running-blocks")
}

/// Whether the canvas shows a run, which it does until someone turns it off.
pub(crate) fn shown() -> bool {
    std::fs::read_to_string(path()).map_or(true, |text| text.trim() != "off")
}

fn save(on: bool) -> Result<(), String> {
    hub::write_file_atomic(&path(), if on { "on" } else { "off" })
        .map_err(|e| format!("Could not save this choice. Check folder permissions. {e}"))
}

/// The marks on `actor`'s canvas, from the state's `block_run`.
fn marks(run: &Value, actor: &str) -> CanvasMarks {
    let ids = |key: &str| -> Vec<String> {
        run[key]
            .as_array()
            .filter(|_| run["actor"] == actor)
            .into_iter()
            .flatten()
            .filter_map(|id| id.as_str().map(str::to_owned))
            .collect()
    };
    CanvasMarks {
        running_ids: ids("running"),
        paused_ids: ids("waiting"),
        block_marks: run["failed"][actor]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(id, why)| Some((id.clone(), why.as_str()?.to_owned())))
            .collect(),
    }
}

impl Editor {
    /// Puts the run on the open canvas, and a block somebody asked to see in
    /// the middle of it.
    pub(crate) fn sync_block_run(&mut self, cx: &mut Context<Self>) {
        let Some((actor, editor)) = &self.editor else {
            return;
        };
        let marks = marks(&self.state["block_run"], actor);
        let reveal = self
            .reveal
            .take_if(|(on, _)| on == actor)
            .map(|(_, block)| block);
        let canvas = editor.read(cx).canvas.clone();
        canvas.update(cx, |canvas, cx| {
            let run = canvas.run_state();
            // Each set repaints the canvas, and an idle one has nothing new.
            let same = run.marks == marks.block_marks
                && run.running.len() == marks.running_ids.len()
                && run.paused.len() == marks.paused_ids.len()
                && marks.running_ids.iter().all(|id| run.running.contains(id))
                && marks.paused_ids.iter().all(|id| run.paused.contains(id));
            if !same {
                canvas.set_run_marks(&marks, cx);
            }
            if let Some(block) = reveal {
                canvas.reveal_instruction(&block, cx);
            }
        });
    }

    pub(crate) fn toggle_block_run(&mut self, cx: &mut Context<Self>) {
        let on = self.state["block_run"].is_null();
        self.request("watch_blocks", json!({"on":on}), cx);
        if let Err(error) = save(on) {
            self.error = Some(error);
            cx.notify();
        }
    }

    /// Opens `actor`'s canvas on `block`.
    pub(crate) fn show_block(
        &mut self,
        actor: &str,
        block: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reveal = Some((actor.to_owned(), block.to_owned()));
        if !self.workspace.code_shown() {
            self.select_tab(Tab::Code, window, cx);
        }
        if self.state["selected_actor"] == actor {
            self.sync_block_run(cx);
        } else {
            self.request("select_actor", json!({"actorId":actor}), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CanvasMarks, marks};
    use serde_json::{Value, json};

    #[test]
    fn marks_follow_the_open_actor() {
        let run = json!({
            "actor": "a",
            "running": ["one", "two"],
            "waiting": ["nap"],
            "failed": {"b": {"bad": "division by zero"}},
        });
        let a = marks(&run, "a");
        assert_eq!(a.running_ids, ["one", "two"]);
        assert_eq!(a.paused_ids, ["nap"]);
        assert!(a.block_marks.is_empty());
        // Another actor's canvas only has its own failures.
        let b = marks(&run, "b");
        assert!(b.running_ids.is_empty() && b.paused_ids.is_empty());
        assert_eq!(b.block_marks["bad"], "division by zero");
        assert_eq!(marks(&Value::Null, "a"), CanvasMarks::default());
    }
}
