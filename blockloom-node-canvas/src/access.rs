//! Names a screen reader hears for the board, a card, a port and an edit.
use crate::model::{CanvasEdit, GraphView, NodeCard, Side, Socket};
use blockloom_plugin_api::generation::PortType;

pub fn type_name(ty: PortType) -> &'static str {
    match ty {
        PortType::Number => "number",
        PortType::Bool => "yes or no",
        PortType::Text => "text",
        PortType::Field => "field",
        PortType::Mask => "mask",
        PortType::Points => "points",
        PortType::Json => "any",
    }
}

fn title(view: &GraphView, id: &str) -> String {
    view.card(id)
        .map(|c| c.schema.title.clone())
        .unwrap_or_else(|| id.to_string())
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

pub fn board(view: &GraphView) -> String {
    format!(
        "Node graph, {}, {}. Arrow keys move between cards",
        plural(view.cards.len(), "card"),
        plural(view.links.len(), "link")
    )
}

pub fn card(view: &GraphView, card: &NodeCard, selected: bool) -> String {
    let mut text = format!(
        "{} card, {}, {}",
        card.schema.title,
        plural(card.schema.inputs.len(), "input"),
        plural(card.schema.outputs.len(), "output")
    );
    let problems = view
        .problems
        .iter()
        .filter(|p| p.node.as_deref() == Some(&card.id))
        .count();
    if problems > 0 {
        text.push_str(&format!(", {}", plural(problems, "problem")));
    }
    if selected {
        text.push_str(", selected");
    }
    text
}

pub fn port(view: &GraphView, socket: &Socket, pending: Option<&Socket>) -> String {
    let Some(card) = view.card(&socket.at.node) else {
        return String::new();
    };
    let Some((_, schema)) = card.port(socket.side, &socket.at.port) else {
        return String::new();
    };
    let side = match socket.side {
        Side::Input => "input",
        Side::Output => "output",
    };
    let mut text = format!(
        "{} {side} of {}, {}",
        schema.name,
        card.schema.title,
        type_name(schema.ty)
    );
    match socket.side {
        Side::Input => match view.source(&socket.at) {
            Some(from) => {
                text.push_str(&format!(", from {} {}", title(view, &from.node), from.port))
            }
            None if schema.optional => text.push_str(", not connected"),
            None => text.push_str(", not connected, needed"),
        },
        Side::Output => {
            let n = view.links.iter().filter(|l| l.from == socket.at).count();
            text.push_str(&format!(", feeds {}", plural(n, "input")));
        }
    }
    match pending {
        Some(p) if p == socket => text.push_str(", linking from here"),
        Some(p) if p.side != socket.side => {
            text.push_str(&format!(", press Enter to link from {}", p.at.port))
        }
        _ => {}
    }
    text
}

pub fn linking(view: &GraphView, socket: &Socket) -> String {
    format!(
        "Linking from {} {}: choose a port on another card, or press Escape",
        title(view, &socket.at.node),
        socket.at.port
    )
}

/// What an edit did, said once it is made.
pub fn describe_edit(view: &GraphView, edit: &CanvasEdit) -> String {
    match edit {
        CanvasEdit::Move { id, .. } => format!("Moved {}", title(view, id)),
        CanvasEdit::Connect { from, to } => format!(
            "Linked {} {} to {} {}",
            title(view, &from.node),
            from.port,
            title(view, &to.node),
            to.port
        ),
        CanvasEdit::Disconnect { to } => {
            format!("Unlinked {} {}", title(view, &to.node), to.port)
        }
        CanvasEdit::Add { node, .. } => format!("Added {node}"),
        CanvasEdit::Remove { id } => format!("Removed {}", title(view, id)),
        CanvasEdit::Param { id, name, .. } => format!("Set {} {name}", title(view, id)),
        CanvasEdit::SetOutputs(o) => format!("Graph hands on {}", plural(o.len(), "output")),
    }
}
