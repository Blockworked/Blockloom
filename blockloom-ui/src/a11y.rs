//! What a screen reader sees: the shown widgets as an AccessKit tree, and
//! the actions it can ask for turned back into the same `Fired` list the
//! pointer and the D-pad give. The desktop player hands the tree to its
//! platform adapter; Loom mirrors it into hidden DOM nodes.

use crate::input::{Boxes, Fired};
use crate::tree::{Node as Widget, Screen};
use accesskit::{
    Action, ActionData, ActionRequest, Node, NodeId, Rect, Role, Toggled, Tree, TreeId, TreeUpdate,
};
use blockloom_core::ui::UiKind;
use blockloom_core::value::Evaluated;

/// The window every screen hangs under.
pub const ROOT: NodeId = NodeId(0);

/// A widget's stable node id: FNV-1a of its name, never the root's.
pub fn node_id(id: &str) -> NodeId {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in id.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    NodeId(hash.max(1))
}

fn role(widget: &Widget, id: &str) -> Role {
    if id.contains("::row:") {
        return Role::ListBoxOption;
    }
    match widget.kind {
        UiKind::Panel if widget.modal => Role::Dialog,
        UiKind::Panel => Role::Group,
        UiKind::Label | UiKind::RichText => Role::Label,
        UiKind::Button => Role::Button,
        UiKind::Input => Role::TextInput,
        UiKind::Select => Role::ComboBox,
        UiKind::Slider => Role::Slider,
        UiKind::Progress | UiKind::RadialProgress => Role::ProgressIndicator,
        UiKind::Scrollbar => Role::ScrollBar,
        UiKind::Toggle => Role::Switch,
        UiKind::List => Role::List,
        UiKind::ListView => Role::ListBox,
        UiKind::Tabs => Role::TabList,
        UiKind::Image => Role::Image,
        UiKind::Tooltip => Role::Tooltip,
        UiKind::Canvas => Role::Canvas,
        _ => Role::GenericContainer,
    }
}

/// Whether a widget is worth a node: spacers and empty layout boxes say
/// nothing, so their children hang off the nearest one that does.
fn speaks(widget: &Widget) -> bool {
    !matches!(widget.kind, UiKind::Spacer)
}

impl Screen {
    /// The shown widgets as AccessKit nodes under one window node.
    /// `boxes` gives each its bounds; AccessKit wants physical pixels, so
    /// they are scaled by `scale_factor`.
    pub fn access(&self, boxes: &Boxes, scale_factor: f32) -> TreeUpdate {
        let mut nodes: Vec<(NodeId, Node)> = Vec::new();
        let mut children: std::collections::HashMap<String, Vec<NodeId>> = Default::default();
        let modal = self.modal().map(str::to_string);
        for id in self.ids() {
            let Some(widget) = self.get(id) else {
                continue;
            };
            if !speaks(widget) || !self.shown(widget) {
                continue;
            }
            // Hang it off the nearest parent that has a node of its own.
            let mut parent = widget.parent.clone();
            while let Some(p) = self.get(&parent).filter(|p| !speaks(p)) {
                parent = p.parent.clone();
            }
            children.entry(parent).or_default().push(node_id(id));
        }
        for id in self.ids() {
            let Some(widget) = self.get(id) else {
                continue;
            };
            if !speaks(widget) || !self.shown(widget) {
                continue;
            }
            let mut node = Node::new(role(widget, id));
            if let Some([x, y, w, h]) = boxes.rect(id) {
                let s = scale_factor as f64;
                let (x, y, w, h) = (x as f64 * s, y as f64 * s, w as f64 * s, h as f64 * s);
                node.set_bounds(Rect::new(x, y, x + w, y + h));
            }
            let words = widget.text();
            match widget.kind {
                UiKind::Input => {
                    node.set_value(widget.value.as_text());
                    if !widget.spec.content.is_empty() {
                        node.set_placeholder(widget.spec.content.clone());
                    }
                    node.set_label(widget.spec.content.clone());
                    node.add_action(Action::SetValue);
                }
                UiKind::Slider | UiKind::Progress | UiKind::RadialProgress | UiKind::Scrollbar => {
                    let [low, high] = widget.range;
                    node.set_numeric_value(widget.value.as_number().unwrap_or(0.));
                    node.set_min_numeric_value(low as f64);
                    node.set_max_numeric_value(high as f64);
                    if widget.step() > 0. {
                        node.set_numeric_value_step(widget.step() as f64);
                    }
                    if widget.kind == UiKind::Slider {
                        node.add_action(Action::Increment);
                        node.add_action(Action::Decrement);
                        node.add_action(Action::SetValue);
                    }
                }
                UiKind::Toggle => {
                    node.set_toggled(if widget.value.as_bool() {
                        Toggled::True
                    } else {
                        Toggled::False
                    });
                }
                UiKind::Select => {
                    node.set_value(words.clone());
                    node.set_expanded(widget.expanded);
                    node.add_action(if widget.expanded {
                        Action::Collapse
                    } else {
                        Action::Expand
                    });
                }
                _ => {}
            }
            if !words.is_empty() && widget.kind != UiKind::Input {
                node.set_label(words);
            }
            if widget.kind.focusable() {
                node.add_action(Action::Focus);
            }
            if matches!(
                widget.kind,
                UiKind::Button | UiKind::Toggle | UiKind::Select
            ) {
                node.add_action(Action::Click);
            }
            if !widget.tooltip.is_empty() {
                node.set_description(widget.tooltip.clone());
            }
            if !widget.enabled {
                node.set_disabled();
            }
            if widget.modal && modal.as_deref() == Some(id.as_str()) {
                node.set_modal();
            }
            if let Some(kids) = children.remove(id) {
                node.set_children(kids);
            }
            nodes.push((node_id(id), node));
        }
        let mut window = Node::new(Role::Window);
        window.set_children(children.remove("").unwrap_or_default());
        nodes.insert(0, (ROOT, window));
        let focus = self
            .focus()
            .or(self.navigation.as_deref())
            .filter(|id| self.shown_id(id))
            .map_or(ROOT, node_id);
        TreeUpdate {
            nodes,
            tree: Some(Tree::new(ROOT)),
            tree_id: TreeId::ROOT,
            focus,
        }
    }

