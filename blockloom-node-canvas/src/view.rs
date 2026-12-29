//! Where everything is on the board, what a viewport can see and what lies
//! under a point.
use crate::layout::{self, HEADER, Placement, Rect, SOCKET_RADIUS, WIDTH};
use crate::model::{Endpoint, GraphView, Side, Socket};
use std::collections::HashMap;

pub const MIN_ZOOM: f32 = 0.25;
pub const MAX_ZOOM: f32 = 4.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// The board point at the viewport's top left corner.
    pub pan: (f32, f32),
    pub zoom: f32,
    /// The viewport's size in screen pixels.
    pub size: (f32, f32),
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            pan: (0., 0.),
            zoom: 1.,
            size: (800., 600.),
        }
    }
}

impl Viewport {
    pub fn to_screen(&self, (x, y): (f32, f32)) -> (f32, f32) {
        ((x - self.pan.0) * self.zoom, (y - self.pan.1) * self.zoom)
    }

    pub fn to_board(&self, (x, y): (f32, f32)) -> (f32, f32) {
        (x / self.zoom + self.pan.0, y / self.zoom + self.pan.1)
    }

    /// The board area the viewport shows.
    pub fn area(&self) -> Rect {
        Rect {
            x: self.pan.0,
            y: self.pan.1,
            w: self.size.0 / self.zoom,
            h: self.size.1 / self.zoom,
        }
    }

    /// Move the board with a drag of `dx, dy` screen pixels.
    pub fn drag(&mut self, dx: f32, dy: f32) {
        self.pan.0 -= dx / self.zoom;
        self.pan.1 -= dy / self.zoom;
    }

    /// Zoom by `factor`, keeping the board point under screen point `at` still.
    pub fn zoom_at(&mut self, at: (f32, f32), factor: f32) {
        let anchor = self.to_board(at);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.pan = (anchor.0 - at.0 / self.zoom, anchor.1 - at.1 / self.zoom);
    }

    /// Show all of `bounds`, no closer than zoom 1.
    pub fn fit(&mut self, bounds: Rect) {
        let pad = layout::MARGIN;
        let zoom = (self.size.0 / (bounds.w + pad * 2.))
            .min(self.size.1 / (bounds.h + pad * 2.))
            .clamp(MIN_ZOOM, 1.);
        self.zoom = zoom;
        self.pan = (bounds.x - pad, bounds.y - pad);
    }

    /// Pan the least needed to bring `rect` fully into view.
    pub fn reveal(&mut self, rect: Rect) {
        let area = self.area();
        let pad = layout::MARGIN / self.zoom.max(1.);
        if rect.x < area.x {
            self.pan.0 = rect.x - pad;
        } else if rect.right() > area.right() {
            self.pan.0 = (rect.right() + pad - area.w).min(rect.x - pad);
        }
        if rect.y < area.y {
            self.pan.1 = rect.y - pad;
        } else if rect.bottom() > area.bottom() {
            self.pan.1 = (rect.bottom() + pad - area.h).min(rect.y - pad);
        }
    }
}

/// What lies under a point.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Socket(Socket),
    Header(usize),
    Param(usize, usize),
    Body(usize),
}

impl Hit {
    pub fn card(&self) -> Option<usize> {
        match self {
            Hit::Socket(_) => None,
            Hit::Header(i) | Hit::Param(i, _) | Hit::Body(i) => Some(*i),
        }
    }
}

/// A wire's curve: from an output to an input, bulging sideways.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wire {
    pub link: usize,
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub feedback: bool,
}

impl Wire {
    /// Cubic Bezier control points, start to end.
    pub fn points(&self) -> [(f32, f32); 4] {
        let reach = ((self.to.0 - self.from.0).abs() / 2.).max(40.);
        [
            self.from,
            (self.from.0 + reach, self.from.1),
            (self.to.0 - reach, self.to.1),
            self.to,
        ]
    }

