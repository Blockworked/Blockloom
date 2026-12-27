//! The screen-space interface a game builds out of blocks.
//!
//! [`UiManager`] is the id map: one entry per element the blocks have made,
//! holding the Bevy entity that draws it, what kind it is, whose child it is
//! and what it currently reports. `show` makes one or updates it in place,
//! `set` writes a property, `hide` takes it off the screen without forgetting
//! it, and `delete` forgets it. Every one of those is idempotent, so a HUD
//! strand can run the same blocks every frame.
//!
//! The pure half - the id map, the hit test, the anchor maths - is Bevy-free
//! except for the entity handle, so the rules can be unit-tested without a
//! window. The spawning and the property writes are the systems below.

use bevy::prelude::*;
use blockloom_core::sense::UiSense;
use blockloom_core::ui::{
    TextCaret, UiAccess, UiAllow, UiAnchor, UiBinding, UiDocument, UiElement, UiFx, UiKind,
    UiLayout, UiPaint, UiProp, UiSource, UiStyles, UiTheme, UiTouch, UiTouchControl, UiWidget,
};
use blockloom_core::ui_space::UiSpace;
use blockloom_core::value::Evaluated;
use std::collections::HashMap;

/// How a fresh element looks before a `set` block says otherwise. Dark and
/// translucent, so the naive pause menu looks intentional.
const TEXT_SIZE: f32 = 16.0;
const PANEL_GAP: f32 = 8.0;
const PANEL_PADDING: f32 = 12.0;
const WIDGET_PADDING: f32 = 8.0;
const CORNER_RADIUS: f32 = 8.0;
/// How tall a slider's track and a toggle's box are, in pixels.
const TRACK_HEIGHT: f32 = 10.0;
const KNOB: f32 = 18.0;

/// Marks the one node every element hangs off, so the tree can be found and
/// cleared without touching the status corner or the speech bubbles.
#[derive(Component)]
pub struct UiRoot;

/// The text node inside an element, which is what a `text` property writes.
#[derive(Component, Debug, Clone)]
pub struct UiElementText(pub String);

/// A slider's filled part, which follows its value.
#[derive(Component, Debug, Clone)]
pub struct UiSliderFill(pub String);

/// A toggle's lamp, which follows its on/off.
#[derive(Component, Debug, Clone)]
pub struct UiToggleLamp(pub String);

/// The display cutout insets around the window - notch, punch hole,
/// gesture bar - in logical pixels as `[left, top, right, bottom]`. Zero
/// everywhere but Android, where the player module refreshes it from the
/// activity's content rect; `ui_systems::canvas` lays it over the authored
/// `safe_area`, so HUD widgets clear the cutout without the project
/// padding for every phone.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct DeviceInsets(pub [f32; 4]);

/// What a `set` block has written over an element's defaults. Each is
/// `None` until somebody says otherwise, so the active theme shows through.
#[derive(Debug, Clone, Default)]
pub struct UiStyle {
    pub text: Option<String>,
    pub text_color: Option<String>,
    pub text_size: Option<f32>,
    pub background: Option<String>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub corner_radius: Option<f32>,
    pub padding: Option<f32>,
    /// A slider's granularity, and a text input's two rules. They live here
    /// rather than on the element because no `show` row spells them: a HUD
    /// strand re-showing its slider every frame would wipe them otherwise.
    pub step: Option<f32>,
    pub allow: Option<UiAllow>,
    pub max_length: Option<usize>,
}

/// One element as the manager tracks it.
#[derive(Debug, Clone)]
pub struct UiNode {
    pub entity: Entity,
    pub kind: UiKind,
    /// The id of the element this one flows inside, or empty for the window.
    pub parent: String,
    pub modal: bool,
    pub visible: bool,
    pub projected: bool,
    pub tab_active: bool,
    /// A slider's ends, for turning a drag into a number.
    pub range: [f32; 2],
    /// What `value of (id)` answers with.
    pub value: Evaluated,
    /// The spec the last `show` asked for, so re-showing the same thing can
    /// leave the entity alone.
    pub spec: UiElement,
    pub style: UiStyle,
    /// Something about this element changed since the drawing system last
    /// looked. Properties live here rather than on the effect because an
    /// effect is gone by the end of the fixed step that produced it.
    pub dirty: bool,
    pub layout: Option<UiLayout>,
    pub styles: UiStyles,
    pub bindings: Vec<UiBinding>,
    pub items: Vec<String>,
    pub scroll: f32,
    pub scroll_dirty: bool,
    pub enabled: bool,
    pub theme: Option<UiTheme>,
    pub tooltip: String,
    pub world_actor: String,
    pub scroll_target: String,
    pub tab_index: Option<usize>,
    pub hovered: bool,
    pub pressed: bool,
    pub transition: f32,
    pub collection_range: Option<(usize, usize)>,
    pub collection_dirty: bool,
    pub expanded: bool,
    /// Where typing lands while this input holds the keyboard.
    pub caret: TextCaret,
    /// An IME composition not yet committed, drawn at the caret.
    pub preedit: String,
    /// The responsive variant of its widget in force, by index.
    pub variant: Option<usize>,
    /// Opacity, offset and rotation as authored, then as animations and
    /// blocks have moved them. Visual only.
    pub fx: UiFx,
    /// The rotation still has to reach the entity's transform.
    pub fx_dirty: bool,
    /// The spoken name and role its author gave it for screen readers.
    pub access: UiAccess,
    /// What fingers on it drive.
    pub touch: UiTouch,
    /// False while a touch-only widget waits for the player to use touch.
    pub touch_ready: bool,
    /// How far a stick pushes its knob from where it was laid out.
    pub push: [f32; 2],
}

impl UiNode {
    /// Whether nothing of its own keeps it off the screen.
    pub fn on(&self) -> bool {
        self.visible && self.projected && self.tab_active && self.touch_ready
    }

    /// Whether fingers on it hold an action.
    pub fn is_touch_control(&self) -> bool {
        self.touch.control != UiTouchControl::None
    }

    /// The offset it is drawn at: its own effect and a stick's push.
    pub fn shift(&self) -> [f32; 2] {
        [0, 1].map(|axis| self.fx.offset[axis] + self.push[axis])
    }

    /// The picture an Image widget shows with this look.
    pub fn picture<'a>(&'a self, paint: &'a UiPaint) -> &'a str {
        paint.image.as_deref().unwrap_or(&self.spec.content).trim()
    }

    /// What a slider's number is rounded to. Zero - which is what an element
    /// nobody wrote a `step` to has - slides continuously.
    pub fn step(&self) -> f32 {
        self.style.step.unwrap_or(0.0)
    }

    /// Which characters this input takes. Everything, until somebody says
    /// otherwise.
    pub fn allow(&self) -> UiAllow {
        self.style.allow.unwrap_or_default()
    }

    /// How many characters it holds; zero for no ceiling.
    pub fn max_length(&self) -> usize {
        self.style.max_length.unwrap_or(0)
    }
}

/// Every element the blocks have made, in the order they were made - which
/// is the order they are laid out in and the reverse of the order a click is
/// tested in.
#[derive(Resource, Default)]
pub struct UiManager {
    palette: Palette,
    /// The scene's screens: file path and root widgets.
    screens: Vec<(String, Vec<String>)>,
    /// Where each of those is drawn, in the same order.
    spaces: Vec<UiSpace>,
    /// The node each screen on a panel hangs its widgets off.
    homes: HashMap<String, Entity>,
    order: Vec<String>,
    nodes: HashMap<String, UiNode>,
    /// The text input holding the keyboard, if any. While one does, game
    /// strands see no keys.
    focus: Option<String>,
    /// Elements whose entity still has to be built, in the order asked for.
    pending: Vec<String>,
    /// Styles set on an element before it was shown, applied when it is made.
    deferred_styles: HashMap<String, String>,
    /// Elements whose entity has to go.
    dropped: Vec<Entity>,
    theme: UiTheme,
    pub navigation: Option<String>,
    /// Document animations running, with how long each has played.
    playing: Vec<(String, f32)>,
    pub binding_writes: Vec<(UiBinding, Evaluated)>,
    /// Bumped whenever which widgets are bound to what may have changed, so
    /// the binding system rebuilds its index only then.
    pub bindings_revision: u64,
    /// Sources whose bound widgets were written by something else (a script,
    /// a hide, a person's input): the binding puts its value back, as it did
    /// when every binding was read every tick.
    pub rebind: Vec<UiSource>,
    /// Too many of those to list: put every bound value back.
    pub rebind_all: bool,
    pub document: UiDocument,
    pub canvas_scale: f32,
    pub canvas_origin: Vec2,
    /// How much bigger the person wants text, 1 to 2. Zero means 1.
    text_scale: f32,
}

impl UiManager {
    /// How much bigger the person wants text.
    pub fn text_scale(&self) -> f32 {
        if self.text_scale > 0. {
            self.text_scale
        } else {
            1.
        }
    }
    /// Sets how much bigger text is drawn, clamped to 1 to 2, and redraws
    /// every element when it changed.
    pub fn set_text_scale(&mut self, scale: f32) {
        let scale = if scale.is_finite() {
            scale.clamp(1., 2.)
        } else {
            1.
        };
        if scale == self.text_scale() {
            return;
        }
        self.text_scale = scale;
        for node in self.nodes.values_mut() {
            node.dirty = true;
        }
    }
    pub fn ids(&self) -> &[String] {
        &self.order
    }
    /// Asks the binding system to put `id`'s bound values back.
    fn rebind_node(&mut self, id: &str) {
        if self.rebind_all {
            return;
        }
        if let Some(node) = self.nodes.get(id) {
            self.rebind
                .extend(node.bindings.iter().map(|b| b.source.clone()));
        }
        // The binding system doesn't run while the designer is open, so a
        // long list folds into one "everything" rather than growing.
        if self.rebind.len() > 1024 {
            self.rebind.clear();
            self.rebind_all = true;
        }
    }
    pub fn get_mut(&mut self, id: &str) -> Option<&mut UiNode> {
        self.nodes.get_mut(id)
    }
    pub fn load(&mut self, document: &UiDocument) {
        self.clear();
        self.document = document.clone();
        self.palette = Palette::new(document.theme, document.tokens.clone());
        self.set_theme(document.theme);
        for widget in &document.widgets {
            self.show_widget(widget.clone());
        }
    }
    /// Puts each authored widget's responsive variant for a viewport this
    /// size in force, redrawing only those whose variant changed. Visibility
    /// is written only by a variant that sets it, and given back when one
    /// that did stops applying.
    pub fn apply_variants(&mut self, width: f32, height: f32) {
        for widget in &self.document.widgets {
            if widget.variants.is_empty() {
                continue;
            }
            let Some(node) = self.nodes.get_mut(&widget.element.id) else {
                continue;
            };
            let pick = widget.variant_for(width, height);
            if node.variant == pick {
                continue;
            }
            let (old, new) = (
                node.variant.and_then(|i| widget.variants[i].visible),
                pick.and_then(|i| widget.variants[i].visible),
            );
            node.layout = pick
                .and_then(|i| widget.variants[i].layout.clone())
                .or_else(|| widget.layout.clone());
            if old.is_some() || new.is_some() {
                node.visible = new.unwrap_or(true);
            }
            node.variant = pick;
            node.dirty = true;
            if !self.rebind_all {
                self.rebind
                    .extend(node.bindings.iter().map(|b| b.source.clone()));
            }
        }
    }

