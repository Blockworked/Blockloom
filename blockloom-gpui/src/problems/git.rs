//! Review saved changes, browse local history and resolve a proposed merge.
mod log;
mod remotes;
mod resolution;
use super::*;
use blockstitch_gpui::controls::StitchControl;
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Control, Field};
use remotes::Remote;
use resolution::{Draft, Text};
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

pub(super) enum Request {
    Command(Value),
    Checks,
}

#[derive(Deserialize)]
pub(super) struct Response {
    review: Review,
    history: Vec<Commit>,
    log_ref: Option<String>,
    has_more: bool,
    inspection: Option<log::Inspection>,
    preview: Option<Preview>,
    detail: Option<String>,
    notice: String,
    source_remote: Option<String>,
}

#[derive(Deserialize, Default)]
struct Review {
    object_format: String,
    branch: String,
    head: String,
    stamp: String,
    changes: Vec<Change>,
    branches: Vec<Branch>,
    remotes: Vec<Remote>,
}

#[derive(Deserialize)]
struct Change {
    path: String,
    code: String,
    selectable: bool,
}
#[derive(Deserialize)]
struct Commit {
    id: String,
    parents: Vec<String>,
    subject: String,
    date: String,
    author: String,
}
#[derive(Deserialize)]
struct Branch {
    name: String,
    id: String,
}
#[derive(Deserialize)]
struct Preview {
    name: String,
    target: String,
    fast_forward: bool,
    summary: String,
    conflicts: Vec<Conflict>,
}
#[derive(Deserialize)]
struct Conflict {
    path: String,
    current: bool,
    incoming: bool,
    destinations: Vec<String>,
    originals: Vec<String>,
    text: Option<Text>,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Changes,
    Log,
    Branches,
    Remotes,
}

pub(super) struct Panel {
    kit: Rc<Kit>,
    message: Entity<StitchControl>,
    name: Entity<StitchControl>,
    tab: Tab,
    review: Review,
    log: log::Log,
    checks: usize,
    active_file: Option<String>,
    limit: usize,
    selected: BTreeSet<String>,
    preview: Option<Preview>,
    choices: BTreeMap<String, Value>,
    draft: Option<Draft>,
    result: Entity<StitchControl>,
    remote_name: Entity<StitchControl>,
    url: Entity<StitchControl>,
    source_remote: Option<String>,
    confirm: Option<(String, Value)>,
    detail: Option<String>,
    notice: String,
    error: Option<String>,
    busy: bool,
    leaf_width: f64,
}
impl EventEmitter<Request> for Panel {}

impl Panel {
    pub(super) fn new(kit: Rc<Kit>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |prompt: &str, width: f64| {
            cx.new(|cx| {
                let mut control = StitchControl::new(
                    Control::Field(Field {
                        enabled: true,
                        placeholder_text: prompt.into(),
                        ..Default::default()
                    }),
                    kit.clone(),
                    window,
                    cx,
                );
                control.size = Some((width, 26.));
                control.set_accessible_name(Some(prompt.into()), cx);
                control
            })
        };
        let message = input("Commit message", 216.);
        let name = input("New branch name", 190.);
        let remote_name = input("Remote name", 110.);
        let url = input("Repository URL or path", 232.);
        let search = input("Text, author or hash", 174.);
        cx.subscribe(
            &search,
            |this, _, event: &blockstitch_gpui::controls::ControlEvent, cx| {
                if let blockstitch_gpui::controls::ControlEvent::Edited(query) = event {
                    this.log.filter(query);
                    cx.notify();
                }
            },
        )
        .detach();
        let result = cx.new(|cx| {
            let mut field = StitchControl::new(
                Control::Field(Field {
                    enabled: true,
                    multiline: true,
                    mono: true,
                    ..Default::default()
                }),
                kit.clone(),
                window,
                cx,
            );
            field.set_accessible_name(Some("Resolved hunk".into()), cx);
            field
        });
        cx.subscribe(
            &result,
            |_, _, event: &blockstitch_gpui::controls::ControlEvent, cx| {
                if matches!(event, blockstitch_gpui::controls::ControlEvent::Edited(_)) {
                    cx.notify();
                }
            },
        )
        .detach();
        Self {
            kit,
            remote_name,
            url,
            result,
            source_remote: None,
            confirm: None,
            draft: None,
            message,
            name,
            tab: Tab::Log,
            review: Review::default(),
            log: log::Log::new(search),
            checks: 0,
            active_file: None,
            limit: 50,
            selected: Default::default(),
            preview: None,
            choices: Default::default(),
            detail: None,
            notice: String::new(),
            error: None,
            busy: false,
            leaf_width: 0.,
        }
    }

