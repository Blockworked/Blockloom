//! The renderer's half of detail streaming: which meshes go in the pool of a
//! fixed size, which of them are there, and what the card is done with.

use bevy::asset::AssetId;
use bevy::prelude::*;
use bevy::render::mesh::RenderMesh;
use bevy::render::mesh::allocator::{MeshAllocator, MeshAllocatorSettings};
use bevy::render::render_asset::{RenderAssets, prepare_assets};
use bevy::render::renderer::RenderQueue;
use bevy::render::{
    ExtractSchedule, GpuResourceAppExt, MainWorld, Render, RenderApp, RenderSystems,
};
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// What the renderer has to say, for the main world to read next frame.
#[derive(Default)]
pub struct Said {
    /// Meshes that were put in the pool, or for which there was no room.
    pub placed: Mutex<Vec<(AssetId<Mesh>, bool)>>,
    /// The last frame the card is done with.
    pub done: AtomicU64,
    /// Bytes of the pool's buffers, the ones on their way out among them.
    pub held: AtomicU64,
    /// Bytes of every mesh buffer there is, with those.
    pub all: AtomicU64,
    /// Goes up when the card was lost and everything on it with it.
    pub life: AtomicU64,
}

/// What the main world asks of the renderer.
#[derive(Resource, Default)]
pub struct Told {
    pub said: Arc<Said>,
    pub frame: u64,
    pub slab: u64,
    pub limit: u64,
    /// Meshes on their way, since the last frame.
    pub new: Vec<AssetId<Mesh>>,
    /// Meshes let go, since the last frame.
    pub gone: Vec<AssetId<Mesh>>,
}

#[derive(Resource, Default)]
struct Pool {
    said: Arc<Said>,
    frame: u64,
    waiting: HashSet<AssetId<Mesh>>,
    leaving: VecDeque<(u64, Vec<AssetId<Mesh>>)>,
}

/// Made again whenever the card is.
#[derive(Resource)]
struct Life;

impl FromWorld for Life {
    fn from_world(world: &mut World) -> Self {
        if let Some(pool) = world.get_resource::<Pool>() {
            pool.said.life.fetch_add(1, Ordering::AcqRel);
        }
        Self
    }
}

pub fn register(app: &mut App) {
    app.init_resource::<Told>();
    let Some(render) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render
        .init_resource::<Pool>()
        .add_systems(ExtractSchedule, listen)
        .add_systems(
            Render,
            (
                place
                    .in_set(RenderSystems::PrepareAssets)
                    .after(prepare_assets::<RenderMesh>),
                finish.in_set(RenderSystems::Cleanup),
            ),
        );
    render.init_gpu_resource::<Life>();
}

fn listen(
    mut main: ResMut<MainWorld>,
    mut pool: ResMut<Pool>,
    mut settings: ResMut<MeshAllocatorSettings>,
) {
    let Some(mut told) = main.get_resource_mut::<Told>() else {
        return;
    };
    pool.said = told.said.clone();
    pool.frame = told.frame;
    settings.pool.slab_size = told.slab;
    settings.pool.limit = told.limit;
    for id in told.new.drain(..) {
        settings.pool.meshes.insert(id);
        pool.waiting.insert(id);
    }
    if !told.gone.is_empty() {
        let (frame, gone) = (told.frame, std::mem::take(&mut told.gone));
        pool.leaving.push_back((frame, gone));
    }
}

fn place(
    mut pool: ResMut<Pool>,
    mut settings: ResMut<MeshAllocatorSettings>,
    meshes: Res<RenderAssets<RenderMesh>>,
    allocator: Res<MeshAllocator>,
) {
    let there = |id: &AssetId<Mesh>| {
        allocator.mesh_vertex_slice(id).is_some() && allocator.mesh_index_slice(id).is_some()
    };
    let mut placed = Vec::new();
    pool.waiting.retain(|id| {
        let known = meshes.get(*id).is_some();
        if known {
            placed.push((*id, there(id)));
        }
        !known
    });
    if !placed.is_empty() {
        pool.said.placed.lock().unwrap().extend(placed);
    }
    while let Some((_, gone)) = pool.leaving.front() {
        if gone.iter().any(|id| allocator.mesh_slabs(id).is_some()) {
            break;
        }
        for id in gone {
            settings.pool.meshes.remove(id);
        }
        let (_, gone) = pool.leaving.pop_front().expect("just seen");
        for id in &gone {
            pool.waiting.remove(id);
        }
    }
    let held = allocator.fixed_slab_bytes();
    pool.said.held.store(held, Ordering::Release);
    pool.said
        .all
        .store(allocator.slabs_size(), Ordering::Release);
}

/// Says when the card is done with this frame. A mesh that is let go but still
/// has its place keeps every frame since open.
fn finish(pool: Res<Pool>, queue: Res<RenderQueue>) {
    let frame = (pool.leaving.front()).map_or(pool.frame, |(frame, _)| frame.saturating_sub(1));
    let said = pool.said.clone();
    queue.on_submitted_work_done(move || {
        said.done.fetch_max(frame, Ordering::AcqRel);
    });
}
