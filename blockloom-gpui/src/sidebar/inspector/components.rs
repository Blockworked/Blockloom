//! Actor components without a dedicated editor use their native registry fields.
mod cloth;
mod corridor;
mod items;
pub(super) mod model;
mod portals;
mod worldgen;
use super::{Control, ControlEvent, Field, Inspector, StitchControl, appearance::selected};
use crate::{frame, plugins::picker, workspace::tool};
use blockloom_app::Backend;
use blockloom_core::components::ActorComponent;
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use gpui::{prelude::*, *};
use model::{GROUPS, Spec, available, checked, merge};
use serde_json::{Value, json};

pub(super) struct Panel {
    pub open: bool,
    search: Option<Entity<StitchControl>>,
    query: String,
    cursor: usize,
    list: ScrollHandle,
    scope: Value,
    parts: Value,
    encounter_trace: Value,
    workbench_rehearsal: Value,
    portal: Option<portals::Portal>,
    curtain: Option<cloth::Curtain>,
    expanded: std::collections::HashMap<&'static str, Detail>,
    pending: Option<&'static str>,
    pub(super) picker: Entity<picker::Picker>,
}

impl Panel {
    pub(super) fn set_width(&self, width: f64, cx: &mut Context<Inspector>) {
        if let Some(search) = &self.search {
            search.update(cx, |field, cx| {
                field.size = Some((width, 34.));
                cx.notify();
            });
        }
        for detail in self
            .expanded
            .values()
            .chain(self.portal.iter().filter_map(|p| p.draft.as_ref()))
            .chain(self.curtain.iter().filter_map(|c| c.draft.as_ref()))
        {
            detail.form.update(cx, |f, cx| {
                f.width = width;
                cx.notify();
            });
            if let Some(open) = &detail.item {
                open.form.update(cx, |f, cx| {
                    f.width = width;
                    cx.notify();
                });
            }
        }
    }
}

struct Detail {
    tag: &'static str,
    schema: Spec,
    form: Entity<StitchPropertyForm>,
    /// Which of its lists is unfolded, and the item open in it.
    list: Option<usize>,
    item: Option<items::Open>,
    _edited: Subscription,
}

impl Detail {
    fn sync(&mut self, component: &Value, cx: &mut App) {
        let value = self.schema.display(component);
        self.form.update(cx, |form, cx| {
            form.form.value = value;
            cx.notify();
        });
        if self
            .item
            .as_ref()
            .is_some_and(|open| !open.sync(component, cx))
        {
            self.item = None;
        }
    }
}

impl Inspector {
    pub(crate) fn edit_component(backend: &Backend, args: Value) -> Result<(), String> {
        let state = backend.dispatch("get_state", json!({}))?;
        let (scope, parts) = selected(&state)
            .filter(|(s, _)| *s == args["scope"])
            .ok_or("The selection changed: stop playback and select the actor again")?;
        let tag = args["tag"].as_str().unwrap_or_default();
        let three = state["project"]["world"]["mode"] == "ThreeD";
        if !available(tag, three) {
            return Err("Component unavailable: choose one for this scene".into());
        }
        let current = parts.iter().find(|c| c["component"] == tag);
        let actor = &scope["actorId"];
        if args["action"] == "add" {
            if current.is_none() {
                backend.dispatch("add_component", json!({"actorId":actor,"type":tag}))?;
            }
            return Ok(());
        }
        let current = current.ok_or("Component removed: add it again before editing")?;
        let old: ActorComponent =
            serde_json::from_value(current.clone()).map_err(|e| e.to_string())?;
        if args["action"] == "remove" {
            backend.dispatch(
                "remove_actor_component",
                json!({"actorId":actor,"name":old.name()}),
            )?;
            return Ok(());
        }
        let mut record = current.clone();
        merge(&mut record, &args["before"], &args["after"])?;
        if record["component"] != tag {
            return Err("Invalid edit: keep the component type".into());
        }
        let next = checked(record)?;
        if next != old {
            backend.dispatch(
                "set_actor_component",
                json!({"actorId":actor,"name":old.name(),
                "component":next,"separateUndo":true}),
            )?;
        }
        Ok(())
    }

