//! The Machines panel: one machine's parts and how they are wired, whole
//! machines worked out between places of the scene, what a check says, and
//! the machine itself while the game runs. Every change goes to the project
//! at once, in one undo step.
mod form;
mod pages;

use crate::{
    Editor, frame,
    workspace::{PanelId, tool_with_id},
};
use blockloom_core::machine::MachineSpec;
use blockloom_core::machine::sense::Watched;
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Combo, Control, Field as TextField};
use form::{Act, ActorInfo, Field, Group, Kind, Row};
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::rc::Rc;

/// Narrower than this, what is picked goes under the list.
const WIDE: f64 = 560.;

/// A command for the project, and what its answer is for. Without one the
/// answer doesn't matter.
pub(super) struct Ask {
    cmd: &'static str,
    args: Value,
    token: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Parts,
    Make,
    Check,
    Live,
}

/// What an answer is for.
#[derive(Clone, Debug, PartialEq)]
enum Wait {
    /// A change of the document that led to this revision.
    Save(u64),
    /// Something that ends with this machine's list changing.
    Change,
    Made,
    Check(String, u64),
    Offers,
    Repairs,
    Try,
}

struct Input {
    control: Entity<StitchControl>,
    owner: (String, Group, usize),
    value: String,
}

/// What somebody asks for on the Make page.
#[derive(Clone, Debug, Default)]
struct Wish {
    places: Vec<String>,
    locks: BTreeSet<&'static str>,
    steps: u32,
    seed: u64,
}

pub(super) struct MachinesPanel {
    kit: Rc<Kit>,
    focus: FocusHandle,
    width: f64,
    shown: bool,
    page: Page,
    /// The open machine's actor.
    open: Option<String>,
    /// The project's own document as last read, and the one worked on.
    seen: Value,
    draft: Value,
    spec: MachineSpec,
    /// Revisions that were sent and not seen in the project yet.
    owed: VecDeque<u64>,
    pick: (Group, usize),
    inputs: HashMap<String, Input>,
    actors: Vec<ActorInfo>,
    selected: String,
    refused: Option<String>,
    running: bool,
    report: Option<Watched>,
    told: Option<String>,
    waits: HashMap<u64, Wait>,
    next: u64,
    check: Value,
    wish: Wish,
    offers: Vec<Value>,
    outlined: Option<String>,
    repairs: Option<Vec<Value>>,
    tried: Value,
    /// Why the last thing asked for on a page can't be had.
    sorry: Option<String>,
}

impl EventEmitter<Ask> for MachinesPanel {}

impl Editor {
    pub(crate) fn ensure_machines(&mut self, cx: &mut Context<Self>) -> Entity<MachinesPanel> {
        if let Some(panel) = &self.machines {
            return panel.clone();
        }
        let panel = cx.new(|cx| MachinesPanel::new(self.kit.clone(), cx));
        cx.subscribe(&panel, move |this, source, ask: &Ask, cx| {
            if this.machines.as_ref() == Some(&source) {
                let mut args = ask.args.clone();
                if let Some(token) = ask.token {
                    args["_machines"] = token.into();
                }
                this.request(ask.cmd, args, cx);
            }
        })
        .detach();
        self.machines = Some(panel.clone());
        self.sync_machines(cx);
        panel
    }

    /// Opens the machine on `actor`, wherever the panel is.
    pub(super) fn open_machine(
        &mut self,
        actor: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.ensure_machines(cx);
        self.reveal_dock_panel(PanelId::Machines, window, cx);
        panel.update(cx, |panel, cx| {
            panel.finish_fields(cx);
            panel.show(Some(actor), cx);
        });
        self.sync_machines(cx);
    }

    pub(super) fn sync_machines(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.machines {
            panel.update(cx, |panel, cx| panel.sync(&self.state, cx));
        }
    }

    /// A new look at the running game, several times a second.
    pub(super) fn sync_machines_run(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.machines
            && panel.read(cx).shown
        {
            panel.update(cx, |panel, cx| panel.follow(&self.state, cx));
        }
    }

    /// A machine is only drawn and followed while the panel is open.
    pub(super) fn show_machines(&mut self, cx: &mut Context<Self>) {
        let shown = self.panel_visible_anywhere(&PanelId::Machines);
        if let Some(panel) = &self.machines
            && panel.read(cx).shown != shown
        {
            panel.update(cx, |panel, cx| {
                panel.shown = shown;
                panel.tell(cx);
                panel.look_again(cx);
            });
        }
    }

