//! The Planets panel: the project's round worlds, everything that can be
//! set about the one that is open, the tools that work on its ground in the
//! scene view, and what the scene shows of it right now. Every change goes
//! to the project at once, in one undo step.
pub(super) mod fields;

use crate::{
    Editor, frame,
    workspace::{PanelId, tool_with_id},
};
use blockloom_core::planet::kernel::starter::Starter;
use blockloom_protocol::PlanetReport;
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_view::controls::{Combo, Control, Field as TextField};
use fields::{Field, Kind, Page};
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;

/// Narrower than this, the tabs lose their words.
const WIDE: f64 = 620.;

const STARTERS: [(Starter, &str); 5] = [
    (Starter::Temperate, "Seas and green land"),
    (Starter::Ocean, "Mostly ocean"),
    (Starter::Desert, "Desert"),
    (Starter::Ice, "Ice"),
    (Starter::Moon, "Airless moon"),
];

/// What the Planet tool does, its words, and the icon of its button.
const TOOLS: [(&str, &str, &str); 13] = [
    ("raise", "Raise", "chevrons-up"),
    ("lower", "Lower", "chevrons-down"),
    ("level", "Level", "minus"),
    ("soften", "Soften", "waves"),
    ("dig", "Dig", "pickaxe"),
    ("fill", "Fill in", "box"),
    ("feature", "Put a landmark", "map-pin"),
    ("move", "Move the chosen one", "move"),
    ("paintShore", "Paint shore", "brush"),
    ("paintLow", "Paint low land", "brush"),
    ("paintRock", "Paint rock", "brush"),
    ("paintSnow", "Paint snow", "brush"),
    ("stand", "Stand the scene here", "flag"),
];

/// A command for the project, and what its answer is for.
pub(super) enum Ask {
    Do {
        cmd: &'static str,
        args: Value,
        token: Option<u64>,
    },
    /// Takes the Planet tool up in the scene view, or puts it down.
    Tool(bool),
}

#[derive(Clone, Debug, PartialEq)]
enum Wait {
    Change,
    Look(String),
}

struct Input {
    control: Entity<StitchControl>,
    owner: String,
    value: String,
}

/// What a new planet begins as.
#[derive(Clone, Debug)]
struct Wish {
    name: String,
    starter: usize,
    radius: f64,
}

pub(super) struct PlanetsPanel {
    kit: Rc<Kit>,
    focus: FocusHandle,
    width: f64,
    pub(super) shown: bool,
    page: Page,
    planets: Vec<Value>,
    /// Body ids that the open scene shows.
    here: Vec<String>,
    open: Option<String>,
    /// The landmark or dig site that is picked.
    chosen: Option<String>,
    inputs: HashMap<String, Input>,
    refused: Option<String>,
    report: Option<PlanetReport>,
    look: Value,
    waits: HashMap<u64, Wait>,
    next: u64,
    /// What the scene view is asked to show.
    watch: Value,
    told: Value,
    hand: Value,
    holding: bool,
    wish: Wish,
    making: bool,
}

impl EventEmitter<Ask> for PlanetsPanel {}

impl Editor {
    pub(crate) fn ensure_planets(&mut self, cx: &mut Context<Self>) -> Entity<PlanetsPanel> {
        if let Some(panel) = &self.planets {
            return panel.clone();
        }
        let panel = cx.new(|cx| PlanetsPanel::new(self.kit.clone(), cx));
        cx.subscribe(&panel, move |this, source, ask: &Ask, cx| {
            if this.planets.as_ref() != Some(&source) {
                return;
            }
            match ask {
                Ask::Do { cmd, args, token } => {
                    let mut args = args.clone();
                    if let Some(token) = token {
                        args["_planets"] = (*token).into();
                    }
                    this.request(cmd, args, cx);
                }
                Ask::Tool(on) => this.hold_planet_tool(*on, cx),
            }
        })
        .detach();
        self.planets = Some(panel.clone());
        self.sync_planets(cx);
        panel
    }

