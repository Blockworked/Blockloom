//! Browse commits without checking out the selected branch.
mod graph;
use super::*;
use blockstitch_gpui::list_scroll::vertical_list;

#[derive(Deserialize)]
struct File {
    code: String,
    path: String,
}

#[derive(Deserialize)]
pub(super) struct Inspection {
    id: String,
    message: String,
    files: Vec<File>,
    patch: Option<String>,
    path: Option<String>,
}

pub(super) struct Log {
    pub has_more: bool,
    pub search: Entity<StitchControl>,
    pub reference: Option<String>,
    commits: Vec<Commit>,
    inspection: Option<Inspection>,
    graph: Vec<graph::Row>,
    graph_width: f32,
    labels: BTreeMap<String, Vec<String>>,
    visible: Vec<usize>,
    scroll: UniformListScrollHandle,
    files: UniformListScrollHandle,
    menu: Option<(Point<Pixels>, String, Option<String>, String)>,
}

impl Log {
    pub fn new(search: Entity<StitchControl>) -> Self {
        Self {
            has_more: false,
            search,
            reference: None,
            commits: vec![],
            inspection: None,
            graph: vec![],
            graph_width: 0.,
            labels: Default::default(),
            visible: vec![],
            scroll: Default::default(),
            files: Default::default(),
            menu: None,
        }
    }

    pub fn empty(&self) -> bool {
        self.commits.is_empty()
    }

