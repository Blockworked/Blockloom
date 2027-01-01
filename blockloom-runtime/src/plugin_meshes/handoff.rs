//! Hold the previous static draw through an asynchronous GPU upload.
use super::{
    PluginMeshes,
    draw::{Material, Published, Surface},
};
use bevy::{
    asset::UntypedAssetId,
    pbr::PreparedMaterial,
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        erased_render_asset::ErasedRenderAssets,
        mesh::{RenderMesh, allocator::MeshAllocator},
        render_asset::RenderAssets,
    },
};
use blockloom_plugin_api::lod::{MeshHandoff, Phase};
#[cfg(feature = "plugins")]
pub(crate) mod probe;
#[cfg(test)]
mod tests;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex},
};

const MAX_GROUPS: usize = 128;
const MAX_SURFACES: usize = 2048;
const MAX_WORDS: usize = 8 * 1024 * 1024;
const MAX_FRAMES: u32 = 240;
type Key = (String, String);

#[derive(Default)]
struct Slot {
    copies: Vec<Entity>,
    surfaces: usize,
    words: usize,
    names: BTreeSet<String>,
    complete: bool,
    frames: u32,
}

#[derive(Default, Clone, Copy, serde::Serialize)]
struct Stats {
    held: u64,
    shown: u64,
    cancelled: u64,
    bypassed: u64,
    timed_out: u64,
    peak_frames: u32,
    pending: usize,
}

#[derive(Default)]
pub(super) struct Handoffs {
    slots: BTreeMap<Key, Slot>,
    stats: HashMap<String, Stats>,
    active: bool,
    changed: bool,
    hidden: BTreeMap<Key, Entity>,
    words: usize,
    surfaces: usize,
}

#[derive(Clone, Copy)]
struct Upload {
    material: UntypedAssetId,
    ready: bool,
}

#[derive(Resource, Default, Clone)]
struct Bridge(Arc<Mutex<HashMap<AssetId<Mesh>, Upload>>>);

pub(crate) fn register(app: &mut App) {
    let Some(render) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    let bridge = Bridge::default();
    render
        .insert_resource(bridge.clone())
        .add_systems(Render, acknowledge.in_set(RenderSystems::Cleanup));
    app.init_resource::<PluginMeshes>();
    app.world_mut()
        .resource_mut::<PluginMeshes>()
        .handoffs
        .active = true;
    app.insert_resource(bridge)
        .add_systems(Update, finish.after(super::sync));
    #[cfg(feature = "plugins")]
    {
        probe::register(app);
        DISPLAY.with_borrow_mut(|slot| *slot = Some(HashMap::new()));
    }
}

fn acknowledge(
    bridge: Res<Bridge>,
    meshes: Res<RenderAssets<RenderMesh>>,
    allocator: Res<MeshAllocator>,
    materials: Res<ErasedRenderAssets<PreparedMaterial>>,
    #[cfg(feature = "plugins")] batch: Res<probe::Batch>,
    #[cfg(feature = "plugins")] mut frame: Local<u64>,
) {
    let prepared = |id: &AssetId<Mesh>, material: UntypedAssetId| {
        meshes.get(*id).is_some_and(|mesh| {
            allocator.mesh_vertex_slice(id).is_some()
                && (!mesh.indexed() || allocator.mesh_index_slice(id).is_some())
                && materials.get(material).is_some()
        })
    };
    #[cfg(feature = "plugins")]
    {
        *frame = frame.wrapping_add(1).max(1);
        batch.acknowledge(*frame, prepared);
    }
    let mut tracked = bridge.0.lock().unwrap();
    for (id, upload) in tracked.iter_mut() {
        upload.ready = prepared(id, upload.material);
    }
}

#[cfg(feature = "plugins")]
thread_local! {
    static DISPLAY: std::cell::RefCell<Option<HashMap<String, Stats>>> = const {std::cell::RefCell::new(None)};
}

#[cfg(feature = "plugins")]
pub(crate) fn status(plugin: &str) -> serde_json::Value {
    DISPLAY.with_borrow(|display| {
        let s = display.as_ref().and_then(|m| m.get(plugin)).copied().unwrap_or_default();
        serde_json::json!({"available":display.is_some(),"trace":crate::profile::meshes::enabled(), "held":s.held, "pending":s.pending, "shown":s.shown,
        "cancelled":s.cancelled, "bypassed":s.bypassed, "timed_out":s.timed_out, "peak_frames":s.peak_frames})
    })
}

