//! What a canvas shows and the edits it asks for. The document behind it
//! (a plugin graph, a material) decides what an edit means and keeps undo.
use blockloom_plugin_api::generation::{NodeSchema, PortSchema, PortType};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

pub type NodeId = String;

/// Which edge of a card a port sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Side {
    Input,
    Output,
}

impl Side {
    pub fn other(self) -> Side {
        match self {
            Side::Input => Side::Output,
            Side::Output => Side::Input,
        }
    }
}

/// One port of one card.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Endpoint {
    pub node: NodeId,
    pub port: String,
}

impl Endpoint {
    pub fn new(node: impl Into<String>, port: impl Into<String>) -> Self {
        Self {
            node: node.into(),
            port: port.into(),
        }
    }

    /// Reads `node.port`.
    pub fn parse(text: &str) -> Option<Self> {
        let (node, port) = text.split_once('.')?;
        (!node.is_empty() && !port.is_empty()).then(|| Self::new(node, port))
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.node, self.port)
    }
}

/// A port with the side it sits on: what a pointer or the keyboard cursor
/// can point at.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Socket {
    pub side: Side,
    pub at: Endpoint,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NodeCard {
    pub id: NodeId,
    pub schema: Arc<NodeSchema>,
    pub params: BTreeMap<String, Value>,
    /// Where the document keeps this card, if it keeps placement.
    pub at: Option<(f32, f32)>,
}

impl NodeCard {
    pub fn ports(&self, side: Side) -> &[PortSchema] {
        match side {
            Side::Input => &self.schema.inputs,
            Side::Output => &self.schema.outputs,
        }
    }

    pub fn port(&self, side: Side, name: &str) -> Option<(usize, &PortSchema)> {
        self.ports(side)
            .iter()
            .enumerate()
            .find(|(_, p)| p.name == name)
    }

    /// A parameter's value, or its default when the card leaves it out.
    pub fn param(&self, name: &str) -> Value {
        self.params.get(name).cloned().unwrap_or_else(|| {
            self.schema
                .params
                .iter()
                .find(|p| p.name == name)
                .map(|p| p.default_value())
                .unwrap_or(Value::Null)
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub from: Endpoint,
    pub to: Endpoint,
    /// A previous-step input. Route its return path outside the cards.
    pub feedback: bool,
}

/// Something wrong with the graph as it stands, shown on the card or port
/// it names. Edits are still allowed; the document decides what runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub node: Option<NodeId>,
    pub port: Option<String>,
    pub text: String,
}

/// A snapshot of the document for drawing. `revision` changes whenever
/// anything in it does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GraphView {
    pub revision: u64,
    pub cards: Vec<NodeCard>,
    pub links: Vec<Link>,
    /// Endpoints whose values the document hands on.
    pub outputs: Vec<Endpoint>,
    pub problems: Vec<Problem>,
}

impl GraphView {
    pub fn card(&self, id: &str) -> Option<&NodeCard> {
        self.cards.iter().find(|c| c.id == id)
    }

    /// The link feeding input `to`, if any.
    pub fn source(&self, to: &Endpoint) -> Option<&Endpoint> {
        self.links.iter().find(|l| &l.to == to).map(|l| &l.from)
    }

    pub fn port_type(&self, socket: &Socket) -> Option<PortType> {
        let card = self.card(&socket.at.node)?;
        Some(card.port(socket.side, &socket.at.port)?.1.ty)
    }
}

/// One change the canvas asks of its document.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasEdit {
    Move {
        id: NodeId,
        at: (f32, f32),
    },
    /// Feed input `to` from output `from`, replacing what fed it before.
    Connect {
        from: Endpoint,
        to: Endpoint,
    },
    Disconnect {
        to: Endpoint,
    },
    /// Add a card of node type `node` at board point `at`.
    Add {
        node: String,
        at: (f32, f32),
    },
    Remove {
        id: NodeId,
    },
    Param {
        id: NodeId,
        name: String,
        value: Value,
    },
    SetOutputs(Vec<Endpoint>),
}

/// What a committed edit did, so the canvas can follow it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Applied {
    /// The card an Add made.
    pub added: Option<NodeId>,
}

/// The canvas's selection around an edit, which a document with undo keeps
/// beside it and hands back, so undo and redo restore what was selected.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memo {
    pub before: Option<NodeId>,
    pub after: Option<NodeId>,
}

/// A graph the canvas edits. The canvas owns no format, validation or undo:
/// it asks, and draws what `view` answers afterwards.
pub trait CanvasDocument {
    fn view(&self) -> GraphView;
    /// Whether `edit` would be accepted, without making it.
    fn preview(&self, edit: &CanvasEdit) -> Result<(), String>;
    /// Make `edit`, or refuse it and change nothing. A document that keeps
    /// undo keeps `memo` with it; for an Add, `memo.after` becomes the new card.
    fn commit(&mut self, edit: CanvasEdit, memo: Memo) -> Result<Applied, String>;
    /// The node types an Add may name.
    fn catalog(&self) -> Vec<Arc<NodeSchema>>;
}

/// A document's own undo, for hosts that let the canvas drive it.
pub trait History {
    /// Undo the last edit: the selection from before it, or None when
    /// there is nothing to undo.
    fn undo(&mut self) -> Option<Option<NodeId>>;
    /// Redo: the selection from after it.
    fn redo(&mut self) -> Option<Option<NodeId>>;
}
