//! Where on a ball an event is: strokes laid on the surface, each a line of
//! points with a width. One point is a round spot, a few make a crack and many
//! make a painted patch. [`Region::near`] is the one answer to "how far is
//! this from the edge", and everything else is made from it: the patches the
//! light is added up over ([`Region::patches`]) and the picture the shader
//! reads ([`Region::picture`]).

use super::{GlowEvent, Stroke};
use glam::DVec3;
use std::f64::consts::{PI, TAU};

/// Towards a place on a ball, in the ball's own frame: latitude north of its
/// middle and longitude east, the way it turns, both in degrees. 0, 0 is its
/// front (-Z), and east of there is -X.
pub fn place(at: [f32; 2]) -> DVec3 {
    let (sin, cos) = f64::from(at[0]).to_radians().sin_cos();
    let (east, front) = f64::from(at[1]).to_radians().sin_cos();
    DVec3::new(-cos * east, sin, -cos * front)
}

/// The latitude and longitude of a direction: [`place`] back again.
pub fn whereabouts(to: DVec3) -> [f32; 2] {
    let to = to.normalize_or(DVec3::NEG_Z);
    let lat = to.y.clamp(-1.0, 1.0).asin();
    let lon = (-to.x).atan2(-to.z);
    [lat.to_degrees() as f32, lon.to_degrees() as f32]
}

/// Radians between two directions, exact for near ones too.
fn apart(a: DVec3, b: DVec3) -> f64 {
    2.0 * ((a - b).length() * 0.5).min(1.0).asin()
}

/// How a direction lies to a region's edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Near {
    /// Radians past the edge, below 0 inside.
    pub edge: f64,
    /// Radians from the middle of the stroke there to its edge.
    pub width: f64,
}

impl Near {
    const NOWHERE: Self = Self {
        edge: PI,
        width: 1.0,
    };

    /// 0 in the middle of a stroke, 1 at its edge.
    pub fn x(&self) -> f64 {
        (1.0 + self.edge / self.width).max(0.0)
    }
}

/// A stroke as the sum sees it.
#[derive(Debug, Clone)]
struct Line {
    points: Vec<DVec3>,
    /// How far along each point is, 0 to 1.
    along: Vec<f64>,
    width: f64,
    taper: f64,
    erase: bool,
}

impl Line {
    fn of(stroke: &Stroke) -> Option<Self> {
        let mut points: Vec<DVec3> = stroke.points.iter().map(|p| place(*p)).collect();
        points.dedup_by(|a, b| apart(*a, *b) < 1e-7);
        if points.is_empty() {
            return None;
        }
        let mut along = vec![0.0];
        for pair in points.windows(2) {
            along.push(along[along.len() - 1] + apart(pair[0], pair[1]));
        }
        let long = along[along.len() - 1].max(1e-12);
        along.iter_mut().for_each(|s| *s /= long);
        Some(Self {
            width: f64::from(stroke.width).to_radians().max(1e-4),
            taper: if points.len() > 1 {
                f64::from(stroke.taper)
            } else {
                0.0
            },
            erase: stroke.erase,
            points,
            along,
        })
    }

    /// Radians to the line, and the width there.
    fn to(&self, at: DVec3) -> (f64, f64) {
        let (mut best, mut along) = (apart(at, self.points[0]), 0.0);
        for i in 1..self.points.len() {
            let (a, b) = (self.points[i - 1], self.points[i]);
            let long = apart(a, b);
            let axis = a.cross(b).normalize_or_zero();
            // How far along the arc the nearest point of its circle lies.
            let t = if axis == DVec3::ZERO {
                0.0
            } else {
                at.dot(axis.cross(a)).atan2(at.dot(a)) / long
            };
            let (off, t) = if (0.0..=1.0).contains(&t) {
                (at.dot(axis).clamp(-1.0, 1.0).asin().abs(), t)
            } else {
                let (to_a, to_b) = (apart(at, a), apart(at, b));
                if to_a < to_b {
                    (to_a, 0.0)
                } else {
                    (to_b, 1.0)
                }
            };
            if off < best {
                best = off;
                along = self.along[i - 1] + (self.along[i] - self.along[i - 1]) * t;
            }
        }
        let out = (2.0 * along - 1.0).abs();
        (best, self.width * (1.0 - self.taper * out * out))
    }
}

