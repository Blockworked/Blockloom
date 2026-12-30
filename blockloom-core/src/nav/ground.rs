//! Ground a body can walk on, at every height, read off the real colliders.
//!
//! The world is cut into square tiles of columns. A column keeps every
//! upward face in it with the room above, and whether this body fits there.
//! Tiles are built when a search first needs them and thrown away when
//! something solid in them changes, so an edit costs a few tiles.

mod regions;

pub use regions::{Closed, Exit, Region};

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// Columns across one tile.
pub const TILE: i32 = 16;
/// Tiles one body's ground keeps unless told otherwise.
const TILES: usize = 4096;

/// A quick hash for the small integer keys used here.
#[derive(Default, Clone, Copy)]
pub struct Quick(u64);

impl Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u64(u64::from(*byte));
        }
    }
    fn write_i32(&mut self, v: i32) {
        self.write_u64(v as u32 as u64);
    }
    fn write_u16(&mut self, v: u16) {
        self.write_u64(u64::from(v));
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(u64::from(v));
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }
    fn write_isize(&mut self, v: isize) {
        self.write_u64(v as u64);
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

pub type QuickMap<K, V> = HashMap<K, V, BuildHasherDefault<Quick>>;
pub type QuickSet<K> = HashSet<K, BuildHasherDefault<Quick>>;

/// The size and reach of what walks, in world units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Body {
    pub radius: f32,
    /// Feet to head.
    pub height: f32,
    /// The tallest step it walks onto.
    pub step: f32,
    /// The steepest slope it walks on, degrees.
    pub slope: f32,
    /// How far down it steps off a ledge.
    pub drop: f32,
}

impl Body {
    /// `None` for a body no search could use: a number that isn't finite,
    /// or nothing to stand on.
    pub fn checked(self) -> Option<Self> {
        let all = [self.radius, self.height, self.step, self.slope, self.drop];
        (all.iter().all(|v| v.is_finite() && *v >= 0.0)
            && self.radius > 1e-3
            && self.height >= self.radius)
            .then_some(self)
    }

    /// Two columns are always closer than its radius, so a wall between them
    /// is never missed.
    pub fn cell(&self) -> f32 {
        (self.radius * 0.6).max(0.02)
    }

    fn incline(&self) -> f32 {
        self.slope.clamp(0.0, 89.0).to_radians().tan()
    }
}

/// One face a column runs through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    pub y: f32,
    /// How far from flat it is: 1 for a level floor.
    pub level: f32,
    /// It faces up, so something could stand on it. Else it is an underside.
    pub up: bool,
    /// Whose it is, as the survey numbers them. 0 is scenery.
    pub owner: u16,
}

/// The solid world, as a tile build asks for it. Answers must be those of
/// the shapes the body will really meet.
pub trait Survey {
    /// About to read the columns between two corners of the XZ plane, with
    /// `room` around them. `false` when the ground there isn't loaded.
    fn open(&mut self, lo: [f32; 2], hi: [f32; 2], room: f32) -> bool;
    /// Every face on the vertical line through a place, in any order.
    fn column(&mut self, x: f32, z: f32, out: &mut Vec<Face>);
    /// Whether the body, `extra` wider, stands with its feet at `feet`
    /// without touching anything taller than its step.
    fn fits(&mut self, feet: [f32; 3], body: &Body, extra: f32) -> bool;
    /// The same for a place in the air anywhere, not only between the corners
    /// last opened.
    fn free(&mut self, feet: [f32; 3], body: &Body) -> bool;
    /// What reading the tile last opened took, in places a search looks at.
    fn weight(&self) -> usize {
        15
    }
}

pub type TileKey = [i32; 2];

/// One floor of one column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Node {
    pub column: [i32; 2],
    pub floor: u16,
}

/// Faces this near each other are at one height.
const FLUSH: f32 = 2e-3;

const FITS: u8 = 1;
const ROOMY: u8 = 2;
const FLAT: u8 = 4;

