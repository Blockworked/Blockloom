//! Takes a surface apart into what an author would call things: floors, walls
//! and ceilings, and whatever stands in front of them. It goes by shape
//! alone. A name and a use are only offered, and its author has the say.

use crate::spec::{Form, Known, Role};
use crate::surface::Mesh;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// A flat face: spots `p` with `way.dot(p) == at` are on it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Flat {
    pub way: Vec3,
    pub at: f32,
}

impl Flat {
    pub fn off(&self, p: Vec3) -> f32 {
        self.way.dot(p) - self.at
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Slab(Flat),
    Thing,
}

/// The simple shape nearest to a thing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Fit {
    pub form: Form,
    pub at: Vec3,
    /// Across, up and along. A post has its width twice.
    pub size: Vec3,
    /// Degrees about up.
    pub turn: f32,
    /// How far off nine in ten of its surface is, in metres.
    pub off: f32,
    /// Its sides that were seen: left, right, below, above, back and front.
    /// A post counts everything round it as one.
    pub sides: [bool; 6],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub kind: Kind,
    pub triangles: Vec<u32>,
    pub lo: Vec3,
    pub hi: Vec3,
    pub area: f32,
    pub fit: Option<Fit>,
    /// What it is offered as.
    pub name: String,
    pub role: Role,
}

impl Segment {
    pub fn known(&self) -> Known {
        let way = match self.kind {
            Kind::Slab(flat) => flat.way,
            Kind::Thing => Vec3::ZERO,
        };
        Known {
            lo: self.lo.as_dvec3().to_array(),
            hi: self.hi.as_dvec3().to_array(),
            way: way.as_dvec3().to_array(),
            area: self.area.into(),
        }
    }
}

struct Net<'a> {
    mesh: &'a Mesh,
    middles: Vec<Vec3>,
    /// Smoothed ways, and each triangle's area.
    ways: Vec<Vec3>,
    areas: Vec<f32>,
    /// Up to three neighbours over an edge.
    next: Vec<[u32; 3]>,
}

const NONE: u32 = u32::MAX;

impl<'a> Net<'a> {
    fn new(mesh: &'a Mesh) -> Self {
        let count = mesh.triangles.len();
        let mut edges: std::collections::HashMap<(u32, u32), (u32, u8)> =
            std::collections::HashMap::with_capacity(count * 2);
        let mut next = vec![[NONE; 3]; count];
        for (t, corners) in mesh.triangles.iter().enumerate() {
            for e in 0..3 {
                let (a, b) = (corners[e], corners[(e + 1) % 3]);
                let key = (a.min(b), a.max(b));
                match edges.remove(&key) {
                    Some((o, f)) => {
                        next[t][e] = o;
                        next[o as usize][f as usize] = t as u32;
                    }
                    None => {
                        edges.insert(key, (t as u32, e as u8));
                    }
                }
            }
        }
        let raw: Vec<Vec3> = (0..count).map(|t| mesh.way(t)).collect();
        let areas: Vec<f32> = raw.iter().map(|w| w.length() / 2.0).collect();
        let mut ways: Vec<Vec3> = raw.iter().map(|w| w.normalize_or(Vec3::Y)).collect();
        // Smooth over noise and not over corners.
        for _ in 0..6 {
            ways = (0..count)
                .map(|t| {
                    let own = ways[t];
                    let mut sum = own * areas[t];
                    for o in next[t].iter().filter(|o| **o != NONE) {
                        let other = ways[*o as usize];
                        if other.dot(own) > 0.72 {
                            sum += other * areas[*o as usize];
                        }
                    }
                    sum.normalize_or(own)
                })
                .collect();
        }
        Self {
            mesh,
            middles: (0..count).map(|t| mesh.middle(t)).collect(),
            ways,
            areas,
            next,
        }
    }

    fn fit(&self, triangles: &[u32]) -> Flat {
        let (mut way, mut middle, mut area) = (Vec3::ZERO, Vec3::ZERO, 0.0);
        for t in triangles {
            let t = *t as usize;
            way += self.ways[t] * self.areas[t];
            middle += self.middles[t] * self.areas[t];
            area += self.areas[t];
        }
        let way = way.normalize_or(Vec3::Y);
        Flat {
            way,
            at: way.dot(middle / area.max(1e-12)),
        }
    }
}

