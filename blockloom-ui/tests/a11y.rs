//! The tree a screen reader reads, and its actions coming back as input.

use accesskit::{Action, ActionData, ActionRequest, Role, Toggled, TreeId};
use blockloom_core::ui_tree::UiScreen;
use blockloom_core::value::Evaluated;
use blockloom_ui::a11y::{ROOT, node_id};
use blockloom_ui::{Boxes, Fired, Screen, Viewport};
use serde_json::json;

fn options() -> (Screen, Boxes) {
    let screen: UiScreen = serde_json::from_value(json!({"nodes": [
        {"name": "options", "widget": {"kind": "Panel", "title": "Options", "modal": true},
         "place": {"mode": {"Anchored": {"anchor_min": [0.5, 0.5], "anchor_max": [0.5, 0.5],
            "pivot": [0.5, 0.5], "position": [0., 0.]}}, "size": [320., 280.]},
         "children": [
            {"name": "volume", "widget": {"kind": "Slider", "range": [0., 100.], "value": 50.},
             "tooltip": "Music and effects"},
            {"name": "vsync", "widget": {"kind": "Toggle", "caption": "Vsync", "on": true}},
            {"name": "player_name", "widget": {"kind": "Input", "placeholder": "Your name"}},
            {"name": "gap", "widget": {"kind": "Spacer"},
             "children": []},
            {"name": "done", "widget": {"kind": "Button", "caption": "Done"}}
         ]}
    ]}))
    .unwrap();
    let mut screen = Screen::new(&screen).unwrap();
    let viewport = Viewport {
        physical: [1920, 1440],
        scale_factor: 2.,
    };
    let mut interface = screen.lay_out(viewport, [0.; 4]);
    let boxes = Boxes::new(&mut interface, screen.frame([0.; 4]), viewport);
    (screen, boxes)
}

fn request(id: &str, action: Action, data: Option<ActionData>) -> ActionRequest {
    ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: node_id(id),
        data,
    }
}

#[test]
fn the_tree_names_what_each_widget_is() {
    let (screen, boxes) = options();
    let update = screen.access(&boxes, 2.);
    let node = |id: &str| {
        &update
            .nodes
            .iter()
            .find(|(n, _)| *n == node_id(id))
            .unwrap_or_else(|| panic!("no {id}"))
            .1
    };
    let window = &update.nodes[0];
    assert_eq!(window.0, ROOT);
    assert_eq!(window.1.children(), [node_id("options")]);
    let options = node("options");
    assert_eq!(options.role(), Role::Dialog);
    assert!(options.is_modal());
    assert_eq!(options.label(), Some("Options"));
    let volume = node("volume");
    assert_eq!(volume.role(), Role::Slider);
    assert_eq!(volume.numeric_value(), Some(50.));
    assert_eq!(volume.max_numeric_value(), Some(100.));
    assert_eq!(volume.description(), Some("Music and effects"));
    assert!(volume.supports_action(Action::Increment));
    assert_eq!(node("vsync").toggled(), Some(Toggled::True));
    assert_eq!(node("done").role(), Role::Button);
    assert!(node("done").supports_action(Action::Click));
    // A spacer has no node of its own.
    assert!(update.nodes.iter().all(|(n, _)| *n != node_id("gap")));
    // Bounds are physical pixels, twice the logical box.
    let bounds = volume.bounds().unwrap();
    let [x, _, w, _] = boxes.rect("volume").unwrap();
    assert!((bounds.x0 - x as f64 * 2.).abs() < 0.01);
    assert!((bounds.width() - w as f64 * 2.).abs() < 0.01);
    assert_eq!(update.focus, ROOT);
}

