//! The script file is its own document. Actor attachments belong to project undo.
mod model;
mod search;
#[cfg(test)]
mod tests;
mod view;
use crate::{Editor, dialogs::Content, frame};
use blockloom_core::script::{complete::Completion, ide::ScriptDiagnostic, lang::Language};
use blockstitch_gpui::{
    controls::{ControlEvent, Kit, StitchControl},
    popups::StitchDialog,
};
use blockstitch_view::{
    controls::{Control, Field},
    popups::Dialog,
};
use gpui::{prelude::*, *};
use model::Target;
pub(crate) use model::dispatch;
use serde_json::{Value, json};
use std::{
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

enum Action {
    Request(&'static str, Value),
    Close,
}

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Save,
    Format,
    Check,
    Lint,
    Ide,
}

#[derive(Clone, Copy, PartialEq)]
enum Intent {
    Close,
    Select(usize),
    New(Language),
    Detach,
    Reload,
}

enum Pending {
    Create,
    Load,
    Remove,
    Move(usize),
    Save(Tool, String),
    Tool(Tool),
    Diagnostics,
    OpenIde,
}

impl Pending {
    fn label(&self) -> &'static str {
        match self {
            Self::Load => "Opening script…",
            Self::Create => "Creating script…",
            Self::Remove | Self::Move(_) => "Updating scripts…",
            Self::Save(..) => "Saving…",
            Self::Tool(Tool::Format) => "Formatting…",
            Self::Tool(Tool::Check) | Self::Diagnostics => "Checking script…",
            Self::Tool(Tool::Lint) => "Running Clippy…",
            _ => "Opening IDE…",
        }
    }
}

fn token() -> u64 {
    static ID: AtomicU64 = AtomicU64::new(1);
    ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) struct Scripts {
    target: Target,
    kit: Rc<Kit>,
    width: f64,
    source: Entity<StitchControl>,
    search: search::Search,
    index: usize,
    saved: Option<String>,
    dirty: bool,
    pending: Option<(u64, Pending)>,
    confirm: Option<Intent>,
    note: String,
    error: String,
    scroll: ScrollHandle,
    focus_editor: bool,
    diagnostics: Vec<ScriptDiagnostic>,
    complete_token: Option<u64>,
    reveal_completion: bool,
    suggestions: Vec<Completion>,
    prefix: Option<std::ops::Range<usize>>,
    selected: usize,
    hover: Option<u64>,
    help: String,
    tool_token: u64,
    toolchain: String,
    /// A guest script's toolchain line; Rust keeps `toolchain`.
    guest_toolchain: Option<String>,
    /// The "New script" language row is showing.
    picking: bool,
}

impl EventEmitter<Action> for Scripts {}

impl Editor {
    pub(super) fn open_scripts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        let Some(target) = Target::selected(&self.state) else {
            self.error = Some("Select an actor before opening scripts.".into());
            cx.notify();
            return;
        };
        let width = (f64::from(window.viewport_size().width) - 2. * frame::inset(window) - 40.)
            .clamp(420., 940.);
        let height = (f64::from(window.viewport_size().height) - 2. * frame::inset(window) - 128.)
            .clamp(240., 620.);
        let title = format!(
            "Scripts - {}",
            target.name.chars().take(32).collect::<String>()
        );
        let body = cx.new(|cx| Scripts::new(target, self.kit.clone(), width - 44., window, cx));
        let spec = Dialog {
            title,
            width,
            content_height: height,
            show_close: true,
            buttons: vec![],
        };
        let view =
            cx.new(|cx| StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx));
        let id = view.entity_id();
        cx.subscribe_in(
            &body,
            window,
            move |this, _, action: &Action, window, cx| {
                if this.modal.as_ref().is_none_or(|m| m.view.entity_id() != id) {
                    return;
                }
                match action {
                    Action::Request(name, args) => this.request(name, args.clone(), cx),
                    Action::Close => this.dismiss_dialog(window, cx),
                }
            },
        )
        .detach();
        self.show_dialog(view, Content::Scripts(body.clone()), window, cx);
        body.update(cx, |s, cx| {
            s.open(cx);
            s.send("script_toolchain", json!({}), s.tool_token, cx);
        });
    }
}