    pub(super) fn sync_components(&mut self, state: &Value, cx: &mut Context<Self>) {
        let Some((scope, parts)) = selected(state) else {
            if self.components.take().is_some() {
                cx.notify();
            }
            return;
        };
        if self.components.as_ref().is_none_or(|p| p.scope != scope) {
            self.components = Some(Panel {
                scope,
                parts: json!({}),
                encounter_trace: Value::Null,
                workbench_rehearsal: Value::Null,
                portal: None,
                curtain: None,
                open: false,
                search: None,
                query: String::new(),
                cursor: 0,
                list: Default::default(),
                expanded: Default::default(),
                pending: None,
                picker: cx.new(|_| picker::Picker::new(self.kit.clone(), state)),
            });
            cx.notify();
        }
        let panel = self.components.as_mut().unwrap();
        let mut count = 0;
        let mut changed = false;
        let next_trace = state["status"]["encounter_trace"].clone();
        if panel.encounter_trace != next_trace {
            panel.encounter_trace = next_trace;
            changed = true;
        }
        let next_rehearsal = state["workbench_rehearsal"].clone();
        if panel.workbench_rehearsal != next_rehearsal {
            panel.workbench_rehearsal = next_rehearsal;
            changed = true;
        }
        for part in parts {
            let Some(name) = part["component"]
                .as_str()
                .filter(|t| available(t, self.three_d))
            else {
                continue;
            };
            count += 1;
            if panel.parts[name] != *part {
                panel.parts[name] = part.clone();
                changed = true;
            }
        }
        if panel.parts.as_object().unwrap().len() != count {
            panel
                .parts
                .as_object_mut()
                .unwrap()
                .retain(|k, _| parts.iter().any(|c| c["component"] == *k));
            changed = true;
        }
        if self.three_d && !panel.parts["Room"].is_null() {
            changed |= portals::sync(&mut panel.portal, state);
        } else {
            panel.portal = None;
        }
        changed |= cloth::sync(&mut panel.curtain, state, parts);
        if !changed {
            return;
        }
        panel.expanded.retain(|tag, _| !panel.parts[*tag].is_null());
        for detail in panel.expanded.values_mut() {
            detail.sync(&panel.parts[detail.tag], cx);
        }
        if let Some(tag) = panel.pending.filter(|tag| !panel.parts[*tag].is_null()) {
            panel.open = false;
            panel.search = None;
            self.open_component(tag, cx);
            self.reveal_section(tag);
        }
        cx.notify();
    }

