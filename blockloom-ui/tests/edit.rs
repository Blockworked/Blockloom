//! Typing into an input and scrolling a list with the wheel, as Loom's
//! browser player hands them to the core.

use blockloom_core::ui_layers::Composed;
use blockloom_core::ui_tree::UiScreen;
use blockloom_core::value::Evaluated;
use blockloom_core::vm::Event;
use blockloom_ui::play::edit_json;
use blockloom_ui::{Act, Draw, Player, TextEdit, Viewport};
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

fn fired(player: &mut Player) -> Vec<Event> {
    player
        .take_acts()
        .into_iter()
        .filter_map(|a| match a {
            Act::Fire(e) => Some(e),
            _ => None,
        })
        .collect()
}

fn name_field() -> Value {
    json!([
        {"name": "name", "widget": {"kind": "Input", "placeholder": "Name"},
         "place": {"mode": at([0., 0.], [100., 100.]), "size": [160., 32.]}}
    ])
}

fn click(player: &mut Player, point: [f32; 2]) {
    player.pointer(Some(point), false);
    player.pointer(Some(point), true);
    player.pointer(Some(point), false);
    player.frame(0.);
}

#[test]
fn typing_goes_to_the_focused_input_and_fires_a_change() {
    let mut p = player(name_field());
    p.edit(&[TextEdit::Insert("x".into())]);
    assert_eq!(
        p.screen.get("name").unwrap().value,
        Evaluated::Text("".into())
    );
    assert_eq!(p.typing(), None);
    click(&mut p, [150., 115.]);
    assert_eq!(p.screen.focus(), Some("name"));
    let [x, y, w, h] = p.typing().unwrap();
    assert_eq!([x, y, w, h], [100., 100., 160., 32.]);
    p.take_acts();
    p.edit(&[
        TextEdit::Insert("Ada".into()),
        TextEdit::Step {
            delta: -1,
            extend: true,
        },
        TextEdit::Backspace,
        TextEdit::Insert("m".into()),
    ]);
    assert_eq!(
        p.screen.get("name").unwrap().value,
        Evaluated::Text("Adm".into())
    );
    assert!(fired(&mut p).contains(&Event::UiChanged {
        id: "name".into(),
        value: Evaluated::Text("Adm".into()),
    }));
    p.edit(&[TextEdit::SelectAll, TextEdit::Delete]);
    assert_eq!(
        p.screen.get("name").unwrap().value,
        Evaluated::Text("".into())
    );
    // Moving the caret changes nothing a script hears about.
    p.take_acts();
    p.edit(&[TextEdit::Home { extend: false }]);
    assert!(
        fired(&mut p)
            .iter()
            .all(|e| !matches!(e, Event::UiChanged { .. }))
    );
    p.edit(&[TextEdit::Release]);
    assert_eq!(p.screen.focus(), None);
    p.frame(0.);
    assert_eq!(p.typing(), None);
}

#[test]
fn an_input_method_composes_then_commits() {
    let mut p = player(name_field());
    click(&mut p, [150., 115.]);
    p.edit(&[TextEdit::Preedit("ni".into())]);
    let node = p.screen.get("name").unwrap();
    assert_eq!(node.value, Evaluated::Text("".into()));
    assert_eq!(node.display_text(true), "ni");
    p.edit(&[TextEdit::Commit("你".into())]);
    let node = p.screen.get("name").unwrap();
    assert_eq!(node.value, Evaluated::Text("你".into()));
    assert!(node.preedit.is_empty());
}

#[test]
fn control_characters_are_never_typed() {
    let mut p = player(name_field());
    click(&mut p, [150., 115.]);
    p.edit(&[TextEdit::Insert("a\nb\u{7}".into())]);
    assert_eq!(
        p.screen.get("name").unwrap().value,
        Evaluated::Text("ab".into())
    );
}

fn menu() -> Value {
    let items: Vec<_> = (0..20)
        .map(|i| {
            json!({"name": format!("level{i}"),
            "widget": {"kind": "Button", "caption": format!("Level {i}")},
            "place": {"size": [180., 40.]}})
        })
        .collect();
    json!([
        {"name": "menu", "widget": {"kind": "List"},
         "place": {"mode": at([0., 0.], [100., 100.]), "size": [200., 150.]},
         "children": items}
    ])
}

