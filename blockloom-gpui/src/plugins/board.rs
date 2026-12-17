//! A plugin command that answers cards gets a node board under its Run
//! button: drag to pan, Ctrl or Cmd and scroll to zoom, a card's header to
//! select it, and the selected card's values and wiring listed below the
//! board, so the graph reads without a pointer too.
use super::{Plugins, frame, view::heading};
use crate::node_canvas::{self, Board, GAP, HEADER, ROW, WIDTH};
use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

/// How tall a board is beside how wide.
const ASPECT: f32 = 0.9;
const TALLEST: f32 = 420.;

/// A board a command answered with, and how the editor is moving it.
pub(super) struct BoardState {
    pub(super) board: Board,
    /// Where the board was last drawn, for pointer positions.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    grab: Option<Point<Pixels>>,
}

impl BoardState {
    pub(super) fn new(mut board: Board, width: f32) -> Self {
        let (w, h) = size(width);
        board.fit(w, h);
        Self {
            board,
            bounds: Rc::new(Cell::new(Bounds::default())),
            grab: None,
        }
    }

    /// Keep the view and selection of an earlier answer for the same graph.
    pub(super) fn keep(&mut self, old: &BoardState) {
        self.board.view = old.board.view.clone();
        let id = old.board.selected.map(|i| old.board.cards[i].id.clone());
        self.board.selected = id.and_then(|id| self.board.cards.iter().position(|c| c.id == id));
    }

    fn local(&self, at: Point<Pixels>) -> (f32, f32) {
        let origin = self.bounds.get().origin;
        (f32::from(at.x - origin.x), f32::from(at.y - origin.y))
    }
}

fn size(width: f32) -> (f32, f32) {
    let w = width.max(64.);
    (w, (w * ASPECT).min(TALLEST))
}

