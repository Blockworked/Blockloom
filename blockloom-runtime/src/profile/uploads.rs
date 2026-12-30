//! Count rendered cloth data at the mesh allocator, including split charts and unchanged frames.
use super::{Profiler, stats};
use crate::cloth::render::ClothMesh;
use bevy::{
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        mesh::{
            RenderMesh,
            allocator::{MeshAllocator, allocate_and_free_meshes},
        },
        render_asset::{ExtractedAssets, prepare_assets},
    },
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Totals {
    frames: Vec<f64>,
    surfaces: usize,
    changed: usize,
    vertex: u64,
    index: u64,
    missing: usize,
}

#[derive(Default, Clone)]
pub(super) struct Trace(Arc<Mutex<Totals>>);

#[derive(Resource, Default)]
struct Selection {
    ids: HashSet<AssetId<Mesh>>,
    trace: Option<Trace>,
}

pub(crate) fn install(app: &mut App, profiler: &mut Profiler) {
    if std::env::var_os("BLOCKLOOM_PROFILE_CLOTH").is_none() {
        return;
    }
    let Some(render) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    profiler.uploads = Some(Trace::default());
    render
        .init_resource::<Selection>()
        .add_systems(ExtractSchedule, select)
        .add_systems(
            Render,
            count
                .in_set(RenderSystems::PrepareAssets)
                .after(allocate_and_free_meshes)
                .before(prepare_assets::<RenderMesh>),
        );
}

fn select(
    mut selection: ResMut<Selection>,
    profiler: Extract<Res<Profiler>>,
    sheets: Extract<Query<&Mesh3d, ClothMesh>>,
) {
    selection.ids.clear();
    selection.trace = None;
    if profiler.sampling.is_some() && !profiler.done {
        selection.trace.clone_from(&profiler.uploads);
        selection.ids.extend(sheets.iter().map(|m| m.id()));
    }
}

fn count(
    selection: Res<Selection>,
    extracted: Res<ExtractedAssets<RenderMesh>>,
    allocator: Res<MeshAllocator>,
) {
    let Some(trace) = &selection.trace else {
        return;
    };
    let mut totals = trace.0.lock().unwrap();
    totals.surfaces = totals.surfaces.max(selection.ids.len());
    let mut bytes = 0;
    for (id, mesh) in &extracted.extracted {
        if !selection.ids.contains(id) {
            continue;
        }
        let vertex = mesh.get_vertex_buffer_size();
        if vertex == 0 {
            continue;
        }
        let index = mesh.get_index_buffer_bytes().map_or(0, |data| data.len());
        if allocator.mesh_vertex_slice(id).is_none()
            || index > 0 && allocator.mesh_index_slice(id).is_none()
        {
            totals.missing += 1;
            continue;
        }
        totals.changed += 1;
        totals.vertex += vertex as u64;
        totals.index += index as u64;
        bytes += vertex + index;
    }
    totals.frames.push(bytes as f64);
}

impl Trace {
    pub(super) fn summary(&self) -> Value {
        let totals = self.0.lock().unwrap();
        json!({
            "frames": totals.frames.len(),
            "peak_surfaces": totals.surfaces,
            "changed_meshes": totals.changed,
            "missing_buffers": totals.missing,
            "vertex_bytes": totals.vertex,
            "index_bytes": totals.index,
            "bytes_per_frame": stats(&totals.frames),
            "peak_rss_kib": peak_rss_kib(),
        })
    }
}

#[cfg(target_os = "linux")]
fn peak_rss_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[cfg(not(target_os = "linux"))]
fn peak_rss_kib() -> Option<u64> {
    None
}
