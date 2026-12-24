//! A screen at play, for a player that has no interface of its own: the
//! interface blocks' effects, bindings, the pointer and the D-pad, laid out
//! and drawn on demand. Loom's browser player keeps one beside its VM; the
//! host only feeds it effects and input and paints the draw list it gives.

use crate::edit::TextEdit;
use crate::input::{Boxes, Button, Fired, Pointer};
use crate::layout::{Frame, Interface, Viewport};
use crate::{Bindings, Bound, DrawList, Motion, Screen};
use blockloom_core::sense::UiSense;
use blockloom_core::ui::{UiDo, UiEventKind, UiProp, UiSource};
use blockloom_core::ui_layers::Composed;
use blockloom_core::value::Evaluated;
use blockloom_core::vm::{Effect, Event};

mod fingers;
pub use fingers::Around;
use fingers::Hands;

/// Something the host has to do for the interface, in the order it came.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// An event for the VM: a click, a change, a pointer event or a
    /// widget's broadcast.
    Fire(Event),
    /// A widget's action or a two-way binding wrote a variable.
    Write {
        actor: String,
        name: String,
        value: Evaluated,
    },
    /// A two-way binding wrote a component field.
    Component {
        actor: String,
        component: String,
        field: String,
        value: Evaluated,
    },
    /// Something the log should show: a block that named nothing.
    Error(String),
}

/// What the last layout left: hit boxes and the paint.
struct Laid {
    boxes: Boxes,
    draws: DrawList,
}

pub struct Player {
    pub screen: Screen,
    /// Each screen layer and its root widgets, for `open screen`.
    screens: Vec<(String, Vec<String>)>,
    pointer: Pointer,
    held: bool,
    bound: Bindings<(String, UiProp)>,
    /// The bindings index has to be built again from the widgets.
    rebind: bool,
    viewport: Viewport,
    insets: [f32; 4],
    laid: Option<Laid>,
    /// Something changed the screen since the last layout.
    stale: bool,
    motion: Motion,
    /// The last press landed on the interface, so the world doesn't get it.
    pub took_press: bool,
    /// The person uses touch, so touch-only widgets show.
    touch: bool,
    hands: Hands,
    acts: Vec<Act>,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            screen: Screen::default(),
            screens: Vec::new(),
            pointer: Pointer::default(),
            held: false,
            bound: Bindings::default(),
            rebind: true,
            viewport: Viewport {
                physical: [960, 720],
                scale_factor: 1.,
            },
            insets: [0.; 4],
            laid: None,
            stale: true,
            motion: Motion::default(),
            took_press: false,
            touch: false,
            hands: Hands::default(),
            acts: Vec::new(),
        }
    }
}

impl Player {
    /// Starts over on a scene's composed interface, closed layers hidden.
    pub fn load(&mut self, composed: Composed) {
        let viewport = self.viewport;
        let insets = self.insets;
        let text_scale = self.screen.text_scale();
        let touch = self.touch;
        let held = self.held;
        let mut hands = std::mem::take(&mut self.hands);
        hands.pointer = None;
        *self = Self::default();
        self.touch = touch;
        // Still down, and not a fresh press on the new screen.
        self.held = held;
        self.hands = hands;
        self.viewport = viewport;
        self.insets = insets;
        self.screen.set_text_scale(text_scale);
        self.screen.load(&composed.document);
        self.screen.show_touch_only(touch);
        for id in &composed.closed {
            self.screen
                .set(id, UiProp::Visible, &Evaluated::Bool(false));
        }
        self.screens = composed.screens;
        self.acts
            .extend(composed.errors.into_iter().map(Act::Error));
    }

    /// The window in physical pixels and the device's cutout insets.
    pub fn set_viewport(&mut self, viewport: Viewport, insets: [f32; 4]) {
        let viewport = Viewport {
            physical: viewport.physical.map(|n| n.max(1)),
            scale_factor: if viewport.scale_factor.is_finite() {
                viewport.scale_factor.max(0.01)
            } else {
                1.
            },
        };
        if viewport != self.viewport || insets != self.insets {
            self.viewport = viewport;
            self.insets = insets;
            self.stale = true;
        }
    }