/// Grows flat patches from the flattest spots on. Answers a patch for each
/// triangle, and each patch's face.
fn patches(net: &Net, cell: f32) -> (Vec<u32>, Vec<Flat>) {
    let count = net.middles.len();
    let bend = |t: usize| {
        let mut worst = 0.0f32;
        for o in net.next[t] {
            worst = worst.max(if o == NONE {
                0.2
            } else {
                1.0 - net.ways[t].dot(net.ways[o as usize])
            });
        }
        worst
    };
    let mut order: Vec<(f32, u32)> = (0..count).map(|t| (bend(t), t as u32)).collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut of = vec![NONE; count];
    let mut flats = Vec::new();
    let least = 6.0 * cell * cell;
    for (_, seed) in order {
        if of[seed as usize] != NONE {
            continue;
        }
        let id = flats.len() as u32;
        let mut flat = net.fit(&[seed]);
        let mut own = vec![seed];
        let mut again = 32;
        of[seed as usize] = id;
        let mut queue = VecDeque::from([seed]);
        while let Some(t) = queue.pop_front() {
            for o in net.next[t as usize] {
                if o == NONE || of[o as usize] != NONE {
                    continue;
                }
                let near = net.ways[o as usize].dot(flat.way) > 0.93
                    && flat.off(net.middles[o as usize]).abs() < cell * 0.6;
                if near {
                    of[o as usize] = id;
                    own.push(o);
                    queue.push_back(o);
                    if own.len() >= again {
                        flat = net.fit(&own);
                        again *= 2;
                    }
                }
            }
        }
        let area: f32 = own.iter().map(|t| net.areas[*t as usize]).sum();
        if area < least {
            for t in own {
                of[t as usize] = NONE - 1;
            }
            continue;
        }
        flats.push(net.fit(&own));
    }
    (of, flats)
}

/// Gives the strips between patches to the patch nearest by.
fn flood(net: &Net, of: &mut [u32], steps: usize) {
    let loose = |v: u32| v >= NONE - 1;
    let mut edge: Vec<u32> = (0..of.len() as u32)
        .filter(|t| {
            let mut near = net.next[*t as usize].iter();
            !loose(of[*t as usize]) && near.any(|o| *o != NONE && loose(of[*o as usize]))
        })
        .collect();
    for _ in 0..steps {
        let mut then = Vec::new();
        for t in &edge {
            for o in net.next[*t as usize] {
                if o != NONE && loose(of[o as usize]) {
                    of[o as usize] = of[*t as usize];
                    then.push(o);
                }
            }
        }
        if then.is_empty() {
            break;
        }
        edge = then;
    }
}

struct Join {
    a: Vec3,
    b: Vec3,
    way_a: Vec3,
    way_b: Vec3,
    long: f32,
}

/// Every two patches that meet, and what each is like around there.
fn joins(net: &Net, of: &[u32]) -> BTreeMap<(u32, u32), Join> {
    let mut out: BTreeMap<(u32, u32), Join> = BTreeMap::new();
    let mut walk = |from: usize, to: u32, a: u32, b: u32, long: f32| {
        // A few steps into each patch, past the rounding of the corner.
        let inward = |start: u32, own: u32| {
            let (mut seen, mut at, mut sum, mut way, mut count) =
                (vec![start], 0, Vec3::ZERO, Vec3::ZERO, 0.0);
            while at < seen.len() && seen.len() < 40 {
                for o in net.next[seen[at] as usize] {
                    if o != NONE && of[o as usize] == own && !seen.contains(&o) {
                        seen.push(o);
                    }
                }
                at += 1;
            }
            for t in seen.iter().skip(seen.len() / 2) {
                sum += net.middles[*t as usize];
                way += net.ways[*t as usize];
                count += 1.0;
            }
            (sum / count, way / count)
        };
        let ((p, n), (q, m)) = (inward(from as u32, a), inward(to, b));
        let join = out.entry((a, b)).or_insert(Join {
            a: Vec3::ZERO,
            b: Vec3::ZERO,
            way_a: Vec3::ZERO,
            way_b: Vec3::ZERO,
            long: 0.0,
        });
        join.a += p * long;
        join.b += q * long;
        join.way_a += n * long;
        join.way_b += m * long;
        join.long += long;
    };
    for t in 0..of.len() {
        for e in 0..3 {
            let o = net.next[t][e];
            if o == NONE || of[t] >= of[o as usize] || of[o as usize] >= NONE - 1 {
                continue;
            }
            let corners = net.mesh.corners(t);
            let long = corners[e].distance(corners[(e + 1) % 3]);
            walk(t, o, of[t], of[o as usize], long);
        }
    }
    out
}

