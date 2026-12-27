//! Guest presentation uses only local modules, with read-only project assets.
use super::{Applied, Engine, MeshOp, Outcome, WorldPlugins, applied, apply, records_for};
use blockloom_net::game::{Region, Snapshot};
use blockloom_plugin_host::services::HostServices;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(super) struct Replica {
    world: WorldPlugins,
    names: BTreeSet<String>,
    applied: BTreeMap<String, Region>,
    epoch: u64,
}

fn present(engine: &mut Engine, outcomes: Vec<Outcome>) {
    let mut graphics = applied(outcomes);
    graphics.retain(|effect| {
        matches!(
            effect,
            Applied::Error(_)
                | Applied::Log(_)
                | Applied::Mesh { .. }
                | Applied::MeshVisibility { .. }
                | Applied::RemoveMesh { .. }
                | Applied::MeshPose { .. }
                | Applied::LodTiles { .. }
                | Applied::CullCells { .. }
                | Applied::Instances { .. }
                | Applied::RemoveInstances { .. }
        )
    });
    apply(engine, graphics);
}

pub(super) fn end(engine: &mut Engine) {
    if let Some(mut replica) = engine.plugins.replica.take() {
        replica.world.stop();
        engine.plugins.meshes.push(MeshOp::Clear);
    }
}

fn install(engine: &mut Engine, mut world: WorldPlugins, names: BTreeSet<String>, epoch: u64) {
    let started = world.start(&|id| records_for(engine, id, true));
    present(engine, started);
    engine.plugins.replica = Some(Replica {
        world,
        names,
        applied: BTreeMap::new(),
        epoch,
    });
}

fn open(engine: &mut Engine, state: &Snapshot) {
    use blockloom_plugin_api::data::DATA_DIR;
    use blockloom_plugin_host::storage::{DiskStore, PackStore};
    let mut loadout = engine.plugins.loadout.clone();
    loadout
        .plugins
        .retain(|p| state.regions.contains_key(&format!("{}/identity", p.id)));
    if loadout.plugins.is_empty() {
        return;
    }
    let mut host = HostServices::new(env!("CARGO_PKG_VERSION"));
    if let Some(dir) = &engine.project_dir {
        let data = dir.join(DATA_DIR);
        host = host.with_assets(dir.clone());
        host = if blockloom_core::pack::pack_path(dir).is_file() {
            host.with_project_store(Arc::new(PackStore::open(data)))
        } else {
            host.with_project_store(Arc::new(DiskStore::new(data, true)))
        };
    }
    for plugin in &mut loadout.plugins {
        plugin.hooks.clear();
    }
    let world = WorldPlugins::load_with(&loadout, &host);
    let names = loadout.plugins.into_iter().map(|p| p.id).collect();
    install(engine, world, names, state.epoch);
}

pub(crate) fn receive(engine: &mut Engine, state: &Snapshot) {
    if engine
        .plugins
        .replica
        .as_ref()
        .is_some_and(|r| r.epoch != state.epoch)
    {
        end(engine);
    }
    if engine.plugins.loadout.plugins.iter().any(|p| {
        engine
            .plugins
            .replica
            .as_ref()
            .is_none_or(|r| !r.names.contains(&p.id))
            && state.regions.contains_key(&format!("{}/identity", p.id))
    }) {
        end(engine);
        open(engine, state);
    }
    let Some(replica) = engine.plugins.replica.as_mut() else {
        return;
    };
    let mut out = Vec::new();
    if replica.applied != state.regions {
        for (id, args) in crate::lan::sync_apply_calls(Some(&replica.applied), &state.regions) {
            if replica.names.contains(&id) {
                out.extend(replica.world.act(&id, "sync.apply", &args));
            }
        }
        replica.applied.clone_from(&state.regions);
    }
    out.extend(replica.world.drain());
    if !out.is_empty() {
        present(engine, out);
    }
}

#[cfg(test)]
pub(crate) fn install_test_world(engine: &mut Engine, world: WorldPlugins, epoch: u64) {
    let names = world.plugins().map(str::to_owned).collect();
    install(engine, world, names, epoch);
}

#[cfg(test)]
pub(crate) fn query(engine: &mut Engine, id: &str, args: &serde_json::Value) -> serde_json::Value {
    engine
        .plugins
        .replica
        .as_mut()
        .unwrap()
        .world
        .query(id, "get", args)
        .unwrap()
}