    /// The person's text size, 1 (100%) to 2 (200%).
    pub fn set_text_scale(&mut self, scale: f32) {
        self.stale |= self.screen.set_text_scale(scale);
    }

    /// Whether the person plays by touch, which shows touch-only widgets.
    pub fn set_touch(&mut self, in_use: bool) {
        self.touch = in_use;
        self.stale |= self.screen.show_touch_only(in_use);
    }

    /// What the host has to do since it last asked.
    pub fn take_acts(&mut self) -> Vec<Act> {
        std::mem::take(&mut self.acts)
    }

    /// Takes the interface blocks' effects; any other is left for the
    /// caller. `pause game` is the host's, since it owns the world.
    pub fn apply(&mut self, effect: &Effect) -> bool {
        match effect {
            Effect::ShowElement { element } => {
                if element.id.is_empty() {
                    self.acts.push(Act::Error(
                        "a show block needs an id to name its element by".into(),
                    ));
                } else {
                    let id = element.id.clone();
                    self.screen.show(element.clone());
                    self.rebind = true;
                    self.put_back(&id);
                }
            }
            Effect::HideElement { id, all } => {
                self.screen.hide(id, *all);
                self.put_back(id);
            }
            Effect::DeleteElement { id } => {
                self.screen.delete(id);
                self.rebind = true;
            }
            Effect::SetScreenOpen { screen, open } => {
                if !self.open_screen(screen, *open) {
                    self.acts.push(Act::Error(format!(
                        "this scene draws no screen called \"{screen}\""
                    )));
                }
            }
            Effect::SetUiProp { id, prop, value } => {
                if self.screen.set(id, *prop, value) {
                    if *prop == UiProp::Bind {
                        self.rebind = true;
                    }
                    self.put_back(id);
                } else if *prop == UiProp::Style && matches!(value, Evaluated::Text(_)) {
                    // A script may style an element before showing it.
                    self.screen.defer_style(id, &value.as_text());
                } else {
                    self.acts.push(Act::Error(format!(
                        "there's no interface element called \"{id}\""
                    )));
                }
            }
            Effect::SetFocus { id } => {
                self.screen
                    .focus_on(if id.is_empty() { None } else { Some(id) })
            }
            Effect::SetUiTheme { theme } => self.screen.set_theme(*theme),
            _ => return false,
        }
        self.stale = true;
        true
    }

    /// Shows or hides every root of a screen layer, by its path or name.
    pub fn open_screen(&mut self, name: &str, open: bool) -> bool {
        let Some((_, roots)) = self.screens.iter().find(|(path, _)| {
            path == name || blockloom_core::ui_layers::screen_name(path).eq_ignore_ascii_case(name)
        }) else {
            return false;
        };
        for id in roots.clone() {
            self.screen
                .set(&id, UiProp::Visible, &Evaluated::Bool(open));
            self.put_back(&id);
        }
        self.stale = true;
        true
    }

    /// Each layer and whether any of its roots shows, for `is screen open?`.
    pub fn screen_states(&self) -> Vec<(String, bool)> {
        self.screens
            .iter()
            .map(|(path, roots)| {
                let open = roots
                    .iter()
                    .any(|id| self.screen.get(id).is_some_and(|n| n.visible));
                (path.clone(), open)
            })
            .collect()
    }

    /// What `value of`, `text of` and `is shown` read, by widget.
    pub fn senses(&self) -> std::collections::HashMap<String, UiSense> {
        self.screen
            .ids()
            .iter()
            .filter(|id| {
                !id.contains("::row:")
                    && !id.ends_with("::extent")
                    && id.as_str() != crate::input::TOOLTIP
            })
            .filter_map(|id| {
                let node = self.screen.get(id)?;
                Some((
                    id.clone(),
                    UiSense {
                        value: node.value.clone(),
                        text: node.text(),
                        shown: self.screen.shown(node),
                    },
                ))
            })
            .collect()
    }