/// Whether two patches bulge outward where they meet, as the sides of one
/// thing do. Where two things touch they fold inward.
fn bulges(join: &Join) -> bool {
    let (a, b) = (join.a / join.long, join.b / join.long);
    let (n, m) = (
        join.way_a.normalize_or_zero(),
        join.way_b.normalize_or_zero(),
    );
    if n.dot(m) > 0.95 {
        return true;
    }
    let to = (b - a).normalize_or_zero();
    n.dot(to) < 0.1 && m.dot(-to) < 0.1
}

fn root(of: &mut [u32], mut i: u32) -> u32 {
    while of[i as usize] != i {
        of[i as usize] = of[of[i as usize] as usize];
        i = of[i as usize];
    }
    i
}

/// Turns ways that are a hair off level or upright to just that.
fn straighten(mut flat: Flat, middle: Vec3) -> Flat {
    let up = flat.way.y;
    if up.abs() > 0.9985 {
        flat.way = Vec3::Y * up.signum();
    } else if up.abs() < 0.05 {
        flat.way = Vec3::new(flat.way.x, 0.0, flat.way.z).normalize_or(flat.way);
    }
    flat.at = flat.way.dot(middle);
    flat
}

/// The floors, walls and ceilings among flat patches, a face for each.
fn building(
    flats: &[Flat],
    size: &[f32],
    span: &[[Vec3; 2]],
    [low, high]: [Vec3; 2],
    cell: f32,
) -> Vec<(&'static str, Flat)> {
    let tall = (high.y - low.y).max(cell);
    let level = |p: usize, up: f32| flats[p].way.y * up > 0.97;
    // The lowest big level is the floor. Open land has none.
    let floor = (0..flats.len())
        .filter(|p| level(*p, 1.0) && size[*p] > 0.6)
        .max_by(|a, b| {
            let rank = |p: usize| size[p] - (span[p][0].y - low.y) / tall * 8.0;
            rank(*a).total_cmp(&rank(*b)).then(b.cmp(a))
        });
    let Some(floor) = floor else { return vec![] };
    let foot = (span[floor][0].y + span[floor][1].y) / 2.0;
    let mut order: Vec<usize> = (0..flats.len()).collect();
    order.sort_by(|a, b| size[*b].total_cmp(&size[*a]).then(a.cmp(b)));
    let mut taken = vec![false; flats.len()];
    let mut out: Vec<(&'static str, Flat)> = Vec::new();
    for lead in std::iter::once(floor).chain(order) {
        if taken[lead] || size[lead] < 0.15 {
            continue;
        }
        let own = flats[lead];
        let middle = |p: usize| (span[p][0] + span[p][1]) / 2.0;
        // Everything flush with it, on both sides of a doorway too.
        let flush: Vec<usize> = (0..flats.len())
            .filter(|p| {
                !taken[*p]
                    && flats[*p].way.dot(own.way) > 0.94
                    && own.off(middle(*p)).abs() < cell * 2.0
            })
            .collect();
        let area: f32 = flush.iter().map(|p| size[*p]).sum();
        let lo = flush
            .iter()
            .map(|p| span[*p][0].y)
            .fold(f32::INFINITY, f32::min);
        let hi = flush
            .iter()
            .map(|p| span[*p][1].y)
            .fold(f32::NEG_INFINITY, f32::max);
        let title = if level(lead, 1.0) && (lo - foot).abs() < cell * 2.0 {
            "Floor"
        } else if level(lead, -1.0) && hi > low.y + tall * 0.85 && area > 1.0 {
            "Ceiling"
        } else if own.way.y.abs() < 0.12 && hi - lo > (high.y - foot) * 0.72 && area > 0.8 {
            "Wall"
        } else {
            continue;
        };
        let (mut way, mut at) = (Vec3::ZERO, Vec3::ZERO);
        for p in &flush {
            taken[*p] = true;
            way += flats[*p].way * size[*p];
            at += (flats[*p].way * flats[*p].at + reject(middle(*p), flats[*p].way)) * size[*p];
        }
        let flat = straighten(
            Flat {
                way: way.normalize_or(own.way),
                at: 0.0,
            },
            at / area,
        );
        // A ripple of one that is here already.
        let again = |(name, other): &(&str, Flat)| {
            *name == title
                && other.way.dot(flat.way) > 0.97
                && other.off(at / area).abs() < cell * 3.5
        };
        if !out.iter().any(again) {
            out.push((title, flat));
        }
    }
    out
}

fn reject(p: Vec3, way: Vec3) -> Vec3 {
    p - way * way.dot(p)
}

/// Takes the surface apart. What is smaller than `least` square metres is
/// left out, and how much that was is answered too.
pub fn segments(mesh: &Mesh, cell: f32, least: f32) -> (Vec<Segment>, f32) {
    if mesh.triangles.is_empty() {
        return (vec![], 0.0);
    }
    let net = Net::new(mesh);
    let (mut of, flats) = patches(&net, cell);
    let mut size = vec![0.0f32; flats.len()];
    let mut span = vec![[Vec3::INFINITY, Vec3::NEG_INFINITY]; flats.len()];
    for (t, p) in of.iter().enumerate() {
        if *p < NONE - 1 {
            let p = *p as usize;
            size[p] += net.areas[t];
            span[p] = [
                span[p][0].min(net.middles[t]),
                span[p][1].max(net.middles[t]),
            ];
        }
    }
    let slabs = building(&flats, &size, &span, mesh.bounds(), cell);
    // Whatever lies on a floor, wall or ceiling is part of it. Far from any
    // camera those come out rippled, in many patches.
    let first = flats.len() as u32;
    for t in 0..of.len() {
        let near = slabs
            .iter()
            .enumerate()
            .filter(|(_, (_, flat))| net.ways[t].dot(flat.way) > 0.75)
            .map(|(n, (_, flat))| (flat.off(net.middles[t]).abs(), n as u32))
            .filter(|(off, _)| *off < cell * 2.5)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, n)) = near {
            of[t] = first + n;
        }
    }
    flood(&net, &mut of, 4);
    // The rest of a patch may have come apart, and curved bits that no patch
    // came near are patches of their own.
    let mut names = first + slabs.len() as u32;
    let is_building = |p: u32| p >= first && p < first + slabs.len() as u32;
    let mut fresh = vec![NONE; of.len()];
    for t in 0..of.len() {
        if fresh[t] != NONE || is_building(of[t]) {
            continue;
        }
        let own = of[t].min(NONE - 1);
        let mut queue = vec![t as u32];
        fresh[t] = names;
        while let Some(t) = queue.pop() {
            for o in net.next[t as usize] {
                if o != NONE && fresh[o as usize] == NONE && of[o as usize].min(NONE - 1) == own {
                    fresh[o as usize] = names;
                    queue.push(o);
                }
            }
        }
        names += 1;
    }
    for (of, fresh) in of.iter_mut().zip(fresh) {
        if fresh != NONE {
            *of = fresh;
        }
    }
    let mut one: Vec<u32> = (0..names).collect();
    for ((a, b), join) in joins(&net, &of) {
        if is_building(a) || is_building(b) || join.long < cell * 1.5 || !bulges(&join) {
            continue;
        }
        let (x, y) = (root(&mut one, a), root(&mut one, b));
        one[x.max(y) as usize] = x.min(y);
    }
    let mut groups: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (t, p) in of.iter().enumerate() {
        groups.entry(root(&mut one, *p)).or_default().push(t as u32);
    }
    let mut out = Vec::new();
    let mut crumbs = 0.0;
    for (id, triangles) in groups {
        let area: f32 = triangles.iter().map(|t| net.areas[*t as usize]).sum();
        if area < least {
            crumbs += area;
            continue;
        }
        let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for t in &triangles {
            for p in mesh.corners(*t as usize) {
                (lo, hi) = (lo.min(p), hi.max(p));
            }
        }
        let title = is_building(id).then(|| slabs[(id - first) as usize].0);
        let kind = if title.is_some() {
            // Only what is truly flat says where the face is.
            let flat = net.fit(&triangles);
            let core: Vec<u32> = triangles
                .iter()
                .copied()
                .filter(|t| net.ways[*t as usize].dot(flat.way) > 0.97)
                .collect();
            let flat = net.fit(if core.is_empty() { &triangles } else { &core });
            Kind::Slab(straighten(flat, flat.way * flat.at))
        } else {
            Kind::Thing
        };
        let fit = match kind {
            Kind::Slab(_) => None,
            Kind::Thing => fit(&net, &triangles, cell),
        };
        let role = if title.is_some() {
            Role::Building
        } else {
            Role::Unsaid
        };
        out.push(Segment {
            kind,
            triangles,
            lo,
            hi,
            area,
            fit,
            name: title.unwrap_or("").to_string(),
            role,
        });
    }
    out.sort_by(|a, b| {
        let order = |s: &Segment| {
            ["Floor", "Ceiling", "Wall"]
                .iter()
                .position(|n| *n == s.name)
                .unwrap_or(9)
        };
        order(a).cmp(&order(b)).then(b.area.total_cmp(&a.area))
    });
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    for segment in &mut out {
        if segment.name.is_empty() {
            segment.name = match segment.fit {
                Some(fit) if fit.off < cell * 1.2 && fit.form == Form::Box => "Box",
                Some(fit) if fit.off < cell * 1.2 && fit.form == Form::Post => "Drum",
                _ => "Thing",
            }
            .into();
        }
        let count = counts.entry(segment.name.clone()).or_default();
        *count += 1;
        if *count > 1 {
            segment.name = format!("{} {count}", segment.name);
        }
    }
    (out, crumbs)
}