/// An event's place on the ball, ready to be asked about.
#[derive(Debug, Clone)]
pub struct Region {
    lines: Vec<Line>,
    ragged: f64,
    /// Bumps round the ball a radian.
    pitch: f64,
    falloff: f64,
    /// Towards its middle.
    pub middle: DVec3,
    /// Radians from there that hold all of it.
    pub reach: f64,
    /// Its narrowest stroke's half width.
    pub thin: f64,
}

/// A piece of a glowing region: which way it faces, and how much it gives off,
/// in steradians of the ball at full glow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Patch {
    pub normal: DVec3,
    pub weight: f64,
}

/// The most that bumps move an edge, as a share of the width for a fully
/// ragged one.
const ROUGHEST: f64 = 0.85;

/// Rings a plain round spot is cut in, and pieces round each.
const RINGS: usize = 32;
const PIECES: usize = 64;

/// Patches any other region is cut in, about: enough for the sum to hold a half a
/// percent at the limb.
const PATCHES: usize = 1500;
const MOST: usize = 12_000;

/// A cell of a cube laid round the ball.
#[derive(Clone, Copy)]
struct Cell {
    face: usize,
    u: f64,
    v: f64,
    size: f64,
}

impl Cell {
    fn corner(&self, du: f64, dv: f64) -> DVec3 {
        // Even angles rather than even lengths, for cells much of a size.
        let bend = |t: f64| (t * PI / 4.0).tan();
        let (u, v) = (bend(self.u + du * self.size), bend(self.v + dv * self.size));
        match self.face {
            0 => DVec3::new(1.0, v, -u),
            1 => DVec3::new(-1.0, v, u),
            2 => DVec3::new(u, 1.0, -v),
            3 => DVec3::new(u, -1.0, v),
            4 => DVec3::new(u, v, 1.0),
            _ => DVec3::new(-u, v, -1.0),
        }
        .normalize()
    }

    fn quarters(self) -> [Cell; 4] {
        let size = self.size / 2.0;
        [(0.0, 0.0), (size, 0.0), (0.0, size), (size, size)].map(|(u, v)| Cell {
            u: self.u + u,
            v: self.v + v,
            size,
            ..self
        })
    }

    /// Steradians, as two triangles.
    fn area(&self) -> f64 {
        let [a, b, c, d] =
            [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(u, v)| self.corner(u, v));
        let half = |a: DVec3, b: DVec3, c: DVec3| {
            let up = a.dot(b.cross(c)).abs();
            2.0 * up.atan2(1.0 + a.dot(b) + b.dot(c) + c.dot(a))
        };
        half(a, b, c) + half(a, c, d)
    }
}

impl Region {
    pub fn of(event: &GlowEvent) -> Self {
        let lines: Vec<Line> = event.strokes.iter().filter_map(Line::of).collect();
        let laid = || lines.iter().filter(|line| !line.erase);
        let thin = laid().map(|l| l.width).fold(f64::MAX, f64::min);
        let thin = if thin == f64::MAX { 1.0 } else { thin };
        let sum: DVec3 = laid().flat_map(|l| &l.points).sum();
        let first = laid().flat_map(|l| &l.points).next();
        let middle = sum.normalize_or(first.copied().unwrap_or(DVec3::NEG_Z));
        let ragged = f64::from(event.ragged);
        let wide = |line: &Line| line.width * (1.0 + ROUGHEST * ragged);
        let reach = laid()
            .flat_map(|l| l.points.iter().map(move |p| (l, *p)))
            // A line between two points can bulge past both.
            .chain(laid().flat_map(|l| {
                l.points.windows(2).flat_map(move |pair| {
                    (1..8).map(move |i| {
                        let between = pair[0].lerp(pair[1], f64::from(i) / 8.0);
                        (l, between.normalize_or(pair[0]))
                    })
                })
            }))
            .map(|(l, p)| (apart(middle, p) + wide(l)).min(PI))
            .fold(0.0, f64::max);
        Self {
            ragged,
            pitch: 1.3 / thin,
            falloff: f64::from(event.falloff),
            lines,
            middle,
            reach,
            thin,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|line| line.erase)
    }

    /// How a direction in the ball's own frame lies to the region.
    pub fn near(&self, at: DVec3) -> Near {
        let mut near = Near::NOWHERE;
        let rough = if self.ragged > 0.0 {
            // Two sizes of bumps, the same ones for everybody who asks.
            let big = noise(at * self.pitch) - 0.5;
            let small = noise(at * self.pitch * 2.7 + DVec3::splat(17.3)) - 0.5;
            1.0 + self.ragged * (1.1 * big + 0.6 * small)
        } else {
            1.0
        };
        for line in &self.lines {
            let (off, width) = line.to(at);
            let width = (width * rough).max(1e-5);
            if line.erase {
                near.edge = near.edge.max(width - off);
            } else if off - width < near.edge {
                near = Near {
                    edge: off - width,
                    width,
                };
            }
        }
        near
    }