    fn open_component(&mut self, tag: &'static str, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.components else {
            return;
        };
        panel.pending = None;
        let current = &panel.parts[tag];
        let schema = Spec::new(tag, self.three_d);
        let fields = schema.form(current);
        let form_width = (self.width - 24.).max(176.);
        let form = cx.new(|_| picker::form(&panel.picker, self.kit.clone(), fields, form_width));
        let edited = cx.subscribe(&form, move |this, form, event: &PropertyEvent, cx| {
            let Some(p) = &mut this.components else {
                return;
            };
            let Some(detail) = p.expanded.get(tag).filter(|d| d.form == form) else {
                return;
            };
            let PropertyEvent::Changed(value) = event;
            let after = detail.schema.record(&p.parts[tag], value.clone());
            this.put_component(tag, after, cx);
        });
        panel.expanded.insert(
            tag,
            Detail {
                tag,
                schema,
                form,
                list: None,
                item: None,
                _edited: edited,
            },
        );
        cx.notify();
    }

    /// Asks for `after` in place of the component shown.
    fn put_component(&mut self, tag: &'static str, after: Value, cx: &mut Context<Self>) {
        let Some(p) = &mut self.components else {
            return;
        };
        let before = &p.parts[tag];
        if after == *before {
            return;
        }
        let args = json!({
            "scope": p.scope, "action": "edit", "tag": tag, "before": before, "after": after
        });
        // Always display canonical values, including after a rejected edit.
        if let Ok(next) = checked(after) {
            p.parts[tag] = json!(next);
        }
        if let Some(detail) = p.expanded.get_mut(tag) {
            detail.sync(&p.parts[tag], cx);
        }
        cx.emit(("_gpui_component", args));
        cx.notify();
    }

    pub(super) fn component_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let active = self.components.as_ref().is_some_and(|panel| panel.open);
        let kit = &self.kit;
        let hover = kit.c("hover");
        let label = if active {
            "Back to Inspector"
        } else {
            "Add component"
        };
        div()
            .id("component-toggle")
            .flex_none()
            .role(Role::Button)
            .aria_label(label)
            .tab_index(0)
            .flex()
            .items_center()
            .justify_center()
            .gap_1()
            .cursor_pointer()
            .h(px(30.))
            .rounded(px(5.))
            .border_1()
            .border_color(kit.c("border"))
            .bg(kit.c("panelRaised"))
            .hover(move |s| s.bg(hover))
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(frame::icon(
                kit,
                if active { "chevron-left" } else { "plus" },
                14.,
                "textDim",
            ))
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                let Some(panel) = &mut this.components else {
                    return;
                };
                panel.open = !active;
                panel.pending = None;

                panel.search = None;
                panel.query.clear();
                panel.cursor = 0;
                panel.list.set_offset(Point::default());
                if !active {
                    let search = cx.new(|cx| {
                        let mut field = StitchControl::new(
                            Control::Field(Field {
                                placeholder_text: "Search components".into(),
                                enabled: true,
                                left_padding: Some(32.),
                                font_size: Some(13.),
                                ..Default::default()
                            }),
                            this.kit.clone(),
                            window,
                            cx,
                        );
                        field.size = Some(((this.width - 24.).max(176.), 34.));
                        field.set_accessible_name(Some("Find a component".into()), cx);
                        field
                    });
                    cx.subscribe_in(
                        &search,
                        window,
                        |this, source, event: &ControlEvent, window, cx| {
                            let Some(p) = this
                                .components
                                .as_mut()
                                .filter(|p| p.open && p.search.as_ref() == Some(&source))
                            else {
                                return;
                            };
                            match event {
                                ControlEvent::Edited(text) => {
                                    p.query = text.trim().to_lowercase();
                                    p.cursor = 0;
                                    p.list.set_offset(Point::default());
                                    cx.notify();
                                }
                                ControlEvent::Accepted => {
                                    let p = this.components.as_ref().unwrap();
                                    if let Some(entry) = p.entries(this).get(p.cursor) {
                                        this.choose_component(entry.tag, window, cx);
                                    }
                                }
                                _ => {}
                            }
                        },
                    )
                    .detach();
                    search.focus_handle(cx).focus(window, cx);
                    panel.search = Some(search);
                } else {
                    this.focus.focus(window, cx);
                }
                cx.notify();
            }))
    }
}

const ATTACHED: &str = "On this actor";

struct Entry {
    tag: &'static str,
    label: &'static str,
    group: &'static str,
    command: Option<super::Command>,
}

impl Inspector {
    fn choose_component(&mut self, tag: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self
            .components
            .as_ref()
            .filter(|p| p.open)
            .and_then(|panel| {
                panel
                    .entries(self)
                    .into_iter()
                    .find(|entry| entry.tag == tag)
            })
        else {
            return;
        };
        let panel = self.components.as_mut().unwrap();
        panel.open = false;
        panel.search = None;
        self.focus.focus(window, cx);
        if let Some(command) = entry.command {
            if command.0 == "_gpui_component" {
                panel.pending = Some(entry.tag);
            }
            cx.emit(command);
        } else {
            match entry.tag {
                cloth::TAG => self.show_curtain(cx),
                "Animation" => self.show_animation(cx),
                "Player" => {
                    self.open_player(window, cx);
                    self.reveal_section("player-setup");
                }
                "Render" => self.show_shape(cx),
                tag if self.cards.contains_key(tag) => self.open_physics(tag),
                tag if available(tag, self.three_d) => {
                    if !self.components.as_ref().unwrap().expanded.contains_key(tag) {
                        self.open_component(tag, cx);
                    }
                    self.reveal_section(tag);
                }
                _ => {}
            }
        }
        cx.notify();
    }
}