    /// The widget a node id names.
    pub fn widget_of(&self, node: NodeId) -> Option<&str> {
        self.ids()
            .iter()
            .find(|id| node_id(id) == node)
            .map(String::as_str)
    }

    /// Does what a screen reader asked, as the D-pad or a click would.
    pub fn act(&mut self, request: &ActionRequest) -> Vec<Fired> {
        let mut out = Vec::new();
        let Some(id) = self.widget_of(request.target_node).map(str::to_string) else {
            return out;
        };
        let Some(widget) = self.get(&id).cloned() else {
            return out;
        };
        if !widget.enabled || !self.shown(&widget) {
            return out;
        }
        match (request.action, &request.data) {
            (Action::Click, _) => return self.activate(&id),
            (Action::Expand | Action::Collapse, _) if widget.kind == UiKind::Select => {
                if widget.expanded != (request.action == Action::Expand) {
                    return self.activate(&id);
                }
            }
            (Action::Focus, _) if widget.kind.focusable() => {
                self.navigation = Some(id.clone());
                self.focus_on((widget.kind == UiKind::Input).then_some(id.as_str()));
                self.bubbled(&id, "focus", &mut out);
            }
            (Action::Increment | Action::Decrement, _) if widget.kind == UiKind::Slider => {
                let [low, high] = widget.range;
                let step = if widget.step() > 0. {
                    widget.step()
                } else {
                    (high - low) / 20.
                };
                let sign = if request.action == Action::Increment {
                    1.
                } else {
                    -1.
                };
                let now = widget.value.as_number().unwrap_or(low as f64);
                self.change(&id, Evaluated::Number(now + (sign * step) as f64), &mut out);
            }
            (Action::SetValue, Some(ActionData::NumericValue(value)))
                if widget.kind == UiKind::Slider =>
            {
                self.change(&id, Evaluated::Number(*value), &mut out);
            }
            (Action::SetValue, Some(ActionData::Value(text))) => match widget.kind {
                UiKind::Input => self.change(&id, Evaluated::Text(text.to_string()), &mut out),
                UiKind::Slider => {
                    if let Ok(value) = text.trim().parse::<f64>() {
                        self.change(&id, Evaluated::Number(value), &mut out);
                    }
                }
                _ => {}
            },
            _ => {}
        }
        out
    }

    fn change(&mut self, id: &str, value: Evaluated, out: &mut Vec<Fired>) {
        if let Some(value) = self.changed(id, value) {
            out.push(Fired::Changed {
                id: id.into(),
                value,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_ids_are_stable_and_never_the_window() {
        assert_eq!(node_id("play"), node_id("play"));
        assert_ne!(node_id("play"), node_id("quit"));
        assert_ne!(node_id(""), ROOT);
    }
}
