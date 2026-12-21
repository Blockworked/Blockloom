//! Confirm transfers and destructive operations against the displayed destination.
use super::*;

#[derive(Deserialize)]
pub(super) struct Remote {
    pub(super) name: String,
    url: Option<String>,
    push: Option<String>,
    pub(super) branches: Vec<Branch>,
}

impl Panel {
    pub(super) fn ask(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        question: String,
        args: Value,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.button(id, label, false)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.busy {
                    this.confirm = Some((question.clone(), args.clone()));
                    cx.notify();
                }
            }))
    }

    pub(super) fn confirmation(&self, question: &str, args: &Value, cx: &mut Context<Self>) -> Div {
        let label = match args["action"].as_str() {
            Some("delete") => "Delete branch",
            Some("push") => "Push branch",
            _ => "Remove remote",
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px_3()
            .gap_2()
            .child(div().whitespace_normal().child(question.to_owned()))
            .child(
                self.bar()
                    .justify_center()
                    .child(self.button("cancel", "Cancel", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        },
                    )))
                    .child(self.button("confirm", label, true).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some((_, args)) = this.confirm.take() {
                                this.request(args, cx);
                            }
                        },
                    ))),
            )
    }

    pub(super) fn remotes(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let bar = self
            .bar()
            .child(self.remote_name.clone())
            .child(self.url.clone())
            .child(
                self.button("add-remote", "Add remote", true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let name = this.remote_name.read(cx).text().unwrap_or_default();
                        let url = this.url.read(cx).text().unwrap_or_default();
                        this.request(
                            json!({"action":"add_remote","remote":name.trim(),"url":url.trim()}),
                            cx,
                        );
                    })),
            );
        let mut list = self.list("remotes", window, cx);
        if self.review.remotes.is_empty() {
            list = list.child(
                self.muted("Add a remote such as origin. Use HTTPS, SSH or an absolute path."),
            );
        }
        for (i, remote) in self.review.remotes.iter().enumerate() {
            let name = &remote.name;
            let mut row = self.bar().child(
                div()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.clone()),
            );
            if remote.url.is_some() {
                for (action, title) in [("fetch", "Fetch"), ("pull", "Pull…")] {
                    let args = json!({"action":action,"remote":name});
                    row = row.child(self.button((action, i), title, false).on_click(
                        cx.listener(move |this, _, _, cx| this.request(args.clone(), cx)),
                    ));
                }
            }
            if let Some(url) = &remote.push
                && !self.review.head.is_empty()
            {
                let question = format!(
                    "Push {} at {} to the same branch on {name}?\n{url}",
                    self.review.branch,
                    &self.review.head[..8]
                );
                row = row.child(self.ask(
                    ("push", i),
                    "Push…",
                    question,
                    json!({"action":"push","remote":name,"confirm":url}),
                    cx,
                ));
            }
            let question = format!(
                "Remove {name} and its local tracking references? The server will keep its branches."
            );
            row = row.child(self.ask(
                ("forget", i),
                "Remove…",
                question,
                json!({"action":"remove_remote","remote":name,"confirm":name}),
                cx,
            ));
            list = list.child(row).child(
                div()
                    .px_2()
                    .whitespace_normal()
                    .text_color(self.kit.c("textDim"))
                    .child(remote.url.clone().unwrap_or_else(|| {
                        "Unsupported address: update this remote in Git".into()
                    })),
            );
            for branch in &remote.branches {
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .h(px(24.))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .child(format!("{name}/{}", branch.name)),
                    )
                    .child(self.muted(branch.id[..8].to_owned()));
                for (action, title) in [("track", "Track and switch"), ("preview", "Merge…")] {
                    if action == "track"
                        && self.review.branches.iter().any(|b| b.name == branch.name)
                    {
                        continue;
                    }
                    let args = json!({"action":action,"remote":name,"name":branch.name,"target":branch.id});
                    row = row.child(
                        self.button(
                            SharedString::from(format!("{action}-{name}/{}", branch.name)),
                            title,
                            false,
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.request(args.clone(), cx)),
                        ),
                    );
                }
                list = list.child(row);
            }
        }
        div().size_full().flex().flex_col().child(bar).child(list)
    }
}
