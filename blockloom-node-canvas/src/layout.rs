//! Card geometry and placement. Positions are kept per card id, so a new,
//! moved or removed card never shifts the others; arranging the whole board
//! happens only when asked.
use crate::model::{GraphView, NodeCard, Side};
use std::collections::{BTreeMap, HashMap};

/// Card width, header and row heights and gaps, in board units (pixels at
/// zoom 1).
pub const WIDTH: f32 = 200.;
pub const HEADER: f32 = 26.;
pub const ROW: f32 = 20.;
pub const PAD: f32 = 6.;
pub const COLUMN_GAP: f32 = 64.;
pub const ROW_GAP: f32 = 20.;
pub const MARGIN: f32 = 24.;
/// How far from a socket's centre a pointer still lands on it.
pub const SOCKET_RADIUS: f32 = 8.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// Half-open: the right and bottom edges belong to the next rectangle.
    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub fn meets(&self, other: &Rect) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

/// Rows of port pairs, then one row per parameter.
pub fn port_rows(card: &NodeCard) -> usize {
    card.schema.inputs.len().max(card.schema.outputs.len())
}

pub fn card_height(card: &NodeCard) -> f32 {
    HEADER + ROW * (port_rows(card) + card.schema.params.len()) as f32 + PAD
}

/// A socket's centre relative to its card's top left.
pub fn socket_offset(side: Side, slot: usize) -> (f32, f32) {
    let x = match side {
        Side::Input => 0.,
        Side::Output => WIDTH,
    };
    (x, HEADER + ROW * (slot as f32 + 0.5))
}

/// A parameter row relative to its card's top left.
pub fn param_row(card: &NodeCard, index: usize) -> Rect {
    Rect {
        x: 0.,
        y: HEADER + ROW * (port_rows(card) + index) as f32,
        w: WIDTH,
        h: ROW,
    }
}

/// Where each card sits, keyed by id.
#[derive(Clone, Debug, Default)]
pub struct Placement {
    at: HashMap<String, (f32, f32)>,
    /// Places the canvas found itself, to fall back to when the document
    /// stops keeping a card's place (an undone first move).
    auto: HashMap<String, (f32, f32)>,
    /// Cards whose place the document kept at the last sync.
    given: std::collections::HashSet<String>,
}

impl Placement {
    pub fn get(&self, id: &str) -> Option<(f32, f32)> {
        self.at.get(id).copied()
    }

    pub fn set(&mut self, id: &str, at: (f32, f32)) {
        self.at.insert(id.to_string(), at);
    }

    pub fn len(&self) -> usize {
        self.at.len()
    }

    pub fn is_empty(&self) -> bool {
        self.at.is_empty()
    }

