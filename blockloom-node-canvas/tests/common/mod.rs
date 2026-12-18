#![allow(dead_code)]
use blockloom_node_canvas::{Canvas, GraphDocument, Hit, Side, Socket, view::Viewport};
use blockloom_plugin_api::generation::{GraphDef, NodeSchema};
use serde_json::{Value, json};

/// Sources make a field and a number; mixers read one of each and make both;
/// a mask filter reads a mask.
pub fn schemas() -> Vec<NodeSchema> {
    serde_json::from_value(json!([
        {"name": "noise", "title": "Noise", "outputs": [
            {"name": "a", "type": "field"}, {"name": "b", "type": "number"}],
         "params": [{"name": "scale", "type": "number", "default": 1.0, "min": 0.0}]},
        {"name": "mix", "title": "Mix",
         "inputs": [{"name": "x", "type": "field"}, {"name": "y", "type": "number", "optional": true}],
         "outputs": [{"name": "a", "type": "field"}, {"name": "b", "type": "number"}],
         "params": [{"name": "amount", "type": "number", "default": 0.5, "min": 0.0, "max": 1.0}]},
        {"name": "cut", "title": "Cut", "inputs": [{"name": "m", "type": "mask"}],
         "outputs": [{"name": "m", "type": "mask"}]}
    ]))
    .unwrap()
}

pub fn small() -> GraphDocument {
    let graph: GraphDef = serde_json::from_value(json!({
        "nodes": [
            {"id": "n1", "node": "noise"},
            {"id": "n2", "node": "noise", "params": {"scale": 4.0}},
            {"id": "m1", "node": "mix"},
            {"id": "c1", "node": "cut"}
        ],
        "edges": [{"from": "n1.a", "to": "m1.x"}],
        "outputs": ["m1.a"]
    }))
    .unwrap();
    GraphDocument::new(schemas(), graph)
}

/// `n` cards in a seeded DAG: 16 sources, then mixers each fed a field and a
/// number from earlier cards, about two links per card.
pub fn large(n: usize) -> Value {
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for i in 0..n {
        if i < 16 {
            nodes.push(json!({"id": format!("s{i}"), "node": "noise"}));
            continue;
        }
        nodes.push(json!({"id": format!("k{i}"), "node": "mix"}));
        let name = |j: usize| {
            if j < 16 {
                format!("s{j}")
            } else {
                format!("k{j}")
            }
        };
        // Mostly recent cards, so the board has depth as well as width.
        let near = |r: usize| i - 1 - r.min(i - 1);
        let a = near(next(48));
        let b = near(next(i));
        edges.push(json!({"from": format!("{}.a", name(a)), "to": format!("k{i}.x")}));
        edges.push(json!({"from": format!("{}.b", name(b)), "to": format!("k{i}.y")}));
    }
    json!({"nodes": nodes, "edges": edges, "outputs": [format!("k{}.a", n - 1)]})
}

/// The screen point of a socket's centre.
pub fn socket_point(canvas: &Canvas, node: &str, side: Side, port: &str) -> (f32, f32) {
    let s = Socket {
        side,
        at: blockloom_node_canvas::Endpoint::new(node, port),
    };
    let p = canvas.scene.socket_at(&canvas.view, &s).unwrap();
    canvas.viewport.to_screen(p)
}

pub fn card_point(canvas: &Canvas, node: &str) -> (f32, f32) {
    let r = canvas.scene.rects[canvas.scene.card(node).unwrap()];
    canvas.viewport.to_screen((r.x + 60., r.y + 10.))
}

pub fn hit(canvas: &Canvas, at: (f32, f32)) -> Option<Hit> {
    canvas.scene.hit(&canvas.view, &canvas.viewport, at)
}

pub fn unit_view(size: (f32, f32)) -> Viewport {
    Viewport {
        pan: (0., 0.),
        zoom: 1.,
        size,
    }
}