    /// The share of the full glow given off in a direction. The shader draws
    /// the same curve.
    pub fn glow(&self, near: Near) -> f64 {
        if near.edge > 0.0 {
            return 0.0;
        }
        let x = near.x();
        1.0 - self.falloff * x * x
    }

    /// The region cut in pieces small enough to add up.
    pub fn patches(&self) -> Vec<Patch> {
        if self.is_empty() {
            return Vec::new();
        }
        if let Some(round) = self.round() {
            return round;
        }
        let keep = |cell: &Cell| {
            let middle = cell.corner(0.5, 0.5);
            let round = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
                .map(|(u, v)| apart(middle, cell.corner(u, v)))
                .into_iter()
                .fold(0.0, f64::max);
            // Bumps make the edge come nearer faster than one walks.
            self.near(middle).edge <= round * (1.0 + 2.0 * self.ragged)
        };
        let mut cells: Vec<Cell> = Vec::new();
        for face in 0..6 {
            for i in 0..16 {
                for k in 0..16 {
                    let at = |n: i32| f64::from(n) / 8.0 - 1.0;
                    cells.push(Cell {
                        face,
                        u: at(i),
                        v: at(k),
                        size: 0.125,
                    });
                }
            }
        }
        cells.retain(keep);
        // A cell is `size` of a right angle across.
        let wide = |size: f64| size * PI / 4.0;
        while let Some(cell) = cells.first()
            && (cells.len() < PATCHES || wide(cell.size) > self.thin * 0.8)
            && cells.len() * 2 < MOST
            && cell.size > 1e-5
        {
            cells = cells.iter().flat_map(|cell| cell.quarters()).collect();
            cells.retain(keep);
        }
        let (mut out, mut corners) = (Vec::with_capacity(cells.len()), Vec::new());
        for cell in &cells {
            let normal = cell.corner(0.5, 0.5);
            let near = self.near(normal);
            // What of the cell lies inside, by how the edge crosses it.
            let inside = (0.5 - near.edge / wide(cell.size)).clamp(0.0, 1.0);
            let x = near.x().min(1.0);
            let weight = cell.area() * inside * (1.0 - self.falloff * x * x);
            if weight > 0.0 {
                match self.inside(normal) {
                    Some(normal) => out.push(Patch { normal, weight }),
                    None => corners.push(Patch { normal, weight }),
                }
            }
        }
        // What is left in a sharp corner goes to the patch beside it.
        for corner in corners {
            let beside = (out.iter_mut()).max_by(|a, b| {
                (a.normal.dot(corner.normal)).total_cmp(&b.normal.dot(corner.normal))
            });
            if let Some(beside) = beside {
                beside.weight += corner.weight;
            }
        }
        out
    }

    /// The nearest place inside for one in or just out of it, so that nothing
    /// glows past the edge, even by half a cell.
    fn inside(&self, mut at: DVec3) -> Option<DVec3> {
        let step = 1e-4;
        for _ in 0..6 {
            let edge = self.near(at).edge;
            if edge <= 0.0 {
                return Some(at);
            }
            let side = at.any_orthonormal_vector();
            let up = at.cross(side);
            let slope = |way: DVec3| {
                let off = |by: f64| self.near((at + way * by).normalize()).edge;
                (off(step) - off(-step)) / (2.0 * step)
            };
            let back = side * slope(side) + up * slope(up);
            let long = back.length();
            if long < 1e-6 {
                break;
            }
            at = (at - back / long * (edge / long.max(1.0) + 1e-6)).normalize();
        }
        // A sharp corner it keeps stepping over.
        None
    }

    /// The patches of a plain round spot: rings about its middle, which hold
    /// its edge exactly.
    fn round(&self) -> Option<Vec<Patch>> {
        let [line] = self.lines.as_slice() else {
            return None;
        };
        if line.points.len() > 1 || self.ragged > 0.0 {
            return None;
        }
        let towards = self.middle;
        let side = towards.any_orthonormal_vector();
        let other = towards.cross(side);
        let edge = line.width.cos();
        let area = (1.0 - edge) * TAU / (RINGS * PIECES) as f64;
        let mut out = Vec::with_capacity(RINGS * PIECES);
        for i in 0..RINGS {
            let u = edge + (1.0 - edge) * (i as f64 + 0.5) / RINGS as f64;
            let across = (1.0 - u * u).sqrt();
            let x = u.acos() / line.width;
            for k in 0..PIECES {
                let (sin, cos) = ((k as f64 + 0.5) / PIECES as f64 * TAU).sin_cos();
                out.push(Patch {
                    normal: towards * u + (side * cos + other * sin) * across,
                    weight: area * (1.0 - self.falloff * x * x),
                });
            }
        }
        Some(out)
    }

