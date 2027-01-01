//! How far two surfaces are from each other, as a bound and not a guess.
//!
//! Comparing the corners that are left proves nothing: a spike that was
//! dropped is still a spike. So every point of both surfaces counts. The
//! distance from a point to one flat triangle has no dips along the way (it is
//! convex), so over a whole triangle it is greatest at a corner. Faces are
//! split until the bound that gives is close to a distance really found.

use crate::simplify::Soup;
use glam::DVec3;

/// What came of comparing a surface with a simpler one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Apart {
    /// No point of either surface is further than this from the other, in
    /// steps of the grid.
    pub at_most: f64,
    /// A distance that was found, so the bound can't be far off.
    pub at_least: f64,
    /// How far textures slid, over 19 samples in 20, in steps.
    pub slide: f64,
    /// How far normals turned, over 19 samples in 20, in radians.
    pub turn: f64,
}

/// Faces under boxes, for the nearest one to a point.
pub struct Near<'a> {
    soup: &'a Soup,
    faces: Vec<[DVec3; 3]>,
    /// The plane each face is in: its direction, and how far along it is.
    planes: Vec<(DVec3, f64)>,
    order: Vec<u32>,
    nodes: Vec<Node>,
}

#[derive(Clone, Copy)]
struct Node {
    low: DVec3,
    high: DVec3,
    /// Faces `first..first + count`, or the two nodes at `first`.
    first: u32,
    count: u32,
}

impl Node {
    fn away(&self, p: DVec3) -> f64 {
        (p - p.clamp(self.low, self.high)).length_squared()
    }

    fn meets(&self, other: &Self) -> bool {
        self.low.cmple(other.high).all() && other.low.cmple(self.high).all()
    }
}

const LEAF: usize = 4;

impl<'a> Near<'a> {
    pub fn new(soup: &'a Soup) -> Self {
        let faces: Vec<[DVec3; 3]> = soup
            .triangles
            .iter()
            .map(|t| {
                soup.places_of(*t)
                    .map(|p| DVec3::from(soup.places[p as usize].map(|v| v as f64)))
            })
            .collect();
        let mut out = Self {
            soup,
            order: (0..faces.len() as u32).collect(),
            nodes: Vec::with_capacity(faces.len()),
            planes: faces
                .iter()
                .map(|t| {
                    let way = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
                    (way, way.dot(t[0]))
                })
                .collect(),
            faces,
        };
        if !out.faces.is_empty() {
            out.nodes.push(out.node(0, out.order.len()));
            out.split(0);
        }
        out
    }

    fn node(&self, first: usize, count: usize) -> Node {
        let mut low = DVec3::INFINITY;
        let mut high = DVec3::NEG_INFINITY;
        for &f in &self.order[first..first + count] {
            for p in self.faces[f as usize] {
                low = low.min(p);
                high = high.max(p);
            }
        }
        Node {
            low,
            high,
            first: first as u32,
            count: count as u32,
        }
    }

    fn split(&mut self, at: usize) {
        let node = self.nodes[at];
        let (first, count) = (node.first as usize, node.count as usize);
        if count <= LEAF {
            return;
        }
        let axis = (node.high - node.low).max_position();
        let faces = &self.faces;
        let key = |f: &u32| {
            let t = faces[*f as usize];
            t[0][axis] + t[1][axis] + t[2][axis]
        };
        let half = count / 2;
        self.order[first..first + count]
            .select_nth_unstable_by(half, |a, b| key(a).total_cmp(&key(b)).then(a.cmp(b)));
        let next = self.nodes.len();
        let (a, b) = (
            self.node(first, half),
            self.node(first + half, count - half),
        );
        self.nodes.extend([a, b]);
        self.nodes[at].first = next as u32;
        self.nodes[at].count = 0;
        self.split(next);
        self.split(next + 1);
    }

