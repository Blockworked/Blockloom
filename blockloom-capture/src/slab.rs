//! A floor, wall or ceiling as a clean face: how far it goes, where it was
//! seen, where shots looked right through it, and where nobody looked.

use crate::pieces::Flat;
use crate::view::{View, each};
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// The face's own axes. For a wall, `u` goes along it and `v` up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Face {
    pub origin: Vec3,
    pub u: Vec3,
    pub v: Vec3,
}

impl Face {
    pub fn of(flat: &Flat, along: Vec3) -> Self {
        let way = flat.way;
        let v = if way.y.abs() > 0.5 {
            // Level ones follow the walls.
            (along - way * way.dot(along)).normalize_or(way.any_orthonormal_vector())
        } else {
            (Vec3::Y - way * way.y).normalize_or(Vec3::Y)
        };
        Self {
            origin: way * flat.at,
            u: v.cross(way),
            v,
        }
    }

    pub fn way(&self) -> Vec3 {
        self.u.cross(self.v)
    }

    pub fn put(&self, p: Vec2) -> Vec3 {
        self.origin + self.u * p.x + self.v * p.y
    }

    pub fn take(&self, p: Vec3) -> Vec2 {
        let p = p - self.origin;
        Vec2::new(p.dot(self.u), p.dot(self.v))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Spot {
    /// Nobody looked, or something was in the way.
    #[default]
    Unseen,
    Seen,
    /// Shots looked right through.
    Open,
    /// Some say one thing and some another.
    Conflicted,
}

/// An oblong of a face, from its lowest corner.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Oblong {
    pub lo: Vec2,
    pub hi: Vec2,
}

impl Oblong {
    pub fn size(&self) -> Vec2 {
        self.hi - self.lo
    }

