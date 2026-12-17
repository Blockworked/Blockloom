//! The material graph as a node canvas document (study 048, slice 4). Cards
//! keep string ids while nodes stay in asset order, so removing a node
//! reindexes the graph but no card changes identity. Positions live only
//! here: the saved graph and its WESL are exactly what the material board
//! writes. The material panel opens it with Show canvas.
use super::{Node, ShaderGraph, connect, inputs, palette, remove, title};
use blockloom_node_canvas::{
    Applied, CanvasDocument, CanvasEdit, Endpoint, GraphView, History, Link, Memo, NodeCard,
    NodeId, Problem,
};
use blockloom_plugin_api::generation::NodeSchema;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// The board's own limit, kept here so both refuse the same graphs.
const MAX: usize = 128;
pub(super) const OUT: &str = "Out";
pub(super) const CHANNELS: [&str; 4] = ["Red", "Green", "Blue", "Alpha"];

/// A node type's catalogue name, stable across releases.
pub(super) fn kind(node: &Node) -> &'static str {
    match node {
        Node::Const { .. } => "const",
        Node::Time => "time",
        Node::Uv => "uv",
        Node::Base => "base",
        Node::Secondary => "secondary",
        Node::Speed => "speed",
        Node::Strength => "strength",
        Node::X { .. } => "x",
        Node::Y { .. } => "y",
        Node::Add { .. } => "add",
        Node::Mul { .. } => "mul",
        Node::Mix { .. } => "mix",
        Node::Sin { .. } => "sin",
        Node::Fract { .. } => "fract",
        Node::Step { .. } => "step",
        Node::Dot { .. } => "dot",
        Node::Smoothstep { .. } => "smoothstep",
    }
}

fn schema(node: &Node) -> NodeSchema {
    let mut node = node.clone();
    let inputs: Vec<Value> = inputs(&mut node)
        .into_iter()
        .map(|(name, _)| json!({"name": name, "type": "number"}))
        .collect();
    let params: Vec<Value> = if matches!(node, Node::Const { .. }) {
        CHANNELS
            .iter()
            .map(|name| json!({"name": name, "type": "number", "default": 1.0}))
            .collect()
    } else {
        Vec::new()
    };
    serde_json::from_value(json!({
        "name": kind(&node),
        "title": title(&node),
        "inputs": inputs,
        "outputs": [{"name": OUT, "type": "number"}],
        "params": params,
    }))
    .expect("material node schemas are well formed")
}

#[derive(Clone, PartialEq)]
struct State {
    graph: ShaderGraph,
    /// Card ids in node order.
    ids: Vec<NodeId>,
    layout: HashMap<NodeId, (f32, f32)>,
}

pub(crate) struct MaterialDocument {
    state: State,
    schemas: BTreeMap<&'static str, Arc<NodeSchema>>,
    next: u64,
    revision: u64,
    undo: Vec<(State, Memo)>,
    redo: Vec<(State, Memo)>,
}