    /// The nearest face to `p`, and how far it is, squared. `hint` is a face
    /// to try first.
    pub fn nearest(&self, p: DVec3, hint: u32) -> (u32, f64) {
        let mut best = (hint, away(p, &self.faces[hint as usize]));
        let mut stack = [(0u32, 0.0f64); 64];
        stack[0] = (0, self.nodes[0].away(p));
        let mut depth = 1;
        while depth > 0 {
            depth -= 1;
            let (at, gap) = stack[depth];
            if gap >= best.1 {
                continue;
            }
            let node = &self.nodes[at as usize];
            if node.count > 0 {
                for &f in &self.order[node.first as usize..(node.first + node.count) as usize] {
                    // A face is no nearer than its plane.
                    let (way, along) = self.planes[f as usize];
                    let off = way.dot(p) - along;
                    if off * off >= best.1 {
                        continue;
                    }
                    let d = away(p, &self.faces[f as usize]);
                    if d < best.1 {
                        best = (f, d);
                    }
                }
                continue;
            }
            let pair = [node.first, node.first + 1].map(|n| (n, self.nodes[n as usize].away(p)));
            let (near, far) = if pair[0].1 <= pair[1].1 {
                (pair[0], pair[1])
            } else {
                (pair[1], pair[0])
            };
            stack[depth] = far;
            stack[depth + 1] = near;
            depth += 2;
        }
        best
    }

    /// Pairs of faces that pass through each other and share no corner.
    pub fn crossings(&self, enough: usize) -> usize {
        if self.nodes.is_empty() {
            return 0;
        }
        let mut found = 0;
        let mut stack = vec![(0u32, 0u32)];
        while let Some((a, b)) = stack.pop() {
            let (na, nb) = (self.nodes[a as usize], self.nodes[b as usize]);
            if !na.meets(&nb) {
                continue;
            }
            match (na.count > 0, nb.count > 0) {
                (true, true) => {
                    let list = |n: &Node| n.first as usize..(n.first + n.count) as usize;
                    for &f in &self.order[list(&na)] {
                        for &g in &self.order[list(&nb)] {
                            if (a != b || f < g) && self.cross(f, g) {
                                found += 1;
                                if found >= enough {
                                    return found;
                                }
                            }
                        }
                    }
                }
                _ if a == b => stack.extend([
                    (na.first, na.first),
                    (na.first, na.first + 1),
                    (na.first + 1, na.first + 1),
                ]),
                (false, _) => stack.extend([(na.first, b), (na.first + 1, b)]),
                (true, false) => stack.extend([(a, nb.first), (a, nb.first + 1)]),
            }
        }
        found
    }

    fn cross(&self, f: u32, g: u32) -> bool {
        let places = |f: u32| self.soup.places_of(self.soup.triangles[f as usize]);
        let (a, b) = (places(f), places(g));
        if a.iter().any(|p| b.contains(p)) {
            return false;
        }
        let at = |t: [u32; 3]| t.map(|p| self.soup.places[p as usize]);
        let (a, b) = (at(a), at(b));
        (0..3).any(|k| pierces(a[k], a[(k + 1) % 3], b) || pierces(b[k], b[(k + 1) % 3], a))
    }
}

/// Which side of the plane through `a`, `b` and `c` the point `d` is on.
/// Exact: the numbers are whole and the sum fits an `i128`.
fn side(a: [i32; 3], b: [i32; 3], c: [i32; 3], d: [i32; 3]) -> i128 {
    let from = |p: [i32; 3]| -> [i128; 3] { std::array::from_fn(|i| p[i] as i128 - d[i] as i128) };
    let (a, b, c) = (from(a), from(b), from(c));
    a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
        + a[2] * (b[0] * c[1] - b[1] * c[0])
}

/// Whether the line from `p` to `q` goes through the inside of `t`. Touching
/// doesn't count.
fn pierces(p: [i32; 3], q: [i32; 3], t: [[i32; 3]; 3]) -> bool {
    let (over, under) = (side(t[0], t[1], t[2], p), side(t[0], t[1], t[2], q));
    if over == 0 || under == 0 || (over > 0) == (under > 0) {
        return false;
    }
    let turns = [0, 1, 2].map(|k| side(p, q, t[k], t[(k + 1) % 3]));
    turns.iter().all(|&s| s > 0) || turns.iter().all(|&s| s < 0)
}

