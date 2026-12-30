//! A plugin graph ([`GraphDef`]) as a canvas document: structural checks on
//! every edit, card positions kept beside the graph, and undo.
//!
//! An edit may leave an input unconnected (that is how a graph is built), so
//! missing inputs are problems shown on the board, not refusals. Wrong types,
//! a second source and loops are refused.
use crate::model::{
    Applied, CanvasDocument, CanvasEdit, Endpoint, GraphView, History, Link, Memo, NodeCard,
    NodeId, Problem,
};
use blockloom_plugin_api::generation::{Edge, GraphDef, GraphNode, MAX_NODES, NodeSchema};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Undo steps kept.
pub const HISTORY: usize = 256;

#[derive(Clone, Debug)]
enum Op {
    InsertNode(usize, GraphNode),
    RemoveNode(usize, GraphNode),
    InsertEdge(usize, Edge),
    RemoveEdge(usize, Edge),
    Param {
        node: NodeId,
        name: String,
        old: Option<Value>,
        new: Option<Value>,
    },
    Place {
        node: NodeId,
        old: Option<(f32, f32)>,
        new: Option<(f32, f32)>,
    },
    Outputs {
        old: Vec<String>,
        new: Vec<String>,
    },
}

impl Op {
    fn inverse(&self) -> Op {
        match self.clone() {
            Op::InsertNode(i, n) => Op::RemoveNode(i, n),
            Op::RemoveNode(i, n) => Op::InsertNode(i, n),
            Op::InsertEdge(i, e) => Op::RemoveEdge(i, e),
            Op::RemoveEdge(i, e) => Op::InsertEdge(i, e),
            Op::Param {
                node,
                name,
                old,
                new,
            } => Op::Param {
                node,
                name,
                old: new,
                new: old,
            },
            Op::Place { node, old, new } => Op::Place {
                node,
                old: new,
                new: old,
            },
            Op::Outputs { old, new } => Op::Outputs { old: new, new: old },
        }
    }
}

#[derive(Clone, Debug)]
struct Entry {
    ops: Vec<Op>,
    memo: Memo,
    /// Plan check results before and after, so undo and redo skip the check.
    unsound: (Option<String>, Option<String>),
}

#[derive(Clone, Debug)]
pub struct GraphDocument {
    schemas: Vec<Arc<NodeSchema>>,
    graph: GraphDef,
    layout: BTreeMap<NodeId, (f32, f32)>,
    revision: u64,
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    /// Revision when last saved.
    saved: u64,
    /// What the full plan check says is wrong. Edits keep a sound graph sound
    /// (types, one source, no loops, valid values), so the check reruns only
    /// while a loaded graph is still unsound.
    unsound: Option<String>,
}

impl GraphDocument {
    pub fn new(schemas: Vec<NodeSchema>, graph: GraphDef) -> Self {
        let mut doc = Self {
            schemas: schemas.into_iter().map(Arc::new).collect(),
            graph,
            layout: BTreeMap::new(),
            revision: 1,
            undo: Vec::new(),
            redo: Vec::new(),
            saved: 1,
            unsound: None,
        };
        doc.recheck(true);
        doc
    }

    fn recheck(&mut self, always: bool) {
        if always || self.unsound.is_some() {
            let schemas: Vec<NodeSchema> = self.schemas.iter().map(|s| (**s).clone()).collect();
            // Missing inputs are shown per port; only other faults count here.
            self.unsound = match self.graph.plan(&schemas) {
                Err(e) if e.ends_with("nothing feeds this input") => {
                    self.unsound_ignoring_inputs(&schemas)
                }
                Err(e) => Some(e),
                Ok(_) => None,
            };
        }
    }

    /// The plan check with every missing required input treated as optional.
    fn unsound_ignoring_inputs(&self, schemas: &[NodeSchema]) -> Option<String> {
        let relaxed: Vec<NodeSchema> = schemas
            .iter()
            .map(|s| {
                let mut s = s.clone();
                for p in &mut s.inputs {
                    p.optional = true;
                }
                s
            })
            .collect();
        self.graph.plan(&relaxed).err()
    }

