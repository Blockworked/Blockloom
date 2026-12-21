//! Keep hunk drafts in the panel until the user applies a complete file.
use super::*;

#[derive(Deserialize)]
pub(super) struct Text {
    hunks: Vec<Hunk>,
}

#[derive(Deserialize)]
struct Hunk {
    current: String,
    base: String,
    incoming: String,
    before: String,
    after: String,
    suggestion: Option<String>,
}

pub(super) struct Draft {
    file: usize,
    at: usize,
    edits: Vec<Option<String>>,
}

impl Panel {
    pub(super) fn conflict_row(
        &self,
        i: usize,
        file: &Conflict,
        plan: &Preview,
        cx: &mut Context<Self>,
    ) -> Div {
        let args = json!({"action":"compare","file":file.path,"name":plan.name,"target":plan.target,"remote":self.source_remote});
        let choice = self.choices.get(&file.path);
        let mut row = div().flex().items_center().gap_1().h(px(30.)).child(
            self.button(("compare", i), file.path.clone(), false)
                .flex_1()
                .min_w_0()
                .truncate()
                .on_click(cx.listener(move |this, _, _, cx| this.request(args.clone(), cx))),
        );
        for (side, label) in [
            (
                "current",
                if file.current {
                    "Current"
                } else {
                    "Current deletion"
                },
            ),
            (
                "incoming",
                if file.incoming {
                    "Incoming"
                } else {
                    "Incoming deletion"
                },
            ),
            ("both", "Keep both"),
        ] {
            if side == "both" && file.originals.is_empty() {
                continue;
            }
            let path = file.path.clone();
            let deleted =
                (side == "current" && !file.current) || (side == "incoming" && !file.incoming);
            let default = (file.destinations.len() == 1 || side == "both" || deleted)
                .then(|| file.destinations[0].clone());
            let active = choice.is_some_and(|c| c["side"] == side);
            row = row.child(self.button((side, i), label, active).on_click(cx.listener(
                move |this, _, _, cx| {
                    let choice = this.choices.entry(path.clone()).or_default();
                    let destination = default
                        .as_deref()
                        .or_else(|| choice["destination"].as_str());
                    *choice = json!({"side":side,"destination":destination});
                    cx.notify();
                },
            )));
        }
        if let Some(text) = &file.text {
            row = row.child(
                self.button(
                    ("edit", i),
                    format!("Edit ({})", text.hunks.len()),
                    choice.is_some_and(|c| c["edits"].is_array()),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.start_edit(i, cx))),
            );
        }
        let mut block = div().pb_1().child(row);
        if choice.is_some_and(|c| c["side"] == "both") {
            block = block.child(self.muted(format!("Keep as {}", file.originals.join(" and "))));
        } else if choice.is_some_and(|c| {
            (c["side"] == "current" && !file.current) || (c["side"] == "incoming" && !file.incoming)
        }) {
            block = block.child(self.muted("Delete this file"));
        } else if file.destinations.len() > 1 {
            let mut names = div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .child(self.muted("Save as"));
            for (j, name) in file.destinations.iter().enumerate() {
                let path = file.path.clone();
                let dest = name.clone();
                names = names.child(
                    self.button(
                        ("destination", i * 2 + j),
                        name.clone(),
                        choice.is_some_and(|c| c["destination"] == name.as_str()),
                    )
                    .min_w_0()
                    .flex_shrink(1.)
                    .truncate()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choices.entry(path.clone()).or_default()["destination"] = json!(dest);
                        cx.notify();
                    })),
                );
            }
            block = block.child(names);
        }
        block
    }

    fn start_edit(&mut self, file: usize, cx: &mut Context<Self>) {
        let Some(plan) = &self.preview else { return };
        let conflict = &plan.conflicts[file];
        let Some(text) = &conflict.text else { return };
        let mut edits = vec![None; text.hunks.len()];
        if let Some(chosen) = self
            .choices
            .get(&conflict.path)
            .and_then(|c| c["edits"].as_array())
        {
            for (slot, saved) in edits.iter_mut().zip(chosen) {
                *slot = saved.as_str().map(String::from);
            }
        }
        self.draft = Some(Draft { file, at: 0, edits });
        self.load_edit(cx);
    }

    fn load_edit(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else { return };
        let file = &self.preview.as_ref().unwrap().conflicts[draft.file];
        let hunk = &file.text.as_ref().unwrap().hunks[draft.at];
        let value = draft.edits[draft.at]
            .as_ref()
            .or(hunk.suggestion.as_ref())
            .unwrap_or(&hunk.current);
        self.result
            .update(cx, |field, cx| field.set_text(value, cx));
        cx.notify();
    }

    fn advance(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.draft else { return };
        draft.edits[draft.at] = self.result.read(cx).text();
        if back || draft.at + 1 < draft.edits.len() {
            draft.at = if back {
                draft.at.saturating_sub(1)
            } else {
                draft.at + 1
            };
            self.load_edit(cx);
            return;
        }
        let Some(edits) = draft.edits.iter().cloned().collect::<Option<Vec<_>>>() else {
            return;
        };
        let file = &self.preview.as_ref().unwrap().conflicts[draft.file];
        let choice = self.choices.entry(file.path.clone()).or_default();
        let destination = if file.destinations.len() == 1 {
            Some(file.path.as_str())
        } else {
            choice["destination"].as_str()
        };
        *choice = json!({"destination":destination,"edits":edits});
        self.draft = None;
        self.detail = None;
        cx.notify();
    }

    pub(super) fn edit_hunk(
        &self,
        draft: &Draft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let file = &self.preview.as_ref().unwrap().conflicts[draft.file];
        let hunk = &file.text.as_ref().unwrap().hunks[draft.at];
        let last = draft.at + 1 == draft.edits.len();
        let title = format!(
            "{}   -   Hunk {} of {}",
            file.path,
            draft.at + 1,
            draft.edits.len()
        );
        let bar = self
            .bar()
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                self.button("cancel-edit", "Cancel edit", false)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.draft = None;
                        cx.notify();
                    })),
            )
            .when(draft.at > 0, |b| {
                b.child(
                    self.button("previous", "Previous", false)
                        .on_click(cx.listener(|this, _, _, cx| this.advance(true, cx))),
                )
            })
            .child(
                self.button(
                    "next",
                    if last { "Apply edits" } else { "Save and next" },
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.advance(false, cx))),
            );
        let mut sources = self.list("sides", window, cx);
        if !hunk.before.is_empty() {
            sources = sources.child(self.muted(hunk.before.clone()));
        }
        for (label, value) in [
            ("Use current", &hunk.current),
            ("Use incoming", &hunk.incoming),
            ("Use base", &hunk.base),
        ] {
            let text = value.clone();
            sources = sources
                .child(
                    self.button(label, label, false)
                        .bg(self.kit.c("panelRaised"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.result
                                .update(cx, |field, cx| field.set_text(&text, cx));
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .whitespace_normal()
                        .child(if value.is_empty() {
                            "(empty)".into()
                        } else {
                            value.clone()
                        }),
                );
        }
        if !hunk.after.is_empty() {
            sources = sources.child(self.muted(hunk.after.clone()));
        }
        let width = (f64::from(window.viewport_size().width) / 2. - 44.).max(160.);
        let value = self.result.read(cx).text().unwrap_or_default();
        let lines = value
            .split('\n')
            .map(|l| 1 + l.chars().count() / (width / 8.).max(1.) as usize)
            .sum::<usize>();
        let size = (width, (lines as f64 * 20. + 26.).max(94.));
        if self.result.read(cx).size != Some(size) {
            self.result.update(cx, |field, cx| {
                field.size = Some(size);
                cx.notify();
            });
        }
        let editor = self
            .list("edit-result", window, cx)
            .border_l_1()
            .border_color(self.kit.c("border"))
            .child(self.muted("Result for this hunk"))
            .child(self.result.clone());
        div().size_full().flex().flex_col().child(bar).child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(sources.h_full())
                .child(editor.h_full()),
        )
    }
}
