//! The Motion panel: an example of how a prop should move, the settings that
//! bring it there as the game itself plays them, and putting one in or
//! turning it down. What was seen is drawn apart from what is made of it,
//! and what the trials leave open is said before anything is put in.
mod clip;
mod graph;
mod pages;
mod side;
mod table;

use crate::{
    Editor, frame,
    workspace::{PanelId, tool_with_id},
};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Combo, Control, Field as TextField};
use clip::Footage;
use gpui::{prelude::*, *};
use graph::Graph;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::Duration;

/// Narrower than this, the graph goes above the rest.
const WIDE: f64 = 860.;

type Options = Vec<(String, String)>;

/// A command for the project, and what its answer is for.
pub(super) struct Ask {
    cmd: &'static str,
    args: Value,
    token: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Example,
    Match,
}

/// What an answer is for.
#[derive(Clone, Debug, PartialEq)]
enum Wait {
    List,
    Made,
    Read(String),
    Edit,
    /// Any other change of the example.
    Change,
    /// A trial that came in, to be shown.
    Trial,
    /// A clip that came in, to be shown.
    Clip,
    /// What came of following one.
    Follow,
    Match(String),
    Progress,
    Try(String),
    Plan,
    Apply,
    Check(String),
    Back,
}

struct Input {
    control: Entity<StitchControl>,
    owner: String,
    value: String,
}

fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A number as somebody would write it.
fn figure(value: &Value) -> String {
    value.as_f64().map_or_else(String::new, |v| {
        let v = (v * 1e5).round() / 1e5;
        format!("{v}")
    })
}

fn number(raw: &str) -> Result<f64, String> {
    let own = raw.trim().replace(',', ".").parse::<f64>();
    own.ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("\"{}\" is no number: write one such as 0.5", raw.trim()))
}

pub(super) struct MotionsPanel {
    kit: Rc<Kit>,
    focus: FocusHandle,
    width: f64,
    shown: bool,
    page: Page,
    project: String,
    /// How often any example changed, as last seen.
    moved: u64,
    /// The project's own revision when the example was last read, as an edit
    /// or an undo elsewhere changes what the prop is set to.
    saved: u64,
    all: Vec<Value>,
    open: Option<String>,
    /// The open example as last read, and its revision.
    read: Value,
    revision: u64,
    /// Changes that wait for the one on its way.
    queue: VecDeque<Value>,
    /// The trial that is shown. Empty is the whole example.
    trial: String,
    /// The clip that is shown, in place of a trial.
    clip: String,
    /// The candidate that is shown.
    pick: String,
    /// Values somebody is trying, by setting, and how they did.
    hand: HashMap<String, String>,
    tried: Value,
    plan: Value,
    checked: Value,
    progress: Value,
    /// Every actor of the scene that could have an example.
    props: Options,
    selected: String,
    running: bool,
    /// How long the next recording is, and what it is for.
    seconds: String,
    sure: bool,
    /// Whether it says what the numbers of a match mean.
    meaning: bool,
    picking: bool,
    graph: Graph,
    footage: Footage,
    inputs: HashMap<String, Input>,
    waits: HashMap<u64, Wait>,
    next: u64,
    refused: Option<String>,
    told: Option<String>,
    ticking: Option<Task<()>>,
}

impl EventEmitter<Ask> for MotionsPanel {}

impl Editor {
    pub(crate) fn ensure_motions(&mut self, cx: &mut Context<Self>) -> Entity<MotionsPanel> {
        if let Some(panel) = &self.motions {
            return panel.clone();
        }
        let panel = cx.new(|cx| MotionsPanel::new(self.kit.clone(), cx));
        cx.subscribe(&panel, move |this, source, ask: &Ask, cx| {
            if this.motions.as_ref() == Some(&source) {
                let mut args = ask.args.clone();
                if let Some(token) = ask.token {
                    args["_motions"] = token.into();
                }
                this.request(ask.cmd, args, cx);
            }
        })
        .detach();
        self.motions = Some(panel.clone());
        self.sync_motions(cx);
        panel
    }

    pub(super) fn sync_motions(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.motions {
            panel.update(cx, |panel, cx| panel.sync(&self.state, cx));
        }
    }