    /// A script wrote over a bound property: mark its sources so the next
    /// flush puts the bound value back, as on desktop.
    fn put_back(&mut self, id: &str) {
        if let Some(node) = self.screen.get(id) {
            for binding in &node.bindings {
                self.bound.mark(&binding.source);
            }
        }
    }

    /// One frame of the primary pointer, in logical pixels of the window,
    /// or none when it is off it. A press on a widget clicks it, as the
    /// desktop player's clicks do.
    pub fn pointer(&mut self, point: Option<[f32; 2]>, down: bool) {
        let button = Button {
            down,
            pressed: down && !self.held,
            released: !down && self.held,
        };
        self.held = down;
        let Some(laid) = &self.laid else {
            return;
        };
        let mut fired = self
            .screen
            .pointer(&mut self.pointer, point, button, &laid.boxes);
        if button.pressed {
            let clicked = point.and_then(|p| self.screen.click(p, &laid.boxes));
            self.took_press = clicked.is_some() || self.screen.swallows_world_clicks();
            fired.extend(clicked.unwrap_or_default());
        }
        if !fired.is_empty() || button.pressed || button.released {
            self.stale = true;
        }
        self.fired(fired);
    }

    /// One step of the D-pad or arrow keys (`[0, 1]` is down).
    pub fn navigate(&mut self, direction: [f32; 2]) {
        let Some(laid) = &self.laid else {
            return;
        };
        let fired = self.screen.navigate(direction, &laid.boxes);
        self.stale |= !fired.is_empty();
        self.fired(fired);
    }

    /// Enter, Space or the gamepad's confirm on the D-pad's widget.
    pub fn confirm(&mut self) {
        let fired = self.screen.confirm();
        self.stale |= !fired.is_empty();
        self.fired(fired);
    }

    /// A wheel over the window at a logical point, `dy` logical pixels down.
    pub fn wheel(&mut self, point: [f32; 2], dy: f32) {
        let Some(laid) = &self.laid else {
            return;
        };
        let fired = self.screen.wheel(point, dy, &laid.boxes);
        self.stale |= !fired.is_empty();
        self.fired(fired);
    }

    /// Keys and an input method's text for the input that holds the
    /// keyboard.
    pub fn edit(&mut self, edits: &[TextEdit]) {
        if self.screen.focus().is_none() || edits.is_empty() {
            return;
        }
        let fired = self.screen.edit(edits);
        self.stale = true;
        self.fired(fired);
    }

    /// The focused input's box in logical window pixels, while one holds
    /// the keyboard, so a page can put its text field there for an input
    /// method and keep the game's keys off it.
    pub fn typing(&self) -> Option<[f32; 4]> {
        let id = self.screen.focus()?;
        self.laid.as_ref()?.boxes.rect(id)
    }

    /// What a screen reader asked of the mirror.
    pub fn act(&mut self, request: &accesskit::ActionRequest) {
        let fired = self.screen.act(request);
        self.stale = true;
        self.fired(fired);
    }

    /// Turns what the screen fired into events and runs each widget's
    /// authored actions for a click or a change.
    fn fired(&mut self, fired: Vec<Fired>) {
        for f in fired {
            let (id, kind, changed) = match f {
                Fired::Clicked(id) => {
                    self.acts
                        .push(Act::Fire(Event::UiClicked { id: id.clone() }));
                    (id, UiEventKind::Click, None)
                }
                Fired::Changed { id, value } => {
                    self.acts.push(Act::Fire(Event::UiChanged {
                        id: id.clone(),
                        value: value.clone(),
                    }));
                    (id, UiEventKind::Change, Some(value))
                }
                Fired::Event { id, event } => {
                    self.acts.push(Act::Fire(Event::UiEvent {
                        id,
                        event: event.into(),
                    }));
                    continue;
                }
            };
            self.run_actions(&id, kind, changed.as_ref());
        }
    }

