// The game's board, independent of the VOXEL landscape below it.
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

pub type Cell = (i16, i16);
pub const STEPS: [Cell; 6] = [(1, 0), (0, 1), (-1, 1), (-1, 0), (0, -1), (1, -1)];
pub const HOLE: Cell = (1, 0);
pub const START: Cell = (-4, 2);
pub const GOAL: Cell = (4, -2);
pub const BRIDGE: [Cell; 2] = [(-1, 0), (0, 0)];
pub const BUDGET: u16 = 3;
const ID: &str = "crossing/1";
const SQRT3: f64 = 1.7320508075688772;

pub fn cells() -> impl Iterator<Item = Cell> {
    (-4i16..=4).flat_map(|q| {
        (-4..=4)
            .filter(move |r| (q + r).abs() <= 4)
            .map(move |r| (q, r))
    })
}

#[derive(Clone, Copy)]
pub struct Plane {
    pub origin: [f64; 2],
    pub yaw: f64,
    pub radius: f64,
}

impl Plane {
    pub fn world(self, [x, z]: [f64; 2]) -> [f64; 2] {
        let (s, c) = self.yaw.sin_cos();
        [
            self.origin[0] + self.radius * (c * x - s * z),
            self.origin[1] + self.radius * (s * x + c * z),
        ]
    }

    pub fn center(self, (q, r): Cell) -> [f64; 2] {
        self.world([
            SQRT3 * (f64::from(q) + 0.5 * f64::from(r)),
            1.5 * f64::from(r),
        ])
    }

    // Resolve ties in the full lattice, including centres outside the mask.
    pub fn nearest(self, point: [f64; 2]) -> Option<Cell> {
        let (s, c) = self.yaw.sin_cos();
        let [dx, dz] = [0, 1].map(|i| (point[i] - self.origin[i]) / self.radius);
        let (x, z) = (dx * c + dz * s, dz * c - dx * s);
        if !x.is_finite() || !z.is_finite() || x.abs() > 10. || z.abs() > 10. {
            return None;
        }
        let r = z / 1.5;
        let q = x / SQRT3 - r / 2.;
        let (a, b) = (q.round() as i16, r.round() as i16);
        let mut best = f64::INFINITY;
        let mut winner = None;
        for u in a - 1..=a + 1 {
            for v in b - 1..=b + 1 {
                let (i, j) = (q - f64::from(u), r - f64::from(v));
                let d = 3. * (i * i + i * j + j * j);
                // Normalized squared distance, including f32 pointer rounding.
                if d < best - 0.00001 {
                    winner = Some((u, v));
                    best = d;
                }
            }
        }
        winner
    }
}

// Only the game-owned rock volume occludes the board. Markers carry no collision.
pub fn occluded(eye: [f64; 3], hit: [f64; 2], lo: [f64; 3], hi: [f64; 3]) -> bool {
    let end = [hit[0], 0., hit[1]];
    let (mut entry, mut exit) = (0f64, 1f64);
    for i in 0..3 {
        let dir = end[i] - eye[i];
        if !dir.is_finite() {
            return true;
        }
        if dir.abs() < 1e-9 {
            if eye[i] < lo[i] || eye[i] > hi[i] {
                return false;
            }
        } else {
            let a = (lo[i] - eye[i]) / dir;
            let b = (hi[i] - eye[i]) / dir;
            entry = entry.max(a.min(b));
            exit = exit.min(a.max(b));
        }
    }
    entry <= exit
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub revision: u16,
    pub cells: Vec<Cell>,
    pub price: u16,
}