/// The nearest point of a triangle, as shares of its corners.
pub fn shares(p: DVec3, t: &[DVec3; 3]) -> [f64; 3] {
    let (ab, ac, ap) = (t[1] - t[0], t[2] - t[0], p - t[0]);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = p - t[1];
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return [1.0 - v, v, 0.0];
    }
    let cp = p - t[2];
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return [1.0 - w, 0.0, w];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return [0.0, 1.0 - w, w];
    }
    let sum = va + vb + vc;
    if sum == 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let (v, w) = (vb / sum, vc / sum);
    [1.0 - v - w, v, w]
}

fn away(p: DVec3, t: &[DVec3; 3]) -> f64 {
    let s = shares(p, t);
    (t[0] * s[0] + t[1] * s[1] + t[2] * s[2] - p).length_squared()
}

/// How deep a face is split before its bound is taken as it is.
const DEEP: u32 = 7;
/// A bound this close to a distance that was found is close enough.
const CLOSE: f64 = 1.2;

/// The nearest face of the other surface, and how far it is, squared.
type Found = (u32, f64);

struct Reach<'a> {
    to: &'a Near<'a>,
    at_least: f64,
    at_most: f64,
}

impl Reach<'_> {
    /// How far any of `t` can be from the other surface. Convex along the
    /// face, so the worst corner bounds all of it, for whichever face of the
    /// other surface does best.
    fn bound(&self, t: &[DVec3; 3], near: [u32; 4]) -> f64 {
        let mut best = f64::INFINITY;
        for (n, f) in near.iter().enumerate() {
            if near[..n].contains(f) {
                continue;
            }
            let face = &self.to.faces[*f as usize];
            let mut worst = 0.0f64;
            for p in t {
                worst = worst.max(away(*p, face));
                if worst >= best {
                    break;
                }
            }
            best = best.min(worst);
        }
        best
    }

    /// Takes in one face, with what is nearest to its corners and some face
    /// that may be nearest to its middle.
    fn face(&mut self, t: [DVec3; 3], near: [Found; 3], guess: u32, depth: u32) {
        for (_, d) in near {
            self.at_least = self.at_least.max(d);
        }
        let ids = near.map(|(f, _)| f);
        let mut bound = self.bound(&t, [ids[0], ids[1], ids[2], guess]);
        // Under a quarter step apart nothing is worth finding out.
        let close =
            |reach: &Self, bound: f64| bound <= (reach.at_least * CLOSE * CLOSE).max(0.0625);
        let mut centre = guess;
        if !close(self, bound) {
            let found = self.to.nearest((t[0] + t[1] + t[2]) / 3.0, guess);
            self.at_least = self.at_least.max(found.1);
            if found.0 != guess {
                centre = found.0;
                bound = bound.min(self.bound(&t, [centre; 4]));
            }
        }
        if depth == 0 || close(self, bound) {
            self.at_most = self.at_most.max(bound);
            return;
        }
        let mid = [0, 1, 2].map(|k| (t[k] + t[(k + 1) % 3]) * 0.5);
        let m = [0, 1, 2].map(|k| self.to.nearest(mid[k], near[k].0));
        self.face(
            [t[0], mid[0], mid[2]],
            [near[0], m[0], m[2]],
            centre,
            depth - 1,
        );
        self.face(
            [mid[0], t[1], mid[1]],
            [m[0], near[1], m[1]],
            centre,
            depth - 1,
        );
        self.face(
            [mid[2], mid[1], t[2]],
            [m[2], m[1], near[2]],
            centre,
            depth - 1,
        );
        self.face(mid, m, centre, depth - 1);
    }
}

