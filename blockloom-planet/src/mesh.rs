//! Ground as triangles, one tile at a time.
//!
//! Every corner is put on one fine grid that the whole planet shares, and a
//! tile's own origin is on that grid too. Both then survive single precision
//! whole, so two tiles that share a corner draw it at the same spot to the
//! bit, whatever origin a view has.

use crate::cut::{Cut, Known};
use crate::ground::{Ground, Near};
use crate::sphere::{CELLS, Tile};
use crate::volume::Volume;
use glam::{DQuat, DVec3, Vec3};
use std::collections::{HashMap, HashSet};

/// Corners along a side.
pub const SIDE: usize = CELLS as usize + 1;
/// Water is still made this far up the shore, so its edge lies under the
/// ground and not next to it.
const SHORE: f64 = 1.5;

/// One tile of ground, ready to draw or to stand on.
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    pub tile: Tile,
    /// From the planet's middle, in the axes it was made for.
    pub origin: DVec3,
    /// From `origin`, [`SIDE`] a row.
    pub points: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// Linear color, and how bare it is.
    pub colors: Vec<[f32; 4]>,
    /// How green it is and metres over height 0.
    pub more: Vec<[f32; 2]>,
    /// Metres of water over each corner, less than none on land. Empty
    /// where there is none at all.
    pub depth: Vec<f32>,
    /// The sea's own corners.
    pub sea: Vec<Vec3>,
    /// Cells a dig site draws instead, a bit each. Empty for none.
    pub holes: Vec<u32>,
    pub known: Known,
}

/// The surface of a dig site, ready to draw or to stand on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Opening {
    pub origin: DVec3,
    pub points: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub colors: Vec<[f32; 4]>,
    pub more: Vec<[f32; 2]>,
    pub triangles: Vec<[u32; 3]>,
    /// How many of the triangles are ground. The rest close the rim.
    pub ground: usize,
}

/// The spacing of the grid all corners are on: about a millimetre up to
/// 8 km of radius, coarser over that so a whole planet still fits.
pub fn grid(radius: f64) -> f64 {
    let mut step = 1.0 / 1024.0;
    let mut fits = 8192.0;
    while fits < radius {
        fits *= 2.0;
        step *= 2.0;
    }
    step
}

pub fn snap(v: DVec3, grid: f64) -> DVec3 {
    (v / grid).round() * grid
}

fn at(i: usize, j: usize) -> usize {
    j * SIDE + i
}

impl Patch {
    /// Works a tile out. `turn` takes the planet's axes to the ones it is
    /// drawn in.
    pub fn new(ground: &Ground, tile: Tile, turn: DQuat) -> Self {
        let near = ground.near_tile(&tile);
        let radius = ground.radius();
        let grid = grid(radius);
        let grain = ground.grain_of(tile.level);
        let sea = ground.planet.sea.as_ref().map(|s| s.height);
        let fine = tile.level >= ground.finest;
        let mut spots = Vec::with_capacity(SIDE * SIDE);
        for j in 0..SIDE {
            for i in 0..SIDE {
                let dir = tile.corner(i as i64, j as i64);
                let mut spot = ground.spot_in(&near, dir, grain);
                if !fine && let Some(top) = ground.summary(&near, dir) {
                    spot.height = top;
                }
                spots.push((dir, spot));
            }
        }
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        for (_, s) in &spots {
            (low, high) = (low.min(s.height), high.max(s.height));
        }
        let origin = snap(turn * tile.middle() * (radius + (low + high) * 0.5), grid);
        let put = |p: DVec3| (snap(turn * p, grid) - origin).as_vec3();
        let wet = sea.filter(|sea| low - SHORE < *sea);
        let mut patch = Self {
            tile,
            origin,
            points: (spots.iter())
                .map(|(d, s)| put(*d * (radius + s.height)))
                .collect(),
            normals: (spots.iter())
                .map(|(_, s)| (turn * s.normal).as_vec3())
                .collect(),
            colors: (spots.iter())
                .map(|(_, s)| [s.color[0], s.color[1], s.color[2], s.rock])
                .collect(),
            more: (spots.iter())
                .map(|(_, s)| [s.plants, s.height as f32])
                .collect(),
            depth: Vec::new(),
            sea: Vec::new(),
            holes: Vec::new(),
            known: Known::new(
                &tile,
                low,
                high,
                off(
                    ground,
                    &near,
                    &tile,
                    &spots.iter().map(|s| s.1.height).collect::<Vec<_>>(),
                ),
            ),
        };
        if let Some(sea) = wet {
            patch.depth = spots.iter().map(|(_, s)| (sea - s.height) as f32).collect();
            patch.sea = spots
                .iter()
                .map(|(d, _)| put(*d * (radius + sea)))
                .collect();
        }
        if fine {
            let owned = |i: u32, j: u32| ground.dug().any(|v| v.owns(&tile, i, j));
            let rows: Vec<u32> = (0..CELLS)
                .map(|j| (0..CELLS).fold(0, |r, i| r | u32::from(owned(i, j)) << i))
                .collect();
            if rows.iter().any(|r| *r != 0) {
                patch.holes = rows;
            }
        }
        patch
    }

