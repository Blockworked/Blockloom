//! Soundscape sections share one draft and one undo step.
mod draft;
#[cfg(test)]
mod tests;

use super::*;
use crate::backend::Command;
use blockloom_core::score::Score;
pub(super) use draft::SECTIONS;
use draft::{Draft, Section};
use std::path::Path;

pub(super) enum Submission {
    Ready(Vec<Command>),
    Check(Score),
}

pub(super) struct ScoreCheck {
    score: Score,
    result: Result<String, String>,
}

impl ScoreCheck {
    fn read(score: Score, folder: &Path) -> Self {
        let result = score.load(folder).map(|prepared| {
            let seconds = f64::from(prepared.frames) / f64::from(prepared.sample_rate);
            format!(
                "Timing matches. {seconds:.2} s at {} Hz.",
                prepared.sample_rate
            )
        });
        Self { score, result }
    }
}

pub(super) struct SoundscapePage {
    draft: Result<Draft, String>,
    sections: Option<Input>,
    rows: Option<Input>,
    check: Option<Task<()>>,
    pub(super) applying: bool,
    result: Option<Result<String, String>>,
}

impl SoundscapePage {
    pub fn new(project: &Value) -> Self {
        Self {
            draft: Draft::new(project),
            sections: None,
            rows: None,
            check: None,
            applying: false,
            result: None,
        }
    }

    pub fn find(&mut self, query: &str) -> bool {
        self.draft.as_mut().is_ok_and(|d| d.find(query))
    }

    pub fn fields(&self) -> &[Setting] {
        self.draft
            .as_ref()
            .ok()
            .and_then(|d| d.group().current())
            .map_or(&[], |row| &row.fields)
    }

    pub fn fields_mut(&mut self) -> &mut [Setting] {
        if self.draft.as_ref().unwrap().group().section == Section::Score {
            self.cancel_check();
        }
        let group = self.draft.as_mut().unwrap().group_mut();
        &mut group.rows[group.selected].fields
    }

    fn cancel_check(&mut self) {
        self.check = None;
        self.applying = false;
        self.result = None;
    }

    pub fn sync_room(&mut self, edited: usize, inputs: &[Input], cx: &mut App) {
        draft::sync_room(self.fields_mut(), edited, |i, field| {
            inputs[i].update(cx, |input, cx| {
                if let Control::Combo(combo) = &mut input.control {
                    combo.current_index = combo
                        .model
                        .iter()
                        .position(|name| *name == field.draft)
                        .unwrap_or(usize::MAX);
                    cx.notify();
                } else {
                    input.set_text(&field.draft, cx);
                }
            });
        });
    }

    pub fn refresh_row(&self, cx: &mut App) {
        if let (Ok(draft), Some(picker)) = (&self.draft, &self.rows) {
            let group = draft.group();
            if let Some(row) = group.current() {
                picker.update(cx, |input, cx| {
                    if let Control::Combo(combo) = &mut input.control
                        && let Some(label) = combo.model.get_mut(group.selected)
                    {
                        *label = row.summary(group.section, group.selected);
                        cx.notify();
                    }
                });
            }
        }
    }

    pub fn visible(&self, key: &str) -> bool {
        self.draft.as_ref().is_ok_and(|d| {
            d.group()
                .current()
                .is_some_and(|row| row.visible(d.group().section, key))
        })
    }

    pub fn prepare(
        &mut self,
        project: &Value,
        folder: &Path,
        checked: Option<&ScoreCheck>,
    ) -> Result<Submission, String> {
        self.cancel_check();
        match &mut self.draft {
            Ok(draft) => draft.prepare(project, folder, checked),
            Err(_) => Ok(Submission::Ready(Vec::new())),
        }
    }
}

fn selector(model: Vec<String>, current_index: usize) -> Control {
    Control::Combo(Combo {
        model,
        current_index,
        enabled: true,
        ..Default::default()
    })
}

impl Settings {
    pub(super) fn prepare_soundscape(
        &mut self,
        width: f64,
        new_page: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(draft) = &mut self.soundscape.draft else {
            return;
        };
        if new_page && !self.query.is_empty() {
            draft.find(&self.query);
        }
        let sections = control(
            self.kit.clone(),
            selector(
                SECTIONS.iter().map(|s| s.label().into()).collect(),
                draft.active,
            ),
            "Soundscape section",
            width,
            window,
            cx,
        );
        cx.subscribe_in(
            &sections,
            window,
            |this, input, event: &ControlEvent, window, cx| {
                if let ControlEvent::Selected(i) = event
                    && this.pages[this.page].group == "soundscape"
                    && this.soundscape.sections.as_ref() == Some(input)
                    && let Ok(draft) = &mut this.soundscape.draft
                    && *i < draft.groups.len()
                {
                    draft.active = *i;
                    this.select(this.page, window, cx);
                    if let Some(sections) = &this.soundscape.sections {
                        sections.focus_handle(cx).focus(window, cx);
                    }
                }
            },
        )
        .detach();
        self.soundscape.sections = Some(sections);
        let group = draft.group();
        self.soundscape.rows = None;
        if group.rows.len() > 1 {
            let options = group
                .rows
                .iter()
                .enumerate()
                .map(|(i, row)| row.summary(group.section, i))
                .collect();
            let picker = control(
                self.kit.clone(),
                selector(options, group.selected),
                "Selected rule",
                width,
                window,
                cx,
            );
            cx.subscribe_in(
                &picker,
                window,
                |this, input, event: &ControlEvent, window, cx| {
                    if let ControlEvent::Selected(i) = event
                        && this.pages[this.page].group == "soundscape"
                        && this.soundscape.rows.as_ref() == Some(input)
                        && let Ok(draft) = &mut this.soundscape.draft
                        && *i < draft.group().rows.len()
                    {
                        draft.group_mut().selected = *i;
                        this.select(this.page, window, cx);
                        if let Some(rows) = &this.soundscape.rows {
                            rows.focus_handle(cx).focus(window, cx);
                        }
                    }
                },
            )
            .detach();
            self.soundscape.rows = Some(picker);
        }
    }

