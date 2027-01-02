//! The Star system panel: who is in it, what each of them is, where they
//! would go, and how it goes in the running game. What a picture or a number
//! is from is always said: a forecast, or the running game.

mod fields;

use crate::{
    Editor, frame,
    graph_canvas::paint_text,
    workspace::{PanelId, tool_with_id},
};
use blockloom_core::celestial::view::{Kind as Whose, Report};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_view::controls::{Combo, Control, Field as TextField};
use fields::{Field, Kind, short};
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;

/// Narrower than this, buttons lose their words.
const WIDE: f64 = 560.;
/// And from here on the picture stands beside the numbers, not over them.
const SIDE: f64 = 1000.;
/// How fast the running game's system can be set to go.
const SPEEDS: [u32; 5] = [1, 10, 60, 600, 3600];

/// A command for the project, and what its answer is for.
pub(super) struct Ask {
    cmd: &'static str,
    args: Value,
    token: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
enum Wait {
    Change,
    /// Something only the running game does.
    Play,
    Look(Value),
    Ahead(Value),
}

/// What is picked in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pick {
    System,
    Body(String),
    Post(String),
    Region(String),
}

impl Pick {
    /// Where it is in the document, with the dot.
    fn path(&self) -> String {
        match self {
            Self::System => String::new(),
            Self::Body(id) => format!("bodies.{id}."),
            Self::Post(id) => format!("posts.{id}."),
            Self::Region(id) => format!("regions.{id}."),
        }
    }
}

/// Why something wasn't done, and the field it was typed into. What was
/// typed stays there to be put right.
#[derive(Clone, Debug, PartialEq)]
struct Refused {
    at: Option<(String, String)>,
    why: String,
}

struct Input {
    control: Entity<StitchControl>,
    owner: String,
    value: String,
}

pub(super) struct SystemsPanel {
    kit: Rc<Kit>,
    focus: FocusHandle,
    width: f64,
    pub(super) shown: bool,
    /// The project's system, or null, and its planets and living regions.
    system: Value,
    planets: Vec<(String, String)>,
    regions: Vec<(String, String)>,
    pick: Pick,
    inputs: HashMap<String, Input>,
    refused: Option<Refused>,
    /// The field and the words that were sent last.
    tried: Option<(String, String)>,
    look: Value,
    /// The last forecast, and the system it is of.
    ahead: Value,
    ahead_of: Value,
    ahead_failed: Option<String>,
    /// Seconds to look ahead, whom from, and the moment the scene shows.
    far: f64,
    /// Nobody typed how far: it is once round for whoever goes slowest.
    far_open: bool,
    from: Option<String>,
    moment: f64,
    waits: HashMap<u64, Wait>,
    next: u64,
    told: Value,
    running: bool,
    report: Option<Report>,
}

impl EventEmitter<Ask> for SystemsPanel {}

impl Editor {
    pub(crate) fn ensure_systems(&mut self, cx: &mut Context<Self>) -> Entity<SystemsPanel> {
        if let Some(panel) = &self.systems {
            return panel.clone();
        }
        let panel = cx.new(|cx| SystemsPanel::new(self.kit.clone(), cx));
        cx.subscribe(&panel, move |this, source, ask: &Ask, cx| {
            if this.systems.as_ref() != Some(&source) {
                return;
            }
            let mut args = ask.args.clone();
            if let Some(token) = ask.token {
                args["_systems"] = token.into();
            }
            this.request(ask.cmd, args, cx);
        })
        .detach();
        self.systems = Some(panel.clone());
        self.sync_systems(cx);
        panel
    }

    pub(super) fn sync_systems(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.systems {
            panel.update(cx, |panel, cx| panel.sync(&self.state, cx));
        }
    }

    pub(super) fn sync_systems_run(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.systems
            && panel.read(cx).shown
        {
            panel.update(cx, |panel, cx| panel.follow(&self.state, cx));
        }
    }

    /// Nothing is worked out for the panel while it is away.
    pub(super) fn show_systems(&mut self, cx: &mut Context<Self>) {
        let shown = self.panel_visible_anywhere(&PanelId::Systems);
        if let Some(panel) = &self.systems
            && panel.read(cx).shown != shown
        {
            panel.update(cx, |panel, cx| {
                panel.shown = shown;
                panel.tell(cx);
                panel.look_again(cx);
            });
        }
    }

