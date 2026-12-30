//! The Living world panel: the world's document in fields, and the world
//! itself while the game runs. Worlds with a material field wait for Apply.
mod form;
mod live;
mod materials;

use crate::{
    Editor, frame,
    workspace::{PanelId, tool_with_id},
};
use blockloom_core::living::LivingSpec;
use blockloom_core::living::rules::{Problem, check};
use blockloom_core::living::view::{Focus, Report};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Combo, Control, Field};
use form::{Group, Kind, Slot};
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, rc::Rc};

/// Narrower than this, what is picked goes under the list.
const WIDE: f64 = 560.;
/// From here the fields stand in two columns, and trouble fits in the bar.
const ROOMY: f64 = 980.;

pub(super) enum Action {
    Save(Value),
    /// What to hear about from the running world, or nothing.
    Watch(Option<Focus>),
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Rules,
    Live,
}

/// Where a field is: in the picked thing, or in one step of a rule.
type Spot = Option<(&'static str, usize)>;

struct Input {
    control: Entity<StitchControl>,
    owner: (Group, usize),
    value: String,
}

pub(super) struct LivingPanel {
    kit: Rc<Kit>,
    focus: FocusHandle,
    width: f64,
    shown: bool,
    page: Page,
    /// The project's own document as last read, and the one being worked on.
    seen: Value,
    draft: Value,
    problems: Vec<Problem>,
    /// Why the last thing typed can't be used.
    refused: Option<String>,
    pick: (Group, usize),
    inputs: HashMap<(Spot, &'static str), Input>,
    actors: Vec<String>,
    actor_ids: Vec<(String, String)>,
    material_draft: bool,
    material_preview: Vec<String>,
    page_start: HashMap<Group, usize>,
    project_path: String,
    arena: bool,
    scenes: Vec<(String, String)>,
    running: bool,
    report: Option<Report>,
    look: Focus,
    told: Option<Focus>,
    /// Asked once whether to start over.
    sure: bool,
}

impl EventEmitter<Action> for LivingPanel {}

impl Editor {
    pub(crate) fn ensure_living(&mut self, cx: &mut Context<Self>) -> Entity<LivingPanel> {
        if let Some(panel) = &self.living {
            return panel.clone();
        }
        let panel = cx.new(|cx| LivingPanel::new(self.kit.clone(), cx));
        cx.subscribe(&panel, move |this, source, event: &Action, cx| {
            if this.living.as_ref() != Some(&source) {
                return;
            }
            match event {
                Action::Save(args) => this.request("set_living_world", args.clone(), cx),
                Action::Watch(focus) => {
                    let look = focus.clone().unwrap_or_default();
                    this.request(
                        "watch_living_world",
                        json!({"on": focus.is_some(), "region": look.region, "person": look.person}),
                        cx,
                    )
                }
                Action::Restart => this.request("restart_living_world", json!({}), cx),
            }
        })
        .detach();
        self.living = Some(panel.clone());
        self.sync_living(cx);
        panel
    }

    pub(super) fn sync_living(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.living {
            panel.update(cx, |panel, cx| panel.sync(&self.state, cx));
        }
    }

    /// A new look at the running game, several times a second.
    pub(super) fn sync_living_run(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.living
            && panel.read(cx).shown
        {
            panel.update(cx, |panel, cx| panel.follow(&self.state, cx));
        }
    }

    /// The running world is only looked into while the panel is open.
    pub(super) fn show_living(&mut self, cx: &mut Context<Self>) {
        let shown = self.panel_visible_anywhere(&PanelId::Living);
        if let Some(panel) = &self.living
            && panel.read(cx).shown != shown
        {
            panel.update(cx, |panel, cx| {
                panel.shown = shown;
                panel.tell(cx);
            });
        }
    }
}

impl LivingPanel {
    fn new(kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        Self {
            kit,
            focus: cx.focus_handle(),
            width: 0.,
            shown: false,
            page: Page::Rules,
            seen: Value::Null,
            draft: json!({}),
            problems: vec![],
            refused: None,
            pick: (Group::World, 0),
            inputs: HashMap::new(),
            actors: vec![],
            actor_ids: vec![],
            material_draft: false,
            material_preview: vec![],
            page_start: HashMap::new(),
            project_path: String::new(),
            arena: false,
            scenes: vec![],
            running: false,
            report: None,
            look: Focus::default(),
            told: None,
            sure: false,
        }
    }

    pub(super) fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        let project = &state["project"];
        let mut changed = false;
        // Also after an undo, or a change made elsewhere.
        let path = state["project_path"].as_str().unwrap_or_default();
        if self.project_path != path || self.seen != project["living"] {
            if self.project_path != path {
                self.page_start.clear();
                self.pick = (Group::World, 0);
                self.inputs.clear();
            }
            self.project_path = path.to_owned();
            self.material_draft = false;
            self.material_preview.clear();
            self.seen = project["living"].clone();
            let world: LivingSpec = serde_json::from_value(self.seen.clone()).unwrap_or_default();
            let next = serde_json::to_value(world).unwrap_or_default();
            if self.draft != next {
                self.inputs.clear();
                self.draft = next;
                self.refused = None;
            }
            self.settle();
            changed = true;
        }
        let list = |value: &Value, key: &str| -> Vec<String> {
            let all = value.as_array().into_iter().flatten();
            all.filter_map(|one| one[key].as_str().map(str::to_owned))
                .collect()
        };
        let arena = !project["multiplayer"]["cohort"].is_null();
        changed |= self.arena != arena;
        self.arena = arena;
        let ids: Vec<_> = project["actors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|actor| {
                Some((
                    actor["id"].as_str()?.to_owned(),
                    actor["name"].as_str()?.to_owned(),
                ))
            })
            .collect();
        changed |= self.actor_ids != ids;
        self.actor_ids = ids;
        let mut actors = list(&project["actors"], "name");
        actors.sort_by_key(|name| name.to_lowercase());
        actors.dedup();
        let scenes: Vec<(String, String)> = list(&project["scenes"], "id")
            .into_iter()
            .zip(list(&project["scenes"], "name"))
            .collect();
        changed |= self.actors != actors || self.scenes != scenes;
        (self.actors, self.scenes) = (actors, scenes);
        let running = state["running"] == true;
        if self.running != running {
            self.running = running;
            self.sure = false;
            self.report = None;
            self.page = if running && self.on() {
                Page::Live
            } else {
                Page::Rules
            };
            changed = true;
        }
        if changed {
            cx.notify();
        }
        self.follow(state, cx);
    }

    fn follow(&mut self, state: &Value, cx: &mut Context<Self>) {
        if !self.running {
            return;
        }
        let report = Option::<Report>::deserialize(&state["status"]["living"]).unwrap_or_default();
        if report.is_some() && self.report != report {
            self.report = report;
            cx.notify();
        }
    }

    fn on(&self) -> bool {
        self.draft["enabled"] == true
    }

    /// Lets go of what is no longer there and looks at the rest again.
    fn settle(&mut self) {
        let (group, at) = self.pick;
        if !group.single() {
            let count = self.count(group);
            match count {
                0 if group.material() => self.pick = (Group::Materials, 0),
                0 => self.pick = (Group::World, 0),
                _ => self.pick.1 = at.min(count - 1),
            }
        }
        self.problems = match form::parse(&self.draft) {
            Ok(world) => check(&world),
            Err(message) => vec![Problem {
                place: String::new(),
                message,
                warning: false,
            }],
        };
    }

    fn count(&self, group: Group) -> usize {
        group.items(&self.draft).as_array().map_or(0, Vec::len)
    }

    fn item(&self) -> &Value {
        let (group, at) = self.pick;
        let list = group.items(&self.draft);
        if group.single() { list } else { &list[at] }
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

    /// Tells the running world what to say, if that changed.
    fn tell(&mut self, cx: &mut Context<Self>) {
        let wanted = self.shown.then(|| self.look.clone());
        if self.told != wanted {
            self.told = wanted.clone();
            cx.emit(Action::Watch(wanted));
        }
    }

    // ── Changing the document ───────────────────────────────────────────

    /// Makes a change and hands it to the project if all of it is in order.
    /// Until then it stays here, with what is still wrong said.
    fn change(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Value) -> Result<(), String>,
    ) {
        let mut next = self.draft.clone();
        self.refused = edit(&mut next).err();
        if self.refused.is_none() && next != self.draft {
            let materials = !self.draft["materials"].is_null() || !next["materials"].is_null();
            if self.running && (materials || self.material_draft) {
                self.refused =
                    Some("Materials are in use: stop Play before editing the world".into());
            } else if self.arena && materials {
                self.refused =
                    Some("Arenas cannot run materials: choose Server authoritative".into());
            } else {
                // Its controls and clock are part of the same edit.
                self.material_draft |= materials;
                self.material_preview.clear();
                self.draft = next;
                self.settle();
                if !self.material_draft {
                    self.save(cx);
                }
            }
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let faults = self.problems.iter().any(|p| !p.warning);
        if let Ok(world) = form::parse(&self.draft)
            && !(world.enabled && faults)
        {
            let mut args = json!({"world": world});
            if self.material_draft || world.materials.is_some() {
                args["path"] = json!(self.project_path);
                args["expected"] = match &self.seen {
                    Value::Null => json!(LivingSpec::default()),
                    other => other.clone(),
                };
            }
            cx.emit(Action::Save(args));
        }
    }

    /// Whether what is on screen isn't the project's yet.
    fn held(&self) -> bool {
        self.material_draft || self.on() && self.problems.iter().any(|p| !p.warning)
    }

    fn drop_draft(&mut self, cx: &mut Context<Self>) {
        let world: LivingSpec = serde_json::from_value(self.seen.clone()).unwrap_or_default();
        self.draft = serde_json::to_value(world).unwrap_or_default();
        self.material_draft = false;
        self.material_preview.clear();
        self.inputs.clear();
        self.refused = None;
        self.settle();
        cx.notify();
    }

    fn add(&mut self, group: Group, copy: bool, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let mut item = form::new_item(&self.draft, group);
        if copy {
            let id = item["id"].clone();
            item = self.item().clone();
            if !matches!(
                group,
                Group::Crowds | Group::Links | Group::Bindings | Group::Terrain | Group::Sites
            ) {
                item["id"] = id;
            }
        }
        let before = self.pick;
        if before.0 != group {
            self.inputs.clear();
        }
        let count = self.count(group);
        self.pick = (group, count);
        self.change(cx, |draft| {
            let values = group.items_mut(draft);
            if values.is_null() {
                *values = json!([]);
            }
            if let Some(list) = values.as_array_mut() {
                list.push(item);
            }
            Ok(())
        });
        if self.count(group) == count {
            self.pick = before;
        } else if group.material() {
            self.page_start
                .insert(group, count / materials::PAGE * materials::PAGE);
        }
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        let (group, at) = self.pick;
        self.inputs.clear();
        self.change(cx, |draft| {
            if group == Group::Cells {
                materials::unlink_cell(draft, at)?;
            }
            if let Some(list) = group.items_mut(draft).as_array_mut()
                && at < list.len()
            {
                list.remove(at);
            }
            Ok(())
        });
    }

    /// Rule order and connection priority are authored.
    fn shift(&mut self, by: isize, cx: &mut Context<Self>) {
        let (group, at) = self.pick;
        let Some(to) = at
            .checked_add_signed(by)
            .filter(|to| *to < self.count(group))
        else {
            return;
        };
        self.finish_fields(cx);
        self.pick.1 = to;
        self.change(cx, |draft| {
            if let Some(list) = group.items_mut(draft).as_array_mut() {
                list.swap(at, to);
            }
            Ok(())
        });
    }

    fn steps(
        &mut self,
        branch: &'static str,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Vec<Value>, &Value),
    ) {
        self.finish_fields(cx);
        self.inputs.retain(|(spot, _), _| spot.is_none());
        let (group, at) = self.pick;
        self.change(cx, |draft| {
            let whole = draft.clone();
            let rule = &mut draft[group.key()][at];
            if rule[branch].is_null() {
                rule[branch] = json!([]);
            }
            if let Some(list) = rule[branch].as_array_mut() {
                edit(list, &whole);
            }
            Ok(())
        });
    }

    /// Writes any field still being typed in.
    fn finish_fields(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<_> = self.inputs.keys().copied().collect();
        for (spot, path) in keys {
            self.finish_field(spot, path, cx);
        }
    }

    fn slot(&self, spot: Spot, path: &str) -> Option<Slot> {
        match spot {
            None => form::slots(self.pick.0, self.item())
                .into_iter()
                .find(|slot| slot.path == path),
            Some((branch, at)) => {
                let does = self.item()[branch][at]["do"].as_str()?;
                form::step(does).iter().find(|s| s.path == path).copied()
            }
        }
    }

    fn finish_field(&mut self, spot: Spot, path: &'static str, cx: &mut Context<Self>) {
        let Some(input) = self.inputs.get_mut(&(spot, path)) else {
            return;
        };
        let Some(raw) = input.control.read(cx).text() else {
            return;
        };
        if raw == input.value || input.owner != self.pick {
            return;
        }
        // Put back, and filled again from the document if this goes through.
        let was = input.value.clone();
        input.control.update(cx, |c, cx| c.set_text(&was, cx));
        self.put(spot, path, &raw, cx);
    }

    fn put(&mut self, spot: Spot, path: &str, raw: &str, cx: &mut Context<Self>) {
        let Some(slot) = self.slot(spot, path) else {
            return;
        };
        let (group, at) = self.pick;
        self.change(cx, |draft| {
            if group == Group::Cells && path == "id" {
                materials::rename_cell(draft, at, raw.trim())?;
            }
            let list = group.items_mut(draft);
            let item = if group.single() { list } else { &mut list[at] };
            let item = match spot {
                None => item,
                Some((branch, at)) => &mut item[branch][at],
            };
            form::write(item, &slot, raw)
        });
    }

    // ── Controls ────────────────────────────────────────────────────────

    /// What a list to choose from offers: what is written, what is shown.
    fn options(&self, kind: Kind, empty: &str) -> Option<Vec<(String, String)>> {
        let same = |list: Vec<String>| list.into_iter().map(|id| (id.clone(), id)).collect();
        let mut list: Vec<(String, String)> = match kind {
            Kind::Choice(options) => {
                let own = options.iter().map(|(v, l)| (v.to_string(), l.to_string()));
                return Some(own.collect());
            }
            Kind::Of(group) => same(form::ids(&self.draft, group)),
            Kind::Actor => same(self.actors.clone()),
            Kind::ActorId => self.actor_ids.clone(),
            Kind::Substeps => {
                return Some(same(vec!["1".into(), "2".into(), "4".into(), "8".into()]));
            }
            Kind::Endpoint => {
                return Some(
                    form::ids(&self.draft, Group::Cells)
                        .into_iter()
                        .enumerate()
                        .map(|(at, id)| (at.to_string(), id))
                        .collect(),
                );
            }
            Kind::Scene => self.scenes.clone(),
            _ => return None,
        };
        let none = match (kind, empty) {
            (Kind::Scene, _) => "Whichever is open",
            (_, "") => "None",
            (_, text) => text,
        };
        list.insert(0, (String::new(), none.to_string()));
        Some(list)
    }

    fn field(
        &mut self,
        spot: Spot,
        slot: Slot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let item = match spot {
            None => self.item(),
            Some((branch, at)) => &self.item()[branch][at],
        };
        let value = form::text(item, &slot);
        if matches!(slot.kind, Kind::Toggle | Kind::ToggleOn) {
            let on = value == "true";
            let id = SharedString::from(format!("{spot:?}{}", slot.path));
            let accent = self.kit.c("accent");
            let mark = div()
                .id(id)
                .role(Role::CheckBox)
                .aria_label(slot.label)
                .tab_index(0)
                .cursor_pointer()
                .flex()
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
                    this.put(spot, slot.path, if on { "false" } else { "true" }, cx);
                }));
            return self.labeled(slot.label, mark);
        }
        let control = match self.options(slot.kind, slot.empty) {
            Some(options) => self.combo(spot, slot, value, options, window, cx),
            None => self.input(spot, slot, value, window, cx),
        };
        self.labeled(slot.label, control)
    }

    fn labeled(&self, label: &'static str, control: impl IntoElement) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(26.))
            .gap_2()
            .child(
                div()
                    .w(px(130.))
                    .flex_none()
                    .text_color(self.kit.c("textDim"))
                    .child(label),
            )
            .child(control)
    }

    fn input(
        &mut self,
        spot: Spot,
        slot: Slot,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let kit = self.kit.clone();
        let owner = self.pick;
        let path = slot.path;
        let width = if self.width >= WIDE { 230. } else { 180. };
        let input = self.inputs.entry((spot, path)).or_insert_with(|| {
            let control = cx.new(|cx| {
                let mut field = StitchControl::new(
                    Control::Field(Field {
                        enabled: true,
                        font_size: Some(12.),
                        placeholder_text: slot.empty.into(),
                        ..Default::default()
                    }),
                    kit,
                    window,
                    cx,
                );
                field.size = Some((width, 26.));
                field.set_accessible_name(Some(slot.label.into()), cx);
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
                        this.finish_field(spot, path, cx);
                    }
                    if matches!(event, ControlEvent::Accepted) {
                        this.focus.focus(window, cx);
                    }
                },
            )
            .detach();
            Input {
                control,
                owner,
                value: String::new(),
            }
        });
        if input.owner != owner || input.value != value {
            input.owner = owner;
            input.value = value;
            input
                .control
                .update(cx, |field, cx| field.set_text(&input.value, cx));
        }
        input.control.clone()
    }

    fn combo(
        &mut self,
        spot: Spot,
        slot: Slot,
        value: String,
        mut options: Vec<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let mut at = options.iter().position(|(v, _)| *v == value);
        if at.is_none() && self.pick.0 == Group::Materials && slot.path == "region" {
            use blockloom_core::living::Id;
            if let Ok(region) = Id::parse(&value) {
                at = options
                    .iter()
                    .position(|(v, _)| Id::parse(v).as_ref() == Ok(&region));
            }
        }
        let index = at.unwrap_or_else(|| {
            options.push((value.clone(), format!("{value} (missing)")));
            options.len() - 1
        });
        let next = Combo {
            enabled: true,
            model: options.iter().map(|(_, label)| label.clone()).collect(),
            current_index: index,
            font_size: Some(12.),
            ..Default::default()
        };
        let (kit, path, owner) = (self.kit.clone(), slot.path, self.pick);
        let width = if self.width >= WIDE { 230. } else { 180. };
        let input = self.inputs.entry((spot, path)).or_insert_with(|| {
            let control = cx.new(|cx| {
                let mut view = StitchControl::new(Control::Combo(next.clone()), kit, window, cx);
                view.set_accessible_name(Some(slot.label.into()), cx);
                view.size = Some((width, 26.));
                view
            });
            cx.subscribe(&control, move |this, _, event: &ControlEvent, cx| {
                if let ControlEvent::Selected(index) = event {
                    let kind = this.slot(spot, path).map(|slot| (slot.kind, slot.empty));
                    let options = kind.and_then(|(kind, empty)| this.options(kind, empty));
                    if let Some((value, _)) = options.and_then(|o| o.into_iter().nth(*index)) {
                        this.finish_fields(cx);
                        this.put(spot, path, &value, cx);
                    }
                }
            })
            .detach();
            Input {
                control,
                owner,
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

    // ── The page of rules ───────────────────────────────────────────────

    fn bar(&self, trouble: Option<String>, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let page = |id, label: &'static str, glyph: &str, page: Page| {
            tool_with_id(kit, id, label, glyph, self.page == page, true)
                .tab_index(0)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.finish_fields(cx);
                    this.page = page;
                    cx.notify();
                }))
        };
        let on = self.on();
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(34.))
            .px_2()
            .border_b_1()
            .border_color(kit.c("borderSoft"))
            .child(page("living-rules", "Set up", "settings", Page::Rules))
            .child(page("living-live", "While playing", "activity", Page::Live))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .truncate()
                    .text_color(kit.c("danger"))
                    .children(trouble.map(|text| {
                        div()
                            .id("living-error")
                            .role(Role::Alert)
                            .aria_label(text.clone())
                            .truncate()
                            .child(text)
                    })),
            );
        match self.page {
            Page::Live => row.children(self.live_bar(cx)),
            Page::Rules => row
                .when(self.material_draft && !self.running && !self.arena, |row| {
                    row.child(self.button(
                        "living-material-apply",
                        "Apply",
                        "check",
                        cx,
                        Self::apply_materials,
                    ))
                })
                .when(self.held(), |row| {
                    row.child(self.button(
                        "living-drop",
                        "Drop changes",
                        "rotate-ccw",
                        cx,
                        Self::drop_draft,
                    ))
                })
                .child(
                    tool_with_id(
                        kit,
                        "living-on",
                        if on { "Turn off" } else { "Turn on" },
                        "power",
                        on,
                        true,
                    )
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.finish_fields(cx);
                        this.change(cx, |draft| {
                            draft["enabled"] = json!(!on);
                            Ok(())
                        });
                    })),
                ),
        }
    }

    /// What is wrong, in words, for one thing or for the whole.
    fn said(&self, group: Group, id: &str) -> Vec<&Problem> {
        let place = format!("{}:{id}", group.place());
        self.problems.iter().filter(|p| p.place == place).collect()
    }

    fn list(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let kit = &self.kit;
        let row = |group: Group, at: usize, label: String, fault: Option<bool>| {
            let picked = self.pick == (group, at);
            let hover = kit.c("hover");
            div()
                .id(("living-item", group as usize * 100_000 + at))
                .role(Role::ListItem)
                .aria_label(label.clone())
                .tab_index(0)
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .h(px(24.))
                .px_2()
                .rounded(px(4.))
                .cursor_pointer()
                .when(picked, |d| d.bg(kit.c("selection")))
                .hover(move |d| d.bg(hover))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .children(fault.map(|fault| {
                    div()
                        .size(px(6.))
                        .flex_none()
                        .rounded_full()
                        .bg(kit.c(if fault { "danger" } else { "warning" }))
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.finish_fields(cx);
                    if this.pick != (group, at) {
                        this.pick = (group, at);
                        this.inputs.clear();
                    }
                    cx.notify();
                }))
        };
        let mut list = div().id("living-list").flex().flex_col().p_1().child(row(
            Group::World,
            0,
            Group::World.title().into(),
            self.problems
                .iter()
                .filter(|p| !p.place.contains(':') && p.place != "materials")
                .map(|p| !p.warning)
                .max(),
        ));
        let material_fault = self
            .problems
            .iter()
            .filter(|p| p.place == "materials")
            .map(|p| !p.warning)
            .max();
        list = list.child(row(
            Group::Materials,
            0,
            Group::Materials.title().into(),
            material_fault,
        ));
        let material_lists = Group::MATERIAL_LISTS
            .into_iter()
            .filter(|_| !self.draft["materials"].is_null());
        for group in material_lists.chain(Group::LISTS) {
            let count = self.count(group);
            list = list.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(26.))
                    .pl_2()
                    .mt_1()
                    .text_color(kit.c("textDim"))
                    .child(div().flex_1().child(match count {
                        0 => group.title().to_string(),
                        n => format!("{} {n}", group.title()),
                    }))
                    .child(
                        tool_with_id(
                            kit,
                            ("living-add", group as usize),
                            match group {
                                Group::Regions => "Add a region",
                                Group::Resources => "Add a resource",
                                Group::Rules => "Add a rule",
                                Group::Kinds => "Add a kind",
                                Group::People => "Add a person",
                                Group::Routes => "Add a route",
                                Group::Cells => "Add a storage cell",
                                Group::Links => "Add a connection",
                                Group::Bindings => "Bind an actor",
                                Group::Terrain => "Add terrain support",
                                Group::Sites => "Add terrain site",
                                _ => "Add a crowd",
                            },
                            "plus",
                            false,
                            false,
                        )
                        .h(px(22.))
                        .tab_index(0)
                        .on_click(cx.listener(move |this, _, _, cx| this.add(group, false, cx))),
                    ),
            );
            let range = if group.material() && count > materials::PAGE {
                let at = self
                    .page_start
                    .get(&group)
                    .copied()
                    .unwrap_or_default()
                    .min((count - 1) / materials::PAGE * materials::PAGE);
                let end = (at + materials::PAGE).min(count);
                list = list.child(self.material_pager(group, at, end, count, cx));
                at..end
            } else {
                0..count
            };
            for at in range {
                let item = &group.items(&self.draft)[at];
                let id = match group {
                    Group::Crowds => item["resource"].as_str(),
                    _ => item["id"].as_str(),
                };
                let fault = self.said(group, id.unwrap_or_default());
                let fault = fault.iter().map(|p| !p.warning).max();
                list = list.child(row(group, at, self.item_title(group, item), fault));
            }
        }
        list.list_scroll_y(window, cx)
    }

    fn step_card(
        &mut self,
        branch: &'static str,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let does = self.item()[branch][at]["do"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let count = self.item()[branch].as_array().map_or(0, Vec::len);
        let label = form::STEPS
            .iter()
            .find(|(word, _)| *word == does)
            .map_or("Step", |(_, label)| *label);
        let mut fields = vec![];
        for slot in form::step(&does) {
            fields.push(self.field(Some((branch, at)), *slot, window, cx));
        }
        let kit = &self.kit;
        let base = at * 4 + if branch == "else" { 2 } else { 0 };
        let act = |id: &'static str, label, glyph: &str, run: fn(&mut Vec<Value>, usize)| {
            tool_with_id(kit, (id, base), label, glyph, false, false)
                .h(px(22.))
                .tab_index(0)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.steps(branch, cx, |list, _| run(list, at));
                }))
        };
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_1()
            .p_1p5()
            .rounded(px(5.))
            .border_1()
            .border_color(kit.c("borderSoft"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{} {label}", at + 1)),
                    )
                    .when(at > 0, |d| {
                        d.child(act("step-up", "Earlier", "chevron-up", |list, at| {
                            list.swap(at, at - 1)
                        }))
                    })
                    .when(at + 1 < count, |d| {
                        d.child(act("step-down", "Later", "chevron-down", |list, at| {
                            list.swap(at, at + 1)
                        }))
                    })
                    .child(act(
                        "step-remove",
                        "Remove this step",
                        "trash",
                        |list, at| {
                            list.remove(at);
                        },
                    )),
            )
            .children(fields)
    }

    /// Picks a kind of step to add at the end.
    fn step_picker(
        &mut self,
        branch: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let mut model = vec![if branch == "else" {
            "Add a step for when it isn't so".to_string()
        } else {
            "Add a step".to_string()
        }];
        model.extend(form::STEPS.iter().map(|(_, label)| label.to_string()));
        let next = Combo {
            enabled: true,
            model,
            current_index: 0,
            font_size: Some(12.),
            ..Default::default()
        };
        let (kit, owner) = (self.kit.clone(), self.pick);
        let key = (None, if branch == "else" { "+else" } else { "+steps" });
        let input = self.inputs.entry(key).or_insert_with(|| {
            let control = cx.new(|cx| {
                let mut view = StitchControl::new(Control::Combo(next.clone()), kit, window, cx);
                view.set_accessible_name(Some("Add a step".into()), cx);
                view.size = Some((230., 26.));
                view
            });
            cx.subscribe(&control, move |this, _, event: &ControlEvent, cx| {
                if let ControlEvent::Selected(index) = event
                    && let Some((does, _)) = index.checked_sub(1).and_then(|i| form::STEPS.get(i))
                {
                    this.steps(branch, cx, |list, whole| {
                        list.push(form::new_step(does, whole))
                    });
                }
            })
            .detach();
            Input {
                control,
                owner,
                value: String::new(),
            }
        });
        // Back to its own words after a pick.
        let stale = matches!(&input.control.read(cx).control, Control::Combo(old)
            if old.current_index != 0);
        if stale {
            input.control.update(cx, |view, cx| {
                view.control = Control::Combo(next);
                cx.notify();
            });
        }
        input.control.clone()
    }

    fn details(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let (group, at) = self.pick;
        let item = self.item();
        let mut rows: Vec<AnyElement> = vec![];
        let slots = form::slots(group, item);
        for slot in slots {
            rows.push(self.field(None, slot, window, cx).into_any_element());
        }
        if self.width >= ROOMY {
            let cells = rows.drain(..).map(|row| div().w(px(380.)).child(row));
            let grid = div().flex().flex_none().flex_wrap().gap_1().children(cells);
            rows = vec![grid.into_any_element()];
        }
        if group == Group::Materials {
            rows.extend(self.material_tools(cx));
        }
        if group == Group::Rules && self.item()["provider"].as_str().is_none_or(str::is_empty) {
            let item = self.item().clone();
            let conditional = item["if"].as_str().is_some_and(|text| !text.is_empty());
            for branch in ["steps", "else"] {
                let count = item[branch].as_array().map_or(0, Vec::len);
                if branch == "else" {
                    if !conditional && count == 0 {
                        continue;
                    }
                    let dim = self.kit.c("textDim");
                    rows.push(
                        div()
                            .flex_none()
                            .pt_1()
                            .text_color(dim)
                            .child("Otherwise")
                            .into_any_element(),
                    );
                }
                for step in 0..count {
                    rows.push(self.step_card(branch, step, window, cx).into_any_element());
                }
                let picker = self.step_picker(branch, window, cx);
                rows.push(div().flex_none().child(picker).into_any_element());
            }
        }
        let kit = &self.kit;
        let item = self.item();
        let title = match group {
            Group::World | Group::Materials => group.title().to_string(),
            _ => format!("{}: {}", group.one(), self.item_title(group, item)),
        };
        let id = match group {
            Group::Crowds => item["resource"].as_str(),
            _ => item["id"].as_str(),
        };
        let said: Vec<&Problem> = match group {
            Group::World => self
                .problems
                .iter()
                .filter(|p| !p.place.contains(':') && p.place != "materials")
                .collect(),
            g if g.material() => self
                .problems
                .iter()
                .filter(|p| p.place == "materials")
                .collect(),
            _ => self.said(group, id.unwrap_or_default()),
        };
        let said = said.into_iter().map(|problem| {
            div()
                .flex_none()
                .text_color(kit.c(if problem.warning { "warning" } else { "danger" }))
                .child(problem.message.clone())
        });
        let mut buttons = div().flex().flex_none().flex_wrap().gap_1().pt_1();
        if !group.single() {
            if matches!(group, Group::Rules | Group::Links) {
                buttons = buttons
                    .when(at > 0, |d| {
                        d.child(
                            self.button("living-up", "Earlier", "chevron-up", cx, |t, cx| {
                                t.shift(-1, cx)
                            }),
                        )
                    })
                    .when(at + 1 < self.count(group), |d| {
                        d.child(
                            self.button("living-down", "Later", "chevron-down", cx, |t, cx| {
                                t.shift(1, cx)
                            }),
                        )
                    });
            }
            buttons = buttons
                .when(group != Group::Terrain, |d| {
                    d.child(
                        self.button("living-copy", "Duplicate", "copy", cx, move |t, cx| {
                            t.add(group, true, cx)
                        }),
                    )
                })
                .child(self.button("living-remove", "Remove", "trash", cx, Self::remove));
        }
        div()
            .id("living-details")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap_1()
            .p_2()
            .list_scroll_y(window, cx)
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(kit.c("textDim"))
                    .child(group.hint()),
            )
            .children(said)
            .children(rows)
            .child(buttons)
    }

    /// Why nothing was written, at the top where it can't be missed.
    fn trouble(&self) -> Option<String> {
        if let Some(refused) = &self.refused {
            return Some(refused.clone());
        }
        if let Some(fault) = self.problems.iter().find(|p| !p.warning)
            && (self.on() || self.material_draft)
        {
            return Some(format!("Not in the project yet: {fault}"));
        }
        None
    }
}

