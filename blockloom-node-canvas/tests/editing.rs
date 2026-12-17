//! Study 048's correctness oracle on a small graph: links, refusals, undo,
//! placement, keyboard against pointer, and accessible names.
mod common;

use blockloom_node_canvas::{
    Canvas, CanvasDocument, Cursor, Endpoint, GraphDocument, History, Hit, Key, Mods, Outcome,
    Side, Socket,
};
use common::*;
use serde_json::json;

const SIZE: (f32, f32) = (1200., 800.);

fn drag(canvas: &mut Canvas, doc: &mut GraphDocument, from: (f32, f32), to: (f32, f32)) {
    canvas.pointer_down(doc, from);
    canvas.pointer_move(doc, ((from.0 + to.0) / 2., (from.1 + to.1) / 2.));
    canvas.pointer_up(doc, to);
}

fn click(canvas: &mut Canvas, doc: &mut GraphDocument, at: (f32, f32)) {
    canvas.pointer_down(doc, at);
    canvas.pointer_up(doc, at);
}

fn press(canvas: &mut Canvas, doc: &mut GraphDocument, keys: &[Key]) {
    for &k in keys {
        canvas.key(doc, k, Mods::default());
    }
}

fn positions(canvas: &Canvas) -> Vec<(String, (f32, f32))> {
    canvas
        .view
        .cards
        .iter()
        .map(|c| (c.id.clone(), canvas.placement.get(&c.id).unwrap()))
        .collect()
}

fn socket(node: &str, side: Side, port: &str) -> Socket {
    Socket {
        side,
        at: Endpoint::new(node, port),
    }
}

#[test]
fn a_dragged_link_is_one_edit_and_undo_restores_everything() {
    let mut doc = small();
    let mut canvas = Canvas::new(&doc, SIZE);
    let at = card_point(&canvas, "m1");
    click(&mut canvas, &mut doc, at);
    let before_graph = doc.graph().clone();
    let before_places = positions(&canvas);
    let from = socket_point(&canvas, "n2", Side::Output, "b");
    let to = socket_point(&canvas, "m1", Side::Input, "y");
    drag(&mut canvas, &mut doc, from, to);
    assert_eq!(doc.graph().edges.len(), before_graph.edges.len() + 1);
    assert_eq!(
        canvas.view.source(&Endpoint::new("m1", "y")),
        Some(&Endpoint::new("n2", "b"))
    );
    assert_eq!(canvas.message.as_deref(), Some("Linked Noise b to Mix y"));
    assert!(canvas.pending.is_none());

    // Select something else, then undo: graph, selection and places come back.
    let at = card_point(&canvas, "c1");
    click(&mut canvas, &mut doc, at);
    assert!(canvas.undo(&mut doc));
    assert_eq!(doc.graph(), &before_graph);
    assert_eq!(canvas.selected.as_deref(), Some("m1"));
    assert_eq!(positions(&canvas), before_places);
    assert!(canvas.redo(&mut doc));
    assert_eq!(doc.graph().edges.len(), before_graph.edges.len() + 1);
}

#[test]
fn refused_links_change_nothing_but_the_message() {
    let mut doc = small();
    let mut canvas = Canvas::new(&doc, SIZE);
    let graph = doc.graph().clone();
    let places = positions(&canvas);

    // A field output can't feed a mask input; the first port stays pending.
    let at = socket_point(&canvas, "n1", Side::Output, "a");
    click(&mut canvas, &mut doc, at);
    assert_eq!(canvas.pending, Some(socket("n1", Side::Output, "a")));
    let at = socket_point(&canvas, "c1", Side::Input, "m");
    click(&mut canvas, &mut doc, at);
    assert_eq!(
        canvas.message.as_deref(),
        Some("A field output can't feed a mask input: link ports of the same type")
    );
    assert_eq!(canvas.pending, Some(socket("n1", Side::Output, "a")));
    assert_eq!(doc.graph(), &graph);
    assert_eq!(positions(&canvas), places);

    // A loop: m1 already reads n1, so m1 may not feed n1 (n1 has no inputs,
    // so loop through a second mixer instead).
    canvas.pending = None;
    let mut doc2 = small();
    doc2.commit(
        blockloom_node_canvas::CanvasEdit::Add {
            node: "mix".into(),
            at: (900., 40.),
        },
        Default::default(),
    )
    .unwrap();
    doc2.commit(
        blockloom_node_canvas::CanvasEdit::Connect {
            from: Endpoint::new("m1", "a"),
            to: Endpoint::new("mix_1", "x"),
        },
        Default::default(),
    )
    .unwrap();
    let mut canvas2 = Canvas::new(&doc2, SIZE);
    let graph2 = doc2.graph().clone();
    let places2 = positions(&canvas2);
    let from = socket_point(&canvas2, "mix_1", Side::Output, "a");
    let to = socket_point(&canvas2, "m1", Side::Input, "x");
    drag(&mut canvas2, &mut doc2, from, to);
    assert!(
        canvas2
            .message
            .as_deref()
            .unwrap()
            .starts_with("That link would make a loop")
    );
    assert_eq!(doc2.graph(), &graph2);
    assert_eq!(positions(&canvas2), places2);
    assert_eq!(canvas2.pending, Some(socket("mix_1", Side::Output, "a")));

    // Two outputs or two inputs never link.
    canvas2.pending = None;
    let a = socket("n1", Side::Output, "a");
    let b = socket("n2", Side::Output, "a");
    assert!(canvas2.link(&mut doc2, &a, &b).is_err());
    assert_eq!(doc2.graph(), &graph2);
}