    /// Starts a document animation over, or ignores a name nothing has.
    pub fn play_animation(&mut self, name: &str) {
        if !self.document.animations.contains_key(name) {
            return;
        }
        self.playing.retain(|(n, _)| n != name);
        self.playing.push((name.to_string(), 0.));
    }

    /// Stops one where it stands; what it set stays set.
    pub fn stop_animation(&mut self, name: &str) {
        self.playing.retain(|(n, _)| n != name);
    }

    pub fn animating(&self) -> bool {
        !self.playing.is_empty()
    }

    /// Writes what an animation's tracks hold at `time` (wrapped when it
    /// loops, held at the end otherwise), through the same `set` blocks use.
    pub fn sample_animation(&mut self, name: &str, time: f32) {
        let Some(animation) = self.document.animations.get(name) else {
            return;
        };
        let at = Self::position_in(animation, time).0;
        let writes = Self::sample(animation, at);
        for (id, prop, value) in writes {
            self.set(&id, prop, &value);
        }
    }

    /// Where `time` falls in an animation, and whether it is still running.
    fn position_in(animation: &blockloom_core::ui::UiAnimation, time: f32) -> (f32, bool) {
        if animation.looping {
            (time % animation.duration, true)
        } else if time >= animation.duration {
            (animation.duration, false)
        } else {
            (time, true)
        }
    }

    fn sample(
        animation: &blockloom_core::ui::UiAnimation,
        at: f32,
    ) -> Vec<(String, UiProp, Evaluated)> {
        use blockloom_core::ui::UiKeyValue;
        animation
            .tracks
            .iter()
            .filter_map(|track| {
                let value = match track.sample(at)? {
                    UiKeyValue::Number(n) => Evaluated::Number(n),
                    UiKeyValue::Color(c) => Evaluated::Text(c),
                };
                Some((track.widget.clone(), track.property, value))
            })
            .collect()
    }

    /// Advances every running animation by `dt` seconds and writes what its
    /// tracks sample to, through the same `set` the blocks use.
    pub fn step_animations(&mut self, dt: f32) {
        let mut writes: Vec<(String, UiProp, Evaluated)> = Vec::new();
        let animations = &self.document.animations;
        self.playing.retain_mut(|(name, time)| {
            let Some(animation) = animations.get(name) else {
                return false;
            };
            *time += dt.max(0.);
            let (at, running) = Self::position_in(animation, *time);
            writes.extend(Self::sample(animation, at));
            running
        });
        for (id, prop, value) in writes {
            self.set(&id, prop, &value);
        }
    }

    pub fn show_widget(&mut self, mut widget: UiWidget) {
        widget.element.value = UiElement::initial_value(widget.element.kind, &widget.element.value);
        let id = widget.element.id.clone();
        self.show(widget.element);
        if let Some(n) = self.nodes.get_mut(&id) {
            n.layout = widget.layout;
            let base = self
                .document
                .styles
                .get(&widget.class)
                .cloned()
                .unwrap_or_default();
            n.styles = UiStyles {
                normal: widget.style.normal.over(&base.normal),
                hover: widget.style.hover.over(&base.hover),
                pressed: widget.style.pressed.over(&base.pressed),
                disabled: widget.style.disabled.over(&base.disabled),
                focused: widget.style.focused.over(&base.focused),
            };
            n.bindings = widget.bindings;
            self.bindings_revision += 1;
            n.items = widget.items;
            n.tooltip = widget.tooltip;
            n.world_actor = widget.world_actor;
            n.scroll_target = widget.scroll_target;
            n.tab_index = widget.tab_index;
            n.transition = widget.transition.max(0.);
            n.fx = widget.fx;
            n.fx_dirty = true;
            n.access = widget.access;
            n.touch = widget.touch;
        }
    }
    pub fn bubble(&self, id: &str) -> Vec<String> {
        let mut result = Vec::new();
        let mut current = id;
        while let Some(n) = self.nodes.get(current) {
            if result.iter().any(|s| s == current) {
                break;
            }
            result.push(current.to_string());
            if n.modal {
                break;
            }
            current = &n.parent;
        }
        result
    }
    pub fn paint(&self, node: &UiNode) -> UiPaint {
        let state = if !node.enabled {
            &node.styles.disabled
        } else if node.pressed {
            &node.styles.pressed
        } else if self.navigation.as_deref() == Some(&node.spec.id)
            || self.focus() == Some(&node.spec.id)
        {
            &node.styles.focused
        } else if node.hovered {
            &node.styles.hover
        } else {
            &node.styles.normal
        };
        let mut paint = state.over(&node.styles.normal);
        paint.background = node.style.background.clone().or(paint.background);
        paint.text_color = node.style.text_color.clone().or(paint.text_color);
        paint.text_size = node.style.text_size.or(paint.text_size);
        paint.radius = node.style.corner_radius.or(paint.radius);
        let scale = self.text_scale();
        if scale != 1. {
            paint.text_size = Some(paint.text_size.unwrap_or(text_size()) * scale);
        }
        paint
    }

    pub fn get(&self, id: &str) -> Option<&UiNode> {
        self.nodes.get(id)
    }