impl Focusable for LivingPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for LivingPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = self.kit.clone();
        let wide = self.width >= WIDE;
        let (list, details, trouble) = match self.page {
            Page::Rules => (
                self.list(window, cx).into_any_element(),
                self.details(window, cx).into_any_element(),
                self.trouble(),
            ),
            Page::Live => {
                let (list, details) = self.live(window, cx);
                (list, details, self.live_trouble())
            }
        };
        // In the bar when it fits, so the lists don't jump.
        let (above, below) = match self.width >= ROOMY {
            true => (trouble, None),
            false => (None, trouble),
        };
        let bar = self.bar(above, cx);
        div()
            .track_focus(&self.focus)
            .size_full()
            .bg(kit.c("panel"))
            .text_size(px(12.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(bar)
            .children(below.map(|text| {
                div()
                    .id("living-error")
                    .role(Role::Alert)
                    .aria_label(text.clone())
                    .flex_none()
                    .px_2()
                    .py_1()
                    .text_color(kit.c("danger"))
                    .child(text)
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(!wide, |d| d.flex_col())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .border_color(kit.c("borderSoft"))
                            .when(wide, |d| d.w(px(210.)).flex_none().h_full().border_r_1())
                            .when(!wide, |d| d.h(px(170.)).flex_none().w_full().border_b_1())
                            .child(list),
                    )
                    .child(details),
            )
    }
}
