//! A node board for graphs a plugin describes as cards: placement, a
//! viewport that pans and zooms, culling and hit testing. It knows nothing
//! of any plugin's format and keeps no undo; a plugin answers the cards, and
//! the editor draws what the viewport can see.
use serde_json::Value;

/// Card width, header and row height, and the gaps between them, in board
/// units (pixels at zoom 1).
pub(crate) const WIDTH: f32 = 176.;
pub(crate) const HEADER: f32 = 24.;
pub(crate) const ROW: f32 = 18.;
pub(crate) const GAP: f32 = 48.;
pub(crate) const MARGIN: f32 = 16.;
pub(crate) const MIN_ZOOM: f32 = 0.25;
pub(crate) const MAX_ZOOM: f32 = 4.;
/// The most cards one answer may carry.
pub(crate) const MAX_CARDS: usize = 8192;

/// One input row: the port and the card wired into it, or the name of what
/// it misses.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Input {
    pub port: String,
    pub from: Option<usize>,
    pub missing: Option<String>,
}

/// One value row: its name, how it reads, and the pointer that sets it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Field {
    pub name: String,
    pub value: Value,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Card {
    pub id: String,
    pub title: String,
    pub family: String,
    pub inputs: Vec<Input>,
    pub fields: Vec<Field>,
    pub x: f32,
    pub y: f32,
}

impl Card {
    pub(crate) fn height(&self) -> f32 {
        HEADER + ROW * (self.inputs.len() + self.fields.len()) as f32 + 4.
    }

    /// Where the wire into input `slot` ends, in board units.
    pub(crate) fn socket(&self, slot: usize) -> (f32, f32) {
        (self.x, self.y + HEADER + ROW * (slot as f32 + 0.5))
    }

    /// Where wires out of this card start.
    pub(crate) fn output(&self) -> (f32, f32) {
        (self.x + WIDTH, self.y + HEADER / 2.)
    }
}

/// How a field's value reads on a card.
pub(crate) fn shown(value: &Value) -> String {
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    };
    if text.chars().count() > 22 {
        format!("{}...", text.chars().take(21).collect::<String>())
    } else {
        text
    }
}

/// A card's title: its label (such as an export's name) with its type, or
/// its type alone; the top card is the graph.
fn title(node: &Value) -> String {
    let kind = node["type"].as_str().unwrap_or("card").replace('_', " ");
    match node["label"].as_str() {
        Some(label) => format!("{label} ({kind})"),
        None => kind,
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Viewport {
    /// The board point at the viewport's top left corner.
    pub pan: (f32, f32),
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            pan: (0., 0.),
            zoom: 1.,
        }
    }
}

impl Viewport {
    pub(crate) fn screen(&self, (x, y): (f32, f32)) -> (f32, f32) {
        ((x - self.pan.0) * self.zoom, (y - self.pan.1) * self.zoom)
    }

    pub(crate) fn board(&self, (x, y): (f32, f32)) -> (f32, f32) {
        (x / self.zoom + self.pan.0, y / self.zoom + self.pan.1)
    }

    /// Move the board by a drag of `dx, dy` screen pixels.
    pub(crate) fn drag(&mut self, dx: f32, dy: f32) {
        self.pan.0 -= dx / self.zoom;
        self.pan.1 -= dy / self.zoom;
    }

