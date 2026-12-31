//! Fewer triangles for the same shape, by letting the edges go that matter
//! least. The open rim of a surface stays where it is: that is where what was
//! seen ends.

use crate::surface::Mesh;
use glam::DVec3;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

/// How far a spot is from a few faces, squared: ten numbers that add up.
#[derive(Clone, Copy, Default)]
struct Quadric([f64; 10]);

impl Quadric {
    fn face(way: DVec3, at: f64, weight: f64) -> Self {
        let (a, b, c, d) = (way.x, way.y, way.z, -at);
        Self(
            [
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
            ]
            .map(|v| v * weight),
        )
    }

    fn add(&mut self, other: &Self) {
        for (a, b) in self.0.iter_mut().zip(other.0) {
            *a += b;
        }
    }

    fn cost(&self, p: DVec3) -> f64 {
        let q = &self.0;
        let (x, y, z) = (p.x, p.y, p.z);
        x * x * q[0]
            + 2.0 * x * (y * q[1] + z * q[2] + q[3])
            + y * y * q[4]
            + 2.0 * y * (z * q[5] + q[6])
            + z * z * q[7]
            + 2.0 * z * q[8]
            + q[9]
    }

    fn best(&self) -> Option<DVec3> {
        let q = &self.0;
        let m = glam::DMat3::from_cols(
            DVec3::new(q[0], q[1], q[2]),
            DVec3::new(q[1], q[4], q[5]),
            DVec3::new(q[2], q[5], q[7]),
        );
        let size = (q[0] + q[4] + q[7]) / 3.0;
        if m.determinant().abs() < 1e-4 * size * size * size {
            return None;
        }
        Some(m.inverse() * -DVec3::new(q[3], q[6], q[8]))
    }
}

struct Edge {
    cost: f64,
    a: u32,
    b: u32,
    to: DVec3,
    /// How often its two ends had changed when this was worked out.
    when: u32,
}

