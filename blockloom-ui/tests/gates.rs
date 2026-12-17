//! The Phase 5 gate screens, laid out by the core alone from a UI v2 tree.

use blockloom_core::ui_tree::UiScreen;
use blockloom_ui::{Screen, Viewport};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Lays a screen out in a 960x720 window and gives each widget's top-left
/// corner and size by name.
fn lay_out(screen: Value) -> BTreeMap<String, ([f32; 2], [f32; 2])> {
    let screen: UiScreen = serde_json::from_value(screen).unwrap();
    let mut screen = Screen::new(&screen).unwrap();
    let mut interface = screen.lay_out(
        Viewport {
            physical: [960, 720],
            scale_factor: 1.,
        },
        [0.; 4],
    );
    interface
        .placed()
        .into_iter()
        .map(|p| {
            let corner = [
                p.transform[4] - p.size[0] / 2.,
                p.transform[5] - p.size[1] / 2.,
            ];
            (p.id, (corner, p.size))
        })
        .collect()
}

fn anchored(anchor: &str, position: [f32; 2]) -> Value {
    let point = match anchor {
        "TopLeft" => [0., 0.],
        "TopRight" => [1., 0.],
        _ => [0.5, 0.5],
    };
    json!({"Anchored": {"anchor_min": point, "anchor_max": point, "pivot": point, "position": position}})
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.5
}

#[test]
fn gate_a_hud_sits_in_its_corners() {
    let at = lay_out(json!({"nodes": [
        {"name": "score", "widget": {"kind": "Label", "text": "Score 0"},
         "place": {"mode": anchored("TopLeft", [16., 16.]), "size": [120., 24.]}},
        {"name": "health", "widget": {"kind": "Progress", "value": 70.0},
         "place": {"mode": anchored("TopRight", [-16., 16.]), "size": [200., 20.]}}
    ]}));
    let (score, _) = at["score"];
    let (health, size) = at["health"];
    assert!(near(score[0], 16.) && near(score[1], 16.), "{score:?}");
    assert!(
        near(health[0] + size[0], 960. - 16.) && near(health[1], 16.),
        "{health:?}"
    );
}

#[test]
fn gate_a_modal_centres_and_stacks_its_buttons() {
    let at = lay_out(json!({"nodes": [
        {"name": "pause", "widget": {"kind": "Panel", "title": "Paused", "modal": true},
         "place": {"mode": anchored("Center", [0., 0.]), "size": [300., 200.]},
         "children": [
            {"name": "resume", "widget": {"kind": "Button", "caption": "Resume"}},
            {"name": "quit", "widget": {"kind": "Button", "caption": "Quit"}}
         ]}
    ]}));
    let (pause, size) = at["pause"];
    assert!(near(pause[0], 330.) && near(pause[1], 260.), "{pause:?}");
    let (resume, _) = at["resume"];
    let (quit, quit_size) = at["quit"];
    assert!(resume[1] < quit[1]);
    for p in [resume, quit] {
        assert!(p[0] >= pause[0] && p[1] >= pause[1], "{p:?}");
    }
    assert!(quit[1] + quit_size[1] <= pause[1] + size[1] + 0.5);
}

#[test]
fn gate_an_inventory_grid_of_component_slots() {
    let cells: Vec<_> = (0..8)
        .map(|i| {
            json!({"name": format!("cell{i}"),
            "instance": {"component": "slot", "inputs": {"count": format!("{i}")}}})
        })
        .collect();
    let at = lay_out(json!({
        "components": {"slot": {
            "nodes": [{"name": "slot", "widget": {"kind": "Panel"}, "place": {"size": [64., 64.]},
                "children": [{"name": "count", "widget": {"kind": "Label", "text": "0"}}]}],
            "exports": [{"name": "count", "widget": "count", "path": "element.content"}]
        }},
        "nodes": [{"name": "bag", "widget": {"kind": "Grid"}, "spacing": {"columns": 4},
            "place": {"mode": anchored("Center", [0., 0.])}, "children": cells}]
    }));
    let slots: Vec<_> = (0..8).map(|i| at[&format!("cell{i}/slot")].0).collect();
    let mut xs: Vec<i32> = slots.iter().map(|p| p[0].round() as i32).collect();
    let mut ys: Vec<i32> = slots.iter().map(|p| p[1].round() as i32).collect();
    xs.sort();
    xs.dedup();
    ys.sort();
    ys.dedup();
    assert_eq!((xs.len(), ys.len()), (4, 2), "{slots:?}");
    assert!(near(slots[4][0], slots[0][0]) && slots[4][1] > slots[0][1]);
    assert!(at.contains_key("cell7/count"));
}

#[test]
fn gate_a_scroll_menu_runs_past_its_box() {
    let items: Vec<_> = (0..20)
        .map(|i| {
            json!({"name": format!("level{i}"),
            "widget": {"kind": "Button", "caption": format!("Level {i}")}})
        })
        .collect();
    let at = lay_out(json!({"nodes": [
        {"name": "menu", "widget": {"kind": "List"},
         "place": {"mode": anchored("Center", [0., 0.]), "size": [200., 150.]},
         "children": items}
    ]}));
    let (menu, size) = at["menu"];
    let (first, _) = at["level0"];
    let (last, _) = at["level19"];
    assert!(first[1] >= menu[1] - 0.5);
    assert!(
        last[1] > menu[1] + size[1],
        "{last:?} past {menu:?} {size:?}"
    );
}

#[test]
fn a_list_view_pools_only_the_rows_it_can_show() {
    let items: Vec<String> = (0..1000).map(|i| format!("Item {i}")).collect();
    let screen: UiScreen = serde_json::from_value(json!({"nodes": [
        {"name": "log", "widget": {"kind": "ListView", "items": items},
         "place": {"mode": anchored("Center", [0., 0.]), "size": [200., 320.]}}
    ]}))
    .unwrap();
    let mut screen = Screen::new(&screen).unwrap();
    screen.lay_out(
        Viewport {
            physical: [960, 720],
            scale_factor: 1.,
        },
        [0.; 4],
    );
    let rows = screen
        .ids()
        .iter()
        .filter(|id| id.starts_with("log::row:"))
        .count();
    assert!((10..=13).contains(&rows), "{rows} rows pooled");
    assert!(screen.get("log::extent").is_some());
}

#[test]
fn tab_pages_show_only_while_their_tab_is_picked() {
    let screen: UiScreen = serde_json::from_value(json!({"nodes": [
        {"name": "tabs", "widget": {"kind": "Tabs", "items": ["One", "Two"], "selected": 1.0},
         "place": {"mode": anchored("Center", [0., 0.]), "size": [300., 200.]},
         "children": [
            {"name": "first", "widget": {"kind": "Label", "text": "a"}, "page": 1},
            {"name": "second", "widget": {"kind": "Label", "text": "b"}, "page": 2}
         ]}
    ]}))
    .unwrap();
    let mut screen = Screen::new(&screen).unwrap();
    let viewport = Viewport {
        physical: [960, 720],
        scale_factor: 1.,
    };
    screen.lay_out(viewport, [0.; 4]);
    assert!(screen.shown_id("first") && !screen.shown_id("second"));
    screen.changed("tabs", blockloom_core::value::Evaluated::Number(2.));
    screen.lay_out(viewport, [0.; 4]);
    assert!(!screen.shown_id("first") && screen.shown_id("second"));
}