    pub fn holds(&self, p: Vec2) -> bool {
        p.cmpge(self.lo).all() && p.cmple(self.hi).all()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Opening {
    pub shape: Oblong,
    /// How wide and tall it surely is, all the way.
    pub clear: Vec2,
    /// Whether it goes down to the bottom of the slab.
    pub to_floor: bool,
    /// Its author's word, and not seen.
    pub authored: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Slab {
    pub face: Face,
    pub reach: Oblong,
    pub cell: f32,
    pub size: [usize; 2],
    pub spots: Vec<Spot>,
    pub openings: Vec<Opening>,
}

impl Slab {
    pub fn at(&self, i: usize, j: usize) -> Spot {
        self.spots[j * self.size[0] + i]
    }

    fn middle(&self, i: usize, j: usize) -> Vec2 {
        let step = self.step();
        self.reach.lo + Vec2::new((i as f32 + 0.5) * step.x, (j as f32 + 0.5) * step.y)
    }

    fn step(&self) -> Vec2 {
        self.reach.size() / Vec2::new(self.size[0] as f32, self.size[1] as f32)
    }

    /// Share of it that was seen, that is open, and that nobody knows.
    pub fn shares(&self) -> [f32; 3] {
        let count = |s: Spot| self.spots.iter().filter(|o| **o == s).count() as f32;
        let all = self.spots.len().max(1) as f32;
        let (seen, open) = (count(Spot::Seen) / all, count(Spot::Open) / all);
        [seen, open, 1.0 - seen - open]
    }
}

/// Where faces nearby end this one, as a line each: a wall ends at the floor.
fn ends(face: &Face, others: &[Flat], reach: &mut Oblong, snap: f32) {
    for other in others {
        let (a, b) = (face.u.dot(other.way), face.v.dot(other.way));
        for (axis, part, rest) in [(0, a, b), (1, b, a)] {
            if part.abs() < 0.98 || rest.abs() > 0.2 {
                continue;
            }
            let at = (other.at - other.way.dot(face.origin)) / part;
            // It faces inward, so this end or the other.
            let end = if part > 0.0 {
                &mut reach.lo[axis]
            } else {
                &mut reach.hi[axis]
            };
            if (*end - at).abs() < snap {
                *end = at;
            }
        }
    }
}

/// Looks along every shot at every spot of a face. `reach` is how far the
/// surface that was taken for it goes.
pub fn look(
    flat: &Flat,
    along: Vec3,
    points: impl Iterator<Item = Vec3>,
    others: &[Flat],
    views: &[&View],
    cell: f32,
) -> Option<Slab> {
    let face = Face::of(flat, along);
    let (mut us, mut vs): (Vec<f32>, Vec<f32>) =
        points.map(|p| face.take(p)).map(|p| (p.x, p.y)).unzip();
    if us.len() < 8 {
        return None;
    }
    us.sort_by(f32::total_cmp);
    vs.sort_by(f32::total_cmp);
    let share = |all: &[f32], q: f32| all[((all.len() - 1) as f32 * q) as usize];
    let mut reach = Oblong {
        lo: Vec2::new(share(&us, 0.001), share(&vs, 0.001)),
        hi: Vec2::new(share(&us, 0.999), share(&vs, 0.999)),
    };
    ends(&face, others, &mut reach, cell * 5.0);
    let wide = reach.size();
    if wide.min_element() < cell {
        return None;
    }
    let size = [0, 1].map(|a| ((wide[a] / cell).round() as usize).clamp(1, 4096));
    let mut slab = Slab {
        face,
        reach,
        cell,
        size,
        spots: vec![],
        openings: vec![],
    };
    let way = face.way();
    let rows = each((0..size[1]).collect(), |j| {
        (0..size[0])
            .map(|i| ask(slab.face.put(slab.middle(i, j)), way, views, cell))
            .collect::<Vec<_>>()
    });
    slab.spots = rows.concat();
    settle(&mut slab);
    slab.openings = openings(&slab);
    Some(slab)
}

fn ask(p: Vec3, way: Vec3, views: &[&View], cell: f32) -> Spot {
    let (p, way, cell) = (p.as_dvec3(), way.as_dvec3(), f64::from(cell));
    let (mut hits, mut through) = (0.0, 0.0);
    for view in views {
        let Some(depth) = &view.depth else { continue };
        let to = view.pose.at - p;
        let facing = way.dot(to) / to.length().max(1e-9);
        if facing < 0.1 {
            continue;
        }
        let local = view.pose.within(p);
        let Some(px) = view.deep.see(local) else {
            continue;
        };
        let Some((seen, _)) = depth.around(px) else {
            continue;
        };
        let (seen, deep) = (f64::from(seen), view.deep.deep(local));
        // How far behind the face the spot it saw is, and not how much
        // farther along: the side of a doorway is seen right past its edge.
        let slack = cell * 0.5 + (3.0 * view.doubt(deep) + deep * view.step()) * facing;
        // The near ones count for more.
        let sure = 1.0 / (0.5 + deep);
        let behind = (seen - deep) / deep.max(1e-6) * to.length() * facing;
        if behind.abs() <= slack {
            hits += sure;
        } else if behind > slack + cell * 0.7 && depth.steady(px) {
            through += sure;
        }
    }
    if hits + through == 0.0 {
        Spot::Unseen
    } else if hits > through * 2.0 {
        Spot::Seen
    } else if through > hits * 2.0 {
        Spot::Open
    } else {
        Spot::Conflicted
    }
}

/// A spot that all its neighbours disagree with is a slip of one shot. Gaps
/// of a cell or two between seen ones are closed.
fn settle(slab: &mut Slab) {
    let [w, h] = slab.size;
    for _ in 0..2 {
        let old = slab.spots.clone();
        for j in 0..h {
            for i in 0..w {
                let own = old[j * w + i];
                let (mut seen, mut open, mut all) = (0, 0, 0);
                for (di, dj) in [
                    (-1i64, 0i64),
                    (1, 0),
                    (0, -1),
                    (0, 1),
                    (-1, -1),
                    (1, 1),
                    (-1, 1),
                    (1, -1),
                ] {
                    let (x, y) = (i as i64 + di, j as i64 + dj);
                    if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                        continue;
                    }
                    all += 1;
                    match old[y as usize * w + x as usize] {
                        Spot::Seen => seen += 1,
                        Spot::Open => open += 1,
                        _ => {}
                    }
                }
                let next = &mut slab.spots[j * w + i];
                if own != Spot::Seen && seen * 8 >= all * 5 {
                    *next = Spot::Seen;
                } else if own != Spot::Open && open * 8 >= all * 5 {
                    *next = Spot::Open;
                }
            }
        }
    }
}

/// Smaller than this and it is a crack, not an opening.
const LEAST: Vec2 = Vec2::new(0.25, 0.25);

/// Oblong openings, from where shots looked right through.
fn openings(slab: &Slab) -> Vec<Opening> {
    let [w, h] = slab.size;
    let step = slab.step();
    let mut done = vec![false; w * h];
    let mut out = Vec::new();
    for start in 0..w * h {
        if done[start] || slab.spots[start] != Spot::Open {
            continue;
        }
        let (mut own, mut at) = (vec![start], 0);
        done[start] = true;
        while at < own.len() {
            let (i, j) = (own[at] % w, own[at] / w);
            at += 1;
            let near = [
                (i > 0).then(|| (i - 1, j)),
                (i + 1 < w).then_some((i + 1, j)),
                (j > 0).then(|| (i, j - 1)),
                (j + 1 < h).then_some((i, j + 1)),
            ];
            for (x, y) in near.into_iter().flatten() {
                let n = y * w + x;
                if !done[n] && slab.spots[n] == Spot::Open {
                    done[n] = true;
                    own.push(n);
                }
            }
        }
        // How far it goes in every row and column, and what most of them say.
        let mut rows: Vec<Option<(usize, usize)>> = vec![None; h];
        let mut columns: Vec<Option<(usize, usize)>> = vec![None; w];
        for n in &own {
            let (i, j) = (n % w, n / w);
            let grow = |span: &mut Option<(usize, usize)>, v: usize| {
                let (lo, hi) = span.unwrap_or((v, v));
                *span = Some((lo.min(v), hi.max(v)));
            };
            grow(&mut rows[j], i);
            grow(&mut columns[i], j);
        }
        let ends = |spans: &[Option<(usize, usize)>]| {
            let mut lo: Vec<usize> = spans.iter().flatten().map(|s| s.0).collect();
            let mut hi: Vec<usize> = spans.iter().flatten().map(|s| s.1 + 1).collect();
            lo.sort_unstable();
            hi.sort_unstable();
            let pick =
                |all: &[usize], q: f32| all[((all.len() - 1) as f32 * q).round() as usize] as f32;
            // The middle one, and what nine in ten leave free.
            let clear = pick(&hi, 0.1) - pick(&lo, 0.9);
            (pick(&lo, 0.5), pick(&hi, 0.5), clear.max(0.0))
        };
        let (u0, u1, wide) = ends(&rows);
        let (v0, v1, tall) = ends(&columns);
        let mut shape = Oblong {
            lo: slab.reach.lo + Vec2::new(u0, v0) * step,
            hi: slab.reach.lo + Vec2::new(u1, v1) * step,
        };
        if shape.size().cmplt(LEAST).any() || (own.len() as f32) < (u1 - u0) * (v1 - v0) * 0.6 {
            continue;
        }
        // An edge is somewhere in the cell that shots disagree about.
        let doubt = |i: f32, j: f32| {
            let inside = i >= 0.0 && j >= 0.0 && (i as usize) < w && (j as usize) < h;
            inside && !matches!(slab.at(i as usize, j as usize), Spot::Seen | Spot::Open)
        };
        let (mu, mv) = (((u0 + u1) / 2.0).floor(), ((v0 + v1) / 2.0).floor());
        let half = |on: bool| if on { 0.5 } else { 0.0 };
        shape.lo -= Vec2::new(half(doubt(u0 - 1.0, mv)), half(doubt(mu, v0 - 1.0))) * step;
        shape.hi += Vec2::new(half(doubt(u1, mv)), half(doubt(mu, v1))) * step;
        let to_floor = slab.face.way().y.abs() < 0.5 && shape.lo.y - slab.reach.lo.y < 4.0 * step.y;
        if to_floor {
            shape.lo.y = slab.reach.lo.y;
        }
        out.push(Opening {
            shape,
            // Half a cell on each side may still be wall.
            clear: (Vec2::new(wide, tall) * step - step).max(Vec2::ZERO),
            to_floor,
            authored: false,
        });
    }
    out.sort_by(|a, b| {
        let area = |o: &Opening| o.shape.size().element_product();
        area(b).total_cmp(&area(a))
    });
    out
}

/// The slab as oblongs that don't overlap: all of it but its openings, or
/// only where it was seen. Answers whether each was seen, too.
pub fn tiles(slab: &Slab, fill: bool) -> Vec<(Oblong, bool)> {
    let lines = |axis: usize| {
        let step = slab.step()[axis];
        let (lo, hi) = (slab.reach.lo[axis], slab.reach.hi[axis]);
        let mut all: Vec<f32> = (0..=slab.size[axis])
            .map(|i| lo + i as f32 * step)
            .collect();
        for o in &slab.openings {
            for edge in [o.shape.lo[axis], o.shape.hi[axis]] {
                if edge > lo && edge < hi {
                    all.push(edge);
                }
            }
        }
        all.sort_by(f32::total_cmp);
        all.dedup_by(|a, b| (*a - *b).abs() < step * 1e-3);
        all
    };
    let (us, vs) = (lines(0), lines(1));
    let (w, h) = (us.len() - 1, vs.len() - 1);
    // 0 is not there, 1 is seen, 2 is its author's word.
    let mut kinds = vec![0u8; w * h];
    let step = slab.step();
    for j in 0..h {
        for i in 0..w {
            let p = Vec2::new(us[i] + us[i + 1], vs[j] + vs[j + 1]) / 2.0;
            if slab.openings.iter().any(|o| o.shape.holds(p)) {
                continue;
            }
            let at = (p - slab.reach.lo) / step;
            let spot = slab.at(
                (at.x as usize).min(slab.size[0] - 1),
                (at.y as usize).min(slab.size[1] - 1),
            );
            kinds[j * w + i] = match spot {
                Spot::Seen => 1,
                _ if fill => 2,
                _ => 0,
            };
        }
    }
    let mut out = Vec::new();
    for j in 0..h {
        for i in 0..w {
            let kind = kinds[j * w + i];
            if kind == 0 {
                continue;
            }
            let mut x = i;
            while x + 1 < w && kinds[j * w + x + 1] == kind {
                x += 1;
            }
            let mut y = j;
            while y + 1 < h && (i..=x).all(|k| kinds[(y + 1) * w + k] == kind) {
                y += 1;
            }
            for l in j..=y {
                kinds[l * w + i..=l * w + x].fill(0);
            }
            let oblong = Oblong {
                lo: Vec2::new(us[i], vs[j]),
                hi: Vec2::new(us[x + 1], vs[y + 1]),
            };
            out.push((oblong, kind == 1));
        }
    }
    out
}

/// The same area in as few oblongs as it takes, whoever said it is there.
pub fn solids(slab: &Slab, fill: bool) -> Vec<Oblong> {
    let mut plain = slab.clone();
    if fill {
        plain.spots.fill(Spot::Seen);
    }
    tiles(&plain, fill).into_iter().map(|(o, _)| o).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Lens;
    use crate::fixture;

    #[test]
    fn a_doorway_is_open_and_what_a_cabinet_hides_is_unseen() {
        let place = fixture::workshop();
        let lens = Lens::flat("l", [160, 120], 110.0);
        let views: Vec<View> = fixture::workshop_poses(24)
            .into_iter()
            .enumerate()
            .map(|(n, pose)| {
                let depth = place.depth(&lens, &pose, 0.003, 5.0, n as i64);
                View {
                    id: n.to_string(),
                    pass: 0,
                    pose,
                    lens: lens.clone(),
                    photo: None,
                    deep: lens.clone(),
                    depth: Some(std::sync::Arc::new(depth)),
                    off: 0.003,
                    held: false,
                }
            })
            .collect();
        let all: Vec<&View> = views.iter().collect();
        let (x, z) = (fixture::ROOM.x as f32 / 2.0, fixture::ROOM.z as f32 / 2.0);
        let floor = Flat {
            way: Vec3::Y,
            at: 0.0,
        };
        let sides = [
            floor,
            Flat {
                way: -Vec3::Y,
                at: -fixture::ROOM.y as f32,
            },
            Flat {
                way: Vec3::Z,
                at: -z,
            },
            Flat {
                way: -Vec3::Z,
                at: -z,
            },
        ];
        // The corners a little short of the true ones: the floor and the
        // walls beside it say where it ends.
        let corners = |x: f32| {
            (0..100).map(move |n| {
                let (a, b) = ((n % 10) as f32 / 9.0, (n / 10) as f32 / 9.0);
                Vec3::new(x, 0.05 + a * 2.6, -z + 0.06 + b * (2.0 * z - 0.12))
            })
        };
        let east = Flat {
            way: -Vec3::X,
            at: -x,
        };
        let slab = look(&east, Vec3::X, corners(x), &sides, &all, 0.03).unwrap();
        assert!(
            (slab.reach.size() - Vec2::new(4.4, 2.7))
                .abs()
                .max_element()
                < 1e-3
        );
        println!("{:?} {:?}", slab.shares(), slab.openings);
        let [door, wide, tall] = fixture::DOOR.map(|v| v as f32);
        assert_eq!(slab.openings.len(), 1);
        let hole = slab.openings[0];
        assert!(hole.to_floor);
        // A pixel is 3 cm wide there. It never comes out wider than it is.
        let short = Vec2::new(wide, tall) - hole.shape.size();
        assert!(
            short.min_element() > -0.02 && short.max_element() < 0.1,
            "{short}"
        );
        assert!(
            hole.clear.x <= wide && hole.clear.y <= tall,
            "{:?}",
            hole.clear
        );
        let middle = slab.face.put((hole.shape.lo + hole.shape.hi) / 2.0);
        assert!((middle.z - door).abs() < 0.05);

        let west = Flat {
            way: Vec3::X,
            at: -x,
        };
        let slab = look(&west, Vec3::X, corners(-x), &sides, &all, 0.03).unwrap();
        assert!(slab.openings.is_empty(), "what is hidden is no doorway");
        let behind = slab.face.take(Vec3::new(-x, 0.6, -0.75));
        let at = (behind - slab.reach.lo) / slab.step();
        assert_eq!(slab.at(at.x as usize, at.y as usize), Spot::Unseen);
        // Left open as seen, closed only by its author.
        let area = |tiles: &[(Oblong, bool)]| -> f32 {
            tiles.iter().map(|(o, _)| o.size().element_product()).sum()
        };
        let (seen, filled) = (tiles(&slab, false), tiles(&slab, true));
        assert!(seen.iter().all(|(o, _)| !o.holds(behind)));
        assert!((area(&filled) - 4.4 * 2.7).abs() < 0.01);
        assert!(area(&seen) < area(&filled) - 0.8);
        assert!(filled.iter().any(|(o, seen)| o.holds(behind) && !seen));
        assert_eq!(solids(&slab, true).len(), 1);
    }
}
