//! Structures for version 2 graphs: towers, ruins and dungeons up to 256
//! cells a side, bigger than a prop and across many pages.
//!
//! Each placed structure is a plan worked out from the world seed and its
//! own region alone, so a page finds every plan whose box meets it and
//! stamps its part without generating any page around it. Where plans
//! overlap, the cell goes to one winner by a fixed order (priority, then
//! the order structures are listed, then anchor), never to whichever page
//! or worker came first. Each chest a plan places has one owner: the plan
//! and the chest's place in its list.

use super::{Cache, Graph, hash, unit};
use crate::grid::Block;
use blockloom_plugin_sdk::serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;

const MAX_STRUCTURES: usize = 8;
/// The most cells a structure spans on each axis.
pub const MAX_SIZE: i64 = 256;
const MAX_PIECES: usize = 64;
/// The most cells a `floor` structure searches for ground.
const MAX_PROBE: i64 = 512;
/// Authored places stay this far inside the 32-bit range.
const MAX_COORD: i64 = 1 << 24;
/// Floors found for `floor` structures, kept so pages don't search again.
const CACHED_FLOORS: usize = 4096;

#[derive(Debug, Clone, Copy)]
enum Height {
    /// Somewhere from low to high, by the plan's own roll.
    Fixed(i64, i64),
    /// One above the highest floor (a solid cell under air) from low to
    /// high in the anchor's column; no plan where there is none.
    Floor(i64, i64),
}

#[derive(Debug, Clone)]
enum Places {
    /// One try in each square region this many cells across.
    Spacing(i64),
    Points(Vec<[i64; 2]>),
}

#[derive(Debug, Clone)]
enum Piece {
    Box {
        lo: [i64; 3],
        hi: [i64; 3],
        block: Block,
        hollow: bool,
    },
    Chest {
        at: [i64; 3],
        block: Block,
    },
}

#[derive(Debug)]
pub struct Rule {
    seed: u32,
    places: Places,
    chance: f64,
    priority: i64,
    height: Height,
    rotate: bool,
    /// Writes over terrain, or only into its air.
    replace: bool,
    pieces: Vec<Piece>,
    /// The pieces' box before turning, inclusive.
    lo: [i64; 3],
    hi: [i64; 3],
}

/// One placed structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub rule: usize,
    pub anchor: [i64; 3],
    /// Quarter turns about y.
    pub turn: u8,
    pub id: u64,
}

/// A chest a structure placed, and who owns it: the plan and the chest's
/// place among its pieces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chest {
    pub cell: [i32; 3],
    pub plan: u64,
    pub index: u16,
}

#[derive(Debug, Default)]
pub struct Structures {
    rules: Vec<Rule>,
    floors: Mutex<BTreeMap<(usize, i64, i64), Option<i64>>>,
}

fn cells(v: &Value, key: &str) -> Result<[i64; 3], String> {
    let a = v
        .get(key)
        .and_then(Value::as_array)
        .filter(|a| a.len() == 3)
        .ok_or_else(|| format!("{key} is [x, y, z]"))?;
    let mut out = [0; 3];
    for (o, c) in out.iter_mut().zip(a) {
        *o = c
            .as_i64()
            .filter(|c| c.abs() <= MAX_SIZE)
            .ok_or_else(|| format!("{key} is [x, y, z] in whole cells within {MAX_SIZE}"))?;
    }
    Ok(out)
}

fn pair(v: &Value, key: &str) -> Result<Option<(i64, i64)>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() == 2 => match (a[0].as_i64(), a[1].as_i64()) {
            (Some(lo), Some(hi)) if lo <= hi && lo.abs() <= MAX_COORD && hi.abs() <= MAX_COORD => {
                Ok(Some((lo, hi)))
            }
            _ => Err(format!("{key} is [low, high] in whole cells, low first")),
        },
        Some(_) => Err(format!("{key} is [low, high] in whole cells, low first")),
    }
}

/// `(x, z)` turned a quarter `turn` times about y.
fn turn(turn: u8, [x, z]: [i64; 2]) -> [i64; 2] {
    match turn % 4 {
        0 => [x, z],
        1 => [-z, x],
        2 => [-x, -z],
        _ => [z, -x],
    }
}

