//! Joins rings into triangles: the drawn ones with their normals and texture
//! places, and the solid ones, which share every corner they can.

use crate::caps;
use crate::compile::{Ring, Trouble, TroubleKind};
use crate::path::arr;
use crate::profile::{Line, Profile, Surface};
use glam::DVec3;

/// Rings and metres in one stretch that is drawn and culled together.
const PAGE_RINGS: usize = 64;
const PAGE_METRES: f64 = 64.0;

/// Triangles of one surface.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Batch {
    /// Which of the profile's surfaces.
    pub surface: usize,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

/// One stretch of the corridor as it is drawn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    /// Metres along at its start and end.
    pub from: f64,
    pub to: f64,
    pub batches: Vec<Batch>,
}

impl Page {
    pub fn triangles(&self) -> usize {
        self.batches.iter().map(|b| b.indices.len() / 3).sum()
    }

    pub(crate) fn batch(&mut self, surface: usize) -> &mut Batch {
        let at = match self.batches.iter().position(|b| b.surface == surface) {
            Some(at) => at,
            None => {
                self.batches.push(Batch {
                    surface,
                    ..Batch::default()
                });
                self.batches.len() - 1
            }
        };
        &mut self.batches[at]
    }
}

/// What the corridor collides as: one closed-up set of triangles.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Solid {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

fn unit(v: DVec3) -> DVec3 {
    let long = v.length();
    if long > 1e-12 { v / long } else { DVec3::Y }
}

/// How far along its texture a place is. A closed corridor stretches the
/// repeat a little, so the texture meets itself at the join.
struct Weave {
    every: f64,
}

impl Weave {
    fn new(surface: &Surface, length: f64, closed: bool) -> Self {
        let every = f64::from(surface.repeat[1]);
        let every = if every > 1e-3 { every } else { 1.0 };
        let every = if closed {
            length / (length / every).round().max(1.0)
        } else {
            every
        };
        Self { every }
    }

    /// Counted from a whole repeat near `from`, so a long corridor keeps its
    /// fine detail in 32 bits.
    fn v(&self, along: f64, from: f64) -> f64 {
        (from / self.every).floor() - along / self.every
    }
}

/// Metres across a strip at each of its points, for one width.
fn across(line: &Line, width: f64) -> Vec<f64> {
    let n = line.points.len();
    let mut out = vec![0.0];
    for e in 0..line.edges() {
        let (a, b) = (line.point(e, width), line.point((e + 1) % n, width));
        out.push(out[e] + libm::hypot(b[0] - a[0], b[1] - a[1]));
    }
    out
}

