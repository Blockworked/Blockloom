//! The surface in a volume, and what every triangle of it rests on. A
//! triangle that shots don't bear out from the side it faces isn't kept as
//! something seen, however the volume came to have it.

use crate::calibrate::Standing;
use crate::view::{View, each};
use crate::volume::Volume;
use glam::{DVec3, Vec3};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

impl Mesh {
    pub fn corners(&self, t: usize) -> [Vec3; 3] {
        self.triangles[t].map(|i| self.positions[i as usize])
    }

    /// Twice its area, along the way it faces.
    pub fn way(&self, t: usize) -> Vec3 {
        let [a, b, c] = self.corners(t);
        (b - a).cross(c - a)
    }

    pub fn middle(&self, t: usize) -> Vec3 {
        let [a, b, c] = self.corners(t);
        (a + b + c) / 3.0
    }

    pub fn bounds(&self) -> [Vec3; 2] {
        let mut out = [Vec3::INFINITY, Vec3::NEG_INFINITY];
        for p in &self.positions {
            out = [out[0].min(*p), out[1].max(*p)];
        }
        out
    }

    pub fn area(&self) -> f32 {
        (0..self.triangles.len())
            .map(|t| self.way(t).length() / 2.0)
            .sum()
    }

    /// Only these triangles, and the points they use.
    pub fn part(&self, keep: impl Iterator<Item = usize>) -> Mesh {
        let mut numbers = vec![u32::MAX; self.positions.len()];
        let mut out = Mesh::default();
        for t in keep {
            let corners = self.triangles[t].map(|i| {
                let n = &mut numbers[i as usize];
                if *n == u32::MAX {
                    *n = out.positions.len() as u32;
                    out.positions.push(self.positions[i as usize]);
                }
                *n
            });
            out.triangles.push(corners);
        }
        out
    }

    /// One way for each point, the middle of what meets there.
    pub fn normals(&self) -> Vec<Vec3> {
        let mut out = vec![Vec3::ZERO; self.positions.len()];
        for (t, corners) in self.triangles.iter().enumerate() {
            let way = self.way(t);
            for i in corners {
                out[*i as usize] += way;
            }
        }
        out.iter().map(|n| n.normalize_or(Vec3::Y)).collect()
    }
}

/// What a triangle rests on.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Support {
    /// Shots that saw it there, and ones that looked right through it.
    pub hits: u8,
    pub through: u8,
    /// Which goes those were, a bit each.
    pub passes: u32,
    /// How far they are from each other about it, in metres.
    pub spread: f32,
}

impl Support {
    pub fn standing(&self) -> Standing {
        if self.through > 0 && self.through * 3 >= self.hits {
            Standing::Conflicted
        } else if self.hits >= 2 {
            Standing::Seen
        } else if self.hits == 1 {
            Standing::Thin
        } else {
            Standing::Unseen
        }
    }
}

