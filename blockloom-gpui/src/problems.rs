//! Project diagnostics in backend order, with project-relative file actions.
mod git;
use crate::frame;
use blockstitch_gpui::controls::Kit;
use blockstitch_gpui::list_scroll::ListScroll;
use gpui::{prelude::*, *};
use serde_json::Value;
use std::rc::Rc;

pub(super) enum Action {
    Refresh,
    Initialize(Option<&'static str>),
    Git(Value),
    Reveal(String),
    /// An actor and the block on its canvas to show.
    Block(String, String),
}

#[derive(serde::Deserialize, PartialEq)]
struct Problem {
    severity: String,
    source: String,
    message: String,
    path: Option<String>,
    line: Option<u32>,
    #[serde(default)]
    block: Option<BlockAt>,
}

#[derive(serde::Deserialize, PartialEq)]
struct BlockAt {
    actor: String,
    id: String,
}

impl Problem {
    fn source(&self) -> &str {
        match self.source.as_str() {
            "project" => "Project",
            "plugins" => "Plugins",
            "corridors" => "Corridors",
            "worldgen" => "World generation",
            "machines" => "Machines",
            "planets" => "Planets",
            "star system" => "Star system",
            "captures" => "Captures",
            "creatures" => "Creatures",
            "scripts" => "Script",
            "blocks" => "Block",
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
    pub(super) git: bool,
    repository: String,
    controls: Option<Entity<git::Panel>>,
    checks: bool,
    confirming: bool,
    object_format: Option<&'static str>,
    kit: Rc<Kit>,
    rows: Vec<Problem>,
    summary: String,
    error: Option<String>,
    scroll: ListState,
}

impl EventEmitter<Action> for Problems {}

impl Problems {
    pub(super) fn new(
        kit: Rc<Kit>,
        git: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let controls = git.then(|| {
            let panel = cx.new(|cx| git::Panel::new(kit.clone(), window, cx));
            cx.observe(&panel, |_, _, cx| cx.notify()).detach();
            cx.subscribe(
                &panel,
                |this, _, request: &git::Request, cx| match request {
                    git::Request::Command(args) => cx.emit(Action::Git(args.clone())),
                    git::Request::Checks => {
                        this.checks = true;
                        cx.notify();
                    }
                },
            )
            .detach();
            panel
        });
        Self {
            controls,
            checks: false,
            kit,
            git,
            repository: String::new(),
            confirming: false,
            object_format: None,
            rows: vec![],
            summary: String::new(),
            error: None,
            scroll: ListState::new(0, ListAlignment::Top, px(64.)),
        }
    }

    pub(super) fn editing(&self, window: &Window, cx: &App) -> bool {
        self.controls
            .as_ref()
            .is_some_and(|view| view.read(cx).editing(window, cx))
    }

    pub(crate) fn set_width(&mut self, width: f64, cx: &mut Context<Self>) {
        if let Some(controls) = &self.controls {
            controls.update(cx, |panel, cx| panel.set_width(width, cx));
        }
    }

    pub(crate) fn set_kit(&mut self, kit: Rc<Kit>, window: &mut Window, cx: &mut Context<Self>) {
        self.kit = kit.clone();
        if let Some(controls) = &self.controls {
            controls.update(cx, |panel, cx| panel.set_kit(kit, window, cx));
        }
        cx.notify();
    }

    pub(super) fn receive_checks(&mut self, result: Result<Value, String>, cx: &mut Context<Self>) {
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

    pub(super) fn receive_git(&mut self, result: Result<Value, String>, cx: &mut Context<Self>) {
        if let Some(controls) = &self.controls
            && self.repository == "project"
            && let Err(error) = &result
        {
            controls.update(cx, |panel, cx| panel.fail(error.clone(), cx));
            self.checks = false;
            cx.notify();
            return;
        }
        if let Some(controls) = &self.controls
            && let Ok(value) = &result
            && value["git"]["review"].is_null()
            && !value["git"]["inspection"].is_null()
        {
            controls.update(cx, |panel, cx| {
                panel.receive_inspection(value["git"]["inspection"].clone(), cx)
            });
            return;
        }
        match result.and_then(|mut value| {
            if let Some(controls) = &self.controls
                && !value["git"].is_null()
            {
                let data =
                    serde_json::from_value(value["git"].take()).map_err(|e| e.to_string())?;
                let issues = value["issues"].as_array().map_or(0, Vec::len);
                controls.update(cx, |panel, cx| panel.receive(data, issues, cx));
            }
            let repo = value["repository"].as_str().unwrap_or_default().to_string();
            let issues = value["issues"].take();
            serde_json::from_value::<Vec<Problem>>(issues)
                .map(|rows| (repo, rows))
                .map_err(|e| e.to_string())
        }) {
            Ok((repo, rows))
                if !self.summary.is_empty() && self.rows == rows && self.repository == repo =>
            {
                return;
            }
            Ok((repo, rows)) => {
                self.repository = repo;
                self.error = None;
                let status = match self.repository.as_str() {
                    "project" => "Git in project folder",
                    "parent" => "Git in parent folder",
                    _ => "No Git repository",
                };
                self.summary = format!("{status}   -   {}", counts(&rows));
                if self.rows != rows {
                    self.scroll.reset(rows.len());
                    self.rows = rows;
                }
            }
            Err(error) => {
                self.repository.clear();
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

    fn format_picker(&self, cx: &mut Context<Self>) -> Div {
        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .child("Git object format");
        for (value, label) in [
            (None, "Git default"),
            (Some("sha1"), "SHA-1"),
            (Some("sha256"), "SHA-256"),
        ] {
            let selected = self.object_format == value;
            row = row.child(
                self.button(label)
                    .aria_label(label)
                    .gap_1()
                    .when(selected, |b| b.bg(self.kit.c("selection")))
                    .child(div().size(px(14.)).when(selected, |icon| {
                        icon.child(frame::icon(&self.kit, "check", 14., "accent"))
                    }))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.object_format = value;
                        cx.notify();
                    })),
            );
        }
        row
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
            .when_some(problem.block.as_ref(), |row, at| {
                let (actor, block) = (at.actor.clone(), at.id.clone());
                row.child(
                    self.button("Show block")
                        .child("Show block")
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(Action::Block(actor.clone(), block.clone()));
                        })),
                )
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
        let show_git = !self.checks && self.repository == "project" && self.git;
        let bar =
            div()
                .flex()
                .items_center()
                .h(px(36.))
                .flex_none()
                .px_2()
                .gap_2()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(if self.git {
                    "Version control"
                } else {
                    "Problems"
                }))
                .child(
                    div()
                        .flex_1()
                        .text_color(kit.c("textDim"))
                        .truncate()
                        .child(self.summary.clone()),
                )
                .when(
                    self.git && self.repository == "none" && !self.confirming,
                    |bar| {
                        bar.child(self.button("Set up Git").child("Set up Git…").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.confirming = true;
                                cx.notify();
                            }),
                        ))
                    },
                )
                .when(self.git && self.repository == "project", |bar| {
                    bar.child(
                        self.button("Checks")
                            .child(if self.checks { "Back to Git" } else { "Checks" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.checks = !this.checks;
                                cx.notify();
                            })),
                    )
                })
                .when(
                    self.controls
                        .as_ref()
                        .is_none_or(|view| view.read(cx).can_refresh()),
                    |bar| {
                        bar.child(
                            self.button("Refresh")
                                .child("Refresh")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirming = false;
                                    cx.emit(Action::Refresh);
                                    cx.notify();
                                })),
                        )
                    },
                );
        let body = div().flex_1().min_h_0().overflow_hidden();
        let body = if self.confirming {
            body.flex().flex_col().justify_center().items_center().gap_2().px_3()
                .child("Create a local Git repository on main?")
                .child(self.format_picker(cx))
                .child(div().whitespace_normal().text_color(kit.c("textDim")).child(
                    "Use the same format as your remote. This choice is fixed after setup."
                ))
                .child(div().whitespace_normal().text_color(kit.c("textDim")).child(
                    "Blockloom will add .gitignore and .gitattributes. Nothing will be staged, committed or uploaded."
                ))
                .child(div().flex().gap_2()
                    .child(self.button("Cancel").child("Cancel").on_click(cx.listener(|this, _, _, cx| {
                        this.confirming = false;
                        cx.notify();
                    })))
                    .child(self.button("Create repository").bg(kit.c("panelRaised")).child("Create repository")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirming = false;
                            this.repository.clear();
                            this.summary = "Setting up Git…".into();
                            cx.emit(Action::Initialize(this.object_format));
                            cx.notify();
                        }))))
                .into_any_element()
        } else if !self.checks
            && self.repository == "project"
            && let Some(controls) = &self.controls
        {
            body.child(controls.clone()).into_any_element()
        } else if let Some(error) = &self.error {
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
                } else if self.git {
                    "No problems found in saved files."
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
            .size_full()
            .bg(kit.c("panel"))
            .text_size(px(12.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(!show_git, |s| s.child(bar))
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