    /// Zoom by `factor`, keeping the board point under `at` (screen) still.
    pub(crate) fn zoom_at(&mut self, at: (f32, f32), factor: f32) {
        let anchor = self.board(at);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.pan = (anchor.0 - at.0 / self.zoom, anchor.1 - at.1 / self.zoom);
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Board {
    pub cards: Vec<Card>,
    pub width: f32,
    pub height: f32,
    pub view: Viewport,
    pub selected: Option<usize>,
    /// What stops the graph from generating, when something does.
    pub problem: Option<String>,
}

impl Board {
    /// Read a plugin's answer `{"nodes": [{id, type, label?, family,
    /// fields: [{name, path, value}], inputs: [{port, from | missing}]}]}`
    /// and place its cards: each card one column left of its leftmost
    /// consumer, cards without consumers in the right column.
    pub(crate) fn from_answer(answer: &Value) -> Result<Self, String> {
        let bad = "The command answered with cards the editor can't draw.";
        let nodes = answer["nodes"].as_array().ok_or(bad)?;
        if nodes.len() > MAX_CARDS {
            return Err(format!(
                "The graph has {} cards; the board shows at most {MAX_CARDS}.",
                nodes.len()
            ));
        }
        let index: std::collections::HashMap<&str, usize> = nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| Some((n["id"].as_str()?, i)))
            .collect();
        if index.len() != nodes.len() {
            return Err(bad.into());
        }
        let mut cards = Vec::with_capacity(nodes.len());
        for node in nodes {
            let mut inputs = Vec::new();
            for input in node["inputs"].as_array().into_iter().flatten() {
                inputs.push(Input {
                    port: input["port"].as_str().unwrap_or("").to_string(),
                    from: input["from"].as_str().and_then(|f| index.get(f).copied()),
                    missing: input["missing"].as_str().map(str::to_string),
                });
            }
            let fields = node["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|f| Field {
                    name: f["name"].as_str().unwrap_or("").to_string(),
                    value: f["value"].clone(),
                    path: f["path"].as_str().unwrap_or("").to_string(),
                })
                .collect();
            cards.push(Card {
                id: node["id"].as_str().unwrap_or("").to_string(),
                title: title(node),
                family: node["family"].as_str().unwrap_or("").to_string(),
                inputs,
                fields,
                x: 0.,
                y: 0.,
            });
        }
        let mut board = Self {
            cards,
            problem: answer["problem"].as_str().map(str::to_string),
            ..Self::default()
        };
        board.place();
        Ok(board)
    }

    fn place(&mut self) {
        let n = self.cards.len();
        let mut consumers = vec![0usize; n];
        for card in &self.cards {
            for from in card.inputs.iter().filter_map(|i| i.from) {
                consumers[from] += 1;
            }
        }
        let mut depth = vec![0usize; n];
        let mut order: Vec<usize> = (0..n).filter(|&i| consumers[i] == 0).collect();
        let mut next = 0;
        while next < order.len() {
            let id = order[next];
            next += 1;
            for from in self.cards[id].inputs.iter().filter_map(|i| i.from) {
                depth[from] = depth[from].max(depth[id] + 1);
                consumers[from] -= 1;
                if consumers[from] == 0 {
                    order.push(from);
                }
            }
        }
        // A loop never runs out of consumers: its cards go in the right
        // column rather than off the board.
        if order.len() < n {
            let placed: std::collections::HashSet<usize> = order.iter().copied().collect();
            order.extend((0..n).filter(|i| !placed.contains(i)));
        }
        let last = depth.iter().copied().max().unwrap_or(0);
        let mut top = vec![MARGIN; last + 1];
        for id in order {
            let column = last - depth[id];
            let card = &mut self.cards[id];
            card.x = MARGIN + column as f32 * (WIDTH + GAP);
            card.y = top[column];
            top[column] += card.height() + MARGIN;
        }
        self.width = MARGIN * 2. + WIDTH + last as f32 * (WIDTH + GAP);
        self.height = top.into_iter().fold(MARGIN, f32::max);
    }

    /// Fit the whole board in a `w` by `h` viewport, no larger than zoom 1.
    pub(crate) fn fit(&mut self, w: f32, h: f32) {
        let zoom = (w / self.width).min(h / self.height).clamp(MIN_ZOOM, 1.);
        self.view = Viewport {
            pan: (0., 0.),
            zoom,
        };
    }

    /// Bring card `i` to the viewport's top left, at the current zoom.
    pub(crate) fn reveal(&mut self, i: usize) {
        if let Some(card) = self.cards.get(i) {
            self.view.pan = (card.x - MARGIN, card.y - MARGIN);
        }
    }

    /// The cards a `w` by `h` viewport shows, in board order.
    pub(crate) fn visible(&self, w: f32, h: f32) -> Vec<usize> {
        let (x0, y0) = self.view.pan;
        let (x1, y1) = self.view.board((w, h));
        (0..self.cards.len())
            .filter(|&i| {
                let c = &self.cards[i];
                c.x < x1 && c.x + WIDTH > x0 && c.y < y1 && c.y + c.height() > y0
            })
            .collect()
    }

