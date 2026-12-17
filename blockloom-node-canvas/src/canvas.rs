//! The canvas's own state: viewport, selection, the port a link starts from,
//! the keyboard cursor and pointer drags. Pointer and keyboard reach the same
//! edits, and every edit goes through the document.
use crate::access;
use crate::layout::{self, Placement, ROW};
use crate::model::{
    CanvasDocument, CanvasEdit, Endpoint, GraphView, History, Memo, NodeId, Side, Socket,
};
use crate::view::{Hit, Scene, Viewport};
use serde_json::Value;

/// Pointer travel, in screen pixels, below which a press is a click.
pub const CLICK_SLOP: f32 = 3.;

/// What the keyboard cursor rests on. It is not the selection: arrows move
/// the cursor, Space selects.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Cursor {
    #[default]
    None,
    Card(NodeId),
    Port(Socket),
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Drag {
    #[default]
    None,
    Pan {
        last: (f32, f32),
        press: (f32, f32),
    },
    Card {
        index: usize,
        grab: (f32, f32),
        start: (f32, f32),
        press: (f32, f32),
        moved: bool,
    },
    Link {
        from: Socket,
        press: (f32, f32),
        moved: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Enter,
    Space,
    Escape,
    Delete,
    Char(char),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    /// Ctrl, or Cmd on macOS.
    pub command: bool,
    pub shift: bool,
}

/// What a key asks of the host beyond the canvas.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Handled,
    Ignored,
    Undo,
    Redo,
    /// Open the selected card's values for editing.
    EditParams(NodeId),
    /// Offer the catalog to add a card at this board point.
    AddAt((f32, f32)),
}

#[derive(Debug, Default)]
pub struct Canvas {
    pub view: GraphView,
    pub placement: Placement,
    pub scene: Scene,
    pub viewport: Viewport,
    pub selected: Option<NodeId>,
    /// The port a link starts from, waiting for its other end.
    pub pending: Option<Socket>,
    pub cursor: Cursor,
    /// The last thing to announce: what an edit did or why it was refused.
    pub message: Option<String>,
    /// While a link is dragged: the board point it reaches, and the socket
    /// under it with whether the document would take that link.
    pub link_end: Option<(f32, f32)>,
    pub link_target: Option<(Socket, bool)>,
    drag: Drag,
}

impl Canvas {
    pub fn new(doc: &impl CanvasDocument, size: (f32, f32)) -> Self {
        let mut canvas = Canvas {
            viewport: Viewport {
                size,
                ..Viewport::default()
            },
            ..Canvas::default()
        };
        canvas.refresh(doc);
        let bounds = canvas.scene.bounds();
        canvas.viewport.fit(bounds);
        canvas
    }

    /// Take the document's current view, keeping placement, viewport and
    /// whatever selection still exists.
    pub fn refresh(&mut self, doc: &impl CanvasDocument) {
        let view = doc.view();
        if view.revision == self.view.revision && !self.view.cards.is_empty() {
            return;
        }
        self.view = view;
        self.placement.sync(&self.view);
        self.rebuild();
        let exists = |id: &str| self.view.card(id).is_some();
        if self.selected.as_deref().is_some_and(|id| !exists(id)) {
            self.selected = None;
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|s| self.view.port_type(s).is_none())
        {
            self.pending = None;
        }
        self.cursor = match std::mem::take(&mut self.cursor) {
            Cursor::Card(id) if exists(&id) => Cursor::Card(id),
            Cursor::Port(s) if self.view.port_type(&s).is_some() => Cursor::Port(s),
            Cursor::Port(s) if exists(&s.at.node) => Cursor::Card(s.at.node),
            _ => Cursor::None,
        };
        self.raise_selected();
    }

    fn rebuild(&mut self) {
        self.scene = Scene::build(&self.view, &self.placement);
        self.raise_selected();
    }

    fn raise_selected(&mut self) {
        self.scene.top = self.selected.as_deref().and_then(|id| self.scene.card(id));
    }

