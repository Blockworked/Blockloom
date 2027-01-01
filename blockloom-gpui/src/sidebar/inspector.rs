//! Authored values follow the selected actor, even when the tree is filtered.
#[cfg(not(target_arch = "wasm32"))]
mod appearance;
#[cfg(not(target_arch = "wasm32"))]
mod components;
pub(crate) mod live;
#[cfg(not(target_arch = "wasm32"))]
mod physics;
#[cfg(not(target_arch = "wasm32"))]
mod player;
#[cfg(not(target_arch = "wasm32"))]
mod prefab;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod screen;
#[cfg(not(target_arch = "wasm32"))]
mod tiles;

use super::{Command, Control, ControlEvent, Field, Kit, StitchControl, icon};
use blockloom_core::scene::Placement;
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::Check;
use blockstitch_view::property_form::shown;
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::rc::Rc;

#[derive(Debug, PartialEq, Deserialize)]
struct RenderSettings {
    visible: bool,
    #[serde(default)]
    layer: i32,
}

#[derive(Debug, PartialEq)]
struct Selection {
    id: String,
    name: String,
    place: Placement,
    render: Option<RenderSettings>,
    #[cfg(not(target_arch = "wasm32"))]
    checkpoint_scene: bool,
    #[cfg(not(target_arch = "wasm32"))]
    physics: Vec<physics::Part>,
    #[cfg(not(target_arch = "wasm32"))]
    layer_names: Vec<String>,
}

impl Selection {
    fn read(state: &Value) -> Option<Self> {
        let id = state["selected_actor"].as_str()?;
        let actors = state["project"]["actors"].as_array()?;
        let actor = actors.iter().find(|a| a["id"] == id)?;
        let components = actor["components"].as_array()?;
        let component = |name: &str| components.iter().find(|c| c["component"] == name);
        Some(Self {
            id: id.into(),
            name: actor["name"].as_str()?.into(),
            place: Placement::deserialize(&component("Place")?["placement"]).ok()?,
            #[cfg(not(target_arch = "wasm32"))]
            checkpoint_scene: super::checkpoint_scene(state),
            #[cfg(not(target_arch = "wasm32"))]
            physics: physics::parts(components, actors, id),
            #[cfg(not(target_arch = "wasm32"))]
            layer_names: crate::palette::layer_names(&state["project"]),
            render: component("Render").and_then(|c| RenderSettings::deserialize(c).ok()),
        })
    }

    fn property(&self, component: &str, path: &str, value: Value) -> Command {
        (
            "set_property",
            json!({
                "target": format!("actor:{}/{component}", self.id), "path": path, "value": value
            }),
        )
    }

    fn add_render(&self) -> Command {
        (
            "add_component",
            json!({"actorId": self.id, "type": "Render"}),
        )
    }

