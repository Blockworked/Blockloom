//! Cube and smooth voxel worlds with live edits, player checkpoints and paging.
//!
//! Cells and sparse edits are authoritative; meshes are disposable. Streamed
//! worlds publish bounded sections near invokers, with optional GPU vertex output.
//! Explicit fracture detaches unsupported regions into editable moving bodies.
//! Project edit lines seed each run; persistent worlds restore player saves.

#![allow(
    clippy::too_many_arguments,
    clippy::chunks_exact_to_as_chunks,
    clippy::len_without_is_empty
)]

#[cfg(feature = "engine")]
pub mod engine;
#[cfg(feature = "engine")]
pub use engine::blockloom_module;
pub mod assembly;
mod block_names;
mod blockworld;
mod checkpoint;
use checkpoint::{NextIds, Restored};
mod coverage;
mod distances;
#[cfg(feature = "engine")]
pub mod driver;
mod edit;
mod entities;
mod member_view;
pub mod pack;
mod pick;
mod pilot;
mod sync;
mod trace;

/// How many `blocks` definition lines a world may hold.
const MAX_BLOCK_LINES: usize = 4096;
pub mod fracture;
pub use graphgen::prefab;
mod gpu_mesh;
mod graph_catalog;
mod graph_preview;
mod graph_source;
mod graphgen;
pub mod grid;
#[cfg(feature = "engine")]
pub mod horizon;
mod light;
mod lod;
mod lod_far;
mod lod_mesh;
mod lod_publish;
mod lod_seam;
mod lod_select;
pub mod material;
mod mesher;
mod navigate;
pub mod palette;
pub mod ray;
#[cfg(not(target_arch = "wasm32"))]
mod reference;
mod regions;
pub mod registry;
mod relight;
mod rigid;
mod route;
mod section;
mod shape;
mod smooth;
pub mod solid;
pub mod solid_format;
mod solid_geometry;
mod subcell;
mod terrain;
mod ticks;
mod visibility;
mod walk;
pub mod water;
pub mod worldgen;

use blockloom_plugin_api::mesh::{ColliderKind, MeshBlend, MeshData, MeshMember};
use blockloom_plugin_sdk::{Error, Host, Plugin, Value, json};

use grid::{Grid, SECTION, Shape};

const MESH_TILE: i32 = grid::TILE;
use blockloom_plugin_sdk::serde_json::map as serde_json_map;
use palette::Palette;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The most cells a world may hold: generation and meshing both cost this.
const MAX_CELLS: i64 = 4_194_304;
/// What a save's `version` says; saves from before signed cells don't load.
const CHECKPOINT_VERSION: u64 = 3;
/// Checkpoint version carrying non-destructive cosmetic paint tints.
const CHECKPOINT_VERSION_PAINT: u64 = 4;
const CHECKPOINT_VERSION_SOLIDS: u64 = 5;
const CHECKPOINT_VERSION_SOURCES: u64 = 6;
const CHECKPOINT_VERSION_TRIP: u64 = 7;
const CHECKPOINT_VERSION_SPILL: u64 = 8;
const CHECKPOINT_VERSION_IDS: u64 = 9;
const CHECKPOINT_VERSION_LEASE: u64 = 10;
const CHECKPOINT_VERSION_STAMPS: u64 = 11;
const CHECKPOINT_VERSION_TANK: u64 = 12;

/// The `world` resource, with what an absent field reads as.
#[derive(Deserialize, Serialize, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub seed: i64,
    pub size: [f64; 3],
    pub voxel_size: f64,
    pub origin: [f64; 3],
    pub preset: String,
    pub water_seeks_drops: bool,
    pub packed_terrain: bool,
    pub lighting_texels: u16,
    pub solid: bool,
    pub surface: Surface,
    pub palette_colors: Vec<String>,
    pub palette_emission: Vec<f64>,
    /// A `.blockworld` asset laid over the generated terrain before `edits`.
    pub world_file: String,
    /// A `.blockset` asset whose `.blockdef` files come before `blocks`.
    pub block_set: String,
    /// The `.blockgen` worldgen graph the `graph` preset generates from.
    pub worldgen_file: String,
    /// The world's lowest cell on each axis, a multiple of 32: cells run
    /// from here for `size` cells, below zero too. Only graph and empty
    /// worlds move it.
    pub min_cell: [f64; 3],
    /// Edits laid over the generated terrain, oldest first (see `apply_edit`).
    pub edits: Vec<String>,
    pub persistent: bool,
    pub save_slot: String,
    pub streamed: bool,
    pub stream_radius: i32,
    pub vertical_radius: i32,
    pub max_resident_bytes: usize,
    pub max_pages: usize,
    pub pages_per_tick: usize,
    pub stream_center: [f64; 3],
    pub gpu_meshing: bool,
    pub visual_lod: bool,
    pub lod_distance: f64,
    pub lod_split_pixels: f64,
    pub lod_merge_pixels: f64,
    pub max_fragments: usize,
    pub max_fragment_cells: usize,
    pub anchor_y: i32,
    pub palette_density: Vec<f64>,
    /// Inline block definitions as JSON (see registry.rs). Files under
    /// `assets/blocks/*.json` are imported into this list by the editor.
    #[serde(default)]
    pub blocks: Vec<String>,
    /// Editable noise layers, one `noise <name> ...` line each.
    #[serde(default)]
    pub noise: Vec<String>,
    /// Biome rectangles, one `biome <name> ...` line each.
    #[serde(default)]
    pub biomes: Vec<String>,
    /// Modular features, one `feature <tree|rock|pond> ...` line each.
    #[serde(default)]
    pub features: Vec<String>,
    /// Places fixed on Highlands land, one line each (see landmarks.rs).
    #[serde(default)]
    pub landmarks: Vec<String>,
    /// Near render distance in blocks; steps by 32, one chunk.
    #[serde(default = "default_render_distance")]
    pub render_distance: i32,
    /// Horizontal simulation radius, or -1 to keep the preset's existing selector.
    pub simulation_chunks: i32,
    /// Full resolution outside the simulation window. Zero uses projected size.
    pub detail_chunks: i32,
    /// Minimum projected diameter of a distant body in logical pixels.
    pub member_pixels: i32,
    /// Far LOD reach in chunks; 128 chunks is 4096 blocks.
    #[serde(default = "default_distant_chunks")]
    pub distant_chunks: i32,
    /// Build distant LOD tiles ahead of the camera in budgeted slices.
    #[serde(default)]
    pub pregen_distant: bool,
    /// Chunk pages meshed per tick per worker; generation stays budgeted
    /// across ticks so it never blocks a frame.
    #[serde(default = "default_chunk_workers")]
    pub chunk_workers: usize,
    /// Shade cube faces by flood-filled block and sky light.
    pub lighting: bool,
    /// Draw textured cube faces from one texture array per block set, so a
    /// chunk is one mesh per layer rather than one per texture.
    pub texture_arrays: bool,
    /// How bright the sky is, 0 (night) to 1; block light is unaffected.
    pub daylight: f64,
    /// Tint sunlit faces by the `transmit` colors of see-through blocks the
    /// sun shines through. A look only; needs `lighting`.
    pub colored_sun: bool,
    /// Where sunlight travels, from the sun toward the ground.
    pub sun_direction: [f64; 3],
    /// Run block ticks (fluids, falling blocks, random rules) while playing.
    pub ticks: bool,
    /// Random ticks per 16-cell cube each fixed step; 0 turns them off.
    pub random_tick_speed: u32,
    /// Scheduled ticks run per fixed step; the rest wait for the next.
    pub tick_budget: usize,
}

fn default_render_distance() -> i32 {
    256
}

fn default_distant_chunks() -> i32 {
    128
}

fn default_chunk_workers() -> usize {
    4
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            seed: 1337,
            size: [64.0, 32.0, 64.0],
            voxel_size: 1.0,
            origin: [0.0; 3],
            preset: "island".to_string(),
            water_seeks_drops: false,
            packed_terrain: false,
            lighting_texels: 0,
            solid: true,
            surface: Surface::Cubes,
            palette_colors: Vec::new(),
            palette_emission: Vec::new(),
            world_file: String::new(),
            block_set: String::new(),
            worldgen_file: String::new(),
            min_cell: [0.0; 3],
            edits: Vec::new(),
            persistent: false,
            save_slot: "world".into(),
            streamed: false,
            stream_radius: 2,
            vertical_radius: 2,
            max_resident_bytes: 16 * 1024 * 1024,
            max_pages: 64,
            pages_per_tick: 2,
            stream_center: [0.0; 3],
            gpu_meshing: false,
            visual_lod: false,
            lod_distance: 256.0,
            lod_split_pixels: 160.0,
            lod_merge_pixels: 120.0,
            max_fragments: 16,
            max_fragment_cells: 4096,
            anchor_y: 0,
            palette_density: Vec::new(),
            blocks: Vec::new(),
            noise: Vec::new(),
            biomes: Vec::new(),
            features: Vec::new(),
            landmarks: Vec::new(),
            render_distance: default_render_distance(),
            simulation_chunks: -1,
            detail_chunks: 0,
            member_pixels: 12,
            distant_chunks: default_distant_chunks(),
            pregen_distant: false,
            chunk_workers: default_chunk_workers(),
            lighting: false,
            texture_arrays: false,
            daylight: 1.0,
            colored_sun: false,
            sun_direction: [-0.4, -1.0, -0.3],
            ticks: true,
            random_tick_speed: 1,
            tick_budget: 2048,
        }
    }
}

impl Settings {
    fn identity(&self) -> Value {
        json!({"seed":self.seed,"min_cell":self.min_cell,"size":self.size,
            "voxel_size":self.voxel_size,"origin":self.origin,"preset":self.preset,
            "surface":self.surface,"world_file":self.world_file,"edits":self.edits,"streamed":self.streamed})
    }
}

#[derive(Deserialize, Serialize, Clone, Copy, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Surface {
    #[default]
    Cubes,
    Smooth,
}

pub struct World {
    pub grid: Grid,
    history: edit::History,
    stamp_outline: Option<edit::Outline>,
    lod_meshes: lod_mesh::Cache,
    lod_selector: lod_select::Selector,
    lod_publisher: lod_publish::Publisher,
    distant: lod_far::Far,
    trace: trace::Costs,
    visual_selector: lod_select::Selector,
    pub lod_generation: u64,
    pub palette: Palette,
    pub registry: registry::Registry,
    pub worldgen: worldgen::Worldgen,
    voxel: f32,
    pub origin: [f32; 3],
    pub shift: [i32; 3],
    solid: bool,
    surface: Surface,
    pub seed: i64,
    pub settings: Settings,
    preview: bool,
    dedicated: bool,
    autosave_blocked: bool,
    material_session: Option<[u8; 16]>,
    shared_save: bool,
    shared_restored: bool,
    carried: Option<assembly::material::carried::Store>,
    tank_save_due: bool,
    pub visible: BTreeSet<[i32; 3]>,
    centres: Vec<[i32; 3]>,
    invocation: Option<(i32, i32, usize)>,
    pub pending: BTreeSet<[i32; 3]>,
    /// Pending sections that only need some of their mesh tiles redrawn,
    /// as a bit mask (see `grid::Grid::take_dirty_tiles`). Every other
    /// pending section redraws whole.
    pub partial: BTreeMap<[i32; 3], u8>,
    relight: relight::Queue,
    coverage: coverage::Coverage,
    collision_ready: BTreeMap<[i32; 3], u64>,
    collision_needed: BTreeSet<[i32; 3]>,
    sweep_pages: BTreeMap<[i32; 3], u64>,
    sweep_limit: Option<&'static str>,
    stream_frame: u64,
    partial_mesh: Option<([i32; 3], usize, BTreeSet<String>)>,
    pending_fragments: BTreeMap<u64, (BTreeSet<[i32; 3]>, Value)>,
    centre: [i32; 3],
    serial: u64,
    fragments: BTreeMap<u64, fracture::Fragment>,
    next_fragment: u64,
    pub assemblies: BTreeMap<u64, assembly::Assembly>,
    hidden_bodies: BTreeSet<member_view::Body>,
    pub next_assembly: u64,
    pub joints: BTreeMap<u64, assembly::AssemblyJoint>,
    next_joint: u64,
    joint_status: BTreeMap<u64, Value>,
    /// The one seated pilot and its lease, when a seat is occupied.
    pilot: Option<pilot::ActivePilot>,
    next_lease: u64,
    /// Fixed simulation ticks seen by `hook.tick`, for input timeouts.
    pilot_tick: u64,
    /// GPU allocations by section, each with the mesh tile it draws.
    gpu_buffers: BTreeMap<[i32; 3], Vec<GpuBuffer>>,
    /// The mesh names each chunk has drawn, so a remesh can retire the ones
    /// it no longer makes.
    published: BTreeMap<[i32; 3], BTreeSet<String>>,
    /// Per-mesh-name collision shape revision; geometry edits bump it while
    /// cosmetic paint keeps it fixed so the host reuses the collider intact.
    tile_shape_revs: BTreeMap<String, u64>,
    tick_rules: ticks::TickRules,
    graph: Option<std::sync::Arc<graphgen::Graph>>,
    pub ticks: ticks::Ticks,
    pub entities: entities::Entities,
    /// Plugin events edits and ticks raised, sent with the next answer.
    events: Vec<Value>,
    /// The last block entity whose block went away, with what it held.
    last_removed: Value,
    pub sync: SectionSync,
    navigator: navigate::Navigator,
    regions: regions::Changes,
    /// The next cave masks sent start the host's over.
    pub cull_reset: bool,
}

/// Multiplayer section sync: what changed since a guest last heard.
#[derive(Default)]
pub struct SectionSync {
    /// Every edit since a driver last took them, ticks included, while set.
    pub journal: Option<Vec<[i32; 4]>>,
    /// Bumped whenever the world is regenerated or restored, which drops
    /// every section a guest holds.
    generation: u64,
    revision: u64,
    /// Each edited section and the revision it last changed in.
    sections: BTreeMap<[i32; 3], u64>,
    members: sync::Tracker,
    preset: String,
    restored: bool,
    /// A guest's copy: the generation it last laid the host's sections over.
    pub replica: Option<u64>,
}

impl SectionSync {
    fn restart(&mut self, preset: &str) {
        self.reset();
        self.restored = false;
        self.preset = preset.to_string();
    }

    pub fn reset(&mut self) {
        self.generation += 1;
        self.restored = true;
        self.sections.clear();
        self.members = sync::Tracker::default();
    }
}

fn check_edit_bounds(lo: [i32; 3], hi: [i32; 3]) -> Result<(), String> {
    let cells = (0..3)
        .map(|i| (i64::from(hi[i]) - i64::from(lo[i]) + 1).max(0))
        .fold(1i64, i64::saturating_mul);
    if cells > 262144 {
        return Err("one voxel brush may visit at most 262144 cells; split the region".into());
    }
    Ok(())
}

fn distance(a: [i32; 3], b: [i32; 3]) -> i64 {
    (0..3)
        .map(|i| {
            let d = i64::from(a[i]) - i64::from(b[i]);
            d * d
        })
        .sum()
}

fn validate_save_slot(slot: &str) -> Result<(), String> {
    if slot.is_empty()
        || slot.len() > 64
        || !slot
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(
            "a voxel save slot needs 1 to 64 letters, digits, underscores or hyphens".into(),
        );
    }
    Ok(())
}

fn save_key(slot: &str) -> Result<String, Error> {
    validate_save_slot(slot).map_err(Error::bad_argument)?;
    Ok(format!("voxel/{slot}.json"))
}

pub fn save_service(host: &Host, op: &str, args: &Value) -> Result<Value, Error> {
    let answer = host.call_json(op, args)?;
    if let Some(message) = answer["error"].as_str() {
        return Err(Error::new(message));
    }
    Ok(answer)
}

impl World {
    fn replace_fragments(
        &mut self,
        fragments: BTreeMap<u64, fracture::Fragment>,
    ) -> Result<Vec<Value>, Error> {
        let mut effects: Vec<_> = self
            .fragments
            .keys()
            .map(|id| json!({"effect":"remove_mesh","name":fracture::name(*id)}))
            .collect();
        for fragment in fragments.values() {
            effects.push(fragment.mesh(self)?);
        }
        self.next_fragment = fragments.keys().next_back().copied().unwrap_or(0) + 1;
        self.pending_fragments.clear();
        self.fragments = fragments;
        Ok(effects)
    }

    /// Where the LOD tree's cell 0, the world's lowest corner, sits.
    fn lod_origin(&self) -> [f32; 3] {
        let min = self.grid.min();
        [0, 1, 2].map(|a| self.origin[a] + min[a] as f32 * self.voxel)
    }

    /// The generator id of the world's `.blockgen` graph, if it has one: a
    /// save or a LAN host made with another graph would not match its land.
    /// Over Highlands land only a LAN guest has to match, as a save there
    /// keeps edits alone.
    fn worldgen_id(&self) -> Value {
        self.graph.as_ref().map_or(Value::Null, |graph| {
            format!("{:016x}", graph.generator_id()).into()
        })
    }

    /// The generator id a checkpoint is held to: none over Highlands land.
    fn saved_worldgen(&self) -> Value {
        if self.settings.preset == "infinite"
            && !self.graph.as_ref().is_some_and(|graph| graph.has_stamps())
        {
            return Value::Null;
        }
        self.worldgen_id()
    }

    /// Host drivers can wait for a committed tank or propagate the failure.
    pub fn try_checkpoint(&self) -> Result<Value, Error> {
        assembly::material::can_save(self)?;
        Ok(self.encode_checkpoint())
    }

    pub fn checkpoint(&self) -> Value {
        self.try_checkpoint()
            .unwrap_or_else(|why| json!({"error":why.to_string()}))
    }

    fn encode_checkpoint(&self) -> Value {
        let version = if self.ticks.has_spouts() {
            CHECKPOINT_VERSION_SPILL
        } else if self.assemblies.values().any(assembly::Assembly::traveling) {
            CHECKPOINT_VERSION_TRIP
        } else if self.grid.next_source_id() > 1 {
            CHECKPOINT_VERSION_SOURCES
        } else if self.registry.has_solids() || self.grid.has_forced_cubes() {
            CHECKPOINT_VERSION_SOLIDS
        } else if self.grid.has_paint_tints() {
            CHECKPOINT_VERSION_PAINT
        } else {
            CHECKPOINT_VERSION
        };
        let mut value = json!({"version":version,"settings":self.settings,"worldgen":self.saved_worldgen(),"active_seed":self.seed,"grid":self.grid.snapshot(),"fragments":self.fragments.values().collect::<Vec<_>>(),
            "assemblies":self.assemblies.values().collect::<Vec<_>>(),
            "joints":self.saved_joints(),
            "ticks":self.ticks,"entities":self.entities});
        let stamps = self.graph.as_ref().filter(|graph| graph.has_stamps());
        if self.next_lease > 1 || stamps.is_some() {
            if let Some(graph) = stamps {
                value["version"] = json!(CHECKPOINT_VERSION_STAMPS);
                value["stamps"] = json!(graph.stamp_files());
            } else {
                value["version"] = json!(CHECKPOINT_VERSION_LEASE);
            }
            value["payload_version"] = json!(version);
            value["next_ids"] = json!(NextIds::live(self));
            value["next_lease"] = json!(self.next_lease);
        } else if let Some(ids) = NextIds::retired(self) {
            value["version"] = json!(CHECKPOINT_VERSION_IDS);
            value["payload_version"] = json!(version);
            value["next_ids"] = json!(ids);
        }
        if version >= CHECKPOINT_VERSION_SOLIDS {
            value["solids"] = self.registry.solid_dictionary();
        }
        if version >= CHECKPOINT_VERSION_SOURCES {
            value["grid"]["next_source"] = json!(self.grid.next_source_id());
        }
        if self.assemblies.values().any(|body| body.tank.is_some()) {
            value["carrier_version"] = value["version"].clone();
            value["version"] = json!(CHECKPOINT_VERSION_TANK);
            value["carriers"] = assembly::material::manifest(&self.assemblies);
        }
        value.sort_all_objects();
        value
    }

    fn autosave(&self, host: &Host) -> Result<(), Error> {
        if self.autosave_blocked {
            return Err(Error::new(
                "The active slot failed to load: reopen a compatible save or explicitly save to a different slot",
            ));
        }
        self.save(host, &self.settings.save_slot)
    }

    fn save(&self, host: &Host, slot: &str) -> Result<(), Error> {
        if self.preview {
            return Err(Error::new("player saves are unavailable in preview"));
        }
        save_service(
            host,
            "save.write",
            &json!({"key":save_key(slot)?, "text":self.try_checkpoint()?.to_string()}),
        )?;
        Ok(())
    }
}

/// Grid, fragments, active seed, pending ticks and block entities, then
/// assemblies and their joint graph.
type Checkpoint = (
    Grid,
    BTreeMap<u64, fracture::Fragment>,
    i64,
    (ticks::Ticks, entities::Entities),
    BTreeMap<u64, assembly::Assembly>,
    BTreeMap<u64, assembly::AssemblyJoint>,
);

pub fn decode_checkpoint(world: &World, value: Value) -> Result<Checkpoint, Error> {
    parse_checkpoint(world, value).map(|save| save.data)
}