    /// Opens a planet by its body id, wherever the panel is.
    pub(super) fn open_planet(
        &mut self,
        body: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.ensure_planets(cx);
        self.reveal_dock_panel(PanelId::Planets, window, cx);
        panel.update(cx, |panel, cx| panel.show(Some(body), cx));
        self.sync_planets(cx);
    }

    pub(super) fn sync_planets(&mut self, cx: &mut Context<Self>) {
        let holding = self.planet_tool_held();
        if let Some(panel) = &self.planets {
            panel.update(cx, |panel, cx| {
                if panel.holding != holding {
                    panel.holding = holding;
                    cx.notify();
                }
                panel.sync(&self.state, cx);
            });
        }
    }

    pub(super) fn sync_planets_run(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.planets
            && panel.read(cx).shown
        {
            panel.update(cx, |panel, cx| panel.follow(&self.state, cx));
        }
    }

    /// Nothing is drawn or counted for the panel while it is away.
    pub(super) fn show_planets(&mut self, cx: &mut Context<Self>) {
        let shown = self.panel_visible_anywhere(&PanelId::Planets);
        if let Some(panel) = &self.planets
            && panel.read(cx).shown != shown
        {
            panel.update(cx, |panel, cx| {
                panel.shown = shown;
                if !shown {
                    cx.emit(Ask::Tool(false));
                }
                panel.tell(cx);
                panel.look_again(cx);
            });
        }
    }

    pub(super) fn planets_reply(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &self.planets {
            panel.update(cx, |panel, cx| panel.answer(token, result, cx));
        }
    }
}

impl PlanetsPanel {
    fn new(kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        Self {
            kit,
            focus: cx.focus_handle(),
            width: 0.,
            shown: false,
            page: Page::Shape,
            planets: vec![],
            here: vec![],
            open: None,
            chosen: None,
            inputs: HashMap::new(),
            refused: None,
            report: None,
            look: Value::Null,
            waits: HashMap::new(),
            next: 1,
            watch: json!({
                "fromOrbit": false, "levels": false, "seams": false,
                "support": false, "gravity": false,
            }),
            told: Value::Null,
            hand: json!({
                "tool": "raise", "size": 20.0, "amount": 4.0, "kind": "Peak", "chosen": "",
            }),
            holding: false,
            wish: Wish {
                name: String::new(),
                starter: 0,
                radius: 2000.0,
            },
            making: false,
        }
    }

    // ── What the project says ───────────────────────────────────────────

