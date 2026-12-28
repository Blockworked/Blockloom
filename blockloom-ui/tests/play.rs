//! A screen at play without a renderer: what Loom's browser player keeps
//! beside its VM. Effects in, input in, events and writes out, paint on
//! demand.

use blockloom_core::ui::{UiElement, UiKind, UiProp, UiSource};
use blockloom_core::ui_layers::Composed;
use blockloom_core::ui_tree::UiScreen;
use blockloom_core::value::Evaluated;
use blockloom_core::vm::{Effect, Event};
use blockloom_ui::{Act, Draw, Player, Viewport};
use serde_json::{Value, json};

fn at(anchor: [f32; 2], position: [f32; 2]) -> Value {
    json!({"Anchored": {"anchor_min": anchor, "anchor_max": anchor, "pivot": anchor, "position": position}})
}

fn player(nodes: Value) -> Player {
    let screen: UiScreen = serde_json::from_value(json!({ "nodes": nodes })).unwrap();
    let mut player = Player::default();
    player.load(Composed {
        document: screen.lower().unwrap(),
        ..Default::default()
    });
    player.set_viewport(
        Viewport {
            physical: [960, 720],
            scale_factor: 1.,
        },
        [0.; 4],
    );
    player.frame(0.);
    player
}

fn menu() -> Value {
    json!([
        {"name": "play", "widget": {"kind": "Button", "caption": "Play"},
         "place": {"mode": at([0., 0.], [0., 0.]), "size": [200., 60.]},
         "actions": [{"on": "Click", "run": {"Broadcast": {"message": " start "}}}]},
        {"name": "score", "widget": {"kind": "Label", "caption": "0"},
         "place": {"mode": at([1., 0.], [0., 0.]), "size": [200., 40.]},
         "bindings": [{"property": "Text", "source": {"Variable": {"name": "score"}}}]},
        {"name": "volume", "widget": {"kind": "Slider", "range": [0., 10.]},
         "place": {"mode": at([0., 1.], [0., 0.]), "size": [200., 40.]},
         "bindings": [{"property": "Value", "source": {"Variable": {"name": "volume"}}, "two_way": true}]}
    ])
}

fn fired(acts: &[Act]) -> Vec<Event> {
    acts.iter()
        .filter_map(|a| match a {
            Act::Fire(e) => Some(e.clone()),
            _ => None,
        })
        .collect()
}

fn text(player: &mut Player, id: &str) -> String {
    player.screen.get(id).unwrap().text()
}

#[test]
fn a_press_on_a_button_clicks_it_and_runs_its_actions() {
    let mut p = player(menu());
    p.pointer(Some([100., 30.]), false);
    p.pointer(Some([100., 30.]), true);
    assert!(p.took_press);
    let events = fired(&p.take_acts());
    assert!(events.contains(&Event::UiClicked { id: "play".into() }));
    assert!(events.contains(&Event::Message("start".into())));
    assert!(events.contains(&Event::UiEvent {
        id: "play".into(),
        event: "press".into()
    }));
    // Off every widget, the world gets the press.
    p.pointer(Some([480., 360.]), false);
    p.pointer(Some([480., 360.]), true);
    assert!(!p.took_press);
    assert!(
        !fired(&p.take_acts())
            .iter()
            .any(|e| matches!(e, Event::UiClicked { .. }))
    );
}

#[test]
fn bindings_show_their_source_and_put_back_what_a_script_wrote() {
    let mut p = player(menu());
    let read = |s: &UiSource| match s {
        UiSource::Variable { name, .. } if name == "score" => Some(Evaluated::Number(7.)),
        _ => None,
    };
    p.bind(None, &[], read);
    assert_eq!(text(&mut p, "score"), "7");
    p.apply(&Effect::SetUiProp {
        id: "score".into(),
        prop: UiProp::Text,
        value: Evaluated::Text("oops".into()),
    });
    assert_eq!(text(&mut p, "score"), "oops");
    p.bind(Some(vec![]), &[], read);
    assert_eq!(text(&mut p, "score"), "7");
}

#[test]
fn dragging_a_two_way_slider_writes_its_variable() {
    let mut p = player(menu());
    p.bind(None, &[], |_| Some(Evaluated::Number(0.)));
    p.frame(0.);
    // The slider sits bottom left, 200 wide: press at three quarters.
    p.pointer(Some([150., 700.]), true);
    let acts = p.take_acts();
    assert!(fired(&acts).iter().any(|e| matches!(
        e,
        Event::UiChanged { id, .. } if id == "volume"
    )));
    p.bind(Some(vec![]), &[], |_| Some(Evaluated::Number(0.)));
    let writes: Vec<_> = p
        .take_acts()
        .into_iter()
        .filter_map(|a| match a {
            Act::Write { name, value, .. } => Some((name, value)),
            _ => None,
        })
        .collect();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, "volume");
    let value = writes[0].1.as_number().unwrap();
    assert!((6.0..=9.0).contains(&value), "{value}");
    // The value a person gave stands until the variable says otherwise.
    assert_eq!(
        p.screen.get("volume").unwrap().value,
        Evaluated::Number(value)
    );
}