impl PartialEq for Edge {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Edge {}
impl PartialOrd for Edge {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Edge {
    fn cmp(&self, other: &Self) -> Ordering {
        // The cheapest first, and always the same one of two as cheap.
        let order = other.cost.total_cmp(&self.cost);
        order.then((other.a, other.b).cmp(&(self.a, self.b)))
    }
}

/// Lets edges go while the shape stays within `off` metres of what it was,
/// down to `least` triangles.
pub fn simplify(mesh: &Mesh, off: f32, least: usize) -> Mesh {
    let mut spots: Vec<DVec3> = mesh.positions.iter().map(|p| p.as_dvec3()).collect();
    let mut triangles: Vec<Option<[u32; 3]>> = mesh.triangles.iter().map(|t| Some(*t)).collect();
    let mut around: Vec<Vec<u32>> = vec![vec![]; spots.len()];
    let mut quadrics = vec![Quadric::default(); spots.len()];
    let mut edges: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for (t, corners) in mesh.triangles.iter().enumerate() {
        let [a, b, c] = corners.map(|i| spots[i as usize]);
        let way = (b - a).cross(c - a);
        let face = Quadric::face(way.normalize_or_zero(), way.normalize_or_zero().dot(a), 1.0);
        for k in 0..3 {
            around[corners[k] as usize].push(t as u32);
            quadrics[corners[k] as usize].add(&face);
            let (i, j) = (corners[k], corners[(k + 1) % 3]);
            *edges.entry((i.min(j), i.max(j))).or_default() += 1;
        }
    }
    // A wall along every open rim holds it in place.
    for (t, corners) in mesh.triangles.iter().enumerate() {
        for k in 0..3 {
            let (i, j) = (corners[k], corners[(k + 1) % 3]);
            if edges[&(i.min(j), i.max(j))] == 1 {
                let (p, q) = (spots[i as usize], spots[j as usize]);
                let side = (q - p).cross(mesh.way(t).as_dvec3()).normalize_or_zero();
                let wall = Quadric::face(side, side.dot(p), 8.0);
                quadrics[i as usize].add(&wall);
                quadrics[j as usize].add(&wall);
            }
        }
    }
    let mut when = vec![0u32; spots.len()];
    let offer = |a: u32, b: u32, spots: &[DVec3], quadrics: &[Quadric], when: &[u32]| {
        let mut q = quadrics[a as usize];
        q.add(&quadrics[b as usize]);
        let (p, r) = (spots[a as usize], spots[b as usize]);
        let middle = (p + r) / 2.0;
        let near = p.distance(r) * 1.5;
        let mut to = q
            .best()
            .filter(|s| s.distance(middle) < near)
            .unwrap_or(middle);
        let mut cost = q.cost(to);
        for s in [p, r, middle] {
            if q.cost(s) < cost {
                (to, cost) = (s, q.cost(s));
            }
        }
        Edge {
            cost: cost.max(0.0),
            a,
            b,
            to,
            when: when[a as usize] + when[b as usize],
        }
    };
    let mut heap: BinaryHeap<Edge> = edges
        .keys()
        .map(|(a, b)| offer(*a, *b, &spots, &quadrics, &when))
        .collect();
    let mut left = triangles.len();
    let most = f64::from(off) * f64::from(off);
    while let Some(edge) = heap.pop() {
        if left <= least || edge.cost > most {
            break;
        }
        let (a, b) = (edge.a as usize, edge.b as usize);
        let stale = around[a].is_empty() || around[b].is_empty() || edge.when != when[a] + when[b];
        if stale {
            continue;
        }
        let ring = |v: usize| -> BTreeSet<u32> {
            let own = around[v]
                .iter()
                .filter_map(|t| triangles[*t as usize])
                .flatten();
            own.filter(|i| *i as usize != v).collect()
        };
        let (ra, rb) = (ring(a), ring(b));
        let shared = around[a].iter().filter(|t| around[b].contains(t)).count();
        // Two sheets must not grow together, and no triangle may turn over.
        if ra.intersection(&rb).count() != shared {
            continue;
        }
        let flips = [(a, b), (b, a)].into_iter().any(|(v, other)| {
            around[v]
                .iter()
                .filter_map(|t| triangles[*t as usize])
                .any(|corners| {
                    if corners.contains(&(other as u32)) {
                        return false;
                    }
                    let was = corners.map(|i| spots[i as usize]);
                    let then = corners.map(|i| {
                        if i as usize == v {
                            edge.to
                        } else {
                            spots[i as usize]
                        }
                    });
                    let way = |[a, b, c]: [DVec3; 3]| (b - a).cross(c - a);
                    let (m, n) = (way(was), way(then));
                    n.dot(m) < 0.3 * n.length() * m.length() || n.length_squared() < 1e-18
                })
        });
        if flips {
            continue;
        }
        spots[a] = edge.to;
        let q = quadrics[b];
        quadrics[a].add(&q);
        for t in std::mem::take(&mut around[b]) {
            let Some(corners) = triangles[t as usize] else {
                continue;
            };
            if corners.contains(&(a as u32)) {
                triangles[t as usize] = None;
                left -= 1;
                for i in corners {
                    around[i as usize].retain(|o| *o != t);
                }
            } else {
                triangles[t as usize] =
                    Some(corners.map(|i| if i as usize == b { a as u32 } else { i }));
                around[a].push(t);
            }
        }
        when[a] += 1 + when[b];
        for other in ring_of(a, &around, &triangles) {
            let (i, j) = (other.min(a as u32), other.max(a as u32));
            heap.push(offer(i, j, &spots, &quadrics, &when));
        }
    }
    let plain = Mesh {
        positions: spots.iter().map(|p| p.as_vec3()).collect(),
        triangles: triangles.into_iter().flatten().collect(),
    };
    let count = plain.triangles.len();
    plain.part(0..count)
}

fn ring_of(v: usize, around: &[Vec<u32>], triangles: &[Option<[u32; 3]>]) -> BTreeSet<u32> {
    let own = around[v]
        .iter()
        .filter_map(|t| triangles[*t as usize])
        .flatten();
    own.filter(|i| *i as usize != v).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    /// A bumpy sheet with a hole in it.
    fn sheet() -> Mesh {
        let n = 40;
        let mut mesh = Mesh::default();
        for j in 0..=n {
            for i in 0..=n {
                let (x, z) = (i as f32 * 0.05, j as f32 * 0.05);
                let y = if x > 1.0 { (x - 1.0) * 0.8 } else { 0.0 };
                mesh.positions.push(Vec3::new(x, y, z));
            }
        }
        for j in 0..n {
            for i in 0..n {
                if (10..16).contains(&i) && (10..20).contains(&j) {
                    continue;
                }
                let a = (j * (n + 1) + i) as u32;
                let (b, c, d) = (a + 1, a + n as u32 + 1, a + n as u32 + 2);
                mesh.triangles.push([a, c, b]);
                mesh.triangles.push([b, c, d]);
            }
        }
        mesh
    }

    #[test]
    fn a_plain_shape_needs_few_triangles_and_keeps_its_hole() {
        let mesh = sheet();
        let small = simplify(&mesh, 0.004, 4);
        assert!(small.triangles.len() < 60, "{}", small.triangles.len());
        assert!((small.area() - mesh.area()).abs() < 0.02 * mesh.area());
        for p in &mesh.positions {
            let near = (0..small.triangles.len())
                .map(|t| crate::surface::distance(*p, small.corners(t)))
                .fold(f32::INFINITY, f32::min);
            let inside = p.x > 0.51 && p.x < 0.79 && p.z > 0.51 && p.z < 0.99;
            assert!(
                if inside { near > 0.005 } else { near < 0.012 },
                "{p} {near}"
            );
        }
        assert!((0..small.triangles.len()).all(|t| small.way(t).y > 0.0));
        assert_eq!(simplify(&mesh, 0.004, 4), small, "the same every time");
    }
}
