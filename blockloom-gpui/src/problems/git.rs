//! Review saved changes, browse local history and resolve a proposed merge.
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

pub(super) struct Request(pub Value);

#[derive(Deserialize)]
pub(super) struct Response {
    review: Review,
    history: Vec<Commit>,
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
    History,
    Branches,
    Remotes,
}

pub(super) struct Panel {
    kit: Rc<Kit>,
    message: Entity<StitchControl>,
    name: Entity<StitchControl>,
    tab: Tab,
    review: Review,
    history: Vec<Commit>,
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
                control.size = Some((width, 30.));
                control.set_accessible_name(Some(prompt.into()), cx);
                control
            })
        };
        let message = input("Commit message", 260.);
        let name = input("New branch name", 190.);
        let remote_name = input("Remote name", 110.);
        let url = input("Repository URL or path", 232.);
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
            tab: Tab::Changes,
            review: Review::default(),
            history: vec![],
            limit: 50,
            selected: Default::default(),
            preview: None,
            choices: Default::default(),
            detail: None,
            notice: String::new(),
            error: None,
            busy: false,
        }
    }

    pub(super) fn can_refresh(&self) -> bool {
        !self.busy && self.preview.is_none() && self.confirm.is_none()
    }

    pub(super) fn editing(&self, window: &Window, cx: &App) -> bool {
        self.message.focus_handle(cx).is_focused(window)
            || self.name.focus_handle(cx).is_focused(window)
    }

    pub(super) fn receive(&mut self, response: Response, cx: &mut Context<Self>) {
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
        self.history = response.history;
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
        cx.emit(Request(args));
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
            .h(px(26.))
            .px_2()
            .rounded(px(5.))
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
            .h(px(38.))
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
            let label = match change.code.trim() {
                "??" | "A" => "Added",
                "M" => "Modified",
                "D" => "Deleted",
                s => s,
            };
            let mut row = div().h(px(28.)).flex().items_center().gap_1();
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
                    .child(self.muted(label.to_owned()).w(px(65.)).flex_none())
                    .child(
                        self.button(("diff", i), path.clone(), false)
                            .min_w_0()
                            .flex_shrink(1.)
                            .truncate()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.request(json!({"action":"diff","file":path}), cx)
                            })),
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

    fn history(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut list = self.list("history", window, cx);
        if self.history.is_empty() {
            list = list.child(self.muted("No commits yet").mt_2());
        }
        for (i, commit) in self.history.iter().enumerate() {
            let id = commit.id.clone();
            list = list.child(
                self.button(("commit", i), id[..8].to_owned(), false)
                    .w_full()
                    .gap_2()
                    .child(div().flex_1().truncate().child(commit.subject.clone()))
                    .child(
                        self.muted(format!("{}   {}", commit.author, commit.date))
                            .max_w(px(185.)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.request(json!({"action":"show","id":id}), cx)
                    })),
            );
        }
        if self.history.len() == self.limit && self.limit < 5000 {
            list = list.child(self.button("older", "Load older commits", false).on_click(
                cx.listener(|this, _, _, cx| {
                    this.limit = (this.limit + 50).min(5000);
                    this.request(json!({"action":"status"}), cx);
                }),
            ));
        }
        div().flex().flex_col().size_full().child(list)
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
                .h(px(30.))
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
        if f64::from(window.viewport_size().width) < 800. {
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
        let mut tabs = self.bar();
        if self.preview.is_none() {
            for (tab, label) in [
                (Tab::Changes, "Changes"),
                (Tab::History, "History"),
                (Tab::Branches, "Branches"),
                (Tab::Remotes, "Remotes"),
            ] {
                tabs = tabs.child(self.button(label, label, self.tab == tab).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.tab = tab;
                        this.detail = None;
                        this.error = None;
                        this.notice.clear();
                        cx.notify();
                    }),
                ));
            }
        }
        tabs = tabs
            .child(
                div()
                    .px_2()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.review.branch.clone()),
                    )
                    .child(self.muted(match self.review.object_format.as_str() {
                        "sha256" => "SHA-256",
                        "sha1" => "SHA-1",
                        _ => "",
                    })),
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
            );
        let left = if let Some(plan) = &self.preview {
            self.merge(plan, window, cx)
        } else {
            match self.tab {
                Tab::Changes => self.changes(window, cx),
                Tab::History => self.history(window, cx),
                Tab::Branches => self.branches(window, cx),
                Tab::Remotes => self.remotes(window, cx),
            }
        };
        let detail = self
            .detail
            .as_deref()
            .or_else(|| self.preview.as_ref().map(|p| p.summary.as_str()));
        let hint = match self.tab {
            Tab::Changes => {
                "Select files to commit. Click a path to review its saved changes. Refresh after editing."
            }
            Tab::History => "Select a commit to see its author, message and changes.",
            Tab::Remotes => {
                "Use a remote with the same Git object format. Fetch updates remote branches. Pull previews changes to the current branch. Push sends commits after confirmation using Git’s configured credentials."
            }
            Tab::Branches => {
                "Switch and merge require a clean project. Both reload the game and clear undo history."
            }
        };
        let narrow = f64::from(window.viewport_size().width) < 800.;
        let mut content = div().flex().flex_1().min_h_0();
        if !narrow || self.detail.is_none() {
            content = content.child(div().min_w(px(465.)).flex_1().h_full().child(left));
        }
        if !narrow || self.detail.is_some() {
            if self.detail.is_some() {
                tabs = tabs.child(self.button("close-diff", "Close preview", false).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.detail = None;
                        cx.notify();
                    }),
                ));
            }
            let mut right = self
                .list("git-detail", window, cx)
                .h_full()
                .border_l_1()
                .border_color(self.kit.c("border"))
                .pt_2();
            if let Some(text) = detail {
                for line in text.lines().take(600) {
                    let color = match line.as_bytes().first() {
                        Some(b'+') => "accent",
                        Some(b'-') => "danger",
                        Some(b'@') => "textDim",
                        _ => "text",
                    };
                    right = right.child(
                        div()
                            .min_h(px(16.))
                            .text_color(self.kit.c(color))
                            .whitespace_normal()
                            .child(line.to_owned()),
                    );
                }
                if text.lines().count() > 600 {
                    right = right.child(self.muted("Preview truncated"));
                }
                if text.is_empty() {
                    right = right.child(self.muted("Empty file"));
                }
            } else {
                right = right.child(
                    div()
                        .whitespace_normal()
                        .text_color(self.kit.c("textDim"))
                        .child(hint),
                );
            }
            content = content.child(right);
        }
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
