//! Which tiles to show: fine where a view would see the difference, coarse
//! elsewhere, and never a hole.
//!
//! A cut is the set of tiles that were split; what is shown is their
//! children that weren't. Two things always hold. Tiles side by side are at
//! most one level apart, so an edge can be stitched. And a tile is only
//! split once all four children can be drawn, so there is ground everywhere
//! however long something takes to arrive.

use crate::sphere::{SIDES, Tile, between};
use crate::volume::Volume;
use glam::DVec3;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

/// Mixes a tile's few numbers, which nobody picks to make them collide. A
/// view asks for thousands of tiles in every frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Mix(u64);

impl Hasher for Mix {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }

    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(u64::from(*b));
        }
    }

    fn write_u8(&mut self, v: u8) {
        self.write_u64(u64::from(v));
    }

    fn write_u32(&mut self, v: u32) {
        self.write_u64(u64::from(v));
    }

    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(23) ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

pub type Tiles = HashSet<Tile, BuildHasherDefault<Mix>>;
pub type TileMap<T> = HashMap<Tile, T, BuildHasherDefault<Mix>>;

/// One camera, as far as detail goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// Metres from the planet's middle, in its axes.
    pub eye: DVec3,
    /// Pixels to a radian at the middle of the picture.
    pub pixels: f64,
    /// Most pixels the ground may be off.
    pub allow: f64,
}

/// What is known of a tile that can be drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Known {
    /// Lowest and highest corner, metres over the radius.
    pub low: f64,
    pub high: f64,
    /// Most metres its triangles are off the ground.
    pub error: f64,
    /// Where it is and how wide, worked out once.
    middle: DVec3,
    wide: f64,
    turn: [f64; 2],
}

impl Known {
    pub fn new(tile: &Tile, low: f64, high: f64, error: f64) -> Self {
        let wide = tile.angle();
        Self {
            low,
            high,
            error,
            middle: tile.middle(),
            wide,
            turn: [libm::sin(wide), libm::cos(wide)],
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cut {
    pub split: Tiles,
}

#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// What to show now.
    pub cut: Cut,
    /// What is missing for what was wanted, most needed first.
    pub missing: Vec<Tile>,
    /// What the whole wish takes. None of it should be thrown away.
    pub wanted: Tiles,
    /// How much more was allowed in the end than asked, when the whole wish
    /// was too much. 1 for what was asked.
    pub allowed: f64,
}

/// What a plan is made from.
pub struct Scene<'a> {
    pub radius: f64,
    pub finest: u8,
    pub volumes: &'a [Arc<Volume>],
    /// Answers for the tiles that can be drawn right now.
    pub known: &'a dyn Fn(&Tile) -> Option<Known>,
    /// Most tiles one view may show.
    pub most: usize,
    /// What was allowed last time, to start from: [`Plan::allowed`], or 1.
    pub allowed: f64,
}

impl Look {
    /// Metres to the nearest a tile can possibly be.
    pub fn distance(&self, radius: f64, known: &Known) -> f64 {
        let far = self.eye.length();
        // The angle from the tile's edge to the eye, by its sine and cosine.
        let (mut sin, mut cos) = (0.0, 1.0);
        if far > 1e-9 {
            let way = self.eye / far;
            let (s, c) = (way.cross(known.middle).length(), way.dot(known.middle));
            let [ws, wc] = known.turn;
            if s * wc > c * ws {
                (sin, cos) = (s * wc - c * ws, c * wc + s * ws);
            }
        }
        // The nearest height along the nearest direction.
        let at = (far * cos).clamp(radius + known.low, radius + known.high);
        ((far * cos - at).powi(2) + (far * sin).powi(2)).sqrt()
    }

    fn off(&self, tile: &Tile, scene: &Scene, known: &Known) -> f64 {
        let error = scene
            .volumes
            .iter()
            .filter(|v| v.touches(tile))
            // A cave can't be seen in a tile's heights at all.
            .map(|v| v.biggest() * 0.5)
            .fold(known.error, f64::max);
        error * self.pixels / self.distance(scene.radius, known).max(0.1)
    }

