// Packed terrain has no CPU vertex positions. Trace the same cells that picking reads.
use blockloom_engine::{WebRayGrid, bevy::prelude::*};
use std::{cell::RefCell, sync::Arc};

const SIDE: i32 = 48;
#[derive(Default)]
struct Volume {
    key: Option<([i32; 3], [i32; 3], u64, i64)>,
    grid: Option<WebRayGrid>,
}
thread_local! {
    static LOCAL: RefCell<Volume> = RefCell::default();
}

pub(super) fn update(world: &crate::World, eye: [f32; 3], enabled: bool) {
    LOCAL.with_borrow_mut(|state| {
        if !enabled {
            *state = Volume::default();
            return;
        }
        let low = [0, 1, 2].map(|i| {
            let center = (eye[i] - world.origin[i]).floor() as i32 + world.shift[i];
            center.div_euclid(8) * 8 + 4 - SIDE / 2
        });
        let key = (low, world.shift, world.grid.revision(), world.seed);
        if state.key == Some(key) {
            return;
        }
        let palette: [u32; 256] = std::array::from_fn(|id| {
            if (28..=32).contains(&id) {
                return 0;
            }
            world.palette.get(id as u16).map_or(0, |material| {
                let [r, g, b] = material.color.map(|v| (v * 255.).round() as u8);
                let a = (1. + 16. * material.emission).round().clamp(1., 255.) as u8;
                u32::from_le_bytes([r, g, b, a])
            })
        });
        let ids = world.grid.gather(low, [SIDE; 3]);
        let mut cells: Vec<u32> = ids
            .iter()
            .map(|&id| palette.get(id as usize).copied().unwrap_or(0))
            .collect();
        let mut tiles = Vec::new();
        let mut table = [None; 256];
        let seed = crate::worldgen::seed32(world.seed);
        let count = cells.len();
        for (i, &id) in ids.iter().enumerate() {
            let mut word = 0;
            if cells[i] != 0 {
                let index = *table[id as usize]
                    .get_or_insert_with(|| super::hand::ray_tiles(world, id, &mut tiles));
                if index != 0 {
                    let j = i as i32;
                    let pos = [
                        low[0] + j % SIDE,
                        low[1] + j / SIDE % SIDE,
                        low[2] + j / (SIDE * SIDE),
                    ];
                    let turn = crate::pack::orientation(seed, pos, crate::pack::turns(id, true));
                    word = (index << 2) | u32::from(turn);
                }
            }
            cells.push(word);
        }
        if tiles.is_empty() {
            cells.truncate(count);
        } else {
            cells.extend(tiles);
        }
        let origin =
            Vec3::from_array([0, 1, 2].map(|i| world.origin[i] + (low[i] - world.shift[i]) as f32));
        state.key = Some(key);
        state.grid = Some(WebRayGrid {
            origin,
            side: SIDE as u32,
            cells: Arc::new(cells),
        });
    });
}

pub(super) fn publish(world: &mut World) {
    LOCAL.with_borrow_mut(|state| {
        if !super::ACTIVE.get() {
            *state = Volume::default();
        }
        if let Some(grid) = state.grid.take() {
            world.insert_resource(grid);
        } else if state.key.is_none() {
            world.remove_resource::<WebRayGrid>();
        }
    });
}