/// Compares `fine` with `simple`, both ways.
pub fn apart(fine: &Soup, simple: &Soup) -> Apart {
    if fine.triangles.is_empty() || simple.triangles.is_empty() {
        return Apart {
            at_most: f64::INFINITY,
            at_least: f64::INFINITY,
            ..Apart::default()
        };
    }
    let (a, b) = (Near::new(fine), Near::new(simple));
    let one = |from: &Near, to: &Near| {
        let mut reach = Reach {
            to,
            at_least: 0.0,
            at_most: 0.0,
        };
        // Corners are shared, so each is looked up once.
        let mut known: Vec<Option<Found>> = vec![None; from.soup.places.len()];
        let mut hint = 0;
        let mut first = Vec::with_capacity(from.order.len());
        for &f in &from.order {
            let places = from.soup.places_of(from.soup.triangles[f as usize]);
            let t = from.faces[f as usize];
            let near: [Found; 3] = std::array::from_fn(|k| {
                *known[places[k] as usize].get_or_insert_with(|| {
                    let found = to.nearest(t[k], hint);
                    hint = found.0;
                    found
                })
            });
            for (_, d) in near {
                reach.at_least = reach.at_least.max(d);
            }
            first.push((t, near));
        }
        // Once the far places are known, few faces need a closer look.
        for (t, near) in first {
            reach.face(t, near, near[0].0, DEEP);
        }
        (reach.at_least.sqrt(), reach.at_most.sqrt())
    };
    let (there, back) = (one(&a, &b), one(&b, &a));
    let (slide, turn) = drift(&a, &b);
    Apart {
        // Past what rounding could have hidden.
        at_most: there.1.max(back.1) * (1.0 + 1e-9) + 1e-6,
        at_least: there.0.max(back.0),
        slide,
        turn,
    }
}

/// How textures and normals moved, sampled in the middle of the fine faces.
fn drift(fine: &Near, simple: &Near) -> (f64, f64) {
    let (mut slides, mut turns) = (Vec::new(), Vec::new());
    let mut hint = 0;
    for &f in &fine.order {
        let corners = fine.soup.triangles[f as usize].map(|c| fine.soup.corners[c as usize]);
        let t = fine.faces[f as usize];
        let p = (t[0] + t[1] + t[2]) / 3.0;
        let (near, _) = simple.nearest(p, hint);
        hint = near;
        if simple.soup.materials[near as usize] != fine.soup.materials[f as usize] {
            continue;
        }
        let face = &simple.faces[near as usize];
        let share = shares(p, face);
        let other = simple.soup.triangles[near as usize].map(|c| simple.soup.corners[c as usize]);
        let mix = |c: [[f64; 2]; 3], s: [f64; 3]| {
            [0, 1].map(|k| c[0][k] * s[0] + c[1][k] * s[1] + c[2][k] * s[2])
        };
        let uv = mix(corners.map(|c| c.uv.map(|v| v as f64)), [1.0 / 3.0; 3]);
        let then = mix(other.map(|c| c.uv.map(|v| v as f64)), share);
        let solid = (t[1] - t[0]).cross(t[2] - t[0]).length();
        let u = corners.map(|c| c.uv.map(|v| v as f64));
        let flat = ((u[1][0] - u[0][0]) * (u[2][1] - u[0][1])
            - (u[1][1] - u[0][1]) * (u[2][0] - u[0][0]))
            .abs();
        if flat > 0.0 {
            let slid = ((uv[0] - then[0]).powi(2) + (uv[1] - then[1]).powi(2)).sqrt();
            slides.push(slid * (solid / flat).sqrt());
        }
        let way = |c: [crate::mesh::Corner; 3], s: [f64; 3]| {
            (0..3)
                .map(|k| c[k].way().as_dvec3() * s[k])
                .sum::<DVec3>()
                .normalize_or(DVec3::Y)
        };
        let (a, b) = (way(corners, [1.0 / 3.0; 3]), way(other, share));
        // The chord, not the angle: no trigonometry, and as good when small.
        turns.push((a - b).length());
    }
    let most = |list: &mut Vec<f64>| {
        if list.is_empty() {
            return 0.0;
        }
        let at = (list.len() - 1) * 19 / 20;
        *list.select_nth_unstable_by(at, f64::total_cmp).1
    };
    (most(&mut slides), most(&mut turns))
}