/// A box of local cells turned and moved to `anchor`, inclusive.
fn placed(anchor: [i64; 3], t: u8, lo: [i64; 3], hi: [i64; 3]) -> ([i64; 3], [i64; 3]) {
    let a = turn(t, [lo[0], lo[2]]);
    let b = turn(t, [hi[0], hi[2]]);
    (
        [
            anchor[0] + a[0].min(b[0]),
            anchor[1] + lo[1],
            anchor[2] + a[1].min(b[1]),
        ],
        [
            anchor[0] + a[0].max(b[0]),
            anchor[1] + hi[1],
            anchor[2] + a[1].max(b[1]),
        ],
    )
}

fn meets(a: ([i64; 3], [i64; 3]), b: ([i64; 3], [i64; 3])) -> bool {
    (0..3).all(|i| a.0[i] <= b.1[i] && b.0[i] <= a.1[i])
}

impl Rule {
    fn parse(
        v: &Value,
        seed: u32,
        block: &dyn Fn(&Value) -> Result<Block, String>,
    ) -> Result<Rule, String> {
        let places = match (v.get("spacing"), v.get("points")) {
            (Some(s), None) if !s.is_null() => {
                let s = s
                    .as_i64()
                    .filter(|s| (32..=4096).contains(s))
                    .ok_or("spacing is 32 to 4096 cells")?;
                Places::Spacing(s)
            }
            (None, Some(Value::Array(points))) => Places::Points(
                points
                    .iter()
                    .map(|p| {
                        match (
                            p.get(0).and_then(Value::as_i64),
                            p.get(1).and_then(Value::as_i64),
                        ) {
                            (Some(x), Some(z)) if x.abs() <= MAX_COORD && z.abs() <= MAX_COORD => {
                                Ok([x, z])
                            }
                            _ => Err("a point is [x, z] in whole cells".to_string()),
                        }
                    })
                    .collect::<Result<_, _>>()?,
            ),
            _ => return Err("give it a spacing or a list of points, not both".into()),
        };
        let height = match (pair(v, "y")?, pair(v, "floor")?) {
            (Some((lo, hi)), None) => Height::Fixed(lo, hi),
            (None, Some((lo, hi))) => {
                if hi - lo + 1 > MAX_PROBE {
                    return Err(format!("floor searches at most {MAX_PROBE} cells"));
                }
                Height::Floor(lo, hi)
            }
            _ => return Err("give it a y range or a floor range, not both".into()),
        };
        let chance = match v.get("chance") {
            None | Some(Value::Null) => 1.0,
            Some(c) => c
                .as_f64()
                .filter(|c| (0.0..=1.0).contains(c))
                .ok_or("chance is 0 to 1")?,
        };
        let priority = match v.get("priority") {
            None | Some(Value::Null) => 0,
            Some(p) => p.as_i64().ok_or("priority is a whole number")?,
        };
        let list = v
            .get("pieces")
            .and_then(Value::as_array)
            .filter(|l| (1..=MAX_PIECES).contains(&l.len()))
            .ok_or(format!("a structure has 1 to {MAX_PIECES} pieces"))?;
        let mut pieces = Vec::new();
        for (n, p) in list.iter().enumerate() {
            let piece = match p["type"].as_str() {
                Some("box") => {
                    let (a, b) = (cells(p, "from")?, cells(p, "to")?);
                    Piece::Box {
                        lo: [0, 1, 2].map(|i| a[i].min(b[i])),
                        hi: [0, 1, 2].map(|i| a[i].max(b[i])),
                        block: block(&p["material"])?,
                        hollow: p["hollow"].as_bool().unwrap_or(false),
                    }
                }
                Some("chest") => Piece::Chest {
                    at: cells(p, "at")?,
                    block: block(&p["material"])?,
                },
                Some(other) => return Err(format!("piece {}: no piece called {other}", n + 1)),
                None => return Err(format!("piece {}: a piece has a type", n + 1)),
            };
            pieces.push(piece);
        }
        let mut lo = [i64::MAX; 3];
        let mut hi = [i64::MIN; 3];
        for p in &pieces {
            let (a, b) = match p {
                Piece::Box { lo, hi, .. } => (*lo, *hi),
                Piece::Chest { at, .. } => (*at, *at),
            };
            for i in 0..3 {
                lo[i] = lo[i].min(a[i]);
                hi[i] = hi[i].max(b[i]);
            }
        }
        if (0..3).any(|i| hi[i] - lo[i] + 1 > MAX_SIZE) {
            return Err(format!(
                "its pieces span more than {MAX_SIZE} cells on one side: keep a structure within {MAX_SIZE}"
            ));
        }
        Ok(Rule {
            seed,
            places,
            chance,
            priority,
            height,
            rotate: v["rotate"].as_bool().unwrap_or(false),
            replace: v["replace"].as_bool().unwrap_or(true),
            pieces,
            lo,
            hi,
        })
    }