fn decode_fragments(
    world: &World,
    value: &Value,
    check_mesh: bool,
) -> Result<BTreeMap<u64, fracture::Fragment>, Error> {
    let fragments: Vec<fracture::Fragment> =
        serde_json_from(value.get("fragments").cloned().unwrap_or(json!([])))
            .map_err(Error::new)?;
    if fragments.len() > world.settings.max_fragments {
        return Err(Error::new("voxel checkpoint exceeds fragment budget"));
    }
    let mut table = BTreeMap::new();
    for mut fragment in fragments {
        if fragment.grid.generator.is_some()
            || fragment.grid.min != [0; 3]
            || !fragment.grid.sources.is_empty()
            || fragment.grid.next_source != 1
            || fragment
                .rotation
                .iter()
                .chain(&fragment.origin)
                .chain(&fragment.velocity)
                .chain(&fragment.angular_velocity)
                .any(|x| !x.is_finite())
            || (fragment.rotation.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() > 0.001
            || fragment.id == 0
            || fragment.id >= fracture::ID_LIMIT
            || !(1..=assembly::MAX_ID).contains(&fragment.shape_revision)
            || table.contains_key(&fragment.id)
            || fragment.grid.size.iter().any(|s| *s > 128)
        {
            return Err(Error::new("invalid checkpoint fragment"));
        }
        let fragment_grid = Grid::restore_for(fragment.grid.clone(), world).map_err(Error::new)?;
        if !(1..=world.settings.max_fragment_cells as u64).contains(&fragment_grid.solid_count()) {
            return Err(Error::new("checkpoint fragment cell budget exceeded"));
        }
        fragment.grid = fragment_grid.snapshot();
        if check_mesh {
            fragment.mesh(world)?;
        }
        table.insert(fragment.id, fragment);
    }
    Ok(table)
}

fn parse_checkpoint(world: &World, value: Value) -> Result<Restored, Error> {
    let format = value["version"].as_u64().unwrap_or(0);
    let carries = format == CHECKPOINT_VERSION_TANK;
    let format = match (carries, value.get("carrier_version")) {
        (true, Some(v)) => v
            .as_u64()
            .filter(|n| (CHECKPOINT_VERSION..=CHECKPOINT_VERSION_STAMPS).contains(n))
            .unwrap_or(0),
        (false, None) => format,
        _ => 0,
    };
    let version = match (format, value.get("payload_version")) {
        (CHECKPOINT_VERSION_IDS..=CHECKPOINT_VERSION_STAMPS, Some(v)) => v.as_u64().unwrap_or(0),
        (n, None) => n,
        _ => 0,
    };
    if !(CHECKPOINT_VERSION..=CHECKPOINT_VERSION_SPILL).contains(&version) {
        return Err(Error::new(
            "Unsupported voxel checkpoint version: open it with a compatible VOXEL release",
        ));
    }
    let modern = version >= CHECKPOINT_VERSION_SOLIDS;
    if modern != value.get("solids").is_some() {
        return Err(Error::new(
            "Checkpoint solid metadata is incomplete: restore a compatible save",
        ));
    }
    world
        .registry
        .check_solids(&value["solids"])
        .map_err(Error::new)?;
    let settings: Settings = serde_json_from(value["settings"].clone()).map_err(Error::new)?;
    if settings.identity() != world.settings.identity()
        || (carries || world.shared_save)
            && (settings.palette_density != world.settings.palette_density
                || settings.blocks != world.settings.blocks)
    {
        return Err(Error::new(
            "voxel checkpoint belongs to different world settings",
        ));
    }
    let saved;
    let layouts = if settings.blocks != world.settings.blocks {
        if settings.blocks.len() > MAX_BLOCK_LINES {
            return Err(Error::new(
                "Too many saved blocks: restore a smaller palette",
            ));
        }
        saved = registry::Registry::parse(&settings.blocks).map_err(Error::new)?;
        world.registry.check_bindings(&saved).map_err(Error::new)?;
        &saved
    } else {
        &world.registry
    };
    let graph = world.restored_graph(format, &value)?;
    let snapshot: grid::Snapshot = serde_json_from(value["grid"].clone()).map_err(Error::new)?;
    if snapshot.size != world.grid.size()
        || snapshot.min != world.grid.min()
        || snapshot.generator.is_some() != world.settings.streamed
    {
        return Err(Error::new("voxel checkpoint bounds or storage mode differ"));
    }
    let seed = match value.get("active_seed") {
        None => snapshot
            .generator
            .as_ref()
            .map_or(settings.seed, |(_, s)| *s),
        Some(v) => v
            .as_i64()
            .ok_or_else(|| Error::new("Invalid active seed: restore the saved whole number"))?,
    };
    if let Some((preset, generated)) = &snapshot.generator
        && (*generated != seed
            || (preset == "graph" && world.graph.is_none())
            || (snapshot.min != [0; 3] && !matches!(preset.as_str(), "graph" | "empty"))
            || (preset == "infinite"
                && (settings.noise != world.settings.noise
                    || settings.biomes != world.settings.biomes
                    || settings.features != world.settings.features
                    || settings.landmarks != world.settings.landmarks
                    || settings.packed_terrain != world.settings.packed_terrain)))
    {
        return Err(Error::new(
            "Incompatible voxel generator: restore the saved terrain settings and seed",
        ));
    }
    let generated = if format == CHECKPOINT_VERSION_STAMPS {
        match snapshot
            .generator
            .as_ref()
            .map(|(preset, _)| preset.as_str())
        {
            Some("infinite") if seed != settings.seed => graph
                .as_ref()
                .map(|g| g.reseeded(seed, &|name| world.registry.state_id(name)))
                .transpose()
                .map_err(Error::new)?
                .map(std::sync::Arc::new),
            Some("infinite" | "graph") => graph.clone(),
            _ => None,
        }
    } else {
        None
    };
    let grid = Grid::restore_generated(snapshot, world, generated).map_err(Error::new)?;
    if (version >= CHECKPOINT_VERSION_SOURCES && value["grid"]["next_source"].as_u64().is_none())
        || (version <= CHECKPOINT_VERSION_SOURCES
            && (version == CHECKPOINT_VERSION_SOURCES) != (grid.next_source_id() > 1))
    {
        return Err(Error::new(
            "Checkpoint source IDs are incomplete: restore a compatible save",
        ));
    }
    if version < CHECKPOINT_VERSION_PAINT && grid.has_paint_tints() {
        return Err(Error::new(
            "Missing paint version: restore a checkpoint that supports paint",
        ));
    }
    if !modern && grid.has_forced_cubes() {
        return Err(Error::new(
            "Unversioned cube overrides: restore a compatible save",
        ));
    }
    let table = decode_fragments(world, &value, true)?;
    let ticks: ticks::Ticks =
        serde_json_from(value.get("ticks").cloned().unwrap_or(json!({}))).map_err(Error::new)?;
    ticks.check(&grid).map_err(Error::new)?;
    if (version == CHECKPOINT_VERSION_SPILL) != ticks.has_spouts() {
        return Err(Error::new(
            "Missing or unexpected outlets: restore the matching water checkpoint",
        ));
    }
    ticks
        .check_spouts(&world.tick_rules, &grid)
        .map_err(Error::new)?;
    let entities: entities::Entities = serde_json_from(
        value
            .get("entities")
            .cloned()
            .unwrap_or(json!({"by_cell":[]})),
    )
    .map_err(Error::new)?;
    entities.check(layouts, &grid).map_err(Error::new)?;
    let assemblies = assembly::decode_members(world, &value, true, layouts)?;
    if carries != assemblies.values().any(|body| body.tank.is_some())
        || carries != value.get("carriers").is_some()
        || carries && value["carriers"] != assembly::material::manifest(&assemblies)
    {
        return Err(Error::new(
            "Tank metadata is incomplete: restore a matching checkpoint",
        ));
    }
    if version <= CHECKPOINT_VERSION_TRIP
        && (version == CHECKPOINT_VERSION_TRIP)
            != assemblies.values().any(assembly::Assembly::traveling)
    {
        return Err(Error::new(
            "Checkpoint trip metadata is incomplete: restore a matching save",
        ));
    }
    let (joints, _) = assembly::decode_joints(&assemblies, &value)?;
    Restored::check(
        (grid, table, seed, (ticks, entities), assemblies, joints),
        graph,
        format,
        &value,
    )
}

fn read_checkpoint(host: &Host, world: &World, slot: &str) -> Result<Option<Restored>, Error> {
    let answer = save_service(
        host,
        "save.read",
        &json!({"key":save_key(slot)?, "as":"text"}),
    )?;
    match answer["found"].as_bool() {
        Some(false) => return Ok(None),
        Some(true) => {}
        None => {
            return Err(Error::new(
                "Invalid save response: check the storage service",
            ));
        }
    }
    let value = blockloom_plugin_sdk::serde_json::from_str(
        answer["text"]
            .as_str()
            .ok_or_else(|| Error::new("invalid voxel save text"))?,
    )
    .map_err(|e| Error::new(e.to_string()))?;
    parse_checkpoint(world, value).map(Some)
}

// FNV-1a is stable across builds and platforms.
fn data_revision(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn round(v: f32) -> f64 {
    (f64::from(v) * 1e5).round() / 1e5
}

fn chunk_name(chunk: [i32; 3], glow: Option<crate::grid::Block>, texture: Option<&str>) -> String {
    let [x, y, z] = chunk;
    let mut name = match glow {
        None => format!("chunk/{x}/{y}/{z}"),
        Some(material) => format!("chunk/{x}/{y}/{z}/glow{material}"),
    };
    if let Some(path) = texture {
        // Stable and unique per texture path: the file stem plus a hash
        // of the full path, so two textures never share a mesh name.
        let stem = path
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .split('.')
            .next()
            .unwrap_or("tex");
        let clean: String = stem
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .take(32)
            .collect();
        let mut hash = 0u64;
        for b in path.bytes() {
            hash = hash.wrapping_mul(31).wrapping_add(b as u64);
        }
        name.push_str(&format!("/tex{clean}{hash:08x}"));
    }
    name
}

impl World {
    pub fn new(settings: &Settings) -> Result<World, String> {
        let mut size = [0i32; 3];
        for (axis, cells) in settings.size.iter().enumerate() {
            let limit = if settings.streamed { 1048576.0 } else { 1024.0 };
            if !(1.0..=limit).contains(cells) {
                return Err(format!(
                    "the world's size must be 1 to 1024 cells, not {cells}"
                ));
            }
            size[axis] = *cells as i32;
        }
        let grid = Grid::new(size);
        let total: i64 = grid.size().iter().map(|&s| i64::from(s)).product();
        if !settings.streamed && total > MAX_CELLS {
            return Err(format!(
                "a {}x{}x{} world holds {total} cells, at most {MAX_CELLS}",
                grid.size()[0],
                grid.size()[1],
                grid.size()[2]
            ));
        }
        if !(0.05..=64.0).contains(&settings.voxel_size) {
            return Err("the voxel size must be 0.05 to 64".to_string());
        }
        if !(0..=64).contains(&settings.stream_radius)
            || !(0..=8).contains(&settings.vertical_radius)
            || !(grid::SECTION_CELLS..=16777216).contains(&settings.max_resident_bytes)
            || !(1..=2048).contains(&settings.max_pages)
            || !(1..=64).contains(&settings.pages_per_tick)
            || !(1..=8).contains(&settings.chunk_workers)
            || settings
                .origin
                .iter()
                .chain(&settings.stream_center)
                .any(|v| !v.is_finite() || v.abs() > 1e9)
        {
            return Err("invalid voxel residency settings".into());
        }
        if settings.max_fragments > 128
            || !(1..=4096).contains(&settings.max_fragment_cells)
            || settings.palette_density.len() > 255
            || settings
                .palette_density
                .iter()
                .any(|v| !v.is_finite() || *v <= 0.0 || *v > 100000.0)
        {
            return Err("invalid voxel fracture budgets or density".into());
        }
        if settings.lighting_texels > 256 {
            return Err("Invalid face lighting resolution: use 0 to 256 texels".into());
        }
        if !settings.lod_distance.is_finite()
            || !(0.001..=1e9).contains(&settings.lod_distance)
            || !settings.lod_split_pixels.is_finite()
            || !settings.lod_merge_pixels.is_finite()
            || settings.lod_merge_pixels <= 0.0
            || settings.lod_split_pixels <= settings.lod_merge_pixels
            || settings.lod_split_pixels > 1e9
        {
            return Err("invalid visual LOD distance or hysteresis".into());
        }
        validate_save_slot(&settings.save_slot)?;
        if !(0..=256).contains(&settings.member_pixels) {
            return Err("Invalid moving body threshold: use 0 to 256 pixels".into());
        }
        worldgen::stream_radius_for(settings.render_distance)?;
        distances::validate(
            settings,
            settings.simulation_chunks,
            settings.detail_chunks,
            settings.distant_chunks,
        )?;
        if settings.blocks.len() > MAX_BLOCK_LINES {
            return Err(format!(
                "a world holds at most {MAX_BLOCK_LINES} block definitions"
            ));
        }
        if settings.noise.len() > 16 || settings.biomes.len() > 32 || settings.features.len() > 64 {
            return Err("too many noise, biome or feature lines".into());
        }
        let registry = registry::Registry::parse(&settings.blocks)?;
        if (settings.surface != Surface::Cubes || settings.packed_terrain)
            && registry.defs().any(|def| def.texture_variation.is_some())
        {
            return Err(
                "Texture variation requires tiled faces: choose cubes and disable packed_terrain"
                    .into(),
            );
        }
        if registry.has_solids() && settings.surface != Surface::Cubes {
            return Err(
                "Data-defined solids require cubic terrain: choose cubes for the world surface"
                    .into(),
            );
        }
        let mut tick_rules = ticks::TickRules::new(&registry)?;
        tick_rules.seek_drops = settings.water_seeks_drops;
        if settings.random_tick_speed > 64 || !(1..=65536).contains(&settings.tick_budget) {
            return Err("random_tick_speed is 0 to 64 and tick_budget 1 to 65536".into());
        }
        let mut worldgen = worldgen::Worldgen::parse(
            &settings.noise,
            &settings.biomes,
            &settings.features,
            &settings.landmarks,
        )?;
        // Existing projects can use "foothills" as an ordinary noise layer name.
        worldgen.allow_highlands = settings.packed_terrain;
        if !settings.landmarks.is_empty() && !worldgen.highlands() {
            return Err(
                "landmarks need Highlands land: turn packed_terrain on and name the first noise layer foothills"
                    .into(),
            );
        }
        for biome in &worldgen.biomes {
            for name in [&biome.surface, &biome.subsurface] {
                if registry.id_of(name).is_none() {
                    return Err(format!("biome {} names unknown block {name}", biome.name));
                }
            }
        }
        for feature in &worldgen.features {
            if registry.id_of(&feature.material).is_none() {
                return Err(format!(
                    "feature {} names unknown block {}",
                    feature.kind, feature.material
                ));
            }
        }
        if settings.preset == "infinite" && !settings.streamed {
            return Err(
                "the infinite preset streams pages near the player; turn streamed on".into(),
            );
        }
        let min = settings.min_cell.map(|m| m as i32);
        if (0..3).any(|a| {
            f64::from(min[a]) != settings.min_cell[a]
                || min[a] % SECTION != 0
                || min[a].unsigned_abs() > grid::MAX_MIN as u32
        }) {
            return Err(format!(
                "min_cell must be multiples of {SECTION} within {} of 0, not {:?}",
                grid::MAX_MIN,
                settings.min_cell
            ));
        }
        if min != [0; 3] && !["graph", "empty"].contains(&settings.preset.as_str()) {
            return Err(format!(
                "the {} preset starts at cell 0; min_cell moves graph and empty worlds",
                settings.preset
            ));
        }
        let mut grid = Grid::with_bounds(min, size);
        if settings.preset == "infinite" {
            grid.stream(&settings.preset, settings.seed);
        }
        // Registry block colors ride the palette by id, so the mesher
        // draws custom blocks with no format change. Colors extend to cover
        // every registered id (blanks fall back to the defaults); emission
        // is only ever appended to, since a 0.0 would override a built-in
        // glow like the lantern's.
        let mut colors = settings.palette_colors.clone();
        let mut emission = settings.palette_emission.clone();
        let top = registry.ids().into_iter().max().unwrap_or(0) as usize;
        if colors.len() < top {
            colors.resize(top, String::new());
        }
        for id in registry.ids() {
            if let Some(def) = registry.get(id) {
                let at = id as usize - 1;
                if !def.color.is_empty() {
                    if colors.len() <= at {
                        colors.resize(at + 1, String::new());
                    }
                    if colors[at].is_empty() {
                        colors[at] = def.color.clone();
                    }
                }
                if def.emission > 0.0 {
                    if emission.len() <= at {
                        emission.resize(at + 1, 0.0);
                    }
                    if emission[at] == 0.0 {
                        emission[at] = def.emission;
                    }
                }
            }
        }
        let mut world = World {
            grid,
            history: Default::default(),
            stamp_outline: None,
            lod_meshes: lod_mesh::Cache::default(),
            lod_selector: lod_select::Selector::default(),
            lod_publisher: lod_publish::Publisher::default(),
            distant: lod_far::Far::default(),
            trace: trace::Costs::default(),
            visual_selector: lod_select::Selector::default(),
            lod_generation: 0,
            palette: Palette::new(&colors, &emission)?,
            registry,
            worldgen,
            voxel: settings.voxel_size as f32,
            shift: [0; 3],
            origin: settings.origin.map(|v| v as f32),
            solid: settings.solid,
            surface: settings.surface,
            seed: settings.seed,
            published: BTreeMap::new(),
            tile_shape_revs: BTreeMap::new(),
            tick_rules,
            graph: None,
            ticks: ticks::Ticks::default(),
            entities: entities::Entities::default(),
            events: Vec::new(),
            last_removed: Value::Null,
            settings: settings.clone(),
            preview: false,
            dedicated: false,
            autosave_blocked: false,
            material_session: None,
            shared_save: false,
            shared_restored: false,
            carried: None,
            tank_save_due: false,
            serial: 0,
            fragments: BTreeMap::new(),
            next_fragment: 1,
            assemblies: BTreeMap::new(),
            hidden_bodies: BTreeSet::new(),
            next_assembly: 1,
            joints: BTreeMap::new(),
            next_joint: 1,
            joint_status: BTreeMap::new(),
            pilot: None,
            next_lease: 1,
            pilot_tick: 0,
            gpu_buffers: BTreeMap::new(),
            visible: BTreeSet::new(),
            centres: Vec::new(),
            invocation: None,
            pending: BTreeSet::new(),
            partial: BTreeMap::new(),
            relight: Default::default(),
            sync: SectionSync::default(),
            navigator: navigate::Navigator::default(),
            regions: Default::default(),
            cull_reset: true,
            coverage: coverage::Coverage::default(),
            collision_ready: BTreeMap::new(),
            collision_needed: BTreeSet::new(),
            sweep_pages: BTreeMap::new(),
            sweep_limit: None,
            stream_frame: 0,
            partial_mesh: None,
            pending_fragments: BTreeMap::new(),
            centre: settings
                .stream_center
                .map(|v| (v.floor() as i32).div_euclid(SECTION)),
        };
        world.attach_blocks();
        if settings.preset == "infinite" {
            world.attach_worldgen();
        }
        Ok(world)
    }

    /// Hands the grid the shapes the registry's block models give.
    pub fn attach_blocks(&mut self) {
        let shapes: BTreeMap<_, _> = self
            .registry
            .ids()
            .into_iter()
            .filter_map(|id| match &self.registry.get(id)?.model {
                registry::BlockModel::Shape(shape) if *shape != Shape::Cube => Some((id, *shape)),
                registry::BlockModel::Solid(binding) => Some((id, Shape::Defined(binding.facing))),
                _ => None,
            })
            .collect();
        self.grid.set_models(shapes, self.registry.models());
        let passable: BTreeSet<_> = self
            .registry
            .defs()
            .filter(|d| !d.collide)
            .map(|d| d.id)
            .collect();
        self.grid.set_passable(std::sync::Arc::new(passable));
        self.entities.attach(&self.registry);
    }

    /// After an edit of the box: wakes ticks there and drops entities whose
    /// block went away, raising `entity_broken` for each.
    pub fn touch(&mut self, lo: [i32; 3], hi: [i32; 3]) {
        let (lo, hi) = (
            [0, 1, 2].map(|a| lo[a].min(hi[a])),
            [0, 1, 2].map(|a| lo[a].max(hi[a])),
        );
        if let Some(edits) = &mut self.sync.journal
            && let Some((lo, hi)) = self.grid.clip_box(lo, hi)
        {
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        edits.push([x, y, z, i32::from(self.grid.get([x, y, z]))]);
                    }
                }
            }
        }
        self.ticks.touch(&self.tick_rules, &self.grid, lo, hi);
        if self.entities.len() == 0 {
            return;
        }
        let grid = &self.grid;
        for (cell, entity) in self.entities.reconcile(lo, hi, |c| grid.get(c)) {
            let [x, y, z] = cell;
            self.events
                .push(json!({"effect":"event","name":"entity_broken",
                "args":[entity.kind, x, y, z, entity.contents()]}));
            self.last_removed = json!({"cell":cell,"kind":entity.kind,"items":entity.items,
                "data":entity.data,"contents":entity.contents()});
        }
    }

    /// One fixed step of block ticks.
    fn tick(&mut self) -> Vec<Value> {
        // A guest's copy follows the host's ticks through sync instead.
        if !self.settings.ticks || self.tick_rules.is_idle() || self.sync.replica.is_some() {
            return Vec::new();
        }
        let sections: Vec<[i32; 3]> = if self.settings.random_tick_speed == 0 {
            Vec::new()
        } else if self.settings.streamed {
            self.visible.iter().copied().collect()
        } else {
            self.grid
                .section_addresses()
                .filter(|c| self.grid.section(*c).is_some())
                .collect()
        };
        let stepped = self.ticks.step(
            &self.tick_rules,
            &mut self.grid,
            worldgen::seed32(self.seed),
            &sections,
            self.settings.random_tick_speed,
            self.settings.tick_budget,
        );
        if !stepped.cells.is_empty() {
            let mut relight = self.settings.lighting;
            if relight {
                let rules = light::LightRules::new(&self.registry, &self.palette);
                let filter = |id| self.registry.get(id).and_then(|def| def.transmit);
                relight = stepped
                    .cells
                    .iter()
                    .zip(&stepped.before)
                    .any(|(c, (old, shape))| {
                        let new = self.grid.get(*c);
                        !rules.same_light(*old, new)
                            || (self.settings.colored_sun && filter(*old) != filter(new))
                            || *shape != self.grid.shape_at(*c)
                    });
            }
            self.collect_changes(relight);
        }
        for cell in &stepped.cells {
            self.touch(*cell, *cell);
        }
        let mut effects = std::mem::take(&mut self.events);
        // Streaming owns the page budget, even on a frame with several fixed steps.
        if !stepped.cells.is_empty() && !self.settings.streamed {
            effects.extend(self.flush());
        }
        effects
    }

    pub fn reset_lod_meshes(&mut self) {
        self.history = Default::default();
        self.navigator = Default::default();
        self.regions.reset();
        self.relight = Default::default();
        self.partial_mesh = None;
        self.coverage.reset();
        self.sweep_pages.clear();
        self.collision_needed.clear();
        self.sweep_limit = None;
        self.invocation = None;
        self.lod_meshes = lod_mesh::Cache::default();
        self.lod_selector = lod_select::Selector::default();
        self.lod_publisher.reset_jobs();
        self.visual_selector = lod_select::Selector::default();
        self.lod_generation = self.lod_generation.wrapping_add(1);
    }

    /// Hand the grid its infinite config plus registry names, so sampling
    /// and page fills agree on every block id.
    fn attach_worldgen(&mut self) {
        self.grid.set_worldgen(self.worldgen.clone());
        let ids = self
            .registry
            .ids()
            .into_iter()
            .filter_map(|id| self.registry.get(id).map(|def| (def.name.clone(), id)))
            .collect();
        self.grid.set_block_ids(ids);
    }

    /// Hands a streamed grid what its preset samples from.
    pub fn attach_generator(&mut self) {
        if let Some(preset) = self.grid.active_preset() {
            self.sync.preset = preset.to_owned();
        }
        match self.sync.preset.as_str() {
            "infinite" => {
                self.attach_worldgen();
                self.attach_graph_above();
            }
            "graph" => {
                if let Some(graph) = &self.graph {
                    self.grid.set_graph(graph.clone());
                }
            }
            _ => {}
        }
    }

    /// Hands the grid the graph above Highlands land, grown from the seed
    /// the grid generates with.
    fn attach_graph_above(&mut self) {
        let (Some(graph), Some(seed)) = (&self.graph, self.grid.seed()) else {
            return;
        };
        let registry = &self.registry;
        let grown = if seed == self.settings.seed {
            Ok(graph.clone())
        } else {
            graph
                .reseeded(seed, &|name| registry.state_id(name))
                .map(std::sync::Arc::new)
        };
        // Another seed can't break a graph that compiled.
        if let Ok(grown) = grown {
            self.grid.set_graph(grown);
        }
    }

    /// Compiles a `.blockgen` against this world's blocks.
    fn compile_graph(
        &self,
        text: &str,
        seed: i64,
        prefabs: &graphgen::prefab::Prefabs,
    ) -> Result<graphgen::Graph, String> {
        let registry = &self.registry;
        for (path, prefab) in prefabs {
            if prefab.highest() >= self.palette.len() {
                return Err(format!(
                    "prefab {path} holds block {}, which this world doesn't have: add the block or save the prefab again",
                    prefab.highest()
                ));
            }
        }
        graphgen::parse_with(text, seed, &|name| registry.state_id(name), prefabs)
    }

    /// Loads the graph the world generates from, with the prefabs it names.
    pub fn load_graph(
        &mut self,
        text: &str,
        seed: i64,
        prefabs: &graphgen::prefab::Prefabs,
    ) -> Result<(), String> {
        if self.settings.preset == "infinite" && !self.worldgen.highlands() {
            return Err(
                "an infinite world takes a graph only above Highlands land: use the graph preset"
                    .into(),
            );
        }
        let graph = self.compile_graph(text, seed, prefabs)?;
        // Say now what would stop a page, not as a hole in the world later.
        let (lo, _) = self.grid.section_bounds();
        graph
            .page(worldgen::seed32(seed), lo)
            .map_err(|e| format!("the graph can't make pages: {e}"))?;
        self.graph = Some(std::sync::Arc::new(graph));
        Ok(())
    }

    pub fn generate(&mut self, preset: &str, seed: i64) -> Result<(), String> {
        self.cull_reset = true;
        if !terrain::PRESETS.contains(&preset) {
            return Err(format!(
                "no terrain preset called {preset} (try {})",
                terrain::PRESETS.join(", ")
            ));
        }
        if preset == "infinite" && !self.settings.streamed {
            return Err(
                "the infinite preset streams pages near the player; turn streamed on".into(),
            );
        }
        if preset == "graph" && self.graph.is_none() {
            return Err("the graph preset needs a worldgen_file (.blockgen)".into());
        }
        if self.grid.min() != [0; 3] && !["graph", "empty"].contains(&preset) {
            return Err(format!(
                "the {preset} preset starts at cell 0; this world's min_cell is {:?}",
                self.grid.min()
            ));
        }
        self.reset_lod_meshes();
        if self.settings.streamed {
            self.grid.stream(preset, seed);
            if preset == "infinite" {
                self.attach_worldgen();
                self.attach_graph_above();
            } else if let Some(graph) = self.graph.clone().filter(|_| preset == "graph") {
                self.grid.set_graph(graph);
            }
            self.pending.extend(&self.visible);
            self.partial.clear();
        } else if let Some(graph) = self.graph.clone().filter(|_| preset == "graph") {
            // The same cubic pages a streamed world loads, so both agree.
            self.grid.clear();
            let s = worldgen::seed32(seed);
            for chunk in self.grid.section_addresses().collect::<Vec<_>>() {
                let page = graph.page(s, chunk)?;
                let lo = chunk.map(|c| c * SECTION);
                for (i, block) in page.blocks.iter().enumerate() {
                    if *block != 0 {
                        let i = i as i32;
                        let cell = [
                            lo[0] + i % SECTION,
                            lo[1] + i / SECTION % SECTION,
                            lo[2] + i / (SECTION * SECTION),
                        ];
                        self.grid.set(cell, *block);
                    }
                }
            }
        } else {
            terrain::generate(&mut self.grid, preset, seed)?;
        }
        self.seed = seed;
        if !self.settings.streamed {
            self.grid.mark_all_dirty();
        }
        // Generation alone is the same on every machine; only edits are synced.
        self.grid.take_edited();
        self.sync.restart(preset);
        Ok(())
    }

    fn invoker_section(&self, point: [f64; 3]) -> [i32; 3] {
        let mut cell = [0, 1, 2].map(|a| {
            ((point[a] - f64::from(self.origin[a])) / f64::from(self.voxel)).floor() as i32
                + self.shift[a]
        });
        if !self.grid.endless() && self.grid.procedural_infinite() {
            // Load the ground first when an authored spawn is below the surface.
            if let Some(height) = self.grid.height_at(cell[0], cell[2]) {
                cell[1] = cell[1].max(height);
            }
        }
        cell.map(|c| c.div_euclid(SECTION))
    }

    #[cfg(test)]
    fn collision_region_ready(&mut self, lo: [f64; 3], hi: [f64; 3]) -> bool {
        self.check_collision(lo, hi, |_| None)
    }

    fn check_collision(
        &mut self,
        lo: [f64; 3],
        hi: [f64; 3],
        mut check: impl FnMut(&Value) -> Option<Value>,
    ) -> bool {
        self.sweep_limit = None;
        if !self.settings.streamed || !self.solid {
            return true;
        }
        if lo.iter().chain(&hi).any(|n| !n.is_finite()) {
            return false;
        }
        let (first, last) = self.grid.section_bounds();
        let bounds = |point: [f64; 3]| {
            [0, 1, 2].map(|a| {
                ((point[a] - f64::from(self.origin[a])) / f64::from(self.voxel)).floor() as i32
            })
        };
        let a = bounds(lo);
        let b = bounds(hi);
        let sweep = (
            [0, 1, 2].map(|i| a[i].min(b[i])),
            [0, 1, 2].map(|i| a[i].max(b[i])),
        );
        let lo = [0, 1, 2].map(|i| sweep.0[i].div_euclid(SECTION).max(first[i]));
        let hi = [0, 1, 2].map(|i| sweep.1[i].div_euclid(SECTION).min(last[i] - 1));
        let count: i64 = (0..3)
            .map(|i| i64::from((hi[i] - lo[i] + 1).max(0)))
            .product();
        if count > 64 {
            self.sweep_limit = Some("Movement crosses over 64 sections: shorten the movement step");
            return false;
        }
        let capacity = self.settings.page_capacity();
        if count > capacity as i64 {
            self.sweep_limit = Some(distances::MORE_PAGES);
            return false;
        }
        let mut ready = true;
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    let page = [x, y, z];
                    if !self.reserve_sweep(page, capacity) {
                        ready = false;
                        continue;
                    }
                    let installed = if self.coverage.epoch != 0 {
                        self.coverage.covers(page, sweep, &mut check)
                    } else {
                        // Older hosts have no fixed-step readback.
                        !self.pending.contains(&page)
                            && self
                                .collision_ready
                                .get(&page)
                                .is_some_and(|frame| self.stream_frame.saturating_sub(*frame) >= 2)
                    };
                    if !installed || !self.visible.contains(&page) {
                        self.collision_needed.insert(page);
                        if !self.visible.contains(&page) {
                            self.invocation = None;
                            if self.visible.len() < capacity {
                                self.visible.insert(page);
                                self.pending.insert(page);
                            }
                        }
                        ready = false;
                    }
                }
            }
        }
        ready
    }

    fn set_render_distance(&mut self, distance: i32) -> Vec<Value> {
        self.settings.render_distance = distance;
        self.refresh_viewers()
    }

    fn refresh_viewers(&mut self) -> Vec<Value> {
        // Collision requests can invalidate the selection without moving any viewers.
        let centres = self.centres.clone();
        if centres.is_empty() {
            self.invoke(&[self.centre])
        } else {
            self.invoke(&centres)
        }
    }

    fn invoke(&mut self, centres: &[[i32; 3]]) -> Vec<Value> {
        if !self.settings.streamed {
            return Vec::new();
        }
        let (first, last) = self.grid.section_bounds();
        let radius = self.settings.simulation_radius();
        let capacity = self.settings.page_capacity();
        self.expire_sweeps();
        let request = (radius, self.settings.vertical_radius, capacity);
        if self.invocation == Some(request) && self.centres == centres {
            return Vec::new();
        }
        self.invocation = Some(request);
        self.centres.clear();
        self.centres.extend_from_slice(centres);
        let mut candidates = BTreeSet::new();
        for &centre in centres {
            for z in -radius..=radius {
                for y in -self.settings.vertical_radius..=self.settings.vertical_radius {
                    for x in -radius..=radius {
                        let page = [centre[0] + x, centre[1] + y, centre[2] + z];
                        if (0..3).all(|a| page[a] >= first[a] && page[a] < last[a]) {
                            candidates.insert(page);
                        }
                    }
                }
            }
        }
        candidates.extend(self.sweep_pages.keys().copied());
        let mut candidates: Vec<_> = candidates.into_iter().collect();
        candidates.sort_by_cached_key(|c| {
            // Compare both distances to the same viewer, including on stacked floors.
            let nearest = centres
                .iter()
                .map(|at| {
                    let dx = i64::from(c[0] - at[0]);
                    let dz = i64::from(c[2] - at[2]);
                    (dx * dx + dz * dz, (c[1] - at[1]).abs())
                })
                .min();
            (!self.sweep_pages.contains_key(c), nearest, *c)
        });
        candidates.truncate(capacity);
        let next: BTreeSet<_> = candidates.into_iter().collect();
        for chunk in next.difference(&self.visible) {
            self.pending.insert(*chunk);
            self.partial.remove(chunk);
        }
        let mut effects = Vec::new();
        for gone in self.visible.difference(&next) {
            self.coverage.evict(*gone);
            self.regions.evict(*gone);
            self.relight.evict(*gone, self.mesh_width());
            if !self.distant.highlands {
                self.distant.dirty(*gone);
            }
            for (_, buffer, _) in self.gpu_buffers.remove(gone).unwrap_or_default() {
                if let Some(buffer) = buffer {
                    effects.push(blockloom_plugin_sdk::gpu::free(&buffer));
                }
            }
            let names = self.published.remove(gone).unwrap_or_default();
            if self.distant.handoffs && !names.is_empty() {
                let visible = self.distant.in_view(self, *gone);
                self.distant.demote(*gone, visible, &names, &mut effects);
            }
            for name in names {
                if self.coverage.epoch != 0 {
                    self.tile_shape_revs.remove(&name);
                }
                effects.push(json!({"effect":"remove_mesh","name":name}));
            }
            if self.surface == Surface::Cubes {
                let forget = self.cull_tiles(*gone).collect::<Vec<_>>();
                effects.push(json!({"effect":"cull_cells","origin":self.origin,
                    "tile":self.voxel * visibility::TILE as f32,"forget":forget}));
            }
        }
        self.collision_ready.retain(|c, _| next.contains(c));
        self.visible = next;
        self.grid.retain_pages(&self.visible);
        if let Some(&at) = centres.first() {
            self.centre = at;
        }
        effects
    }

    /// A slot's material by id or by registry/block name. Registry names
    /// win so JSON blocks are paintable the moment they register.
    pub fn material_id(&self, value: &Value) -> Result<crate::grid::Block, String> {
        if let Some(name) = value.as_str()
            && let Some(id) = self.registry.id_of(name)
        {
            return Ok(id);
        }
        self.palette.id_of(value)
    }

    /// Whether `part` may be set into a cell of `host`, by the part's embed
    /// rule.
    fn embed_allowed(
        &self,
        part: crate::grid::Block,
        host: crate::grid::Block,
    ) -> Result<(), String> {
        let def = self.registry.get(part).ok_or("that block isn't defined")?;
        let host = self
            .registry
            .get(host)
            .ok_or("there's no block there to set it into")?;
        match &def.embed {
            None => Err(format!("{} can't be set into another block", def.name)),
            Some(rule) if rule.allows(host) => Ok(()),
            Some(_) => Err(format!("{} can't be set into {}", def.name, host.name)),
        }
    }

    /// Fills the box between two corners (any order), clipped to the world.
    pub fn fill_box(
        &mut self,
        a: [i32; 3],
        b: [i32; 3],
        material: crate::grid::Block,
    ) -> Result<u64, String> {
        let lo = [0, 1, 2].map(|i| a[i].min(b[i]));
        let hi = [0, 1, 2].map(|i| a[i].max(b[i]));
        let Some((lo, hi)) = self.grid.clip_box(lo, hi) else {
            return Ok(0);
        };
        check_edit_bounds(lo, hi)?;
        let mut changed = 0;
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    changed += u64::from(self.grid.set([x, y, z], material));
                }
            }
        }
        Ok(changed)
    }

    /// Fills a ball in cell units; smooth worlds combine signed sphere density.
    fn fill_sphere(
        &mut self,
        centre: [i32; 3],
        radius: f64,
        material: crate::grid::Block,
    ) -> Result<u64, String> {
        let reach = radius.ceil() as i32 + i32::from(self.surface == Surface::Smooth);
        let Some((lo, hi)) = self
            .grid
            .clip_box(centre.map(|c| c - reach), centre.map(|c| c + reach))
        else {
            return Ok(0);
        };
        check_edit_bounds(lo, hi)?;
        let mut changed = 0;
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    let d = [x - centre[0], y - centre[1], z - centre[2]]
                        .map(|d| f64::from(d) * f64::from(d));
                    if self.surface == Surface::Smooth {
                        let sphere = ((d.iter().sum::<f64>().sqrt() - radius) * 256.0)
                            .round()
                            .clamp(-256.0, 256.0) as i16;
                        if sphere == 256 {
                            continue;
                        }
                        let cell = [x, y, z];
                        let before = self.grid.get(cell);
                        let old = if self.grid.shape_at(cell) == Shape::Cube {
                            self.grid.density(cell)
                        } else {
                            -256
                        };
                        let density = if material == 0 {
                            old.max(-sphere)
                        } else {
                            old.min(sphere)
                        };
                        let paint = if material != 0 && sphere < 0 {
                            material
                        } else {
                            before
                        };
                        if density == old && paint == before {
                            continue;
                        }
                        changed += u64::from(self.grid.set_density([x, y, z], density, paint));
                    } else if d[0] + d[1] + d[2] <= radius * radius {
                        changed += u64::from(self.grid.set([x, y, z], material));
                    }
                }
            }
        }
        Ok(changed)
    }

    /// Applies one saved edit line: `set X Y Z material`, `fill X1 Y1 Z1 X2
    /// Y2 Z2 material`, `sphere X Y Z radius material` or `shape X Y Z
    /// shape`. A stamp's `override X Y Z material [shape]` retains explicit air.
    pub fn apply_edit(&mut self, line: &str) -> Result<u64, String> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let (verb, rest) = words.split_first().ok_or("an empty edit")?;
        let cells = |from: usize, count: usize| -> Result<Vec<i32>, String> {
            (from..from + count)
                .map(|i| {
                    rest.get(i)
                        .and_then(|w| w.parse::<f64>().ok())
                        .filter(|v| v.is_finite() && v.abs() < 1e9)
                        .map(|v| v.floor() as i32)
                        .ok_or_else(|| format!("expected a number at word {}", i + 2))
                })
                .collect()
        };
        let material = |at: usize| -> Result<crate::grid::Block, String> {
            let word = rest.get(at).ok_or("the material is missing")?;
            let value = word
                .parse::<i64>()
                .map_or_else(|_| json!(word), |n| json!(n));
            self.material_id(&value)
        };
        match *verb {
            "override" => {
                let c = cells(0, 3)?;
                let at = [c[0], c[1], c[2]];
                if !self.grid.contains(at) || self.surface != Surface::Cubes {
                    return Err("Invalid override: choose a cell inside cubic terrain".into());
                }
                let id = material(3)?;
                let shape = if rest.len() > 4 {
                    let name = rest[4..].join(" ");
                    let parsed = grid::parse_override(&name)?;
                    if id == 0 || parsed.map(grid::override_name).as_deref() != Some(name.as_str())
                    {
                        return Err(
                            "Invalid shape: omit it for air or use a saved stock shape".into()
                        );
                    }
                    parsed
                } else {
                    None
                };
                Ok(u64::from(self.grid.set_authored(at, id, shape)))
            }
            "set" => {
                let c = cells(0, 3)?;
                let m = material(3)?;
                Ok(u64::from(self.grid.set([c[0], c[1], c[2]], m)))
            }
            "fill" => {
                let c = cells(0, 6)?;
                let m = material(6)?;
                self.fill_box([c[0], c[1], c[2]], [c[3], c[4], c[5]], m)
            }
            "sphere" => {
                let c = cells(0, 3)?;
                let radius = rest
                    .get(3)
                    .and_then(|w| w.parse::<f64>().ok())
                    .filter(|r| (0.0..=512.0).contains(r))
                    .ok_or("the radius must be 0 to 512")?;
                let m = material(4)?;
                self.fill_sphere([c[0], c[1], c[2]], radius, m)
            }
            "shape" => {
                let c = cells(0, 3)?;
                let name = rest.get(3..).unwrap_or_default().join(" ");
                Ok(u64::from(
                    self.grid.reshape_named([c[0], c[1], c[2]], &name)?,
                ))
            }
            other => Err(format!("unknown edit \"{other}\"")),
        }
    }

    fn visual_frame(&mut self, view: &Value, feedback: &Value) -> Vec<Value> {
        if self.settings.streamed && self.surface == Surface::Cubes {
            #[cfg(feature = "engine")]
            if self.packed_terrain() {
                let mut distant = std::mem::take(&mut self.distant);
                distant.highlands_frame(self);
                self.distant = distant;
                return Vec::new();
            }
            let radius = self.settings.visual_radius();
            if view.is_null() || radius == 0 {
                let effects = if self.distant.active() || radius == 0 {
                    self.distant.clear()
                } else {
                    Vec::new()
                };
                if self.settings.pregen_distant && radius > 0 {
                    self.distant
                        .warm(&self.grid, self.centre, self.lod_generation);
                }
                return effects;
            }
            let mut input = Value::Object(view.as_object().cloned().unwrap_or_default());
            input["render_distance"] = json!(f64::from(radius * SECTION) * f64::from(self.voxel));
            input["split_pixels"] = json!(self.settings.lod_split_pixels);
            input["merge_pixels"] = json!(self.settings.lod_merge_pixels);
            let mut distant = std::mem::take(&mut self.distant);
            let result =
                serde_json_from::<lod_select::View>(input).and_then(|v| distant.advance(self, v));
            self.distant = distant;
            return result.unwrap_or_else(|why| {
                vec![json!({"effect":"error","message":format!("Distant terrain: {why}")})]
            });
        }
        let mut publisher = std::mem::take(&mut self.lod_publisher);
        let feedback =
            serde_json_from::<Vec<blockloom_plugin_api::lod::Feedback>>(feedback.clone())
                .unwrap_or_default();
        publisher.feedback(&feedback, self);
        // Distant chunks drive the LOD reach: 128 chunks is 4096 blocks.
        let lod_distance = worldgen::lod_distance_for(self.settings.distant_chunks)
            .unwrap_or(self.settings.lod_distance);
        let want_lod = self.settings.visual_lod
            || (self.surface == Surface::Smooth && self.settings.distant_chunks > 0);
        let effects = if !want_lod || view.is_null() {
            // Pre-gen still warms the coarse cache in budgeted slices even
            // before the camera view arrives.
            if self.settings.pregen_distant && self.settings.distant_chunks > 0 {
                self.pregen_distant_tiles();
            }
            publisher.fallback(self)
        } else {
            let mut input = Value::Object(view.as_object().cloned().unwrap_or_default());
            input["render_distance"] = json!(lod_distance);
            input["split_pixels"] = json!(self.settings.lod_split_pixels);
            input["merge_pixels"] = json!(self.settings.lod_merge_pixels);
            let result = serde_json_from::<lod_select::View>(input)
                .and_then(|view| {
                    self.visual_selector.select(
                        self.grid.size(),
                        self.lod_origin(),
                        self.voxel,
                        view,
                    )
                })
                .and_then(|selection| {
                    let mut keys: Vec<_> = selection
                        .leaves
                        .iter()
                        .map(|v| lod_mesh::Key {
                            level: v.level,
                            tile: v.tile,
                        })
                        .collect();
                    keys.sort();
                    publisher.advance(self, keys)
                });
            match result {
                Ok(effects) => effects,
                Err(why) => {
                    let mut effects = Vec::new();
                    if publisher.error.as_ref() != Some(&why) {
                        effects
                            .push(json!({"effect":"error","message":format!("visual LOD: {why}")}));
                        publisher.error = Some(why);
                    }
                    effects
                }
            }
        };
        let mut effects = effects;
        if let Some(request) = publisher.request_effect(self) {
            effects.push(request);
        }
        self.lod_publisher = publisher;
        effects.extend(self.release_fragments());
        effects
    }

    fn invalidate_lod_changes(&mut self) {
        let changes = self.grid.take_lod_changes();
        self.lod_meshes.invalidate(changes);
        self.lod_publisher
            .invalidate(changes, self.grid.size(), self.grid.revision());
    }

    /// Warm coarse LOD samples around the stream centre in budgeted slices,
    /// so distant tiles are ready before the camera turns to them.
    fn pregen_distant_tiles(&mut self) {
        let budget = (self.settings.pages_per_tick * self.settings.chunk_workers.max(1)).min(64);
        let centre = [self.centre[0] * SECTION, 0, self.centre[2] * SECTION];
        for level in 1..=crate::lod::MAX_LEVEL {
            for dz in -2..=2 {
                for dx in -2..=2 {
                    if self.lod_meshes_cached() >= budget * 8 {
                        return;
                    }
                    let cell = [
                        (centre[0] >> level) + dx * 4,
                        0,
                        (centre[2] >> level) + dz * 4,
                    ];
                    let _ = self.grid.lod_sample(level, cell);
                }
            }
        }
    }

    fn lod_meshes_cached(&self) -> usize {
        self.grid.lod_samples()
    }

    /// Queues sections for meshing, each with the tiles it needs. A section
    /// already queued whole stays whole.
    fn queue_tiles(&mut self, dirty: Vec<([i32; 3], u8)>) {
        for (chunk, tiles) in dirty {
            self.distant.dirty(chunk);
            if tiles == grid::ALL_TILES {
                self.pending.insert(chunk);
                self.partial.remove(&chunk);
            } else if self.pending.insert(chunk) {
                self.partial.insert(chunk, tiles);
            } else if let Some(queued) = self.partial.get_mut(&chunk) {
                *queued |= tiles;
            }
        }
    }

    pub fn packed_terrain(&self) -> bool {
        cfg!(feature = "engine")
            && self.settings.packed_terrain
            && self.settings.streamed
            && self.settings.distant_chunks > 0
            && !self.preview
            && self.surface == Surface::Cubes
            && self.worldgen.highlands()
            && self.grid.procedural_infinite()
            && self.voxel == 1.
            && matches!(self.grid.max()[1], 128 | 512 | worldgen::TALL)
            && self.grid.plain_cubes()
    }

    fn take_dirty_tiles(&mut self, relight: bool) -> Vec<([i32; 3], u8)> {
        let bounds = self.grid.dirty_bounds().map(|(lo, hi)| {
            let pad = i32::from(self.surface == Surface::Smooth);
            (lo.map(|c| c - pad), hi.map(|c| c + pad))
        });
        let sites = self
            .grid
            .take_dirty_sites()
            .filter(|_| self.surface == Surface::Cubes);
        let dirty = self.grid.take_dirty_tiles();
        self.coverage
            .invalidate(&dirty, bounds, sites.as_deref(), self.grid.revision());
        self.changed_regions(&dirty, bounds, sites.as_deref());
        if relight && !dirty.is_empty() {
            self.relight_affected(bounds, sites.as_deref());
        }
        dirty
    }

    fn collect_dirty(&mut self) {
        self.collect_changes(self.settings.lighting);
    }

    fn collect_changes(&mut self, relight: bool) {
        self.invalidate_lod_changes();
        let dirty = self.take_dirty_tiles(relight);
        if self
            .partial_mesh
            .as_ref()
            .is_some_and(|(chunk, _, _)| dirty.iter().any(|(c, _)| c == chunk))
        {
            self.partial_mesh = None;
        }
        for (chunk, _) in &dirty {
            self.collision_ready.remove(chunk);
        }
        self.queue_tiles(dirty);
        // Grid-driven characters query the same cells as the packed renderer.
        if self.packed_terrain() && !self.solid {
            self.pending.clear();
            self.partial.clear();
            return;
        }
        if self.settings.streamed {
            self.pending.retain(|c| self.visible.contains(c));
        }
        self.partial.retain(|c, _| self.pending.contains(c));
    }

    fn flush(&mut self) -> Vec<Value> {
        self.flush_pages(None)
    }

    fn flush_pages(&mut self, handoff: Option<&BTreeMap<[i32; 3], u8>>) -> Vec<Value> {
        let mut effects = self.mesh_pages(handoff);
        if self.coverage.epoch == 0 {
            self.publish_regions(&mut effects, |_| None);
        }
        effects
    }

    fn mesh_pages(&mut self, handoff: Option<&BTreeMap<[i32; 3], u8>>) -> Vec<Value> {
        self.collect_dirty();
        let mut effects = Vec::new();
        if self.packed_terrain() && !self.solid {
            return effects;
        }
        let mut work: Vec<_> = self.pending.iter().copied().collect();
        if let Some(pages) = handoff {
            work.retain(|page| pages.contains_key(page));
        } else if self.settings.streamed {
            work.sort_by_cached_key(|c| {
                (
                    !self.collision_needed.contains(c),
                    self.centres
                        .iter()
                        .map(|at| distance(*c, *at))
                        .min()
                        .unwrap_or_default(),
                    *c,
                )
            });
            if let Some((chunk, _, _)) = &self.partial_mesh {
                if let Some(index) = work.iter().position(|c| c == chunk) {
                    let chunk = work.remove(index);
                    work.insert(0, chunk);
                } else {
                    self.partial_mesh = None;
                }
            }
            let budget = self.settings.pages_per_tick;
            // Portable calls share one fuel budget; workers cannot multiply it.
            let budget = if cfg!(target_arch = "wasm32") && self.settings.preset == "infinite" {
                1
            } else {
                budget.max(1)
            };
            work.truncate(budget);
            // A page's mesh reads a cell into each face neighbour, and an
            // unmade graph page costs as much to make as to draw. Make the
            // page and its neighbours one a frame first, so no single frame
            // pays for several (study 045). Pages the player stands in load
            // at once.
            let mut made = false;
            work.retain(|chunk| {
                if self.collision_needed.contains(chunk) || self.partial.contains_key(chunk) {
                    return true;
                }
                let faces = [0, 1, 2].into_iter().flat_map(|a| {
                    [-1, 1].map(|d| {
                        let mut n = *chunk;
                        n[a] += d;
                        n
                    })
                });
                for page in std::iter::once(*chunk).chain(faces) {
                    if !self.grid.page_ready(page) {
                        if made {
                            return false;
                        }
                        let start = self.trace.start();
                        self.grid.prefetch(page);
                        self.trace.paging += trace::elapsed(start);
                        made = true;
                    }
                }
                true
            });
        }
        let allow_light = handoff.is_none() && self.take_light_budget(work.len());
        let colors = self.color_work(allow_light);
        effects.extend(self.draw_sections(work, colors));
        effects.extend(self.release_fragments());
        effects
    }

    fn draw_sections(
        &mut self,
        work: Vec<[i32; 3]>,
        colors: BTreeMap<[i32; 3], u64>,
    ) -> Vec<Value> {
        let mut effects = Vec::new();
        if work.is_empty() && colors.is_empty() {
            return effects;
        }
        let packed = self.packed_terrain();
        let rules = light::LightRules::new(&self.registry, &self.palette);
        let levels = water::Levels::new(&self.registry);
        let family = self.registry.families();
        let looks = Some(self.registry.looks_at(self.seed)).filter(|l| !l.is_empty());
        let filters = self.registry.filters();
        let sun = self.settings.sun_direction.map(|c| c as f32);
        let daylight = self.settings.daylight.clamp(0.0, 1.0) as f32;
        // Past the array's size, faces keep one mesh per texture.
        let array = self
            .settings
            .texture_arrays
            .then(|| self.registry.texture_layers())
            .filter(|l| !l.is_empty() && l.len() <= blockloom_plugin_api::mesh::MAX_TEXTURE_LAYERS);
        let tile_width = self.mesh_width();
        let tiles_per_axis = SECTION / tile_width;
        let tile_count = tiles_per_axis.pow(3) as usize;
        let geometry = work.into_iter().map(|chunk| (chunk, None));
        let colors = colors.into_iter().map(|(chunk, mask)| (chunk, Some(mask)));
        for (chunk, visual) in geometry.chain(colors) {
            let sliced = visual.is_none() && tile_width < MESH_TILE;
            let (start, mut names) = if sliced {
                self.partial_mesh
                    .take()
                    .filter(|(c, _, _)| *c == chunk)
                    .map_or_else(|| (0, BTreeSet::new()), |(_, start, names)| (start, names))
            } else {
                (0, BTreeSet::new())
            };
            let tiles = visual.unwrap_or_else(|| {
                let mask = self.partial.remove(&chunk).unwrap_or(grid::ALL_TILES);
                if sliced { u64::MAX } else { u64::from(mask) }
            });
            let whole = visual.is_none() && (sliced || tiles == u64::from(grid::ALL_TILES));
            if !whole && visual.is_none() {
                let redrawn: Vec<String> = (0..8)
                    .filter(|i| tiles & (1 << i) != 0)
                    .map(|i| {
                        let t = [i & 1, (i >> 1) & 1, i >> 2];
                        let [x, y, z] = [0, 1, 2].map(|a| chunk[a] * 2 + t[a]);
                        format!("chunk/{x}/{y}/{z}")
                    })
                    .collect();
                let kept = self
                    .published
                    .get(&chunk)
                    .into_iter()
                    .flatten()
                    .filter(|n| {
                        !redrawn.iter().any(|p| {
                            n.strip_prefix(p.as_str())
                                .is_some_and(|r| r.is_empty() || r.starts_with('/'))
                        })
                    });
                names.extend(kept.cloned());
            }
            let lit = (self.settings.lighting && self.surface == Surface::Cubes).then_some(&rules);
            // A whole section shares one light field; a few tiles each
            // light their own, which is cheaper. A streamed section with
            // nothing solid meshes no tile, so it lights nothing either.
            // Loaded first, so what the field and the meshes read is the page.
            if visual.is_none() && self.settings.streamed {
                let start = self.trace.start();
                self.grid.load_page(chunk);
                self.trace.paging += trace::elapsed(start);
            }
            let section_base = chunk.map(|c| c * SECTION);
            let section_extent =
                [0, 1, 2].map(|a| (self.grid.max()[a] - section_base[a]).clamp(0, SECTION));
            let draws = !(self.settings.streamed && self.surface == Surface::Cubes && !sliced)
                || self
                    .grid
                    .loaded_region_has_solid(section_base, section_extent);
            let field = lit.filter(|_| whole && draws).map(|rules| {
                light::LightField::profiled(
                    &self.grid,
                    rules,
                    chunk.map(|c| c * SECTION),
                    [SECTION; 3],
                    self.trace.enabled.then_some(&mut self.trace.light),
                )
            });
            let colored = self.settings.colored_sun && !filters.is_empty();
            let measure = self.trace.enabled;
            let mut tint_ms = 0.;
            #[cfg(test)]
            let mut rays = std::mem::take(&mut self.trace.light.rays);
            let mut tinted =
                |grid: &grid::Grid, field: &light::LightField, base: [i32; 3], extent: [i32; 3]| {
                    colored.then(|| {
                        let start = measure.then(std::time::Instant::now);
                        let tint = light::SunTint::compute(
                            grid,
                            &rules,
                            &filters,
                            field,
                            daylight,
                            sun,
                            base,
                            extent,
                            #[cfg(test)]
                            &mut rays,
                        );
                        tint_ms += trace::elapsed(start);
                        tint
                    })
                };
            let tint = field
                .as_ref()
                .and_then(|f| tinted(&self.grid, f, chunk.map(|c| c * SECTION), [SECTION; 3]));
            let shading = mesher::Shading {
                light: field.as_ref().map(|f| (f, daylight)),
                rules: Some(&rules),
                array: array.as_deref(),
                texture_seed: (self.worldgen.highlands() && array.is_some() && looks.is_none())
                    .then(|| worldgen::seed32(self.seed)),
                family: Some(&family),
                looks: looks.as_ref(),
                sun: tint.as_ref(),
                water: (!levels.is_empty()).then_some(&levels),
                candidates: None,
                ambient: None,
                // Populated from `&self.grid` inside `mesh_region_lod` so `self` stays unborrowed across `cull_cells`/`gpu_mesh::build`.
                paint: None,
            };
            // Free the buffers of the tiles about to be redrawn; the rest
            // still draw.
            let old_buffers = if start != 0 {
                Vec::new()
            } else if whole {
                self.gpu_buffers.remove(&chunk).unwrap_or_default()
            } else {
                let kept = self.gpu_buffers.remove(&chunk).unwrap_or_default();
                let (gone, kept): (Vec<_>, Vec<_>) = kept
                    .into_iter()
                    .partition(|(tile, _, _)| tiles & (1 << tile) != 0);
                if !kept.is_empty() {
                    self.gpu_buffers.insert(chunk, kept);
                }
                gone
            };
            for (_, buffer, _) in old_buffers {
                if let Some(buffer) = buffer {
                    effects.push(blockloom_plugin_sdk::gpu::free(&buffer));
                }
            }
            if visual.is_none()
                && start == 0
                && self.surface == Surface::Cubes
                && !packed
                && !self.dedicated
            {
                let began = self.trace.start();
                // A sliced page publishes its visibility once, before its first mesh.
                let mask = if whole { grid::ALL_TILES } else { tiles as u8 };
                effects.push(self.cull_cells(chunk, mask, &rules));
                self.trace.culling += trace::elapsed(began);
                self.trace.cull_tiles += mask.count_ones();
            }
            let mut next = start;
            let mut meshed = false;
            for z in 0..tiles_per_axis {
                for y in 0..tiles_per_axis {
                    for x in 0..tiles_per_axis {
                        let index = ((z * tiles_per_axis + y) * tiles_per_axis + x) as usize;
                        if sliced && (index != next || meshed) {
                            continue;
                        }
                        if !sliced && tiles & (1 << index) == 0 {
                            continue;
                        }
                        let publication = if visual.is_none() {
                            self.coverage.submit(chunk, index, self.grid.revision())
                        } else {
                            0
                        };
                        let tile = [x, y, z];
                        let base = [0, 1, 2].map(|a| chunk[a] * SECTION + tile[a] * tile_width);
                        if lit.is_some() {
                            self.relight.forget(base);
                        }
                        let extent =
                            [0, 1, 2].map(|a| (self.grid.max()[a] - base[a]).clamp(0, tile_width));
                        if extent.contains(&0) {
                            if sliced {
                                next += 1;
                            }
                            continue;
                        }
                        let origin =
                            [0, 1, 2].map(|a| self.origin[a] + base[a] as f32 * self.voxel);
                        if sliced {
                            next += 1;
                            if !self.grid.loaded_region_has_solid(base, extent) {
                                continue;
                            }
                            meshed = true;
                        } else if self.settings.streamed
                            && self.surface == Surface::Cubes
                            && !self.grid.loaded_region_has_solid(base, extent)
                        {
                            // An empty tile draws nothing, so its halo, which
                            // can mean generating the next page, goes unread.
                            continue;
                        }
                        let tile_field = lit.filter(|_| !whole).map(|rules| {
                            light::LightField::profiled(
                                &self.grid,
                                rules,
                                base,
                                extent,
                                self.trace.enabled.then_some(&mut self.trace.light),
                            )
                        });
                        let tile_tint = tile_field
                            .as_ref()
                            .and_then(|f| tinted(&self.grid, f, base, extent));
                        let shading = match &tile_field {
                            Some(field) => mesher::Shading {
                                light: Some((field, daylight)),
                                sun: tile_tint.as_ref(),
                                ..shading
                            },
                            None => shading,
                        };
                        // Smooth terrain stays vertex-colored; cubes carry
                        // per-face textures through the same loop.
                        let began = self.trace.start();
                        let groups: BTreeMap<
                            (Option<crate::grid::Block>, Option<String>),
                            mesher::Group,
                        > = match self.surface {
                            Surface::Cubes if packed => {
                                if !self.solid {
                                    continue;
                                }
                                mesher::terrain_collider(
                                    &self.grid,
                                    &self.palette,
                                    &self.registry,
                                    base,
                                    extent,
                                )
                            }
                            Surface::Cubes => mesher::mesh_region_with(
                                &self.grid,
                                &self.palette,
                                Some(&self.registry),
                                shading,
                                base,
                                extent,
                                self.voxel,
                            ),
                            Surface::Smooth => smooth::mesh_region(
                                &self.grid,
                                &self.palette,
                                base,
                                extent,
                                self.voxel,
                            )
                            .into_iter()
                            .map(|(glow, group)| ((glow, None), group))
                            .collect(),
                        };
                        self.trace.meshing += trace::elapsed(began);
                        if lit.is_some() && !packed && !groups.is_empty() {
                            self.relight.publish(base, self.grid.revision());
                        }
                        for ((glow, texture), group) in groups {
                            // Keep mesh names stable while storage uses larger sections.
                            let name =
                                chunk_name(base.map(|c| c / tile_width), glow, texture.as_deref());
                            let emission = glow
                                .and_then(|m| self.palette.get(m))
                                .filter(|m| m.emission > 0.0)
                                .map(|m| m.color.map(|c| c * m.emission));
                            let blend = match group.layer {
                                registry::Layer::Opaque => MeshBlend::Opaque,
                                registry::Layer::Cutout => MeshBlend::Cutout,
                                registry::Layer::Translucent => MeshBlend::Translucent,
                            };
                            let arrayed = texture.as_deref() == Some(mesher::ARRAY);
                            // GPU paths draw opaque surfaces only.
                            let gpu = if !packed
                                && texture.is_none()
                                && group.uvs.is_empty()
                                && blend.is_opaque()
                            {
                                gpu_mesh::build(
                                    self,
                                    chunk,
                                    index as u8,
                                    base,
                                    extent,
                                    glow,
                                    &group,
                                    &mut effects,
                                )
                            } else {
                                None
                            };
                            let shape_revision = if visual.is_some() {
                                let Some(&revision) = self.tile_shape_revs.get(&name) else {
                                    continue;
                                };
                                revision
                            } else {
                                let rev = self.tile_shape_revs.entry(name.clone()).or_insert(0);
                                *rev = if publication == 0 {
                                    *rev + 1
                                } else {
                                    publication
                                };
                                *rev
                            };
                            let mesh = MeshData {
                                name: name.clone(),
                                positions: group.positions,
                                normals: group.normals,
                                colors: group.colors,
                                indices: group.indices,
                                origin,
                                emission,
                                roughness: 0.9,
                                transition_ms: 0,
                                // Water and other non-colliding blocks draw but don't block.
                                collider: self.solid
                                    && glow
                                        .and_then(|m| self.registry.get(m))
                                        .is_none_or(|d| d.collide),
                                // Smoothed seams, so things slide across section and
                                // quad edges (research study 087).
                                collider_kind: ColliderKind::Terrain,
                                collider_boxes: Vec::new(),
                                member: Some(MeshMember {
                                    incarnation: self.coverage.epoch.max(1),
                                    shape_revision,
                                    grid_origin: [0.0; 3],
                                    sockets: BTreeMap::new(),
                                    center_of_mass: None,
                                }),
                                blend,
                                texture_layers: if arrayed {
                                    array.clone().unwrap_or_default()
                                } else {
                                    Vec::new()
                                },
                                layers: group.layers,
                                uvs: group.uvs,
                                texture: group.texture.filter(|_| !arrayed),
                                gpu,
                                body: None,
                                cull_cell: (!packed && self.surface == Surface::Cubes)
                                    .then(|| base.map(|c| c.div_euclid(visibility::TILE))),
                            };
                            if publication != 0 {
                                self.coverage.member(chunk, index, mesh.collider);
                            }
                            let effect = terrain_effect(&mesh, group.tile_texture);
                            effects.push(effect);
                            if packed || self.lod_publisher.active {
                                effects.push(
                                    json!({"effect":"mesh_visibility","name":name,"visible":false}),
                                );
                            }
                            names.insert(name);
                        }
                    }
                }
            }
            self.trace.tint += tint_ms;
            #[cfg(test)]
            {
                self.trace.light.rays = rays;
            }
            if visual.is_some() {
                continue;
            }
            if sliced && next < tile_count {
                self.published
                    .entry(chunk)
                    .or_default()
                    .extend(names.iter().cloned());
                self.partial_mesh = Some((chunk, next, names));
                continue;
            }
            self.pending.remove(&chunk);
            self.distant.promote(chunk, &names, &mut effects);
            self.collision_ready.insert(chunk, self.stream_frame);
            let before = self.published.remove(&chunk).unwrap_or_default();
            for gone in before.difference(&names) {
                if self.coverage.epoch != 0 {
                    self.tile_shape_revs.remove(gone);
                }
                effects.push(json!({"effect": "remove_mesh", "name": gone}));
            }
            if names.is_empty() {
                self.grid.prune(chunk);
            } else {
                self.published.insert(chunk, names);
            }
        }
        effects
    }

    fn flush_paint(&mut self) -> Vec<Value> {
        let colors = self.color_work(false);
        self.draw_sections(Vec::new(), colors)
    }

    /// Validates whether `cell` is eligible for non-destructive cosmetic paint.
    fn check_cosmetic_paint_cell(&self, at: [i32; 3]) -> Result<(grid::Block, u64), String> {
        if self.surface != Surface::Cubes {
            return Err(
                "Cosmetic paint requires Cubes surface: Smooth terrain is unsupported in V1".into(),
            );
        }
        if self.packed_terrain() {
            return Err(
                "Cosmetic paint is unavailable on packed distant terrain: disable packed_terrain"
                    .into(),
            );
        }
        if !self.grid.contains(at) {
            return Err("Cell is outside the world bounds: paint inside the terrain".into());
        }
        let block = self.grid.get(at);
        if block == 0 {
            return Err("Cannot paint empty air: target an occupied solid voxel".into());
        }
        if self.registry.get(block).is_some_and(|d| d.fluid.is_some()) {
            return Err("Cannot paint fluid cells: target solid opaque cubes".into());
        }
        if self.grid.contents(at).is_some() || self.grid.shape_at(at) != Shape::Cube {
            return Err("Cannot paint carved or shaped cells: target plain solid cubes".into());
        }
        Ok((block, self.grid.paint_version(at)))
    }
    /// The culling tiles of one section.
    fn cull_tiles(&self, chunk: [i32; 3]) -> impl Iterator<Item = [i32; 3]> {
        let per = SECTION / visibility::TILE;
        (0..per * per * per).map(move |i| {
            let t = [i % per, i / per % per, i / (per * per)];
            [0, 1, 2].map(|a| chunk[a] * per + t[a])
        })
    }

    /// Which faces air joins in each culling tile of a section.
    fn cull_cells(&mut self, chunk: [i32; 3], tiles: u8, rules: &light::LightRules) -> Value {
        let packed = self.grid.section(chunk);
        let plain = self.settings.streamed && self.grid.plain_cubes();
        let blocks = |c: [i32; 3]| {
            if plain {
                return packed.is_some_and(|cells| !rules.is_clear(cells.get(grid::local(c))));
            }
            self.grid.density(c) == -256
                && self
                    .registry
                    .get(self.grid.get(c))
                    .is_none_or(|d| d.layer == registry::Layer::Opaque)
        };
        let cells: Vec<_> = self
            .cull_tiles(chunk)
            .enumerate()
            .filter(|(i, _)| tiles & (1 << i) != 0)
            .map(|(_, t)| {
                let mask = if plain && packed.is_none() {
                    blockloom_plugin_api::cull::OPEN
                } else {
                    visibility::face_pairs(t.map(|v| v * visibility::TILE), blocks)
                };
                [t[0], t[1], t[2], i32::from(mask)]
            })
            .collect();
        let reset = std::mem::take(&mut self.cull_reset);
        json!({"effect":"cull_cells","origin":self.origin,"reset":reset,
            "tile":self.voxel * visibility::TILE as f32,"cells":cells})
    }

    fn release_fragments(&mut self) -> Vec<Value> {
        if self.lod_publisher.active
            && (self.lod_publisher.generation != self.lod_generation
                || self.lod_publisher.revision != self.grid.revision())
        {
            return Vec::new();
        }
        let mut effects = Vec::new();
        let ready: Vec<_> = self
            .pending_fragments
            .iter_mut()
            .filter_map(|(id, (pages, _))| {
                pages.retain(|c| self.pending.contains(c));
                pages.is_empty().then_some(*id)
            })
            .collect();
        for id in ready {
            effects.push(self.pending_fragments.remove(&id).unwrap().1);
        }
        effects
    }
}