    fn check_score(&mut self, cx: &mut Context<Self>) {
        self.soundscape.result = None;
        let Ok(draft) = &self.soundscape.draft else {
            return;
        };
        let Some(row) = draft.group().current() else {
            return;
        };
        let score = row
            .value(Section::Score, &self.folder)
            .and_then(|data| serde_json::from_value::<Score>(data).map_err(|e| e.to_string()));
        self.error.clear();
        let score = match score {
            Ok(score) => score,
            Err(e) => {
                self.error = e;
                cx.notify();
                return;
            }
        };
        self.run_score_check(score, false, cx);
    }

    pub(super) fn run_score_check(&mut self, score: Score, applying: bool, cx: &mut Context<Self>) {
        self.error.clear();
        let folder = self.folder.clone();
        let job = cx
            .background_executor()
            .spawn(async move { ScoreCheck::read(score, &folder) });
        self.soundscape.applying = applying;
        self.soundscape.result = None;
        self.soundscape.check = Some(cx.spawn(async move |view, cx| {
            let checked = job.await;
            let _ = view.update(cx, move |this, cx| {
                this.soundscape.cancel_check();
                if applying {
                    cx.emit(Action::Apply(Some(checked)));
                } else {
                    this.soundscape.result = Some(checked.result);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn soundscape_header(
        &self,
        mut body: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let kit = &self.kit;
        let form = &self.soundscape;
        let draft = match &form.draft {
            Ok(draft) => draft,
            Err(e) => return body.child(div().text_color(kit.c("danger")).child(e.clone())),
        };
        let group = draft.group();
        let section = group.section;
        body = body
            .child(div().flex_none().h(px(32.)).children(form.sections.clone()))
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(kit.c("textDim"))
                    .mb_1()
                    .child(section.note()),
            )
            .when_some(form.rows.clone(), |body, rows| {
                body.child(div().flex_none().h(px(32.)).child(rows))
            });
        let Some(label) = section.add_label() else {
            return body;
        };
        let mut actions = div().flex_none().flex().flex_wrap().items_center().gap_2();
        if section != Section::Score || group.rows.is_empty() {
            actions = actions.child(frame::button(kit, label, false).on_click(cx.listener(
                |this, _, window, cx| {
                    if let Ok(draft) = &mut this.soundscape.draft {
                        draft.group_mut().add();
                        this.select(this.page, window, cx);
                        if let Some(input) = this.inputs.first() {
                            input.focus_handle(cx).focus(window, cx);
                        }
                    }
                },
            )));
        } else {
            actions = actions.child(frame::button(kit, "Check timing", false).on_click(
                cx.listener(|this, _, _, cx| {
                    if this.soundscape.check.is_none() {
                        this.check_score(cx);
                    }
                }),
            ));
        }
        if !group.rows.is_empty() {
            actions = actions.child(frame::button(kit, "Remove", false).on_click(cx.listener(
                |this, _, window, cx| {
                    if let Ok(draft) = &mut this.soundscape.draft {
                        draft.group_mut().remove();
                        if draft.group().section == Section::Score {
                            this.soundscape.cancel_check();
                        }
                        this.select(this.page, window, cx);
                        if let Some(input) = this
                            .soundscape
                            .rows
                            .as_ref()
                            .or(this.soundscape.sections.as_ref())
                        {
                            input.focus_handle(cx).focus(window, cx);
                        }
                    }
                },
            )));
        }
        body = body.child(actions);
        if section == Section::Score && form.check.is_some() && !form.applying {
            body = body.child(
                div()
                    .flex_none()
                    .text_color(kit.c("textDim"))
                    .child("Checking stems"),
            );
        }
        if section == Section::Score
            && let Some(result) = &form.result
        {
            let (token, text) = match result {
                Ok(text) => ("textDim", text),
                Err(error) => ("danger", error),
            };
            body = body.child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(kit.c(token))
                    .child(text.clone()),
            );
        }
        body
    }
}
