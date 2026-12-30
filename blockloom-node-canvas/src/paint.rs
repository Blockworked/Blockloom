//! What to draw, in screen pixels, for one frame. A host paints this list
//! and nothing else, so frames are tested without a window.
use crate::canvas::{Canvas, Cursor};
use crate::layout::{HEADER, ROW, WIDTH, card_height, port_rows, socket_offset};
use crate::model::{NodeCard, Side, Socket};
use blockloom_plugin_api::generation::PortType;
use serde_json::Value;

/// Below this zoom, cards draw as blocks without text.
pub const TEXT_ZOOM: f32 = 0.5;
pub const SOCKET_DOT: f32 = 4.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Normal,
    /// Touches the selected card or the port a link starts from.
    Active,
    /// A link being dragged onto a port that takes it.
    Accept,
    /// A link being dragged onto a port that refuses it.
    Refuse,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    /// Cubic Bezier points, start to end.
    pub points: [(f32, f32); 4],
    pub width: f32,
    pub tone: Tone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dot {
    Linked,
    Open,
    /// A required input with nothing linked.
    Needed,
    /// The port a link starts from.
    Pending,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SocketDraw {
    pub at: (f32, f32),
    pub radius: f32,
    pub ty: PortType,
    pub dot: Dot,
    pub focused: bool,
    pub tone: Tone,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub top: f32,
    pub left: Option<String>,
    pub right: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CardDraw {
    pub id: String,
    pub rect: (f32, f32, f32, f32),
    pub header: f32,
    pub title: String,
    pub selected: bool,
    pub focused: bool,
    pub problem: bool,
    pub rows: Vec<Row>,
    pub row_height: f32,
    pub sockets: Vec<SocketDraw>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub zoom: f32,
    pub text: bool,
    pub wires: Vec<Stroke>,
    pub link: Option<Stroke>,
    pub cards: Vec<CardDraw>,
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "yes".into(),
        Value::Bool(false) => "no".into(),
        Value::Null => String::new(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() != 0. => format!("{:.3}", f).trim_end_matches('0').to_string(),
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

fn rows(card: &NodeCard) -> Vec<Row> {
    let schema = &card.schema;
    let mut rows = Vec::with_capacity(port_rows(card) + schema.params.len());
    for i in 0..port_rows(card) {
        rows.push(Row {
            top: HEADER + ROW * i as f32,
            left: schema.inputs.get(i).map(|p| p.name.clone()),
            right: schema.outputs.get(i).map(|p| p.name.clone()),
        });
    }
    for (k, field) in schema.params.iter().enumerate() {
        rows.push(Row {
            top: HEADER + ROW * (port_rows(card) + k) as f32,
            left: Some(field.name.clone()),
            right: Some(value_text(&card.param(&field.name))),
        });
    }
    rows
}

impl Frame {
    pub fn build(canvas: &Canvas) -> Frame {
        let vp = &canvas.viewport;
        let z = vp.zoom;
        let selected = canvas.selected.as_deref();
        let pending = canvas.link_from();
        let focus = match &canvas.cursor {
            Cursor::Port(s) => Some(s),
            _ => None,
        };
        let view = &canvas.view;
        let mut fed = std::collections::HashSet::new();
        let mut feeding = std::collections::HashSet::new();
        for link in &view.links {
            fed.insert((&link.to.node, &link.to.port));
            feeding.insert((&link.from.node, &link.from.port));
        }
        let touches = |node: &str| selected == Some(node);
        let wires = canvas
            .scene
            .visible_wires(vp)
            .into_iter()
            .flat_map(|w| {
                let wire = &canvas.scene.wires[w];
                let link = &view.links[wire.link];
                let active = touches(&link.from.node)
                    || touches(&link.to.node)
                    || pending.is_some_and(|p| p.at == link.from || p.at == link.to);
                wire.segments().map(move |segment| Stroke {
                    points: segment.map(|p| vp.to_screen(p)),
                    width: if active { 2.5 } else { 1.5 } * z.clamp(0.5, 1.5),
                    tone: if active { Tone::Active } else { Tone::Normal },
                })
            })
            .collect();
        let link = match (pending, canvas.link_end) {
            (Some(from), Some(end)) => canvas.scene.socket_at(view, from).map(|start| {
                let (a, b) = match from.side {
                    Side::Output => (start, end),
                    Side::Input => (end, start),
                };
                let reach = ((b.0 - a.0).abs() / 2.).max(40.);
                let tone = match canvas.link_target {
                    Some((_, true)) => Tone::Accept,
                    Some((_, false)) => Tone::Refuse,
                    None => Tone::Active,
                };
                Stroke {
                    points: [a, (a.0 + reach, a.1), (b.0 - reach, b.1), b].map(|p| vp.to_screen(p)),
                    width: 2.5 * z.clamp(0.5, 1.5),
                    tone,
                }
            }),
            _ => None,
        };
        let problems: std::collections::HashSet<&str> = view
            .problems
            .iter()
            .filter_map(|p| p.node.as_deref())
            .collect();
        let target = canvas.link_target.as_ref();
        let cards = canvas
            .scene
            .visible(vp)
            .into_iter()
            .map(|i| {
                let card = &view.cards[i];
                let r = canvas.scene.rects[i];
                let (x, y) = vp.to_screen((r.x, r.y));
                let mut sockets = Vec::new();
                for side in [Side::Input, Side::Output] {
                    for (slot, port) in card.ports(side).iter().enumerate() {
                        let socket = Socket {
                            side,
                            at: crate::model::Endpoint {
                                node: card.id.clone(),
                                port: port.name.clone(),
                            },
                        };
                        let key = (&socket.at.node, &socket.at.port);
                        let linked = match side {
                            Side::Input => fed.contains(&key),
                            Side::Output => feeding.contains(&key),
                        };
                        let dot = if pending == Some(&socket) {
                            Dot::Pending
                        } else if linked {
                            Dot::Linked
                        } else if side == Side::Input && !port.optional {
                            Dot::Needed
                        } else {
                            Dot::Open
                        };
                        let tone = match target {
                            Some((s, ok)) if *s == socket => {
                                if *ok {
                                    Tone::Accept
                                } else {
                                    Tone::Refuse
                                }
                            }
                            _ => Tone::Normal,
                        };
                        let (ox, oy) = socket_offset(side, slot);
                        sockets.push(SocketDraw {
                            at: (x + ox * z, y + oy * z),
                            radius: SOCKET_DOT * z.clamp(0.5, 1.5),
                            ty: port.ty,
                            dot,
                            focused: focus == Some(&socket),
                            tone,
                        });
                    }
                }
                CardDraw {
                    id: card.id.clone(),
                    rect: (x, y, WIDTH * z, card_height(card) * z),
                    header: HEADER * z,
                    title: card.schema.title.clone(),
                    selected: touches(&card.id),
                    focused: matches!(&canvas.cursor, Cursor::Card(id) if *id == card.id),
                    problem: problems.contains(card.id.as_str()),
                    rows: if z >= TEXT_ZOOM {
                        rows(card)
                            .into_iter()
                            .map(|r| Row {
                                top: r.top * z,
                                ..r
                            })
                            .collect()
                    } else {
                        Vec::new()
                    },
                    row_height: ROW * z,
                    sockets,
                }
            })
            .collect();
        Frame {
            zoom: z,
            text: z >= TEXT_ZOOM,
            wires,
            link,
            cards,
        }
    }
}