    /// Read a saved graph: a [`GraphDef`] with an optional `layout` object
    /// of `id: [x, y]` beside it.
    pub fn from_json(schemas: Vec<NodeSchema>, value: &Value) -> Result<Self, String> {
        let graph: GraphDef = serde_json::from_value(value.clone())
            .map_err(|e| format!("This graph can't be read: {e}"))?;
        if graph.nodes.len() > MAX_NODES {
            return Err(format!(
                "This graph has {} nodes: a graph may hold {MAX_NODES} at most",
                graph.nodes.len()
            ));
        }
        let mut doc = Self::new(schemas, graph);
        for (id, at) in value["layout"].as_object().into_iter().flatten() {
            if let (Some(x), Some(y)) = (at[0].as_f64(), at[1].as_f64()) {
                doc.layout.insert(id.clone(), (x as f32, y as f32));
            }
        }
        Ok(doc)
    }

    /// The graph with its layout, ready to save. Marks the document saved.
    pub fn to_json(&mut self) -> Value {
        self.saved = self.revision;
        let mut value = serde_json::to_value(&self.graph).unwrap_or(Value::Null);
        let layout: Map<String, Value> = self
            .layout
            .iter()
            .map(|(id, (x, y))| (id.clone(), json!([x, y])))
            .collect();
        if !layout.is_empty() {
            value["layout"] = Value::Object(layout);
        }
        value
    }

    pub fn graph(&self) -> &GraphDef {
        &self.graph
    }

