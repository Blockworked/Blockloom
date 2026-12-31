//! Manage packages in the open project through backend transactions.
#[path = "../../plugins/voxel/src/block_names.rs"]
mod block_names;
mod board;
mod create;
mod dock;
mod windows;
pub(crate) use windows::PanelKey;
mod graphs;
mod model;
mod panels;
pub(crate) mod picker;
mod preview;
mod records;
#[path = "../../plugins/voxel/src/solid_format.rs"]
mod solid_format;
#[path = "../../plugins/voxel/src/solid_geometry.rs"]
mod solid_geometry;
mod solids;
pub(crate) use records::choices as plugin_choices;
#[cfg(test)]
mod tests;

use crate::{Editor, dialogs::Content, frame};
use blockstitch_gpui::{
    controls::{ControlEvent, Kit, StitchControl},
    popups::StitchDialog,
};
use blockstitch_view::{
    controls::{Control, Field},
    popups::Dialog,
};
use gpui::{prelude::*, *};
use model::{Change, Request, names, rows, text};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

enum Action {
    ShowData,
    FocusPanel(PanelKey),
    DockAt(PanelKey, crate::workspace::DockEdge),
    Detach(PanelKey),
    Return(PanelKey),
    Close,
    Request(&'static str, Value),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Mode {
    Manager,
    Panel(PanelKey),
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Browse,
    Installed,
    Data,
    Panels,
    Developer,
}

struct Review {
    change: Change,
    result: Value,
}

pub(crate) struct Plugins {
    kit: Rc<Kit>,
    folder: PathBuf,
    records: records::Records,
    picker: Entity<picker::Picker>,
    assets: Option<Entity<crate::assets::Assets>>,
    dialog_width: f64,
    leaf_width: f64,
    panel_window: Option<WindowId>,
    panels: panels::Panels,
    mode: Mode,
    panel_locations: HashMap<PanelKey, crate::workspace::PanelLocation>,
    draft: create::Draft,
    source: Entity<StitchControl>,
    id: Entity<StitchControl>,
    search: Entity<StitchControl>,
    page: Page,
    dialog: Option<EntityId>,
    pending: HashMap<u64, Request>,
    listing: Value,
    catalog: model::Catalog,
    catalog_query: String,
    catalog_error: String,
    selected: Option<String>,
    check: Value,
    commands: Value,
    diagnostics: Vec<String>,
    review: Option<Review>,
    runtime_error: String,
    runtime_job: Option<u64>,
    runtime_step: String,
    runtime_detail: String,
    runtime_poll: Option<Task<()>>,
    error: String,
    message: String,
}

impl EventEmitter<Action> for Plugins {}

fn tagged(pending: &mut HashMap<u64, Request>, request: Request) -> (&'static str, Value) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    let (command, mut args) = request.command();
    args["_plugins"] = token.into();
    if matches!(&request, Request::Panel(call) if call.is_proposal()) {
        args["_proposal"] = true.into();
    }
    pending.insert(token, request);
    (command, args)
}

impl Plugins {
    fn new(editor: &Editor, width: f64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kit = editor.kit.clone();
        let mut input = |label: &str, w: f64| {
            cx.new(|cx| {
                let mut field = StitchControl::new(
                    Control::Field(Field {
                        enabled: true,
                        placeholder_text: label.into(),
                        ..Default::default()
                    }),
                    kit.clone(),
                    window,
                    cx,
                );
                field.size = Some((w, 34.));
                field.set_accessible_name(Some(label.into()), cx);
                field
            })
        };
        let source = input("Package folder or source", width - 110.);
        let id = input(
            "Plugin ID for an archive, Git or registry source",
            width - 8.,
        );
        let search = input("Search the plugin catalog", width - 110.);
        let draft = create::Draft {
            name: input("Plugin name", width - 8.),
            id: input("Plugin ID, e.g. com.example.health", width - 8.),
            parent: input("Parent folder", width - 110.),
            template: create::Template::Declarative,
        };
        for field in [&source, &id] {
            cx.subscribe(field, |this, _, event: &ControlEvent, cx| {
                if matches!(event, ControlEvent::Accepted)
                    && this.page == Page::Developer
                    && this.review.is_none()
                {
                    this.add(cx);
                }
            })
            .detach();
        }
        cx.subscribe(&search, |this, _, event: &ControlEvent, cx| {
            if matches!(event, ControlEvent::Accepted)
                && this.page == Page::Browse
                && this.review.is_none()
            {
                this.fetch_catalog(cx);
            }
        })
        .detach();
        Self {
            picker: cx.new(|_| picker::Picker::new(kit.clone(), &editor.state)),
            assets: None,
            dialog_width: width,
            leaf_width: 0.,
            panel_window: None,
            kit,
            records: records::Records::new(width, cx),
            panels: panels::Panels::default(),
            mode: Mode::Manager,
            panel_locations: HashMap::new(),
            folder: PathBuf::from(text(&editor.state["project_path"])),
            draft,
            source,
            id,
            search,
            page: Page::Browse,
            dialog: None,
            pending: HashMap::new(),
            listing: Value::Null,
            catalog: model::Catalog::default(),
            catalog_query: String::new(),
            catalog_error: String::new(),
            selected: None,
            check: Value::Null,
            commands: Value::Null,
            diagnostics: vec![],
            review: None,
            runtime_error: String::new(),
            runtime_job: None,
            runtime_step: String::new(),
            runtime_detail: String::new(),
            runtime_poll: None,
            error: String::new(),
            message: String::new(),
        }
    }

