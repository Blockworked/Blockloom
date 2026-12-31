//! Pieces as ordinary meshes with room for a texture: slabs with straight
//! openings, boxes, posts, and surfaces just as they were seen.

use crate::pieces::Fit;
use crate::slab::{Oblong, Slab, tiles};
use crate::surface::Mesh;
use glam::{Quat, Vec2, Vec3};
use std::collections::HashMap;

/// The most pixels along a side of one piece's texture.
pub const MOST: u32 = 2048;

const GUTTER: f32 = 2.0;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// From 0 to 1, across and down its texture.
    pub uvs: Vec<Vec2>,
    pub triangles: Vec<[u32; 3]>,
    /// Which triangles are there by their author's word alone.
    pub authored: Vec<bool>,
    /// Pixels of its texture.
    pub size: [u32; 2],
}

impl Model {
    pub fn corners(&self, t: usize) -> [Vec3; 3] {
        self.triangles[t].map(|i| self.positions[i as usize])
    }

    pub fn mesh(&self) -> Mesh {
        Mesh {
            positions: self.positions.clone(),
            triangles: self.triangles.clone(),
        }
    }

    pub fn area(&self) -> f32 {
        self.mesh().area()
    }
}

#[derive(Clone, Copy)]
struct Corner {
    p: Vec3,
    n: Vec3,
    /// Where it lies on its own part of the texture, in metres.
    m: Vec2,
}

#[derive(Default)]
struct Chart {
    triangles: Vec<([Corner; 3], bool)>,
}

impl Chart {
    fn face(&mut self, corners: &[Corner], authored: bool) {
        for k in 2..corners.len() {
            self.triangles
                .push(([corners[0], corners[k - 1], corners[k]], authored));
        }
    }

    fn bounds(&self) -> [Vec2; 2] {
        let mut out = [Vec2::INFINITY, Vec2::NEG_INFINITY];
        for c in self.triangles.iter().flat_map(|(t, _)| t) {
            out = [out[0].min(c.m), out[1].max(c.m)];
        }
        out
    }
}

/// Lays charts side by side on one texture with `dense` pixels a metre, or
/// fewer when that doesn't fit.
fn pack(mut charts: Vec<Chart>, mut dense: f32) -> Model {
    charts.retain(|c| !c.triangles.is_empty());
    if charts.is_empty() {
        return Model::default();
    }
    let bounds: Vec<[Vec2; 2]> = charts.iter().map(Chart::bounds).collect();
    let mut order: Vec<usize> = (0..charts.len()).collect();
    let high = |n: usize| bounds[n][1].y - bounds[n][0].y;
    order.sort_by(|a, b| high(*b).total_cmp(&high(*a)).then(a.cmp(b)));
    let (size, spots) = loop {
        let room = |n: usize| {
            let wide = (bounds[n][1] - bounds[n][0]) * dense;
            Vec2::new(wide.x.max(1.0).ceil(), wide.y.max(1.0).ceil()) + 2.0 * GUTTER
        };
        let area: f32 = order.iter().map(|n| room(*n).element_product()).sum();
        let widest = order.iter().map(|n| room(*n).x).fold(0.0, f32::max);
        let wide = widest.max((area * 1.15).sqrt()).max(16.0);
        let wide = ((wide / 4.0).ceil() * 4.0).min(MOST as f32);
        let (mut at, mut row) = (Vec2::ZERO, 0.0f32);
        let mut spots = vec![Vec2::ZERO; charts.len()];
        for n in &order {
            let r = room(*n);
            if at.x + r.x > wide {
                at = Vec2::new(0.0, at.y + row);
                row = 0.0;
            }
            spots[*n] = at + GUTTER;
            at.x += r.x;
            row = row.max(r.y);
        }
        let tall = ((at.y + row) / 4.0).ceil() * 4.0;
        if widest <= MOST as f32 && tall <= MOST as f32 {
            break ([wide as u32, tall as u32], spots);
        }
        dense *= 0.85;
    };
    let mut out = Model {
        size,
        ..Model::default()
    };
    let whole = Vec2::new(size[0] as f32, size[1] as f32);
    for (n, chart) in charts.iter().enumerate() {
        let mut known: HashMap<[u32; 8], u32> = HashMap::new();
        for (corners, authored) in &chart.triangles {
            let ids = corners.map(|c| {
                let uv = (spots[n] + (c.m - bounds[n][0]) * dense) / whole;
                let key = [c.p.x, c.p.y, c.p.z, c.n.x, c.n.y, c.n.z, uv.x, uv.y].map(f32::to_bits);
                *known.entry(key).or_insert_with(|| {
                    out.positions.push(c.p);
                    out.normals.push(c.n);
                    out.uvs.push(uv);
                    out.positions.len() as u32 - 1
                })
            });
            if ids[0] != ids[1] && ids[1] != ids[2] && ids[2] != ids[0] {
                out.triangles.push(ids);
                out.authored.push(*authored);
            }
        }
    }
    out
}