/// Somewhere in a column with its feet on something.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub y: f32,
    /// Free height over it.
    pub head: f32,
    pub owner: u16,
    /// How far off the middle of the column the body fits, in 1/127 cells.
    aside: [i8; 2],
    flags: u8,
}

impl Spot {
    /// The body can stand here.
    pub fn fits(&self) -> bool {
        self.flags & FITS != 0
    }
    /// With half a column to spare.
    pub fn roomy(&self) -> bool {
        self.flags & ROOMY != 0
    }
    fn flat(&self) -> bool {
        self.flags & FLAT != 0
    }
}

#[derive(Debug, Default)]
struct Tile {
    /// Where each column's floors start in `spots`, lowest floor first.
    start: Vec<u16>,
    spots: Vec<Spot>,
    /// `false` while the ground here isn't loaded.
    known: bool,
    used: u64,
}

/// How one place leads to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Walk,
    /// Off a ledge. There may be no way back.
    Drop,
}

/// Every tile of ground known for one size of body.
pub struct Ground {
    pub body: Body,
    /// Tiles it keeps. Past this the ones read longest ago go.
    pub keep: usize,
    cell: f32,
    tiles: QuickMap<TileKey, Tile>,
    /// When each tile last changed, for whoever planned over it.
    bumped: QuickMap<TileKey, u64>,
    /// When something that nobody plans over, such as a deck, last came or
    /// went there. Its floors have other numbers now.
    shuffled: QuickMap<TileKey, u64>,
    revision: u64,
    clock: u64,
    /// Tiles built so far, and sorted into regions, for budgets and
    /// measurements.
    pub built: u64,
    pub sorted: u64,
    /// What both took so far, in places a search looks at.
    pub work: usize,
    patches: QuickMap<TileKey, regions::Patch>,
    closed: Closed,
}

/// Every way one move can go.
const AROUND: [[i32; 2]; 8] = [
    [1, 0],
    [-1, 0],
    [0, 1],
    [0, -1],
    [1, 1],
    [1, -1],
    [-1, 1],
    [-1, -1],
];

fn tile_of(column: [i32; 2]) -> TileKey {
    column.map(|v| v.div_euclid(TILE))
}

impl Ground {
    pub fn new(body: Body) -> Self {
        Self {
            cell: body.cell(),
            body,
            keep: TILES,
            tiles: QuickMap::default(),
            bumped: QuickMap::default(),
            shuffled: QuickMap::default(),
            revision: 1,
            clock: 0,
            built: 0,
            sorted: 0,
            work: 0,
            patches: QuickMap::default(),
            closed: Closed::default(),
        }
    }