    /// How far a turned box can reach from its anchor across x and z.
    fn radius(&self) -> i64 {
        [self.lo[0], self.hi[0], self.lo[2], self.hi[2]]
            .iter()
            .map(|c| c.abs())
            .max()
            .unwrap_or(0)
    }

    /// The lowest and highest cell its plans can cover.
    fn span_y(&self) -> (i64, i64) {
        let (lo, hi) = match self.height {
            Height::Fixed(lo, hi) | Height::Floor(lo, hi) => (lo, hi),
        };
        // A floor plan stands one above its floor.
        let up = i64::from(matches!(self.height, Height::Floor(..)));
        (lo + up + self.lo[1], hi + up + self.hi[1])
    }

    /// Anchors in x and z with a box that can meet `lo..=hi`, and each
    /// one's roll.
    fn candidates(&self, lo: [i64; 2], hi: [i64; 2]) -> Vec<([i64; 2], u32)> {
        let r = self.radius();
        let roll = |x: i64, z: i64| hash(self.seed, x as i32, z as i32, 7);
        match &self.places {
            Places::Points(points) => points
                .iter()
                .filter(|[x, z]| {
                    lo[0] - r <= *x && *x <= hi[0] + r && lo[1] - r <= *z && *z <= hi[1] + r
                })
                .map(|[x, z]| ([*x, *z], roll(*x, *z)))
                .collect(),
            Places::Spacing(s) => {
                let mut out = Vec::new();
                for rx in (lo[0] - r).div_euclid(*s)..=(hi[0] + r).div_euclid(*s) {
                    for rz in (lo[1] - r).div_euclid(*s)..=(hi[1] + r).div_euclid(*s) {
                        let h = hash(self.seed, rx as i32, rz as i32, 3);
                        let x = rx * s + i64::from(h) % s;
                        let z = rz * s + i64::from(h.rotate_left(16)) % s;
                        out.push(([x, z], roll(x, z)));
                    }
                }
                out
            }
        }
    }
}

