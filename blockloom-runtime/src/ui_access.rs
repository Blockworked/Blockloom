//! Study 091 stage 6: the player's widgets told to screen readers on
//! desktop. Each widget's entity carries an `AccessibilityNode` the
//! interface core describes, the same description Loom's page mirror and
//! the core's own tree give, so a screen reader hears the same thing on
//! every platform. `bevy_winit` sends the nodes to the system's screen
//! reader; what the reader asks for comes back as `ActionRequest` messages
//! and does what a click or the D-pad would.

use crate::engine::Engine;
use crate::ui::UiManager;
use bevy::a11y::{AccessibilityNode, AccessibilityRequested, ActionRequest};
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::math::Affine2;
use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use bevy::window::PrimaryWindow;
use blockloom_core::ui::UiKind;
use blockloom_core::value::Evaluated;
use blockloom_core::vm::Event;
use blockloom_ui::a11y::{Spoken, describe, speaks};
use blockloom_ui::accesskit::{Action, ActionData, Affine, Node, Rect, Role};
use std::collections::HashSet;

/// What a widget sounds like right now, or a hidden node when it isn't on
/// screen, so nothing it holds is read out either.
pub(super) fn spoken(manager: &UiManager, id: &str, modal: Option<&str>) -> Node {
    let Some(widget) = manager.get(id) else {
        return hidden();
    };
    if !speaks(widget.kind) || !manager.shown(widget) {
        return hidden();
    }
    let words = crate::ui::text_of(widget);
    describe(&Spoken {
        kind: widget.kind,
        row: id.contains("::row:"),
        words: &words,
        placeholder: &widget.spec.content,
        value: &widget.value,
        range: widget.range,
        step: widget.step(),
        expanded: widget.expanded,
        tooltip: &widget.tooltip,
        enabled: widget.enabled,
        modal: widget.modal && modal == Some(id),
        access: &widget.access,
        touch: &widget.touch,
    })
}

fn hidden() -> Node {
    let mut node = Node::new(Role::GenericContainer);
    node.set_hidden();
    node
}

/// The topmost shown modal panel, which keeps a screen reader inside it.
fn modal(manager: &UiManager) -> Option<String> {
    manager
        .ids()
        .iter()
        .rev()
        .find(|id| manager.get(id).is_some_and(|n| n.modal && manager.shown(n)))
        .cloned()
}

/// Gives every widget entity its node, placed the way `bevy_ui` places
/// its own (centred on the box, relative to the parent node), and points
/// `InputFocus` at the widget holding the keyboard or the D-pad. Runs after
/// `bevy_ui`'s own accessibility systems, so a button or image widget ends
/// up with the core's description rather than Bevy's guess, and does
/// nothing until a screen reader has asked for the tree.
#[allow(clippy::type_complexity)]
pub fn describe_widgets(
    mut commands: Commands,
    requested: Option<Res<AccessibilityRequested>>,
    manager: Res<UiManager>,
    focus: Option<ResMut<InputFocus>>,
    default_window: Query<(), (With<PrimaryWindow>, Without<AccessibilityNode>)>,
    boxes: Query<(&ComputedNode, &UiGlobalTransform, Option<&ChildOf>)>,
    transforms: Query<&UiGlobalTransform, With<AccessibilityNode>>,
    mut nodes: Query<(Entity, &mut AccessibilityNode, Option<&ChildOf>)>,
) {
    if !requested.is_some_and(|r| r.get()) {
        return;
    }
    let modal = modal(&manager);
    let mut ours = HashSet::new();
    for id in manager.ids() {
        let Some(widget) = manager.get(id) else {
            continue;
        };
        let entity = widget.entity;
        if entity == Entity::PLACEHOLDER {
            continue;
        }
        let Ok((computed, transform, child_of)) = boxes.get(entity) else {
            continue;
        };
        ours.insert(entity);
        let mut node = spoken(&manager, id, modal.as_deref());
        let (w, h) = (computed.size.x as f64, computed.size.y as f64);
        node.set_bounds(Rect::new(-0.5 * w, -0.5 * h, 0.5 * w, 0.5 * h));
        let placed = child_of
            .and_then(|c| transforms.get(c.parent()).ok())
            .and_then(|parent| parent.try_inverse())
            .unwrap_or_default()
            * transform.affine();
        if placed.is_finite() && placed != Affine2::IDENTITY {
            node.set_transform(Affine::new(placed.to_cols_array().map(f64::from)));
        }
        match nodes.get_mut(entity) {
            Ok((_, mut existing, _)) => {
                if existing.0 != node {
                    existing.0 = node;
                }
            }
            Err(_) => {
                commands
                    .entity(entity)
                    .try_insert(AccessibilityNode::from(node));
            }
        }
    }
    // A widget's own parts (a slider's track, an image's picture) are drawn,
    // not spoken: Bevy gives an image part a node of its own, so hide it.
    for (entity, mut node, child_of) in &mut nodes {
        if !ours.contains(&entity)
            && child_of.is_some_and(|c| ours.contains(&c.parent()))
            && !node.is_hidden()
        {
            node.set_hidden();
        }
    }
    let Some(mut focus) = focus else {
        return;
    };
    let wanted = manager
        .focus()
        .or(manager.navigation.as_deref())
        .and_then(|id| manager.get(id))
        .filter(|n| manager.shown(n))
        .map(|n| n.entity)
        .filter(|e| nodes.contains(*e));
    match wanted {
        Some(entity) if focus.get() != Some(entity) => focus.set(entity, FocusCause::Navigated),
        // Winit skips the tree when explicit focus has no node. Its fallback
        // already focuses the window, including when the HUD only has labels.
        None if focus.get().is_some_and(|e| {
            ours.contains(&e) || (!ours.is_empty() && default_window.contains(e))
        }) =>
        {
            focus.clear()
        }
        _ => {}
    }
}

