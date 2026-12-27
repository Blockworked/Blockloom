//! Ray casts through the cells: a grid walk (Amanatides and Woo) in cell
//! units, so every cell the ray crosses is visited once, in order.

use crate::grid::Grid;
use crate::subcell::N;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// The first solid cell the ray enters.
    pub cell: [i32; 3],
    /// The face it entered through, pointing back at the ray (zero when the
    /// ray starts inside the cell).
    pub normal: [i32; 3],
    /// How far along the ray, in cell units.
    pub distance: f32,
    /// In a carved cell, the subcell the ray hit (eighths of the cell).
    pub sub: Option<[u8; 3]>,
}

impl Hit {
    /// The empty cell the ray was in just before the hit.
    pub fn before(&self) -> [i32; 3] {
        [0, 1, 2].map(|a| self.cell[a] + self.normal[a])
    }
}

/// Casts from `origin` along `dir` (both in cell units, `dir` need not be
/// unit length) for at most `reach` cells of distance.
pub fn cast(grid: &Grid, origin: [f32; 3], dir: [f32; 3], reach: f32) -> Option<Hit> {
    cast_shifted([0; 3], grid, origin, dir, reach)
}
pub fn cast_shifted(
    shift: [i32; 3],
    grid: &Grid,
    origin: [f32; 3],
    dir: [f32; 3],
    reach: f32,
) -> Option<Hit> {
    let (lo, hi) = grid.play_bounds();
    walk(
        origin,
        dir,
        reach,
        [0, 1, 2].map(|a| lo[a] - shift[a]),
        [0, 1, 2].map(|a| hi[a] - shift[a]),
        |cell, t, _, normal, dir| {
            let cell = [0, 1, 2].map(|a| cell[a] + shift[a]);
            if !grid.stops(cell) {
                return None;
            }
            let Some(contents) = grid.contents(cell) else {
                return Some(Hit {
                    cell,
                    normal,
                    distance: t,
                    sub: None,
                });
            };
            let local = [0, 1, 2].map(|a| origin[a] - (cell[a] - shift[a]) as f32);
            cast_carved(contents, cell, local, dir, reach, normal)
        },
    )
}

fn cast_carved(
    contents: &crate::grid::Contents,
    cell: [i32; 3],
    local: [f32; 3],
    dir: [f32; 3],
    reach: f32,
    normal: [i32; 3],
) -> Option<Hit> {
    // A carved cell stops the ray only where something fills it:
    // walk its subcells the same way, eight to the cell.
    let filled = contents.filled();
    let n = N as f32;
    let local = local.map(|v| v * n);
    walk(
        local,
        dir,
        reach * n,
        [0; 3],
        [N as i32; 3],
        |s, ts, _, inner, _| {
            filled
                .get(s[0] as usize, s[1] as usize, s[2] as usize)
                .then(|| Hit {
                    cell,
                    normal: if inner == [0; 3] { normal } else { inner },
                    distance: ts / n,
                    sub: Some(s.map(|c| c as u8)),
                })
        },
    )
}

/// A cubic grid hit. Revisions describe cell data independently of
/// which mesh or collider the host has installed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceHit {
    pub cell: [i32; 3],
    pub shape: crate::grid::Shape,
    pub material: crate::grid::Block,
    pub grid_revision: u64,
    pub contents_revision: Option<u64>,
    pub part: Option<crate::grid::PartId>,
    pub sub: Option<[u8; 3]>,
    pub distance: f32,
    /// Outward geometric normal, zero for a start inside the solid.
    pub normal: [f32; 3],
    /// Offset across a cell boundary. Slopes and inset faces have no hint.
    pub placement_face: Option<[i32; 3]>,
    pub fluid: Option<FluidHit>,
}