/// Where a volume goes from solid to empty, as one mesh. Cells with a corner
/// nobody saw have no surface, so what wasn't seen stays open.
pub fn extract(volume: &Volume) -> Mesh {
    let [nx, ny, nz] = volume.size;
    if nx < 2 || ny < 2 || nz < 2 {
        return Mesh::default();
    }
    const SIDES: [[usize; 2]; 12] = [
        [0, 1],
        [2, 3],
        [4, 5],
        [6, 7],
        [0, 2],
        [1, 3],
        [4, 6],
        [5, 7],
        [0, 4],
        [1, 5],
        [2, 6],
        [3, 7],
    ];
    // One point for each cell the surface goes through.
    let layers = each((0..nz - 1).collect(), |k| {
        let mut points: Vec<(u32, Vec3)> = Vec::new();
        for j in 0..ny - 1 {
            for i in 0..nx - 1 {
                let base = volume.at([i, j, k]);
                let corner = |c: usize| base + (c & 1) + ((c >> 1) & 1) * nx + (c >> 2) * nx * ny;
                let mut far = [0.0f32; 8];
                let mut below = 0;
                let mut whole = true;
                for (c, far) in far.iter_mut().enumerate() {
                    let n = corner(c);
                    whole &= volume.weight[n] > 0.0;
                    *far = volume.far[n];
                    below += usize::from(*far < 0.0);
                }
                if !whole || below == 0 || below == 8 {
                    continue;
                }
                let (mut sum, mut count) = (Vec3::ZERO, 0.0);
                for [a, b] in SIDES {
                    if (far[a] < 0.0) == (far[b] < 0.0) {
                        continue;
                    }
                    let t = far[a] / (far[a] - far[b]);
                    let spot = |c: usize| {
                        Vec3::new((c & 1) as f32, ((c >> 1) & 1) as f32, (c >> 2) as f32)
                    };
                    sum += spot(a) + (spot(b) - spot(a)) * t;
                    count += 1.0;
                }
                let at = Vec3::new(i as f32, j as f32, k as f32) + sum / count;
                points.push(((j * nx + i) as u32, at));
            }
        }
        points
    });
    let mut mesh = Mesh::default();
    let mut below: Vec<u32> = vec![u32::MAX; nx * ny];
    let (lo, cell) = (volume.lo.as_vec3(), volume.cell as f32);
    for (k, points) in layers.iter().enumerate() {
        let mut here = vec![u32::MAX; nx * ny];
        for (n, p) in points {
            here[*n as usize] = mesh.positions.len() as u32;
            mesh.positions.push(lo + *p * cell);
        }
        // Each edge of the grid the surface crosses joins the four cells
        // around it.
        for (n, _) in points {
            let n = *n as usize;
            let (i, j) = (n % nx, n / nx);
            let base = volume.at([i, j, k]);
            let solid = volume.far[base] < 0.0;
            let mut quad = |other: usize, cells: [u32; 4]| {
                if (volume.far[other] < 0.0) == solid || cells.contains(&u32::MAX) {
                    return;
                }
                let [a, b, c, d] = if solid {
                    cells
                } else {
                    [cells[3], cells[2], cells[1], cells[0]]
                };
                // Split along the shorter way across.
                let p = |i: u32| mesh.positions[i as usize];
                if p(a).distance_squared(p(c)) <= p(b).distance_squared(p(d)) {
                    mesh.triangles.push([a, b, c]);
                    mesh.triangles.push([a, c, d]);
                } else {
                    mesh.triangles.push([b, c, d]);
                    mesh.triangles.push([b, d, a]);
                }
            };
            if j > 0 && k > 0 {
                quad(base + 1, [below[n - nx], below[n], here[n], here[n - nx]]);
            }
            if i > 0 && k > 0 {
                quad(base + nx, [below[n - 1], here[n - 1], here[n], below[n]]);
            }
            if i > 0 && j > 0 {
                quad(
                    base + nx * ny,
                    [here[n - nx - 1], here[n - nx], here[n], here[n - 1]],
                );
            }
        }
        below = here;
    }
    mesh
}