    pub(super) fn set_width(&mut self, width: f64, cx: &mut Context<Self>) {
        if (self.leaf_width - width).abs() >= 1. {
            self.leaf_width = width;
            cx.notify();
        }
    }

    pub(super) fn view_width(&self, window: &Window) -> f64 {
        if self.leaf_width > 0. {
            self.leaf_width
        } else {
            f64::from(window.viewport_size().width)
        }
    }

    pub(super) fn set_kit(&mut self, kit: Rc<Kit>, window: &mut Window, cx: &mut Context<Self>) {
        let mut rebuild = |old: &Entity<StitchControl>, prompt: &str, width: f64| {
            let text = old.read(cx).text().unwrap_or_default();
            let kit = kit.clone();
            cx.new(|cx| {
                let mut control = StitchControl::new(
                    Control::Field(Field {
                        text,
                        enabled: true,
                        placeholder_text: prompt.into(),
                        ..Default::default()
                    }),
                    kit,
                    window,
                    cx,
                );
                control.size = Some((width, 26.));
                control.set_accessible_name(Some(prompt.into()), cx);
                control
            })
        };
        self.message = rebuild(&self.message, "Commit message", 216.);
        self.name = rebuild(&self.name, "New branch name", 190.);
        self.remote_name = rebuild(&self.remote_name, "Remote name", 110.);
        self.url = rebuild(&self.url, "Repository URL or path", 232.);
        let search = rebuild(&self.log.search, "Text, author or hash", 174.);
        cx.subscribe(
            &search,
            |this, _, event: &blockstitch_gpui::controls::ControlEvent, cx| {
                if let blockstitch_gpui::controls::ControlEvent::Edited(query) = event {
                    this.log.filter(query);
                    cx.notify();
                }
            },
        )
        .detach();
        self.log.search = search;
        let result_text = self.result.read(cx).text().unwrap_or_default();
        let result_kit = kit.clone();
        self.result = cx.new(|cx| {
            let mut field = StitchControl::new(
                Control::Field(Field {
                    text: result_text,
                    enabled: true,
                    multiline: true,
                    mono: true,
                    ..Default::default()
                }),
                result_kit,
                window,
                cx,
            );
            field.set_accessible_name(Some("Resolved hunk".into()), cx);
            field
        });
        cx.subscribe(
            &self.result,
            |_, _, event: &blockstitch_gpui::controls::ControlEvent, cx| {
                if matches!(event, blockstitch_gpui::controls::ControlEvent::Edited(_)) {
                    cx.notify();
                }
            },
        )
        .detach();
        self.kit = kit;
        cx.notify();
    }

    pub(super) fn can_refresh(&self) -> bool {
        !self.busy && self.preview.is_none() && self.confirm.is_none()
    }

    pub(super) fn editing(&self, window: &Window, cx: &App) -> bool {
        self.message.focus_handle(cx).is_focused(window)
            || self.name.focus_handle(cx).is_focused(window)
            || self.remote_name.focus_handle(cx).is_focused(window)
            || self.url.focus_handle(cx).is_focused(window)
            || self.result.focus_handle(cx).is_focused(window)
            || self.log.search.focus_handle(cx).is_focused(window)
    }

    pub(super) fn receive(&mut self, response: Response, checks: usize, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = None;
        if self.review.stamp != response.review.stamp {
            self.selected.clear();
        }
        match response.notice.as_str() {
            "Remote added" => {
                self.url.update(cx, |field, cx| field.set_text("", cx));
                self.remote_name
                    .update(cx, |field, cx| field.set_text("", cx));
            }
            "Committed" => self.message.update(cx, |input, cx| input.set_text("", cx)),
            "Branch created" | "Branch renamed" => {
                self.name.update(cx, |input, cx| input.set_text("", cx))
            }
            _ => {}
        }
        self.review = response.review;
        self.checks = checks;
        self.log.has_more = response.has_more;
        self.log.update(
            response.history,
            response.log_ref,
            response.inspection,
            &self.review,
            cx,
        );
        if response.detail.is_none() {
            self.active_file = None;
        }
        if self.review.head.is_empty() && self.log.empty() && self.tab == Tab::Log {
            self.tab = Tab::Changes;
        }
        self.notice = response.notice;
        if response.detail.is_none() {
            self.confirm = None;
            self.draft = None;
            self.source_remote = response.source_remote;
            self.preview = response.preview;
            self.choices.clear();
        }
        self.detail = response.detail;
        cx.notify();
    }