fn terrain_effect(mesh: &MeshData, tile_texture: bool) -> Value {
    let mut effect = serde_value(mesh);
    effect["effect"] = json!("mesh");
    if tile_texture {
        effect["tile_texture"] = json!(true);
    }
    effect
}

/// A mesh as JSON with its vertex lists packed as base64 bytes: a byte copy
/// each way instead of a decimal written and parsed per number.
fn serde_value(mesh: &MeshData) -> Value {
    use blockloom_plugin_api::packed::{f32s_to_string, u32s_to_string};
    let mut value = json!({
        "name": mesh.name,
        "positions": f32s_to_string(&mesh.positions),
        "normals": f32s_to_string(&mesh.normals),
        "colors": f32s_to_string(&mesh.colors),
        "indices": u32s_to_string(&mesh.indices),
        "origin": mesh.origin.map(round),
        "emission": mesh.emission.map(|e| e.map(round)),
        "roughness": mesh.roughness,
        "transition_ms": mesh.transition_ms,
        "collider": mesh.collider,
        "collider_kind": mesh.collider_kind,
        "blend": mesh.blend,
        "uvs": f32s_to_string(&mesh.uvs),
        "texture": mesh.texture,
        "texture_layers": mesh.texture_layers,
        "layers": u32s_to_string(&mesh.layers),
        "gpu": mesh.gpu,
        "body": mesh.body,
    });
    if !mesh.collider_boxes.is_empty() {
        value["collider_boxes"] = json!(mesh.collider_boxes);
    }
    if let Some(member) = &mesh.member {
        value["member"] = json!(member);
    }
    value
}