    pub fn cell(&self) -> f32 {
        self.cell
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn tiles(&self) -> usize {
        self.tiles.len()
    }

    /// Bytes the tiles hold.
    pub fn bytes(&self) -> usize {
        self.tiles
            .values()
            .map(|t| {
                size_of::<(TileKey, Tile)>()
                    + t.start.capacity() * 2
                    + t.spots.capacity() * size_of::<Spot>()
            })
            .sum::<usize>()
            + self.patch_bytes()
            + (self.bumped.capacity() + self.shuffled.capacity()) * size_of::<(TileKey, u64)>()
    }

    pub fn column_at(&self, x: f32, z: f32) -> [i32; 2] {
        // Far enough out to be nowhere, near enough not to overflow.
        [x, z].map(|v| (v / self.cell).floor().clamp(-1e9, 1e9) as i32)
    }

    fn middle(&self, column: [i32; 2]) -> [f32; 2] {
        column.map(|v| (v as f32 + 0.5) * self.cell)
    }

    /// Where the body's feet stand at a spot.
    pub fn place(&self, column: [i32; 2], spot: &Spot) -> [f32; 3] {
        let [x, z] = self.middle(column);
        let aside = spot.aside.map(|v| f32::from(v) / 127.0 * self.cell);
        [x + aside[0], spot.y, z + aside[1]]
    }

    /// Something solid between two corners of the XZ plane is not what it
    /// was. Tiles whose bodies could have touched it are read again.
    pub fn changed(&mut self, lo: [f32; 2], hi: [f32; 2]) {
        self.redo(lo, hi, false);
    }

    /// The same for a deck that came or went. Ways over the floor beside it
    /// still hold; only a search under way starts over.
    pub fn docked(&mut self, lo: [f32; 2], hi: [f32; 2]) {
        self.redo(lo, hi, true);
    }

    fn redo(&mut self, lo: [f32; 2], hi: [f32; 2], deck: bool) {
        let room = self.body.radius + self.cell;
        let lo = tile_of(self.column_at(lo[0] - room, lo[1] - room));
        let hi = tile_of(self.column_at(hi[0] + room, hi[1] + room));
        self.revision += 1;
        let wide =
            (i64::from(hi[0]) - i64::from(lo[0]) + 1) * (i64::from(hi[1]) - i64::from(lo[1]) + 1);
        let inside = |k: &TileKey| (0..2).all(|a| (lo[a]..=hi[a]).contains(&k[a]));
        let gone: Vec<TileKey> = if wide > self.tiles.len() as i64 {
            self.tiles.keys().copied().filter(inside).collect()
        } else {
            (lo[0]..=hi[0])
                .flat_map(|x| (lo[1]..=hi[1]).map(move |z| [x, z]))
                .filter(|k| self.tiles.contains_key(k))
                .collect()
        };
        for key in gone {
            self.tiles.remove(&key);
            self.unpatch(key);
            if deck {
                self.shuffled.insert(key, self.revision);
            } else {
                self.bumped.insert(key, self.revision);
            }
        }
    }

    /// Tiles that weren't loaded are asked for again.
    pub fn retry_unknown(&mut self) {
        let gone: Vec<TileKey> = self
            .tiles
            .iter()
            .filter(|(_, t)| !t.known)
            .map(|(k, _)| *k)
            .collect();
        if gone.is_empty() {
            return;
        }
        self.revision += 1;
        for key in gone {
            self.tiles.remove(&key);
            self.unpatch(key);
            self.bumped.insert(key, self.revision);
        }
    }

    /// Whether any of `tiles` changed after `revision`.
    pub fn stale<'a>(&self, tiles: impl IntoIterator<Item = &'a TileKey>, revision: u64) -> bool {
        tiles
            .into_iter()
            .any(|k| self.bumped.get(k).is_some_and(|at| *at > revision))
    }

    /// When anything at all last came or went there.
    pub fn touched(&self, key: TileKey) -> u64 {
        let at = |when: &QuickMap<TileKey, u64>| when.get(&key).copied().unwrap_or(0);
        at(&self.bumped).max(at(&self.shuffled))
    }

