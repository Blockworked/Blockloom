//! Fewer triangles for the same surface, one edge at a time.
//!
//! A corner is only ever moved onto a neighbour, so every corner left is one
//! the source had, with its own normal, tangent and texture coordinates.
//! Places on a seam (two corners at one spot) only move along the seam, unless
//! nothing else is left to do, and held places never move. The cost counts how far the surface, its shading
//! and its textures shift. It only ranks the edges: [`crate::measure`] says
//! how good the result is.

use crate::mesh::Corner;
use glam::DVec3;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

/// Triangles over shared corners, with which corners are at the same place.
#[derive(Clone, Debug, Default)]
pub struct Soup {
    pub corners: Vec<Corner>,
    /// The place each corner is at.
    pub place: Vec<u32>,
    pub places: Vec<[i32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    pub materials: Vec<u16>,
}

impl Soup {
    /// From whole triangles. Equal corners of one material become one.
    pub fn of(triangles: impl Iterator<Item = (u16, [Corner; 3])>) -> Self {
        let mut out = Self::default();
        let mut corners: HashMap<(u16, Corner), u32> = HashMap::new();
        let mut places: HashMap<[i32; 3], u32> = HashMap::new();
        for (material, triangle) in triangles {
            let ids = triangle.map(|corner| {
                *corners.entry((material, corner)).or_insert_with(|| {
                    let place = *places.entry(corner.at).or_insert_with(|| {
                        out.places.push(corner.at);
                        out.places.len() as u32 - 1
                    });
                    out.corners.push(corner);
                    out.place.push(place);
                    out.corners.len() as u32 - 1
                })
            });
            out.triangles.push(ids);
            out.materials.push(material);
        }
        out
    }

    pub fn places_of(&self, triangle: [u32; 3]) -> [u32; 3] {
        triangle.map(|c| self.place[c as usize])
    }

    /// Twice the area-weighted direction of a triangle, exact.
    pub fn cross(&self, triangle: [u32; 3]) -> DVec3 {
        let p = self.places_of(triangle).map(|p| self.places[p as usize]);
        cross(p[0], p[1], p[2])
    }

    /// Triangles that have an area.
    pub fn drop_flat(&mut self) -> usize {
        let keep: Vec<bool> = self
            .triangles
            .iter()
            .map(|t| self.cross(*t) != DVec3::ZERO)
            .collect();
        let before = self.triangles.len();
        let mut at = keep.iter();
        self.triangles.retain(|_| *at.next().unwrap());
        let mut at = keep.iter();
        self.materials.retain(|_| *at.next().unwrap());
        before - self.triangles.len()
    }
}

/// Exact: differences fit 24 bits, their products fit an `i64`.
fn cross(a: [i32; 3], b: [i32; 3], c: [i32; 3]) -> DVec3 {
    let u: [i64; 3] = std::array::from_fn(|i| b[i] as i64 - a[i] as i64);
    let v: [i64; 3] = std::array::from_fn(|i| c[i] as i64 - a[i] as i64);
    DVec3::new(
        (u[1] * v[2] - u[2] * v[1]) as f64,
        (u[2] * v[0] - u[0] * v[2]) as f64,
        (u[0] * v[1] - u[1] * v[0]) as f64,
    )
}

/// The squared distance to a set of planes.
#[derive(Clone, Copy, Default)]
struct Quadric {
    m: [f64; 10],
}

impl Quadric {
    fn plane(way: DVec3, away: f64, weight: f64) -> Self {
        let (a, b, c, d) = (way.x, way.y, way.z, away);
        let m = [
            a * a,
            a * b,
            a * c,
            a * d,
            b * b,
            b * c,
            b * d,
            c * c,
            c * d,
            d * d,
        ];
        Self {
            m: m.map(|v| v * weight),
        }
    }

    fn add(&mut self, other: &Self) {
        for (a, b) in self.m.iter_mut().zip(other.m) {
            *a += b;
        }
    }