/// Asks every shot about every triangle: was it there, from the side it
/// faces, and all the way round the spot?
pub fn support(mesh: &Mesh, views: &[&View], cell: f64) -> Vec<Support> {
    let all: Vec<usize> = (0..mesh.triangles.len()).collect();
    let parts: Vec<&[usize]> = all.chunks(4096).collect();
    let ask = |t: usize| {
        let (p, way) = (
            mesh.middle(t).as_dvec3(),
            mesh.way(t).as_dvec3().normalize_or_zero(),
        );
        let mut out = Support::default();
        let (mut sum, mut square, mut count) = (0.0, 0.0, 0.0);
        for view in views {
            let Some(depth) = &view.depth else { continue };
            let to = view.pose.at - p;
            let far = to.length();
            let facing = way.dot(to) / far.max(1e-9);
            if facing < 0.17 {
                continue;
            }
            let local = view.pose.within(p);
            let Some(px) = view.deep.see(local) else {
                continue;
            };
            let Some((seen, jump)) = depth.around(px) else {
                continue;
            };
            let (seen, deep) = (f64::from(seen), view.deep.deep(local));
            // Steep surfaces go deeper within one pixel.
            let slope = deep * view.step() / facing;
            let slack = cell * 0.75 + 3.0 * view.doubt(deep) + slope * 0.6;
            let gap = seen - deep;
            if gap.abs() <= slack {
                if f64::from(jump) > slack * 2.0 + slope * 2.0 {
                    continue;
                }
                out.hits = out.hits.saturating_add(1);
                out.passes |= 1 << view.pass.min(31);
                (sum, square, count) = (sum + gap, square + gap * gap, count + 1.0);
            } else if gap > slack * 2.0 + cell && f64::from(jump) < gap {
                out.through = out.through.saturating_add(1);
            }
        }
        if count > 0.0 {
            let mean = sum / count;
            out.spread = ((square / count - mean * mean).max(0.0) + mean * mean).sqrt() as f32;
        }
        out
    };
    each(parts, |part| {
        part.iter().map(|t| ask(*t)).collect::<Vec<_>>()
    })
    .concat()
}

/// Which triangles hang together, as a number for each. Points that are the
/// same join them.
pub fn islands(mesh: &Mesh) -> Vec<u32> {
    let mut root: Vec<u32> = (0..mesh.positions.len() as u32).collect();
    fn find(root: &mut [u32], mut i: u32) -> u32 {
        while root[i as usize] != i {
            root[i as usize] = root[root[i as usize] as usize];
            i = root[i as usize];
        }
        i
    }
    for [a, b, c] in &mesh.triangles {
        for (x, y) in [(*a, *b), (*b, *c)] {
            let (x, y) = (find(&mut root, x), find(&mut root, y));
            root[x.max(y) as usize] = x.min(y);
        }
    }
    mesh.triangles
        .iter()
        .map(|t| find(&mut root, t[0]))
        .collect()
}

/// The mesh with only what was seen, without crumbs smaller than `least`
/// square metres.
pub fn kept(mesh: &Mesh, support: &[Support], least: f32) -> (Mesh, Vec<Support>) {
    let ok: Vec<usize> = (0..mesh.triangles.len())
        .filter(|t| matches!(support[*t].standing(), Standing::Seen | Standing::Thin))
        .collect();
    let part = mesh.part(ok.iter().copied());
    let island = islands(&part);
    let mut areas = std::collections::HashMap::new();
    for (t, of) in island.iter().enumerate() {
        *areas.entry(*of).or_insert(0.0) += part.way(t).length() / 2.0;
    }
    let big: Vec<usize> = (0..island.len())
        .filter(|t| areas[&island[*t]] >= least)
        .collect();
    let support = big.iter().map(|t| support[ok[*t]]).collect();
    (part.part(big.into_iter()), support)
}

/// How far `p` is from a triangle.
pub fn distance(p: Vec3, [a, b, c]: [Vec3; 3]) -> f32 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return ap.length();
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return bp.length();
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return (ap - ab * (d1 / (d1 - d3))).length();
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return cp.length();
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return (ap - ac * (d2 / (d2 - d6))).length();
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (bp - (c - b) * w).length();
    }
    let n = ab.cross(ac).normalize_or_zero();
    ap.dot(n).abs()
}