#[test]
fn shown_elements_draw_and_an_unchanged_frame_draws_nothing_new() {
    let mut p = player(json!([]));
    assert!(p.frame(0.016).is_none());
    assert!(p.apply(&Effect::ShowElement {
        element: UiElement {
            id: "hp".into(),
            kind: UiKind::Label,
            content: "HP 3".into(),
            size: [120., 30.],
            ..Default::default()
        }
    }));
    let draws = p.frame(0.016).expect("a new element draws");
    assert!(draws.of("hp").any(|d| matches!(d, Draw::Text { .. })));
    assert!(p.frame(0.016).is_none());
    assert!(!p.apply(&Effect::SetPaused { paused: true }));
    p.apply(&Effect::SetUiProp {
        id: "nobody".into(),
        prop: UiProp::Text,
        value: Evaluated::Text("x".into()),
    });
    assert!(matches!(p.take_acts()[..], [Act::Error(_)]));
}

#[test]
fn a_closed_layer_opens_by_name() {
    let screen: UiScreen = serde_json::from_value(json!({"nodes": [
        {"name": "pause", "widget": {"kind": "Panel"}, "place": {"mode": at([0.5, 0.5], [0., 0.]), "size": [300., 200.]}}
    ]}))
    .unwrap();
    let mut p = Player::default();
    p.load(Composed {
        document: screen.lower().unwrap(),
        closed: vec!["pause".into()],
        screens: vec![("screens/Pause.blockui".into(), vec!["pause".into()])],
        spaces: vec![Default::default()],
        ..Default::default()
    });
    assert_eq!(
        p.screen_states(),
        vec![("screens/Pause.blockui".into(), false)]
    );
    assert!(p.apply(&Effect::SetScreenOpen {
        screen: "pause".into(),
        open: true
    }));
    assert!(p.screen_states()[0].1);
    assert!(p.senses()["pause"].shown);
    p.apply(&Effect::SetScreenOpen {
        screen: "Inventory".into(),
        open: true,
    });
    assert!(matches!(p.take_acts()[..], [Act::Error(_)]));
}

#[test]
fn the_paint_goes_to_a_page_as_kinds_boxes_and_css_colors() {
    let p = player(menu());
    let paint = blockloom_ui::play::paint_json(p.draws().unwrap());
    let items = paint["items"].as_array().unwrap();
    let rect = items.iter().find(|i| i[0] == "r").unwrap();
    assert_eq!(rect[1].as_array().unwrap().len(), 6);
    assert!(rect[3].as_str().unwrap().starts_with("rgba("));
    let words = items.iter().find(|i| i[0] == "t").unwrap();
    assert!(words[3].as_array().unwrap().iter().any(|s| s[0] == "Play"));
}

#[test]
fn a_page_names_nodes_by_string_and_its_requests_reach_them() {
    let mut p = player(menu());
    let access = blockloom_ui::play::access_json(&p.access().unwrap());
    let nodes = access["nodes"].as_array().unwrap();
    let button = nodes
        .iter()
        .find(|pair| pair[1]["role"] == "button")
        .unwrap();
    let id = button[0].as_str().unwrap();
    // Each id a JavaScript number couldn't keep is text, children too.
    let root = access["tree"]["root"].as_str().unwrap();
    let window = nodes.iter().find(|pair| pair[0] == root).unwrap();
    assert!(
        window[1]["properties"]["children"]
            .as_array()
            .unwrap()
            .iter()
            .any(|child| child == id)
    );
    let request = format!(r#"{{"action":"click","targetNode":"{id}"}}"#);
    let request = blockloom_ui::play::action_json(&request).unwrap();
    p.act(&request);
    assert!(
        p.take_acts()
            .iter()
            .any(|act| matches!(act, Act::Fire(Event::Message(m)) if m == "start"))
    );
    assert!(blockloom_ui::play::action_json(r#"{"action":"click","targetNode":5}"#).is_none());
    assert!(blockloom_ui::play::action_json("[]").is_none());
}

#[test]
fn touch_only_widgets_wait_for_the_page_to_say_touch_is_in_use() {
    let nodes = json!([
        {"name": "thumbs", "widget": {"kind": "Panel"}, "touch": {"touch_only": true},
         "children": [{"name": "hop", "widget": {"kind": "Label", "text": "Hop"}}]},
        {"name": "score", "widget": {"kind": "Label", "text": "0"}}
    ]);
    let mut player = player(nodes.clone());
    let shows = |player: &Player, id: &str| player.screen.shown_id(id);
    assert!(!shows(&player, "hop") && shows(&player, "score"));
    player.set_touch(true);
    assert!(shows(&player, "hop"));
    // The next scene remembers.
    let screen: UiScreen = serde_json::from_value(json!({ "nodes": nodes })).unwrap();
    player.load(Composed {
        document: screen.lower().unwrap(),
        ..Default::default()
    });
    assert!(shows(&player, "hop"));
    player.set_touch(false);
    assert!(!shows(&player, "hop"));
}