    /// Take a new panel size, keeping the board point at the top left.
    pub fn resize(&mut self, size: (f32, f32)) {
        self.viewport.size = size;
    }

    /// The port a link starts from: the one being dragged, else the pending one.
    pub fn link_from(&self) -> Option<&Socket> {
        match &self.drag {
            Drag::Link { from, .. } => Some(from),
            _ => self.pending.as_ref(),
        }
    }

    /// Show every card.
    pub fn fit(&mut self) {
        self.viewport.fit(self.scene.bounds());
    }

    pub fn select(&mut self, id: Option<NodeId>) {
        self.selected = id;
        self.raise_selected();
    }

    /// Select a card, put the keyboard cursor on it and scroll it into view.
    pub fn reveal(&mut self, id: &str) {
        self.select(Some(id.to_string()));
        self.cursor = Cursor::Card(id.to_string());
        self.reveal_cursor();
    }

    /// Arrange every card from scratch, then keep that as each card's place.
    pub fn arrange(&mut self, doc: &mut impl CanvasDocument) {
        self.placement.arrange(&self.view);
        let moves: Vec<(NodeId, (f32, f32))> = self
            .view
            .cards
            .iter()
            .filter_map(|c| Some((c.id.clone(), self.placement.get(&c.id)?)))
            .filter(|(id, at)| self.view.card(id).and_then(|c| c.at) != Some(*at))
            .collect();
        for (id, at) in moves {
            let _ = doc.commit(CanvasEdit::Move { id, at }, self.memo_same());
        }
        self.refresh(doc);
        self.rebuild();
    }

    fn memo_same(&self) -> Memo {
        Memo {
            before: self.selected.clone(),
            after: self.selected.clone(),
        }
    }

    /// Ask the document for `edit` and follow it. A refusal changes nothing
    /// on the canvas but the message.
    pub fn apply(
        &mut self,
        doc: &mut impl CanvasDocument,
        edit: CanvasEdit,
        after: Option<NodeId>,
    ) -> Result<(), String> {
        let memo = Memo {
            before: self.selected.clone(),
            after: after.clone(),
        };
        let add_at = match &edit {
            CanvasEdit::Add { at, .. } => Some(*at),
            _ => None,
        };
        let said = access::describe_edit(&self.view, &edit);
        match doc.commit(edit, memo) {
            Ok(applied) => {
                let after = match (applied.added, add_at) {
                    (Some(id), Some(at)) => {
                        self.placement.set(&id, at);
                        Some(id)
                    }
                    _ => after,
                };
                self.selected = after;
                self.refresh(doc);
                self.message = Some(said);
                Ok(())
            }
            Err(e) => {
                self.message = Some(e.clone());
                Err(e)
            }
        }
    }