    pub(super) fn is_panel_host(&self) -> bool {
        matches!(self.mode, Mode::Panel(_))
    }

    pub(super) fn solo_key(&self) -> Option<&PanelKey> {
        match &self.mode {
            Mode::Panel(key) => Some(key),
            Mode::Manager => None,
        }
    }

    pub(crate) fn set_leaf_width(&mut self, width: f64, cx: &mut Context<Self>) {
        if (self.leaf_width - width).abs() >= 1. {
            self.leaf_width = width;
            cx.notify();
        }
    }

    pub(crate) fn has_unsaved_or_pending(&self, cx: &App) -> bool {
        !self.pending.is_empty()
            || self.records.any_unsaved(cx)
            || self.panels.solids.values().any(solids::Slot::dirty)
            || self.panels.boards.values().any(|b| b.draft.is_some())
    }

    pub(crate) fn applying(&self) -> bool {
        self.pending.values().any(|request| {
            matches!(
                request,
                Request::Apply(_)
                    | Request::Create(_)
                    | Request::Record(_)
                    | Request::Panel(_)
                    | Request::Solid(_)
                    | Request::Inspect {
                        confirm: Some(_),
                        ..
                    }
                    | Request::Trust(_)
                    | Request::BuildRuntime
            )
        })
    }

    fn action_pending(&self) -> bool {
        self.runtime_job.is_some()
            || self.pending.values().any(|request| {
                !matches!(
                    request,
                    Request::List
                        | Request::Check
                        | Request::Commands
                        | Request::Diagnostics
                        | Request::Catalog(_)
                )
            })
    }

    fn building_runtime(&self) -> bool {
        self.runtime_job.is_some()
            || self
                .pending
                .values()
                .any(|request| matches!(request, Request::BuildRuntime | Request::RuntimeStatus(_)))
    }

