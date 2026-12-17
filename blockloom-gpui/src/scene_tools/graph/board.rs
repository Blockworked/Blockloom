//! Lay out the validated DAG from right to left. Node IDs stay in asset order.
use super::{Form, ShaderGraph, inputs, title};
use gpui::{prelude::*, *};

const WIDTH: f32 = 150.;
const GAP: f32 = 56.;
const HEADER: f32 = 32.;
const ROW: f32 = 25.;
const MARGIN: f32 = 16.;

#[derive(Default)]
pub(super) struct Board {
    scroll: ScrollHandle,
    grab: Option<Point<Pixels>>,
}

impl Board {
    pub(super) fn reveal(&self, id: usize) {
        // The wire canvas precedes the nodes in the scroll container.
        self.scroll.scroll_to_item(id + 1);
    }
}

#[derive(Clone, Copy, Default)]
struct Card {
    x: f32,
    y: f32,
    height: f32,
}

struct Wire {
    source: usize,
    target: usize,
    slot: usize,
    from: Point<Pixels>,
    to: Point<Pixels>,
}

struct Diagram {
    cards: Vec<Card>,
    wires: Vec<Wire>,
    width: f32,
    height: f32,
}

fn diagram(graph: &ShaderGraph) -> Diagram {
    // Count consumers, including repeated links. A node takes the column
    // immediately before its leftmost consumer, even for forward references.
    let mut consumers = vec![0; graph.nodes.len()];
    let mut depth = vec![0usize; graph.nodes.len()];
    for node in &graph.nodes {
        for source in node.refs() {
            consumers[source] += 1;
        }
    }
    let mut order: Vec<_> = (0..graph.nodes.len())
        .filter(|&i| consumers[i] == 0)
        .collect();
    let mut index = 0;
    while index < order.len() {
        let id = order[index];
        for source in graph.nodes[id].refs() {
            depth[source] = depth[source].max(depth[id] + 1);
            consumers[source] -= 1;
            if consumers[source] == 0 {
                order.push(source);
            }
        }
        index += 1;
    }
    let last = *depth.iter().max().unwrap();
    let mut top = vec![32.; last + 1];
    let mut cards = vec![Card::default(); graph.nodes.len()];
    for id in order {
        let column = last - depth[id];
        let height = 2.
            + HEADER
            + ROW * (graph.nodes[id].refs().len() + usize::from(graph.output == id)) as f32;
        cards[id] = Card {
            x: MARGIN + column as f32 * (WIDTH + GAP),
            y: top[column],
            height,
        };
        top[column] += height + MARGIN;
    }
    let mut wires = Vec::new();
    for (target, node) in graph.nodes.iter().enumerate() {
        let card = cards[target];
        for (slot, source) in node.refs().into_iter().enumerate() {
            let start = cards[source];
            wires.push(Wire {
                source,
                target,
                slot,
                from: point(px(start.x + WIDTH), px(start.y + 1. + HEADER / 2.)),
                to: point(
                    px(card.x),
                    px(card.y + 1. + HEADER + ROW * (slot as f32 + 0.5)),
                ),
            });
        }
    }
    Diagram {
        cards,
        wires,
        width: MARGIN * 2. + WIDTH + last as f32 * (WIDTH + GAP),
        height: top.into_iter().fold(0., f32::max),
    }
}