#[test]
fn moving_or_adding_a_card_leaves_the_others_where_they_are() {
    let mut doc = small();
    let mut canvas = Canvas::new(&doc, SIZE);
    let before = positions(&canvas);
    let grab = card_point(&canvas, "n2");
    drag(&mut canvas, &mut doc, grab, (grab.0 + 30., grab.1 + 200.));
    let after = positions(&canvas);
    for ((id, a), (_, b)) in before.iter().zip(&after) {
        if id == "n2" {
            let z = canvas.viewport.zoom;
            assert!(((b.0 - a.0) - 30. / z).abs() < 0.01 && ((b.1 - a.1) - 200. / z).abs() < 0.01);
        } else {
            assert_eq!(a, b, "{id} moved");
        }
    }
    // The move is one undoable edit kept with the graph.
    assert_eq!(canvas.view.card("n2").unwrap().at, Some(after[1].1));

    canvas.add(&mut doc, "mix", (500., 500.)).unwrap();
    let added = canvas.selected.clone().unwrap();
    assert_eq!(added, "mix_1");
    assert_eq!(canvas.cursor, Cursor::Card(added.clone()));
    assert_eq!(canvas.placement.get(&added), Some((500., 500.)));
    for (id, at) in &after {
        assert_eq!(canvas.placement.get(id), Some(*at), "{id} moved");
    }

    // Undo the add, then the move.
    assert!(canvas.undo(&mut doc));
    assert!(canvas.view.card(&added).is_none());
    assert_eq!(canvas.selected.as_deref(), Some("n2"));
    assert!(canvas.undo(&mut doc));
    assert_eq!(positions(&canvas), before);
}

#[test]
fn removing_a_card_takes_its_links_and_undo_brings_all_back() {
    let mut doc = small();
    let mut canvas = Canvas::new(&doc, SIZE);
    let graph = doc.graph().clone();
    let places = positions(&canvas);
    let at = card_point(&canvas, "m1");
    click(&mut canvas, &mut doc, at);
    let out = canvas.key(&mut doc, Key::Delete, Mods::default());
    assert_eq!(out, Outcome::Handled);
    assert!(doc.graph().nodes.iter().all(|n| n.id != "m1"));
    assert!(doc.graph().edges.is_empty());
    assert!(doc.graph().outputs.is_empty());
    assert_eq!(canvas.selected, None);
    canvas.undo(&mut doc);
    assert_eq!(doc.graph(), &graph);
    assert_eq!(positions(&canvas), places);
    assert_eq!(canvas.selected.as_deref(), Some("m1"));
}

