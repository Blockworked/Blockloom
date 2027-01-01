//! A bounded block of ground that can be dug into.
//!
//! Its corners are the corners of the finest ground cells, stacked upwards.
//! A corner nobody touched says how far it is under the land as grown, so
//! where nothing was dug the block's surface is the land's, and its rim
//! meets the cells around it edge to edge. A corner that was dug keeps what
//! it was made: air stays air, whatever happens to the land above it.

use crate::doc::{Dig, Site};
use crate::ground::{Ground, Near};
use crate::noise::stir;
use crate::sphere::{self, CELLS, Tile, between, unit};
use glam::DVec3;
use std::collections::HashMap;

/// Corners along the rim, and layers at the floor and the top, that can't be
/// changed.
pub const RIM: usize = 2;
/// Marks a corner nobody touched.
const AS_GROWN: i8 = i8::MIN;
/// What one cell height is in the numbers kept for touched corners.
const FINE: f64 = 60.0;
/// Most cells along a side, and most layers.
pub const MOST_CELLS: u32 = 96;
pub const MOST_LAYERS: usize = 128;
/// Most digs one site keeps.
pub const MOST_DIGS: usize = 4096;

#[derive(Debug, Clone)]
pub struct Volume {
    pub id: String,
    face: u8,
    /// First corner on the face's finest grid, and cells along a side.
    from: [i64; 2],
    cells: usize,
    layers: usize,
    step: f64,
    level: u8,
    radius: f64,
    /// Height of layer 0.
    floor: f64,
    /// Where digs are measured from: the middle, on the ground as grown.
    origin: DVec3,
    axes: [DVec3; 3],
    angle: f64,
    /// Direction, grown height, normal and color of each column.
    columns: Vec<Column>,
    kept: Vec<i8>,
    digs: u64,
    last: u64,
    count: usize,
    digest: u64,
    /// The tiles one level up from the finest that it is on.
    parents: Vec<Tile>,
    /// The widest dig.
    biggest: f64,
}

#[derive(Debug, Clone, Copy)]
struct Column {
    dir: DVec3,
    height: f64,
    normal: DVec3,
    color: [f32; 3],
    rock: f32,
    plants: f32,
}

/// One corner of the block's surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Corner {
    /// Metres from the planet's middle, in its axes.
    pub at: DVec3,
    pub normal: DVec3,
    pub color: [f32; 3],
    pub rock: f32,
    pub plants: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Skin {
    pub corners: Vec<Corner>,
    pub triangles: Vec<[u32; 3]>,
}

