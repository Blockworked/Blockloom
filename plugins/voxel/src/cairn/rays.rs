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
        let cells = world
            .grid
            .gather(low, [SIDE; 3])
            .into_iter()
            .map(|id| palette.get(id as usize).copied().unwrap_or(0))
            .collect();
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
