//! A screen as it runs: every widget's live state, built from a UI v2 tree,
//! with the property writes, visibility rules, collections and paint states
//! the player applies. Nothing here draws; [`Screen::lay_out`] hands the
//! widgets to the layout and a painter reads the rest.

use crate::layout::{Frame, Interface, Viewport};
use crate::paint::Palette;
use crate::widget::{TEXT_SIZE, Widget};
use blockloom_core::ui::{
    ShownText, TextCaret, UiAccess, UiAllow, UiAnchor, UiBinding, UiDocument, UiElement, UiFx,
    UiKind, UiLayout, UiLength, UiPaint, UiProp, UiScale, UiStyles, UiTheme, UiTouch,
    UiTouchControl, UiWidget,
};
use blockloom_core::ui_tree::UiScreen;
use blockloom_core::value::Evaluated;
use std::collections::HashMap;

/// What `set` blocks have written over a widget's defaults. Each is `None`
/// until somebody says otherwise, so the active theme shows through.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overrides {
    pub text: Option<String>,
    pub text_color: Option<String>,
    pub text_size: Option<f32>,
    pub background: Option<String>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub corner_radius: Option<f32>,
    pub padding: Option<f32>,
    /// A slider's granularity and a text input's two rules. They live here
    /// rather than on the spec because no `show` row spells them.
    pub step: Option<f32>,
    pub allow: Option<UiAllow>,
    pub max_length: Option<usize>,
}

/// One widget's live state.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub kind: UiKind,
    /// The widget this one flows inside, or empty for the screen.
    pub parent: String,
    pub modal: bool,
    pub visible: bool,
    /// False while the world actor it follows is off camera.
    pub projected: bool,
    /// False while it is a tab page its tabs are not showing.
    pub tab_active: bool,
    pub range: [f32; 2],
    pub value: Evaluated,
    /// What the last `show` asked for.
    pub spec: UiElement,
    pub style: Overrides,
    pub layout: Option<UiLayout>,
    pub styles: UiStyles,
    pub bindings: Vec<UiBinding>,
    pub items: Vec<String>,
    pub scroll: f32,
    pub enabled: bool,
    pub theme: Option<UiTheme>,
    pub tooltip: String,
    pub world_actor: String,
    pub scroll_target: String,
    pub tab_index: Option<usize>,
    pub hovered: bool,
    pub pressed: bool,
    pub transition: f32,
    /// The items a collection has rows for, and whether they need redoing.
    pub collection_range: Option<(usize, usize)>,
    pub collection_dirty: bool,
    /// A select's list is open.
    pub expanded: bool,
    pub caret: TextCaret,
    pub preedit: String,
    /// The responsive variant in force, by index.
    pub variant: Option<usize>,
    pub fx: UiFx,
    /// What a screen reader hears of it, as authored.
    pub access: UiAccess,
    /// What fingers on it drive.
    pub touch: UiTouch,
    /// False while a touch-only widget waits for a player using touch.
    pub touch_ready: bool,
    /// A finger is on this touch control.
    pub touched: bool,
    /// How far a finger pushes it, as a stick's knob, in canvas pixels.
    pub push: [f32; 2],
}

impl Node {
    fn new(spec: UiElement) -> Self {
        Self {
            kind: spec.kind,
            parent: spec.parent.clone(),
            modal: spec.modal,
            visible: true,
            projected: true,
            tab_active: true,
            range: spec.range,
            value: spec.value.clone(),
            spec,
            style: Overrides::default(),
            layout: None,
            styles: UiStyles::default(),
            bindings: vec![],
            items: vec![],
            scroll: 0.,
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
            access: UiAccess::default(),
            touch: UiTouch::default(),
            touch_ready: true,
            touched: false,
            push: [0.; 2],
        }
    }

    /// Whether nothing of its own keeps it off the screen.
    pub fn on(&self) -> bool {
        self.visible && self.projected && self.tab_active && self.touch_ready
    }

