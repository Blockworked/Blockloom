//! Cave culling: a plugin describes which faces of each tile of its world
//! air joins, and the host draws only tiles a line of sight could reach.
//!
//! A line of sight moves away from the eye on every axis and crosses a tile
//! only between faces open cells join, so the search below never drops a
//! tile one could see. It can keep tiles no straight line reaches.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

/// Every pair of faces joined: open air, and any tile never described.
pub const OPEN: u16 = 0x7fff;
pub const MAX_CELLS: usize = 4096;

/// The bit for faces `a` and `b`, ordered -x, +x, -y, +y, -z, +z.
pub fn pair(a: usize, b: usize) -> u16 {
    let (a, b) = (a.min(b), a.max(b));
    let row = a * 5 - a * a.saturating_sub(1) / 2;
    1 << (row + b - a - 1)
}

/// Updates a plugin's tile masks. `reset` drops every mask first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CullCells {
    /// World position of tile 0's lowest corner.
    pub origin: [f32; 3],
    /// World size of one tile.
    pub tile: f32,
    #[serde(default)]
    pub reset: bool,
    /// `[x, y, z, mask]` per tile.
    #[serde(default)]
    pub cells: Vec<[i32; 4]>,
    /// Tiles no longer known, which count as open again.
    #[serde(default)]
    pub forget: Vec<[i32; 3]>,
}

impl CullCells {
    pub fn check(&self) -> Result<(), String> {
        if !(self.tile.is_finite() && self.tile > 0.0) || !self.origin.iter().all(|v| v.is_finite())
        {
            return Err("cull cells need a finite origin and a positive tile size".into());
        }
        if self.cells.len() + self.forget.len() > MAX_CELLS {
            return Err(format!("cull cells take at most {MAX_CELLS} tiles at once"));
        }
        if self
            .cells
            .iter()
            .any(|c| !(0..=i32::from(OPEN)).contains(&c[3]))
        {
            return Err("a cull cell mask must be 0 to 32767".into());
        }
        Ok(())
    }
}

/// One plugin's tile masks.
#[derive(Debug, Clone, Default)]
pub struct CaveMap {
    pub origin: [f32; 3],
    pub tile: f32,
    masks: HashMap<[i32; 3], u16>,
    bounds: Option<([i32; 3], [i32; 3])>,
}

const STEPS: [[i32; 3]; 6] = [
    [-1, 0, 0],
    [1, 0, 0],
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
];