    fn run_actions(&mut self, id: &str, kind: UiEventKind, changed: Option<&Evaluated>) {
        let Some(widget) = self
            .screen
            .document()
            .widgets
            .iter()
            .find(|w| w.element.id == id)
        else {
            return;
        };
        let runs: Vec<UiDo> = widget
            .actions
            .iter()
            .filter(|a| a.on == kind)
            .map(|a| a.run.clone())
            .collect();
        for run in runs {
            match run {
                UiDo::Broadcast { message } => self
                    .acts
                    .push(Act::Fire(Event::Message(message.trim().to_string()))),
                UiDo::PlayAnimation { name } => self.screen.play_animation(&name),
                UiDo::StopAnimation { name } => self.screen.stop_animation(&name),
                UiDo::SetVariable { actor, name, value } => {
                    let value = match (value.trim(), changed) {
                        ("$value", Some(v)) => v.clone(),
                        (text, _) => match text.parse::<f64>() {
                            Ok(n) => Evaluated::Number(n),
                            Err(_) => Evaluated::Text(value.clone()),
                        },
                    };
                    self.acts.push(Act::Write { actor, name, value });
                }
            }
        }
    }

    /// Hands a person's changes to two-way bindings back as writes, marks
    /// what the host says was written, and shows the bound values again.
    /// `touched` names the variables written since the last frame, or none
    /// for a change too broad to name; `actors` are those whose components
    /// changed. `read` gives a source's current value.
    pub fn bind(
        &mut self,
        touched: Option<Vec<String>>,
        actors: &[String],
        mut read: impl FnMut(&UiSource) -> Option<Evaluated>,
    ) {
        let pending = std::mem::take(&mut self.screen.binding_writes);
        for (binding, value) in &pending {
            self.acts.push(match &binding.source {
                UiSource::Variable { actor, name } => Act::Write {
                    actor: actor.clone(),
                    name: name.clone(),
                    value: value.clone(),
                },
                UiSource::Component {
                    actor,
                    component,
                    field,
                } => Act::Component {
                    actor: actor.clone(),
                    component: component.clone(),
                    field: field.clone(),
                    value: value.clone(),
                },
            });
        }
        if std::mem::take(&mut self.rebind) {
            self.bound.clear();
            for id in self.screen.ids() {
                let Some(node) = self.screen.get(id) else {
                    continue;
                };
                for binding in &node.bindings {
                    self.bound.bind(
                        binding.source.clone(),
                        Bound {
                            widget: (id.clone(), binding.property),
                            converter: binding.converter.clone(),
                        },
                    );
                }
            }
        }
        match touched {
            None => self.bound.mark_all(),
            Some(names) => names.iter().for_each(|n| self.bound.mark_variable(n)),
        }
        for actor in actors {
            self.bound.mark_actor(actor);
        }
        for (binding, _) in &pending {
            self.bound.mark(&binding.source);
        }
        let mut writes = Vec::new();
        let screen = &self.screen;
        self.bound.flush(
            |source| {
                pending
                    .iter()
                    .rev()
                    .find(|(b, _)| &b.source == source)
                    .map(|(_, v)| v.clone())
                    .or_else(|| read(source))
            },
            |(id, property), value| {
                let Some(n) = screen.get(id) else {
                    return;
                };
                let same = match property {
                    UiProp::Text => n.text() == value.as_text(),
                    UiProp::Visible => n.visible == value.as_bool(),
                    UiProp::Value | UiProp::SelectedIndex => n.value == value,
                    _ => false,
                };
                if !same {
                    writes.push((id.clone(), *property, value));
                }
            },
        );
        self.stale |= !writes.is_empty();
        for (id, prop, value) in writes {
            self.screen.set(&id, prop, &value);
        }
    }