/// A slab with its openings cut, `thick` deep where they are. Filled, what
/// nobody saw is closed by its author's word.
pub fn slab(slab: &Slab, fill: bool, thick: f32, dense: f32) -> Model {
    let face = &slab.face;
    let way = face.way();
    let tiles = tiles(slab, fill);
    // Corners of others along an edge are corners of this one too, or thin
    // cracks show between them.
    let mut across: HashMap<u32, Vec<f32>> = HashMap::new();
    let mut up: HashMap<u32, Vec<f32>> = HashMap::new();
    for (o, _) in &tiles {
        for v in [o.lo.y, o.hi.y] {
            across
                .entry(v.to_bits())
                .or_default()
                .extend([o.lo.x, o.hi.x]);
        }
        for u in [o.lo.x, o.hi.x] {
            up.entry(u.to_bits()).or_default().extend([o.lo.y, o.hi.y]);
        }
    }
    for list in across.values_mut().chain(up.values_mut()) {
        list.sort_by(f32::total_cmp);
        list.dedup();
    }
    let along = |list: &HashMap<u32, Vec<f32>>, at: f32, from: f32, to: f32| -> Vec<f32> {
        let (lo, hi) = (from.min(to), from.max(to));
        let own = list.get(&at.to_bits()).into_iter().flatten().copied();
        let mut own: Vec<f32> = own.filter(|v| *v > lo && *v < hi).collect();
        if from > to {
            own.reverse();
        }
        std::iter::once(from).chain(own).collect()
    };
    let mut flat = Chart::default();
    let corner = |m: Vec2| Corner {
        p: face.put(m),
        n: way,
        // A texture goes down where the face goes up.
        m: Vec2::new(m.x, -m.y),
    };
    for (Oblong { lo, hi }, seen) in &tiles {
        let mut ring: Vec<Vec2> = Vec::new();
        ring.extend(
            along(&across, lo.y, lo.x, hi.x)
                .into_iter()
                .map(|u| Vec2::new(u, lo.y)),
        );
        ring.extend(
            along(&up, hi.x, lo.y, hi.y)
                .into_iter()
                .map(|v| Vec2::new(hi.x, v)),
        );
        ring.extend(
            along(&across, hi.y, hi.x, lo.x)
                .into_iter()
                .map(|u| Vec2::new(u, hi.y)),
        );
        ring.extend(
            along(&up, lo.x, hi.y, lo.y)
                .into_iter()
                .map(|v| Vec2::new(lo.x, v)),
        );
        if ring.len() == 4 {
            let ring: Vec<Corner> = ring.into_iter().map(corner).collect();
            flat.face(&ring, !seen);
        } else {
            let middle = corner((*lo + *hi) / 2.0);
            for k in 0..ring.len() {
                let next = ring[(k + 1) % ring.len()];
                flat.face(&[middle, corner(ring[k]), corner(next)], !seen);
            }
        }
    }
    let mut charts = vec![flat];
    if thick > 0.0 {
        for opening in &slab.openings {
            let Oblong { lo, hi } = opening.shape;
            let edges = [
                (Vec2::new(hi.x, lo.y), Vec2::new(hi.x, hi.y), true),
                (hi, Vec2::new(lo.x, hi.y), true),
                (Vec2::new(lo.x, hi.y), lo, true),
                (lo, Vec2::new(hi.x, lo.y), !opening.to_floor),
            ];
            for (a, b, there) in edges {
                if !there {
                    continue;
                }
                let long = a.distance(b);
                let (p, q) = (face.put(a), face.put(b));
                let n = (q - p).cross(way).normalize_or(Vec3::Y);
                let at = |p: Vec3, x: f32, y: f32| Corner {
                    p: p - way * y,
                    n: -n,
                    m: Vec2::new(x, y),
                };
                let mut strip = Chart::default();
                strip.face(
                    &[
                        at(p, 0.0, 0.0),
                        at(q, long, 0.0),
                        at(q, long, thick),
                        at(p, 0.0, thick),
                    ],
                    true,
                );
                charts.push(strip);
            }
        }
    }
    pack(charts, dense)
}