    pub(super) fn systems_reply(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &self.systems {
            panel.update(cx, |panel, cx| panel.answer(token, result, cx));
        }
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

/// One body in the picture.
struct Line {
    /// Whether the picture is made large enough for all of it.
    sizes: bool,
    color: Hsla,
    name: String,
    star: bool,
    picked: bool,
    points: Vec<[f32; 2]>,
    /// Where it is at the moment that is shown.
    now: Option<[f32; 2]>,
}

/// 1, 2 or 5 times a power of ten, not longer than `most`.
fn round_length(most: f64) -> f64 {
    let power = 10f64.powf(most.max(1e-9).log10().floor());
    let times = most / power;
    let step = [5.0, 2.0, 1.0].into_iter().find(|s| *s <= times);
    step.unwrap_or(1.0) * power
}

/// A time as people say it.
fn clock(seconds: f64) -> String {
    let s = seconds.abs();
    if s < 120.0 {
        format!("{s:.0} s")
    } else if s < 7200.0 {
        format!("{} min {:.0} s", (s / 60.0).floor(), s % 60.0)
    } else if s < 200_000.0 {
        format!("{} h {:.0} min", (s / 3600.0).floor(), s % 3600.0 / 60.0)
    } else {
        format!("{:.1} days", s / 86400.0)
    }
}

impl SystemsPanel {
    fn new(kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        Self {
            kit,
            focus: cx.focus_handle(),
            width: 0.,
            shown: false,
            system: Value::Null,
            planets: vec![],
            regions: vec![],
            pick: Pick::System,
            inputs: HashMap::new(),
            refused: None,
            tried: None,
            look: Value::Null,
            ahead: Value::Null,
            ahead_of: Value::Null,
            ahead_failed: None,
            far: 1200.0,
            far_open: true,
            from: None,
            moment: 0.0,
            waits: HashMap::new(),
            next: 1,
            told: Value::Null,
            running: false,
            report: None,
        }
    }

    // ── What the project says ───────────────────────────────────────────

    pub(super) fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        let project = &state["project"];
        let pairs = |list: &Value, id: &str| -> Vec<(String, String)> {
            (list.as_array().into_iter().flatten())
                .map(|v| (text(&v[id]), text(&v["name"])))
                .collect()
        };
        let planets = pairs(&project["planets"], "body");
        let regions = if project["living"]["enabled"] == true {
            pairs(&project["living"]["regions"], "id")
        } else {
            vec![]
        };
        let system = project["celestial"].clone();
        if self.planets != planets || self.regions != regions || self.system != system {
            // What goes round a planet is a dot from the star.
            if self.system.is_null() && !system.is_null() {
                let there = |id: &str| {
                    let all = system["bodies"].as_array();
                    all.is_some_and(|b| b.iter().any(|b| b["id"] == *id))
                };
                let ids = planets.iter().map(|(id, _)| id.clone());
                self.from = ids.into_iter().find(|id| there(id));
            }
            (self.planets, self.regions, self.system) = (planets, regions, system);
            let gone = match &self.pick {
                Pick::System => false,
                Pick::Body(id) | Pick::Post(id) | Pick::Region(id) => {
                    fields::at(&self.system, self.pick.path().trim_end_matches('.')).is_null()
                        || id.is_empty()
                }
            };
            if gone {
                self.pick = Pick::System;
            }
            if (self.from.as_ref()).is_some_and(|id| self.body(id).is_none()) {
                self.from = None;
            }
            self.tell(cx);
            self.look_again(cx);
            cx.notify();
        }
        self.follow(state, cx);
    }

    fn follow(&mut self, state: &Value, cx: &mut Context<Self>) {
        let running = state["running"] == true;
        if self.running != running {
            self.running = running;
            self.report = None;
            self.look_again(cx);
            cx.notify();
        }
        let report = Option::<Report>::deserialize(&state["status"]["system"]);
        let report = report.unwrap_or_default();
        // One from before Play or Stop says nothing of now.
        let wanted = if running {
            Whose::Played
        } else {
            Whose::Forecast
        };
        if let Some(report) = report.filter(|r| r.kind == wanted)
            && self.report.as_ref() != Some(&report)
        {
            self.report = Some(report);
            cx.notify();
        }
    }

    fn all(&self, list: &str) -> Vec<Value> {
        self.system[list].as_array().cloned().unwrap_or_default()
    }

    fn body(&self, id: &str) -> Option<Value> {
        self.all("bodies").into_iter().find(|b| b["id"] == id)
    }

    fn grounded(&self, id: &str) -> bool {
        self.planets.iter().any(|(body, _)| body == id)
    }

    /// Tells the scene and the running game what to say.
    fn tell(&mut self, cx: &mut Context<Self>) {
        let on = self.shown && !self.system.is_null();
        let watch = json!({"on": on, "ahead": if on { self.moment } else { 0.0 }});
        if self.told != watch {
            self.told = watch.clone();
            self.ask("watch_star_system", watch, None, cx);
        }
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
        (self.inputs.values()).any(|input| input.control.focus_handle(cx).is_focused(window))
    }

    // ── Asking and being answered ───────────────────────────────────────

    fn ask(&mut self, cmd: &'static str, args: Value, wait: Option<Wait>, cx: &mut Context<Self>) {
        let token = wait.map(|wait| {
            self.next += 1;
            self.waits.insert(self.next, wait);
            self.next
        });
        cx.emit(Ask { cmd, args, token });
    }

    fn change(&mut self, one: Value, cx: &mut Context<Self>) {
        let args = json!({ "changes": [one] });
        self.ask("change_star_system", args, Some(Wait::Change), cx);
    }

    fn play(&mut self, ask: Value, cx: &mut Context<Self>) {
        self.ask(
            "ask_star_system",
            json!({ "ask": ask }),
            Some(Wait::Play),
            cx,
        );
    }

    fn far_args(&self) -> Value {
        json!({
            "seconds": self.far, "points": 240,
            "around": self.from.clone().unwrap_or_default(),
        })
    }

    fn refuse(&mut self, why: impl Into<String>) {
        let (at, why) = (self.tried.take(), why.into());
        self.refused = Some(Refused { at, why });
    }

    /// Looks as far ahead as the longest orbit in the picture takes, until
    /// somebody types something else.
    fn look_once_round(&mut self, cx: &mut Context<Self>) {
        if !self.far_open {
            return;
        }
        let near = self.near();
        let round = (self.look["facts"].as_array().into_iter().flatten())
            .filter(|f| near.contains(&text(&f["id"])))
            .filter_map(|f| f["round"].as_f64())
            .fold(0.0, f64::max);
        if round > 0.0 {
            self.far = round.ceil().clamp(10.0, 1e9);
            self.look_again(cx);
        }
    }

    /// Who goes round the one in the middle, or everybody.
    fn near(&self) -> Vec<String> {
        (self.all("bodies").iter())
            .filter(|b| match &self.from {
                Some(from) => b["start"]["orbit"]["around"] == json!(from),
                None => true,
            })
            .map(|b| text(&b["id"]))
            .collect()
    }

    /// Has the numbers and the orbits worked out again, one at a time.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        if !self.shown || self.system.is_null() {
            return;
        }
        if !self.waits.values().any(|w| matches!(w, Wait::Look(_))) {
            let of = self.system.clone();
            self.ask("check_star_system", json!({}), Some(Wait::Look(of)), cx);
        }
        let of = json!([self.system, self.far_args()]);
        if !self.waits.values().any(|w| matches!(w, Wait::Ahead(_))) && self.ahead_of != of {
            self.ask(
                "preview_star_system",
                self.far_args(),
                Some(Wait::Ahead(of)),
                cx,
            );
        }
    }

    pub(super) fn answer(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        match (self.waits.remove(&token), result) {
            (Some(Wait::Look(of)), result) => {
                if of == self.system {
                    self.look = result.unwrap_or_default();
                    self.look_once_round(cx);
                } else {
                    self.look_again(cx);
                }
            }
            // What was worked out for a system that is gone is never shown.
            (Some(Wait::Ahead(of)), result) => {
                if of == json!([self.system, self.far_args()]) {
                    self.ahead_of = of;
                    (self.ahead, self.ahead_failed) = match result {
                        Ok(ahead) => (ahead, None),
                        Err(why) => (Value::Null, Some(why)),
                    };
                } else {
                    self.look_again(cx);
                }
            }
            (Some(Wait::Change), Ok(made)) => {
                self.refused = None;
                // The box shows what the document made of it.
                if let Some((path, _)) = self.tried.take()
                    && let Some(input) = self.inputs.get_mut(&path)
                {
                    input.value.clear();
                }
                if let Some(id) = made["made"][0].as_str() {
                    self.pick = if self.body(id).is_some() {
                        Pick::Body(id.into())
                    } else if id.starts_with("post-") {
                        Pick::Post(id.into())
                    } else if self.regions.iter().any(|(r, _)| r == id) {
                        Pick::Region(id.into())
                    } else {
                        Pick::Body(id.into())
                    };
                }
            }
            (Some(Wait::Play), Ok(_)) => self.refused = None,
            (Some(Wait::Change | Wait::Play), Err(why)) => self.refuse(why),
            (None, _) => {}
        }
        cx.notify();
    }

    /// Asks for a file, then has the system written to it or read from it.
    fn file(&mut self, out: bool, cx: &mut Context<Self>) {
        let folder = std::env::home_dir().unwrap_or_default();
        let wanted = if out {
            let name = format!("{}.blocksystem", text(&self.system["name"]));
            let picker = cx.prompt_for_new_path(&folder, Some(&name));
            cx.background_spawn(async move { picker.await.ok()?.ok()? })
        } else {
            let picker = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Bring in".into()),
            });
            cx.background_spawn(async move { picker.await.ok()?.ok()??.into_iter().next() })
        };
        cx.spawn(async move |panel, cx| {
            let Some(path) = wanted.await else {
                return;
            };
            let path = path.to_string_lossy().into_owned();
            let _ = panel.update(cx, |panel, cx| {
                let (cmd, args) = if out {
                    ("export_star_system", json!({ "path": path }))
                } else {
                    ("import_star_system", json!({"path": path, "replace": true}))
                };
                panel.ask(cmd, args, Some(Wait::Change), cx);
            });
        })
        .detach();
    }

    // ── Fields ──────────────────────────────────────────────────────────

    fn finish_fields(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<_> = self.inputs.keys().cloned().collect();
        keys.iter().for_each(|path| self.finish_field(path, cx));
    }

    fn owner(&self) -> String {
        self.pick.path()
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
        let now = (path.to_string(), raw.clone());
        // It was turned down just now and nobody has touched it since.
        if (self.refused.as_ref()).is_some_and(|r| r.at.as_ref() == Some(&now)) {
            return;
        }
        self.tried = Some(now);
        self.put(path, &raw, cx);
        cx.notify();
    }

    fn put(&mut self, path: &str, raw: &str, cx: &mut Context<Self>) {
        let number = || {
            (raw.replace(',', "").trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .ok_or_else(|| "Write a number, like 1200 or 6e19".to_string())
        };
        if let Some(what) = path.strip_prefix("view:") {
            match number() {
                Ok(v) if what == "far" => {
                    (self.far, self.far_open) = (v.clamp(1.0, 1e9), false);
                    (self.refused, self.tried) = (None, None);
                    self.look_again(cx);
                }
                Ok(v) => {
                    self.moment = v.clamp(0.0, 1e9);
                    (self.refused, self.tried) = (None, None);
                    self.tell(cx);
                }
                Err(why) => self.refuse(why),
            }
            return;
        }
        if let Some(what) = path.strip_prefix("live:") {
            let (Pick::Body(body), Some(report)) = (&self.pick, &self.report) else {
                return;
            };
            let seen = report.generation;
            match number() {
                Ok(v) if what == "step" => self.play(json!({ "step": v }), cx),
                Ok(v) => {
                    let change = if what == "mass" {
                        json!({"mass": {"body": body, "kilograms": v}})
                    } else {
                        json!({"power": {"body": body, "watts": v}})
                    };
                    self.play(json!({"change": {"seen": seen, "change": change}}), cx);
                }
                Err(why) => self.refuse(why),
            }
            return;
        }
        if let Some(field) = fields::find(path) {
            match fields::read(field, raw) {
                Ok(to) => self.change(json!({"do": "set", "at": path, "to": to}), cx),
                Err(why) => self.refuse(why),
            }
        }
    }

    fn labeled(
        &self,
        label: impl Into<SharedString>,
        control: impl IntoElement,
        unit: &str,
    ) -> Div {
        let dim = self.kit.c("textDim");
        let (label, unit): (SharedString, SharedString) = (label.into(), unit.to_string().into());
        div()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(26.))
            .gap_2()
            .child(div().w(px(190.)).flex_none().text_color(dim).child(label))
            .child(control)
            .when(!unit.is_empty(), |d| {
                d.child(div().text_color(dim).child(unit))
            })
    }

    fn row(
        &mut self,
        field: &'static Field,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let value = fields::at(&self.system, path).clone();
        let shown = fields::show(field.kind, &value);
        let why = self.why_not(path);
        let row = match field.kind {
            Kind::Part | Kind::Flag => {
                let (on, path) = (shown == "true", path.to_string());
                let mark = self.mark(path.clone(), field.label, on, cx, move |this, cx| {
                    this.put(&path, if on { "false" } else { "true" }, cx);
                });
                self.labeled(field.label, mark, "")
            }
            Kind::Choice(options) => {
                let names = options.iter().map(|(_, l)| (*l).to_string()).collect();
                let at = options.iter().position(|(v, _)| *v == shown).unwrap_or(0);
                let combo = self.names(path, field.label, names, at, window, cx);
                self.labeled(field.label, combo, "")
            }
            Kind::Color => {
                let input = self.input(path, field.label, &shown, 110., window, cx);
                let rgb = u32::from_str_radix(shown.trim_start_matches('#'), 16).unwrap_or(0);
                let swatch = div()
                    .size(px(20.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(self.kit.c("border"))
                    .bg(gpui::rgb(rgb));
                self.labeled(field.label, input, "").child(swatch)
            }
            Kind::Number { unit, .. } => {
                let input = self.input(path, field.label, &shown, 130., window, cx);
                self.labeled(field.label, input, unit)
            }
            Kind::Text => {
                let input = self.input(path, field.label, &shown, 190., window, cx);
                self.labeled(field.label, input, "")
            }
        };
        row.when_some(why, |row, why| row.child(why))
    }

    /// Why what is typed into a field wasn't taken, to stand beside it.
    fn why_not(&self, path: &str) -> Option<Div> {
        let refused =
            (self.refused.as_ref()).filter(|r| r.at.as_ref().is_some_and(|(at, _)| at == path))?;
        Some(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_color(self.kit.c("danger"))
                .child(refused.why.clone()),
        )
    }

    fn rows(
        &mut self,
        mut out: Div,
        prefix: &str,
        rows: &'static [Field],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        for field in rows {
            out = out.child(self.row(field, &format!("{prefix}{}", field.at), window, cx));
        }
        out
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

    fn input(
        &mut self,
        path: &str,
        label: &str,
        value: &str,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let (kit, owner) = (self.kit.clone(), self.owner());
        let key = path.to_string();
        let input = self.inputs.entry(key.clone()).or_insert_with(|| {
            let control = cx.new(|cx| {
                let mut field = StitchControl::new(
                    Control::Field(TextField {
                        enabled: true,
                        font_size: Some(12.),
                        ..Default::default()
                    }),
                    kit,
                    window,
                    cx,
                );
                field.size = Some((width, 26.));
                field.set_accessible_name(Some(label.to_string()), cx);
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
        // Nobody's half typed number is taken away by one that moves.
        let busy = input.control.focus_handle(cx).is_focused(window);
        if input.owner != owner || input.value != value && !(busy && path.starts_with("live:")) {
            input.owner = owner;
            input.value = value.into();
            input
                .control
                .update(cx, |field, cx| field.set_text(&input.value, cx));
        }
        input.control.clone()
    }

    fn names(
        &mut self,
        path: &str,
        label: &str,
        names: Vec<String>,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let next = Combo {
            enabled: true,
            model: names,
            current_index: at,
            font_size: Some(12.),
            ..Default::default()
        };
        let (kit, owner) = (self.kit.clone(), self.owner());
        let key = path.to_string();
        let input = self.inputs.entry(key.clone()).or_insert_with(|| {
            let control = cx.new(|cx| {
                let mut view = StitchControl::new(Control::Combo(next.clone()), kit, window, cx);
                view.set_accessible_name(Some(label.to_string()), cx);
                view.size = Some((190., 26.));
                view
            });
            cx.subscribe(&control, move |this, _, event: &ControlEvent, cx| {
                if let ControlEvent::Selected(index) = event {
                    this.chose(&key, *index, cx);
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

    /// Bodies a list offers, but for one.
    fn others(&self, but: Option<&str>) -> Vec<(String, String)> {
        (self.all("bodies").iter())
            .filter(|b| b["id"].as_str() != but)
            .map(|b| (text(&b["id"]), text(&b["name"])))
            .collect()
    }

    /// Acts on the choice `index` of the list at `path`.
    fn chose(&mut self, path: &str, index: usize, cx: &mut Context<Self>) {
        let picked = match &self.pick {
            Pick::Body(id) => Some(id.clone()),
            _ => None,
        };
        match path {
            "view:from" => {
                self.from = (index.checked_sub(1))
                    .and_then(|k| self.others(None).get(k).map(|(id, _)| id.clone()));
                self.look_once_round(cx);
                self.look_again(cx);
            }
            "body:motion" => {
                let Some(body) = picked else { return };
                let orbits = self
                    .body(&body)
                    .is_some_and(|b| !b["start"]["orbit"].is_null());
                match (index, orbits) {
                    (0, false) => {
                        let others = self.others(Some(&body));
                        let Some((around, _)) = others.first() else {
                            self.refuse("There is nothing to go round: add a body");
                            return;
                        };
                        let bind = json!({"do": "bind", "body": body, "around": around});
                        self.change(bind, cx);
                    }
                    (1, true) => self.change(json!({"do": "free", "body": body}), cx),
                    _ => {}
                }
            }
            "body:around" => {
                let Some(body) = picked else { return };
                if let Some((around, _)) = self.others(Some(&body)).get(index) {
                    let bind = json!({"do": "bind", "body": body, "around": around});
                    self.change(bind, cx);
                }
            }
            "post:body" | "region:post" => {
                let (list, field) = if path == "post:body" {
                    (self.others(None), "body")
                } else {
                    let posts = self.all("posts");
                    let all = posts.iter().map(|p| (text(&p["id"]), text(&p["name"])));
                    (all.collect(), "post")
                };
                if let Some((id, _)) = list.get(index) {
                    let at = format!("{}{field}", self.pick.path());
                    self.change(json!({"do": "set", "at": at, "to": id}), cx);
                }
            }
            "solver" => {
                let to = if index == 0 {
                    json!("careful")
                } else {
                    json!({"even": {"seconds": 0.5}})
                };
                self.change(json!({"do": "set", "at": "solver", "to": to}), cx);
            }
            _ => {
                if let Some(Kind::Choice(options)) = fields::find(path).map(|f| f.kind)
                    && let Some((value, _)) = options.get(index)
                {
                    self.put(path, value, cx);
                }
            }
        }
        cx.notify();
    }

    // ── Drawing ─────────────────────────────────────────────────────────

    #[allow(clippy::too_many_arguments)]
    fn button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        glyph: &str,
        on: bool,
        words: bool,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        tool_with_id(&self.kit, id, label, glyph, on, words)
            .tab_index(0)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                this.finish_fields(cx);
                this.tried = None;
                run(this, cx);
                cx.notify();
            }))
    }

    fn line(&self, text: impl Into<SharedString>, tone: &str) -> Div {
        div()
            .flex_none()
            .text_color(self.kit.c(tone))
            .child(text.into())
    }

    fn head(&self, text: impl Into<SharedString>) -> Div {
        self.line(text, "textDim").pt_1p5()
    }

    fn strip(&self) -> Div {
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .min_h(px(34.))
            .px_2()
            .border_b_1()
            .border_color(self.kit.c("borderSoft"))
    }

    fn bar(&mut self, cx: &mut Context<Self>) -> Div {
        let wide = self.width >= WIDE;
        if self.system.is_null() {
            return self
                .strip()
                .child(self.button(
                    "systems-new",
                    "New star system",
                    "plus",
                    false,
                    true,
                    cx,
                    |this, cx| this.ask("create_star_system", json!({}), Some(Wait::Change), cx),
                ))
                .child(self.button(
                    "systems-in",
                    "Bring one in",
                    "upload",
                    false,
                    true,
                    cx,
                    |this, cx| this.file(false, cx),
                ));
        }
        let on = self.system["on"] == true;
        // A moon for whoever is picked, or for the first planet.
        let near = match &self.pick {
            Pick::Body(id) => id.clone(),
            _ => {
                let all = self.others(None);
                let planet = all.iter().find(|(id, _)| self.grounded(id));
                planet
                    .or(all.first())
                    .map_or(String::new(), |b| b.0.clone())
            }
        };
        let ground = match &self.pick {
            Pick::Body(id) => Some(id.clone()),
            _ => (self.others(None).into_iter().map(|b| b.0)).find(|id| self.grounded(id)),
        };
        let mut bar = self
            .strip()
            .child(self.button(
                "systems-on",
                if on {
                    "Gravity moves the planets"
                } else {
                    "Off: planets go as written"
                },
                "orbit",
                on,
                true,
                cx,
                move |this, cx| this.change(json!({"do": "set", "at": "on", "to": !on}), cx),
            ))
            .child(self.button(
                "systems-body",
                "Add a body",
                "plus",
                false,
                wide,
                cx,
                move |this, cx| {
                    let size = (this.body(&near))
                        .map_or(20_000.0, |b| b["radius"].as_f64().unwrap_or(1000.0) * 6.0);
                    let body = json!({
                        "name": "Moon", "mass": 2.0e14, "radius": 120.0,
                        "start": {"orbit": {"around": near, "size": size}},
                    });
                    this.change(json!({"do": "body", "body": body}), cx);
                },
            ))
            .children(ground.map(|ground| {
                self.button(
                    "systems-post",
                    "Add a light post",
                    "map-pin",
                    false,
                    wide,
                    cx,
                    move |this, cx| {
                        let post = json!({"name": "Post", "body": ground, "at": [0.0, 0.0]});
                        this.change(json!({"do": "post", "post": post}), cx);
                    },
                )
            }));
        let missing = (self.planets.iter())
            .find(|(id, _)| self.body(id).is_none())
            .cloned();
        if let Some((id, name)) = missing {
            bar = bar.child(self.button(
                "systems-planet",
                "Add a planet that is missing",
                "globe",
                false,
                true,
                cx,
                move |this, cx| {
                    let star = (this.all("bodies").iter())
                        .find(|b| !b["star"].is_null())
                        .map(|b| text(&b["id"]));
                    let body = json!({
                        "id": id, "name": name, "mass": 5.9e17, "radius": 2000.0,
                        "start": {"orbit": {"around": star, "size": 600_000.0}},
                    });
                    this.change(json!({"do": "body", "body": body}), cx);
                },
            ));
        }
        let heard: Vec<String> = self
            .all("regions")
            .iter()
            .map(|r| text(&r["region"]))
            .collect();
        let free = (self.regions.iter())
            .find(|(id, _)| !heard.contains(id))
            .cloned();
        if let (Some((id, _)), Some(post)) = (free, self.all("posts").first()) {
            let post = text(&post["id"]);
            bar = bar.child(self.button(
                "systems-region",
                "Tell a living region",
                "leaf",
                false,
                wide,
                cx,
                move |this, cx| {
                    let region = json!({
                        "region": id, "post": post,
                        "light": "light", "warmth": "warmth", "shade": "",
                    });
                    this.change(json!({"do": "region", "region": region}), cx);
                },
            ));
        }
        let pick = self.pick.clone();
        bar.child(self.button(
            "systems-out",
            "Save to a file",
            "download",
            false,
            wide,
            cx,
            |this, cx| this.file(true, cx),
        ))
        .child(self.button(
            "systems-in",
            "Bring one in",
            "upload",
            false,
            wide,
            cx,
            |this, cx| this.file(false, cx),
        ))
        .child(self.button(
            "systems-remove",
            if pick == Pick::System {
                "Take the system out"
            } else {
                "Take it out"
            },
            "trash-2",
            false,
            wide,
            cx,
            move |this, cx| match &pick {
                Pick::System => this.ask("remove_star_system", json!({}), Some(Wait::Change), cx),
                pick => {
                    let at = pick.path().trim_end_matches('.').to_string();
                    this.change(json!({"do": "remove", "at": at}), cx);
                }
            },
        ))
    }

    /// Who is in it, in a list.
    fn list(&self, cx: &Context<Self>) -> Div {
        let mut all = vec![(
            Pick::System,
            "The whole system".to_string(),
            "settings-2",
            "",
        )];
        for body in self.all("bodies") {
            let id = text(&body["id"]);
            let (glyph, kind) = if !body["star"].is_null() {
                ("sun", "star")
            } else if self.grounded(&id) {
                // What goes round anything but a star is a moon.
                let round = body["start"]["orbit"]["around"].as_str();
                let star = round
                    .and_then(|r| self.body(r))
                    .is_none_or(|r| !r["star"].is_null());
                ("globe", if star { "planet" } else { "moon" })
            } else {
                ("circle", "body")
            };
            all.push((Pick::Body(id), text(&body["name"]), glyph, kind));
        }
        for post in self.all("posts") {
            all.push((
                Pick::Post(text(&post["id"])),
                text(&post["name"]),
                "map-pin",
                "light post",
            ));
        }
        for region in self.all("regions") {
            let id = text(&region["region"]);
            let name = self.regions.iter().find(|(r, _)| *r == id);
            let name = name.map_or(id.clone(), |(_, n)| n.clone());
            all.push((Pick::Region(id), name, "leaf", "living region"));
        }
        let mut list = div().flex().flex_col().flex_none().gap(px(1.)).p_1();
        for (pick, name, glyph, kind) in all {
            let picked = self.pick == pick;
            let hover = self.kit.c("hover");
            list = list.child(
                div()
                    .id(SharedString::from(format!("systems-{}", pick.path())))
                    .role(Role::ListItem)
                    .aria_label(format!("{name} {kind}"))
                    .tab_index(0)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .h(px(24.))
                    .px_2()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(picked, |d| d.bg(self.kit.c("selection")))
                    .hover(move |d| d.bg(hover))
                    .child(frame::icon(&self.kit, glyph, 14., "textDim"))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(name))
                    .child(div().text_color(self.kit.c("textDim")).child(kind))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.finish_fields(cx);
                        this.pick = pick.clone();
                        (this.refused, this.tried) = (None, None);
                        cx.notify();
                    })),
            );
        }
        list
    }

    /// Time in the running game, and how it goes.
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(report) = self.report.clone() else {
            return div()
                .px_2()
                .child(self.line("Waiting for the running game", "textDim"));
        };
        let pace = &report.pace;
        let (paused, speed) = (pace.paused, pace.speed);
        let mut bar = self.strip().child(self.button(
            "systems-pause",
            if paused {
                "Let time go on"
            } else {
                "Hold time"
            },
            if paused { "play" } else { "pause" },
            paused,
            true,
            cx,
            move |this, cx| this.play(json!({ "pause": !paused }), cx),
        ));
        for (k, times) in SPEEDS.into_iter().enumerate() {
            let label = ["1 times", "10 times", "60 times", "600 times", "3600 times"][k];
            bar = bar.child(self.button(
                ("systems-speed", k),
                label,
                "fast-forward",
                speed == times,
                true,
                cx,
                move |this, cx| this.play(json!({ "speed": times }), cx),
            ));
        }
        for (id, label, seconds) in [
            ("systems-step", "Go 1 second", 1.0),
            ("systems-step-ten", "Go 1 minute", 60.0),
        ] {
            bar = bar.child(self.button(
                id,
                label,
                "step-forward",
                false,
                true,
                cx,
                move |this, cx| {
                    this.play(json!({ "step": seconds }), cx);
                },
            ));
        }
        bar = bar.child(self.button(
            "systems-over",
            "Start over",
            "rotate-ccw",
            false,
            true,
            cx,
            |this, cx| this.play(json!("startOver"), cx),
        ));
        let mut out = div().flex().flex_col().flex_none().child(bar);
        let mut say = div().flex().flex_col().px_2().gap_1().pb_1();
        for (words, tone) in state_of(&report) {
            say = say.child(self.line(words, tone));
        }
        if let Pick::Body(id) = self.pick.clone()
            && let Some(row) = report.bodies.iter().find(|r| r.id == id)
        {
            say = say.child(self.head(format!("{} in the running game", row.name)));
            let mass = short(row.mass);
            let input = self.input("live:mass", "Mass now", &mass, 130., window, cx);
            say = say.child(self.labeled("Mass now", input, "kg"));
            if let Some(power) = row.power {
                let power = short(power);
                let input = self.input("live:power", "Power now", &power, 130., window, cx);
                say = say.child(self.labeled("Power now", input, "W"));
            }
            say = say.child(self.line(
                "Changes here are for this run. What is below is what every run starts from.",
                "textDim",
            ));
            for path in ["live:mass", "live:power"] {
                say = say.children(self.why_not(path));
            }
        }
        out = out.child(say);
        out
    }

    /// Where everybody goes, from above: worked out ahead, or as it is in
    /// the running game.
    fn map(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut out = div().flex().flex_col().flex_none().gap_1().px_2();
        let names: Vec<String> = std::iter::once("Its middle".to_string())
            .chain(self.others(None).into_iter().map(|(_, n)| n))
            .collect();
        let at = (self.from.as_ref()).and_then(|id| {
            self.others(None)
                .iter()
                .position(|(b, _)| b == id)
                .map(|k| k + 1)
        });
        let from = self.names("view:from", "Seen from", names, at.unwrap_or(0), window, cx);
        let far = short(self.far);
        let far = self.input("view:far", "Look ahead", &far, 90., window, cx);
        out = out.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .pt_1()
                .child(self.line("Seen from", "textDim"))
                .child(from)
                .child(self.line("Look ahead", "textDim"))
                .child(far)
                .child(self.line("seconds", "textDim")),
        );
        if !self.running {
            let moment = short(self.moment);
            let field = self.input("view:moment", "Show the scene at", &moment, 90., window, cx);
            out = out.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(self.line("Show the scene at", "textDim"))
                    .child(field)
                    .child(self.line("seconds from the start", "textDim")),
            );
        }
        let stale = self.ahead_of != json!([self.system, self.far_args()]);
        let (title, tone) = match (&self.ahead_failed, stale) {
            (Some(why), _) => (format!("No forecast: {why}"), "danger"),
            (_, true) => ("Working the forecast out again".to_string(), "textDim"),
            _ => (
                format!(
                    "Forecast: the next {} from the start, if nobody does anything",
                    clock(self.ahead["ahead"]["seconds"].as_f64().unwrap_or_default())
                ),
                "textDim",
            ),
        };
        out = out.child(self.line(title, tone));
        if let Some(why) = self.ahead["ahead"]["ends"].as_str().filter(|_| !stale) {
            out = out.child(self.line(format!("It ends there: {why}"), "warning"));
        }
        out = out.child(self.orbits(stale));
        if !stale {
            for happens in self.ahead["ahead"]["happens"]
                .as_array()
                .into_iter()
                .flatten()
                .take(6)
            {
                let at = clock(happens[0].as_f64().unwrap_or_default());
                out = out.child(self.line(format!("After {at}: {}", text(&happens[1])), "text"));
            }
            for one in self.ahead["eclipses"].as_array().into_iter().flatten() {
                for words in eclipses(one) {
                    out = out.child(self.line(words, "text"));
                }
            }
        }
        out
    }

    fn orbits(&self, stale: bool) -> Div {
        let (dim, back) = (self.kit.c("textDim"), self.kit.c("panelRaised"));
        let (strong, sunny) = (self.kit.c("text"), self.kit.c("warning"));
        let palette = ["warning", "accent", "text", "danger", "textDim"].map(|c| self.kit.c(c));
        // Seen from a body, what goes round it says how large the picture is.
        let near = self.near();
        let seconds = self.ahead["ahead"]["seconds"].as_f64().unwrap_or_default();
        let bodies = self.all("bodies");
        let played = (self.report.as_ref()).filter(|r| r.kind == Whose::Played);
        // The running game's bodies are told from the first one; here they
        // are from whoever is in the middle.
        let middle = played.map(|r| {
            (self.from.as_ref())
                .and_then(|id| r.bodies.iter().find(|b| b.id == *id))
                .map_or([0.0; 3], |b| b.at)
        });
        let paths: Vec<Line> = (self.ahead["ahead"]["lines"].as_array().into_iter())
            .flatten()
            .enumerate()
            .map(|(k, line)| {
                let id = text(&line["body"]);
                let points: Vec<[f32; 2]> = (line["points"].as_array().into_iter().flatten())
                    .map(|p| [0, 2].map(|k| p[k].as_f64().unwrap_or_default() as f32))
                    .collect();
                let now = match (played, middle) {
                    (Some(r), Some(middle)) => (r.bodies.iter())
                        .find(|b| b.id == id)
                        .map(|b| [0, 2].map(|k| (b.at[k] - middle[k]) as f32)),
                    // Where the scene shows it, as far as that was worked out.
                    _ => {
                        let share = (self.moment / seconds.max(1e-9)).clamp(0.0, 1.0);
                        let at = (share * points.len().saturating_sub(1) as f64).round();
                        points.get(at as usize).copied()
                    }
                };
                let body = bodies.iter().find(|b| b["id"] == json!(id));
                Line {
                    sizes: near.is_empty() || near.contains(&id),
                    color: palette[k % palette.len()],
                    name: body.map_or(String::new(), |b| text(&b["name"])),
                    star: body.is_some_and(|b| !b["star"].is_null()),
                    picked: self.pick == Pick::Body(id),
                    points,
                    now,
                }
            })
            .collect();
        let paint = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let reach = (paths.iter().filter(|l| l.sizes))
                    .flat_map(|l| &l.points)
                    .fold(1.0f32, |far, p| far.max(p[0].hypot(p[1])));
                let (w, h): (f32, f32) = (bounds.size.width.into(), bounds.size.height.into());
                let scale = (w.min(h) / 2. - 16.) / reach;
                // North is up, so east is right and +Z comes down.
                let at = |p: &[f32; 2]| {
                    let far = 1e5;
                    let x = (w / 2. + p[0] * scale).clamp(-far, far);
                    let y = (h / 2. + p[1] * scale).clamp(-far, far);
                    bounds.origin + point(px(x), px(y))
                };
                let dot = |window: &mut Window, at: Point<Pixels>, size: f32, color: Hsla| {
                    let corner = at - point(px(size / 2.), px(size / 2.));
                    let square = Bounds::new(corner, gpui::size(px(size), px(size)));
                    window.paint_quad(fill(square, color).corner_radii(px(size / 2.)));
                };
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for line in &paths {
                        let color = if stale { dim.opacity(0.4) } else { line.color };
                        let Some(first) = line.points.first() else {
                            continue;
                        };
                        let mut path = PathBuilder::stroke(px(1.5));
                        path.move_to(at(first));
                        line.points[1..].iter().for_each(|p| path.line_to(at(p)));
                        if let Ok(path) = path.build() {
                            window.paint_path(path, color.opacity(0.8));
                        }
                    }
                    for line in &paths {
                        let Some(p) = line.now else { continue };
                        let (mut spot, color) = (at(&p), line.color);
                        let out = !bounds.contains(&spot);
                        if out && !line.star {
                            continue;
                        }
                        let mut name = line.name.clone();
                        if out {
                            // Which way the light comes from, at the edge.
                            let far = p[0].hypot(p[1]).max(1e-9);
                            let edge = w.min(h) / 2. - 12.;
                            let way = [p[0] / far * edge, p[1] / far * edge];
                            spot = bounds.origin + point(px(w / 2. + way[0]), px(h / 2. + way[1]));
                            name = format!("{name} is this way");
                        }
                        if line.picked {
                            dot(window, spot, 15., strong);
                            dot(window, spot, 11., back);
                        }
                        let color = if line.star { sunny } else { color };
                        dot(window, spot, 7., color);
                        // To the left of it where the right has no room.
                        let room = f32::from(bounds.right() - spot.x);
                        let (x, right) = if room < 110. {
                            (px(0.), Some(spot.x - px(9.)))
                        } else {
                            (spot.x + px(9.), None)
                        };
                        paint_text(
                            &name,
                            point(x, spot.y - px(7.)),
                            11.,
                            strong,
                            right,
                            window,
                            cx,
                        );
                    }
                    // A length to read the picture by.
                    let long = round_length(f64::from(w / 4. / scale)) as f32;
                    let (left, low) = (bounds.left() + px(10.), bounds.bottom() - px(10.));
                    let bar = Bounds::new(point(left, low), gpui::size(px(long * scale), px(2.)));
                    window.paint_quad(fill(bar, strong));
                    let said = if long >= 1000. {
                        format!("{} km", short(f64::from(long) / 1000.))
                    } else {
                        format!("{} m", short(f64::from(long)))
                    };
                    paint_text(
                        &said,
                        point(left, low - px(17.)),
                        11.,
                        strong,
                        None,
                        window,
                        cx,
                    );
                });
            },
        )
        .size_full();
        div()
            .flex_none()
            .h(px(280.))
            .w_full()
            .rounded(px(5.))
            .bg(back)
            .overflow_hidden()
            .child(paint)
    }

    fn details(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut out = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .gap_1()
            .px_2()
            .pb_2();
        let prefix = self.pick.path();
        match self.pick.clone() {
            Pick::System => {
                out = out.child(self.head("What every run starts from"));
                out = self.rows(out, "", fields::SYSTEM, window, cx);
                let even = self.system["solver"]["even"].is_object();
                let names = vec!["Careful, as the motion asks".into(), "Even steps".into()];
                let combo = self.names("solver", "Steps", names, usize::from(even), window, cx);
                out = out.child(self.labeled("Steps", combo, ""));
                if even {
                    out = self.rows(out, "", fields::EVEN, window, cx);
                    out = out.child(self.line(
                        "Even steps are cheap, and wrong where bodies pass close by.",
                        "warning",
                    ));
                }
            }
            Pick::Body(id) => out = self.body_page(out, &id, window, cx),
            Pick::Post(_) => {
                out = self.rows(out, &prefix, fields::POST, window, cx);
                let bodies = self.others(None);
                let of = text(fields::at(&self.system, &format!("{prefix}body")));
                let at = bodies.iter().position(|(id, _)| *id == of).unwrap_or(0);
                let names = bodies.into_iter().map(|(_, n)| n).collect();
                let combo = self.names("post:body", "Stands on", names, at, window, cx);
                out = out.child(self.labeled("Stands on", combo, ""));
            }
            Pick::Region(_) => {
                let posts = self.all("posts");
                let of = fields::at(&self.system, &format!("{prefix}post")).clone();
                let at = posts.iter().position(|p| p["id"] == of).unwrap_or(0);
                let names = posts.iter().map(|p| text(&p["name"])).collect();
                let combo = self.names("region:post", "Light from", names, at, window, cx);
                out = out.child(self.labeled("Light from", combo, ""));
                out = self.rows(out, &prefix, fields::REGION, window, cx);
                out = out.child(self.line(
                    "Once a beat these fields of the region are written. An empty name leaves one out.",
                    "textDim",
                ));
            }
        }
        out
    }

    fn body_page(
        &mut self,
        mut out: Div,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let prefix = self.pick.path();
        let Some(body) = self.body(id) else {
            return out;
        };
        out = out.child(self.head("What every run starts from"));
        out = self.rows(out, &prefix, fields::BODY, window, cx);
        if self.grounded(id) {
            out = out.child(self.line(
                "Its radius is its planet's: change it in Planets.",
                "textDim",
            ));
        } else {
            out = self.rows(out, &prefix, fields::PLAIN, window, cx);
        }
        if let Some(facts) =
            (self.look["facts"].as_array().into_iter().flatten()).find(|f| f["id"] == id)
        {
            let of = |k: &str| facts[k].as_f64().unwrap_or_default();
            let mut words = format!(
                "Pulls at {} m/s² on its surface. Escape speed {} m/s.",
                short((of("surface") * 100.0).round() / 100.0),
                short(of("escape").round())
            );
            if let Some(round) = facts["round"].as_f64() {
                words += &format!(" One orbit takes {}.", clock(round));
            }
            out = out.child(self.line(words, "textDim"));
        }
        out = out.child(self.head("Motion at the start"));
        let orbit = &body["start"]["orbit"];
        let names = vec!["On an orbit".into(), "From a place, at a speed".into()];
        let combo = self.names(
            "body:motion",
            "Starts",
            names,
            usize::from(orbit.is_null()),
            window,
            cx,
        );
        out = out.child(self.labeled("Starts", combo, ""));
        if orbit.is_null() {
            out = self.rows(out, &prefix, fields::PLACED, window, cx);
        } else {
            let others = self.others(Some(id));
            let at = others
                .iter()
                .position(|(o, _)| orbit["around"] == json!(o))
                .unwrap_or(0);
            let names = others.into_iter().map(|(_, n)| n).collect();
            let combo = self.names("body:around", "Goes round", names, at, window, cx);
            out = out.child(self.labeled("Goes round", combo, ""));
            out = self.rows(out, &prefix, fields::ORBIT, window, cx);
        }
        out = out.child(self.head("Turning"));
        out = self.rows(out, &prefix, fields::SPIN, window, cx);
        for (key, part, inside) in fields::PARTS {
            out = out.child(self.row(part, &format!("{prefix}{}", part.at), window, cx));
            if !body[*key].is_null() {
                out = self.rows(out, &prefix, inside, window, cx);
            }
        }
        if body["star"].is_object() {
            out = self.life(out, &prefix, &body["star"]["life"], window, cx);
        }
        out
    }

    /// The phases a star goes through, as its author wrote them.
    fn life(
        &mut self,
        mut out: Div,
        prefix: &str,
        life: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = match &self.pick {
            Pick::Body(id) => id.clone(),
            _ => return out,
        };
        out = out.child(self.head("Its life, a made up course and not a model of real stars"));
        if !life.is_null() {
            out = self.rows(out, prefix, fields::LIFE, window, cx);
        }
        let any = life["phases"].as_array().is_some_and(|p| !p.is_empty());
        if any {
            out = out.child(self.line(
                "These rows say how it shines and how large it is, in place of the power, heat and radius above. Between two rows it changes evenly.",
                "textDim",
            ));
            let heads = ["Age, s", "Power, W", "Radius, m", "Heat, K"];
            let heads = heads.map(|h| div().w(px(84.)).flex_none().child(h));
            out = out.child(
                div()
                    .flex()
                    .flex_none()
                    .gap_1()
                    .pl_3()
                    .text_color(self.kit.c("textDim"))
                    .children(heads),
            );
        }
        for (k, phase) in life["phases"].as_array().into_iter().flatten().enumerate() {
            let at = format!("{prefix}star.life.phases.{k}");
            let name = text(&phase["name"]);
            let input = self.input(&format!("{at}.name"), "Phase", &name, 130., window, cx);
            let gone = at.clone();
            out = out.child(self.labeled(format!("Phase {}", k + 1), input, "").child(
                self.button(
                    SharedString::from(format!("{at}-gone")),
                    "Take this phase out",
                    "trash-2",
                    false,
                    false,
                    cx,
                    move |this, cx| this.change(json!({"do": "remove", "at": gone}), cx),
                ),
            ));
            for (r, row) in phase["rows"].as_array().into_iter().flatten().enumerate() {
                let mut line = div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .pl_3();
                for (key, label) in [
                    ("age", "Age"),
                    ("power", "Power"),
                    ("radius", "Radius"),
                    ("heat", "Heat"),
                ] {
                    let path = format!("{at}.rows.{r}.{key}");
                    let value = short(row[key].as_f64().unwrap_or_default());
                    let input = self.input(&path, label, &value, 84., window, cx);
                    line = line.child(input).children(self.why_not(&path));
                }
                out = out.child(line);
            }
        }
        out.child(div().flex().child(self.button(
            "systems-phase",
            "Add a phase",
            "plus",
            false,
            true,
            cx,
            move |this, cx| this.change(json!({"do": "phase", "body": id}), cx),
        )))
    }

    /// What is wrong, and what the running game says of everybody.
    fn troubles(&self) -> Div {
        let mut out = div().flex().flex_col().flex_none().px_2().gap_1();
        for (key, tone) in [("problems", "danger"), ("warnings", "warning")] {
            for trouble in self.look[key].as_array().into_iter().flatten() {
                out = out.child(self.line(text(&trouble["say"]), tone));
            }
        }
        out
    }

    fn numbers(&self) -> Div {
        let mut out = div().flex().flex_col().flex_none().px_2().pb_2().gap_1();
        let Some(r) = self.report.as_ref() else {
            return out;
        };
        out = out.child(self.head(match r.kind {
            Whose::Played => "Everybody in the running game",
            Whose::Forecast => "Forecast of the moment the scene shows",
        }));
        for row in &r.bodies {
            let mut words = format!(
                "{}: {} kg, {} m/s",
                row.name,
                short(row.mass),
                short(row.speed.round())
            );
            if let Some(power) = row.power {
                words += &format!(", {} W", short(power));
            }
            if !row.phase.is_empty() {
                words += &format!(", {}", row.phase);
            }
            if let Some(warm) = row.warm {
                words += &format!(", {warm:.1} °C, {:.0}% under ice", row.ice * 100.0);
            }
            out = out.child(self.line(words, "text"));
        }
        for post in &r.posts {
            let words = match post.light {
                Some([now, clear]) if clear > 0.0 => format!(
                    "{}: {now:.0} W/m², {:.0}% of the light is left",
                    post.name,
                    now / clear * 100.0
                ),
                Some(_) => format!("{}: night", post.name),
                None => format!("{}: unknown", post.name),
            };
            out = out.child(self.line(words, "text"));
        }
        out = out.child(self.line(
            format!(
                "Rounding error so far: {:.1e} of its energy. {} solver steps.",
                r.amiss, r.steps
            ),
            "textDim",
        ));
        for (at, what) in r.events.iter().take(8) {
            out = out.child(self.line(format!("{} in: {what}", clock(*at)), "textDim"));
        }
        out
    }
}

