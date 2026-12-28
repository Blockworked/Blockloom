//! A plugin command that answers cards gets a node board under its Run
//! button: drag to pan, Ctrl or Cmd and scroll to zoom, a card's header to
//! select it, and the selected card's values and wiring listed below the
//! board, so the graph reads without a pointer too.
use super::{
    Plugins, Request, frame,
    panels::{Call, Restore},
    picker, preview,
    view::heading,
};
use crate::node_canvas::{self, Board, GAP, HEADER, ROW, WIDTH};
use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use blockstitch_view::property_form::PropertyForm;
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc};

/// How tall a board is beside how wide.
const ASPECT: f32 = 0.9;
const TALLEST: f32 = 420.;

/// How a plugin's answer says a card's values are set: the command that
/// sets one (taking `text`, `file`, `path` and `value`) and the file a
/// draft saves to.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Edit {
    pub(super) command: String,
    /// The command that turns a number into a parameter, if the plugin has one.
    pub(super) expose: Option<String>,
    pub(super) file: String,
}

/// The selected card's values as a form, and the pointer each field sets.
struct Values {
    card: Option<usize>,
    view: Entity<StitchPropertyForm>,
    /// Each box's name, the pointer it sets and the text it started with.
    paths: Vec<(String, String, String)>,
    _edits: Subscription,
}

/// A board a command answered with, and how the editor is moving it.
pub(super) struct BoardState {
    pub(super) board: Board,
    /// Where the board was last drawn, for pointer positions.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    grab: Option<Point<Pixels>>,
    /// The panel and item that drew it, so its edits run as that item.
    origin: (Value, usize),
    pub(super) edit: Option<Edit>,
    /// Unsaved text with the edits made so far; none is the file as saved.
    pub(super) draft: Option<String>,
    /// Exact bytes of the document opened by a paired board.
    original: Option<String>,
    revision: u64,
    /// Earlier drafts, newest last, for Undo.
    history: Vec<Option<String>>,
    /// Values still to set, one answer at a time.
    queue: Vec<(String, String)>,
    values: Option<Values>,
    /// The answer's exposed parameters, and their boxes.
    parameters: Vec<Value>,
    knobs: Option<Values>,
}

/// A parameter's box: its name and unit, pointer and value.
fn knob(p: &Value) -> (String, String, String) {
    let name = p["name"].as_str().unwrap_or("");
    let label = match p["unit"].as_str().filter(|u| !u.is_empty()) {
        Some(unit) => format!("{name} ({unit})"),
        None => name.to_string(),
    };
    let path = p["path"].as_str().unwrap_or("").to_string();
    (label, path, spelled(&p["value"]))
}

/// The numbers on `card` that could become parameters: label and pointer.
fn exposable(card: &node_canvas::Card) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for field in &card.fields {
        if !field.path.is_empty() {
            boxes(&field.name, &field.path, &field.value, &mut found);
        }
    }
    found
        .into_iter()
        .filter(|(_, path, text)| !path.starts_with("/parameters/") && text.parse::<f64>().is_ok())
        .map(|(label, path, _)| (label, path))
        .collect()
}