    pub fn step(&self) -> f32 {
        self.style.step.unwrap_or(0.)
    }

    pub fn allow(&self) -> UiAllow {
        self.style.allow.unwrap_or_default()
    }

    pub fn max_length(&self) -> usize {
        self.style.max_length.unwrap_or(0)
    }

    /// What it shows as its own words: a label's text, a button's caption,
    /// an input's typed text or its placeholder while empty, a select's pick.
    pub fn text(&self) -> String {
        let written = self.style.text.clone();
        match self.kind {
            UiKind::Input => {
                let typed = self.value.as_text();
                if typed.is_empty() {
                    written.unwrap_or_else(|| self.spec.content.clone())
                } else {
                    typed
                }
            }
            UiKind::Select => self
                .value
                .as_number()
                .ok()
                .and_then(|v| (v as usize).checked_sub(1))
                .and_then(|i| self.items.get(i))
                .cloned()
                .unwrap_or_else(|| self.spec.content.clone()),
            UiKind::Slider => String::new(),
            _ => written.unwrap_or_else(|| self.spec.content.clone()),
        }
    }

    /// A focused input's text with its composition spliced in, and where its
    /// caret and selection fall.
    pub fn shown_input(&self, focused: bool) -> Option<ShownText> {
        (focused && self.kind == UiKind::Input)
            .then(|| self.caret.compose(&self.value.as_text(), &self.preedit))
    }

    /// What it draws as its words.
    pub fn display_text(&self, focused: bool) -> String {
        self.shown_input(focused)
            .map_or_else(|| self.text(), |shown| shown.text)
    }

    /// A value as this widget would keep it: snapped to its range and step,
    /// or clamped to its items.
    pub fn settled(&self, value: &Evaluated) -> Evaluated {
        let next = UiElement::initial_value(self.kind, value);
        if self.kind.selectable() {
            return Evaluated::Number(
                next.as_number()
                    .unwrap_or(0.)
                    .round()
                    .clamp(0., self.items.len() as f64),
            );
        }
        if !matches!(
            self.kind,
            UiKind::Slider | UiKind::Scrollbar | UiKind::Progress | UiKind::RadialProgress
        ) {
            return next;
        }
        Evaluated::Number(blockloom_core::ui::snap(
            self.range,
            self.step(),
            next.as_number().unwrap_or(0.),
        ))
    }
}

/// Every widget on a screen, in the order they were made: the order they
/// are laid out in and the reverse of the order a click is tested in.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    palette: Palette,
    order: Vec<String>,
    nodes: HashMap<String, Node>,
    focus: Option<String>,
    theme: UiTheme,
    /// The widget the D-pad or keyboard is on, if any.
    pub navigation: Option<String>,
    document: UiDocument,
    deferred_styles: HashMap<String, String>,
    /// Two-way bindings a person's change has to write back.
    pub binding_writes: Vec<(UiBinding, Evaluated)>,
    /// The document animations running, by name, and how far in.
    pub(crate) playing: Vec<(String, f32)>,
    /// The person's text size, 1 to 2 times what the screen asks for; 0
    /// until set, which is 1.
    text_scale: f32,
}

impl Screen {
    pub fn new(screen: &UiScreen) -> Result<Self, String> {
        let mut out = Self::default();
        out.load(&screen.lower()?);
        Ok(out)
    }

    /// Starts over from a lowered document.
    pub fn load(&mut self, document: &UiDocument) {
        self.clear();
        self.document = document.clone();
        self.palette = Palette::new(document.theme, document.tokens.clone());
        self.theme = document.theme;
        for widget in &document.widgets {
            self.show_widget(widget.clone());
        }
    }

    pub fn document(&self) -> &UiDocument {
        &self.document
    }

    /// How much larger the person wants text: 1 to 2.
    pub fn text_scale(&self) -> f32 {
        if self.text_scale > 0. {
            self.text_scale
        } else {
            1.
        }
    }