/// Does what a screen reader asked of a widget: click it, move the D-pad
/// to it, open or close a select, or step or set a slider or an input.
pub fn act_on_requests(
    mut requests: MessageReader<ActionRequest>,
    mut manager: ResMut<UiManager>,
    mut engine: NonSendMut<Engine>,
    workbench: Option<Res<crate::workbench::WorkbenchHost>>,
) {
    if workbench.is_some_and(|w| w.is_fenced()) {
        requests.clear();
        return;
    }
    for request in requests.read() {
        if !engine.running {
            continue;
        }
        let target = request.target_node.0;
        let Some(id) = manager
            .ids()
            .iter()
            .find(|id| {
                manager.get(id).is_some_and(|n| {
                    n.entity != Entity::PLACEHOLDER && n.entity.to_bits() == target
                })
            })
            .cloned()
        else {
            continue;
        };
        let Some(widget) = manager.get(&id).cloned() else {
            continue;
        };
        if !widget.enabled || !manager.shown(&widget) {
            continue;
        }
        let change = |manager: &mut UiManager, engine: &mut Engine, value: Evaluated| {
            if let Some(value) = manager.changed(&id, value) {
                engine.fire(Event::UiChanged {
                    id: id.clone(),
                    value,
                });
            }
        };
        match (request.action, &request.data) {
            (Action::Click, _) => crate::ui_systems::activate(&mut manager, &mut engine, &id),
            (Action::Expand | Action::Collapse, _) if widget.kind == UiKind::Select => {
                if widget.expanded != (request.action == Action::Expand) {
                    crate::ui_systems::activate(&mut manager, &mut engine, &id);
                }
            }
            (Action::Focus, _) if widget.kind.focusable() => {
                if let Some(old) = manager.navigation.clone() {
                    manager.mark_dirty(&old);
                }
                manager.navigation = Some(id.clone());
                manager.mark_dirty(&id);
                manager.focus_on((widget.kind == UiKind::Input).then_some(id.as_str()));
                crate::ui_systems::emit_event(&manager, &mut engine, &id, "focus");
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
                let value = Evaluated::Number(now + (sign * step) as f64);
                change(&mut manager, &mut engine, value);
            }
            (Action::SetValue, Some(ActionData::NumericValue(value)))
                if widget.kind == UiKind::Slider =>
            {
                change(&mut manager, &mut engine, Evaluated::Number(*value));
            }
            (Action::SetValue, Some(ActionData::Value(text))) => match widget.kind {
                UiKind::Input => {
                    change(&mut manager, &mut engine, Evaluated::Text(text.to_string()))
                }
                UiKind::Slider => {
                    if let Ok(value) = text.trim().parse::<f64>() {
                        change(&mut manager, &mut engine, Evaluated::Number(value));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::InsertEngine;
    use blockloom_core::ui::{UiAccess, UiElement, UiRole, UiWidget};
    use blockloom_ui::accesskit::{NodeId, TreeId};

    fn app() -> App {
        let mut app = App::new();
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, blockloom_core::scene::Mode::TwoD);
        engine.running = true;
        let requested = AccessibilityRequested::default();
        requested.set(true);
        app.insert_engine(engine)
            .init_resource::<UiManager>()
            .init_resource::<InputFocus>()
            .insert_resource(requested)
            .add_message::<ActionRequest>()
            .add_systems(Update, (act_on_requests, describe_widgets).chain());
        app
    }

    fn show(app: &mut App, widget: UiWidget) -> Entity {
        let id = widget.element.id.clone();
        let entity = app
            .world_mut()
            .spawn((
                ComputedNode {
                    size: Vec2::new(120., 40.),
                    ..default()
                },
                UiGlobalTransform::from(Affine2::from_translation(Vec2::new(80., 30.))),
            ))
            .id();
        let mut m = app.world_mut().resource_mut::<UiManager>();
        m.show_widget(widget);
        m.attach(&id, entity);
        entity
    }

    #[test]
    fn a_status_only_hud_uses_implicit_window_focus_and_leaves_other_controls_alone() {
        let mut app = app();
        app.add_systems(PostStartup, bevy::input_focus::set_initial_focus);
        let window = app
            .world_mut()
            .spawn((Window::default(), PrimaryWindow))
            .id();
        let other = app
            .world_mut()
            .spawn(AccessibilityNode::from(Node::new(Role::Button)))
            .id();
        let goal = show(
            &mut app,
            UiWidget {
                element: UiElement {
                    id: "goal".into(),
                    content: "Gate open".into(),
                    kind: UiKind::Label,
                    ..default()
                },
                access: UiAccess {
                    role: Some(UiRole::Status),
                    ..default()
                },
                ..default()
            },
        );
        app.world().resource::<AccessibilityRequested>().set(false);
        app.update();
        assert_eq!(app.world().resource::<InputFocus>().get(), Some(window));
        app.world().resource::<AccessibilityRequested>().set(true);
        app.update();
        let node = app.world().get::<AccessibilityNode>(goal).unwrap();
        assert_eq!(node.role(), Role::Status);
        assert_eq!(node.label(), Some("Gate open"));
        assert_eq!(node.live(), Some(blockloom_ui::accesskit::Live::Polite));
        assert_eq!(app.world().resource::<InputFocus>().get(), None);
        app.world_mut()
            .resource_mut::<InputFocus>()
            .set(other, FocusCause::Navigated);
        app.update();
        assert_eq!(app.world().resource::<InputFocus>().get(), Some(other));
    }

    #[test]
    fn a_widget_is_described_where_it_is_drawn_and_its_parts_are_hidden() {
        let mut app = app();
        let gear = show(
            &mut app,
            UiWidget {
                element: UiElement {
                    id: "gear".into(),
                    kind: UiKind::Image,
                    ..default()
                },
                access: UiAccess {
                    label: "Settings".into(),
                    role: Some(UiRole::Button),
                },
                ..default()
            },
        );
        let picture = app
            .world_mut()
            .spawn((
                ComputedNode::default(),
                UiGlobalTransform::default(),
                AccessibilityNode::from(Node::new(Role::Image)),
                ChildOf(gear),
            ))
            .id();
        app.update();
        app.update();
        let node = app.world().get::<AccessibilityNode>(gear).unwrap();
        assert_eq!(node.role(), Role::Button);
        assert_eq!(node.label(), Some("Settings"));
        let bounds = node.bounds().unwrap();
        assert_eq!((bounds.width(), bounds.height()), (120., 40.));
        assert!(node.transform().is_some(), "placed off the origin");
        assert!(
            app.world()
                .get::<AccessibilityNode>(picture)
                .unwrap()
                .is_hidden()
        );
        app.world_mut().resource_mut::<UiManager>().set(
            "gear",
            blockloom_core::ui::UiProp::Visible,
            &Evaluated::Bool(false),
        );
        app.update();
        let node = app.world().get::<AccessibilityNode>(gear).unwrap();
        assert!(node.is_hidden(), "a hidden widget isn't read out");
    }

    #[test]
    fn a_screen_reader_clicks_focuses_and_steps_like_a_person() {
        let mut app = app();
        let toggle = show(
            &mut app,
            UiWidget {
                element: UiElement {
                    id: "sound".into(),
                    kind: UiKind::Toggle,
                    ..default()
                },
                ..default()
            },
        );
        let slider = show(
            &mut app,
            UiWidget {
                element: UiElement {
                    id: "volume".into(),
                    kind: UiKind::Slider,
                    range: [0., 10.],
                    ..default()
                },
                ..default()
            },
        );
        app.update();
        let ask = |app: &mut App, entity: Entity, action: Action| {
            app.world_mut()
                .write_message(ActionRequest(blockloom_ui::accesskit::ActionRequest {
                    action,
                    target_tree: TreeId::ROOT,
                    target_node: NodeId(entity.to_bits()),
                    data: None,
                }));
            app.update();
        };
        ask(&mut app, toggle, Action::Click);
        let m = app.world().resource::<UiManager>();
        assert_eq!(m.get("sound").unwrap().value, Evaluated::Bool(true));
        ask(&mut app, slider, Action::Focus);
        assert_eq!(
            app.world().resource::<UiManager>().navigation.as_deref(),
            Some("volume")
        );
        app.update();
        assert_eq!(app.world().resource::<InputFocus>().get(), Some(slider));
        ask(&mut app, slider, Action::Increment);
        let m = app.world().resource::<UiManager>();
        assert_eq!(m.get("volume").unwrap().value, Evaluated::Number(0.5));
    }
}