impl Wire {
    fn paint(&self, origin: Point<Pixels>, color: Hsla, line: f32, window: &mut Window) {
        let a = origin + self.from;
        let b = origin + self.to;
        let mut path = PathBuilder::stroke(px(line));
        path.move_to(a);
        let bend = px(GAP / 2.);
        if b.x - a.x > px(GAP) {
            // Route long edges above the intervening columns.
            let lane = origin.y + px(8. + 4. * (self.source % 5) as f32);
            let left = a.x + bend;
            let right = b.x - bend;
            path.cubic_bezier_to(
                point(left + bend, lane),
                point(left, a.y),
                point(left - bend, lane),
            );
            path.line_to(point(right - bend, lane));
            path.cubic_bezier_to(b, point(right + bend, lane), point(right, b.y));
        } else {
            path.cubic_bezier_to(b, point(a.x + bend, a.y), point(b.x - bend, b.y));
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

impl Form {
    fn graph_card(&self, graph: &ShaderGraph, id: usize, card: Card, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let node = &graph.nodes[id];
        let active = self.graph.selected == id;
        let hover = kit.c("hover");
        let accent = kit.c("accent");
        let socket = |highlight| {
            div()
                .flex_none()
                .size(px(9.))
                .rounded(px(5.))
                .bg(if highlight { accent } else { kit.c("textDim") })
        };
        let mut tile = div()
            .absolute()
            .left(px(card.x))
            .top(px(card.y))
            .w(px(WIDTH))
            .h(px(card.height))
            .flex()
            .flex_col()
            .text_size(px(12.))
            .rounded(px(7.))
            .overflow_hidden()
            .bg(kit.c("panel"))
            .border_1()
            .border_color(if active { accent } else { kit.c("border") })
            .child(
                div()
                    .id(("shader-header", id))
                    .role(Role::Button)
                    .aria_label(format!("Node {} {}", id + 1, title(node)))
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .h(px(HEADER))
                    .flex_none()
                    .pl(px(8.))
                    .pr(px(4.))
                    .gap_1()
                    .cursor_pointer()
                    .bg(kit.c(if active { "selection" } else { "panelRaised" }))
                    .hover(move |s| s.bg(hover))
                    .child(
                        div()
                            .text_color(kit.c("textDim"))
                            .child(format!("#{}", id + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title(node)),
                    )
                    .child(socket(active || self.graph.port.is_some()))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.pick_node(id, window, cx)),
                    ),
            );
        for (slot, (label, source)) in inputs(&mut node.clone()).into_iter().enumerate() {
            let pending = active && self.graph.port == Some(slot);
            let linked = self.graph.selected == *source;
            tile = tile.child(
                div()
                    .id(("shader-input", id * 3 + slot))
                    .role(Role::Button)
                    .tab_index(0)
                    .aria_label(format!(
                        "Node {} input {label} from node {}",
                        id + 1,
                        *source + 1
                    ))
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(ROW))
                    .gap_2()
                    .pl(px(4.))
                    .pr(px(8.))
                    .cursor_pointer()
                    .when(pending, |d| d.bg(kit.c("selection")))
                    .hover(move |s| s.bg(hover))
                    .child(socket(pending || linked || active))
                    .child(div().flex_1().child(label))
                    .child(
                        div()
                            .text_color(kit.c("textDim"))
                            .child(format!("#{}", *source + 1)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.graph.valid() {
                            this.graph.begin_link(id, slot);
                            this.error.clear();
                            cx.notify();
                        }
                    })),
            );
        }
        tile.when(graph.output == id, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(ROW))
                    .flex_none()
                    .bg(kit.c("selection"))
                    .child("Surface output"),
            )
        })
    }

    pub(super) fn graph_board(&self, graph: &ShaderGraph, cx: &Context<Self>) -> Stateful<Div> {
        let Diagram {
            cards,
            mut wires,
            width,
            height,
        } = diagram(graph);
        let selection = self.graph.selected;
        let port = self.graph.port;
        let accent = self.kit.c("accent");
        let normal = self.kit.c("textDim");
        let highlight = move |wire: &Wire| match port {
            Some(slot) => wire.target == selection && wire.slot == slot,
            None => wire.source == selection || wire.target == selection,
        };
        wires.sort_by_key(highlight);
        let release = |this: &mut Form, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Form>| {
            this.graph.board.grab = None;
        };
        div()
            .id("shader-board")
            .relative()
            .min_w_0()
            .flex_1()
            .h(px(320.))
            .overflow_scroll()
            .track_scroll(&self.graph.board.scroll)
            .rounded(px(7.))
            .bg(self.kit.c("canvas"))
            .border_1()
            .border_color(self.kit.c("borderSoft"))
            .cursor(CursorStyle::OpenHand)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        for wire in &wires {
                            let (color, line) = if highlight(wire) {
                                (accent, 2.5)
                            } else {
                                (normal, 1.5)
                            };
                            wire.paint(bounds.origin, color, line, window);
                        }
                    },
                )
                .absolute()
                .left_0()
                .top_0()
                .w(px(width))
                .h(px(height)),
            )
            .children(
                cards
                    .into_iter()
                    .enumerate()
                    .map(|(id, card)| self.graph_card(graph, id, card, cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| {
                    let board = &mut this.graph.board;
                    board.grab = Some(e.position - board.scroll.offset());
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let board = &mut this.graph.board;
                if let Some(grab) = board.grab
                    && e.dragging()
                {
                    board.scroll.set_offset(e.position - grab);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release))
    }
}

#[cfg(test)]
mod tests {
    use super::{GAP, HEADER, ShaderGraph, WIDTH, diagram, px};
    use blockloom_core::material::{EffectMode, GraphEffect, GraphNode as Node};

    fn check_layout(graph: &ShaderGraph) {
        graph.validate().unwrap();
        let map = diagram(graph);
        assert_eq!(map.cards.len(), graph.nodes.len());
        for (i, card) in map.cards.iter().enumerate() {
            assert!(card.x + WIDTH <= map.width);
            assert!(card.y + card.height <= map.height);
            for other in &map.cards[..i] {
                assert!(
                    (card.x - other.x).abs() >= WIDTH
                        || card.y + card.height <= other.y
                        || other.y + other.height <= card.y
                );
            }
        }
        let mut wires = map.wires.iter();
        for (target, node) in graph.nodes.iter().enumerate() {
            for (slot, source) in node.refs().into_iter().enumerate() {
                let wire = wires.next().unwrap();
                assert_eq!(
                    (wire.source, wire.target, wire.slot),
                    (source, target, slot)
                );
                assert_eq!(wire.from.x, px(map.cards[source].x + WIDTH));
                assert_eq!(wire.to.x, px(map.cards[target].x));
                assert!(wire.to.x - wire.from.x >= px(GAP));
                assert!(wire.to.y > px(map.cards[target].y + HEADER));
                assert!(wire.to.y < px(map.cards[target].y + map.cards[target].height));
            }
        }
        assert!(wires.next().is_none());
    }

    #[test]
    fn starter_graphs_show_every_port_without_overlapping_nodes() {
        for &mode in EffectMode::ALL {
            check_layout(
                &GraphEffect {
                    mode,
                    ..GraphEffect::default()
                }
                .starter_graph(),
            );
        }
    }

    /// Study 048's cheapest falsification: the material layout alone on a
    /// generated 4,096-node graph. The board then builds one element per card
    /// with no culling, which this does not time.
    #[test]
    fn a_4096_node_graph_lays_out_with_every_card_and_wire() {
        let mut nodes = vec![Node::Time, Node::Uv, Node::Base, Node::Secondary];
        for i in 4..4096 {
            nodes.push(match i % 3 {
                0 => Node::Add { a: i - 1, b: i - 4 },
                1 => Node::Mix {
                    a: i - 1,
                    b: i / 2,
                    t: i - 3,
                },
                _ => Node::Sin { x: i - 2 },
            });
        }
        let graph = ShaderGraph {
            nodes,
            output: 4095,
        };
        graph.validate().unwrap();
        let wires: usize = graph.nodes.iter().map(|n| n.refs().len()).sum();
        let mut times = Vec::new();
        for _ in 0..5 {
            let start = std::time::Instant::now();
            let map = diagram(&graph);
            times.push(start.elapsed());
            assert_eq!(map.cards.len(), 4096);
            assert_eq!(map.wires.len(), wires);
        }
        times.sort();
        eprintln!(
            "material diagram, 4096 nodes, {wires} wires: median {:?}",
            times[2]
        );
    }

    #[test]
    fn forward_shared_repeated_and_detached_nodes_keep_their_asset_ids() {
        let graph = ShaderGraph {
            nodes: vec![
                Node::Mix { a: 1, b: 2, t: 2 },
                Node::Sin { x: 2 },
                Node::Time,
                Node::Base,
            ],
            output: 0,
        };
        check_layout(&graph);
        let layout = diagram(&graph);
        assert_ne!(layout.wires[1].to, layout.wires[2].to);
        assert_eq!(layout.wires[1].from, layout.wires[2].from);
        assert!(layout.wires[1].to.x - layout.wires[1].from.x > px(GAP));
    }
}
