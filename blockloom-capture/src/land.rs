//! Open land: the ground as a height for every spot, and what stands on it.
//! Where something hid the ground nothing is known, and it says so.

use crate::model::Model;
use crate::pieces::{Kind, Segment, segments_of};
use crate::surface::{Mesh, islands};
use crate::view::View;
use glam::{Vec2, Vec3};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Land {
    /// The lowest corner, and how far apart heights are.
    pub lo: Vec2,
    pub step: f32,
    /// Heights along each side.
    pub size: [usize; 2],
    /// Metres up, everywhere. Where nobody looked it is only laid over from
    /// beside.
    pub heights: Vec<f32>,
    pub known: Vec<bool>,
}

impl Land {
    pub fn at(&self, x: f32, z: f32) -> Option<f32> {
        let p = (Vec2::new(x, z) - self.lo) / self.step;
        if p.x < 0.0 || p.y < 0.0 {
            return None;
        }
        let (i, j) = (p.x as usize, p.y as usize);
        if i + 1 >= self.size[0] || j + 1 >= self.size[1] {
            return None;
        }
        let (u, v) = (p.x.fract(), p.y.fract());
        let h = |i: usize, j: usize| self.heights[j * self.size[0] + i];
        let top = h(i, j) * (1.0 - u) + h(i + 1, j) * u;
        let low = h(i, j + 1) * (1.0 - u) + h(i + 1, j + 1) * u;
        Some(top * (1.0 - v) + low * v)
    }

    /// Share of it that was seen.
    pub fn share(&self) -> f32 {
        self.known.iter().filter(|k| **k).count() as f32 / self.known.len().max(1) as f32
    }

    pub fn spot(&self, i: usize, j: usize) -> Vec3 {
        let p = self.lo + Vec2::new(i as f32, j as f32) * self.step;
        Vec3::new(p.x, self.heights[j * self.size[0] + i], p.y)
    }

    /// The ground as a mesh, for looking at and painting.
    pub fn model(&self, dense: f32) -> Model {
        let [w, h] = self.size;
        let wide = Vec2::new((w - 1) as f32, (h - 1) as f32) * self.step;
        let most = crate::model::MOST as f32 / 2.0;
        let dense = dense.min(most / wide.max_element());
        let mut out = Model {
            size: [wide.x, wide.y].map(|v| ((v * dense / 4.0).ceil() * 4.0) as u32),
            ..Model::default()
        };
        for j in 0..h {
            for i in 0..w {
                let near = |i: usize, j: usize| self.heights[j.min(h - 1) * w + i.min(w - 1)];
                let dx = near(i + 1, j) - near(i.saturating_sub(1), j);
                let dz = near(i, j + 1) - near(i, j.saturating_sub(1));
                out.positions.push(self.spot(i, j));
                out.normals
                    .push(Vec3::new(-dx, 2.0 * self.step, -dz).normalize());
                out.uvs.push(Vec2::new(
                    i as f32 / (w - 1) as f32,
                    j as f32 / (h - 1) as f32,
                ));
            }
        }
        for j in 0..h - 1 {
            for i in 0..w - 1 {
                let a = j * w + i;
                let four = [a, a + 1, a + w, a + w + 1];
                let word = four.iter().any(|n| !self.known[*n]);
                let [a, b, c, d] = four.map(|n| n as u32);
                out.triangles.extend([[a, c, b], [b, c, d]]);
                out.authored.extend([word; 2]);
            }
        }
        out
    }
}

/// How steep ground may be before it is taken for something on it.
const STEEP: f32 = 1.0;