    fn at(&self, p: DVec3) -> f64 {
        let m = &self.m;
        p.x * (p.x * m[0] + 2.0 * (p.y * m[1] + p.z * m[2] + m[3]))
            + p.y * (p.y * m[4] + 2.0 * (p.z * m[5] + m[6]))
            + p.z * (p.z * m[7] + 2.0 * m[8])
            + m[9]
    }
}

const LOOKS: usize = 8;

/// How far what a corner carries is from what the faces around it carried.
/// (Hoppe, "New quadric metric for simplifying meshes with appearance
/// attributes", 1999.)
#[derive(Clone, Copy, Default)]
struct Looks {
    shape: Quadric,
    slope: [DVec3; LOOKS],
    level: [f64; LOOKS],
    weight: f64,
}

impl Looks {
    fn face(p: [DVec3; 3], s: [[f64; LOOKS]; 3], cross: DVec3) -> Self {
        let size = cross.length_squared();
        let weight = size.sqrt() * 0.5;
        let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
        let (l1, l2) = (e2.cross(cross) / size, cross.cross(e1) / size);
        let mut out = Self {
            weight,
            ..Self::default()
        };
        for k in 0..LOOKS {
            let g = l1 * (s[1][k] - s[0][k]) + l2 * (s[2][k] - s[0][k]);
            let d = s[0][k] - g.dot(p[0]);
            out.shape.add(&Quadric::plane(g, d, weight));
            out.slope[k] = g * weight;
            out.level[k] = d * weight;
        }
        out
    }

    fn add(&mut self, other: &Self) {
        self.shape.add(&other.shape);
        self.weight += other.weight;
        for k in 0..LOOKS {
            self.slope[k] += other.slope[k];
            self.level[k] += other.level[k];
        }
    }