    /// The tile's triangles when the sides in `coarser` lie along tiles half
    /// as fine.
    pub fn triangles(&self, coarser: u8) -> Vec<[u32; 3]> {
        triangles(coarser, |i, j| {
            self.holes.is_empty() || self.holes[j] & 1 << i == 0
        })
    }

    /// What a body stands on here: the tile's own triangles and the ones of
    /// its neighbours that touch its edge, joined at their corners.
    ///
    /// Physics only takes a push that lies between the faces on both sides of
    /// an edge. Without the other side there is nothing to lie between, and
    /// what comes down right on a seam would fall through both tiles.
    pub fn solid(&self, next: &[&Patch], grid: f64) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        const END: usize = CELLS as usize;
        let key = |patch: &Patch, p: Vec3| {
            let p = (p.as_dvec3() + patch.origin - self.origin) / grid;
            [p.x.round() as i64, p.y.round() as i64, p.z.round() as i64]
        };
        let mut points = self.points.clone();
        let mut triangles = self.triangles(0);
        let mut known = HashMap::new();
        for k in 0..=END {
            for i in [at(k, 0), at(k, END), at(0, k), at(END, k)] {
                known.insert(key(self, points[i]), i as u32);
            }
        }
        let edge: HashSet<[i64; 3]> = known.keys().copied().collect();
        for patch in next {
            let shift = (patch.origin - self.origin).as_vec3();
            for t in patch.triangles(0) {
                let corners = t.map(|k| patch.points[k as usize]);
                let keys = corners.map(|p| key(patch, p));
                if !keys.iter().any(|k| edge.contains(k)) {
                    continue;
                }
                triangles.push([0, 1, 2].map(|n| {
                    *known.entry(keys[n]).or_insert_with(|| {
                        points.push(corners[n] + shift);
                        points.len() as u32 - 1
                    })
                }));
            }
        }
        (points, triangles)
    }

    /// The same for the sea, only where there is some.
    pub fn sea_triangles(&self, coarser: u8) -> Vec<[u32; 3]> {
        if self.sea.is_empty() {
            return Vec::new();
        }
        triangles(coarser, |i, j| {
            // Two cells wide, so both sides of a seam agree on it.
            let wide = |v: usize| (v & !1, (v & !1) + 2);
            let ((a, b), (c, d)) = (wide(i), wide(j));
            (c..=d).any(|j| (a..=b).any(|i| f64::from(self.depth[at(i, j)]) > -SHORE))
        })
    }
}

/// Triangles for the cells `keep` says, counted outwards. Odd corners on a
/// side with a coarser tile are left out, so the edge is the same line.
pub fn triangles(coarser: u8, keep: impl Fn(usize, usize) -> bool) -> Vec<[u32; 3]> {
    const END: usize = CELLS as usize;
    let index = |i: usize, j: usize| {
        let (mut i, mut j) = (i, j);
        if i == 0 && coarser & 1 != 0 || i == END && coarser & 2 != 0 {
            j &= !1;
        } else if j == 0 && coarser & 4 != 0 || j == END && coarser & 8 != 0 {
            i &= !1;
        }
        at(i, j) as u32
    };
    let mut out = Vec::with_capacity(END * END * 2);
    for j in 0..END {
        for i in 0..END {
            if !keep(i, j) {
                continue;
            }
            let (p, q) = (index(i, j), index(i + 1, j));
            let (r, s) = (index(i, j + 1), index(i + 1, j + 1));
            for t in [[p, q, r], [s, r, q]] {
                if t[0] != t[1] && t[1] != t[2] && t[2] != t[0] {
                    out.push(t);
                }
            }
        }
    }
    out
}