    /// Sets the person's text size, kept between 100% and 200%. Answers
    /// whether it changed.
    pub fn set_text_scale(&mut self, scale: f32) -> bool {
        let scale = if scale.is_finite() {
            scale.clamp(1., 2.)
        } else {
            1.
        };
        let changed = scale != self.text_scale();
        self.text_scale = scale;
        changed
    }

    pub fn ids(&self) -> &[String] {
        &self.order
    }

    pub fn get(&self, id: &str) -> Option<&Node> {
        self.nodes.get(id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Node> {
        self.nodes.get_mut(id)
    }

    pub fn focus(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    pub fn theme(&self) -> UiTheme {
        self.theme
    }

    pub fn set_theme(&mut self, theme: UiTheme) {
        self.theme = theme;
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// The theme a widget is drawn in: its own, else the screen's.
    pub fn theme_of(&self, node: &Node) -> UiTheme {
        node.theme.unwrap_or(self.theme)
    }

    /// Forgets everything.
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.order.clear();
        self.deferred_styles.clear();
        self.focus = None;
        self.theme = UiTheme::default();
        self.navigation = None;
        self.binding_writes.clear();
    }

    /// Makes an authored widget, with its class's styles under its own.
    pub fn show_widget(&mut self, mut widget: UiWidget) {
        widget.element.value = UiElement::initial_value(widget.element.kind, &widget.element.value);
        let id = widget.element.id.clone();
        self.show(widget.element);
        let base = self
            .document
            .styles
            .get(&widget.class)
            .cloned()
            .unwrap_or_default();
        if let Some(n) = self.nodes.get_mut(&id) {
            n.layout = widget.layout;
            n.styles = UiStyles {
                normal: widget.style.normal.over(&base.normal),
                hover: widget.style.hover.over(&base.hover),
                pressed: widget.style.pressed.over(&base.pressed),
                disabled: widget.style.disabled.over(&base.disabled),
                focused: widget.style.focused.over(&base.focused),
            };
            n.bindings = widget.bindings;
            n.items = widget.items;
            n.tooltip = widget.tooltip;
            n.world_actor = widget.world_actor;
            n.scroll_target = widget.scroll_target;
            n.tab_index = widget.tab_index;
            n.transition = widget.transition.max(0.);
            n.fx = widget.fx;
            n.access = widget.access;
            n.touch = widget.touch;
        }
    }

    /// Makes the widget `spec` names, or updates the one already there. A
    /// spec that would make a widget its own ancestor is ignored. Answers
    /// true when the widget is new, or changed kind or parent.
    pub fn show(&mut self, spec: UiElement) -> bool {
        let id = spec.id.clone();
        if id.is_empty() || self.subtree(&id).contains(&spec.parent) {
            return false;
        }
        match self.nodes.get_mut(&id) {
            Some(node) if node.kind == spec.kind && node.parent == spec.parent => {
                // The same widget again: only its own value is left alone,
                // since a person may have moved it since.
                if node.spec == spec && node.visible {
                    return false;
                }
                node.modal = spec.modal;
                node.visible = true;
                node.range = spec.range;
                node.spec = spec;
                false
            }
            existing => {
                if existing.is_none() {
                    self.order.push(id.clone());
                }
                let mut node = Node::new(spec);
                if let Some(style) = self.deferred_styles.remove(&id)
                    && let Ok(parsed) = serde_json::from_str::<UiStyles>(&style)
                {
                    node.styles = parsed;
                }
                self.nodes.insert(id, node);
                true
            }
        }
    }

    /// Keeps a style write for a widget not shown yet.
    pub fn defer_style(&mut self, id: &str, style: &str) {
        self.deferred_styles
            .insert(id.to_string(), style.to_string());
    }

    /// Takes a widget and its children off the screen without forgetting
    /// them. `all` hides every top-level widget and drops the keyboard.
    pub fn hide(&mut self, id: &str, all: bool) {
        if all {
            let roots: Vec<String> = self
                .nodes
                .iter()
                .filter(|(_, n)| n.parent.is_empty() || !self.nodes.contains_key(&n.parent))
                .map(|(id, _)| id.clone())
                .collect();
            for id in roots {
                if let Some(node) = self.nodes.get_mut(&id) {
                    node.visible = false;
                }
            }
            self.focus = None;
            return;
        }
        for id in self.subtree(id) {
            if let Some(node) = self.nodes.get_mut(&id) {
                node.visible = false;
            }
            if self.focus.as_deref() == Some(id.as_str()) {
                self.focus = None;
            }
        }
    }

    /// Forgets a widget and its children.
    pub fn delete(&mut self, id: &str) {
        for id in self.subtree(id) {
            self.nodes.remove(&id);
            self.order.retain(|other| other != &id);
            if self.focus.as_deref() == Some(id.as_str()) {
                self.focus = None;
            }
            if self.navigation.as_deref() == Some(id.as_str()) {
                self.navigation = None;
            }
        }
    }

    /// A widget and everything inside it, parents first.
    pub fn subtree(&self, id: &str) -> Vec<String> {
        let mut found = vec![id.to_string()];
        let mut index = 0;
        while index < found.len() {
            let parent = found[index].clone();
            for candidate in &self.order {
                if self
                    .nodes
                    .get(candidate)
                    .is_some_and(|n| n.parent == parent)
                    && !found.contains(candidate)
                {
                    found.push(candidate.clone());
                }
            }
            index += 1;
        }
        found
    }

    /// A widget and its ancestors up to the first modal one, which is how
    /// far an event travels.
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

    /// Shows the touch-only widgets while touch is `in_use`, or hides them.
    /// Answers whether any changed.
    pub fn show_touch_only(&mut self, in_use: bool) -> bool {
        let mut moved = false;
        for node in self.nodes.values_mut() {
            let ready = in_use || !node.touch.touch_only;
            moved |= node.touch_ready != ready;
            node.touch_ready = ready;
        }
        moved
    }

    /// Whether a widget and every ancestor of it is visible.
    pub fn shown(&self, node: &Node) -> bool {
        if !node.on() {
            return false;
        }
        let mut parent = node.parent.as_str();
        for _ in 0..=self.order.len() {
            if parent.is_empty() {
                break;
            }
            let Some(above) = self.nodes.get(parent) else {
                return true;
            };
            if !above.on() {
                return false;
            }
            parent = &above.parent;
        }
        true
    }

    pub fn shown_id(&self, id: &str) -> bool {
        self.nodes.get(id).is_some_and(|n| self.shown(n))
    }

    /// The topmost visible modal widget, which keeps input to itself.
    pub fn modal(&self) -> Option<&str> {
        self.order
            .iter()
            .rev()
            .find(|id| {
                self.nodes
                    .get(*id)
                    .is_some_and(|n| n.modal && self.shown(n))
            })
            .map(String::as_str)
    }

    /// Whether a click anywhere should be kept from the world.
    pub fn swallows_world_clicks(&self) -> bool {
        self.nodes.values().any(|n| n.modal && self.shown(n))
    }

    /// The paint state a widget is in now, over its normal paint, with what
    /// `set` blocks wrote on top.
    pub fn paint(&self, node: &Node) -> UiPaint {
        let state = if !node.enabled {
            &node.styles.disabled
        } else if node.pressed || node.touched {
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
        let scale = self.text_scale();
        if scale != 1. {
            paint.text_size = Some(paint.text_size.unwrap_or(TEXT_SIZE) * scale);
        }
        paint.radius = node.style.corner_radius.or(paint.radius);
        paint
    }

    /// An widget's opacity times each ancestor's.
    pub fn opacity_of(&self, id: &str) -> f32 {
        let mut opacity = 1.;
        let mut current = self.nodes.get(id);
        for _ in 0..self.order.len() {
            let Some(node) = current else { break };
            opacity *= node.fx.opacity;
            // A control with no pressed look of its own still answers.
            if (node.pressed || node.touched)
                && node.touch.control != UiTouchControl::None
                && node.styles.pressed == UiPaint::default()
            {
                opacity *= 0.6;
            }
            current = self.nodes.get(&node.parent);
        }
        opacity
    }

    /// The scrolling list a widget sits in, or the widget itself.
    pub fn scroll_owner(&self, id: &str) -> Option<&Node> {
        let mut node = self.nodes.get(id)?;
        for _ in 0..=self.order.len() {
            if node.kind.scrollable() {
                return Some(node);
            }
            if node.parent.is_empty() {
                return None;
            }
            node = self.nodes.get(&node.parent)?;
        }
        None
    }

    /// Puts each authored widget's responsive variant for a canvas this size
    /// in force. Visibility is written only by a variant that sets it, and
    /// given back when one that did stops applying.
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
        }
    }

    /// Writes one property. False when there is no such widget.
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
        let Some(node) = self.nodes.get_mut(id) else {
            return false;
        };
        let number = |value: &Evaluated| value.as_number().unwrap_or(0.) as f32;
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
                }
            }
            UiProp::Items => {
                if let Ok(items) = serde_json::from_str::<Vec<String>>(&value.as_text()) {
                    node.items = items;
                    node.collection_dirty = true;
                    node.value = Evaluated::Number(0.);
                }
            }
            UiProp::Scroll => node.scroll = number(value).max(0.),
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
                node.visible = value.as_bool();
                if !node.visible && self.focus.as_deref() == Some(id) {
                    self.focus = None;
                }
            }
            UiProp::Modal => node.modal = value.as_bool(),
            UiProp::Min => {
                node.range[0] = number(value);
                node.value = node.settled(&node.value);
            }
            UiProp::Max => {
                node.range[1] = number(value);
                node.value = node.settled(&node.value);
            }
            UiProp::Step => {
                node.style.step = Some(number(value).max(0.));
                node.value = node.settled(&node.value);
            }
            UiProp::Value => {
                let next = node.settled(value);
                if node.value != next {
                    node.value = next;
                    node.collection_dirty = true;
                }
            }
            UiProp::Allow => node.style.allow = Some(UiAllow::from_name(&value.as_text())),
            UiProp::MaxLength => node.style.max_length = Some(number(value).max(0.) as usize),
            UiProp::Text => node.style.text = Some(value.as_text()),
            UiProp::TextColor => node.style.text_color = Some(value.as_text()),
            UiProp::TextSize => node.style.text_size = Some(number(value).max(1.)),
            UiProp::Background => node.style.background = Some(value.as_text()),
            UiProp::Width => node.style.width = Some(number(value)),
            UiProp::Height => node.style.height = Some(number(value)),
            UiProp::CornerRadius => node.style.corner_radius = Some(number(value).max(0.)),
            UiProp::Padding => node.style.padding = Some(number(value).max(0.)),
            UiProp::Opacity => node.fx.opacity = number(value).clamp(0., 1.),
            UiProp::OffsetX => node.fx.offset[0] = number(value),
            UiProp::OffsetY => node.fx.offset[1] = number(value),
            UiProp::Rotation => node.fx.rotation = number(value),
        }
        true
    }

    /// Records what a person just did to an input and answers what it is
    /// now, or nothing when it didn't change.
    pub fn changed(&mut self, id: &str, value: Evaluated) -> Option<Evaluated> {
        let node = self.nodes.get_mut(id)?;
        if !node.kind.is_input() {
            return None;
        }
        let next = node.settled(&value);
        if next == node.value {
            return None;
        }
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
        let target = node.scroll_target.clone();
        if !target.is_empty() {
            self.set(&target, UiProp::Scroll, &next);
        }
        Some(next)
    }

    /// Gives the keyboard to a shown, enabled text input, or takes it back.
    pub fn focus_on(&mut self, id: Option<&str>) {
        let next = id
            .filter(|id| {
                self.nodes
                    .get(*id)
                    .is_some_and(|n| n.kind == UiKind::Input && n.enabled && self.shown(n))
            })
            .map(str::to_string);
        if next == self.focus {
            return;
        }
        if let Some(node) = next.as_ref().and_then(|id| self.nodes.get_mut(id)) {
            node.caret = TextCaret::end_of(&node.value.as_text());
            node.preedit.clear();
        }
        self.focus = next;
    }

    /// Brings the derived widgets up to date: which tab pages show, what a
    /// scrollbar tied to a list spans, and the pooled rows of every list,
    /// select and tab strip. `height_of` is a widget's laid-out height in
    /// logical pixels, when it has been laid out. Answers whether anything
    /// that changes the layout moved.
    pub fn settle(&mut self, height_of: impl Fn(&str) -> Option<f32>) -> bool {
        let mut moved = false;
        for id in self.order.clone() {
            let node = &self.nodes[&id];
            if let Some(index) = node.tab_index {
                let active = self.nodes.get(&node.parent).is_some_and(|parent| {
                    parent.kind == UiKind::Tabs && parent.value.as_number() == Ok(index as f64)
                });
                let node = self.nodes.get_mut(&id).unwrap();
                moved |= node.tab_active != active;
                node.tab_active = active;
            }
            let target = self.nodes[&id].scroll_target.clone();
            if let Some(owner) = self.nodes.get(&target) {
                let height = owner.layout.as_ref().map_or(32., |l| l.row_height);
                let viewport = height_of(&target).unwrap_or(owner.spec.size[1].max(240.));
                let range = [0., (owner.items.len() as f32 * height - viewport).max(0.)];
                let value = Evaluated::Number(owner.scroll.clamp(0., range[1]) as f64);
                let node = self.nodes.get_mut(&id).unwrap();
                node.range = range;
                node.value = value;
            }
        }
        let lists: Vec<String> = self
            .order
            .iter()
            .filter(|id| self.nodes[*id].kind.selectable())
            .cloned()
            .collect();
        for id in lists {
            moved |= self.pool_rows(&id, &height_of);
        }
        moved
    }

    /// Makes the rows a collection shows and drops the ones it doesn't.
    fn pool_rows(&mut self, id: &str, height_of: &impl Fn(&str) -> Option<f32>) -> bool {
        let n = &self.nodes[id];
        let height = n.layout.as_ref().map_or(32., |l| l.row_height).max(1.);
        let viewport = height_of(id).unwrap_or(n.style.height.unwrap_or(n.spec.size[1]).max(240.));
        let max_scroll = (n.items.len() as f32 * height - viewport).max(0.);
        let scroll = n.scroll.min(max_scroll);
        let range = if n.kind == UiKind::Select && !n.expanded {
            0..0
        } else if matches!(n.kind, UiKind::Tabs | UiKind::Select) {
            0..n.items.len()
        } else {
            blockloom_core::ui::visible_rows(n.items.len(), scroll, viewport, height)
        };
        let span = (range.start, range.end);
        if !n.collection_dirty && n.collection_range == Some(span) {
            self.nodes.get_mut(id).unwrap().scroll = scroll;
            return false;
        }
        let (kind, total, theme) = (n.kind, n.items.len(), n.theme);
        let selected = n.value.as_number().unwrap_or(0.) as usize;
        let mut row_style = n.styles.clone();
        row_style.normal.background = None;
        let items: Vec<String> = range.clone().map(|i| n.items[i].clone()).collect();
        let count = range.len();
        let node = self.nodes.get_mut(id).unwrap();
        node.collection_range = Some(span);
        node.collection_dirty = false;
        node.scroll = scroll;
        for (pool, index) in range.enumerate() {
            let row_id = format!("{id}::row:{pool}");
            self.show(UiElement {
                id: row_id.clone(),
                kind: UiKind::Button,
                content: items[pool].clone(),
                parent: id.to_string(),
                anchor: UiAnchor::TopLeft,
                offset: [
                    0.,
                    (index + usize::from(kind == UiKind::Select)) as f32 * height,
                ],
                size: [0., height],
                ..Default::default()
            });
            let row = self.nodes.get_mut(&row_id).unwrap();
            row.layout = Some(UiLayout {
                absolute: kind != UiKind::Tabs,
                width: if kind == UiKind::Tabs {
                    UiLength::Auto
                } else {
                    UiLength::Percent(100.)
                },
                ..Default::default()
            });
            row.value = Evaluated::Number((index + 1) as f64);
            let mut style = row_style.clone();
            if selected == index + 1 {
                style.normal = style.focused.over(&style.normal);
                style.normal.background.get_or_insert("#355882".into());
            }
            row.styles = style;
            row.theme = theme;
        }
        let prefix = format!("{id}::row:");
        let stale: Vec<String> = self
            .order
            .iter()
            .filter(|key| {
                key.strip_prefix(&prefix)
                    .and_then(|pool| pool.parse::<usize>().ok())
                    .is_some_and(|pool| pool >= count)
            })
            .cloned()
            .collect();
        for key in stale {
            self.delete(&key);
        }
        if kind == UiKind::ListView {
            self.show(UiElement {
                id: format!("{id}::extent"),
                parent: id.to_string(),
                kind: UiKind::Spacer,
                size: [1., total as f32 * height],
                ..Default::default()
            });
        }
        true
    }

    /// The widgets as the layout takes them.
    pub fn widgets(&self) -> Vec<Widget> {
        let focused = self.focus().unwrap_or_default();
        self.order
            .iter()
            .map(|id| {
                let node = &self.nodes[id];
                let paint = self.paint(node);
                Widget {
                    id: id.clone(),
                    parent: node.parent.clone(),
                    kind: node.kind,
                    anchor: node.spec.anchor,
                    offset: node.spec.offset,
                    size: node.spec.size,
                    layout: node.layout.clone(),
                    width: node.style.width,
                    height: node.style.height,
                    padding: node.style.padding,
                    border: paint.border_width.unwrap_or(0.).max(0.),
                    shown: node.on(),
                    shift: [0, 1].map(|axis| node.fx.offset[axis] + node.push[axis]),
                    rotation: node.fx.rotation,
                    text: node.display_text(id == focused),
                    text_size: paint.text_size.unwrap_or(TEXT_SIZE),
                    scroll: if node.kind.scrollable() {
                        node.scroll
                    } else {
                        0.
                    },
                }
            })
            .collect()
    }

    /// How the screen fits a window, from the document, with the device's
    /// own cutout insets added to the authored safe area.
    pub fn frame(&self, device_insets: [f32; 4]) -> Frame {
        Frame {
            insets: blockloom_core::ui::effective_safe_area(self.document.safe_area, device_insets),
            reference_size: self.document.reference_size,
            scale_with_size: self.document.scale == UiScale::ScaleWithSize,
        }
    }

    /// Settles the screen for a window and lays it out: variants first, then
    /// rows sized by a first layout, then again until nothing moves.
    pub fn lay_out(&mut self, viewport: Viewport, device_insets: [f32; 4]) -> Interface {
        let frame = self.frame(device_insets);
        let (canvas, _) = frame.canvas(viewport);
        self.apply_variants(canvas[0], canvas[1]);
        self.settle(|_| None);
        let mut interface = Interface::new(self.widgets(), frame, viewport);
        interface.compute();
        for _ in 0..4 {
            let heights: HashMap<String, f32> = interface
                .placed()
                .into_iter()
                .map(|p| (p.id, p.size[1] / viewport.scale_factor))
                .collect();
            if !self.settle(|id| heights.get(id).copied()) {
                break;
            }
            interface = Interface::new(self.widgets(), frame, viewport);
            interface.compute();
        }
        interface
    }
}
