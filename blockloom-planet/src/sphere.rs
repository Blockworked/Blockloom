//! Addresses on a ball: six faces of a cube, each cut in half both ways as
//! often as needed.
//!
//! A corner of a cell is named by whole numbers, and the direction it
//! stands for is worked out from those alone. Where two faces meet, both
//! write the same cube point, so they get the same direction to the bit and
//! with it the same ground.

use glam::DVec3;
use serde::{Deserialize, Serialize};

/// Cells along one side of a tile.
pub const CELLS: u32 = 32;
/// The finest level an address can name. A lattice coordinate still fits 32
/// bits there.
pub const MAX_LEVEL: u8 = 24;

/// Outward, along the face's x and along its y, for each face.
const AXES: [[[i64; 3]; 3]; 6] = [
    [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
    [[-1, 0, 0], [0, 0, 1], [0, 1, 0]],
    [[0, 1, 0], [0, 0, 1], [1, 0, 0]],
    [[0, -1, 0], [1, 0, 0], [0, 0, 1]],
    [[0, 0, 1], [1, 0, 0], [0, 1, 0]],
    [[0, 0, -1], [0, 1, 0], [1, 0, 0]],
];

/// One square of ground, [`CELLS`] cells a side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Tile {
    pub face: u8,
    pub level: u8,
    pub x: u32,
    pub y: u32,
}

/// The sides of a tile: low x, high x, low y, high y.
pub const SIDES: [[i64; 2]; 4] = [[-1, 0], [1, 0], [0, -1], [0, 1]];

/// How far a cube face's grid is pulled apart towards its corners, so cells
/// come out nearly the same size. Odd to the bit, and exactly one at one.
fn warp(steps: i64, of: i64) -> f64 {
    let a = steps.unsigned_abs();
    let pulled = if a == of.unsigned_abs() {
        1.0
    } else {
        libm::tan(a as f64 / of as f64 * std::f64::consts::FRAC_PI_4)
    };
    // Adding zero turns -0 into 0, which would be another bit pattern.
    (if steps < 0 { -pulled } else { pulled }) + 0.0
}

fn unwarp(t: f64) -> f64 {
    libm::atan(t) / std::f64::consts::FRAC_PI_4
}

/// The direction of a lattice point of `face`, `i` and `j` of `2^bits` steps
/// along it. Points just outside the face are fine.
pub fn corner(face: u8, bits: u8, i: i64, j: i64) -> DVec3 {
    let half = 1i64 << bits;
    let (a, b) = (warp(2 * i - half, half), warp(2 * j - half, half));
    let [n, u, v] = AXES[face as usize];
    let cube: [f64; 3] =
        std::array::from_fn(|k| n[k] as f64 + u[k] as f64 * a + v[k] as f64 * b + 0.0);
    unit(DVec3::from_array(cube))
}

/// Normalized with the same rounding on every computer.
pub fn unit(v: DVec3) -> DVec3 {
    let length = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
    DVec3::new(v.x / length, v.y / length, v.z / length)
}

/// The face a direction falls on and where, from -1 to 1 both ways.
pub fn chart(dir: DVec3) -> (u8, f64, f64) {
    let a = dir.abs();
    let face = if a.x >= a.y && a.x >= a.z {
        u8::from(dir.x < 0.0)
    } else if a.y >= a.z {
        2 + u8::from(dir.y < 0.0)
    } else {
        4 + u8::from(dir.z < 0.0)
    };
    let (x, y) = chart_on(face, dir);
    (face, x, y)
}

/// Where a direction is on one face's grid, even if it falls on another.
pub fn chart_on(face: u8, dir: DVec3) -> (f64, f64) {
    let [n, u, v] = AXES[face as usize].map(|a| DVec3::from_array(a.map(|c| c as f64)));
    let out = dir.dot(n).max(1e-9);
    (unwarp(dir.dot(u) / out), unwarp(dir.dot(v) / out))
}

impl Tile {
    pub const fn root(face: u8) -> Self {
        Self {
            face,
            level: 0,
            x: 0,
            y: 0,
        }
    }

    pub fn roots() -> [Self; 6] {
        std::array::from_fn(|face| Self::root(face as u8))
    }

    pub fn valid(&self) -> bool {
        self.face < 6
            && self.level <= MAX_LEVEL
            && self.x < 1 << self.level
            && self.y < 1 << self.level
    }

    /// The tile of `level` a direction is on.
    pub fn at(dir: DVec3, level: u8) -> Self {
        let (face, a, b) = chart(dir);
        let side = f64::from(1u32 << level);
        let pick = |t: f64| ((t + 1.0) * 0.5 * side).floor().clamp(0.0, side - 1.0) as u32;
        Self {
            face,
            level,
            x: pick(a),
            y: pick(b),
        }
    }

    pub fn parent(&self) -> Option<Self> {
        (self.level > 0).then(|| Self {
            level: self.level - 1,
            x: self.x / 2,
            y: self.y / 2,
            ..*self
        })
    }

