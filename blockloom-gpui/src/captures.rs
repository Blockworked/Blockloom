//! The Captures panel: photos, depth maps and scans of a real place, what
//! they come to, and putting that in the scene. Its author marks the photos,
//! says how big things are, puts right what came out wrong, adds what nobody
//! saw and says what each piece is for.
mod form;
mod pages;
mod stage;

use crate::{
    Editor, frame,
    workspace::{PanelId, tool_with_id},
};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Combo, Control, Field as TextField};
use form::{Field, Kind, Pick, Row, text};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
pub(crate) use stage::picture_of;
use stage::{Stage, Tool};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::rc::Rc;

/// Narrower than this, the picture goes above the rest.
const WIDE: f64 = 900.;

/// A command for the project, and what its answer is for.
pub(super) struct Ask {
    cmd: &'static str,
    args: Value,
    token: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Shots,
    Pieces,
    Check,
    Adopt,
}

/// What an answer is for.
#[derive(Clone, Debug, PartialEq)]
enum Wait {
    List,
    Made,
    Read(String),
    Edit,
    Files,
    /// Any other change of the capture.
    Change,
    Work(String),
    View,
    Check,
    Plan,
    Adopt,
    Try,
    /// Something that is only told, in these words when it works.
    Tell(&'static str),
}

struct Input {
    control: Entity<StitchControl>,
    owner: String,
    value: String,
}

pub(super) struct CapturesPanel {
    kit: Rc<Kit>,
    focus: FocusHandle,
    width: f64,
    shown: bool,
    page: Page,
    project: String,
    /// How often any capture changed, as last seen.
    moved: u64,
    all: Vec<Value>,
    open: Option<String>,
    /// The open capture as last read, and its revision.
    read: Value,
    revision: u64,
    /// Changes that wait for the one on its way.
    queue: VecDeque<Value>,
    /// What it came to when it was last worked out.
    report: Value,
    check: Value,
    walks: Value,
    plan: Value,
    /// Pieces to make anew though somebody changed or deleted them.
    again: BTreeSet<String>,
    pick: Pick,
    /// The actors its pieces became, and what is selected in the scene.
    made: HashMap<String, String>,
    receipts: HashMap<String, HashMap<String, String>>,
    machine: Option<String>,
    selected: String,
    running: bool,
    /// What the files that come in next are like.
    wish: HashMap<String, String>,
    picking: bool,
    /// Whether deleting it was asked for once already.
    sure: bool,
    stage: Stage,
    inputs: HashMap<String, Input>,
    waits: HashMap<u64, Wait>,
    next: u64,
    refused: Option<String>,
    told: Option<String>,
}

impl EventEmitter<Ask> for CapturesPanel {}

impl Editor {
    pub(crate) fn ensure_captures(&mut self, cx: &mut Context<Self>) -> Entity<CapturesPanel> {
        if let Some(panel) = &self.captures {
            return panel.clone();
        }
        let panel = cx.new(|cx| CapturesPanel::new(self.kit.clone(), cx));
        cx.subscribe(&panel, move |this, source, ask: &Ask, cx| {
            if this.captures.as_ref() == Some(&source) {
                let mut args = ask.args.clone();
                if let Some(token) = ask.token {
                    args["_captures"] = token.into();
                }
                this.request(ask.cmd, args, cx);
            }
        })
        .detach();
        self.captures = Some(panel.clone());
        self.sync_captures(cx);
        panel
    }

    /// Opens the capture an actor came from, wherever the panel is.
    pub(super) fn open_capture(
        &mut self,
        capture: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.ensure_captures(cx);
        self.reveal_dock_panel(PanelId::Captures, window, cx);
        panel.update(cx, |panel, cx| {
            panel.show(Some(capture), cx);
            panel.go(Page::Pieces, cx);
        });
    }

    pub(super) fn sync_captures(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.captures {
            panel.update(cx, |panel, cx| panel.sync(&self.state, cx));
        }
    }