    /// Pixels across the picture that show its thinnest stroke well.
    pub fn picture_width(&self) -> usize {
        // Its bumps need more than its edge does.
        let wanted = TAU / (self.thin * if self.ragged > 0.0 { 0.12 } else { 0.25 });
        [512, 1024, 2048]
            .into_iter()
            .find(|w| *w as f64 >= wanted)
            .unwrap_or(2048)
    }

    /// The ball unrolled, `width` by half that: longitude -180 to 180 across,
    /// north at the top. Each pixel holds `near`'s two numbers.
    pub fn picture(&self, width: usize) -> Vec<[f32; 2]> {
        const TILE: usize = 16;
        let height = width / 2;
        let widest = (self.lines.iter()).map(|l| l.width).fold(1e-4, f64::max);
        let far = [PI as f32, widest as f32];
        let mut out = vec![far; width * height];
        let at = |x: f64, y: f64| {
            let lon = (x / width as f64 - 0.5) * 360.0;
            let lat = (0.5 - y / height as f64) * 180.0;
            place([lat as f32, lon as f32])
        };
        let tile = TILE as f64;
        for ty in 0..height / TILE {
            for tx in 0..width / TILE {
                let (x0, y0) = ((tx * TILE) as f64, (ty * TILE) as f64);
                let middle = self.near(at(x0 + tile / 2.0, y0 + tile / 2.0));
                // Nothing is drawn farther out than a mark's streaks.
                if middle.edge > widest * 4.0 + tile * PI / height as f64 {
                    continue;
                }
                for y in ty * TILE..(ty + 1) * TILE {
                    for x in tx * TILE..(tx + 1) * TILE {
                        let near = self.near(at(x as f64 + 0.5, y as f64 + 0.5));
                        out[y * width + x] = [near.edge as f32, near.width as f32];
                    }
                }
            }
        }
        out
    }
}

/// The points of a line drawn by hand that matter: none that a straight line
/// passes within `slack` degrees of.
pub fn simplify(points: &[[f32; 2]], slack: f32) -> Vec<[f32; 2]> {
    fn keep(points: &[DVec3], from: usize, to: usize, slack: f64, kept: &mut [bool]) {
        let line = Line {
            points: vec![points[from], points[to]],
            along: vec![0.0, 1.0],
            width: 1.0,
            taper: 0.0,
            erase: false,
        };
        let worst = (from + 1..to)
            .map(|i| (i, line.to(points[i]).0))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, off)) = worst
            && off > slack
        {
            kept[i] = true;
            keep(points, from, i, slack, kept);
            keep(points, i, to, slack, kept);
        }
    }
    let Some(last) = points.len().checked_sub(1).filter(|last| *last > 0) else {
        return points.to_vec();
    };
    let on: Vec<DVec3> = points.iter().map(|p| place(*p)).collect();
    let mut kept = vec![false; points.len()];
    (kept[0], kept[last]) = (true, true);
    keep(&on, 0, last, f64::from(slack).to_radians(), &mut kept);
    let mut out: Vec<[f32; 2]> = (points.iter().zip(&kept))
        .filter(|(_, kept)| **kept)
        .map(|(p, _)| *p)
        .collect();
    out.dedup();
    out
}

/// Smooth unevenness between 0 and 1.
fn noise(at: DVec3) -> f64 {
    let (cell, f) = (at.floor(), at - at.floor());
    let f = f * f * (DVec3::splat(3.0) - 2.0 * f);
    let corner = |x: i64, y: i64, z: i64| {
        let at = [cell.x as i64 + x, cell.y as i64 + y, cell.z as i64 + z];
        let mut h = 0x9e37_79b9_7f4a_7c15u64;
        for n in at {
            h = (h ^ n as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            h ^= h >> 29;
        }
        (h >> 40) as f64 / (1u64 << 24) as f64
    };
    let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let flat = |z: i64| {
        mix(
            mix(corner(0, 0, z), corner(1, 0, z), f.x),
            mix(corner(0, 1, z), corner(1, 1, z), f.x),
            f.y,
        )
    };
    mix(flat(0), flat(1), f.z)
}