    /// Whether solid ground hides all of a tile. `lowest` is a height under
    /// which the whole planet is solid: a hill may hide more, but a tunnel
    /// or an edit can never make this wrong.
    pub fn hidden(&self, radius: f64, lowest: f64, known: &Known) -> bool {
        let ball = radius + lowest;
        let far = self.eye.length();
        if ball <= 0.0 || far <= ball {
            return false;
        }
        let off = between(self.eye / far, known.middle) - known.wide;
        let here = libm::acos(ball / far);
        let there = libm::acos((ball / (radius + known.high)).min(1.0));
        off > here + there + 1e-6
    }
}

impl Cut {
    /// The tiles to draw.
    pub fn leaves(&self) -> Vec<Tile> {
        let mut out: Vec<Tile> = Tile::roots()
            .into_iter()
            .filter(|t| !self.split.contains(t))
            .collect();
        for tile in &self.split {
            out.extend(tile.children().iter().filter(|c| !self.split.contains(c)));
        }
        out.sort();
        out
    }

    /// Whether `tile` is drawn.
    pub fn shows(&self, tile: &Tile) -> bool {
        !self.split.contains(tile) && tile.parent().is_none_or(|p| self.split.contains(&p))
    }

    /// Which sides of a drawn tile lie along a coarser one, a bit each, in
    /// the order of [`SIDES`].
    pub fn coarser(&self, tile: &Tile) -> u8 {
        let mut mask = 0;
        for (k, side) in SIDES.into_iter().enumerate() {
            let next = tile.next(side).expect("a side always has one");
            if next.parent().is_some_and(|p| !self.split.contains(&p)) {
                mask |= 1 << k;
            }
        }
        mask
    }

    /// Whether a dig site is drawn itself, not as the top of it.
    pub fn opens(&self, volume: &Volume) -> bool {
        volume.parents().iter().all(|p| self.split.contains(p))
    }

    /// Adds what has to be split too: neighbours that would be two levels
    /// coarser, and all the tiles of a dig site together.
    fn close(&mut self, volumes: &[Arc<Volume>]) {
        let mut open: Vec<Tile> = self.split.iter().copied().collect();
        while let Some(tile) = open.pop() {
            let add = |t: Tile, split: &mut Tiles, open: &mut Vec<Tile>| {
                if split.insert(t) {
                    open.push(t);
                }
            };
            if let Some(parent) = tile.parent() {
                add(parent, &mut self.split, &mut open);
            }
            for side in SIDES {
                if let Some(over) = tile.next(side).and_then(|n| n.parent()) {
                    add(over, &mut self.split, &mut open);
                }
            }
            for volume in volumes {
                if volume.parents().contains(&tile) {
                    for p in volume.parents() {
                        add(*p, &mut self.split, &mut open);
                    }
                }
            }
        }
    }