impl Structures {
    pub fn parse(
        list: &Value,
        seed: &dyn Fn(&Value) -> u32,
        block: &dyn Fn(&Value) -> Result<Block, String>,
    ) -> Result<Structures, String> {
        let list = list
            .as_array()
            .filter(|l| (1..=MAX_STRUCTURES).contains(&l.len()))
            .ok_or(format!("structures lists 1 to {MAX_STRUCTURES}"))?;
        let rules = list
            .iter()
            .enumerate()
            .map(|(n, v)| {
                let name = v["name"]
                    .as_str()
                    .map_or_else(|| format!("{}", n + 1), str::to_string);
                Rule::parse(v, seed(v), block).map_err(|e| format!("structure {name}: {e}"))
            })
            .collect::<Result<_, _>>()?;
        Ok(Structures {
            rules,
            floors: Mutex::default(),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }
}

impl Graph {
    /// One above the highest floor from `lo` to `hi` in a column, if any.
    fn floor_in(&self, rule: usize, x: i64, z: i64, lo: i64, hi: i64) -> Option<i64> {
        let key = (rule, x, z);
        if let Some(f) = self.structures.floors.lock().unwrap().get(&key) {
            return *f;
        }
        let (xi, zi) = (x as i32, z as i32);
        let plan = self.plan(xi, zi);
        let near = self.caves.near(xi, zi);
        let mut cache = Cache::new(self.d.len());
        let mut solid = |y: i64| {
            let p = [x as f64, y as f64, z as f64];
            self.owner(&plan, &near, p, &mut cache).0.is_some()
        };
        let mut above = solid(hi + 1);
        let mut found = None;
        for y in (lo..=hi).rev() {
            let here = solid(y);
            if here && !above {
                found = Some(y + 1);
                break;
            }
            above = here;
        }
        let mut floors = self.structures.floors.lock().unwrap();
        if floors.len() >= CACHED_FLOORS {
            floors.pop_first();
        }
        floors.insert(key, found);
        found
    }

    /// Every plan whose box meets the cells `lo..=hi`, winner first.
    pub(super) fn plans_in(&self, lo: [i64; 3], hi: [i64; 3]) -> Vec<Plan> {
        let mut plans = Vec::new();
        for (n, rule) in self.structures.rules.iter().enumerate() {
            let (ylo, yhi) = rule.span_y();
            if yhi < lo[1] || hi[1] < ylo {
                continue;
            }
            for ([x, z], roll) in rule.candidates([lo[0], lo[2]], [hi[0], hi[2]]) {
                if unit(roll) >= rule.chance {
                    continue;
                }
                let t = if rule.rotate {
                    (roll >> 8) as u8 % 4
                } else {
                    0
                };
                // The box across x and z first: it costs no terrain.
                let flat = placed([x, 0, z], t, rule.lo, rule.hi);
                if flat.1[0] < lo[0] || hi[0] < flat.0[0] || flat.1[2] < lo[2] || hi[2] < flat.0[2]
                {
                    continue;
                }
                let y = match rule.height {
                    Height::Fixed(a, b) => a + i64::from(roll >> 12) % (b - a + 1),
                    Height::Floor(a, b) => match self.floor_in(n, x, z, a, b) {
                        Some(y) => y,
                        None => continue,
                    },
                };
                let anchor = [x, y, z];
                let bounds = placed(anchor, t, rule.lo, rule.hi);
                let fits = (0..3).all(|i| {
                    (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&bounds.0[i])
                        && (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&bounds.1[i])
                });
                if !fits || !meets(bounds, (lo, hi)) {
                    continue;
                }
                let id = (u64::from(hash(rule.seed, x as i32, y as i32, z as i32)) << 32)
                    | u64::from(hash(rule.seed ^ 0x5bd1_e995, x as i32, y as i32, z as i32));
                plans.push(Plan {
                    rule: n,
                    anchor,
                    turn: t,
                    id,
                });
            }
        }
        let rules = &self.structures.rules;
        plans.sort_by(|a, b| {
            rules[b.rule]
                .priority
                .cmp(&rules[a.rule].priority)
                .then(a.rule.cmp(&b.rule))
                .then(a.anchor.cmp(&b.anchor))
                .then(a.id.cmp(&b.id))
        });
        plans
    }

    /// Whether any structure could put a cell in `lo..=hi`, without
    /// searching for floors: a `floor` structure counts over its whole range.
    pub(super) fn structures_may_reach(&self, lo: [i64; 3], hi: [i64; 3]) -> bool {
        self.structures.rules.iter().any(|rule| {
            let (ylo, yhi) = rule.span_y();
            if yhi < lo[1] || hi[1] < ylo {
                return false;
            }
            rule.candidates([lo[0], lo[2]], [hi[0], hi[2]])
                .into_iter()
                .any(|([x, z], roll)| {
                    if unit(roll) >= rule.chance {
                        return false;
                    }
                    let t = if rule.rotate {
                        (roll >> 8) as u8 % 4
                    } else {
                        0
                    };
                    let flat = placed([x, 0, z], t, rule.lo, rule.hi);
                    let flat = ([flat.0[0], ylo, flat.0[2]], [flat.1[0], yhi, flat.1[2]]);
                    meets(flat, (lo, hi))
                })
        })
    }

    /// Stamps every plan that meets the page at `origin` into `blocks`:
    /// one winner a cell, marked in `claimed`. Returns the chests it placed.
    pub(super) fn stamp_structures(
        &self,
        origin: [i32; 3],
        size: i32,
        blocks: &mut [Block],
        claimed: &mut [bool],
        index: &dyn Fn([i32; 3]) -> usize,
    ) -> Vec<Chest> {
        let lo = origin.map(i64::from);
        let hi = lo.map(|c| c + i64::from(size) - 1);
        let mut chests = Vec::new();
        for plan in self.plans_in(lo, hi) {
            let rule = &self.structures.rules[plan.rule];
            // Later pieces of one plan write over earlier ones, so a door
            // can open a wall.
            let mut mine: BTreeMap<[i64; 3], (Block, Option<u16>)> = BTreeMap::new();
            let mut chest_no = 0u16;
            for piece in &rule.pieces {
                match piece {
                    Piece::Box {
                        lo: a,
                        hi: b,
                        block,
                        hollow,
                    } => {
                        let (p0, p1) = placed(plan.anchor, plan.turn, *a, *b);
                        let c0 = [0, 1, 2].map(|i| p0[i].max(lo[i]));
                        let c1 = [0, 1, 2].map(|i| p1[i].min(hi[i]));
                        for x in c0[0]..=c1[0] {
                            for y in c0[1]..=c1[1] {
                                for z in c0[2]..=c1[2] {
                                    let c = [x, y, z];
                                    let wall = (0..3).any(|i| c[i] == p0[i] || c[i] == p1[i]);
                                    let b = if *hollow && !wall { 0 } else { *block };
                                    mine.insert(c, (b, None));
                                }
                            }
                        }
                    }
                    Piece::Chest { at, block } => {
                        let (c, _) = placed(plan.anchor, plan.turn, *at, *at);
                        if (0..3).all(|i| lo[i] <= c[i] && c[i] <= hi[i]) {
                            mine.insert(c, (*block, Some(chest_no)));
                        }
                        chest_no += 1;
                    }
                }
            }
            for (c, (block, chest)) in mine {
                let cell = c.map(|v| v as i32);
                let i = index([0, 1, 2].map(|a| cell[a] - origin[a]));
                if claimed[i] || (!rule.replace && blocks[i] != 0) {
                    continue;
                }
                blocks[i] = block;
                claimed[i] = true;
                if let Some(index) = chest.filter(|_| block != 0) {
                    chests.push(Chest {
                        cell,
                        plan: plan.id,
                        index,
                    });
                }
            }
        }
        chests
    }
}

#[cfg(test)]
mod tests {
    use super::super::{parse, tests::blocks};
    use super::*;
    use crate::grid::SECTION;
    use std::collections::BTreeSet;

    /// Flat ground whose top cell is at -3, a 96 by 48 by 96 dungeon below
    /// zero with two chests, and a vault of higher priority overlapping one
    /// of its rooms, with a chest on the dungeon's second chest cell.
    const DUNGEON: &str = r#"{
      "version": 2, "transition": 0,
      "climate": {"temperature": 0, "moisture": 0},
      "biomes": [{"name": "flat",
        "terrain": {"type": "less", "inputs": [{"type": "y"}, -2]},
        "materials": {"type": "solidity", "solid": "stone"}}],
      "structures": [
        {"name": "dungeon", "points": [[-160, 64]], "y": [-96, -96], "priority": 0,
         "pieces": [
           {"type": "box", "from": [0, 0, 0], "to": [95, 47, 95], "material": "stone", "hollow": true},
           {"type": "chest", "at": [10, 1, 10], "material": "wood"},
           {"type": "chest", "at": [50, 1, 50], "material": "wood"}]},
        {"name": "vault", "points": [[-120, 104]], "y": [-96, -96], "priority": 1,
         "pieces": [
           {"type": "box", "from": [0, 0, 0], "to": [20, 10, 20], "material": "basalt", "hollow": true},
           {"type": "chest", "at": [2, 1, 2], "material": "leaves"},
           {"type": "chest", "at": [10, 1, 10], "material": "leaves"}]}
      ]
    }"#;

    /// Every cell, and every chest with its owner.
    type Assembled = (BTreeMap<[i32; 3], Block>, BTreeSet<([i32; 3], u64, u16)>);

    /// The blocks and chests of every page in a box of pages, in the order given.
    fn assemble(g: &Graph, pages: &[[i32; 3]]) -> Assembled {
        let mut cells = BTreeMap::new();
        let mut chests = BTreeSet::new();
        for at in pages {
            let page = g.page(1, *at).unwrap();
            let o = page.origin();
            for x in 0..SECTION {
                for y in 0..SECTION {
                    for z in 0..SECTION {
                        cells.insert([o[0] + x, o[1] + y, o[2] + z], page.local([x, y, z]));
                    }
                }
            }
            for c in page.chests {
                chests.insert((c.cell, c.plan, c.index));
            }
        }
        (cells, chests)
    }

    fn dungeon_pages() -> Vec<[i32; 3]> {
        let mut pages = Vec::new();
        for x in -5..=-3 {
            for y in -3..=-2 {
                for z in 2..=4 {
                    pages.push([x, y, z]);
                }
            }
        }
        pages
    }

    #[test]
    fn a_dungeon_across_eighteen_pages_comes_out_whole_with_one_owner_a_chest() {
        let g = parse(DUNGEON, 1, &blocks).unwrap();
        let pages = dungeon_pages();
        assert_eq!(pages.len(), 18);
        let (cells, chests) = assemble(&g, &pages);
        let mut back = pages.clone();
        back.reverse();
        assert_eq!(assemble(&g, &back), (cells.clone(), chests.clone()));
        // Against the plan drawn by hand: the vault wins every cell it covers.
        let inside = |c: [i32; 3], lo: [i32; 3], hi: [i32; 3]| {
            (0..3).all(|i| lo[i] <= c[i] && c[i] <= hi[i])
        };
        let wall = |c: [i32; 3], lo: [i32; 3], hi: [i32; 3]| {
            (0..3).any(|i| c[i] == lo[i] || c[i] == hi[i])
        };
        let (dlo, dhi) = ([-160, -96, 64], [-65, -49, 159]);
        let (vlo, vhi) = ([-120, -96, 104], [-100, -86, 124]);
        for (c, b) in &cells {
            let want = if inside(*c, vlo, vhi) {
                match *c {
                    [-118, -95, 106] | [-110, -95, 114] => 6,
                    _ if wall(*c, vlo, vhi) => 9,
                    _ => 0,
                }
            } else if inside(*c, dlo, dhi) {
                match *c {
                    [-150, -95, 74] => 5,
                    _ if wall(*c, dlo, dhi) => 1,
                    _ => 0,
                }
            } else if c[1] < -2 {
                1
            } else {
                0
            };
            assert_eq!(*b, want, "{c:?}");
        }
        // Three chests: the dungeon's first, and both of the vault's. The
        // dungeon's second lost its cell to the vault.
        let plans = g.plans_in([-200, -200, 0], [0, 0, 200]);
        assert_eq!(plans.len(), 2);
        let (vault, dungeon) = (plans[0].id, plans[1].id);
        assert_eq!(g.structures.rules[plans[0].rule].priority, 1);
        let want: BTreeSet<_> = [
            ([-150, -95, 74], dungeon, 0),
            ([-118, -95, 106], vault, 0),
            ([-110, -95, 114], vault, 1),
        ]
        .into_iter()
        .collect();
        assert_eq!(chests, want);
        // Swap the priorities and the shared cell goes to the dungeon.
        let swapped = DUNGEON
            .replace(r#""priority": 0"#, r#""priority": 9"#)
            .replace(r#""priority": 1"#, r#""priority": 0"#);
        let g = parse(&swapped, 1, &blocks).unwrap();
        let (_, chests) = assemble(&g, &pages);
        assert!(chests.contains(&([-110, -95, 114], dungeon, 1)));
        assert!(
            !chests.iter().any(|c| c.0 == [-118, -95, 106]),
            "the dungeon's air wins there"
        );
    }

    /// Towers on the ground every 64 cells, turned at random, with posts
    /// on every floor cell around them.
    const TOWERS: &str = r#"{
      "version": 2, "transition": 0,
      "climate": {"temperature": 0, "moisture": 0},
      "biomes": [{"name": "flat",
        "terrain": {"type": "less", "inputs": [{"type": "y"}, -2]},
        "materials": {"type": "solidity", "solid": "stone"},
        "props": [{"positions": {"type": "grid", "spacing": 1}, "chance": 1,
                   "prop": {"type": "column", "material": "wood", "height": 2}}]}],
      "structures": [
        {"name": "tower", "spacing": 64, "floor": [-40, 40], "rotate": true, "seed": "towers",
         "pieces": [
           {"type": "box", "from": [-2, 0, -2], "to": [2, 20, 2], "material": "basalt", "hollow": true},
           {"type": "box", "from": [0, 1, -2], "to": [0, 2, -2], "material": "air"}]}
      ]
    }"#;

    #[test]
    fn towers_stand_on_the_floor_and_keep_props_out() {
        let g = parse(TOWERS, 1, &blocks).unwrap();
        let plans = g.plans_in([0, -64, 0], [255, 64, 255]);
        assert!(plans.len() >= 9, "{}", plans.len());
        let turns: BTreeSet<_> = plans.iter().map(|p| p.turn).collect();
        assert!(turns.len() > 1, "towers turn");
        for plan in plans.iter().take(4) {
            let [x, y, z] = plan.anchor.map(|c| c as i32);
            assert_eq!(y, -2, "one above the floor at -3");
            let get = |c: [i32; 3]| {
                g.page(1, c.map(|v| v.div_euclid(SECTION)))
                    .unwrap()
                    .get(c)
                    .unwrap()
            };
            // A corner of the wall, the hollow inside with no post in it,
            // and a post just outside.
            assert_eq!(get([x + 2, y + 5, z + 2]), 9);
            assert_eq!(get([x, y, z]), 9, "the tower's floor");
            assert_eq!(get([x, y + 1, z]), 0, "no post inside");
            assert_eq!(get([x + 3, y, z + 3]), 5, "a post outside");
            // The door: two cells of air in one wall, turned with the tower.
            let door = turn(plan.turn, [0, -2]);
            let at = [x + door[0] as i32, y + 1, z + door[1] as i32];
            assert_eq!(get(at), 0, "door");
            assert_eq!(get([at[0], y + 3, at[2]]), 9, "wall over the door");
        }
        // The sky proof doesn't search for floors, so over a tower it waits
        // until above the tallest tower the floor range allows: 40 + 1 + 20.
        let [x, _, z] = plans[0].anchor.map(|c| c as i32);
        assert_eq!(g.air_until([x, z], [x, z], 0, 1000), 0);
        assert_eq!(g.air_until([x, z], [x, z], 61, 1000), 61);
        assert_eq!(g.air_until([x, z], [x, z], 62, 1000), 1001);
    }

    #[test]
    fn bad_structures_say_what_is_wrong() {
        let with = |s: &str| {
            format!(
                r#"{{"version": 2, "transition": 0, "climate": {{"temperature": 0, "moisture": 0}},
                  "biomes": [{{"name": "a", "terrain": 0, "materials": "stone"}}],
                  "structures": [{s}]}}"#
            )
        };
        let err = |s: &str| parse(&with(s), 1, &blocks).unwrap_err();
        let piece = r#""pieces": [{"type": "box", "from": [0, 0, 0], "to": [1, 1, 1], "material": "stone"}]"#;
        assert!(
            err(&format!(r#"{{"name": "t", "y": [0, 0], {piece}}}"#))
                .contains("spacing or a list of points")
        );
        assert!(
            err(&format!(
                r#"{{"name": "t", "spacing": 8, "y": [0, 0], {piece}}}"#
            ))
            .contains("32 to 4096")
        );
        assert!(
            err(&format!(r#"{{"name": "t", "spacing": 64, {piece}}}"#))
                .contains("y range or a floor range")
        );
        assert!(
            err(&format!(
                r#"{{"name": "t", "spacing": 64, "floor": [0, 600], {piece}}}"#
            ))
            .contains("at most 512")
        );
        let wide = r#""pieces": [{"type": "box", "from": [-200, 0, 0], "to": [200, 1, 1], "material": "stone"}]"#;
        assert!(
            err(&format!(
                r#"{{"name": "t", "spacing": 64, "y": [0, 0], {wide}}}"#
            ))
            .contains("structure t: its pieces span")
        );
        let odd = r#""pieces": [{"type": "spiral"}]"#;
        assert!(
            err(&format!(
                r#"{{"name": "t", "spacing": 64, "y": [0, 0], {odd}}}"#
            ))
            .contains("no piece called spiral")
        );
        let v1 = r#"{"biome_map": 0, "biomes": [{"name": "a", "terrain": 0, "materials": "stone"}], "structures": []}"#;
        assert!(parse(v1, 1, &blocks).unwrap_err().contains("version 2"));
    }
}