    fn at(&self, p: DVec3, s: &[f64; LOOKS]) -> f64 {
        let mut out = self.shape.at(p);
        for (k, s) in s.iter().enumerate() {
            out += s * (s * self.weight - 2.0 * (self.slope[k].dot(p) + self.level[k]));
        }
        out.max(0.0)
    }
}

/// What a pass may do.
#[derive(Clone, Copy, Debug)]
pub struct Ask {
    /// Stop at this many triangles.
    pub target: usize,
    /// How much a turned normal counts, against a shifted surface.
    pub normals: f64,
    /// How much a slid texture counts.
    pub textures: f64,
    /// Loose pieces may go when nothing else can.
    pub loose: bool,
    /// Corners may leave their seam for the nearest one across it, and places
    /// where more than two faces meet may move. For what won't get simpler
    /// any other way: models with a normal per face, and sheets with two
    /// sides in one place.
    pub cross: bool,
}

struct Step {
    cost: f64,
    from: u32,
    onto: u32,
    turn: u32,
}

impl PartialEq for Step {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Step {}

impl PartialOrd for Step {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Step {
    /// The cheapest is the greatest, and equal costs go by place.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then(other.from.cmp(&self.from))
    }
}

struct Work<'a> {
    soup: &'a Soup,
    triangles: Vec<[u32; 3]>,
    alive: Vec<bool>,
    around: Vec<Vec<u32>>,
    /// Places that can't move.
    held: Vec<bool>,
    cross: bool,
    /// Which way each triangle faced at the start.
    first: Vec<DVec3>,
    /// Which way each corner's shading faces, which is still the source's.
    shade: Vec<DVec3>,
    points: Vec<DVec3>,
    shape: Vec<Quadric>,
    looks: Vec<Looks>,
    carried: Vec<[f64; LOOKS]>,
}

/// Simplifies `soup` down to about `ask.target` triangles. Places marked in
/// `held` stay, with every edge between them that had one face.
pub fn simplify(soup: &Soup, held: &[bool], ask: Ask) -> Vec<(u16, [u32; 3])> {
    let mut work = Work::new(soup, held, ask);
    let mut left = soup.triangles.len();
    let mut heap = BinaryHeap::new();
    // A place's newest step is the one that counts.
    let mut turn = vec![0u32; soup.places.len()];
    for place in 0..soup.places.len() as u32 {
        heap.extend(work.best(place, 0));
    }
    while left > ask.target
        && let Some(step) = heap.pop()
    {
        if turn[step.from as usize] != step.turn {
            continue;
        }
        // What is around the place it goes to may have changed since, which
        // only its own neighbours were told.
        let ring = work.ring(step.from);
        let pairs = (work.pairs(step.from, step.onto))
            .filter(|_| !ring.is_empty() && work.fits(step.from, step.onto, &ring));
        let Some(pairs) = pairs else {
            turn[step.from as usize] += 1;
            heap.extend(work.best(step.from, turn[step.from as usize]));
            continue;
        };
        left -= work.apply(step.from, step.onto, pairs);
        turn[step.from as usize] = u32::MAX;
        for near in work.ring(step.onto).into_iter().chain([step.onto]) {
            turn[near as usize] += 1;
            heap.extend(work.best(near, turn[near as usize]));
        }
    }
    if ask.loose && left > ask.target {
        work.drop_loose(held, left - ask.target);
    }
    (0..work.triangles.len())
        .filter(|&t| work.alive[t])
        .map(|t| (soup.materials[t], work.triangles[t]))
        .collect()
}

impl<'a> Work<'a> {
    fn new(soup: &'a Soup, held: &[bool], ask: Ask) -> Self {
        let places = soup.places.len();
        // Near the middle, so squares of coordinates keep their small digits.
        let middle = soup.places.first().copied().unwrap_or_default();
        let points: Vec<DVec3> = soup
            .places
            .iter()
            .map(|p| {
                DVec3::from(std::array::from_fn(|i| {
                    (p[i] as i64 - middle[i] as i64) as f64
                }))
            })
            .collect();
        let mut work = Self {
            soup,
            triangles: soup.triangles.clone(),
            alive: vec![true; soup.triangles.len()],
            around: vec![Vec::new(); places],
            held: held.to_vec(),
            cross: ask.cross,
            first: vec![DVec3::ZERO; soup.triangles.len()],
            shade: soup.corners.iter().map(|c| c.way().as_dvec3()).collect(),
            shape: vec![Quadric::default(); places],
            looks: vec![Looks::default(); soup.corners.len()],
            carried: carried(soup, &points, ask),
            points,
        };
        let mut edges: HashMap<(u32, u32), Edge> = HashMap::new();
        for (t, &triangle) in soup.triangles.iter().enumerate() {
            let at = soup.places_of(triangle);
            let p = at.map(|p| work.points[p as usize]);
            let cross = (p[1] - p[0]).cross(p[2] - p[0]);
            let size = cross.length();
            if size == 0.0 {
                work.alive[t] = false;
                continue;
            }
            let way = cross / size;
            work.first[t] = way;
            let plane = Quadric::plane(way, -way.dot(p[0]), size * 0.5);
            let looks = Looks::face(p, triangle.map(|c| work.carried[c as usize]), cross);
            for k in 0..3 {
                work.shape[at[k] as usize].add(&plane);
                work.looks[triangle[k] as usize].add(&looks);
                work.around[at[k] as usize].push(t as u32);
                let (a, b) = (k, (k + 1) % 3);
                let key = (at[a].min(at[b]), at[a].max(at[b]));
                let edge = edges.entry(key).or_insert(Edge {
                    way,
                    corners: [triangle[a], triangle[b]],
                    forward: 0,
                    back: 0,
                    seam: false,
                    back_to_back: false,
                });
                edge.back_to_back |= edge.way.dot(way) < -0.9;
                edge.seam |= edge.corners != [triangle[b], triangle[a]]
                    && edge.corners != [triangle[a], triangle[b]];
                if at[a] < at[b] {
                    edge.forward += 1;
                } else {
                    edge.back += 1;
                }
            }
        }
        // In one order, since sums of fractions depend on it.
        let mut edges: Vec<((u32, u32), Edge)> = edges.into_iter().collect();
        edges.sort_unstable_by_key(|(key, _)| *key);
        for ((a, b), edge) in edges {
            if !ask.cross && (edge.forward > 1 || edge.back > 1) {
                // More than two faces meet here, or two face opposite ways.
                work.held[a as usize] = true;
                work.held[b as usize] = true;
            }
            let rim = edge.forward + edge.back == 1 || edge.back_to_back;
            if rim || edge.seam {
                // Keeps the line itself in place, not only the faces by it.
                let (p, q) = (work.points[a as usize], work.points[b as usize]);
                let long = (q - p).length_squared();
                let side = (q - p).cross(edge.way).normalize_or_zero();
                let weight = long * if rim { 4.0 } else { 0.5 };
                let wall = Quadric::plane(side, -side.dot(p), weight);
                work.shape[a as usize].add(&wall);
                work.shape[b as usize].add(&wall);
            }
        }
        work
    }