    pub fn children(&self) -> [Self; 4] {
        std::array::from_fn(|i| Self {
            level: self.level + 1,
            x: self.x * 2 + (i as u32 & 1),
            y: self.y * 2 + (i as u32 >> 1),
            ..*self
        })
    }

    pub fn contains(&self, other: &Self) -> bool {
        self.face == other.face
            && other.level >= self.level
            && other.x >> (other.level - self.level) == self.x
            && other.y >> (other.level - self.level) == self.y
    }

    /// How many bits a lattice coordinate at this level has.
    pub fn bits(&self) -> u8 {
        self.level + CELLS.trailing_zeros() as u8
    }

    /// Direction of one of this tile's corners, `0..=CELLS` both ways.
    pub fn corner(&self, i: i64, j: i64) -> DVec3 {
        let cells = i64::from(CELLS);
        corner(
            self.face,
            self.bits(),
            i64::from(self.x) * cells + i,
            i64::from(self.y) * cells + j,
        )
    }

    pub fn middle(&self) -> DVec3 {
        let half = i64::from(CELLS) / 2;
        self.corner(half, half)
    }

    /// The tile of the same level next to this one, over the edge of the cube
    /// if need be. None past a corner of the cube, where only three meet.
    pub fn next(&self, step: [i64; 2]) -> Option<Self> {
        let side = 1i64 << self.level;
        let [x, y] = [i64::from(self.x) + step[0], i64::from(self.y) + step[1]];
        if (0..side).contains(&x) && (0..side).contains(&y) {
            return Some(Self {
                x: x as u32,
                y: y as u32,
                ..*self
            });
        }
        // The middle of the tile, in half tiles from the middle of the face.
        let mut c = [2 * x + 1 - side, 2 * y + 1 - side];
        let over = c.map(|v| (v.abs() - side).max(0));
        if over[0] > 0 && over[1] > 0 {
            return None;
        }
        c = c.map(|v| v.clamp(-side, side));
        let [n, u, v] = AXES[self.face as usize];
        // Past the edge the way on goes down the next face.
        let down = side - over[0] - over[1];
        let cube: [i64; 3] = std::array::from_fn(|k| n[k] * down + u[k] * c[0] + v[k] * c[1]);
        let face = if over == [0, 0] {
            self.face as usize
        } else {
            let axis = (0..3).find(|&k| cube[k].abs() == side)?;
            2 * axis + usize::from(cube[axis] < 0)
        };
        let [_, u, v] = AXES[face];
        let along = |a: [i64; 3]| (0..3).map(|k| a[k] * cube[k]).sum::<i64>();
        Some(Self {
            face: face as u8,
            level: self.level,
            x: ((along(u) + side - 1) / 2) as u32,
            y: ((along(v) + side - 1) / 2) as u32,
        })
    }

    /// Every tile of this level that touches this one, seven or eight.
    pub fn around(&self) -> Vec<Self> {
        let mut out = Vec::with_capacity(8);
        for y in -1..=1 {
            for x in -1..=1 {
                if (x, y) != (0, 0)
                    && let Some(tile) = self.next([x, y])
                    && tile != *self
                    && !out.contains(&tile)
                {
                    out.push(tile);
                }
            }
        }
        out
    }

    /// How far its farthest corner is from its middle, in radians, with a
    /// hair to spare.
    pub fn angle(&self) -> f64 {
        let middle = self.middle();
        let end = i64::from(CELLS);
        [(0, 0), (end, 0), (0, end), (end, end)]
            .into_iter()
            .map(|(i, j)| between(middle, self.corner(i, j)))
            .fold(0.0, f64::max)
            * (1.0 + 1e-9)
    }
}

/// The angle between two directions, good for tiny and for flat angles.
pub fn between(a: DVec3, b: DVec3) -> f64 {
    libm::atan2(a.cross(b).length(), a.dot(b))
}

/// Latitude and longitude in degrees. North is +Y, and longitude 0 is +Z,
/// growing towards +X.
pub fn lat_lon(dir: DVec3) -> [f64; 2] {
    let lat = libm::atan2(dir.y, (dir.x * dir.x + dir.z * dir.z).sqrt());
    [lat.to_degrees(), libm::atan2(dir.x, dir.z).to_degrees()]
}

pub fn from_lat_lon([lat, lon]: [f64; 2]) -> DVec3 {
    let (lat, lon) = (lat.to_radians(), lon.to_radians());
    let flat = libm::cos(lat);
    unit(DVec3::new(
        flat * libm::sin(lon),
        libm::sin(lat),
        flat * libm::cos(lon),
    ))
}