/// A mesh effect read back the way a host reads it.
#[cfg(test)]
pub(crate) fn unpack(effect: &Value) -> MeshData {
    serde_json::from_value(effect.clone()).unwrap()
}

/// A section's GPU allocation: its mesh tile, the buffer if one is kept, and
/// its size in words.
type GpuBuffer = (u8, Option<String>, u32);

#[derive(Default)]
pub struct Voxel {
    #[cfg(feature = "engine")]
    driver: Option<Box<dyn driver::WorldDriver>>,
    render_enabled: bool,
    world: Option<World>,
    invokers: Vec<String>,
    lod_generation: u64,
}

/// A record that streams the world around its actor: a Voxel viewer, or an
/// invoker (its old name).
fn is_viewer(record: &Value) -> bool {
    record["type_id"] == "viewer" || record["type_id"] == "invoker"
}

fn int(args: &Value, key: &str) -> Result<i32, Error> {
    args[key]
        .as_f64()
        .filter(|v| v.is_finite() && v.abs() < 1e9)
        .map(|v| v.floor() as i32)
        .ok_or_else(|| Error::bad_argument(format!("{key} must be a number")))
}

fn cell(args: &Value) -> Result<[i32; 3], Error> {
    Ok([int(args, "x")?, int(args, "y")?, int(args, "z")?])
}

/// The box of subcells `x0..x1`, `y0..y1`, `z0..z1` in eighths of a cell
/// (upper bounds left out), the whole cell when none are given.
fn subcells(args: &Value) -> Result<grid::Mask, Error> {
    if ["x0", "y0", "z0", "x1", "y1", "z1"]
        .iter()
        .all(|k| args[*k].is_null())
    {
        return Ok(grid::Mask::FULL);
    }
    let read = |k: &str, default: i32| -> Result<usize, Error> {
        let v = if args[k].is_null() {
            default
        } else {
            int(args, k)?
        };
        if !(0..=8).contains(&v) {
            return Err(Error::bad_argument(format!(
                "{k} is 0 to 8 eighths of a cell"
            )));
        }
        Ok(v as usize)
    };
    let lo = [read("x0", 0)?, read("y0", 0)?, read("z0", 0)?];
    let hi = [read("x1", 8)?, read("y1", 8)?, read("z1", 8)?];
    if (0..3).any(|a| lo[a] >= hi[a]) {
        return Err(Error::bad_argument(
            "each subcell range runs from low to high",
        ));
    }
    Ok(grid::Mask::block(lo, hi))
}

/// The revision an edit was picked at, when it says one; 0 skips the check.
fn revision(args: &Value) -> Result<Option<u64>, Error> {
    match &args["revision"] {
        Value::Null => Ok(None),
        v if v.as_f64() == Some(0.0) => Ok(None),
        v => v
            .as_f64()
            .filter(|r| *r >= 0.0 && r.fract() == 0.0 && *r < 9e15)
            .map(|r| Some(r as u64))
            .ok_or_else(|| Error::bad_argument("revision must be a whole number")),
    }
}

fn fragment_id(args: &Value) -> Result<u64, Error> {
    let id = number(args, "id")?;
    if !(1.0..1000000000.0).contains(&id) || id.fract() != 0.0 {
        return Err(Error::bad_argument(
            "fragment id must be a positive integer",
        ));
    }
    Ok(id as u64)
}

fn pilot_counter(args: &Value, key: &str) -> Result<Option<u64>, Error> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    value
        .as_f64()
        .filter(|n| n.fract() == 0.0 && (0.0..=assembly::MAX_ID as f64).contains(n))
        .map(|n| Some(n as u64))
        .ok_or_else(|| {
            Error::bad_argument(format!(
                "Invalid pilot {key}: supply a nonnegative whole number"
            ))
        })
}

fn member_number(args: &Value, key: &str, what: &str) -> Result<u64, Error> {
    args[key]
        .as_f64()
        .filter(|n| n.fract() == 0. && (1.0..assembly::MAX_ID as f64).contains(n))
        .map(|n| n as u64)
        .ok_or_else(|| {
            Error::bad_argument(format!(
                "Invalid {what} ID: use a positive whole number from the {what} list"
            ))
        })
}

fn assembly_id(args: &Value) -> Result<u64, Error> {
    member_number(args, "id", "assembly")
}

fn joint_number(args: &Value, key: &str) -> Result<Option<f32>, Error> {
    args.get(key)
        .map(|v| {
            v.as_f64()
                .map(|n| n as f32)
                .filter(|n| n.is_finite())
                .ok_or_else(|| Error::bad_argument(format!("Invalid {key}: enter a finite number")))
        })
        .transpose()
}

fn motor_mode(args: &Value) -> Result<Option<assembly::JointMotorMode>, Error> {
    args.get("mode")
        .map(|v| assembly::JointMotorMode::parse(v.as_str().unwrap_or("")))
        .transpose()
}

/// A ray's reach in metres: 32 unless the args say otherwise.
fn ray_reach(args: &Value) -> Result<f64, Error> {
    args.get("reach")
        .filter(|r| !r.is_null())
        .map_or(Ok(32.0), |_| number(args, "reach"))
}

/// Refuses an edit over carved cells holding water, which writing over
/// them would destroy: drain the water first.
fn dry(world: &World, lo: [i32; 3], hi: [i32; 3]) -> Result<(), Error> {
    match world.grid.wet_in(lo, hi) {
        Some([x, y, z]) => Err(Error::bad_argument(format!(
            "the cell at {x} {y} {z} holds water that would spill; drain it first"
        ))),
        None => Ok(()),
    }
}

fn number(args: &Value, key: &str) -> Result<f64, Error> {
    args[key]
        .as_f64()
        .filter(|v| v.is_finite() && v.abs() < 1e9)
        .ok_or_else(|| Error::bad_argument(format!("{key} must be a number")))
}

fn triple(args: &Value, keys: [&str; 3]) -> Result<[f64; 3], Error> {
    Ok([
        number(args, keys[0])?,
        number(args, keys[1])?,
        number(args, keys[2])?,
    ])
}

impl Voxel {
    fn world(&mut self) -> Result<&mut World, Error> {
        self.world
            .as_mut()
            .ok_or_else(|| Error::new("the voxel world starts with the game; press Play first"))
    }

    /// Reads project data without opening player saves or publishing a mesh.
    fn project_world(
        host: &Host,
        args: &Value,
        generation: u64,
    ) -> Result<(World, Vec<Value>), Error> {
        let settings = settings_of(host, args)?;
        let dedicated = args["dedicated"] == true;
        if dedicated
            && (args["mode"] != "ThreeD"
                || args["preview"] == true
                || args["replica"] == true
                || settings.packed_terrain
                || settings.gpu_meshing
                || settings.surface != Surface::Cubes)
        {
            return Err(Error::bad_argument(
                "Unsupported VOXEL server settings: use a 3D cubic world with packed terrain and GPU meshing off",
            ));
        }
        let mut world = World::new(&settings).map_err(Error::new)?;
        world.dedicated = dedicated;
        if world.worldgen.highlands() {
            world.registry.local_textures(host);
        }
        world.lod_generation = generation;
        if !settings.worldgen_file.is_empty() {
            read_asset(host, &settings.worldgen_file)
                .and_then(|text| {
                    let prefabs = load_prefabs(host, &world, &text)?;
                    world.load_graph(&text, settings.seed, &prefabs)
                })
                .map_err(|why| {
                    Error::new(format!(
                        "voxel worldgen file {}: {why}",
                        settings.worldgen_file
                    ))
                })?;
        }
        world
            .generate(&settings.preset, settings.seed)
            .map_err(Error::new)?;
        if !settings.world_file.is_empty() {
            load_world_file(host, &mut world, &settings).map_err(|why| {
                Error::new(format!(
                    "Voxel world file {} ({why}): restore the matching file and world settings",
                    settings.world_file
                ))
            })?;
        }
        // Legacy nonpersistent projects can still preview the valid lines.
        let mut problems = Vec::new();
        for (n, line) in settings.edits.iter().enumerate() {
            if let Err(why) = world.apply_edit(line) {
                let message = format!("Voxel edit {} ({line}): {why}", n + 1);
                if settings.persistent
                    || args["material_checkpoint"] == 1
                    || world.registry.has_solids()
                {
                    return Err(Error::new(format!(
                        "{message}. Fix this edit before playing"
                    )));
                }
                problems.push(json!({"effect": "error", "message": message}));
            }
        }
        Ok((world, problems))
    }

