//! What a pointer, keys and a gamepad do to a screen: which widget a point
//! lands on, hover and press, slider drags, the D-pad's spatial focus moves
//! and activation. Every engine feeds its own devices in and turns the
//! [`Fired`] list back into game events, so the rules are written once.

use crate::layout::{Frame, Interface, Viewport};
use crate::tree::Screen;
use blockloom_core::ui::{UiAnchor, UiElement, UiKind};
use blockloom_core::value::Evaluated;
use std::collections::HashMap;

/// Where every laid-out widget is, as the input rules read it.
#[derive(Debug, Clone, Default)]
pub struct Boxes {
    /// Logical `[x, y, width, height]` of what each widget covers on screen.
    rects: HashMap<String, [f32; 4]>,
    /// Where the canvas starts and how much it is scaled, so a window point
    /// can be turned into canvas pixels for something placed by the screen.
    origin: [f32; 2],
    scale: f32,
}

impl Boxes {
    pub fn new(interface: &mut Interface, frame: Frame, viewport: Viewport) -> Self {
        let rects = interface
            .placed()
            .into_iter()
            .filter(|p| p.size[0] > 0. && p.size[1] > 0.)
            .map(|p| (p.id, p.rect))
            .collect();
        let (_, scale) = frame.canvas(viewport);
        Self {
            rects,
            origin: [frame.insets[0], frame.insets[1]],
            scale,
        }
    }

    /// Boxes given directly, for an engine that lays out on its own.
    pub fn from_rects(rects: HashMap<String, [f32; 4]>, origin: [f32; 2], scale: f32) -> Self {
        Self {
            rects,
            origin,
            scale,
        }
    }

    /// How much a screen that scales with the window is scaled.
    pub fn scale(&self) -> f32 {
        if self.scale > 0. { self.scale } else { 1. }
    }

    pub fn rect(&self, id: &str) -> Option<[f32; 4]> {
        self.rects.get(id).copied()
    }

    fn contains(&self, id: &str, [x, y]: [f32; 2]) -> bool {
        self.rect(id)
            .is_some_and(|[rx, ry, w, h]| x >= rx && x <= rx + w && y >= ry && y <= ry + h)
    }

    fn centre(&self, id: &str) -> Option<[f32; 2]> {
        self.rect(id).map(|[x, y, w, h]| [x + w / 2., y + h / 2.])
    }

    /// A window point in canvas pixels.
    pub fn to_canvas(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let scale = self.scale.max(0.01);
        [(x - self.origin[0]) / scale, (y - self.origin[1]) / scale]
    }
}

/// Something a widget did that the game hears about.
#[derive(Debug, Clone, PartialEq)]
pub enum Fired {
    /// A click on this widget or one inside it.
    Clicked(String),
    /// A person changed an input's value.
    Changed { id: String, value: Evaluated },
    /// `hover`, `leave`, `press`, `release`, `drag` or `focus`.
    Event { id: String, event: &'static str },
}

/// The primary pointer button this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Button {
    pub down: bool,
    pub pressed: bool,
    pub released: bool,
}

/// What the pointer holds between frames: the widget a press started on
/// and where the pointer was last.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pointer {
    captured: Option<(String, [f32; 2])>,
}

/// Where a slider's drag puts its value: the fraction of the way across its
/// track, mapped onto its ends, clamped and rounded to its step.
pub fn slider_at(range: [f32; 2], step: f32, fraction: f32) -> f64 {
    let [low, high] = range;
    let raw = (low + (high - low) * fraction.clamp(0., 1.)) as f64;
    blockloom_core::ui::snap(range, step, raw)
}

pub const TOOLTIP: &str = "__tooltip";