/// Parts land from what stands on it.
pub fn split(mesh: &Mesh, views: &[&View], cell: f32) -> Result<(Land, Vec<Segment>, f32), String> {
    let step = cell * 1.5;
    let mut lo = Vec2::INFINITY;
    let mut hi = Vec2::NEG_INFINITY;
    for p in &mesh.positions {
        lo = lo.min(Vec2::new(p.x, p.z));
        hi = hi.max(Vec2::new(p.x, p.z));
    }
    let size = [0, 1].map(|a| (((hi[a] - lo[a]) / step).ceil() as usize + 1).clamp(2, 2048));
    let count = size[0] * size[1];
    // The lowest thing that faces up in every cell.
    let mut low = vec![f32::INFINITY; count];
    for t in 0..mesh.triangles.len() {
        if mesh.way(t).normalize_or_zero().y < 0.45 {
            continue;
        }
        let p = mesh.middle(t);
        let at = ((Vec2::new(p.x, p.z) - lo) / step).round();
        let n = (at.y as usize).min(size[1] - 1) * size[0] + (at.x as usize).min(size[0] - 1);
        low[n] = low[n].min(p.y);
    }
    // Ground doesn't jump: whatever is higher than a hill could be from
    // anything lower around it stands on the ground.
    let mut ground = low.clone();
    let mut wave = low.clone();
    let slope = STEEP * step;
    // The lowest cone over every spot, by sweeping both ways.
    for _ in 0..2 {
        for (dj, di) in [(1i64, 1i64), (-1, -1), (1, -1), (-1, 1)] {
            let js: Vec<usize> = if dj > 0 {
                (0..size[1]).collect()
            } else {
                (0..size[1]).rev().collect()
            };
            let is: Vec<usize> = if di > 0 {
                (0..size[0]).collect()
            } else {
                (0..size[0]).rev().collect()
            };
            for j in &js {
                for i in &is {
                    let n = j * size[0] + i;
                    let x = *i as i64 - di;
                    let y = *j as i64 - dj;
                    if x >= 0 && x < size[0] as i64 {
                        wave[n] = wave[n].min(wave[j * size[0] + x as usize] + slope);
                    }
                    if y >= 0 && y < size[1] as i64 {
                        wave[n] = wave[n].min(wave[y as usize * size[0] + i] + slope);
                    }
                }
            }
        }
    }
    for n in 0..count {
        if low[n] > wave[n] + cell * 1.5 {
            ground[n] = f32::INFINITY;
        }
    }
    // An island of high ground with a cliff all round is a rock's top.
    drop_tops(&mut ground, size, step);
    let too_little = |ground: &[f32]| ground.iter().filter(|h| h.is_finite()).count() * 5 < count;
    let little =
        "There is hardly any ground in there: turn Open land off, or work on a smaller part";
    if too_little(&ground) {
        return Err(little.into());
    }
    let laid = |ground: &[f32]| Land {
        lo,
        step,
        size,
        heights: lay(ground, size),
        known: ground.iter().map(|h| h.is_finite()).collect(),
    };
    // The foot of a rock is no steeper than a hill. What a rock rests on was
    // never seen, so the ground there goes by what is round it.
    let first = laid(&ground);
    for t in 0..mesh.triangles.len() {
        let p = mesh.middle(t);
        let Some(h) = first.at(p.x, p.z) else {
            continue;
        };
        if (cell * 1.6..cell * 5.0).contains(&(p.y - h)) {
            let at = ((Vec2::new(p.x, p.z) - lo) / step).round();
            let (i, j) = (at.x as usize, at.y as usize);
            for y in j.saturating_sub(1)..(j + 2).min(size[1]) {
                for x in i.saturating_sub(1)..(i + 2).min(size[0]) {
                    ground[y * size[0] + x] = f32::INFINITY;
                }
            }
        }
    }
    if too_little(&ground) {
        return Err(little.into());
    }
    let mut land = laid(&ground);
    look_under(&mut land, views, cell);
    // What is clear of the ground is something on it.
    let above: Vec<u32> = (0..mesh.triangles.len())
        .filter(|t| {
            let p = mesh.middle(*t);
            let at = land.at(p.x, p.z);
            at.is_none_or(|h| p.y > h + cell * 1.6)
        })
        .map(|t| t as u32)
        .collect();
    let part = mesh.part(above.iter().map(|t| *t as usize));
    let island = islands(&part);
    let mut groups: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (n, of) in island.iter().enumerate() {
        groups.entry(*of).or_default().push(above[n]);
    }
    let least = (cell * 6.0).powi(2);
    let (found, crumbs) = segments_of(mesh, groups.into_values(), least, "Rock");
    debug_assert!(found.iter().all(|s| s.kind == Kind::Thing));
    Ok((land, found, crumbs))
}