impl Scripts {
    fn new(
        target: Target,
        kit: Rc<Kit>,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let source = cx.new(|cx| {
            let mut field = StitchControl::new(
                Control::Field(Field {
                    enabled: true,
                    multiline: true,
                    no_wrap: true,
                    mono: true,
                    ..Default::default()
                }),
                kit.clone(),
                window,
                cx,
            );
            field.set_accessible_name(Some("Script source".into()), cx);
            field
        });
        cx.subscribe_in(
            &source,
            window,
            |this, _, event: &ControlEvent, window, cx| {
                // The source field drops its selection on blur. Restore the match used to open Find.
                if matches!(event, ControlEvent::EditingFinished)
                    && let Some(range) = this.search.seed.take()
                    && this.search.mode == Some(search::Mode::Find)
                {
                    this.source.update(cx, |field, cx| {
                        field.set_selected_text_range(range, window, cx)
                    });
                }
                if let ControlEvent::Edited(text) = event {
                    this.search.seed = None;
                    this.dirty = this.saved.as_ref().is_some_and(|s| s != text);
                    this.confirm = None;
                    this.error.clear();
                    this.note.clear();
                    this.clear_suggestions();
                    this.diagnostics.clear();
                    this.resize(text, cx);
                    this.reveal(window, cx);
                    cx.notify();
                }
            },
        )
        .detach();
        Self {
            target,
            index: 0,
            search: search::Search::new(&kit, window, cx),
            kit,
            width,
            source,
            saved: None,
            dirty: false,
            pending: None,
            confirm: None,
            note: String::new(),
            error: String::new(),
            scroll: ScrollHandle::new(),
            focus_editor: false,
            diagnostics: vec![],
            complete_token: None,
            reveal_completion: false,
            suggestions: vec![],
            prefix: None,
            selected: 0,
            hover: None,
            help: String::new(),
            tool_token: token(),
            toolchain: String::new(),
            guest_toolchain: None,
            picking: false,
        }
    }

    /// The open script's language; Rust when it names none.
    fn language(&self) -> Language {
        Language::of(self.path()).unwrap_or(Language::Rust)
    }

    fn path(&self) -> &str {
        self.target
            .paths
            .get(self.index)
            .map(String::as_str)
            .unwrap_or_default()
    }

    fn args(&self) -> Value {
        json!({"actorId":self.target.id,"path":self.path()})
    }

    fn send(&self, name: &'static str, mut args: Value, token: u64, cx: &mut Context<Self>) {
        args["_folder"] = self.target.folder.clone().into();
        args["_scripts"] = token.into();
        cx.emit(Action::Request(name, args));
    }