    pub(super) fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        let project = &state["project"];
        let planets = project["planets"].as_array().cloned().unwrap_or_default();
        let here: Vec<String> = (project["actors"].as_array().into_iter().flatten())
            .flat_map(|a| a["components"].as_array().into_iter().flatten())
            .filter(|c| c["component"] == "Planet")
            .map(|c| text(&c["planet"]["body"]))
            .collect();
        if self.here != here {
            self.here = here;
            cx.notify();
        }
        if self.planets != planets {
            self.planets = planets;
            self.look_again(cx);
            cx.notify();
        }
        if self.planet().is_none() {
            let first = self.planets.first().map(|p| text(&p["body"]));
            if self.open != first {
                self.show(first, cx);
            }
        }
        if self
            .chosen
            .as_ref()
            .is_some_and(|id| self.place(id).is_none())
        {
            self.choose(None, cx);
        }
        self.follow(state, cx);
    }

    fn planet(&self) -> Option<&Value> {
        let open = self.open.as_deref()?;
        self.planets.iter().find(|p| p["body"] == open)
    }

    /// A landmark or a dig site of the open planet, and which list has it.
    fn place(&self, id: &str) -> Option<(&'static str, &Value)> {
        let planet = self.planet()?;
        ["features", "sites"].into_iter().find_map(|list| {
            let all = planet[list].as_array()?;
            Some((list, all.iter().find(|v| v["id"] == id)?))
        })
    }

    fn follow(&mut self, state: &Value, cx: &mut Context<Self>) {
        let report = Option::<PlanetReport>::deserialize(&state["status"]["planet"]);
        let report = report.unwrap_or_default();
        let report = report.filter(|r| Some(&r.body) == self.open.as_ref());
        if report.is_some() && self.report != report {
            self.report = report;
            cx.notify();
        }
    }

    fn show(&mut self, body: Option<String>, cx: &mut Context<Self>) {
        self.open = body;
        self.inputs.clear();
        (self.report, self.refused, self.look) = (None, None, Value::Null);
        self.choose(None, cx);
        self.tell(cx);
        self.look_again(cx);
        cx.notify();
    }

    fn choose(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.hand["chosen"] = json!(id.clone().unwrap_or_default());
        if self.chosen != id {
            self.chosen = id;
            self.hold(cx);
        }
        cx.notify();
    }

    /// Tells the scene what to show of which planet.
    fn tell(&mut self, cx: &mut Context<Self>) {
        let mut watch = json!({});
        if self.shown && self.open.is_some() {
            watch = self.watch.clone();
            watch["body"] = json!(self.open);
        }
        if self.told != watch {
            self.told = watch.clone();
            self.ask("watch_planet", watch, None, cx);
        }
    }

    fn hold(&mut self, cx: &mut Context<Self>) {
        let hand = self.hand.clone();
        self.ask("hold_planet_tool", hand, Some(Wait::Change), cx);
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
        cx.emit(Ask::Do { cmd, args, token });
    }

    fn ask_open(&mut self, cmd: &'static str, mut args: Value, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            args["body"] = json!(open);
            self.ask(cmd, args, Some(Wait::Change), cx);
        }
    }

    fn change(&mut self, one: Value, cx: &mut Context<Self>) {
        self.ask_open("change_planet", json!({"changes": [one]}), cx);
    }

    /// Has the planet looked over, one look at a time.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.open.clone().filter(|_| self.shown) else {
            return;
        };
        if !self.waits.values().any(|w| matches!(w, Wait::Look(_))) {
            let args = json!({ "body": open });
            self.ask("check_planet", args, Some(Wait::Look(open)), cx);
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
                let look = result.unwrap_or_default();
                let stale = self.planet().is_some_and(|p| look["planet"] != *p);
                if self.open.as_ref() == Some(&of) {
                    self.look = look;
                }
                if stale || self.open.as_ref() != Some(&of) {
                    self.look_again(cx);
                }
            }
            (Some(Wait::Change), Ok(made)) => {
                self.refused = None;
                if let Some(body) = made["body"].as_str() {
                    self.making = false;
                    self.show(Some(body.to_string()), cx);
                }
            }
            (Some(Wait::Change), Err(why)) => self.refused = Some(why),
            (None, _) => {}
        }
        cx.notify();
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let args = json!({
            "name": self.wish.name,
            "starter": STARTERS[self.wish.starter].0,
            "radius": self.wish.radius,
        });
        self.ask("create_planet", args, Some(Wait::Change), cx);
    }

    /// Asks for a file, then has the planet written to it or read from it.
    fn file(&mut self, out: bool, cx: &mut Context<Self>) {
        let name = self.planet().map_or_else(String::new, |p| text(&p["name"]));
        let folder = std::env::home_dir().unwrap_or_default();
        let wanted = if out {
            let name = format!("{name}.blockplanet");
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
            let args = json!({"path": path.to_string_lossy()});
            let _ = panel.update(cx, |panel, cx| {
                if out {
                    panel.ask_open("export_planet", args, cx);
                } else {
                    panel.ask("import_planet", args, Some(Wait::Change), cx);
                }
            });
        })
        .detach();
    }

    // ── Fields ──────────────────────────────────────────────────────────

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
        // Put back, and filled again from the document if this goes through.
        let was = input.value.clone();
        input.control.update(cx, |c, cx| c.set_text(&was, cx));
        self.put(path, &raw, cx);
    }

    fn owner(&self) -> String {
        let chosen = self.chosen.as_deref().unwrap_or_default();
        format!("{}/{chosen}", self.open.as_deref().unwrap_or_default())
    }

    /// A field of what is shown by its whole path.
    fn field_of(&self, path: &str) -> Option<&'static Field> {
        if let Some((list, rest)) = path.split_once('.')
            && let Some((_, name)) = rest.split_once('.')
        {
            let all = match list {
                "features" => fields::FEATURE,
                "sites" => fields::SITE,
                _ => &[],
            };
            return all.iter().find(|f| f.at == name);
        }
        (fields::of(self.page).iter())
            .flat_map(|(_, fields)| *fields)
            .find(|f| f.at == path)
    }

    fn put(&mut self, path: &str, raw: &str, cx: &mut Context<Self>) {
        let number = raw.trim().trim_end_matches('m').trim().parse::<f64>();
        match path {
            "wish:name" => self.wish.name = raw.trim().into(),
            "wish:radius" => match number {
                Ok(v) => self.wish.radius = v,
                Err(_) => self.refused = Some("Radius: write a number of metres".into()),
            },
            "hand:size" | "hand:amount" => match number {
                Ok(v) => {
                    self.hand[&path[5..]] = json!(v);
                    self.hold(cx);
                }
                Err(_) => self.refused = Some("Write a number".into()),
            },
            "place:at" => match latitude_longitude(raw) {
                Some(at) => {
                    if let Some((list, id)) = self.chosen_place() {
                        let change =
                            json!({"do": "set", "at": format!("{list}.{id}.at"), "to": at});
                        self.change(change, cx);
                    }
                }
                None => {
                    self.refused = Some("Write a latitude and a longitude, like 31, 18".into());
                }
            },
            _ => {
                if let Some(field) = self.field_of(path) {
                    match fields::read(field, raw) {
                        Ok(to) => self.change(json!({"do": "set", "at": path, "to": to}), cx),
                        Err(why) => self.refused = Some(why),
                    }
                }
            }
        }
        cx.notify();
    }

    fn chosen_place(&self) -> Option<(&'static str, String)> {
        let id = self.chosen.clone()?;
        Some((self.place(&id)?.0, id))
    }

    fn labeled(&self, label: &'static str, control: impl IntoElement, unit: &'static str) -> Div {
        let dim = self.kit.c("textDim");
        div()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(26.))
            .gap_2()
            .child(div().w(px(170.)).flex_none().text_color(dim).child(label))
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
        let value = self
            .planet()
            .map_or(&Value::Null, |p| fields::at(p, path))
            .clone();
        let shown = fields::show(field.kind, &value);
        match field.kind {
            Kind::Part => {
                let (on, path) = (shown == "true", path.to_string());
                let mark = self.mark(path.clone(), field.label, on, cx, move |this, cx| {
                    this.put(&path, if on { "false" } else { "true" }, cx);
                });
                self.labeled(field.label, mark, "")
            }
            Kind::Choice(options) => {
                let combo = self.combo(path, field.label, &shown, options, window, cx);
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
                let input = self.input(path, field.label, &shown, 110., window, cx);
                self.labeled(field.label, input, unit)
            }
            Kind::Text => {
                let input = self.input(path, field.label, &shown, 190., window, cx);
                self.labeled(field.label, input, "")
            }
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

    fn input(
        &mut self,
        path: &str,
        label: &'static str,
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
        if input.owner != owner || input.value != value {
            input.owner = owner;
            input.value = value.into();
            input
                .control
                .update(cx, |field, cx| field.set_text(&input.value, cx));
        }
        input.control.clone()
    }

    fn combo(
        &mut self,
        path: &str,
        label: &str,
        value: &str,
        options: &[(&'static str, &'static str)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let names = options
            .iter()
            .map(|(_, label)| (*label).to_string())
            .collect();
        let at = options.iter().position(|(v, _)| *v == value).unwrap_or(0);
        self.names(path, label, names, at, window, cx)
    }

    /// The same of names that aren't known beforehand.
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
                view.set_accessible_name(Some(label.into()), cx);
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

    /// Acts on the choice `index` of the list at `path`.
    fn chose(&mut self, path: &str, index: usize, cx: &mut Context<Self>) {
        match path {
            "open" => {
                let body = self.planets.get(index).map(|p| text(&p["body"]));
                if body.is_some() && body != self.open {
                    self.finish_fields(cx);
                    self.show(body, cx);
                }
            }
            "wish:starter" => {
                self.wish.starter = index.min(STARTERS.len() - 1);
                cx.notify();
            }
            "hand:kind" => {
                if let Some((kind, _)) = fields::KINDS.get(index) {
                    self.hand["kind"] = json!(kind);
                    self.hold(cx);
                }
            }
            _ => {
                if let Some(Kind::Choice(options)) = self.field_of(path).map(|f| f.kind)
                    && let Some((value, _)) = options.get(index)
                {
                    self.put(path, value, cx);
                }
            }
        }
    }

    // ── Drawing ─────────────────────────────────────────────────────────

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

    fn bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let wide = self.width >= WIDE;
        let names: Vec<String> = self.planets.iter().map(|p| text(&p["name"])).collect();
        let picker = (!names.is_empty()).then(|| {
            let at = (self.planets.iter()).position(|p| Some(text(&p["body"])) == self.open);
            self.names("open", "Which planet", names, at.unwrap_or(0), window, cx)
        });
        let some = self.open.is_some();
        let here = self.open.as_ref().is_some_and(|b| self.here.contains(b));
        let bar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .min_h(px(34.))
            .px_2()
            .border_b_1()
            .border_color(self.kit.c("borderSoft"))
            .children(picker);
        bar.child(self.button(
            "planets-new",
            "New planet",
            "plus",
            self.making,
            true,
            cx,
            |this, _| {
                this.making = !this.making;
            },
        ))
        .when(some && !here, |d| {
            d.child(self.button(
                "planets-add",
                "Add to this scene",
                "map-pin",
                false,
                true,
                cx,
                |this, cx| {
                    this.ask_open("add_planet", json!({}), cx);
                },
            ))
        })
        .when(some, |d| {
            d.child(self.button(
                "planets-copy",
                "Copy",
                "copy",
                false,
                wide,
                cx,
                |this, cx| {
                    this.ask_open("copy_planet", json!({}), cx);
                },
            ))
            .child(self.button(
                "planets-out",
                "Save to a file",
                "download",
                false,
                wide,
                cx,
                |this, cx| {
                    this.file(true, cx);
                },
            ))
        })
        .child(self.button(
            "planets-in",
            "Open a planet file",
            "upload",
            false,
            wide,
            cx,
            |this, cx| {
                this.file(false, cx);
            },
        ))
        .when(some, |d| {
            d.child(self.button(
                "planets-remove",
                "Remove",
                "trash-2",
                false,
                false,
                cx,
                |this, cx| {
                    this.ask_open("remove_planet", json!({"force": true}), cx);
                },
            ))
        })
    }

    fn maker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const KINDS: [(&str, &str); 5] = {
            let mut all = [("", ""); 5];
            let mut k = 0;
            while k < 5 {
                all[k] = (STARTERS[k].1, STARTERS[k].1);
                k += 1;
            }
            all
        };
        let (name, radius) = (self.wish.name.clone(), self.wish.radius);
        let name = self.input("wish:name", "Name", &name, 190., window, cx);
        let radius = self.input(
            "wish:radius",
            "Radius",
            &radius.to_string(),
            110.,
            window,
            cx,
        );
        let kind = self.combo(
            "wish:starter",
            "Starts as",
            STARTERS[self.wish.starter].1,
            &KINDS,
            window,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .p_2()
            .border_b_1()
            .border_color(self.kit.c("borderSoft"))
            .child(self.labeled("Name", name, ""))
            .child(self.labeled("Starts as", kind, ""))
            .child(self.labeled("Radius", radius, "m"))
            .child(self.line(
                "2000 metres is a small world to walk round. Everything can be changed later.",
                "textDim",
            ))
            .child(div().flex().child(self.button(
                "planets-make",
                "Make it",
                "check",
                false,
                true,
                cx,
                |this, cx| {
                    this.create(cx);
                },
            )))
    }

    /// What the scene view shows of it, and the tools for its ground.
    fn scene(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let wide = self.width >= WIDE;
        let mut shows = div().flex().flex_none().flex_wrap().items_center().gap_1();
        for (key, label, glyph) in [
            ("fromOrbit", "From orbit", "globe"),
            ("levels", "Detail levels", "layers"),
            ("seams", "Seams", "grid-3x3"),
            ("support", "Solid ground", "footprints"),
            ("gravity", "Gravity", "arrow-down"),
        ] {
            let on = self.watch[key] == true;
            shows = shows.child(self.button(
                key,
                label,
                glyph,
                on,
                wide || key == "fromOrbit",
                cx,
                move |this, cx| {
                    this.watch[key] = json!(!on);
                    this.tell(cx);
                },
            ));
        }
        let hand = text(&self.hand["tool"]);
        let mut tools = div().flex().flex_none().flex_wrap().items_center().gap_1();
        for (key, label, glyph) in TOOLS {
            let on = self.holding && hand == key;
            tools = tools.child(
                self.button(key, label, glyph, on, wide, cx, move |this, cx| {
                    this.finish_fields(cx);
                    if !on {
                        this.hand["tool"] = json!(key);
                        let amount = if key == "soften" { 0.6 } else { 4.0 };
                        if (key == "soften") != (this.hand["amount"].as_f64() <= Some(1.0)) {
                            this.hand["amount"] = json!(amount);
                        }
                        this.hold(cx);
                    }
                    cx.emit(Ask::Tool(!on));
                }),
            );
        }
        let held = self.holding.then(|| {
            let (size, amount) = (
                self.hand["size"].to_string(),
                self.hand["amount"].to_string(),
            );
            let size = self.input("hand:size", "Brush size", &size, 70., window, cx);
            let mut row = div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(self.line("Size", "textDim"))
                .child(size);
            if matches!(hand.as_str(), "raise" | "lower" | "soften" | "feature") {
                let amount = self.input("hand:amount", "How much", &amount, 70., window, cx);
                let label = match hand.as_str() {
                    "soften" => "Share",
                    "feature" => "Height",
                    _ => "Metres",
                };
                row = row.child(self.line(label, "textDim")).child(amount);
            }
            if hand == "feature" {
                let kind = text(&self.hand["kind"]);
                row = row.child(self.combo(
                    "hand:kind",
                    "Landmark",
                    &kind,
                    fields::KINDS,
                    window,
                    cx,
                ));
            }
            row.child(self.line("Drag over the planet in the scene view.", "textDim"))
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(self.kit.c("borderSoft"))
            .child(shows)
            .child(tools)
            .children(held)
    }

    fn places(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let planet = self.planet().cloned().unwrap_or_default();
        let mut list = div().flex().flex_col().flex_none().gap(px(1.));
        for (key, glyph) in [("features", "mountain"), ("sites", "pickaxe")] {
            for one in planet[key].as_array().into_iter().flatten() {
                let id = text(&one["id"]);
                let picked = self.chosen.as_ref() == Some(&id);
                let (name, hover) = (text(&one["name"]), self.kit.c("hover"));
                let of = id.clone();
                list = list.child(
                    div()
                        .id(SharedString::from(format!("planets-place-{id}")))
                        .role(Role::ListItem)
                        .aria_label(name.clone())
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
                        .child(name)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.finish_fields(cx);
                            this.choose(Some(of.clone()), cx);
                        })),
                );
            }
        }
        let strokes = planet["strokes"].as_array().map_or(0, Vec::len);
        let mut out = div().flex().flex_col().gap_1().child(list);
        if planet["features"].is_null() && planet["sites"].is_null() {
            out = out.child(self.line(
                "Nothing was put here by hand yet. Pick Put a landmark above and click the planet.",
                "textDim",
            ));
        }
        if let Some((list, id)) = self.chosen_place() {
            let at = fields::at(&planet, &format!("{list}.{id}.at"));
            let at = format!(
                "{:.3}, {:.3}",
                at[0].as_f64().unwrap_or_default(),
                at[1].as_f64().unwrap_or_default()
            );
            let all = if list == "features" {
                fields::FEATURE
            } else {
                fields::SITE
            };
            for field in all {
                out = out.child(self.row(field, &format!("{list}.{id}.{}", field.at), window, cx));
            }
            let where_it_is =
                self.input("place:at", "Latitude and longitude", &at, 190., window, cx);
            out = out
                .child(self.labeled("Latitude and longitude", where_it_is, ""))
                .child(div().flex().child(self.button(
                    "planets-place-remove",
                    "Remove it",
                    "trash-2",
                    false,
                    true,
                    cx,
                    move |this, cx| this.change(json!({"do": "remove", "id": id}), cx),
                )));
        }
        if strokes > 0 {
            let last = planet["strokes"][strokes - 1]["id"].to_string();
            out = out
                .child(self.head(format!("{strokes} brush strokes")))
                .child(div().flex().child(self.button(
                    "planets-stroke-remove",
                    "Remove the last one",
                    "trash-2",
                    false,
                    true,
                    cx,
                    move |this, cx| this.change(json!({"do": "remove", "id": last}), cx),
                )));
        }
        out
    }

    fn overview(&self) -> Div {
        let mut out = div().flex().flex_col().gap_1();
        let all = |key: &str| self.look[key].as_array().cloned().unwrap_or_default();
        for (key, tone) in [("problems", "danger"), ("warnings", "warning")] {
            for trouble in all(key) {
                out = out.child(self.line(text(&trouble["say"]), tone));
            }
        }
        if let Some(facts) = self.look["facts"].as_object() {
            let of = |key: &str| facts[key].as_f64().unwrap_or_default();
            out = out
                .child(self.head("The ground"))
                .child(self.line(
                    format!(
                        "Up to {} m high and {} m deep",
                        of("highest"),
                        -of("lowest")
                    ),
                    "text",
                ))
                .child(self.line(format!("{} m once round", of("round")), "text"))
                .child(self.line(
                    format!(
                        "Cells of {:.2} m after {} levels of detail",
                        of("cell"),
                        of("levels")
                    ),
                    "text",
                ));
        }
        let scenes: Vec<String> = all("scenes").iter().map(text).collect();
        out = out.child(self.line(
            if scenes.is_empty() {
                "In no scene yet".into()
            } else {
                format!("In {}", scenes.join(", "))
            },
            "textDim",
        ));
        let Some(r) = &self.report else {
            return out.child(self.head("Nothing of it is on screen right now"));
        };
        let waiting = if r.waiting > 0 {
            format!(", {} on their way", r.waiting)
        } else {
            String::new()
        };
        out = out
            .child(self.head("On screen"))
            .child(self.line(
                format!("{} tiles, {} under the horizon{waiting}", r.tiles, r.hidden),
                "text",
            ))
            .child(self.line(
                if r.whole {
                    "Covered all the way round"
                } else {
                    "Part of it has no ground to show"
                },
                if r.whole { "text" } else { "danger" },
            ))
            .child(self.line(
                format!(
                    "{} triangles, {:.1} MB of ground kept",
                    r.triangles, r.megabytes
                ),
                "text",
            ));
        if r.coarser > 1.05 {
            out = out.child(self.line(
                format!(
                    "Drawn {:.1} times coarser than asked, to keep to its limit",
                    r.coarser
                ),
                "warning",
            ));
        }
        if let Some(gaps) = r.seams {
            out = out.child(match gaps {
                0 => self.line("Every edge meets another", "text"),
                n => self.line(format!("{n} edges meet nothing"), "danger"),
            });
        }
        let pull = match r.fall.as_str() {
            "scene" => "The scene's own gravity holds".to_string(),
            "unknown" => "Nobody knows how things fall here".to_string(),
            _ if r.pull == 0.0 => "Nothing pulls here".to_string(),
            _ => format!("Things fall at {:.2} m/s² here", r.pull),
        };
        out = out
            .child(self.head("Where the camera is"))
            .child(self.line(
                format!(
                    "{:.2}, {:.2}, {:.1} m over the ground",
                    r.at[0], r.at[1], r.height
                ),
                "text",
            ))
            .child(self.line(
                pull,
                if r.fall == "unknown" {
                    "danger"
                } else {
                    "text"
                },
            ));
        if r.stood_on > 0 {
            out = out.child(self.line(
                format!("{} pieces of ground can be stood on", r.stood_on),
                "text",
            ));
        }
        if r.changes > 0 {
            out = out.child(self.line(
                format!("{} changes were made while playing", r.changes),
                "text",
            ));
        }
        if !r.sky.is_empty() {
            out = out.child(self.line(r.sky.clone(), "danger"));
        }
        out
    }
}