/// A parameter name from a card's title and a field, such as `hills_scale`
/// or `multiply_inputs_1`, unlike any in `taken`.
fn parameter_name(title: &str, field: &str, taken: &[&str]) -> String {
    let mut base: String = format!("{title}_{field}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    base = base
        .split('_')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    if !base.starts_with(|c: char| c.is_ascii_alphabetic()) {
        base = format!("p_{base}");
    }
    base.truncate(56);
    let mut name = base.clone();
    let mut n = 2;
    while taken.contains(&name.as_str()) {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

/// How a value reads in a text box: a word as itself unless it would read
/// back as something else (a number or a switch), and JSON otherwise.
pub(super) fn spelled(value: &Value) -> String {
    match value {
        Value::String(s) if serde_json::from_str::<Value>(s).is_err() => s.clone(),
        v => v.to_string(),
    }
}

impl BoardState {
    pub(super) fn new(mut board: Board, width: f32, call: &Call, answer: &Value) -> Self {
        let (w, h) = size(width);
        board.fit(w, h);
        let edit = answer["edit"]["command"]
            .as_str()
            .filter(|c| !c.is_empty() && !c.contains('/'))
            .map(|command| Edit {
                command: command.to_string(),
                expose: answer["edit"]["expose"]
                    .as_str()
                    .filter(|c| !c.is_empty() && !c.contains('/'))
                    .map(str::to_string),
                file: answer["edit"]["file"].as_str().unwrap_or("").to_string(),
            });
        Self {
            board,
            bounds: Rc::new(Cell::new(Bounds::default())),
            grab: None,
            origin: call.origin(),
            edit,
            draft: None,
            original: None,
            revision: 0,
            history: Vec::new(),
            queue: Vec::new(),
            values: None,
            parameters: answer["parameters"].as_array().cloned().unwrap_or_default(),
            knobs: None,
        }
    }

    fn preview_index(&self) -> Option<usize> {
        preview::preview_for(&self.origin.0, self.origin.1)
    }

    pub(super) fn unsaved_file(&self) -> Option<&str> {
        self.draft.as_ref()?;
        self.edit.as_ref().map(|edit| edit.file.as_str())
    }

    pub(super) fn preview(&self, key: &str, panel: &Value) -> Option<(usize, preview::Revision)> {
        if &self.origin.0 != panel {
            return None;
        }
        Some((
            self.preview_index()?,
            preview::Revision {
                board: key.to_string(),
                file: self.unsaved_file()?.to_owned(),
                number: self.revision,
            },
        ))
    }

    pub(super) fn matches(&self, rev: &preview::Revision) -> bool {
        self.revision == rev.number && self.unsaved_file() == Some(rev.file.as_str())
    }

    fn current_text(&self) -> &str {
        self.draft
            .as_deref()
            .or(self.original.as_deref())
            .unwrap_or_default()
    }

    /// Validate the answer before taking anything out of the live board.
    fn accept(&mut self, call: &Call, value: &Value, old: Option<&mut Self>) -> Result<(), String> {
        if call.board_preview().is_some() {
            let mismatch = "The graph source changed: reopen the file before editing.";
            let file = self.edit.as_ref().map(|e| e.file.as_str());
            if call.is_edit() {
                let prior = old.as_deref().ok_or(mismatch)?;
                if call.source(value)?.is_some()
                    || prior.original.is_none()
                    || prior.edit != self.edit
                    || prior.origin != self.origin
                    || (call.restore.is_none() && value["text"].as_str().is_none_or(str::is_empty))
                {
                    return Err(mismatch.into());
                }
                self.original = prior.original.clone();
                self.revision = prior.revision + 1;
            } else {
                if old.as_deref().is_some_and(|s| s.draft.is_some()) {
                    return Err("The graph has unsaved changes: save or discard the draft before opening a graph.".into());
                }
                if let Some(path) = call.source(value)? {
                    if file != Some(path) {
                        return Err(mismatch.into());
                    }
                    self.original = Some(
                        value["source_text"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .ok_or(mismatch)?
                            .to_owned(),
                    );
                } else {
                    // Pasted input has no verified file to overwrite.
                    self.edit = None;
                    return Ok(());
                }
                if let Some(prior) = old.as_deref() {
                    if prior.origin != self.origin
                        || prior.edit != self.edit
                        || prior.original != self.original
                    {
                        return Ok(());
                    }
                    self.revision = prior.revision + 1;
                }
            }
        }
        if let Some(old) = old {
            self.keep(old, call.is_edit(), value);
            match call.restore {
                Some(Restore::Undo) => self.draft = self.history.pop().flatten(),
                Some(Restore::Discard) => self.history.push(self.draft.take()),
                None => {}
            }
        }
        Ok(())
    }

    /// Carry the view, selection and draft of an earlier answer for the same
    /// graph. An edit's answer carries the new draft as `text`; any other
    /// answer is the file as saved, and the old draft stays in Undo.
    pub(super) fn keep(&mut self, old: &mut BoardState, edited: bool, answer: &Value) {
        self.board.view = old.board.view.clone();
        let id = old.board.selected.map(|i| old.board.cards[i].id.clone());
        self.board.selected = id.and_then(|id| self.board.cards.iter().position(|c| c.id == id));
        self.history = std::mem::take(&mut old.history);
        self.queue = std::mem::take(&mut old.queue);
        self.draft = old.draft.take();
        match answer["text"].as_str() {
            Some(text) if edited => {
                if self.draft.as_deref() != Some(text) {
                    self.history.push(self.draft.take());
                    self.draft = Some(text.to_string());
                }
            }
            _ if !edited && self.draft.is_some() => {
                self.history.push(self.draft.take());
            }
            _ => {}
        }
        if self.edit.is_none() {
            self.edit = old.edit.clone();
        }
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &Entity<StitchPropertyForm>> {
        self.values.iter().chain(&self.knobs).map(|v| &v.view)
    }

    /// The call that makes the number at `path` a parameter called `name`.
    fn expose_call(&self, path: &str, name: &str) -> Option<Call> {
        let edit = self.edit.as_ref()?;
        let (panel, index) = &self.origin;
        Some(Call::edit(
            panel,
            *index,
            edit.expose.as_deref()?,
            json!({"text": self.current_text(), "file": edit.file,
                "path": path, "name": name}),
        ))
    }

    /// The call that sets `path` to `value` on the current draft.
    fn set_call(&self, path: &str, value: &str) -> Option<Call> {
        let edit = self.edit.as_ref()?;
        let (panel, index) = &self.origin;
        Some(Call::edit(
            panel,
            *index,
            &edit.command,
            json!({"text": self.current_text(), "file": edit.file,
                "path": path, "value": value}),
        ))
    }

    /// The call that outlines `text` (or the file, when none) again.
    fn outline_call(&self, text: Option<&str>) -> Call {
        let (panel, index) = &self.origin;
        let own = super::text(&panel["panel"]["items"][*index]["command"]).to_string();
        let file = self
            .edit
            .as_ref()
            .map(|e| e.file.clone())
            .unwrap_or_default();
        Call::edit(
            panel,
            *index,
            &own,
            json!({"text": text.or(self.original.as_deref()).unwrap_or(""), "file": file}),
        )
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
                            move |this, _, _, cx| this.select_card(&key, i, cx)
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
                        let Some(state) = this.panels.boards.get_mut(&key) else {
                            return;
                        };
                        state.grab = Some(e.position);
                        // Pressing anywhere on a card selects it.
                        if let Some(i) = state.board.hit(state.local(e.position)) {
                            this.select_card(&key, i, cx);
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
        // The graph's parameters: the numbers to tune without opening it.
        if let Some(knobs) = &state.knobs {
            let set = key.clone();
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(px(12.))
                    .child(heading("Parameters"))
                    .child(knobs.view.clone())
                    .child(div().flex().child(
                        frame::button(kit, "Set parameters", true).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.set_values(set.clone(), true, window, cx)
                            },
                        )),
                    )),
            );
        }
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
                                state.board.reveal(from);
                            }
                            this.select_card(&key, from, cx);
                        },
                    )));
                }
                list = list.child(entry);
            }
            match state.values.as_ref().filter(|v| v.card == Some(i)) {
                Some(values) => {
                    let set = key.clone();
                    list = list.child(values.view.clone()).child(div().flex().child(
                        frame::button(kit, "Set values", true).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.set_values(set.clone(), false, window, cx)
                            },
                        )),
                    ));
                    // Numbers that could become parameters.
                    if state.edit.as_ref().is_some_and(|e| e.expose.is_some()) {
                        for (label, path) in exposable(card) {
                            let (key, at, name) = (key.clone(), path.clone(), label.clone());
                            list = list.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().min_w_0().child(label))
                                    .child(frame::button(kit, "Expose", false).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.expose(&key, &at, &name, cx)
                                        }),
                                    )),
                            );
                        }
                    }
                }
                None => {
                    for field in &card.fields {
                        list = list.child(format!("{}: {}", field.name, field.value));
                    }
                }
            }
            column = column.child(list);
        }
        // An unsaved draft, and what can be done with it.
        if state.draft.is_some() || !state.history.is_empty() {
            let file = state
                .edit
                .as_ref()
                .map(|e| e.file.clone())
                .unwrap_or_default();
            let action =
                |label: &'static str,
                 primary: bool,
                 run: fn(&mut Plugins, &str, &mut Context<Plugins>)| {
                    let key = key.clone();
                    frame::button(kit, label, primary)
                        .on_click(cx.listener(move |this, _, _, cx| run(this, &key, cx)))
                };
            let mut row = div().flex().flex_wrap().gap_2();
            if state.draft.is_some() {
                if state.preview_index().is_some() {
                    let key = key.clone();
                    row = row.child(frame::button(kit, "Preview this draft", false).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.preview_draft(&key, window, cx)
                        }),
                    ));
                }
                row = row
                    .child(action("Save draft", true, Plugins::save_draft))
                    .child(action("Discard draft", false, Plugins::discard_draft));
            }
            if !state.history.is_empty() {
                row = row.child(action("Undo", false, Plugins::undo_draft));
            }
            let note = match &state.draft {
                Some(_) if state.preview_index().is_some() => format!(
                    "Draft {} of {file}. Use the Preview settings above.",
                    state.revision
                ),
                Some(_) => format!("Unsaved changes to {file}. Preview shows the draft."),
                None => format!("Opened {file}."),
            };
            column = column.child(self.note(note, false)).child(row);
        } else if state.preview_index().is_some() {
            let label = match &state.edit {
                Some(edit) => format!("Opened {}.", edit.file),
                None => "Pasted text. Open a saved graph to edit it.".to_owned(),
            };
            column = column.child(self.note(label, false));
        }
        Some(column)
    }
}