    fn request(&mut self, name: &'static str, args: Value, task: Pending, cx: &mut Context<Self>) {
        let id = token();
        self.pending = Some((id, task));
        self.clear_suggestions();
        self.error.clear();
        self.send(name, args, id, cx);
        cx.notify();
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        self.search.mode = None;
        self.search.seed = None;
        self.error.clear();
        self.note.clear();
        self.dirty = false;
        self.saved = None;
        self.diagnostics.clear();
        self.clear_suggestions();
        self.picking = false;
        let language = self.language();
        self.guest_toolchain = (!language.is_rust()).then(|| match language.available() {
            Ok(()) => format!("{} toolchain found", language.name()),
            Err(missing) => missing,
        });
        if !self.path().is_empty() {
            self.request("read_script", self.args(), Pending::Load, cx);
        }
        cx.notify();
    }

    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        if self.confirm.take().is_some() {
            cx.notify();
            return;
        }
        self.intent(Intent::Close, cx);
    }

    fn intent(&mut self, intent: Intent, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.clear_suggestions();
        if self.dirty || intent == Intent::Detach {
            self.confirm = Some(intent);
            cx.notify();
        } else {
            self.perform(intent, cx);
        }
    }

    fn perform(&mut self, intent: Intent, cx: &mut Context<Self>) {
        self.confirm = None;
        match intent {
            Intent::Close => cx.emit(Action::Close),
            Intent::Select(i) => {
                self.index = i;
                self.open(cx);
            }
            Intent::New(language) => {
                self.picking = false;
                let name = if self.target.paths.is_empty() {
                    "create_script"
                } else {
                    "add_script"
                };
                let args = json!({"actorId":self.target.id,"language":language.extension()});
                self.request(name, args, Pending::Create, cx);
            }
            Intent::Reload => self.open(cx),
            Intent::Detach => self.request("remove_script", self.args(), Pending::Remove, cx),
        }
    }

    fn reorder(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.target.running || index >= self.target.paths.len() {
            return;
        }
        let mut args = self.args();
        args["index"] = index.into();
        self.request("move_script", args, Pending::Move(index), cx);
    }

    fn save(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.confirm.is_some() {
            return;
        }
        self.diagnostics.clear();
        self.error.clear();
        self.note.clear();
        if self.dirty {
            let source = self.source.read(cx).text().unwrap_or_default();
            if let Err(e) = model::editable(&source) {
                self.error = e;
                cx.notify();
                return;
            }
            let mut args = self.args();
            args["_expected"] = json!(self.saved);
            args["source"] = json!(source);
            self.request("write_script", args, Pending::Save(tool, source), cx);
        } else {
            self.run(tool, cx)
        }
    }

    fn run(&mut self, tool: Tool, cx: &mut Context<Self>) {
        let mut args = self.args();
        let name = match tool {
            Tool::Save => {
                self.note = "Saved".into();
                cx.notify();
                return;
            }
            Tool::Check => "check_script",
            Tool::Format => {
                args["_expected"] = json!(self.saved);
                "format_script"
            }
            Tool::Lint => "clippy_script",
            Tool::Ide => {
                args = json!({});
                "sync_script_ide"
            }
        };
        self.request(name, args, Pending::Tool(tool), cx);
    }

    fn loaded(&mut self, text: String, cx: &mut Context<Self>) {
        self.source.update(cx, |field, cx| {
            field.set_text(&text, cx);
            field.home(cx);
        });
        self.scroll.set_offset(Default::default());
        self.resize(&text, cx);
        self.saved = Some(text);
        self.focus_editor = true;
        self.dirty = false;
    }

    pub(crate) fn reply(&mut self, id: u64, result: Result<Value, String>, cx: &mut Context<Self>) {
        if self.tool_token == id {
            if let Ok(v) = result {
                self.toolchain = if v["available"] == false {
                    "Rust unavailable. Install a Rust toolchain to check scripts.".into()
                } else {
                    v["rustc_version"].as_str().unwrap_or_default().to_string()
                };
                cx.notify();
            }
            return;
        }
        if self.complete_token == Some(id) || self.hover == Some(id) {
            self.suggestion_reply(id, result, cx);
            return;
        }
        if !self.pending.as_ref().is_some_and(|(i, _)| *i == id) {
            return;
        }
        let (_, task) = self.pending.take().unwrap();
        if let Err(e) = result.and_then(|value| self.finish(task, value, cx)) {
            self.error = e;
        }
        cx.notify();
    }

    fn finish(
        &mut self,
        task: Pending,
        value: Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let text = || {
            value
                .as_str()
                .map(String::from)
                .ok_or("Unexpected script response. Reopen scripts.")
        };
        match task {
            Pending::Create => {
                let path = text()?;
                self.index = self.target.paths.len();
                self.target.paths.push(path);
                self.open(cx);
            }
            Pending::Move(i) => {
                let path = self.target.paths.remove(self.index);
                self.target.paths.insert(i, path);
                self.index = i;
            }
            Pending::Remove => {
                self.target.paths.remove(self.index);
                self.index = self.index.min(self.target.paths.len().saturating_sub(1));
                self.open(cx)
            }
            Pending::Load => self.loaded(text()?, cx),
            Pending::Save(tool, source) => {
                self.saved = Some(source);
                self.dirty = false;
                self.run(tool, cx);
            }
            Pending::Tool(Tool::Format) => {
                self.loaded(text()?, cx);
                self.note = "Formatted and saved".into();
            }
            Pending::Tool(Tool::Check) => {
                self.note = match value["stage"].as_str() {
                    Some("built") => "Built".into(),
                    _ => value["error"]
                        .as_str()
                        .unwrap_or("Check finished. See the run log for details.")
                        .to_string(),
                };
                self.request("script_diagnostics", self.args(), Pending::Diagnostics, cx);
            }
            Pending::Tool(Tool::Ide) => {
                self.request("open_script_ide", json!({}), Pending::OpenIde, cx)
            }
            Pending::OpenIde => {
                self.note = format!(
                    "Opened {}",
                    value["path"].as_str().unwrap_or("the project in your IDE")
                )
            }
            Pending::Tool(Tool::Lint) | Pending::Diagnostics => {
                self.diagnostics = serde_json::from_value(value).map_err(|e| e.to_string())?;
                if self.diagnostics.is_empty() && self.note.is_empty() {
                    self.note = "No diagnostics returned.".into();
                } else if !self.diagnostics.is_empty() {
                    self.note.clear();
                }
            }
            Pending::Tool(Tool::Save) => unreachable!(),
        }
        Ok(())
    }
}