/// A latitude and a longitude as somebody writes them.
fn latitude_longitude(raw: &str) -> Option<[f64; 2]> {
    let mut parts = raw.split([',', ' ']).filter(|p| !p.is_empty());
    let at = [parts.next()?.parse().ok()?, parts.next()?.parse().ok()?];
    let fits = parts.next().is_none() && f64::abs(at[0]) <= 90.0 && f64::abs(at[1]) <= 360.0;
    fits.then_some(at)
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

impl Focusable for PlanetsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PlanetsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = self.bar(window, cx);
        let maker = (self.making || self.planets.is_empty()).then(|| self.maker(window, cx));
        let some = self.planet().is_some();
        let scene = some.then(|| self.scene(window, cx));
        let tabs = some.then(|| {
            let mut row = div().flex().flex_none().flex_wrap().gap_1().px_2().py_1();
            for (page, id, label, glyph) in Page::ALL {
                let on = self.page == page;
                row = row.child(self.button(
                    id,
                    label,
                    glyph,
                    on,
                    self.width >= WIDE,
                    cx,
                    move |this, cx| {
                        this.finish_fields(cx);
                        this.page = page;
                    },
                ));
            }
            row
        });
        let mut body = div().flex().flex_col().gap_1().px_2().pb_2();
        if some {
            body = match self.page {
                Page::Places => {
                    let places = self.places(window, cx);
                    body.child(places)
                }
                Page::Look => body.child(self.overview()),
                page => {
                    for (title, rows) in fields::of(page) {
                        body = body.child(self.head(*title));
                        for field in *rows {
                            let part = field.at.split('.').next().unwrap_or_default();
                            let gone = matches!(part, "sea" | "air" | "clouds")
                                && field.kind != Kind::Part
                                && self.planet().is_some_and(|p| p[part].is_null());
                            if !gone {
                                body = body.child(self.row(field, field.at, window, cx));
                            }
                        }
                    }
                    body
                }
            };
        }
        let refused = (self.refused.clone()).map(|why| self.line(why, "danger").px_2().py_1());
        div()
            .id("planets-panel")
            .track_focus(&self.focus)
            .key_context("PlanetsPanel")
            .size_full()
            .text_size(px(12.))
            .text_color(self.kit.c("text"))
            .bg(self.kit.c("panel"))
            // All of it scrolls: docked below, little more than its tools fit.
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(bar)
                    .children(maker)
                    .children(scene)
                    .children(tabs)
                    .children(refused)
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn places_are_read_as_people_write_them() {
        assert_eq!(latitude_longitude("31, -18.5"), Some([31.0, -18.5]));
        assert_eq!(latitude_longitude("31 18"), Some([31.0, 18.0]));
        assert_eq!(latitude_longitude("95, 0"), None);
        assert_eq!(latitude_longitude("north"), None);
    }
}