    pub fn update(
        &mut self,
        commits: Vec<Commit>,
        reference: Option<String>,
        inspection: Option<Inspection>,
        review: &Review,
        cx: &App,
    ) {
        self.select(inspection);
        if self.reference != reference {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.reference = reference;

        self.labels.clear();
        for branch in &review.branches {
            self.labels
                .entry(branch.id.clone())
                .or_default()
                .push(branch.name.clone());
        }
        for remote in &review.remotes {
            for branch in &remote.branches {
                self.labels
                    .entry(branch.id.clone())
                    .or_default()
                    .push(format!("{}/{}", remote.name, branch.name));
            }
        }
        (self.graph, self.graph_width) = graph::layout(&commits);
        self.commits = commits;
        self.visible = self.matches(&self.search.read(cx).text().unwrap_or_default());
        self.menu = None;
    }

    fn select(&mut self, inspection: Option<Inspection>) {
        if self.inspection.as_ref().map(|i| &i.id) != inspection.as_ref().map(|i| &i.id) {
            self.files.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.inspection = inspection;
    }

    fn matches(&self, query: &str) -> Vec<usize> {
        let q = query.trim().to_lowercase();
        self.commits
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                q.is_empty()
                    || c.id.starts_with(&q)
                    || c.subject.to_lowercase().contains(&q)
                    || c.author.to_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn filter(&mut self, query: &str) {
        self.visible = self.matches(query);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        if let Some(i) = &mut self.inspection {
            i.patch = None;
            i.path = None;
        }
    }
}

impl Panel {
    pub(in crate::problems) fn receive_inspection(&mut self, value: Value, cx: &mut Context<Self>) {
        self.busy = false;
        match serde_json::from_value(value) {
            Ok(info) => self.log.select(Some(info)),
            Err(_) => return self.fail("Cannot read commit: refresh the Git log".into(), cx),
        }
        cx.notify();
    }

    pub(super) fn status_mark(&self, code: &str) -> Div {
        let (letter, tone) = match code.trim() {
            "A" | "??" => ("A", "running"),
            "D" => ("D", "danger"),
            "M" => ("M", "accentHover"),
            other => (other, "warning"),
        };
        div()
            .flex_none()
            .w(px(16.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.kit.c(tone))
            .child(letter.to_owned())
    }

    pub(super) fn file_label(&self, path: &str) -> Div {
        let (parent, file) = path.rsplit_once('/').unwrap_or(("", path));
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .truncate()
                    .flex_shrink(0.)
                    .max_w(relative(0.78))
                    .child(file.to_owned()),
            )
            .child(self.muted(parent.to_owned()).min_w_0())
    }

    pub(super) fn patch_view(
        &self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut view = self
            .list("git-detail", window, cx)
            .h_full()
            .font_family(blockstitch_gpui::label::mono_family())
            .px_0()
            .pt_1()
            .border_l_1()
            .border_color(self.kit.c("borderSoft"))
            .bg(self.kit.c("window"));
        for line in text.lines().take(600) {
            let (fg, bg) = match line.as_bytes().first() {
                Some(b'+') => ("text", "successBackground"),
                Some(b'-') => ("text", "dangerBackground"),
                Some(b'@') => ("accentHover", "field"),
                _ => ("textDim", "window"),
            };
            view = view.child(
                div()
                    .min_h(px(17.))
                    .px_2()
                    .text_color(self.kit.c(fg))
                    .bg(self.kit.c(bg))
                    .whitespace_normal()
                    .child(line.to_owned()),
            );
        }
        if text.lines().nth(600).is_some() {
            view = view.child(self.muted("Preview truncated").px_2());
        }
        if text.is_empty() {
            view = view.child(self.muted("Empty file").px_2());
        }
        view
    }

    fn log_branch(
        &self,
        branch: &Branch,
        remote: Option<&str>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let name = branch.name.clone();
        let reference = match remote {
            Some(remote) => format!("refs/remotes/{remote}/{name}"),
            None => format!("refs/heads/{name}"),
        };
        let head = remote.is_none() && name == self.review.branch;
        let target = branch.id.clone();
        let origin = remote.map(str::to_owned);
        let selected = self.log.reference.as_ref() == Some(&reference);
        self.button(SharedString::from(reference.clone()), "", selected)
            .aria_label(name.clone())
            .w_full()
            .h(px(22.))
            .gap_1()
            .child(frame::icon(
                &self.kit,
                "git-branch",
                13.,
                if head { "warning" } else { "textDim" },
            ))
            .child(div().flex_1().truncate().child(name.clone()))
            .when(head, |s| s.child(self.muted("HEAD").text_size(px(10.))))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.request(json!({"action":"status","logRef":reference}), cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.log.menu =
                        Some((e.position, name.clone(), origin.clone(), target.clone()));
                    cx.notify();
                }),
            )
    }

    fn branch_menu(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (at, name, remote, target) = self.log.menu.as_ref()?;
        let current = remote.is_none() && name == &self.review.branch;
        let mut menu = div()
            .id("git-branch-menu")
            .occlude()
            .w(px(200.))
            .p_1()
            .rounded(px(5.))
            .bg(self.kit.c("menu"))
            .border_1()
            .border_color(self.kit.c("border"))
            .shadow_md()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.log.menu = None;
                cx.notify();
            }))
            .child(self.muted(name.clone()).px_2().py_1());
        let mut actions = vec![];
        if current {
            actions.push(("manage", "Create or rename branch…"));
        } else {
            if remote.is_none() {
                actions.push(("switch", "Switch to branch"));
            } else if !self.review.branches.iter().any(|b| &b.name == name) {
                actions.push(("track", "Track and switch"));
            }
            actions.push(("preview", "Merge into current branch…"));
            if remote.is_none() {
                actions.push(("delete", "Delete branch…"));
            }
        }
        for (action, label) in actions {
            let args =
                json!({"action":action,"name":name,"target":target,"remote":remote,"confirm":name});
            menu = menu.child(
                self.button(label, label, false)
                    .w_full()
                    .on_click(cx.listener(move |this, _, window, cx| {
                    this.log.menu = None;
                    match action {
                        "manage" => {
                            this.tab = Tab::Branches;
                            this.name.focus_handle(cx).focus(window, cx);
                        }
                        "delete" => {
                            this.confirm = Some((
                                format!(
                                    "Delete local branch {}? Only merged branches can be deleted.",
                                    args["name"]
                                ),
                                args.clone(),
                            ))
                        }
                        _ => this.request(args.clone(), cx),
                    }
                    cx.notify();
                })),
            );
        }
        Some(deferred(anchored().position(*at).snap_to_window().child(menu)).into_any_element())
    }

    fn branch_list(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut list = self
            .list("log-branches", window, cx)
            .px_1()
            .pt_1()
            .child(
                self.button("all-branches", "All branches", self.log.reference.is_none())
                    .w_full()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.request(json!({"action":"status","logRef":null}), cx)
                    })),
            )
            .child(
                self.muted("Local")
                    .px_1p5()
                    .py_1()
                    .font_weight(FontWeight::SEMIBOLD),
            );
        for branch in &self.review.branches {
            list = list.child(self.log_branch(branch, None, cx));
        }
        for remote in &self.review.remotes {
            list = list.child(
                self.muted(remote.name.clone())
                    .px_1p5()
                    .py_1()
                    .font_weight(FontWeight::SEMIBOLD),
            );
            for branch in &remote.branches {
                list = list.child(self.log_branch(branch, Some(&remote.name), cx));
            }
        }
        div()
            .flex()
            .flex_col()
            .h_full()
            .flex_none()
            .w(px(width))
            .child(list)
    }

    fn log_row(&self, index: usize, width: f32, cx: &Context<Self>) -> Stateful<Div> {
        let i = self.log.visible[index];
        let commit = &self.log.commits[i];
        let id = commit.id.clone();
        let active = self.log.inspection.as_ref().is_some_and(|s| s.id == id);
        let hover = self.kit.c("hover");
        let mut row = div()
            .id(("git-commit", i))
            .w_full()
            .h(px(22.))
            .flex()
            .items_center()
            .px_1()
            .gap_1()
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(move |s| s.bg(hover))
            .when(active, |s| s.bg(self.kit.c("selection")))
            .when(!active, |s| s.hover(move |s| s.bg(hover)));
        if self.log.visible.len() == self.log.commits.len() {
            row = row.child(self.log.graph[i].draw(
                &self.kit,
                self.log.graph_width,
                commit.parents.len() > 1,
            ));
        }
        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(commit.subject.clone()),
        );
        if let Some(labels) = self.log.labels.get(&id)
            && width > 335.
        {
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .mr_2()
                    .max_w(px((width * 0.22).min(210.)))
                    .child(frame::icon(&self.kit, "git-branch", 12., "running"))
                    .child(self.muted(labels.join(", ")).min_w_0()),
            );
        }
        if width > 530. {
            row = row.child(
                self.muted(commit.author.clone())
                    .w(px((width * 0.18).min(155.)))
                    .flex_none(),
            );
        }
        if width > 430. {
            row = row.child(
                self.muted(commit.date.chars().take(16).collect::<String>())
                    .w(px(110.))
                    .flex_none(),
            );
        }
        if width > 670. || width <= 430. {
            row = row.child(self.muted(id[..8].to_owned()).w(px(61.)).flex_none());
        }
        row.on_click(cx.listener(move |this, _, _, cx| {
            this.tab = Tab::Log;
            this.request(json!({"action":"inspect","id":id}), cx);
        }))
    }

    pub(super) fn commit_list(
        &self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = self.log.visible.len();
        let mut bar = self
            .bar()
            .px_1()
            .gap_2()
            .child(self.log.search.clone())
            .child(
                self.muted(format!(
                    "{count} {}",
                    if count == 1 { "commit" } else { "commits" }
                ))
                .flex_1(),
            );
        if self.log.has_more && self.limit < 5000 {
            bar = bar.child(
                self.button("older", "Load older", false)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.limit = (this.limit + 50).min(5000);
                        this.request(json!({"action":"status"}), cx);
                    })),
            );
        }
        let mut pane = div()
            .flex()
            .flex_col()
            .min_w_0()
            .flex_1()
            .border_l_1()
            .border_color(self.kit.c("borderSoft"))
            .child(bar);
        if count == 0 {
            pane = pane.child(
                self.muted(if self.log.empty() {
                    "No commits yet"
                } else {
                    "No matching commits"
                })
                .p_2(),
            );
        } else {
            pane = pane.child(
                div().flex_1().min_h_0().overflow_hidden().child(
                    vertical_list(
                        uniform_list(
                            "git-log",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                range.map(|i| this.log_row(i, width, cx)).collect()
                            }),
                        ),
                        &self.log.scroll,
                        window,
                        cx,
                    )
                    .size_full(),
                ),
            );
        }
        pane
    }

    fn log_file(&self, i: usize, cx: &Context<Self>) -> Stateful<Div> {
        let selected = self.log.inspection.as_ref().unwrap();
        let file = &selected.files[i];
        let path = file.path.clone();
        let id = selected.id.clone();
        self.button(
            ("commit-file", i),
            "",
            selected.path.as_ref() == Some(&path),
        )
        .aria_label(path.clone())
        .w_full()
        .h(px(22.))
        .gap_1()
        .child(self.status_mark(&file.code))
        .child(self.file_label(&path))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.request(json!({"action":"inspect","id":id,"file":path}), cx)
        }))
    }

    fn inspector(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut pane = div()
            .w(px(width))
            .flex_none()
            .flex()
            .flex_col()
            .min_h_0()
            .border_l_1()
            .border_color(self.kit.c("borderSoft"));
        let Some(info) = &self.log.inspection else {
            return pane;
        };
        let Some(c) = self
            .log
            .visible
            .iter()
            .map(|&i| &self.log.commits[i])
            .find(|c| c.id == info.id)
        else {
            return pane.child(self.muted("Select a commit").p_2());
        };
        let id = info.id.clone();
        let count = info.files.len();
        let details = div()
            .id("commit-details")
            .max_h(px(96.))
            .flex_none()
            .list_scroll_y(window, cx)
            .border_t_1()
            .border_color(self.kit.c("borderSoft"))
            .px_2()
            .py_1()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_normal()
                    .child(info.message.clone()),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .items_center()
                    .child(
                        self.button("copy-id", id[..8].to_owned(), false)
                            .px_0()
                            .aria_label("Copy full commit hash")
                            .child(frame::icon(&self.kit, "copy", 12., "textDim"))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))
                            }),
                    )
                    .child(self.muted(c.author.clone()).min_w_0()),
            )
            .child(self.muted(c.date.clone()));
        pane = pane.child(
            self.bar()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                    "{count} changed {}",
                    if count == 1 { "file" } else { "files" }
                )))
                .when(c.parents.len() > 1, |s| {
                    s.child(self.muted("vs first parent"))
                }),
        );
        pane.child(
            div().flex_1().min_h_0().overflow_hidden().child(
                vertical_list(
                    uniform_list(
                        "git-files",
                        count,
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            range.map(|i| this.log_file(i, cx)).collect()
                        }),
                    ),
                    &self.log.files,
                    window,
                    cx,
                )
                .size_full(),
            ),
        )
        .child(details)
    }

    pub(super) fn log_view(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let left = if width < 740. && self.log.reference.is_none() {
            0.
        } else {
            (width * 0.17).clamp(145., 260.)
        };
        let right = (width * 0.25).clamp(205., 410.);
        let mut view = div().flex_1().min_h_0().flex().w_full();
        if left > 0. {
            view = view.child(self.branch_list(left, window, cx));
        }
        if let Some(info) = &self.log.inspection
            && let Some(text) = &info.patch
        {
            let bar = self
                .bar()
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .child(info.path.clone().unwrap_or_default()),
                )
                .child(
                    self.button("back-log", "Back to log", false)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(i) = &mut this.log.inspection {
                                i.patch = None;
                                i.path = None;
                            }
                            cx.notify();
                        })),
                );
            view = view.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(bar)
                    .child(self.patch_view(text, window, cx)),
            );
        } else {
            view = view.child(self.commit_list(width - left - right, window, cx));
        }
        view.child(self.inspector(right, window, cx))
            .children(self.branch_menu(cx))
    }
}
