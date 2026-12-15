//! Project diagnostics in backend order, with project-relative file actions.
use crate::{frame, run_log};
use blockstitch_gpui::controls::Kit;
use blockstitch_gpui::list_scroll::ListScroll;
use gpui::{prelude::*, *};
use serde_json::Value;
use std::rc::Rc;

pub(super) enum Action {
    Close,
    Refresh,
    Reveal(String),
}

#[derive(serde::Deserialize, PartialEq)]
struct Problem {
    severity: String,
    source: String,
    message: String,
    path: Option<String>,
    line: Option<u32>,
}

impl Problem {
    fn source(&self) -> &str {
        match self.source.as_str() {
            "plugins" => "Plugins",
            "scripts" => "Script",
            "imports" => "Import",
            "assets" => "Asset",
            "screens" => "Screen",
            other => other,
        }
    }

    fn file(&self) -> Option<String> {
        let path = self.path.as_deref()?;
        if path.starts_with(['/', '\\']) {
            return None;
        }
        blockloom_core::assets::normalize(path).filter(|p| !p.is_empty())
    }

    fn copy_text(&self) -> String {
        let mut text = format!("{} ({})", self.source(), self.severity);
        if let Some(path) = self.file() {
            text.push_str(&format!(" {path}"));
            if let Some(line) = self.line.filter(|l| *l > 0) {
                text.push_str(&format!(":{line}"));
            }
        }
        format!("{text}\n{}", self.message)
    }
}

fn counts(rows: &[Problem]) -> String {
    let errors = rows.iter().filter(|row| row.severity == "error").count();
    let warnings = rows.len() - errors;
    format!(
        "{errors} error{}   {warnings} warning{}",
        if errors == 1 { "" } else { "s" },
        if warnings == 1 { "" } else { "s" }
    )
}

pub(super) struct Problems {
    kit: Rc<Kit>,
    rows: Vec<Problem>,
    summary: String,
    error: Option<String>,
    scroll: ListState,
}

impl EventEmitter<Action> for Problems {}

impl Problems {
    pub(super) fn new(kit: Rc<Kit>, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            kit,
            rows: vec![],
            summary: String::new(),
            error: None,
            scroll: ListState::new(0, ListAlignment::Top, px(64.)),
        }
    }

    pub(super) fn receive(&mut self, result: Result<Value, String>, cx: &mut Context<Self>) {
        match result.and_then(|value| {
            serde_json::from_value::<Vec<Problem>>(value).map_err(|e| e.to_string())
        }) {
            Ok(rows) if !self.summary.is_empty() && self.rows == rows => return,
            Ok(rows) => {
                self.error = None;
                self.summary = counts(&rows);
                if self.rows != rows {
                    self.scroll.reset(rows.len());
                    self.rows = rows;
                }
            }
            Err(error) => {
                self.summary.clear();
                self.error = Some(error);
            }
        }
        cx.notify();
    }

    fn button(&self, label: &'static str) -> Stateful<Div> {
        let hover = self.kit.c("hover");
        let focus = self.kit.c("accent");
        div()
            .id(label)
            .h(px(26.))
            .flex_none()
            .px_1p5()
            .rounded(px(5.))
            .flex()
            .items_center()
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(move |s| s.bg(hover).text_color(focus))
            .hover(move |s| s.bg(hover))
    }

    fn row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let problem = &self.rows[index];
        let kit = &self.kit;
        let (icon, tone) = if problem.severity == "error" {
            ("circle-x", "danger")
        } else {
            ("triangle-alert", "warning")
        };
        let copy = problem.copy_text();
        div()
            .id(("problem", index))
            .w_full()
            .flex()
            .items_center()
            .px_2()
            .py_1()
            .gap_2()
            .when(index.is_multiple_of(2), |s| s.bg(kit.c("field")))
            .child(frame::icon(kit, icon, 14., tone))
            .child(
                div()
                    .w(px(52.))
                    .flex_none()
                    .truncate()
                    .text_color(kit.c("textDim"))
                    .child(problem.source().to_owned()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .py_1()
                    .child(problem.message.clone()),
            )
            .when_some(problem.line.filter(|line| *line > 0), |row, line| {
                row.child(
                    div()
                        .text_color(kit.c("textDim"))
                        .child(format!("Line {line}")),
                )
            })
            .when_some(problem.file(), |row, path| {
                row.child(self.button("Show file").child("Show file").on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(Action::Reveal(path.clone()))),
                ))
            })
            .child(self.button("Copy").child("Copy").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
            }))
            .into_any_element()
    }
}

impl Render for Problems {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let bar = div()
            .flex()
            .items_center()
            .h(px(36.))
            .flex_none()
            .px_2()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Problems"))
            .child(
                div()
                    .flex_1()
                    .text_color(kit.c("textDim"))
                    .child(self.summary.clone()),
            )
            .child(
                self.button("Refresh")
                    .child("Refresh")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Refresh))),
            )
            .child(
                self.button("Close problems")
                    .child(frame::icon(kit, "x", 15., "text"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Close))),
            );
        let body = div().flex_1().min_h_0().overflow_hidden();
        let body = if let Some(error) = &self.error {
            body.id("problems-error")
                .px_3()
                .list_scroll_y(window, cx)
                .text_color(kit.c("danger"))
                .child(error.clone())
                .into_any_element()
        } else if self.rows.is_empty() {
            body.flex()
                .items_center()
                .justify_center()
                .text_color(kit.c("textDim"))
                .child(if self.summary.is_empty() {
                    "Checking project…"
                } else {
                    "No problems found."
                })
                .into_any_element()
        } else {
            body.child(
                list(
                    self.scroll.clone(),
                    cx.processor(|this, index: usize, _, cx| this.row(index, cx)),
                )
                .size_full(),
            )
            .into_any_element()
        };
        div()
            .h(px(run_log::height(window) as f32))
            .w_full()
            .flex_none()
            .border_t_1()
            .border_color(kit.c("border"))
            .bg(kit.c("panel"))
            .text_size(px(12.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(bar)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{Problem, counts};
    use serde_json::json;

    #[test]
    fn script_and_screen_diagnostics_keep_source_order_line_and_message() {
        let rows: Vec<Problem> = serde_json::from_value(json!([
            {"severity":"error","source":"scripts","path":"assets/scripts/ball.rs","line":12,"message":"Build failed\nUnknown symbol"},
            {"severity":"warning","source":"screens","message":"Missing screen"}
        ])).unwrap();
        assert_eq!(counts(&rows), "1 error   1 warning");
        assert_eq!(counts(&[]), "0 errors   0 warnings");
        assert_eq!(
            rows[0].copy_text(),
            "Script (error) assets/scripts/ball.rs:12\nBuild failed\nUnknown symbol"
        );
        assert_eq!(rows[1].source(), "Screen");
        assert!(rows[1].file().is_none());
    }

    #[test]
    fn file_actions_only_use_project_relative_paths() {
        for path in [
            "",
            "../other",
            "/tmp/other",
            "C:\\other",
            "\\\\server",
            "bad/./file",
            "assets/../outside",
        ] {
            let row: Problem = serde_json::from_value(
                json!({"source":"assets", "severity":"warning", "message":"missing", "path":path}),
            )
            .unwrap();
            assert!(row.file().is_none(), "{path}");
        }
    }
}
