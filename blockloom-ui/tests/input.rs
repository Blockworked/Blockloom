//! The input rules on a laid-out screen: hits, modals, the D-pad and clicks.

use blockloom_core::ui_tree::UiScreen;
use blockloom_core::value::Evaluated;
use blockloom_ui::{Boxes, Button, Fired, Pointer, Screen, Viewport};
use serde_json::{Value, json};

const VIEWPORT: Viewport = Viewport {
    physical: [960, 720],
    scale_factor: 1.,
};

fn screen(value: Value) -> (Screen, Boxes) {
    let screen: UiScreen = serde_json::from_value(value).unwrap();
    let mut screen = Screen::new(&screen).unwrap();
    let boxes = boxes(&mut screen);
    (screen, boxes)
}

fn boxes(screen: &mut Screen) -> Boxes {
    let mut interface = screen.lay_out(VIEWPORT, [0.; 4]);
    Boxes::new(&mut interface, screen.frame([0.; 4]), VIEWPORT)
}

fn centre(boxes: &Boxes, id: &str) -> [f32; 2] {
    let [x, y, w, h] = boxes.rect(id).unwrap();
    [x + w / 2., y + h / 2.]
}

fn at(anchor: [f32; 2], position: [f32; 2]) -> Value {
    json!({"Anchored": {"anchor_min": anchor, "anchor_max": anchor, "pivot": anchor, "position": position}})
}

fn pause_menu(with_hud: bool) -> Value {
    let mut nodes = vec![];
    if with_hud {
        nodes.push(
            json!({"name": "shop", "widget": {"kind": "Button", "caption": "Shop"},
            "place": {"mode": at([0., 0.], [0., 0.]), "size": [960., 720.]}}),
        );
    }
    nodes.push(
        json!({"name": "pause", "widget": {"kind": "Panel", "modal": true},
        "place": {"mode": at([0.5, 0.5], [0., 0.]), "size": [300., 240.]},
        "children": [
            {"name": "resume", "widget": {"kind": "Button", "caption": "Resume"}},
            {"name": "music", "widget": {"kind": "Toggle", "caption": "Music"}},
            {"name": "quit", "widget": {"kind": "Button", "caption": "Quit"}}
        ]}),
    );
    json!({ "nodes": nodes })
}

#[test]
fn a_point_lands_on_the_topmost_widget_under_it() {
    let (screen, boxes) = screen(pause_menu(false));
    assert_eq!(screen.hit(centre(&boxes, "quit"), &boxes), Some("quit"));
    let [x, y, _, _] = boxes.rect("pause").unwrap();
    assert_eq!(screen.hit([x + 2., y + 2.], &boxes), Some("pause"));
    assert_eq!(screen.hit([5., 5.], &boxes), None);
}

#[test]
fn a_modal_keeps_clicks_and_the_dpad_to_itself() {
    let (mut screen, boxes) = screen(pause_menu(true));
    assert_eq!(
        screen.hit([5., 5.], &boxes),
        None,
        "the shop is behind the modal"
    );
    assert!(screen.swallows_world_clicks());
    screen.navigate([0., 1.], &boxes);
    assert_eq!(screen.navigation.as_deref(), Some("resume"));
    assert_eq!(screen.focus_order(), ["resume", "music", "quit"]);
    screen.set(
        "pause",
        blockloom_core::ui::UiProp::Visible,
        &Evaluated::Bool(false),
    );
    assert_eq!(screen.hit([5., 5.], &boxes), Some("shop"));
}

#[test]
fn the_dpad_walks_down_and_back_up() {
    let (mut screen, boxes) = screen(pause_menu(false));
    let fired = screen.navigate([0., 1.], &boxes);
    assert_eq!(screen.navigation.as_deref(), Some("resume"));
    assert!(fired.contains(&Fired::Event {
        id: "pause".into(),
        event: "focus"
    }));
    screen.navigate([0., 1.], &boxes);
    screen.navigate([0., 1.], &boxes);
    assert_eq!(screen.navigation.as_deref(), Some("quit"));
    screen.navigate([0., 1.], &boxes);
    assert_eq!(
        screen.navigation.as_deref(),
        Some("quit"),
        "nothing further down"
    );
    screen.navigate([0., -1.], &boxes);
    assert_eq!(screen.navigation.as_deref(), Some("music"));
    let fired = screen.confirm();
    assert!(fired.contains(&Fired::Changed {
        id: "music".into(),
        value: Evaluated::Bool(true)
    }));
    assert!(fired.contains(&Fired::Clicked("pause".into())));
}