pub(crate) fn pages(
    rings: &[Ring],
    lines: &[Line],
    profile: &Profile,
    closed: bool,
) -> Result<Vec<Page>, Trouble> {
    let last = rings.len() - 1;
    let length = rings[last].along;
    let mut out = Vec::new();
    let mut start = 0;
    while start < last {
        let mut end = start + 1;
        while end < last
            && end - start < PAGE_RINGS
            && rings[end + 1].along - rings[start].along <= PAGE_METRES
        {
            end += 1;
        }
        let mut page = Page {
            from: rings[start].along,
            to: rings[end].along,
            ..Page::default()
        };
        for line in lines.iter().filter(|l| l.drawn) {
            skin(rings, line, profile, length, closed, start, end, &mut page)?;
        }
        if !closed {
            for (at, first) in [(0, true), (last, false)] {
                if (first && start == 0) || (!first && end == last) {
                    cap(&rings[at], lines, profile, first, &mut page)?;
                }
            }
        }
        out.push(page);
        start = end;
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn skin(
    rings: &[Ring],
    line: &Line,
    profile: &Profile,
    length: f64,
    closed: bool,
    start: usize,
    end: usize,
    page: &mut Page,
) -> Result<(), Trouble> {
    let last = rings.len() - 1;
    let n = line.points.len();
    let edges = line.edges();
    let surface = &profile
        .surfaces
        .get(line.surface)
        .cloned()
        .unwrap_or_default();
    let weave = Weave::new(surface, length, closed);
    let from = rings[start].along;
    // Which way the surface runs along the corridor at a corner.
    let along = |i: usize, p: usize| {
        let (a, b) = match (i, closed) {
            (0, true) | (_, true) if i == 0 || i == last => (last - 1, 1),
            (0, _) => (0, 1),
            (i, _) if i == last => (last - 1, last),
            (i, _) => (i - 1, i + 1),
        };
        let step = |a: usize, b: usize| rings[b].point(line, p) - rings[a].point(line, p);
        if a > b {
            step(a, last) + step(0, b)
        } else {
            step(a, b)
        }
    };
    let lean = |i: usize, e: usize| {
        let (p, q) = (e, (e + 1) % n);
        let side = rings[i].point(line, q) - rings[i].point(line, p);
        [unit(side.cross(along(i, p))), unit(side.cross(along(i, q)))]
    };
    let batch = page.batch(line.surface);
    // A round strip has one corner per point; the rest have two per edge.
    let columns: Vec<usize> = if line.smooth {
        (0..=edges).collect()
    } else {
        (0..edges).flat_map(|e| [e, e + 1]).collect()
    };
    let base = batch.positions.len() as u32;
    for (i, ring) in rings.iter().enumerate().take(end + 1).skip(start) {
        let metres = across(line, ring.width);
        let whole = metres[edges].max(1e-9);
        let every = f64::from(surface.repeat[0]);
        let edge: Vec<[DVec3; 2]> = (0..edges).map(|e| lean(i, e)).collect();
        for (c, &p) in columns.iter().enumerate() {
            let normal = if line.smooth {
                let before = (p > 0)
                    .then(|| p - 1)
                    .or_else(|| line.closed.then(|| edges - 1));
                let after = (p < edges)
                    .then_some(p)
                    .or_else(|| line.closed.then_some(0));
                let sum = before.map_or(DVec3::ZERO, |e| edge[e][1])
                    + after.map_or(DVec3::ZERO, |e| edge[e][0]);
                unit(sum)
            } else {
                edge[c / 2][c % 2]
            };
            let u = if every > 1e-3 {
                metres[p] / every
            } else {
                metres[p] / whole
            };
            batch.positions.push(arr(ring.point(line, p % n)));
            batch.normals.push(arr(normal));
            batch.uvs.push([u as f32, weave.v(ring.along, from) as f32]);
        }
    }
    let wide = columns.len() as u32;
    for i in 0..(end - start) as u32 {
        let pairs: Vec<u32> = if line.smooth {
            (0..edges as u32).collect()
        } else {
            (0..edges as u32).map(|e| e * 2).collect()
        };
        for c in pairs {
            let a = base + i * wide + c;
            let b = a + wide;
            for t in [[a, a + 1, b + 1], [a, b + 1, b]] {
                sound(
                    &batch.positions,
                    &batch.normals,
                    t,
                    &rings[start + i as usize],
                )?;
                batch.indices.extend(t);
            }
        }
    }
    Ok(())
}

/// Refuses a triangle that came out with no size or turned over.
fn sound(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    t: [u32; 3],
    ring: &Ring,
) -> Result<(), Trouble> {
    let p = t.map(|i| crate::path::vec(positions[i as usize]));
    let n = t.iter().fold(DVec3::ZERO, |n, i| {
        n + crate::path::vec(normals[*i as usize])
    });
    let face = (p[1] - p[0]).cross(p[2] - p[0]);
    if face.length() > 1e-9 && face.dot(n) > 0.0 {
        return Ok(());
    }
    Err(Trouble::new(
        TroubleKind::Tight,
        format!(
            "The surface folds over itself at {:.1} m: ease the bend, the bank or the change of width there",
            ring.along
        ),
    )
    .place(ring))
}

fn filled(lines: &[Line], i: usize, ring: &Ring) -> Result<Vec<[(usize, usize); 3]>, Trouble> {
    caps::fill(lines, i, ring.width).ok_or_else(|| {
        Trouble::new(
            TroubleKind::Profile,
            "The ends of the profile can't be closed: move its holes apart, or turn off Close the ends",
        )
    })
}

fn capped(line: &Line) -> bool {
    line.closed && line.caps && !line.inside
}

fn cap(
    ring: &Ring,
    lines: &[Line],
    profile: &Profile,
    first: bool,
    page: &mut Page,
) -> Result<(), Trouble> {
    for (i, line) in lines.iter().enumerate() {
        if !(capped(line) && line.drawn) {
            continue;
        }
        let surface = profile
            .surfaces
            .get(line.surface)
            .cloned()
            .unwrap_or_default();
        let every = [0, 1].map(|a| f64::from(surface.repeat[a]).max(1e-3));
        let every = [
            if surface.repeat[0] > 1e-3 {
                every[0]
            } else {
                every[1]
            },
            every[1],
        ];
        let normal = arr(ring.frame.forward * if first { -1.0 } else { 1.0 });
        let batch = page.batch(line.surface);
        for t in filled(lines, i, ring)? {
            let base = batch.positions.len() as u32;
            for (l, p) in t {
                let at = lines[l].point(p, ring.width);
                batch.positions.push(arr(ring.on(at)));
                batch.normals.push(normal);
                batch
                    .uvs
                    .push([(at[0] / every[0]) as f32, (-at[1] / every[1]) as f32]);
            }
            batch.indices.extend(if first {
                [base, base + 2, base + 1]
            } else {
                [base, base + 1, base + 2]
            });
        }
    }
    Ok(())
}

/// The solid triangles. Every ring corner is there once, so nothing that
/// slides over the corridor meets an edge that isn't one.
pub(crate) fn solid(rings: &[Ring], lines: &[Line], closed: bool) -> Result<Solid, Trouble> {
    let mut out = Solid::default();
    let last = rings.len() - 1;
    let count = if closed { last } else { rings.len() };
    let mut bases = vec![0u32; lines.len()];
    for (l, line) in lines.iter().enumerate().filter(|(_, l)| l.solid) {
        let n = line.points.len() as u32;
        let base = out.positions.len() as u32;
        bases[l] = base;
        for ring in &rings[..count] {
            for p in 0..line.points.len() {
                out.positions.push(arr(ring.point(line, p)));
            }
        }
        for i in 0..last as u32 {
            let (near, far) = (base + i * n, base + (i + 1) % count as u32 * n);
            for e in 0..line.edges() as u32 {
                let f = (e + 1) % n;
                out.indices.extend([near + e, near + f, far + f]);
                out.indices.extend([near + e, far + f, far + e]);
            }
        }
    }
    if closed {
        return Ok(out);
    }
    for (i, line) in lines.iter().enumerate() {
        if !(capped(line) && line.solid) {
            continue;
        }
        // A hole that isn't solid still cuts the end, so it needs corners.
        for (ring, at, first) in [(&rings[0], 0, true), (&rings[last], last as u32, false)] {
            for t in filled(lines, i, ring)? {
                let mut corner = |(l, p): (usize, usize)| {
                    if lines[l].solid {
                        bases[l] + at * lines[l].points.len() as u32 + p as u32
                    } else {
                        out.positions.push(arr(ring.point(&lines[l], p)));
                        out.positions.len() as u32 - 1
                    }
                };
                let [a, b, c] = t.map(&mut corner);
                out.indices
                    .extend(if first { [a, c, b] } else { [a, b, c] });
            }
        }
    }
    Ok(out)
}
