//! Collision pieces and material moments in a moving grid's local frame.

mod surface;
pub(crate) use surface::{effect, surface};

use crate::{
    Grid, Shape, World,
    grid::{Block, Mask},
    subcell::N,
};
use blockloom_plugin_api::mesh::{ColliderBox, MAX_COLLIDER_HULLS};
use blockloom_plugin_sdk::Error;
use std::collections::BTreeSet;

const MAX_PIECES: usize = 8192;
type Cell = [i32; 3];
type Point = [f32; 3];

#[derive(Default)]
pub struct Compound {
    pub boxes: Vec<ColliderBox>,
    pub hulls: Vec<Vec<Point>>,
}

/// Custom triangles, fluid and passable materials draw outside the blocking volume.
pub(crate) fn separate_collider(world: &World, grid: &Grid) -> bool {
    grid.solid_cells().into_iter().any(|(cell, id)| {
        !grid.block_stops(id)
            || world
                .registry
                .get(id)
                .is_some_and(|d| matches!(d.model, crate::registry::BlockModel::Mesh { .. }))
            || grid.contents(cell).is_some_and(|c| {
                c.water.is_some() || c.parts.iter().any(|p| !grid.block_stops(p.block))
            })
    })
}

/// Extend over whole runs, then rows, then planes. The upper corner is exclusive.
fn end(lo: Cell, has: impl Fn(Cell) -> bool) -> Cell {
    let [x, y, z] = lo;
    let mut r = lo.map(|v| v + 1);
    while has([r[0], y, z]) {
        r[0] += 1;
    }
    while (x..r[0]).all(|i| has([i, r[1], z])) {
        r[1] += 1;
    }
    while (y..r[1]).all(|j| (x..r[0]).all(|i| has([i, j, r[2]]))) {
        r[2] += 1;
    }
    r
}

fn cuboids(mask: Mask, mut emit: impl FnMut(Point, Point)) {
    let mut left = mask;
    for lo in mask.cells() {
        if !left.get(lo[0], lo[1], lo[2]) {
            continue;
        }
        let hi = end(lo.map(|v| v as i32), |c| {
            let [x, y, z] = c.map(|v| v as usize);
            x < N && y < N && z < N && left.get(x, y, z)
        })
        .map(|v| v as usize);
        left = left.without(Mask::block(lo, hi));
        emit(
            lo.map(|v| v as f32 / N as f32),
            hi.map(|v| v as f32 / N as f32),
        );
        if left.is_empty() {
            break;
        }
    }
}

fn box_at(lo: Point, hi: Point) -> ColliderBox {
    ColliderBox {
        center: [0, 1, 2].map(|a| (lo[a] + hi[a]) * 0.5),
        half_extents: [0, 1, 2].map(|a| (hi[a] - lo[a]) * 0.5),
    }
}

/// Exact blocking pieces in local metres, bounded by the host collider budget.
pub fn compound(grid: &Grid, voxel: f32, pivot: Point) -> Result<Compound, Error> {
    let mut out = Compound::default();
    let mut whole = BTreeSet::new();
    let pos =
        |cell: Cell, off: Point| [0, 1, 2].map(|a| (cell[a] as f32 + off[a]) * voxel - pivot[a]);
    let check = |c: &Compound| {
        if c.boxes.len() + c.hulls.len() > MAX_PIECES || c.hulls.len() > MAX_COLLIDER_HULLS {
            Err(Error::new(
                "Compound collider is too complex: use fewer cutouts or split the structure",
            ))
        } else {
            Ok(())
        }
    };
    for (cell, id) in grid.solid_cells() {
        let shape = grid.shape_of(cell, id);
        let mut add_box = |lo, hi| out.boxes.push(box_at(pos(cell, lo), pos(cell, hi)));
        if let Some(contents) = grid.contents(cell) {
            let filled = contents.blocking(grid, id);
            if filled.is_full() {
                whole.insert(cell);
            } else {
                cuboids(filled, add_box);
            }
        } else if !grid.block_stops(id) {
            continue;
        } else if shape == Shape::Cube {
            whole.insert(cell);
        } else if let Some(model) = grid.geometry(id, shape) {
            if model.boxes.is_empty() {
                for faces in &model.parts {
                    let mut points = Vec::new();
                    for &p in faces.iter().flat_map(|f| &f.points) {
                        let at = pos(cell, p);
                        if !points.contains(&at) {
                            points.push(at);
                        }
                    }
                    out.hulls.push(points);
                }
            } else {
                for &(lo, hi) in &model.boxes {
                    add_box(lo, hi);
                }
            }
        } else {
            return Err(Error::new(
                "Missing collider model: repair the moving block",
            ));
        }
        check(&out)?;
    }
    while let Some(&lo) = whole.first() {
        let hi = end(lo, |c| whole.contains(&c));
        for z in lo[2]..hi[2] {
            for y in lo[1]..hi[1] {
                for x in lo[0]..hi[0] {
                    whole.remove(&[x, y, z]);
                }
            }
        }
        out.boxes.push(box_at(pos(lo, [0.; 3]), pos(hi, [0.; 3])));
        check(&out)?;
    }
    if out.boxes.is_empty() && out.hulls.is_empty() {
        return Err(Error::new(
            "No moving collider: include a solid block in the structure",
        ));
    }
    Ok(out)
}