fn wire(a: Point<Pixels>, b: Point<Pixels>, zoom: f32, color: Hsla, window: &mut Window) {
    let mut path = PathBuilder::stroke(px(1.5));
    path.move_to(a);
    let bend = px(GAP / 2. * zoom);
    path.cubic_bezier_to(b, point(a.x + bend, a.y), point(b.x - bend, b.y));
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

impl Plugins {
    pub(super) fn board_view(&self, key: String, cx: &Context<Self>) -> Option<Div> {
        let state = self.panels.boards.get(&key)?;
        let kit = &self.kit;
        let board = &state.board;
        let (w, h) = size((self.records.width - 28.) as f32);
        let view = board.view.clone();
        let zoom = view.zoom;
        let shown = board.visible(w, h);
        let wires: Vec<_> = board
            .wires(w, h)
            .into_iter()
            .map(|(from, to, slot)| {
                let a = view.screen(board.cards[from].output());
                let b = view.screen(board.cards[to].socket(slot));
                let lit = board.selected.is_some_and(|s| s == from || s == to);
                (point(px(a.0), px(a.1)), point(px(b.0), px(b.1)), lit)
            })
            .collect();
        let (normal, accent) = (kit.c("textDim"), kit.c("accent"));
        let bounds = state.bounds.clone();

        let mut canvas_view = div()
            .id(SharedString::from(format!("board-{key}")))
            .relative()
            .overflow_hidden()
            .w(px(w))
            .h(px(h))
            .rounded(px(7.))
            .bg(kit.c("canvas"))
            .border_1()
            .border_color(kit.c("borderSoft"))
            .cursor(CursorStyle::OpenHand)
            .child(
                canvas(
                    move |b, _, _| bounds.set(b),
                    move |b, _, window, _| {
                        for (a, z, lit) in &wires {
                            let color = if *lit { accent } else { normal };
                            wire(b.origin + *a, b.origin + *z, zoom, color, window);
                        }
                    },
                )
                .absolute()
                .left_0()
                .top_0()
                .size_full(),
            );
        for i in shown {
            let card = &board.cards[i];
            let (x, y) = view.screen((card.x, card.y));
            let selected = board.selected == Some(i);
            let hover = kit.c("hover");
            let mut tile = div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(WIDTH * zoom))
                .h(px(card.height() * zoom))
                .flex()
                .flex_col()
                .overflow_hidden()
                .text_size(px(11. * zoom))
                .rounded(px(6. * zoom))
                .bg(kit.c("panel"))
                .border_1()
                .border_color(kit.c(if selected { "accent" } else { "border" }))
                .child(
                    div()
                        .id(SharedString::from(format!("card-{key}-{i}")))
                        .role(Role::Button)
                        .tab_index(0)
                        .aria_label(format!("{} card {}", card.family, card.title))
                        .flex()
                        .items_center()
                        .flex_none()
                        .h(px(HEADER * zoom))
                        .px(px(6. * zoom))
                        .cursor_pointer()
                        .bg(kit.c(if selected { "selection" } else { "panelRaised" }))
                        .hover(move |s| s.bg(hover))
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(card.title.clone()),
                        )
                        .on_click(cx.listener({
                            let key = key.clone();
                            move |this, _, _, cx| {
                                if let Some(state) = this.panels.boards.get_mut(&key) {
                                    state.board.selected = Some(i);
                                    cx.notify();
                                }
                            }
                        })),
                );
            // Rows read only once they are big enough to.
            if zoom >= 0.6 {
                let row = |left: String, right: String, dim: bool| {
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .flex_none()
                        .h(px(ROW * zoom))
                        .px(px(6. * zoom))
                        .child(div().flex_1().truncate().child(left))
                        .child(
                            div()
                                .truncate()
                                .text_color(kit.c(if dim { "textDim" } else { "text" }))
                                .child(right),
                        )
                };
                for input in &card.inputs {
                    let source = match (input.from, &input.missing) {
                        (Some(from), _) => board.cards[from].title.clone(),
                        (None, Some(name)) => format!("missing {name}"),
                        (None, None) => String::new(),
                    };
                    tile = tile.child(row(input.port.clone(), source, true));
                }
                for field in &card.fields {
                    tile = tile.child(row(
                        field.name.clone(),
                        node_canvas::shown(&field.value),
                        false,
                    ));
                }
            }
            canvas_view = canvas_view.child(tile);
        }
        let release = {
            let key = key.clone();
            move |this: &mut Plugins, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Plugins>| {
                if let Some(state) = this.panels.boards.get_mut(&key) {
                    state.grab = None;
                }
            }
        };
        canvas_view = canvas_view
            .on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let key = key.clone();
                    move |this, e: &MouseDownEvent, _, cx| {
                        if let Some(state) = this.panels.boards.get_mut(&key) {
                            state.grab = Some(e.position);
                            // Pressing anywhere on a card selects it.
                            if let Some(i) = state.board.hit(state.local(e.position)) {
                                state.board.selected = Some(i);
                                cx.notify();
                            }
                        }
                    }
                }),
            )
            .on_mouse_move(cx.listener({
                let key = key.clone();
                move |this, e: &MouseMoveEvent, _, cx| {
                    let Some(state) = this.panels.boards.get_mut(&key) else {
                        return;
                    };
                    if let Some(grab) = state.grab
                        && e.dragging()
                    {
                        let d = e.position - grab;
                        state.board.view.drag(f32::from(d.x), f32::from(d.y));
                        state.grab = Some(e.position);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(release.clone()))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release))
            .on_scroll(cx.listener({
                let key = key.clone();
                move |this, e: &ScrollEvent, _, cx| {
                    let Some(state) = this.panels.boards.get_mut(&key) else {
                        return;
                    };
                    let (dx, dy) = match e.delta {
                        ScrollDelta::Lines(p) => (p.x * 20., p.y * 20.),
                        ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
                    };
                    if e.modifiers.control || e.modifiers.platform {
                        let at = state.local(e.position);
                        state
                            .board
                            .view
                            .zoom_at(at, (1. + dy * 0.005).clamp(0.5, 2.));
                    } else {
                        state.board.view.drag(dx, dy);
                    }
                    cx.notify();
                }
            }));

        let zoom_button = |label: &'static str, factor: Option<f32>| {
            let key = key.clone();
            frame::button(kit, label, false).on_click(cx.listener(move |this, _, _, cx| {
                let width = (this.records.width - 28.) as f32;
                if let Some(state) = this.panels.boards.get_mut(&key) {
                    let (w, h) = size(width);
                    match factor {
                        Some(f) => state.board.view.zoom_at((w / 2., h / 2.), f),
                        None => state.board.fit(w, h),
                    }
                    cx.notify();
                }
            }))
        };
        let mut column = div()
            .flex()
            .flex_col()
            .gap_2()
            .when_some(board.problem.clone(), |c, problem| {
                c.child(self.note(format!("This graph can't generate yet: {problem}"), true))
            })
            .child(canvas_view)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(zoom_button("Zoom in", Some(1.25)))
                    .child(zoom_button("Zoom out", Some(0.8)))
                    .child(zoom_button("Fit", None)),
            );
        // The selected card, as a list that names where each input comes from.
        if let Some(i) = board.selected {
            let card = &board.cards[i];
            let mut list = div()
                .flex()
                .flex_col()
                .gap_1()
                .text_size(px(12.))
                .child(heading(card.title.clone()))
                .child(self.note(card.id.clone(), false));
            for input in &card.inputs {
                let line = match (input.from, &input.missing) {
                    (Some(from), _) => format!("{}: from {}", input.port, board.cards[from].title),
                    (None, Some(name)) => format!("{}: missing {name}", input.port),
                    (None, None) => input.port.clone(),
                };
                let mut entry = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(line));
                if let Some(from) = input.from {
                    let key = key.clone();
                    entry = entry.child(frame::button(kit, "Go", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(state) = this.panels.boards.get_mut(&key) {
                                state.board.selected = Some(from);
                                state.board.reveal(from);
                                cx.notify();
                            }
                        },
                    )));
                }
                list = list.child(entry);
            }
            for field in &card.fields {
                list = list.child(format!("{}: {}", field.name, field.value));
            }
            column = column.child(list);
        }
        Some(column)
    }
}

#[cfg(test)]
mod tests {
    use super::{BoardState, size};
    use crate::node_canvas::Board;
    use serde_json::json;

    #[test]
    fn a_new_answer_keeps_the_view_and_the_selected_card() {
        let answer = |extra: bool| {
            let mut nodes = vec![
                json!({"id": "/a", "type": "y", "inputs": []}),
                json!({"id": "", "type": "graph", "inputs": [{"port": "terrain", "from": "/a"}]}),
            ];
            if extra {
                nodes.insert(0, json!({"id": "/b", "type": "x", "inputs": []}));
            }
            json!({"nodes": nodes})
        };
        let mut old = BoardState::new(Board::from_answer(&answer(false)).unwrap(), 300.);
        // A fitted board starts no larger than zoom 1, inside its frame.
        let (w, h) = size(300.);
        assert!(old.board.view.zoom <= 1.);
        assert_eq!(old.board.visible(w, h), [0, 1]);
        old.board.view.drag(-40., 12.);
        old.board.selected = Some(0);
        let mut new = BoardState::new(Board::from_answer(&answer(true)).unwrap(), 300.);
        new.keep(&old);
        assert_eq!(new.board.view.pan, old.board.view.pan);
        // The card is found by its id, not its place in the answer.
        assert_eq!(new.board.selected, Some(1));
        assert_eq!(new.board.cards[1].id, "/a");
    }
}