    pub fn focus(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    pub fn theme(&self) -> UiTheme {
        self.theme
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// Takes the scene's screens; closed ones' roots go hidden.
    pub fn set_screens(&mut self, screens: Vec<(String, Vec<String>)>, closed: &[String]) {
        self.screens = screens;
        for id in closed {
            self.set(id, UiProp::Visible, &Evaluated::Bool(false));
        }
    }

    /// Which screen `name` is, by its file name or path.
    fn screen(&self, name: &str) -> Option<usize> {
        self.screens.iter().position(|(path, _)| {
            path == name || blockloom_core::ui_layers::screen_name(path).eq_ignore_ascii_case(name)
        })
    }

    /// Takes where the scene's screens are drawn, in `set_screens`' order.
    pub fn set_spaces(&mut self, spaces: Vec<UiSpace>) {
        self.spaces = spaces;
        self.homes.clear();
    }

    /// Each screen and where it is drawn.
    pub fn spaces(&self) -> impl Iterator<Item = (&str, &UiSpace)> {
        self.screens
            .iter()
            .map(|(path, _)| path.as_str())
            .zip(&self.spaces)
    }

    /// Changes where a screen is drawn. False when the scene draws no such
    /// screen.
    pub fn set_space(&mut self, name: &str, change: impl FnOnce(&mut UiSpace)) -> bool {
        match self.screen(name.trim()) {
            Some(at) if at < self.spaces.len() => {
                change(&mut self.spaces[at]);
                true
            }
            _ => false,
        }
    }

    /// Whether any of a screen's roots is visible, which is what `open
    /// screen` sets.
    pub fn screen_shown(&self, path: &str) -> bool {
        self.screens
            .iter()
            .find(|(other, _)| other == path)
            .is_some_and(|(_, roots)| {
                roots
                    .iter()
                    .any(|id| self.nodes.get(id).is_some_and(|node| node.visible))
            })
    }

    /// Every drawn root widget of every screen, with its screen.
    pub fn screen_widgets(&self) -> Vec<(String, Entity)> {
        self.screens
            .iter()
            .flat_map(|(path, roots)| roots.iter().map(move |id| (path, id)))
            .filter_map(|(path, id)| {
                let entity = self.nodes.get(id)?.entity;
                (entity != Entity::PLACEHOLDER).then(|| (path.clone(), entity))
            })
            .collect()
    }

    pub fn set_homes(&mut self, homes: HashMap<String, Entity>) {
        if self.homes != homes {
            self.homes = homes;
        }
    }

    /// The panel an element is on, and the node a root one hangs off there.
    /// `None` for one on the flat interface.
    pub fn home(&self, id: &str) -> Option<(&str, Entity)> {
        if self.homes.is_empty() {
            return None;
        }
        let mut top = id;
        for _ in 0..=self.nodes.len() {
            match self.nodes.get(top) {
                Some(node) if !node.parent.is_empty() => top = &node.parent,
                _ => break,
            }
        }
        let (path, _) = self
            .screens
            .iter()
            .find(|(_, roots)| roots.iter().any(|root| root == top))?;
        let home = self.homes.get(path)?;
        Some((path, *home))
    }

    /// [`UiManager::hit`] among the elements on one panel, whose boxes are
    /// in that panel's own pixels.
    pub fn hit_on(
        &self,
        panel: &str,
        point: Vec2,
        rect_of: impl Fn(&UiNode) -> Option<Rect>,
    ) -> Option<&UiNode> {
        self.hit(point, |node| {
            let on = self
                .home(&node.spec.id)
                .map_or(crate::panels::FLAT, |(path, _)| path);
            (on == panel).then(|| rect_of(node)).flatten()
        })
    }

    /// Shows or hides a screen named by its file name or path. False when
    /// the scene draws no such screen.
    pub fn open_screen(&mut self, name: &str, open: bool) -> bool {
        let Some((_, roots)) = self.screen(name).map(|at| &self.screens[at]) else {
            return false;
        };
        for id in roots.clone() {
            self.set(&id, UiProp::Visible, &Evaluated::Bool(open));
        }
        true
    }

    pub fn set_theme(&mut self, theme: UiTheme) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        for node in self.nodes.values_mut() {
            node.dirty = true;
        }
    }

    /// Each screen layer and whether it is open: any of its roots visible,
    /// which is what `open screen` and `close screen` set.
    pub fn screen_states(&self) -> Vec<(String, bool)> {
        self.screens
            .iter()
            .map(|(path, roots)| {
                let open = roots
                    .iter()
                    .any(|id| self.nodes.get(id).is_some_and(|node| node.visible));
                (path.clone(), open)
            })
            .collect()
    }

    /// Every element as the reporter blocks see it, which is what goes into
    /// the sensing snapshot once a frame.
    pub fn senses(&self) -> HashMap<String, UiSense> {
        self.nodes
            .iter()
            .filter(|(id, _)| {
                !id.contains("::row:") && !id.ends_with("::extent") && id.as_str() != "__tooltip"
            })
            .map(|(id, node)| {
                (
                    id.clone(),
                    UiSense {
                        value: node.value.clone(),
                        text: text_of(node),
                        shown: self.shown(node),
                    },
                )
            })
            .collect()
    }

    /// Makes the element `spec` names, or updates the one already there.
    /// Answers true when the entity has to be built again - a change of kind
    /// or of parent, which no property write can carry.
    pub fn show(&mut self, spec: UiElement) -> bool {
        let id = spec.id.clone();
        if id.is_empty() {
            return false;
        }
        if self.subtree(&id).contains(&spec.parent) {
            return false;
        }
        if self
            .nodes
            .get(&id)
            .is_some_and(|n| n.kind != spec.kind || n.parent != spec.parent)
        {
            for child in self.subtree(&id).into_iter().skip(1) {
                if let Some(node) = self.nodes.get_mut(&child) {
                    node.entity = Entity::PLACEHOLDER;
                    node.dirty = true;
                    if !self.pending.contains(&child) {
                        self.pending.push(child);
                    }
                }
            }
        }
        match self.nodes.get_mut(&id) {
            Some(node) if node.kind == spec.kind && node.parent == spec.parent => {
                // The same element again: a HUD strand rebuilding itself.
                // Only its own value is left alone, since a person may have
                // moved it since.
                if node.spec == spec && node.visible {
                    return false;
                }
                self.bindings_revision += 1;
                node.modal = spec.modal;
                node.visible = true;
                node.range = spec.range;
                node.spec = spec;
                node.dirty = true;
                false
            }
            _ => {
                self.bindings_revision += 1;
                if let Some(old) = self.nodes.remove(&id) {
                    self.dropped.push(old.entity);
                } else {
                    self.order.push(id.clone());
                }
                self.nodes.insert(
                    id.clone(),
                    UiNode {
                        // A placeholder until the spawning system runs. The
                        // hit test skips a node nothing has drawn yet.
                        entity: Entity::PLACEHOLDER,
                        kind: spec.kind,
                        parent: spec.parent.clone(),
                        modal: spec.modal,
                        visible: true,
                        projected: true,
                        tab_active: true,
                        range: spec.range,
                        value: spec.value.clone(),
                        spec,
                        style: UiStyle::default(),
                        dirty: true,
                        layout: None,
                        styles: UiStyles::default(),
                        bindings: vec![],
                        items: vec![],
                        scroll: 0.,
                        scroll_dirty: false,
                        enabled: true,
                        theme: None,
                        tooltip: String::new(),
                        world_actor: String::new(),
                        scroll_target: String::new(),
                        tab_index: None,
                        hovered: false,
                        pressed: false,
                        transition: 0.,
                        collection_range: None,
                        collection_dirty: true,
                        expanded: false,
                        caret: TextCaret::default(),
                        preedit: String::new(),
                        variant: None,
                        fx: UiFx::default(),
                        fx_dirty: true,
                        access: UiAccess::default(),
                        touch: UiTouch::default(),
                        touch_ready: true,
                        push: [0.; 2],
                    },
                );
                if let Some(style) = self.deferred_styles.remove(&id)
                    && let Some(node) = self.nodes.get_mut(&id)
                    && let Ok(parsed) = serde_json::from_str::<UiStyles>(&style)
                {
                    node.styles = parsed;
                }
                self.pending.push(id);
                true
            }
        }
    }

    /// Takes an element off the screen without forgetting it, children and
    /// all. An `all` hides every top-level element and drops keyboard focus
    /// with it; children keep their own visibility, so reopening a root shows them.
    pub fn hide(&mut self, id: &str, all: bool) {
        if all {
            let roots: Vec<String> = self
                .nodes
                .iter()
                .filter(|(_, node)| {
                    node.parent.is_empty() || !self.nodes.contains_key(&node.parent)
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in roots {
                if let Some(node) = self.nodes.get_mut(&id) {
                    node.visible = false;
                    node.dirty = true;
                }
                self.rebind_node(&id);
            }
            self.focus = None;
            return;
        }
        for id in self.subtree(id) {
            if let Some(node) = self.nodes.get_mut(&id) {
                node.visible = false;
                node.dirty = true;
            }
            self.rebind_node(&id);
            if self.focus.as_deref() == Some(id.as_str()) {
                self.focus = None;
            }
        }
    }

    /// Forgets an element entirely, children and all.
    pub fn delete(&mut self, id: &str) {
        self.bindings_revision += 1;
        for id in self.subtree(id) {
            if let Some(node) = self.nodes.remove(&id) {
                self.dropped.push(node.entity);
            }
            self.order.retain(|other| other != &id);
            self.pending.retain(|other| other != &id);
            if self.focus.as_deref() == Some(id.as_str()) {
                self.focus = None;
            }
        }
    }

    /// Forgets everything, as a fresh Play does.
    pub fn clear(&mut self) {
        for node in self.nodes.values() {
            self.dropped.push(node.entity);
        }
        self.nodes.clear();
        self.order.clear();
        self.screens.clear();
        self.pending.clear();
        self.deferred_styles.clear();
        self.focus = None;
        self.theme = UiTheme::default();
        self.navigation = None;
        self.binding_writes.clear();
        self.rebind.clear();
        self.rebind_all = false;
        self.bindings_revision += 1;
    }

    /// An element and everything flowing inside it, parents first.
    pub fn subtree(&self, id: &str) -> Vec<String> {
        let mut found = vec![id.to_string()];
        let mut index = 0;
        while index < found.len() {
            let parent = found[index].clone();
            for candidate in &self.order {
                if self
                    .nodes
                    .get(candidate)
                    .is_some_and(|node| node.parent == parent)
                    && !found.contains(candidate)
                {
                    found.push(candidate.clone());
                }
            }
            index += 1;
        }
        found
    }

    /// Whether a click anywhere should be kept from the world: any visible
    /// modal element swallows it, so clicking Resume never fires the gun
    /// behind the menu.
    pub fn swallows_world_clicks(&self) -> bool {
        self.nodes
            .values()
            .any(|node| node.modal && self.shown(node))
    }

    /// Whether an element and every ancestor of it is visible.
    pub fn shown(&self, node: &UiNode) -> bool {
        if !node.on() {
            return false;
        }
        let mut parent = node.parent.clone();
        let mut guard = 0;
        while !parent.is_empty() && guard < self.order.len() + 1 {
            let Some(above) = self.nodes.get(&parent) else {
                return true;
            };
            if !above.on() {
                return false;
            }
            parent = above.parent.clone();
            guard += 1;
        }
        true
    }

    /// Shows the touch-only widgets while touch is `in_use`, or hides them.
    pub fn show_touch_only(&mut self, in_use: bool) {
        for node in self.nodes.values_mut() {
            let ready = in_use || !node.touch.touch_only;
            if node.touch_ready != ready {
                node.touch_ready = ready;
                node.dirty = true;
            }
        }
    }

    /// Whether a press can reach a widget: shown, enabled with everything
    /// above it, and not behind a modal.
    pub fn answers(&self, id: &str) -> bool {
        let modal = self.order.iter().rev().find(|id| {
            self.nodes
                .get(*id)
                .is_some_and(|n| n.modal && self.shown(n))
        });
        let above = self.bubble(id);
        self.nodes.get(id).is_some_and(|node| self.shown(node))
            && above
                .iter()
                .all(|id| self.nodes.get(id).is_none_or(|n| n.enabled))
            && modal.is_none_or(|modal| above.contains(modal))
    }

    /// Which element a click at `point` lands on: the topmost visible one
    /// whose rectangle covers it. Later elements are on top, so the order
    /// list is walked backwards.
    ///
    /// `rect_of` hands back each element's screen rectangle, which is what
    /// the caller reads off Bevy's computed layout.
    pub fn hit(&self, point: Vec2, rect_of: impl Fn(&UiNode) -> Option<Rect>) -> Option<&UiNode> {
        let modal = self.order.iter().rev().find(|id| {
            self.nodes
                .get(*id)
                .is_some_and(|n| n.modal && self.shown(n))
        });
        self.order.iter().rev().find_map(|id| {
            if modal.is_some_and(|m| !self.bubble(id).contains(m)) {
                return None;
            }
            let node = self.nodes.get(id)?;
            if node.kind == UiKind::Spacer
                || !node.enabled
                || !self.shown(node)
                || node.entity == Entity::PLACEHOLDER
            {
                return None;
            }
            if !rect_of(node).is_some_and(|rect| rect.contains(point)) {
                return None;
            }
            let mut parent = node.parent.as_str();
            let mut guard = 0;
            while !parent.is_empty() && guard < self.order.len() + 1 {
                let Some(above) = self.nodes.get(parent) else {
                    break;
                };
                if !above.enabled {
                    return None;
                }
                if above.kind.scrollable()
                    && !rect_of(above).is_some_and(|rect| rect.contains(point))
                {
                    return None;
                }
                parent = &above.parent;
                guard += 1;
            }
            Some(node)
        })
    }

    /// The list under an element, or the element itself when it is a list.
    pub fn scroll_owner(&self, id: &str) -> Option<&UiNode> {
        let mut node = self.nodes.get(id)?;
        let mut guard = 0;
        loop {
            if node.kind.scrollable() {
                return Some(node);
            }
            if node.parent.is_empty() || guard > self.order.len() {
                return None;
            }
            node = self.nodes.get(&node.parent)?;
            guard += 1;
        }
    }

    /// Writes one property. Answers what the sensed value became, when the
    /// property is one that changes it.
    pub fn set(&mut self, id: &str, prop: UiProp, value: &Evaluated) -> bool {
        if prop == UiProp::Visible
            && !value.as_bool()
            && self
                .focus
                .as_ref()
                .is_some_and(|focus| self.subtree(id).contains(focus))
        {
            self.focus_on(None);
        }
        if matches!(
            prop,
            UiProp::Text | UiProp::Visible | UiProp::Value | UiProp::SelectedIndex
        ) {
            self.rebind_node(id);
        }
        let Some(node) = self.nodes.get_mut(id) else {
            return false;
        };
        let unchanged = match prop {
            UiProp::Text => node.style.text.as_deref() == Some(&value.as_text()),
            UiProp::Value => node.value == settled(node, value),
            UiProp::Visible => node.visible == value.as_bool(),
            UiProp::Enabled => node.enabled == value.as_bool(),
            _ => false,
        };
        if unchanged {
            return true;
        }
        let number = |value: &Evaluated| value.as_number().unwrap_or(0.0) as f32;
        node.dirty = true;
        match prop {
            UiProp::Layout => {
                if let Ok(layout) = serde_json::from_str(&value.as_text()) {
                    if node.layout.as_ref() != Some(&layout) {
                        node.collection_dirty = true;
                    }
                    node.layout = Some(layout);
                }
            }
            UiProp::Style => {
                if let Ok(style) = serde_json::from_str(&value.as_text()) {
                    node.styles = style;
                }
            }
            UiProp::Bind => {
                if let Ok(bindings) = serde_json::from_str(&value.as_text()) {
                    node.bindings = bindings;
                    self.bindings_revision += 1;
                }
            }
            UiProp::Items => {
                if let Ok(items) = serde_json::from_str::<Vec<String>>(&value.as_text()) {
                    node.items = items;
                    node.collection_dirty = true;
                    node.value = Evaluated::Number(0.);
                }
            }
            UiProp::Scroll => {
                node.scroll = number(value).max(0.);
                node.scroll_dirty = true;
            }
            UiProp::SelectedIndex => {
                node.collection_dirty = true;
                node.value = Evaluated::Number(
                    (number(value).max(0.) as usize).min(node.items.len()) as f64,
                );
            }
            UiProp::Theme => {
                node.theme =
                    serde_json::from_value(serde_json::Value::String(value.as_text())).ok();
            }
            UiProp::Enabled => node.enabled = value.as_bool(),
            UiProp::Tooltip => node.tooltip = value.as_text(),
            UiProp::WorldActor => node.world_actor = value.as_text(),
            UiProp::Transition => node.transition = number(value).clamp(0., 10.),
            UiProp::Visible => {
                let visible = value.as_bool();
                node.visible = visible;
                if !visible && self.focus.as_deref() == Some(id) {
                    self.focus = None;
                }
            }
            UiProp::Modal => node.modal = value.as_bool(),
            // Moving an end, or the step, re-settles where the knob is:
            // a slider told to step by 5 shouldn't stay at 7.4.
            UiProp::Min => {
                node.range[0] = number(value);
                node.value = settled(node, &node.value.clone());
            }
            UiProp::Max => {
                node.range[1] = number(value);
                node.value = settled(node, &node.value.clone());
            }
            UiProp::Step => {
                node.style.step = Some(number(value).max(0.0));
                node.value = settled(node, &node.value.clone());
            }
            UiProp::Value => {
                node.value = settled(node, value);
                node.collection_dirty = true;
            }
            UiProp::Allow => node.style.allow = Some(UiAllow::from_name(&value.as_text())),
            UiProp::MaxLength => node.style.max_length = Some(number(value).max(0.0) as usize),
            UiProp::Text => node.style.text = Some(value.as_text()),
            UiProp::TextColor => node.style.text_color = Some(value.as_text()),
            UiProp::TextSize => node.style.text_size = Some(number(value).max(1.0)),
            UiProp::Background => node.style.background = Some(value.as_text()),
            UiProp::Width => node.style.width = Some(number(value)),
            UiProp::Height => node.style.height = Some(number(value)),
            UiProp::CornerRadius => node.style.corner_radius = Some(number(value).max(0.0)),
            UiProp::Padding => node.style.padding = Some(number(value).max(0.0)),
            UiProp::Opacity => node.fx.opacity = number(value).clamp(0., 1.),
            UiProp::OffsetX => node.fx.offset[0] = number(value),
            UiProp::OffsetY => node.fx.offset[1] = number(value),
            UiProp::Rotation => {
                node.fx.rotation = number(value);
                node.fx_dirty = true;
            }
        }
        // A fade is inherited, so the children repaint with it.
        if prop == UiProp::Opacity {
            for child in self.subtree(id).into_iter().skip(1) {
                if let Some(node) = self.nodes.get_mut(&child) {
                    node.dirty = true;
                }
            }
        }
        true
    }

    /// An element's own opacity times each ancestor's.
    pub fn opacity_of(&self, id: &str) -> f32 {
        let mut opacity = 1.0;
        let mut current = self.nodes.get(id);
        for _ in 0..self.order.len() {
            let Some(node) = current else { break };
            opacity *= node.fx.opacity;
            // A control with no pressed look of its own still answers.
            if node.pressed && node.is_touch_control() && node.styles.pressed == UiPaint::default()
            {
                opacity *= 0.6;
            }
            current = self.nodes.get(&node.parent);
        }
        opacity
    }

    /// Drawn elements whose rotation still has to reach their transform.
    pub fn fx_pending(&self) -> Vec<(String, Entity, f32)> {
        self.nodes
            .iter()
            .filter(|(_, n)| n.fx_dirty && n.entity != Entity::PLACEHOLDER)
            .map(|(id, n)| (id.clone(), n.entity, n.fx.rotation))
            .collect()
    }

    pub fn fx_done(&mut self, id: &str) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.fx_dirty = false;
        }
    }

    /// Records what a person just did to an input, and answers what it is
    /// now - which is what the `changed` event carries.
    pub fn changed(&mut self, id: &str, value: Evaluated) -> Option<Evaluated> {
        let node = self.nodes.get_mut(id)?;
        if !node.kind.is_input() {
            return None;
        }
        let next = settled(node, &value);
        if next == node.value {
            return None;
        }
        self.rebind
            .extend(node.bindings.iter().map(|b| b.source.clone()));
        for binding in &node.bindings {
            if binding.two_way
                && matches!(
                    binding.property,
                    UiProp::Value | UiProp::Text | UiProp::SelectedIndex
                )
                && let Some(value) = binding.converter.write(&next)
            {
                self.binding_writes.push((binding.clone(), value));
            }
        }
        node.value = next.clone();
        node.collection_dirty = true;
        node.dirty = true;
        let target = node.scroll_target.clone();
        if !target.is_empty() {
            self.set(&target, UiProp::Scroll, &next);
        }
        Some(next)
    }

    /// Gives the keyboard to a text input, or takes it back. Anything that
    /// isn't one drops focus instead, so clicking away releases the keys.
    /// Puts the caret of input `id` at a byte offset of the text it shows,
    /// extending the selection from where it stood when `extend`. A held
    /// composition keeps the caret where it is.
    pub fn place_caret(&mut self, id: &str, byte: usize, extend: bool) {
        let Some(node) = self.nodes.get_mut(id) else {
            return;
        };
        if node.kind != UiKind::Input || !node.preedit.is_empty() {
            return;
        }
        let text = node.value.as_text();
        let at = blockloom_core::ui::char_at_byte(&text, byte).min(text.chars().count());
        if node.caret.at != at || (!extend && node.caret.anchor.is_some()) {
            node.caret.go(at, extend);
            node.dirty = true;
        }
    }

    pub fn focus_on(&mut self, id: Option<&str>) {
        let next = match id {
            Some(id)
                if self
                    .nodes
                    .get(id)
                    .is_some_and(|n| n.kind == UiKind::Input && n.enabled && self.shown(n)) =>
            {
                Some(id.to_string())
            }
            _ => None,
        };
        if next == self.focus {
            return;
        }
        // Both ends of the move are redrawn, since a focused input looks
        // different from an idle one and nothing else would say so.
        for id in [self.focus.clone(), next.clone()].into_iter().flatten() {
            self.mark_dirty(&id);
        }
        // A fresh focus starts typing at the end, with no composition held.
        if let Some(node) = next.as_ref().and_then(|id| self.nodes.get_mut(id)) {
            node.caret = TextCaret::end_of(&node.value.as_text());
            node.preedit.clear();
        }
        self.focus = next;
    }

    /// Entities the manager has finished with, handed over once.
    pub fn take_dropped(&mut self) -> Vec<Entity> {
        std::mem::take(&mut self.dropped)
    }

    /// Elements still waiting to be drawn, handed over once.
    pub fn take_pending(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending)
    }