    pub fn undo(&mut self, doc: &mut (impl CanvasDocument + History)) -> bool {
        match doc.undo() {
            Some(selected) => {
                self.after_history(doc, selected);
                self.message = Some("Undone".into());
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self, doc: &mut (impl CanvasDocument + History)) -> bool {
        match doc.redo() {
            Some(selected) => {
                self.after_history(doc, selected);
                self.message = Some("Redone".into());
                true
            }
            None => false,
        }
    }

    fn after_history(&mut self, doc: &impl CanvasDocument, selected: Option<NodeId>) {
        self.pending = None;
        self.selected = selected;
        self.refresh(doc);
        self.raise_selected();
    }

    /// Connect two ports in whichever order they were picked. On refusal the
    /// first port stays pending so another can be tried.
    pub fn link(
        &mut self,
        doc: &mut impl CanvasDocument,
        a: &Socket,
        b: &Socket,
    ) -> Result<(), String> {
        let edit = link_edit(a, b).ok_or_else(|| {
            "Those ports are on the same side: link an output to an input".to_string()
        });
        let result = edit.and_then(|edit| {
            let selected = self.selected.clone();
            self.apply(doc, edit, selected)
        });
        match &result {
            Ok(()) => self.pending = None,
            Err(e) => {
                self.message = Some(e.clone());
                self.pending = Some(a.clone());
            }
        }
        result
    }

    /// Feed `to`'s value from nothing.
    pub fn disconnect(
        &mut self,
        doc: &mut impl CanvasDocument,
        to: &Endpoint,
    ) -> Result<(), String> {
        let selected = self.selected.clone();
        self.apply(doc, CanvasEdit::Disconnect { to: to.clone() }, selected)
    }

    pub fn remove_selected(&mut self, doc: &mut impl CanvasDocument) -> Result<(), String> {
        let Some(id) = self.selected.clone() else {
            return Err("No card is selected: select one first".into());
        };
        self.apply(doc, CanvasEdit::Remove { id }, None)
    }

    pub fn add(
        &mut self,
        doc: &mut impl CanvasDocument,
        node: &str,
        at: (f32, f32),
    ) -> Result<(), String> {
        self.apply(
            doc,
            CanvasEdit::Add {
                node: node.to_string(),
                at,
            },
            None,
        )?;
        if let Some(id) = self.selected.clone() {
            self.cursor = Cursor::Card(id);
        }
        Ok(())
    }

    pub fn set_param(
        &mut self,
        doc: &mut impl CanvasDocument,
        id: &str,
        name: &str,
        value: Value,
    ) -> Result<(), String> {
        let selected = self.selected.clone();
        self.apply(
            doc,
            CanvasEdit::Param {
                id: id.to_string(),
                name: name.to_string(),
                value,
            },
            selected,
        )
    }

    // Pointer.

    pub fn pointer_down(&mut self, doc: &mut impl CanvasDocument, at: (f32, f32)) {
        self.message = None;
        match self.scene.hit(&self.view, &self.viewport, at) {
            Some(Hit::Socket(socket)) => {
                self.drag = Drag::Link {
                    from: socket,
                    press: at,
                    moved: false,
                };
            }
            Some(hit) => {
                let index = hit.card().unwrap();
                let id = self.view.cards[index].id.clone();
                self.select(Some(id.clone()));
                self.cursor = Cursor::Card(id);
                let rect = self.scene.rects[index];
                let p = self.viewport.to_board(at);
                self.drag = Drag::Card {
                    index,
                    grab: (p.0 - rect.x, p.1 - rect.y),
                    start: (rect.x, rect.y),
                    press: at,
                    moved: false,
                };
            }
            None => {
                self.drag = Drag::Pan {
                    last: at,
                    press: at,
                }
            }
        }
        let _ = doc;
    }

    pub fn pointer_move(&mut self, doc: &impl CanvasDocument, at: (f32, f32)) {
        match &mut self.drag {
            Drag::None => {}
            Drag::Pan { last, .. } => {
                let (dx, dy) = (at.0 - last.0, at.1 - last.1);
                *last = at;
                self.viewport.drag(dx, dy);
            }
            Drag::Card {
                index,
                grab,
                press,
                moved,
                ..
            } => {
                *moved |= far(*press, at);
                if *moved {
                    let p = self.viewport.to_board(at);
                    let to = (p.0 - grab.0, p.1 - grab.1);
                    let i = *index;
                    self.scene.move_card(&self.view, i, to);
                }
            }
            Drag::Link { from, press, moved } => {
                *moved |= far(*press, at);
                let from = from.clone();
                self.link_end = Some(self.viewport.to_board(at));
                self.link_target = match self.scene.hit(&self.view, &self.viewport, at) {
                    // Ask the document once per socket the link reaches.
                    Some(Hit::Socket(s)) if s != from => match self.link_target.take() {
                        Some((same, ok)) if same == s => Some((same, ok)),
                        _ => {
                            let ok = link_edit(&from, &s).is_some_and(|e| doc.preview(&e).is_ok());
                            Some((s, ok))
                        }
                    },
                    _ => None,
                };
            }
        }
    }

    pub fn pointer_up(&mut self, doc: &mut impl CanvasDocument, at: (f32, f32)) {
        self.pointer_move(doc, at);
        self.link_end = None;
        self.link_target = None;
        match std::mem::take(&mut self.drag) {
            Drag::None => {}
            // A click on empty board drops the selection; a pan doesn't.
            Drag::Pan { press, .. } => {
                if !far(press, at) {
                    self.click_empty();
                }
            }
            Drag::Card {
                index,
                start,
                moved,
                ..
            } => {
                if moved {
                    let r = self.scene.rects[index];
                    let id = self.view.cards[index].id.clone();
                    self.placement.set(&id, (r.x, r.y));
                    let edit = CanvasEdit::Move {
                        id: id.clone(),
                        at: (r.x, r.y),
                    };
                    if self.apply(doc, edit, Some(id)).is_err() {
                        self.placement
                            .set(&self.view.cards[index].id.clone(), start);
                        self.rebuild();
                    }
                }
            }
            Drag::Link { from, moved, .. } => {
                let target = match self.scene.hit(&self.view, &self.viewport, at) {
                    Some(Hit::Socket(s)) if s != from => Some(s),
                    _ => None,
                };
                match (target, moved) {
                    (Some(target), true) => {
                        let _ = self.link(doc, &from, &target);
                    }
                    (_, true) => {
                        self.pending = None;
                        self.message = Some("Link cancelled".into());
                    }
                    (_, false) => self.click_socket(doc, from),
                }
            }
        }
    }

    /// A click on empty board: drop the selection and any pending link.
    pub fn click_empty(&mut self) {
        self.select(None);
        self.pending = None;
    }

    fn click_socket(&mut self, doc: &mut impl CanvasDocument, socket: Socket) {
        self.cursor = Cursor::Port(socket.clone());
        self.step_link(doc, socket);
    }

    /// One step of linking from a port: start, finish or cancel.
    fn step_link(&mut self, doc: &mut impl CanvasDocument, socket: Socket) {
        match self.pending.clone() {
            None => {
                self.message = Some(access::linking(&self.view, &socket));
                self.pending = Some(socket);
            }
            Some(p) if p == socket => {
                self.pending = None;
                self.message = Some("Link cancelled".into());
            }
            Some(p) => {
                let _ = self.link(doc, &p, &socket);
            }
        }
    }

    /// Wheel or touchpad: pan, or zoom around the pointer with Ctrl or Cmd.
    pub fn scroll(&mut self, at: (f32, f32), delta: (f32, f32), zoom: bool) {
        if zoom {
            self.viewport.zoom_at(at, (-delta.1 / 200.).exp());
        } else {
            self.viewport.drag(delta.0, delta.1);
        }
    }

    // Keyboard.

    pub fn key(&mut self, doc: &mut impl CanvasDocument, key: Key, mods: Mods) -> Outcome {
        if mods.command {
            match key {
                Key::Char('z') | Key::Char('Z') if mods.shift => return Outcome::Redo,
                Key::Char('z') => return Outcome::Undo,
                Key::Char('y') => return Outcome::Redo,
                Key::Left | Key::Right | Key::Up | Key::Down => return self.nudge(doc, key),
                _ => return Outcome::Ignored,
            }
        }
        match (self.cursor.clone(), key) {
            (_, Key::Char('f')) => {
                self.fit();
                Outcome::Handled
            }
            (_, Key::Char('a')) => {
                let area = self.viewport.area();
                Outcome::AddAt((area.x + layout::MARGIN, area.y + layout::MARGIN))
            }
            (Cursor::None, Key::Left | Key::Right | Key::Up | Key::Down | Key::Enter) => {
                let start = self
                    .selected
                    .clone()
                    .or_else(|| self.nearest_to_view())
                    .map(Cursor::Card)
                    .unwrap_or_default();
                self.cursor = start;
                self.reveal_cursor();
                Outcome::Handled
            }
            (Cursor::Card(id), Key::Left | Key::Right | Key::Up | Key::Down) => {
                if let Some(next) = self.neighbour(&id, key) {
                    self.cursor = Cursor::Card(next);
                    self.reveal_cursor();
                }
                Outcome::Handled
            }
            (Cursor::Card(id), Key::Space) => {
                self.select(Some(id));
                Outcome::Handled
            }
            (Cursor::Card(id), Key::Enter) => {
                let card = self.view.card(&id).unwrap();
                // While linking, enter on the side that can take the link.
                let side = match &self.pending {
                    Some(p) => p.side.other(),
                    None if !card.schema.inputs.is_empty() => Side::Input,
                    None => Side::Output,
                };
                let side = if card.ports(side).is_empty() {
                    side.other()
                } else {
                    side
                };
                if let Some(port) = card.ports(side).first() {
                    self.cursor = Cursor::Port(Socket {
                        side,
                        at: Endpoint::new(id, port.name.clone()),
                    });
                }
                Outcome::Handled
            }
            (Cursor::Card(id), Key::Char('e')) => {
                self.select(Some(id.clone()));
                Outcome::EditParams(id)
            }
            (Cursor::Card(id), Key::Delete) => {
                self.select(Some(id));
                let _ = self.remove_selected(doc);
                Outcome::Handled
            }
            (Cursor::Card(_), Key::Escape) => {
                if self.pending.take().is_some() {
                    self.message = Some("Link cancelled".into());
                } else {
                    self.select(None);
                }
                Outcome::Handled
            }
            (Cursor::Port(s), Key::Up | Key::Down) => {
                let card = self.view.card(&s.at.node).unwrap();
                let ports = card.ports(s.side);
                let slot = card.port(s.side, &s.at.port).unwrap().0;
                // Up from the first port goes back to the card, keeping any
                // pending link, so the cursor can go find the other end.
                if key == Key::Up && slot == 0 {
                    self.cursor = Cursor::Card(s.at.node);
                    return Outcome::Handled;
                }
                let next = if key == Key::Up {
                    slot.checked_sub(1)
                } else {
                    Some(slot + 1).filter(|&n| n < ports.len())
                };
                if let Some(n) = next {
                    self.cursor = Cursor::Port(Socket {
                        side: s.side,
                        at: Endpoint::new(s.at.node.clone(), ports[n].name.clone()),
                    });
                }
                Outcome::Handled
            }
            (Cursor::Port(s), Key::Left | Key::Right) => {
                let side = if key == Key::Left {
                    Side::Input
                } else {
                    Side::Output
                };
                let card = self.view.card(&s.at.node).unwrap();
                if side != s.side && !card.ports(side).is_empty() {
                    let slot = card.port(s.side, &s.at.port).unwrap().0;
                    let ports = card.ports(side);
                    let port = &ports[slot.min(ports.len() - 1)];
                    self.cursor = Cursor::Port(Socket {
                        side,
                        at: Endpoint::new(s.at.node.clone(), port.name.clone()),
                    });
                }
                Outcome::Handled
            }
            (Cursor::Port(s), Key::Enter | Key::Space) => {
                self.step_link(doc, s);
                Outcome::Handled
            }
            (Cursor::Port(s), Key::Delete) => {
                if s.side == Side::Input && self.view.source(&s.at).is_some() {
                    let _ = self.disconnect(doc, &s.at);
                }
                Outcome::Handled
            }
            (Cursor::Port(s), Key::Escape) => {
                if self.pending.take().is_some() {
                    self.message = Some("Link cancelled".into());
                } else {
                    self.cursor = Cursor::Card(s.at.node);
                }
                Outcome::Handled
            }
            (Cursor::None, Key::Escape) => {
                self.pending = None;
                self.select(None);
                Outcome::Handled
            }
            _ => Outcome::Ignored,
        }
    }

    /// Ctrl or Cmd with an arrow moves the cursor's card one row.
    fn nudge(&mut self, doc: &mut impl CanvasDocument, key: Key) -> Outcome {
        let id = match &self.cursor {
            Cursor::Card(id) => id.clone(),
            Cursor::Port(s) => s.at.node.clone(),
            Cursor::None => return Outcome::Ignored,
        };
        let Some(at) = self.placement.get(&id) else {
            return Outcome::Ignored;
        };
        let (dx, dy) = match key {
            Key::Left => (-ROW, 0.),
            Key::Right => (ROW, 0.),
            Key::Up => (0., -ROW),
            _ => (0., ROW),
        };
        let to = (at.0 + dx, at.1 + dy);
        self.placement.set(&id, to);
        let _ = self.apply(
            doc,
            CanvasEdit::Move {
                id: id.clone(),
                at: to,
            },
            Some(id),
        );
        self.rebuild();
        self.reveal_cursor();
        Outcome::Handled
    }

    fn nearest_to_view(&self) -> Option<NodeId> {
        let area = self.viewport.area();
        (0..self.scene.rects.len())
            .min_by(|&a, &b| {
                let d = |i: usize| {
                    let r = self.scene.rects[i];
                    (r.x - area.x).hypot(r.y - area.y)
                };
                d(a).total_cmp(&d(b))
            })
            .map(|i| self.view.cards[i].id.clone())
    }

    /// The nearest card from `id` in an arrow's direction, favouring cards
    /// straight ahead.
    fn neighbour(&self, id: &str, key: Key) -> Option<NodeId> {
        let from = self.scene.rects[self.scene.card(id)?];
        let centre = |r: layout::Rect| (r.x + r.w / 2., r.y + r.h / 2.);
        let (cx, cy) = centre(from);
        let mut best: Option<(f32, usize)> = None;
        for (i, r) in self.scene.rects.iter().enumerate() {
            if self.view.cards[i].id == id {
                continue;
            }
            let (x, y) = centre(*r);
            let (ahead, side) = match key {
                Key::Left => (cx - x, (y - cy).abs()),
                Key::Right => (x - cx, (y - cy).abs()),
                Key::Up => (cy - y, (x - cx).abs()),
                _ => (y - cy, (x - cx).abs()),
            };
            if ahead <= 0. {
                continue;
            }
            let score = ahead + side * 2.;
            if best.is_none_or(|(s, _)| score < s) {
                best = Some((score, i));
            }
        }
        best.map(|(_, i)| self.view.cards[i].id.clone())
    }

    fn reveal_cursor(&mut self) {
        let id = match &self.cursor {
            Cursor::Card(id) => id,
            Cursor::Port(s) => &s.at.node,
            Cursor::None => return,
        };
        if let Some(i) = self.scene.card(id) {
            self.viewport.reveal(self.scene.rects[i]);
        }
    }

    /// The cursor's accessible name, for the one focusable canvas element.
    pub fn cursor_label(&self) -> String {
        match &self.cursor {
            Cursor::None => access::board(&self.view),
            Cursor::Card(id) => self
                .view
                .card(id)
                .map(|c| access::card(&self.view, c, self.selected.as_deref() == Some(id)))
                .unwrap_or_default(),
            Cursor::Port(s) => access::port(&self.view, s, self.pending.as_ref()),
        }
    }
}

fn far(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() > CLICK_SLOP || (a.1 - b.1).abs() > CLICK_SLOP
}

/// The Connect edit two ports make, output first; None if they share a side.
pub fn link_edit(a: &Socket, b: &Socket) -> Option<CanvasEdit> {
    match (a.side, b.side) {
        (Side::Output, Side::Input) => Some(CanvasEdit::Connect {
            from: a.at.clone(),
            to: b.at.clone(),
        }),
        (Side::Input, Side::Output) => Some(CanvasEdit::Connect {
            from: b.at.clone(),
            to: a.at.clone(),
        }),
        _ => None,
    }
}