/// Every value under `value`, flattened: lists give one box per item.
fn boxes(name: &str, path: &str, value: &Value, out: &mut Vec<(String, String, String)>) {
    match value {
        Value::Array(items) => {
            for (n, item) in items.iter().enumerate() {
                boxes(&format!("{name}.{n}"), &format!("{path}/{n}"), item, out);
            }
        }
        Value::Object(_) => {}
        v => out.push((name.to_string(), path.to_string(), spelled(v))),
    }
}

impl Plugins {
    /// Store a board answer for `call`'s item, carrying the earlier view and
    /// draft, and send the next queued value if any.
    pub(super) fn board_answer(
        &mut self,
        call: &Call,
        value: &Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let key = call.name();
        if !value["nodes"].is_array() {
            if call.board_preview().is_some() {
                return Err("Missing graph: update the plugin and try again.".into());
            }
            self.panels.boards.remove(&key);
            return Ok(());
        }
        let board = Board::from_answer(value)?;
        let width = (self.records.width - 28.) as f32;
        let mut state = BoardState::new(board, width, call, value);
        state.accept(call, value, self.panels.boards.get_mut(&key))?;
        let next = (!state.queue.is_empty()).then(|| state.queue.remove(0));
        let send = next.and_then(|(path, v)| state.set_call(&path, &v));
        self.panels.boards.insert(key.clone(), state);
        self.show_values(&key, cx);
        self.show_knobs(&key, cx);
        if let Some(call) = send {
            self.send(Request::Panel(call), cx);
        }
        Ok(())
    }