    /// Takes out what can't be split after all, and whatever rested on it.
    fn settle(&mut self, volumes: &[Arc<Volume>], ready: &dyn Fn(&Tile) -> bool) {
        // Coarse ones first, so most falls out in one go.
        let mut all: Vec<Tile> = self.split.iter().copied().collect();
        all.sort_by_key(|t| t.level);
        loop {
            let before = self.split.len();
            for tile in &all {
                let split = &self.split;
                let holds = split.contains(tile)
                    && ready(tile)
                    && tile.parent().is_none_or(|p| split.contains(&p))
                    && SIDES.iter().all(|&s| {
                        let over = tile.next(s).and_then(|n| n.parent());
                        over.is_none_or(|p| split.contains(&p))
                    })
                    && volumes.iter().all(|v| {
                        !v.parents().contains(tile) || v.parents().iter().all(|p| split.contains(p))
                    });
                if !holds {
                    self.split.remove(tile);
                }
            }
            if self.split.len() == before {
                return;
            }
        }
    }
}

/// What to show every one of `looks` at once, coming from what was shown
/// before. All of them see the same ground, as fine as the closest needs it.
pub fn plan(looks: &[Look], scene: &Scene, was: &Cut) -> Plan {
    // Allowances are shares of each look's own.
    let mut allow = (scene.allowed * 0.97).max(1.0);
    let mut wish = Cut::default();
    let mut off: TileMap<f64> = TileMap::default();
    for _ in 0..12 {
        wish.split.clear();
        off.clear();
        let mut open = Tile::roots().to_vec();
        while let Some(tile) = open.pop() {
            // What hasn't come yet isn't looked past.
            let Some(known) = (scene.known)(&tile) else {
                continue;
            };
            if tile.level >= scene.finest {
                continue;
            }
            let pixels = (looks.iter())
                .map(|look| look.off(&tile, scene, &known) / look.allow)
                .fold(0.0, f64::max);
            off.insert(tile, pixels);
            // Once split it stays so a little longer, or it would flicker.
            let enough = if was.split.contains(&tile) { 0.8 } else { 1.0 };
            if pixels > allow * enough {
                wish.split.insert(tile);
                open.extend(tile.children());
            }
        }
        wish.close(scene.volumes);
        // Every split adds three.
        let count = 6 + 3 * wish.split.len();
        if count <= scene.most {
            break;
        }
        allow *= (count as f64 / scene.most as f64).sqrt().max(1.02);
    }
    let ready = |t: &Tile| (scene.known)(t).is_some();
    let mut wanted: Tiles = Tile::roots().into_iter().collect();
    wanted.extend(wish.split.iter().flat_map(Tile::children));
    let mut missing: Vec<(f64, Tile)> = (wanted.iter())
        .filter(|t| !ready(t))
        .map(|t| {
            let over = t.parent().and_then(|p| off.get(&p)).copied();
            // The whole ball first, then what is most off.
            (
                if t.level == 0 {
                    f64::MAX
                } else {
                    over.unwrap_or(0.0)
                },
                *t,
            )
        })
        .collect();
    missing.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut cut = wish;
    cut.settle(scene.volumes, &|t| t.children().iter().all(ready));
    Plan {
        cut,
        missing: missing.into_iter().map(|(_, t)| t).collect(),
        wanted,
        allowed: allow,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sphere::{CELLS, from_lat_lon, unit};

    const R: f64 = 2000.0;

    fn known(tile: &Tile) -> Known {
        let grain = R * 1.57 / 32.0 / f64::from(1u32 << tile.level);
        Known::new(tile, -100.0, 200.0, grain * 0.1)
    }

    fn scene<'a>(known: &'a dyn Fn(&Tile) -> Option<Known>, most: usize) -> Scene<'a> {
        Scene {
            radius: R,
            finest: 7,
            volumes: &[],
            known,
            most,
            allowed: 1.0,
        }
    }

    fn look(eye: DVec3) -> Look {
        Look {
            eye,
            pixels: 1000.0,
            allow: 2.0,
        }
    }

    /// Once round without gaps or overlaps, and never two levels at an edge.
    fn sound(cut: &Cut) {
        let leaves = cut.leaves();
        let area: f64 = leaves.iter().map(|t| 0.25f64.powi(t.level.into())).sum();
        assert_eq!(area, 6.0);
        for tile in &leaves {
            assert!(cut.shows(tile));
            for side in SIDES {
                let next = tile.next(side).unwrap();
                let shown = (0..=next.level)
                    .map(|up| (0..up).fold(next, |t, _| t.parent().unwrap()))
                    .find(|t| cut.shows(t));
                if let Some(over) = shown {
                    assert!(tile.level - over.level <= 1, "{tile:?} by {over:?}");
                }
            }
        }
    }

    #[test]
    fn near_is_fine_far_is_coarse_and_edges_always_fit() {
        for at in [
            [0.0, 0.0],
            [90.0, 0.0],
            [35.0, 45.0],
            [35.3, 45.0],
            [-45.0, 90.0],
        ] {
            for height in [2.0, 300.0, 20_000.0] {
                let eye = from_lat_lon(at) * (R + height);
                let all = |t: &Tile| Some(known(t));
                let plan = plan(&[look(eye)], &scene(&all, 4000), &Cut::default());
                sound(&plan.cut);
                assert!(plan.missing.is_empty());
                let finest = plan.cut.leaves().iter().map(|t| t.level).max().unwrap();
                assert_eq!(finest == 7, height < 300.0, "{at:?} {height}");
            }
        }
    }