    fn schedule_runtime_poll(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.runtime_poll.is_some() {
            return;
        }
        self.runtime_poll = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.runtime_poll = None;
                if this.runtime_job == Some(id) {
                    this.send(Request::RuntimeStatus(id), cx);
                    cx.notify();
                }
            });
        }));
    }

    fn send(&mut self, request: Request, cx: &mut Context<Self>) {
        let (command, args) = tagged(&mut self.pending, request);
        if let Some(token) = args["_plugins"].as_u64()
            && let Some(Request::Panel(call)) = self.pending.get(&token)
        {
            self.panels.submitted(call, token);
        }
        cx.emit(Action::Request(command, args));
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self
            .search
            .read(cx)
            .text()
            .unwrap_or_default()
            .trim()
            .to_owned();
        self.catalog_query = query.clone();
        self.error.clear();
        self.catalog_error.clear();
        for request in [
            Request::List,
            Request::Check,
            Request::Commands,
            Request::Diagnostics,
            Request::Catalog(query),
        ] {
            self.send(request, cx);
        }
        cx.notify();
    }

    fn fetch_catalog(&mut self, cx: &mut Context<Self>) {
        let query = self
            .search
            .read(cx)
            .text()
            .unwrap_or_default()
            .trim()
            .to_owned();
        self.catalog_query = query.clone();
        self.catalog_error.clear();
        self.send(Request::Catalog(query), cx);
        cx.notify();
    }

    fn start(&mut self, request: Request, cx: &mut Context<Self>) {
        if self.action_pending() || self.review.is_some() {
            return;
        }
        self.message.clear();
        self.error.clear();
        if matches!(request, Request::Preview(Change::Undo)) {
            self.review = Some(Review {
                change: Change::Undo,
                result: Value::Null,
            });
        } else {
            self.send(request, cx);
        }
        cx.notify();
    }

    fn catalog_install(&mut self, id: &str, cx: &mut Context<Self>) {
        match model::catalog_install(id) {
            Ok(change) => self.start(Request::Preview(change), cx),
            Err(error) => {
                self.error = error;
                cx.notify();
            }
        }
    }

    fn catalog_update(&mut self, id: &str, cx: &mut Context<Self>) {
        self.start(Request::Preview(Change::Update(Some(id.into()))), cx);
    }

    fn trust(&mut self, id: &str, cx: &mut Context<Self>) {
        self.start(Request::Trust(id.into()), cx);
    }

    fn build_runtime(&mut self, cx: &mut Context<Self>) {
        if self.action_pending() || self.review.is_some() {
            return;
        }
        self.runtime_error.clear();
        self.runtime_step = "Starting build…".into();
        self.runtime_detail.clear();
        self.start(Request::BuildRuntime, cx);
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        if self.action_pending() || self.review.is_some() {
            return;
        }
        let source = self.source.read(cx).text().unwrap_or_default();
        let id = self.id.read(cx).text().unwrap_or_default();
        match Request::add(&self.folder, &source, &id) {
            Ok(request) => self.start(request, cx),
            Err(e) => {
                self.error = e;
                cx.notify();
            }
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if !self.action_pending()
            && let Some(review) = self.review.take()
        {
            self.send(Request::confirm(review.change), cx);
            cx.notify();
        }
    }

    pub(crate) fn receive(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.pending.remove(&token) else {
            return;
        };
        if let Request::Panel(call) = &request
            && !self.panels.accepts(call, token, &self.folder)
        {
            if call.is_edit() {
                self.board_failed(&call.name());
            }
            cx.notify();
            return;
        }
        let edit = match &request {
            Request::Panel(call) if call.is_edit() => Some(call.name()),
            _ => None,
        };
        match request {
            Request::BuildRuntime | Request::RuntimeStatus(_) => {
                let expected = match &request {
                    Request::RuntimeStatus(id) => Some(*id),
                    _ => None,
                };
                match result.and_then(|value| model::runtime_progress(&value, expected)) {
                    Ok(model::RuntimeProgress::Running { id, step, detail }) => {
                        self.runtime_job = Some(id);
                        self.runtime_step = step;
                        self.runtime_detail = detail;
                        self.schedule_runtime_poll(id, cx);
                    }
                    Ok(model::RuntimeProgress::Complete(message)) => {
                        self.runtime_job = None;
                        self.runtime_step.clear();
                        self.runtime_detail.clear();
                        self.runtime_error.clear();
                        self.message = message;
                        self.refresh(cx);
                    }
                    Ok(model::RuntimeProgress::Failed(error)) | Err(error) => {
                        self.runtime_job = None;
                        self.runtime_step.clear();
                        self.runtime_detail.clear();
                        model::keep_runtime_error(&mut self.runtime_error, error);
                    }
                }
            }
            Request::Catalog(query) => {
                if query == self.catalog_query {
                    match result {
                        Ok(value) => {
                            self.catalog = model::Catalog::parse(&value);
                            self.catalog_error.clear();
                            if let Some(id) = self.selected.as_deref()
                                && self.catalog.find(id).is_none()
                            {
                                self.selected = None;
                            }
                        }
                        Err(error) => self.catalog_error = model::catalog_error(&error),
                    }
                }
            }
            request => {
                let outcome = result.and_then(|value| {
                    match request {
                        Request::List => {
                            self.listing = value;
                            if matches!(self.page, Page::Data | Page::Panels) {
                                cx.emit(Action::ShowData);
                            }
                        }
                        Request::Create(plugin) => self.created(plugin, &value, cx)?,
                        Request::Panel(call) if call.apply.is_some() => {
                            self.message = format!("Applied to {}.", text(&value["applied"]));
                            cx.emit(Action::ShowData);
                        }
                        Request::Panel(call) => {
                            self.panels.answered(&call, token, &value)?;
                            self.board_answer(&call, &value, cx)?;
                            if !call.is_scene() {
                                self.message = format!("Completed {}.", call.name());
                            }
                            cx.emit(Action::ShowData);
                        }
                        Request::Record(change) => {
                            self.message = change.message();
                            cx.emit(Action::ShowData);
                        }
                        Request::Check => self.check = value,
                        Request::Commands => self.commands = value["commands"].clone(),
                        Request::Diagnostics => self.diagnostics = model::diagnostics(&value),
                        Request::Trust(id) => {
                            self.message = format!("Trusted {id}.");
                            self.refresh(cx);
                        }
                        Request::Inspect { path, confirm } => {
                            self.send(model::inspected(&self.folder, path, value, confirm)?, cx)
                        }
                        Request::Preview(change) => {
                            if value["dryRun"] != true || !value["changes"].is_array() {
                                return Err(
                                    "Could not read the package preview. Refresh and try again."
                                        .into(),
                                );
                            }
                            self.review = Some(Review {
                                change,
                                result: value,
                            });
                        }
                        Request::WriteText { board, path, .. } => self.board_saved(&board, &path),
                        Request::Solid(save) => self.solid_saved(&save, cx),
                        Request::Apply(_) => {
                            self.message = model::changes(&value).join("\n");
                            self.page = Page::Installed;
                            self.refresh(cx);
                        }
                        Request::Catalog(_) | Request::BuildRuntime | Request::RuntimeStatus(_) => {
                        }
                    }
                    Ok(())
                });
                if let Err(error) = outcome {
                    if let Some(key) = edit {
                        self.board_failed(&key);
                    }
                    if !self.error.is_empty() {
                        self.error.push('\n');
                    }
                    self.error.push_str(&error);
                }
            }
        }
        cx.notify();
    }

    fn browse(&mut self, parent: bool, cx: &mut Context<Self>) {
        let page = self.page;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                if parent {
                    "Choose a parent folder"
                } else {
                    "Choose a plugin package folder"
                }
                .into(),
            ),
        });
        cx.spawn(async move |form, cx| {
            let result = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|v| v.map_err(|e| e.to_string()));
            let _ = form.update(cx, |this, cx| {
                if this.page != page || this.review.is_some() || this.action_pending() {
                    return;
                }
                match result {
                    Ok(Some(mut paths)) => {
                        if let Some(path) = paths.pop() {
                            if let Some(path) = path.to_str() {
                                if parent {
                                    this.draft
                                        .parent
                                        .update(cx, |field, cx| field.set_text(path, cx));
                                } else {
                                    this.source.update(cx, |field, cx| field.set_text(path, cx));
                                    this.id.update(cx, |field, cx| field.set_text("", cx));
                                }
                                this.error.clear();
                            } else {
                                this.error = "Choose a folder with a UTF-8 path.".into();
                            }
                        }
                    }
                    Ok(None) => return,
                    Err(e) => this.error = e,
                }
                cx.notify();
            });
        })
        .detach();
    }
}

mod view;
