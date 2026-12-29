//! Native room plan and intent preview. Only an explicit, current review can create a project.
mod diagram;
mod fields;
mod rooms;
#[cfg(test)]
mod tests;
mod view;
pub(crate) mod worker;

use crate::{Editor, backend::Command, dialogs::Content, frame};
use blockloom_core::layout::{Intent, Issue, Report, Spec};
use blockstitch_gpui::{controls::Kit, popups::StitchDialog};
use blockstitch_view::popups::Dialog;
use fields::{Fields, Key};
use gpui::{prelude::*, *};
use rooms::Rooms;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::Sender,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Rules,
    Rooms,
    Review,
}

#[derive(Deserialize)]
struct Status {
    revision: u64,
    #[serde(rename = "sourceFingerprint")]
    source_fingerprint: String,
    spec: Spec,
    resolved: Option<Spec>,
    name: String,
}

#[derive(Deserialize)]
struct Review {
    report: Option<Report>,
    issue: Option<Issue>,
    destination: Option<String>,
    fingerprint: Option<String>,
    revision: Option<u64>,
    #[serde(default)]
    files: Vec<String>,
    token: Option<String>,
    #[serde(skip)]
    request: Option<(Spec, String)>,
}

impl Review {
    fn approval(&self, draft: &(Spec, String), revision: u64) -> Option<&str> {
        let report = self.report.as_ref()?;
        if self.issue.is_some()
            || self.request.as_ref() != Some(draft)
            || self.revision != Some(revision)
            || self.files.is_empty()
            || self.fingerprint.as_deref().is_none_or(str::is_empty)
            || report.spec.id != draft.0.id
            || report.spec.revision != draft.0.revision
            || report.digest.is_empty()
            || self.destination.as_deref().is_none_or(str::is_empty)
        {
            return None;
        }
        self.token.as_deref().filter(|s| !s.is_empty())
    }
}

enum Request {
    Load,
    Analyze,
    Preview(Box<(Spec, String)>),
    Apply(String),
}

pub(super) struct Panel {
    kit: Rc<Kit>,
    commands: Sender<Command>,
    project: String,
    revision: u64,
    source_fingerprint: String,
    fields: Fields,
    rooms: Option<Rooms>,
    alternate: Option<(Rooms, Fields)>,
    page: Page,
    pending: Option<(u64, Request)>,
    review: Option<Review>,
    previous: Option<Report>,
    show_ids: bool,
    error: String,
    first: FocusHandle,
    last: FocusHandle,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
}

struct Close;
impl EventEmitter<Close> for Panel {}

fn cancel(commands: &Sender<Command>, token: Option<&str>) {
    if let Some(token) = token {
        let _ = commands.send(("layout_cancel", json!({"token":token})));
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.discard();
    }
}

// Reopening the same dialog must not recover permission from an older response.
pub(super) fn receive(
    form: Option<&Entity<Panel>>,
    commands: &Sender<Command>,
    id: u64,
    result: Result<Value, String>,
    cx: &mut App,
) {
    if let Some(form) = form
        && form.read(cx).pending.as_ref().is_some_and(|p| p.0 == id)
    {
        form.update(cx, |panel, cx| {
            let (_, request) = panel.pending.take().unwrap();
            let token = result
                .as_ref()
                .ok()
                .and_then(|v| v["token"].as_str().map(str::to_owned));
            if let Err(error) = result.and_then(|v| panel.finish(request, v, cx)) {
                cancel(commands, token.as_deref());
                panel.discard();
                panel.error = error;
            }
            cx.notify();
        });
    } else if let Ok(reply) = result {
        cancel(commands, reply["token"].as_str());
    }
}