impl Panel {
    fn entries(&self, inspector: &Inspector) -> Vec<Entry> {
        let mut entries = vec![];
        let mut push = |tag: &'static str, label: &'static str, group: &'static str, command| {
            let keywords = match tag {
                "Player" => {
                    "character controller motor walk run jump sprint crouch platformer top down first person third person"
                }
                cloth::TAG => "cloth fabric wind pin pins sheet deformable surface",
                "Body" => "fall bounce gravity friction collision trigger",
                "Animation" => "animate sprite frames",
                "Room" => "boundary level area trigger",
                "CharacterMotor" => "gravity platformer walk move player jump sprint crouch",
                "Conveyor" => "move walkway platform",
                "Brain" => "ai enemy patrol",
                "Passage" => "npc door doorway crowd queue bottleneck",
                "Pathfinder" => "npc navigation route walk path ai",
                "Crossing" => "npc navigation link jump ladder teleport drop climb",
                "MovingDeck" => "npc lift elevator ferry platform train ride",
                "DeckStop" => "npc lift elevator ferry platform station landing",
                "Corridor" => "road path rail track river pipe tunnel bridge spline curve",
                "Worldgen" => {
                    "world generation worldgen procedural terrain land seed noise graph biome"
                }
                "Machine" => "door gate lift elevator lever switch button puzzle mechanism",
                "LuminousBody" => {
                    "moon planet crater impact fissure lava volcano glow heat space sky celestial rotate cool"
                }
                "GlowSite" => "moon planet sky celestial illumination",
                "JobSpot" => "npc work station seat claim worker",
                "Camera" => "follow view",
                "Render" => "visible visibility layer",
                "SoundZone" => "audio reverb",
                "Hazard" => "damage",
                _ => "",
            };
            let words = format!("{label} {tag} {group} {keywords} {}", purpose(tag)).to_lowercase();
            if self
                .query
                .split_whitespace()
                .all(|word| words.contains(word))
            {
                entries.push(Entry {
                    tag,
                    label,
                    group,
                    command,
                });
            }
        };
        for (label, command) in inspector.additions() {
            push(
                label,
                label,
                if label == "Brain" {
                    "Behavior"
                } else {
                    "Physics"
                },
                Some(command),
            );
        }
        if let Some(actor) = &inspector.selected {
            for kind in actor.player_additions() {
                push(
                    kind.tag(),
                    kind.label(),
                    "Player",
                    Some(kind.add(&actor.id, inspector.three_d)),
                );
            }
        }
        if let Some(actor) = inspector.selected.as_ref().filter(|a| a.render.is_none()) {
            push("Render", "Render", "Appearance", Some(actor.add_render()));
        }
        if let Some(curtain) = &self.curtain {
            if !curtain.attached() {
                push(cloth::TAG, "Curtain", "Deformable surface", None);
            } else if !self.query.is_empty() {
                push(cloth::TAG, "Curtain", ATTACHED, None);
            }
        }
        for &(group, items) in GROUPS {
            for &(tag, label) in items {
                if available(tag, inspector.three_d) && self.parts[tag].is_null() {
                    let args = json!({"scope":self.scope, "tag":tag, "action":"add"});
                    push(tag, label, group, Some(("_gpui_component", args)));
                }
            }
        }
        if inspector.cards.contains_key("Body") {
            push("Body", "Physics body", "Setup", None);
        }
        push("Player", "Player controls", "Setup", None);
        push("Animation", "Animation", "Setup", None);
        if !self.query.is_empty() {
            // A search for an existing component should lead to its controls.
            // Keep repeatable colliders and constraints available for adding.
            for &(tag, label) in GROUPS.iter().flat_map(|(_, items)| *items) {
                if !self.parts[tag].is_null() {
                    push(tag, label, ATTACHED, None);
                }
            }
            for kind in super::player::Kind::ALL {
                if inspector.cards.contains_key(kind.tag()) {
                    push(kind.tag(), kind.label(), ATTACHED, None);
                }
            }
            for tag in ["Rigidbody", "Brain", "Joint"] {
                if inspector.cards.contains_key(tag) {
                    push(tag, tag, ATTACHED, None);
                }
            }
            if inspector
                .selected
                .as_ref()
                .is_some_and(|actor| actor.render.is_some())
            {
                push("Render", "Render", ATTACHED, None);
            }
            entries.sort_by_key(|entry| {
                let label = entry.label.to_lowercase();
                (
                    label != self.query,
                    !label.starts_with(&self.query),
                    entry.group != ATTACHED,
                )
            });
        }
        entries
    }

    pub(super) fn view(
        &self,
        panel: Div,
        inspector: &Inspector,
        window: &mut Window,
        cx: &mut Context<Inspector>,
    ) -> Div {
        let kit = &inspector.kit;
        let mut list = div()
            .id("actor-components")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .tracked_list_scroll(window, cx, 1., Some(self.list.clone()))
            .text_size(px(12.));
        let entries = self.entries(inspector);
        let mut last = None;
        let mut positions = vec![];
        let mut index = 0;
        for (i, entry) in entries.iter().enumerate() {
            if last != Some(entry.group) {
                list = list.child(
                    div()
                        .flex_none()
                        .py_1()
                        .text_color(kit.c("textDim"))
                        .child(entry.group),
                );
                last = Some(entry.group);
                index += 1;
            }
            positions.push(index);
            index += 1;
            let tag = entry.tag;
            let setup = entry.command.is_none();
            let scope = self.scope.clone();
            let hover = kit.c("hover");
            let verb = if entry.group == ATTACHED {
                "Edit"
            } else if setup {
                "Set up"
            } else {
                "Add"
            };
            list = list.child(
                div()
                    .id(tag)
                    .role(Role::Button)
                    .aria_label(format!("{verb} {}", entry.label))
                    .tab_index(0)
                    .flex_none()
                    .flex()
                    .items_center()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(i == self.cursor, |row| row.bg(kit.c("selection")))
                    .hover(move |s| s.bg(hover))
                    .child(description(kit, tag, entry.label))
                    .child(frame::icon(
                        kit,
                        if setup { "chevron-right" } else { "plus" },
                        15.,
                        "textDim",
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.components.as_ref().is_some_and(|p| p.scope == scope) {
                            this.choose_component(tag, window, cx);
                        }
                    })),
            );
        }
        if entries.is_empty() {
            list = list.child(div().text_color(kit.c("textDim")).child(
                "No matches. Try a shorter name or check the components already on this actor.",
            ));
        }
        panel
            .child(
                div()
                    .relative()
                    .flex_none()
                    .h(px(34.))
                    .children(self.search.clone())
                    .child(
                        div()
                            .absolute()
                            .left(px(10.))
                            .top(px(10.))
                            .child(frame::icon(kit, "search", 14., "textDim")),
                    ),
            )
            .child(list)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let Some(panel) = &mut this.components else {
                    return;
                };
                if positions.is_empty() {
                    return;
                }
                panel.cursor = match event.keystroke.key.as_str() {
                    "up" => panel.cursor.saturating_sub(1),
                    "down" => (panel.cursor + 1).min(positions.len() - 1),
                    _ => return,
                }
                .min(positions.len() - 1);
                blockstitch_gpui::list_scroll::reveal_item(&panel.list, positions[panel.cursor]);
                cx.stop_propagation();
                cx.notify();
            }))
    }
}