    /// A failed edit drops the values still queued after it.
    pub(super) fn board_failed(&mut self, key: &str) {
        if let Some(state) = self.panels.boards.get_mut(key) {
            state.queue.clear();
        }
    }

    pub(super) fn board_saved(&mut self, key: &str, path: &str) {
        if let Some(state) = self.panels.boards.get_mut(key) {
            if state.original.is_some() {
                state.original = state.draft.take();
                state.revision += 1;
            }
            state.draft = None;
            state.history.clear();
        }
        self.message = format!("Saved {path}.");
    }

    fn select_card(&mut self, key: &str, i: usize, cx: &mut Context<Self>) {
        let Some(state) = self.panels.boards.get_mut(key) else {
            return;
        };
        if state.board.selected != Some(i) {
            state.board.selected = Some(i);
            self.show_values(key, cx);
        }
        cx.notify();
    }

    /// Build the selected card's value boxes, when its plugin says how to
    /// set them.
    fn show_values(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(state) = self.panels.boards.get(key) else {
            return;
        };
        let card = state.board.selected.filter(|_| state.edit.is_some());
        let mut found = Vec::new();
        for field in card.iter().flat_map(|&i| &state.board.cards[i].fields) {
            if !field.path.is_empty() {
                boxes(&field.name, &field.path, &field.value, &mut found);
            }
        }
        let values = self.value_form(found, card, cx);
        if let Some(state) = self.panels.boards.get_mut(key) {
            state.values = values;
        }
    }

    /// Build the board's parameter boxes from its answer.
    fn show_knobs(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(state) = self.panels.boards.get(key) else {
            return;
        };
        let found = match state.edit {
            Some(_) => state.parameters.iter().map(knob).collect(),
            None => Vec::new(),
        };
        let knobs = self.value_form(found, None, cx);
        if let Some(state) = self.panels.boards.get_mut(key) {
            state.knobs = knobs;
        }
    }