impl Panel {
    fn finish(
        &mut self,
        request: Request,
        value: Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let decode =
            |e: serde_json::Error| format!("Unreadable layout response: reopen the editor. {e}");
        match request {
            Request::Load => {
                let status: Status = serde_json::from_value(value).map_err(decode)?;
                if status.spec.rooms.is_empty() || (self.existing() && status.resolved.is_none()) {
                    return Err("Missing room data: open a generated project or create a new layout from Projects.".into());
                }
                self.revision = status.revision;
                self.source_fingerprint = status.source_fingerprint;
                self.fields.load(status.name, &status.spec, cx);
                self.rooms = Some(Rooms::new(status.spec, status.resolved));
            }
            Request::Analyze | Request::Preview(_) => {
                let mut review: Review = serde_json::from_value(value).map_err(decode)?;
                if let Request::Preview(submitted) = request {
                    if self.draft(cx).as_ref() != Ok(submitted.as_ref()) {
                        return Err("Draft changed: preview the new values.".into());
                    }
                    review.request = Some(*submitted);
                    if review.issue.is_none()
                        && review
                            .approval(review.request.as_ref().unwrap(), self.revision)
                            .is_none()
                    {
                        return Err("Incomplete preview: request another layout check.".into());
                    }
                }
                if review.report.is_none() && review.issue.is_none() {
                    return Err("Missing layout check: preview again.".into());
                }
                self.review = Some(review);
            }
            Request::Apply(_) => {
                // The project change also closes the dialog on the next state update.
                cx.emit(Close);
            }
        }
        Ok(())
    }

    fn send(&mut self, request: Request, cx: &mut Context<Self>) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if self.pending.is_some() {
            return;
        }
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut args =
            json!({"_layout":id,"expectedProject":self.project, "expectedRevision":self.revision});
        let command = match &request {
            Request::Load => {
                args = json!({"_layout":id,"expectedProject":self.project});
                "layout_status"
            }
            Request::Analyze => {
                args = json!({"_layout":id,"expectedProject":self.project});
                "layout_analyze"
            }
            Request::Preview(input) => {
                args["requestId"] = json!(format!("gpui-{id}"));
                args["sourceFingerprint"] = json!(self.source_fingerprint);
                args["spec"] = json!(input.0);
                args["name"] = json!(input.1);
                "layout_preview"
            }
            Request::Apply(displayed) => {
                let token = self
                    .draft(cx)
                    .ok()
                    .and_then(|draft| self.review.as_ref()?.approval(&draft, self.revision))
                    .filter(|token| self.page == Page::Review && *token == displayed);
                let Some(token) = token else {
                    self.invalidate(cx);
                    self.error = "Review out of date: preview these settings again.".into();
                    return;
                };
                args = json!({"_layout":id,"token":token});
                "layout_apply"
            }
        };
        if self.commands.send((command, args)).is_ok() {
            if matches!(request, Request::Apply(_)) {
                self.review = None;
            }
            self.pending = Some((id, request));
            self.error.clear();
        } else {
            self.error = "Editor stopped: reopen Blockloom.".into();
        }
        cx.notify();
    }

    fn existing(&self) -> bool {
        !self.project.is_empty()
    }

    fn draft(&self, cx: &App) -> Result<(Spec, String), String> {
        self.fields.read(
            &self
                .rooms
                .as_ref()
                .ok_or("No layout loaded: open Room layout again.")?
                .spec,
            cx,
        )
    }

    pub fn applying(&self) -> bool {
        matches!(self.pending, Some((_, Request::Apply(_))))
    }

    fn discard(&mut self) {
        if let Some((id, Request::Preview(_))) = self.pending.take() {
            let _ = self.commands.send((
                "layout_cancel",
                json!({"_layout":id,"requestId":format!("gpui-{id}")}),
            ));
        }
        if let Some(review) = self.review.take() {
            cancel(&self.commands, review.token.as_deref());
        }
    }

    fn invalidate(&mut self, cx: &mut Context<Self>) {
        if self.applying() {
            return;
        }
        self.discard();
        self.previous = None;
        self.show_ids = false;
        self.error.clear();
        cx.notify();
    }

    pub fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        if !self.existing()
            || self.applying()
            || self.rooms.is_none()
            || (self.pending.is_none() && self.review.is_none())
        {
            return;
        }
        let sync = &state["sync"];
        if state["project_path"] != self.project
            || sync["revision"] != self.revision
            || sync["dirty"] == true
            || sync["stale"] == true
            || sync["owns_lock"] != true
            || state["running"] == true
            || state["paused"] == true
            || !state["coedit"].is_null()
        {
            self.invalidate(cx);
            self.error = "Project changed: stop play, save and reopen Room layout.".into();
        }
    }

    fn switch_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.existing() || self.applying() || self.rooms.is_none() {
            return;
        }
        self.invalidate(cx);
        let (rooms, fields) = self.alternate.take().unwrap_or_else(|| {
            let spec = Spec::district();
            let fields = Fields::new(&self.kit, window, cx);
            fields.load("Bell district".into(), &spec, cx);
            (Rooms::new(spec, None), fields)
        });
        if let Some(prior) = self.rooms.replace(rooms) {
            self.alternate = Some((prior, std::mem::replace(&mut self.fields, fields)));
        }
        self.first.focus(window, cx);
        self.show(Page::Rules, cx);
    }

    fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.applying() {
            return;
        }
        self.page = page;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn preview(&mut self, another: bool, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let (mut spec, name) = match self.draft(cx) {
            Ok(draft) => draft,
            Err(message) => {
                self.invalidate(cx);
                self.error = message;
                return;
            }
        };
        self.previous = None;
        if another {
            self.previous = self.review.as_ref().and_then(|r| r.report.clone());
            spec.seed = spec.seed.wrapping_add(1);
            self.fields.set(Key::Seed, spec.seed, cx);
        }
        self.discard();
        self.show(Page::Review, cx);
        self.send(Request::Preview(Box::new((spec, name))), cx);
    }
}