    fn at(&self, triangle: u32) -> [u32; 3] {
        self.soup.places_of(self.triangles[triangle as usize])
    }

    /// The places next to `place`, each once.
    fn ring(&self, place: u32) -> Vec<u32> {
        let mut out: Vec<u32> = self.around[place as usize]
            .iter()
            .flat_map(|&t| self.at(t))
            .filter(|&p| p != place)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The cheapest way for `place` to go, if it may.
    fn best(&self, place: u32, turn: u32) -> Option<Step> {
        if self.held[place as usize] || self.around[place as usize].is_empty() {
            return None;
        }
        let ring = self.ring(place);
        let faces = |onto: u32| {
            self.around[place as usize]
                .iter()
                .filter(|&&t| self.at(t).contains(&onto))
                .count()
        };
        let rim: Vec<u32> = ring.iter().copied().filter(|&p| faces(p) == 1).collect();
        // Where several rims meet, as where one face ends along another's side.
        if !rim.is_empty() && rim.len() != 2 && !(self.cross && rim.len() > 2) {
            return None;
        }
        let mut best: Option<Step> = None;
        for &onto in if rim.is_empty() { &ring } else { &rim } {
            let Some(pairs) = self.pairs(place, onto) else {
                continue;
            };
            let p = self.points[onto as usize];
            let mut cost =
                (self.shape[place as usize].at(p) + self.shape[onto as usize].at(p)).max(0.0);
            for &(from, to) in &pairs {
                let s = &self.carried[to as usize];
                cost += self.looks[from as usize].at(p, s) + self.looks[to as usize].at(p, s);
            }
            if best.as_ref().is_some_and(|b| b.cost <= cost) || !self.fits(place, onto, &ring) {
                continue;
            }
            best = Some(Step {
                cost,
                from: place,
                onto,
                turn,
            });
        }
        best
    }

    /// Which corner of `onto` each corner of `place` becomes: the one it
    /// already shares a face with. None when a corner would have to cross a
    /// seam and may not, or there is nothing of its material across it.
    fn pairs(&self, place: u32, onto: u32) -> Option<Vec<(u32, u32)>> {
        let mut pairs: Vec<(u32, u32)> = Vec::with_capacity(2);
        let here = |t: u32, at: u32| {
            let corners = self.triangles[t as usize];
            let places = self.soup.places_of(corners);
            (0..3).find(|&k| places[k] == at).map(|k| corners[k])
        };
        for &t in &self.around[place as usize] {
            if let (Some(from), Some(to)) = (here(t, place), here(t, onto)) {
                match pairs.iter().find(|(f, _)| *f == from) {
                    Some((_, known)) if *known != to && !self.cross => return None,
                    Some(_) => {}
                    None => pairs.push((from, to)),
                }
            }
        }
        for &t in &self.around[place as usize] {
            let from = here(t, place)?;
            if pairs.iter().any(|(f, _)| *f == from) {
                continue;
            }
            if !self.cross {
                return None;
            }
            let kind = self.soup.materials[t as usize];
            let gap = |to: u32| -> f64 {
                let (a, b) = (&self.carried[from as usize], &self.carried[to as usize]);
                a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum()
            };
            let to = self.around[onto as usize]
                .iter()
                .filter(|&&t| self.soup.materials[t as usize] == kind)
                .filter_map(|&t| here(t, onto))
                .min_by(|&a, &b| gap(a).total_cmp(&gap(b)).then(a.cmp(&b)))?;
            pairs.push((from, to));
        }
        Some(pairs)
    }

    /// Whether `way` is no way for triangle `t` to face: too far from where it
    /// faced at the start, or from its shading, which came with the source
    /// and so says the same at every level.
    fn turned_over(&self, t: u32, now: DVec3, way: DVec3) -> bool {
        const FAR: f64 = 0.5;
        let way = way.normalize_or_zero();
        if way.dot(self.first[t as usize]) <= 0.25 {
            return true;
        }
        let shade: DVec3 = self.triangles[t as usize]
            .iter()
            .map(|&c| self.shade[c as usize])
            .sum::<DVec3>()
            .normalize_or_zero();
        let (before, after) = (now.normalize_or_zero().dot(shade), way.dot(shade));
        // Shading that never agreed with the surface has nothing to say.
        before > 0.0 && after < FAR && after < before
    }

    /// Whether the surface stays a surface when `place` moves onto `onto`:
    /// nothing folds over, no face lands on another, no rim loses its face.
    fn fits(&self, place: u32, onto: u32, ring: &[u32]) -> bool {
        let others = self.ring(onto);
        let mut across: Vec<u32> = Vec::with_capacity(2);
        for &t in &self.around[place as usize] {
            let at = self.at(t);
            let now = cross(
                self.soup.places[at[0] as usize],
                self.soup.places[at[1] as usize],
                self.soup.places[at[2] as usize],
            );
            if at.contains(&onto) {
                let Some(&far) = at.iter().find(|&&p| p != place && p != onto) else {
                    return false;
                };
                let faces = |a: u32| {
                    self.around[a as usize]
                        .iter()
                        .filter(|&&t| self.at(t).contains(&far))
                        .count()
                };
                if faces(place) == 1 && faces(onto) == 1 {
                    return false;
                }
                if !across.contains(&far) {
                    across.push(far);
                }
                continue;
            }
            let moved = at.map(|p| self.soup.places[if p == place { onto } else { p } as usize]);
            let then = cross(moved[0], moved[1], moved[2]);
            if then.dot(now) <= 0.25 * (then.length_squared() * now.length_squared()).sqrt()
                || self.turned_over(t, now, then)
            {
                return false;
            }
        }
        ring.iter()
            .filter(|p| others.binary_search(p).is_ok() && !across.contains(p))
            .all(|&p| self.closes(place, onto, p))
    }

    /// Whether the rims from `place` and from `onto` to `far` are two sides of
    /// one gap, which closes when they meet. Where one face ends along
    /// another's side there is such a gap with nothing in it.
    fn closes(&self, place: u32, onto: u32, far: u32) -> bool {
        // Somebody else may have a face on a held edge.
        if self.held[onto as usize] && self.held[far as usize] {
            return false;
        }
        // Which way the only face on an edge goes along it, and its third place.
        let rim = |from: u32| {
            let mut on = (self.around[from as usize].iter())
                .map(|&t| self.at(t))
                .filter(|at| at.contains(&far));
            let (at, more) = (on.next()?, on.next());
            let k = at.iter().position(|&p| p == from)?;
            let third = at.iter().find(|&&p| p != from && p != far)?;
            more.is_none().then_some((at[(k + 1) % 3] == far, *third))
        };
        match (rim(place), rim(onto)) {
            (Some((ahead, a)), Some((back, b))) => {
                ahead != back && a != b && a != onto && b != place
            }
            _ => false,
        }
    }

    /// Moves `place` onto `onto` and answers how many faces went.
    fn apply(&mut self, place: u32, onto: u32, pairs: Vec<(u32, u32)>) -> usize {
        let shape = self.shape[place as usize];
        self.shape[onto as usize].add(&shape);
        for &(from, to) in &pairs {
            let looks = self.looks[from as usize];
            self.looks[to as usize].add(&looks);
        }
        let mut dropped = 0;
        for t in std::mem::take(&mut self.around[place as usize]) {
            if self.at(t).contains(&onto) {
                self.alive[t as usize] = false;
                dropped += 1;
                for p in self.at(t) {
                    self.around[p as usize].retain(|&other| other != t);
                }
                continue;
            }
            for corner in &mut self.triangles[t as usize] {
                if let Some((_, to)) = pairs.iter().find(|(from, _)| from == corner) {
                    *corner = *to;
                }
            }
            self.around[onto as usize].push(t);
        }
        dropped
    }

    /// Drops whole pieces that touch nothing held, the smallest first, never
    /// the last one.
    fn drop_loose(&mut self, held: &[bool], mut over: usize) {
        let mut pieces: Vec<(f64, Vec<u32>)> = Vec::new();
        let mut seen = vec![false; self.triangles.len()];
        for start in 0..self.triangles.len() as u32 {
            if seen[start as usize] || !self.alive[start as usize] {
                continue;
            }
            seen[start as usize] = true;
            let (mut piece, mut at, mut fixed, mut size) = (vec![start], 0, false, 0.0);
            while at < piece.len() {
                let t = piece[at];
                at += 1;
                size += self.soup.cross(self.triangles[t as usize]).length();
                for p in self.at(t) {
                    fixed |= held[p as usize];
                    for &next in &self.around[p as usize] {
                        if !std::mem::replace(&mut seen[next as usize], true) {
                            piece.push(next);
                        }
                    }
                }
            }
            pieces.push((if fixed { f64::INFINITY } else { size }, piece));
        }
        pieces.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1[0].cmp(&b.1[0])));
        pieces.pop();
        for (size, piece) in pieces {
            if over == 0 || size.is_infinite() {
                break;
            }
            for &t in &piece {
                self.alive[t as usize] = false;
            }
            over = over.saturating_sub(piece.len());
        }
    }
}