impl Screen {
    /// The topmost widget under a point: walked from the last made, kept
    /// inside the topmost modal, skipping spacers and anything hidden or
    /// disabled, and anything a scrolling list it sits in has clipped.
    pub fn hit(&self, point: [f32; 2], boxes: &Boxes) -> Option<&str> {
        let modal = self.modal();
        self.ids().iter().rev().find_map(|id| {
            if modal.is_some_and(|m| !self.bubble(id).iter().any(|b| b == m)) {
                return None;
            }
            let node = self.get(id)?;
            if node.kind == UiKind::Spacer || !node.enabled || !self.shown(node) {
                return None;
            }
            if !boxes.contains(id, point) {
                return None;
            }
            let mut parent = node.parent.as_str();
            for _ in 0..=self.ids().len() {
                if parent.is_empty() {
                    break;
                }
                let Some(above) = self.get(parent) else {
                    break;
                };
                if !above.enabled {
                    return None;
                }
                if above.kind.scrollable() && !boxes.contains(parent, point) {
                    return None;
                }
                parent = &above.parent;
            }
            Some(id.as_str())
        })
    }

    pub(crate) fn bubbled(&self, id: &str, event: &'static str, out: &mut Vec<Fired>) {
        for target in self.bubble(id) {
            out.push(Fired::Event { id: target, event });
        }
    }

    /// One frame of the pointer: hover and press states, press, release and
    /// drag events, a slider following a drag, and the tooltip of what is
    /// under it. `point` is in logical window pixels, or none when the
    /// pointer is off the window.
    pub fn pointer(
        &mut self,
        state: &mut Pointer,
        point: Option<[f32; 2]>,
        button: Button,
        boxes: &Boxes,
    ) -> Vec<Fired> {
        let mut out = Vec::new();
        let hit = point.and_then(|p| self.hit(p, boxes)).map(str::to_string);
        for id in self.ids().to_vec() {
            let hovered = hit.as_deref() == Some(id.as_str());
            let node = self.get_mut(&id).unwrap();
            let entered = node.hovered != hovered;
            node.hovered = hovered;
            node.pressed = hovered && button.down;
            if entered {
                self.bubbled(&id, if hovered { "hover" } else { "leave" }, &mut out);
            }
        }
        if button.pressed
            && let (Some(id), Some(point)) = (&hit, point)
        {
            self.bubbled(id, "press", &mut out);
            state.captured = Some((id.clone(), point));
        }
        if button.released
            && let Some((id, _)) = state.captured.take()
        {
            self.bubbled(&id, "release", &mut out);
        }
        if button.down
            && let (Some((id, previous)), Some(point)) = (state.captured.as_mut(), point)
            && *previous != point
        {
            let id = id.clone();
            *previous = point;
            self.bubbled(&id, "drag", &mut out);
            if let Some(node) = self.get(&id)
                && matches!(node.kind, UiKind::Slider | UiKind::Scrollbar)
                && let Some([x, _, width, _]) = boxes.rect(&id)
            {
                let fraction = (point[0] - x) / width.max(1.);
                let value = slider_at(node.range, node.step(), fraction);
                if let Some(value) = self.changed(&id, Evaluated::Number(value)) {
                    out.push(Fired::Changed { id, value });
                }
            }
        }
        let tooltip = hit
            .as_deref()
            .and_then(|id| self.get(id))
            .filter(|n| !n.tooltip.is_empty())
            .map(|n| n.tooltip.clone());
        if let (Some(text), Some(point)) = (tooltip, point) {
            let [x, y] = boxes.to_canvas(point);
            self.show(UiElement {
                id: TOOLTIP.into(),
                kind: UiKind::Tooltip,
                content: text,
                anchor: UiAnchor::TopLeft,
                offset: [x + 16., y + 20.],
                ..Default::default()
            });
            if let Some(node) = self.get_mut(TOOLTIP) {
                node.enabled = false;
            }
        } else if self.get(TOOLTIP).is_some_and(|n| n.visible) {
            self.hide(TOOLTIP, false);
        }
        out
    }

    /// What a press of the primary button does where it lands, as the
    /// desktop player's clicks do: a slider jumps to the point, a text input
    /// takes the keyboard and anything else gives it back, and the widget
    /// is activated. None when it lands on no widget, so the world gets it.
    pub fn click(&mut self, point: [f32; 2], boxes: &Boxes) -> Option<Vec<Fired>> {
        let id = self.hit(point, boxes)?.to_string();
        let node = self.get(&id)?.clone();
        let mut out = Vec::new();
        if matches!(node.kind, UiKind::Slider | UiKind::Scrollbar)
            && let Some([x, _, width, _]) = boxes.rect(&id)
        {
            let fraction = (point[0] - x) / width.max(1.);
            let value = slider_at(node.range, node.step(), fraction);
            if let Some(value) = self.changed(&id, Evaluated::Number(value)) {
                out.push(Fired::Changed {
                    id: id.clone(),
                    value,
                });
            }
        }
        out.extend(self.activate(&id));
        Some(out)
    }