impl Surface {
    fn material_id(
        &self,
        textures: Option<&crate::plugin_arrays::TextureArrays>,
        arrays: Option<&Assets<crate::plugin_arrays::ArrayMaterial>>,
    ) -> Option<UntypedAssetId> {
        match &self.material {
            Material::Standard(handle) | Material::Guide(handle) => Some(handle.id().untyped()),
            Material::Array(handle) => {
                let array = &arrays?.get(handle)?.extension.array;
                textures?.ready(array).then_some(handle.id().untyped())
            }
        }
    }
}

impl Published {
    fn surfaces(&self) -> impl Iterator<Item = &Surface> {
        std::iter::once(&self.main).chain(self.parts.iter().map(|(_, item)| item))
    }

    fn cover(&self, commands: &mut Commands, at: [f32; 3]) -> Entity {
        let mut copy = commands.spawn((
            Transform::from_translation(Vec3::from(at)),
            Visibility::Inherited,
        ));
        self.main.insert(&mut copy);
        let root = copy.id();
        for (_, part) in &self.parts {
            part.attach(commands, root);
        }
        root
    }
}

impl Handoffs {
    pub(super) fn clear(&mut self, commands: &mut Commands) {
        for (_, slot) in std::mem::take(&mut self.slots) {
            for entity in slot.copies {
                commands.entity(entity).despawn();
            }
        }
        self.stats.clear();
        self.changed = true;
        self.hidden.clear();
        self.words = 0;
        self.surfaces = 0;
    }
}

impl PluginMeshes {
    pub(crate) fn trace(&self, visible: &std::collections::HashSet<Entity>) -> serde_json::Value {
        let mut names = Vec::new();
        let mut count = 0;
        for (key @ (plugin, name), entity) in &self.live {
            if visible.contains(entity)
                || self
                    .assets
                    .get(key)
                    .is_some_and(|d| d.parts.iter().any(|(part, _)| visible.contains(part)))
            {
                count += 1;
                if names.len() < 512 && name.len() <= 128 {
                    names.push((plugin, name));
                }
            }
        }
        names.sort_unstable();
        let covering = self
            .handoffs
            .slots
            .iter()
            .filter_map(|(key, slot)| {
                slot.copies
                    .iter()
                    .any(|entity| visible.contains(entity))
                    .then_some(key)
            })
            .collect::<Vec<_>>();
        serde_json::json!({"live":self.live.len(),"visible":count,"names":names,"cover":covering,
          "held_bytes":self.handoffs.words*4,"handoffs":self.handoffs.stats})
    }

    pub(super) fn handoff(&mut self, commands: &mut Commands, plugin: String, change: MeshHandoff) {
        if !self.handoffs.active {
            return;
        }
        self.handoffs.changed = true;
        let key = (plugin, change.group);
        let stats = self.handoffs.stats.entry(key.0.clone()).or_default();
        if change.phase == Phase::Hold {
            if let Some(existing) = self.handoffs.slots.get_mut(&key) {
                // Restart against the original cover, never an unuploaded replacement.
                existing.names.clear();
                existing.complete = false;
                stats.cancelled += 1;
                return;
            }
            let mut slot = Slot::default();
            let mut old = Vec::new();
            for name in change.names {
                let mesh_key = (key.0.clone(), name);
                let Some(draw) = self.assets.get(&mesh_key) else {
                    continue;
                };
                let Some((at, words)) = draw.fixed else {
                    stats.bypassed += 1;
                    return;
                };
                if self.hidden.contains(&mesh_key) {
                    continue;
                }
                slot.words += words;
                slot.surfaces += 1 + draw.parts.len();
                old.push((draw, at));
            }
            if old.is_empty()
                || self.handoffs.slots.len() >= MAX_GROUPS
                || self.handoffs.words + slot.words > MAX_WORDS
                || self.handoffs.surfaces + slot.surfaces > MAX_SURFACES
            {
                stats.bypassed += 1;
                return;
            }
            slot.copies = old
                .into_iter()
                .map(|(draw, at)| draw.cover(commands, at))
                .collect();
            self.handoffs.words += slot.words;
            self.handoffs.surfaces += slot.surfaces;
            self.handoffs.slots.insert(key, slot);
            stats.pending += 1;
            stats.held += 1;
        } else if let Some(slot) = self.handoffs.slots.get_mut(&key) {
            if change.phase == Phase::Show {
                if change.names.is_empty() {
                    self.release(commands, &key, Outcome::Cancel);
                } else {
                    slot.names = change.names.into_iter().collect();
                    slot.complete = true;
                }
            } else if slot.names.len() + change.names.len() <= blockloom_plugin_api::lod::MAX_TILES
            {
                slot.names.extend(change.names);
                slot.complete = false;
            } else {
                self.release(commands, &key, Outcome::Cancel);
            }
        }
    }

