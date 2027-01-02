//! Draws a `blockloom-node-canvas` board and feeds it pointer, wheel and key
//! input. The canvas decides what each input does; this only paints its
//! frame list, so any graph with a `CanvasDocument` gets the same board.
use blockloom_node_canvas::paint::{CardDraw, Dot, SocketDraw, Stroke, Tone};
use blockloom_node_canvas::{
    Canvas, CanvasDocument, Frame, History, Key, Mods, NodeId, Outcome, access,
};
use blockloom_plugin_api::generation::PortType;
use blockstitch_gpui::controls::Kit;
use gpui::{prelude::*, *};
use std::rc::Rc;

/// Port colours, one per type, so a link's two ends read as the same kind.
fn port_color(ty: PortType) -> Hsla {
    let hue = match ty {
        PortType::Number => 0.58,
        PortType::Bool => 0.33,
        PortType::Text => 0.12,
        PortType::Field => 0.75,
        PortType::Mask => 0.92,
        PortType::Points => 0.48,
        PortType::Json => 0.0,
    };
    if ty == PortType::Json {
        hsla(0., 0., 0.75, 1.)
    } else {
        hsla(hue, 0.65, 0.62, 1.)
    }
}

/// What the host should do after an input the canvas can't finish alone.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GraphEvent {
    /// The graph changed; save or mark dirty.
    Changed,
    /// Another card, or none, is selected.
    Selected(Option<NodeId>),
    /// Open the selected card's values.
    EditParams(NodeId),
    /// Offer the node catalogue, placing the pick at this board point.
    AddAt((f32, f32)),
}

/// The canvas key for a GPUI keystroke, if it is one the canvas reads.
pub(crate) fn key_of(stroke: &Keystroke) -> Option<(Key, Mods)> {
    let m = &stroke.modifiers;
    let mods = Mods {
        command: m.control || m.platform,
        shift: m.shift,
    };
    let key = match stroke.key.as_str() {
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "enter" => Key::Enter,
        "space" => Key::Space,
        "escape" => Key::Escape,
        "delete" | "backspace" => Key::Delete,
        k if k.chars().count() == 1 => Key::Char(k.chars().next()?),
        _ => return None,
    };
    Some((key, mods))
}

pub(crate) struct GraphCanvas<D> {
    pub(crate) doc: D,
    pub(crate) canvas: Canvas,
    kit: Rc<Kit>,
    focus: FocusHandle,
    origin: Point<Pixels>,
    fitted: bool,
    selected: Option<NodeId>,
}

impl<D: 'static> EventEmitter<GraphEvent> for GraphCanvas<D> {}

impl<D: 'static> Focusable for GraphCanvas<D> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<D: CanvasDocument + History + 'static> GraphCanvas<D> {
    pub(crate) fn new(doc: D, kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        let canvas = Canvas::new(&doc, (1., 1.));
        Self {
            doc,
            canvas,
            kit,
            focus: cx.focus_handle(),
            origin: Point::default(),
            fitted: false,
            selected: None,
        }
    }

    fn local(&self, at: Point<Pixels>) -> (f32, f32) {
        let p = at - self.origin;
        (f32::from(p.x), f32::from(p.y))
    }

    /// Run an edit from outside the board, such as a value form or the
    /// node list, and report it like one made on the board.
    pub(crate) fn edit(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Canvas, &mut D) -> Result<(), String>,
    ) {
        let revision = self.canvas.view.revision;
        let _ = f(&mut self.canvas, &mut self.doc);
        self.after(revision, cx);
    }

    /// Report what the last input changed.
    fn after(&mut self, revision: u64, cx: &mut Context<Self>) {
        if self.canvas.view.revision != revision {
            cx.emit(GraphEvent::Changed);
        }
        if self.canvas.selected != self.selected {
            self.selected = self.canvas.selected.clone();
            cx.emit(GraphEvent::Selected(self.selected.clone()));
        }
        cx.notify();
    }

    fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let revision = self.canvas.view.revision;
        let at = self.local(e.position);
        self.canvas.pointer_down(&mut self.doc, at);
        self.after(revision, cx);
    }

    fn moved(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if e.pressed_button == Some(MouseButton::Left) {
            self.canvas.pointer_move(&self.doc, self.local(e.position));
            cx.notify();
        }
    }

    fn up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let revision = self.canvas.view.revision;
        let at = self.local(e.position);
        self.canvas.pointer_up(&mut self.doc, at);
        self.after(revision, cx);
    }

    fn wheel(&mut self, e: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let d = e.delta.pixel_delta(window.line_height());
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let zoom = e.modifiers.control || e.modifiers.platform;
        self.canvas.scroll(
            self.local(e.position),
            if zoom { (0., -dy) } else { (dx, dy) },
            zoom,
        );
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some((key, mods)) = key_of(&e.keystroke) else {
            return;
        };
        let revision = self.canvas.view.revision;
        match self.canvas.key(&mut self.doc, key, mods) {
            Outcome::Ignored => return,
            Outcome::Handled => {}
            Outcome::Undo => {
                self.canvas.undo(&mut self.doc);
            }
            Outcome::Redo => {
                self.canvas.redo(&mut self.doc);
            }
            Outcome::EditParams(id) => cx.emit(GraphEvent::EditParams(id)),
            Outcome::AddAt(at) => cx.emit(GraphEvent::AddAt(at)),
        }
        cx.stop_propagation();
        self.after(revision, cx);
    }

    /// What a screen reader hears for the board: where the cursor is, then
    /// the result of the last action.
    fn status(&self) -> String {
        let mut text = self.canvas.cursor_label();
        if let Some(message) = &self.canvas.message {
            if !text.is_empty() {
                text.push_str(". ");
            }
            text.push_str(message);
        }
        text
    }
}