impl MaterialDocument {
    pub(crate) fn new(graph: ShaderGraph) -> Self {
        let ids = (0..graph.nodes.len()).map(|i| format!("n{i}")).collect();
        let schemas = palette(0, 0)
            .iter()
            .map(|node| (kind(node), Arc::new(schema(node))))
            .collect();
        Self {
            next: graph.nodes.len() as u64,
            state: State {
                graph,
                ids,
                layout: HashMap::new(),
            },
            schemas,
            revision: 0,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub(crate) fn graph(&self) -> &ShaderGraph {
        &self.state.graph
    }

    /// The card for a node index.
    pub(crate) fn id(&self, index: usize) -> Option<&NodeId> {
        self.state.ids.get(index)
    }

    /// The node index behind a card.
    pub(crate) fn index(&self, id: &str) -> Option<usize> {
        self.state.ids.iter().position(|i| i == id)
    }

    fn slot(&self, to: &Endpoint) -> Result<(usize, usize), String> {
        let target = self.index(&to.node).ok_or("That card is gone.")?;
        let mut node = self.state.graph.nodes[target].clone();
        let slot = inputs(&mut node)
            .iter()
            .position(|(name, _)| *name == to.port)
            .ok_or("That card has no such input.")?;
        Ok((target, slot))
    }

    /// The new state an edit makes, or why it is refused.
    fn apply(&self, edit: &CanvasEdit, next: u64) -> Result<(State, Applied), String> {
        let mut state = self.state.clone();
        let mut applied = Applied::default();
        match edit {
            CanvasEdit::Move { id, at } => {
                self.index(id).ok_or("That card is gone.")?;
                state.layout.insert(id.clone(), *at);
            }
            CanvasEdit::Connect { from, to } => {
                if from.port != OUT {
                    return Err("Links start from a card's output.".into());
                }
                let source = self.index(&from.node).ok_or("That card is gone.")?;
                let (target, slot) = self.slot(to)?;
                connect(&mut state.graph, target, slot, source)?;
            }
            CanvasEdit::Disconnect { to } => {
                self.slot(to)?;
                return Err(
                    "Every material input needs a source. Link another card instead.".into(),
                );
            }
            CanvasEdit::Add { node, at } => {
                if state.graph.nodes.len() >= MAX {
                    return Err(format!("A graph supports up to {MAX} nodes."));
                }
                // As on the board: operations read the output and the base color.
                let base = state
                    .graph
                    .nodes
                    .iter()
                    .position(|n| *n == Node::Base)
                    .unwrap_or(state.graph.output);
                let made = palette(state.graph.output, base)
                    .into_iter()
                    .find(|n| kind(n) == node)
                    .ok_or_else(|| format!("There is no {node} node."))?;
                let id = format!("n{next}");
                state.graph.nodes.push(made);
                state.ids.push(id.clone());
                state.layout.insert(id.clone(), *at);
                applied.added = Some(id);
            }
            CanvasEdit::Remove { id } => {
                let index = self.index(id).ok_or("That card is gone.")?;
                remove(&mut state.graph, index)?;
                state.ids.remove(index);
                state.layout.remove(id);
            }
            CanvasEdit::Param { id, name, value } => {
                let index = self.index(id).ok_or("That card is gone.")?;
                let channel = CHANNELS
                    .iter()
                    .position(|c| c == name)
                    .ok_or("That card has no such value.")?;
                let Node::Const { color } = &mut state.graph.nodes[index] else {
                    return Err("That card has no values.".into());
                };
                let v = value
                    .as_f64()
                    .map(|v| v as f32)
                    .filter(|v| v.is_finite())
                    .ok_or("Enter a finite number for each channel.")?;
                color[channel] = v;
            }
            CanvasEdit::SetOutputs(outputs) => {
                let [output] = outputs.as_slice() else {
                    return Err("A material has exactly one output.".into());
                };
                state.graph.output = self.index(&output.node).ok_or("That card is gone.")?;
            }
        }
        state.graph.validate()?;
        Ok((state, applied))
    }
}

impl CanvasDocument for MaterialDocument {
    fn view(&self) -> GraphView {
        let State { graph, ids, layout } = &self.state;
        let mut cards = Vec::with_capacity(graph.nodes.len());
        let mut links = Vec::new();
        for (i, node) in graph.nodes.iter().enumerate() {
            let mut params = BTreeMap::new();
            if let Node::Const { color } = node {
                for (name, v) in CHANNELS.iter().zip(color) {
                    params.insert(name.to_string(), json!(v));
                }
            }
            cards.push(NodeCard {
                id: ids[i].clone(),
                schema: self.schemas[kind(node)].clone(),
                params,
                at: layout.get(&ids[i]).copied(),
            });
            let mut node = node.clone();
            for (port, source) in inputs(&mut node) {
                links.push(Link {
                    from: Endpoint::new(ids[*source].clone(), OUT),
                    to: Endpoint::new(ids[i].clone(), port),
                });
            }
        }
        let problems = graph
            .validate()
            .err()
            .map(|text| Problem {
                node: None,
                port: None,
                text,
            })
            .into_iter()
            .collect();
        GraphView {
            revision: self.revision,
            cards,
            links,
            outputs: vec![Endpoint::new(ids[graph.output].clone(), OUT)],
            problems,
        }
    }

    fn preview(&self, edit: &CanvasEdit) -> Result<(), String> {
        self.apply(edit, self.next).map(|_| ())
    }

    fn commit(&mut self, edit: CanvasEdit, mut memo: Memo) -> Result<Applied, String> {
        let (state, applied) = self.apply(&edit, self.next)?;
        if state == self.state {
            return Ok(applied);
        }
        if applied.added.is_some() {
            self.next += 1;
            memo.after = applied.added.clone();
        }
        let before = std::mem::replace(&mut self.state, state);
        self.undo.push((before, memo));
        self.redo.clear();
        self.revision += 1;
        Ok(applied)
    }

    fn catalog(&self) -> Vec<Arc<NodeSchema>> {
        self.schemas.values().cloned().collect()
    }
}

impl History for MaterialDocument {
    fn undo(&mut self) -> Option<Option<NodeId>> {
        let (state, memo) = self.undo.pop()?;
        let after = std::mem::replace(&mut self.state, state);
        let selection = memo.before.clone();
        self.redo.push((after, memo));
        self.revision += 1;
        Some(selection)
    }

    fn redo(&mut self) -> Option<Option<NodeId>> {
        let (state, memo) = self.redo.pop()?;
        let before = std::mem::replace(&mut self.state, state);
        let selection = memo.after.clone();
        self.undo.push((before, memo));
        self.revision += 1;
        Some(selection)
    }
}

#[cfg(test)]
mod tests {
    use super::{MaterialDocument, OUT};
    use crate::scene_tools::graph::{GraphEffect, Node, ShaderGraph, connect, remove};
    use blockloom_core::material::EffectMode;
    use blockloom_node_canvas::{Canvas, CanvasDocument, CanvasEdit, Endpoint, History, Memo};

    fn sample() -> ShaderGraph {
        ShaderGraph {
            nodes: vec![
                Node::Base,
                Node::Time,
                Node::Sin { x: 1 },
                Node::Const {
                    color: [0.2, 0.4, 0.6, 1.],
                },
                Node::Mix { a: 0, b: 3, t: 2 },
            ],
            output: 4,
        }
    }

    fn edit(doc: &mut MaterialDocument, edit: CanvasEdit) {
        doc.commit(edit, Memo::default()).unwrap();
    }

    #[test]
    fn every_starter_graph_reads_back_unchanged() {
        for &mode in EffectMode::ALL {
            let graph = GraphEffect {
                mode,
                ..GraphEffect::default()
            }
            .starter_graph();
            let doc = MaterialDocument::new(graph.clone());
            let view = doc.view();
            assert_eq!(view.cards.len(), graph.nodes.len());
            let refs: usize = graph.nodes.iter().map(|n| n.refs().len()).sum();
            assert_eq!(view.links.len(), refs);
            assert!(view.problems.is_empty());
            assert_eq!(doc.graph(), &graph);
            assert_eq!(
                doc.graph().to_wesl_asset().unwrap(),
                graph.to_wesl_asset().unwrap()
            );
        }
    }

    #[test]
    fn canvas_edits_write_the_same_graph_and_wesl_as_the_board() {
        let mut doc = MaterialDocument::new(sample());
        let mut board = sample();
        // Feed the mix's amount from time, as the board's link does.
        edit(
            &mut doc,
            CanvasEdit::Connect {
                from: Endpoint::new("n1", OUT),
                to: Endpoint::new("n4", "Amount"),
            },
        );
        connect(&mut board, 4, 2, 1).unwrap();
        assert_eq!(doc.graph(), &board);
        // The sine is unused now; removing it reindexes the nodes after it.
        edit(&mut doc, CanvasEdit::Remove { id: "n2".into() });
        remove(&mut board, 2).unwrap();
        assert_eq!(doc.graph(), &board);
        edit(
            &mut doc,
            CanvasEdit::Param {
                id: "n3".into(),
                name: "Green".into(),
                value: serde_json::json!(0.9),
            },
        );
        let Node::Const { color } = &mut board.nodes[2] else {
            panic!()
        };
        color[1] = 0.9;
        assert_eq!(doc.graph(), &board);
        assert_eq!(
            serde_json::to_string(doc.graph()).unwrap(),
            serde_json::to_string(&board).unwrap()
        );
        assert_eq!(
            doc.graph().to_wesl_asset().unwrap(),
            board.to_wesl_asset().unwrap()
        );
    }

    #[test]
    fn cards_keep_their_ids_through_removal_and_undo() {
        let mut doc = MaterialDocument::new(sample());
        edit(
            &mut doc,
            CanvasEdit::Connect {
                from: Endpoint::new("n1", OUT),
                to: Endpoint::new("n4", "Amount"),
            },
        );
        edit(&mut doc, CanvasEdit::Remove { id: "n2".into() });
        let view = doc.view();
        let ids: Vec<_> = view.cards.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["n0", "n1", "n3", "n4"]);
        assert_eq!(doc.index("n4"), Some(3));
        assert_eq!(
            view.source(&Endpoint::new("n4", "B")),
            Some(&Endpoint::new("n3", OUT))
        );
        assert_eq!(view.outputs, [Endpoint::new("n4", OUT)]);
        // An added card gets a fresh id, never a removed one.
        let added = doc
            .commit(
                CanvasEdit::Add {
                    node: "fract".into(),
                    at: (10., 20.),
                },
                Memo::default(),
            )
            .unwrap()
            .added
            .unwrap();
        assert_eq!(added, "n5");
        assert_eq!(doc.graph().nodes[4], Node::Fract { x: 3 });
        while doc.undo().is_some() {}
        assert_eq!(doc.graph(), &sample());
        assert_eq!(doc.view().cards[2].id, "n2");
        while doc.redo().is_some() {}
        assert_eq!(doc.index("n5"), Some(4));
    }

    #[test]
    fn refused_edits_change_nothing() {
        let mut doc = MaterialDocument::new(sample());
        let before = doc.graph().clone();
        let refused = [
            // A loop: the mix reads the sine, so the sine cannot read the mix.
            CanvasEdit::Connect {
                from: Endpoint::new("n4", OUT),
                to: Endpoint::new("n2", "X"),
            },
            CanvasEdit::Disconnect {
                to: Endpoint::new("n4", "A"),
            },
            CanvasEdit::Remove { id: "n4".into() },
            CanvasEdit::Remove { id: "n1".into() },
            CanvasEdit::Param {
                id: "n3".into(),
                name: "Red".into(),
                value: serde_json::json!("red"),
            },
            CanvasEdit::SetOutputs(vec![]),
        ];
        for e in refused {
            assert!(doc.preview(&e).is_err(), "{e:?}");
            assert!(doc.commit(e, Memo::default()).is_err());
        }
        assert_eq!(doc.graph(), &before);
        assert!(doc.undo().is_none());
    }

    #[test]
    fn the_canvas_drives_a_material_with_the_keyboard_and_undo() {
        use blockloom_node_canvas::{Cursor, Key, Mods, Side, Socket};
        let mut doc = MaterialDocument::new(sample());
        let mut canvas = Canvas::new(&doc, (800., 600.));
        canvas.arrange(&mut doc);
        assert_eq!(doc.graph(), &sample(), "arranging only places cards");
        canvas.cursor = Cursor::Card("n2".into());
        canvas.key(&mut doc, Key::Delete, Mods::default());
        // The sine still feeds the mix, so the delete is refused.
        assert_eq!(doc.graph(), &sample());
        assert!(canvas.message.is_some());
        canvas
            .link(
                &mut doc,
                &Socket {
                    side: Side::Output,
                    at: Endpoint::new("n1", OUT),
                },
                &Socket {
                    side: Side::Input,
                    at: Endpoint::new("n4", "Amount"),
                },
            )
            .unwrap();
        canvas.select(Some("n2".into()));
        canvas.remove_selected(&mut doc).unwrap();
        assert_eq!(doc.graph().nodes.len(), 4);
        assert!(canvas.undo(&mut doc));
        assert!(canvas.undo(&mut doc));
        assert_eq!(doc.graph(), &sample());
    }
}