impl CaveMap {
    pub fn apply(&mut self, set: &CullCells) {
        if set.reset || set.origin != self.origin || set.tile != self.tile {
            self.masks.clear();
        }
        self.origin = set.origin;
        self.tile = set.tile;
        for c in &set.forget {
            self.masks.remove(c);
        }
        for &[x, y, z, mask] in &set.cells {
            self.masks.insert([x, y, z], mask as u16);
        }
        self.bounds = None;
        for key in self.masks.keys() {
            let (lo, hi) = self.bounds.get_or_insert((*key, *key));
            for a in 0..3 {
                lo[a] = lo[a].min(key[a]);
                hi[a] = hi[a].max(key[a]);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.masks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.masks.is_empty()
    }

    /// The tile holding a world point.
    pub fn tile_of(&self, point: [f32; 3]) -> [i32; 3] {
        [0, 1, 2].map(|a| ((point[a] - self.origin[a]) / self.tile).floor() as i32)
    }

    fn mask(&self, key: [i32; 3]) -> u16 {
        self.masks.get(&key).copied().unwrap_or(OPEN)
    }

    /// The tiles a line of sight from `eye` may reach, or `None` when the
    /// eye is outside the described tiles, where nothing may be culled.
    pub fn reach(&self, eye: [i32; 3]) -> Option<HashSet<[i32; 3]>> {
        let (lo, hi) = self.bounds?;
        if (0..3).any(|a| eye[a] < lo[a] - 1 || eye[a] > hi[a] + 1) {
            return None;
        }
        let inside = |k: [i32; 3]| (0..3).all(|a| k[a] >= lo[a] - 1 && k[a] <= hi[a] + 1);
        // Faces each tile was entered through.
        let mut entered: HashMap<[i32; 3], u8> = HashMap::new();
        let mut queue = VecDeque::new();
        entered.insert(eye, 0);
        queue.push_back((eye, None::<usize>));
        while let Some((at, entry)) = queue.pop_front() {
            let mask = self.mask(at);
            for (face, step) in STEPS.iter().enumerate() {
                if entry.is_some_and(|e| e == face || mask & pair(e, face) == 0) {
                    continue;
                }
                let next = [0, 1, 2].map(|a| at[a] + step[a]);
                // A line of sight never turns back toward the eye.
                let axis = face / 2;
                if (next[axis] - eye[axis]).abs() <= (at[axis] - eye[axis]).abs() {
                    continue;
                }
                if !inside(next) {
                    continue;
                }
                let into = face ^ 1;
                let seen = entered.entry(next).or_insert(0);
                if *seen & (1 << into) != 0 {
                    continue;
                }
                *seen |= 1 << into;
                queue.push_back((next, Some(into)));
            }
        }
        Some(entered.into_keys().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(cells: &[([i32; 3], u16)]) -> CaveMap {
        let mut map = CaveMap::default();
        map.apply(&CullCells {
            origin: [0.0; 3],
            tile: 16.0,
            reset: true,
            cells: cells
                .iter()
                .map(|(k, m)| [k[0], k[1], k[2], i32::from(*m)])
                .collect(),
            forget: vec![],
        });
        map
    }

    #[test]
    fn pairs_take_fifteen_distinct_bits() {
        let mut seen = 0u16;
        for a in 0..6 {
            for b in a + 1..6 {
                assert_eq!(seen & pair(a, b), 0);
                assert_eq!(pair(a, b), pair(b, a));
                seen |= pair(a, b);
            }
        }
        assert_eq!(seen, OPEN);
    }

    #[test]
    fn a_wall_hides_what_lies_behind_it_and_a_hole_shows_it() {
        // A row of tiles along x: open, a wall, then open.
        let mut cells: Vec<_> = (0..5).map(|x| ([x, 0, 0], OPEN)).collect();
        cells[2].1 = 0;
        let map = map(&cells);
        let seen = map.reach([0, 0, 0]).unwrap();
        assert!(seen.contains(&[2, 0, 0]), "the wall itself is drawn");
        assert!(!seen.contains(&[3, 0, 0]) && !seen.contains(&[4, 0, 0]));
        // A tunnel through the wall from -x to +x opens the far side.
        cells[2].1 = pair(0, 1);
        let seen = super::tests::map(&cells).reach([0, 0, 0]).unwrap();
        assert!(seen.contains(&[4, 0, 0]));
    }

    #[test]
    fn sight_never_bends_back_toward_the_eye() {
        // A U: out along +x, up, then back along -x over the eye.
        let mut cells = vec![];
        for x in -1..=4 {
            for y in -1..=3 {
                cells.push(([x, y, 0], 0));
            }
        }
        let open = |cells: &mut Vec<([i32; 3], u16)>, k: [i32; 3], m: u16| {
            cells.iter_mut().find(|c| c.0 == k).unwrap().1 = m;
        };
        open(&mut cells, [1, 0, 0], pair(0, 1));
        open(&mut cells, [2, 0, 0], pair(0, 3));
        open(&mut cells, [2, 1, 0], pair(2, 3));
        open(&mut cells, [2, 2, 0], pair(2, 0));
        open(&mut cells, [1, 2, 0], pair(1, 0));
        open(&mut cells, [0, 2, 0], pair(1, 0));
        let seen = map(&cells).reach([0, 0, 0]).unwrap();
        assert!(seen.contains(&[2, 2, 0]));
        assert!(!seen.contains(&[1, 2, 0]), "{seen:?}");
    }

    #[test]
    fn an_eye_off_the_map_culls_nothing_and_forgotten_tiles_are_open() {
        let mut m = map(&[([0, 0, 0], 0), ([1, 0, 0], 0), ([2, 0, 0], OPEN)]);
        assert_eq!(m.reach([9, 0, 0]), None);
        assert!(!m.reach([0, 0, 0]).unwrap().contains(&[2, 0, 0]));
        m.apply(&CullCells {
            origin: [0.0; 3],
            tile: 16.0,
            reset: false,
            cells: vec![],
            forget: vec![[1, 0, 0]],
        });
        assert!(m.reach([0, 0, 0]).unwrap().contains(&[2, 0, 0]));
        assert_eq!(m.tile_of([-0.5, 15.9, 16.0]), [-1, 0, 1]);
    }
}