/// Groups of triangles as things, each with the simple shape nearest to it.
pub fn segments_of(
    mesh: &Mesh,
    groups: impl Iterator<Item = Vec<u32>>,
    least: f32,
    name: &str,
) -> (Vec<Segment>, f32) {
    let net = Net::new(mesh);
    let (mut out, mut crumbs) = (Vec::new(), 0.0);
    for triangles in groups {
        let area: f32 = triangles.iter().map(|t| net.areas[*t as usize]).sum();
        if area < least {
            crumbs += area;
            continue;
        }
        let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for p in triangles.iter().flat_map(|t| mesh.corners(*t as usize)) {
            (lo, hi) = (lo.min(p), hi.max(p));
        }
        out.push(Segment {
            kind: Kind::Thing,
            fit: fit(&net, &triangles, least.sqrt() / 6.0),
            triangles,
            lo,
            hi,
            area,
            name: name.into(),
            role: Role::Unsaid,
        });
    }
    out.sort_by(|a, b| b.area.total_cmp(&a.area));
    for (n, segment) in out.iter_mut().enumerate().skip(1) {
        segment.name = format!("{name} {}", n + 1);
    }
    (out, crumbs)
}

fn share(sorted: &[f32], q: f32) -> f32 {
    sorted[((sorted.len() - 1) as f32 * q).round() as usize]
}