pub(crate) fn density(world: &World, block: Block) -> f64 {
    if block == 0 {
        return 0.;
    }
    world
        .settings
        .palette_density
        .get(usize::from(block) - 1)
        .copied()
        .unwrap_or(1000.)
}

pub(crate) fn mass_and_center(world: &World, grid: &Grid, pivot: Point) -> (f32, Option<Point>) {
    let v = f64::from(world.voxel);
    let mut mass = 0.;
    let mut moment = [0.; 3];
    for (cell, block) in grid.solid_cells() {
        let mut add = |block: Block, volume: f32, center: Point| {
            let m = density(world, block) * f64::from(volume) * v.powi(3);
            if m.is_finite() && m > 0. {
                mass += m;
                for a in 0..3 {
                    moment[a] +=
                        m * ((f64::from(cell[a]) + f64::from(center[a])) * v - f64::from(pivot[a]));
                }
            }
        };
        if let Some(contents) = grid.contents(cell) {
            let mut mask_mass = |id, mask: Mask| {
                let mut sum = [0.; 3];
                let count = mask.count() as f32;
                if count == 0. {
                    return;
                }
                for p in mask.cells() {
                    for a in 0..3 {
                        sum[a] += p[a] as f32 + 0.5;
                    }
                }
                add(id, mask.fraction(), sum.map(|s| s / (N as f32 * count)));
            };
            mask_mass(block, contents.host);
            for p in &contents.parts {
                mask_mass(p.block, p.mask);
            }
            if let Some(pool) = contents.water {
                mask_mass(pool.family, pool.wet);
            }
        } else if let Some(g) = grid.geometry(block, grid.shape_of(cell, block)) {
            add(block, g.volume, g.center);
        }
    }
    if mass > 0. && (mass as f32).is_finite() {
        (mass as f32, Some(moment.map(|m| (m / mass) as f32)))
    } else {
        (0.001, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Settings, assembly};
    use blockloom_plugin_api::mesh::MeshSubmission;
    use blockloom_plugin_sdk::{Value, json};

    #[test]
    fn cuboids_reproduce_every_bit_exactly_once() {
        let mut seed = 314159265u32;
        for i in 0..258 {
            let mut mask = Mask::EMPTY;
            for z in 0..8 {
                for y in 0..8 {
                    for x in 0..8 {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        if seed >> 24 < i {
                            mask.insert(x, y, z);
                        }
                    }
                }
            }
            let mut check = Mask::EMPTY;
            let mut boxes = 0;
            cuboids(mask, |lo, hi| {
                let piece =
                    Mask::block(lo.map(|v| (v * 8.) as usize), hi.map(|v| (v * 8.) as usize));
                assert!(!piece.is_empty());
                assert!(!piece.overlaps(&check));
                check = check.or(piece);
                boxes += 1;
            });
            assert_eq!(check, mask);
            if i == 0 {
                assert_eq!(boxes, 0);
            }
            if i >= 256 {
                assert_eq!(boxes, 1);
            }
        }
    }

    fn example() -> World {
        let mut densities = vec![1000.; 30];
        densities[19] = 500.;
        densities[29] = 2000.;
        let mut w = World::new(&Settings {
            size: [32., 16., 32.],
            preset: "empty".into(),
            lighting: false,
            ticks: false,
            palette_density: densities,
            blocks: vec![
                include_str!("../samples/signed-dock/assets/blocks/corner.blockdef").into(),
                include_str!("../samples/signed-dock/assets/blocks/wedge.blockdef").into(),
                r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":1}}"#.into(),
                r#"{"name":"lamp","id":30,"embed":{"into":["*"]}}"#.into(),
            ],
            ..Default::default()
        })
        .unwrap();
        w.generate("empty", 0).unwrap();
        w
    }

    #[test]
    fn lone_passable_fragment_cannot_create_a_floor() {
        let w = example();
        let mut grid = w.grid.local_grid([1; 3]);
        grid.set([0; 3], 1);
        let mut fragment = crate::fracture::Fragment {
            id: 1,
            shape_revision: 1,
            grid: grid.snapshot(),
            origin: [0.; 3],
            rotation: [0., 0., 0., 1.],
            velocity: [0.; 3],
            angular_velocity: [0.; 3],
        };
        assert!(fragment.mesh(&w).is_ok());
        grid.set([0; 3], 20);
        fragment.grid = grid.snapshot();
        assert!(fragment.mesh(&w).is_err());
    }

    #[test]
    fn centroid_turns_with_the_model_and_uses_individual_densities() {
        let mut w = example();
        let mut center = [0.5, 1. / 3., 2. / 3.];
        for id in 44..48 {
            w.grid.set([0; 3], id);
            let (m, c) = mass_and_center(&w, &w.grid, [0.; 3]);
            assert_eq!(m, 500.);
            for (a, b) in c.unwrap().into_iter().zip(center) {
                assert!((a - b).abs() < 1e-6);
            }
            let model = compound(&w.grid, 1., [0.; 3]).unwrap();
            assert_eq!(model.boxes.len(), 0);
            assert_eq!(model.hulls.len(), 1);
            assert_eq!(model.hulls[0].len(), 6);
            center = [1. - center[2], center[1], center[0]];
        }
        for id in 40..44 {
            w.grid.set([0; 3], id);
            let (m, c) = mass_and_center(&w, &w.grid, [0.; 3]);
            let mask = w
                .grid
                .geometry(id, w.grid.shape_at([0; 3]))
                .unwrap()
                .mask
                .unwrap();
            let mut moment = [0.; 3];
            for p in mask.cells() {
                for a in 0..3 {
                    moment[a] += (p[a] as f32 + 0.5) / 8.;
                }
            }
            assert_eq!(m, 296. / 512. * 1000.);
            assert_eq!(c.unwrap(), moment.map(|v| v / 296.));
        }
        w.grid.set([0; 3], 0);
        let answer = w.transact(
            "edit_batch",
            json!({"ops":[
                {"op":"place","material":"stone","cell":[0,0,0]},
                {"op":"chip","cell":[0,0,0],"region":[[0,2,0],[8,8,8]]},
                {"op":"embed","cell":[0,0,0],"region":[[0,2,0],[8,4,8]],"material":"lamp"},
                {"op":"pour","cell":[0,0,0],"sub":[0,5,0],"material":"water","amount":128}
            ]}),
            |_| None,
        );
        assert_eq!(answer["status"], "accepted", "{answer}");
        let (mass, center) = mass_and_center(&w, &w.grid, [0.5, 0., 0.5]);
        assert_eq!(mass, 875.);
        let expected = (250. * 0.125 + 500. * 0.375 + 125. * 0.625) / 875.;
        assert_eq!(center, Some([0., expected, 0.]));
        let pieces = compound(&w.grid, 1., [0.; 3]).unwrap();
        assert_eq!(pieces.boxes.len(), 1);
        assert_eq!(pieces.boxes[0].half_extents, [0.5, 0.25, 0.5]);
    }

    #[test]
    fn greedy_boxes_merge_in_three_axes_and_complex_admission_is_atomic() {
        let mut w = example();
        for z in 0..16 {
            for y in 0..16 {
                for x in 0..16 {
                    w.grid.set([x, y, z], 1);
                }
            }
        }
        let c = compound(&w.grid, 0.5, [4.; 3]).unwrap();
        assert_eq!(c.boxes.len(), 1);
        assert_eq!(c.boxes[0].center, [0.; 3]);
        assert_eq!(c.boxes[0].half_extents, [4.; 3]);
        for z in 0..16 {
            for y in 0..16 {
                for x in 0..16 {
                    w.grid.set([x, y, z], 40);
                }
            }
        }
        let before = w.checkpoint();
        assert!(
            assembly::assemble(
                &mut w,
                [0; 3],
                [15; 3],
                "full",
                assembly::Authority::Dynamic
            )
            .is_err()
        );
        assert_eq!(w.checkpoint(), before);
        assert_eq!(w.next_assembly, 1);
    }

    #[test]
    fn packed_member_and_fragment_keep_their_complete_compounds() {
        use crate::fracture;
        let mut w = example();
        w.shift = [7, 0, 2];
        let at = [1, 3, 3];
        w.grid.set(at, 47);
        w.grid.set([2, 3, 3], 40);
        w.grid.set([3, 3, 3], 5);
        w.grid
            .set_paint_tint([3, 3, 3], Some([43, 127, 57]), None)
            .unwrap();
        let check = |effect: Value| {
            let submitted: MeshSubmission = serde_json::from_value(effect).unwrap();
            submitted.check().unwrap();
            assert_eq!(submitted.collider_hulls.len(), 1);
            assert_eq!(submitted.collider_hulls[0].len(), 6);
            assert_eq!(submitted.collider_boxes.len(), 4);
            assert_eq!(
                submitted.body.as_ref().unwrap().mass,
                1500. + 296. / 512. * 1000.
            );
        };
        let lifted =
            assembly::assemble(&mut w, at, [3, 3, 3], "deck", assembly::Authority::Dynamic)
                .unwrap();
        check(
            lifted["effects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["name"] == "assembly/1")
                .unwrap()
                .clone(),
        );
        assembly::dock(&mut w, 1).unwrap();
        let fall = fracture::detach(&mut w, at, [3, 3, 3]).unwrap();
        let effect = fall["effects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == "fragment/1")
            .unwrap();
        assert_eq!(effect["origin"], json!([-6., 3., 1.]));
        check(effect.clone());
        let save = w.checkpoint();
        let (_, fragments, ..) = crate::decode_checkpoint(&w, save).unwrap();
        let fragment = &fragments[&1];
        check(fragment.mesh(&w).unwrap());
        let local = Grid::restore_for(fragment.grid.clone(), &w).unwrap();
        assert_eq!(local.paint_tint_rgb8([2, 0, 0]), Some([43, 127, 57]));
        assert_eq!(local.shape_name([0; 3]), "dock:roof east");
        let update = fracture::edit(&mut w, 1, |local| {
            Ok(u64::from(
                local.grid.reshape_named([0; 3], "force_cube").unwrap(),
            ))
        })
        .unwrap();
        assert_eq!(update["effects"][0]["member"]["shape_revision"], 2);
        assert_eq!(
            update["effects"][0]["collider_boxes"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
        assert!(update["effects"][0]["collider_hulls"].is_null());
    }

    #[test]
    fn negative_fracture_keeps_carried_payload_and_ignores_free_water() {
        let mut w = World::new(&Settings {
            size: [32., 16., 32.],
            min_cell: [-32., 0., -32.],
            preset: "empty".into(),
            lighting: false,
            blocks: vec![
                r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":1}}"#.into(),
                r#"{"name":"cargo","id":30,"entity":{"kind":"chest","slots":4}}"#.into(),
            ],
            ..Default::default()
        })
        .unwrap();
        w.generate("empty", 0).unwrap();
        let at = [-29, 5, -3];
        let chest = [-28, 5, -3];
        w.grid.set(at, 1);
        w.grid.set(chest, 30);
        w.entities.at(chest, 30).unwrap().add("gem", 3, 64).unwrap();
        let before = w.checkpoint();
        assert!(crate::fracture::detach(&mut w, at, chest).is_err());
        assert_eq!(w.checkpoint(), before);
        w.grid.set(chest, 0);
        w.touch(chest, chest);
        let wet = w.transact(
            "edit_batch",
            json!({"ops":[
                {"op":"source","cell":chest,"material":"water"},
                {"op":"chip","cell":at,"region":[[1,2,1],[7,8,7]]},
                {"op":"pour","cell":at,"sub":[1,2,1],"material":"water","amount":96}
            ]}),
            |_| None,
        );
        assert_eq!(wet["status"], "accepted", "{wet}");
        let result = crate::fracture::detach(&mut w, at, chest).unwrap();
        assert_eq!(result["detached_cells"], 1);
        assert_eq!(w.grid.get(at), 0);
        assert_eq!(w.grid.source_id(chest), Some(1));
        assert_eq!(w.fragments[&1].origin, [-29., 5., -3.]);
        let before = w.checkpoint();
        assert!(
            crate::fracture::edit(&mut w, 1, |local| Ok(u64::from(local.grid.set([0; 3], 0))))
                .is_err()
        );
        assert_eq!(w.checkpoint(), before);
        assert!(crate::decode_checkpoint(&w, before).is_ok());
        let outside = crate::fracture::detach(&mut w, [i32::MIN; 3], [i32::MIN; 3]).unwrap();
        assert_eq!(outside["detached_cells"], 0);
    }
}