/// Build the same link by pointer and by keyboard alone: same graph, same
/// selection, nothing pending.
#[test]
fn the_keyboard_reaches_what_the_pointer_does() {
    let mut by_pointer = small();
    let mut pc = Canvas::new(&by_pointer, SIZE);
    let at = card_point(&pc, "n2");
    click(&mut pc, &mut by_pointer, at);
    let at = socket_point(&pc, "n2", Side::Output, "b");
    click(&mut pc, &mut by_pointer, at);
    let at = socket_point(&pc, "m1", Side::Input, "y");
    click(&mut pc, &mut by_pointer, at);

    let mut by_keys = small();
    let mut kc = Canvas::new(&by_keys, SIZE);
    // Walk to n2 with arrows: start on the card nearest the view's corner.
    kc.key(&mut by_keys, Key::Down, Mods::default());
    let mut guard = 0;
    while kc.cursor != Cursor::Card("n2".into()) && guard < 8 {
        kc.key(&mut by_keys, Key::Down, Mods::default());
        guard += 1;
    }
    assert_eq!(kc.cursor, Cursor::Card("n2".into()));
    press(&mut kc, &mut by_keys, &[Key::Space, Key::Enter, Key::Down]);
    assert_eq!(kc.cursor, Cursor::Port(socket("n2", Side::Output, "b")));
    assert!(
        kc.cursor_label()
            .starts_with("b output of Noise, number, feeds 0 inputs")
    );
    press(&mut kc, &mut by_keys, &[Key::Enter]);
    assert_eq!(kc.pending, Some(socket("n2", Side::Output, "b")));
    // Escape cancels, and so does Enter again on the same port.
    press(&mut kc, &mut by_keys, &[Key::Escape]);
    assert!(kc.pending.is_none());
    press(&mut kc, &mut by_keys, &[Key::Enter, Key::Enter]);
    assert!(kc.pending.is_none());
    press(&mut kc, &mut by_keys, &[Key::Enter]);
    // Up past the first port returns to the card with the link still pending.
    press(&mut kc, &mut by_keys, &[Key::Up, Key::Up]);
    assert_eq!(kc.cursor, Cursor::Card("n2".into()));
    assert_eq!(kc.pending, Some(socket("n2", Side::Output, "b")));
    press(&mut kc, &mut by_keys, &[Key::Right]);
    assert_eq!(kc.cursor, Cursor::Card("m1".into()));
    press(&mut kc, &mut by_keys, &[Key::Enter]);
    assert_eq!(kc.cursor, Cursor::Port(socket("m1", Side::Input, "x")));
    press(&mut kc, &mut by_keys, &[Key::Down]);
    assert!(
        kc.cursor_label()
            .ends_with("not connected, press Enter to link from b")
    );
    press(&mut kc, &mut by_keys, &[Key::Enter]);

    assert_eq!(by_keys.graph(), by_pointer.graph());
    assert_eq!(kc.selected, pc.selected);
    assert_eq!(kc.pending, None);
    assert_eq!(pc.pending, None);
    assert_eq!(kc.message, pc.message);

    // Delete on a linked input unlinks it; Ctrl+Z asks the host to undo.
    press(&mut kc, &mut by_keys, &[Key::Delete]);
    assert!(by_keys.graph().edges.iter().all(|e| e.to != "m1.y"));
    let undo = kc.key(
        &mut by_keys,
        Key::Char('z'),
        Mods {
            command: true,
            shift: false,
        },
    );
    assert_eq!(undo, Outcome::Undo);
    kc.undo(&mut by_keys);
    assert_eq!(by_keys.graph(), by_pointer.graph());
}

#[test]
fn values_are_checked_by_their_schema() {
    let mut doc = small();
    let mut canvas = Canvas::new(&doc, SIZE);
    let out = canvas.key(&mut doc, Key::Char('e'), Mods::default());
    assert_eq!(out, Outcome::Ignored, "no cursor yet");
    canvas.cursor = Cursor::Card("m1".into());
    assert_eq!(
        canvas.key(&mut doc, Key::Char('e'), Mods::default()),
        Outcome::EditParams("m1".into())
    );
    assert!(
        canvas
            .set_param(&mut doc, "m1", "amount", json!(2.0))
            .is_err()
    );
    assert!(
        canvas
            .set_param(&mut doc, "m1", "amount", json!("lots"))
            .is_err()
    );
    assert!(
        canvas
            .set_param(&mut doc, "m1", "colour", json!(1))
            .is_err()
    );
    canvas
        .set_param(&mut doc, "m1", "amount", json!(0.25))
        .unwrap();
    assert_eq!(canvas.view.card("m1").unwrap().param("amount"), json!(0.25));
    assert_eq!(
        canvas.view.card("m1").unwrap().param("missing"),
        json!(null)
    );
    assert_eq!(canvas.view.card("n1").unwrap().param("scale"), json!(1.0));
}

