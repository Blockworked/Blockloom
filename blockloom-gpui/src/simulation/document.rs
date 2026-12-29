//! Incomplete inputs exist only in drafts. Each saved node owns one output version.
use super::nodes;
use blockloom_core::simulation::{Graph, MAX_NODES, Node, Op};
use blockloom_node_canvas::{
    Applied, CanvasDocument, CanvasEdit, Endpoint, GraphView, History, Link, Memo, NodeCard,
    NodeId, Problem,
};
use blockloom_plugin_api::generation::NodeSchema;
use std::{
    collections::{BTreeSet, VecDeque},
    sync::Arc,
};

pub(super) struct Document {
    pub graph: Graph,
    pub revision: u64,
    next: u32,
    undo: VecDeque<(Graph, Memo)>,
    redo: Vec<(Graph, Memo)>,
}

fn position(at: (f32, f32)) -> Result<[i32; 2], String> {
    if [at.0, at.1].iter().all(|v| v.abs() <= 1_000_000.) {
        Ok([at.0.round() as i32, at.1.round() as i32])
    } else {
        Err("Outside the canvas: move closer to the other nodes".into())
    }
}

pub(super) fn outlet(node: &Node) -> Endpoint {
    Endpoint::new(node.id.to_string(), nodes::output(node.op))
}

impl Document {
    pub fn new(graph: Graph) -> Self {
        Self {
            next: graph
                .nodes
                .iter()
                .map(|n| n.id)
                .max()
                .unwrap_or(0)
                .saturating_add(1),
            graph,
            revision: 0,
            undo: VecDeque::new(),
            redo: vec![],
        }
    }

    pub fn history(&self) -> (bool, bool) {
        (!self.undo.is_empty(), !self.redo.is_empty())
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.graph.nodes.get(self.index(id).ok()?)
    }

    fn index(&self, id: &str) -> Result<usize, String> {
        let number = id.parse::<u32>().ok();
        self.graph
            .nodes
            .iter()
            .position(|n| Some(n.id) == number)
            .ok_or_else(|| "Missing node: select another card".into())
    }

    fn input(&self, to: &Endpoint) -> Result<(usize, usize), String> {
        let target = self.index(&to.node)?;
        let op = self.graph.nodes[target].op;
        let slot = nodes::inputs(op)
            .iter()
            .position(|name| *name == to.port)
            .ok_or("Unknown input: choose a socket on the left")?;
        Ok((target, slot))
    }

    fn source(&self, from: &Endpoint) -> Result<&Node, String> {
        let node = &self.graph.nodes[self.index(&from.node)?];
        if nodes::output(node.op) != from.port {
            return Err("Unknown output: choose a socket on the right".into());
        }
        Ok(node)
    }

    // Delay's Next input cannot create a dependency within this step.
    fn check_link(&self, from: &Node, to: &Node) -> Result<(), String> {
        if nodes::ty(from.op) != nodes::ty(to.op) {
            return Err("Different types: connect points to points or grids to grids".into());
        }
        if !matches!(to.op, Op::Delay { .. }) {
            let mut todo = vec![from.id];
            let mut seen = BTreeSet::new();
            while let Some(id) = todo.pop() {
                if id == to.id {
                    return Err("Loop in one step: pass feedback through a delay".into());
                }
                if seen.insert(id)
                    && let Some(n) = self.graph.nodes.iter().find(|n| n.id == id)
                    && !matches!(n.op, Op::Delay { .. })
                {
                    todo.extend_from_slice(&n.inputs);
                }
            }
        }
        Ok(())
    }

    fn upstream(&self, op: Op) -> Option<&Node> {
        self.graph.nodes.iter().find(|node| {
            node.id == self.graph.output && op.arity() != 0 && nodes::ty(node.op) == nodes::ty(op)
        })
    }

    pub fn placement(&self, op: Op, selected: Option<&str>, default: (f32, f32)) -> (f32, f32) {
        let (x, mut y) = if let Some(output) = self.upstream(op) {
            (output.position[0] as f32 + 250., output.position[1] as f32)
        } else if let Some(node) = selected.and_then(|id| self.node(id)) {
            let missing = node.inputs.contains(&0) && nodes::ty(node.op) == nodes::ty(op);
            (
                node.position[0] as f32 - if missing { 250. } else { 0. },
                node.position[1] as f32,
            )
        } else {
            default
        };
        while self.graph.nodes.iter().any(|n| {
            (n.position[0] as f32 - x).abs() < 220. && (n.position[1] as f32 - y).abs() < 140.
        }) {
            y += 150.;
        }
        (x, y)
    }