    /// Follow a new view: forget cards it no longer has, take the document's
    /// positions where it keeps them, keep ours otherwise, and find room for
    /// cards nobody has placed yet. A view where no card has a place is
    /// arranged whole.
    pub fn sync(&mut self, view: &GraphView) {
        let ids: std::collections::HashSet<&str> =
            view.cards.iter().map(|c| c.id.as_str()).collect();
        self.at.retain(|id, _| ids.contains(id.as_str()));
        self.auto.retain(|id, _| ids.contains(id.as_str()));
        for card in &view.cards {
            match card.at {
                Some(at) => {
                    self.at.insert(card.id.clone(), at);
                    self.given.insert(card.id.clone());
                }
                None if self.given.remove(&card.id) => match self.auto.get(&card.id) {
                    Some(&at) => {
                        self.at.insert(card.id.clone(), at);
                    }
                    None => {
                        self.at.remove(&card.id);
                    }
                },
                None => {}
            }
        }
        self.given.retain(|id| ids.contains(id.as_str()));
        if self.at.is_empty() && !view.cards.is_empty() {
            self.arrange(view);
            return;
        }
        let missing: Vec<usize> = (0..view.cards.len())
            .filter(|&i| !self.at.contains_key(&view.cards[i].id))
            .collect();
        if missing.is_empty() {
            return;
        }
        let index: HashMap<&str, usize> = view
            .cards
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.as_str(), i))
            .collect();
        for i in missing {
            let card = &view.cards[i];
            // Right of the rightmost card feeding it, else left of what it feeds.
            let mut x = None::<f32>;
            for link in view.links.iter().filter(|l| l.to.node == card.id) {
                if let Some(at) = self.get(&link.from.node) {
                    let right = at.0 + WIDTH + COLUMN_GAP;
                    x = Some(x.map_or(right, |x: f32| x.max(right)));
                }
            }
            if x.is_none() {
                for link in view.links.iter().filter(|l| l.from.node == card.id) {
                    if let Some(at) = self.get(&link.to.node) {
                        let left = at.0 - WIDTH - COLUMN_GAP;
                        x = Some(x.map_or(left, |x: f32| x.min(left)));
                    }
                }
            }
            let x = x.unwrap_or(MARGIN);
            let h = card_height(card);
            let y = self.free_y(view, &index, x, h);
            self.at.insert(card.id.clone(), (x, y));
            self.auto.insert(card.id.clone(), (x, y));
        }
    }

    /// The top of the first gap in the band `x..x+WIDTH` tall enough for `h`.
    fn free_y(&self, view: &GraphView, index: &HashMap<&str, usize>, x: f32, h: f32) -> f32 {
        let mut taken: Vec<(f32, f32)> = self
            .at
            .iter()
            .filter(|(_, at)| at.0 < x + WIDTH && x < at.0 + WIDTH)
            .filter_map(|(id, at)| {
                let card = &view.cards[*index.get(id.as_str())?];
                Some((at.1, at.1 + card_height(card)))
            })
            .collect();
        taken.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut y = MARGIN;
        for (top, bottom) in taken {
            if top >= y + h + ROW_GAP {
                break;
            }
            y = y.max(bottom + ROW_GAP);
        }
        y
    }

    /// Lay out every card in columns: each card one column right of the
    /// cards feeding it, ordered in its column by where its sources sit.
    pub fn arrange(&mut self, view: &GraphView) {
        let n = view.cards.len();
        let index: HashMap<&str, usize> = view
            .cards
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.as_str(), i))
            .collect();
        let mut sources: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut consumers: Vec<Vec<usize>> = vec![Vec::new(); n];
        for link in &view.links {
            if let (Some(&a), Some(&b)) = (
                index.get(link.from.node.as_str()),
                index.get(link.to.node.as_str()),
            ) {
                sources[b].push(a);
                consumers[a].push(b);
            }
        }
        // Longest path from a source card; cards in a loop join once the
        // rest is done.
        let mut waiting: Vec<usize> = sources.iter().map(Vec::len).collect();
        let mut order: Vec<usize> = (0..n).filter(|&i| waiting[i] == 0).collect();
        let mut column = vec![0usize; n];
        let mut next = 0;
        let mut queued = vec![false; n];
        for &i in &order {
            queued[i] = true;
        }
        let mut stuck_from = 0;
        loop {
            while next < order.len() {
                let i = order[next];
                next += 1;
                for &c in &consumers[i] {
                    column[c] = column[c].max(column[i] + 1);
                    waiting[c] = waiting[c].saturating_sub(1);
                    if waiting[c] == 0 && !queued[c] {
                        queued[c] = true;
                        order.push(c);
                    }
                }
            }
            while stuck_from < n && queued[stuck_from] {
                stuck_from += 1;
            }
            if stuck_from == n {
                break;
            }
            waiting[stuck_from] = 0;
            queued[stuck_from] = true;
            order.push(stuck_from);
        }
        let columns = column.iter().copied().max().map_or(0, |m| m + 1);
        let mut by_column: Vec<Vec<usize>> = vec![Vec::new(); columns];
        for &i in &order {
            by_column[column[i]].push(i);
        }
        let mut rank = vec![0f32; n];
        let mut placed: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (c, cards) in by_column.iter_mut().enumerate() {
            // One barycentre sweep keeps wires from crossing more than they must.
            let key = |i: usize, rank: &[f32]| {
                let s = &sources[i];
                if s.is_empty() {
                    f32::MAX
                } else {
                    s.iter().map(|&j| rank[j]).sum::<f32>() / s.len() as f32
                }
            };
            if c > 0 {
                cards.sort_by(|&a, &b| key(a, &rank).total_cmp(&key(b, &rank)).then(a.cmp(&b)));
            }
            for (r, &i) in cards.iter().enumerate() {
                rank[i] = r as f32;
            }
            placed.insert(c, cards.clone());
        }
        self.at.clear();
        for (c, cards) in placed {
            let x = MARGIN + c as f32 * (WIDTH + COLUMN_GAP);
            let mut y = MARGIN;
            for i in cards {
                self.at.insert(view.cards[i].id.clone(), (x, y));
                self.auto.insert(view.cards[i].id.clone(), (x, y));
                y += card_height(&view.cards[i]) + ROW_GAP;
            }
        }
    }
}