#[test]
fn hits_find_sockets_before_cards_and_names_say_what_a_port_is() {
    let doc = small();
    let canvas = Canvas::new(&doc, SIZE);
    let s = socket_point(&canvas, "m1", Side::Input, "x");
    assert_eq!(
        hit(&canvas, s),
        Some(Hit::Socket(socket("m1", Side::Input, "x")))
    );
    let card = card_point(&canvas, "m1");
    assert!(matches!(hit(&canvas, card), Some(Hit::Header(_))));
    let label =
        blockloom_node_canvas::access::port(&canvas.view, &socket("m1", Side::Input, "x"), None);
    assert_eq!(label, "x input of Mix, field, from Noise a");
    let label = blockloom_node_canvas::access::port(
        &canvas.view,
        &socket("c1", Side::Input, "m"),
        Some(&socket("c1", Side::Input, "m")),
    );
    assert_eq!(
        label,
        "m input of Cut, mask, not connected, needed, linking from here"
    );
    let c1 = canvas.view.card("c1").unwrap();
    assert_eq!(
        blockloom_node_canvas::access::card(&canvas.view, c1, true),
        "Cut card, 1 input, 1 output, 1 problem, selected"
    );
    assert!(
        canvas
            .cursor_label()
            .starts_with("Node graph, 4 cards, 1 link")
    );
}

#[test]
fn layout_saves_beside_the_graph_and_comes_back() {
    let mut doc = small();
    let mut canvas = Canvas::new(&doc, SIZE);
    let grab = card_point(&canvas, "c1");
    drag(&mut canvas, &mut doc, grab, (grab.0 + 100., grab.1));
    assert!(doc.dirty());
    let saved = doc.to_json();
    assert!(!doc.dirty());
    assert!(saved["layout"]["c1"].is_array());
    let again = GraphDocument::from_json(schemas(), &saved).unwrap();
    assert_eq!(again.graph(), doc.graph());
    let reopened = Canvas::new(&again, SIZE);
    assert_eq!(positions(&reopened)[3], positions(&canvas)[3]);
    // A card from a plugin that isn't loaded still shows, with a problem.
    let mut odd = saved.clone();
    odd["nodes"][3]["node"] = json!("gone");
    let odd = GraphDocument::from_json(schemas(), &odd).unwrap();
    let view = odd.view();
    assert_eq!(view.card("c1").unwrap().schema.title, "Missing gone");
    assert!(
        view.problems
            .iter()
            .any(|p| p.text.starts_with("No loaded plugin offers a gone card"))
    );
}

#[test]
fn a_moved_link_from_a_fed_input_replaces_its_source() {
    let mut doc = small();
    let mut canvas = Canvas::new(&doc, SIZE);
    let from = socket_point(&canvas, "n2", Side::Output, "a");
    let to = socket_point(&canvas, "m1", Side::Input, "x");
    drag(&mut canvas, &mut doc, from, to);
    assert_eq!(doc.graph().edges.len(), 1);
    assert_eq!(doc.graph().edges[0].from, "n2.a");
    assert!(canvas.undo(&mut doc));
    assert_eq!(doc.graph().edges[0].from, "n1.a");
    // A drag that ends on empty board cancels.
    let empty = canvas.viewport.to_screen((-500., -500.));
    drag(&mut canvas, &mut doc, from, empty);
    assert_eq!(canvas.message.as_deref(), Some("Link cancelled"));
    assert!(canvas.pending.is_none());
    assert!(doc.can_redo());
    assert!(History::redo(&mut doc).is_some());
}

#[test]
fn a_loaded_loop_is_reported_until_an_edit_breaks_it() {
    let text = json!({
        "nodes": [
            {"id": "m1", "node": "mix", "params": {}},
            {"id": "m2", "node": "mix", "params": {}}
        ],
        "edges": [
            {"from": "m1.a", "to": "m2.x"},
            {"from": "m2.a", "to": "m1.x"}
        ],
        "outputs": ["m2.a"]
    });
    let mut doc = GraphDocument::from_json(schemas(), &text).unwrap();
    let general = |doc: &GraphDocument| doc.view().problems.iter().any(|p| p.node.is_none());
    assert!(general(&doc));
    let mut canvas = Canvas::new(&doc, SIZE);
    canvas
        .disconnect(&mut doc, &Endpoint::parse("m1.x").unwrap())
        .unwrap();
    assert!(!general(&doc));
    assert!(canvas.undo(&mut doc));
    assert!(general(&doc));
    assert!(canvas.redo(&mut doc));
    assert!(!general(&doc));
}