    pub fn dirty(&self) -> bool {
        self.revision != self.saved
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn schema(&self, name: &str) -> Option<&Arc<NodeSchema>> {
        self.schemas.iter().find(|s| s.name == name)
    }

    fn node_index(&self, id: &str) -> Result<usize, String> {
        self.graph
            .nodes
            .iter()
            .position(|n| n.id == id)
            .ok_or_else(|| format!("There is no card {id}: it may have been removed"))
    }

    fn node_schema(&self, id: &str) -> Result<&Arc<NodeSchema>, String> {
        let node = &self.graph.nodes[self.node_index(id)?];
        self.schema(&node.node).ok_or_else(|| {
            format!(
                "{id} is a {}, which no loaded plugin offers: install the plugin or remove the card",
                node.node
            )
        })
    }

    fn edge_into(&self, to: &Endpoint) -> Option<usize> {
        let to = to.to_string();
        self.graph.edges.iter().position(|e| e.to == to)
    }

    /// Whether data can flow from node `from` to node `to` along edges.
    fn reaches(&self, from: &str, to: &str) -> bool {
        let mut consumers: HashMap<&str, Vec<&str>> = HashMap::new();
        for e in &self.graph.edges {
            if let (Some((a, _)), Some((b, _))) = (e.from.split_once('.'), e.to.split_once('.')) {
                consumers.entry(a).or_default().push(b);
            }
        }
        let mut stack = vec![from];
        let mut seen = std::collections::HashSet::new();
        while let Some(n) = stack.pop() {
            if n == to {
                return true;
            }
            if seen.insert(n) {
                stack.extend(consumers.get(n).into_iter().flatten().copied());
            }
        }
        false
    }

    fn new_id(&self, name: &str) -> String {
        let stem: String = name.chars().take(54).collect();
        let taken: std::collections::HashSet<&str> =
            self.graph.nodes.iter().map(|n| n.id.as_str()).collect();
        (1..)
            .map(|k| format!("{stem}_{k}"))
            .find(|id| !taken.contains(id.as_str()))
            .unwrap()
    }

    /// The ops an edit makes, or why it is refused.
    fn plan(&self, edit: &CanvasEdit) -> Result<(Vec<Op>, Applied), String> {
        let mut applied = Applied::default();
        let ops = match edit {
            CanvasEdit::Move { id, at } => {
                self.node_index(id)?;
                if !(at.0.is_finite() && at.1.is_finite()) {
                    return Err("That position isn't a number: drop the card on the board".into());
                }
                vec![Op::Place {
                    node: id.clone(),
                    old: self.layout.get(id).copied(),
                    new: Some(*at),
                }]
            }
            CanvasEdit::Connect { from, to } => {
                let out = self.node_schema(&from.node)?;
                let out = out.output(&from.port).ok_or_else(|| {
                    format!(
                        "{} has no output {}: pick one of its outputs",
                        from.node, from.port
                    )
                })?;
                let input = self.node_schema(&to.node)?;
                let input = input.input(&to.port).ok_or_else(|| {
                    format!(
                        "{} has no input {}: pick one of its inputs",
                        to.node, to.port
                    )
                })?;
                if !input.ty.accepts(out.ty) {
                    return Err(format!(
                        "A {} output can't feed a {} input: link ports of the same type",
                        crate::access::type_name(out.ty),
                        crate::access::type_name(input.ty)
                    ));
                }
                if from.node == to.node || self.reaches(&to.node, &from.node) {
                    return Err(format!(
                        "That link would make a loop: {} already feeds {}",
                        to.node, from.node
                    ));
                }
                let edge = Edge {
                    from: from.to_string(),
                    to: to.to_string(),
                };
                match self.edge_into(to) {
                    Some(i) if self.graph.edges[i] == edge => {
                        return Err("Those ports are already linked".into());
                    }
                    Some(i) => vec![
                        Op::RemoveEdge(i, self.graph.edges[i].clone()),
                        Op::InsertEdge(i, edge),
                    ],
                    None => vec![Op::InsertEdge(self.graph.edges.len(), edge)],
                }
            }
            CanvasEdit::Disconnect { to } => {
                let i = self
                    .edge_into(to)
                    .ok_or_else(|| format!("Nothing feeds {to}: it is already unlinked"))?;
                vec![Op::RemoveEdge(i, self.graph.edges[i].clone())]
            }
            CanvasEdit::Add { node, at } => {
                if self.graph.nodes.len() >= MAX_NODES {
                    return Err(format!(
                        "A graph holds {MAX_NODES} cards at most: remove one first"
                    ));
                }
                if self.schema(node).is_none() {
                    return Err(format!("No loaded plugin offers a {node} card"));
                }
                let id = self.new_id(node);
                applied.added = Some(id.clone());
                vec![
                    Op::InsertNode(
                        self.graph.nodes.len(),
                        GraphNode {
                            id: id.clone(),
                            node: node.clone(),
                            params: BTreeMap::new(),
                        },
                    ),
                    Op::Place {
                        node: id,
                        old: None,
                        new: Some(*at),
                    },
                ]
            }
            CanvasEdit::Remove { id } => {
                let index = self.node_index(id)?;
                let mut ops = Vec::new();
                let prefix = format!("{id}.");
                for (i, e) in self.graph.edges.iter().enumerate().rev() {
                    if e.from.starts_with(&prefix) || e.to.starts_with(&prefix) {
                        ops.push(Op::RemoveEdge(i, e.clone()));
                    }
                }
                let kept: Vec<String> = self
                    .graph
                    .outputs
                    .iter()
                    .filter(|o| !o.starts_with(&prefix))
                    .cloned()
                    .collect();
                if kept.len() != self.graph.outputs.len() {
                    ops.push(Op::Outputs {
                        old: self.graph.outputs.clone(),
                        new: kept,
                    });
                }
                if let Some(&at) = self.layout.get(id) {
                    ops.push(Op::Place {
                        node: id.clone(),
                        old: Some(at),
                        new: None,
                    });
                }
                ops.push(Op::RemoveNode(index, self.graph.nodes[index].clone()));
                ops
            }
            CanvasEdit::Param { id, name, value } => {
                let schema = self.node_schema(id)?;
                let field = schema
                    .params
                    .iter()
                    .find(|p| &p.name == name)
                    .ok_or_else(|| format!("{id} has no value called {name}"))?;
                if let Some(e) = field.ty.check_value(value).first() {
                    return Err(format!("{name}: {e}"));
                }
                let old = self.graph.nodes[self.node_index(id)?]
                    .params
                    .get(name)
                    .cloned();
                if old.as_ref() == Some(value) {
                    return Err(format!("{name} already reads that"));
                }
                vec![Op::Param {
                    node: id.clone(),
                    name: name.clone(),
                    old,
                    new: Some(value.clone()),
                }]
            }
            CanvasEdit::SetOutputs(outputs) => {
                for o in outputs {
                    self.node_schema(&o.node)?.output(&o.port).ok_or_else(|| {
                        format!(
                            "{} has no output {}: pick one of its outputs",
                            o.node, o.port
                        )
                    })?;
                }
                vec![Op::Outputs {
                    old: self.graph.outputs.clone(),
                    new: outputs.iter().map(Endpoint::to_string).collect(),
                }]
            }
        };
        Ok((ops, applied))
    }

    fn run(&mut self, op: &Op) {
        match op {
            Op::InsertNode(i, n) => self.graph.nodes.insert(*i, n.clone()),
            Op::RemoveNode(i, _) => {
                self.graph.nodes.remove(*i);
            }
            Op::InsertEdge(i, e) => self.graph.edges.insert(*i, e.clone()),
            Op::RemoveEdge(i, _) => {
                self.graph.edges.remove(*i);
            }
            Op::Param {
                node, name, new, ..
            } => {
                if let Some(n) = self.graph.nodes.iter_mut().find(|n| &n.id == node) {
                    match new {
                        Some(v) => n.params.insert(name.clone(), v.clone()),
                        None => n.params.remove(name),
                    };
                }
            }
            Op::Place { node, new, .. } => match new {
                Some(at) => {
                    self.layout.insert(node.clone(), *at);
                }
                None => {
                    self.layout.remove(node);
                }
            },
            Op::Outputs { new, .. } => self.graph.outputs = new.clone(),
        }
    }

    fn problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let fed: std::collections::HashSet<&str> =
            self.graph.edges.iter().map(|e| e.to.as_str()).collect();
        for node in &self.graph.nodes {
            let Some(schema) = self.schema(&node.node) else {
                problems.push(Problem {
                    node: Some(node.id.clone()),
                    port: None,
                    text: format!(
                        "No loaded plugin offers a {} card: install the plugin or remove it",
                        node.node
                    ),
                });
                continue;
            };
            for port in schema.inputs.iter().filter(|p| !p.optional) {
                if !fed.contains(format!("{}.{}", node.id, port.name).as_str()) {
                    problems.push(Problem {
                        node: Some(node.id.clone()),
                        port: Some(port.name.clone()),
                        text: format!("Nothing feeds {}: link an output to it", port.name),
                    });
                }
            }
        }
        if let Some(text) = &self.unsound {
            problems.push(Problem {
                node: None,
                port: None,
                text: text.clone(),
            });
        }
        problems
    }
}

