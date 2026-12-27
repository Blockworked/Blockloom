//! On-demand upload receipts for a versioned group, including an empty replacement.
use super::*;
use bevy::render::{Extract, ExtractSchedule};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    sync::atomic::{AtomicU64, Ordering},
};

const KEEP_FRAMES: u8 = 16;
const MAX_PER_GROUP: usize = 256;
type Draw = (AssetId<Mesh>, UntypedAssetId);

#[derive(PartialEq)]
struct Expected {
    incarnation: u64,
    revision: u64,
    count: usize,
    cover: Option<String>,
}

struct Watch {
    expected: Expected,
    ttl: u8,
    reason: &'static str,
    receipt: Option<Arc<Receipt>>,
}

struct Receipt {
    draws: Vec<Draw>,
    frame: AtomicU64,
}

#[derive(Resource, Default)]
pub(super) struct Batch(Vec<Arc<Receipt>>);

thread_local! {
    static WATCHES: RefCell<BTreeMap<Key, Watch>> = const {RefCell::new(BTreeMap::new())};
}

pub(crate) fn begin() {
    WATCHES.with_borrow_mut(BTreeMap::clear);
}

/// Invalidate in sync too, before another main-thread system can read the old frame.
pub(crate) fn changed(key: &Key) {
    WATCHES.with_borrow_mut(|watches| {
        for ((plugin, group), w) in watches {
            if key.0 == *plugin
                && key
                    .1
                    .strip_prefix(group.as_str())
                    .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
            {
                w.receipt = None;
                w.reason = "pending";
            }
        }
    });
}

pub(super) fn register(app: &mut App) {
    let render = app.sub_app_mut(RenderApp);
    render
        .init_resource::<Batch>()
        .add_systems(ExtractSchedule, extract);
    app.init_resource::<Batch>()
        .add_systems(Update, collect.after(finish));
}

pub(crate) fn query(
    plugin: &str,
    group: &str,
    incarnation: u64,
    revision: u64,
    input: &Value,
) -> Result<Value, String> {
    let count = input["count"]
        .as_u64()
        .filter(|&n| n <= MAX_PER_GROUP as u64)
        .ok_or("Invalid display count: supply 0 to 256 mesh names")? as usize;
    let cover = match input.get("cover") {
        Some(s) => Some(
            s.as_str()
                .filter(|s| !s.is_empty() && s.len() <= 128)
                .ok_or("Invalid display cover: use a handoff group of up to 128 bytes")?
                .to_owned(),
        ),
        None => None,
    };
    if group.len() > 128 {
        return Err("Invalid display group: use a name of up to 128 bytes".into());
    }
    if !DISPLAY.with_borrow(Option::is_some) {
        return Ok(json!({"status":"unavailable"}));
    }
    let key = (plugin.to_owned(), group.to_owned());
    let expected = Expected {
        incarnation,
        revision,
        count,
        cover,
    };
    WATCHES.with_borrow_mut(|watches| {
        if watches.get(&key).is_none_or(|w| w.expected != expected) {
            if watches.len() == MAX_GROUPS && !watches.contains_key(&key) {
                return Ok(json!({"status":"busy"}));
            }
            let new = Watch {
                expected,
                ttl: KEEP_FRAMES,
                reason: "pending",
                receipt: None,
            };
            watches.insert(key.clone(), new);
        }
        let watch = watches.get_mut(&key).unwrap();
        watch.ttl = KEEP_FRAMES;
        let frame = watch
            .receipt
            .as_ref()
            .map_or(0, |r| r.frame.load(Ordering::Acquire));
        let status = if frame == 0 { watch.reason } else { "ready" };
        Ok(json!({"status":status,"frame":frame,"count":count}))
    })
}

// A completed upload from a previous extraction cannot release a new request.
fn extract(mut batch: ResMut<Batch>, next: Extract<Res<Batch>>) {
    batch.0.clone_from(&next.0);
}

impl Batch {
    pub(super) fn acknowledge(
        &self,
        frame: u64,
        ready: impl Fn(&AssetId<Mesh>, UntypedAssetId) -> bool,
    ) {
        for probe in &self.0 {
            let present = probe
                .draws
                .iter()
                .all(|(id, material)| ready(id, *material));
            probe
                .frame
                .store(if present { frame } else { 0 }, Ordering::Release);
        }
    }
}

fn collect(
    _main: NonSend<crate::engine::Engine>,
    state: Res<PluginMeshes>,
    textures: Option<Res<crate::plugin_arrays::TextureArrays>>,
    arrays: Option<Res<Assets<crate::plugin_arrays::ArrayMaterial>>>,
    mut batch: ResMut<Batch>,
) {
    batch.0.clear();
    let mut budget = MAX_SURFACES;
    WATCHES.with_borrow_mut(|watches| {
        watches.retain(|key, watch| {
            if watch.ttl == 0 {
                return false;
            }
            watch.ttl -= 1;
            match snapshot(&state, key, &watch.expected, &mut budget, |s| {
                s.material_id(textures.as_deref(), arrays.as_deref())
            }) {
                Ok(draws) => {
                    watch.reason = "pending";
                    if watch.receipt.as_ref().is_none_or(|r| r.draws != draws) {
                        watch.receipt = Some(Arc::new(Receipt {
                            draws,
                            frame: AtomicU64::new(0),
                        }));
                    }
                    batch.0.push(watch.receipt.as_ref().unwrap().clone());
                }
                Err(reason) => {
                    watch.receipt = None;
                    watch.reason = reason;
                }
            }
            true
        })
    });
}

fn snapshot(
    state: &PluginMeshes,
    key: &Key,
    expected: &Expected,
    budget: &mut usize,
    material: impl Fn(&Surface) -> Option<UntypedAssetId>,
) -> Result<Vec<Draw>, &'static str> {
    if expected.cover.as_ref().is_some_and(|cover| {
        state
            .handoffs
            .slots
            .contains_key(&(key.0.clone(), cover.clone()))
    }) {
        return Err("held");
    }
    let mut draws = Vec::new();
    let mut count = 0;
    for (name, publication) in crate::mesh_installation::group(&state.assets, &key.0, &key.1) {
        count += 1;
        if count > expected.count
            || state.members.get(name).is_none_or(|m| {
                m.shape_revision != expected.revision || m.incarnation != expected.incarnation
            })
        {
            return Err("mismatch");
        }
        if state.hidden.contains(name) || state.handoffs.hidden.contains_key(name) {
            return Err("hidden");
        }
        if state.quads.contains_key(name) || state.transitions.get(name).is_some_and(|ms| *ms != 0)
        {
            return Err("unsupported");
        }
        for surface in publication.surfaces() {
            if *budget == 0 || draws.len() >= MAX_PER_GROUP {
                return Err("busy");
            }
            *budget -= 1;
            draws.push((surface.mesh.id(), material(surface).ok_or("pending")?));
        }
    }
    (count == expected.count).then_some(draws).ok_or("mismatch")
}

#[cfg(test)]
mod tests;