struct Colors {
    canvas: Hsla,
    card: Hsla,
    header: Hsla,
    selected: Hsla,
    border: Hsla,
    accent: Hsla,
    danger: Hsla,
    text: Hsla,
    dim: Hsla,
}

impl Colors {
    fn new(kit: &Kit) -> Self {
        Self {
            canvas: kit.c("canvas"),
            card: kit.c("panel"),
            header: kit.c("panelRaised"),
            selected: kit.c("selection"),
            border: kit.c("border"),
            accent: kit.c("accent"),
            danger: kit.c("danger"),
            text: kit.c("text"),
            dim: kit.c("textDim"),
        }
    }

    fn tone(&self, tone: Tone, normal: Hsla) -> Hsla {
        match tone {
            Tone::Normal => normal,
            Tone::Active | Tone::Accept => self.accent,
            Tone::Refuse => self.danger,
        }
    }
}

fn paint_stroke(stroke: &Stroke, origin: Point<Pixels>, color: Hsla, window: &mut Window) {
    let p = stroke.points.map(|(x, y)| origin + point(px(x), px(y)));
    let mut path = PathBuilder::stroke(px(stroke.width));
    path.move_to(p[0]);
    path.cubic_bezier_to(p[3], p[1], p[2]);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

pub(crate) fn paint_text(
    text: &str,
    at: Point<Pixels>,
    size: f32,
    color: Hsla,
    right: Option<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if text.is_empty() {
        return;
    }
    let font = window.text_style().font();
    let run = TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(
        SharedString::from(text.to_string()),
        px(size),
        &[run],
        None,
    );
    let x = right.map_or(at.x, |r| r - line.width);
    let _ = line.paint(
        point(x, at.y),
        px(size * 1.3),
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

fn paint_socket(s: &SocketDraw, origin: Point<Pixels>, c: &Colors, window: &mut Window) {
    let r = s.radius;
    let fill = port_color(s.ty);
    let ring = match (s.tone, s.dot) {
        (Tone::Normal, Dot::Needed) => c.danger,
        (Tone::Normal, Dot::Pending) => c.accent,
        (tone, _) => c.tone(tone, fill),
    };
    let solid = matches!(s.dot, Dot::Linked | Dot::Pending);
    let grow = if s.focused || s.dot == Dot::Pending {
        1.5
    } else {
        0.
    };
    let center = origin + point(px(s.at.0), px(s.at.1));
    let side = px(2. * (r + grow));
    window.paint_quad(quad(
        Bounds::new(center - point(px(r + grow), px(r + grow)), size(side, side)),
        px(r + grow),
        if solid { fill } else { c.card },
        px(if s.focused { 2.5 } else { 1.5 }),
        if s.focused { c.text } else { ring },
        BorderStyle::Solid,
    ));
}

fn paint_card(
    card: &CardDraw,
    text: bool,
    origin: Point<Pixels>,
    zoom: f32,
    c: &Colors,
    window: &mut Window,
    cx: &mut App,
) {
    let (x, y, w, h) = card.rect;
    let at = origin + point(px(x), px(y));
    let radius = px(6. * zoom.min(1.));
    let edge = if card.focused || card.selected {
        c.accent
    } else if card.problem {
        c.danger
    } else {
        c.border
    };
    window.paint_quad(quad(
        Bounds::new(at, size(px(w), px(h))),
        radius,
        c.card,
        px(if card.focused { 2. } else { 1. }),
        edge,
        BorderStyle::Solid,
    ));
    window.paint_quad(quad(
        Bounds::new(
            at + point(px(1.), px(1.)),
            size(px(w - 2.), px(card.header - 1.)),
        ),
        Corners {
            top_left: radius,
            top_right: radius,
            bottom_left: px(0.),
            bottom_right: px(0.),
        },
        if card.selected { c.selected } else { c.header },
        px(0.),
        transparent_black(),
        BorderStyle::Solid,
    ));
    if text {
        let size = 12. * zoom;
        let pad = 8. * zoom;
        let mid = |top: f32, height: f32| at.y + px(top + (height - size * 1.3) / 2.);
        paint_text(
            &card.title,
            point(at.x + px(pad), mid(0., card.header)),
            size,
            c.text,
            None,
            window,
            cx,
        );
        for row in &card.rows {
            let y = mid(row.top, card.row_height);
            if let Some(left) = &row.left {
                paint_text(
                    left,
                    point(at.x + px(pad), y),
                    size,
                    c.dim,
                    None,
                    window,
                    cx,
                );
            }
            if let Some(right) = &row.right {
                let edge = at.x + px(w - pad);
                paint_text(right, point(edge, y), size, c.dim, Some(edge), window, cx);
            }
        }
    }
    for s in &card.sockets {
        paint_socket(s, origin, c, window);
    }
}

fn paint_frame(
    frame: &Frame,
    origin: Point<Pixels>,
    c: &Colors,
    window: &mut Window,
    cx: &mut App,
) {
    for wire in &frame.wires {
        paint_stroke(wire, origin, c.tone(wire.tone, c.dim), window);
    }
    for card in &frame.cards {
        paint_card(card, frame.text, origin, frame.zoom, c, window, cx);
    }
    if let Some(link) = &frame.link {
        paint_stroke(link, origin, c.tone(link.tone, c.accent), window);
    }
}

impl<D: CanvasDocument + History + 'static> Render for GraphCanvas<D> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let colors = Colors::new(&self.kit);
        let canvas_bg = colors.canvas;
        let status = self.status();
        div()
            .id("graph-canvas")
            .key_context("GraphCanvas")
            .track_focus(&self.focus)
            .tab_index(0)
            .role(Role::Group)
            .aria_label(access::board(&self.canvas.view))
            .aria_description(status.clone())
            .relative()
            .size_full()
            .min_h(px(160.))
            .overflow_hidden()
            .rounded(px(6.))
            .bg(canvas_bg)
            .border_1()
            .border_color(self.kit.c("borderSoft"))
            .focus_visible(|s| s.border_color(self.kit.c("accent")))
            .child(
                canvas(
                    {
                        let this = this.clone();
                        move |bounds, _, cx| {
                            this.update(cx, |me, _| {
                                me.origin = bounds.origin;
                                let size =
                                    (f32::from(bounds.size.width), f32::from(bounds.size.height));
                                if me.canvas.viewport.size != size {
                                    me.canvas.resize(size);
                                    if !me.fitted && size.0 > 1. && size.1 > 1. {
                                        me.canvas.fit();
                                        me.fitted = true;
                                    }
                                }
                            });
                        }
                    },
                    move |bounds, _, window, cx| {
                        let frame = Frame::build(&this.read(cx).canvas);
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            paint_frame(&frame, bounds.origin, &colors, window, cx);
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .when(!status.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .bottom(px(6.))
                        .max_w(relative(0.9))
                        .truncate()
                        .text_size(px(11.))
                        .text_color(self.kit.c("textDim"))
                        .child(status),
                )
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::up))
            .on_scroll(cx.listener(Self::wheel))
            .on_key_down(cx.listener(Self::key))
    }
}

#[cfg(test)]
mod tests {
    use super::{Key, Keystroke, Mods, PortType, key_of, port_color};

    fn stroke(text: &'static str) -> Keystroke {
        Keystroke::parse(text).unwrap()
    }

    #[test]
    fn keys_reach_the_canvas_with_their_modifiers() {
        assert_eq!(key_of(&stroke("left")), Some((Key::Left, Mods::default())));
        assert_eq!(key_of(&stroke("enter")).map(|k| k.0), Some(Key::Enter));
        assert_eq!(key_of(&stroke("backspace")).map(|k| k.0), Some(Key::Delete));
        assert_eq!(
            key_of(&stroke("ctrl-z")),
            Some((
                Key::Char('z'),
                Mods {
                    command: true,
                    shift: false
                }
            ))
        );
        assert_eq!(
            key_of(&stroke("cmd-shift-z")),
            Some((
                Key::Char('z'),
                Mods {
                    command: true,
                    shift: true
                }
            ))
        );
        assert_eq!(key_of(&stroke("f5")), None);
    }

    #[test]
    fn every_port_type_has_its_own_colour() {
        let all = [
            PortType::Number,
            PortType::Bool,
            PortType::Text,
            PortType::Field,
            PortType::Mask,
            PortType::Points,
            PortType::Json,
        ];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(port_color(*a), port_color(*b), "{a:?} and {b:?}");
            }
        }
    }
}