struct Edge {
    way: DVec3,
    corners: [u32; 2],
    forward: u32,
    back: u32,
    seam: bool,
    /// Two faces here look opposite ways: the edge of a sheet.
    back_to_back: bool,
}

/// What each corner carries, in the units of the grid: a texture slid by some
/// length costs what a surface shifted by it does, times `ask.textures`.
fn carried(soup: &Soup, points: &[DVec3], ask: Ask) -> Vec<[f64; LOOKS]> {
    // How long one unit of texture is on each material, and a face's size.
    let count = soup.materials.iter().max().map_or(0, |&m| m as usize + 1);
    let mut sizes = vec![[0.0f64; 2]; count];
    let mut area = 0.0;
    for (t, &triangle) in soup.triangles.iter().enumerate() {
        let p = soup.places_of(triangle).map(|p| points[p as usize]);
        let solid = (p[1] - p[0]).cross(p[2] - p[0]).length();
        let uv = triangle.map(|c| soup.corners[c as usize].uv.map(|v| v as f64));
        let (a, b) = (
            [uv[1][0] - uv[0][0], uv[1][1] - uv[0][1]],
            [uv[2][0] - uv[0][0], uv[2][1] - uv[0][1]],
        );
        let sizes = &mut sizes[soup.materials[t] as usize];
        sizes[0] += solid;
        sizes[1] += (a[0] * b[1] - a[1] * b[0]).abs();
        area += solid * 0.5;
    }
    let face = (area / soup.triangles.len().max(1) as f64).sqrt();
    let turn = ask.normals * face;
    let mut material = vec![0u16; soup.corners.len()];
    for (t, triangle) in soup.triangles.iter().enumerate() {
        for &c in triangle {
            material[c as usize] = soup.materials[t];
        }
    }
    soup.corners
        .iter()
        .zip(material)
        .map(|(corner, m)| {
            let [solid, flat] = sizes.get(m as usize).copied().unwrap_or_default();
            let slide = if flat > 0.0 {
                ask.textures * (solid / flat).sqrt()
            } else {
                0.0
            };
            let way = corner.way().as_dvec3() * turn;
            let color = corner.color.map(|v| v as f64 / 255.0 * turn);
            [
                way.x,
                way.y,
                way.z,
                corner.uv[0] as f64 * slide,
                corner.uv[1] as f64 * slide,
                color[0],
                color[1],
                color[2],
            ]
        })
        .collect()
}