/// A field with a row of its own, which says itself why it wasn't taken.
fn is_row(at: &str) -> bool {
    at.starts_with("live:") || fields::find(at).is_some()
}

/// The next eclipses of one light post in words.
fn eclipses(one: &Value) -> Vec<String> {
    let name = text(&one["name"]);
    if let Some(why) = one["unknown"].as_str() {
        return vec![format!("{name}: the next eclipse is unknown, {why}")];
    }
    let all: Vec<String> = (one["next"].as_array().into_iter().flatten())
        .map(|next| {
            let of = |k: &str| next[k].as_f64().unwrap_or_default();
            let left = of("left") * 100.0;
            let how = if left < 0.05 {
                "the whole sun is covered".to_string()
            } else {
                format!("at its darkest {left:.0}% of the light is left")
            };
            format!(
                "{name}: eclipse after {}, for {}, {how}",
                clock(of("begins")),
                clock(of("ends") - of("begins")),
            )
        })
        .collect();
    if all.is_empty() {
        return vec![format!("{name}: no eclipse in that time")];
    }
    all
}

/// What a running system is doing, in words that need no color.
fn state_of(r: &Report) -> Vec<(String, &'static str)> {
    if !r.trouble.is_empty() {
        return vec![(format!("Unknown: {}", r.trouble), "danger")];
    }
    let pace = &r.pace;
    let now = if !pace.stopped.is_empty() {
        (format!("Stands still: {}", pace.stopped), "danger")
    } else if pace.paused {
        (format!("Held at {}", clock(r.seconds)), "warning")
    } else {
        (
            format!(
                "Running game, {} in, {} times as fast as play",
                clock(r.seconds),
                pace.speed
            ),
            "text",
        )
    };
    let mut all = vec![now];
    let slow = pace.reached < f64::from(pace.speed) * 0.95;
    if slow && !pace.paused && pace.stopped.is_empty() {
        all.push((
            format!(
                "It gets to {} times: more would take too long for one step, so time goes slower and nothing is left out",
                short((pace.reached * 10.0).round() / 10.0)
            ),
            "warning",
        ));
    }
    if r.owed > 0.0 {
        all.push((format!("{} still to get through", clock(r.owed)), "textDim"));
    }
    if !r.answer.is_empty() {
        all.push((r.answer.clone(), "warning"));
    }
    all
}