/// The box or post that is nearest to a thing.
fn fit(net: &Net, triangles: &[u32], cell: f32) -> Option<Fit> {
    let spots: Vec<(Vec3, Vec3, f32)> = triangles
        .iter()
        .map(|t| {
            let t = *t as usize;
            (net.middles[t], net.ways[t], net.areas[t])
        })
        .collect();
    if spots.len() < 8 {
        return None;
    }
    let boxed = fit_box(&spots, cell);
    let post = fit_post(&spots, cell);
    match (boxed, post) {
        (Some(a), Some(b)) => Some(if b.off < a.off * 0.8 { b } else { a }),
        (a, b) => a.or(b),
    }
}

fn fit_box(spots: &[(Vec3, Vec3, f32)], cell: f32) -> Option<Fit> {
    // Turned so that its sides lie along the axes, most of them do.
    let mut best = (f32::INFINITY, 0.0f32);
    for step in 0..180 {
        let turn = step as f32 * 0.5;
        let (s, c) = turn.to_radians().sin_cos();
        let mut cost = 0.0;
        for (_, n, a) in spots {
            let (x, z) = (n.x * c - n.z * s, n.x * s + n.z * c);
            cost += a * (x.abs().min(z.abs()));
        }
        if cost < best.0 - 1e-6 {
            best = (cost, turn);
        }
    }
    let turn = glam::Quat::from_rotation_y(best.1.to_radians());
    let back = turn.conjugate();
    let local: Vec<(Vec3, Vec3)> = spots
        .iter()
        .map(|(p, n, _)| (back * *p, back * *n))
        .collect();
    let (mut lo, mut hi, mut sides) = (Vec3::ZERO, Vec3::ZERO, [false; 6]);
    for a in 0..3 {
        let mut all: Vec<f32> = local.iter().map(|(p, _)| p[a]).collect();
        all.sort_by(f32::total_cmp);
        lo[a] = share(&all, 0.01);
        hi[a] = share(&all, 0.99);
        for (n, sign) in [-1.0f32, 1.0].into_iter().enumerate() {
            let edge = if n == 0 { lo[a] } else { hi[a] };
            // Where the side itself is, if it was seen.
            let mut face: Vec<f32> = local
                .iter()
                .filter(|(p, w)| w[a] * sign > 0.9 && (p[a] - edge).abs() < cell * 2.5)
                .map(|(p, _)| p[a])
                .collect();
            if face.len() >= 12 {
                face.sort_by(f32::total_cmp);
                let at = share(&face, 0.5);
                if n == 0 {
                    lo[a] = at
                } else {
                    hi[a] = at
                }
                sides[a * 2 + n] = true;
            }
        }
    }
    let size = hi - lo;
    if size.min_element() < cell * 0.5 {
        return None;
    }
    let (middle, half) = ((lo + hi) / 2.0, size / 2.0);
    let mut off: Vec<f32> = local
        .iter()
        .map(|(p, _)| {
            let d = (*p - middle).abs() - half;
            (d.max(Vec3::ZERO).length() + d.max_element().min(0.0)).abs()
        })
        .collect();
    off.sort_by(f32::total_cmp);
    Some(Fit {
        form: Form::Box,
        at: turn * middle,
        size,
        turn: best.1,
        off: share(&off, 0.9),
        sides,
    })
}