/// A box or a post. Sides nobody saw are its author's word.
pub fn simple(fit: &Fit, dense: f32) -> Model {
    let turn = Quat::from_rotation_y(fit.turn.to_radians());
    let half = fit.size / 2.0;
    let put = |p: Vec3| fit.at + turn * p;
    let mut charts = Vec::new();
    if fit.form == crate::spec::Form::Post {
        const SIDES: usize = 28;
        let radius = half.x;
        let round = |k: usize| {
            let a = std::f32::consts::TAU * k as f32 / SIDES as f32;
            Vec3::new(a.cos(), 0.0, a.sin())
        };
        let mut wrap = Chart::default();
        let mut caps = [Chart::default(), Chart::default()];
        for k in 0..SIDES {
            let (a, b) = (round(k), round(k + 1));
            let at = |w: Vec3, k: usize, y: f32| Corner {
                p: put(w * radius + Vec3::Y * y),
                n: turn * w,
                m: Vec2::new(std::f32::consts::TAU * radius * k as f32 / SIDES as f32, -y),
            };
            wrap.face(
                &[
                    at(a, k, -half.y),
                    at(a, k, half.y),
                    at(b, k + 1, half.y),
                    at(b, k + 1, -half.y),
                ],
                false,
            );
            for (n, sign) in [-1.0f32, 1.0].into_iter().enumerate() {
                let cap = |w: Vec3| Corner {
                    p: put(w * radius + Vec3::Y * half.y * sign),
                    n: Vec3::Y * sign,
                    m: Vec2::new(w.x, w.z) * radius,
                };
                let (p, q) = if n == 0 { (a, b) } else { (b, a) };
                caps[n].face(&[cap(Vec3::ZERO), cap(p), cap(q)], !fit.sides[2 + n]);
            }
        }
        charts.push(wrap);
        charts.extend(caps);
        return pack(charts, dense);
    }
    for axis in 0..3 {
        for (n, sign) in [-1.0f32, 1.0].into_iter().enumerate() {
            let mut way = Vec3::ZERO;
            way[axis] = sign;
            let v = if axis == 1 { Vec3::Z * -sign } else { Vec3::Y };
            let u = v.cross(way);
            let corner = |a: f32, b: f32| {
                let local = (way + u * a + v * b) * half;
                Corner {
                    p: put(local),
                    n: turn * way,
                    m: Vec2::new(local.dot(u), -local.dot(v)),
                }
            };
            let mut chart = Chart::default();
            chart.face(
                &[
                    corner(-1.0, -1.0),
                    corner(1.0, -1.0),
                    corner(1.0, 1.0),
                    corner(-1.0, 1.0),
                ],
                !fit.sides[axis * 2 + n],
            );
            charts.push(chart);
        }
    }
    pack(charts, dense)
}