impl Volume {
    pub fn new(ground: &Ground, site: &Site) -> Result<Self, String> {
        let middle = sphere::from_lat_lon(site.at);
        let level = ground.finest;
        if level == 0 {
            return Err(
                "This planet is too small to dig in: make it bigger or its cells smaller".into(),
            );
        }
        let cells = site.cells;
        if !(8..=MOST_CELLS).contains(&cells) {
            return Err(format!(
                "{} is {cells} cells wide: use 8 to {MOST_CELLS}",
                site.name
            ));
        }
        let (face, a, b) = sphere::chart(middle);
        let side = i64::from(CELLS) << level;
        let from =
            [a, b].map(|t| ((t + 1.0) * 0.5 * side as f64).round() as i64 - i64::from(cells / 2));
        if from.iter().any(|&f| f < 1 || f + i64::from(cells) >= side) {
            return Err(format!(
                "{} lies across an edge of the planet's grid: move it a little",
                site.name
            ));
        }
        let cells = cells as usize;
        let bits = level + CELLS.trailing_zeros() as u8;
        let grain = ground.grain_of(level);
        // As tall as a cell is wide, about.
        let step = grain * 0.85;
        let layers = ((site.down + site.up) / step).ceil();
        if !(8.0..=MOST_LAYERS as f64).contains(&layers) {
            return Err(format!(
                "{} is {layers} layers tall: make it {:.0} to {:.0} metres in all",
                site.name,
                8.0 * step,
                MOST_LAYERS as f64 * step
            ));
        }
        let corner =
            |i: usize, j: usize| sphere::corner(face, bits, from[0] + i as i64, from[1] + j as i64);
        let middle = corner(cells / 2, cells / 2);
        let angle = [(0, 0), (cells, 0), (0, cells), (cells, cells)]
            .iter()
            .map(|&(i, j)| between(middle, corner(i, j)))
            .fold(0.0, f64::max);
        let near = ground.near(middle, angle * 1.01);
        let high = ground.height_in(&near, middle);
        let floor = high - site.down;
        let layers = layers as usize;
        let ceiling = floor + layers as f64 * step;
        let mut columns = Vec::with_capacity((cells + 1) * (cells + 1));
        for j in 0..=cells {
            for i in 0..=cells {
                let dir = corner(i, j);
                let spot = ground.spot_in(&near, dir, grain);
                if spot.height < floor + step * (RIM + 1) as f64
                    || spot.height > ceiling - step * (RIM + 1) as f64
                {
                    return Err(format!(
                        "The ground in {} goes from its floor or out of its top: make it deeper or taller",
                        site.name
                    ));
                }
                columns.push(Column {
                    dir,
                    height: spot.height,
                    normal: spot.normal,
                    color: spot.color,
                    rock: spot.rock,
                    plants: spot.plants,
                });
            }
        }
        let (east, north) = sphere::ground_axes(middle);
        let on = |v: i64| (v / i64::from(CELLS)) as u32;
        let last = |v: i64| on(v + cells as i64 - 1);
        let mut parents: Vec<Tile> = (on(from[1])..=last(from[1]))
            .flat_map(|y| (on(from[0])..=last(from[0])).map(move |x| (x, y)))
            .filter_map(|(x, y)| Tile { face, level, x, y }.parent())
            .collect();
        parents.sort();
        parents.dedup();
        let mut volume = Self {
            id: site.id.clone(),
            face,
            from,
            cells,
            layers,
            step,
            level,
            radius: ground.radius(),
            floor,
            origin: middle * (ground.radius() + high),
            axes: [east, middle, north],
            angle,
            kept: vec![AS_GROWN; columns.len() * (layers + 1)],
            columns,
            digs: 0,
            last: 0,
            count: 0,
            parents,
            biggest: 0.0,
            digest: crate::doc::text_digest(&format!(
                "{} {from:?} {cells} {layers} {floor}",
                site.id
            )),
        };
        for dig in &site.digs {
            volume.dig(dig)?;
        }
        Ok(volume)
    }

    pub fn middle(&self) -> DVec3 {
        self.axes[1]
    }
    pub fn angle(&self) -> f64 {
        self.angle
    }
    /// No part of the block is lower. Under it all is solid.
    pub fn floor(&self) -> f64 {
        self.floor
    }
    pub fn ceiling(&self) -> f64 {
        self.floor + self.layers as f64 * self.step
    }
    pub fn digest(&self) -> u64 {
        stir(self.digest ^ self.digs)
    }
    /// The number of the last dig it took.
    pub fn last(&self) -> u64 {
        self.last
    }
    /// The tiles that have to be split for it to be drawn itself.
    pub fn parents(&self) -> &[Tile] {
        &self.parents
    }
    /// How wide the widest dig is, metres.
    pub fn biggest(&self) -> f64 {
        self.biggest
    }
    pub fn origin(&self) -> DVec3 {
        self.origin
    }
    pub fn step(&self) -> f64 {
        self.step
    }

    /// Metres east, up and north of the site's middle, for a point in the
    /// planet's axes, and back.
    pub fn local(&self, point: DVec3) -> [f64; 3] {
        self.axes.map(|a| (point - self.origin).dot(a))
    }
    pub fn point(&self, local: [f64; 3]) -> DVec3 {
        self.origin + self.axes[0] * local[0] + self.axes[1] * local[1] + self.axes[2] * local[2]
    }

    fn index(&self, i: usize, j: usize, k: usize) -> usize {
        (k * (self.cells + 1) + j) * (self.cells + 1) + i
    }

    fn place(&self, i: usize, j: usize, k: usize) -> DVec3 {
        let column = &self.columns[j * (self.cells + 1) + i];
        column.dir * (self.radius + self.floor + k as f64 * self.step)
    }