    /// Nothing is read or worked out while the panel is out of sight.
    pub(super) fn show_captures(&mut self, cx: &mut Context<Self>) {
        let shown = self.panel_visible_anywhere(&PanelId::Captures);
        if let Some(panel) = &self.captures
            && panel.read(cx).shown != shown
        {
            panel.update(cx, |panel, cx| {
                panel.shown = shown;
                panel.refresh(cx);
            });
        }
    }

    pub(super) fn captures_reply(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &self.captures {
            panel.update(cx, |panel, cx| panel.answer(token, result, cx));
        }
    }
}

impl CapturesPanel {
    fn new(kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        Self {
            kit,
            focus: cx.focus_handle(),
            width: 0.,
            shown: false,
            page: Page::Shots,
            project: String::new(),
            moved: 0,
            all: vec![],
            open: None,
            read: Value::Null,
            revision: 0,
            queue: VecDeque::new(),
            report: Value::Null,
            check: Value::Null,
            walks: Value::Null,
            plan: Value::Null,
            again: BTreeSet::new(),
            pick: Pick::Whole,
            made: HashMap::new(),
            receipts: HashMap::new(),
            machine: None,
            selected: String::new(),
            running: false,
            wish: HashMap::new(),
            picking: false,
            sure: false,
            stage: Stage::default(),
            inputs: HashMap::new(),
            waits: HashMap::new(),
            next: 1,
            refused: None,
            told: None,
        }
    }

    // ── What the project says ───────────────────────────────────────────

    pub(super) fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        let project = text(&state["project_path"]);
        if self.project != project {
            self.project = project;
            self.all.clear();
            self.show(None, cx);
            self.moved = u64::MAX;
        }
        let actors = state["project"]["actors"].as_array();
        let (mut receipts, mut machine) = (HashMap::new(), None);
        for actor in actors.into_iter().flatten() {
            for c in actor["components"].as_array().into_iter().flatten() {
                match c["component"].as_str() {
                    Some("Captured") => {
                        let own = &c["captured"];
                        let all = own["made"].as_array().into_iter().flatten();
                        let all = all.map(|m| (text(&m["key"]), text(&m["actor"])));
                        receipts.insert(text(&own["capture"]), all.collect());
                    }
                    Some("Machine") if machine.is_none() => machine = Some(text(&actor["id"])),
                    _ => {}
                }
            }
        }
        (self.receipts, self.machine) = (receipts, machine);
        self.whose(cx);
        let selected = text(&state["selected_actor"]);
        if self.selected != selected {
            self.selected = selected;
            // Picking a piece in the scene picks it here.
            let piece = self.made.iter().find(|(_, actor)| **actor == self.selected);
            let piece = piece.map(|(key, _)| Pick::Piece(key.clone()));
            if let Some(piece) = piece.filter(|p| *p != self.pick && self.page == Page::Pieces) {
                self.take(piece, false, cx);
            }
        }
        let running = state["running"] == true;
        if self.running != running {
            self.running = running;
            cx.notify();
        }
        let moved = state["captures_moved"].as_u64().unwrap_or_default();
        if self.moved != moved {
            self.moved = moved;
            self.refresh(cx);
        }
    }

    /// Looks up which actors came from the open capture.
    fn whose(&mut self, cx: &mut Context<Self>) {
        let own = self.open.as_ref().and_then(|open| self.receipts.get(open));
        let made = own.cloned().unwrap_or_default();
        if self.made != made {
            self.made = made;
            self.plan = Value::Null;
            cx.notify();
        }
    }