    pub(super) fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        self.busy = false;
        cx.notify();
    }

    fn request(&mut self, mut args: Value, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        args["stamp"] = json!(self.review.stamp);
        args["limit"] = json!(self.limit);
        if args.get("logRef").is_none() {
            args["logRef"] = json!(self.log.reference);
        }
        cx.emit(Request::Command(args));
        cx.notify();
    }

    fn button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        active: bool,
    ) -> Stateful<Div> {
        let hover = self.kit.c("hover");
        div()
            .id(id.into())
            .h(px(23.))
            .px_1p5()
            .rounded(px(3.))
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .tab_index(0)
            .hover(move |s| s.bg(hover))
            .focus_visible(move |s| s.bg(hover))
            .when(active, |s| {
                s.bg(self.kit.c("selection"))
                    .text_color(self.kit.c("accent"))
            })
            .child(label.into())
    }

    fn bar(&self) -> Div {
        div()
            .w_full()
            .h(px(32.))
            .px_2()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
    }

    fn list(&self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .flex_1()
            .min_h_0()
            .min_w_0()
            .px_2()
            .pb_2()
            .list_scroll_y(window, cx)
    }

    fn muted(&self, text: impl Into<SharedString>) -> Div {
        div()
            .text_color(self.kit.c("textDim"))
            .truncate()
            .child(text.into())
    }

    fn changes(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut list = self.list("changes", window, cx);
        for (i, change) in self.review.changes.iter().enumerate() {
            let path = change.path.clone();
            let selected = self.selected.contains(&path);
            let mut row = div().h(px(23.)).flex().items_center().gap_1();
            if change.selectable {
                let file = path.clone();
                row = row
                    .child(
                        self.button(("select", i), "", selected)
                            .aria_label(format!("Select {path}"))
                            .child(frame::icon(
                                &self.kit,
                                if selected { "check" } else { "square" },
                                14.,
                                if selected { "accent" } else { "textDim" },
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.selected.remove(&file) {
                                    this.selected.insert(file.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .child(self.status_mark(&change.code))
                    .child(
                        self.button(("diff", i), "", self.active_file.as_ref() == Some(&path))
                            .child(self.file_label(&path))
                            .min_w_0()
                            .flex_shrink(1.)
                            .truncate()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.preview_file(&path, cx)),
                            ),
                    );
            } else {
                row = row.child(self.muted(format!("{path}   -   Review separately in Git")));
            }
            list = list.child(row);
        }
        let count = self.review.changes.iter().filter(|c| c.selectable).count();
        let all = count > 0 && self.selected.len() == count;
        if self.review.changes.is_empty() {
            list = list.child(self.muted("No saved changes").mt_2());
        }
        let bar = self
            .bar()
            .child(
                self.button(
                    "all",
                    if all { "Clear selection" } else { "Select all" },
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected.clear();
                    if !all {
                        this.selected.extend(
                            this.review
                                .changes
                                .iter()
                                .filter(|f| f.selectable)
                                .map(|f| f.path.clone()),
                        );
                    }
                    cx.notify();
                })),
            )
            .child(self.message.clone())
            .child(
                self.button("commit", format!("Commit ({})", self.selected.len()), true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let message = this.message.read(cx).text().unwrap_or_default();
                        if message.trim().is_empty() || this.selected.is_empty() {
                            return this.fail(
                                "Incomplete commit: select changes and enter a message".into(),
                                cx,
                            );
                        }
                        this.request(
                            json!({"action":"commit","files":this.selected,"message":message}),
                            cx,
                        );
                    })),
            );
        div().flex().flex_col().size_full().child(bar).child(list)
    }

    fn preview_file(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.active_file = Some(path.to_owned());
        self.detail = None;
        self.request(json!({"action":"diff","file":path}), cx);
    }

    fn branches(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut bar = self.bar().child(self.name.clone());
        for (action, label) in [
            ("create", "Create and switch"),
            ("rename", "Rename current"),
        ] {
            bar = bar.child(
                self.button(action, label, action == "create")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let name = this.name.read(cx).text().unwrap_or_default();
                        this.request(json!({"action":action,"name":name}), cx);
                    })),
            );
        }
        let mut list = self.list("branches", window, cx);
        if self.review.head.is_empty() {
            list = list.child(self.muted("Make the first commit to start branching."));
        }
        for (i, branch) in self.review.branches.iter().enumerate() {
            let mut row = div()
                .flex()
                .items_center()
                .gap_2()
                .h(px(24.))
                .px_2()
                .child(div().flex_1().truncate().child(branch.name.clone()))
                .child(self.muted(branch.id[..8].to_owned()));
            if branch.name == self.review.branch {
                row = row.child(self.muted("Current branch"));
            } else {
                let question = format!(
                    "Delete local branch {} at {}? Only merged branches can be deleted.",
                    branch.name,
                    &branch.id[..8]
                );
                let delete = json!({"action":"delete","name":branch.name,"target":branch.id,"confirm":branch.name});
                row = row.child(self.ask(("delete", i), "Delete…", question, delete, cx));
                for (action, label) in [("switch", "Switch"), ("preview", "Merge…")] {
                    let args = json!({"action":action,"name":branch.name,"target":branch.id});
                    row = row.child(self.button((action, i), label, false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.request(args.clone(), cx);
                        },
                    )));
                }
            }
            list = list.child(row);
        }
        div().size_full().flex().flex_col().child(bar).child(list)
    }

    fn merge(&self, preview: &Preview, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ready = preview.conflicts.iter().all(|file| {
            self.choices.get(&file.path).is_some_and(|v| {
                v["destination"].is_string() && (v["side"].is_string() || v["edits"].is_array())
            })
        });
        let finish = if preview.fast_forward {
            "Fast-forward"
        } else {
            "Finish merge"
        };
        let source = self
            .source_remote
            .as_ref()
            .map(|r| format!("{r}/{}", preview.name))
            .unwrap_or_else(|| preview.name.clone());
        let title = format!("Merge {} into {}", source, self.review.branch);
        let bar = self
            .bar()
            .child(div().flex_1().truncate().child(title))
            .child(self.button("cancel", "Cancel", false).on_click(cx.listener(
                |this, _, _, cx| {
                    this.preview = None;
                    this.detail = None;
                    this.choices.clear();
                    this.error = None;
                    cx.notify();
                },
            )))
            .child(
                self.button("finish", finish, ready)
                    .when(!ready, |s| s.opacity(0.5))
                    .when(ready, |s| {
                        s.on_click(cx.listener(|this, _, _, cx| {
                            if let Some(plan) = &this.preview {
                                let request = json!({
                                    "action":"merge",
                                    "name":plan.name,
                                    "remote":this.source_remote,
                                    "target":plan.target,
                                    "choices":this.choices
                                });
                                this.request(request, cx);
                            }
                        }))
                    }),
            );
        let mut list = self.list("conflicts", window, cx);
        if preview.conflicts.is_empty() {
            list =
                list.child(self.muted(
                    "No file conflicts. Blockloom will check the result before applying it.",
                ));
        } else {
            list =
                list.child(self.muted("Choose a version or edit hunks. Click a path to compare."));
        }
        for (i, file) in preview.conflicts.iter().enumerate() {
            list = list.child(self.conflict_row(i, file, preview, cx));
        }
        if self.view_width(window) < 800. {
            list = list.child(
                div()
                    .mt_2()
                    .whitespace_normal()
                    .child(preview.summary.clone()),
            );
        }
        div().size_full().flex().flex_col().child(bar).child(list)
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((question, args)) = &self.confirm {
            return self.confirmation(question, args, cx);
        }
        if let Some(draft) = &self.draft {
            return self.edit_hunk(draft, window, cx);
        }
        let width = self.view_width(window) as f32;
        let narrow = width < 800.;
        let mut tabs = self
            .bar()
            .border_b_1()
            .border_color(self.kit.c("borderSoft"));
        if self.preview.is_none() {
            for (tab, label) in [
                (Tab::Log, "Log"),
                (Tab::Changes, "Changes"),
                (Tab::Branches, "Branches"),
                (Tab::Remotes, "Remotes"),
            ] {
                let active = self.tab == tab;
                let title = if tab == Tab::Changes && !self.review.changes.is_empty() {
                    format!("Changes  {}", self.review.changes.len())
                } else {
                    label.to_owned()
                };
                tabs = tabs.child(
                    self.button(label, title, false)
                        .h_full()
                        .rounded_none()
                        .px_2()
                        .border_b_2()
                        .border_color(if active {
                            self.kit.c("accent")
                        } else {
                            transparent_black().into()
                        })
                        .text_color(self.kit.c(if active { "text" } else { "textDim" }))
                        .when(active, |s| s.font_weight(FontWeight::SEMIBOLD))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.busy {
                                return;
                            }
                            this.tab = tab;
                            this.active_file = None;
                            this.detail = None;
                            this.error = None;
                            this.notice.clear();
                            if tab == Tab::Changes
                                && this.view_width(window) >= 800.
                                && let Some(change) =
                                    this.review.changes.iter().find(|f| f.selectable)
                            {
                                this.preview_file(&change.path.clone(), cx);
                            }
                            cx.notify();
                        })),
                );
            }
        }
        tabs = tabs
            .child(
                div()
                    .px_2()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(frame::icon(&self.kit, "git-branch", 14., "textDim"))
                    .child(div().truncate().child(self.review.branch.clone()))
                    .when(width > 700., |s| {
                        s.child(
                            self.muted(match self.review.object_format.as_str() {
                                "sha256" => "SHA-256",
                                "sha1" => "SHA-1",
                                _ => "",
                            })
                            .ml_1(),
                        )
                    }),
            )
            .child(
                self.muted(
                    if self.busy {
                        "Working…"
                    } else {
                        &self.notice
                    }
                    .to_owned(),
                ),
            )
            .when(self.detail.is_some(), |s| {
                s.child(
                    self.button("close-diff", "Close preview", false)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.detail = None;
                            this.active_file = None;
                            cx.notify();
                        })),
                )
            })
            .when(self.preview.is_none(), |s| {
                s.child(
                    self.button(
                        "checks",
                        if self.checks > 0 {
                            format!("Checks ({})", self.checks)
                        } else {
                            "Checks".to_owned()
                        },
                        false,
                    )
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Request::Checks))),
                )
                .child(
                    self.button("refresh", "", false)
                        .aria_label("Refresh")
                        .child(frame::icon(&self.kit, "refresh-cw", 14., "text"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request(json!({"action":"status"}), cx)
                        })),
                )
            });
        let content = if self.preview.is_none() && self.tab == Tab::Log {
            self.log_view(width, window, cx)
        } else {
            let left = if let Some(plan) = &self.preview {
                self.merge(plan, window, cx)
            } else {
                match self.tab {
                    Tab::Changes => self.changes(window, cx),
                    Tab::Branches => self.branches(window, cx),
                    Tab::Remotes => self.remotes(window, cx),
                    Tab::Log => unreachable!(),
                }
            };
            let management =
                self.preview.is_none() && matches!(self.tab, Tab::Branches | Tab::Remotes);
            let tools_width = (width * 0.47).clamp(480., 650.);
            let mut content = div().flex().flex_1().min_h_0();
            if !narrow || self.detail.is_none() {
                content = content.child(
                    div()
                        .min_w_0()
                        .h_full()
                        .when(self.preview.is_some(), |s| s.flex_1().min_w(px(460.)))
                        .when(self.preview.is_none(), |s| {
                            s.w_full().when(!narrow, |s| {
                                s.max_w(px(if management { tools_width } else { 406. }))
                            })
                        })
                        .child(left),
                );
            }
            if !narrow || self.detail.is_some() {
                let text = self
                    .detail
                    .as_deref()
                    .or_else(|| self.preview.as_ref().map(|p| p.summary.as_str()));
                if let Some(text) = text {
                    content = content.child(self.patch_view(text, window, cx));
                } else if management || self.review.changes.is_empty() {
                    let left = if management { tools_width } else { 406. };
                    content = content.child(self.commit_list(width - left, window, cx));
                } else {
                    content = content.child(self.muted("Select a file to review changes").p_2());
                }
            }
            content
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(tabs)
            .when_some(self.error.as_ref(), |s, error| {
                s.child(
                    div()
                        .id("git-error")
                        .max_h(px(64.))
                        .list_scroll_y(window, cx)
                        .px_3()
                        .py_1()
                        .whitespace_normal()
                        .text_color(self.kit.c("danger"))
                        .child(error.clone()),
                )
            })
            .child(content)
    }
}