/// Two directions along the ground at `up`: east and north, or any fixed
/// pair right at a pole.
pub fn ground_axes(up: DVec3) -> (DVec3, DVec3) {
    let east = DVec3::Y.cross(up);
    let east = unit(if east.length_squared() < 1e-12 {
        DVec3::X - up * up.x
    } else {
        east
    });
    (east, unit(up.cross(east)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn bits(v: DVec3) -> [u64; 3] {
        v.to_array().map(f64::to_bits)
    }

    #[test]
    fn faces_look_outward() {
        for [n, u, v] in AXES {
            let [n, u, v] = [n, u, v].map(|a| DVec3::from_array(a.map(|c| c as f64)));
            assert_eq!(u.cross(v), n);
        }
    }

    #[test]
    fn a_shared_corner_is_one_direction_to_the_bit() {
        // Every lattice point of a level, named from every face it is on.
        for level in [0u8, 1, 3] {
            let n = i64::from(CELLS) << level;
            let bit = level + 5;
            let mut seen: HashMap<[i64; 3], [u64; 3]> = HashMap::new();
            let mut shared = 0;
            for face in 0..6u8 {
                let [out, u, v] = AXES[face as usize];
                for j in 0..=n {
                    for i in 0..=n {
                        if level == 3 && i != 0 && j != 0 && i != n && j != n {
                            continue;
                        }
                        let key: [i64; 3] = std::array::from_fn(|k| {
                            out[k] * n + u[k] * (2 * i - n) + v[k] * (2 * j - n)
                        });
                        let dir = bits(corner(face, bit, i, j));
                        if let Some(was) = seen.insert(key, dir) {
                            assert_eq!(was, dir, "{face} {i} {j}");
                            shared += 1;
                        }
                    }
                }
            }
            // Twelve edges of n - 1 points shared once, eight corners twice.
            assert_eq!(shared, 12 * (n - 1) + 16);
        }
    }

    #[test]
    fn a_finer_lattice_keeps_the_points_of_a_coarser_one() {
        for face in 0..6 {
            for (i, j) in [(0, 0), (3, 29), (16, 16), (32, 7)] {
                let coarse = corner(face, 5, i, j);
                let fine = corner(face, 29, i << 24, j << 24);
                assert_eq!(bits(coarse), bits(fine));
            }
        }
    }

    #[test]
    fn neighbours_share_an_edge_both_ways() {
        for level in 0..=3u8 {
            for face in 0..6 {
                for y in 0..1 << level {
                    for x in 0..1 << level {
                        let tile = Tile { face, level, x, y };
                        for side in SIDES {
                            let next = tile.next(side).unwrap();
                            assert!(next.valid());
                            assert!(SIDES.iter().any(|&s| next.next(s) == Some(tile)));
                            // Two corners in common.
                            let ring = |t: &Tile| {
                                [(0, 0), (32, 0), (0, 32), (32, 32)]
                                    .map(|(i, j)| bits(t.corner(i, j)))
                            };
                            let (a, b) = (ring(&tile), ring(&next));
                            assert_eq!(a.iter().filter(|c| b.contains(c)).count(), 2);
                        }
                        let many = tile.around().len();
                        let corner = level > 0
                            && (x == 0 || x == (1 << level) - 1)
                            && (y == 0 || y == (1 << level) - 1);
                        match (level, corner) {
                            (0, _) => assert_eq!(many, 4),
                            (1, _) | (_, true) => assert_eq!(many, 7),
                            _ => assert_eq!(many, 8),
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_direction_finds_its_tile() {
        for level in [0, 2, 7, 15] {
            for k in 0..500 {
                let t = f64::from(k);
                let dir = unit(DVec3::new(
                    libm::sin(t * 1.7),
                    libm::cos(t * 2.3),
                    libm::sin(t * 0.9 + 1.0),
                ));
                let tile = Tile::at(dir, level);
                assert!(tile.valid());
                assert!(between(tile.middle(), dir) <= tile.angle());
                assert_eq!(Tile::at(dir, level + 1).parent(), Some(tile));
            }
        }
    }

    #[test]
    fn cells_are_nearly_the_same_size_everywhere() {
        let tile = Tile::root(4);
        let side = |i, j| between(tile.corner(i, j), tile.corner(i + 1, j));
        let (mut low, mut high) = (f64::MAX, 0f64);
        for j in 0..=32 {
            for i in 0..32 {
                low = low.min(side(i, j));
                high = high.max(side(i, j));
            }
        }
        assert!(high / low < 1.45, "{}", high / low);
    }

    #[test]
    fn places_by_latitude_come_back() {
        for (lat, lon) in [(0.0, 0.0), (89.9, 30.0), (-45.0, -120.0), (12.0, 179.0)] {
            let [a, b] = lat_lon(from_lat_lon([lat, lon]));
            assert!((a - lat).abs() < 1e-9 && (b - lon).abs() < 1e-7);
        }
        assert_eq!(from_lat_lon([90.0, 0.0]).y, 1.0);
        for up in [
            DVec3::Y,
            DVec3::NEG_Y,
            DVec3::X,
            unit(DVec3::new(1e-9, 1.0, 0.0)),
        ] {
            let (e, n) = ground_axes(up);
            assert!(e.dot(up).abs() < 1e-9 && n.dot(up).abs() < 1e-9 && e.dot(n).abs() < 1e-9);
        }
    }
}