    /// Steps the screen's animations and transitions `dt` seconds on the
    /// wall clock, so a paused world still animates its menus, and answers
    /// the frame's paint when it differs from the last one asked for.
    pub fn frame(&mut self, dt: f32) -> Option<&DrawList> {
        let animating = self.screen.animating();
        if animating {
            self.screen.step_animations(dt);
        }
        let moving = self.motion.running();
        if !(self.stale || animating || moving) && self.laid.is_some() {
            return None;
        }
        self.stale = false;
        let mut interface: Interface = self.screen.lay_out(self.viewport, self.insets);
        let frame: Frame = self.screen.frame(self.insets);
        let mut draws = self.screen.draw(&mut interface);
        self.motion.apply(&self.screen, &mut draws, dt);
        let boxes = Boxes::new(&mut interface, frame, self.viewport);
        self.laid = Some(Laid { boxes, draws });
        self.laid.as_ref().map(|l| &l.draws)
    }

    /// The last layout's paint.
    pub fn draws(&self) -> Option<&DrawList> {
        self.laid.as_ref().map(|l| &l.draws)
    }

    /// The accessibility tree for the last layout, for a DOM mirror.
    pub fn access(&self) -> Option<accesskit::TreeUpdate> {
        let laid = self.laid.as_ref()?;
        Some(self.screen.access(&laid.boxes, self.viewport.scale_factor))
    }

    pub fn is_empty(&self) -> bool {
        self.screen.ids().is_empty()
    }
}

/// A color as CSS takes it.
fn css([r, g, b, a]: crate::paint::Rgba) -> String {
    let byte = |n: f32| (n.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "rgba({},{},{},{})",
        byte(r),
        byte(g),
        byte(b),
        (a.clamp(0., 1.) * 1000.).round() / 1000.
    )
}

/// A draw list as a page's canvas paints it, in physical pixels. Each item
/// is an array led by its kind; every box is its size and the centre-based
/// transform the core placed it with, which a 2D canvas takes as
/// `setTransform(a, b, c, d, e, f)` before drawing round the origin:
///
/// - `["r", t, size, fill, radius, border, border_color, shadow]`, shadow
///   `[color, dx, dy, blur]` or null
/// - `["i", t, size, path, tint, fit]`, fit null to stretch, or as
///   `UiImageFit` is written
/// - `["t", t, size, [[text, look, x, baseline, size], ...], [[color, bold, italic], ...]]`
/// - `["c", [x, y, width, height], clip_x, clip_y]` until the matching `["u"]`
pub fn paint_json(list: &DrawList) -> serde_json::Value {
    use crate::frame::Draw;
    use serde_json::json;
    let items: Vec<serde_json::Value> = list
        .items
        .iter()
        .map(|item| match item {
            Draw::Rect {
                at,
                color,
                radius,
                border,
                border_color,
                shadow,
                ..
            } => json!([
                "r",
                at.transform,
                at.size,
                css(*color),
                radius,
                border,
                css(*border_color),
                shadow
                    .as_ref()
                    .map(|s| json!([css(s.color), s.offset[0], s.offset[1], s.blur])),
            ]),
            Draw::Image {
                at,
                path,
                tint,
                fit,
                ..
            } => {
                json!(["i", at.transform, at.size, path, css(*tint), fit])
            }
            Draw::Text {
                at,
                segments,
                looks,
                ..
            } => json!([
                "t",
                at.transform,
                at.size,
                segments
                    .iter()
                    .filter(|s| !s.text.trim().is_empty())
                    .map(|s| json!([s.text, s.run, s.x, s.baseline, s.size]))
                    .collect::<Vec<_>>(),
                looks
                    .iter()
                    .map(|l| json!([css(l.color), l.bold, l.italic]))
                    .collect::<Vec<_>>(),
            ]),
            Draw::Clip { rect, x, y } => json!(["c", rect, x, y]),
            Draw::Unclip => json!(["u"]),
        })
        .collect();
    json!({ "scale": list.scale_factor, "items": items })
}