    /// Keeps a style write for an element that hasn't been shown yet; `show`
    /// applies it when the node is created.
    pub fn defer_style(&mut self, id: &str, style: &str) {
        self.deferred_styles
            .insert(id.to_string(), style.to_string());
    }

    /// Marks an element's drawing out of date again - its entity wasn't in
    /// the world yet when the drawing system last looked, which is what a
    /// `show` in this fixed step leaves behind.
    pub fn mark_dirty(&mut self, id: &str) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.dirty = true;
        }
    }

    /// Puts an element back in the queue: its parent wasn't drawn yet, so
    /// there was nothing to hang it off this frame.
    pub fn defer(&mut self, id: &str) {
        if self.nodes.contains_key(id) && !self.pending.iter().any(|other| other == id) {
            self.pending.push(id.to_string());
        }
    }

    /// Ties an id to the entity that draws it, once the spawner has made it.
    pub fn attach(&mut self, id: &str, entity: Entity) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.entity = entity;
            node.dirty = true;
        }
    }

    /// Ids whose drawing is out of date, handed over once.
    pub fn take_dirty(&mut self) -> Vec<String> {
        let mut stale = Vec::new();
        for id in &self.order {
            if self.nodes.get(id).is_some_and(|node| node.dirty) {
                stale.push(id.clone());
            }
        }
        for id in &stale {
            if let Some(node) = self.nodes.get_mut(id) {
                node.dirty = false;
            }
        }
        stale
    }
}