    /// Metres of ground over this corner, negative in the air.
    fn depth(&self, i: usize, j: usize, k: usize) -> f64 {
        match self.kept[self.index(i, j, k)] {
            AS_GROWN => {
                let column = &self.columns[j * (self.cells + 1) + i];
                column.height - self.floor - k as f64 * self.step
            }
            kept => f64::from(kept) / FINE * self.step,
        }
    }

    fn held(&self, i: usize, j: usize, k: usize) -> bool {
        let side = |v: usize| v < RIM || v > self.cells - RIM;
        side(i) || side(j) || k < RIM || k > self.layers - RIM
    }

    /// Takes out or puts in a ball of ground, or a line of them. Each number
    /// is taken once: one that isn't newer than the last changes nothing and
    /// answers false.
    pub fn dig(&mut self, dig: &Dig) -> Result<bool, String> {
        if dig.id <= self.last {
            return Ok(false);
        }
        let numbers = [dig.from, dig.to].concat();
        if !numbers.iter().all(|v| v.is_finite()) || !(dig.size > 0.0 && dig.size <= 64.0) {
            return Err("A dig needs a place and a size up to 64 metres: check its numbers".into());
        }
        if self.count >= MOST_DIGS {
            return Err(format!(
                "This site holds {MOST_DIGS} digs: start another beside it"
            ));
        }
        let (a, b) = (self.point(dig.from), self.point(dig.to));
        let way = b - a;
        let long = way.length_squared();
        for k in 0..=self.layers {
            for j in 0..=self.cells {
                for i in 0..=self.cells {
                    if self.held(i, j, k) {
                        continue;
                    }
                    let p = self.place(i, j, k);
                    let t = if long > 0.0 {
                        ((p - a).dot(way) / long).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let inside = dig.size - (p - a - way * t).length();
                    if inside < -2.0 * self.step {
                        continue;
                    }
                    let was = self.depth(i, j, k);
                    let now = if dig.fill {
                        was.max(inside)
                    } else {
                        was.min(-inside)
                    };
                    if now != was {
                        let index = self.index(i, j, k);
                        let kept = (now / self.step * FINE).round().clamp(-120.0, 120.0);
                        // Never right on the surface: a corner there would be
                        // in many triangles at once, some with no area.
                        self.kept[index] = match kept as i8 {
                            0 if now > 0.0 => 1,
                            0 => -1,
                            kept => kept,
                        };
                    }
                }
            }
        }
        self.last = dig.id;
        self.biggest = self.biggest.max(dig.size * 2.0);
        self.count += 1;
        let text = serde_json::to_string(dig).unwrap_or_default();
        self.digs = stir(self.digs ^ crate::doc::text_digest(&text));
        Ok(true)
    }

    /// Whether ground fills `point`, in the planet's axes. None outside the
    /// block, which is for the land to answer.
    pub fn solid(&self, point: DVec3) -> Option<bool> {
        let (u, v) = self.grid(unit(point))?;
        let w = (point.length() - self.radius - self.floor) / self.step;
        if w < 0.0 || w >= self.layers as f64 {
            return None;
        }
        let (i, j, k) = (u as usize, v as usize, w as usize);
        let (a, b, c) = (u.fract(), v.fract(), w.fract());
        let mut sum = 0.0;
        for n in 0..8 {
            let o = [n & 1, n >> 1 & 1, n >> 2];
            let share = |t: f64, o: usize| if o == 1 { t } else { 1.0 - t };
            sum += self.depth(i + o[0], j + o[1], k + o[2])
                * share(a, o[0])
                * share(b, o[1])
                * share(c, o[2]);
        }
        Some(sum > 0.0)
    }

    /// Whether `point` is in the block or no more than `room` metres out of
    /// it, over, under or beside.
    pub fn reaches(&self, point: DVec3, room: f64) -> bool {
        let out = |v: f64, most: f64| (-v).max(v - most).max(0.0) * self.step;
        let Some((u, v)) = self.grid(unit(point)) else {
            // Past the edge of its grid: no more than `room` off its middle's
            // reach counts.
            return (point - self.origin).length() < self.angle * self.radius * 0.7 + room;
        };
        let w = (point.length() - self.radius - self.floor) / self.step;
        let most = self.cells as f64;
        out(u, most)
            .max(out(v, most))
            .max(out(w, self.layers as f64))
            <= room
    }

    /// Whether `point` is in the block or within `reach` of its column.
    pub fn holds(&self, point: DVec3, reach: f64) -> bool {
        let far = self.angle * self.radius + reach + self.step;
        (point - self.origin).length() < far * 1.5
    }

    /// Where a direction is on the block's grid, in cells.
    fn grid(&self, dir: DVec3) -> Option<(f64, f64)> {
        if dir.dot(self.middle()) < 0.5 {
            return None;
        }
        let (a, b) = sphere::chart_on(self.face, dir);
        let side = f64::from(CELLS) * f64::from(1u32 << self.level);
        let on = |t: f64, from: i64| (t + 1.0) * 0.5 * side - from as f64;
        let (u, v) = (on(a, self.from[0]), on(b, self.from[1]));
        let inside = |t: f64| t >= 0.0 && t < self.cells as f64;
        (inside(u) && inside(v)).then_some((u, v))
    }

    /// The height of the top of what stands in this direction.
    pub fn top(&self, dir: DVec3) -> Option<f64> {
        let (u, v) = self.grid(dir)?;
        let (i, j) = (u as usize, v as usize);
        let (a, b) = (u.fract(), v.fract());
        let low = self.column_top(i, j) * (1.0 - a) + self.column_top(i + 1, j) * a;
        let high = self.column_top(i, j + 1) * (1.0 - a) + self.column_top(i + 1, j + 1) * a;
        Some(low * (1.0 - b) + high * b)
    }

    fn column_top(&self, i: usize, j: usize) -> f64 {
        for k in (0..self.layers).rev() {
            let (under, over) = (self.depth(i, j, k), self.depth(i, j, k + 1));
            if under > 0.0 && over <= 0.0 {
                return self.floor + (k as f64 + under / (under - over)) * self.step;
            }
        }
        self.columns[j * (self.cells + 1) + i].height
    }

    /// Whether a cell of a tile of the finest level is this block's to draw.
    pub fn owns(&self, tile: &Tile, i: u32, j: u32) -> bool {
        let (x, y) = (
            i64::from(tile.x * CELLS + i) - self.from[0],
            i64::from(tile.y * CELLS + j) - self.from[1],
        );
        let inside = |v: i64| v >= 0 && v < self.cells as i64;
        tile.level == self.level && tile.face == self.face && inside(x) && inside(y)
    }

    /// Whether any cell of a tile, of any level, is under this block.
    pub fn touches(&self, tile: &Tile) -> bool {
        if tile.face != self.face || tile.level > self.level {
            return false;
        }
        let wide = i64::from(CELLS) << (self.level - tile.level);
        let hit = |at: u32, from: i64| {
            let low = i64::from(at) * wide;
            low < from + self.cells as i64 && low + wide > from
        };
        hit(tile.x, self.from[0]) && hit(tile.y, self.from[1])
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        let apart = |k: usize| {
            self.from[k] >= other.from[k] + other.cells as i64
                || other.from[k] >= self.from[k] + self.cells as i64
        };
        self.face == other.face && !apart(0) && !apart(1)
    }

    /// The block's surface: what is drawn and what is stood on.
    ///
    /// Every cell is cut into the same six slivers, which fit together
    /// without doubt whatever the corners say.
    pub fn skin(&self) -> Skin {
        const SIX: [[usize; 4]; 6] = [
            [0, 1, 3, 7],
            [0, 5, 1, 7],
            [0, 3, 2, 7],
            [0, 2, 6, 7],
            [0, 4, 5, 7],
            [0, 6, 4, 7],
        ];
        let mut skin = Skin::default();
        let mut made: HashMap<(u32, u32), u32> = HashMap::new();
        for k in 0..self.layers {
            for j in 0..self.cells {
                for i in 0..self.cells {
                    let at: [[usize; 3]; 8] =
                        std::array::from_fn(|n| [i + (n & 1), j + (n >> 1 & 1), k + (n >> 2)]);
                    let d = at.map(|[i, j, k]| self.depth(i, j, k));
                    let solid = d.iter().filter(|d| **d > 0.0).count();
                    if solid == 0 || solid == 8 {
                        continue;
                    }
                    for six in SIX {
                        let mut cut = |a: usize, b: usize| {
                            let (a, b) = if self.at_index(at[a]) < self.at_index(at[b]) {
                                (a, b)
                            } else {
                                (b, a)
                            };
                            let key = (self.at_index(at[a]), self.at_index(at[b]));
                            *made.entry(key).or_insert_with(|| {
                                skin.corners.push(self.corner(at[a], at[b], d[a], d[b]));
                                skin.corners.len() as u32 - 1
                            })
                        };
                        let (full, empty): (Vec<usize>, Vec<usize>) =
                            six.iter().partition(|&&n| d[n] > 0.0);
                        let faces: Vec<[u32; 3]> = match (full.as_slice(), empty.as_slice()) {
                            ([a], [x, y, z]) | ([x, y, z], [a]) => {
                                vec![[cut(*a, *x), cut(*a, *y), cut(*a, *z)]]
                            }
                            ([a, b], [x, y]) => {
                                let (ax, ay) = (cut(*a, *x), cut(*a, *y));
                                let (bx, by) = (cut(*b, *x), cut(*b, *y));
                                vec![[ax, ay, bx], [bx, ay, by]]
                            }
                            _ => continue,
                        };
                        // From the solid side to the open one.
                        let mean = |all: &[usize]| {
                            let sum: DVec3 = all.iter().map(|&n| self.place_of(at[n])).sum();
                            sum / all.len() as f64
                        };
                        let out = mean(&empty) - mean(&full);
                        for mut f in faces {
                            let [p, q, r] = f.map(|n| skin.corners[n as usize].at);
                            let n = (q - p).cross(r - p);
                            if n.length_squared() < 1e-18 {
                                continue;
                            }
                            if n.dot(out) < 0.0 {
                                f.swap(1, 2);
                            }
                            skin.triangles.push(f);
                        }
                    }
                }
            }
        }
        skin
    }

    /// Edges along the block's sides, where the land goes on.
    pub fn rim(&self, triangles: &[[u32; 3]]) -> Vec<[u32; 2]> {
        let mut edges: HashMap<[u32; 2], i32> = HashMap::new();
        for [a, b, c] in triangles {
            for (x, y) in [(a, b), (b, c), (c, a)] {
                *edges.entry([*x.min(y), *x.max(y)]).or_default() += if x < y { 1 } else { -1 };
            }
        }
        let mut out: Vec<[u32; 2]> = (edges.into_iter().filter(|(_, n)| *n != 0))
            .map(|([a, b], n)| if n > 0 { [a, b] } else { [b, a] })
            .collect();
        out.sort();
        out
    }

    fn at_index(&self, [i, j, k]: [usize; 3]) -> u32 {
        self.index(i, j, k) as u32
    }

    fn place_of(&self, [i, j, k]: [usize; 3]) -> DVec3 {
        self.place(i, j, k)
    }

    fn corner(&self, a: [usize; 3], b: [usize; 3], da: f64, db: f64) -> Corner {
        let t = (da / (da - db)).clamp(0.0, 1.0);
        let at = self.place_of(a).lerp(self.place_of(b), t);
        let touched = |c: [usize; 3]| self.kept[self.at_index(c) as usize] != AS_GROWN;
        let column = |c: [usize; 3]| &self.columns[c[1] * (self.cells + 1) + c[0]];
        let (ca, cb) = (column(a), column(b));
        let blend = |x: f32, y: f32| x + (y - x) * t as f32;
        let grown = !touched(a) && !touched(b);
        let normal = if grown {
            unit(ca.normal.lerp(cb.normal, t))
        } else {
            let n = self.open(a).lerp(self.open(b), t);
            if n.length() > 1e-9 { unit(n) } else { ca.dir }
        };
        let mut corner = Corner {
            at,
            normal,
            color: std::array::from_fn(|n| blend(ca.color[n], cb.color[n])),
            rock: blend(ca.rock, cb.rock),
            plants: blend(ca.plants, cb.plants),
        };
        if !grown {
            // Cut ground is bare, darker where it was deep.
            let under = ca.height + (cb.height - ca.height) * t - (at.length() - self.radius);
            let bare = (under / 0.8).clamp(0.0, 1.0) as f32;
            let layer = (at.length() * 1.3).sin() as f32 * 0.06 + 1.0;
            let cut = [0.17, 0.135, 0.105].map(|c| c * layer);
            for (c, to) in corner.color.iter_mut().zip(cut) {
                *c += (to - *c) * bare;
            }
            corner.rock += (0.9 - corner.rock) * bare;
            corner.plants *= 1.0 - bare;
        }
        corner
    }

    /// Which way the open is from a corner.
    fn open(&self, [i, j, k]: [usize; 3]) -> DVec3 {
        let (n, l) = (self.cells, self.layers);
        let d = |i: usize, j: usize, k: usize| self.depth(i, j, k);
        let slope = |a: [usize; 3], b: [usize; 3]| {
            let way = self.place_of(b) - self.place_of(a);
            let rise = d(b[0], b[1], b[2]) - d(a[0], a[1], a[2]);
            way * (rise / way.length_squared().max(1e-12))
        };
        -(slope([i.saturating_sub(1), j, k], [(i + 1).min(n), j, k])
            + slope([i, j.saturating_sub(1), k], [i, (j + 1).min(n), k])
            + slope([i, j, k.saturating_sub(1)], [i, j, (k + 1).min(l)]))
    }

    /// The rest of the land a digger may meet, for a hint.
    pub fn near(&self, ground: &Ground) -> Near {
        ground.near(self.middle(), self.angle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Planet;
    use std::sync::Arc;

    fn site() -> Site {
        Site {
            id: "site".into(),
            at: [12.0, 33.0],
            cells: 32,
            down: 16.0,
            up: 16.0,
            ..Site::default()
        }
    }

    fn land() -> Ground {
        let mut planet = Planet::default();
        planet.land.mountains = 0.0;
        planet.land.cliffs = 0.0;
        Ground::new(Arc::new(planet))
    }

    fn hole(id: u64, at: [f64; 3], size: f64) -> Dig {
        Dig {
            id,
            fill: false,
            from: at,
            to: at,
            size,
        }
    }

    /// Edges that only one triangle has.
    fn open_edges(skin: &Skin) -> Vec<(u32, u32)> {
        let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
        for [a, b, c] in &skin.triangles {
            for (x, y) in [(a, b), (b, c), (c, a)] {
                *edges.entry((*x.min(y), *x.max(y))).or_default() += if x < y { 1 } else { -1 };
            }
        }
        edges
            .into_iter()
            .filter(|(_, n)| *n != 0)
            .map(|(e, _)| e)
            .collect()
    }

    #[test]
    fn untouched_it_is_the_land_and_its_rim_is_the_lands_own_edge() {
        let ground = land();
        let mut volume = Volume::new(&ground, &site()).unwrap();
        volume.dig(&hole(1, [0.0, 0.0, 0.0], 5.0)).unwrap();
        let skin = volume.skin();
        assert!(skin.triangles.len() > 1000);
        let near = volume.near(&ground);
        let n = volume.cells;
        let rim: Vec<DVec3> = (0..n)
            .map(|i| (i, 0))
            .chain((0..n).map(|j| (n, j)))
            .chain((0..n).map(|i| (n - i, n)))
            .chain((0..n).map(|j| (0, n - j)))
            .map(|(i, j)| {
                let c = &volume.columns[j * (n + 1) + i];
                c.dir * (ground.radius() + ground.height_in(&near, c.dir))
            })
            .collect();
        let open = open_edges(&skin);
        assert!(open.len() >= 4 * n);
        let mut worst = 0f64;
        for (a, b) in open {
            for p in [a, b].map(|k| skin.corners[k as usize].at) {
                let off = (0..rim.len())
                    .map(|k| {
                        let (a, b) = (rim[k], rim[(k + 1) % rim.len()]);
                        let t = ((p - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
                        (p - a.lerp(b, t)).length()
                    })
                    .fold(f64::MAX, f64::min);
                worst = worst.max(off);
            }
        }
        assert!(worst < 1e-3, "{worst}");
    }

    #[test]
    fn a_tunnel_has_ground_over_it_and_air_in_it() {
        let ground = land();
        let mut volume = Volume::new(&ground, &site()).unwrap();
        let tunnel = Dig {
            id: 1,
            fill: false,
            from: [-9.0, -7.0, 0.0],
            to: [9.0, -7.0, 0.0],
            size: 2.5,
        };
        assert!(volume.dig(&tunnel).unwrap());
        let at = |x, y, z| volume.solid(volume.point([x, y, z]));
        assert_eq!(at(0.0, -7.0, 0.0), Some(false));
        assert_eq!(at(0.0, -2.0, 0.0), Some(true));
        assert_eq!(at(0.0, -12.0, 0.0), Some(true));
        assert_eq!(at(0.0, 60.0, 0.0), None);
        // From above nothing changed, and the summary says just that.
        let top = volume.top(volume.middle()).unwrap();
        assert!((top - ground.height(volume.middle())).abs() < 1e-9);
    }

    #[test]
    fn air_stays_air_when_the_land_is_raised_over_it() {
        let ground = land();
        let mut site = site();
        site.digs = vec![hole(1, [0.0, 0.0, 0.0], 6.0)];
        let mut planet = (*ground.planet).clone();
        planet.strokes.push(crate::doc::Stroke {
            id: 1,
            act: crate::doc::Act::Raise,
            size: 60.0,
            amount: 3.0,
            along: vec![sphere::from_lat_lon(site.at).to_array()],
        });
        let higher = Ground::new(Arc::new(planet));
        // Digs are measured from the ground, so look where it was dug.
        let volume = Volume::new(&higher, &site).unwrap();
        assert_eq!(volume.solid(volume.point([0.0, -3.0, 0.0])), Some(false));
        assert_eq!(volume.solid(volume.point([0.0, 1.0, 0.0])), Some(false));
        assert_eq!(volume.solid(volume.point([11.0, -3.0, 0.0])), Some(true));
    }

    #[test]
    fn a_number_is_taken_once_and_the_floor_and_rim_hold() {
        let ground = land();
        let mut volume = Volume::new(&ground, &site()).unwrap();
        assert!(volume.dig(&hole(5, [0.0, 0.0, 0.0], 60.0)).unwrap());
        let name = volume.digest();
        assert!(!volume.dig(&hole(5, [0.0, 0.0, 0.0], 60.0)).unwrap());
        assert!(!volume.dig(&hole(4, [0.0, 3.0, 0.0], 9.0)).unwrap());
        assert_eq!(volume.digest(), name);
        for k in 0..=volume.layers {
            for j in 0..=volume.cells {
                for i in 0..=volume.cells {
                    if k < RIM {
                        assert!(volume.depth(i, j, k) > 0.0);
                    }
                }
            }
        }
        assert!(volume.dig(&hole(6, [f64::NAN, 0.0, 0.0], 2.0)).is_err());
        assert!(volume.dig(&hole(6, [0.0; 3], 0.0)).is_err());
        let skin = volume.skin();
        for c in &skin.corners {
            assert!(c.at.length() > ground.radius() + volume.floor());
        }
    }

    #[test]
    fn digging_one_by_one_is_digging_all_at_once() {
        let ground = land();
        let mut all = site();
        for k in 0..12u64 {
            let t = k as f64;
            all.digs.push(Dig {
                id: k * 2 + 1,
                fill: k % 4 == 3,
                from: [t - 6.0, -t * 0.5, 2.0],
                to: [t - 4.0, -t * 0.4, -3.0],
                size: 2.0 + (t * 0.3),
            });
        }
        let whole = Volume::new(&ground, &all).unwrap();
        let mut step = Volume::new(&ground, &site()).unwrap();
        for dig in &all.digs {
            step.dig(dig).unwrap();
        }
        assert_eq!(whole.kept, step.kept);
        assert_eq!(whole.digest(), step.digest());
        // Closed but for the rim, and never torn.
        let open = open_edges(&whole.skin());
        assert!(open.len() < 4 * 32 * 6, "{}", open.len());
    }

    #[test]
    fn a_site_that_cannot_be_says_what_to_change() {
        let ground = land();
        let edge = Site {
            at: [0.0, 45.0],
            ..site()
        };
        assert!(Volume::new(&ground, &edge).unwrap_err().contains("move it"));
        let thin = Site {
            down: 1.0,
            up: 1.0,
            ..site()
        };
        assert!(Volume::new(&ground, &thin).is_err());
        let wide = Site {
            cells: 4000,
            ..site()
        };
        assert!(Volume::new(&ground, &wide).unwrap_err().contains("8 to"));
    }
}