    /// Every wire, as `(from card, to card, slot)`, that may cross a `w` by
    /// `h` viewport: its bounding box meets the view.
    pub(crate) fn wires(&self, w: f32, h: f32) -> Vec<(usize, usize, usize)> {
        let (x0, y0) = self.view.pan;
        let (x1, y1) = self.view.board((w, h));
        let mut out = Vec::new();
        for (to, card) in self.cards.iter().enumerate() {
            for (slot, input) in card.inputs.iter().enumerate() {
                let Some(from) = input.from else { continue };
                let (ax, ay) = self.cards[from].output();
                let (bx, by) = card.socket(slot);
                let (lx, hx) = (ax.min(bx) - GAP, ax.max(bx) + GAP);
                let (ly, hy) = (ay.min(by), ay.max(by));
                if lx < x1 && hx > x0 && ly < y1 && hy > y0 {
                    out.push((from, to, slot));
                }
            }
        }
        out
    }

    /// The card under screen point `at`, if any.
    pub(crate) fn hit(&self, at: (f32, f32)) -> Option<usize> {
        let (x, y) = self.view.board(at);
        self.cards
            .iter()
            .rposition(|c| x >= c.x && x < c.x + WIDTH && y >= c.y && y < c.y + c.height())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer() -> Value {
        json!({"nodes": [
            {"id": "/exports/hills", "type": "noise2d", "label": "hills", "family": "density",
             "fields": [{"name": "scale", "path": "/exports/hills/scale", "value": 40}], "inputs": []},
            {"id": "/b/0/t/inputs/0", "type": "import", "family": "density",
             "fields": [{"name": "name", "path": "/b/0/t/inputs/0/name", "value": "hills"}],
             "inputs": [{"port": "import", "from": "/exports/hills"}]},
            {"id": "/b/0/t/inputs/1", "type": "constant", "family": "density", "literal": true,
             "fields": [{"name": "value", "path": "/b/0/t/inputs/1", "value": 6}], "inputs": []},
            {"id": "/b/0/t", "type": "sum", "family": "density", "fields": [],
             "inputs": [{"port": "inputs.0", "from": "/b/0/t/inputs/0"},
                        {"port": "inputs.1", "from": "/b/0/t/inputs/1"},
                        {"port": "import", "missing": "gone"}]},
            {"id": "", "type": "graph", "family": "graph", "fields": [],
             "inputs": [{"port": "terrain", "from": "/b/0/t"}]}
        ], "problem": "no export called gone"})
    }

    fn overlaps(a: &Card, b: &Card) -> bool {
        a.x < b.x + WIDTH && b.x < a.x + WIDTH && a.y < b.y + b.height() && b.y < a.y + a.height()
    }

    #[test]
    fn cards_sit_left_of_what_they_feed_and_never_overlap() {
        let board = Board::from_answer(&answer()).unwrap();
        assert_eq!(board.problem.as_deref(), Some("no export called gone"));
        let c = &board.cards;
        assert_eq!(c[0].title, "hills (noise2d)");
        assert_eq!(c[3].inputs[2].missing.as_deref(), Some("gone"));
        assert_eq!(c[3].inputs[2].from, None);
        for (to, card) in c.iter().enumerate() {
            for from in card.inputs.iter().filter_map(|i| i.from) {
                assert!(c[from].x + WIDTH + GAP <= card.x, "{from} left of {to}");
            }
            assert!(card.x + WIDTH <= board.width && card.y + card.height() <= board.height);
            for other in &c[..to] {
                assert!(!overlaps(card, other));
            }
        }
        // The export feeds the import, so it sits a column further left.
        assert!(c[0].x < c[1].x);
        assert_eq!(c[4].x, board.width - MARGIN - WIDTH);
        assert_eq!(shown(&json!("a word")), "a word");
        assert_eq!(
            shown(&json!([[0, 1], [10, -10], [20, 5], [30, 8]])),
            "[[0,1],[10,-10],[20,5..."
        );
    }

    #[test]
    fn a_loop_still_lands_on_the_board() {
        let looped = json!({"nodes": [
            {"id": "a", "type": "x", "inputs": [{"port": "p", "from": "b"}]},
            {"id": "b", "type": "x", "inputs": [{"port": "p", "from": "a"}]}
        ]});
        let board = Board::from_answer(&looped).unwrap();
        assert!(!overlaps(&board.cards[0], &board.cards[1]));
        assert!(Board::from_answer(&json!({"nodes": [{"id": "a"}, {"id": "a"}]})).is_err());
        assert!(Board::from_answer(&json!({"cards": []})).is_err());
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer_and_stays_in_range() {
        let mut view = Viewport::default();
        view.drag(-30., 10.);
        let at = (120., 80.);
        let under = view.board(at);
        view.zoom_at(at, 2.);
        let after = view.board(at);
        assert!((under.0 - after.0).abs() < 1e-3 && (under.1 - after.1).abs() < 1e-3);
        view.zoom_at(at, 100.);
        assert_eq!(view.zoom, MAX_ZOOM);
        view.zoom_at(at, 0.0001);
        assert_eq!(view.zoom, MIN_ZOOM);
        let back = view.screen(view.board((7., 9.)));
        assert!((back.0 - 7.).abs() < 1e-3 && (back.1 - 9.).abs() < 1e-3);
    }

    /// 4096 cards in a binary tree: culling and hit tests agree with a
    /// brute-force check at three zooms while panning, and placing and
    /// culling stay well inside a frame.
    #[test]
    fn a_large_board_culls_and_hits_like_brute_force() {
        let n = 4096;
        let nodes: Vec<Value> = (0..n)
            .map(|i| {
                let inputs: Vec<Value> = [2 * i + 1, 2 * i + 2]
                    .into_iter()
                    .filter(|&c| c < n)
                    .map(|c| json!({"port": "in", "from": format!("n{c}")}))
                    .collect();
                json!({"id": format!("n{i}"), "type": "sum", "inputs": inputs,
                    "fields": [{"name": "k", "path": format!("/n{i}"), "value": i}]})
            })
            .collect();
        let started = std::time::Instant::now();
        let mut board = Board::from_answer(&json!({"nodes": nodes})).unwrap();
        let placed = started.elapsed();
        let (w, h) = (640., 480.);
        let mut slowest = std::time::Duration::ZERO;
        for zoom in [0.25, 1., 4.] {
            board.view = Viewport {
                pan: (0., 0.),
                zoom,
            };
            for step in 0..12 {
                board.view.drag(-173. * step as f32, -611. * step as f32);
                let t = std::time::Instant::now();
                let shown = board.visible(w, h);
                let wires = board.wires(w, h);
                slowest = slowest.max(t.elapsed());
                let (x0, y0) = board.view.pan;
                let (x1, y1) = board.view.board((w, h));
                let brute: Vec<usize> = (0..n)
                    .filter(|&i| {
                        let c = &board.cards[i];
                        !(c.x >= x1 || c.x + WIDTH <= x0 || c.y >= y1 || c.y + c.height() <= y0)
                    })
                    .collect();
                assert_eq!(shown, brute);
                // Every wire with an end in view is drawn.
                let inside = |(x, y): (f32, f32)| x >= x0 && x < x1 && y >= y0 && y < y1;
                for (to, card) in board.cards.iter().enumerate() {
                    for (slot, input) in card.inputs.iter().enumerate() {
                        if let Some(from) = input.from
                            && (inside(card.socket(slot)) || inside(board.cards[from].output()))
                        {
                            assert!(wires.contains(&(from, to, slot)));
                        }
                    }
                }
                for &i in &shown {
                    let c = &board.cards[i];
                    let centre = board.view.screen((c.x + WIDTH / 2., c.y + c.height() / 2.));
                    if centre.0 >= 0. && centre.1 >= 0. && centre.0 < w && centre.1 < h {
                        assert_eq!(board.hit(centre), Some(i));
                    }
                    let corner = board.view.screen((c.x, c.y));
                    assert_eq!(board.hit(corner), Some(i));
                    let outside = board.view.screen((c.x - 1., c.y));
                    assert_ne!(board.hit(outside), Some(i));
                }
            }
        }
        // Generous for unoptimized test builds on a shared machine.
        assert!(placed.as_millis() < 500, "placing took {placed:?}");
        assert!(slowest.as_millis() < 50, "culling took {slowest:?}");
    }
}
