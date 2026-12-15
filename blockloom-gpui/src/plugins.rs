//! Manage packages in the open project through the same transactions as Qt.
mod create;
mod model;
mod panels;
mod records;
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
use serde_json::Value;
use std::{
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

enum Action {
    ShowData,
    Close,
    Request(&'static str, Value),
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Installed,
    Data,
    Panels,
    Add,
    New,
    Diagnostics,
}

struct Review {
    change: Change,
    result: Value,
}

pub(crate) struct Plugins {
    kit: Rc<Kit>,
    folder: PathBuf,
    records: records::Records,
    panels: panels::Panels,
    draft: create::Draft,
    source: Entity<StitchControl>,
    id: Entity<StitchControl>,
    page: Page,
    pending: HashMap<u64, Request>,
    listing: Value,
    check: Value,
    commands: Value,
    diagnostics: Vec<String>,
    review: Option<Review>,
    error: String,
    message: String,
}

impl EventEmitter<Action> for Plugins {}

fn tagged(pending: &mut HashMap<u64, Request>, request: Request) -> (&'static str, Value) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    let (command, mut args) = request.command();
    args["_plugins"] = token.into();
    pending.insert(token, request);
    (command, args)
}

impl Editor {
    pub(super) fn open_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.state["project"].is_null() {
            return;
        }
        let width = (f64::from(window.viewport_size().width) - 2. * frame::inset(window) - 32.)
            .clamp(420., 700.);
        let height = (f64::from(window.viewport_size().height) - 2. * frame::inset(window) - 132.)
            .clamp(200., 530.);
        let body = cx.new(|cx| Plugins::new(self, width - 44., window, cx));
        let dialog = Dialog {
            title: "Plugins".into(),
            width,
            show_close: false,
            content_height: height,
            buttons: vec![],
        };
        let view = cx
            .new(|cx| StitchDialog::new(self.kit.clone(), dialog, body.clone().into(), window, cx));
        let view_id = view.entity_id();
        cx.subscribe_in(
            &body,
            window,
            move |this, body, action: &Action, window, cx| {
                if this
                    .modal
                    .as_ref()
                    .is_none_or(|modal| modal.view.entity_id() != view_id)
                {
                    return;
                }
                match action {
                    Action::Close => this.dismiss_dialog(window, cx),
                    Action::ShowData => body.update(cx, |panel, cx| {
                        panel.load_data(&this.state, cx);
                        if panel.page == Page::Panels {
                            panel.load_panels(&this.state, cx);
                        }
                    }),
                    Action::Request(name, args) => {
                        if let Some(token) = args["_plugins"].as_u64()
                            && let Some(request) = body.read(cx).pending.get(&token)
                            && !request.current(&this.state)
                        {
                            body.update(cx, |panel, cx| {
                                panel.receive(
                                    token,
                                    Err("Plugin data changed. Refresh and try again.".into()),
                                    cx,
                                )
                            });
                            return;
                        }
                        this.request(name, args.clone(), cx)
                    }
                }
            },
        )
        .detach();
        self.show_dialog(view, Content::Plugins(body.clone()), window, cx);
        body.update(cx, |form, cx| form.refresh(cx));
    }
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
        let draft = create::Draft {
            name: input("Plugin name", width - 8.),
            id: input("Plugin ID, e.g. com.example.health", width - 8.),
            parent: input("Parent folder", width - 110.),
            template: create::Template::Declarative,
        };
        for field in [&source, &id] {
            cx.subscribe(field, |this, _, event: &ControlEvent, cx| {
                if matches!(event, ControlEvent::Accepted)
                    && this.page == Page::Add
                    && this.review.is_none()
                {
                    this.add(cx);
                }
            })
            .detach();
        }
        Self {
            kit,
            records: records::Records::new(width, cx),
            panels: panels::Panels::default(),
            folder: PathBuf::from(text(&editor.state["project_path"])),
            draft,
            source,
            id,
            page: Page::Installed,
            pending: HashMap::new(),
            listing: Value::Null,
            check: Value::Null,
            commands: Value::Null,
            diagnostics: vec![],
            review: None,
            error: String::new(),
            message: String::new(),
        }
    }

    pub(crate) fn applying(&self) -> bool {
        self.pending.values().any(|request| {
            matches!(
                request,
                Request::Apply(_)
                    | Request::Create(_)
                    | Request::Record(_)
                    | Request::Panel(_)
                    | Request::Inspect {
                        confirm: Some(_),
                        ..
                    }
            )
        })
    }

    fn send(&mut self, request: Request, cx: &mut Context<Self>) {
        let (command, args) = tagged(&mut self.pending, request);
        cx.emit(Action::Request(command, args));
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.pending.is_empty() {
            return;
        }
        self.error.clear();
        for request in [
            Request::List,
            Request::Check,
            Request::Commands,
            Request::Diagnostics,
        ] {
            self.send(request, cx);
        }
        cx.notify();
    }

    fn start(&mut self, request: Request, cx: &mut Context<Self>) {
        if !self.pending.is_empty() || self.review.is_some() {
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

    fn add(&mut self, cx: &mut Context<Self>) {
        if !self.pending.is_empty() || self.review.is_some() {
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
        if self.pending.is_empty()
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
        let outcome = result.and_then(|value| {
            match request {
                Request::List => {
                    self.listing = value;
                    if matches!(self.page, Page::Data | Page::Panels) {
                        cx.emit(Action::ShowData);
                    }
                }
                Request::Create(plugin) => self.created(plugin, &value, cx)?,
                Request::Panel(call) => {
                    self.message = format!("Completed {}.", call.name());
                    cx.emit(Action::ShowData);
                }
                Request::Record(change) => {
                    self.message = change.message();
                    cx.emit(Action::ShowData);
                }
                Request::Check => self.check = value,
                Request::Commands => self.commands = value["commands"].clone(),
                Request::Diagnostics => self.diagnostics = model::diagnostics(&value),
                Request::Inspect { path, confirm } => {
                    self.send(model::inspected(&self.folder, path, value, confirm)?, cx)
                }
                Request::Preview(change) => {
                    if value["dryRun"] != true || !value["changes"].is_array() {
                        return Err(
                            "Could not read the package preview. Refresh and try again.".into()
                        );
                    }
                    self.review = Some(Review {
                        change,
                        result: value,
                    });
                }
                Request::Apply(_) => {
                    self.message = model::changes(&value).join("\n");
                    self.page = Page::Installed;
                    self.refresh(cx);
                }
            }
            Ok(())
        });
        if let Err(error) = outcome {
            if !self.error.is_empty() {
                self.error.push('\n');
            }
            self.error.push_str(&error);
        }
        cx.notify();
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        let page = self.page;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                if page == Page::New {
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
                if this.page != page || this.review.is_some() || !this.pending.is_empty() {
                    return;
                }
                match result {
                    Ok(Some(mut paths)) => {
                        if let Some(path) = paths.pop() {
                            if let Some(path) = path.to_str() {
                                if page == Page::New {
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