    fn set_visible(&mut self, visible: bool) -> Option<Command> {
        let render = self.render.as_mut()?;
        if render.visible == visible {
            return None;
        }
        render.visible = visible;
        Some(self.property("Render", "visible", json!(visible)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Number {
    Position(usize),
    Rotation(usize),
    Size,
    Stretch(usize),
    Layer,
}
use Number::*;

type Row = (&'static str, &'static [Number]);

fn rows(three_d: bool) -> &'static [Row] {
    if three_d {
        &[
            ("Position (m)", &[Position(0), Position(1), Position(2)]),
            ("Rotation (°)", &[Rotation(0), Rotation(1), Rotation(2)]),
            ("Scale", &[Size]),
            ("Axis scale", &[Stretch(0), Stretch(1), Stretch(2)]),
        ]
    } else {
        &[
            ("Position (px)", &[Position(0), Position(1)]),
            ("Rotation (°)", &[Rotation(2)]),
            ("Scale", &[Size]),
            ("Axis scale", &[Stretch(0), Stretch(1)]),
            ("Layer", &[Layer]),
        ]
    }
}

impl Number {
    fn text(self, actor: &Selection) -> String {
        let place = &actor.place;
        let value = match self {
            Position(i) => place.position[i],
            Rotation(i) => place.rotation[i],
            Size => place.scale,
            Stretch(i) => place.stretch[i],
            Layer => {
                return actor
                    .render
                    .as_ref()
                    .map(|r| r.layer.to_string())
                    .unwrap_or_default();
            }
        };
        shown(Some(&json!(value)))
    }

    fn commit(self, actor: &mut Selection, raw: &str) -> Option<Command> {
        let raw = match raw.trim() {
            "" if matches!(self, Size | Stretch(_)) => "1",
            "" => "0",
            // Blurring an untouched seven-digit display must preserve the authored f32.
            text if text == self.text(actor) => return None,
            text => text,
        };

        let place = &mut actor.place;
        let (slot, path) = match self {
            Position(i) => (&mut place.position[i], format!("placement.position.{i}")),
            Rotation(i) => (&mut place.rotation[i], format!("placement.rotation.{i}")),
            Size => (&mut place.scale, "placement.scale".into()),
            Stretch(i) => (&mut place.stretch[i], "placement.stretch".into()),
            Layer => {
                // Round layers toward positive infinity on ties, including negative ties.
                let layer = (raw.parse::<f64>().ok()? + 0.5).floor();
                if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&layer) {
                    return None;
                }
                let value = layer as i32;
                let render = actor.render.as_mut()?;
                if render.layer == value {
                    return None;
                }
                render.layer = value;
                return Some(actor.property("Render", "layer", json!(value)));
            }
        };
        let value = raw.parse::<f32>().ok().filter(|n| n.is_finite())?;
        if *slot == value {
            return None;
        }
        *slot = value;
        // Unit stretch is omitted on disk, so the first edit needs the entire vector.
        let next = if matches!(self, Stretch(_)) {
            json!(place.stretch)
        } else {
            json!(value)
        };
        Some(actor.property("Place", &path, next))
    }
}

struct InputRow {
    label: &'static str,
    fields: Vec<(Number, Entity<StitchControl>)>,
}

pub struct Inspector {
    kit: Rc<Kit>,
    transform_open: bool,
    scroll: ScrollHandle,
    reveal: Option<(String, ScrollAnchor)>,
    width: f64,
    focus: FocusHandle,
    selected: Option<Selection>,
    rows: Vec<InputRow>,
    visible: Entity<StitchControl>,
    #[cfg(not(target_arch = "wasm32"))]
    three_d: bool,
    #[cfg(not(target_arch = "wasm32"))]
    cards: std::collections::HashMap<String, physics::Card>,
    #[cfg(not(target_arch = "wasm32"))]
    setup: Option<player::Setup>,
    #[cfg(not(target_arch = "wasm32"))]
    tiles: Option<tiles::Panel>,
    #[cfg(not(target_arch = "wasm32"))]
    appearance: Option<appearance::Panel>,
    #[cfg(not(target_arch = "wasm32"))]
    components: Option<components::Panel>,
    live: Value,
    #[cfg(not(target_arch = "wasm32"))]
    prefab: Option<prefab::Panel>,
    #[cfg(not(target_arch = "wasm32"))]
    screen: Option<screen::Panel>,
}

const CAPTION: f64 = 84.;
const AXIS: f64 = 14.;
const GAP: f64 = 4.;

fn inline_axes(width: f64, n: f64) -> bool {
    width >= CAPTION + n * (AXIS + 48.) + GAP * (n - 1.)
}

impl Inspector {
    pub(crate) fn new(
        kit: &Rc<Kit>,
        three_d: bool,
        window: &mut Window,
        cx: &mut Context<Inspector>,
    ) -> Self {
        let mut inputs = Vec::new();
        for &(label, numbers) in rows(three_d) {
            let mut fields = Vec::new();
            for (i, &number) in numbers.iter().enumerate() {
                let name = if numbers.len() == 1 {
                    label.to_owned()
                } else {
                    format!("{label} {}", ["X", "Y", "Z"][i])
                };
                let input = cx.new(|cx| {
                    let mut field = StitchControl::new(
                        Control::Field(Field {
                            enabled: true,
                            font_size: Some(12.),
                            ..Default::default()
                        }),
                        kit.clone(),
                        window,
                        cx,
                    );
                    field.set_accessible_name(Some(name), cx);
                    field
                });
                cx.subscribe_in(
                    &input,
                    window,
                    move |this, field, event: &ControlEvent, window, cx| {
                        let inspector = this;
                        if matches!(
                            event,
                            ControlEvent::Accepted | ControlEvent::EditingFinished
                        ) {
                            let Some(actor) = &mut inspector.selected else {
                                return;
                            };
                            let raw = field.read(cx).text().unwrap_or_default();
                            if let Some(command) = number.commit(actor, &raw) {
                                cx.emit(command);
                            }
                            field.update(cx, |f, cx| f.set_text(&number.text(actor), cx));
                            if matches!(event, ControlEvent::Accepted) {
                                inspector.focus.focus(window, cx);
                            }
                        }
                    },
                )
                .detach();
                fields.push((number, input));
            }
            inputs.push(InputRow { label, fields });
        }
        let visible = cx.new(|cx| {
            StitchControl::new(
                Control::Check(Check {
                    enabled: true,
                    text: "Visible".into(),
                    ..Default::default()
                }),
                kit.clone(),
                window,
                cx,
            )
        });
        cx.subscribe(&visible, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Toggled(on) = event
                && let Some(actor) = &mut this.selected
                && let Some(command) = actor.set_visible(*on)
            {
                cx.emit(command);
            }
        })
        .detach();
        let inspector = Self {
            kit: kit.clone(),
            transform_open: true,
            scroll: Default::default(),
            reveal: None,
            width: Self::WIDTH,
            #[cfg(not(target_arch = "wasm32"))]
            three_d,
            #[cfg(not(target_arch = "wasm32"))]
            cards: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            setup: None,
            #[cfg(not(target_arch = "wasm32"))]
            tiles: None,
            #[cfg(not(target_arch = "wasm32"))]
            appearance: None,
            #[cfg(not(target_arch = "wasm32"))]
            components: None,
            live: Value::Null,
            #[cfg(not(target_arch = "wasm32"))]
            prefab: None,
            #[cfg(not(target_arch = "wasm32"))]
            screen: None,
            focus: cx.focus_handle(),
            selected: None,
            rows: inputs,
            visible,
        };
        inspector.resize(Self::WIDTH - 24., cx);
        inspector
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn is_3d(&self) -> bool {
        self.three_d
    }

    pub(crate) fn set_width(&mut self, width: f64, cx: &mut Context<Inspector>) {
        let clamped = width.max(200.);
        if (self.width - clamped).abs() >= 1. {
            self.width = clamped;
            self.resize(clamped - 24., cx);
            cx.notify();
        }
    }

    pub(crate) fn editing(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) && !self.focus.is_focused(window)
    }

    // Detached fields still have their blur subscriptions in the original window.
    pub(crate) fn finish_transform(&self, window: &Window, cx: &mut Context<Self>) {
        for (_, field) in self.rows.iter().flat_map(|row| &row.fields) {
            if field.focus_handle(cx).is_focused(window) {
                field.update(cx, |_, cx| cx.emit(ControlEvent::EditingFinished));
                break;
            }
        }
    }

    pub(super) fn resize(&self, width: f64, cx: &mut Context<Inspector>) {
        let width = width.max(176.);
        for row in &self.rows {
            let n = row.fields.len() as f64;
            let w = if n == 1. {
                (width - CAPTION).max(60.)
            } else {
                {
                    let caption = if inline_axes(width, n) { CAPTION } else { 0. };
                    (((width - caption - GAP * (n - 1.)) / n) - AXIS)
                        .floor()
                        .max(36.)
                }
            };
            for (_, input) in &row.fields {
                input.update(cx, |field, cx| {
                    field.size = Some((w, 28.));
                    cx.notify();
                });
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(panel) = &self.appearance {
                panel.set_width(width, cx);
            }
            if let Some(panel) = &self.components {
                panel.set_width(width, cx);
            }
            for card in self.cards.values() {
                card.set_width(width, cx);
            }
            if let Some(setup) = &self.setup {
                setup.set_width(width, cx);
            }
            if let Some(panel) = &self.tiles {
                panel.set_width(width, cx);
            }
            if let Some(panel) = &self.screen {
                panel.set_width(width, cx);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn reveal_section(&mut self, id: &str) {
        self.reveal = Some((id.to_owned(), ScrollAnchor::for_handle(self.scroll.clone())));
    }

    fn section(
        &self,
        id: &str,
        caption: impl Into<SharedString>,
        glyph: &'static str,
        open: bool,
    ) -> Stateful<Div> {
        let kit = &self.kit;
        let hover = kit.c("hover");
        let accent = kit.c("accent");
        let caption = caption.into();
        div()
            .id(SharedString::from(id.to_owned()))
            .anchor_scroll(
                self.reveal
                    .as_ref()
                    .filter(|(target, _)| target == id)
                    .map(|(_, anchor)| anchor.clone()),
            )
            .role(Role::Button)
            .aria_label(caption.clone())
            .aria_expanded(open)
            .tab_index(0)
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_1()
            .h(px(29.))
            .bg(kit.c("panelRaised"))
            .border_y_1()
            .border_color(kit.c("borderSoft"))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .focus_visible(move |s| s.border_color(accent))
            .child(icon(
                kit,
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
            ))
            .child(icon(kit, glyph))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(caption),
            )
    }

    pub(crate) fn sync(&mut self, state: &Value, cx: &mut Context<Inspector>) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.sync_prefab(state, cx);
            self.sync_tilemap(state, cx);
            self.sync_components(state, cx);
            self.sync_screen(state, cx);
            self.sync_appearance(state, cx);
        }
        self.sync_live(state, cx);
        let next = Selection::read(state);
        if next == self.selected {
            return;
        }
        cx.notify();
        let previous = std::mem::replace(&mut self.selected, next);
        if previous.as_ref().map(|a| &a.id) != self.selected.as_ref().map(|a| &a.id) {
            self.scroll.set_offset(Point::default());
            self.reveal = None;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.sync_player(previous.as_ref(), cx);
            self.sync_physics(previous.as_ref(), cx);
        }
        let Some(actor) = &self.selected else { return };
        let same = previous.as_ref().filter(|old| old.id == actor.id);
        for (number, input) in self.rows.iter().flat_map(|row| &row.fields) {
            let text = number.text(actor);
            // An unrelated patch must leave a half-typed value and its caret alone.
            if same.is_none_or(|old| number.text(old) != text) {
                input.update(cx, |field, cx| field.set_text(&text, cx));
            }
        }
        if let Some(render) = &actor.render {
            self.visible.update(cx, |control, cx| {
                if let Control::Check(check) = &mut control.control {
                    check.checked = render.visible;
                    cx.notify();
                }
            });
        }
    }

    pub const WIDTH: f64 = 240.;
}

impl EventEmitter<Command> for Inspector {}

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let panel = div()
            .when(cfg!(target_arch = "wasm32"), |d| {
                d.w(px(Self::WIDTH as f32)).flex_none()
            })
            .when(!cfg!(target_arch = "wasm32"), |d| d.w_full())
            .h_full()
            .flex()
            .flex_col()
            .bg(kit.c("panel"))
            .px_3()
            .py_2()
            .gap_2()
            .text_size(px(13.));
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(screen) = &self.screen {
            return screen.view(panel, self, window, cx);
        }
        let Some(actor) = &self.selected else {
            return panel
                .when(cfg!(target_arch = "wasm32"), |d| d.child("Inspector"))
                .child(
                    div()
                        .text_color(kit.c("textDim"))
                        .child("Select an actor to edit its properties."),
                );
        };
        let dim = kit.c("textDim");
        #[cfg(not(target_arch = "wasm32"))]
        if actor.checkpoint_scene && self.components.is_none() {
            return panel.child(div().text_color(dim).child("Stop Play to edit this actor."));
        }
        let hover = kit.c("hover");
        let args = json!({"actorId":actor.id,"name":actor.name});
        let header = div()
            .id("inspector-actor")
            .flex()
            .items_center()
            .flex_none()
            .gap_1()
            .when(cfg!(target_arch = "wasm32"), |h| {
                h.child(div().text_color(dim).child("Inspector"))
            })
            .child(
                div()
                    .id("rename-inspected-actor")
                    .role(Role::Button)
                    .aria_label(format!("Rename {}", actor.name))
                    .tab_index(0)
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(px(30.))
                    .hover(move |s| s.bg(hover))
                    .child(icon(kit, "box"))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(actor.name.clone()),
                    )
                    .child(icon(kit, "pencil"))
                    .on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(("rename_actor", args.clone()))),
                    ),
            )
            .when(actor.render.is_some(), |h| h.child(self.visible.clone()));
        #[cfg(not(target_arch = "wasm32"))]
        let header = crate::workspace::handle(
            header,
            crate::workspace::PanelId::Inspector,
            "Inspector",
            kit,
        );
        let panel = panel.relative().child(header);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(components) = self
            .components
            .as_ref()
            .filter(|p| p.open && !actor.checkpoint_scene)
        {
            return components.view(
                panel
                    .child(self.component_button(cx))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape"
                            && let Some(p) = &mut this.components
                        {
                            p.open = false;
                            this.focus.focus(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }
                    })),
                self,
                window,
                cx,
            );
        }
        let body = div()
            .id(SharedString::from(format!("inspector-fields-{}", actor.id)))
            .track_focus(&self.focus)
            .flex_1()
            .min_h_0()
            .tracked_list_scroll(window, cx, 1., Some(self.scroll.clone()))
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(px(12.))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let inspector = this;
                #[cfg(not(target_arch = "wasm32"))]
                if event.keystroke.key == "escape" && inspector.dismiss_prefab_prompt(cx) {
                    cx.stop_propagation();
                    return;
                }
                match event.keystroke.key.as_str() {
                    "tab" if event.keystroke.modifiers.shift => window.focus_prev(cx),
                    "tab" => window.focus_next(cx),
                    "escape" => {
                        let Some(actor) = &inspector.selected else {
                            return;
                        };
                        for (number, field) in inspector.rows.iter().flat_map(|r| &r.fields) {
                            if field.focus_handle(cx).is_focused(window) {
                                field.update(cx, |f, cx| f.set_text(&number.text(actor), cx));
                                inspector.focus.focus(window, cx);
                                break;
                            }
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }));
        let mut body = body.child(
            self.section("transform", "Transform", "move", self.transform_open)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.transform_open = !this.transform_open;
                    cx.notify();
                })),
        );
        for row in &self.rows {
            if !self.transform_open || row.fields[0].0 == Layer {
                continue;
            }
            let caption = div().text_color(dim).child(row.label);
            let line = div().flex().flex_none().items_center();
            if let [(_, input)] = row.fields.as_slice() {
                body = body.child(
                    line.child(caption.w(px(CAPTION as f32)))
                        .child(input.clone()),
                );
            } else {
                let mut line = line.gap(px(GAP as f32));
                for (axis, (_, input)) in ["X", "Y", "Z"].into_iter().zip(&row.fields) {
                    line = line.child(
                        div()
                            .flex()
                            .items_center()
                            .child(div().text_color(dim).w(px(AXIS as f32)).child(axis))
                            .child(input.clone()),
                    );
                }
                if inline_axes(self.width - 24., row.fields.len() as f64) {
                    body = body.child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .child(caption.w(px(CAPTION as f32)))
                            .child(line),
                    );
                } else {
                    body = body.child(caption.flex_none()).child(line);
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let mut body = self.appearance_controls(body, cx);
        #[cfg(not(target_arch = "wasm32"))]
        let show_layer = self.showing_shape();
        #[cfg(target_arch = "wasm32")]
        let show_layer = true;
        if actor.render.is_some()
            && show_layer
            && let Some(row) = self.rows.iter().find(|r| r.fields[0].0 == Layer)
        {
            body = body.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .text_color(dim)
                            .w(px(CAPTION as f32))
                            .child("Draw layer"),
                    )
                    .child(row.fields[0].1.clone()),
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        if actor.checkpoint_scene
            && let Some(parts) = &self.components
        {
            return panel.child(body).child(parts.picker.clone());
        }
        #[cfg(target_arch = "wasm32")]
        if actor.render.is_none() {
            let command = actor.add_render();
            body = body.child(
                self.section("add-render", "Add visibility", "plus", false)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(command.clone()))),
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        let body = self.tilemap_controls(body, window, cx);
        #[cfg(not(target_arch = "wasm32"))]
        let body = self.prefab_controls(body, cx);
        let body = self.live_lines(body);
        #[cfg(not(target_arch = "wasm32"))]
        let body = self.physics_controls(body, cx);
        #[cfg(not(target_arch = "wasm32"))]
        let body = if let Some(parts) = &self.components {
            parts.attached(body, self, cx)
        } else {
            body
        };
        #[cfg(not(target_arch = "wasm32"))]
        let body = self.player_controls(body, cx);

        #[cfg(not(target_arch = "wasm32"))]
        let body = {
            let mut tools = div().flex_none().flex().flex_wrap().gap_1();
            for (name, glyph, action) in [
                ("Rust script", "file-code", "editor.scripts"),
                ("Material", "palette", "editor.material"),
            ] {
                tools = tools.child(
                    crate::workspace::tool(kit, name, glyph, false, true).on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(("_gpui_open", json!(action)))),
                    ),
                );
            }
            // What a terrain grows has a panel of its own.
            if let Some(actor) = self.appearance.as_ref().and_then(|p| p.terrain_actor()) {
                tools = tools
                    .child(
                        crate::workspace::tool(kit, "Terrain", "map", false, true).on_click(
                            cx.listener(|_, _, _, cx| {
                                cx.emit(("_gpui_open", json!("editor.terrain")))
                            }),
                        ),
                    )
                    .child(
                        crate::workspace::tool(kit, "Ecology", "trees", false, true).on_click(
                            cx.listener(move |_, _, _, cx| {
                                cx.emit(("_gpui_ecology", json!({"actorId": actor})))
                            }),
                        ),
                    );
            }
            body.when(self.components.is_some(), |b| b.child(tools))
        };
        #[cfg(target_arch = "wasm32")]
        let body = body.when(crate::is_studio(), |mut body| {
            for (label, glyph) in [
                ("Appearance", "palette"),
                ("Physics", "box"),
                ("World", "map"),
                ("Assets", "folder-open"),
            ] {
                body = body.child(studio_tool(kit, label, glyph, label));
            }
            body.child(studio_tool(kit, "Add component", "plus", "Components"))
        });
        if let Some((_, anchor)) = self.reveal.take() {
            anchor.scroll_to(window, cx);
            // The anchor applies its offset on the next frame, even with a
            // stationary pointer and no other change to the Inspector.
            window.request_animation_frame();
        }
        let panel = panel.child(body);
        #[cfg(not(target_arch = "wasm32"))]
        let panel = if let Some(parts) = &self.components {
            panel
                .child(self.component_button(cx))
                .child(parts.picker.clone())
        } else {
            panel
        };
        panel
    }
}