    fn start(&mut self, host: &Host, args: &Value) -> Result<Value, Error> {
        let render_enabled = args["mode"].as_str() != Some("TwoD");
        let (mut world, problems) = Self::project_world(host, args, self.lod_generation)?;
        let settings = world.settings.clone();
        world.preview = args["preview"].as_bool().unwrap_or(false);
        if render_enabled
            && !world.dedicated
            && !world.preview
            && settings.streamed
            && settings.surface == Surface::Cubes
            && !cfg!(target_arch = "wasm32")
            && let Ok(info) = host.call_json("world.mesh_display", &json!({}))
        {
            world.distant.handoffs =
                !settings.gpu_meshing && !settings.packed_terrain && info["available"] == true;
            world.trace.enabled = info["trace"] == true;
        }
        if world.solid
            && !world.preview
            && !cfg!(target_arch = "wasm32")
            && let Ok(info) = host.call_json("world.mesh_installation", &json!({"material":true}))
        {
            world.coverage.epoch = info["epoch"].as_u64().unwrap_or_default();
            world.material_session = serde_json_from(info["session"].clone()).ok();
        }
        if args["material_checkpoint"] == 1 && !world.preview {
            world.check_shared_save(host)?;
            world.shared_save = true;
            world.carried = assembly::material::carried::binding(args)?;
        }
        let invokers = args["records"]
            .as_array()
            .map(|r| {
                r.iter()
                    .filter(|r| is_viewer(r))
                    .filter_map(|r| r["actor"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if settings.persistent && !world.preview {
            match read_checkpoint(host, &world, &settings.save_slot) {
                Ok(Some(Restored {
                    data: (grid, fragments, seed, (ticks, entities), assemblies, joints),
                    ids,
                    next_lease,
                    graph,
                })) => {
                    world.graph = graph;
                    world.seed = seed;
                    // A restored grid replaces what guests hold.
                    world.sync.reset();
                    world.grid = grid;
                    world.ticks = ticks;
                    world.entities = entities;
                    world.attach_blocks();
                    world.attach_generator();
                    world.reset_lod_meshes();
                    world.fragments = fragments;
                    world.assemblies = assemblies;
                    assembly::material::rebind(&mut world.assemblies, host, render_enabled)?;
                    ids.install(&mut world);
                    world.next_lease = next_lease;
                    world.joints = joints;
                }
                Ok(None) => {}
                Err(why) => {
                    if let Some(previous) = &mut self.world
                        && previous.settings.save_slot == settings.save_slot
                    {
                        previous.autosave_blocked = true;
                    }
                    return Err(Error::new(format!(
                        "Cannot load voxel save '{}' ({why}): restore a compatible save or select another save slot",
                        settings.save_slot
                    )));
                }
            }
        }
        let mut effects = Vec::new();
        if render_enabled {
            let mut centres: Vec<_> = args["records"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| is_viewer(r))
                .filter_map(|r| serde_json_from::<[f64; 3]>(r["position"].clone()).ok())
                .map(|point| world.invoker_section(point))
                .collect();
            if centres.is_empty() {
                centres.push(world.centre);
            }
            effects.extend(world.invoke(&centres));
            effects.extend(world.flush());
            for fragment in world.fragments.values() {
                effects.push(fragment.mesh(&world)?);
            }
            for assembly in world.assemblies.values() {
                effects.push(assembly.mesh(&world)?);
                assembly.material_effect(&world, &mut effects)?;
            }
            for joint in world.joints.values() {
                effects.push(assembly::joint_effect(&world, joint)?);
            }
        }
        // Revoke only after preparing all replacement meshes and joints.
        if let Some(previous) = &mut self.world {
            let mut retire = Vec::new();
            retire.extend(previous.hide_stamp());
            if !world.preview {
                world.next_lease = world.next_lease.max(previous.next_lease);
                retire.extend(pilot::revoke(previous));
            }
            effects.splice(..0, retire);
        }
        effects.extend(problems);
        let line = format!(
            "voxel world {}x{}x{}, {} sections drawn",
            world.grid.size()[0],
            world.grid.size()[1],
            world.grid.size()[2],
            world.published.len()
        );
        #[cfg(feature = "engine")]
        {
            self.driver = None;
            if args["replica"] != true {
                self.driver = driver::make(&world);
            }
        }
        world.regions.active = render_enabled && !world.preview && args["replica"] != true;
        self.world = Some(world);
        self.invokers = invokers;
        self.render_enabled = render_enabled;
        effects.push(json!({"effect": "say", "text": line}));
        Ok(json!({ "effects": effects }))
    }

    fn edited(world: &mut World, changed: u64) -> Value {
        // Water a carved cell held when something else overwrote the cell.
        for (cell, pool) in world.grid.take_spilled() {
            let [x, y, z] = cell;
            let fluid = world
                .registry
                .get(pool.family)
                .map_or_else(|| pool.family.to_string(), |d| d.type_name.clone());
            world
                .events
                .push(json!({"effect":"event","name":"water_spilled",
                "args":[fluid, x, y, z, pool.wet.count()]}));
        }
        // Parts whose host went away fall out as their block, once each.
        for (cell, part) in world.grid.take_dropped() {
            let [x, y, z] = cell;
            let block = world.registry.get(part.block).map_or_else(
                || part.block.to_string(),
                |d| registry::state_name(&d.type_name, &d.state),
            );
            world
                .events
                .push(json!({"effect":"event","name":"part_dropped",
                "args":[block, x, y, z, part.id]}));
        }
        let mut effects = std::mem::take(&mut world.events);
        effects.extend(world.flush());
        json!({"changed": changed, "effects":effects})
    }

    fn set(&mut self, args: &Value) -> Result<Value, Error> {
        let at = cell(args)?;
        let world = self.world()?;
        let material = world
            .material_id(&args["material"])
            .map_err(Error::bad_argument)?;
        dry(world, at, at)?;
        let changed = u64::from(world.grid.set(at, material));
        world.touch(at, at);
        Ok(Voxel::edited(world, changed))
    }

    fn fill(&mut self, args: &Value) -> Result<Value, Error> {
        let (a, b) = (
            [int(args, "x1")?, int(args, "y1")?, int(args, "z1")?],
            [int(args, "x2")?, int(args, "y2")?, int(args, "z2")?],
        );
        let world = self.world()?;
        let material = world
            .material_id(&args["material"])
            .map_err(Error::bad_argument)?;
        dry(
            world,
            [0, 1, 2].map(|i| a[i].min(b[i])),
            [0, 1, 2].map(|i| a[i].max(b[i])),
        )?;
        let changed = world
            .fill_box(a, b, material)
            .map_err(Error::bad_argument)?;
        world.touch(a, b);
        Ok(Voxel::edited(world, changed))
    }

    fn shape(&mut self, args: &Value) -> Result<Value, Error> {
        let at = cell(args)?;
        let name = args["shape"].as_str().unwrap_or("cube");
        let world = self.world()?;
        let changed = u64::from(
            world
                .grid
                .reshape_named(at, name)
                .map_err(Error::bad_argument)?,
        );
        world.touch(at, at);
        Ok(Voxel::edited(world, changed))
    }

    /// Cuts subcells out of a solid cell, or gives them back with `fill`.
    fn carve(&mut self, args: &Value, fill: bool) -> Result<Value, Error> {
        let at = cell(args)?;
        let region = subcells(args)?;
        let expected = revision(args)?;
        let world = self.world()?;
        let changed = if fill {
            world.grid.fill(at, region, expected)
        } else {
            world.grid.carve(at, region, expected)
        }
        .map_err(Error::bad_argument)?;
        world.touch(at, at);
        let mut answer = Voxel::edited(world, u64::from(changed));
        answer["revision"] = json!(world.grid.contents(at).map_or(0, |c| c.revision));
        Ok(answer)
    }

    /// Sets a block into carved room in a cell, where its embed rule lets
    /// it sit in the cell's block.
    fn embed(&mut self, args: &Value) -> Result<Value, Error> {
        let at = cell(args)?;
        let region = subcells(args)?;
        let expected = revision(args)?;
        let world = self.world()?;
        let block = world
            .material_id(&args["material"])
            .map_err(Error::bad_argument)?;
        world
            .embed_allowed(block, world.grid.get(at))
            .map_err(Error::bad_argument)?;
        let id = world
            .grid
            .place_part(at, block, region, expected)
            .map_err(Error::bad_argument)?;
        world.touch(at, at);
        let mut answer = Voxel::edited(world, 1);
        answer["part"] = json!(id);
        answer["value"] = json!(id);
        answer["revision"] = json!(world.grid.contents(at).map_or(0, |c| c.revision));
        Ok(answer)
    }

    /// Takes a part out of its cell, or with `material` changes its block
    /// or state in place (a lamp switched on).
    fn part(&mut self, args: &Value, remove: bool) -> Result<Value, Error> {
        let at = cell(args)?;
        let id = args["part"]
            .as_f64()
            .filter(|id| *id >= 1.0 && id.fract() == 0.0 && *id < 9e15)
            .ok_or_else(|| Error::bad_argument("part must be a part id"))? as u64;
        let expected = revision(args)?;
        let world = self.world()?;
        let (changed, block) = if remove {
            let part = world
                .grid
                .remove_part(at, id, expected)
                .map_err(Error::bad_argument)?;
            (true, part.block)
        } else {
            let block = world
                .material_id(&args["material"])
                .map_err(Error::bad_argument)?;
            world
                .embed_allowed(block, world.grid.get(at))
                .map_err(Error::bad_argument)?;
            let changed = world
                .grid
                .set_part_block(at, id, block, expected)
                .map_err(Error::bad_argument)?;
            (changed, block)
        };
        world.touch(at, at);
        let name = world.registry.get(block).map_or_else(
            || block.to_string(),
            |d| registry::state_name(&d.type_name, &d.state),
        );
        let mut answer = Voxel::edited(world, u64::from(changed));
        answer["block"] = json!(name);
        answer["value"] = json!(name);
        answer["revision"] = json!(world.grid.contents(at).map_or(0, |c| c.revision));
        Ok(answer)
    }

    /// What a cell holds: its block and, when carved, which subcells the
    /// block keeps and each part in it, with the revision a later edit
    /// passes back to say what it picked.
    /// Pours fluid into the pocket of a carved cell's free room around one
    /// subcell, or with `drain` takes the pocket's water out.
    fn pour(&mut self, args: &Value, drain: bool) -> Result<Value, Error> {
        let at = cell(args)?;
        let sub = [int(args, "sx")?, int(args, "sy")?, int(args, "sz")?];
        if sub.iter().any(|c| !(0..8).contains(c)) {
            return Err(Error::bad_argument("sx, sy and sz are 0 to 7"));
        }
        let sub = sub.map(|c| c as u8);
        let expected = revision(args)?;
        let world = self.world()?;
        let mut answer = if drain {
            let (family, volume) = world
                .grid
                .drain(at, sub, expected)
                .map_err(Error::bad_argument)?;
            world.touch(at, at);
            let mut answer = Voxel::edited(world, 1);
            answer["fluid"] = json!(world.registry.get(family).map(|d| d.type_name.clone()));
            answer["volume"] = json!(volume);
            answer["value"] = json!(volume);
            answer
        } else {
            let fluid = world
                .material_id(&args["fluid"])
                .map_err(Error::bad_argument)?;
            let family = water::Levels::new(&world.registry)
                .family(fluid)
                .ok_or_else(|| Error::bad_argument("that block isn't a fluid"))?;
            let amount = if args["amount"].is_null() {
                64
            } else {
                int(args, "amount")?
            };
            if !(1..=512).contains(&amount) {
                return Err(Error::bad_argument("amount is 1 to 512 subcells"));
            }
            let volume = world
                .grid
                .pour(at, sub, family, amount as u32, expected)
                .map_err(Error::bad_argument)?;
            world.touch(at, at);
            let mut answer = Voxel::edited(world, 1);
            answer["volume"] = json!(volume);
            answer["value"] = json!(volume);
            answer
        };
        answer["revision"] = json!(world.grid.contents(at).map_or(0, |c| c.revision));
        Ok(answer)
    }

    fn contents(&mut self, args: &Value) -> Result<Value, Error> {
        let at = cell(args)?;
        let world = self.world()?;
        let name = |block: crate::grid::Block| {
            world.registry.get(block).map_or_else(
                || block.to_string(),
                |d| registry::state_name(&d.type_name, &d.state),
            )
        };
        let block = world.grid.get(at);
        let mask = |mask: &grid::Mask| {
            mask.0
                .iter()
                .map(|w| format!("{w:016x}"))
                .collect::<Vec<_>>()
        };
        Ok(match world.grid.contents(at) {
            None => json!({"block": if block == 0 { "air".to_string() } else { name(block) },
                "carved": false, "revision": 0, "parts": [],
                "filled": world.grid.filled_fraction(at)}),
            Some(contents) => json!({"block": name(block), "carved": true,
                "revision": contents.revision, "host": mask(&contents.host),
                "filled": contents.filled().fraction(),
                "parts": contents.parts.iter().map(|p| json!({"part": p.id,
                    "block": name(p.block), "subcells": mask(&p.mask)})).collect::<Vec<_>>(),
                "water": contents.water.map(|pool| json!({"fluid": name(pool.family),
                    "volume": pool.wet.count(), "subcells": mask(&pool.wet)})),
                "pockets": contents.free().pieces().iter().map(|pocket| json!({
                    "room": pocket.count(),
                    "water": contents.water.map_or(0, |pool| pool.wet.and(*pocket).count())}))
                    .collect::<Vec<_>>()}),
        })
    }

    fn sphere(&mut self, args: &Value) -> Result<Value, Error> {
        let centre = cell(args)?;
        let radius = args["radius"]
            .as_f64()
            .filter(|r| (0.0..=512.0).contains(r))
            .ok_or_else(|| Error::bad_argument("radius must be 0 to 512"))?;
        let world = self.world()?;
        let material = world
            .material_id(&args["material"])
            .map_err(Error::bad_argument)?;
        let r = radius.ceil() as i32;
        dry(world, centre.map(|c| c - r), centre.map(|c| c + r))?;
        let changed = world
            .fill_sphere(centre, radius, material)
            .map_err(Error::bad_argument)?;
        world.touch(centre.map(|c| c - r), centre.map(|c| c + r));
        Ok(Voxel::edited(world, changed))
    }

    /// Casts the ray an op's arguments describe, in world units.
    /// The nearest assembly a ray hits before the world does.
    fn deck_ray(&mut self, args: &Value) -> Result<Option<(u64, ray::Hit, Value)>, Error> {
        let (world_hit, voxel) = self.cast_ray(args)?;
        let origin = triple(args, ["x", "y", "z"])?;
        let dir = triple(args, ["dx", "dy", "dz"])?;
        let mut reach = ray_reach(args)?;
        if let Some(hit) = world_hit {
            reach = reach.min(f64::from(hit.distance * voxel));
        }
        let world = self.world()?;
        if world.assemblies.is_empty() {
            return Ok(None);
        }
        assembly::nearest(world, origin, dir, reach)
    }

    fn cast_ray(&mut self, args: &Value) -> Result<(Option<ray::Hit>, f32), Error> {
        let origin = triple(args, ["x", "y", "z"])?;
        let dir = triple(args, ["dx", "dy", "dz"])?;
        let reach = ray_reach(args)?;
        let world = self.world()?;
        let voxel = f64::from(world.voxel);
        let cells = [0, 1, 2].map(|a| ((origin[a] - f64::from(world.origin[a])) / voxel) as f32);
        let cast = if world.surface == Surface::Smooth {
            ray::cast_smooth
        } else {
            ray::cast
        };
        let hit = cast(
            &world.grid,
            cells,
            dir.map(|d| d as f32),
            (reach / voxel) as f32,
        );
        Ok((hit, world.voxel))
    }

    fn cast(&mut self, args: &Value) -> Result<Value, Error> {
        if let Some((_, _, answer)) = self.deck_ray(args)? {
            return Ok(answer);
        }
        let (hit, voxel) = self.cast_ray(args)?;
        let world = self.world()?;
        Ok(match hit {
            None => json!({"hit": false, "distance": -1.0, "value": -1.0}),
            Some(hit) => {
                let distance = round(hit.distance * voxel);
                // World-space boxes, which a scene tool may outline.
                let boxed = |cell: [i32; 3]| {
                    let min = [0, 1, 2].map(|a| round(world.origin[a] + cell[a] as f32 * voxel));
                    let max =
                        [0, 1, 2].map(|a| round(world.origin[a] + (cell[a] + 1) as f32 * voxel));
                    [min[0], min[1], min[2], max[0], max[1], max[2]]
                };
                json!({
                    "hit": true,
                    "cell": hit.cell,
                    "before": hit.before(),
                    "cell_box": boxed(hit.cell),
                    "before_box": boxed(hit.before()),
                    "normal": hit.normal,
                    "material": world.grid.get(hit.cell),
                    "distance": distance,
                    "value": distance,
                    // In a carved cell: the subcell hit, the part there (or
                    // null for the block itself) and the revision an edit
                    // passes back.
                    "subcell": hit.sub,
                    "part": hit.sub.zip(world.grid.contents(hit.cell)).and_then(|(s, c)| c.at(s).flatten()),
                    "revision": world.grid.contents(hit.cell).map_or(0, |c| c.revision),
                })
            }
        })
    }

    /// Where a ray first meets water, before any solid cell: through the
    /// surface at its level's height, or at the side it enters through.
    fn water_cast(&mut self, args: &Value) -> Result<Value, Error> {
        let origin = triple(args, ["x", "y", "z"])?;
        let dir = triple(args, ["dx", "dy", "dz"])?;
        let reach = args
            .get("reach")
            .filter(|r| !r.is_null())
            .map_or(Ok(32.0), |_| number(args, "reach"))?;
        let world = self.world()?;
        let levels = water::Levels::new(&world.registry);
        let voxel = f64::from(world.voxel);
        let cells = [0, 1, 2].map(|a| ((origin[a] - f64::from(world.origin[a])) / voxel) as f32);
        let dir = dir.map(|d| d as f32);
        let Some(hit) = ray::water(&world.grid, &levels, cells, dir, (reach / voxel) as f32) else {
            return Ok(json!({"hit": false, "distance": -1.0, "value": -1.0}));
        };
        let len = dir.iter().map(|d| d * d).sum::<f32>().sqrt();
        let point = [0, 1, 2].map(|a| {
            round(world.origin[a] + (cells[a] + dir[a] / len * hit.distance) * world.voxel)
        });
        let water = levels.at(&world.grid, hit.cell);
        let distance = round(hit.distance * world.voxel);
        Ok(json!({
            "hit": true,
            "cell": hit.cell,
            "normal": hit.normal,
            "point": point,
            "material": world.grid.get(hit.cell),
            "level": water.map(|w| w.level),
            "surface": water.map(|w| round(world.origin[1] + (hit.cell[1] as f32 + w.height) * world.voxel)),
            "distance": distance,
            "value": distance,
        }))
    }

    /// The water at a point, if the point is under its surface: its level
    /// and the height of the surface above it.
    fn water_at(&mut self, args: &Value) -> Result<Value, Error> {
        let at = triple(args, ["x", "y", "z"])?;
        let world = self.world()?;
        let levels = water::Levels::new(&world.registry);
        let voxel = f64::from(world.voxel);
        let cells = [0, 1, 2].map(|a| ((at[a] - f64::from(world.origin[a])) / voxel) as f32);
        Ok(match levels.under(&world.grid, cells) {
            None => json!({"water": false, "depth": -1.0, "value": -1.0}),
            Some(water) => {
                let cell = cells.map(|c| c.floor() as i32);
                let surface = world.origin[1] + (cell[1] as f32 + water.height) * world.voxel;
                let depth = round(surface - at[1] as f32);
                json!({
                    "water": true,
                    "cell": cell,
                    "material": world.grid.get(cell),
                    "level": water.level,
                    "surface": round(surface),
                    "depth": depth,
                    "value": depth,
                })
            }
        })
    }

    /// How much of a box is under water, 0 to 1, and the highest surface it
    /// reaches: enough for a body to float, wade or swim.
    fn submerged(&mut self, args: &Value) -> Result<Value, Error> {
        let lo = triple(args, ["x", "y", "z"])?;
        let size = triple(args, ["sx", "sy", "sz"])?;
        let world = self.world()?;
        let levels = water::Levels::new(&world.registry);
        let voxel = f64::from(world.voxel);
        let cells =
            |p: [f64; 3]| [0, 1, 2].map(|a| ((p[a] - f64::from(world.origin[a])) / voxel) as f32);
        let hi = [0, 1, 2].map(|a| lo[a] + size[a]);
        let (fraction, surface) = levels
            .submerged(&world.grid, cells(lo), cells(hi))
            .map_err(Error::bad_argument)?;
        let fraction = f64::from(fraction);
        Ok(json!({
            "fraction": fraction,
            "surface": surface.map(|s| round(world.origin[1] + s * world.voxel)),
            "value": fraction,
        }))
    }

    /// Breaks the first solid cell along a ray, or builds on the empty one
    /// in front of it.
    fn dig(&mut self, args: &Value, place: bool) -> Result<Value, Error> {
        let material = if place {
            let world = self.world()?;
            Some(
                world
                    .material_id(&args["material"])
                    .map_err(Error::bad_argument)?,
            )
        } else {
            None
        };
        if let Some((id, hit, _)) = self.deck_ray(args)? {
            let world = self.world()?;
            let target = match material {
                None => Some(hit.cell),
                Some(_) => (hit.normal != [0; 3] && assembly::open_at(world, id, hit.before())?)
                    .then(|| hit.before()),
            };
            let mut answer = match target {
                Some(at) => assembly::set(world, id, at, material.unwrap_or(0), None)?,
                None => json!({"changed":0,"effects":[]}),
            };
            answer["hit"] = json!(true);
            answer["assembly"] = json!(id);
            answer["cell"] = json!(target);
            return Ok(answer);
        }
        let (hit, _) = self.cast_ray(args)?;
        let world = self.world()?;
        let target = hit.and_then(|hit| match material {
            None => Some(hit.cell),
            // A ray that starts inside a cell has no face to build against.
            Some(_) => (hit.normal != [0; 3]
                && world.tick_rules.replaceable(world.grid.get(hit.before())))
            .then(|| hit.before()),
        });
        // Breaking aims at what the ray hit: a part set in a carved cell
        // comes out alone, leaving the block that holds it.
        let part = hit.filter(|_| material.is_none()).and_then(|hit| {
            let sub = hit.sub?;
            world.grid.contents(hit.cell)?.at(sub)?
        });
        let changed = match (part, target) {
            (Some(id), Some(at)) => {
                world.grid.break_part(at, id, None).map_err(Error::new)?;
                1
            }
            _ => {
                if let Some(at) = target {
                    dry(world, at, at)?;
                }
                target.map_or(0, |at| u64::from(world.grid.set(at, material.unwrap_or(0))))
            }
        };
        if let Some(at) = target {
            world.touch(at, at);
        }
        let mut answer = Voxel::edited(world, changed);
        answer["hit"] = json!(hit.is_some());
        answer["cell"] = json!(target);
        answer["part"] = json!(part);
        Ok(answer)
    }

    fn regenerate(&mut self, args: &Value) -> Result<Value, Error> {
        let world = self.world()?;
        let preset = args["preset"].as_str().unwrap_or("island");
        let seed = args["seed"].as_i64().unwrap_or(world.seed);
        world.generate(preset, seed).map_err(Error::bad_argument)?;
        world.ticks = ticks::Ticks::default();
        world.entities.clear();
        Ok(Voxel::edited(world, 0))
    }
}

/// The `.blockgen` draft a worldgen op works on: the editor's unsaved
/// `text`, else the named `file` (or the world's `worldgen_file`) as saved.
fn worldgen_text(host: &Host, args: &Value, world_file: &str) -> Result<(String, Value), Error> {
    if let Some(text) = args["text"].as_str().filter(|t| !t.is_empty()) {
        return Ok((text.to_string(), json!({"kind":"text"})));
    }
    let file = args["file"]
        .as_str()
        .filter(|f| !f.is_empty())
        .unwrap_or(world_file);
    if file.is_empty() {
        return Err(Error::bad_argument(
            "name a .blockgen file: this world has no worldgen_file",
        ));
    }
    let text = read_asset(host, file).map_err(Error::bad_argument)?;
    Ok((text, json!({"kind":"file","file":file})))
}

fn read_asset(host: &Host, path: &str) -> Result<String, String> {
    let answer = host
        .call_json("assets.read", &json!({"path": path, "as": "text"}))
        .map_err(|e| format!("{path} can't be read ({e})"))?;
    if let Some(error) = answer["error"].as_str() {
        return Err(format!("{path}: {error}"));
    }
    if answer["found"] != json!(true) {
        return Err(format!("{path} is missing"));
    }
    Ok(answer["text"].as_str().unwrap_or("").to_string())
}

/// An asset's bytes.
fn read_bytes(host: &Host, path: &str) -> Result<Vec<u8>, String> {
    let answer = host
        .call_json("assets.read", &json!({"path": path}))
        .map_err(|e| format!("can't be read ({e})"))?;
    if let Some(error) = answer["error"].as_str() {
        return Err(error.to_string());
    }
    if answer["found"] != json!(true) {
        return Err("is missing".into());
    }
    blockworld::base64(answer["data"].as_str().unwrap_or(""))
}

/// What a creator keeps beside the project's assets, read through the
/// editor. A game has no such service, so none of it can be asked for there.
#[cfg(not(target_arch = "wasm32"))]
struct ProjectFiles<'a>(&'a Host);

#[cfg(not(target_arch = "wasm32"))]
impl ProjectFiles<'_> {
    fn read(&self, path: &str, form: &str) -> Result<Value, String> {
        if path.is_empty() {
            return Err("pick a file under references first".into());
        }
        let answer = self
            .0
            .call_json("references.read", &json!({"path": path, "as": form}))
            .map_err(|e| format!("{path} can't be read ({e})"))?;
        match answer["error"].as_str() {
            Some(error) => Err(format!("{path}: {error}")),
            None => Ok(answer),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl reference::ask::Files for ProjectFiles<'_> {
    fn text(&self, path: &str) -> Result<String, String> {
        let answer = self.read(path, "text")?;
        Ok(answer["text"].as_str().unwrap_or("").to_string())
    }

    fn picture(&self, path: &str) -> Result<reference::evidence::Picture, String> {
        let answer = self.read(path, "pixels")?;
        let edge = |key: &str| answer[key].as_u64().unwrap_or(0) as usize;
        let (width, height) = (edge("width"), edge("height"));
        let rgba = blockworld::base64(answer["rgba"].as_str().unwrap_or(""))?;
        if width == 0 || height == 0 || rgba.len() != width * height * 4 {
            return Err(format!("{path} is not a picture this can read"));
        }
        Ok(reference::evidence::Picture {
            width,
            height,
            rgba,
        })
    }

    fn asset(&self, path: &str) -> Result<String, String> {
        read_asset(self.0, path)
    }

    fn prefabs(
        &self,
        world: &World,
        paths: &[String],
    ) -> Result<graphgen::prefab::Prefabs, String> {
        read_prefabs(self.0, world, paths)
    }
}

/// The prefabs a `.blockgen` names, read from the project's files.
fn load_prefabs(
    host: &Host,
    world: &World,
    text: &str,
) -> Result<graphgen::prefab::Prefabs, String> {
    read_prefabs(host, world, &graphgen::prefab::paths(text))
}

fn read_prefabs(
    host: &Host,
    world: &World,
    paths: &[String],
) -> Result<graphgen::prefab::Prefabs, String> {
    let stamps = paths.iter().filter(|p| p.ends_with(".blockstamp")).count();
    graphgen::prefab::pins::check_budget(stamps, 0)?;
    let mut bytes = 0usize;
    paths
        .iter()
        .map(|path| {
            let prefab = if path.ends_with(".blockstamp") {
                edit::prefab_stamp(world, path, |p| {
                    let text = read_asset(host, p)?;
                    bytes += text.len();
                    graphgen::prefab::pins::check_budget(stamps, bytes)?;
                    Ok(text)
                })
            } else {
                read_bytes(host, path).and_then(|bytes| graphgen::prefab::Prefab::read(&bytes))
            }
            .map_err(|why| format!("prefab {path}: {why}"))?;
            Ok((path.clone(), std::sync::Arc::new(prefab)))
        })
        .collect()
}

/// A `.blockset` (`{"blocks": [...]}` of `.blockdef` paths or inline
/// definitions) as `blocks` lines, in order.
pub fn load_block_set(
    path: &str,
    mut read: impl FnMut(&str) -> Result<String, String>,
) -> Result<Vec<String>, String> {
    let mut set: Value = blockloom_plugin_sdk::serde_json::from_str(&read(path)?)
        .map_err(|e| format!("not a block set ({e})"))?;
    // Native dependency features can preserve insertion order while Wasm sorts keys.
    set.sort_all_objects();
    let entries = set["blocks"]
        .as_array()
        .ok_or("a block set lists its blocks")?;
    if entries.len() > MAX_BLOCK_LINES {
        return Err(format!(
            "a block set holds at most {MAX_BLOCK_LINES} blocks"
        ));
    }
    entries
        .iter()
        .map(|entry| match entry {
            Value::String(file) => {
                let text = read(file)?;
                let mut def: Value = blockloom_plugin_sdk::serde_json::from_str(&text)
                    .map_err(|e| format!("{file} is not a block definition ({e})"))?;
                def.sort_all_objects();
                Ok(def.to_string())
            }
            Value::Object(_) => Ok(entry.to_string()),
            other => Err(format!("{other} is not a .blockdef path or a definition")),
        })
        .collect()
}

/// Lays the settings' `.blockworld` over the freshly generated world.
fn load_world_file(host: &Host, world: &mut World, settings: &Settings) -> Result<usize, String> {
    let bytes = read_bytes(host, &settings.world_file)?;
    let (header, regions) = blockworld::decode(&bytes)?;
    if header["preset"] != json!(settings.preset) || header["seed"] != json!(settings.seed) {
        return Err(format!(
            "was made over {} seed {}, not this world's {} seed {}",
            header["preset"], header["seed"], settings.preset, settings.seed
        ));
    }
    if header["min"] != json!(world.grid.min()) || header["size"] != json!(world.grid.size()) {
        return Err("the saved bounds differ from this world".into());
    }
    let regions = world.registry.resolve_regions(&header, regions)?;
    world.grid.apply_regions(&regions, world.palette.len())
}

/// A 0.3.x world's saved `edits` lines as a `.blockworld`: the world is
/// generated twice, the lines laid over one, and only what differs is kept.
/// Return file bytes, section count and the reasons for any skipped lines.
pub fn convert_edits(settings: &Value) -> Result<(Vec<u8>, usize, Vec<String>), String> {
    let settings: Settings = serde_json_from(settings.clone())?;
    if settings.preset == "infinite" {
        return Err("an infinite world keeps its edit lines".into());
    }
    let mut base = World::new(&settings)?;
    base.generate(&settings.preset, settings.seed)?;
    let mut edited = World::new(&settings)?;
    edited.generate(&settings.preset, settings.seed)?;
    let mut skipped = Vec::new();
    for (n, line) in settings.edits.iter().enumerate() {
        if let Err(why) = edited.apply_edit(line) {
            skipped.push(format!("edit {} ({line}): {why}", n + 1));
        }
    }
    let regions = edited.grid.edit_regions(&base.grid);
    let mut header = blockworld::header(
        edited.grid.min(),
        edited.grid.size(),
        &settings.preset,
        settings.seed,
    );
    edited.registry.identify_regions(&mut header, &regions)?;
    let sections = regions.pages.len();
    Ok((blockworld::encode(&regions, &header), sections, skipped))
}

pub fn serde_json_from<T: for<'de> Deserialize<'de>>(value: Value) -> Result<T, String> {
    // The SDK re-exports `serde_json` only as a module path, not its `from_value`.
    blockloom_plugin_sdk::serde_json::from_value(value).map_err(|e| e.to_string())
}

/// The world resource from a `world.start` style argument (`resources` and
/// `records`), with the anchor's offset and the block set folded in.
fn settings_of(host: &Host, args: &Value) -> Result<Settings, Error> {
    let payload = args["resources"]
        .as_array()
        .and_then(|all| all.iter().find(|r| r["type_id"] == "world"))
        .map(|r| r["payload"].clone())
        .unwrap_or(Value::Null);
    let mut settings: Settings = if payload.is_null() {
        Settings::default()
    } else {
        serde_json_from(payload).map_err(|e| Error::new(format!("the world resource: {e}")))?
    };
    // A Voxel world component hangs the world off its actor: the origin
    // is then measured from where that actor starts.
    if let Some(anchor) = args["records"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["type_id"] == "voxel_world")
        .and_then(|r| serde_json_from::<[f64; 3]>(r["position"].clone()).ok())
    {
        for (o, a) in settings.origin.iter_mut().zip(anchor) {
            *o += a;
        }
    }
    if !settings.block_set.is_empty() {
        let mut lines = load_block_set(&settings.block_set, |file| read_asset(host, file))
            .map_err(|why| Error::new(format!("voxel block set {}: {why}", settings.block_set)))?;
        lines.append(&mut settings.blocks);
        settings.blocks = lines;
    }
    Ok(settings)
}

impl Plugin for Voxel {
    fn start(host: &Host) -> Result<Self, Error> {
        host.info("voxel started");
        Ok(Voxel::default())
    }

    fn call_json(&mut self, host: &Host, op: &str, args: Value) -> Result<Value, Error> {
        let (op, args) = if op == "display_surface_pick" {
            let mut args = args;
            args.as_object_mut()
                .ok_or_else(|| Error::bad_argument("Invalid pick: provide the ray as an object"))?
                .insert("display".into(), json!(true));
            ("surface_pick", args)
        } else {
            (op, args)
        };
        let replica = self
            .world
            .as_ref()
            .is_some_and(|w| w.sync.replica.is_some());
        if replica {
            match op {
                "inspect_block_entity" => {
                    return Err(Error::bad_argument(
                        "Block inventories live on the host: inspect this cell there",
                    ));
                }
                "hook.poses" | "hook.tick" => return Ok(json!({"effects":[]})),
                "sync.apply"
                | "world.preview"
                | "world.save"
                | "world.stop"
                | "hook.stream"
                | "stream"
                | "render"
                | "distant"
                | "ranges"
                | "stream_stat"
                | "get"
                | "contents"
                | "ticks"
                | "blocks"
                | "height"
                | "count"
                | "surface_pick"
                | "cast"
                | "water_cast"
                | "water_at"
                | "submerged"
                | "tool_cell"
                | "tool_place"
                | "collision_ready"
                | "tile_status"
                | "walk_step"
                | "paint_preview"
                | "lod_sample"
                | "lod_select"
                | "lod_mesh"
                | "assemblies"
                | "assembly_id"
                | "assembly_cast"
                | "assembly_joints"
                | "assembly_joint_id"
                | "assembly_joint_state"
                | "fragments"
                | "fragment_cast"
                | "pilot_status"
                | "pilot_blocked"
                | "edit_batch"
                | "member_edit"
                | "surface_edit"
                | "edit_history"
                | "last_edit"
                | "regions"
                | "surface_info"
                | "edit_info"
                | "capture_stamp"
                | "preview_stamp"
                | "stamp_info"
                | "place_stamp" => {}
                _ => {
                    return Err(Error::bad_argument(
                        "This copy follows a host: run changes on the host",
                    ));
                }
            }
        }
        if !replica
            && matches!(
                op,
                "save"
                    | "world.save"
                    | "world.stop"
                    | "fracture"
                    | "fragment_set"
                    | "fragment_shape"
                    | "fragment_sphere"
                    | "fragment_cast"
                    | "hook.poses"
                    | "fragments"
                    | "assemblies"
                    | "assembly_joints"
                    | "assembly_split"
                    | "assembly_transfer"
                    | "material.carry"
                    | "material.readback"
                    | "tank_transfer"
                    | "tank_read"
                    | "world.restore"
                    | "load"
                    | "dock"
                    | "assembly_cast"
                    | "assembly_set"
                    | "surface_edit"
                    | "member_edit"
                    | "surface_pick"
            )
            && let Some(world) = &mut self.world
        {
            fracture::poses(world, host);
            assembly::poses(world, host);
        }
        if self.world.as_ref().is_some_and(|w| w.shared_save)
            && (matches!(op, "save" | "load" | "clear_save" | "sync.apply")
                || op == "world.restore" && args["material_checkpoint"] != 1)
        {
            return Err(Error::new(
                "This terrain shares a save: save or reopen the whole Living world",
            ));
        }
        if matches!(
            op,
            "assemble"
                | "dock"
                | "assembly_set"
                | "assembly_split"
                | "assembly_authority"
                | "assembly_socket"
                | "assembly_socket_remove"
                | "assembly_trip"
                | "assembly_motion"
                | "assembly_place"
                | "assembly_seat"
                | "assembly_seat_remove"
        ) {
            let id = (op != "assemble").then(|| assembly_id(&args)).transpose()?;
            assembly::validate_expected(self.world()?, id, &args)?;
        }
        let mut answer = match op {
            "editor.capture_stamp" | "editor.preview_stamp" => {
                let (mut world, warnings) = Self::project_world(host, &args["$project"], 0)?;
                if let Some(warning) = warnings.first() {
                    return Err(Error::new(format!(
                        "Invalid existing terrain edit ({}): correct the edit before using stamps",
                        warning["message"]
                    )));
                }
                world
                    .stamp_editor(op, &args, |p| read_asset(host, p))
                    .map_err(Error::bad_argument)
            }
            #[cfg(not(target_arch = "wasm32"))]
            "reference.capture" => {
                let (world, _) = Self::project_world(host, &args["$project"], 0)?;
                reference::ask::capture(&world, &args, &ProjectFiles(host))
                    .map_err(Error::bad_argument)
            }
            #[cfg(not(target_arch = "wasm32"))]
            "reference.match" => {
                let settings = settings_of(host, &args["$project"])?;
                let world = World::new(&settings).map_err(Error::new)?;
                let blank = || World::new(&settings).map(|w| w.grid);
                reference::ask::fit(&world, &args, &ProjectFiles(host), &blank)
                    .map_err(Error::bad_argument)
            }
            "editor.check" => {
                let (world, mut warnings) = Self::project_world(host, &args, 0)?;
                warnings.extend(
                    world
                        .registry
                        .name_warnings()
                        .into_iter()
                        .map(|message| json!({"message":message})),
                );
                return Ok(
                    json!({"valid":true,"warnings":warnings,"solid_v1":world.registry.has_solids()}),
                );
            }
            "fracture" => {
                let a = [int(&args, "x1")?, int(&args, "y1")?, int(&args, "z1")?];
                let b = [int(&args, "x2")?, int(&args, "y2")?, int(&args, "z2")?];
                fracture::detach(self.world()?, a, b)
            }
            "fragment_set" => {
                let id = fragment_id(&args)?;
                let cell = cell(&args)?;
                let world = self.world()?;
                let material = world
                    .material_id(&args["material"])
                    .map_err(Error::bad_argument)?;
                if material != 0 && !world.grid.block_stops(material) {
                    return Err(Error::bad_argument(
                        "Fragment material needs collision: use a solid block or air",
                    ));
                }
                fracture::edit(world, id, |local| {
                    Ok(u64::from(local.grid.set(cell, material)))
                })
            }
            "fragment_shape" => {
                let id = fragment_id(&args)?;
                let cell = cell(&args)?;
                let shape = args["shape"].as_str().unwrap_or("cube");
                fracture::edit(self.world()?, id, |local| {
                    local
                        .grid
                        .reshape_named(cell, shape)
                        .map(u64::from)
                        .map_err(Error::bad_argument)
                })
            }
            "fragment_sphere" => {
                let id = fragment_id(&args)?;
                let centre = cell(&args)?;
                let radius = number(&args, "radius")?;
                if !(0.0..=512.0).contains(&radius) {
                    return Err(Error::bad_argument("radius must be 0 to 512"));
                }
                let world = self.world()?;
                let material = world
                    .material_id(&args["material"])
                    .map_err(Error::bad_argument)?;
                if material != 0 && !world.grid.block_stops(material) {
                    return Err(Error::bad_argument(
                        "Fragment material needs collision: use a solid block or air",
                    ));
                }
                fracture::edit(world, id, |local| {
                    local
                        .fill_sphere(centre, radius, material)
                        .map_err(Error::bad_argument)
                })
            }
            "fragment_cast" => {
                let id = fragment_id(&args)?;
                let origin = triple(&args, ["x", "y", "z"])?;
                let direction = triple(&args, ["dx", "dy", "dz"])?;
                let reach = number(&args, "reach")?;
                fracture::cast(self.world()?, id, origin, direction, reach)
            }
            "hook.poses" | "hook.stream" if !self.render_enabled => Ok(json!({"effects":[]})),
            "hook.poses" => {
                let world = self.world()?;
                if world.settings.persistent
                    && !world.preview
                    && !(world.fragments.is_empty() && world.assemblies.is_empty())
                    && (world.tank_save_due
                        || args["tick"].as_u64().is_some_and(|tick| tick % 300 == 0))
                    && assembly::material::can_save(world).is_ok()
                {
                    world.autosave(host)?;
                    world.tank_save_due = false;
                }
                let mut effects = Vec::new();
                world.publish_regions(&mut effects, |req| {
                    host.call_json("world.mesh_installation", req).ok()
                });
                Ok(json!({"effects":effects}))
            }
            "tank_lift" if self.render_enabled => {
                assembly::material::blocks::lift(self.world()?, host, &args)
            }
            "tank_transfer" => assembly::material::blocks::exchange(self.world()?, host, &args),
            "tank_read" => assembly::material::blocks::read(self.world()?, &args),
            "assemble" => {
                let a = [int(&args, "x1")?, int(&args, "y1")?, int(&args, "z1")?];
                let b = [int(&args, "x2")?, int(&args, "y2")?, int(&args, "z2")?];
                let label = args["label"].as_str().unwrap_or("").to_string();
                let authority =
                    assembly::Authority::parse(args["authority"].as_str().unwrap_or("kinematic"))?;
                if let Some(tank) = args.get("tank") {
                    if authority != assembly::Authority::Dynamic || !self.render_enabled {
                        return Err(Error::bad_argument(
                            "Tank physics needs a dynamic assembly: use dynamic authority in a 3D world",
                        ));
                    }
                    let spec = serde_json_from(tank.clone()).map_err(|_| {
                        Error::bad_argument(
                            "Invalid tank: supply owner, cell, capacity and grams_per_unit",
                        )
                    })?;
                    assembly::assemble_tank(self.world()?, host, a, b, &label, spec)
                } else {
                    assembly::assemble(self.world()?, a, b, &label, authority)
                }
            }
            "assembly_authority" => {
                let id = assembly_id(&args)?;
                let authority = assembly::Authority::parse(
                    args["authority"]
                        .as_str()
                        .or_else(|| args["mode"].as_str())
                        .unwrap_or("kinematic"),
                )?;
                assembly::authority(self.world()?, id, authority)
            }
            "assembly_socket" => {
                let id = assembly_id(&args)?;
                let name = args["name"].as_str().unwrap_or("");
                let cell = cell(&args)?;
                let point = assembly::socket_point(cell, &args)?;
                let axis = [
                    joint_number(&args, "ax")?.unwrap_or(0.0),
                    joint_number(&args, "ay")?.unwrap_or(0.0),
                    joint_number(&args, "az")?.unwrap_or(1.0),
                ];
                assembly::socket(self.world()?, id, name, cell, point, axis)
            }
            "assembly_socket_remove" => {
                let id = assembly_id(&args)?;
                let name = args["name"].as_str().unwrap_or("");
                assembly::remove_socket(self.world()?, id, name)
            }
            "assembly_join" => {
                let a = member_number(&args, "a", "assembly")?;
                let b = member_number(&args, "b", "assembly")?;
                assembly::validate_joint(self.world()?, a, b, None, &args)?;
                let socket_a = args["socket_a"].as_str().unwrap_or("");
                let socket_b = args["socket_b"].as_str().unwrap_or("");
                let name = args["name"].as_str().unwrap_or("");
                let kind = args
                    .get("kind")
                    .map(|v| assembly::JointKind::parse(v.as_str().unwrap_or("")))
                    .transpose()?
                    .unwrap_or(assembly::JointKind::Hinge);
                let limit = if args.get("min").is_some() || args.get("max").is_some() {
                    let min = joint_number(&args, "min")?.unwrap_or(0.0);
                    let max = joint_number(&args, "max")?.unwrap_or(0.0);
                    Some((min, max))
                } else {
                    None
                };
                assembly::join(self.world()?, a, socket_a, b, socket_b, name, kind, limit)
            }
            "assembly_joint_motor" => {
                let id = member_number(&args, "id", "joint")?;
                assembly::validate_drive(self.world()?, id, &args)?;
                let mode = motor_mode(&args)?;
                let target = joint_number(&args, "target")?;
                let max_force = joint_number(&args, "max_force")?;
                let stiffness = joint_number(&args, "stiffness")?;
                let damping = joint_number(&args, "damping")?;
                let enabled = args
                    .get("enabled")
                    .map(|v| {
                        v.as_bool().ok_or_else(|| {
                            Error::bad_argument(
                                "Invalid joint switch: set enabled to true or false",
                            )
                        })
                    })
                    .transpose()?;
                assembly::configure_joint(
                    self.world()?,
                    id,
                    mode,
                    target,
                    max_force,
                    stiffness,
                    damping,
                    enabled,
                )
            }
            "assembly_joint_remove" => {
                let id = member_number(&args, "id", "joint")?;
                assembly::validate_drive(self.world()?, id, &args)?;
                assembly::remove_joint(self.world()?, id)
            }
            "assembly_joints" => Ok(assembly::joints(self.world()?)),
            "assembly_joint_state" => {
                let name = args["name"].as_str().unwrap_or("");
                let end = args["end"].as_str().unwrap_or("a");
                if !matches!(end, "a" | "b") {
                    return Err(Error::bad_argument("Unknown joint endpoint: choose a or b"));
                }
                Ok(assembly::feedback::read(self.world()?, name, end))
            }
            "assembly_joint_id" => {
                let name = args["name"].as_str().unwrap_or("");
                let id = self
                    .world()?
                    .joints
                    .values()
                    .find(|joint| joint.name == name)
                    .map(|j| j.id);
                Ok(json!({"id":id,"value":id.unwrap_or(0)}))
            }
            "assembly_seat" => {
                let id = assembly_id(&args)?;
                let name = args["name"].as_str().unwrap_or("");
                let cell = cell(&args)?;
                let number_or =
                    |key: &str, default| joint_number(&args, key).map(|n| n.unwrap_or(default));
                let offset = [
                    number_or("px", 0.5)?,
                    number_or("py", 2.0)?,
                    number_or("pz", 0.5)?,
                ];
                let exit = [
                    number_or("ex", 0.0)?,
                    number_or("ey", 0.0)?,
                    number_or("ez", 0.0)?,
                ];
                let joint = member_number(&args, "joint", "joint")?;
                let speed = number_or("speed", 90.0)?;
                pilot::define_seat(
                    self.world()?,
                    id,
                    name,
                    cell,
                    offset,
                    exit,
                    joint,
                    speed,
                    args.get("links"),
                )
            }
            "assembly_seat_remove" => {
                let id = assembly_id(&args)?;
                let name = args["name"].as_str().unwrap_or("");
                pilot::remove_seat(self.world()?, id, name)
            }
            "assembly_mount" => {
                let id = assembly_id(&args)?;
                let seat = args["seat"].as_str().unwrap_or("");
                let actor = args["actor"].as_str().unwrap_or("");
                pilot::mount(self.world()?, host, id, seat, actor)
            }
            "assembly_pilot_input" => {
                let actor = args["actor"].as_str().unwrap_or("");
                let lease = pilot_counter(&args, "lease")?;
                let seq = pilot_counter(&args, "seq")?;
                let mode = motor_mode(&args)?;
                let target = joint_number(&args, "target")?;
                pilot::input(
                    self.world()?,
                    host,
                    actor,
                    lease,
                    seq,
                    mode,
                    target,
                    args.get("targets"),
                )
            }
            "assembly_dismount" => {
                let actor = args["actor"].as_str().unwrap_or("");
                let lease = pilot_counter(&args, "lease")?;
                pilot::dismount(self.world()?, host, actor, lease)
            }
            "pilot_status" => {
                let actor = args.get("actor").and_then(Value::as_str);
                Ok(pilot::status(self.world()?, actor))
            }
            "pilot_blocked" => {
                let actor = args.get("actor").and_then(Value::as_str);
                Ok(pilot::blocked_status(self.world()?, actor))
            }
            "assembly_trip" => assembly::travel::begin(self.world()?, assembly_id(&args)?, &args),
            "assembly_motion" => {
                let id = assembly_id(&args)?;
                let velocity = triple(&args, ["vx", "vy", "vz"])?.map(|v| v as f32);
                let turn = args["turn"].as_f64().unwrap_or(0.0) as f32;
                if !turn.is_finite() {
                    return Err(Error::bad_argument("turn must be a number"));
                }
                assembly::motion(self.world()?, id, velocity, turn)
            }
            "assembly_place" => {
                let id = assembly_id(&args)?;
                let at = triple(&args, ["x", "y", "z"])?.map(|v| v as f32);
                let yaw = number(&args, "yaw").unwrap_or(0.0) as f32;
                assembly::place(self.world()?, id, at, yaw)
            }
            "assembly_set" => {
                let id = assembly_id(&args)?;
                let cell = cell(&args)?;
                let world = self.world()?;
                let material = world
                    .material_id(&args["material"])
                    .map_err(Error::bad_argument)?;
                let shape = args["shape"]
                    .as_str()
                    .map(Shape::from_name)
                    .transpose()
                    .map_err(Error::bad_argument)?;
                assembly::set(world, id, cell, material, shape)
            }
            "assembly_cast" => {
                let id = assembly_id(&args)?;
                let origin = triple(&args, ["x", "y", "z"])?;
                let direction = triple(&args, ["dx", "dy", "dz"])?;
                let reach = number(&args, "reach")?;
                Ok(assembly::cast(self.world()?, id, origin, direction, reach)?
                    .map_or(json!({"hit":false,"value":-1}), |(_, answer)| answer))
            }
            "dock" => {
                let id = assembly_id(&args)?;
                assembly::dock(self.world()?, id)
            }
            "assembly_transfer" => assembly::material::transfer(self.world()?, host, &args),
            "assembly_split" => {
                let id = assembly_id(&args)?;
                if let Some(body) = self.world()?.assemblies.get(&id)
                    && body.tank.is_some()
                    && (args.get("expected_pose").is_none()
                        || assembly::material::support(host)? != body.solver_tick)
                {
                    return Err(Error::bad_argument(
                        "A tank split needs a current pose: refresh expected and expected_pose",
                    ));
                }
                let axis = match args["axis"]
                    .as_str()
                    .unwrap_or("x")
                    .trim()
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "x" => 0usize,
                    "y" => 1,
                    "z" => 2,
                    other => {
                        return Err(Error::bad_argument(format!(
                            "A split axis is x, y or z, not \"{other}\": choose an axis"
                        )));
                    }
                };
                let plane = if args.get("at").is_some() {
                    int(&args, "at")?
                } else {
                    int(&args, "plane")?
                };
                let label = args["label"].as_str().unwrap_or("");
                assembly::split(self.world()?, id, axis, plane, label)
            }
            "assemblies" => Ok(assembly::list(self.world()?)),
            "assembly_id" => {
                let label = args["label"].as_str().unwrap_or("");
                let mut ids = self
                    .world()?
                    .assemblies
                    .values()
                    .filter(|body| !label.is_empty() && body.label == label)
                    .map(|body| body.id);
                let first = ids.next();
                let ambiguous = ids.next().is_some();
                let id = first.filter(|_| !ambiguous);
                Ok(json!({"value":id.unwrap_or(0),"id":id,"ambiguous":ambiguous}))
            }
            "fragments" => {
                let world = self.world()?;
                Ok(
                    json!({"fragments":world.fragments.values().map(|f| json!({"id":f.id,"origin":f.origin,"rotation":f.rotation,"velocity":f.velocity,"size":f.grid.size,"cells":Grid::restore(f.grid.clone(),world.palette.len()).map_or(0,|g|g.solid_count())})).collect::<Vec<_>>()}),
                )
            }
            "world.preview" => {
                let world = self.world()?;
                if !world.preview {
                    return Ok(Value::Null);
                }
                let effects = world.flush();
                Ok(json!({"effects":effects, "preview_pending":!world.pending.is_empty()}))
            }
            "server.capabilities" => Ok(json!({"version":1,"cpu":true,"sections":"atomic"})),
            "world.start" => self.start(host, &args),
            "sync.sections" => {
                let since = args["since"].as_u64().unwrap_or(0);
                let generation = args["generation"].as_u64();
                Ok(self.world()?.sync_sections(since, generation))
            }
            "sync.apply" => {
                let world = self.world()?;
                if world.assemblies.values().any(|body| body.tank.is_some()) {
                    return Err(Error::bad_argument(
                        "Host tanks cannot receive replica state: join in a fresh player",
                    ));
                }
                let effects = world.sync_apply(&args).map_err(Error::bad_argument)?;
                Ok(json!({"effects":effects,"preview_pending":!world.pending.is_empty()}))
            }
            "material.checkpoint" => {
                let world = self.world()?;
                if !world.shared_save {
                    return Err(Error::new(
                        "No shared save: select the VOXEL plugin in Living world",
                    ));
                }
                world.check_shared_save(host)?;
                Ok(json!({"version":1, "carried":world.carried}))
            }
            "material.carry" => assembly::material::carried::stage(self.world()?, host, &args),
            "material.readback" => assembly::material::carried::readback(self.world()?, host),
            "world.save" if args["material_checkpoint"] == 1 => {
                let world = self.world()?;
                let tick = world.shared_tick(host)?;
                assembly::material::carried::verify(world, &world.assemblies, &args)?;
                Ok(json!({"state":world.try_checkpoint()?,"version":1,"fixed_tick":tick}))
            }
            "world.save" => Ok(json!({"state":self.world()?.try_checkpoint()?})),
            "world.restore" => {
                let enabled = self.render_enabled;
                let world = self.world()?;
                let paired = args["material_checkpoint"] == 1;
                if paired
                    && (!world.shared_save
                        || world.shared_restored
                        || world.check_shared_save(host)? != 0)
                {
                    return Err(Error::new(
                        "Shared save restore needs a fresh scene: reopen Play",
                    ));
                }
                assembly::material::can_save(world)?;
                let mut save = parse_checkpoint(world, args["state"].clone())?;
                if paired {
                    assembly::material::carried::verify(world, &save.data.4, &args)?;
                }
                assembly::material::rebind(&mut save.data.4, host, enabled)?;
                let effects = save.install(world)?;
                if paired {
                    world.shared_restored = true;
                    Ok(json!({"effects":effects,"version":1}))
                } else {
                    Ok(json!({"effects":effects}))
                }
            }
            "save" => {
                let world = self.world()?;
                let slot = args["slot"].as_str().unwrap_or(&world.settings.save_slot);
                world.save(host, slot)?;
                if slot == world.settings.save_slot {
                    world.autosave_blocked = false;
                }
                Ok(json!({"saved":true}))
            }
            "load" => {
                let enabled = self.render_enabled;
                let world = self.world()?;
                assembly::material::can_save(world)?;
                let slot = args["slot"].as_str().unwrap_or(&world.settings.save_slot);
                if world.preview {
                    return Err(Error::new("player saves are unavailable in preview"));
                }
                let current = slot == world.settings.save_slot;
                let checkpoint = read_checkpoint(host, world, slot);
                if current && checkpoint.is_err() {
                    world.autosave_blocked = true;
                }
                let mut save = checkpoint?
                    .ok_or_else(|| Error::new("No voxel save in this slot: select a saved slot"))?;
                assembly::material::rebind(&mut save.data.4, host, enabled)?;
                let effects = save.install(world)?;
                if current {
                    world.autosave_blocked = false;
                }
                Ok(json!({"loaded":true,"effects":effects}))
            }
            "clear_save" => {
                let world = self.world()?;
                if world.preview {
                    return Err(Error::new("player saves are unavailable in preview"));
                }
                let slot = args["slot"].as_str().unwrap_or(&world.settings.save_slot);
                save_service(host, "save.delete", &json!({"key":save_key(slot)?}))?;
                if slot == world.settings.save_slot {
                    world.autosave_blocked = false;
                }
                Ok(json!({"cleared":true}))
            }
            "stream" => {
                let world = self.world()?;
                let point = triple(&args, ["x", "y", "z"])?;
                let centre = [0, 1, 2].map(|a| {
                    (((point[a] - f64::from(world.origin[a])) / f64::from(world.voxel)).floor()
                        as i32)
                        .div_euclid(SECTION)
                });
                let mut effects = world.invoke(&[centre]);
                effects.extend(world.flush());
                Ok(
                    json!({"effects":effects,"pending":world.pending.len(),"resident":world.grid.resident_pages()}),
                )
            }
            "ranges" => self.world()?.ranges(&args),
            "stream_stat" => self.world()?.stream_stat(&args),
            "render" => {
                // Live near render distance in blocks; steps by chunk.
                let distance = number(&args, "distance")? as i32;
                let world = self.world()?;
                worldgen::stream_radius_for(distance).map_err(Error::bad_argument)?;
                let mut effects = world.set_render_distance(distance);
                effects.extend(world.flush());
                Ok(
                    json!({"effects":effects,"render_distance":distance,"pending":world.pending.len(),"resident":world.grid.resident_pages()}),
                )
            }
            "distant" => {
                // Live far LOD reach in chunks, with optional pre-gen.
                let chunks = number(&args, "chunks")? as i32;
                let world = self.world()?;
                worldgen::lod_distance_for(chunks).map_err(Error::bad_argument)?;
                world.settings.distant_chunks = chunks;
                if let Some(pregen) = args
                    .get("pregen")
                    .and_then(|v| v.as_bool().or_else(|| v.as_f64().map(|n| n != 0.0)))
                {
                    world.settings.pregen_distant = pregen;
                }
                let mut effects = world.flush();
                if world.settings.visual_radius() == 0
                    || !args["view"].is_null()
                    || !world.distant.active()
                {
                    effects.extend(world.visual_frame(&args["view"], &args["lod_feedback"]));
                }
                Ok(
                    json!({"effects":effects,"distant_chunks":chunks,"pregen_distant":world.settings.pregen_distant}),
                )
            }
            "server.step" if !self.world.as_ref().is_some_and(|world| world.dedicated) => Err(
                Error::bad_argument("No dedicated world: use the regular streaming hook"),
            ),
            "hook.stream" | "server.step" => {
                let mut points = Vec::new();
                for actor in &self.invokers {
                    // GoTo reaches the host a frame later. Read the new position with its own origin.
                    #[cfg(feature = "engine")]
                    if Some(actor) == self.invokers.first()
                        && let Some(point) = self.driver.as_ref().and_then(|d| d.viewer())
                    {
                        points.push(point);
                        continue;
                    }
                    if let Ok(value) = host.call_json("world.actor", &json!({"actor":actor}))
                        && let Ok(point) = serde_json_from::<[f64; 3]>(value["position"].clone())
                    {
                        points.push(point);
                    }
                }
                let world = self.world()?;
                world.stream_frame = world.stream_frame.saturating_add(1);
                world.trace.begin(world.trace.enabled);
                world.distant.trace.begin(world.trace.enabled);
                let start = world.trace.start();
                let centres: Vec<_> = points
                    .iter()
                    .map(|point| world.invoker_section(*point))
                    .collect();
                let mut effects = if centres.is_empty() && !world.sweep_pages.is_empty() {
                    world.refresh_viewers()
                } else if centres.is_empty() {
                    Vec::new()
                } else {
                    world.invoke(&centres)
                };
                let request = trace::elapsed(start);
                let start = world.trace.start();
                world.relight_step();
                let light = trace::elapsed(start);
                let start = world.trace.start();
                effects.extend(world.flush());
                let near = trace::elapsed(start);
                let start = world.trace.start();
                if !world.dedicated {
                    effects.extend(world.visual_frame(&args["view"], &args["lod_feedback"]));
                    world.member_view(&args["view"], &points, &mut effects);
                }
                world.measure_stream(host, request, light, near, trace::elapsed(start));
                world.collision_needed.clear();
                Ok(json!({"effects":effects}))
            }
            "world.stop" => {
                if let Some(world) = &self.world {
                    assembly::material::can_save(world)?;
                }
                #[cfg(feature = "engine")]
                if let Some(mut driver) = self.driver.take()
                    && let Some(world) = &self.world
                    && let Err(e) = driver.stop(host, world)
                {
                    host.info(&format!("The world's driver could not stop cleanly: {e:?}"));
                }
                let mut effects = Vec::new();
                if let Some(mut world) = self.world.take() {
                    let mut publisher = std::mem::take(&mut world.lod_publisher);
                    effects.extend(world.hide_stamp());
                    effects.extend(world.distant.clear());
                    publisher.reset_jobs();
                    if let Some(request) = publisher.request_effect(&world) {
                        effects.push(request);
                    }
                    world.lod_publisher = publisher;
                    if world.settings.persistent
                        && self.render_enabled
                        && !world.preview
                        && let Err(why) = world.autosave(host)
                    {
                        effects.push(json!({"effect":"error","message":format!("voxel stop save failed: {why}")}));
                    }
                    for name in world
                        .lod_publisher
                        .names
                        .iter()
                        .chain(world.published.values().flatten())
                    {
                        effects.push(json!({"effect":"remove_mesh","name":name}));
                    }
                    for id in world.fragments.keys() {
                        effects.push(json!({"effect":"remove_mesh","name":fracture::name(*id)}));
                    }
                    for id in world.assemblies.keys() {
                        effects.push(json!({"effect":"remove_mesh","name":assembly::name(*id)}));
                    }
                    for (_, buffer, _) in world.gpu_buffers.values().flatten() {
                        if let Some(buffer) = buffer {
                            effects.push(blockloom_plugin_sdk::gpu::free(buffer));
                        }
                    }
                }
                self.invokers.clear();
                Ok(json!({"effects":effects}))
            }
            "set" => self.set(&args),
            "daylight" => {
                let level = number(&args, "level")?.clamp(0.0, 1.0);
                let world = self.world()?;
                // Faces bake sky light, so only a visible step remeshes.
                let step = |d: f64| (d * 15.0).round() as i32;
                let relight =
                    world.settings.lighting && step(level) != step(world.settings.daylight);
                world.settings.daylight = level;
                // Relighting everything at once would stall a frame, so the
                // stream hook takes one tile a frame.
                if relight {
                    world.relight_all();
                }
                world.relight_step();
                let effects = world.flush();
                Ok(json!({"effects":effects,"daylight":level,"relighting":world.relighting()}))
            }
            "sun" => {
                let dir = [
                    number(&args, "x")?,
                    number(&args, "y")?,
                    number(&args, "z")?,
                ];
                let world = self.world()?;
                if !dir.iter().all(|c| c.is_finite()) || dir[1] >= 0.0 {
                    return Err(Error::new("the sun shines downward: y below 0"));
                }
                let relight = world.settings.lighting
                    && world.settings.colored_sun
                    && dir != world.settings.sun_direction;
                world.settings.sun_direction = dir;
                if relight {
                    world.relight_all();
                }
                let effects = world.flush();
                Ok(json!({"effects":effects,"relighting":world.relighting()}))
            }
            "hook.tick" => {
                let Some(world) = &mut self.world else {
                    return Ok(json!({}));
                };
                if world.preview {
                    return Ok(json!({"effects":[]}));
                }
                let dt = args["dt"]
                    .as_f64()
                    .filter(|dt| dt.is_finite() && *dt > 0.0 && *dt < 1.0)
                    .unwrap_or(1.0 / 60.0) as f32;
                #[cfg(feature = "engine")]
                let (mut effects, step) = if let Some(driver) = &mut self.driver {
                    if let Some(actor) = self.invokers.first() {
                        driver.step(host, world, actor, dt);
                    }
                    // Publish poses without integrating bodies twice.
                    (
                        driver.effects(),
                        if driver.moves_assemblies() { 0. } else { dt },
                    )
                } else {
                    (Vec::new(), dt)
                };
                #[cfg(not(feature = "engine"))]
                let (mut effects, step) = (Vec::new(), dt);
                effects.extend(pilot::check_assignment(world, host));
                effects.extend(assembly::tick(world, step));
                effects.extend(world.tick());
                Ok(json!({"effects":effects}))
            }
            "ticks" => {
                let world = self.world()?;
                Ok(
                    json!({"step":world.ticks.now,"queued":world.ticks.len(),"waiting":world.ticks.waiting(),
                    "entities":world.entities.len(),"value":world.ticks.len()}),
                )
            }
            "inspect_block_entity" => {
                let at = cell(&args)?;
                let world = self.world()?;
                let snapshot = world
                    .entities
                    .inspect(at, world.grid.get(at))
                    .map_err(Error::bad_argument)?;
                Ok(json!({"value":snapshot}))
            }
            "block_entity" => {
                let at = cell(&args)?;
                let world = self.world()?;
                let block = world.grid.get(at);
                let entity = world.entities.at(at, block).map_err(Error::bad_argument)?;
                Ok(
                    json!({"kind":entity.kind,"data":entity.data,"items":entity.items,
                    "contents":entity.contents(),"value":entity.contents()}),
                )
            }
            "block_data" => {
                let at = cell(&args)?;
                let key = args["key"].as_str().unwrap_or("");
                let world = self.world()?;
                let block = world.grid.get(at);
                let entity = world.entities.at(at, block).map_err(Error::bad_argument)?;
                Ok(json!({"value":entity.data.get(key).cloned().unwrap_or(json!(""))}))
            }
            "set_block_data" => {
                let at = cell(&args)?;
                let key = args["key"].as_str().unwrap_or("");
                let world = self.world()?;
                let block = world.grid.get(at);
                let entity = world.entities.at(at, block).map_err(Error::bad_argument)?;
                entity
                    .set_data(key, args["value"].clone())
                    .map_err(Error::bad_argument)?;
                Ok(json!({"effects":[]}))
            }
            "add_items" | "take_items" | "item_count" => {
                let at = cell(&args)?;
                let item = args["item"].as_str().unwrap_or("");
                let count = args["count"].as_f64().unwrap_or(1.0).clamp(0.0, 1e9) as u32;
                let world = self.world()?;
                let block = world.grid.get(at);
                let entity = world.entities.at(at, block).map_err(Error::bad_argument)?;
                let value = match op {
                    "add_items" => {
                        let stack = entity
                            .stack_limit(&world.registry, block)
                            .map_err(Error::bad_argument)?;
                        entity
                            .add(item, count, stack)
                            .map_err(Error::bad_argument)?
                    }
                    "take_items" => entity.take(item, count),
                    _ => entity.count(item),
                };
                Ok(json!({"value":value}))
            }
            "last_broken_entity" => {
                let world = self.world()?;
                Ok(json!({"entity":world.last_removed,
                    "value":world.last_removed["contents"].as_str().unwrap_or("")}))
            }
            "fill" => self.fill(&args),
            "sphere" => self.sphere(&args),
            "shape" => self.shape(&args),
            "carve" => self.carve(&args, false),
            "uncarve" => self.carve(&args, true),
            "embed" => self.embed(&args),
            "remove_part" => self.part(&args, true),
            "set_part" => self.part(&args, false),
            "contents" => self.contents(&args),
            "pour" => self.pour(&args, false),
            "drain" => self.pour(&args, true),
            "generate" => self.regenerate(&args),
            "get" => {
                let at = cell(&args)?;
                let grid = &self.world()?.grid;
                let material = grid.get(at);
                let shape = grid.shape_name(at);
                let paint_version = grid.paint_version(at);
                let paint = grid.paint_tint_rgb8(at);
                Ok(
                    json!({"material": material, "shape": shape, "density": f64::from(grid.density(at))/256.0, "value": material, "paint": paint, "paint_version": paint_version}),
                )
            }
            "paint_preview" => {
                let world = self.world()?;
                let cells = parse_paint_cells(&args).map_err(Error::bad_argument)?;
                let mut rows = Vec::with_capacity(cells.len());
                for at in cells {
                    let (material, version) = world
                        .check_cosmetic_paint_cell(at)
                        .map_err(Error::bad_argument)?;
                    world.grid.watch_paint_cell(at);
                    rows.push(json!({
                        "cell": at,
                        "material": material,
                        "paint": world.grid.paint_tint_rgb8(at),
                        "version": version,
                    }));
                }
                Ok(json!({"cells": rows}))
            }
            "paint_commit" | "paint_undo" => {
                const MAX_PAINT_EDITS: usize = 4096;
                let clear = op == "paint_undo";
                let color = if clear {
                    None
                } else {
                    Some(parse_rgb8(&args["color"]).map_err(Error::bad_argument)?)
                };
                let entries = args["edits"].as_array().ok_or_else(|| {
                    Error::bad_argument(
                        "edits must be an array of {cell, expected_version}: supply edits",
                    )
                })?;
                if entries.len() > MAX_PAINT_EDITS {
                    return Err(Error::bad_argument(format!(
                        "Too many paint edits ({} > {MAX_PAINT_EDITS}): reduce brush size",
                        entries.len()
                    )));
                }
                let world = self.world()?;
                // Validate every cell, uniqueness and required version BEFORE mutating (atomic).
                let mut plan = Vec::with_capacity(entries.len());
                let mut seen = BTreeSet::new();
                for item in entries {
                    let at = parse_cell_array(&item["cell"]).map_err(Error::bad_argument)?;
                    if !seen.insert(at) {
                        return Err(Error::bad_argument(format!(
                            "Duplicate cell {at:?} in paint edits: list each cell at most once"
                        )));
                    }
                    let (_, live_ver) = world
                        .check_cosmetic_paint_cell(at)
                        .map_err(Error::bad_argument)?;
                    let expected = item
                        .get("expected_version")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| {
                            Error::bad_argument(format!(
                                "Missing expected_version for cell {at:?}: call paint_preview first"
                            ))
                        })?;
                    if expected != live_ver {
                        return Err(Error::bad_argument(format!(
                            "Stale paint version at {at:?} (expected {expected}, got {live_ver}): re-preview before applying"
                        )));
                    }
                    let next_color = if clear {
                        item.get("restore")
                            .filter(|v| !v.is_null())
                            .map(parse_rgb8)
                            .transpose()
                            .map_err(Error::bad_argument)?
                    } else {
                        color
                    };
                    plan.push((
                        at,
                        Some(expected),
                        next_color,
                        world.grid.paint_tint_rgb8(at),
                    ));
                }
                let mut applied = Vec::with_capacity(plan.len());
                for (at, expected, next_color, prev_color) in plan {
                    let new_ver = world
                        .grid
                        .set_paint_tint(at, next_color, expected)
                        .map_err(Error::bad_argument)?;
                    applied.push(json!({
                        "cell": at,
                        "previous": prev_color,
                        "version": new_ver,
                    }));
                }
                let effects = world.flush_paint();
                Ok(json!({"applied": applied, "effects": effects}))
            }
            "lod_sample" => {
                let at = cell(&args)?;
                let level = int(&args, "level")?;
                if !(0..=i32::from(lod::MAX_LEVEL)).contains(&level) {
                    return Err(Error::new("voxel LOD level must be between 0 and 4"));
                }
                let grid = &mut self.world()?.grid;
                let sample = grid.lod_sample(level as u8, at).map_err(Error::new)?;
                Ok(json!({"level":level,"cell":at,"sample_width":1 << level,
                    "material":sample.material,"opacity":sample.opacity,
                    "density":f64::from(sample.density)/256.0,
                    "density_material":sample.density_material,"children":sample.children,
                    "revision":grid.revision(),"reduction_version":lod::REDUCTION_VERSION}))
            }
            "lod_select" => {
                let view =
                    serde_json_from::<lod_select::View>(args).map_err(Error::bad_argument)?;
                let world = self.world()?;
                let selection = world
                    .lod_selector
                    .select(world.grid.size(), world.lod_origin(), world.voxel, view)
                    .map_err(Error::bad_argument)?;
                Ok(
                    json!({"selection":selection, "generation":world.lod_generation,
                    "revision":world.grid.revision(), "root_limit":lod_select::MAX_ROOTS,
                    "leaf_limit":lod_select::MAX_LEAVES, "visit_limit":lod_select::MAX_VISITS}),
                )
            }
            "lod_mesh" => {
                let tile = cell(&args)?;
                let level = int(&args, "level")?;
                if !(1..=i32::from(lod::MAX_LEVEL)).contains(&level) {
                    return Err(Error::bad_argument(
                        "coarse mesh level must be between 1 and 4",
                    ));
                }
                let world = self.world()?;
                world.invalidate_lod_changes();
                let lod_origin = world.lod_origin();
                let result = world
                    .lod_meshes
                    .poll(
                        lod_mesh::Key {
                            level: level as u8,
                            tile,
                        },
                        &mut world.grid,
                        &world.palette,
                        world.surface,
                        world.voxel,
                    )
                    .map_err(Error::new)?;
                let mut meshes = Vec::new();
                for (glow, group) in result.groups.iter().flatten() {
                    let [x, y, z] = tile;
                    let name = format!(
                        "lod/{level}/{x}/{y}/{z}{}",
                        glow.map_or(String::new(), |m| format!("/glow{m}"))
                    );
                    let mesh = MeshData {
                        name,
                        positions: group.positions.clone(),
                        normals: group.normals.clone(),
                        colors: group.colors.clone(),
                        indices: group.indices.clone(),
                        origin: [0, 1, 2].map(|a| {
                            lod_origin[a]
                                + result.base[a] as f32 * (1 << level) as f32 * world.voxel
                        }),
                        emission: glow
                            .and_then(|m| world.palette.get(m))
                            .map(|m| m.color.map(|c| c * m.emission)),
                        roughness: 0.9,
                        transition_ms: 0,
                        collider: false,
                        collider_kind: ColliderKind::Trimesh,
                        collider_boxes: Vec::new(),
                        member: None,
                        blend: Default::default(),
                        texture_layers: Vec::new(),
                        layers: Vec::new(),
                        gpu: None,
                        uvs: Vec::new(),
                        texture: None,
                        body: None,
                        cull_cell: None,
                    };
                    mesh.check().map_err(Error::new)?;
                    meshes.push(serde_value(&mesh));
                }
                let (dependency_lo, dependency_hi) = result.dependencies();
                Ok(
                    json!({"ready":result.groups.is_some(),"meshes":meshes,"level":level,"tile":tile,
                    "tile_width":lod_mesh::TILE,"base":result.base,"extent":result.extent,
                    "sample_width":1 << level,"samples_ready":result.progress(),"samples_total":result.total(),
                    "base_visit_budget":lod_mesh::BASE_VISITS_PER_POLL,"base_visit_bound":result.visits,
                    "dependency_lo":dependency_lo,"dependency_hi":dependency_hi,
                    "built_revision":result.revision,"revision":world.grid.revision(),
                    "generation":world.lod_generation,"reduction_version":lod::REDUCTION_VERSION}),
                )
            }
            "tile_status" => {
                let at = cell(&args)?;
                let world = self.world()?;
                let tile = at.map(|n| n.div_euclid(MESH_TILE));
                let page = at.map(|n| n.div_euclid(SECTION));
                let ready = world.coverage.epoch != 0
                    && world.coverage.ready(tile, (at, at), &mut |req| {
                        host.call_json("world.mesh_installation", req).ok()
                    });
                let light = world.light_status(at);
                let display = world.inspect_display(tile, &mut |req| {
                    host.call_json("world.mesh_installation", req).ok()
                });
                Ok(
                    json!({"tile":tile,"section":page,"revision":world.grid.revision(),
                    "collision":world.coverage.status(tile),"ready":ready,"display":display,
                    "fixed_readback":world.coverage.epoch != 0,"stream_frame":world.stream_frame,
                    "pending":world.pending.contains(&page),"relight":!light["queued"].is_null(),
                    "light":light}),
                )
            }
            "collision_ready" => {
                let actor = args["actor"].as_str().unwrap_or_default();
                if !self.invokers.iter().any(|id| id == actor) {
                    return Ok(json!({"value":true}));
                }
                let lo = [
                    number(&args, "x0")?,
                    number(&args, "y0")?,
                    number(&args, "z0")?,
                ];
                let hi = [
                    number(&args, "x1")?,
                    number(&args, "y1")?,
                    number(&args, "z1")?,
                ];
                let world = self.world()?;
                let ready = world.check_collision(lo, hi, |request| {
                    host.call_json("world.mesh_installation", request).ok()
                });
                if let Some(reason) = world.sweep_limit {
                    return Ok(json!({"value":false,"reason":reason}));
                }
                Ok(json!({"value":ready}))
            }
            "height" => {
                let (x, z) = (int(&args, "x")?, int(&args, "z")?);
                let top = self.world()?.grid.height_at(x, z).map_or(-1, i64::from);
                Ok(json!({"height": top, "value": top}))
            }
            "walk_step" => {
                let from = triple(&args, ["x", "y", "z"])?;
                let to = triple(&args, ["tx", "ty", "tz"])?;
                let actor = args["actor"].as_str().unwrap_or_default().to_string();
                let height = args["height"].as_f64();
                Ok(self.world()?.walk_step(&actor, from, to, height, |req| {
                    host.call_json("world.mesh_installation", req).ok()
                }))
            }
            "tool_place" | "tool_cell" => {
                if self.world()?.surface == Surface::Smooth {
                    self.cast(&args)
                } else {
                    self.world()?.tool_pick(args, op == "tool_place")
                }
            }
            "capture_stamp" | "preview_stamp" | "show_stamp" | "stamp_info" | "place_stamp" => {
                Ok(self.world()?.stamp(op, args, |path| read_asset(host, path)))
            }
            "material_probe"
            | "material_transition"
            | "material_installed"
            | "material_present" => {
                if !self.render_enabled {
                    return Err(Error::bad_argument(
                        "Material terrain requires fixed 3D colliders: use a native 3D world",
                    ));
                }
                self.world()?.material_op(host, op, args)
            }
            "edit_batch" | "member_edit" | "surface_edit" | "edit_history" => {
                Ok(self.world()?.transact(op, args, |req| {
                    host.call_json("world.mesh_installation", req).ok()
                }))
            }
            "regions" => {
                let after = regions::counter(&args, "after")?.unwrap_or(0);
                Ok(self
                    .world()?
                    .regions_since(after, regions::counter(&args, "generation")?))
            }
            "surface_info" => Ok(json!({"value":pick::details::pick(&args["pick"])})),
            "edit_info" => Ok(json!({"value":self.world()?.history.details(&args)})),
            "last_edit" => {
                let mut last = self.world()?.history.last.clone();
                last.sort_all_objects();
                Ok(json!({"value":last.to_string(),"receipt":last}))
            }
            "surface_pick" => {
                let mut answer = self.world()?.surface_pick(&args, |req| {
                    host.call_json("world.mesh_installation", req).ok()
                })?;
                answer.sort_all_objects();
                answer["value"] = Value::String(answer.to_string());
                Ok(answer)
            }
            "cast" => self.cast(&args),
            "water_cast" => self.water_cast(&args),
            "water_at" => self.water_at(&args),
            "submerged" => self.submerged(&args),
            "break" => self.dig(&args, false),
            "place" => self.dig(&args, true),
            "count" => {
                let world = self.world()?;
                let display = world
                    .distant
                    .handoffs
                    .then(|| host.call_json("world.mesh_display", &json!({})).ok())
                    .flatten();
                Ok(json!({
                    "mesh_display":display,
                    "solid": world.grid.solid_count(),
                    "chunks": world.published.keys().map(|c| [c[0], c[2]]).collect::<BTreeSet<_>>().len(),
                    "column_counts": world.grid.column_counts(),
                    "resident_columns": world.grid.resident_columns(),
                    "drawn_sections": world.published.len(),
                    "resident_sections": world.grid.resident_pages(),
                    "allocated_bytes": world.grid.allocated_bytes(),
                    "gpu_allocated_bytes": world.gpu_buffers.values().flatten().map(|(_, _, words)| u64::from(*words) * 4).sum::<u64>(),
                    "lod_nodes": world.grid.lod_nodes(),
                    "lod_samples": world.grid.lod_samples(),
                    "lod_sample_limit": lod::MAX_SAMPLES,
                    "visual_lod_active":world.lod_publisher.active || world.distant.active(),
                    "visual_lod_tiles":world.lod_publisher.tiles + world.distant.tiles(),
                    "visual_lod_pending":world.lod_publisher.pending() + world.distant.pending(),
                    "relighting":world.relighting(),
                    "visual_lod_revision":if world.distant.active() { world.distant.revision } else { world.lod_publisher.revision },
                    "visual_lod_generation":if world.distant.active() { world.lod_generation } else { world.lod_publisher.generation },
                    "visual_lod_word_limit":if world.distant.active() { lod_far::MAX_WORDS } else { lod_publish::MAX_CUT_WORDS },
                    "lod_mesh_tiles": world.lod_meshes.len(),
                    "lod_mesh_tile_limit": lod_mesh::MAX_TILES,
                    "lod_generation": world.lod_generation,
                    "voxel_revision": world.grid.revision(),
                    "pending_regions": world.regions.pending(),
                    "size": world.grid.size(),
                    "resident": world.grid.resident_pages(),
                    "pending": world.pending.len(),
                    "preset": world.settings.preset,
                    "render_distance": world.settings.render_distance,
                    "ranges":world.range_status(),
                    "distant_chunks": world.settings.distant_chunks,
                    "pregen_distant": world.settings.pregen_distant,
                    "chunk_workers": world.settings.chunk_workers,
                    "blocks": world.registry.ids().len(),
                    "biomes": world.worldgen.biomes.iter().map(|b| b.name.clone()).collect::<Vec<_>>(),
                }))
            }
            // The lists the editor's sourced choice fields offer.
            "choices" => {
                let world = self.world()?;
                let mut names = vec![json!("air")];
                names.extend(
                    world
                        .registry
                        .ids()
                        .into_iter()
                        .filter_map(|id| world.registry.get(id).map(|d| json!(d.name))),
                );
                Ok(json!({"blocks": names}))
            }
            "worldgen.preview" => {
                // The running world, else one built from the project's world
                // resource, which the editor passes as `$project`.
                let built;
                let world = match &self.world {
                    Some(world) => world,
                    None => {
                        let settings = settings_of(host, &args["$project"])?;
                        built = World::new(&settings).map_err(Error::new)?;
                        &built
                    }
                };
                let (text, source) = worldgen_text(host, &args, &world.settings.worldgen_file)?;
                let prefabs = load_prefabs(host, world, &text).map_err(Error::bad_argument)?;
                let mut answer = graph_preview::answer(world, &text, &prefabs, &args)
                    .map_err(Error::bad_argument)?;
                answer["source"] = source;
                Ok(answer)
            }
            "worldgen.catalog" => Ok(graph_catalog::to_json()),
            "worldgen.outline" | "worldgen.set" | "worldgen.expose" => {
                let built;
                let world = match &self.world {
                    Some(world) => world,
                    None => {
                        let settings = settings_of(host, &args["$project"])?;
                        built = World::new(&settings).map_err(Error::new)?;
                        &built
                    }
                };
                let (mut text, origin) = worldgen_text(host, &args, &world.settings.worldgen_file)?;
                if op == "worldgen.set" {
                    let path = args["path"].as_str().unwrap_or("");
                    let spelled = args["value"]
                        .as_str()
                        .ok_or_else(|| Error::bad_argument("value is the new value as text"))?;
                    // `64`, `true` and `"64"` read as JSON; a bare word is a word.
                    let value = blockloom_plugin_sdk::serde_json::from_str::<Value>(spelled)
                        .unwrap_or_else(|_| Value::String(spelled.to_string()));
                    text = graph_source::set(&text, path, &value).map_err(Error::bad_argument)?;
                }
                if op == "worldgen.expose" {
                    let path = args["path"].as_str().unwrap_or("");
                    let name = args["name"].as_str().unwrap_or("");
                    text = graph_source::expose(&text, path, name).map_err(Error::bad_argument)?;
                }
                let source = graph_source::read(&text).map_err(Error::bad_argument)?;
                let mut answer = graph_source::outline(&source);
                // A draft may be half done: the outline still answers, with
                // what stops it from generating.
                let registry = &world.registry;
                answer["checks"] = json!(
                    graph_catalog::check(&text, &|name| registry.state_id(name).is_ok())
                        .unwrap_or_default()
                );
                let compiled = load_prefabs(host, world, &text)
                    .and_then(|prefabs| world.compile_graph(&text, world.seed, &prefabs));
                match compiled {
                    Ok(graph) => {
                        answer["generator"] = json!(format!("{:016x}", graph.generator_id()));
                        answer["problem"] = Value::Null;
                        // What imports cost, and fields that change no cell.
                        answer["density_nodes"] = json!(graph.nodes());
                        answer["max_nodes"] = json!(graphgen::MAX_NODES);
                        answer["exports"] = graph
                            .fanout()
                            .iter()
                            .map(|(name, f)| json!({"name": name, "imports": f.imports, "nodes": f.nodes}))
                            .collect();
                        answer["ignored"] = json!(graph.ignored());
                    }
                    Err(problem) => {
                        answer["generator"] = Value::Null;
                        answer["problem"] = json!(problem);
                    }
                }
                if op != "worldgen.outline" {
                    answer["text"] = text.into();
                } else if origin["kind"] == "file" {
                    // Save compares these exact bytes against the asset under the project lock.
                    answer["source_text"] = text.into();
                }
                answer["source"] = origin;
                // How the editor sets a value on a card, and where it saves.
                let file = args["file"]
                    .as_str()
                    .filter(|f| !f.is_empty())
                    .unwrap_or(&world.settings.worldgen_file);
                answer["edit"] = json!({"command": "set_worldgen_value",
                    "expose": "expose_worldgen_value", "file": file});
                answer["token"] = args["token"].clone();
                Ok(answer)
            }
            "blocks" => {
                let world = self.world()?;
                let blocks: Vec<Value> = world.registry.ids().iter().map(|id| {
                    let def = world.registry.get(*id).unwrap();
                    json!({"id": def.id, "name": def.name, "type": def.type_name,
                        "state": def.state.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json_map::Map<String, Value>>(),
                        "tags": def.tags, "layer": def.layer.name(), "textures": def.textures,
                        "texture_variation": def.texture_variation,
                        "model": format!("{:?}", def.model)})
                }).collect();
                let types: Vec<Value> = world.registry.types().map(|t| {
                    json!({"name": t.name, "first": t.base, "states": t.states(), "default": t.default,
                        "properties": t.properties.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json_map::Map<String, Value>>()})
                }).collect();
                Ok(json!({"blocks": blocks, "types": types}))
            }
            _ => Err(Error::unsupported(op)),
        }?;
        self.lod_generation = self
            .world
            .as_ref()
            .map_or(self.lod_generation, |w| w.lod_generation);
        if let Some(world) = &mut self.world
            && world.stamp_outline.is_some()
            && (op == "place_stamp" || answer["effects"].is_array())
            && (op == "place_stamp" || world.stamp_outdated())
            && let Some(obj) = answer.as_object_mut()
            && let Some(effects) = obj
                .entry("effects")
                .or_insert_with(|| json!([]))
                .as_array_mut()
        {
            effects.extend(world.hide_stamp());
        }
        if ((matches!(
            op,
            "edit_batch"
                | "member_edit"
                | "surface_edit"
                | "edit_history"
                | "place_stamp"
                | "material_transition"
        ) && answer["status"] == "accepted")
            || matches!(
                op,
                "set"
                    | "fill"
                    | "sphere"
                    | "shape"
                    | "carve"
                    | "uncarve"
                    | "embed"
                    | "remove_part"
                    | "set_part"
                    | "generate"
                    | "break"
                    | "place"
                    | "fracture"
                    | "fragment_set"
                    | "fragment_shape"
                    | "fragment_sphere"
                    | "assemble"
                    | "assembly_set"
                    | "assembly_trip"
                    | "assembly_seat"
                    | "assembly_seat_remove"
                    | "dock"
            ))
            && let Some(world) = &self.world
            && world.settings.persistent
            && !world.preview
            && assembly::material::can_save(world).is_ok()
            && let Err(why) = world.autosave(host)
        {
            answer["effects"]
                .as_array_mut()
                .unwrap()
                .push(json!({"effect":"error","message":format!("voxel autosave failed: {why}")}));
        }
        Ok(answer)
    }
}

#[cfg(not(all(target_arch = "wasm32", feature = "embedded")))]
blockloom_plugin_sdk::export_plugin!(Voxel);

// The web player links the plugin and hosts it through this entry.
#[cfg(all(target_arch = "wasm32", feature = "embedded"))]
blockloom_plugin_sdk::linked_plugin!(Voxel, linked_entry);

fn parse_cell_array(value: &Value) -> Result<[i32; 3], String> {
    let arr = value
        .as_array()
        .filter(|a| a.len() == 3)
        .ok_or_else(|| "cell must be a [x, y, z] integer array".to_string())?;
    let mut out = [0i32; 3];
    for (i, item) in arr.iter().enumerate() {
        let v = item
            .as_i64()
            .filter(|n| (*n >= i64::from(i32::MIN)) && (*n <= i64::from(i32::MAX)))
            .ok_or_else(|| "cell coordinates must be 32-bit integers".to_string())?;
        out[i] = v as i32;
    }
    Ok(out)
}

fn parse_paint_cells(args: &Value) -> Result<Vec<[i32; 3]>, String> {
    let items = args["cells"]
        .as_array()
        .ok_or_else(|| "cells must be an array of [x, y, z] coordinates".to_string())?;
    if items.len() > 4096 {
        return Err("Paint preview exceeds 4096 cell limit: shrink the brush".into());
    }
    items.iter().map(parse_cell_array).collect()
}

fn parse_rgb8(value: &Value) -> Result<[u8; 3], String> {
    if let Some(hex) = value.as_str() {
        let hex = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Paint color must be #RRGGBB or [r, g, b]".into());
        }
        let r = u8::from_str_radix(&hex[0..2], 16).map_err(|e| e.to_string())?;
        let g = u8::from_str_radix(&hex[2..4], 16).map_err(|e| e.to_string())?;
        let b = u8::from_str_radix(&hex[4..6], 16).map_err(|e| e.to_string())?;
        return Ok([r, g, b]);
    }
    if let Some(arr) = value.as_array()
        && arr.len() == 3
    {
        let mut out = [0u8; 3];
        for (i, item) in arr.iter().enumerate() {
            let v = item
                .as_u64()
                .filter(|n| *n <= 255)
                .ok_or_else(|| "RGB bytes must be 0 to 255".to_string())?;
            out[i] = v as u8;
        }
        return Ok(out);
    }
    Err("Paint color must be #RRGGBB or [r, g, b]".into())
}

#[cfg(feature = "embedded")]
pub mod embedded;

#[cfg(test)]
mod collision_safety_tests {
    use super::*;