    /// A form of one text box per `(label, pointer, value)`.
    fn value_form(
        &mut self,
        found: Vec<(String, String, String)>,
        card: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Option<Values> {
        if found.is_empty() {
            return None;
        }
        let width = self.records.width - 28.;
        let (picker, kit) = (self.picker.clone(), self.kit.clone());
        let mut fields = Vec::new();
        let mut value = json!({});
        let mut paths = Vec::new();
        for (n, (label, path, text)) in found.into_iter().enumerate() {
            let name = format!("v{n}");
            fields.push(
                json!({"name": name, "type": "text", "max_len": 4096, "ui": {"label": label}}),
            );
            value[&name] = json!(text);
            paths.push((name, path, text));
        }
        let view = cx.new(|_| picker::form(&picker, kit, PropertyForm::new(fields, value), width));
        let edits = cx.subscribe(&view, |_, source, event: &PropertyEvent, cx| {
            let PropertyEvent::Changed(after) = event;
            source.update(cx, |view, cx| {
                view.form.value = after.clone();
                cx.notify();
            });
        });
        Some(Values {
            card,
            view,
            paths,
            _edits: edits,
        })
    }

    /// Queue every box of the card's values (or the parameters, with
    /// `knobs`) that differs from the answer, and send the first.
    fn set_values(
        &mut self,
        key: String,
        knobs: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Flush the active box before reading the values, as for panel runs.
        self.records.focus.focus(window, cx);
        let handle = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| {
            let _ = handle.update(cx, |this, cx| {
                if !this.pending.is_empty() {
                    return;
                }
                let Some(state) = this.panels.boards.get_mut(&key) else {
                    return;
                };
                let form = if knobs { &state.knobs } else { &state.values };
                let Some(values) = form else {
                    return;
                };
                let now = values.view.read(cx).form.value.clone();
                let changes: Vec<(String, String)> = values
                    .paths
                    .iter()
                    .filter_map(|(name, path, before)| {
                        let text = now[name].as_str().unwrap_or("").to_string();
                        (&text != before).then(|| (path.clone(), text))
                    })
                    .collect();
                this.error.clear();
                let Some(((path, value), rest)) = changes.split_first() else {
                    this.message = "Nothing changed.".into();
                    cx.notify();
                    return;
                };
                this.message.clear();
                state.queue = rest.to_vec();
                if let Some(call) = state.set_call(path, value) {
                    this.send(Request::Panel(call), cx);
                }
                cx.notify();
            });
        });
    }

    /// Turn the number at `path` into a parameter named after its card and
    /// field.
    fn expose(&mut self, key: &str, path: &str, label: &str, cx: &mut Context<Self>) {
        if !self.pending.is_empty() {
            return;
        }
        let Some(state) = self.panels.boards.get(key) else {
            return;
        };
        let Some(i) = state.board.selected else {
            return;
        };
        let card = &state.board.cards[i];
        let taken: Vec<&str> = state
            .parameters
            .iter()
            .filter_map(|p| p["name"].as_str())
            .collect();
        let name = parameter_name(&card.title, label, &taken);
        if let Some(call) = state.expose_call(path, &name) {
            self.message.clear();
            self.error.clear();
            self.send(Request::Panel(call), cx);
        }
        cx.notify();
    }

    fn undo_draft(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.pending.is_empty() {
            return;
        }
        let Some(state) = self.panels.boards.get_mut(key) else {
            return;
        };
        let Some(previous) = state.history.last() else {
            return;
        };
        let mut call = state.outline_call(previous.as_deref());
        call.restore = Some(Restore::Undo);
        self.message.clear();
        self.error.clear();
        self.send(Request::Panel(call), cx);
        cx.notify();
    }

    fn discard_draft(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.pending.is_empty() {
            return;
        }
        let Some(state) = self.panels.boards.get_mut(key) else {
            return;
        };
        if state.draft.is_none() {
            return;
        }
        let mut call = state.outline_call(None);
        call.restore = Some(Restore::Discard);
        self.message.clear();
        self.error.clear();
        self.send(Request::Panel(call), cx);
        cx.notify();
    }