#[test]
fn a_disabled_parent_takes_its_children_out_of_reach() {
    let (mut screen, boxes) = screen(pause_menu(false));
    screen.set(
        "pause",
        blockloom_core::ui::UiProp::Enabled,
        &Evaluated::Bool(false),
    );
    assert_eq!(screen.hit(centre(&boxes, "quit"), &boxes), None);
}

#[test]
fn pressing_releasing_and_dragging_a_slider() {
    let (mut screen, boxes) = screen(json!({"nodes": [
        {"name": "volume", "widget": {"kind": "Slider", "range": [0., 10.], "value": 0.0},
         "tooltip": "How loud",
         "place": {"mode": at([0., 0.], [100., 100.]), "size": [200., 20.]}}
    ]}));
    let mut pointer = Pointer::default();
    let down = Button {
        down: true,
        pressed: true,
        released: false,
    };
    let fired = screen.pointer(&mut pointer, Some([110., 110.]), down, &boxes);
    assert!(fired.contains(&Fired::Event {
        id: "volume".into(),
        event: "press"
    }));
    assert!(screen.get("volume").unwrap().pressed);
    assert!(screen.shown_id("__tooltip"));
    let held = Button {
        down: true,
        ..Button::default()
    };
    let fired = screen.pointer(&mut pointer, Some([200., 110.]), held, &boxes);
    assert!(fired.contains(&Fired::Changed {
        id: "volume".into(),
        value: Evaluated::Number(5.)
    }));
    let up = Button {
        released: true,
        ..Button::default()
    };
    let fired = screen.pointer(&mut pointer, Some([500., 500.]), up, &boxes);
    assert!(fired.contains(&Fired::Event {
        id: "volume".into(),
        event: "release"
    }));
    assert!(!screen.shown_id("__tooltip"));
}

#[test]
fn a_select_opens_and_a_row_picks_its_item() {
    let (mut screen, _) = screen(json!({"nodes": [
        {"name": "quality", "widget": {"kind": "Select", "items": ["Low", "High"]},
         "place": {"mode": at([0., 0.], [100., 100.]), "size": [160., 32.]}}
    ]}));
    screen.activate("quality");
    assert!(screen.get("quality").unwrap().expanded);
    let boxes = boxes(&mut screen);
    assert!(boxes.rect("quality::row:1").is_some());
    let fired = screen.activate("quality::row:1");
    assert!(fired.contains(&Fired::Changed {
        id: "quality".into(),
        value: Evaluated::Number(2.)
    }));
    assert!(!screen.get("quality").unwrap().expanded);
    boxes_after_close(&mut screen);
}

fn boxes_after_close(screen: &mut Screen) {
    let boxes = boxes(screen);
    assert!(boxes.rect("quality::row:1").is_none());
    assert_eq!(screen.get("quality").unwrap().text(), "High");
}

#[test]
fn clicking_an_input_gives_it_the_keyboard_and_stops_the_dpad() {
    let (mut screen, boxes) = screen(json!({"nodes": [
        {"name": "name", "widget": {"kind": "Input", "placeholder": "Name"},
         "place": {"mode": at([0., 0.], [100., 100.]), "size": [160., 32.]}},
        {"name": "go", "widget": {"kind": "Button", "caption": "Go"},
         "place": {"mode": at([0., 0.], [100., 200.]), "size": [160., 32.]}}
    ]}));
    screen.activate("name");
    assert_eq!(screen.focus(), Some("name"));
    assert!(screen.navigate([0., 1.], &boxes).is_empty());
    screen.set(
        "name",
        blockloom_core::ui::UiProp::Visible,
        &Evaluated::Bool(false),
    );
    assert_eq!(screen.focus(), None);
}