/// Cast against occupied portions of static cubic cells, in cell units.
/// Legacy actions still stop at a named shape's cell boundary.
pub fn cast_surface(
    grid: &Grid,
    origin: [f32; 3],
    dir: [f32; 3],
    reach: f32,
) -> Option<SurfaceHit> {
    SurfaceRay {
        shift: [0; 3],
        origin,
        dir,
        reach,
    }
    .trace(grid, None, |_, _| true)
    .ok()
    .flatten()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidHit {
    pub family: crate::grid::Block,
    /// A held pocket has no flow level and is never a source block.
    pub level: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Unloaded {
    pub cell: [i32; 3],
    pub distance: f32,
}

/// The origin stays close to zero even when the signed address is large.
#[derive(Debug, Clone, Copy)]
pub struct SurfaceRay {
    pub shift: [i32; 3],
    pub origin: [f32; 3],
    pub dir: [f32; 3],
    pub reach: f32,
}

impl SurfaceRay {
    pub(super) fn entry(&self, size: [i32; 3]) -> Option<f32> {
        clip(self.origin, self.dir, self.reach, [0; 3], size).map(|span| span.near)
    }

    pub fn resident(
        &self,
        grid: &Grid,
        fluids: Option<&crate::water::Levels>,
    ) -> Result<Option<SurfaceHit>, Unloaded> {
        self.trace(grid, fluids, |at, _| grid.resident_at(at))
    }

    pub(super) fn trace(
        &self,
        grid: &Grid,
        fluids: Option<&crate::water::Levels>,
        mut ready: impl FnMut([i32; 3], f32) -> bool,
    ) -> Result<Option<SurfaceHit>, Unloaded> {
        use crate::grid::Shape;
        let Self {
            shift,
            origin,
            dir,
            reach,
        } = *self;
        let (lo, hi) = grid.play_bounds();
        let relative = |xyz: [i32; 3]| [0, 1, 2].map(|a| xyz[a].saturating_sub(shift[a]));
        let (lo, hi) = (relative(lo), relative(hi));
        if (0..3).any(|i| lo[i] >= hi[i]) {
            return Ok(None);
        }
        walk(origin, dir, reach, lo, hi, |at, start, end, entry, dir| {
            if end <= start && start < reach {
                return None;
            }
            let cell = [
                at[0].checked_add(shift[0])?,
                at[1].checked_add(shift[1])?,
                at[2].checked_add(shift[2])?,
            ];
            if !ready(cell, start) {
                return Some(Err(Unloaded {
                    cell,
                    distance: start,
                }));
            }
            let material = grid.get(cell);
            if material == 0 {
                return None;
            }
            let shape = grid.shape_at(cell);
            let local = [0, 1, 2].map(|a| origin[a] - at[a] as f32);
            let mut hit = SurfaceHit {
                cell,
                shape,
                material,
                grid_revision: grid.revision(),
                contents_revision: None,
                part: None,
                sub: None,
                distance: start,
                normal: entry.map(|v| v as f32),
                placement_face: (entry != [0; 3]).then_some(entry),
                fluid: None,
            };
            if let Some(levels) = fluids.filter(|l| l.is_fluid(material)) {
                let above = [cell[0], cell[1] + 1, cell[2]];
                if grid.contains(above) && !ready(above, start) {
                    return Some(Err(Unloaded {
                        cell: above,
                        distance: start,
                    }));
                }
                let water = levels.at(grid, cell)?;
                hit.fluid = Some(FluidHit {
                    family: water.family,
                    level: Some(water.level),
                });
                if local[1] + dir[1] * start > water.height + 1e-5 {
                    if dir[1] >= 0.0 {
                        return None;
                    }
                    let t = (water.height - local[1]) / dir[1];
                    if t > end + 1e-5 || t > reach {
                        return None;
                    }
                    hit.distance = t.max(start);
                    hit.normal = [0., 1., 0.];
                    hit.placement_face = None;
                }
                return Some(Ok(hit));
            }
            if shape != Shape::Carved && !grid.stops(cell) {
                return None;
            }
            match shape {
                Shape::Cube => {}
                Shape::Carved => {
                    let contents = grid.contents(cell)?;
                    let wet = fluids.and(contents.water);
                    let occupied = contents.blocking(grid, material);
                    let n = N as f32;
                    let (sub, dist, inner, water) = walk(
                        local.map(|v| v * n),
                        dir,
                        reach * n,
                        [0; 3],
                        [N as i32; 3],
                        |s, t, finish, inner, _| {
                            if finish <= t && t < reach * n {
                                return None;
                            }
                            let [x, y, z] = s.map(|v| v as usize);
                            let water = wet.filter(|pool| pool.wet.get(x, y, z));
                            (water.is_some() || occupied.get(x, y, z)).then_some((
                                s.map(|v| v as u8),
                                t / n,
                                inner,
                                water,
                            ))
                        },
                    )?;
                    if let Some(water) = water {
                        hit.fluid = Some(FluidHit {
                            family: water.family,
                            level: None,
                        });
                        hit.material = water.family;
                    } else {
                        hit.part = contents.at(sub)?;
                        if let Some(id) = hit.part {
                            hit.material = contents.part(id)?.block;
                        }
                    }
                    hit.contents_revision = Some(contents.revision);
                    hit.sub = Some(sub);
                    hit.distance = dist;
                    let face = if inner == [0; 3] { entry } else { inner };
                    hit.normal = face.map(|v| v as f32);
                    hit.placement_face = (0..3).find_map(|a| match face[a] {
                        -1 if sub[a] == 0 => Some(face),
                        1 if usize::from(sub[a]) == N - 1 => Some(face),
                        _ => None,
                    });
                }
                _ => {
                    let (distance, face) = grid
                        .geometry(hit.material, shape)?
                        .cast(local, dir, start, end, reach)?;
                    hit.distance = distance;
                    hit.normal = face.map_or([0.; 3], |f| f.normal);
                    hit.placement_face = face.and_then(|f| f.edge);
                }
            }
            Some(Ok(hit))
        })
        .transpose()
    }
}

/// Which subcell of a carved cell a surface hit landed in: just behind the
/// surface, against its normal.
fn locate(grid: &Grid, mut hit: Hit, origin: [f32; 3], dir: [f32; 3]) -> Hit {
    if grid.contents(hit.cell).is_none() {
        return hit;
    }
    let len = dir.iter().map(|d| d * d).sum::<f32>().sqrt();
    let n = N as f32;
    let point =
        [0, 1, 2].map(|a| origin[a] + dir[a] / len * hit.distance - hit.normal[a] as f32 * 0.5 / n);
    hit.sub = Some([0, 1, 2].map(|a| {
        ((point[a] - hit.cell[a] as f32) * n)
            .floor()
            .clamp(0.0, n - 1.0) as u8
    }));
    hit
}

/// The first water surface along a ray, before any solid cell: the cell,
/// the face entered (up when through the surface, zero when the ray starts
/// in water) and the distance, in cell units. Solid picking is unchanged;
/// this only answers where the ray meets water.
pub fn water(
    grid: &Grid,
    levels: &crate::water::Levels,
    origin: [f32; 3],
    dir: [f32; 3],
    reach: f32,
) -> Option<Hit> {
    water_shifted([0; 3], grid, levels, origin, dir, reach)
}
pub fn water_shifted(
    shift: [i32; 3],
    grid: &Grid,
    levels: &crate::water::Levels,
    origin: [f32; 3],
    dir: [f32; 3],
    reach: f32,
) -> Option<Hit> {
    let (lo, hi) = grid.play_bounds();
    if levels.is_empty() {
        return None;
    }
    walk(
        origin,
        dir,
        reach,
        [0, 1, 2].map(|a| lo[a] - shift[a]),
        [0, 1, 2].map(|a| hi[a] - shift[a]),
        |cell, t, end, normal, dir| {
            let cell = [0, 1, 2].map(|a| cell[a] + shift[a]);
            // A carved cell: its water, or a miss at its first solid
            // subcell, or on through its open room.
            if let Some(contents) = grid.contents(cell) {
                let filled = contents.filled();
                let wet = contents.water.map(|pool| pool.wet);
                let n = N as f32;
                let local = [0, 1, 2].map(|a| (origin[a] - (cell[a] - shift[a]) as f32) * n);
                return walk(
                    local,
                    dir,
                    reach * n,
                    [0; 3],
                    [N as i32; 3],
                    |s, ts, _, inner, _| {
                        let [x, y, z] = s.map(|c| c as usize);
                        let hit = |distance| Hit {
                            cell,
                            normal: if inner == [0; 3] { normal } else { inner },
                            distance,
                            sub: Some(s.map(|c| c as u8)),
                        };
                        if wet.is_some_and(|w| w.get(x, y, z)) {
                            Some(hit(ts / n))
                        } else {
                            filled.get(x, y, z).then(|| hit(f32::NAN))
                        }
                    },
                );
            }
            if grid.stops(cell) {
                // A miss: report nothing past the first solid.
                return Some(Hit {
                    cell,
                    normal: [0; 3],
                    distance: f32::NAN,
                    sub: None,
                });
            }
            let water = levels.at(grid, cell)?;
            let top = cell[1] as f32 + water.height;
            let y = |t: f32| origin[1] + dir[1] * t;
            if y(t) <= top + 1e-5 {
                return Some(Hit {
                    cell,
                    normal,
                    distance: t,
                    sub: None,
                });
            }
            // Above the surface on entry: down through it within the cell.
            if dir[1] < 0.0 {
                let through = (top - origin[1]) / dir[1];
                if through <= end + 1e-5 {
                    return Some(Hit {
                        cell,
                        normal: [0, 1, 0],
                        distance: through.max(t),
                        sub: None,
                    });
                }
            }
            None
        },
    )
    .filter(|hit| hit.distance.is_finite())
}

struct Span {
    dir: [f32; 3],
    near: f32,
    far: f32,
    normal: [i32; 3],
}

fn clip(origin: [f32; 3], dir: [f32; 3], reach: f32, lo: [i32; 3], hi: [i32; 3]) -> Option<Span> {
    let len = dir.iter().map(|d| d * d).sum::<f32>().sqrt();
    if origin.iter().any(|v| !v.is_finite())
        || !len.is_finite()
        || len <= 0.0
        || !reach.is_finite()
        || reach <= 0.0
    {
        return None;
    }
    let dir = dir.map(|d| d / len);
    let size = hi.map(|s| s as f32);
    // Clip to the world's box, so a ray from outside still finds it.
    let (mut near, mut far) = (0.0f32, reach);
    let mut normal = [0; 3];
    for a in 0..3 {
        if dir[a].abs() < 1e-9 {
            if origin[a] < lo[a] as f32 || origin[a] >= size[a] {
                return None;
            }
            continue;
        }
        let (t0, t1) = (
            (lo[a] as f32 - origin[a]) / dir[a],
            (size[a] - origin[a]) / dir[a],
        );
        // A ray entering the grid can hit an outer face on its first cell.
        if t0.min(t1) > near {
            near = t0.min(t1);
            normal = [0; 3];
            normal[a] = if dir[a] > 0. { -1 } else { 1 };
        }
        far = far.min(t0.max(t1));
    }
    (near <= far).then_some(Span {
        dir,
        near,
        far,
        normal,
    })
}

fn walk<T>(
    origin: [f32; 3],
    dir: [f32; 3],
    reach: f32,
    lo: [i32; 3],
    hi: [i32; 3],
    mut visit: impl FnMut([i32; 3], f32, f32, [i32; 3], [f32; 3]) -> Option<T>,
) -> Option<T> {
    let Span {
        dir,
        near,
        far,
        mut normal,
    } = clip(origin, dir, reach, lo, hi)?;
    // Start a hair inside so the first cell is the one the ray enters.
    let start = [0, 1, 2].map(|a| origin[a] + dir[a] * (near + 1e-4));
    let max = hi.map(|s| s - 1);
    let mut cell = [0, 1, 2].map(|a| (start[a].floor() as i32).clamp(lo[a], max[a]));
    let step = dir.map(|d| if d > 0.0 { 1 } else { -1 });
    let mut next = [0.0f32; 3];
    let mut delta = [f32::INFINITY; 3];
    for a in 0..3 {
        if dir[a].abs() >= 1e-9 {
            let edge = if step[a] > 0 { cell[a] + 1 } else { cell[a] } as f32;
            next[a] = (edge - origin[a]) / dir[a];
            delta[a] = 1.0 / dir[a].abs();
        } else {
            next[a] = f32::INFINITY;
        }
    }
    let mut t = near;
    loop {
        let end = next.into_iter().fold(far, f32::min);
        if let Some(hit) = visit(cell, t, end, normal, dir) {
            return Some(hit);
        }
        let axis = (0..3)
            .min_by(|&a, &b| next[a].total_cmp(&next[b]))
            .expect("three axes");
        t = next[axis];
        if t > far {
            return None;
        }
        cell[axis] += step[axis];
        if !(0..3).all(|a| (lo[a]..hi[a]).contains(&cell[a])) {
            return None;
        }
        next[axis] += delta[axis];
        normal = [0; 3];
        normal[axis] = -step[axis];
    }
}

/// Smooth queries intersect the canonical surface and shaped-cell faces.
/// The grid walk bounds work to the lattice cubes the ray actually crosses.
pub fn cast_smooth(grid: &Grid, origin: [f32; 3], dir: [f32; 3], reach: f32) -> Option<Hit> {
    let hit = walk(
        origin.map(|v| v - 0.5),
        dir,
        reach,
        grid.min().map(|m| m - 1),
        grid.max(),
        |cell, start, end, _, dir| {
            let mut hit: Option<Hit> = None;
            let mut test = |points, normal: [f32; 3], solid| {
                let Some(distance) = crate::smooth::intersect(points, origin, dir) else {
                    return;
                };
                if distance < start - 1e-4 || distance > end + 1e-4 || distance > reach {
                    return;
                }
                if hit.is_some_and(|h| h.distance <= distance) {
                    return;
                }
                let axis = (0..3)
                    .max_by(|&a, &b| normal[a].abs().total_cmp(&normal[b].abs()))
                    .unwrap();
                let mut face = [0; 3];
                face[axis] = if normal[axis] > 0.0 { 1 } else { -1 };
                hit = Some(Hit {
                    cell: solid,
                    normal: face,
                    distance,
                    sub: None,
                });
            };
            crate::smooth::triangles(grid, cell, |t| test(t.points, t.normal, t.cell));
            // A shaped cell can overlap eight cell-centre lattice cubes.
            for z in 0..=1 {
                for y in 0..=1 {
                    for x in 0..=1 {
                        let c = [cell[0] + x, cell[1] + y, cell[2] + z];
                        let shape = grid.shape_at(c);
                        if shape == crate::grid::Shape::Cube {
                            continue;
                        }
                        let faces = match grid.contents(c) {
                            Some(contents) => crate::subcell::faces(
                                &contents.filled(),
                                &crate::subcell::Mask::EMPTY,
                            ),
                            None => grid.geometry(grid.get(c), shape)?.faces.clone(),
                        };
                        for face in faces {
                            let p: Vec<_> = face
                                .points
                                .iter()
                                .map(|p| [0, 1, 2].map(|a| c[a] as f32 + p[a]))
                                .collect();
                            for i in 1..p.len() - 1 {
                                test([p[0], p[i], p[i + 1]], face.normal, c);
                            }
                        }
                    }
                }
            }
            hit
        },
    );
    hit.map(|hit| locate(grid, hit, origin, dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::STONE;

    fn floor() -> Grid {
        let mut grid = Grid::new([32, 32, 32]);
        for x in 0..32 {
            for z in 0..32 {
                grid.set([x, 4, z], STONE);
            }
        }
        grid
    }

    #[test]
    fn surface_queries_stop_before_a_missing_page_or_fluid_neighbour() {
        use crate::water::{Levels, tests::registry};
        let levels = Levels::new(&registry());
        let mut grid = Grid::with_bounds([-32, 0, 0], [64, 64, 32]);
        grid.stream("empty", 99);
        let ray = SurfaceRay {
            shift: [-1, 31, 1],
            origin: [0.5, 0.5, 0.5],
            dir: [1., 0., 0.],
            reach: 3.,
        };
        assert_eq!(ray.resident(&grid, None).unwrap_err().cell, [-1, 31, 1]);
        grid.load_page([-1, 0, 0]);
        grid.set([0, 31, 1], 20);
        assert_eq!(
            ray.resident(&grid, Some(&levels)).unwrap_err().cell,
            [0, 31, 1]
        );
        grid.load_page([0, 0, 0]);
        assert_eq!(
            ray.resident(&grid, Some(&levels)).unwrap_err().cell,
            [0, 32, 1]
        );
        assert_eq!(grid.resident_pages(), 2);
        grid.load_page([0, 1, 0]);
        let source = ray.resident(&grid, Some(&levels)).unwrap().unwrap();
        assert_eq!(
            source.fluid,
            Some(FluidHit {
                family: 20,
                level: Some(0)
            })
        );
        assert_eq!(source.placement_face, Some([-1, 0, 0]));
        grid.set([0, 31, 1], 23);
        let down = SurfaceRay {
            shift: [0, 32, 1],
            dir: [0., -1., 0.],
            ..ray
        };
        let flow = down.resident(&grid, Some(&levels)).unwrap().unwrap();
        assert_eq!(
            flow.fluid,
            Some(FluidHit {
                family: 20,
                level: Some(3)
            })
        );
        assert_eq!(flow.normal, [0., 1., 0.]);
        assert_eq!(flow.placement_face, None);
        let height = levels.at(&grid, flow.cell).unwrap().height;
        assert!((1.5 - height - flow.distance).abs() < 1e-5);
    }

    #[test]
    fn pocket_fluid_and_embedded_material_have_different_owners() {
        use crate::grid::{Mask, Pool};
        let levels = crate::water::Levels::new(&crate::water::tests::registry());
        let cell = [1, 1, 1];
        let mut grid = Grid::new([8; 3]);
        grid.set(cell, STONE);
        grid.carve(cell, Mask::block([0, 3, 0], [8; 3]), None)
            .unwrap();
        let id = grid
            .place_part(cell, 7, Mask::block([0, 3, 0], [4, 6, 8]), None)
            .unwrap();
        grid.set_water(
            cell,
            Some(Pool {
                family: 20,
                wet: Mask::block([4, 3, 0], [8, 5, 8]),
            }),
        );
        let down = SurfaceRay {
            shift: cell,
            origin: [0.25, 2., 0.5],
            dir: [0., -1., 0.],
            reach: 4.,
        };
        let lamp = down.resident(&grid, Some(&levels)).unwrap().unwrap();
        assert_eq!(
            (lamp.material, lamp.part, lamp.sub, lamp.fluid),
            (7, Some(id), Some([2, 5, 4]), None)
        );
        let down = SurfaceRay {
            origin: [0.75, 2., 0.5],
            ..down
        };
        let held = down.resident(&grid, Some(&levels)).unwrap().unwrap();
        assert_eq!(
            (held.part, held.sub, held.placement_face),
            (None, Some([6, 4, 4]), None)
        );
        assert_eq!(
            held.fluid,
            Some(FluidHit {
                family: 20,
                level: None
            })
        );
        assert_eq!(held.contents_revision, lamp.contents_revision);
        let floor = down.resident(&grid, None).unwrap().unwrap();
        assert_eq!(
            (floor.material, floor.sub, floor.distance),
            (STONE, Some([6, 2, 4]), 1.625)
        );
    }

    #[test]
    fn a_shift_keeps_eighths_when_the_absolute_origin_rounds_to_a_whole_cell() {
        use crate::grid::{MAX_MIN, Shape};
        for x in [-MAX_MIN, MAX_MIN] {
            let mut grid = Grid::with_bounds([x, 0, 0], [32; 3]);
            grid.set_shaped([x + 1, 1, 1], STONE, Shape::Slab);
            grid.set([x + 2, 1, 1], STONE);
            for (height, step) in [(0.375, 1), (0.625, 2)] {
                let ray = SurfaceRay {
                    shift: [x, 1, 1],
                    origin: [0.125, height, 0.5],
                    dir: [3., 0., 0.],
                    reach: 3.,
                };
                let hit = ray.resident(&grid, None).unwrap().unwrap();
                assert_eq!(hit.cell, [x + step, 1, 1]);
                assert_eq!(hit.distance, step as f32 - 0.125);
            }
        }
    }

    #[test]
    fn a_ray_down_hits_the_floor_top() {
        let hit = cast(&floor(), [5.5, 20.0, 7.5], [0.0, -1.0, 0.0], 100.0).unwrap();
        assert_eq!(hit.cell, [5, 4, 7]);
        assert_eq!(hit.normal, [0, 1, 0]);
        assert_eq!(hit.before(), [5, 5, 7]);
        assert!((hit.distance - 15.0).abs() < 0.01, "{}", hit.distance);
    }

    #[test]
    fn reach_cuts_a_ray_short() {
        assert!(cast(&floor(), [5.5, 20.0, 7.5], [0.0, -1.0, 0.0], 10.0).is_none());
        assert!(cast(&floor(), [5.5, 20.0, 7.5], [0.0, -1.0, 0.0], 15.5).is_some());
    }

    #[test]
    fn a_ray_from_below_enters_through_the_underside() {
        let hit = cast(&floor(), [5.5, 0.5, 7.5], [0.0, 1.0, 0.0], 100.0).unwrap();
        assert_eq!(hit.cell, [5, 4, 7]);
        assert_eq!(hit.normal, [0, -1, 0]);
    }

    #[test]
    fn a_slanted_ray_and_a_ray_from_outside_the_world() {
        let hit = cast(&floor(), [-10.0, 20.0, 8.5], [1.0, -1.0, 0.0], 100.0).unwrap();
        // Down 16 from y 20 to the floor's top at y 5: x has moved to 6.
        assert_eq!(hit.cell[1], 4);
        assert_eq!(hit.cell[0], 5);
        assert_eq!(hit.cell[2], 8);
        // Pointing away from the world, nothing.
        assert!(cast(&floor(), [-10.0, 20.0, 8.5], [-1.0, 0.0, 0.0], 100.0).is_none());
    }

    #[test]
    fn a_wall_gives_a_sideways_normal() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([10, 3, 3], STONE);
        let hit = cast(&grid, [1.5, 3.5, 3.5], [1.0, 0.0, 0.0], 50.0).unwrap();
        assert_eq!(hit.cell, [10, 3, 3]);
        assert_eq!(hit.normal, [-1, 0, 0]);
        assert_eq!(hit.before(), [9, 3, 3]);
        let back = cast(&grid, [15.5, 3.5, 3.5], [-1.0, 0.0, 0.0], 50.0).unwrap();
        assert_eq!(back.normal, [1, 0, 0]);
    }

    #[test]
    fn starting_inside_a_cell_hits_it_at_once() {
        let hit = cast(&floor(), [5.5, 4.5, 7.5], [0.3, -0.2, 0.9], 10.0).unwrap();
        assert_eq!(hit.cell, [5, 4, 7]);
        assert_eq!(hit.normal, [0, 0, 0]);
        assert_eq!(hit.distance, 0.0);
    }

    #[test]
    fn rays_go_into_a_carved_hole_and_pick_the_part_set_in_it() {
        use crate::grid::Mask;
        use crate::palette::GLOW;
        let mut grid = Grid::new([16; 3]);
        grid.set([5, 4, 5], STONE);
        // A 2x2 hole a quarter deep in the middle of the top.
        let hole = Mask::block([3, 6, 3], [5, 8, 5]);
        grid.carve([5, 4, 5], hole, None).unwrap();
        for caster in [cast, cast_smooth] {
            // Straight down the hole: its floor, a quarter below the top.
            let hit = caster(&grid, [5.5, 10.0, 5.5], [0.0, -1.0, 0.0], 20.0).unwrap();
            assert_eq!(hit.cell, [5, 4, 5]);
            assert_eq!(hit.normal, [0, 1, 0]);
            assert!((hit.distance - 5.25).abs() < 1e-3, "{hit:?}");
            assert_eq!(hit.sub, Some([4, 5, 4]));
            // Beside the hole the top is where it always was.
            let hit = caster(&grid, [5.1, 10.0, 5.1], [0.0, -1.0, 0.0], 20.0).unwrap();
            assert!((hit.distance - 5.0).abs() < 1e-3, "{hit:?}");
            assert_eq!(hit.sub, Some([0, 7, 0]));
        }
        // Sideways just below the top, the ray meets the block's near side
        // in its top layer of subcells.
        let hit = cast(&grid, [5.5, 4.95, 0.0], [0.0, 0.0, 1.0], 20.0).unwrap();
        assert_eq!(hit.cell, [5, 4, 5]);
        assert_eq!(hit.sub, Some([4, 7, 0]));
        let lamp = grid.place_part([5, 4, 5], GLOW, hole, None).unwrap();
        for caster in [cast, cast_smooth] {
            let hit = caster(&grid, [5.5, 10.0, 5.5], [0.0, -1.0, 0.0], 20.0).unwrap();
            assert!((hit.distance - 5.0).abs() < 1e-3, "{hit:?}");
            let contents = grid.contents(hit.cell).unwrap();
            assert_eq!(contents.at(hit.sub.unwrap()), Some(Some(lamp)));
        }
        // Carving the whole top layer open lets a ray pass right over the
        // block it leaves.
        let mut grid = Grid::new([16; 3]);
        grid.set([5, 4, 5], STONE);
        grid.carve(
            [5, 4, 5],
            Mask::block([0, 4, 0], [8, 8, 8]).without(Mask::block([0, 4, 0], [1, 8, 1])),
            None,
        )
        .unwrap();
        let hit = cast(&grid, [0.0, 4.9, 5.5], [1.0, 0.0, 0.0], 20.0);
        assert!(hit.is_none(), "{hit:?}");
    }

    #[test]
    fn smooth_rays_follow_fractional_surfaces_and_real_shape_faces() {
        let mut grid = Grid::new([16; 3]);
        for z in 0..16 {
            for x in 0..16 {
                grid.set_density([x, 4, z], -64, STONE);
            }
        }
        let hit = cast_smooth(&grid, [5.5, 10.0, 5.5], [0.0, -2.0, 0.0], 10.0).unwrap();
        assert!((hit.distance - 5.3).abs() < 1e-4, "{hit:?}");
        assert!(cast_smooth(&grid, [5.5, 10.0, 5.5], [0.0, -1.0, 0.0], 5.2).is_none());
        grid.clear();
        grid.set_shaped([5, 4, 5], STONE, crate::grid::Shape::Slab);
        let hit = cast_smooth(&grid, [5.5, 10.0, 5.5], [0.0, -1.0, 0.0], 10.0).unwrap();
        assert_eq!(hit.cell, [5, 4, 5]);
        assert_eq!(hit.distance, 5.5);
        assert!(cast_smooth(&grid, [0.0, 4.75, 5.5], [1.0, 0.0, 0.0], 15.0).is_none());
    }

    #[test]
    fn empty_worlds_and_bad_directions_miss() {
        let grid = Grid::new([16, 16, 16]);
        assert!(cast(&grid, [1.0, 1.0, 1.0], [1.0, 0.2, 0.1], 100.0).is_none());
        assert!(cast(&floor(), [1.0, 9.0, 1.0], [0.0, 0.0, 0.0], 100.0).is_none());
        assert!(cast(&floor(), [1.0, 9.0, 1.0], [0.0, -1.0, 0.0], 0.0).is_none());
        // Parallel to the floor and above it, never meets it.
        assert!(cast(&floor(), [1.0, 9.0, 1.0], [1.0, 0.0, 0.0], 100.0).is_none());
    }

    #[test]
    fn surface_passes_empty_halves_at_signed_seams_and_keeps_legacy_casts() {
        use crate::grid::Shape;
        for x in [-1, 31] {
            let mut grid = Grid::with_bounds([-32, 0, 0], [96, 16, 16]);
            grid.set_block_shapes(std::sync::Arc::new([(STONE, Shape::Slab)].into()));
            grid.set([x, 1, 1], STONE);
            grid.set([x + 1, 1, 1], crate::palette::DIRT);
            let origin = [x as f32 - 0.5, 1.75, 1.5];
            let dir = [2.0, 0.0, 0.0];
            assert_eq!(cast(&grid, origin, dir, 3.0).unwrap().cell, [x, 1, 1]);
            assert!(cast_surface(&grid, origin, dir, 1.49).is_none());
            let hit = cast_surface(&grid, origin, dir, 1.5).unwrap();
            assert_eq!(hit.cell, [x + 1, 1, 1]);
            assert_eq!(hit.placement_face, Some([-1, 0, 0]));
            grid.reshape([x, 1, 1], Shape::TopSlab);
            let changed = cast_surface(&grid, origin, dir, 3.0).unwrap();
            assert_eq!(changed.distance, 0.5);
            assert_ne!(changed.grid_revision, hit.grid_revision);
            grid.reshape([x, 1, 1], Shape::Cube);
            assert_eq!(
                cast_surface(&grid, origin, dir, 3.0).unwrap().cell,
                hit.cell
            );
            grid.set_passable(std::sync::Arc::new([crate::palette::DIRT].into()));
            assert!(cast_surface(&grid, origin, dir, 3.0).is_none());
        }
    }

    #[test]
    fn surface_keeps_slopes_insets_and_inside_starts_distinct() {
        use crate::grid::Shape;
        let mut grid = Grid::new([16; 3]);
        let at = [1; 3];
        grid.set_shaped(at, STONE, Shape::from_name("ramp").unwrap());
        let down = [0.0, -1.0, 0.0];
        let origin = [1.5, 1.75, 1.25];
        assert!(cast_surface(&grid, origin, down, 0.49).is_none());
        let hit = cast_surface(&grid, origin, down, 1.0).unwrap();
        assert!((hit.distance - 0.5).abs() < 1e-6);
        let s = std::f32::consts::FRAC_1_SQRT_2;
        assert_eq!(hit.normal, [0.0, s, -s]);
        assert_eq!(hit.placement_face, None);
        let inside = cast_surface(&grid, [1.5, 1.1, 1.25], down, 0.01).unwrap();
        assert_eq!(
            (inside.distance, inside.normal, inside.placement_face),
            (0.0, [0.0; 3], None)
        );
        grid.reshape(at, Shape::Slab);
        let hit = cast_surface(&grid, origin, down, 1.0).unwrap();
        assert_eq!(hit.normal, [0.0, 1.0, 0.0]);
        assert_eq!(hit.placement_face, None);
        grid.reshape(at, Shape::Cube);
        let hole = crate::grid::Mask::block([3, 6, 3], [5, 8, 5]);
        grid.carve(at, hole, None).unwrap();
        let pick = |grid: &Grid| cast_surface(grid, [1.5, 3.0, 1.5], down, 2.0).unwrap();
        let floor = pick(&grid);
        assert_eq!((floor.distance, floor.placement_face), (1.25, None));
        let id = grid
            .place_part(at, crate::palette::GLOW, hole, None)
            .unwrap();
        let hit = pick(&grid);
        assert_eq!((hit.part, hit.material), (Some(id), crate::palette::GLOW));
        assert_eq!(hit.placement_face, Some([0, 1, 0]));
        assert_ne!(hit.contents_revision, floor.contents_revision);
        let restored = Grid::restore(grid.snapshot(), 32).unwrap();
        assert_eq!(pick(&restored).part, Some(id));
    }

    #[test]
    fn stock_surface_matches_terrain_trimesh_after_checkpoint() {
        use crate::grid::Shape;
        let palette = crate::palette::Palette::new(&[], &[]).unwrap();
        for name in [
            "full",
            "slab",
            "Top-Slab",
            "post",
            "stairs",
            "stair west",
            "stairs_north",
            "stair east",
            "ramp",
            "ramp west",
            "ramp north",
            "ramp east",
        ] {
            let shape = Shape::from_name(name).unwrap();
            let mut grid = Grid::new([16; 3]);
            grid.set_shaped([2; 3], STONE, shape);
            let grid = Grid::restore(grid.snapshot(), palette.len()).unwrap();
            assert_eq!(grid.shape_at([2; 3]), shape);
            compare_mesh(name, &grid, &palette);
        }
    }

    #[test]
    fn data_defined_solids_match_terrain_trimesh_after_checkpoint() {
        let settings = crate::Settings {
            blocks: vec![
                include_str!("../samples/signed-dock/assets/blocks/corner.blockdef").into(),
                include_str!("../samples/signed-dock/assets/blocks/wedge.blockdef").into(),
            ],
            preset: "empty".into(),
            size: [16.0; 3],
            ..Default::default()
        };
        let mut world = crate::World::new(&settings).unwrap();
        for block in 40..48 {
            world.grid.set([2; 3], block);
            let snapshot = world.checkpoint();
            let (grid, ..) = crate::decode_checkpoint(&world, snapshot).unwrap();
            assert_eq!(grid.shape_at([2; 3]), world.grid.shape_at([2; 3]));
            let name = grid.shape_name([2; 3]);
            assert!(name.starts_with("dock:"), "{name}");
            compare_mesh(&name, &grid, &world.palette);
        }
    }

    fn compare_mesh(name: &str, grid: &Grid, palette: &crate::palette::Palette) {
        use rapier3d::parry::{
            query::{Ray, RayCast},
            shape::{TriMesh, TriMeshFlags},
        };
        let groups = crate::mesher::mesh_chunk(grid, palette, [0; 3], 1.0);
        let group = &groups[&None];
        let terrain = TriMesh::with_flags(
            group
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .copied()
                .map(Into::into)
                .collect(),
            group.indices.as_chunks::<3>().0.to_vec(),
            TriMeshFlags::FIX_INTERNAL_EDGES | TriMeshFlags::MERGE_DUPLICATE_VERTICES,
        )
        .unwrap();
        for axis in 0..3 {
            for sign in [-1.0, 1.0] {
                for u in 0..8 {
                    for v in 0..8 {
                        let mut origin = [0.0; 3];
                        origin[axis] = 2.5 - sign * 1.5;
                        origin[(axis + 1) % 3] = 2.0 + (u as f32 + 0.5) / 8.0;
                        origin[(axis + 2) % 3] = 2.0 + (v as f32 + 0.25) / 8.0;
                        let mut dir = [0.0; 3];
                        dir[axis] = sign;
                        let pick = cast_surface(grid, origin, dir, 3.0);
                        let ray = Ray::new(origin.into(), dir.into());
                        let toi = terrain.cast_local_ray(&ray, 3.0, false);
                        match (pick, toi) {
                            (Some(hit), Some(t)) if (hit.distance - t).abs() < 1e-5 => {}
                            (None, None) => {}
                            _ => panic!("{name} {origin:?} {dir:?}: {pick:?} vs {toi:?}"),
                        }
                    }
                }
            }
        }
    }
}