pub(super) fn size(window: &Window) -> (f64, f64) {
    let inset = frame::inset(window) * 2.;
    let viewport = window.viewport_size();
    (
        (f64::from(viewport.width) - inset - 32.).clamp(360., 840.),
        (f64::from(viewport.height) - inset - 116.).clamp(220., 614.),
    )
}

impl Editor {
    pub(super) fn open_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.checkout_pending.is_some() {
            return;
        }
        self.focus.focus(window, cx);
        let body = cx.new(|cx| Panel {
            kit: self.kit.clone(),
            commands: self.commands.clone(),
            project: self.state["project_path"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            revision: 0,
            source_fingerprint: String::new(),
            fields: Fields::new(&self.kit, window, cx),
            rooms: None,
            alternate: None,
            page: Page::Rules,
            pending: None,
            review: None,
            previous: None,
            show_ids: false,
            error: String::new(),
            first: cx.focus_handle().tab_stop(true),
            last: cx.focus_handle().tab_stop(true),
            rows: Vec::new(),
            scroll: ScrollHandle::new(),
        });
        let (width, content_height) = size(window);
        let spec = Dialog {
            title: "Room layout".into(),
            width,
            content_height,
            buttons: vec![],
            show_close: true,
        };
        let view = cx.new(|cx| {
            let mut dialog =
                StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx);
            dialog.focus_on_open(body.read(cx).first.clone());
            dialog
        });
        cx.subscribe_in(&body, window, |this, source, _: &Close, window, cx| {
            if this.modal.as_ref().and_then(crate::dialogs::Modal::layout) == Some(source) {
                this.dismiss_dialog(window, cx);
            }
        })
        .detach();
        let panel = body.downgrade();
        self.show_dialog(view, Content::Layout(body), window, cx);
        self.sync_detached_windows(cx);
        // Flush focused fields in every window before reading the review's source.
        window.on_next_frame(move |_, cx| {
            let _ = panel.update(cx, |this, cx| this.send(Request::Load, cx));
        });
    }
}