#[cfg(test)]
mod tests;

pub(super) fn purpose(tag: &str) -> &'static str {
    match tag {
        cloth::TAG => "Paint pins on a sheet of canvas and attach it to the world or an actor.",
        "Body" => "Edit physics or upgrade to separate Rigidbody and Collider components.",
        "Player" => "Set up a character controller, motor and camera together.",
        "Animation" => "Add clips and switch between animation states.",
        "Render" => "Show or hide this actor and set its drawing order.",
        "Rigidbody" => "Make the actor fall, bounce and react to forces.",
        "Collider" => "Give the actor a shape for collisions and triggers.",
        "Joint" | "Constraint" => "Connect two bodies with a hinge, spring or other joint.",
        "Brain" => "Control how a creature acts on its own.",
        "Room" => "Define an area for camera limits and level loading.",
        "Parallax" => "Scroll a background at a different speed.",
        "Camera" => "Move the scene camera to follow this actor.",
        "CharacterController" => "Move a character through the level with collision detection.",
        "CharacterMotor" => "Give a character walking, running and jumping.",
        "PlayerCamera" => "Make the camera follow player movement smoothly.",
        "EncounterZone" => "Start encounters when players enter an area.",
        "Corridor" => {
            "Sweep a road, path, rail line, river or pipe along knots you can drag in the scene view. Give the actor a Corridor collider to make it solid."
        }
        "Worldgen" => {
            "Grow land on this actor from a .blockgen graph: its Terrain, solid ground or Tilemap, with plants, buildings, rivers and roads. The World generation panel edits the graph and shows it first."
        }
        "Machine" => {
            "Join doors, lifts, levers and other actors into one thing that works together."
        }
        "LuminousBody" => {
            "Let things glow on a round actor: craters, fissures and painted patches that start, cool and leave marks by one clock while it turns. It needs a Sphere look and lights the places marked Lit by luminous bodies."
        }
        "GlowSite" => {
            "Let luminous bodies light what is around this actor, by what of each glow shows from here."
        }
        "Captured" => {
            "Remembers which capture the actors under it came from, so a new look at the place brings them up to date."
        }
        "JobSpot" => "Mark a place one character at a time can claim to work, sit or stand guard.",
        "Pathfinder" => {
            "Find routes this character's own body fits, over ground that can change or move."
        }
        "Crossing" => "Let characters jump, climb or teleport from here to another actor.",
        "MovingDeck" => "Carry characters between stops, like a lift or a ferry.",
        "DeckStop" => "Mark where characters get on and off a moving deck.",
        "Passage" => {
            "Mark a doorway or gap that characters walk through one at a time. Its X runs across the opening."
        }
        "Persist" => "Keep this actor and its state when changing scenes.",
        "Light2d" | "Light" => "Light up nearby objects.",
        "Volume" => "Change the environment when the camera enters an area.",
        "Probe" => "Capture local lighting and reflections.",
        "SoundZone" => "Change how sounds echo in an area.",
        "Water" => "Add a water surface with waves.",
        "Buoyancy" => "Make a physics body float on water.",
        "Moisture" => "Track wetness and let plants sprout.",
        "Conveyor" => "Carry characters standing on this surface.",
        "Hazard" => "Hurt or push back a character on contact.",
        "Emitter" => "Release particles such as sparks or smoke.",
        "Trail" => "Draw a streak behind a moving actor.",
        "Fracture" => "Let an actor break into pieces.",
        _ => "",
    }
}