fn top_of(p: &Player, id: &str) -> f32 {
    p.draws()
        .unwrap()
        .items
        .iter()
        .find_map(|d| match d {
            Draw::Rect { id: i, at, .. } if i == id => Some(at.transform[5]),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{id} drew no box"))
}

#[test]
fn the_wheel_scrolls_the_list_under_the_pointer_and_stops_at_its_ends() {
    let mut p = player(menu());
    let before = top_of(&p, "level0");
    p.wheel([150., 150.], 50.);
    assert!(fired(&mut p).contains(&Event::UiEvent {
        id: "menu".into(),
        event: "scroll".into()
    }));
    p.frame(0.);
    assert_eq!(p.screen.get("menu").unwrap().scroll, 50.);
    assert!((top_of(&p, "level0") - (before - 50.)).abs() < 0.6);
    // Far past the end stops with the last row at the bottom.
    p.wheel([150., 150.], 100_000.);
    p.frame(0.);
    let scroll = p.screen.get("menu").unwrap().scroll;
    assert!(scroll > 50. && scroll < 100_000., "{scroll}");
    p.wheel([150., 150.], -100_000.);
    p.frame(0.);
    assert_eq!(p.screen.get("menu").unwrap().scroll, 0.);
    // Off the list nothing scrolls.
    p.take_acts();
    p.wheel([600., 600.], 50.);
    assert!(fired(&mut p).is_empty());
    assert_eq!(p.screen.get("menu").unwrap().scroll, 0.);
}

#[test]
fn a_list_view_scrolls_through_its_items() {
    let items: Vec<String> = (0..1000).map(|i| format!("Item {i}")).collect();
    let mut p = player(json!([
        {"name": "log", "widget": {"kind": "ListView", "items": items},
         "place": {"mode": at([0., 0.], [0., 0.]), "size": [200., 320.]}}
    ]));
    p.wheel([100., 100.], 32_000. - 320.);
    p.frame(0.);
    let scroll = p.screen.get("log").unwrap().scroll;
    assert!((scroll - (32_000. - 320.)).abs() < 1., "{scroll}");
    let shows_last =
        p.screen.ids().iter().any(|id| {
            id.starts_with("log::row:") && p.screen.get(id).unwrap().text() == "Item 999"
        });
    assert!(shows_last);
}

#[test]
fn a_page_sends_edits_as_json() {
    let edits = edit_json(
        r#"[["insert","hi"],["step",-1,true],["home"],["end",true],["selectAll"],
            ["backspace"],["delete"],["preedit","x"],["commit","y"],["release"]]"#,
    )
    .unwrap();
    assert_eq!(edits.len(), 10);
    assert_eq!(edits[0], TextEdit::Insert("hi".into()));
    assert_eq!(
        edits[1],
        TextEdit::Step {
            delta: -1,
            extend: true
        }
    );
    assert_eq!(edits[2], TextEdit::Home { extend: false });
    for bad in [
        "{}",
        "[[\"insert\"]]",
        "[[\"insert\",3]]",
        "[[\"type\",\"a\"]]",
        "[[\"step\",\"1\"]]",
        "[[\"home\",1]]",
        "nope",
    ] {
        assert!(edit_json(bad).is_none(), "{bad}");
    }
}

#[test]
fn text_grows_with_the_persons_text_size_and_survives_a_new_scene() {
    let label = json!([
        {"name": "hello", "widget": {"kind": "Label", "text": "Hello there"},
         "place": {"mode": at([0., 0.], [0., 0.])}}
    ]);
    let mut p = player(label.clone());
    let size = |p: &Player| {
        p.draws()
            .unwrap()
            .items
            .iter()
            .find_map(|d| match d {
                Draw::Text { id, segments, .. } if id == "hello" => Some(segments[0].size),
                _ => None,
            })
            .unwrap()
    };
    let normal = size(&p);
    p.set_text_scale(2.);
    assert!(p.frame(0.).is_some());
    assert!((size(&p) - normal * 2.).abs() < 0.01);
    p.set_text_scale(9.);
    assert_eq!(p.screen.text_scale(), 2.);
    let screen: UiScreen = serde_json::from_value(json!({ "nodes": label })).unwrap();
    p.load(Composed {
        document: screen.lower().unwrap(),
        ..Default::default()
    });
    assert_eq!(p.screen.text_scale(), 2.);
}