    #[test]
    fn swept_region_waits_for_every_page_and_installation() {
        let mut world = World::new(&Settings {
            streamed: true,
            size: [96.0, 64.0, 96.0],
            ..Settings::default()
        })
        .unwrap();
        let lo = [30.0, 3.0, 4.0];
        let hi = [34.0, 5.0, 6.0];
        assert!(!world.collision_region_ready(lo, hi));
        assert_eq!(
            world.collision_needed,
            BTreeSet::from([[0, 0, 0], [1, 0, 0]])
        );
        world.pending.clear();
        world.collision_ready.insert([0, 0, 0], 0);
        world.stream_frame = 2;
        assert!(
            !world.collision_region_ready(lo, hi),
            "a ready starting chunk is insufficient"
        );
        world.collision_ready.insert([1, 0, 0], 2);
        assert!(
            !world.collision_region_ready(lo, hi),
            "publication has not reached physics yet"
        );
        world.stream_frame = 4;
        assert!(world.collision_region_ready(lo, hi));
        world.pending.insert([1, 0, 0]);
        assert!(
            !world.collision_region_ready(lo, hi),
            "edits invalidate readiness"
        );
        world.pending.clear();
        world.visible.remove(&[1, 0, 0]);
        assert!(
            !world.collision_region_ready(lo, hi),
            "evicted collision must be rebuilt"
        );
    }