/// Where a slider's drag puts its value: the fraction of the way across its
/// track, mapped onto its own ends, clamped there and rounded to its step.
pub fn slider_at(range: [f32; 2], step: f32, fraction: f32) -> f64 {
    let [low, high] = range;
    let raw = (low + (high - low) * fraction.clamp(0.0, 1.0)) as f64;
    blockloom_core::ui::snap(range, step, raw)
}

/// What a value really becomes on this element: whatever its kind reports,
/// and on a slider inside its own ends and on its own step.
fn settled(node: &UiNode, value: &Evaluated) -> Evaluated {
    let next = UiElement::initial_value(node.kind, value);
    if node.kind.selectable() {
        return Evaluated::Number(
            next.as_number()
                .unwrap_or(0.)
                .round()
                .clamp(0., node.items.len() as f64),
        );
    }
    if !matches!(
        node.kind,
        UiKind::Slider | UiKind::Scrollbar | UiKind::Progress | UiKind::RadialProgress
    ) {
        return next;
    }
    Evaluated::Number(blockloom_core::ui::snap(
        node.range,
        node.step(),
        next.as_number().unwrap_or(0.0),
    ))
}

/// How a top-level element hangs off the window: its anchor as a fraction
/// of the window, the same fraction of its own size taken back off, and its
/// pixel offset as a margin.
///
/// Said this way rather than in worked-out pixels because the element's own
/// size isn't known until Bevy has laid it out - an auto-sized label is as
/// wide as its words - and because a window resize then recomputes all three
/// for free.
pub fn anchoring(anchor: UiAnchor, offset: [f32; 2]) -> Anchoring {
    let [fx, fy] = anchor.fractions();
    Anchoring {
        left: Val::Percent(fx * 100.0),
        top: Val::Percent(fy * 100.0),
        margin: UiRect {
            left: Val::Px(offset[0]),
            top: Val::Px(offset[1]),
            ..default()
        },
        // Negative fractions of the element's own size: a right-anchored
        // element sits its own right edge on the window's.
        self_shift: Val2::percent(-fx * 100.0, -fy * 100.0),
    }
}

/// The three things [`anchoring`] works out, and the transform that goes
/// with them.
pub struct Anchoring {
    pub left: Val,
    pub top: Val,
    pub margin: UiRect,
    pub self_shift: Val2,
}

/// The Bevy node one element is drawn as, before any property is written.
pub fn node_for(spec: &UiElement, parented: bool) -> Node {
    let mut node = Node {
        position_type: if parented {
            PositionType::Relative
        } else {
            PositionType::Absolute
        },
        border_radius: BorderRadius::all(Val::Px(CORNER_RADIUS)),
        ..default()
    };
    if spec.size[0] > 0.0 {
        node.width = Val::Px(spec.size[0]);
    } else if parented && spec.kind != UiKind::Image {
        // Inside a vertical stack, a row that says nothing takes the whole
        // width - which is what makes Resume / Settings / Quit line up.
        node.width = Val::Percent(100.0);
    }
    if spec.size[1] > 0.0 {
        node.height = Val::Px(spec.size[1]);
    }
    if !parented {
        let at = anchoring(spec.anchor, spec.offset);
        node.left = at.left;
        node.top = at.top;
        node.margin = at.margin;
    }
    match spec.kind {
        UiKind::Panel
        | UiKind::List
        | UiKind::VerticalBox
        | UiKind::HorizontalBox
        | UiKind::Grid
        | UiKind::Canvas
        | UiKind::WrapBox
        | UiKind::SizeBox
        | UiKind::ListView
        | UiKind::Tabs => {
            node.flex_direction = FlexDirection::Column;
            node.row_gap = Val::Px(PANEL_GAP);
            node.padding = UiRect::all(Val::Px(PANEL_PADDING));
            node.align_items = AlignItems::Stretch;
            if matches!(
                spec.kind,
                UiKind::HorizontalBox | UiKind::WrapBox | UiKind::Tabs
            ) {
                node.flex_direction = FlexDirection::Row;
            }
            if spec.kind == UiKind::WrapBox {
                node.flex_wrap = FlexWrap::Wrap;
            }
            if spec.kind == UiKind::Grid {
                node.display = Display::Grid;
                node.grid_template_columns = RepeatedGridTrack::flex(2, 1.);
            }
            if spec.kind.scrollable() {
                node.overflow = Overflow::scroll_y();
                if spec.size[0] <= 0.0 {
                    node.width = Val::Px(280.0);
                }
                if spec.size[1] <= 0.0 {
                    node.height = Val::Px(240.0);
                }
            }
        }
        UiKind::Label | UiKind::RichText | UiKind::Tooltip => {
            node.padding = UiRect::all(Val::Px(2.0));
        }
        UiKind::Button | UiKind::Input | UiKind::Select => {
            node.padding = UiRect::all(Val::Px(WIDGET_PADDING));
            node.justify_content = if spec.kind == UiKind::Button {
                JustifyContent::Center
            } else {
                JustifyContent::FlexStart
            };
            node.align_items = AlignItems::Center;
        }
        UiKind::Slider | UiKind::Scrollbar | UiKind::Progress | UiKind::RadialProgress => {
            node.height = Val::Px(if spec.size[1] > 0.0 {
                spec.size[1]
            } else {
                KNOB
            });
            node.align_items = AlignItems::Center;
            node.padding = UiRect::vertical(Val::Px(4.0));
        }
        UiKind::Toggle => {
            node.column_gap = Val::Px(PANEL_GAP);
            node.align_items = AlignItems::Center;
            node.padding = UiRect::all(Val::Px(WIDGET_PADDING));
        }
        UiKind::Image | UiKind::Spacer => {}
    }
    node
}

/// A fresh element's background, which a `background` property overrides.
/// The input holding the keyboard is the one thing here that isn't decided
/// by its kind alone.
pub fn background_for(theme: UiTheme, kind: UiKind, focused: bool) -> Color {
    let (panel, button, input, focused_input) = match theme {
        UiTheme::Dark => (
            Color::srgba(0.07, 0.09, 0.13, 0.88),
            Color::srgba(0.16, 0.20, 0.28, 0.95),
            Color::srgba(0.04, 0.05, 0.08, 0.95),
            Color::srgba(0.10, 0.16, 0.26, 0.98),
        ),
        UiTheme::Light => (
            Color::srgba(0.94, 0.96, 0.99, 0.94),
            Color::srgba(0.82, 0.86, 0.92, 0.98),
            Color::srgba(1.0, 1.0, 1.0, 0.98),
            Color::srgba(0.78, 0.87, 1.0, 1.0),
        ),
        UiTheme::HighContrast => (
            Color::BLACK,
            Color::srgb(0.12, 0.12, 0.12),
            Color::BLACK,
            Color::srgb(0.10, 0.20, 0.45),
        ),
    };
    match kind {
        UiKind::Panel | UiKind::List | UiKind::ListView | UiKind::Tooltip => panel,
        UiKind::Button | UiKind::Toggle | UiKind::Select => button,
        UiKind::Input if focused => focused_input,
        UiKind::Input => input,
        _ => Color::NONE,
    }
}

/// The built-in themes, with a document's own colors over the theme it was
/// loaded with. A `set theme` to another theme gets that one's built-ins.
#[derive(Debug, Clone, Default)]
pub struct Palette {
    base: UiTheme,
    tokens: blockloom_core::ui::UiTokens,
}

impl Palette {
    pub fn new(base: UiTheme, tokens: blockloom_core::ui::UiTokens) -> Self {
        Self { base, tokens }
    }

    fn pick(
        &self,
        theme: UiTheme,
        token: impl Fn(&blockloom_core::ui::UiTokens) -> &Option<String>,
    ) -> Option<Color> {
        (theme == self.base)
            .then(|| {
                token(&self.tokens)
                    .as_deref()
                    .map(crate::world::parse_color)
            })
            .flatten()
    }

    pub fn background(&self, theme: UiTheme, kind: UiKind, focused: bool) -> Color {
        let token = match kind {
            UiKind::Panel | UiKind::List | UiKind::ListView | UiKind::Tooltip => {
                self.pick(theme, |t| &t.panel)
            }
            UiKind::Button | UiKind::Toggle | UiKind::Select => self.pick(theme, |t| &t.button),
            UiKind::Input if focused => self.pick(theme, |t| &t.input_focused),
            UiKind::Input => self.pick(theme, |t| &t.input),
            _ => None,
        };
        token.unwrap_or_else(|| background_for(theme, kind, focused))
    }

    pub fn text(&self, theme: UiTheme) -> Color {
        self.pick(theme, |t| &t.text)
            .unwrap_or_else(|| text_color(theme))
    }

    pub fn track(&self, theme: UiTheme) -> Color {
        self.pick(theme, |t| &t.track)
            .unwrap_or_else(|| track_background(theme))
    }

    pub fn accent(&self, theme: UiTheme) -> Color {
        self.pick(theme, |t| &t.accent)
            .unwrap_or_else(|| accent(theme))
    }

    pub fn toggle(&self, theme: UiTheme, on: bool) -> Color {
        if on {
            self.accent(theme)
        } else {
            self.pick(theme, |t| &t.toggle_off)
                .unwrap_or_else(|| toggle_color(theme, false))
        }
    }
}

pub fn text_color(theme: UiTheme) -> Color {
    match theme {
        UiTheme::Dark => Color::srgb(0.93, 0.95, 0.98),
        UiTheme::Light => Color::srgb(0.08, 0.10, 0.14),
        UiTheme::HighContrast => Color::WHITE,
    }
}