#[test]
fn a_screen_reader_drives_the_same_input_rules() {
    let (mut screen, boxes) = options();
    let fired = screen.act(&request("volume", Action::Increment, None));
    assert!(
        matches!(&fired[..], [Fired::Changed { id, value: Evaluated::Number(v) }] if id == "volume" && *v == 55.),
        "{fired:?}"
    );
    let fired = screen.act(&request(
        "volume",
        Action::SetValue,
        Some(ActionData::NumericValue(500.)),
    ));
    assert!(
        matches!(&fired[..], [Fired::Changed { value: Evaluated::Number(v), .. }] if *v == 100.),
        "{fired:?}"
    );
    let fired = screen.act(&request("vsync", Action::Click, None));
    assert!(fired.iter().any(
        |f| matches!(f, Fired::Changed { id, value: Evaluated::Bool(false) } if id == "vsync")
    ));
    let fired = screen.act(&request(
        "player_name",
        Action::SetValue,
        Some(ActionData::Value("Ada".into())),
    ));
    assert!(fired.iter().any(
        |f| matches!(f, Fired::Changed { id, value: Evaluated::Text(t) } if id == "player_name" && t == "Ada")
    ));
    screen.act(&request("done", Action::Focus, None));
    assert_eq!(screen.access(&boxes, 2.).focus, node_id("done"));
}

#[test]
fn hidden_widgets_leave_the_tree() {
    let (mut screen, boxes) = options();
    screen.hide("options", false);
    let update = screen.access(&boxes, 2.);
    assert_eq!(update.nodes.len(), 1);
    assert!(screen.act(&request("done", Action::Click, None)).is_empty());
}

#[test]
fn an_authored_name_and_role_win_over_the_kind() {
    let screen: UiScreen = serde_json::from_value(json!({"nodes": [
        {"name": "title", "widget": {"kind": "Label", "text": "Options"},
         "access": {"role": "Heading"}},
        {"name": "gear", "widget": {"kind": "Button", "caption": "⚙"},
         "access": {"label": "Settings"}},
        {"name": "flourish", "widget": {"kind": "Image"},
         "access": {"role": "Decoration", "label": "ignored"}}
    ]}))
    .unwrap();
    let mut screen = Screen::new(&screen).unwrap();
    let viewport = Viewport {
        physical: [960, 720],
        scale_factor: 1.,
    };
    let mut interface = screen.lay_out(viewport, [0.; 4]);
    let boxes = Boxes::new(&mut interface, screen.frame([0.; 4]), viewport);
    let update = screen.access(&boxes, 1.);
    let node = |id: &str| {
        &update
            .nodes
            .iter()
            .find(|(n, _)| *n == node_id(id))
            .unwrap()
            .1
    };
    assert_eq!(node("title").role(), Role::Heading);
    assert_eq!(node("title").label(), Some("Options"));
    assert_eq!(node("gear").role(), Role::Button);
    assert_eq!(node("gear").label(), Some("Settings"));
    assert!(node("flourish").is_hidden());
    assert_eq!(node("flourish").label(), None);
}

#[test]
fn a_spoken_name_is_one_short_line() {
    use blockloom_core::ui::UiAccess;
    let long = UiAccess {
        label: "x".repeat(201),
        role: None,
    };
    assert!(long.validate().is_err());
    let lines = UiAccess {
        label: "a\nb".into(),
        role: None,
    };
    assert!(lines.validate().is_err());
}

#[test]
fn a_touch_control_is_named_after_its_action_when_it_only_shows_art() {
    let screen: UiScreen = serde_json::from_value(json!({"nodes": [
        {"name": "a", "widget": {"kind": "Image", "image": "assets/jump.png"},
         "touch": {"control": "Hold", "action": "Jump"}},
        {"name": "b", "widget": {"kind": "Panel"},
         "touch": {"control": "Stick", "action": "Move"}},
        {"name": "c", "widget": {"kind": "Image", "image": "assets/jump.png"},
         "touch": {"control": "Hold", "action": "Jump"},
         "access": {"label": "Leap over the wall"}}
    ]}))
    .unwrap();
    let mut screen = Screen::new(&screen).unwrap();
    let viewport = Viewport {
        physical: [960, 720],
        scale_factor: 1.,
    };
    let mut interface = screen.lay_out(viewport, [0.; 4]);
    let boxes = Boxes::new(&mut interface, screen.frame([0.; 4]), viewport);
    let update = screen.access(&boxes, 1.);
    let said = |id: &str| {
        let node = update.nodes.iter().find(|(n, _)| *n == node_id(id));
        let node = &node.unwrap().1;
        (node.role(), node.label().unwrap_or_default().to_owned())
    };
    assert_eq!(said("a"), (Role::Button, "Jump".into()));
    assert_eq!(said("b"), (Role::Slider, "Move".into()));
    assert_eq!(said("c"), (Role::Button, "Leap over the wall".into()));
}