    #[test]
    fn extra_sweep_pages_protect_the_seam_then_retire_without_moving_the_viewer() {
        let mut world = World::new(&Settings {
            streamed: true,
            preset: "flat".into(),
            simulation_chunks: 0,
            max_pages: 2,
            vertical_radius: 0,
            size: [192., 32., 32.],
            ..Default::default()
        })
        .unwrap();
        world.generate("flat", 7).unwrap();
        let step = |world: &mut World| {
            world.stream_frame += 1;
            world.invoke(&[[0; 3]]);
            world.flush();
            world.collision_needed.clear();
            assert!(world.grid.resident_pages() <= 2);
        };
        step(&mut world);
        for i in 0..12 {
            let ready = world.collision_region_ready([31., 8., 1.], [33., 10., 1.]);
            if i >= 3 {
                assert!(ready, "seam lost at {i}");
            }
            step(&mut world);
        }
        for _ in 0..12 {
            assert!(world.collision_region_ready([16., 8., 1.], [17., 10., 1.]));
            step(&mut world);
        }
        assert_eq!(world.visible, BTreeSet::from([[0; 3]]));
        assert_eq!(world.grid.resident_pages(), 1);
        assert!(!world.collision_region_ready([0., 8., 1.], [191., 10., 1.]));
        assert_eq!(world.visible, BTreeSet::from([[0; 3]]));
    }

    #[test]
    fn invalid_or_large_sweeps_cannot_bypass_loading_safety() {
        let mut world = World::new(&Settings {
            streamed: true,
            size: [4096.0, 128.0, 4096.0],
            ..Settings::default()
        })
        .unwrap();
        assert!(!world.collision_region_ready([f64::NAN; 3], [1.0; 3]));
        assert!(!world.collision_region_ready([0.0; 3], [4095.0, 127.0, 4095.0]));
        assert!(
            world.collision_region_ready([-10.0; 3], [-2.0; 3]),
            "outside the finite world is real empty space"
        );
    }
}

#[cfg(test)]
mod lighting_tests {
    use super::*;