    #[test]
    fn there_is_ground_everywhere_whatever_comes_late() {
        // Tiles arrive in an unhelpful order, a few at a time, while the eye
        // moves. At each moment the ball is whole.
        let mut here: HashSet<Tile> = Tile::roots().into();
        let mut cut = Cut::default();
        let mut seed = 7u64;
        let mut late: Vec<Tile> = Vec::new();
        for step in 0..260 {
            let t = f64::from(step) / 40.0;
            let eye = unit(DVec3::new(libm::sin(t), 0.7, libm::cos(t))) * (R + 30.0 + t * 4.0);
            let have = |t: &Tile| here.contains(t).then(|| known(t));
            let next = plan(&[look(eye)], &scene(&have, 4000), &cut);
            sound(&next.cut);
            for tile in next.cut.leaves() {
                assert!(here.contains(&tile));
            }
            cut = next.cut;
            late.extend(next.missing);
            for _ in 0..9 {
                if !late.is_empty() {
                    seed = crate::noise::stir(seed);
                    here.insert(late.swap_remove(seed as usize % late.len()));
                }
            }
            // And some are dropped that aren't on screen.
            here.retain(|t| {
                t.level == 0 || cut.split.contains(t) || cut.shows(t) || next.wanted.contains(t)
            });
        }
        assert!(cut.leaves().len() > 60);
    }

    #[test]
    fn too_much_is_made_coarser_and_not_cut_off() {
        let all = |t: &Tile| Some(known(t));
        let eye = DVec3::Y * (R + 2.0);
        let plan = plan(&[look(eye)], &scene(&all, 120), &Cut::default());
        sound(&plan.cut);
        assert!(plan.cut.leaves().len() <= 120);
        assert!(plan.allowed > 1.0);
    }

    #[test]
    fn two_eyes_far_apart_both_get_what_they_need() {
        let all = |t: &Tile| Some(known(t));
        let eyes = [DVec3::Y * (R + 3.0), DVec3::NEG_Y * (R + 3.0)];
        let both = plan(&eyes.map(look), &scene(&all, 4000), &Cut::default());
        sound(&both.cut);
        for eye in eyes {
            let one = plan(&[look(eye)], &scene(&all, 4000), &Cut::default());
            assert!(one.cut.split.is_subset(&both.cut.split));
        }
    }

    #[test]
    fn standing_still_changes_nothing() {
        let all = |t: &Tile| Some(known(t));
        let eye = from_lat_lon([20.0, 10.0]) * (R + 50.0);
        let first = plan(&[look(eye)], &scene(&all, 4000), &Cut::default());
        let mut cut = first.cut.clone();
        for k in 0..20 {
            let shake = DVec3::splat(0.05 * f64::from(k % 2));
            cut = plan(&[look(eye + shake)], &scene(&all, 4000), &cut).cut;
        }
        let settled = cut.clone();
        cut = plan(&[look(eye)], &scene(&all, 4000), &cut).cut;
        assert_eq!(cut, settled);
    }

    #[test]
    fn the_horizon_hides_only_what_no_ray_reaches() {
        let low = -120.0;
        let mut hid = 0;
        for height in [2.0, 80.0, 900.0, 15_000.0] {
            let eye = from_lat_lon([12.0, 40.0]) * (R + height);
            let look = look(eye);
            for dir in crate::ground::spread_out(600) {
                let tile = Tile::at(dir, 4);
                let info = Known::new(&tile, -50.0, 180.0, 0.0);
                if !look.hidden(R, low, &info) {
                    continue;
                }
                hid += 1;
                // The highest thing the tile could hold, all over it.
                for j in (0..=CELLS).step_by(8) {
                    for i in (0..=CELLS).step_by(8) {
                        let p = tile.corner(i.into(), j.into()) * (R + info.high);
                        let way = p - eye;
                        let t = (-eye.dot(way) / way.length_squared()).clamp(0.0, 1.0);
                        assert!((eye + way * t).length() < R + low);
                    }
                }
            }
        }
        assert!(hid > 200);
    }

    #[test]
    fn the_distance_is_never_over_the_real_one() {
        for (k, dir) in crate::ground::spread_out(300).into_iter().enumerate() {
            let tile = Tile::at(dir, (k % 6) as u8);
            let info = known(&tile);
            let eye = crate::ground::spread_out(7)[k % 7] * (R + 10.0 * (k as f64));
            let least = look(eye).distance(R, &info);
            for (i, j) in [(0, 0), (32, 32), (16, 16), (0, 32), (7, 25)] {
                for h in [info.low, 0.0, info.high] {
                    let real = (tile.corner(i, j) * (R + h) - eye).length();
                    assert!(least <= real + 1e-6);
                }
            }
        }
    }
}
