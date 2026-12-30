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

use super::cubic::Canvas;
use super::prefab::Pick;
use super::{Builder, Cache, Graph, hash, unit};
use crate::Matter;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;

mod budget;
pub(super) mod report;

const MAX_STRUCTURES: usize = 8;
/// The most cells a structure spans on each axis.
pub const MAX_SIZE: i64 = 256;
const MAX_PIECES: usize = 64;
/// The most cells a `floor` structure searches for ground.
const MAX_PROBE: i64 = 512;
/// Authored places stay this far inside the 32-bit range.
pub(super) const MAX_COORD: i64 = 1 << 24;
/// Floors found for `floor` structures, kept so pages don't search again.
const CACHED_FLOORS: usize = 4096;

/// Ranges counted from the anchor's own height: 0, or its position's y.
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
    /// A positions tree, each point at its own height.
    Tree(usize),
}

#[derive(Debug, Clone)]
enum Piece {
    Box {
        lo: [i64; 3],
        hi: [i64; 3],
        block: Matter,
        hollow: bool,
    },
    Chest {
        at: [i64; 3],
        block: Matter,
    },
    /// Hand-built blocks, with the prefab anchor at `at`.
    Prefab {
        at: [i64; 3],
        pick: Pick,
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
    /// How far around it the ground is levelled, for land that isn't cubes.
    bed: Option<f64>,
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

/// The floor found under each plan of a structure, if it has one.
type Floors = BTreeMap<(usize, [i64; 3]), Option<i64>>;

/// A hand-built piece of one placed structure.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub file: String,
    /// Where its own anchor goes.
    pub at: [i64; 3],
    /// Quarter turns about y, the way [`crate::turn_cell`] turns.
    pub turns: u8,
}

/// What a world without cells needs to know of a placed structure.
#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    pub built: Vec<Built>,
    /// Pieces made of cells, which it can't have.
    pub cells: usize,
    /// The box it stands in, inclusive.
    pub lo: [i64; 3],
    pub hi: [i64; 3],
    pub bed: Option<f64>,
    /// It stands on whatever ground is there, one above its anchor's floor.
    pub grounded: bool,
}

#[derive(Debug, Default)]
pub struct Structures {
    rules: Vec<Rule>,
    floors: Mutex<Floors>,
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
            .filter(|c| (-MAX_SIZE..=MAX_SIZE).contains(c))
            .ok_or_else(|| format!("{key} is [x, y, z] in whole cells within {MAX_SIZE}"))?;
    }
    Ok(out)
}