    /// Reads everything anew.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.shown {
            return;
        }
        if !self.waiting(|w| *w == Wait::List) {
            self.ask("list_captures", json!({}), Some(Wait::List), cx);
        }
        self.read_again(cx);
    }

    fn read_again(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.open.clone().filter(|_| self.shown) {
            let wait = Wait::Read(open);
            self.ask_open("read_capture", json!({}), Some(wait), cx);
        }
    }

    fn show(&mut self, capture: Option<String>, cx: &mut Context<Self>) {
        if self.open == capture {
            return;
        }
        self.open = capture;
        self.sure = false;
        (self.read, self.report) = (Value::Null, Value::Null);
        (self.check, self.walks, self.plan) = (Value::Null, Value::Null, Value::Null);
        self.again.clear();
        self.queue.clear();
        self.inputs.clear();
        self.pick = Pick::Whole;
        self.stage.clear(cx);
        (self.refused, self.told) = (None, None);
        self.whose(cx);
        self.read_again(cx);
        cx.notify();
    }

    pub(super) fn set_width(&mut self, width: f64, cx: &mut Context<Self>) {
        if (self.width - width).abs() >= 1. {
            self.width = width;
            cx.notify();
        }
    }

    pub(super) fn set_kit(&mut self, kit: Rc<Kit>, cx: &mut Context<Self>) {
        self.kit = kit;
        self.inputs.clear();
        cx.notify();
    }

    pub(super) fn editing(&self, window: &Window, cx: &App) -> bool {
        self.inputs
            .values()
            .any(|input| input.control.focus_handle(cx).is_focused(window))
    }

    // ── Asking and being answered ───────────────────────────────────────

    fn ask(&mut self, cmd: &'static str, args: Value, wait: Option<Wait>, cx: &mut Context<Self>) {
        let token = wait.map(|wait| {
            self.next += 1;
            self.waits.insert(self.next, wait);
            self.next
        });
        cx.emit(Ask { cmd, args, token });
        cx.notify();
    }

    /// Asks something about the open capture.
    fn ask_open(
        &mut self,
        cmd: &'static str,
        mut args: Value,
        wait: Option<Wait>,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = &self.open {
            args["capture"] = json!(open);
            self.ask(cmd, args, wait, cx);
        }
    }

    fn waiting(&self, wait: impl Fn(&Wait) -> bool) -> bool {
        self.waits.values().any(wait)
    }

    /// Whether what it came to is of the capture as it stands.
    fn fresh(&self) -> bool {
        !self.report.is_null() && self.report["revision"] == self.read["revision"]
    }

    fn work(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self
            .open
            .clone()
            .filter(|_| !self.waiting(|w| matches!(w, Wait::Work(_))))
        {
            self.finish_fields(cx);
            self.ask_open("work_out_capture", json!({}), Some(Wait::Work(open)), cx);
        }
    }

    /// Asks for whatever the open page needs and doesn't have.
    fn follow(&mut self, cx: &mut Context<Self>) {
        if self.read.is_null() || !self.shown {
            return;
        }
        if self.page != Page::Shots && !self.fresh() {
            // What was decided is laid over what was worked out in no time.
            if self.read["workedOut"] == true {
                self.work(cx);
            }
            return;
        }
        match self.page {
            Page::Shots | Page::Pieces => self.look_again(cx),
            Page::Check if self.check.is_null() && !self.waiting(|w| *w == Wait::Check) => {
                self.ask_open("check_capture", json!({}), Some(Wait::Check), cx);
            }
            Page::Adopt if self.plan.is_null() && !self.waiting(|w| *w == Wait::Plan) => {
                let args = json!({
                    "revision": self.read["revision"],
                    "again": self.again,
                    "plan": true,
                });
                self.ask_open("adopt_capture", args, Some(Wait::Plan), cx);
            }
            _ => {}
        }
    }

    fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        if self.page != page {
            self.page = page;
            self.inputs.clear();
            (self.refused, self.told) = (None, None);
            self.stage.tool = Tool::Look;
            self.pick = match (page, &self.pick) {
                (Page::Shots, Pick::Shot(_) | Pick::Mark(_)) | (Page::Pieces, Pick::Piece(_)) => {
                    self.pick.clone()
                }
                (Page::Pieces, _) => self.first_piece(),
                _ => Pick::Whole,
            };
        }
        self.follow(cx);
        cx.notify();
    }

    fn first_piece(&self) -> Pick {
        let first = self.report["pieces"].get(0).map(|p| text(&p["id"]));
        first.map_or(Pick::Whole, Pick::Piece)
    }

    pub(super) fn answer(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(wait) = self.waits.remove(&token) else {
            return;
        };
        cx.notify();
        let answer = match (&wait, result) {
            (_, Ok(answer)) => answer,
            (wait, Err(why)) => {
                self.refused = Some(why);
                match wait {
                    Wait::Edit => {
                        self.queue.clear();
                        self.read_again(cx);
                    }
                    Wait::View => self.stage.failed(),
                    Wait::Check => self.check = json!({}),
                    Wait::Plan => self.plan = json!({}),
                    _ => {}
                }
                return;
            }
        };
        match wait {
            Wait::List => {
                self.all = answer["captures"].as_array().cloned().unwrap_or_default();
                let there = |path: &str| self.all.iter().any(|c| c["capture"] == path);
                if !self.open.as_deref().is_some_and(there) {
                    let first = self.all.first().map(|c| text(&c["capture"]));
                    self.show(first, cx);
                }
            }
            Wait::Made => {
                self.show(Some(text(&answer["capture"])), cx);
                self.go(Page::Shots, cx);
            }
            Wait::Read(of) => {
                if self.open.as_ref() != Some(&of) {
                    return;
                }
                let before = std::mem::replace(&mut self.read, answer);
                if before["revision"] != self.read["revision"] {
                    self.check = Value::Null;
                    self.walks = Value::Null;
                    self.plan = Value::Null;
                }
                if !self.waiting(|w| *w == Wait::Edit) {
                    self.revision = self.read["revision"].as_u64().unwrap_or_default();
                }
                self.settle();
                self.follow(cx);
            }
            Wait::Edit => {
                self.revision = answer["revision"].as_u64().unwrap_or(self.revision);
                self.send(cx);
            }
            Wait::Files => {
                let told = answer["added"].as_array().into_iter().flatten();
                let told: Vec<String> = told.map(text).collect();
                self.told = Some(match told.len() {
                    0..=3 => told.join(". "),
                    n => format!("{n} files came in. {}", told.last().map_or("", |t| t)),
                });
            }
            Wait::Change => {}
            Wait::Work(of) => {
                if self.open.as_ref() == Some(&of) {
                    self.report = answer;
                    if self.pick == Pick::Whole && self.page == Page::Pieces {
                        self.pick = self.first_piece();
                    }
                    self.settle();
                    self.follow(cx);
                }
            }
            Wait::View => self.seen(&answer, cx),
            Wait::Check => self.check = answer,
            Wait::Plan => self.plan = answer,
            Wait::Adopt => {
                self.again.clear();
                self.plan = Value::Null;
                self.told = Some(format!("Done: {}.", text(&answer["summary"])));
                self.follow(cx);
            }
            Wait::Try => self.walks = answer["walks"].clone(),
            Wait::Tell(what) => {
                self.told = Some(match answer["file"].as_str() {
                    Some(file) => format!("{what} {file}"),
                    None => what.into(),
                });
            }
        }
    }

    /// Lets go of what is no longer there.
    fn settle(&mut self) {
        let doc = &self.read["document"];
        let there = match &self.pick {
            Pick::Whole => true,
            Pick::Shot(id) => form::at(doc, "shots", id).is_some(),
            Pick::Mark(id) => form::at(doc, "marks", id).is_some(),
            Pick::Piece(id) => {
                let mut all = self.report["pieces"].as_array().into_iter().flatten();
                self.report.is_null() || all.any(|p| p["id"] == id.as_str())
            }
        };
        if !there {
            self.pick = match self.page {
                Page::Pieces => self.first_piece(),
                _ => Pick::Whole,
            };
        }
    }

    // ── Changing the document ───────────────────────────────────────────

    /// Lays a change over the capture's document, after any still on its way.
    fn change(&mut self, change: Value, cx: &mut Context<Self>) {
        (self.refused, self.told) = (None, None);
        self.queue.push_back(change);
        self.send(cx);
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if self.waiting(|w| *w == Wait::Edit) {
            return;
        }
        if let Some(change) = self.queue.pop_front() {
            let args = json!({"change": change, "revision": self.revision});
            self.ask_open("edit_capture", args, Some(Wait::Edit), cx);
        }
    }

    fn rows(&self) -> Vec<Row> {
        match self.read.is_null() {
            true => vec![],
            false => form::rows(&self.read, &self.report, &self.pick),
        }
    }

    /// Picks something. From here it is selected in the scene as well.
    fn take(&mut self, pick: Pick, select: bool, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        self.sure = false;
        if self.pick == pick {
            return;
        }
        if let Pick::Piece(id) = &pick
            && let Some(actor) = self.made.get(id).filter(|_| select)
        {
            self.selected = actor.clone();
            self.ask("select_actor", json!({"actorId": actor}), None, cx);
        }
        self.pick = pick;
        self.inputs.clear();
        self.look_again(cx);
        cx.notify();
    }

    /// Writes any field still being typed in.
    fn finish_fields(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<_> = self.inputs.keys().cloned().collect();
        keys.iter().for_each(|path| self.finish_field(path, cx));
    }

    fn finish_field(&mut self, path: &str, cx: &mut Context<Self>) {
        let owner = self.owner();
        let Some(input) = self.inputs.get_mut(path) else {
            return;
        };
        let Some(raw) = input.control.read(cx).text() else {
            return;
        };
        if raw == input.value || input.owner != owner {
            return;
        }
        // It holds this until the capture is read again.
        input.value.clone_from(&raw);
        self.put(path, &raw, cx);
    }

    fn owner(&self) -> String {
        format!("{:?} {:?}", self.open, self.pick)
    }

    fn put(&mut self, path: &str, raw: &str, cx: &mut Context<Self>) {
        if let Some(own) = path.strip_prefix("wish:") {
            self.wish.insert(own.into(), raw.trim().into());
            return;
        }
        let rows = self.rows();
        let Some(field) = form::fields(&rows).find(|f| f.path == path) else {
            return;
        };
        match form::write(&self.read["document"], field, raw) {
            Ok(change) => self.change(change, cx),
            Err(why) => {
                self.inputs.remove(path);
                self.refused = Some(why);
                cx.notify();
            }
        }
    }

    /// Copies files somebody picks into the capture.
    fn bring(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let mut about = json!({});
        for (key, raw) in self.wish.iter().filter(|(_, raw)| !raw.is_empty()) {
            let Ok(n) = raw.replace(',', ".").parse::<f64>() else {
                self.refused = Some(format!("{raw} is no number: write one such as 0.001"));
                cx.notify();
                return;
            };
            about[key] = json!(n);
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Bring in".into()),
        });
        self.picking = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let paths = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = this.update(cx, |p, cx| {
                p.picking = false;
                match paths {
                    Ok(Some(paths)) if !paths.is_empty() => p.ask_open(
                        "add_capture_files",
                        json!({"files": paths, "about": about}),
                        Some(Wait::Files),
                        cx,
                    ),
                    Err(e) => p.refused = Some(format!("Couldn't select files: {e}")),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Controls ────────────────────────────────────────────────────────

    fn labeled(&self, label: SharedString, control: impl IntoElement) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(26.))
            .gap_2()
            .child(
                div()
                    .w(px(118.))
                    .flex_none()
                    .text_color(self.kit.c("textDim"))
                    .child(label),
            )
            .child(control)
    }

    fn field(
        &mut self,
        field: &Field,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = field.label;
        match &field.kind {
            Kind::Toggle => {
                let on = field.value == "true";
                let path = field.path.clone();
                self.mark(path.clone(), label, on, cx, move |this, cx| {
                    this.put(&path, if on { "false" } else { "true" }, cx);
                })
                .into_any_element()
            }
            Kind::Choice(options) => self
                .combo(
                    &field.path,
                    label,
                    &field.value,
                    options.clone(),
                    width,
                    window,
                    cx,
                )
                .into_any_element(),
            _ => self
                .input(
                    &field.path,
                    label,
                    &field.value,
                    &field.empty,
                    width,
                    window,
                    cx,
                )
                .into_any_element(),
        }
    }

    fn mark(
        &self,
        id: String,
        label: &'static str,
        on: bool,
        cx: &Context<Self>,
        flip: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let accent = self.kit.c("accent");
        div()
            .id(SharedString::from(id))
            .role(Role::CheckBox)
            .aria_label(label)
            .tab_index(0)
            .cursor_pointer()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(18.))
            .rounded(px(4.))
            .border_1()
            .border_color(if on { accent } else { self.kit.c("textDim") })
            .when(on, |d| {
                d.bg(accent)
                    .child(frame::icon(&self.kit, "check", 12., "window"))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.finish_fields(cx);
                flip(this, cx);
            }))
    }

    #[allow(clippy::too_many_arguments)]
    fn input(
        &mut self,
        path: &str,
        label: &'static str,
        value: &str,
        empty: &str,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let (kit, owner) = (self.kit.clone(), self.owner());
        let key = path.to_string();
        let mut new = false;
        let input = self.inputs.entry(key.clone()).or_insert_with(|| {
            new = true;
            let control = cx.new(|cx| {
                let mut field = StitchControl::new(
                    Control::Field(TextField {
                        enabled: true,
                        font_size: Some(12.),
                        placeholder_text: empty.into(),
                        ..Default::default()
                    }),
                    kit,
                    window,
                    cx,
                );
                field.size = Some((width.into(), 26.));
                field.set_accessible_name(Some(label.into()), cx);
                field
            });
            cx.subscribe_in(
                &control,
                window,
                move |this, _, event: &ControlEvent, window, cx| {
                    if matches!(
                        event,
                        ControlEvent::Accepted | ControlEvent::EditingFinished
                    ) {
                        this.finish_field(&key, cx);
                    }
                    if matches!(event, ControlEvent::Accepted) {
                        this.focus.focus(window, cx);
                    }
                },
            )
            .detach();
            Input {
                control,
                owner: owner.clone(),
                value: String::new(),
            }
        });
        // What was written is on its way: don't put the old one back.
        let sent = self
            .waits
            .values()
            .any(|w| matches!(w, Wait::Edit | Wait::Read(_)));
        if input.owner != owner || (input.value != value && (new || !sent)) {
            input.owner = owner;
            input.value = value.into();
            input
                .control
                .update(cx, |field, cx| field.set_text(&input.value, cx));
        }
        input.control.clone()
    }

    /// A list to choose from. What was chosen goes to [`Self::chosen`].
    #[allow(clippy::too_many_arguments)]
    fn combo(
        &mut self,
        path: &str,
        label: &str,
        value: &str,
        mut options: form::Options,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let at = options.iter().position(|(v, _)| v == value);
        let index = at.unwrap_or_else(|| {
            options.push((value.into(), format!("{value} (missing)")));
            options.len() - 1
        });
        let next = Combo {
            enabled: true,
            model: options.iter().map(|(_, label)| label.clone()).collect(),
            current_index: index,
            font_size: Some(12.),
            ..Default::default()
        };
        let (kit, owner) = (self.kit.clone(), self.owner());
        let key = path.to_string();
        let input = self.inputs.entry(key.clone()).or_insert_with(|| {
            let control = cx.new(|cx| {
                let mut view = StitchControl::new(Control::Combo(next.clone()), kit, window, cx);
                view.set_accessible_name(Some(label.into()), cx);
                view.size = Some((width.into(), 26.));
                view
            });
            cx.subscribe(&control, move |this, _, event: &ControlEvent, cx| {
                if let ControlEvent::Selected(index) = event {
                    this.chosen(&key, *index, cx);
                }
            })
            .detach();
            Input {
                control,
                owner: owner.clone(),
                value: String::new(),
            }
        });
        input.owner = owner;
        let stale = matches!(&input.control.read(cx).control, Control::Combo(old)
            if old.model != next.model || old.current_index != next.current_index);
        if stale {
            input.control.update(cx, |view, cx| {
                view.control = Control::Combo(next);
                cx.notify();
            });
        }
        input.control.clone()
    }

    /// Acts on the choice `index` of the list at `path`.
    fn chosen(&mut self, path: &str, index: usize, cx: &mut Context<Self>) {
        let nth = |options: &form::Options| options.get(index).map(|(value, _)| value.clone());
        match path {
            "open" => {
                if let Some(path) = nth(&self.captures()) {
                    self.finish_fields(cx);
                    self.show(Some(path), cx);
                }
            }
            "mode" => {
                if let Some(mode) = nth(&stage::modes()) {
                    self.stage.look.mode = mode;
                    self.look_again(cx);
                }
            }
            "from" => {
                if let Some(shot) = nth(&self.viewpoints()) {
                    self.stage.look.shot = Some(shot).filter(|s| !s.is_empty());
                    self.look_again(cx);
                }
            }
            "same" => {
                let like = self.likes();
                if let (Pick::Piece(piece), Some(was)) = (self.pick.clone(), nth(&like))
                    && index > 0
                {
                    let was = Some(was).filter(|w| *w != piece);
                    let args = json!({"piece": piece, "was": was});
                    self.ask_open("same_capture_piece", args, Some(Wait::Change), cx);
                }
            }
            _ => {
                let rows = self.rows();
                let field = form::fields(&rows).find(|f| f.path == path);
                if let Some(Kind::Choice(options)) = field.map(|f| f.kind.clone())
                    && let Some(value) = nth(&options)
                {
                    self.put(path, &value, cx);
                }
            }
        }
        cx.notify();
    }

    fn captures(&self) -> form::Options {
        let all = self.all.iter();
        all.map(|c| (text(&c["capture"]), form::title(&c["name"], &c["capture"])))
            .collect()
    }

    /// Which piece of before the picked one is, when it could be more.
    fn likes(&self) -> form::Options {
        let Pick::Piece(id) = &self.pick else {
            return vec![];
        };
        let mut all = self.report["pieces"].as_array().into_iter().flatten();
        let own = all.find(|p| p["id"] == id.as_str());
        let Some(like) = own.and_then(|p| p["unsure"].as_array()) else {
            return vec![];
        };
        let mut out = vec![(String::new(), "Say which it is".to_string())];
        let decisions = &self.read["document"]["decisions"];
        out.extend(like.iter().map(|w| {
            let name = form::title(&decisions[w.as_str().unwrap_or_default()]["name"], w);
            (text(w), format!("The {name} of before"))
        }));
        out.push((id.clone(), "Something new".into()));
        out
    }

    fn button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        glyph: &str,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        tool_with_id(&self.kit, id, label, glyph, false, true)
            .tab_index(0)
            .bg(self.kit.c("panelRaised"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                run(this, cx);
            }))
    }

    fn head(&self, text: impl Into<SharedString>) -> Div {
        div()
            .flex_none()
            .pt_1p5()
            .text_color(self.kit.c("textDim"))
            .child(text.into())
    }

    fn line(&self, text: impl Into<SharedString>, tone: &str) -> Div {
        div()
            .flex_none()
            .text_color(self.kit.c(tone))
            .child(text.into())
    }
}

impl Focusable for CapturesPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