/// Properties of an accessibility node that name other nodes.
const RELATIONS: [&str; 12] = [
    "children",
    "controls",
    "details",
    "describedBy",
    "flowTo",
    "labelledBy",
    "owns",
    "radioGroup",
    "activeDescendant",
    "errorMessage",
    "memberOf",
    "popupFor",
];

/// An accessibility update as JSON for a page. Node ids are 64-bit hashes,
/// past what a JavaScript number keeps exactly, so each id is a string.
pub fn access_json(update: &accesskit::TreeUpdate) -> serde_json::Value {
    use serde_json::Value;
    fn text(id: &mut Value) {
        if let Some(n) = id.as_u64() {
            *id = Value::String(n.to_string());
        }
    }
    let mut out = serde_json::to_value(update).unwrap_or_default();
    if let Some(nodes) = out["nodes"].as_array_mut() {
        for pair in nodes {
            text(&mut pair[0]);
            let Some(properties) = pair[1]["properties"].as_object_mut() else {
                continue;
            };
            for key in RELATIONS {
                match properties.get_mut(key) {
                    Some(Value::Array(ids)) => ids.iter_mut().for_each(text),
                    Some(id) => text(id),
                    None => {}
                }
            }
        }
    }
    text(&mut out["focus"]);
    text(&mut out["tree"]["root"]);
    out
}

/// A page's action request, its target node id as a string the way
/// [`access_json`] gave it. Answers nothing for anything malformed.
pub fn action_json(text: &str) -> Option<accesskit::ActionRequest> {
    let mut value: serde_json::Value = serde_json::from_str(text).ok()?;
    let node: u64 = value.get("targetNode")?.as_str()?.parse().ok()?;
    value["targetNode"] = node.into();
    if value.get("targetTree").is_none() {
        value["targetTree"] = serde_json::to_value(accesskit::TreeId::ROOT).ok()?;
    }
    serde_json::from_value(value).ok()
}

/// A page's keys and input-method text for the focused input: an array of
/// `["insert", text]`, `["backspace"]`, `["delete"]`, `["step", delta,
/// shift]`, `["home", shift]`, `["end", shift]`, `["selectAll"]`,
/// `["release"]`, `["preedit", text]` or `["commit", text]`. Answers
/// nothing for anything malformed or too long.
pub fn edit_json(text: &str) -> Option<Vec<TextEdit>> {
    const MOST: usize = 256;
    const LONGEST: usize = 4096;
    if text.len() > MOST * LONGEST {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let edits = value.as_array()?;
    if edits.len() > MOST {
        return None;
    }
    let words = |edit: &[serde_json::Value]| {
        edit.get(1)?
            .as_str()
            .filter(|t| t.chars().count() <= LONGEST)
            .map(str::to_string)
    };
    let shift = |edit: &[serde_json::Value], at: usize| match edit.get(at) {
        None => Some(false),
        Some(v) => v.as_bool(),
    };
    edits
        .iter()
        .map(|edit| {
            let edit = edit.as_array()?;
            Some(match edit.first()?.as_str()? {
                "insert" => TextEdit::Insert(words(edit)?),
                "backspace" => TextEdit::Backspace,
                "delete" => TextEdit::Delete,
                "step" => TextEdit::Step {
                    delta: edit
                        .get(1)?
                        .as_i64()?
                        .clamp(-(LONGEST as i64), LONGEST as i64)
                        as isize,
                    extend: shift(edit, 2)?,
                },
                "home" => TextEdit::Home {
                    extend: shift(edit, 1)?,
                },
                "end" => TextEdit::End {
                    extend: shift(edit, 1)?,
                },
                "selectAll" => TextEdit::SelectAll,
                "release" => TextEdit::Release,
                "preedit" => TextEdit::Preedit(words(edit)?),
                "commit" => TextEdit::Commit(words(edit)?),
                _ => return None,
            })
        })
        .collect()
}