    fn save_draft(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.pending.is_empty() {
            return;
        }
        let Some(state) = self.panels.boards.get(key) else {
            return;
        };
        let (Some(text), Some(edit)) = (&state.draft, &state.edit) else {
            return;
        };
        self.message.clear();
        self.error.clear();
        if edit.file.is_empty() {
            self.error = "This graph has no file to save to.".into();
        } else {
            let request = Request::WriteText {
                board: key.to_string(),
                path: edit.file.clone(),
                text: text.clone(),
                expected: state.original.clone(),
            };
            self.send(request, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{BoardState, Edit, boxes, knob, parameter_name, size, spelled};
    use crate::node_canvas::Board;
    use crate::plugins::panels::Call;
    use serde_json::json;

    #[test]
    fn a_paired_board_can_only_restore_its_own_document() {
        use super::{Request, Restore};
        use serde_json::Value;
        let panel = json!({"plugin":"p","panel":{"name":"world","items":[
            {"kind":"command","command":"preview","preview_of":"graph"},
            {"kind":"command","command":"graph"}
        ]}});
        let a = "assets/Meadow/hills.blockgen";
        let b = "assets/Beach/hills.blockgen";
        let call = |path| Call::new(&panel, 1, json!({"file":path,"text":""}));
        let answer = |path| {
            json!({"nodes":[{"id":"a","type":"number","inputs":[]}],
            "edit":{"command":"set","file":path},"source":{"kind":"file","file":path},
            "source_text":" saved\n"})
        };
        let receive = |old: Option<&mut BoardState>, call: &Call, value: Value| {
            let mut state =
                BoardState::new(Board::from_answer(&value).unwrap(), 280., call, &value);
            state.accept(call, &value, old)?;
            Ok::<_, String>(state)
        };
        assert!(receive(None, &call(b), answer(a)).is_err());
        let mut opened = receive(None, &call(""), answer(a)).unwrap();
        let edit = opened.set_call("/base", "25").unwrap();
        assert_eq!(edit.command().1["args"]["text"], " saved\n");
        let by_text = |file| {
            let mut result = answer(file);
            result["source"] = json!({"kind":"text"});
            result.as_object_mut().unwrap().remove("source_text");
            result
        };
        let mut edited = by_text(a);
        edited["text"] = "new".into();
        let mut dirty = receive(Some(&mut opened), &edit, edited).unwrap();
        let (index, revision) = dirty.preview("p/graph", &panel).unwrap();
        assert_eq!(index, 0);
        assert_eq!(revision.file, a);
        assert!(dirty.matches(&revision));
        assert!(receive(Some(&mut dirty), &call(b), answer(b)).is_err());
        let mut restore = dirty.outline_call(None);
        restore.restore = Some(Restore::Undo);
        assert_eq!(restore.command().1["args"]["text"], " saved\n");
        assert!(receive(Some(&mut dirty), &restore, by_text(b)).is_err());
        assert_eq!(dirty.history, [None]);
        assert_eq!(dirty.current_text(), "new");
        let mut clean = receive(Some(&mut dirty), &restore, by_text(a)).unwrap();
        assert!(clean.history.is_empty() && clean.draft.is_none());
        assert!(!clean.matches(&revision));
        assert_eq!(clean.current_text(), " saved\n");
        let save = Request::WriteText {
            board: "p/graph".into(),
            path: a.into(),
            text: "next".into(),
            expected: clean.original.clone(),
        };
        assert_eq!(save.command().1["expected"], json!({(a):" saved\n"}));

        // After Discard a graph can be opened, but unrelated files never inherit Undo.
        clean.draft = Some("another draft".into());
        restore.restore = Some(Restore::Discard);
        let mut discarded = receive(Some(&mut clean), &restore, by_text(a)).unwrap();
        assert_eq!(discarded.history, [Some("another draft".into())]);
        discarded.queue.push(("/base".into(), "15".into()));
        let mut replacement = answer(a);
        replacement["source_text"] = "other".into();
        let replaced = receive(Some(&mut discarded), &call(a), replacement).unwrap();
        assert!(replaced.history.is_empty() && replaced.queue.is_empty());
        let beach = receive(Some(&mut discarded), &call(b), answer(b)).unwrap();
        assert!(beach.history.is_empty() && beach.queue.is_empty());
        assert_eq!(
            beach.set_call("/base", "3").unwrap().command().1["args"]["file"],
            b
        );
        let paste = Call::new(&panel, 1, json!({"file":b,"text":"unverified"}));
        let pasted = receive(None, &paste, by_text(b)).unwrap();
        assert!(pasted.edit.is_none() && pasted.set_call("/base", "3").is_none());
    }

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
        let panel =
            json!({"plugin": "p", "panel": {"items": [{"kind": "command", "command": "graph"}]}});
        let call = Call::new(&panel, 0, json!({}));
        let edit = Call::edit(&panel, 0, "set", json!({}));
        let state = |extra: bool| {
            let a = answer(extra);
            BoardState::new(Board::from_answer(&a).unwrap(), 300., &call, &a)
        };
        let mut old = state(false);
        // A fitted board starts no larger than zoom 1, inside its frame.
        let (w, h) = size(300.);
        assert!(old.board.view.zoom <= 1.);
        assert_eq!(old.board.visible(w, h), [0, 1]);
        old.board.view.drag(-40., 12.);
        old.board.selected = Some(0);
        let pan = old.board.view.pan;
        let mut new = state(true);
        new.keep(&mut old, false, &answer(true));
        assert_eq!(new.board.view.pan, pan);
        // The card is found by its id, not its place in the answer.
        assert_eq!(new.board.selected, Some(1));
        assert_eq!(new.board.cards[1].id, "/a");

        // Edits keep a draft; each new text goes on Undo's list.
        let mut edited = state(true);
        edited.keep(&mut new, true, &json!({"text": "one"}));
        assert_eq!(edited.draft.as_deref(), Some("one"));
        let mut again = state(true);
        again.keep(&mut edited, true, &json!({"text": "two"}));
        assert_eq!(again.draft.as_deref(), Some("two"));
        assert_eq!(again.history, [None, Some("one".to_string())]);
        // An outline that only redraws (Undo, after setting the draft) keeps it.
        let mut redrawn = state(true);
        redrawn.keep(&mut again, true, &json!({}));
        assert_eq!(redrawn.draft.as_deref(), Some("two"));
        // Running the item itself shows the file as saved; the draft is on Undo.
        let mut fresh = state(true);
        fresh.keep(&mut redrawn, false, &json!({}));
        assert_eq!(fresh.draft, None);
        assert_eq!(fresh.history.last(), Some(&Some("two".to_string())));
        // The set call carries the draft and where it saves.
        fresh.edit = Some(Edit {
            command: "set".into(),
            expose: Some("expose".into()),
            file: "assets/w.blockgen".into(),
        });
        fresh.draft = Some("three".into());
        let (name, args) = fresh.set_call("/a/scale", "40").unwrap().command();
        assert_eq!(name, "plugin_call");
        assert_eq!(args["command"], "p/set");
        assert_eq!(
            args["args"],
            json!({"text": "three", "file": "assets/w.blockgen", "path": "/a/scale", "value": "40"})
        );
        assert_eq!(fresh.outline_call(None).command().1["command"], "p/graph");
        assert!(edit.is_edit());
    }

    #[test]
    fn exposed_numbers_get_readable_unused_names() {
        assert_eq!(parameter_name("hills", "scale", &[]), "hills_scale");
        assert_eq!(
            parameter_name("multiply", "inputs.1", &[]),
            "multiply_inputs_1"
        );
        assert_eq!(
            parameter_name("hills", "scale", &["hills_scale", "hills_scale_2"]),
            "hills_scale_3"
        );
        assert_eq!(parameter_name("", "0", &[]), "p_0");
        assert_eq!(
            knob(
                &json!({"name": "width", "unit": "blocks", "path": "/parameters/width/value", "value": 64})
            ),
            (
                "width (blocks)".into(),
                "/parameters/width/value".into(),
                "64".into()
            )
        );
    }

    #[test]
    fn values_read_back_as_typed_and_lists_open_into_boxes() {
        assert_eq!(spelled(&json!("sand")), "sand");
        assert_eq!(spelled(&json!("64")), "\"64\"");
        assert_eq!(spelled(&json!("true")), "\"true\"");
        assert_eq!(spelled(&json!(1.5)), "1.5");
        let mut out = Vec::new();
        boxes("points", "/c/points", &json!([[0, 1], [10, -10]]), &mut out);
        assert_eq!(
            out[3],
            ("points.1.1".into(), "/c/points/1/1".into(), "-10".into())
        );
        assert_eq!(out.len(), 4);
    }
}