fn fit_post(spots: &[(Vec3, Vec3, f32)], cell: f32) -> Option<Fit> {
    let round: Vec<&(Vec3, Vec3, f32)> =
        spots.iter().filter(|(_, n, _)| n.y.abs() < 0.35).collect();
    if round.len() < 24 {
        return None;
    }
    // x² + z² = a x + b z + c, over everything that faces sideways.
    let from = round.iter().map(|(p, ..)| *p).sum::<Vec3>() / round.len() as f32;
    let (mut m, mut v) = ([[0.0f64; 3]; 3], [0.0f64; 3]);
    for (p, ..) in &round {
        let (x, z) = (f64::from(p.x - from.x), f64::from(p.z - from.z));
        let row = [x, z, 1.0];
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += row[i] * row[j];
            }
            v[i] += row[i] * (x * x + z * z);
        }
    }
    let m = glam::DMat3::from_cols_array_2d(&m);
    if m.determinant().abs() < 1e-12 {
        return None;
    }
    let s = m.inverse() * glam::DVec3::from(v);
    let radius = (s.z + (s.x * s.x + s.y * s.y) / 4.0).max(0.0).sqrt() as f32;
    let middle = Vec3::new(
        from.x + (s.x / 2.0) as f32,
        0.0,
        from.z + (s.y / 2.0) as f32,
    );
    let mut heights: Vec<f32> = spots.iter().map(|(p, ..)| p.y).collect();
    heights.sort_by(f32::total_cmp);
    let (mut lo, mut hi) = (share(&heights, 0.01), share(&heights, 0.99));
    let mut sides = [true, true, false, false, true, true];
    for (n, sign) in [-1.0f32, 1.0].into_iter().enumerate() {
        let edge = if n == 0 { lo } else { hi };
        let mut face: Vec<f32> = spots
            .iter()
            .filter(|(p, w, _)| w.y * sign > 0.9 && (p.y - edge).abs() < cell * 2.5)
            .map(|(p, ..)| p.y)
            .collect();
        if face.len() >= 12 {
            face.sort_by(f32::total_cmp);
            let at = share(&face, 0.5);
            if n == 0 {
                lo = at
            } else {
                hi = at
            }
            sides[2 + n] = true;
        }
    }
    let high = hi - lo;
    if radius < cell || radius > 5.0 || high < cell {
        return None;
    }
    // Seen from one side only, any flat face is part of some huge post.
    let mut seen = [false; 12];
    for (p, ..) in &round {
        let a = libm::atan2(f64::from(p.z - middle.z), f64::from(p.x - middle.x));
        seen[(((a / std::f64::consts::TAU + 0.5) * 12.0) as usize).min(11)] = true;
    }
    if seen.iter().filter(|s| **s).count() < 4 {
        return None;
    }
    let mut off: Vec<f32> = spots
        .iter()
        .map(|(p, ..)| {
            let d = (glam::Vec2::new(p.x - middle.x, p.z - middle.z).length() - radius)
                .max((p.y - (lo + hi) / 2.0).abs() - high / 2.0);
            d.abs()
        })
        .collect();
    off.sort_by(f32::total_cmp);
    Some(Fit {
        form: Form::Post,
        at: Vec3::new(middle.x, (lo + hi) / 2.0, middle.z),
        size: Vec3::new(radius * 2.0, high, radius * 2.0),
        turn: 0.0,
        off: share(&off, 0.9),
        sides,
    })
}