/// How far a tile's triangles are off the ground: looked at in the middle of
/// each, with half as much again for what is finer, and no less than what
/// was put there by hand could hide.
fn off(ground: &Ground, near: &Near, tile: &Tile, heights: &[f64]) -> f64 {
    let grain = ground.grain_of(tile.level);
    let sag = grain * grain / (4.0 * ground.radius());
    let mut most = 0f64;
    for j in 0..CELLS as usize {
        for i in 0..CELLS as usize {
            let (q, r) = (heights[at(i + 1, j)], heights[at(i, j + 1)]);
            // Between two lattice points that the next level has.
            let t = tile.children()[0].bits();
            let dir = crate::sphere::corner(
                tile.face,
                t,
                i64::from(tile.x * CELLS + i as u32) * 2 + 1,
                i64::from(tile.y * CELLS + j as u32) * 2 + 1,
            );
            let real = (ground.summary(near, dir)).unwrap_or_else(|| ground.height_in(near, dir));
            most = most.max((real - (q + r) * 0.5).abs());
        }
    }
    (most * 1.5)
        .max(ground.slack_by_hand(near, grain))
        .min(ground.slack(near, grain))
        + sag
}

impl Opening {
    pub fn new(ground: &Ground, volume: &Volume, turn: DQuat) -> Self {
        let grid = grid(ground.radius());
        let skin = volume.skin();
        let origin = snap(turn * volume.origin(), grid);
        let put = |p: DVec3| (snap(turn * p, grid) - origin).as_vec3();
        let mut open = Self {
            origin,
            points: skin.corners.iter().map(|c| put(c.at)).collect(),
            normals: (skin.corners.iter())
                .map(|c| (turn * c.normal).as_vec3())
                .collect(),
            colors: (skin.corners.iter())
                .map(|c| [c.color[0], c.color[1], c.color[2], c.rock])
                .collect(),
            more: (skin.corners.iter())
                .map(|c| [c.plants, (c.at.length() - ground.radius()) as f32])
                .collect(),
            ground: skin.triangles.len(),
            triangles: skin.triangles,
        };
        // The rim has more corners than the ground along it, all on the same
        // line but for the last bit. A lip under it covers that bit.
        let lip = grid * 64.0;
        let rim = volume.rim(&open.triangles);
        for [a, b] in rim {
            let base = open.points.len() as u32;
            for k in [a, b] {
                let c = &skin.corners[k as usize];
                let down = c.at * (1.0 - lip / c.at.length());
                open.points.push(put(down));
                open.normals.push(open.normals[k as usize]);
                open.colors.push(open.colors[k as usize]);
                open.more.push(open.more[k as usize]);
            }
            open.triangles.push([b, a, base]);
            open.triangles.push([b, base, base + 1]);
        }
        open
    }
}

/// Every triangle of a cut as one mesh, for a body far enough away that one
/// origin does for all of it: points from the planet's middle.
pub struct Whole<'a> {
    pub patches: Vec<(&'a Patch, u8)>,
}

impl<'a> Whole<'a> {
    pub fn new(cut: &Cut, patch: impl Fn(&Tile) -> Option<&'a Patch>) -> Option<Self> {
        let patches = (cut.leaves().iter())
            .map(|t| patch(t).map(|p| (p, cut.coarser(t))))
            .collect::<Option<Vec<_>>>()?;
        Some(Self { patches })
    }
}