pub fn text_size() -> f32 {
    TEXT_SIZE
}

pub fn corner_radius() -> f32 {
    CORNER_RADIUS
}

pub fn track_background(theme: UiTheme) -> Color {
    match theme {
        UiTheme::Dark => Color::srgba(0.04, 0.05, 0.08, 0.95),
        UiTheme::Light => Color::srgba(0.65, 0.69, 0.76, 1.0),
        UiTheme::HighContrast => Color::BLACK,
    }
}

pub fn accent(theme: UiTheme) -> Color {
    match theme {
        UiTheme::Dark => Color::srgb(0.36, 0.60, 0.94),
        UiTheme::Light => Color::srgb(0.10, 0.38, 0.78),
        UiTheme::HighContrast => Color::srgb(1.0, 0.85, 0.0),
    }
}

pub fn toggle_color(theme: UiTheme, on: bool) -> Color {
    if on {
        accent(theme)
    } else {
        match theme {
            UiTheme::Dark => Color::srgba(0.35, 0.38, 0.45, 0.9),
            UiTheme::Light => Color::srgba(0.58, 0.62, 0.68, 1.0),
            UiTheme::HighContrast => Color::WHITE,
        }
    }
}

pub fn track_height() -> f32 {
    TRACK_HEIGHT
}

pub fn knob_size() -> f32 {
    KNOB
}

/// What an element shows as its own text: a label's own words, a button's
/// caption, an input's typed text or its placeholder when it is empty.
pub fn text_of(node: &UiNode) -> String {
    // A `set text` wins over whatever the `show` block said, so a HUD can
    // build its labels once and only write the number afterwards.
    let written = node.style.text.clone();
    match node.kind {
        UiKind::Input => {
            let typed = node.value.as_text();
            if typed.is_empty() {
                written.unwrap_or_else(|| node.spec.content.clone())
            } else {
                typed
            }
        }
        UiKind::Select => node
            .value
            .as_number()
            .ok()
            .and_then(|v| (v as usize).checked_sub(1))
            .and_then(|i| node.items.get(i))
            .cloned()
            .unwrap_or_else(|| node.spec.content.clone()),
        UiKind::Slider => String::new(),
        _ => written.unwrap_or_else(|| node.spec.content.clone()),
    }
}

/// What an element draws as its text. An input that holds the keyboard shows
/// its composition spliced in; the caret and selection are drawn over it.
pub fn display_text(node: &UiNode, focused: bool) -> String {
    shown_input(node, focused).map_or_else(|| text_of(node), |shown| shown.text)
}

/// The caret, selection and composition marks of a focused input.
pub fn shown_input(node: &UiNode, focused: bool) -> Option<blockloom_core::ui::ShownText> {
    (focused && node.kind == UiKind::Input)
        .then(|| node.caret.compose(&node.value.as_text(), &node.preedit))
}