/// How much of the space of two boxes they share.
fn overlap(a: &Known, b: &Known) -> f64 {
    let grown = |k: &Known| {
        // Thin ones get some body, or a wall never meets itself.
        let mut lo = k.lo;
        let mut hi = k.hi;
        for i in 0..3 {
            let thin = 0.12 - (hi[i] - lo[i]);
            if thin > 0.0 {
                lo[i] -= thin / 2.0;
                hi[i] += thin / 2.0;
            }
        }
        (lo, hi)
    };
    let ((alo, ahi), (blo, bhi)) = (grown(a), grown(b));
    let space =
        |lo: [f64; 3], hi: [f64; 3]| (0..3).map(|i| (hi[i] - lo[i]).max(0.0)).product::<f64>();
    let lo = [0, 1, 2].map(|i| alo[i].max(blo[i]));
    let hi = [0, 1, 2].map(|i| ahi[i].min(bhi[i]));
    let both = space(lo, hi);
    both / (space(alo, ahi) + space(blo, bhi) - both).max(1e-12)
}

/// Which name a piece goes by, so that what its author decided stays with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Match {
    /// The same as before, beyond doubt.
    Same(String),
    /// Like more than one of before. Its author has to say.
    Unsure(Vec<String>),
    New,
}

/// Matches what was found now with what was known. Nothing here says that a
/// piece which wasn't found again is gone: it may only be out of sight.
pub fn recognise(now: &[Known], before: &BTreeMap<String, Known>) -> Vec<Match> {
    const LIKE: f64 = 0.35;
    let alike = |a: &Known, b: &Known| {
        let way = |k: &Known| glam::DVec3::from(k.way);
        let faces = way(a).dot(way(b));
        let same = (way(a) == glam::DVec3::ZERO) == (way(b) == glam::DVec3::ZERO);
        if !same || (way(a) != glam::DVec3::ZERO && faces < 0.95) {
            return 0.0;
        }
        overlap(a, b)
    };
    now.iter()
        .map(|own| {
            let mut found: Vec<(f64, &String)> = before
                .iter()
                .map(|(id, known)| (alike(own, known), id))
                .filter(|(score, _)| *score > 0.15)
                .collect();
            found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
            match found.as_slice() {
                [] => Match::New,
                [(score, id), rest @ ..] => {
                    let next = rest.first().map_or(0.0, |r| r.0);
                    // Another one now may claim the same name.
                    let claims = now.iter().filter(|o| !std::ptr::eq(*o, own));
                    let rival = claims.map(|o| alike(o, &before[*id])).fold(0.0, f64::max);
                    if *score > LIKE && *score > next * 1.6 && *score > rival * 1.6 {
                        Match::Same((*id).clone())
                    } else {
                        Match::Unsure(found.iter().map(|(_, id)| (*id).clone()).collect())
                    }
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Lens;
    use crate::fixture;
    use crate::surface::{extract, kept, support};
    use crate::view::View;
    use crate::volume::{Volume, bounds};

    #[test]
    fn a_workshop_comes_apart_into_its_things() {
        let place = fixture::workshop();
        let lens = Lens::flat("l", [320, 240], 220.0);
        let views: Vec<View> = fixture::workshop_poses(24)
            .into_iter()
            .enumerate()
            .map(|(n, pose)| place.view(&format!("s{n}"), pose, &lens, 2, 5.0))
            .collect();
        let all: Vec<&View> = views.iter().collect();
        let (lo, hi) = bounds(&all, &[]).unwrap();
        let cell = 0.03;
        let mut volume = Volume::new(lo, hi, cell).unwrap();
        volume.see(&all);
        let mesh = extract(&volume);
        let said = support(&mesh, &all, cell);
        let (mesh, _) = kept(&mesh, &said, 0.01);
        let clock = std::time::Instant::now();
        let (found, crumbs) = segments(&mesh, cell as f32, 0.04);
        println!(
            "{} pieces in {:?}, crumbs {crumbs:.2}",
            found.len(),
            clock.elapsed()
        );
        for s in &found {
            println!(
                "{:12} {:6.2} m2 {:.2} to {:.2} {:?}",
                s.name,
                s.area,
                s.lo,
                s.hi,
                s.fit.map(|f| (f.form, f.at, f.size, f.turn, f.off))
            );
        }
        let near = |name: &str| {
            let solid = place.solid(name).unwrap();
            found
                .iter()
                .filter_map(|s| s.fit)
                .min_by(|a, b| {
                    let far = |f: &Fit| f.at.as_dvec3().distance(solid.at);
                    far(a).total_cmp(&far(b))
                })
                .unwrap()
        };
        assert!(found.iter().any(|s| s.name == "Floor"));
        assert!(found.iter().any(|s| s.name == "Ceiling"));
        assert!(found.iter().filter(|s| s.name.starts_with("Wall")).count() >= 4);
        // Every side that was seen is where it truly is. The others are only
        // as far as something was seen.
        for (name, form) in [
            ("crate", Form::Box),
            ("carton", Form::Box),
            ("cabinet", Form::Box),
            ("toolbox", Form::Box),
            ("drum", Form::Post),
        ] {
            let fit = near(name);
            let solid = place.solid(name).unwrap();
            assert_eq!(fit.form, form, "{name}: {fit:?}");
            assert!(fit.off < 0.02, "{name}: {fit:?}");
            let turn = glam::Quat::from_rotation_y(fit.turn.to_radians());
            for (n, seen) in fit.sides.into_iter().enumerate() {
                let mut out = Vec3::ZERO;
                out[n / 2] = if n % 2 == 0 { -0.5 } else { 0.5 };
                let spot = fit.at + turn * (out * fit.size);
                if seen {
                    assert!(
                        solid.far(spot.as_dvec3()).abs() < 0.02,
                        "{name} {n}: {fit:?}"
                    );
                }
            }
            assert!(
                fit.sides.iter().filter(|s| **s).count() >= 3,
                "{name}: {fit:?}"
            );
        }
        let crated = near("crate");
        assert!((crated.size - 0.5).abs().max_element() < 0.04, "{crated:?}");
        assert!((crated.turn - 24.0).abs() < 3.0, "{crated:?}");
    }

    fn known(at: [f64; 3], size: f64) -> Known {
        Known {
            lo: at.map(|v| v - size / 2.0),
            hi: at.map(|v| v + size / 2.0),
            way: [0.0; 3],
            area: size * size,
        }
    }

    #[test]
    fn a_name_stays_only_where_nobody_could_mix_two_up() {
        let mut before = BTreeMap::new();
        before.insert("a".to_string(), known([0.0; 3], 0.5));
        before.insert("b".to_string(), known([2.0, 0.0, 0.0], 0.5));
        // Seen again a little off, and in another order.
        let now = [
            known([2.02, 0.0, 0.01], 0.51),
            known([0.01, 0.0, 0.0], 0.49),
        ];
        let said = recognise(&now, &before);
        assert_eq!(said, vec![Match::Same("b".into()), Match::Same("a".into())]);
        // One where nothing was, and one that isn't seen this time.
        assert_eq!(
            recognise(&[known([5.0; 3], 0.5)], &before),
            vec![Match::New]
        );
        // Two halves where one was: neither may just take its name.
        let halves = [known([-0.1, 0.0, 0.0], 0.4), known([0.1, 0.0, 0.0], 0.4)];
        for said in recognise(&halves, &before) {
            assert_eq!(said, Match::Unsure(vec!["a".into()]));
        }
        // Moved a good way: may be it, may be another.
        let moved = recognise(&[known([0.25, 0.0, 0.0], 0.5)], &before);
        assert_ne!(moved, vec![Match::Same("a".into())]);
    }
}