    fn release(&mut self, commands: &mut Commands, key: &Key, result: Outcome) {
        let Some(slot) = self.handoffs.slots.remove(key) else {
            return;
        };
        self.handoffs.words -= slot.words;
        self.handoffs.surfaces -= slot.surfaces;
        let stats = self.handoffs.stats.get_mut(&key.0).unwrap();
        stats.pending -= 1;
        match result {
            Outcome::Ready => {
                stats.shown += 1;
                stats.peak_frames = stats.peak_frames.max(slot.frames);
            }
            Outcome::Cancel => stats.cancelled += 1,
            Outcome::Timeout => {
                stats.timed_out += 1;
                warn!(
                    "Mesh handoff {} timed out: check that the replacement meshes and materials load",
                    key.1
                );
            }
        }
        for entity in slot.copies {
            commands.entity(entity).despawn();
        }
    }
}

enum Outcome {
    Ready,
    Cancel,
    Timeout,
}

fn finish(
    mut commands: Commands,
    _main: NonSend<crate::engine::Engine>,
    mut state: ResMut<PluginMeshes>,
    bridge: Res<Bridge>,
    textures: Option<Res<crate::plugin_arrays::TextureArrays>>,
    arrays: Option<Res<Assets<crate::plugin_arrays::ArrayMaterial>>>,
) {
    let PluginMeshes {
        handoffs,
        assets,
        live,
        hidden,
        ..
    } = &mut *state;
    let mut uploads = bridge.0.lock().unwrap();
    if handoffs.slots.is_empty()
        && uploads.is_empty()
        && handoffs.hidden.is_empty()
        && !handoffs.changed
    {
        return;
    }
    handoffs.changed = false;
    let mut next = HashMap::new();
    let mut done = Vec::new();
    let mut suppress = BTreeMap::new();
    'groups: for (key, slot) in &mut handoffs.slots {
        slot.frames += 1;
        if slot.frames > MAX_FRAMES {
            done.push((key.clone(), Outcome::Timeout));
            continue;
        }
        let mut ready = slot.complete;
        let mut targets = Vec::new();
        for name in &slot.names {
            let member = (key.0.clone(), name.clone());
            let Some(draw) = assets.get(&member) else {
                ready = false;
                continue;
            };
            if draw.fixed.is_none() {
                ready = false;
                continue;
            }
            targets.push((member.clone(), live[&member]));
            if next.len() + 1 + draw.parts.len() > MAX_SURFACES {
                done.push((key.clone(), Outcome::Cancel));
                continue 'groups;
            }
            for surface in draw.surfaces() {
                let id = surface.mesh.id();
                let Some(material) = surface.material_id(textures.as_deref(), arrays.as_deref())
                else {
                    ready = false;
                    continue;
                };
                let present = uploads
                    .get(&id)
                    .is_some_and(|prev| prev.material == material && prev.ready);
                ready &= present;
                next.insert(
                    id,
                    Upload {
                        material,
                        ready: present,
                    },
                );
            }
        }
        if ready {
            done.push((key.clone(), Outcome::Ready));
        } else {
            suppress.extend(targets);
        }
    }
    *uploads = next;
    drop(uploads);
    for (name, entity) in &handoffs.hidden {
        if !suppress.contains_key(name) && live.get(name) == Some(entity) && !hidden.contains(name)
        {
            commands.entity(*entity).insert(Visibility::Inherited);
        }
    }
    for &entity in suppress.values() {
        commands.entity(entity).insert(Visibility::Hidden);
    }
    handoffs.hidden = suppress;
    for (key, result) in done {
        state.release(&mut commands, &key, result);
    }
    #[cfg(feature = "plugins")]
    DISPLAY.with_borrow_mut(|d| *d = Some(state.handoffs.stats.clone()));
}