/// Drops patches of ground that stand on a cliff over what is around them.
fn drop_tops(ground: &mut [f32], [w, h]: [usize; 2], step: f32) {
    let mut of = vec![usize::MAX; ground.len()];
    let mut patches: Vec<Vec<usize>> = Vec::new();
    for start in 0..ground.len() {
        if of[start] != usize::MAX || !ground[start].is_finite() {
            continue;
        }
        let id = patches.len();
        let (mut own, mut at) = (vec![start], 0);
        of[start] = id;
        while at < own.len() {
            let n = own[at];
            at += 1;
            let (i, j) = (n % w, n / w);
            for (x, y) in [
                (i.wrapping_sub(1), j),
                (i + 1, j),
                (i, j.wrapping_sub(1)),
                (i, j + 1),
            ] {
                if x < w && y < h {
                    let o = y * w + x;
                    if of[o] == usize::MAX && (ground[o] - ground[n]).abs() < step * 1.5 {
                        of[o] = id;
                        own.push(o);
                    }
                }
            }
        }
        patches.push(own);
    }
    let Some(largest) = (0..patches.len()).max_by_key(|n| patches[*n].len()) else {
        return;
    };
    for (n, own) in patches.iter().enumerate() {
        if n != largest && own.len() * 4 < patches[largest].len() {
            // Its own height against the main ground nearest to it.
            let (i, j) = (own[0] % w, own[0] / w);
            let near = patches[largest].iter().min_by_key(|o| {
                let (x, y) = (*o % w, *o / w);
                x.abs_diff(i).pow(2) + y.abs_diff(j).pow(2)
            });
            let high = near.is_some_and(|o| ground[own[0]] > ground[*o] + step * 3.0);
            if high || own.len() < 6 {
                for o in own {
                    ground[*o] = f32::INFINITY;
                }
            }
        }
    }
}

/// Lays unknown ground smoothly between what is known.
fn lay(ground: &[f32], [w, h]: [usize; 2]) -> Vec<f32> {
    // Coarse to fine gives a start, then each settles between its neighbours.
    let mut levels = vec![(
        [w, h],
        ground
            .iter()
            .map(|v| {
                if v.is_finite() {
                    (*v, 1.0f32)
                } else {
                    (0.0, 0.0)
                }
            })
            .collect::<Vec<_>>(),
    )];
    while levels[levels.len() - 1].0 != [1, 1] {
        let ([w, h], last) = &levels[levels.len() - 1];
        let half = [w.div_ceil(2), h.div_ceil(2)];
        let mut next = vec![(0.0f32, 0.0f32); half[0] * half[1]];
        for y in 0..*h {
            for x in 0..*w {
                let (v, sure) = last[y * w + x];
                let to = &mut next[y / 2 * half[0] + x / 2];
                to.0 += v * sure;
                to.1 += sure;
            }
        }
        for v in &mut next {
            if v.1 > 0.0 {
                *v = (v.0 / v.1, 1.0);
            }
        }
        levels.push((half, next));
    }
    let mut above = levels.pop().unwrap_or_default();
    while let Some((size, mut own)) = levels.pop() {
        for y in 0..size[1] {
            for x in 0..size[0] {
                let v = &mut own[y * size[0] + x];
                if v.1 == 0.0 {
                    *v = (above.1[y / 2 * above.0[0] + x / 2].0, 1.0);
                }
            }
        }
        above = (size, own);
    }
    let mut out: Vec<f32> = above.1.iter().map(|v| v.0).collect();
    for _ in 0..400 {
        for n in 0..out.len() {
            if ground[n].is_finite() {
                continue;
            }
            let (i, j) = (n % w, n / w);
            let pick = |x: usize, y: usize| out[y * w + x];
            let sum = pick(i.saturating_sub(1), j)
                + pick((i + 1).min(w - 1), j)
                + pick(i, j.saturating_sub(1))
                + pick(i, (j + 1).min(h - 1));
            out[n] = sum / 4.0;
        }
    }
    out
}

/// Laid ground may not stick up into air that shots looked through.
fn look_under(land: &mut Land, views: &[&View], cell: f32) {
    let [w, h] = land.size;
    for j in 0..h {
        for i in 0..w {
            if land.known[j * w + i] {
                continue;
            }
            let mut p = land.spot(i, j);
            for _ in 0..12 {
                let through = views.iter().any(|view| {
                    let Some(depth) = &view.depth else {
                        return false;
                    };
                    let local = view.pose.within(p.as_dvec3());
                    let Some(px) = view.deep.see(local) else {
                        return false;
                    };
                    let Some((seen, _)) = depth.around(px) else {
                        return false;
                    };
                    let deep = view.deep.deep(local);
                    f64::from(seen) > deep + 3.0 * view.doubt(deep) + f64::from(cell) * 2.0
                        && depth.steady(px)
                });
                if !through {
                    break;
                }
                p.y -= cell;
            }
            land.heights[j * w + i] = p.y;
        }
    }
}