impl Route {
    pub fn receipt(&self) -> String {
        let mut text = format!("{} move {}", self.revision, self.price);
        for (q, r) in &self.cells {
            text.push_str(&format!(" {q} {r}"));
        }
        text
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Board {
    pub costs: BTreeMap<Cell, u16>,
    pub revision: u16,
    pub pawn: Cell,
    pub spent: u16,
    pub open: bool,
    pub log: String,
}

impl Board {
    pub fn pick(&self, plane: Plane, hit: [f64; 2], eye: [f64; 3], modal: bool) -> Option<Cell> {
        // The only terrain above the play surface is the column through the hole.
        if modal || occluded(eye, hit, [1., -0.25, 0.], [2., 1.75, 1.]) {
            return None;
        }
        let key = plane.nearest(hit)?;
        self.costs.contains_key(&key).then_some(key)
    }

    pub fn load(log: &str) -> Result<Self, &'static str> {
        let mut board = Self {
            costs: cells()
                .filter(|&cell| cell != HOLE)
                .map(|cell| {
                    (
                        cell,
                        match cell {
                            (-2, 1) | (0, 1) | (1, -1) | (2, -2) => 2,
                            (0, 2) | (0, -2) => 3,
                            _ => 1,
                        },
                    )
                })
                .collect(),
            revision: 0,
            pawn: START,
            spent: 0,
            open: false,
            log: ID.into(),
        };
        if log.len() > 16384 {
            return Err("Board log too large: open a shorter save");
        }
        let mut parts = log.split('|');
        if parts.next() != Some(ID) {
            return Err("Unknown board: open the matching game version");
        }
        for action in parts {
            board.apply(action)?;
        }
        Ok(board)
    }

    pub fn new_game() -> Self {
        Self::load(ID).unwrap()
    }

    pub fn step(&self, a: Cell, b: Cell) -> Option<u16> {
        if !self.costs.contains_key(&a)
            || !self.costs.contains_key(&b)
            || !STEPS.contains(&(b.0 - a.0, b.1 - a.1))
        {
            return None;
        }
        if !self.open && BRIDGE.contains(&a) && BRIDGE.contains(&b) {
            return None;
        }
        // A cliff separates the two northern shelves, in either direction.
        if a.1 < 0 && b.1 < 0 && (a.0 < 0) != (b.0 < 0) {
            return None;
        }
        self.costs.get(&b).copied()
    }

    pub fn routes(&self, budget: u16) -> BTreeMap<Cell, Route> {
        let mut found = BTreeMap::new();
        let mut pending = BinaryHeap::from([Reverse((0, vec![self.pawn]))]);
        while let Some(Reverse((price, path))) = pending.pop() {
            let at = *path.last().unwrap();
            if found.contains_key(&at) {
                continue;
            }
            for (q, r) in STEPS {
                let other = (at.0 + q, at.1 + r);
                if !found.contains_key(&other)
                    && let Some(cost) = self.step(at, other)
                    && price + cost <= budget
                {
                    let mut next = path.clone();
                    next.push(other);
                    pending.push(Reverse((price + cost, next)));
                }
            }
            found.insert(
                at,
                Route {
                    revision: self.revision,
                    cells: path,
                    price,
                },
            );
        }
        found
    }

    pub fn apply(&mut self, action: &str) -> Result<(), &'static str> {
        const BAD: &str = "Invalid board action: check the saved route";
        if self.revision >= 256 || action.len() > 58 {
            return Err("Board log full: start another game");
        }
        let mut fields = action.split(' ');
        let revision = fields.next().ok_or(BAD)?.parse::<u16>().map_err(|_| BAD)?;
        if revision != self.revision {
            return Err("Board changed: preview the move again");
        }
        let verb = fields.next().ok_or(BAD)?;
        let args = fields
            .map(str::parse::<i16>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| BAD)?;
        match (verb, args.as_slice()) {
            ("bridge", []) => self.open = !self.open,
            ("paint", &[q, r, weight @ 0..=3]) => {
                let at = (q, r);
                if !cells().any(|cell| cell == at) || at == HOLE {
                    return Err(BAD);
                }
                if weight == 0 {
                    if at == self.pawn || at == GOAL || self.costs.remove(&at).is_none() {
                        return Err("Occupied or missing tile: select a free tile");
                    }
                } else {
                    self.costs.insert(at, weight as u16);
                }
            }
            ("move", [charged, pairs @ ..])
                if (4..=8).contains(&pairs.len()) && pairs.len() % 2 == 0 =>
            {
                let path = pairs
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&[q, r]| (q, r))
                    .collect::<Vec<_>>();
                if path[0] != self.pawn {
                    return Err(BAD);
                }
                let mut total = 0;
                for (i, edge) in path.windows(2).enumerate() {
                    if path[..=i].contains(&edge[1]) {
                        return Err(BAD);
                    }
                    total += self.step(edge[0], edge[1]).ok_or(BAD)?;
                }
                if total > BUDGET || i32::from(total) != i32::from(*charged) {
                    return Err(BAD);
                }
                self.pawn = *path.last().unwrap();
                self.spent += total;
            }
            _ => return Err(BAD),
        }
        self.log.push('|');
        self.log.push_str(action);
        self.revision += 1;
        Ok(())
    }
}