#[cfg(target_arch = "wasm32")]
fn studio_tool(
    kit: &Kit,
    label: &'static str,
    glyph: &str,
    section: &'static str,
) -> Stateful<Div> {
    let hover = kit.c("hover");
    div()
        .id(label)
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .h(px(29.))
        .rounded(px(5.))
        .border_1()
        .border_color(kit.c("borderSoft"))
        .bg(kit.c("panelRaised"))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icon(kit, glyph))
        .child(div().flex_1().child(label))
        .child(icon(kit, "chevron-right"))
        .on_click(move |_, _, _| crate::open_inspector(section))
}

// Keep choice values stable for editing, including visibility conditions.
#[cfg(not(target_arch = "wasm32"))]
fn label_choices(field: &mut Value) {
    let mut labels = serde_json::Map::new();
    for name in field["options"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(
            field["variants"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| &v["name"]),
        )
        .filter_map(Value::as_str)
    {
        let mut next = String::new();
        let mut lower = false;
        for c in name.chars() {
            if lower && c.is_uppercase() {
                next.push(' ');
                next.extend(c.to_lowercase());
            } else {
                next.push(c);
            }
            lower = c.is_lowercase();
        }
        if next != name {
            labels.insert(name.into(), Value::String(next));
        }
    }
    if !labels.is_empty() {
        field["ui"]["option_labels"] = Value::Object(labels);
    }
}

#[cfg(test)]
mod tests {
    use super::physics::{self, Part};
    use super::{Command, Number::*, RenderSettings, Selection, Value, json, rows};
    use crate::{backend, updates::Dirty};
    use blockloom_app::{AppHandle, Backend, Event};
    use std::{env, process, sync::mpsc};

    #[test]
    fn fields_match_the_scene_and_keep_hidden_axes() {
        let numbers = |three_d| {
            rows(three_d)
                .iter()
                .flat_map(|(_, fields)| fields.iter().copied())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            numbers(false),
            [
                Position(0),
                Position(1),
                Rotation(2),
                Size,
                Stretch(0),
                Stretch(1),
                Layer
            ]
        );
        assert_eq!(
            numbers(true),
            [
                Position(0),
                Position(1),
                Position(2),
                Rotation(0),
                Rotation(1),
                Rotation(2),
                Size,
                Stretch(0),
                Stretch(1),
                Stretch(2)
            ]
        );
        let mut state = json!({"selected_actor": "b", "project": {"actors":[
            {"id":"a","name":"First"},
            {"id":"b","name":"Second","components":[{"component":"Place","placement":{"stretch":[1,1,3]}}]}
        ]}});
        let mut actor = Selection::read(&state).unwrap();
        for raw in ["", "NaN", "inf", "-1e99", "?", " 1.0 "] {
            assert!(Size.commit(&mut actor, raw).is_none());
        }
        assert!(Layer.commit(&mut actor, "2").is_none());
        assert!(actor.set_visible(false).is_none());
        let (_, first) = Stretch(0).commit(&mut actor, "-2").unwrap();
        assert_eq!(first["target"], "actor:b/Place");
        let (_, second) = Stretch(1).commit(&mut actor, " 0.5 ").unwrap();
        assert_eq!(second["value"], json!([-2., 0.5, 3.]));
        state["selected_actor"] = Value::Null;
        assert!(Selection::read(&state).is_none());
        state["selected_actor"] = json!("deleted");
        assert!(Selection::read(&state).is_none());
    }

    #[test]
    fn transform_display_preserves_precision_and_clearing_restores_defaults() {
        let state = json!({"selected_actor":"a","project":{"actors":[
            {"id":"a","name":"Actor","components":[
                {"component":"Place","placement":{
                    "position":[1.2345678,2,3],"rotation":[4,5,6],"scale":1.0000001,"stretch":[2,3,4]
                }},
                {"component":"Render","visible":true,"layer":8}
            ]}
        ]}});
        let mut actor = Selection::read(&state).unwrap();
        let shown = Position(0).text(&actor);
        assert_eq!(shown, "1.234568");
        assert!(Position(0).commit(&mut actor, &shown).is_none());
        assert!(Position(0).commit(&mut actor, "not a number").is_none());
        assert_eq!(actor.place.position[0], 1.2345678);
        for field in [Position(1), Rotation(2), Size, Stretch(0), Layer] {
            assert!(field.commit(&mut actor, "  ").is_some());
            assert!(field.commit(&mut actor, "").is_none());
        }
        assert_eq!(actor.place.position, [1.2345678, 0., 3.]);
        assert_eq!(actor.place.rotation, [4., 5., 0.]);
        assert_eq!(actor.place.scale, 1.);
        assert_eq!(actor.place.stretch, [1., 3., 4.]);
        assert_eq!(actor.render.unwrap().layer, 0);
    }

    #[test]
    fn component_edits_round_trip_through_patches_and_history() {
        const CHILD: &str = "BLOCKLOOM_INSPECTOR_TEST";
        if env::var_os(CHILD).is_none() {
            let root = tempfile::tempdir().unwrap();
            let status = process::Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    std::thread::current().name().unwrap(),
                    "--nocapture",
                ])
                .current_dir(root.path())
                .env(CHILD, "1")
                .env("HOME", root.path())
                .env("BLOCKLOOM_DATA_DIR", root.path().join("data"))
                .status()
                .unwrap();
            assert!(status.success());
            assert!(
                root.path()
                    .join("projects/Inspector/project.blockloom")
                    .is_file()
            );
            return;
        }
        let root = env::current_dir().unwrap();
        assert_eq!(
            blockloom_core::project::data_dir(),
            root.join("data/blockloom")
        );
        let (tx, rx) = mpsc::channel();
        let backend = Backend::start(AppHandle::new(move |event| {
            if let Event::State(message) = event {
                tx.send(message).unwrap();
            }
        }));
        let mut state = Value::Null;
        Dirty::default().apply(
            &mut state,
            serde_json::from_str(&backend.frontend_state().unwrap()).unwrap(),
        );
        let mut dispatch = |(cmd, args): Command| {
            backend::dispatch(&backend, &mut None, cmd, args).unwrap();
            let mut dirty = Dirty::default();
            for message in rx.try_iter() {
                dirty.apply(&mut state, serde_json::from_str(&message).unwrap());
            }
            (Selection::read(&state).unwrap(), dirty)
        };
        dispatch((
            "create_project",
            json!({"name":"Inspector","mode":"TwoD","location":root.join("projects")}),
        ));
        let (mut actor, _) = dispatch(("add_actor", json!({"name":"Ball","shape":"Circle"})));
        let original = actor.place;
        for (field, raw) in [
            (Position(0), "-1.25"),
            (Position(1), "8"),
            (Rotation(2), "30"),
            (Size, "2"),
            (Stretch(0), "1.5"),
            (Stretch(1), "-1"),
        ] {
            let (actual, dirty) = dispatch(field.commit(&mut actor, raw).unwrap());
            assert!(dirty.actors && !dirty.canvas);
            assert_eq!(actual, actor);
        }
        assert_eq!(dispatch(("undo", json!({}))).0.place, original);
        assert_eq!(dispatch(("redo", json!({}))).0, actor);
        let original_render = actor.render.as_ref().unwrap().layer;
        assert!(Layer.commit(&mut actor, "2147483648").is_none());
        assert_eq!(dispatch(Layer.commit(&mut actor, "-4.5").unwrap()).0, actor);
        assert_eq!(Layer.text(&actor), "-4");
        assert_eq!(dispatch(actor.set_visible(false).unwrap()).0, actor);
        let (restored, _) = dispatch(("undo", json!({})));
        assert_eq!(restored.place, actor.place);
        assert_eq!(
            restored.render,
            Some(RenderSettings {
                visible: true,
                layer: original_render
            })
        );
        assert_eq!(dispatch(("redo", json!({}))).0, actor);
        let (without, _) = dispatch((
            "remove_actor_component",
            json!({"actorId":actor.id,"name":"Render"}),
        ));
        assert!(without.render.is_none());
        let (added, _) = dispatch(without.add_render());
        assert_eq!(
            added.render,
            Some(RenderSettings {
                visible: true,
                layer: 0
            })
        );
        assert_eq!(dispatch(("undo", json!({}))).0, without);

        // Repeated colliders are independent, including after removing and undoing one.
        let (body, _) = dispatch(physics::add(&actor.id, false, false));
        let spec = body
            .physics
            .iter()
            .find(|p| matches!(p, Part::Rigidbody(_)))
            .unwrap();
        let form = spec.form(false);
        let mut changed = form.value.clone();
        changed["/constraints/freeze_rotation/2"] = true.into();
        let (frozen, _) = dispatch(spec.command(&actor.id, &form.value, &changed).unwrap());
        let Part::Rigidbody(spec) = &frozen.physics[0] else {
            panic!()
        };
        assert_eq!(
            spec["constraints"]["freeze_rotation"],
            json!([false, false, true])
        );
        let (one, _) = dispatch(physics::add(&actor.id, false, true));
        let (two, _) = dispatch(physics::add(&actor.id, false, true));
        let last = two.physics.last().unwrap();
        let form = last.form(false);
        let mut changed = form.value.clone();
        changed["shape"] = "Circle".into();
        let (round, _) = dispatch(last.command(&actor.id, &form.value, &changed).unwrap());
        assert_eq!(round.physics[1], one.physics[1]);
        let Part::Collider(c) = &round.physics[2] else {
            panic!()
        };
        assert_eq!(c["geometry"]["shape"]["kind"], "Circle");
        assert_eq!(dispatch(round.physics[2].remove(&actor.id)).0, one);
        assert_eq!(dispatch(("undo", json!({}))).0, round);
        assert_eq!(dispatch(("redo", json!({}))).0, one);

        // The second constraint survives edits to the first and vice versa.
        let add = physics::LinkKind::Constraint.add(&actor.id, false);
        let (first, _) = dispatch(add.clone());
        let (both, _) = dispatch(add);
        let hinge = both.physics.last().unwrap();
        let before = hinge.form(false).value;
        let mut after = before.clone();
        after["name"] = "Lift".into();
        let (named, dirty) = dispatch(hinge.command(&actor.id, &before, &after).unwrap());
        assert!(dirty.actors);
        assert_eq!(
            named.physics.last().unwrap().form(false).value["name"],
            "Lift"
        );
        assert_eq!(dispatch(hinge.remove(&actor.id)).0, first);
        assert_eq!(dispatch(("undo", json!({}))).0, named);
        assert_eq!(dispatch(("redo", json!({}))).0, first);

        for kind in [physics::LinkKind::Joint, physics::LinkKind::Brain] {
            let (added, _) = dispatch(kind.add(&actor.id, false));
            let part = added.physics.last().unwrap();
            let before = part.form(false).value;
            let mut after = before.clone();
            let (path, value) = if kind == physics::LinkKind::Joint {
                ("kind", json!("Rope"))
            } else {
                ("speed", json!(9))
            };
            after[path] = value;
            let (updated, _) = dispatch(part.command(&actor.id, &before, &after).unwrap());
            assert_ne!(updated, added);
            assert_eq!(dispatch(part.remove(&actor.id)).0, first);
        }

        dispatch((
            "create_project",
            json!({"name":"Stage","mode":"ThreeD","location":root.join("projects")}),
        ));
        let (mut cube, _) = dispatch(("add_actor", json!({"name":"Box","shape":"Cuboid"})));
        let initial = cube.place;
        for (field, raw) in [
            (Position(2), "11"),
            (Rotation(0), "90"),
            (Rotation(1), "-15"),
            (Stretch(2), "2"),
        ] {
            assert_eq!(dispatch(field.commit(&mut cube, raw).unwrap()).0, cube);
        }
        assert_eq!(dispatch(("undo", json!({}))).0.place, initial);
        assert_eq!(dispatch(("redo", json!({}))).0, cube);
        let (solid, _) = dispatch(physics::add(&cube.id, true, true));
        let form = solid.physics[0].form(true);
        let mut changed = form.value.clone();
        changed["/geometry/shape/size/2"] = json!(4.);
        let (thick, _) = dispatch(
            solid.physics[0]
                .command(&cube.id, &form.value, &changed)
                .unwrap(),
        );
        let Part::Collider(c) = &thick.physics[0] else {
            panic!()
        };
        assert_eq!(c["geometry"]["shape"]["size"], json!([1., 1., 4.]));
        assert_eq!(dispatch(("undo", json!({}))).0, solid);
        backend.shutdown();
    }
}