/// A rim longer than this is closed to its middle, which is quicker.
const RIM: usize = 400;

/// The triangles with the least area between them that close a rim, so a bent
/// one isn't crossed by its own cap.
fn least(rim: &[u32], positions: &[Vec3]) -> Vec<[u32; 3]> {
    let count = rim.len();
    let p: Vec<Vec3> = rim.iter().map(|i| positions[*i as usize]).collect();
    // The cost of closing from one spot on to another, and the spot between.
    let mut best = vec![(0.0f32, 0usize); count * count];
    for wide in 2..count {
        for i in 0..count - wide {
            let j = i + wide;
            let across = p[j] - p[i];
            let mut found = (f32::INFINITY, i + 1);
            for k in i + 1..j {
                let area = across.cross(p[k] - p[i]).length();
                let cost = best[i * count + k].0 + best[k * count + j].0 + area;
                if cost < found.0 {
                    found = (cost, k);
                }
            }
            best[i * count + j] = found;
        }
    }
    let mut out = Vec::with_capacity(count - 2);
    let mut open = vec![(0, count - 1)];
    while let Some((i, j)) = open.pop() {
        if j > i + 1 {
            let k = best[i * count + j].1;
            out.push([rim[i], rim[k], rim[j]]);
            open.extend([(i, k), (k, j)]);
        }
    }
    out
}

/// Closes the holes in a surface. Returns how many triangles were there
/// before: the ones after them are a guess.
pub fn close(mesh: &mut Mesh) -> usize {
    let was = mesh.triangles.len();
    let mut open: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut taken: std::collections::HashSet<(u32, u32)> = Default::default();
    for corners in &mesh.triangles {
        for k in 0..3 {
            taken.insert((corners[k], corners[(k + 1) % 3]));
        }
    }
    for corners in &mesh.triangles {
        for k in 0..3 {
            let (a, b) = (corners[k], corners[(k + 1) % 3]);
            if !taken.contains(&(b, a)) {
                // The other way round the rim, so the cap faces out as well.
                open.entry(b).or_default().push(a);
            }
        }
    }
    let mut starts: Vec<u32> = open.keys().copied().collect();
    starts.sort_unstable();
    for start in starts {
        while let Some(next) = open.get_mut(&start).and_then(Vec::pop) {
            let mut rim = vec![start, next];
            while rim[rim.len() - 1] != start {
                match open.get_mut(&rim[rim.len() - 1]).and_then(Vec::pop) {
                    Some(on) => rim.push(on),
                    None => break,
                }
            }
            if rim.pop() != Some(start) || rim.len() < 3 {
                continue;
            }
            if rim.len() <= RIM {
                let cap = least(&rim, &mesh.positions);
                mesh.triangles.extend(cap);
                continue;
            }
            let sum: Vec3 = rim.iter().map(|i| mesh.positions[*i as usize]).sum();
            let middle = mesh.positions.len() as u32;
            mesh.positions.push(sum / rim.len() as f32);
            for k in 0..rim.len() {
                mesh.triangles
                    .push([rim[k], rim[(k + 1) % rim.len()], middle]);
            }
        }
    }
    was
}