    /// What a click, Enter or the gamepad's confirm does to a widget: a row
    /// picks its item and closes its select, a toggle flips, a select opens
    /// or closes, an input takes the keyboard, and the click bubbles.
    pub fn activate(&mut self, id: &str) -> Vec<Fired> {
        let mut out = Vec::new();
        let Some(node) = self.get(id).cloned() else {
            return out;
        };
        if !node.enabled || !self.shown(&node) {
            return out;
        }
        if id.contains("::row:") {
            if let Some(value) = self.changed(&node.parent, node.value.clone()) {
                out.push(Fired::Changed {
                    id: node.parent.clone(),
                    value,
                });
            }
            if let Some(parent) = self.get_mut(&node.parent) {
                parent.expanded = false;
                parent.collection_dirty = true;
            }
        } else if node.kind == UiKind::Toggle {
            if let Some(value) = self.changed(id, Evaluated::Bool(!node.value.as_bool())) {
                out.push(Fired::Changed {
                    id: id.into(),
                    value,
                });
            }
        } else if node.kind == UiKind::Select
            && !node.items.is_empty()
            && let Some(n) = self.get_mut(id)
        {
            n.expanded = !n.expanded;
            n.collection_dirty = true;
        }
        self.focus_on((node.kind == UiKind::Input).then_some(id));
        for target in self.bubble(id) {
            out.push(Fired::Clicked(target));
        }
        out
    }

    /// Moves the D-pad's focus one step in a direction (`[0, 1]` is down):
    /// the nearest focusable widget ahead, scored by distance along the
    /// direction plus three times the distance across it, and kept inside
    /// the topmost modal. With nothing focused yet, the first one in tree
    /// order. Does nothing while a text input holds the keyboard.
    pub fn navigate(&mut self, direction: [f32; 2], boxes: &Boxes) -> Vec<Fired> {
        let mut out = Vec::new();
        if self.focus().is_some() || direction == [0., 0.] {
            return out;
        }
        let origin = self.navigation.as_deref().and_then(|id| boxes.centre(id));
        let modal = self.modal().map(str::to_string);
        let best = self
            .ids()
            .iter()
            .filter_map(|id| {
                let n = self.get(id)?;
                if !n.kind.focusable() || !n.enabled || !self.shown(n) {
                    return None;
                }
                if modal.as_ref().is_some_and(|m| !self.bubble(id).contains(m)) {
                    return None;
                }
                let centre = boxes.centre(id)?;
                let score = match origin {
                    Some(origin) => {
                        let delta = [centre[0] - origin[0], centre[1] - origin[1]];
                        let along = delta[0] * direction[0] + delta[1] * direction[1];
                        if along <= 0.1 {
                            return None;
                        }
                        let across = [
                            delta[0] - direction[0] * along,
                            delta[1] - direction[1] * along,
                        ];
                        along + (across[0] * across[0] + across[1] * across[1]).sqrt() * 3.
                    }
                    None => 0.,
                };
                Some((id.clone(), score))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((id, _)) = best {
            self.navigation = Some(id.clone());
            self.bubbled(&id, "focus", &mut out);
        }
        out
    }

    /// Enter, Space or the gamepad's confirm on the D-pad's focus.
    pub fn confirm(&mut self) -> Vec<Fired> {
        match self.navigation.clone() {
            Some(id) => self.activate(&id),
            None => Vec::new(),
        }
    }

    /// The widgets Tab walks through, in tree order: shown, enabled,
    /// focusable and inside the topmost modal.
    pub fn focus_order(&self) -> Vec<&str> {
        let modal = self.modal();
        self.ids()
            .iter()
            .filter(|id| {
                self.get(id).is_some_and(|n| {
                    n.kind.focusable()
                        && n.enabled
                        && self.shown(n)
                        && modal.is_none_or(|m| self.bubble(id).iter().any(|b| b == m))
                })
            })
            .map(String::as_str)
            .collect()
    }
}