    pub(super) fn machines_reply(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &self.machines {
            panel.update(cx, |panel, cx| panel.answer(token, result, cx));
        }
    }
}

impl MachinesPanel {
    fn new(kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        Self {
            kit,
            focus: cx.focus_handle(),
            width: 0.,
            shown: false,
            page: Page::Parts,
            open: None,
            seen: Value::Null,
            draft: form::open(&MachineSpec::default()),
            spec: MachineSpec::default(),
            owed: VecDeque::new(),
            pick: (Group::Machine, 0),
            inputs: HashMap::new(),
            actors: vec![],
            selected: String::new(),
            refused: None,
            running: false,
            report: None,
            told: None,
            waits: HashMap::new(),
            next: 1,
            check: Value::Null,
            wish: Wish {
                places: vec![String::new(), String::new()],
                seed: 1,
                ..Default::default()
            },
            offers: vec![],
            outlined: None,
            repairs: None,
            tried: Value::Null,
            sorry: None,
        }
    }

    // ── What the project says ───────────────────────────────────────────

    pub(super) fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        let project = &state["project"];
        let actors = form::actors(project);
        if self.actors != actors {
            self.actors = actors;
            cx.notify();
        }
        let selected = state["selected_actor"].as_str();
        let selected = selected.unwrap_or_default();
        // Picking a machine in the scene opens it here.
        if self.selected != selected {
            self.selected = selected.to_string();
            if self.is_machine(selected) && self.open.as_deref() != Some(selected) {
                self.show(Some(selected.to_string()), cx);
            }
        }
        if !self.open.as_deref().is_some_and(|id| self.is_machine(id)) {
            let first = self.actors.iter().find(|a| a.machine);
            let first = first.map(|a| a.id.clone());
            if self.open != first {
                self.show(first, cx);
            }
        }
        let document = self.document(project).cloned().unwrap_or_default();
        if self.seen != document {
            let revision = document["revision"].as_u64().unwrap_or_default();
            self.seen = document;
            // One on its way here that another change has overtaken.
            let place = self.owed.iter().position(|r| *r == revision);
            if let Some(place) = place {
                self.owed.drain(..=place);
            } else {
                self.owed.clear();
            }
            if self.owed.is_empty() {
                self.take_in();
            }
            self.look_again(cx);
            cx.notify();
        }
        let running = state["running"] == true;
        if self.running != running {
            self.running = running;
            self.report = None;
            self.page = match (running, self.page) {
                (true, _) if self.open.is_some() => Page::Live,
                (false, Page::Live) => Page::Parts,
                (_, page) => page,
            };
            cx.notify();
        }
        self.follow(state, cx);
    }

    fn is_machine(&self, id: &str) -> bool {
        self.actors.iter().any(|a| a.machine && a.id == id)
    }

    fn document<'a>(&self, project: &'a Value) -> Option<&'a Value> {
        let open = self.open.as_deref()?;
        let mut actors = project["actors"].as_array()?.iter();
        let actor = actors.find(|a| a["id"] == open)?;
        let mut all = actor["components"].as_array()?.iter();
        Some(&all.find(|c| c["component"] == "Machine")?["machine"])
    }

    /// Works on from the project's own document.
    fn take_in(&mut self) {
        let spec = MachineSpec::deserialize(&self.seen).unwrap_or_default();
        let draft = form::open(&spec);
        if self.draft != draft {
            self.draft = draft;
            self.spec = spec;
            self.refused = None;
        }
        self.settle();
    }

    /// Lets go of what is no longer there.
    fn settle(&mut self) {
        let (group, at) = self.pick;
        match form::count(&self.spec, group) {
            0 => self.pick = (Group::Machine, 0),
            count => self.pick.1 = at.min(count - 1),
        }
    }

    fn follow(&mut self, state: &Value, cx: &mut Context<Self>) {
        if !self.running {
            return;
        }
        let report =
            Option::<Watched>::deserialize(&state["status"]["machine"]).unwrap_or_default();
        let report = report.filter(|r| Some(&r.machine) == self.open.as_ref());
        if report.is_some() && self.report != report {
            self.report = report;
            cx.notify();
        }
    }

    fn show(&mut self, machine: Option<String>, cx: &mut Context<Self>) {
        self.open = machine;
        self.seen = Value::Null;
        self.owed.clear();
        self.pick = (Group::Machine, 0);
        self.inputs.clear();
        (self.check, self.tried) = (Value::Null, Value::Null);
        (self.repairs, self.report, self.refused) = (None, None, None);
        self.tell(cx);
        cx.notify();
    }

    /// Tells the scene view which machine to draw and follow.
    fn tell(&mut self, cx: &mut Context<Self>) {
        let wanted = self.open.clone().filter(|_| self.shown);
        if self.told != wanted {
            self.told = wanted.clone();
            self.ask("open_machine", json!({"actorId": wanted}), None, cx);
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
    }

    /// Asks something about the open machine.
    fn ask_open(
        &mut self,
        cmd: &'static str,
        mut args: Value,
        wait: Option<Wait>,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = &self.open {
            args["actorId"] = json!(open);
            self.ask(cmd, args, wait, cx);
        }
    }

    fn waiting(&self, wait: impl Fn(&Wait) -> bool) -> bool {
        self.waits.values().any(wait)
    }

    /// Checks the machine anew, one check at a time.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.open.clone().filter(|_| self.shown) else {
            return;
        };
        if !self.waiting(|w| matches!(w, Wait::Check(..))) {
            let wait = Wait::Check(open, self.spec.revision);
            self.ask_open("check_machine", json!({}), Some(wait), cx);
        }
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
        match (wait, result) {
            (Wait::Check(of, revision), result) => {
                if self.open.as_ref() == Some(&of) {
                    self.check = result.unwrap_or_default();
                    if revision != self.spec.revision {
                        self.look_again(cx);
                    }
                }
            }
            (Wait::Save(_), Ok(_)) => {}
            (Wait::Save(_), Err(why)) => {
                // Back to what the project has.
                self.owed.clear();
                self.take_in();
                self.refused = Some(why);
            }
            (Wait::Change, Ok(_)) => self.repairs = None,
            (Wait::Change | Wait::Made, Err(why)) => self.refused = Some(why),
            (Wait::Made, Ok(made)) => {
                self.offers.clear();
                self.outlined = None;
                if let Some(id) = made["actor"].as_str().filter(|_| made["part"].is_null()) {
                    self.show(Some(id.to_string()), cx);
                    self.page = Page::Parts;
                }
            }
            (Wait::Offers, Ok(found)) => {
                self.offers = found["offers"].as_array().cloned().unwrap_or_default();
                self.outline(self.offers.first().map(|o| text(&o["id"])), cx);
            }
            (Wait::Repairs, Ok(found)) => {
                self.repairs = found["repairs"].as_array().cloned();
            }
            (Wait::Try, Ok(tried)) => self.tried = tried,
            (Wait::Offers | Wait::Repairs | Wait::Try, Err(why)) => self.sorry = Some(why),
        }
        cx.notify();
    }

    /// Draws an offer in the scene, or none.
    fn outline(&mut self, offer: Option<String>, cx: &mut Context<Self>) {
        if self.outlined != offer {
            self.outlined = offer.clone();
            self.ask("show_machine_offer", json!({"offer": offer}), None, cx);
            cx.notify();
        }
    }

    // ── Changing the document ───────────────────────────────────────────

    fn change(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Value) -> Result<(), String>,
    ) {
        let mut next = self.draft.clone();
        let done = edit(&mut next).and_then(|()| form::parse(&next));
        match done {
            Err(why) => self.refused = Some(why),
            Ok(_) if next == self.draft => self.refused = None,
            Ok(mut spec) => {
                self.refused = None;
                let revision = self.spec.revision;
                let machine = next.clone();
                spec.revision = revision + 1;
                next["revision"] = json!(revision + 1);
                (self.draft, self.spec) = (next, spec);
                self.owed.push_back(revision + 1);
                self.repairs = None;
                self.settle();
                self.ask_open(
                    "edit_machine",
                    json!({"machine": machine, "revision": revision}),
                    Some(Wait::Save(revision + 1)),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn rows(&self) -> Vec<Row> {
        let (group, at) = self.pick;
        form::rows(&self.draft, &self.spec, &self.actors, group, at)
    }

    /// Selects the actor of what is picked, so the scene and the inspector
    /// show it too.
    fn select(&mut self, cx: &mut Context<Self>) {
        let (group, at) = self.pick;
        let actor = match group {
            Group::Parts => self.spec.parts.get(at).map(|p| p.actor.clone()),
            Group::Places => self.spec.places.get(at).map(|p| p.actor.clone()),
            Group::Cargo => self.spec.cargo.get(at).map(|c| c.actor.clone()),
            _ => None,
        };
        let there = |id: &String| self.actors.iter().any(|a| a.id == *id);
        if let Some(actor) = actor.filter(there) {
            self.ask("select_actor", json!({"actorId": actor}), None, cx);
        }
    }

    fn pick(&mut self, group: Group, at: usize, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        if self.pick != (group, at) {
            self.pick = (group, at);
            self.inputs.clear();
            self.select(cx);
        }
        self.page = Page::Parts;
        cx.notify();
    }

    fn add(&mut self, group: Group, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        if let Some(item) = form::new_item(&self.draft, group) {
            self.pick = (group, form::count(&self.spec, group));
            self.inputs.clear();
            self.change(cx, |draft| {
                form::act(draft, &Act::Push(format!("/{}", group.key()), item));
                Ok(())
            });
        }
    }

    /// Adds a part by its place in the list of what there is to add.
    fn add_part(&mut self, which: &str, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        self.pick = (Group::Parts, self.spec.parts.len());
        self.inputs.clear();
        match which.split_once(':') {
            Some(("kit", kit)) => {
                self.ask_open(
                    "add_machine_part",
                    json!({"kit": kit}),
                    Some(Wait::Made),
                    cx,
                );
            }
            Some(("actor", id)) => {
                self.ask_open(
                    "add_machine_part",
                    json!({"actor": id}),
                    Some(Wait::Made),
                    cx,
                );
            }
            Some((_, op)) => {
                let label = form::LOOSE.iter().find(|(key, _)| *key == op);
                let label = label.map_or(op, |(_, label)| label.split(':').next().unwrap_or(op));
                let part = json!({
                    "id": self.spec.fresh_id(op),
                    "label": label,
                    "does": form::loose(op),
                });
                self.change(cx, |draft| {
                    form::act(draft, &Act::Push("/parts".into(), part));
                    Ok(())
                });
            }
            None => {}
        }
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        let (group, at) = self.pick;
        self.inputs.clear();
        self.change(cx, |draft| form::remove(draft, group, at));
    }

    fn act(&mut self, act: &Act, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        self.inputs.clear();
        self.change(cx, |draft| {
            form::act(draft, act);
            Ok(())
        });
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
        // Put back, and filled again from the document if this goes through.
        let was = input.value.clone();
        input.control.update(cx, |c, cx| c.set_text(&was, cx));
        self.put(path, &raw, cx);
    }

    fn owner(&self) -> (String, Group, usize) {
        let open = self.open.clone().unwrap_or_default();
        (open, self.pick.0, self.pick.1)
    }

    fn put(&mut self, path: &str, raw: &str, cx: &mut Context<Self>) {
        // The Make page's own fields are nobody's document.
        if let Some(own) = path.strip_prefix("wish:") {
            self.wish_for(own, raw, cx);
            return;
        }
        let rows = self.rows();
        if let Some(field) = form::fields(&rows).into_iter().find(|f| f.path == path) {
            let field = field.clone();
            self.change(cx, |draft| form::write(draft, &field, raw));
        }
    }

    fn wish_for(&mut self, what: &str, raw: &str, cx: &mut Context<Self>) {
        let number = raw.trim().parse::<u32>();
        match what.strip_prefix("place") {
            Some(n) => {
                if let Some(place) = n
                    .parse()
                    .ok()
                    .and_then(|n: usize| self.wish.places.get_mut(n))
                {
                    *place = raw.into();
                }
            }
            None => match (what, number) {
                ("steps", Ok(n)) => self.wish.steps = n,
                ("seed", Ok(n)) => self.wish.seed = n.into(),
                _ => self.sorry = Some("Write a whole number, 0 or more".into()),
            },
        }
        cx.notify();
    }

    // ── Controls ────────────────────────────────────────────────────────

    fn wide(&self) -> f32 {
        if self.width >= WIDE { 230. } else { 180. }
    }

    fn labeled(&self, label: SharedString, control: impl IntoElement) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(26.))
            .gap_2()
            .child(
                div()
                    .w(px(140.))
                    .flex_none()
                    .text_color(self.kit.c("textDim"))
                    .child(label),
            )
            .child(control)
    }

    fn field(&mut self, field: &Field, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let label = SharedString::from(field.label);
        match &field.kind {
            Kind::Toggle => {
                let on = field.value == "true";
                let path = field.path.clone();
                let mark = self.mark(path.clone(), field.label, on, cx, move |this, cx| {
                    this.put(&path, if on { "false" } else { "true" }, cx);
                });
                self.labeled(label, mark)
            }
            Kind::Choice(options) => {
                let combo = self.combo(
                    &field.path,
                    field.label,
                    &field.value,
                    options.clone(),
                    window,
                    cx,
                );
                self.labeled(label, combo)
            }
            _ => {
                let input = self.input(
                    &field.path,
                    field.label,
                    &field.value,
                    field.empty,
                    window,
                    cx,
                );
                self.labeled(label, input)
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
        empty: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let (kit, owner, width) = (self.kit.clone(), self.owner(), self.wide());
        let key = path.to_string();
        let input = self.inputs.entry(key.clone()).or_insert_with(|| {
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
        if input.owner != owner || input.value != value {
            input.owner = owner;
            input.value = value.into();
            input
                .control
                .update(cx, |field, cx| field.set_text(&input.value, cx));
        }
        input.control.clone()
    }

    /// A list to choose from. What was chosen goes to [`Self::chosen`].
    fn combo(
        &mut self,
        path: &str,
        label: &str,
        value: &str,
        mut options: form::Options,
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
        let (kit, owner, width) = (self.kit.clone(), self.owner(), self.wide());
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
        if path == "open" {
            if let Some(id) = nth(&self.machines()).filter(|id| Some(id) != self.open.as_ref()) {
                self.show(Some(id), cx);
            }
            return;
        }
        if path == "add" {
            if let Some(which) = nth(&self.addable()).filter(|w| !w.is_empty()) {
                self.add_part(&which, cx);
            }
            return;
        }
        if let Some(own) = path.strip_prefix("wish:") {
            if let Some(value) = nth(&self.places("")) {
                self.wish_for(&own.to_string(), &value, cx);
            }
            return;
        }
        let rows = self.rows();
        if let Some(n) = path.strip_prefix("feed:") {
            let n: usize = n.parse().unwrap_or(usize::MAX);
            let feeds = rows.into_iter().filter(|r| matches!(r, Row::Feed { .. }));
            if let Some(Row::Feed {
                to, wire, options, ..
            }) = feeds.into_iter().nth(n)
                && let Some(from) = nth(&options)
            {
                self.finish_fields(cx);
                self.change(cx, |draft| form::feed(draft, &to, wire.as_deref(), &from));
            }
            return;
        }
        let field = form::fields(&rows).into_iter().find(|f| f.path == path);
        if let Some(Kind::Choice(options)) = field.map(|f| f.kind.clone())
            && let Some(value) = nth(&options)
        {
            self.finish_fields(cx);
            self.put(path, &value, cx);
        }
    }

    fn machines(&self) -> form::Options {
        let all = self.actors.iter().filter(|a| a.machine);
        all.map(|a| (a.id.clone(), a.name.clone())).collect()
    }

    /// Actors that can mark a place.
    fn places(&self, none: &str) -> form::Options {
        let mut out = vec![(String::new(), none.to_string())];
        let all = self.actors.iter().filter(|a| !a.machine);
        out.extend(all.map(|a| (a.id.clone(), a.name.clone())));
        out
    }

    /// What there is to add as a part: kits, parts that are nowhere, and the
    /// actors that aren't in it yet.
    fn addable(&self) -> form::Options {
        use blockloom_core::machine::kits::Kit;
        let mut out = vec![(String::new(), "Add a part".to_string())];
        for kit in Kit::ALL {
            let name = kit.name();
            out.push((format!("kit:{}", name.to_lowercase()), name.to_string()));
        }
        for (key, label) in form::LOOSE {
            out.push((format!("loose:{key}"), label.to_string()));
        }
        for actor in &self.actors {
            let taken = self
                .spec
                .parts
                .iter()
                .any(|p| p.actor == actor.id || p.actor == actor.name);
            if !taken && !actor.machine {
                out.push((format!("actor:{}", actor.id), format!("Use {}", actor.name)));
            }
        }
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

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

impl Focusable for MachinesPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
