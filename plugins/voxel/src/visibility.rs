//! Which faces of a 16-cell tile air joins, so the host can skip tiles no
//! line of sight reaches (Checchi's cave culling).
//!
//! Only full, uncarved, opaque cubes are walls; anything else counts as open,
//! so a mask may join more faces than light really could, never fewer.

use blockloom_plugin_api::cull::{OPEN, pair};

/// Cells across one culling tile.
pub const TILE: i32 = crate::grid::TILE;

/// The face pairs joined by open cells of the tile whose lowest cell is
/// `base`. `wall` says whether a cell blocks sight.
pub fn face_pairs(base: [i32; 3], wall: impl Fn([i32; 3]) -> bool) -> u16 {
    const N: usize = TILE as usize;
    let index = |x: usize, y: usize, z: usize| (z * N + y) * N + x;
    let mut open = vec![false; N * N * N];
    for z in 0..N {
        for y in 0..N {
            for x in 0..N {
                let cell = [x, y, z].map(|v| v as i32);
                open[index(x, y, z)] = !wall([0, 1, 2].map(|a| base[a] + cell[a]));
            }
        }
    }
    if open.iter().all(|&o| o) {
        return OPEN;
    }
    let mut mask = 0;
    let mut stack = Vec::new();
    for start in 0..open.len() {
        if !open[start] {
            continue;
        }
        open[start] = false;
        stack.push(start);
        let mut faces = 0u8;
        while let Some(i) = stack.pop() {
            let (x, y, z) = (i % N, i / N % N, i / (N * N));
            for (axis, v) in [x, y, z].into_iter().enumerate() {
                if v == 0 {
                    faces |= 1 << (axis * 2);
                }
                if v == N - 1 {
                    faces |= 1 << (axis * 2 + 1);
                }
            }
            let mut visit = |j: usize| {
                if open[j] {
                    open[j] = false;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x < N - 1 {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - N);
            }
            if y < N - 1 {
                visit(i + N);
            }
            if z > 0 {
                visit(i - N * N);
            }
            if z < N - 1 {
                visit(i + N * N);
            }
        }
        for a in 0..6 {
            for b in a + 1..6 {
                if faces & (1 << a) != 0 && faces & (1 << b) != 0 {
                    mask |= pair(a, b);
                }
            }
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(mask: u16) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for a in 0..6 {
            for b in a + 1..6 {
                if mask & pair(a, b) != 0 {
                    out.push((a, b));
                }
            }
        }
        out
    }

    #[test]
    fn edits_patch_only_the_needed_sight_masks_across_a_signed_seam() {
        use crate::{Settings, World};
        use blockloom_plugin_api::cull::CullCells;
        use std::collections::BTreeMap;

        let mut world = World::new(&Settings {
            preset: "empty".into(),
            size: [64., 32., 32.],
            min_cell: [-32., 0., 0.],
            lighting: false,
            ..Default::default()
        })
        .unwrap();

        // Two solid partitions in adjacent tiles. Perforating one joins both x faces.
        for x in [-8, 8] {
            for y in 0..16 {
                for z in 0..16 {
                    world.grid.set([x, y, z], 1);
                }
            }
        }
        let masks = |world: &mut World| {
            let mut masks = BTreeMap::new();
            for effect in world.flush() {
                if effect["effect"] != "cull_cells" {
                    continue;
                }
                let batch: CullCells =
                    blockloom_plugin_sdk::serde_json::from_value(effect).unwrap();
                batch.check().unwrap();
                if batch.reset {
                    assert!(masks.is_empty());
                }
                for [x, y, z, bits] in batch.cells {
                    assert!(masks.insert([x, y, z], bits as u16).is_none());
                }
            }
            masks
        };
        world.grid.mark_all_dirty();
        let mut visible = masks(&mut world);
        assert_eq!(visible.len(), 16);
        let left = [-1, 0, 0];
        let right = [0; 3];
        let across = pair(0, 1);
        assert_eq!(visible[&left] & across, 0);
        assert_eq!(visible[&right] & across, 0);

        for (cell, block, expected) in [
            ([-8, 7, 6], 0, vec![left]),
            ([0, 7, 6], 1, vec![left, right]),
            ([8, 7, 6], 0, vec![right]),
            ([-8, 7, 6], 1, vec![left]),
        ] {
            assert!(world.grid.set(cell, block));
            let patch = masks(&mut world);
            assert_eq!(patch.keys().copied().collect::<Vec<_>>(), expected);
            visible.extend(patch);
            world.grid.mark_all_dirty();
            assert_eq!(masks(&mut world), visible);
            for (tile, x) in [(left, -8), (right, 8)] {
                assert_eq!(visible[&tile] & across != 0, world.grid.get([x, 7, 6]) == 0);
            }
        }
    }

    #[test]
    fn masks_join_only_the_faces_air_reaches() {
        assert_eq!(face_pairs([0; 3], |_| false), OPEN);
        assert_eq!(face_pairs([0; 3], |_| true), 0);
        // A sealed room in the middle touches no face.
        let room = |c: [i32; 3]| !c.iter().all(|v| (5..10).contains(v));
        assert_eq!(face_pairs([0; 3], room), 0);
        // A straight tunnel along x joins -x and +x only.
        let tunnel = |c: [i32; 3]| !(c[1] == 8 && c[2] == 8);
        assert_eq!(joined(face_pairs([0; 3], tunnel)), vec![(0, 1)]);
        // An L from -x round to +z, offset to show `base` is honoured.
        let base = [32, -16, 48];
        let l = |c: [i32; 3]| {
            let [x, y, z] = [c[0] - base[0], c[1] - base[1], c[2] - base[2]];
            !(y == 3 && ((z == 3 && x <= 3) || (x == 3 && z >= 3)))
        };
        assert_eq!(joined(face_pairs(base, l)), vec![(0, 5)]);
        // Two tunnels that never meet join nothing across each other.
        let two = |c: [i32; 3]| !((c[1] == 2 && c[2] == 2) || (c[0] == 9 && c[2] == 12));
        assert_eq!(joined(face_pairs([0; 3], two)), vec![(0, 1), (2, 3)]);
    }

    /// Every tile a straight line through air reaches from the eye, and the
    /// tile of the wall it stops at, is one the search keeps.
    #[test]
    fn the_search_keeps_every_tile_a_ray_through_caves_reaches() {
        use crate::grid::Grid;
        use blockloom_plugin_api::cull::{CaveMap, CullCells};
        let size = [96, 48, 96];
        let mut grid = Grid::new(size);
        for x in 0..size[0] {
            for y in 0..size[1] {
                for z in 0..size[2] {
                    grid.set([x, y, z], 1);
                }
            }
        }
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rand = move |n: i32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as i32
        };
        // Worm tunnels two cells wide, and one open room.
        for _ in 0..8 {
            let mut at = [rand(92) + 2, rand(44) + 2, rand(92) + 2];
            for _ in 0..90 {
                for d in 0..8 {
                    let c = [at[0] + (d & 1), at[1] + (d >> 1 & 1), at[2] + (d >> 2 & 1)];
                    grid.set(c, 0);
                }
                let axis = rand(3) as usize;
                at[axis] = (at[axis] + if rand(2) == 0 { -1 } else { 1 }).clamp(1, size[axis] - 3);
            }
        }
        for x in 20..30 {
            for y in 20..28 {
                for z in 20..30 {
                    grid.set([x, y, z], 0);
                }
            }
        }
        let wall = |c: [i32; 3]| grid.get(c) != 0;
        let mut cells = Vec::new();
        for x in 0..size[0] / TILE {
            for y in 0..size[1] / TILE {
                for z in 0..size[2] / TILE {
                    let mask = face_pairs([x, y, z].map(|v| v * TILE), wall);
                    cells.push([x, y, z, i32::from(mask)]);
                }
            }
        }
        let mut map = CaveMap::default();
        map.apply(&CullCells {
            origin: [0.0; 3],
            tile: TILE as f32,
            reset: true,
            cells,
            forget: vec![],
        });
        let inside = |c: [i32; 3]| (0..3).all(|a| c[a] >= 0 && c[a] < size[a]);
        let (mut eyes, mut kept, mut all) = (0, 0, 0);
        while eyes < 60 {
            let eye = [rand(size[0]), rand(size[1]), rand(size[2])];
            if wall(eye) {
                continue;
            }
            eyes += 1;
            let start = [0, 1, 2].map(|a| eye[a] as f64 + 0.5);
            let seen = map.reach(eye.map(|v| v.div_euclid(TILE))).unwrap();
            kept += seen.len();
            all += 108;
            for _ in 0..400 {
                let d = [0, 1, 2].map(|_| f64::from(rand(2001) - 1000));
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                if len < 1.0 {
                    continue;
                }
                let d = d.map(|v| v / len);
                // Cell by cell along the ray (Amanatides and Woo).
                let mut c = eye;
                let step = d.map(|v| if v > 0.0 { 1 } else { -1 });
                let mut t_max = [0, 1, 2].map(|a| {
                    let edge = c[a] as f64 + if d[a] > 0.0 { 1.0 } else { 0.0 };
                    if d[a] == 0.0 {
                        f64::INFINITY
                    } else {
                        (edge - start[a]) / d[a]
                    }
                });
                let t_delta = d.map(|v| {
                    if v == 0.0 {
                        f64::INFINITY
                    } else {
                        1.0 / v.abs()
                    }
                });
                loop {
                    let tile = c.map(|v| v.div_euclid(TILE));
                    assert!(
                        seen.contains(&tile),
                        "eye {eye:?} sees {c:?} in culled {tile:?}"
                    );
                    if wall(c) {
                        break;
                    }
                    let a = (0..3)
                        .min_by(|&i, &j| t_max[i].total_cmp(&t_max[j]))
                        .unwrap();
                    c[a] += step[a];
                    t_max[a] += t_delta[a];
                    if !inside(c) {
                        break;
                    }
                }
            }
        }
        // Underground, most tiles are behind rock.
        assert!(kept * 2 < all, "kept {kept} of {all}");
    }
}