    /// Nothing is read while the panel is out of sight.
    pub(super) fn show_motions(&mut self, cx: &mut Context<Self>) {
        let shown = self.panel_visible_anywhere(&PanelId::Motions);
        if let Some(panel) = &self.motions
            && panel.read(cx).shown != shown
        {
            panel.update(cx, |panel, cx| {
                panel.shown = shown;
                panel.refresh(cx);
            });
        }
    }

    pub(super) fn motions_reply(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &self.motions {
            panel.update(cx, |panel, cx| panel.answer(token, result, cx));
        }
    }
}

impl MotionsPanel {
    fn new(kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        Self {
            kit,
            focus: cx.focus_handle(),
            width: 0.,
            shown: false,
            page: Page::Example,
            project: String::new(),
            moved: 0,
            saved: 0,
            all: vec![],
            open: None,
            read: Value::Null,
            revision: 0,
            queue: VecDeque::new(),
            trial: String::new(),
            clip: String::new(),
            pick: String::new(),
            hand: HashMap::new(),
            tried: Value::Null,
            plan: Value::Null,
            checked: Value::Null,
            progress: Value::Null,
            props: vec![],
            selected: String::new(),
            running: false,
            seconds: "4".into(),
            sure: false,
            meaning: false,
            picking: false,
            graph: Graph::default(),
            footage: Footage::default(),
            inputs: HashMap::new(),
            waits: HashMap::new(),
            next: 1,
            refused: None,
            told: None,
            ticking: None,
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
        let props: Options = actors
            .into_iter()
            .flatten()
            .filter(|a| {
                let parts = a["components"].as_array().into_iter().flatten();
                let mut parts = parts.map(|c| &c["component"]);
                parts.any(|c| c == "Rigidbody")
            })
            .map(|a| (text(&a["id"]), text(&a["name"])))
            .collect();
        self.selected = text(&state["selected_actor"]);
        let running = state["running"] == true;
        if self.props != props || self.running != running {
            (self.props, self.running) = (props, running);
            cx.notify();
        }
        let moved = state["motions_moved"].as_u64().unwrap_or_default();
        if self.moved != moved {
            self.moved = moved;
            self.refresh(cx);
        }
        let saved = state["sync"]["revision"].as_u64().unwrap_or_default();
        if self.saved != saved && self.shown && !self.waiting(|w| matches!(w, Wait::Read(_))) {
            self.saved = saved;
            self.plan = Value::Null;
            self.read_again(cx);
        }
    }

    /// Reads everything anew.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.shown {
            return;
        }
        if !self.waiting(|w| *w == Wait::List) {
            self.ask("list_motions", json!({}), Some(Wait::List), cx);
        }
        self.read_again(cx);
    }

    fn read_again(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.open.clone().filter(|_| self.shown) {
            self.ask_open("read_motion", json!({}), Some(Wait::Read(open)), cx);
        }
    }

    fn show(&mut self, motion: Option<String>, cx: &mut Context<Self>) {
        if self.open == motion {
            return;
        }
        self.open = motion;
        self.sure = false;
        self.read = Value::Null;
        (self.tried, self.plan, self.checked) = (Value::Null, Value::Null, Value::Null);
        self.queue.clear();
        self.inputs.clear();
        self.hand.clear();
        (self.trial, self.pick) = (String::new(), String::new());
        self.clip.clear();
        self.graph = Graph::default();
        (self.refused, self.told) = (None, None);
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

    /// Asks something about the open example.
    fn ask_open(
        &mut self,
        cmd: &'static str,
        mut args: Value,
        wait: Option<Wait>,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = &self.open {
            args["motion"] = json!(open);
            self.ask(cmd, args, wait, cx);
        }
    }

    fn waiting(&self, wait: impl Fn(&Wait) -> bool) -> bool {
        self.waits.values().any(wait)
    }

    fn matching(&self) -> bool {
        self.waiting(|w| matches!(w, Wait::Match(_)))
    }

    fn following(&self) -> bool {
        self.waiting(|w| *w == Wait::Follow)
    }

    fn busy(&self) -> bool {
        self.matching() || self.following()
    }

    /// The last match, unless what it came from changed.
    fn found(&self) -> &Value {
        &self.read["match"]
    }

    fn candidate(&self, id: &str) -> Option<&Value> {
        let mut all = self.found()["candidates"].as_array()?.iter();
        all.find(|c| c["id"] == id)
    }

    fn trials(&self) -> Vec<Value> {
        let all = self.read["document"]["trials"].as_array();
        all.cloned().unwrap_or_default()
    }

    fn start_match(&mut self, always: bool, cx: &mut Context<Self>) {
        let Some(open) = self.open.clone().filter(|_| !self.busy()) else {
            return;
        };
        self.finish_fields(cx);
        (self.refused, self.told, self.progress) = (None, None, Value::Null);
        (self.plan, self.checked) = (Value::Null, Value::Null);
        let args = json!({"how": {"always": always}});
        self.ask_open("match_motion", args, Some(Wait::Match(open)), cx);
        self.page = Page::Match;
        self.tick(cx);
    }

    /// Asks how far it is for as long as something runs.
    fn tick(&mut self, cx: &mut Context<Self>) {
        self.ticking = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let more = this.update(cx, |this, cx| {
                    if this.busy() && !this.waiting(|w| *w == Wait::Progress) {
                        this.ask("motion_progress", json!({}), Some(Wait::Progress), cx);
                    }
                    this.busy()
                });
                if !more.unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    /// Plays the values that are set by hand.
    fn try_hand(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let mut values = json!({});
        for setting in self.read["settings"].as_array().into_iter().flatten() {
            let key = text(&setting["quantity"]);
            let raw = match self.hand.get(&key) {
                Some(raw) => raw.clone(),
                None => figure(&setting["hand"]),
            };
            if raw.trim().is_empty() {
                continue;
            }
            match number(&raw) {
                Ok(v) => values[&key] = json!(v),
                Err(why) => {
                    self.refused = Some(why);
                    return;
                }
            }
        }
        let Some(open) = self.open.clone() else {
            return;
        };
        if values == json!({}) {
            self.refused = Some("Set a value or more to try first".into());
            return;
        }
        (self.refused, self.told) = (None, None);
        let args = json!({"values": values});
        self.ask_open("try_motion", args, Some(Wait::Try(open)), cx);
        self.pick = "tried".into();
    }

    fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        if self.page != page {
            self.page = page;
            self.inputs.clear();
            (self.refused, self.told) = (None, None);
            self.graph.drawing = false;
            self.settle(cx);
        }
        cx.notify();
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
        let own = |of: &String| self.open.as_ref() == Some(of);
        let answer = match result {
            Ok(answer) => answer,
            Err(why) => {
                if wait == Wait::Edit {
                    self.queue.clear();
                    self.inputs.clear();
                    self.read_again(cx);
                }
                if wait != Wait::Progress {
                    self.refused = Some(why);
                }
                return;
            }
        };
        match wait {
            Wait::List => {
                self.all = answer["motions"].as_array().cloned().unwrap_or_default();
                let there = |path: &str| self.all.iter().any(|m| m["motion"] == path);
                if !self.open.as_deref().is_some_and(there) {
                    let first = self.all.first().map(|m| text(&m["motion"]));
                    self.show(first, cx);
                }
            }
            Wait::Made => {
                self.show(Some(text(&answer["motion"])), cx);
                self.go(Page::Example, cx);
            }
            Wait::Read(of) if own(&of) => {
                self.read = answer;
                if self.read["applied"]["stands"] == 0 {
                    self.told = None;
                }
                if !self.waiting(|w| *w == Wait::Edit) {
                    self.revision = self.read["revision"].as_u64().unwrap_or_default();
                }
                self.settle(cx);
            }
            Wait::Edit => {
                self.revision = answer["revision"].as_u64().unwrap_or(self.revision);
                self.send(cx);
            }
            Wait::Trial => {
                let first = answer["trials"].get(0).unwrap_or(&answer["trial"]);
                self.trial = text(first);
                self.inputs.clear();
                if answer["capped"] == true {
                    self.told = Some(
                        "It was still moving when time was up. What came after isn't known.".into(),
                    );
                }
                self.read_again(cx);
            }
            Wait::Clip => {
                self.take_clip(text(&answer["clip"]), cx);
                self.read_again(cx);
            }
            Wait::Follow => {
                self.progress = Value::Null;
                // Why there is no trial of it stands with what was seen.
                if answer["trouble"].is_null() {
                    self.told = Some("It is a trial of this example now.".into());
                }
                self.read_again(cx);
            }
            Wait::Match(of) if own(&of) => {
                self.pick = text(&answer["pick"]);
                self.read["match"] = answer;
                self.tried = Value::Null;
                self.progress = Value::Null;
                self.replan(cx);
            }
            Wait::Progress => self.progress = answer,
            Wait::Try(of) if own(&of) => {
                self.tried = answer;
                self.graph.begin(cx);
            }
            Wait::Plan => self.plan = answer,
            Wait::Apply => {
                self.told = Some("It is in the project now, as one step to undo.".into());
                self.checked = Value::Null;
                self.read_again(cx);
            }
            Wait::Check(of) if own(&of) => self.checked = answer,
            Wait::Back => {
                let left = answer["left"].as_array().map_or(0, Vec::len);
                self.told = Some(match left {
                    0 => "The settings are what they were before.".into(),
                    n => format!("Taken back, but for {n} that somebody changed since."),
                });
            }
            _ => {}
        }
    }

    /// Lets go of what is no longer there, and picks what there is.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let trials = self.trials();
        let there = trials.iter().any(|t| t["id"] == self.trial.as_str());
        if !there && (self.page == Page::Match || !self.trial.is_empty()) {
            self.trial = trials.first().map(|t| text(&t["id"])).unwrap_or_default();
        }
        let clip = self.clip.clone();
        if !clip.is_empty() && self.clips().iter().all(|c| c["id"] != *clip) {
            self.clip.clear();
        }
        if self.pick != "tried" && self.candidate(&self.pick).is_none() {
            self.pick = text(&self.found()["pick"]);
        }
        if self.page == Page::Match {
            self.replan(cx);
        }
    }

    /// Asks what putting the picked one in would change.
    fn replan(&mut self, cx: &mut Context<Self>) {
        self.plan = Value::Null;
        let found = self.found();
        if found.is_null() || found["old"] == true || self.candidate(&self.pick).is_none() {
            return;
        }
        let args = json!({"candidate": self.pick, "key": found["key"], "plan": true});
        self.ask_open("apply_motion", args, Some(Wait::Plan), cx);
    }

    fn take(&mut self, id: String, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        if self.pick != id {
            self.pick = id;
            self.replan(cx);
        }
        self.graph.begin(cx);
        cx.notify();
    }

    fn apply(&mut self, mine: bool, cx: &mut Context<Self>) {
        (self.refused, self.told) = (None, None);
        let args = json!({
            "candidate": self.pick, "key": self.found()["key"], "mine": mine,
        });
        self.ask_open("apply_motion", args, Some(Wait::Apply), cx);
    }

    // ── Changing the document ───────────────────────────────────────────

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
            self.ask_open("edit_motion", args, Some(Wait::Edit), cx);
        }
    }

    /// Changes the shown trial. A list goes over whole.
    fn change_trial(&mut self, change: impl FnOnce(&mut Value), cx: &mut Context<Self>) {
        let mut trials = self.trials();
        if let Some(own) = trials.iter_mut().find(|t| t["id"] == self.trial.as_str()) {
            change(own);
            self.read["document"]["trials"] = json!(trials);
            self.change(json!({"trials": trials}), cx);
        }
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
        // It holds this until the example is read again.
        input.value.clone_from(&raw);
        if let Err(why) = self.put(path, raw.trim(), cx) {
            self.inputs.remove(path);
            self.refused = Some(why);
            cx.notify();
        }
    }

    fn owner(&self) -> String {
        format!(
            "{:?} {:?} {:?} {:?}",
            self.open, self.page, self.trial, self.clip
        )
    }

    fn put(&mut self, path: &str, raw: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let (what, rest) = path.split_once(':').unwrap_or((path, ""));
        match what {
            "seconds" => self.seconds = raw.into(),
            "hand" => {
                self.hand.insert(rest.into(), raw.into());
            }
            "name" => self.change(json!({"name": raw}), cx),
            "note" => self.change(json!({"leave": {"note": raw}}), cx),
            "clip" => return self.put_clip(rest, raw, cx),
            "near" if raw.is_empty() => self.change(json!({"near": null}), cx),
            "near" => {
                let near = number(raw)?;
                self.change(json!({"near": near}), cx);
            }
            "lo" | "hi" => {
                let to = number(raw)?;
                self.range(rest, |range| range[what] = json!(to), cx);
            }
            "trial" => {
                let value = match rest {
                    "name" => json!(raw),
                    "start" | "mass" if raw.is_empty() => Value::Null,
                    "speed" | "lift" if raw.is_empty() => json!(0.0),
                    _ => json!(number(raw)?),
                };
                self.change_trial(
                    |trial| match rest {
                        "start" => trial["start"]["at"] = value,
                        "speed" => trial["start"]["speed"] = value,
                        "mass" if value.is_null() => trial["load"] = Value::Null,
                        "mass" => {
                            if trial["load"].is_null() {
                                trial["load"] = json!({"mass": value, "at": [0, 0, 0]});
                            } else {
                                trial["load"]["mass"] = value;
                            }
                        }
                        "x" | "y" | "z" => {
                            let axis = ["x", "y", "z"].iter().position(|a| *a == rest);
                            trial["load"]["at"][axis.unwrap_or(0)] = value;
                        }
                        other => trial[other] = value,
                    },
                    cx,
                );
            }
            _ => {}
        }
        Ok(())
    }

    /// Changes whether and where a setting is looked for.
    fn range(&mut self, key: &str, change: impl FnOnce(&mut Value), cx: &mut Context<Self>) {
        let all = self.read["settings"].as_array_mut();
        let Some(own) = all.and_then(|all| all.iter_mut().find(|s| s["quantity"] == key)) else {
            return;
        };
        change(own);
        let range = json!({"on": own["on"], "lo": own["lo"], "hi": own["hi"]});
        self.change(json!({"ranges": {key: range}}), cx);
    }

    /// Adds trials from files somebody picks.
    fn bring(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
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
                        "add_motion_files",
                        json!({"files": paths}),
                        Some(Wait::Trial),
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

    fn record(&mut self, how: Value, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let mut how = how;
        if how["seconds"].is_null() {
            match number(&self.seconds) {
                Ok(seconds) => how["seconds"] = json!(seconds),
                Err(why) => {
                    self.refused = Some(why);
                    return;
                }
            }
        }
        (self.refused, self.told) = (None, None);
        self.ask_open("record_motion", json!({"how": how}), Some(Wait::Trial), cx);
    }

    // ── Controls ────────────────────────────────────────────────────────

    fn labeled(&self, label: impl Into<SharedString>, control: impl IntoElement) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(26.))
            .gap_2()
            .child(
                div()
                    .w(px(112.))
                    .flex_none()
                    .text_color(self.kit.c("textDim"))
                    .child(label.into()),
            )
            .child(control)
    }

    fn mark(
        &self,
        id: String,
        label: impl Into<SharedString>,
        on: bool,
        cx: &Context<Self>,
        flip: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let accent = self.kit.c("accent");
        div()
            .id(SharedString::from(id))
            .role(Role::CheckBox)
            .aria_label(label.into())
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
        label: &str,
        value: &str,
        empty: &str,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let (kit, owner) = (self.kit.clone(), self.owner());
        let (key, label) = (path.to_string(), label.to_string());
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
                field.set_accessible_name(Some(label), cx);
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
                        if key.starts_with("hand:") {
                            this.try_hand(cx);
                        }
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
        mut options: Options,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let at = options.iter().position(|(v, _)| v == value);
        let index = at.unwrap_or_else(|| {
            options.push((value.into(), "Gone: pick another".into()));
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

    fn chosen(&mut self, path: &str, index: usize, cx: &mut Context<Self>) {
        let nth = |options: &Options| options.get(index).map(|(value, _)| value.clone());
        self.finish_fields(cx);
        match path {
            "open" => {
                if let Some(path) = nth(&self.examples()) {
                    self.show(Some(path), cx);
                }
            }
            "prop" => {
                if let Some(actor) = nth(&self.props) {
                    self.change(json!({"prop": {"actor": actor}}), cx);
                }
            }
            "follows" => {
                if let Some(follows) = nth(&pages::kinds()) {
                    self.change(
                        json!({"follows": follows, "ranges": null, "hand": null}),
                        cx,
                    );
                }
            }
            "basis" => {
                if let Some(basis) = nth(&pages::bases()) {
                    self.change(json!({"leave": {"basis": basis}}), cx);
                }
            }
            "role" => {
                if let Some(role) = nth(&pages::roles()) {
                    self.change_trial(|trial| trial["role"] = json!(role), cx);
                }
            }
            "shown" => {
                let trials = self.trials();
                if let Some(trial) = trials.get(index) {
                    self.trial = text(&trial["id"]);
                    self.graph.begin(cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn examples(&self) -> Options {
        let name = |m: &Value| match m["name"].as_str() {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => text(&m["motion"]),
        };
        let all = self.all.iter();
        all.map(|m| (text(&m["motion"]), name(m))).collect()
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

impl Focusable for MotionsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