    fn apply(&self, edit: &CanvasEdit) -> Result<(Graph, Applied), String> {
        let mut graph = self.graph.clone();
        let mut applied = Applied::default();
        match edit {
            CanvasEdit::Move { id, at } => graph.nodes[self.index(id)?].position = position(*at)?,
            CanvasEdit::Connect { from, to } => {
                let source = self.source(from)?;
                let (target, slot) = self.input(to)?;
                self.check_link(source, &graph.nodes[target])?;
                graph.nodes[target].inputs[slot] = source.id;
            }
            CanvasEdit::Disconnect { to } => {
                let (target, slot) = self.input(to)?;
                graph.nodes[target].inputs[slot] = 0;
            }
            CanvasEdit::Add { node, at } => {
                if graph.nodes.len() == MAX_NODES {
                    return Err(format!("Already at {MAX_NODES} nodes: remove one first"));
                }
                let (_, op) = nodes::catalog()
                    .into_iter()
                    .find(|(name, _)| *name == node.as_str())
                    .ok_or("Unknown node: choose one from Add node")?;
                let mut id = self.next;
                while graph.nodes.iter().any(|n| n.id == id) {
                    id = id.wrapping_add(1).max(1);
                }
                let mut inputs = vec![0; op.arity()];
                if let Some(upstream) = self.upstream(op) {
                    inputs[0] = upstream.id;
                    graph.output = id;
                }
                graph.nodes.push(Node {
                    id,
                    op,
                    inputs,
                    position: position(*at)?,
                });
                applied.added = Some(id.to_string());
            }
            CanvasEdit::Remove { id } => {
                let removed = graph.nodes.remove(self.index(id)?);
                for n in &mut graph.nodes {
                    for input in &mut n.inputs {
                        if *input == removed.id {
                            *input = 0;
                        }
                    }
                }
                if graph.output == removed.id {
                    graph.output = 0;
                }
            }
            CanvasEdit::Param { id, name, value } => {
                nodes::set(
                    &mut graph.nodes[self.index(id)?].op,
                    name,
                    value
                        .as_i64()
                        .ok_or("Invalid value: enter a whole number")?,
                )?;
            }
            CanvasEdit::SetOutputs(ports) => {
                let [port] = ports.as_slice() else {
                    return Err("Invalid output: choose one node to draw".into());
                };
                graph.output = self.source(port)?.id;
            }
        }
        Ok((graph, applied))
    }

    pub fn replace(&mut self, graph: Graph, memo: Memo) {
        if self.graph == graph {
            return;
        }
        if self.undo.len() == 64 {
            self.undo.pop_front();
        }
        self.undo
            .push_back((std::mem::replace(&mut self.graph, graph), memo));
        self.redo.clear();
        self.revision += 1;
    }
}

impl CanvasDocument for Document {
    fn view(&self) -> GraphView {
        let mut view = GraphView {
            revision: self.revision,
            ..GraphView::default()
        };
        for node in &self.graph.nodes {
            let id = node.id.to_string();
            let mut title = format!("{}  {id}", nodes::title(node.op));
            if node.id == self.graph.output {
                view.outputs.push(outlet(node));
                title.push_str("  (output)");
            }
            let [x, y] = node.position;
            view.cards.push(NodeCard {
                id: id.clone(),
                at: Some((x as f32, y as f32)),
                schema: Arc::new(nodes::schema(node.op, format!("node{id}"), title)),
                params: Default::default(),
            });
            for (&port, &input) in nodes::inputs(node.op).iter().zip(&node.inputs) {
                if let Some(source) = self.graph.nodes.iter().find(|n| n.id == input) {
                    view.links.push(Link {
                        from: outlet(source),
                        to: Endpoint::new(&id, port),
                        feedback: matches!(node.op, Op::Delay { .. }),
                    });
                } else {
                    view.problems.push(Problem {
                        node: Some(id.clone()),
                        port: Some(port.into()),
                        text: format!("Node {id} is missing an input: connect {port}"),
                    });
                }
            }
        }
        if view.problems.is_empty()
            && let Err(text) = self.graph.validate()
        {
            view.problems.push(Problem {
                node: None,
                port: None,
                text,
            });
        }
        view
    }

    fn preview(&self, edit: &CanvasEdit) -> Result<(), String> {
        self.apply(edit).map(drop)
    }

    fn commit(&mut self, edit: CanvasEdit, mut memo: Memo) -> Result<Applied, String> {
        let (graph, applied) = self.apply(&edit)?;
        if let Some(id) = &applied.added {
            self.next = graph.nodes.last().unwrap().id.wrapping_add(1).max(1);
            memo.after = Some(id.clone());
        }
        self.replace(graph, memo);
        Ok(applied)
    }

    fn catalog(&self) -> Vec<Arc<NodeSchema>> {
        nodes::catalog()
            .into_iter()
            .map(|(name, op)| Arc::new(nodes::schema(op, name.into(), nodes::title(op).into())))
            .collect()
    }
}

impl History for Document {
    fn undo(&mut self) -> Option<Option<NodeId>> {
        let (graph, memo) = self.undo.pop_back()?;
        let selection = memo.before.clone();
        self.redo
            .push((std::mem::replace(&mut self.graph, graph), memo));
        self.revision += 1;
        Some(selection)
    }

    fn redo(&mut self) -> Option<Option<NodeId>> {
        let (graph, memo) = self.redo.pop()?;
        let selection = memo.after.clone();
        self.undo
            .push_back((std::mem::replace(&mut self.graph, graph), memo));
        self.revision += 1;
        Some(selection)
    }
}