pub fn layout_node(element: &UiNode, canvas: bool) -> Node {
    use blockloom_core::ui::{UiAlign, UiLength};
    let mut node = node_for(&element.spec, !element.parent.is_empty() && !canvas);
    if element.kind == UiKind::Spacer {
        node.flex_shrink = 0.;
    }
    if let Some(layout) = &element.layout {
        let length = |v| match v {
            UiLength::Auto => Val::Auto,
            UiLength::Px(n) => Val::Px(n.max(0.)),
            UiLength::Percent(n) => Val::Percent(n.max(0.)),
        };
        if layout.width != UiLength::Auto {
            node.width = length(layout.width);
        }
        if layout.height != UiLength::Auto {
            node.height = length(layout.height);
        }
        node.min_width = Val::Px(layout.min_size[0].max(0.));
        node.min_height = Val::Px(layout.min_size[1].max(0.));
        if layout.max_size[0] > 0. {
            node.max_width = Val::Px(layout.max_size[0]);
        }
        if layout.max_size[1] > 0. {
            node.max_height = Val::Px(layout.max_size[1]);
        }
        node.padding = edges(layout.padding);
        let mut margin = layout.margin;
        if (element.parent.is_empty() || canvas) && !layout.absolute {
            margin[0] += element.spec.offset[0];
            margin[1] += element.spec.offset[1];
        }
        node.margin = edges(margin);
        node.row_gap = Val::Px(layout.gap);
        node.column_gap = Val::Px(layout.gap);
        node.flex_grow = layout.grow.max(0.);
        node.align_items = match layout.align {
            UiAlign::Stretch => AlignItems::Stretch,
            UiAlign::Start => AlignItems::Start,
            UiAlign::Center => AlignItems::Center,
            UiAlign::End => AlignItems::End,
        };
        if element.kind == UiKind::Grid {
            node.grid_template_columns = RepeatedGridTrack::flex(layout.columns.clamp(1, 256), 1.);
        }
        if layout.absolute {
            node.position_type = PositionType::Absolute;
            node.left = Val::Px(element.spec.offset[0]);
            node.top = Val::Px(element.spec.offset[1]);
        }
    }
    if let Some(width) = element.style.width {
        node.width = Val::Px(width);
    }
    if let Some(height) = element.style.height {
        node.height = Val::Px(height);
    }
    if let Some(padding) = element.style.padding {
        node.padding = UiRect::all(Val::Px(padding));
    }
    // The visual shift rides on the same insets layout already sets, so
    // the anchor's own transform is left alone.
    let [dx, dy] = element.shift();
    if dx != 0. || dy != 0. {
        if node.position_type == PositionType::Absolute {
            if let (Val::Px(x), Val::Px(y)) = (node.left, node.top) {
                node.left = Val::Px(x + dx);
                node.top = Val::Px(y + dy);
            } else if let (Val::Px(x), Val::Px(y)) = (node.margin.left, node.margin.top) {
                node.margin.left = Val::Px(x + dx);
                node.margin.top = Val::Px(y + dy);
            }
        } else {
            node.left = Val::Px(dx);
            node.top = Val::Px(dy);
        }
    }
    if !element.on() {
        node.display = Display::None;
    }
    node
}
fn edges([left, top, right, bottom]: [f32; 4]) -> UiRect {
    UiRect {
        left: Val::Px(left),
        top: Val::Px(top),
        right: Val::Px(right),
        bottom: Val::Px(bottom),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(id: &str, kind: UiKind) -> UiElement {
        UiElement {
            id: id.to_string(),
            kind,
            ..Default::default()
        }
    }

    fn drawn(manager: &mut UiManager) {
        for id in manager.take_pending() {
            // Any entity will do: the tests only care that one is there.
            manager.attach(&id, Entity::from_raw_u32(1).expect("a valid entity"));
        }
    }

    #[test]
    fn canvas_layout_keeps_offsets_and_margins_together() {
        let mut manager = UiManager::default();
        manager.show_widget(UiWidget {
            element: UiElement {
                id: "hud".into(),
                anchor: UiAnchor::TopRight,
                offset: [-20., 15.],
                ..Default::default()
            },
            layout: Some(UiLayout {
                margin: [3., 4., 0., 0.],
                ..Default::default()
            }),
            ..Default::default()
        });
        let node = layout_node(manager.get("hud").unwrap(), false);
        assert_eq!(node.left, Val::Percent(100.));
        assert_eq!(node.margin.left, Val::Px(-17.));
        assert_eq!(node.margin.top, Val::Px(19.));
    }

    #[test]
    fn spacers_do_not_steal_clicks_and_projection_respects_hidden_widgets() {
        let mut manager = UiManager::default();
        manager.show(spec("button", UiKind::Button));
        manager.show(spec("extent", UiKind::Spacer));
        drawn(&mut manager);
        let bounds = |_: &UiNode| Some(Rect::from_center_size(Vec2::ZERO, Vec2::splat(100.)));
        assert_eq!(manager.hit(Vec2::ZERO, bounds).unwrap().spec.id, "button");
        manager.hide("button", false);
        manager.get_mut("button").unwrap().projected = true;
        assert!(!manager.shown(manager.get("button").unwrap()));
    }

    #[test]
    fn re_showing_the_same_element_updates_it_rather_than_making_a_second() {
        let mut manager = UiManager::default();
        assert!(manager.show(spec("hud", UiKind::Label)));
        drawn(&mut manager);
        let mut again = spec("hud", UiKind::Label);
        again.content = "score: 3".to_string();
        // The same kind in the same place: nothing to rebuild.
        assert!(!manager.show(again));
        assert_eq!(manager.senses().len(), 1);
        assert_eq!(manager.get("hud").unwrap().spec.content, "score: 3");
    }

    #[test]
    fn re_showing_an_id_as_another_kind_builds_it_again() {
        let mut manager = UiManager::default();
        manager.show(spec("thing", UiKind::Label));
        drawn(&mut manager);
        assert!(manager.show(spec("thing", UiKind::Button)));
        assert_eq!(manager.senses().len(), 1);
        assert_eq!(manager.get("thing").unwrap().kind, UiKind::Button);
    }

    #[test]
    fn hiding_a_panel_hides_everything_flowing_inside_it() {
        let mut manager = UiManager::default();
        manager.show(spec("menu", UiKind::Panel));
        let mut button = spec("resume", UiKind::Button);
        button.parent = "menu".to_string();
        manager.show(button);
        drawn(&mut manager);

        manager.hide("menu", false);
        assert!(!manager.get("menu").unwrap().visible);
        // The child's own flag is down too, and it reads as hidden either way.
        assert!(!manager.get("resume").unwrap().visible);
    }

    #[test]
    fn a_child_of_a_hidden_panel_reads_as_hidden_even_with_its_own_flag_up() {
        let mut manager = UiManager::default();
        manager.show(spec("menu", UiKind::Panel));
        let mut button = spec("resume", UiKind::Button);
        button.parent = "menu".to_string();
        manager.show(button);
        drawn(&mut manager);

        manager.set("menu", UiProp::Visible, &Evaluated::Bool(false));
        let child = manager.get("resume").unwrap();
        assert!(child.visible);
        assert!(!manager.shown(child));
    }

    #[test]
    fn deleting_a_panel_forgets_its_children_too() {
        let mut manager = UiManager::default();
        manager.show(spec("menu", UiKind::Panel));
        let mut button = spec("resume", UiKind::Button);
        button.parent = "menu".to_string();
        manager.show(button);
        drawn(&mut manager);

        manager.delete("menu");
        assert!(manager.senses().is_empty());
    }

    #[test]
    fn a_click_lands_on_the_topmost_element_under_it() {
        let mut manager = UiManager::default();
        manager.show(spec("under", UiKind::Button));
        manager.show(spec("over", UiKind::Button));
        drawn(&mut manager);

        let everywhere = |_: &UiNode| Some(Rect::new(0.0, 0.0, 100.0, 100.0));
        let hit = manager.hit(Vec2::new(50.0, 50.0), everywhere).unwrap();
        assert_eq!(hit.spec.id, "over");
        // Outside every rectangle, nothing is hit.
        assert!(manager.hit(Vec2::new(500.0, 50.0), everywhere).is_none());
    }

    #[test]
    fn a_hidden_element_is_never_hit() {
        let mut manager = UiManager::default();
        manager.show(spec("button", UiKind::Button));
        drawn(&mut manager);
        manager.hide("button", false);
        let everywhere = |_: &UiNode| Some(Rect::new(0.0, 0.0, 100.0, 100.0));
        assert!(manager.hit(Vec2::new(10.0, 10.0), everywhere).is_none());
    }

    #[test]
    fn only_a_visible_modal_swallows_world_clicks() {
        let mut manager = UiManager::default();
        let mut menu = spec("menu", UiKind::Panel);
        menu.modal = true;
        manager.show(menu);
        drawn(&mut manager);
        assert!(manager.swallows_world_clicks());

        manager.hide("menu", false);
        assert!(!manager.swallows_world_clicks());
    }

    #[test]
    fn hiding_everything_clears_the_keyboard_focus_with_it() {
        let mut manager = UiManager::default();
        manager.show(spec("name", UiKind::Input));
        drawn(&mut manager);
        manager.focus_on(Some("name"));
        assert_eq!(manager.focus(), Some("name"));

        manager.hide("", true);
        assert_eq!(manager.focus(), None);
        assert!(!manager.get("name").unwrap().visible);
    }

    #[test]
    fn a_screen_opens_and_closes_by_its_file_name() {
        let mut manager = UiManager::default();
        let mut document = UiDocument::default();
        for (id, parent) in [("pause", ""), ("resume", "pause"), ("hud", "")] {
            let mut widget = UiWidget::default();
            widget.element.id = id.into();
            widget.element.kind = UiKind::Panel;
            widget.element.parent = parent.into();
            document.widgets.push(widget);
        }
        manager.load(&document);
        manager.set_screens(
            vec![
                ("assets/ui/Pause.blockui".into(), vec!["pause".into()]),
                ("assets/ui/hud.blockui".into(), vec!["hud".into()]),
            ],
            &["pause".to_string()],
        );
        let shown = |m: &UiManager, id: &str| m.shown(m.get(id).unwrap());
        assert!(!shown(&manager, "resume"));
        assert!(shown(&manager, "hud"));
        assert!(manager.open_screen("pause", true));
        // The root carries its children back with it.
        assert!(shown(&manager, "resume"));
        assert!(manager.open_screen("assets/ui/hud.blockui", false));
        assert!(!shown(&manager, "hud"));
        assert!(!manager.open_screen("map", true));
        // Hiding everything then opening a screen brings back its whole tree.
        manager.hide("", true);
        assert!(!shown(&manager, "resume"));
        assert!(manager.open_screen("pause", true));
        assert!(shown(&manager, "resume"));
    }

    #[test]
    fn a_documents_colors_reach_its_own_theme_only() {
        let mut manager = UiManager::default();
        let document = UiDocument {
            theme: UiTheme::Light,
            tokens: blockloom_core::ui::UiTokens {
                panel: Some("#ff0000".into()),
                accent: Some("#00ff00".into()),
                ..Default::default()
            },
            ..UiDocument::default()
        };
        manager.load(&document);
        let palette = manager.palette();
        assert_eq!(
            palette.background(UiTheme::Light, UiKind::Panel, false),
            crate::world::parse_color("#ff0000")
        );
        assert_eq!(
            palette.toggle(UiTheme::Light, true),
            crate::world::parse_color("#00ff00")
        );
        // What it leaves unset, and every other theme, stay built in.
        assert_eq!(palette.text(UiTheme::Light), text_color(UiTheme::Light));
        assert_eq!(
            palette.background(UiTheme::Dark, UiKind::Panel, false),
            background_for(UiTheme::Dark, UiKind::Panel, false)
        );
    }

    #[test]
    fn the_input_holding_the_keyboard_is_redrawn_at_both_ends_of_the_move() {
        let mut manager = UiManager::default();
        manager.show(spec("name", UiKind::Input));
        manager.show(spec("email", UiKind::Input));
        drawn(&mut manager);
        manager.take_dirty();

        manager.focus_on(Some("name"));
        assert_eq!(manager.take_dirty(), vec!["name".to_string()]);
        // The one losing it needs redrawing as much as the one taking it.
        manager.focus_on(Some("email"));
        assert_eq!(
            manager.take_dirty(),
            vec!["name".to_string(), "email".to_string()]
        );
        // Focusing what already has it is no change at all.
        manager.focus_on(Some("email"));
        assert!(manager.take_dirty().is_empty());

        assert_ne!(
            background_for(UiTheme::Dark, UiKind::Input, true),
            background_for(UiTheme::Dark, UiKind::Input, false)
        );
    }

    #[test]
    fn changing_the_theme_redraws_every_element_and_keeps_overrides() {
        let mut manager = UiManager::default();
        manager.show(spec("menu", UiKind::Panel));
        manager.show(spec("go", UiKind::Button));
        drawn(&mut manager);
        manager.take_dirty();
        manager.set("go", UiProp::Background, &Evaluated::Text("#123456".into()));
        manager.take_dirty();

        manager.set_theme(UiTheme::Light);

        assert_eq!(manager.theme(), UiTheme::Light);
        assert_eq!(
            manager.take_dirty(),
            vec!["menu".to_string(), "go".to_string()]
        );
        assert_eq!(
            manager.get("go").unwrap().style.background.as_deref(),
            Some("#123456")
        );
    }

    #[test]
    fn a_scrolled_child_is_not_hit_outside_its_lists_viewport() {
        let mut manager = UiManager::default();
        manager.show(spec("list", UiKind::List));
        let mut child = spec("item", UiKind::Button);
        child.parent = "list".to_string();
        manager.show(child);
        drawn(&mut manager);
        let rect = |node: &UiNode| match node.spec.id.as_str() {
            "list" => Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
            "item" => Some(Rect::new(0.0, 120.0, 100.0, 150.0)),
            _ => None,
        };
        assert!(manager.hit(Vec2::new(50.0, 130.0), rect).is_none());
    }

    #[test]
    fn only_a_text_input_can_hold_the_keyboard() {
        let mut manager = UiManager::default();
        manager.show(spec("go", UiKind::Button));
        manager.show(spec("name", UiKind::Input));
        drawn(&mut manager);

        manager.focus_on(Some("go"));
        assert_eq!(manager.focus(), None);
        manager.focus_on(Some("name"));
        assert_eq!(manager.focus(), Some("name"));
        manager.focus_on(None);
        assert_eq!(manager.focus(), None);
    }

    #[test]
    fn an_anchor_puts_a_box_against_the_edge_it_names() {
        let top_left = anchoring(UiAnchor::TopLeft, [10.0, 20.0]);
        assert_eq!(top_left.left, Val::Percent(0.0));
        assert_eq!(top_left.top, Val::Percent(0.0));
        assert_eq!(top_left.margin.left, Val::Px(10.0));
        assert_eq!(top_left.margin.top, Val::Px(20.0));
        // Nothing of its own size comes off in the corner it is already in.
        assert_eq!(top_left.self_shift, Val2::percent(0.0, 0.0));

        // Bottom-right sits the element's own far corner on the window's.
        let bottom_right = anchoring(UiAnchor::BottomRight, [0.0, 0.0]);
        assert_eq!(bottom_right.left, Val::Percent(100.0));
        assert_eq!(bottom_right.top, Val::Percent(100.0));
        assert_eq!(bottom_right.self_shift, Val2::percent(-100.0, -100.0));

        let centre = anchoring(UiAnchor::Center, [0.0, 0.0]);
        assert_eq!(centre.left, Val::Percent(50.0));
        assert_eq!(centre.self_shift, Val2::percent(-50.0, -50.0));
    }

    #[test]
    fn a_change_is_only_reported_when_the_value_really_moved() {
        let mut manager = UiManager::default();
        let mut slider = spec("volume", UiKind::Slider);
        slider.range = [0.0, 10.0];
        slider.value = Evaluated::Number(5.0);
        manager.show(slider);
        drawn(&mut manager);

        assert_eq!(manager.changed("volume", Evaluated::Number(5.0)), None);
        assert_eq!(
            manager.changed("volume", Evaluated::Number(7.0)),
            Some(Evaluated::Number(7.0))
        );
        // A label has nothing a person can change.
        manager.show(spec("hud", UiKind::Label));
        assert_eq!(manager.changed("hud", Evaluated::Text("x".into())), None);
    }

    #[test]
    fn a_drag_maps_onto_the_sliders_own_ends_and_stops_there() {
        let mut manager = UiManager::default();
        let mut slider = spec("volume", UiKind::Slider);
        slider.range = [20.0, 40.0];
        manager.show(slider);
        drawn(&mut manager);
        let range = manager.get("volume").unwrap().range;

        assert_eq!(slider_at(range, 0.0, 0.0), 20.0);
        assert_eq!(slider_at(range, 0.0, 0.5), 30.0);
        assert_eq!(slider_at(range, 0.0, 2.0), 40.0);
        assert_eq!(slider_at(range, 0.0, -1.0), 20.0);
    }

    #[test]
    fn a_slider_with_a_step_only_stops_where_the_step_says() {
        let mut manager = UiManager::default();
        let mut slider = spec("volume", UiKind::Slider);
        slider.range = [0.0, 10.0];
        manager.show(slider);
        drawn(&mut manager);
        manager.set("volume", UiProp::Step, &Evaluated::Number(5.0));

        let node = manager.get("volume").unwrap();
        assert_eq!(slider_at(node.range, node.step(), 0.3), 5.0);
        assert_eq!(slider_at(node.range, node.step(), 0.9), 10.0);
        // A number written straight in lands on the step too.
        manager.set("volume", UiProp::Value, &Evaluated::Number(7.4));
        assert_eq!(manager.get("volume").unwrap().value, Evaluated::Number(5.0));
        // A drag that stays inside one stop has moved nothing, so nothing
        // is reported; one that crosses into the next reports it once.
        assert_eq!(manager.changed("volume", Evaluated::Number(6.0)), None);
        assert_eq!(
            manager.changed("volume", Evaluated::Number(8.0)),
            Some(Evaluated::Number(10.0))
        );
        assert_eq!(manager.changed("volume", Evaluated::Number(8.9)), None);
    }

    #[test]
    fn writing_a_step_moves_a_knob_already_standing_between_two() {
        let mut manager = UiManager::default();
        let mut slider = spec("volume", UiKind::Slider);
        slider.range = [0.0, 10.0];
        slider.value = Evaluated::Number(7.4);
        manager.show(slider);
        drawn(&mut manager);
        assert_eq!(manager.get("volume").unwrap().value, Evaluated::Number(7.4));

        manager.set("volume", UiProp::Step, &Evaluated::Number(5.0));
        assert_eq!(manager.get("volume").unwrap().value, Evaluated::Number(5.0));
    }

    #[test]
    fn an_inputs_rules_are_written_by_name_and_survive_a_re_show() {
        let mut manager = UiManager::default();
        manager.show(spec("name", UiKind::Input));
        drawn(&mut manager);
        manager.set("name", UiProp::Allow, &Evaluated::Text("Digits".into()));
        manager.set("name", UiProp::MaxLength, &Evaluated::Number(4.0));

        // A HUD strand showing the same field again keeps them: no `show`
        // row spells either one, so a re-show has nothing to say about them.
        manager.show(spec("name", UiKind::Input));
        let node = manager.get("name").unwrap();
        assert_eq!(node.allow(), UiAllow::Digits);
        assert_eq!(node.max_length(), 4);
    }

    #[test]
    fn what_the_reporters_read_is_every_element_the_blocks_have_made() {
        let mut manager = UiManager::default();
        manager.show(spec("menu", UiKind::Panel));
        let mut label = spec("hint", UiKind::Label);
        label.parent = "menu".to_string();
        label.content = "Paused".to_string();
        manager.show(label);
        drawn(&mut manager);

        let senses = manager.senses();
        assert_eq!(senses["hint"].text, "Paused");
        assert!(senses["hint"].shown);

        // A hidden panel takes its children off the screen without
        // forgetting them: still sensed, no longer shown.
        manager.hide("menu", false);
        let senses = manager.senses();
        assert_eq!(senses.len(), 2);
        assert!(!senses["hint"].shown);
    }

    #[test]
    fn an_empty_input_shows_its_placeholder_and_a_typed_one_shows_the_typing() {
        let mut manager = UiManager::default();
        let mut input = spec("name", UiKind::Input);
        input.content = "your name".to_string();
        manager.show(input);
        drawn(&mut manager);

        assert_eq!(text_of(manager.get("name").unwrap()), "your name");
        manager.changed("name", Evaluated::Text("Ada".to_string()));
        assert_eq!(text_of(manager.get("name").unwrap()), "Ada");
    }
    #[test]
    fn a_viewport_picks_a_widgets_variant_and_gives_it_back() {
        let document: UiDocument = serde_json::from_value(serde_json::json!({"widgets": [{
            "element": {"id": "menu", "kind": "Panel"},
            "layout": {"width": {"Px": 300.0}},
            "variants": [
                {"when": {"max_width": 600.0}, "layout": {"width": {"Percent": 100.0}}},
                {"when": {"min_width": 1200.0}, "visible": false}
            ]
        }]}))
        .unwrap();
        let mut manager = UiManager::default();
        manager.load(&document);
        let width = |m: &UiManager| m.get("menu").unwrap().layout.as_ref().map(|l| l.width);
        manager.apply_variants(400., 800.);
        assert_eq!(
            width(&manager),
            Some(blockloom_core::ui::UiLength::Percent(100.))
        );
        manager.apply_variants(900., 800.);
        assert_eq!(
            width(&manager),
            Some(blockloom_core::ui::UiLength::Px(300.))
        );
        assert!(manager.get("menu").unwrap().visible);
        manager.apply_variants(1600., 800.);
        assert!(!manager.get("menu").unwrap().visible);
        // Leaving the variant that hid it brings it back.
        manager.apply_variants(900., 800.);
        assert!(manager.get("menu").unwrap().visible);
        // Nothing changes while the same variant stays in force.
        manager.get_mut("menu").unwrap().dirty = false;
        manager.apply_variants(950., 800.);
        assert!(!manager.get("menu").unwrap().dirty);
    }
    #[test]
    fn a_played_animation_drives_properties_then_ends_or_loops() {
        let document: UiDocument = serde_json::from_value(serde_json::json!({
            "widgets": [{"element": {"id": "bar", "kind": "Panel"}}],
            "animations": {
                "grow": {"duration": 2.0, "tracks": [{"widget": "bar", "property": "Width",
                    "keys": [{"time": 0.0, "value": 100.0}, {"time": 2.0, "value": 200.0}]}]},
                "blink": {"duration": 1.0, "looping": true, "tracks": [{"widget": "bar", "property": "Height",
                    "keys": [{"time": 0.0, "value": 0.0}, {"time": 1.0, "value": 10.0}]}]}
            }
        }))
        .unwrap();
        let mut manager = UiManager::default();
        manager.load(&document);
        manager.play_animation("missing");
        assert!(!manager.animating());
        manager.play_animation("grow");
        manager.step_animations(1.0);
        assert_eq!(manager.get("bar").unwrap().style.width, Some(150.));
        manager.step_animations(5.0);
        assert_eq!(manager.get("bar").unwrap().style.width, Some(200.));
        assert!(!manager.animating());
        manager.play_animation("blink");
        manager.step_animations(1.25);
        assert_eq!(manager.get("bar").unwrap().style.height, Some(2.5));
        assert!(manager.animating());
        manager.stop_animation("blink");
        assert!(!manager.animating());
    }
    #[test]
    fn fx_shifts_without_touching_the_anchor_and_fades_down_the_tree() {
        let document: UiDocument = serde_json::from_value(serde_json::json!({
            "widgets": [
                {"element": {"id": "hud", "kind": "Panel", "anchor": "TopRight", "offset": [-20, 15]},
                 "fx": {"opacity": 0.5, "offset": [4, 6], "rotation": 30}},
                {"element": {"id": "row", "kind": "Label", "parent": "hud"}},
                {"element": {"id": "free", "kind": "Panel", "offset": [10, 10]},
                 "layout": {"absolute": true}, "fx": {"offset": [1, 2]}}
            ],
            "animations": {
                "fade": {"duration": 1.0, "tracks": [{"widget": "hud", "property": "Opacity",
                    "keys": [{"time": 0.0, "value": 1.0}, {"time": 1.0, "value": 0.0}]},
                    {"widget": "hud", "property": "Rotation",
                    "keys": [{"time": 0.0, "value": 0.0}, {"time": 1.0, "value": 90.0}]}]}
            }
        }))
        .unwrap();
        let mut manager = UiManager::default();
        manager.load(&document);
        // An anchored element moves through its margin, so the self shift stays.
        let hud = layout_node(manager.get("hud").unwrap(), false);
        assert_eq!(hud.left, Val::Percent(100.));
        assert_eq!(hud.margin.left, Val::Px(-16.));
        assert_eq!(hud.margin.top, Val::Px(21.));
        // An absolute one through its insets; a flow child gets relative ones.
        let free = layout_node(manager.get("free").unwrap(), false);
        assert_eq!((free.left, free.top), (Val::Px(11.), Val::Px(12.)));
        let row = layout_node(manager.get("row").unwrap(), false);
        assert_eq!((row.left, row.top), (Val::Auto, Val::Auto));
        // Opacity multiplies down the tree.
        assert_eq!(manager.opacity_of("row"), 0.5);
        manager.play_animation("fade");
        manager.step_animations(0.75);
        assert_eq!(manager.opacity_of("row"), 0.25);
        assert_eq!(manager.get("hud").unwrap().fx.rotation, 67.5);
        // A fade repaints the children, and rotation waits for a drawn entity.
        manager.get_mut("row").unwrap().dirty = false;
        manager.set("hud", UiProp::Opacity, &Evaluated::Number(0.25));
        assert!(manager.get("row").unwrap().dirty);
        assert!(manager.fx_pending().is_empty());
        drawn(&mut manager);
        assert!(
            manager
                .fx_pending()
                .iter()
                .any(|(id, _, deg)| id == "hud" && *deg == 67.5)
        );
        manager.fx_done("hud");
        assert!(manager.fx_pending().iter().all(|(id, ..)| id != "hud"));
    }

    #[test]
    fn a_click_puts_the_caret_on_a_character_and_a_composition_holds_it() {
        let mut manager = UiManager::default();
        manager.show(UiElement {
            id: "name".into(),
            kind: UiKind::Input,
            value: Evaluated::Text("héllo".into()),
            ..Default::default()
        });
        drawn(&mut manager);
        manager.focus_on(Some("name"));
        // Byte 3 is the start of the first l; a drag then extends from there.
        manager.place_caret("name", 3, false);
        assert_eq!(manager.get("name").unwrap().caret.at, 2);
        manager.place_caret("name", 6, true);
        assert_eq!(manager.get("name").unwrap().caret.selection(), Some((2, 5)));
        manager.place_caret("name", 0, false);
        assert_eq!(manager.get("name").unwrap().caret.selection(), None);
        manager.get_mut("name").unwrap().preedit = "ni".into();
        manager.place_caret("name", 6, false);
        assert_eq!(manager.get("name").unwrap().caret.at, 0);
    }
}