fn pair(v: &Value, key: &str) -> Result<Option<(i64, i64)>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() == 2 => match (a[0].as_i64(), a[1].as_i64()) {
            (Some(lo), Some(hi)) if lo <= hi && lo >= -MAX_COORD && hi <= MAX_COORD => {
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
    fn parse(v: &Value, b: &mut Builder) -> Result<Rule, String> {
        let seed = b.seed_of(v);
        let tree = v.get("positions").filter(|p| !p.is_null());
        let places = match (v.get("spacing"), v.get("points")) {
            (None, None) if tree.is_some() => Places::Tree(b.positions(&v["positions"])?),
            _ if tree.is_some() => {
                return Err("give it positions, a spacing or a list of points, only one".into());
            }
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
                            (Some(x), Some(z))
                                if (-MAX_COORD..=MAX_COORD).contains(&x)
                                    && (-MAX_COORD..=MAX_COORD).contains(&z) =>
                            {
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
            // A position already has a height.
            (None, None) if tree.is_some() => Height::Fixed(0, 0),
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
        let rotate = v["rotate"].as_bool().unwrap_or(false);
        let mut pieces = Vec::new();
        for (n, p) in list.iter().enumerate() {
            let piece = match p["type"].as_str() {
                Some("box") => {
                    let (from, to) = (cells(p, "from")?, cells(p, "to")?);
                    Piece::Box {
                        lo: [0, 1, 2].map(|i| from[i].min(to[i])),
                        hi: [0, 1, 2].map(|i| from[i].max(to[i])),
                        block: b.block(&p["material"])?,
                        hollow: p["hollow"].as_bool().unwrap_or(false),
                    }
                }
                Some("chest") => Piece::Chest {
                    at: cells(p, "at")?,
                    block: b.block(&p["material"])?,
                },
                Some("prefab") => Piece::Prefab {
                    at: match p.get("at") {
                        None | Some(Value::Null) => [0; 3],
                        Some(_) => cells(p, "at")?,
                    },
                    pick: b.prefab(p, rotate)?,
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
                Piece::Prefab { at, pick } => {
                    let (lo, hi) = pick.bounds();
                    (
                        [0, 1, 2].map(|i| at[i] + i64::from(lo[i])),
                        [0, 1, 2].map(|i| at[i] + i64::from(hi[i])),
                    )
                }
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
        let bed = match v.get("bed") {
            None | Some(Value::Null) => None,
            Some(b) => Some(
                b.as_f64()
                    .filter(|b| (0.0..=64.0).contains(b))
                    .ok_or("bed is 0 to 64 cells of ground levelled around it")?,
            ),
        };
        Ok(Rule {
            seed,
            bed,
            places,
            chance,
            priority,
            height,
            rotate,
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

    /// The lowest and highest cell a plan can cover, from its anchor's
    /// own height.
    fn span_y(&self) -> (i64, i64) {
        let (lo, hi) = match self.height {
            Height::Fixed(lo, hi) | Height::Floor(lo, hi) => (lo, hi),
        };
        // A floor plan stands one above its floor.
        let up = i64::from(matches!(self.height, Height::Floor(..)));
        (lo + up + self.lo[1], hi + up + self.hi[1])
    }

    fn turn(&self, roll: u32) -> u8 {
        if self.rotate {
            (roll >> 8) as u8 % 4
        } else {
            0
        }
    }

    /// Anchors with a plan that can meet `lo..=hi`, and each one's roll.
    /// A `floor` plan counts over its whole range.
    fn candidates(&self, g: &Graph, lo: [i64; 3], hi: [i64; 3]) -> Vec<([i64; 3], u32)> {
        let r = self.radius();
        let (ylo, yhi) = self.span_y();
        let (ground, sky) = match &self.places {
            Places::Tree(q) => g.positions_y(*q),
            _ => (0, 0),
        };
        if sky + yhi < lo[1] || hi[1] < ground + ylo {
            return Vec::new();
        }
        let roll = |x: i64, z: i64| hash(self.seed, x as i32, z as i32, 7);
        let mut out: Vec<([i64; 3], u32)> = match &self.places {
            Places::Points(points) => points
                .iter()
                .filter(|[x, z]| {
                    lo[0] - r <= *x && *x <= hi[0] + r && lo[2] - r <= *z && *z <= hi[2] + r
                })
                .map(|[x, z]| ([*x, 0, *z], roll(*x, *z)))
                .collect(),
            Places::Spacing(s) => {
                let mut out = Vec::new();
                for rx in (lo[0] - r).div_euclid(*s)..=(hi[0] + r).div_euclid(*s) {
                    for rz in (lo[2] - r).div_euclid(*s)..=(hi[2] + r).div_euclid(*s) {
                        let h = hash(self.seed, rx as i32, rz as i32, 3);
                        let x = rx * s + i64::from(h) % s;
                        let z = rz * s + i64::from(h.rotate_left(16)) % s;
                        out.push(([x, 0, z], roll(x, z)));
                    }
                }
                out
            }
            Places::Tree(q) => {
                let edge = |v: i64| v.clamp(-MAX_COORD, MAX_COORD) as i32;
                g.positions(
                    *q,
                    [edge(lo[0] - r), edge(lo[2] - r)],
                    [edge(hi[0] + r), edge(hi[2] + r)],
                )
                .into_iter()
                .map(|p| {
                    let p = p.map(i64::from);
                    (
                        p,
                        roll(p[0], p[2]) ^ (p[1] as u32).wrapping_mul(0x9e37_79b9),
                    )
                })
                .collect()
            }
        };
        out.retain(|(at, roll)| {
            if unit(*roll) >= self.chance {
                return false;
            }
            let (a, b) = placed(*at, self.turn(*roll), self.lo, self.hi);
            meets(
                ([a[0], at[1] + ylo, a[2]], [b[0], at[1] + yhi, b[2]]),
                (lo, hi),
            )
        });
        out
    }
}

impl Structures {
    pub(super) fn count(&self) -> usize {
        self.rules.len()
    }

    pub(super) fn parse(list: &Value, b: &mut Builder) -> Result<Structures, String> {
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
                Rule::parse(v, b).map_err(|e| format!("structure {name}: {e}"))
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
        let key = (rule, [x, lo, z]);
        if let Some(f) = self.structures.floors.lock().unwrap().get(&key) {
            return *f;
        }
        let (xi, zi) = (x as i32, z as i32);
        let plan = self.plan(xi, zi);
        let near = self.near(xi, zi);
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
    pub fn plans_in(&self, lo: [i64; 3], hi: [i64; 3]) -> Vec<Plan> {
        let mut plans = Vec::new();
        for (n, rule) in self.structures.rules.iter().enumerate() {
            for ([x, base, z], roll) in rule.candidates(self, lo, hi) {
                let t = rule.turn(roll);
                let y = match rule.height {
                    Height::Fixed(a, b) => base + a + i64::from(roll >> 12) % (b - a + 1),
                    Height::Floor(a, b) => match self.floor_in(n, x, z, base + a, base + b) {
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

    /// What stands at one of its plans, piece by piece.
    pub fn site(&self, plan: &Plan) -> Site {
        let rule = &self.structures.rules[plan.rule];
        let mut built = Vec::new();
        for piece in &rule.pieces {
            if let Piece::Prefab { at, pick } = piece {
                let (at, _) = placed(plan.anchor, plan.turn, *at, *at);
                let (file, turns) = pick.chosen(plan.id as u32, plan.turn);
                built.push(Built {
                    file: file.to_string(),
                    at,
                    turns,
                });
            }
        }
        let (lo, hi) = placed(plan.anchor, plan.turn, rule.lo, rule.hi);
        Site {
            cells: rule.pieces.len() - built.len(),
            built,
            lo,
            hi,
            bed: rule.bed,
            grounded: matches!(rule.height, Height::Floor(..)),
        }
    }

    /// Whether any structure asks for ground to be levelled.
    pub fn levels_ground(&self) -> bool {
        self.structures.rules.iter().any(|r| r.bed.is_some())
    }

    /// The heights structures could fill in `lo..=hi`, without searching
    /// for floors: a `floor` structure counts over its whole range.
    pub(super) fn structure_spans(&self, lo: [i64; 3], hi: [i64; 3]) -> Vec<(i64, i64)> {
        let mut out = Vec::new();
        for rule in &self.structures.rules {
            let (from, to) = rule.span_y();
            let at = rule.candidates(self, lo, hi).into_iter();
            out.extend(at.map(|([_, y, _], _)| (y + from, y + to)));
        }
        out
    }

    /// Stamps every plan that meets the canvas: one winner a cell, claimed
    /// so props keep out. Returns the chests it placed.
    pub fn stamp_structures(&self, canvas: &mut Canvas) -> Vec<Chest> {
        if let Some(inspection) = &self.inspection {
            let mut report = inspection.lock().unwrap();
            if report.start_page(canvas.bounds()) {
                return self.stamp_with(canvas, |plan, cell, block, accepted| {
                    report.record(plan, cell, block, accepted);
                });
            }
        }
        self.stamp_with(canvas, |_, _, _, _| {})
    }

    fn stamp_with(
        &self,
        canvas: &mut Canvas,
        mut note: impl FnMut(Plan, [i32; 3], Matter, bool),
    ) -> Vec<Chest> {
        let (lo, hi) = canvas.bounds();
        let (lo, hi) = (lo.map(i64::from), hi.map(i64::from));
        let mut chests = Vec::new();
        for plan in self.plans_in(lo, hi) {
            let rule = &self.structures.rules[plan.rule];
            let mut mine = Vec::new();
            let mut chest_no = rule
                .pieces
                .iter()
                .filter(|p| matches!(p, Piece::Chest { .. }))
                .count() as u16;
            // Later pieces of one plan write over earlier ones, so a door
            // can open a wall: last first, and a cell takes its first write.
            for piece in rule.pieces.iter().rev() {
                match piece {
                    Piece::Box {
                        lo: a,
                        hi: b,
                        block,
                        hollow,
                    } => {
                        let (p0, p1) = placed(plan.anchor, plan.turn, *a, *b);
                        canvas.each(p0, p1, |canvas, cell| {
                            let c = cell.map(i64::from);
                            let wall = (0..3).any(|i| c[i] == p0[i] || c[i] == p1[i]);
                            let block = if *hollow && !wall { 0 } else { *block };
                            let accepted = canvas.claim(cell, block, rule.replace);
                            note(plan, cell, block, accepted);
                        });
                    }
                    Piece::Chest { at, block } => {
                        chest_no -= 1;
                        let (c, _) = placed(plan.anchor, plan.turn, *at, *at);
                        let cell = c.map(|v| v as i32);
                        let accepted = canvas.claim(cell, *block, rule.replace);
                        note(plan, cell, *block, accepted);
                        if accepted && *block != 0 {
                            mine.push(Chest {
                                cell,
                                plan: plan.id,
                                index: chest_no,
                            });
                        }
                    }
                    Piece::Prefab { at, pick } => {
                        let (origin, _) = placed(plan.anchor, plan.turn, *at, *at);
                        for (c, block) in pick.cells(plan.id as u32, plan.turn) {
                            let cell = [0, 1, 2].map(|i| (origin[i] + i64::from(c[i])) as i32);
                            let accepted = canvas.claim(cell, block, rule.replace);
                            note(plan, cell, block, accepted);
                        }
                    }
                }
            }
            mine.sort_by_key(|c| c.cell);
            chests.extend(mine);
        }
        chests
    }
}

#[cfg(test)]
mod tests {
    use super::super::{parse, tests::blocks};
    use super::*;
    use crate::SIDE;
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
    type Assembled = (BTreeMap<[i32; 3], Matter>, BTreeSet<([i32; 3], u64, u16)>);

    /// The blocks and chests of every page in a box of pages, in the order given.
    fn assemble(g: &Graph, pages: &[[i32; 3]]) -> Assembled {
        let mut cells = BTreeMap::new();
        let mut chests = BTreeSet::new();
        for at in pages {
            let page = g.page(1, *at).unwrap();
            let o = page.origin();
            for x in 0..SIDE {
                for y in 0..SIDE {
                    for z in 0..SIDE {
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
                g.page(1, c.map(|v| v.div_euclid(SIDE)))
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