impl Focusable for SystemsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SystemsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = self.bar(cx);
        // What was typed has its answer beside it, if that field is in view.
        let refused = (self.refused.clone())
            .filter(|r| (r.at.as_ref()).is_none_or(|(at, _)| !at.contains('.') && !is_row(at)))
            .map(|r| self.line(r.why, "danger").px_2().py_1());
        let mut all = div().flex().flex_col().child(bar).children(refused);
        if self.system.is_null() {
            all = all.child(
                div().px_2().py_1().child(self.line(
                    "Planets go round as their Motion says. A star system has them, a star and whatever else you add pull on each other instead.",
                    "textDim",
                )),
            );
        } else {
            if self.running && self.system["on"] == true {
                let run = self.run(window, cx);
                all = all.child(run);
            }
            all = all.child(self.troubles());
            let list = self.list(cx);
            let map = self.map(window, cx);
            let details = self.details(window, cx);
            let wide = self.width >= WIDE;
            all = all.child(
                div()
                    .flex()
                    .when(!wide, |d| d.flex_col())
                    .child(div().when(wide, |d| d.w(px(190.))).flex_none().child(list))
                    .child(div().flex().flex_1().min_w(px(0.)).map(|d| {
                        if self.width >= SIDE {
                            d.child(details).child(map.w(relative(0.5)))
                        } else {
                            d.flex_col().child(map).child(details)
                        }
                    })),
            );
            all = all.child(self.numbers());
        }
        div()
            .id("systems-panel")
            .track_focus(&self.focus)
            .key_context("SystemsPanel")
            .size_full()
            .text_size(px(12.))
            .text_color(self.kit.c("text"))
            .bg(self.kit.c("panel"))
            .overflow_y_scroll()
            .child(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn eclipses_are_told_one_by_one() {
        let one = json!({"name": "Camp", "next": [
            {"begins": 60.0, "ends": 108.0, "deepest": 80.0, "left": 0.0},
            {"begins": 1300.0, "ends": 1340.0, "deepest": 1320.0, "left": 0.35},
        ]});
        assert_eq!(
            eclipses(&one),
            [
                "Camp: eclipse after 60 s, for 48 s, the whole sun is covered",
                "Camp: eclipse after 21 min 40 s, for 40 s, at its darkest 35% of the light is left",
            ]
        );
        let none = json!({"name": "Camp", "next": []});
        assert_eq!(eclipses(&none), ["Camp: no eclipse in that time"]);
    }

    #[test]
    fn what_runs_is_said_in_words() {
        let mut r = Report::default();
        r.pace.speed = 60;
        r.pace.reached = 60.0;
        assert!(state_of(&r)[0].0.starts_with("Running game"));
        r.pace.reached = 20.0;
        assert!(state_of(&r)[1].0.contains("20 times"));
        r.pace.paused = true;
        assert!(state_of(&r)[0].0.starts_with("Held"));
        r.pace.stopped = "two bodies met".into();
        assert!(state_of(&r)[0].0.starts_with("Stands still"));
        r.trouble = "the save is newer".into();
        assert_eq!(state_of(&r)[0].0, "Unknown: the save is newer");
        assert_eq!(clock(4000.0), "66 min 40 s");
        r.trouble.clear();
        r.answer = "Not done: it changed since".into();
        assert!(state_of(&r).iter().any(|l| l.0.starts_with("Not done")));
        assert_eq!(round_length(1300.0), 1000.0);
        assert_eq!(round_length(7.0e4), 5.0e4);
    }
}