/// Edges of a whole surface that don't meet exactly one other, and how wide
/// the gaps there are. None of them is a surface without a seam.
pub fn seams<'a>(patches: impl Iterator<Item = (&'a Patch, u8)>, grid: f64) -> Vec<[DVec3; 2]> {
    let mut edges = HashMap::<[[i64; 3]; 2], i32>::new();
    for (patch, coarser) in patches {
        let whole: Vec<[i64; 3]> = (patch.points.iter())
            .map(|p| {
                let p = (p.as_dvec3() + patch.origin) / grid;
                [p.x.round() as i64, p.y.round() as i64, p.z.round() as i64]
            })
            .collect();
        for t in patch.triangles(coarser) {
            let t = t.map(|k| whole[k as usize]);
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if a < b {
                    *edges.entry([a, b]).or_default() += 1;
                } else if b < a {
                    *edges.entry([b, a]).or_default() -= 1;
                }
            }
        }
    }
    (edges.into_iter().filter(|(_, n)| *n != 0))
        .map(|(e, _)| e.map(|p| DVec3::from_array(p.map(|c| c as f64 * grid))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cut::{Look, Scene, plan};
    use crate::doc::{Dig, Planet, Site};
    use crate::sphere::from_lat_lon;
    use std::cell::RefCell;
    use std::sync::Arc;

    fn small() -> Planet {
        Planet {
            radius: 300.0,
            cell: 2.0,
            ..Planet::default()
        }
    }

    #[test]
    fn what_is_stood_on_has_both_sides_of_every_edge() {
        let ground = Ground::new(Arc::new(small()));
        // In a face, over the edge of one, and where only three meet.
        for at in [[3.0, 7.0], [0.0, 44.9], [35.26, 45.0], [0.0, 0.0]] {
            let tile = Tile::at(from_lat_lon(at), ground.finest);
            let make = |t: Tile| Patch::new(&ground, t, DQuat::IDENTITY);
            let own = make(tile);
            let next: Vec<Patch> = tile.around().into_iter().map(make).collect();
            let next: Vec<&Patch> = next.iter().collect();
            let (points, triangles) = own.solid(&next, grid(300.0));
            assert_eq!(points[..own.points.len()], own.points);
            let mut sides = HashMap::<[u32; 2], i32>::new();
            for t in &triangles {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    *sides.entry([a, b]).or_default() += 1;
                }
            }
            for t in own.triangles(0) {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    assert_eq!(sides[&[a, b]], 1);
                    assert_eq!(sides.get(&[b, a]), Some(&1), "{at:?}");
                }
            }
        }
    }

    /// Loads all a view wants and answers with what it shows.
    fn settle(ground: &Ground, eye: DVec3, turn: DQuat) -> (Cut, HashMap<Tile, Patch>) {
        let have = RefCell::new(HashMap::<Tile, Patch>::new());
        let mut cut = Cut::default();
        loop {
            let known = |t: &Tile| have.borrow().get(t).map(|p| p.known);
            let scene = Scene {
                radius: ground.radius(),
                finest: ground.finest,
                volumes: &ground.volumes,
                known: &known,
                allowed: 1.0,
                most: 3000,
            };
            let look = Look {
                eye,
                pixels: 900.0,
                allow: 2.0,
            };
            let next = plan(&[look], &scene, &cut);
            cut = next.cut;
            if next.missing.is_empty() {
                return (cut, have.into_inner());
            }
            for t in next.missing {
                let patch = Patch::new(ground, t, turn);
                have.borrow_mut().insert(t, patch);
            }
        }
    }

    #[test]
    fn a_mixed_cut_is_one_surface_without_a_seam() {
        let ground = Ground::new(Arc::new(small()));
        let turn = DQuat::from_euler(glam::EulerRot::XYZ, 0.3, 1.1, -0.4);
        let grid = grid(ground.radius());
        let mut levels = 0;
        for at in [[0.0, 0.0], [90.0, 0.0], [35.3, 45.0], [0.0, 45.0]] {
            let eye = from_lat_lon(at) * (ground.radius() + 30.0);
            let (cut, have) = settle(&ground, eye, turn);
            let shown = cut.leaves();
            levels = levels.max(shown.iter().map(|t| t.level).max().unwrap());
            let open = seams(shown.iter().map(|t| (&have[t], cut.coarser(t))), grid);
            assert!(open.is_empty(), "{at:?}: {} open edges", open.len());
        }
        assert!(levels >= 3);
    }

    #[test]
    fn a_seam_that_isnt_stitched_is_found() {
        let ground = Ground::new(Arc::new(small()));
        let mut cut = Cut::default();
        cut.split.insert(Tile::root(0));
        let have: Vec<Patch> = (cut.leaves().into_iter())
            .map(|t| Patch::new(&ground, t, DQuat::IDENTITY))
            .collect();
        let grid = grid(ground.radius());
        assert!(!seams(have.iter().map(|p| (p, 0)), grid).is_empty());
        let right = have.iter().map(|p| (p, cut.coarser(&p.tile)));
        assert!(seams(right, grid).is_empty());
    }

    #[test]
    fn a_shared_corner_lands_on_one_pixel_from_any_origin() {
        // What a card does with it: origin less the view's, plus the corner.
        let ground = Ground::new(Arc::new(Planet::default()));
        let g = grid(ground.radius());
        let a = Tile::at(from_lat_lon([0.0, 44.9]), 6);
        let b = (0..4)
            .filter_map(|k| a.next(crate::sphere::SIDES[k]))
            .find(|t| t.face != a.face)
            .unwrap();
        let (a, b) = [a, b]
            .map(|t| Patch::new(&ground, t, DQuat::IDENTITY))
            .into();
        for view in [
            [0.0, 0.0, 0.0],
            [1500.25, -700.0, 1300.5],
            [-9000.0, 2.0, 40.0],
        ] {
            let view = snap(DVec3::from_array(view), g);
            let drawn = |p: &Patch| -> Vec<[u32; 3]> {
                let to = (p.origin - view).as_vec3();
                p.points
                    .iter()
                    .map(|c| (to + *c).to_array().map(f32::to_bits))
                    .collect()
            };
            let (x, y) = (drawn(&a), drawn(&b));
            assert_eq!(x.iter().filter(|c| y.contains(c)).count(), SIDE);
        }
    }

    #[test]
    fn digging_shows_as_an_opening_near_by_and_as_a_dent_from_far() {
        let mut planet = small();
        planet.land.mountains = 0.0;
        planet.sites.push(Site {
            id: "pit".into(),
            at: [20.0, 10.0],
            cells: 24,
            down: 24.0,
            up: 24.0,
            digs: vec![Dig {
                id: 1,
                fill: false,
                from: [0.0, 0.0, 0.0],
                to: [0.0, 0.0, 0.0],
                size: 9.0,
            }],
            ..Site::default()
        });
        let ground = Ground::new(Arc::new(planet));
        let volume = ground.volumes[0].clone();
        let at = volume.middle();
        let grown = ground.height(at);
        // From orbit.
        let (cut, have) = settle(&ground, at * 30_000.0, DQuat::IDENTITY);
        assert!(!cut.opens(&volume));
        assert!(cut.leaves().iter().all(|t| have[t].holes.is_empty()));
        // From above it, all its tiles at once, and no cell twice or never.
        let (cut, have) = settle(&ground, at * 340.0, DQuat::IDENTITY);
        assert!(cut.opens(&volume));
        let shown = cut.leaves();
        let holes: u32 = (shown.iter())
            .flat_map(|t| &have[t].holes)
            .map(|r| r.count_ones())
            .sum();
        assert_eq!(holes, 24 * 24);
        // One level up, the top of what is left there.
        let over = Patch::new(&ground, volume.parents()[0], DQuat::IDENTITY);
        assert!(over.known.low < grown - 5.0);
        let open = Opening::new(&ground, &volume, DQuat::IDENTITY);
        assert!(open.ground > 500 && open.triangles.len() > open.ground);
        // Together they have no wider gap than the lip covers.
        let grid = grid(ground.radius());
        let edges = seams(shown.iter().map(|t| (&have[t], cut.coarser(t))), grid);
        assert_eq!(edges.len(), 4 * 24);
    }

    #[test]
    fn the_same_sea_on_both_sides_of_a_seam() {
        let ground = Ground::new(Arc::new(small()));
        let eye = from_lat_lon([10.0, 40.0]) * (ground.radius() + 20.0);
        let (cut, have) = settle(&ground, eye, DQuat::IDENTITY);
        let grid = grid(ground.radius());
        let mut edges = HashMap::<[[i64; 3]; 2], i32>::new();
        let mut depth = HashMap::<[i64; 3], f32>::new();
        for t in cut.leaves() {
            let p = &have[&t];
            let at = |k: u32| {
                let v = (p.sea[k as usize].as_dvec3() + p.origin) / grid;
                [v.x.round() as i64, v.y.round() as i64, v.z.round() as i64]
            };
            for t in p.sea_triangles(cut.coarser(&t)) {
                for k in t {
                    let was = *depth.entry(at(k)).or_insert(p.depth[k as usize]);
                    assert_eq!(was, p.depth[k as usize]);
                }
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    let (a, b) = (at(a), at(b));
                    *edges.entry([a.min(b), a.max(b)]).or_default() += if a < b { 1 } else { -1 };
                }
            }
        }
        // It ends under the land and nowhere else.
        for (edge, n) in edges {
            if n != 0 {
                assert!(
                    edge.iter().all(|p| depth[p] < 0.01),
                    "{:?}",
                    edge.map(|p| depth[&p])
                );
            }
        }
    }
}