/// A small button for something done to a component as a whole.
fn action(
    kit: &super::Kit,
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    command: impl Fn() -> crate::backend::Command + 'static,
    cx: &Context<Inspector>,
) -> Stateful<Div> {
    let hover = kit.c("hover");
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(3.))
        .rounded(px(4.))
        .border_1()
        .border_color(kit.c("border"))
        .bg(kit.c("panelRaised"))
        .hover(move |s| s.bg(hover))
        .cursor_pointer()
        .child(frame::icon(kit, icon, 13., "textDim"))
        .child(label)
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(command())))
}

fn description(kit: &super::Kit, tag: &str, label: &'static str) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
        .child(div().text_color(kit.c("textDim")).child(purpose(tag)))
}

impl Panel {
    pub(super) fn attached(
        &self,
        mut body: Stateful<Div>,
        inspector: &Inspector,
        cx: &Context<Inspector>,
    ) -> Stateful<Div> {
        let kit = &inspector.kit;
        if let Some(curtain) = &self.curtain {
            body = curtain.attach(body, inspector, cx);
        }
        for &(tag, label) in GROUPS.iter().flat_map(|(_, items)| *items) {
            if self.parts[tag].is_null() {
                continue;
            }
            let detail = self.expanded.get(tag);
            let glyph = match tag {
                "Light" | "Light2d" => "sun",
                "Room" => "square-dashed",
                "SoundZone" => "volume-2",
                "Emitter" => "sparkles",
                "Water" | "Moisture" | "Buoyancy" => "droplets",
                "Hazard" => "triangle-alert",
                "JobSpot" => "user",
                "Corridor" => "route",
                "Worldgen" => "mountain",
                "Machine" => "cog",
                "Captured" => "camera",
                "LuminousBody" => "flame",
                "GlowSite" => "sun",
                _ => "box",
            };
            let toggle = inspector
                .section(tag, label, glyph, detail.is_some())
                .flex_1()
                .min_w_0()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(panel) = &mut this.components
                        && panel.expanded.remove(tag).is_some()
                    {
                        if tag == "Room"
                            && let Some(portal) = &mut panel.portal
                        {
                            portal.draft = None;
                        }
                        cx.notify();
                    } else {
                        this.open_component(tag, cx);
                        this.reveal_section(tag);
                    }
                }));
            let portal = self.portal.as_ref().filter(|_| tag == "Room");
            let paired = tag == "Room"
                && (!self.parts[tag]["room"]["doorway_3d"]["continuous"].is_null()
                    || portal.is_some_and(|p| p.paired()));
            let args = json!({"scope":self.scope,"tag":tag,"action":"remove"});
            let bar = div()
                .flex_none()
                .flex()
                .items_center()
                .bg(kit.c("panelRaised"))
                .child(toggle)
                .when(
                    detail.is_some() && !paired && !portal.is_some_and(|p| p.draft.is_some()),
                    |b| {
                        b.child(
                            tool(kit, "Remove component", "trash-2", false, false)
                                .id(SharedString::from(format!("remove-{tag}")))
                                .aria_label(format!("Remove {label}"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(("_gpui_component", args.clone()))
                                })),
                        )
                    },
                );
            body = body.child(bar);
            let Some(detail) = detail else {
                continue;
            };
            let mut content = div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_color(kit.c("textDim")).child(purpose(tag)))
                .when(matches!(tag, "Corridor" | "Worldgen"), |b| {
                    let actor = self.scope["actorId"].as_str().unwrap_or_default();
                    let part = &self.parts[tag];
                    let head = match tag {
                        "Corridor" => corridor::panel(kit, actor, &part["corridor"], cx),
                        _ => worldgen::panel(kit, actor, &part["worldgen"], cx),
                    };
                    b.child(head)
                        .child(items::view(kit, tag, actor, &self.parts[tag], detail, cx))
                })
                .when(
                    matches!(tag, "Machine" | "Captured" | "LuminousBody"),
                    |b| {
                        let part = &self.parts[tag];
                        let count = |list: &Value| list.as_array().map_or(0, Vec::len);
                        let hover = kit.c("hover");
                        let (said, label, open, args) = if tag == "Machine" {
                            let machine = &part["machine"];
                            let said = format!(
                                "{} parts, {} wires",
                                count(&machine["parts"]),
                                count(&machine["wires"])
                            );
                            let args = json!({"actorId": self.scope["actorId"]});
                            (said, "Open in Machines", "_gpui_machine", args)
                        } else if tag == "LuminousBody" {
                            let events = &part["body"]["events"];
                            let names = events.as_array().into_iter().flatten();
                            let names: Vec<_> = names.filter_map(|e| e["name"].as_str()).collect();
                            let said = if names.is_empty() {
                                "Nothing glows on it yet".to_string()
                            } else {
                                names.join(", ")
                            };
                            let args = json!({"actorId": self.scope["actorId"]});
                            (said, "Open in Glows", "_gpui_glows", args)
                        } else {
                            let captured = &part["captured"];
                            let said = format!("{} pieces", count(&captured["made"]));
                            let args = json!({"capture": captured["capture"]});
                            (said, "Open in Captures", "_gpui_capture", args)
                        };
                        b.child(said).child(
                            div()
                                .id(label)
                                .role(Role::Button)
                                .aria_label(label)
                                .tab_index(0)
                                .px_2()
                                .py(px(3.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(kit.c("border"))
                                .bg(kit.c("panelRaised"))
                                .hover(move |s| s.bg(hover))
                                .cursor_pointer()
                                .child(label)
                                .on_click(
                                    cx.listener(move |_, _, _, cx| cx.emit((open, args.clone()))),
                                ),
                        )
                    },
                )
                .when(
                    !matches!(tag, "Machine" | "Captured")
                        && !paired
                        && !portal.is_some_and(|p| p.draft.is_some()),
                    |body| body.child(detail.form.clone()),
                );
            if let Some(portal) = portal {
                content = content.child(portal.view(inspector, cx));
            } else if paired {
                content = content.child(
                    "This room has a continuous portal. Use the matching test editor to edit it.",
                );
            }
            if tag == "EncounterZone" {
                let actor_id = self.scope["actorId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let zone_id = self.parts[tag]["zone_id"].as_str().unwrap_or_default();
                let hover = kit.c("hover");
                let dim = kit.c("textDim");
                let rehearse_args = json!({"actorId": actor_id});
                let mut trace_box = div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .mt_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(kit.c("borderSoft"))
                    .text_size(px(11.))
                    .text_color(dim)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .text_color(kit.c("text"))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Encounter trace"),
                            )
                            .child(
                                div()
                                    .id("encounter-rehearse")
                                    .role(Role::Button)
                                    .aria_label("Rehearse encounter zone")
                                    .tab_index(0)
                                    .px_2()
                                    .py(px(3.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(kit.c("border"))
                                    .bg(kit.c("panelRaised"))
                                    .hover(move |s| s.bg(hover))
                                    .cursor_pointer()
                                    .text_color(kit.c("text"))
                                    .child("Rehearse")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(("rehearse_encounter", rehearse_args.clone()));
                                    })),
                            ),
                    );
                let mut shown_rows = 0usize;
                for (prefix, source) in [
                    ("Rehearsal", &self.workbench_rehearsal),
                    ("Live", &self.encounter_trace),
                ] {
                    if let Some(rows) = source.as_array() {
                        for row in rows.iter().rev() {
                            let row_actor = row["zone_actor"].as_str().unwrap_or_default();
                            let row_zone = row["zone_id"].as_str().unwrap_or_default();
                            if !actor_id.is_empty()
                                && row_actor != actor_id
                                && (zone_id.is_empty() || row_zone != zone_id)
                            {
                                continue;
                            }
                            let reason = row["reason"].as_str().unwrap_or("unknown");
                            let status = row["status"].as_str().unwrap_or("info");
                            let tick = row["tick"].as_u64().unwrap_or(0);
                            trace_box = trace_box.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_color(kit.c("text"))
                                            .child(format!("{prefix} t{tick}: {reason}")),
                                    )
                                    .child(
                                        div().text_color(kit.c("accent")).child(status.to_string()),
                                    ),
                            );
                            shown_rows += 1;
                            if shown_rows >= 8 {
                                break;
                            }
                        }
                    }
                }
                if shown_rows == 0 {
                    trace_box = trace_box.child(
                        "No trace yet. Press Play or Rehearse to inspect why a rule fired or declined.",
                    );
                }
                content = content.child(trace_box);
            }

            body = body.child(content);
        }
        body
    }
}