    fn floor_top_brightness(lighting: bool) -> (f64, f64) {
        let mut world = World::new(&Settings {
            preset: "empty".into(),
            size: [32.0, 32.0, 32.0],
            lighting,
            daylight: 0.0,
            blocks: vec![r##"{"name":"lamp","id":40,"color":"#ffffff","light":14}"##.into()],
            ..Settings::default()
        })
        .unwrap();
        world.flush();
        let stone = world.registry.id_of("stone").unwrap();
        for x in 0..32 {
            for z in 0..32 {
                world.grid.set([x, 0, z], stone);
            }
        }
        world.grid.set([4, 1, 4], 40);
        let (mut lo, mut hi) = (f64::MAX, 0.0f64);
        for effect in world.flush() {
            if effect["effect"] != "mesh" {
                continue;
            }
            let mesh = unpack(&effect);
            for v in 0..mesh.positions.len() / 3 {
                let normal_up = mesh.normals[v * 3 + 1] == 1.0;
                if mesh.positions[v * 3 + 1] == 1.0 && normal_up {
                    let red = f64::from(mesh.colors[v * 4]);
                    lo = lo.min(red);
                    hi = hi.max(red);
                }
            }
        }
        (lo, hi)
    }

    /// Every mesh the world draws, by name, after applying `effects`.
    pub(crate) fn apply(drawn: &mut BTreeMap<String, Value>, effects: Vec<Value>) {
        for effect in effects {
            let name = effect["name"].as_str().unwrap_or_default().to_string();
            match effect["effect"].as_str() {
                Some("mesh") => {
                    drawn.insert(name, effect);
                }
                Some("remove_mesh") => {
                    drawn.remove(&name);
                }
                _ => {}
            }
        }
    }

    #[test]
    fn a_lit_edit_draws_its_tiles_now_and_relights_the_rest_to_match_a_full_redraw() {
        let mut world = World::new(&Settings {
            preset: "island".into(),
            size: [64.0, 48.0, 64.0],
            lighting: true,
            daylight: 0.3,
            blocks: vec![r##"{"name":"lamp","id":40,"color":"#ffffff","light":14}"##.into()],
            ..Settings::default()
        })
        .unwrap();
        world.generate("island", 3).unwrap();
        let mut drawn = BTreeMap::new();
        apply(&mut drawn, world.flush());
        let column = |world: &World, x, z| (0..48).rev().find(|&y| world.grid.get([x, y, z]) != 0);
        let (x, z) = (20, 37);
        let top = column(&world, x, z).unwrap();
        // A hole through the ground and a lamp beside it.
        world.grid.set([x, top, z], 0);
        world.grid.set([x + 1, top + 1, z], 40);
        world.touch([x, top, z], [x + 1, top + 1, z]);
        let now = world.flush();
        let tiles = now
            .iter()
            .filter(|e| e["effect"] == "mesh")
            .map(|e| e["name"].clone());
        let tiles: BTreeSet<_> = tiles
            .map(|n| {
                n.as_str()
                    .unwrap()
                    .split('/')
                    .take(4)
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .collect();
        assert!(tiles.len() <= 2, "{tiles:?}");
        assert!(world.relighting() > 0);
        apply(&mut drawn, now);
        let mut frames = 0;
        while world.relighting() > 0 || !world.pending.is_empty() {
            world.relight_step();
            apply(&mut drawn, world.flush());
            frames += 1;
            assert!(frames < 2_000);
        }
        let mut fresh = BTreeMap::new();
        world.grid.mark_all_dirty();
        apply(&mut fresh, world.flush());
        assert_eq!(
            drawn.keys().collect::<Vec<_>>(),
            fresh.keys().collect::<Vec<_>>()
        );
        for (name, mesh) in &fresh {
            for field in ["positions", "colors", "indices"] {
                assert_eq!(drawn[name][field], mesh[field], "{name} {field}");
            }
        }
    }

    #[test]
    fn a_gpu_meshed_edit_redraws_its_tiles_and_keeps_the_other_buffers() {
        for (label, surface) in [("cubes", Surface::Cubes), ("smooth", Surface::Smooth)] {
            let mut world = World::new(&Settings {
                preset: "island".into(),
                size: [64.0, 48.0, 64.0],
                gpu_meshing: true,
                surface,
                ..Settings::default()
            })
            .unwrap();
            world.generate("island", 3).unwrap();
            let mut drawn = BTreeMap::new();
            let mut live = BTreeSet::new();
            let mut track = |drawn: &mut BTreeMap<String, Value>, effects: Vec<Value>| {
                for effect in &effects {
                    match effect["effect"].as_str() {
                        Some("gpu_buffer") => {
                            live.insert(effect["name"].as_str().unwrap().to_string());
                        }
                        Some("gpu_free") => {
                            live.remove(effect["buffer"].as_str().unwrap());
                        }
                        _ => {}
                    }
                }
                apply(drawn, effects);
                // Every mesh drawn from a GPU buffer still has its buffer.
                for (name, mesh) in drawn.iter() {
                    if let Some(buffer) = mesh["gpu"]["buffer"].as_str().filter(|b| !b.is_empty())
                        && mesh["gpu"]["quads"].is_null()
                    {
                        assert!(live.contains(buffer), "{label} {name} lost {buffer}");
                    }
                }
            };
            track(&mut drawn, world.flush());
            let gpu_drawn = drawn.values().filter(|m| !m["gpu"].is_null()).count();
            assert!(gpu_drawn > 0, "{label} drew nothing on the GPU");
            let column =
                |world: &World, x, z| (0..48).rev().find(|&y| world.grid.get([x, y, z]) != 0);
            let (x, z) = (20, 37);
            let top = column(&world, x, z).unwrap();
            world.grid.set([x, top, z], 0);
            world.touch([x, top, z], [x, top, z]);
            let now = world.flush();
            let tiles: BTreeSet<String> = now
                .iter()
                .filter(|e| e["effect"] == "mesh")
                .map(|e| {
                    let name = e["name"].as_str().unwrap();
                    name.split('/').take(4).collect::<Vec<_>>().join("/")
                })
                .collect();
            assert!(!tiles.is_empty() && tiles.len() <= 2, "{label} {tiles:?}");
            track(&mut drawn, now);
            let mut fresh = BTreeMap::new();
            world.grid.mark_all_dirty();
            apply(&mut fresh, world.flush());
            assert_eq!(
                drawn.keys().collect::<Vec<_>>(),
                fresh.keys().collect::<Vec<_>>(),
                "{label}"
            );
            for (name, mesh) in &fresh {
                for field in ["positions", "indices"] {
                    assert_eq!(drawn[name][field], mesh[field], "{label} {name} {field}");
                }
                assert_eq!(
                    drawn[name]["gpu"]["vertices"], mesh["gpu"]["vertices"],
                    "{label} {name}"
                );
            }
        }
    }

    /// Top faces of the floor that read red, by mesh name, kept across flushes.
    fn red_floor(meshes: &mut BTreeMap<String, Value>, effects: Vec<Value>) -> usize {
        for effect in effects {
            if effect["effect"] == "mesh" {
                meshes.insert(effect["name"].as_str().unwrap().to_string(), effect);
            } else if effect["effect"] == "remove_mesh" {
                meshes.remove(effect["name"].as_str().unwrap());
            }
        }
        let mut red = 0;
        for mesh in meshes.values() {
            let mesh = unpack(mesh);
            for v in 0..mesh.positions.len() / 3 {
                let up = mesh.normals[v * 3 + 1] == 1.0;
                let r = mesh.colors[v * 4];
                let g = mesh.colors[v * 4 + 1];
                if up && mesh.positions[v * 3 + 1] == 1.0 && r > g * 2.0 {
                    red += 1;
                }
            }
        }
        red
    }

    fn glass_hall(colored_sun: bool) -> World {
        let mut world = World::new(&Settings {
            preset: "empty".into(),
            size: [128.0, 48.0, 32.0],
            lighting: true,
            colored_sun,
            sun_direction: [-1.5, -1.0, 0.0],
            blocks: vec![
                r##"{"name":"red_glass","id":41,"color":"#ffffff","layer":"translucent","transmit":"#ff2020"}"##
                    .into(),
            ],
            ..Settings::default()
        })
        .unwrap();
        world.flush();
        let stone = world.registry.id_of("stone").unwrap();
        for x in 0..128 {
            for z in 0..32 {
                world.grid.set([x, 0, z], stone);
            }
        }
        for x in 100..107 {
            for z in 8..15 {
                world.grid.set([x, 30, z], 41);
            }
        }
        world
    }

    #[test]
    fn red_glass_tints_the_sunlit_floor_and_clearing_it_far_away_restores_it() {
        let mut meshes = BTreeMap::new();
        let mut world = glass_hall(true);
        let mut effects = world.flush();
        while world.relighting() > 0 || !world.pending.is_empty() {
            world.relight_step();
            effects.extend(world.flush());
        }
        // The patch lands about 43 cells sunward of the glass, two sections off.
        assert!(red_floor(&mut meshes, effects) > 0);
        let field = light::LightField::compute(
            &world.grid,
            &light::LightRules::new(&world.registry, &world.palette),
            [32, 0, 0],
            [32, 32, 32],
        );
        for x in 100..107 {
            for z in 8..15 {
                world.grid.set([x, 30, z], 0);
            }
        }
        // The far patch relights over the next frames (study 034).
        let mut effects = world.flush();
        while world.relighting() > 0 || !world.pending.is_empty() {
            world.relight_step();
            effects.extend(world.flush());
        }
        assert_eq!(red_floor(&mut meshes, effects), 0);
        // Gameplay light never saw the tint.
        let after = light::LightField::compute(
            &world.grid,
            &light::LightRules::new(&world.registry, &world.palette),
            [32, 0, 0],
            [32, 32, 32],
        );
        for x in 32..64 {
            assert_eq!(field.level([x, 1, 10], 1.0), after.level([x, 1, 10], 1.0));
        }

        let mut plain = BTreeMap::new();
        let mut off = glass_hall(false);
        assert_eq!(red_floor(&mut plain, off.flush()), 0);
    }

    #[test]
    fn a_lamp_lights_the_floor_at_night_and_off_means_flat() {
        let (lo, hi) = floor_top_brightness(true);
        assert!(hi > lo * 10.0, "{lo} {hi}");
        let (lo, hi) = floor_top_brightness(false);
        assert_eq!(lo, hi);
    }
}

#[cfg(test)]
mod tick_tests {
    use super::*;

    fn pond() -> World {
        let mut world = World::new(&Settings {
            preset: "empty".into(),
            size: [32.0, 16.0, 32.0],
            blocks: vec![
                r##"{"name":"water","id":20,"layer":"translucent","color":"#3366cc","fluid":{"rate":1}}"##.into(),
                r##"{"name":"chest","id":40,"entity":{"kind":"chest","slots":4}}"##.into(),
            ],
            ..Settings::default()
        })
        .unwrap();
        world.flush();
        for x in 0..32 {
            for z in 0..32 {
                world.grid.set([x, 0, z], 1);
            }
        }
        world
    }

    #[test]
    fn placed_water_flows_draws_without_a_collider_and_rays_pass_it() {
        let mut world = pond();
        world.flush();
        world.grid.set([8, 1, 8], 20);
        world.touch([8, 1, 8], [8, 1, 8]);
        let mut meshes = Vec::new();
        for _ in 0..20 {
            meshes.extend(world.tick());
        }
        assert_eq!(world.grid.get([10, 1, 8]), 22);
        let water: Vec<_> = meshes
            .iter()
            .filter(|e| e["effect"] == "mesh" && e["name"].as_str().unwrap().contains("glow20"))
            .collect();
        assert!(!water.is_empty());
        assert!(
            water
                .iter()
                .all(|m| m["collider"] == false && m["blend"] == "translucent")
        );
        let hit = ray::cast(&world.grid, [8.5, 5.0, 8.5], [0.0, -1.0, 0.0], 10.0).unwrap();
        assert_eq!(
            hit.cell,
            [8, 0, 8],
            "a ray looks through water to the floor"
        );
        assert!(world.tick_rules.replaceable(world.grid.get([9, 1, 8])));
    }

    #[test]
    fn a_broken_chest_says_what_it_held_and_saves_keep_ticks_and_chests() {
        let mut world = pond();
        world.grid.set([3, 1, 3], 40);
        world.grid.set([5, 1, 5], 40);
        world
            .entities
            .at([3, 1, 3], 40)
            .unwrap()
            .add("apple", 5, 64)
            .unwrap();
        world
            .entities
            .at([5, 1, 5], 40)
            .unwrap()
            .add("stick", 2, 64)
            .unwrap();
        world.grid.set([20, 1, 20], 20);
        world.touch([20, 1, 20], [20, 1, 20]);
        let state = world.checkpoint();
        let (_, _, _, (ticks, entities), _, _) = decode_checkpoint(&world, state).unwrap();
        assert_eq!(ticks.len(), 1);
        assert_eq!(entities.len(), 2);
        world.grid.set([3, 1, 3], 0);
        world.touch([3, 1, 3], [3, 1, 3]);
        let events = std::mem::take(&mut world.events);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["name"], "entity_broken");
        assert_eq!(events[0]["args"], json!(["chest", 3, 1, 3, "apple x5"]));
        assert_eq!(world.last_removed["contents"], "apple x5");
        assert_eq!(world.entities.len(), 1);
    }

    #[test]
    fn worlds_without_tick_rules_stay_idle() {
        let mut world = World::new(&Settings {
            preset: "island".into(),
            ..Settings::default()
        })
        .unwrap();
        world.generate("island", 3).unwrap();
        world.flush();
        assert!(world.tick().is_empty());
    }
}

#[cfg(test)]
mod graph_tests {
    use super::*;

    const GEN: &str = r#"{"constants": {"base": 12},
        "biomes": [{"name": "hills",
          "terrain": {"type": "sum", "inputs": [
            {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 24, "seed": "h"}, 5]},
            {"type": "curve", "points": [[-8, 8], [8, -8]], "input": {"type": "base_height", "name": "base"}}]},
          "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
            {"type": "depth", "layers": [{"thickness": 1, "material": "grass"}]}, "stone"]}},
          "props": [{"positions": {"type": "grid", "spacing": 8, "jitter": 0.5}, "on": ["grass"],
            "prop": {"type": "tree", "trunk": "wood", "leaves": "leaves", "height": 4, "radius": 2}}]}]}"#;

    fn world(streamed: bool) -> World {
        let settings = Settings {
            preset: "graph".into(),
            size: [64.0, 32.0, 64.0],
            streamed,
            worldgen_file: "assets/hills.blockgen".into(),
            ..Settings::default()
        };
        let mut world = World::new(&settings).unwrap();
        world
            .load_graph(GEN, settings.seed, &Default::default())
            .unwrap();
        world.generate("graph", settings.seed).unwrap();
        world
    }

    fn highlands(graph: bool) -> World {
        let settings = Settings {
            size: [16384., f64::from(worldgen::TALL), 16384.],
            packed_terrain: true,
            noise: vec!["noise foothills scale 112 octaves 3 amplitude 44 seed 11".into()],
            palette_colors: vec!["#336699".into(); 32],
            streamed: true,
            preset: "infinite".into(),
            ..Settings::default()
        };
        let mut world = World::new(&settings).unwrap();
        if graph {
            let (text, prefabs) = graphgen::runs::tests::rocks_text();
            world.load_graph(&text, settings.seed, &prefabs).unwrap();
        }
        world.generate("infinite", settings.seed).unwrap();
        world
    }

    #[test]
    fn a_graph_fills_the_sky_over_highlands_land() {
        let bare = highlands(false);
        let mut world = highlands(true);
        // A game's saves pick their own seed: the graph has to follow it.
        world.generate("infinite", 77).unwrap();
        let grown = world
            .grid
            .graph_positions("rocks", [8000; 2], [8600; 2])
            .unwrap();
        let first = highlands(true)
            .grid
            .graph_positions("rocks", [8000; 2], [8600; 2])
            .unwrap();
        assert_ne!(grown, first);
        assert_eq!(world.grid.graph_positions("nothing", [0; 2], [9; 2]), None);

        let mut tops = 0;
        for at in grown.iter().take(6) {
            let [x, _, z] = *at;
            let top = world.grid.height_at(x, z).unwrap();
            if top < worldgen::LAND {
                continue;
            }
            tops += 1;
            assert!(["wood", "bare"].contains(&world.grid.graph_biome_above(x, z).unwrap()));
            assert_ne!(world.grid.get([x, top, z]), 0);
            assert_eq!(world.grid.get([x, top + 1, z]), 0);
            assert!(world.grid.generates_air([x, top + 1, z], [x, top + 9, z]));
            assert!(
                !world
                    .grid
                    .generates_air([x - 3, top - 40, z], [x, top + 9, z])
            );
            for cell in [[x, top, z], [x, 30, z], [x, 520, z]] {
                let before = world.grid.get(cell);
                world.grid.load_page(cell.map(|c| c.div_euclid(32)));
                assert_eq!(world.grid.get(cell), before);
                assert_eq!(world.grid.gather(cell, [1; 3]), [before]);
            }
        }
        assert!(tops > 3, "{tops} of {grown:?}");
        // The land underneath stays its own.
        let mut same = highlands(true);
        for cell in [[8208, 30, 8208], [8300, 44, 8100], [8000, 511, 8000]] {
            assert_eq!(bare.grid.get(cell), same.grid.get(cell));
            same.grid.load_page(cell.map(|c| c.div_euclid(32)));
            assert_eq!(bare.grid.get(cell), same.grid.get(cell));
        }
        assert!(bare.grid.generates_air([0, 512, 0], [200, 3000, 200]));
        assert!(!same.grid.generates_air([0, 500, 0], [0, 520, 0]));
    }

    #[test]
    fn edits_over_highlands_land_survive_with_or_without_a_graph() {
        let mut world = highlands(true);
        let [x, _, z] = *world
            .grid
            .graph_positions("rocks", [8000; 2], [8600; 2])
            .unwrap()
            .iter()
            .find(|p| world.grid.height_at(p[0], p[2]) >= Some(worldgen::LAND))
            .unwrap();
        let top = world.grid.height_at(x, z).unwrap();
        let placed = [x, top + 4, z];
        assert!(world.grid.set([x, top, z], 0));
        assert!(world.grid.set(placed, 7));
        let saved = world.checkpoint();
        // A save from before the project had a graph opens the same way.
        let mut old = highlands(false).checkpoint();
        assert_eq!(old["worldgen"], saved["worldgen"]);
        old["grid"] = saved["grid"].clone();
        for value in [saved, old] {
            world.grid = decode_checkpoint(&world, value).unwrap().0;
            world.attach_generator();
            assert_eq!(world.grid.get([x, top, z]), 0);
            assert_ne!(world.grid.get([x, top - 1, z]), 0);
            assert_eq!(world.grid.height_at(x, z), Some(top + 4));
            let hit = ray::cast_shifted(
                [x, 0, z],
                &world.grid,
                [0.5, (top + 8) as f32, 0.5],
                [0., -1., 0.],
                9.,
            )
            .unwrap();
            assert_eq!((hit.cell, hit.normal), (placed, [0, 1, 0]));
        }
    }

    #[test]
    fn a_graph_above_land_asks_for_highlands() {
        let mut world = World::new(&Settings {
            preset: "infinite".into(),
            streamed: true,
            ..Settings::default()
        })
        .unwrap();
        let why = world.load_graph(GEN, 1, &Default::default()).unwrap_err();
        assert!(why.contains("use the graph preset"), "{why}");
    }

    #[test]
    fn landmarks_ask_for_highlands_land() {
        let settings = Settings {
            landmarks: vec!["pad 0 0".into()],
            ..Settings::default()
        };
        let why = World::new(&settings).err().unwrap();
        assert!(why.contains("turn packed_terrain on"), "{why}");
    }

    #[test]
    fn ordinary_noise_names_do_not_activate_the_highlands() {
        let settings = Settings {
            noise: vec!["noise foothills scale 112 octaves 3 amplitude 44 seed 11".into()],
            preset: "infinite".into(),
            streamed: true,
            distant_chunks: 48,
            ..Settings::default()
        };
        let world = World::new(&settings).unwrap();
        assert!(!world.worldgen.highlands());
        assert!(!world.packed_terrain());
    }

    #[test]
    fn render_distance_keeps_each_viewer_and_their_installed_collision() {
        let mut world = World::new(&Settings {
            preset: "infinite".into(),
            streamed: true,
            size: [1024., 64., 64.],
            render_distance: 32,
            max_pages: 2,
            vertical_radius: 1,
            ..Settings::default()
        })
        .unwrap();
        let centres = [[1, 0, 1], [30, 1, 1]];
        world.invoke(&centres);
        world.pending.clear();
        world
            .published
            .insert(centres[1], BTreeSet::from(["far".into()]));
        world.collision_ready.insert(centres[1], 2);
        for distance in [32, 64, 32] {
            assert!(world.set_render_distance(distance).is_empty());
            assert_eq!(world.visible, BTreeSet::from(centres));
            assert_eq!(world.collision_ready.get(&centres[1]), Some(&2));
            assert!(world.pending.is_empty());
            world.invocation = None;
        }
        world.invoke(&centres[..1]);
        world.set_render_distance(64);
        assert!(!world.visible.contains(&centres[1]));
    }

    #[test]
    fn streaming_makes_at_most_one_graph_page_a_frame() {
        let settings = Settings {
            preset: "graph".into(),
            size: [512.0, 96.0, 512.0],
            streamed: true,
            stream_radius: 2,
            vertical_radius: 1,
            pages_per_tick: 1,
            worldgen_file: "assets/hills.blockgen".into(),
            ..Settings::default()
        };
        let mut world = World::new(&settings).unwrap();
        world
            .load_graph(GEN, settings.seed, &Default::default())
            .unwrap();
        world.generate("graph", settings.seed).unwrap();
        world.invoke(&[[8, 0, 8]]);
        let wanted = world.pending.len();
        assert!(wanted > 10, "{wanted} pages wanted");
        // The first frame only makes the nearest page; nothing draws yet.
        let first = world.flush();
        assert!(first.is_empty(), "{} effects drawn", first.len());
        assert_eq!(world.grid.cached_graph_pages().len(), 1);
        let known = |w: &World| w.grid.resident_pages() + w.grid.cached_graph_pages().len();
        let mut frames = 1;
        let mut meshes = 0;
        while !world.pending.is_empty() {
            let before = known(&world);
            meshes += world
                .flush()
                .iter()
                .filter(|e| e["effect"] == "mesh")
                .count();
            assert!(
                known(&world) <= before + 1,
                "frame {frames} made several pages"
            );
            frames += 1;
            assert!(frames < 4 * wanted, "streaming stalls");
        }
        assert_eq!(world.grid.resident_pages(), wanted);
        assert!(meshes > 0);
    }

    fn deep(min_y: i32, height: f64) -> World {
        let settings = Settings {
            preset: "graph".into(),
            size: [64.0, height, 64.0],
            min_cell: [0.0, f64::from(min_y), 0.0],
            streamed: true,
            worldgen_file: "assets/hills.blockgen".into(),
            ..Settings::default()
        };
        let mut world = World::new(&settings).unwrap();
        world
            .load_graph(GEN, settings.seed, &Default::default())
            .unwrap();
        world.generate("graph", settings.seed).unwrap();
        world
    }

    #[test]
    fn a_world_reaching_below_zero_is_the_same_world_with_rock_under_it() {
        let shallow = world(true);
        let mut deep = deep(-256, 1024.0);
        assert_eq!(deep.grid.min(), [0, -256, 0]);
        let stone = deep.registry.id_of("stone").unwrap();
        let mut trees = 0;
        for x in 0..64 {
            for z in 0..64 {
                for y in 0..32 {
                    let cell = [x, y, z];
                    assert_eq!(shallow.grid.get(cell), deep.grid.get(cell), "{cell:?}");
                    trees += usize::from(deep.grid.get(cell) == 5);
                }
                let top = (-256..96).rev().find(|&y| deep.grid.get([x, y, z]) != 0);
                assert_eq!(deep.grid.height_at(x, z), top, "{x} {z}");
                assert_eq!(deep.grid.get([x, -253, z]), stone, "rock under zero");
            }
        }
        assert!(trees > 20, "trees grew: {trees}");
        // The bottom page loads alone, without the 1024-cell column above it.
        deep.grid.load_page([1, -8, 1]);
        assert_eq!(deep.grid.get([40, -256, 40]), stone);
        assert_eq!(deep.grid.resident_pages(), 1);
        assert_eq!(deep.grid.get([40, -257, 40]), 0, "nothing under the box");
    }

    #[test]
    fn a_dug_cell_in_a_streamed_graph_world_survives_a_save() {
        let mut world = world(true);
        let top = world.grid.height_at(9, 9).unwrap();
        world.grid.set([9, top, 9], 0);
        world.grid = Grid::restore(world.grid.snapshot(), world.palette.len()).unwrap();
        world.attach_generator();
        assert_eq!(world.grid.get([9, top, 9]), 0);
    }

    #[test]
    fn saves_and_hosts_from_another_graph_are_refused_by_name() {
        let first = world(true);
        let saved = first.checkpoint();
        let sections = first.sync_identity();
        let mut same = world(true);
        assert!(decode_checkpoint(&same, saved.clone()).is_ok());
        let mut other = world(true);
        other
            .load_graph(
                &GEN.replace("\"h\"}, 5]", "\"h\"}, 9]"),
                other.seed,
                &Default::default(),
            )
            .unwrap();
        assert_ne!(other.worldgen_id(), first.worldgen_id());
        let why = decode_checkpoint(&other, saved).err().unwrap().to_string();
        assert!(why.contains("another worldgen graph"), "{why}");
        let host = json!({"identity": sections, "sections": []});
        assert!(same.sync_apply(&host).is_ok());
        let why = other.sync_apply(&host).unwrap_err();
        assert!(why.contains("different worldgen graph"), "{why}");
    }

    #[test]
    fn edits_below_zero_survive_a_save() {
        let mut world = deep(-1024, 2048.0);
        world.grid.set([5, -984, 6], 0);
        world.grid.set([5, 476, 6], 1);
        let restored = Grid::restore(world.grid.snapshot(), world.palette.len()).unwrap();
        world.grid = restored;
        world.attach_generator();
        assert_eq!(world.grid.min(), [0, -1024, 0]);
        assert_eq!(world.grid.get([5, -984, 6]), 0);
        assert_eq!(world.grid.get([5, 476, 6]), 1);
        assert_eq!(world.grid.height_at(5, 6), Some(476));
        let stone = world.registry.id_of("stone").unwrap();
        assert_eq!(world.grid.get([5, -983, 6]), stone);
    }

    #[test]
    fn min_cell_says_what_is_wrong() {
        let base = Settings {
            preset: "graph".into(),
            streamed: true,
            min_cell: [0.0, -64.0, 0.0],
            ..Settings::default()
        };
        assert!(World::new(&base).is_ok());
        let bad = |settings: Settings| World::new(&settings).err().unwrap_or_default();
        let at = |y: f64| Settings {
            min_cell: [0.0, y, 0.0],
            ..base.clone()
        };
        assert!(bad(at(-40.0)).contains("multiple"));
        assert!(bad(at(-64.5)).contains("multiple"));
        assert!(bad(at(-f64::from(1 << 25))).contains("within"));
        let island = Settings {
            preset: "island".into(),
            ..base.clone()
        };
        assert!(bad(island).contains("graph and empty"));
        for preset in ["empty", "graph"] {
            let whole = Settings {
                preset: preset.into(),
                streamed: false,
                ..base.clone()
            };
            assert!(World::new(&whole).is_ok(), "{preset}");
        }
        assert_eq!(base.identity()["min_cell"], json!([0.0, -64.0, 0.0]));
    }

    #[test]
    fn a_graph_world_is_the_same_streamed_or_whole() {
        let whole = world(false);
        let streamed = world(true);
        let mut wood = 0;
        for x in 0..64 {
            for z in 0..64 {
                for y in 0..32 {
                    let cell = [x, y, z];
                    assert_eq!(whole.grid.get(cell), streamed.grid.get(cell), "{cell:?}");
                    wood += usize::from(whole.grid.get(cell) == 5);
                }
                assert_eq!(whole.grid.height_at(x, z), streamed.grid.height_at(x, z));
            }
        }
        assert!(wood > 20, "trees grew: {wood}");
        let mut fresh = World::new(&Settings::default()).unwrap();
        assert!(
            fresh
                .generate("graph", 1)
                .unwrap_err()
                .contains("worldgen_file")
        );
    }
}

#[cfg(test)]
mod cosmetic_paint_tests {
    use super::*;

    #[test]
    fn cosmetic_paint_keeps_shape_revision_and_collision_ready_across_section_seam() {
        let settings = Settings {
            preset: "empty".into(),
            size: [64.0, 32.0, 32.0],
            streamed: false,
            solid: true,
            ..Settings::default()
        };
        let mut world = World::new(&settings).unwrap();
        // Build solid stone floor spanning section 0 (x=31) and section 1 (x=32).
        for x in 30..=34 {
            assert!(world.grid.set([x, 0, 0], 1));
        }
        let initial = world.flush();
        assert!(!initial.is_empty());
        let rev_before = world.tile_shape_revs.clone();
        assert!(world.collision_ready.contains_key(&[0, 0, 0]));
        assert!(world.collision_ready.contains_key(&[1, 0, 0]));
        assert!(world.pending.is_empty());

        // Paint cells across x=31 and x=32 with gold tint (unpainted blocks start at version 0).
        let init31 = world.grid.paint_version([31, 0, 0]);
        let init32 = world.grid.paint_version([32, 0, 0]);
        assert_eq!((init31, init32), (0, 0));
        let v31 = world
            .grid
            .set_paint_tint([31, 0, 0], Some([240, 200, 40]), Some(init31))
            .unwrap();
        let v32 = world
            .grid
            .set_paint_tint([32, 0, 0], Some([240, 200, 40]), Some(init32))
            .unwrap();
        assert_eq!((v31, v32), (init31 + 1, init32 + 1));
        // Stale ABA version is rejected without mutating.
        assert!(
            world
                .grid
                .set_paint_tint([31, 0, 0], Some([200, 30, 30]), Some(init31))
                .is_err()
        );
        // Air cell cannot be cosmetically painted.
        assert!(
            world
                .grid
                .set_paint_tint([31, 5, 0], Some([240, 200, 40]), None)
                .is_err()
        );
        // Paint remesh preserves collision_ready, pending, and exact shape_revision!
        let paint_effects = world.flush_paint();
        assert!(paint_effects.len() >= 2);
        assert_eq!(world.tile_shape_revs, rev_before);
        assert!(world.collision_ready.contains_key(&[0, 0, 0]));
        assert!(world.collision_ready.contains_key(&[1, 0, 0]));
        assert!(world.pending.is_empty());
        // Emitted mesh keeps member with identical shape_revision so host reuses collider.
        let mesh = unpack(&paint_effects[0]);
        let member = mesh.member.expect("terrain tile has MeshMember");
        assert_eq!(member.incarnation, 1);
        assert_eq!(member.shape_revision, rev_before[&mesh.name]);

        // Checkpoint bumps to version 4 when tints exist, and round-trips tints and versions.
        let cp = world.checkpoint();
        assert_eq!(cp["version"].as_u64(), Some(CHECKPOINT_VERSION_PAINT));
        let (restored, ..) = decode_checkpoint(&world, cp).unwrap();
        assert_eq!(restored.paint_tint_rgb8([31, 0, 0]), Some([240, 200, 40]));
        assert_eq!(restored.paint_version([31, 0, 0]), v31);
        assert_eq!(restored.paint_tint_rgb8([32, 0, 0]), Some([240, 200, 40]));

        // LAN SectionRecord carries cosmetic paint tints across section sync.
        let rec = world.grid.section_record([0, 0, 0]);
        let mut guest = Grid::new([64, 32, 32]);
        guest.apply_section(&rec, 255).unwrap();
        assert_eq!(guest.paint_tint_rgb8([31, 0, 0]), Some([240, 200, 40]));

        // Undo clears tints while advancing paint_version monotonically.
        let u31 = world
            .grid
            .set_paint_tint([31, 0, 0], None, Some(v31))
            .unwrap();
        let u32 = world
            .grid
            .set_paint_tint([32, 0, 0], None, Some(v32))
            .unwrap();
        assert_eq!((u31, u32), (v31 + 1, v32 + 1));
        assert!(!world.grid.has_paint_tints());
        assert_eq!(
            world.checkpoint()["version"].as_u64(),
            Some(CHECKPOINT_VERSION)
        );
    }

    #[test]
    fn block_swap_invalidates_paint_preview_and_undo_and_duplicates_are_atomic() {
        use blockloom_plugin_api::manifest::Capability;
        use blockloom_plugin_host::{
            native::NativeModule, services::HostServices, storage::MemoryStore,
        };
        use std::collections::BTreeSet;
        use std::sync::Arc;

        let plugin = unsafe {
            NativeModule::from_entry(
                crate::blockloom_plugin_entry_v1,
                BTreeSet::from([Capability::ProjectStorage]),
                HostServices::new("0.0.1")
                    .with_save_store(Arc::new(MemoryStore::default()))
                    .for_plugin("com.blockworked.voxel"),
            )
        }
        .unwrap();
        plugin
            .call_json(
                "world.start",
                &json!({"resources":[{"type_id":"world","payload":{"size":[32,16,32],"preset":"empty"}}]}),
            )
            .unwrap();
        plugin
            .call_json("set", &json!({"x":5,"y":4,"z":5,"material":1}))
            .unwrap();
        let preview = plugin
            .call_json("paint_preview", &json!({"cells":[[5,4,5]]}))
            .unwrap();
        let v_before = preview["cells"][0]["version"].as_u64().unwrap();

        // duplicate cells in one commit fail atomically with zero mutation.
        let dup_edit = json!({"cell":[5,4,5],"expected_version":v_before});
        assert!(
            plugin
                .call_json(
                    "paint_commit",
                    &json!({"color":"#F0C828","edits":[dup_edit.clone(), dup_edit]}),
                )
                .is_err()
        );
        let after_dup = plugin
            .call_json("paint_preview", &json!({"cells":[[5,4,5]]}))
            .unwrap();
        assert!(after_dup["cells"][0]["paint"].is_null());

        // missing expected_version is refused.
        assert!(
            plugin
                .call_json(
                    "paint_commit",
                    &json!({"color":"#F0C828","edits":[{"cell":[5,4,5]}]}),
                )
                .is_err()
        );

        // replacing block invalidates prior preview version.
        plugin
            .call_json("set", &json!({"x":5,"y":4,"z":5,"material":0}))
            .unwrap();
        plugin
            .call_json("set", &json!({"x":5,"y":4,"z":5,"material":3}))
            .unwrap();
        assert!(
            plugin
                .call_json(
                    "paint_commit",
                    &json!({"color":"#F0C828","edits":[{"cell":[5,4,5],"expected_version":v_before}]}),
                )
                .is_err()
        );

        // replacing block after commit also invalidates undo.
        let p2 = plugin
            .call_json("paint_preview", &json!({"cells":[[5,4,5]]}))
            .unwrap();
        let v2 = p2["cells"][0]["version"].as_u64().unwrap();
        let committed = plugin
            .call_json(
                "paint_commit",
                &json!({"color":"#F0C828","edits":[{"cell":[5,4,5],"expected_version":v2}]}),
            )
            .unwrap();
        let v_painted = committed["applied"][0]["version"].as_u64().unwrap();
        plugin
            .call_json("set", &json!({"x":5,"y":4,"z":5,"material":0}))
            .unwrap();
        plugin
            .call_json("set", &json!({"x":5,"y":4,"z":5,"material":2}))
            .unwrap();
        assert!(
            plugin
                .call_json(
                    "paint_undo",
                    &json!({"edits":[{"cell":[5,4,5],"expected_version":v_painted,"restore":"#112233"}]}),
                )
                .is_err()
        );
    }

    #[test]
    fn unpainted_world_stores_zero_paint_versions() {
        let settings = Settings {
            preset: "flat".into(),
            size: [64.0, 32.0, 64.0],
            streamed: false,
            solid: true,
            ..Settings::default()
        };
        let mut world = World::new(&settings).unwrap();
        assert_eq!(world.grid.paint_versions_len(), 0);
        assert!(!world.grid.has_paint_tints());
        let cp = world.checkpoint();
        assert_eq!(cp["version"].as_u64(), Some(CHECKPOINT_VERSION));
        assert!(cp["grid"].get("paint_versions").is_none());
        assert!(cp["grid"].get("paint_tints").is_none());
        // Writing a plain block without any paint preview still stores 0 paint_versions.
        world.grid.set_shaped([10, 4, 10], 1, Shape::Cube);
        assert_eq!(world.grid.paint_versions_len(), 0);
    }
}