impl CanvasDocument for GraphDocument {
    fn view(&self) -> GraphView {
        let missing = |name: &str| {
            Arc::new(NodeSchema {
                name: name.to_string(),
                title: format!("Missing {name}"),
                category: String::new(),
                description: String::new(),
                inputs: Vec::new(),
                outputs: Vec::new(),
                params: Vec::new(),
                version: 1,
                margin: 0,
                cacheable: true,
            })
        };
        GraphView {
            revision: self.revision,
            cards: self
                .graph
                .nodes
                .iter()
                .map(|n| NodeCard {
                    id: n.id.clone(),
                    schema: self
                        .schema(&n.node)
                        .cloned()
                        .unwrap_or_else(|| missing(&n.node)),
                    params: n.params.clone(),
                    at: self.layout.get(&n.id).copied(),
                })
                .collect(),
            links: self
                .graph
                .edges
                .iter()
                .filter_map(|e| {
                    Some(Link {
                        from: Endpoint::parse(&e.from)?,
                        to: Endpoint::parse(&e.to)?,
                        feedback: false,
                    })
                })
                .collect(),
            outputs: self
                .graph
                .outputs
                .iter()
                .filter_map(|o| Endpoint::parse(o))
                .collect(),
            problems: self.problems(),
        }
    }

    fn preview(&self, edit: &CanvasEdit) -> Result<(), String> {
        self.plan(edit).map(|_| ())
    }

    fn commit(&mut self, edit: CanvasEdit, mut memo: Memo) -> Result<Applied, String> {
        let (ops, applied) = self.plan(&edit)?;
        let unsound_before = self.unsound.clone();
        for op in &ops {
            self.run(op);
        }
        if applied.added.is_some() {
            memo.after = applied.added.clone();
        }
        self.recheck(false);
        self.undo.push(Entry {
            ops,
            memo,
            unsound: (unsound_before, self.unsound.clone()),
        });
        if self.undo.len() > HISTORY {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.revision += 1;
        Ok(applied)
    }

    fn catalog(&self) -> Vec<Arc<NodeSchema>> {
        self.schemas.clone()
    }
}

impl History for GraphDocument {
    fn undo(&mut self) -> Option<Option<NodeId>> {
        let entry = self.undo.pop()?;
        for op in entry.ops.iter().rev() {
            self.run(&op.inverse());
        }
        let before = entry.memo.before.clone();
        self.unsound = entry.unsound.0.clone();
        self.redo.push(entry);
        self.revision += 1;
        Some(before)
    }

    fn redo(&mut self) -> Option<Option<NodeId>> {
        let entry = self.redo.pop()?;
        for op in &entry.ops {
            self.run(op);
        }
        let after = entry.memo.after.clone();
        self.unsound = entry.unsound.1.clone();
        self.undo.push(entry);
        self.revision += 1;
        Some(after)
    }
}