/// A box in the world that a mesh lies in, as doubles.
pub fn reach(mesh: &Mesh) -> [DVec3; 2] {
    mesh.bounds().map(|p| p.as_dvec3())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Lens;
    use crate::fixture;

    #[test]
    fn what_comes_out_was_there_and_nothing_else_is_claimed() {
        let place = fixture::workshop();
        let lens = Lens::flat("l", [320, 240], 220.0);
        let views: Vec<View> = fixture::workshop_poses(20)
            .into_iter()
            .enumerate()
            .map(|(n, pose)| {
                let mut view = place.view(&format!("s{n}"), pose, &lens, 2, 5.0);
                view.photo = None;
                view
            })
            .collect();
        let all: Vec<&View> = views.iter().collect();
        let (lo, hi) = crate::volume::bounds(&all, &[]).unwrap();
        println!("box {lo:.2} {hi:.2}");
        let mut volume = Volume::new(lo, hi, 0.04).unwrap();
        let clock = std::time::Instant::now();
        volume.see(&all);
        println!("fused {:?} in {:?}", volume.size, clock.elapsed());
        let mesh = extract(&volume);
        println!(
            "{} triangles by {:?}",
            mesh.triangles.len(),
            clock.elapsed()
        );
        let support = support(&mesh, &all, 0.04);
        println!("asked by {:?}", clock.elapsed());
        let mut by = std::collections::BTreeMap::new();
        for (t, s) in support.iter().enumerate() {
            let off = place.off(mesh.middle(t).as_dvec3());
            by.entry(s.standing()).or_insert_with(Vec::new).push(off);
        }
        for (standing, offs) in &mut by {
            offs.sort_by(f64::total_cmp);
            let at = |q: f64| offs[((offs.len() - 1) as f64 * q) as usize];
            println!(
                "{standing:?}: {} half {:.4} most {:.4} worst {:.4}",
                offs.len(),
                at(0.5),
                at(0.95),
                at(1.0)
            );
        }
        let seen = &by[&Standing::Seen];
        let at = |q: f64| seen[((seen.len() - 1) as f64 * q) as usize];
        assert!(at(0.5) < 0.008 && at(0.95) < 0.035);
        let (mesh, support) = kept(&mesh, &support, 0.01);
        assert_eq!(mesh.triangles.len(), support.len());
        // Nobody looked behind the cabinet, and nothing is said to be there.
        let hidden = place.solid("hidden").unwrap().at.as_vec3();
        let near = |t: usize| {
            let p = mesh.middle(t) - hidden;
            p.x.abs() < 0.13 && p.y.abs() < 0.3 && p.z.abs() < 0.27
        };
        let claimed = (0..mesh.triangles.len()).filter(|t| near(*t)).count();
        assert_eq!(claimed, 0);
    }

    #[test]
    fn a_single_shot_is_thin_and_a_false_wall_is_a_conflict() {
        let place = fixture::workshop();
        let lens = Lens::flat("l", [160, 120], 110.0);
        let poses = fixture::workshop_poses(20);
        let one = place.view("a", poses[0], &lens, 1, 6.0);
        let mut volume = Volume::new(
            DVec3::new(-3.2, -0.2, -2.4),
            DVec3::new(3.2, 2.9, 2.4),
            0.05,
        )
        .unwrap();
        volume.see(&[&one]);
        let mesh = extract(&volume);
        let said = support(&mesh, &[&one], 0.05);
        assert!(said.iter().all(|s| s.standing() != Standing::Seen));
        assert!(said.iter().any(|s| s.standing() == Standing::Thin));
        // A sheet in the middle of the room that others look right through.
        let sheet = Mesh {
            positions: [[0.0, 0.4, -0.3], [0.0, 0.4, 0.3], [0.0, 1.4, 0.0]]
                .map(Vec3::from)
                .to_vec(),
            triangles: vec![[0, 1, 2], [0, 2, 1]],
        };
        let views: Vec<View> = (0..20)
            .map(|n| place.view(&format!("s{n}"), poses[n], &lens, 1, 6.0))
            .collect();
        let all: Vec<&View> = views.iter().collect();
        let said = support(&sheet, &all, 0.05);
        assert!(
            said.iter().any(|s| s.standing() == Standing::Conflicted),
            "{said:?}"
        );
        assert!(said.iter().all(|s| s.hits == 0));
    }
}