    fn return_bounds(&self) -> Option<Rect> {
        let (x, y) = self.from;
        let (u, v) = self.to;
        (self.feedback && x >= u).then(|| Rect {
            x: u - 36.,
            y: y.min(v) - 80.,
            w: x - u + 72.,
            h: (v - y).abs() + 80.,
        })
    }

    /// Return above both sockets so a same-row feedback loop never doubles back on itself.
    pub fn segments(&self) -> impl Iterator<Item = [(f32, f32); 4]> {
        if let Some(r) = self.return_bounds() {
            let right = (self.from.0, r.y);
            let left = (self.to.0, r.y);
            [
                Some([self.from, (r.right(), self.from.1), (r.right(), r.y), right]),
                Some([right, right, left, left]),
                Some([left, (r.x, r.y), (r.x, self.to.1), self.to]),
            ]
        } else {
            [Some(self.points()), None, None]
        }
        .into_iter()
        .flatten()
    }

    /// A box around the control points of the whole route.
    pub fn bounds(&self) -> Rect {
        if let Some(route) = self.return_bounds() {
            return route;
        }
        let p = self.points();
        let (mut x0, mut y0, mut x1, mut y1) = (p[0].0, p[0].1, p[0].0, p[0].1);
        for &(x, y) in &p[1..] {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }
}

/// The board laid out: every card's rectangle and every wire, by index into
/// the view. Rebuilt when the view or a position changes.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub rects: Vec<Rect>,
    pub wires: Vec<Wire>,
    index: HashMap<String, usize>,
    /// Drawn last and hit first.
    pub top: Option<usize>,
}

impl Scene {
    pub fn build(view: &GraphView, placement: &Placement) -> Scene {
        let mut index = HashMap::with_capacity(view.cards.len());
        let rects: Vec<Rect> = view
            .cards
            .iter()
            .enumerate()
            .map(|(i, c)| {
                index.insert(c.id.clone(), i);
                let (x, y) = placement.get(&c.id).unwrap_or((0., 0.));
                Rect {
                    x,
                    y,
                    w: WIDTH,
                    h: layout::card_height(c),
                }
            })
            .collect();
        let mut scene = Scene {
            rects,
            wires: Vec::with_capacity(view.links.len()),
            index,
            top: None,
        };
        for (i, link) in view.links.iter().enumerate() {
            let from = scene.socket_at(
                view,
                &Socket {
                    side: Side::Output,
                    at: link.from.clone(),
                },
            );
            let to = scene.socket_at(
                view,
                &Socket {
                    side: Side::Input,
                    at: link.to.clone(),
                },
            );
            if let (Some(from), Some(to)) = (from, to) {
                scene.wires.push(Wire {
                    link: i,
                    from,
                    to,
                    feedback: link.feedback,
                });
            }
        }
        scene
    }

    pub fn card(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    /// A socket's centre on the board.
    pub fn socket_at(&self, view: &GraphView, socket: &Socket) -> Option<(f32, f32)> {
        let i = self.card(&socket.at.node)?;
        let (slot, _) = view.cards[i].port(socket.side, &socket.at.port)?;
        let (dx, dy) = layout::socket_offset(socket.side, slot);
        Some((self.rects[i].x + dx, self.rects[i].y + dy))
    }

    /// Move one card without rebuilding: its rectangle and its wires.
    pub fn move_card(&mut self, view: &GraphView, i: usize, at: (f32, f32)) {
        self.rects[i].x = at.0;
        self.rects[i].y = at.1;
        let id = &view.cards[i].id;
        for w in &mut self.wires {
            let link = &view.links[w.link];
            if &link.from.node == id {
                let (slot, _) = view.cards[i].port(Side::Output, &link.from.port).unwrap();
                let (dx, dy) = layout::socket_offset(Side::Output, slot);
                w.from = (at.0 + dx, at.1 + dy);
            }
            if &link.to.node == id {
                let (slot, _) = view.cards[i].port(Side::Input, &link.to.port).unwrap();
                let (dx, dy) = layout::socket_offset(Side::Input, slot);
                w.to = (at.0 + dx, at.1 + dy);
            }
        }
    }

    /// The box around every card and its feedback routes.
    pub fn bounds(&self) -> Rect {
        let returns = self.wires.iter().filter(|w| w.feedback).map(Wire::bounds);
        let mut it = self.rects.iter().copied().chain(returns);
        let Some(first) = it.next() else {
            return Rect {
                x: 0.,
                y: 0.,
                w: 0.,
                h: 0.,
            };
        };
        let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.right(), first.bottom());
        for r in it {
            x0 = x0.min(r.x);
            y0 = y0.min(r.y);
            x1 = x1.max(r.right());
            y1 = y1.max(r.bottom());
        }
        Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }

    /// Cards that meet the viewport, in draw order (the top card last).
    pub fn visible(&self, viewport: &Viewport) -> Vec<usize> {
        let area = viewport.area();
        let mut out: Vec<usize> = (0..self.rects.len())
            .filter(|&i| Some(i) != self.top && self.rects[i].meets(&area))
            .collect();
        if let Some(top) = self.top
            && self.rects.get(top).is_some_and(|r| r.meets(&area))
        {
            out.push(top);
        }
        out
    }

    /// Wires whose curve may cross the viewport.
    pub fn visible_wires(&self, viewport: &Viewport) -> Vec<usize> {
        let area = viewport.area();
        (0..self.wires.len())
            .filter(|&i| self.wires[i].bounds().meets(&area))
            .collect()
    }

    /// How far from a socket's centre, in board units, a point still hits
    /// it at this zoom: a few screen pixels, and never less on the board.
    pub fn socket_reach(viewport: &Viewport) -> f32 {
        SOCKET_RADIUS / viewport.zoom.min(1.)
    }

    /// What lies under screen point `at`: a socket first, then the top card.
    pub fn hit(&self, view: &GraphView, viewport: &Viewport, at: (f32, f32)) -> Option<Hit> {
        let p = viewport.to_board(at);
        let reach = Self::socket_reach(viewport);
        let near = Rect {
            x: p.0 - reach,
            y: p.1 - reach,
            w: reach * 2.,
            h: reach * 2.,
        };
        let order = self.hit_order(viewport);
        // The nearest socket in reach wins, so sockets stay apart when zoomed out.
        let mut best: Option<(f32, Socket)> = None;
        for &i in &order {
            let r = self.rects[i];
            let grown = Rect {
                x: r.x - reach,
                y: r.y,
                w: r.w + reach * 2.,
                h: r.h,
            };
            if !grown.meets(&near) {
                continue;
            }
            let card = &view.cards[i];
            for side in [Side::Input, Side::Output] {
                for (slot, port) in card.ports(side).iter().enumerate() {
                    let (dx, dy) = layout::socket_offset(side, slot);
                    let d = (p.0 - r.x - dx).hypot(p.1 - r.y - dy);
                    if d <= reach && best.as_ref().is_none_or(|(b, _)| d < *b) {
                        best = Some((
                            d,
                            Socket {
                                side,
                                at: Endpoint::new(card.id.clone(), port.name.clone()),
                            },
                        ));
                    }
                }
            }
        }
        if let Some((_, socket)) = best {
            return Some(Hit::Socket(socket));
        }
        for &i in &order {
            let r = self.rects[i];
            if r.contains(p) {
                let card = &view.cards[i];
                let local = p.1 - r.y;
                if local < HEADER {
                    return Some(Hit::Header(i));
                }
                for k in 0..card.schema.params.len() {
                    if layout::param_row(card, k).contains((p.0 - r.x, local)) {
                        return Some(Hit::Param(i, k));
                    }
                }
                return Some(Hit::Body(i));
            }
        }
        None
    }

    /// Visible cards, the top one first.
    fn hit_order(&self, viewport: &Viewport) -> Vec<usize> {
        let mut v = self.visible(viewport);
        v.reverse();
        v
    }
}