    /// Like [`Ground::stale`], for a search that counts floors.
    pub fn unsettled<'a>(
        &self,
        tiles: impl IntoIterator<Item = &'a TileKey>,
        revision: u64,
    ) -> bool {
        tiles.into_iter().any(|k| {
            let after =
                |when: &QuickMap<TileKey, u64>| when.get(k).is_some_and(|at| *at > revision);
            after(&self.bumped) || after(&self.shuffled)
        })
    }

    /// Reads a tile in if it isn't. Says whether its ground is loaded.
    pub fn load(&mut self, key: TileKey, survey: &mut impl Survey) -> bool {
        self.clock += 1;
        if let Some(tile) = self.tiles.get_mut(&key) {
            tile.used = self.clock;
            return tile.known;
        }
        if self.tiles.len() >= self.keep.max(16) {
            self.evict();
        }
        let tile = self.build(key, survey);
        let known = tile.known;
        self.built += 1;
        self.work += survey.weight();
        self.tiles.insert(key, tile);
        known
    }

    fn evict(&mut self) {
        let mut used: Vec<u64> = self.tiles.values().map(|t| t.used).collect();
        let middle = used.len() / 4;
        let (_, &mut cut, _) = used.select_nth_unstable(middle);
        // Not a change of the ground, so nobody has to plan again.
        self.tiles.retain(|_, t| t.used > cut);
    }

    fn build(&self, key: TileKey, survey: &mut impl Survey) -> Tile {
        let first = key.map(|v| v * TILE);
        let lo = first.map(|v| v as f32 * self.cell);
        let hi = lo.map(|v| v + TILE as f32 * self.cell);
        let half = self.cell * 0.5;
        let mut tile = Tile {
            used: self.clock,
            known: survey.open(lo, hi, self.body.radius + self.cell),
            ..Tile::default()
        };
        if !tile.known {
            return tile;
        }
        let level = self.body.slope.clamp(0.0, 89.0).to_radians().cos() - 1e-3;
        let mut faces: Vec<Face> = Vec::new();
        tile.start.push(0);
        for i in 0..TILE * TILE {
            let column = [first[0] + i % TILE, first[1] + i / TILE];
            let [x, z] = self.middle(column);
            faces.clear();
            survey.column(x, z, &mut faces);
            faces.retain(|f| f.y.is_finite());
            faces.sort_by(|a, b| a.y.total_cmp(&b.y));
            // A deck flush with the floor it rests in is the deck, whichever
            // of the two rounding left on top.
            for i in 1..faces.len() {
                let flush = |f: &&Face| faces[i].y - f.y < FLUSH;
                let below = faces[..i].iter().rev().take_while(flush);
                if faces[i].up && faces[i].owner == 0 {
                    let owner = below.filter(|f| f.up).map(|f| f.owner).max();
                    faces[i].owner = owner.unwrap_or(0);
                }
            }
            // How many solids the line is inside, on the way up.
            let mut inside = 0;
            for (n, face) in faces.iter().enumerate() {
                if !face.up {
                    inside += 1;
                    continue;
                }
                inside = (inside - 1).max(0);
                // Under something that stands on it, or sunk into it.
                let covered = inside > 0
                    || faces[n + 1..]
                        .iter()
                        .take_while(|f| f.y - face.y < FLUSH)
                        .any(|f| !f.up);
                if covered {
                    continue;
                }
                // Two solids flush with each other are one floor.
                if faces[n + 1..]
                    .iter()
                    .take_while(|f| f.y - face.y < FLUSH)
                    .any(|f| f.up)
                {
                    continue;
                }
                let head = faces[n + 1..]
                    .iter()
                    .find(|f| !f.up && f.y - face.y > FLUSH)
                    .map_or(f32::INFINITY, |f| f.y - face.y);
                let mut spot = Spot {
                    y: face.y,
                    head,
                    owner: face.owner,
                    aside: [0; 2],
                    flags: 0,
                };
                if face.level > 0.999 {
                    spot.flags |= FLAT;
                }
                if face.level >= level && head >= self.body.height {
                    let shy = 1.0 / 3.0;
                    if survey.fits([x, face.y, z], &self.body, half) {
                        spot.flags |= FITS | ROOMY;
                        tile.spots.push(spot);
                        continue;
                    }
                    for aside in [[0.0, 0.0], [shy, 0.0], [-shy, 0.0], [0.0, shy], [0.0, -shy]] {
                        let at = [x + aside[0] * self.cell, face.y, z + aside[1] * self.cell];
                        if survey.fits(at, &self.body, 0.0) {
                            spot.flags |= FITS;
                            spot.aside = aside.map(|v| (v * 127.0) as i8);
                            break;
                        }
                    }
                }
                tile.spots.push(spot);
            }
            tile.start
                .push(tile.spots.len().min(u16::MAX as usize) as u16);
        }
        tile
    }

    /// The floors of a column in a tile already loaded, lowest first.
    pub fn floors(&self, column: [i32; 2]) -> &[Spot] {
        let Some(tile) = self.tiles.get(&tile_of(column)).filter(|t| t.known) else {
            return &[];
        };
        let [x, z] = column.map(|v| v.rem_euclid(TILE) as usize);
        let i = z * TILE as usize + x;
        &tile.spots[tile.start[i] as usize..tile.start[i + 1] as usize]
    }

    pub fn spot(&self, node: Node) -> Option<&Spot> {
        self.floors(node.column).get(node.floor as usize)
    }

    /// Whether one step leads from `a` to `b`, `apart` along the ground.
    fn steps(&self, a: &Spot, b: &Spot, apart: f32) -> bool {
        let rise = b.y - a.y;
        let slope = !(a.flat() && b.flat());
        let most = if slope {
            self.body.step.max(apart * self.body.incline() * 1.05)
        } else {
            self.body.step
        } + 1e-3;
        b.fits()
            && rise.abs() <= most
            && a.head >= self.body.height + rise.max(0.0)
            && b.head >= self.body.height + (-rise).max(0.0)
    }

    /// How far it is to the column one move over.
    fn apart(&self, d: [i32; 2]) -> f32 {
        let straight = d[0] == 0 || d[1] == 0;
        self.cell
            * if straight {
                1.0
            } else {
                std::f32::consts::SQRT_2
            }
    }

    /// Nothing stands in the middle of `column` for a body at height `y`.
    fn passes(&self, column: [i32; 2], y: f32) -> bool {
        let floors = self.floors(column);
        match floors.iter().rev().find(|s| s.y <= y + self.body.step) {
            Some(below) => below.y + below.head >= y + self.body.height,
            None => floors.is_empty(),
        }
    }

    /// Everywhere one move leads from `node`, with how far that is. Loads the
    /// tiles it looks into; `unknown` hears of each column not loaded.
    pub fn moves(
        &mut self,
        node: Node,
        survey: &mut impl Survey,
        out: impl FnMut(Node, Spot, Move, f32),
        unknown: impl FnMut([i32; 2]),
    ) {
        self.moves_to(node, AROUND, survey, out, unknown);
    }

    /// The same, only the ways in `around`.
    fn moves_to(
        &mut self,
        node: Node,
        around: impl IntoIterator<Item = [i32; 2]>,
        survey: &mut impl Survey,
        mut out: impl FnMut(Node, Spot, Move, f32),
        mut unknown: impl FnMut([i32; 2]),
    ) {
        let Some(&here) = self.spot(node) else {
            return;
        };
        let far = (self.body.radius / self.cell).ceil() as i32 + 2;
        let home = tile_of(node.column);
        // Every column looked at from the middle of a tile is in that tile.
        let near = node.column.map(|v| v.rem_euclid(TILE));
        let inner = near.iter().all(|v| (far..TILE - far).contains(v));
        for d in around {
            let at = |k: i32| [node.column[0] + d[0] * k, node.column[1] + d[1] * k];
            let mut ready = |ground: &mut Self, column: [i32; 2], survey: &mut _| {
                let key = tile_of(column);
                let known = inner || key == home || ground.load(key, survey);
                if !known {
                    unknown(column);
                }
                known
            };
            let next = at(1);
            if !ready(self, next, survey) {
                continue;
            }
            let straight = d[0] == 0 || d[1] == 0;
            let apart = self.apart(d);
            let floors = self.floors(next);
            if let Some(floor) = floors.iter().position(|s| self.steps(&here, s, apart)) {
                let spot = floors[floor];
                out(
                    Node {
                        column: next,
                        floor: floor as u16,
                    },
                    spot,
                    Move::Walk,
                    apart.hypot(spot.y - here.y),
                );
                continue;
            }
            // A floor it doesn't fit on is a narrow place, not a hole.
            let step = self.body.step;
            let level = |s: &Spot| (s.y - here.y).abs() <= step;
            if !straight || floors.iter().any(level) || !self.passes(next, here.y) {
                continue;
            }
            let over = |ground: &Self, column: [i32; 2], survey: &mut _| {
                let [x, z] = ground.middle(column);
                Survey::free(survey, [x, here.y, z], &ground.body)
            };
            if !over(self, next, survey) {
                continue;
            }
            // Over a crack narrower than the body, or off the edge: the first
            // place clear of it that the body fits.
            for k in 2..=far {
                let column = at(k);
                if !ready(self, column, survey) {
                    break;
                }
                let floors = self.floors(column);
                if let Some(floor) = floors.iter().rposition(|s| s.y <= here.y + self.body.step) {
                    let spot = floors[floor];
                    let fall = here.y - spot.y;
                    let clear = spot.fits() && spot.head >= self.body.height + fall.max(0.0);
                    let node = Node {
                        column,
                        floor: floor as u16,
                    };
                    if level(&spot) {
                        if clear && k == 2 {
                            out(node, spot, Move::Walk, apart * 2.0);
                        }
                        break;
                    }
                    if clear && fall <= self.body.drop {
                        out(node, spot, Move::Drop, (apart * k as f32).hypot(fall));
                        break;
                    }
                }
                if !self.passes(column, here.y) || !over(self, column, survey) {
                    break;
                }
            }
        }
    }

    /// The floor a body with its feet at `feet` stands on, or the nearest
    /// one beside it when it leans on a wall.
    pub fn locate(&mut self, feet: [f32; 3], survey: &mut impl Survey) -> Located {
        self.stand(feet, self.body.step + 0.1 * self.body.height, survey)
    }

    /// Like [`Ground::locate`], reaching `down` below `feet`.
    pub fn stand(&mut self, feet: [f32; 3], down: f32, survey: &mut impl Survey) -> Located {
        if !feet.iter().all(|v| v.is_finite()) {
            return Located::Nowhere;
        }
        let middle = self.column_at(feet[0], feet[2]);
        let up = self.body.step + 0.05 * self.body.height;
        let reach = (self.body.radius / self.cell).ceil() as i32 + 1;
        let mut best: Option<(f32, Node)> = None;
        let mut lost = false;
        for ring in 0..=reach {
            for dx in -ring..=ring {
                for dz in -ring..=ring {
                    if dx.abs().max(dz.abs()) != ring {
                        continue;
                    }
                    let column = [middle[0] + dx, middle[1] + dz];
                    if !self.load(tile_of(column), survey) {
                        lost |= ring == 0;
                        continue;
                    }
                    for (floor, spot) in self.floors(column).iter().enumerate() {
                        let rise = spot.y - feet[1];
                        if !spot.fits() || rise > up || rise < -down {
                            continue;
                        }
                        let at = self.place(column, spot);
                        let off = (at[0] - feet[0]).hypot(at[2] - feet[2]) + rise.abs();
                        if best.is_none_or(|(b, _)| off < b) {
                            best = Some((
                                off,
                                Node {
                                    column,
                                    floor: floor as u16,
                                },
                            ));
                        }
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        match best {
            Some((_, node)) => Located::At(node),
            None if lost => Located::Unknown,
            None => Located::Nowhere,
        }
    }

    /// Walks a straight line between two floors and answers where it ends,
    /// or `None` when a step of it can't be taken. `roomy` asks for the spare
    /// room a line off the middle of its columns needs.
    pub fn line(
        &mut self,
        from: Node,
        to: [f32; 3],
        roomy: bool,
        survey: &mut impl Survey,
        mut through: impl FnMut(Node, &Spot) -> bool,
    ) -> Option<Node> {
        let start = *self.spot(from)?;
        let a = self.place(from.column, &start);
        let (dx, dz) = (to[0] - a[0], to[2] - a[2]);
        let long = dx.hypot(dz);
        let steps = (long / (self.cell * 0.5)).ceil().max(1.0) as usize;
        let mut at = from;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let column = self.column_at(a[0] + dx * t, a[2] + dz * t);
            if column == at.column {
                continue;
            }
            if !self.load(tile_of(column), survey) {
                return None;
            }
            let here = *self.spot(at)?;
            let apart = self.cell * std::f32::consts::SQRT_2;
            let floors = self.floors(column);
            let floor = floors
                .iter()
                .position(|s| self.steps(&here, s, apart) && (!roomy || s.roomy()))?;
            at = Node {
                column,
                floor: floor as u16,
            };
            if !through(at, &floors[floor]) {
                return None;
            }
        }
        Some(at)
    }
}

/// Where a body stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Located {
    At(Node),
    /// The ground there isn't loaded, so there may well be some.
    Unknown,
    /// Nothing to stand on.
    Nowhere,
}

pub fn tile(node: Node) -> TileKey {
    tile_of(node.column)
}