/// A surface as it is, unwrapped along the six ways it mostly faces.
/// Triangles from `seen` on are their author's word.
pub fn as_seen(mesh: &Mesh, seen: usize, dense: f32) -> Model {
    let count = mesh.triangles.len();
    let ways: Vec<Vec3> = (0..count)
        .map(|t| mesh.way(t).normalize_or_zero())
        .collect();
    let mut around: Vec<Vec<u32>> = vec![vec![]; mesh.positions.len()];
    let mut edges: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    for (t, corners) in mesh.triangles.iter().enumerate() {
        for k in 0..3 {
            around[corners[k] as usize].push(t as u32);
            let (a, b) = (corners[k], corners[(k + 1) % 3]);
            edges
                .entry((a.min(b), a.max(b)))
                .or_default()
                .push(t as u32);
        }
    }
    let facing = |w: Vec3| {
        let a = w.abs();
        let axis = if a.x >= a.y && a.x >= a.z {
            0
        } else if a.y >= a.z {
            1
        } else {
            2
        };
        axis * 2 + usize::from(w[axis] > 0.0)
    };
    let mut done = vec![false; count];
    let mut charts = Vec::new();
    for start in 0..count {
        if done[start] {
            continue;
        }
        let side = facing(ways[start]);
        let (axis, sign) = (side / 2, if side % 2 == 1 { 1.0 } else { -1.0 });
        let mut way = Vec3::ZERO;
        way[axis] = sign;
        let v = if axis == 1 { Vec3::Z * -sign } else { Vec3::Y };
        let u = v.cross(way);
        let mut chart = Chart::default();
        let mut queue = vec![start];
        done[start] = true;
        while let Some(t) = queue.pop() {
            let ids = mesh.triangles[t];
            let corners = ids.map(|i| {
                let p = mesh.positions[i as usize];
                // Smooth over soft bends, sharp over corners.
                let mut n = Vec3::ZERO;
                for o in &around[i as usize] {
                    if ways[*o as usize].dot(ways[t]) > 0.7 {
                        n += mesh.way(*o as usize);
                    }
                }
                Corner {
                    p,
                    n: n.normalize_or(ways[t]),
                    m: Vec2::new(p.dot(u), -p.dot(v)),
                }
            });
            chart.triangles.push((corners, t >= seen));
            for k in 0..3 {
                let (a, b) = (ids[k], ids[(k + 1) % 3]);
                for o in &edges[&(a.min(b), a.max(b))] {
                    let o = *o as usize;
                    if !done[o] && facing(ways[o]) == side && (o < seen) == (start < seen) {
                        done[o] = true;
                        queue.push(o);
                    }
                }
            }
        }
        charts.push(chart);
    }
    pack(charts, dense)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slab::{Face, Opening, Spot};
    use crate::spec::Form;

    #[test]
    fn a_bent_rim_is_closed_without_crossing_itself() {
        let round = [[0, 0], [3, 0], [3, 1], [1, 1], [1, 3], [0, 3]];
        let spots = round.map(|[x, y]| Vec3::new(x as f32, y as f32, 0.0));
        let cap = least(&[0, 1, 2, 3, 4, 5], &spots);
        let ways = cap.iter().map(|t| {
            let [a, b, c] = t.map(|i| spots[i as usize]);
            (b - a).cross(c - a).z / 2.0
        });
        let ways: Vec<f32> = ways.collect();
        assert!(ways.iter().all(|w| *w > 0.0), "{ways:?}");
        assert_eq!(ways.iter().sum::<f32>(), 5.0);
    }

    /// Faces outward, fits its texture and overlaps nowhere on it.
    fn sound(model: &Model) {
        let mut taken = vec![0u8; (model.size[0] * model.size[1]) as usize];
        let whole = Vec2::new(model.size[0] as f32, model.size[1] as f32);
        assert_eq!(model.authored.len(), model.triangles.len());
        for t in 0..model.triangles.len() {
            let [a, b, c] = model.corners(t);
            let n = model.normals[model.triangles[t][0] as usize];
            assert!(
                (b - a).cross(c - a).dot(n) > 0.0,
                "triangle {t} is inside out"
            );
            let [p, q, r] = model.triangles[t].map(|i| model.uvs[i as usize] * whole);
            let area = (q - p).perp_dot(r - p);
            for y in 0..model.size[1] {
                for x in 0..model.size[0] {
                    let s = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let i = (q - s).perp_dot(r - s) / area;
                    let j = (r - s).perp_dot(p - s) / area;
                    if i > 1e-4 && j > 1e-4 && i + j < 1.0 - 1e-4 {
                        taken[(y * model.size[0] + x) as usize] += 1;
                    }
                }
            }
        }
        assert!(taken.iter().all(|n| *n <= 1), "two parts share a spot");
        assert!(
            model
                .uvs
                .iter()
                .all(|uv| uv.cmpge(Vec2::ZERO).all() && uv.cmple(Vec2::ONE).all())
        );
    }

    fn welded(mesh: &Mesh) -> Mesh {
        let mut out = Mesh::default();
        let mut id = |p: Vec3| {
            let like = out.positions.iter().position(|q| q.distance(p) < 1e-5);
            like.unwrap_or_else(|| {
                out.positions.push(p);
                out.positions.len() - 1
            }) as u32
        };
        let triangles = (0..mesh.triangles.len())
            .map(|t| mesh.corners(t).map(&mut id))
            .collect();
        Mesh { triangles, ..out }
    }

    #[test]
    fn every_form_faces_outward_and_has_a_texture_of_its_own() {
        let fit = |form| Fit {
            form,
            at: Vec3::new(1.0, 0.5, -2.0),
            size: Vec3::new(0.6, 1.0, 0.4),
            turn: 30.0,
            off: 0.0,
            sides: [true, true, false, true, true, true],
        };
        let boxed = simple(&fit(Form::Box), 20.0);
        sound(&boxed);
        assert_eq!(
            boxed.authored.iter().filter(|a| **a).count(),
            2,
            "the bottom"
        );
        let post = simple(
            &Fit {
                size: Vec3::new(0.6, 1.0, 0.6),
                ..fit(Form::Post)
            },
            20.0,
        );
        sound(&post);
        let want = std::f32::consts::PI * (0.6 * 1.0 + 0.5 * 0.36);
        assert!((post.area() - want).abs() < want * 0.02);

        let face = Face {
            origin: Vec3::new(0.0, 0.0, -2.0),
            u: Vec3::X,
            v: Vec3::Y,
        };
        let mut wall = Slab {
            face,
            reach: Oblong {
                lo: Vec2::ZERO,
                hi: Vec2::new(4.0, 2.5),
            },
            cell: 0.1,
            size: [40, 25],
            spots: vec![Spot::Seen; 1000],
            openings: vec![Opening {
                shape: Oblong {
                    lo: Vec2::new(1.03, 0.0),
                    hi: Vec2::new(1.98, 2.04),
                },
                clear: Vec2::ZERO,
                to_floor: true,
                authored: false,
            }],
        };
        for n in [500, 501, 640, 641, 720] {
            wall.spots[n] = Spot::Unseen;
        }
        for (fill, holes) in [(false, 0.05), (true, 0.0)] {
            let model = super::slab(&wall, fill, 0.12, 12.0);
            sound(&model);
            let want = 10.0 - 0.95 * 2.04 - holes + (2.0 * 2.04 + 0.95) * 0.12;
            assert!(
                (model.area() - want).abs() < 0.01,
                "{} {want}",
                model.area()
            );
            let by_word: f32 = (0..model.triangles.len())
                .filter(|t| model.authored[*t])
                .map(|t| model.mesh().way(t).length() / 2.0)
                .sum();
            let reveal = (2.0 * 2.04 + 0.95) * 0.12;
            let want = reveal + if fill { 0.05 } else { 0.0 };
            assert!((by_word - want).abs() < 0.01, "{by_word} {want}");
        }
        sound(&as_seen(&boxed.mesh(), usize::MAX, 20.0));
        // A box without its lid, closed again.
        let whole = welded(&boxed.mesh());
        let mut open = whole.clone();
        open.triangles.truncate(10);
        let seen = close(&mut open);
        assert_eq!(seen, 10);
        assert!((open.area() - whole.area()).abs() < 1e-3);
        let capped = as_seen(&open, seen, 20.0);
        sound(&capped);
        assert_eq!(capped.authored.iter().filter(|a| **a).count(), 2);
    }
}
