//! A resident, camera-independent horizon for the highlands. Mesh jobs own
//! immutable generator inputs. Only the game thread touches the live grid.
use crate::{
    grid::{Block, SectionAddress as Page},
    palette::Palette,
    worldgen::{self, Worldgen},
};
use blockloom_engine::bevy::{
    asset::RenderAssetUsages,
    camera::primitives::Aabb,
    light::NotShadowCaster,
    mesh::{Indices, MeshTag, PrimitiveTopology},
    platform::{collections::HashMap, time::Instant},
    prelude::*,
    tasks::{AsyncComputeTaskPool, TaskPool, TaskPoolBuilder},
};
use blocks::{Blocks, CORNER, Highlands};
use slice::{Job, pause};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub mod blocks;
mod slice;
#[cfg(target_arch = "wasm32")]
pub(crate) mod web;
#[cfg(any(test, target_arch = "wasm32"))]
mod wire;

type Tile = [i32; 2];
const SPAN: i32 = 4;
const WIDTH: i32 = SPAN * 32;
const WATER: Block = 28;
pub const DEFAULT_RADIUS: i32 = if cfg!(target_arch = "wasm32") { 16 } else { 64 };
pub const MAX_RADIUS: i32 = 200;
const UPLOAD_BYTES: usize = 16 * 1024 * 1024;

// Keep the shared async pool free for lighting and streaming during long flights.
#[derive(Default)]
struct Workers(Option<TaskPool>);
impl Workers {
    fn pool(&mut self) -> &TaskPool {
        if self.0.is_none() {
            let cores = blockloom_engine::bevy::tasks::available_parallelism();
            if !cfg!(target_arch = "wasm32") && cores >= 8 {
                self.0 = Some(
                    TaskPoolBuilder::new()
                        .num_threads((cores * 2 / 3).min(14))
                        .thread_name("Highlands terrain".into())
                        .build(),
                );
            } else {
                return AsyncComputeTaskPool::get();
            }
        }
        self.0.as_ref().unwrap()
    }
}

/// The packed batch for faces that are never cut out.
const SOLID: usize = 0;

struct Source {
    seed: u32,
    /// Texture slots with a see-through texel, tops then sides.
    cutouts: u64,
    terrain: Worldgen,
    /// Fills the cells above the land.
    above: Option<Arc<crate::graphgen::Graph>>,
    texels: u16,
    packed: bool,
    ids: BTreeMap<String, Block>,
    palette: Palette,
    pack: crate::pack::Pack,
    size: [i32; 3],
    origin: [f32; 3],
}
type Edits = Vec<(Page, Block)>;

#[derive(Default)]
struct Input {
    shift: [i32; 3],
    generation: Option<(u64, i64)>,
    reset: Option<Arc<Source>>,
    #[cfg(target_arch = "wasm32")]
    parallel: bool,
    centre: Tile,
    radius: i32,
    near: BTreeSet<Page>,
    changes: BTreeMap<Tile, Arc<Edits>>,
    stop: bool,
}

thread_local! {
    static INPUT: RefCell<Input> = RefCell::default();
    static COUNTS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}
pub fn counts() -> (usize, usize) {
    COUNTS.get()
}
pub(crate) fn stop() {
    INPUT.with_borrow_mut(|i| {
        *i = Input {
            stop: true,
            ..default()
        }
    });
    COUNTS.set((0, 0));
}
fn tile([x, _, z]: Page) -> Tile {
    [x.div_euclid(SPAN), z.div_euclid(SPAN)]
}

pub(crate) fn submit(w: &crate::World, dirty: BTreeSet<Page>) {
    INPUT.with_borrow_mut(|i| {
        let id = (w.lod_generation, w.seed);
        let fresh = i.generation != Some(id);
        if fresh {
            let mut source = Source {
                cutouts: 0,
                seed: worldgen::seed32(w.seed),
                terrain: w.worldgen.clone(),
                above: w.grid.graph().cloned(),
                texels: w.settings.lighting_texels,
                packed: w.packed_terrain(),
                ids: w.registry.defs().map(|d| (d.name.clone(), d.id)).collect(),
                palette: w.palette.clone(),
                pack: w.registry.pack.clone(),
                size: w.grid.max(),
                origin: w.origin,
            };
            source.cutouts = source.find_cutouts();
            *i = Input {
                generation: Some(id),
                #[cfg(target_arch = "wasm32")]
                parallel: web::configure(w, &source),
                reset: Some(Arc::new(source)),
                ..default()
            };
        }
        i.shift = w.shift;
        i.centre = [w.centre[0], w.centre[2]];
        i.radius = w.settings.distant_chunks.min(MAX_RADIUS);
        if w.packed_terrain() {
            i.near.clear();
        } else {
            i.near.retain(|p| w.published.contains_key(p));
            i.near.extend(w.published.keys().copied());
        }
        let mut affected: BTreeSet<_> = dirty.into_iter().map(tile).collect();
        if fresh {
            affected.extend(w.grid.authored_pages().map(tile));
        }
        for t in affected {
            let [x, z] = t.map(|v| v * WIDTH);
            let edits = w.grid.horizon_edits(x, z, WIDTH);
            i.changes.insert(t, Arc::new(edits));
        }
    });
}

struct Piece<M = Mesh> {
    bytes: usize,
    base: i32,
    page: Option<Page>,
    mesh: M,
    bounds: Aabb,
    face: usize,
    solid: bool,
}
type Batch = Piece<Vec<[u32; 4]>>;

impl Batch {
    fn render(self) -> Piece {
        Piece {
            bytes: self.bytes,
            base: self.base,
            page: self.page,
            mesh: geometry(self.mesh),
            bounds: self.bounds,
            face: self.face,
            solid: self.solid,
        }
    }
}

struct Part {
    page: Option<Page>,
    face: usize,
    entity: Entity,
    /// No texel here is ever cut out, so depth needs no fragment shader.
    solid: bool,
}
struct Resident {
    bytes: usize,
    stride: i32,
    sides: Sides,
    parts: Vec<Part>,
}
#[derive(Default)]
struct Horizon {
    shift: [i32; 3],
    source: Option<Arc<Source>>,
    edits: BTreeMap<Tile, Arc<Edits>>,
    region: Option<(Tile, i32)>,
    wanted: BTreeMap<Tile, i32>,
    waiting: Vec<Tile>,
    running: BTreeMap<Tile, (i32, Sides, Job)>,
    live: BTreeMap<Tile, Resident>,
    /// First-ring meshes temporarily covered by exact tiles.
    covered: BTreeMap<Tile, Resident>,
    material: Handle<Blocks>,
    /// The same surface for parts without cutouts, once they stop fading.
    solid: Handle<Blocks>,
    fading: BTreeMap<Tile, (Resident, f32)>,
    near: BTreeSet<Page>,
    workers: Workers,
    /// The view has filled in once, so what is left can come in gradually.
    settled: bool,
    trace: bool,
    started: Option<std::time::Instant>,
}

fn distance(t: Tile, centre: Tile) -> i32 {
    let [x, z] = [0, 1].map(|a| {
        let start = t[a] * SPAN;
        centre[a] - centre[a].clamp(start, start + SPAN - 1)
    });
    x.saturating_mul(x).saturating_add(z.saturating_mul(z))
}
/// One bit per face direction. A packed tile leaves out the walls that point
/// away from the player from everywhere nearby.
type Sides = u8;
const ALL_SIDES: Sides = 0b11_1111;
/// Chunks of travel a mesh keeps in hand, and the slack before one is remade.
const SIDES_BUILT: i32 = 12;
const SIDES_KEPT: i32 = 4;

fn sides(t: Tile, centre: Tile, stride: i32, margin: i32) -> Sides {
    // Exact and first-ring tiles also cast shadows with their far walls.
    if stride <= 1 {
        return ALL_SIDES;
    }
    let mut seen = 0b00_1100;
    for (axis, faces) in [(0, 0), (1, 4)] {
        let start = t[axis] * SPAN;
        if centre[axis] < start + SPAN + margin {
            seen |= 1 << faces;
        }
        if centre[axis] >= start - margin {
            seen |= 2 << faces;
        }
    }
    seen
}

fn plan(centre: Tile, radius: i32, size: [i32; 3]) -> BTreeMap<Tile, i32> {
    let mut wanted = BTreeMap::new();
    let range = |a: usize, limit: i32| {
        if size[1] == worldgen::TALL {
            return (centre[a] - radius).div_euclid(SPAN)..=(centre[a] + radius).div_euclid(SPAN);
        }
        (centre[a] - radius).div_euclid(SPAN).max(0)
            ..=(centre[a] + radius)
                .div_euclid(SPAN)
                .min((limit - 1) / WIDTH)
    };
    for z in range(1, size[2]) {
        for x in range(0, size[0]) {
            let t = [x, z];
            let d = distance(t, centre);

            // Every tile intersecting the 5x5 near square can hand off by section.
            let stride = match d {
                0..=8 => 0, // Exact, split into independently maskable simulation pages.
                9..=324 => 1,
                325..=1444 => 2,
                1445..=4624 => 4,
                4625..=10000 => 8,
                10001..=25600 => 16,
                _ => 32,
            };
            wanted.insert(t, stride);
        }
    }
    wanted
}

// Keep the finer mesh for one extra chunk on retreat. Returning across
// the boundary can then reuse it without another job or crossfade.
fn retain_detail(wanted: &mut BTreeMap<Tile, i32>, previous: &BTreeMap<Tile, i32>, centre: Tile) {
    for (t, stride) in wanted {
        let Some(&old) = previous.get(t) else {
            continue;
        };
        let limit = match (old, *stride) {
            (1, 2) => 19,
            (2, 4) => 39,
            (4, 8) => 69,
            (8, 16) => 101,
            (16, 32) => 161,
            _ => continue,
        };
        if distance(*t, centre) <= limit * limit {
            *stride = old;
        }
    }
}

/// Whether an edit has left this tile's mesh out of date.
fn edited(live: &BTreeMap<Tile, Resident>, t: Tile) -> bool {
    live.get(&t).is_some_and(|old| old.stride < 0)
}

fn set_mask(world: &mut World, tile: &Resident, cut: u32) {
    for part in &tile.parts {
        if let Some(mut tag) = world.get_mut::<MeshTag>(part.entity)
            && tag.value != cut
        {
            tag.value = cut;
        }
    }
}
fn remove(world: &mut World, tile: Resident) {
    for part in tile.parts {
        let _ = world.despawn(part.entity);
    }
}
// A dithered fade cuts pixels out, so it needs the masked material.
fn set_solid(world: &mut World, tile: &Resident, material: &Handle<Blocks>) {
    for part in tile.parts.iter().filter(|part| part.solid) {
        if let Ok(mut entity) = world.get_entity_mut(part.entity) {
            entity.insert(MeshMaterial3d(material.clone()));
        }
    }
}
// Keep the reverse faces that cast shadows across the camera frustum.
fn caster(t: Tile, centre: Tile) -> bool {
    // Ten 32-block chunks of shadow range plus two for offscreen casters.
    const RADIUS: i32 = 10 + 2;
    distance(t, centre) <= RADIUS * RADIUS
}
fn visibility(
    near: &BTreeSet<Page>,
    page: Option<Page>,
    t: Tile,
    face: usize,
    centre: Tile,
) -> Visibility {
    let behind = match face {
        0 => centre[0] >= (t[0] + 1) * SPAN,
        1 => centre[0] < t[0] * SPAN,
        4 => centre[1] >= (t[1] + 1) * SPAN,
        5 => centre[1] < t[1] * SPAN,
        _ => false,
    };
    if (behind && !caster(t, centre)) || page.is_some_and(|p| near.contains(&p)) {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    }
}

pub(crate) fn install(app: &mut App) {
    if app.world().contains_resource::<Assets<StandardMaterial>>() {
        blocks::install(app);
        app.add_systems(Update, render);
    }
}
fn render(world: &mut World, mut state: Local<Horizon>) {
    if !world.contains_resource::<Assets<Mesh>>()
        || !world.contains_resource::<Assets<StandardMaterial>>()
    {
        return;
    }
    INPUT.with_borrow_mut(|i| state.advance(world, i));
}
impl Horizon {
    // Exact tiles cover at most two rows and two columns. Keep at most 4 MiB under each.
    fn cover(&mut self, world: &mut World, t: Tile, old: Resident) {
        if old.bytes > 4 * 1024 * 1024 {
            remove(world, old);
            return;
        }
        for part in &old.parts {
            world
                .entity_mut(part.entity)
                .insert((Visibility::Hidden, NotShadowCaster));
        }
        self.covered.insert(t, old);
    }

    fn uncover(&mut self, world: &mut World, i: &Input) {
        for (t, old) in std::mem::take(&mut self.covered) {
            let stride = self.wanted.get(&t);
            // Edits invalidate both meshes, including the hidden one.
            if self.live[&t].stride != 0 || !matches!(stride, Some(0 | 1)) {
                remove(world, old);
            } else if stride == Some(&0) {
                self.covered.insert(t, old);
            } else {
                set_mask(world, &old, 16);
                set_solid(world, &old, &self.solid);
                for part in &old.parts {
                    let mut entity = world.entity_mut(part.entity);
                    entity.insert(visibility(&i.near, part.page, t, part.face, i.centre));
                    if caster(t, i.centre) {
                        entity.remove::<NotShadowCaster>();
                    }
                }
                remove(world, self.live.insert(t, old).unwrap());
            }
        }
    }

    fn advance(&mut self, world: &mut World, i: &mut Input) {
        if i.stop || i.reset.is_some() {
            for (_, old) in std::mem::take(&mut self.live)
                .into_iter()
                .chain(std::mem::take(&mut self.covered))
            {
                remove(world, old);
            }
            for (_, (old, _)) in std::mem::take(&mut self.fading) {
                remove(world, old);
            }
            let workers = std::mem::take(&mut self.workers);
            *self = Self {
                workers,
                ..default()
            };
            i.stop = false;
            self.source = i.reset.take();
            self.trace = std::env::var_os("VOXEL_LOD_TRACE").is_some();
            if let Some(source) = &self.source {
                let crown = blocks::fallback_leaves();
                let mut pixels = Vec::with_capacity(64 * 1024);
                let colors = std::array::from_fn(|slot| {
                    let variation = u8::from(crate::pack::turns((slot % 32) as Block, slot < 32));
                    let (rgba, rgb) = source.layer(slot, &crown);
                    pixels.extend_from_slice(rgba);
                    // Bit 2 lets opaque layers skip sampling in depth and shadow passes.
                    let masked = (source.cutouts >> slot & 1) as u8;
                    rgb.extend(f32::from(variation | masked << 2))
                });
                let tiles = blocks::texture(world, pixels, 64);
                let highlands = Highlands {
                    colors,
                    texels: f32::from(source.texels),
                    tiles,
                    grid: Vec3::from_array(source.origin)
                        .as_ivec3()
                        .extend(source.seed as i32),
                };
                let mut materials = world.resource_mut::<Assets<Blocks>>();
                [self.material, self.solid] =
                    [AlphaMode::Mask(0.5), AlphaMode::Opaque].map(|alpha_mode| {
                        materials.add(Blocks {
                            base: StandardMaterial {
                                perceptual_roughness: 1.0,
                                reflectance: 0.0,
                                alpha_mode,
                                ..default()
                            },
                            extension: highlands.clone(),
                        })
                    });
            }
        }
        if self.shift != i.shift {
            let delta = IVec3::from_array(self.shift) - IVec3::from_array(i.shift);
            self.shift = i.shift;
            let mut materials = world.resource_mut::<Assets<Blocks>>();
            for handle in [&self.material, &self.solid] {
                if let Some(mut m) = materials.get_mut(handle) {
                    m.extension.grid += delta.extend(0);
                }
            }
            for resident in self
                .live
                .values()
                .chain(self.covered.values())
                .chain(self.fading.values().map(|(r, _)| r))
            {
                for part in &resident.parts {
                    if let Some(mut t) = world.get_mut::<Transform>(part.entity) {
                        t.translation += delta.as_vec3();
                    }
                }
            }
        }
        let dt = world.resource::<Time>().delta_secs().min(0.05);
        self.fading.retain(|t, (old, age)| {
            *age += dt;
            let new = &self.live[t];
            let cut = (*age / 0.32).clamp(0., 1.);
            let cut = (cut * cut * (3. - 2. * cut) * 16.).round() as u32;
            set_mask(world, new, cut);
            if cut == 16 {
                set_solid(world, new, &self.solid);
                for part in old.parts.drain(..) {
                    let _ = world.despawn(part.entity);
                }
                return false;
            }
            set_mask(world, old, cut + 16);
            true
        });
        let Some(source) = self.source.clone() else {
            return;
        };
        let region = (i.centre, i.radius);
        let previous = self.region.map_or(i.centre, |r| r.0);
        let refresh = self.region != Some(region) || !i.changes.is_empty();
        if refresh {
            for (t, edits) in std::mem::take(&mut i.changes) {
                if edits.is_empty() {
                    self.edits.remove(&t);
                } else {
                    self.edits.insert(t, edits);
                }
                self.running.remove(&t);
                if let Some(old) = self.live.get_mut(&t) {
                    old.stride = -1;
                }
            }
            self.region = Some(region);
            let mut wanted = plan(i.centre, i.radius, source.size);
            if source.packed {
                retain_detail(&mut wanted, &self.wanted, i.centre);
            }
            self.wanted = wanted;
            self.uncover(world, i);
            self.running.retain(|t, (s, seen, _)| {
                self.wanted.get(t) == Some(s) && sides(*t, i.centre, *s, SIDES_KEPT) & !*seen == 0
            });
            let gone: Vec<_> = self
                .live
                .keys()
                .filter(|t| !self.wanted.contains_key(*t))
                .copied()
                .collect();
            for t in gone {
                remove(world, self.live.remove(&t).unwrap());
                if let Some((old, _)) = self.fading.remove(&t) {
                    remove(world, old);
                }
            }
            self.waiting = self
                .wanted
                .iter()
                .filter(|(t, s)| {
                    !self.running.contains_key(*t)
                        && self.live.get(*t).is_none_or(|old| {
                            old.stride != **s
                                || sides(**t, i.centre, **s, SIDES_KEPT) & !old.sides != 0
                        })
                })
                .map(|(&t, _)| t)
                .collect();
            // A long jump can leave tiles showing no walls: remake those first,
            // with the ones an edit left out of date.
            self.waiting.sort_by_key(|&t| {
                let whole = self.live.get(&t).is_none_or(|old| {
                    old.stride >= 0 && sides(t, i.centre, 2, 0) & !old.sides == 0
                });
                std::cmp::Reverse((whole, distance(t, i.centre), t))
            });
            self.settled &= !self.waiting.iter().any(|t| {
                !self.live.contains_key(t) && distance(*t, i.centre) * 4 < i.radius * i.radius
            });
            if self.trace {
                self.started = Some(std::time::Instant::now());
                eprintln!(
                    "horizon centre {:?} resident {} queued {} in flight {}",
                    i.centre,
                    self.live.len(),
                    self.waiting.len(),
                    self.running.len()
                );
            }
        }
        if self.near != i.near || previous != i.centre {
            for (&t, item) in self
                .live
                .iter()
                .chain(self.fading.iter().map(|(key, (old, _))| (key, old)))
            {
                if previous == i.centre && item.stride > 0 && !self.edits.contains_key(&t) {
                    continue;
                }
                let casts = caster(t, i.centre);
                let changed = caster(t, previous) != casts;
                for &Part {
                    page, face, entity, ..
                } in &item.parts
                {
                    if changed {
                        if casts {
                            world.entity_mut(entity).remove::<NotShadowCaster>();
                        } else {
                            world.entity_mut(entity).insert(NotShadowCaster);
                        }
                    }
                    let v = visibility(&i.near, page, t, face, i.centre);
                    if v != visibility(&self.near, page, t, face, previous)
                        && let Some(mut old) = world.get_mut::<Visibility>(entity)
                    {
                        *old = v;
                    }
                }
            }
            self.near.clone_from(&i.near);
        }
        let mut ready = Vec::new();
        let end = Instant::now() + slice::budget(self.settled, self.live.len(), self.wanted.len());
        let mut finished: Vec<_> = self
            .running
            .iter()
            .filter(|(_, (_, _, job))| job.can_poll())
            .map(|(&t, _)| t)
            .collect();
        finished.sort_unstable_by_key(|&t| (distance(t, i.centre), t));
        let mut bytes = 0;
        for t in finished {
            let (stride, seen, job) = self.running.get_mut(&t).unwrap();
            let gradual = !edited(&self.live, t);
            if let Some(parts) = job.poll(gradual.then_some(end)) {
                let size = parts.iter().map(|piece| piece.bytes).sum::<usize>();
                bytes += size;
                ready.push((t, *stride, *seen, size, parts));
                if bytes >= UPLOAD_BYTES {
                    break;
                }
            }
        }
        for (t, stride, seen, bytes, parts) in ready {
            self.running.remove(&t);
            let mut entities = Vec::new();
            let fade = self
                .live
                .get(&t)
                .is_some_and(|old| old.stride > 0 && stride > 0 && old.stride != stride);
            if let Some((old, _)) = self.fading.remove(&t) {
                remove(world, old);
            }
            let mut origin = source.origin;
            origin[0] += (t[0] * WIDTH - self.shift[0]) as f32;
            origin[2] += (t[1] * WIDTH - self.shift[2]) as f32;
            for Piece {
                base,
                page,
                mesh,
                bounds,
                face,
                solid,
                ..
            } in parts
            {
                let handle = world.resource_mut::<Assets<Mesh>>().add(mesh);
                let entity = world
                    .spawn((
                        Mesh3d(handle),
                        bounds,
                        MeshTag::new(if fade { 0 } else { 16 }),
                        MeshMaterial3d(if solid && !fade {
                            self.solid.clone()
                        } else {
                            self.material.clone()
                        }),
                        Transform::from_translation(
                            Vec3::from_array(origin) + Vec3::Y * base as f32,
                        ),
                        visibility(&self.near, page, t, face, i.centre),
                    ))
                    .id();
                if !caster(t, i.centre) {
                    world.entity_mut(entity).insert(NotShadowCaster);
                }
                entities.push(Part {
                    page,
                    face,
                    entity,
                    solid,
                });
            }
            if let Some(old) = self.live.insert(
                t,
                Resident {
                    bytes,
                    stride,
                    sides: seen,
                    parts: entities,
                },
            ) {
                if fade {
                    set_solid(world, &old, &self.material);
                    self.fading.insert(t, (old, 0.));
                } else if cfg!(target_arch = "wasm32")
                    && source.packed
                    && stride == 0
                    && old.stride == 1
                {
                    self.cover(world, t, old);
                } else {
                    remove(world, old);
                }
            }
        }
        let pool = self.workers.pool();
        #[cfg(target_arch = "wasm32")]
        let capacity = if i.parallel {
            blockloom_engine::compute::capacity()
        } else {
            0
        };
        #[cfg(not(target_arch = "wasm32"))]
        let capacity = 0;
        let jobs = if cfg!(target_arch = "wasm32") {
            capacity.max(1)
        } else {
            (pool.thread_num() * 3).clamp(8, 48)
        };
        while let Some(&t) = self.waiting.last()
            && (self.running.len() < jobs || capacity == 0 && slice::HERE && edited(&self.live, t))
        {
            let source = source.clone();
            let edits = self.edits.get(&t).cloned().unwrap_or_default();
            let stride = self.wanted[&t];
            let seen = if source.packed {
                sides(t, i.centre, stride, SIDES_BUILT)
            } else {
                ALL_SIDES
            };
            #[cfg(target_arch = "wasm32")]
            let ticket = if capacity > 0 {
                let Some(ticket) = web::submit(t, stride, seen, &edits) else {
                    break;
                };
                Some(ticket)
            } else {
                None
            };
            self.waiting.pop();
            let build = async move { source.build(t, stride, seen, &edits).await };
            #[cfg(target_arch = "wasm32")]
            let job = match ticket {
                Some(ticket) => Job::Remote(ticket, Box::pin(build)),
                None => Job::here(build),
            };
            #[cfg(not(target_arch = "wasm32"))]
            let job = Job::new(pool, build);
            self.running.insert(t, (stride, seen, job));
        }
        let counts = (self.live.len(), self.waiting.len() + self.running.len());
        self.settled |= counts.1 == 0;
        if self.trace && counts.1 == 0 && counts != COUNTS.get() {
            eprintln!(
                "horizon ready {} tiles, {} meshes in {:?}",
                counts.0,
                self.live.values().map(|r| r.parts.len()).sum::<usize>(),
                self.started.map(|t| t.elapsed()).unwrap_or_default()
            );
        }
        COUNTS.set(counts);
        for mut projection in world
            .query_filtered::<&mut Projection, With<blockloom_engine::WorldCamera>>()
            .iter_mut(world)
        {
            if let Projection::Perspective(p) = &*projection
                && p.far < 12288.
                && let Projection::Perspective(p) = &mut *projection
            {
                p.far = 12288.;
            }
        }
    }
}

// 22 bits for coordinates in a 129 x 129 x 129 lattice, 3 for face orientation,
// 5 for the block and 2 for the shade. See blocks.wesl.
#[derive(Default)]
struct Surface {
    quads: Vec<[u32; 4]>,
}

fn orientation(corner: u32) -> u32 {
    let tag = corner >> 22 & 7;
    if tag < 6 {
        tag
    } else {
        ((tag & 1) * 32 + (corner >> 25 & 31)) % 6
    }
}

fn winding(start: u32, face: u32) -> [u32; 6] {
    let order = if face & 1 != 0 {
        [0, 1, 2, 0, 2, 3]
    } else {
        [0, 2, 1, 0, 3, 2]
    };
    order.map(|i| start + i)
}

const SHORT_QUADS: usize = (u16::MAX as usize + 1) / 4;

// Four packed vertices and six indices per rectangle on the GPU.
fn upload_bytes(count: usize) -> usize {
    count * (16 + if count <= SHORT_QUADS { 12 } else { 24 })
}

// Generate indices only for the final rectangles, after splitting and welding.
fn geometry(quads: Vec<[u32; 4]>) -> Mesh {
    let count = quads.len();
    let orders = quads
        .iter()
        .enumerate()
        .map(|(i, q)| winding(i as u32 * 4, orientation(q[0])));
    let indices = if count <= SHORT_QUADS {
        Indices::U16(
            orders
                .map(|q| q.map(|i| i as u16))
                .collect::<Vec<_>>()
                .into_flattened(),
        )
    } else {
        Indices::U32(orders.collect::<Vec<_>>().into_flattened())
    };
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(CORNER, quads.into_flattened())
    .with_inserted_indices(indices)
}

impl Surface {
    fn face(&mut self, lo: [i32; 3], hi: [i32; 3], face: usize, id: Block, shade: u32) {
        let axis = face / 2;
        let u = (axis + 1) % 3;
        let v = (axis + 2) % 3;
        // Face values 6 and 7 encode sixty-four material/face variants without a larger vertex.
        let tag = if id <= 32 {
            face as u32 | u32::from(id & 31) << 3
        } else {
            let variant = u32::from(id - 33) * 6 + face as u32;
            6 | (variant >> 5) | ((variant & 31) << 3)
        };
        let code = tag << 22 | shade << 30;
        let mut p = lo;
        if face & 1 != 0 {
            p[axis] = hi[axis];
        }
        let base = (p[0] + 129 * (p[1] + 129 * p[2])) as u32 | code;
        let delta = |a: usize| ((hi[a] - lo[a]) * [1, 129, 16641][a]) as u32;
        let mut quad = [
            base,
            base + delta(u),
            base + delta(u) + delta(v),
            base + delta(v),
        ];
        // The top corners follow the fluid level. Bottom edges meet the cell below.
        if (WATER..=32).contains(&id) && axis != 1 {
            quad[0] |= 3 << 30;
            quad[if axis == 0 { 3 } else { 1 }] |= 3 << 30;
        }
        self.quads.push(quad);
    }
    /// Splits into square columns `width` blocks wide.
    fn split(self, width: i32) -> Vec<Self> {
        if width >= WIDTH {
            return vec![self];
        }
        let across = (WIDTH / width) as usize;
        let mut cells: Vec<Self> = default();
        cells.resize_with(across * across, default);
        for quad in self.quads {
            let [x, z] = [1, 16641].map(|unit| {
                let at = |v: u32| (v & 0x3fffff) / unit % 129;
                // A far wall on the edge counts as the next column's.
                ((at(quad[0]) + at(quad[2])) as i32 / 2 / width).min(across as i32 - 1) as usize
            });
            cells[z * across + x].quads.push(quad);
        }
        cells
    }
    /// Joins quads that share a whole edge and look the same into rectangles.
    /// Color comes from the world position, so the pixels don't change.
    fn weld(&mut self) {
        let quads = &mut self.quads;
        let mut starts = HashMap::with_capacity(quads.len());
        // Each quad's first edge, and the opposite one that can meet another's.
        for [a, b, c, d] in [[0, 1, 3, 2], [0, 3, 1, 2]] {
            starts.clear();
            starts.extend(quads.iter().enumerate().map(|(i, q)| ((q[a], q[b]), i)));
            for i in 0..quads.len() {
                if starts.get(&(quads[i][a], quads[i][b])) != Some(&i) {
                    continue;
                }
                while let Some(next) = starts.remove(&(quads[i][c], quads[i][d])) {
                    [quads[i][c], quads[i][d]] = [quads[next][c], quads[next][d]];
                    quads[next] = [u32::MAX; 4];
                }
            }
            quads.retain(|q| *q != [u32::MAX; 4]);
        }
    }
    fn finish(
        mut self,
        base: i32,
        page: Option<Page>,
        face: usize,
        solid: bool,
        parts: &mut Vec<Batch>,
    ) {
        if self.quads.is_empty() {
            return;
        }
        self.weld();
        let mut lo = [128; 3];
        let mut hi = [0; 3];
        for &[a, _, c, _] in &self.quads {
            let xyz = |corner: u32| {
                let k = corner & 0x3fffff;
                [k % 129, k / 129 % 129, k / 16641]
            };
            let (min, max) = (xyz(a), xyz(c));
            for i in 0..3 {
                lo[i] = lo[i].min(min[i]);
                hi[i] = hi[i].max(max[i]);
            }
        }
        let bounds = Aabb::from_min_max(
            Vec3::from_array(lo.map(|n| n as f32)) - Vec3::Y,
            Vec3::from_array(hi.map(|n| n as f32)),
        );
        parts.push(Batch {
            bytes: upload_bytes(self.quads.len()),
            base,
            page,
            mesh: self.quads,
            bounds,
            face,
            solid,
        });
    }
}

// A bit for each occupied height. Isolated voxels, roofs and holes are
// ordinary bits, so the surface pass never needs a separate skyline proxy.
struct Stack {
    col: worldgen::Column,
    solid: u128,
    water: u128,
    foliage: u128,
    upper: [u128; 3],
    above: bool,
    below: bool,
    changed: Vec<(i32, Block)>,
}
impl Stack {
    fn block(&self, y: i32) -> Block {
        self.changed
            .iter()
            .find(|c| c.0 == y)
            .map_or_else(|| self.col.sample(y), |c| c.1)
    }
}

fn variant(stack: &Stack, id: Block, y: i32) -> Block {
    match id {
        crate::palette::LEAVES => stack.col.region.leaf,
        crate::palette::STONE if y < stack.col.ground - 5 && stack.col.caves != 0 => 41,
        WATER if y < stack.col.waterline && stack.col.waterline > 40 => 42,
        _ => id,
    }
}

// The one-column halo includes diagonal neighbours at page corners.
fn face_shade(
    grid: &[Stack],
    index: usize,
    pitch: usize,
    y: i32,
    face: usize,
    id: Block,
    base: i32,
) -> u32 {
    let here = &grid[index];
    let mut shade = 0;
    if (WATER..=32).contains(&id) {
        let waterline = (here.water >> y) >> 1;
        if face == 2 || waterline & 1 != 0 {
            return 3; // Full-height side or bottom.
        }
        // Count actual water below this surface, including edits on bridges and roofs.
        let depth = (here.water << (127 - y)).leading_ones();
        return if id != WATER || depth <= 1 {
            0
        } else if depth <= 4 {
            1
        } else {
            2
        };
    }
    if y < 127 && face == 3 {
        let above = 1u128 << (y + 1);
        let around = [
            grid[index - 1].solid,
            grid[index + 1].solid,
            grid[index - pitch].solid,
            grid[index + pitch].solid,
        ];
        let blocked = around.into_iter().filter(|mask| mask & above != 0).count();
        shade = if here.solid >> (y + 1) != 0 && id != crate::palette::LEAVES {
            3
        } else {
            blocked.min(2) as u32
        };
    }
    if face != 2 && face != 3 {
        let (outside, across) = match face {
            0 => (index - 1, pitch),
            1 => (index + 1, pitch),
            4 => (index - pitch, 1),
            _ => (index + pitch, 1),
        };
        let cell = 1u128 << y;
        let front = grid[outside].solid;
        let foot = front & (cell >> 1) != 0;
        let corner = (grid[outside - across].solid & cell != 0) as u32
            + (grid[outside + across].solid & cell != 0) as u32;
        shade = (corner + foot as u32 + 2 * u32::from(front & (cell << 1) != 0)).min(3);
    }
    if id == crate::palette::STONE && face != 3 {
        // A rock shelf shelters the wall below it.
        let depth = (here.col.ground - y - base).max(0) as u32;
        shade = (shade + depth / 4).min(3);
    }
    if id == crate::palette::LEAVES {
        let above = (here.foliage >> y) >> 1;
        shade = (shade + (above & 7).count_ones()).min(3);
    }
    shade
}

fn mesh_span(packed: bool, level: i32, edits: &Edits) -> i32 {
    if packed && level >= 2 && edits.is_empty() {
        WIDTH
    } else {
        32
    }
}

/// The nearest tiles hold the most faces and reach past the view and the
/// close shadow cascades, so they come in smaller pieces to cull.
fn column_width(packed: bool, level: i32) -> i32 {
    match level {
        0 if packed => 32,
        1 if packed => 64,
        _ => WIDTH,
    }
}

mod sky_mesh;
impl Source {
    /// A texture slot's pixels and tint: the pack's, or a flat palette color.
    fn layer<'a>(&'a self, slot: usize, crown: &'a [u8]) -> (&'a [u8], Vec3) {
        let id = (slot % 32) as Block;
        let face = if slot < 32 { "top" } else { "side" };
        if let Some((name, _)) = self.ids.iter().find(|(_, v)| **v == id)
            && let Some(tile) = self.pack.tile(name, face)
        {
            return (&self.pack.pixels[&tile.file], Vec3::from_array(tile.tint));
        }
        let rgb = self.palette.get(id).map_or(Vec3::ZERO, |m| {
            Vec3::from_array(m.color) * (0.95 + m.emission)
        });
        let rgba = if id == crate::palette::LEAVES {
            crown
        } else {
            &[255; 1024]
        };
        (rgba, rgb)
    }
    fn find_cutouts(&self) -> u64 {
        let crown = blocks::fallback_leaves();
        (0..64)
            .filter(|&slot| {
                let (rgba, _) = self.layer(slot, &crown);
                rgba.chunks_exact(4).any(|pixel| pixel[3] < 255)
            })
            .fold(0, |mask, slot| mask | 1 << slot)
    }
    /// Whether the shader can cut texels out of this face. Mirrors its slots.
    fn cut_out(&self, id: Block, face: usize) -> bool {
        let material = match id {
            33..=38 => crate::palette::LEAVES,
            39 | 40 => return true,
            41 => crate::palette::STONE,
            WATER.. => WATER,
            _ => id,
        };
        let slot = if face == 2 && matches!(material, 3 | 15 | 16) {
            2
        } else {
            u32::from(material) + if face == 3 { 0 } else { 32 }
        };
        self.cutouts >> slot & 1 != 0
    }
    fn column(&self, x: i32, z: i32) -> worldgen::Column {
        worldgen::column(
            &self.terrain,
            self.seed,
            x,
            z,
            &|name| {
                self.ids
                    .get(name)
                    .copied()
                    .unwrap_or_else(|| worldgen::builtin_id(name))
            },
            &|x, z| self.terrain.column_height(self.seed, x, z),
        )
    }
    async fn build(&self, t: Tile, level: i32, sides: Sides, edits: &Edits) -> Vec<Piece> {
        self.batches(t, level, sides, edits)
            .await
            .into_iter()
            .map(Batch::render)
            .collect()
    }

    async fn batches(&self, t: Tile, level: i32, sides: Sides, edits: &Edits) -> Vec<Batch> {
        let shown = |face: usize| sides >> face & 1 != 0;
        let [x, z] = t.map(|v| v * WIDTH);
        let mut parts = Vec::new();
        let ground;
        let edits = if self.size[1] > 512 {
            self.sky_mesh(x, z, level, sides, edits, &mut parts).await;
            ground = edits.iter().copied().filter(|(p, _)| p[1] < 512).collect();
            &ground
        } else {
            edits
        };
        // Uniform distant tiles share one halo. Edits still refine individual pages.
        let span = mesh_span(self.packed, level, edits);
        let rows = 4 + 2 * (span / level.max(1)).max(32) as usize;
        let mut runs = vec![(0u16, 0u32, 0usize); rows * 128];
        let mut layers: [[Surface; 6]; 4] = default();
        // One draw per packed tile. Let hardware cull back faces instead of tracking five entities.
        // Nearer tiles cover the most pixels, so there the parts that can't be
        // cut out get their own draw.
        let split_solid = self.packed && level <= 4;
        let batch = |face, id| {
            if split_solid && !self.cut_out(id, face) {
                SOLID
            } else if self.packed || face == 2 {
                3
            } else {
                face
            }
        };
        for az in (z..z + WIDTH).step_by(span as usize) {
            for ax in (x..x + WIDTH).step_by(span as usize) {
                let authored = edits.iter().any(|([px, _, pz], _)| {
                    (ax - 1..=ax + span).contains(px) && (az - 1..=az + span).contains(pz)
                });
                let stride = if authored { 1 } else { level.max(1) };
                let n = span / stride;
                let pitch = (n + 2) as usize;
                let mut grid = Vec::with_capacity(pitch * pitch);
                let mut highest = 0;
                for dz in -1..=n {
                    pause().await;
                    for dx in -1..=n {
                        let px = ax + dx * stride;
                        let pz = az + dz * stride;
                        let mut col = self.column(px, pz);
                        // Distant sections only need the entrances, not the buried tunnels.
                        if level > 0 && !authored && col.caves != 0 {
                            col.caves &= u128::MAX
                                .checked_shl((col.ground - 10).max(0) as u32)
                                .unwrap_or(0);
                        }
                        let solid = if self.size[1] == worldgen::TALL
                            || px >= 0 && pz >= 0 && px < self.size[0] && pz < self.size[2]
                        {
                            col.occupancy()
                        } else {
                            0
                        };
                        let water =
                            if col.ground < col.waterline && col.sample(col.waterline) == WATER {
                                solid
                                    & ((2u128 << col.waterline) - 1)
                                    & !((2u128 << col.ground.max(0)) - 1)
                            } else {
                                0
                            };
                        let mut upper = [0; 3];
                        if solid != 0 && (col.upper_solid() >= 128 || col.upper_leaves() != 0) {
                            highest = highest.max(col.highest());
                            for (i, mask) in upper.iter_mut().enumerate() {
                                let height = col.upper_solid() - 128 * (i as i32 + 1);
                                if height < 0 {
                                    break;
                                }
                                *mask = u128::MAX >> (127 - height.min(127));
                            }
                        }
                        if solid != 0 {
                            upper[0] |= col.upper_leaves();
                        }
                        grid.push(Stack {
                            upper,
                            above: false,
                            below: true,
                            water,
                            col,
                            foliage: col.foliage() & solid,
                            solid,
                            changed: vec![],
                        });
                    }
                }
                if authored {
                    for &([px, y, pz], id) in edits {
                        if (ax - 1..=ax + 32).contains(&px) && (az - 1..=az + 32).contains(&pz) {
                            let entry =
                                &mut grid[(pz - az + 1) as usize * pitch + (px - ax + 1) as usize];
                            if y >= 128 {
                                if y < 512 {
                                    highest = highest.max(y);
                                    let mask = 1u128 << (y % 128);
                                    let bits = &mut entry.upper[y as usize / 128 - 1];
                                    *bits = (*bits & !mask) | if id == 0 { 0 } else { mask };
                                    entry.changed.push((y, id));
                                }
                                continue;
                            }
                            if id == 0 {
                                entry.solid &= !(1 << y);
                            } else {
                                entry.solid |= 1 << y;
                            }
                            entry.water &= !(1 << y);
                            if (WATER..=32).contains(&id) {
                                entry.water |= 1 << y;
                            }
                            entry.foliage &= !(1 << y);
                            if id == crate::palette::LEAVES {
                                entry.foliage |= 1 << y;
                            }
                            entry.changed.push((y, id));
                        }
                    }
                }
                // Only visit occupied slabs. Keep both boundary bits for face culling.
                for (layer, merged) in layers.iter_mut().enumerate() {
                    let base = layer as i32 * 128;
                    if base > highest {
                        break;
                    }
                    if highest >= 128 {
                        for g in &mut grid {
                            g.above = layer < 3 && g.upper[layer] & 1 != 0;
                            if layer != 0 {
                                g.below = g.solid >> 127 != 0;
                                g.solid = g.upper[layer - 1];
                                g.water = 0;
                                g.foliage = if layer == 1 {
                                    g.col.upper_leaves() & g.solid
                                } else {
                                    0
                                };
                                for &(y, id) in &g.changed {
                                    if !(base..base + 128).contains(&y) {
                                        continue;
                                    }
                                    if (WATER..=32).contains(&id) {
                                        g.water |= 1 << (y - base);
                                    }
                                    g.foliage &= !(1u128 << (y - base));
                                    if id == crate::palette::LEAVES {
                                        g.foliage |= 1 << (y - base);
                                    }
                                }
                            }
                        }
                    }
                    let mut slices: [Surface; 4] = default();
                    let split = !self.packed && (level == 0 || authored);
                    let last = &mut runs[..(4 + n as usize * 2) * 128];
                    last.fill((0, 0, 0));
                    for dz in 0..n {
                        pause().await;
                        for dx in 0..n {
                            let index = (dz as usize + 1) * pitch + dx as usize + 1;
                            let here = &grid[index];
                            let solid = here.solid;
                            let neighbours = [
                                grid[index - 1].solid,
                                grid[index + 1].solid,
                                solid << 1 | u128::from(here.below),
                                (solid >> 1) | (u128::from(here.above) << 127),
                                grid[index - pitch].solid,
                                grid[index + pitch].solid,
                            ];
                            let px = ax - x + dx * stride;
                            let pz = az - z + dz * stride;
                            if base == 0 && stride == 1 && here.col.ground < 125 {
                                let y = here.col.ground;
                                let herb = here.col.region.herb;
                                if herb != 0
                                    && matches!(here.block(y), 3 | 15 | 16)
                                    && y > here.col.waterline
                                    && (solid >> y) == 1
                                    && here.changed.is_empty()
                                {
                                    let h =
                                        worldgen::ranges::plant(self.seed, x + px, z + pz, herb);
                                    if let Some((id, shade)) = h {
                                        let dest = if split {
                                            &mut slices[(y + 1) as usize / 32]
                                        } else {
                                            &mut merged[3]
                                        };
                                        for f in [0, 1, 4, 5].into_iter().filter(|&f| shown(f)) {
                                            dest.face(
                                                [px, y + 1, pz],
                                                [px + 1, y + 2, pz + 1],
                                                f,
                                                id,
                                                shade,
                                            );
                                        }
                                    }
                                }
                            }
                            // A trunk, branch or bank behind cutout leaves remains visible.
                            let foliage = [
                                grid[index - 1].foliage,
                                grid[index + 1].foliage,
                                here.foliage << 1,
                                here.foliage >> 1,
                                grid[index - pitch].foliage,
                                grid[index + pitch].foliage,
                            ];
                            let mut exposed: [u128; 6] = std::array::from_fn(|f| {
                                solid
                                    & (!neighbours[f]
                                        | (foliage[f]
                                            & if level == 0 { u128::MAX } else { !here.foliage }))
                            });
                            // Expose steps between flowing levels and the bank above a low surface.
                            for (face, other) in [
                                (0, index - 1),
                                (1, index + 1),
                                (4, index - pitch),
                                (5, index + pitch),
                            ] {
                                let wet = grid[other].water;
                                let surface = wet & !(wet >> 1) & solid;
                                exposed[face] |= surface & !here.water;
                                let mut steps = surface & here.water;
                                if authored {
                                    while steps != 0 {
                                        let y = steps.trailing_zeros() as i32;
                                        steps &= steps - 1;
                                        if here.block(base + y) < grid[other].block(base + y)
                                            || (here.water >> y) & 2 != 0
                                        {
                                            exposed[face] |= 1u128 << y;
                                        }
                                    }
                                }
                            }
                            for (face, mut bits) in exposed.into_iter().enumerate() {
                                if !shown(face) {
                                    continue;
                                }
                                while bits != 0 {
                                    let y = bits.trailing_zeros() as i32;
                                    bits &= bits - 1;
                                    let id = here.block(base + y);
                                    let shade = face_shade(&grid, index, pitch, y, face, id, base);
                                    let id = if here.changed.iter().any(|e| e.0 == y + base) {
                                        id
                                    } else {
                                        variant(here, id, base + y)
                                    };
                                    let out = if split {
                                        &mut slices[y as usize / 32]
                                    } else {
                                        &mut merged[batch(face, id)]
                                    };
                                    // Equal vertical runs share a quad. Flowing levels need separate edges.
                                    let mut end_y = y + 1;
                                    if self.packed
                                        && !authored
                                        && face != 2
                                        && face != 3
                                        && !(WATER..=32).contains(&id)
                                    {
                                        while end_y < 128 && bits & (1 << end_y) != 0 {
                                            let next = here.block(base + end_y);
                                            if variant(here, next, base + end_y) != id
                                                || face_shade(
                                                    &grid, index, pitch, end_y, face, next, base,
                                                ) != shade
                                            {
                                                break;
                                            }
                                            bits &= bits - 1;
                                            end_y += 1;
                                        }
                                    }
                                    // Merge adjacent faces of the same material and light.
                                    let along_z = face < 2;
                                    let order = if along_z {
                                        dx * (n + 1) + dz
                                    } else {
                                        dz * (n + 1) + dx
                                    } as u16
                                        + 1;
                                    let key = id as u32 | shade << 16 | (end_y as u32) << 18;
                                    let row = if along_z {
                                        4 + dx as usize * 2 + face
                                    } else {
                                        face - 2
                                    };
                                    let run = &mut last[row * 128 + y as usize];
                                    if run.0 + 1 == order && run.1 == key {
                                        let i = run.2;
                                        let (end, delta) = if along_z {
                                            (3, 16641)
                                        } else if face < 4 {
                                            (3, 1)
                                        } else {
                                            (1, 1)
                                        };
                                        out.quads[i][2] += stride as u32 * delta;
                                        out.quads[i][end] += stride as u32 * delta;
                                        run.0 = order;
                                    } else {
                                        *run = (order, key, out.quads.len());
                                        out.face(
                                            [px, y, pz],
                                            [px + stride, end_y, pz + stride],
                                            face,
                                            id,
                                            shade,
                                        );
                                    }
                                }
                            }
                            // Only the outside edges can border a different sampling step.
                            if !authored
                                && level > 0
                                && here.col.ground >= 40
                                && here.col.ground >= base
                            {
                                let ground = (here.col.ground - base).min(127);
                                for (face, border) in [
                                    (0, dx == 0),
                                    (1, dx == n - 1),
                                    (4, dz == 0),
                                    (5, dz == n - 1),
                                ] {
                                    if !border
                                        || !shown(face)
                                        || (level == 1
                                            && ![px, pz, px + stride, pz + stride]
                                                .iter()
                                                .any(|&v| v == 0 || v == WIDTH))
                                    {
                                        continue;
                                    }
                                    let bottom = (ground - 12 * stride).max(i32::from(base == 0));
                                    let top =
                                        (neighbours[face].trailing_ones() as i32).min(ground + 1);
                                    if top > bottom {
                                        let id = here.block(base + ground);
                                        merged[batch(face, id)].face(
                                            [px, bottom, pz],
                                            [px + stride, top, pz + stride],
                                            face,
                                            id,
                                            1,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    if split {
                        for (cy, slice) in slices.into_iter().enumerate() {
                            slice.finish(
                                base,
                                Some([ax / 32, base / 32 + cy as i32, az / 32]),
                                3,
                                false,
                                &mut parts,
                            );
                        }
                    }
                }
            }
        }
        for (layer, merged) in layers.into_iter().enumerate() {
            for (face, batch) in merged.into_iter().enumerate() {
                let solid = split_solid && face == SOLID;
                // A mixed batch counts as tops, which are never hidden by side.
                let face = if solid { 3 } else { face };
                for column in batch.split(column_width(self.packed, level)) {
                    pause().await;
                    column.finish(layer as i32 * 128, None, face, solid, &mut parts);
                }
            }
        }
        parts
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_engine::bevy::tasks::futures::check_ready;
    const SIZE: [i32; 3] = [16384, 128, 16384];

    fn built(build: impl Future<Output = Vec<Piece>>) -> Vec<Piece> {
        check_ready(&mut std::pin::pin!(build)).expect("nothing pauses a build outside a slice")
    }

    #[test]
    fn covered_tiles_resume_without_new_meshes_and_edits_discard_them() {
        let mut world = World::new();
        let mut h = Horizon::default();
        let mut input = Input::default();
        let t = [1, 0];
        let tile = |world: &mut World, stride, bytes| {
            let entity = world.spawn((Visibility::Inherited, MeshTag::new(3))).id();
            Resident {
                stride,
                bytes,
                sides: ALL_SIDES,
                parts: vec![Part {
                    entity,
                    face: 3,
                    solid: false,
                    page: None,
                }],
            }
        };
        let old = tile(&mut world, 1, 4096);
        let kept = old.parts[0].entity;
        h.cover(&mut world, t, old);
        assert_eq!(world.get::<Visibility>(kept), Some(&Visibility::Hidden));
        assert!(world.get::<NotShadowCaster>(kept).is_some());
        let exact = tile(&mut world, 0, 8192);
        let replaced = exact.parts[0].entity;
        h.live.insert(t, exact);
        h.wanted.insert(t, 0);
        h.uncover(&mut world, &input);
        assert_eq!(h.covered.len(), 1);
        input.centre = [0, 0];
        h.wanted.insert(t, 1);
        h.uncover(&mut world, &input);
        assert!(h.covered.is_empty());
        assert!(world.get_entity(replaced).is_err());
        assert_eq!(world.get::<Visibility>(kept), Some(&Visibility::Inherited));
        assert!(world.get::<NotShadowCaster>(kept).is_none());
        assert_eq!(world.get::<MeshTag>(kept).unwrap().value, 16);
        let previous = h.live.insert(t, tile(&mut world, -1, 8192)).unwrap();
        h.cover(&mut world, t, previous);
        h.uncover(&mut world, &input);
        assert!(world.get_entity(kept).is_err());
        assert_eq!(h.live[&t].stride, -1);
        let large = tile(&mut world, 1, 5 * 1024 * 1024);
        let discarded = large.parts[0].entity;
        h.cover(&mut world, t, large);
        assert!(world.get_entity(discarded).is_err());
        assert!(h.covered.is_empty());
    }

    #[test]
    fn near_tiles_split_into_columns_without_losing_a_face() {
        let mut surface = Surface::default();
        for (x, z) in [(0, 0), (31, 31), (32, 0), (64, 96), (127, 127)] {
            for face in 0..6 {
                surface.face([x, 5, z], [x + 1, 6, z + 1], face, 3, 0);
            }
        }
        let quads = |s: &Surface| s.quads.clone();
        let mut before = quads(&surface);
        let columns = surface.split(32);
        assert_eq!(columns.len(), 16);
        assert_eq!(columns[0].quads.len(), 12 - 2);
        let mut after: Vec<_> = columns.iter().flat_map(quads).collect();
        before.sort_unstable();
        after.sort_unstable();
        assert_eq!(before, after);
    }

    #[test]
    fn welding_covers_the_same_faces_with_fewer_quads() {
        let mut surface = Surface::default();
        // A terrace with a hole, a second block and water, in strips along x.
        for face in 0..6 {
            for z in 0..12 {
                for x in 0..12 {
                    let id = match (x, z) {
                        (4..7, 5..8) => continue,
                        (9.., _) => 7,
                        (_, 10..) => WATER,
                        _ => 3,
                    };
                    let mut at = [x, 20, z];
                    at.rotate_left([1, 0, 2][face / 2]);
                    surface.face(at, at.map(|v| v + 1), face, id, 1);
                }
            }
        }
        let cells = |surface: &Surface| {
            let mut cells = Vec::new();
            for quad in &surface.quads {
                let at = |v: u32| [0, 1, 2].map(|a| (v & 0x3fffff) / [1, 129, 16641][a] % 129);
                let (lo, hi) = (at(quad[0]), at(quad[2]));
                let back = winding(0, orientation(quad[0]))[1] == 2;
                for x in lo[0]..hi[0].max(lo[0] + 1) {
                    for y in lo[1]..hi[1].max(lo[1] + 1) {
                        for z in lo[2]..hi[2].max(lo[2] + 1) {
                            cells.push((quad.map(|v| v >> 22), back, [x, y, z]));
                        }
                    }
                }
            }
            cells.sort_unstable();
            cells
        };
        let (before, quads) = (cells(&surface), surface.quads.len());
        surface.weld();
        assert_eq!(cells(&surface), before);
        assert!(surface.quads.len() * 10 < quads);
        let mesh = geometry(surface.quads);
        assert!(
            mesh.indices()
                .unwrap()
                .iter()
                .all(|i| i < mesh.count_vertices())
        );
    }

    #[test]
    fn retracing_one_chunk_keeps_fine_detail_but_travel_still_coarsens() {
        for (radius, fine, coarse) in [(18, 1, 2), (38, 2, 4), (68, 4, 8)] {
            let t = [64, 64];
            let mut previous = BTreeMap::new();
            for offset in [0, 1, 0, 1, 2, 0] {
                let centre = [256 - radius - offset, 256];
                let mut next = plan(centre, 96, SIZE);
                retain_detail(&mut next, &previous, centre);
                assert_eq!(next[&t], if offset == 2 { coarse } else { fine });
                previous = next;
            }
        }
    }

    #[test]
    fn shared_halo_is_only_used_for_uniform_distant_tiles() {
        let edits = vec![([8200, 123, 8211], 7)];
        for level in [2, 4, 8] {
            assert_eq!(mesh_span(true, level, &vec![]), WIDTH);
            assert_eq!(mesh_span(true, level, &edits), 32);
            assert_eq!(mesh_span(false, level, &vec![]), 32);
        }
        assert_eq!(mesh_span(true, 1, &vec![]), 32);
        assert_eq!(mesh_span(true, 0, &vec![]), 32);
    }

    #[test]
    fn shadow_range_keeps_reverse_faces_without_duplicating_near_pages() {
        let centre = [256, 256];
        let empty = BTreeSet::new();
        let page = [248, 2, 256];
        let t = tile(page);
        assert_eq!(
            visibility(&empty, None, t, 0, centre),
            Visibility::Inherited
        );
        assert_eq!(
            visibility(&BTreeSet::from([page]), Some(page), t, 0, centre),
            Visibility::Hidden
        );
        let far = [56, 64];
        assert!(!caster(far, centre));
        assert_eq!(visibility(&empty, None, far, 0, centre), Visibility::Hidden);
        assert_eq!(
            visibility(&empty, None, far, 1, centre),
            Visibility::Inherited
        );
        assert!(caster(far, [232, 256]));
    }

    #[test]
    fn walls_facing_the_player_are_always_built() {
        // Tiles must hold every visible wall until the next refresh can land.
        let t = [64, 64];
        for x in 200..320 {
            for z in 200..320 {
                let built = sides(t, [x, z], 8, SIDES_BUILT);
                assert_eq!(sides(t, [x, z], 8, SIDES_KEPT) & !built, 0);
                assert_eq!(built & 0b1100, 0b1100);
                for (face, seen) in [(0, x < 260), (1, x >= 256), (4, z < 260), (5, z >= 256)] {
                    assert!(!seen || built >> face & 1 != 0, "face {face} from {x} {z}");
                }
            }
        }
        assert_eq!(sides(t, [100, 100], 8, SIDES_BUILT), 0b01_1101);
        assert_eq!(sides(t, [100, 100], 1, SIDES_BUILT), ALL_SIDES);
    }

    #[test]
    fn solid_parts_hold_no_face_the_shader_can_cut() {
        let mut source = Source {
            cutouts: 0,
            seed: worldgen::seed32(15679),
            above: None,
            texels: 16,
            packed: true,
            terrain: Worldgen::parse(
                &["noise foothills scale 112 octaves 3 amplitude 44 seed 11".into()],
                &[],
                &[],
                &[],
            )
            .unwrap(),
            ids: BTreeMap::new(),
            pack: default(),
            palette: Palette::new(&[], &[]).unwrap(),
            size: SIZE,
            origin: [0.; 3],
        };
        source.cutouts = source.find_cutouts();
        assert_eq!(source.cutouts, 1 << 6 | 1 << 38);
        let faces = |pieces: &[Piece], solid: bool| {
            let mut found = Vec::new();
            for piece in pieces.iter().filter(|p| p.solid == solid) {
                let blockloom_engine::bevy::mesh::VertexAttributeValues::Uint32(corners) =
                    piece.mesh.attribute(CORNER).unwrap()
                else {
                    panic!()
                };
                found.extend(corners.chunks_exact(4).map(|q| {
                    let (tag, raw) = (q[0] >> 22 & 7, q[0] >> 25 & 31);
                    let key = (tag & 1) * 32 + raw;
                    // The leaves block, a leaf style or a plant.
                    tag < 6 && raw == 6 || tag >= 6 && (key / 6) < 8
                }));
            }
            found
        };
        let near = built(source.build([64, 64], 2, ALL_SIDES, &vec![]));
        let (solid, cut) = (faces(&near, true), faces(&near, false));
        assert!(near.iter().all(|piece| piece.face == 3));
        assert!(!solid.is_empty() && !solid.contains(&true));
        assert!(!cut.contains(&false));
        let far = built(source.build([64, 64], 8, ALL_SIDES, &vec![]));
        assert!(faces(&far, true).is_empty());
    }

    #[test]
    fn worker_round_trip_preserves_the_graph_edits_and_meshes() {
        let (mut source, tile) = rocky();
        let edits = vec![([tile[0] * WIDTH + 3, 900, tile[1] * WIDTH + 3], 1)];
        let graph = source.above.take().unwrap();
        let registry = crate::registry::Registry::parse(&[]).unwrap();
        let snapshot = blockloom_plugin_sdk::serde_json::to_vec(&graph.snapshot()).unwrap();
        let restore = |seed| {
            blockloom_plugin_sdk::serde_json::from_slice::<crate::graphgen::Snapshot>(&snapshot)
                .unwrap()
                .restore(seed, &|name| registry.state_id(name))
        };
        assert!(restore(6).is_none());
        let restored = restore(5).unwrap();
        source.above = Some(graph);
        let original = built(source.build(tile, 1, ALL_SIDES, &edits));
        source.above = Some(Arc::new(restored));
        let remote = source.batches(tile, 1, ALL_SIDES, &edits);
        let bytes = wire::encode(&check_ready(&mut std::pin::pin!(remote)).unwrap());
        assert!(!bytes.is_empty());
        assert!(wire::decode(&bytes[..bytes.len() - 1]).is_none());
        let decoded = wire::decode(&bytes).unwrap();
        assert_eq!(original.len(), decoded.len());
        for (before, after) in original.iter().zip(decoded) {
            assert_eq!(before.bytes, after.bytes);
            assert_eq!(
                (before.base, before.page, before.solid, before.face),
                (after.base, after.page, after.solid, after.face)
            );
            assert_eq!(before.bounds.center, after.bounds.center);
            assert_eq!(before.bounds.half_extents, after.bounds.half_extents);
            assert_eq!(before.mesh.attribute(CORNER), after.mesh.attribute(CORNER));
            assert_eq!(before.mesh.indices(), after.mesh.indices());
        }
    }

    #[test]
    fn local_slices_shorten_as_the_view_fills() {
        let sparse = slice::budget(false, 4, 9);
        let filling = slice::budget(false, 5, 9);
        let steady = slice::budget(true, 9, 9);
        assert!(sparse > filling && filling > steady && !steady.is_zero());
        assert_eq!(slice::budget(false, 4, 8), filling);
        assert_eq!(slice::budget(true, 1, 9), steady);
    }

    #[test]
    fn slices_build_the_same_tile_a_little_at_a_time() {
        let (source, t) = rocky();
        let source = Arc::new(source);
        let edits = vec![([t[0] * WIDTH + 3, 900, t[1] * WIDTH + 3], 1)];
        let look = |pieces: Vec<Piece>| -> Vec<_> {
            let look = |p: Piece| (p.base, p.face, p.solid, p.bytes, format!("{:?}", p.mesh));
            pieces.into_iter().map(look).collect()
        };
        for (level, edits) in [(0, vec![]), (1, vec![]), (8, vec![]), (1, edits)] {
            let whole = look(built(source.build(t, level, ALL_SIDES, &edits)));
            let source = source.clone();
            let mut job = Job::here(async move { source.build(t, level, ALL_SIDES, &edits).await });
            // A slice that is already over still takes a step.
            let over = Instant::now();
            let (mut slices, mut parts) = (0, None);
            while parts.is_none() {
                slices += 1;
                parts = job.poll(Some(over));
            }
            assert_eq!(look(parts.unwrap()), whole);
            assert!(slices > 32, "level {level} took only {slices} slices");
        }
    }

    /// A tile with rocks from a graph over its land.
    fn rocky() -> (Source, Tile) {
        let graph = Arc::new(crate::graphgen::tests::rocks());
        let [x, _, z] = graph
            .positions_named("rocks", [8192; 2], [9000; 2])
            .unwrap()[0];
        let source = Source {
            cutouts: 0,
            seed: 1,
            above: Some(graph),
            texels: 16,
            packed: true,
            terrain: Worldgen::parse(
                &["noise foothills scale 112 octaves 3 amplitude 44 seed 11".into()],
                &[],
                &[],
                &[],
            )
            .unwrap(),
            ids: BTreeMap::new(),
            pack: default(),
            palette: Palette::new(&[], &[]).unwrap(),
            size: [16384, worldgen::TALL, 16384],
            origin: [0.; 3],
        };
        (source, [x, z].map(|v| v.div_euclid(WIDTH)))
    }

    #[test]
    fn a_graph_above_the_land_is_drawn_and_takes_edits() {
        let (source, t) = rocky();
        let graph = source.above.clone().unwrap();
        let up = |edits: &Edits, level| {
            let mut found = BTreeSet::new();
            for piece in built(source.build(t, level, ALL_SIDES, edits)) {
                assert!(piece.base < worldgen::LAND || piece.base % 128 == 0);
                if piece.base < worldgen::LAND {
                    continue;
                }
                let bounds = piece.bounds;
                found.insert(piece.base + (bounds.center.y + bounds.half_extents.y) as i32);
            }
            found
        };
        let near = up(&vec![], 1);
        assert!(!near.is_empty());
        assert!(!up(&vec![], 8).is_empty());
        // The highest drawn face is the top of the highest generated block.
        let at = t.map(|v| v * WIDTH);
        let top = graph
            .columns(1, at, WIDTH, 1, [worldgen::LAND, worldgen::TALL - 1])
            .iter()
            .filter_map(|c| c.top())
            .max()
            .unwrap();
        assert_eq!(near.last(), Some(&(top + 1)));
        let placed = vec![([at[0] + 3, top + 200, at[1] + 3], 1)];
        assert_eq!(up(&placed, 1).last(), Some(&(top + 201)));
    }

    #[test]
    fn distant_limit_covers_signed_chunks() {
        let centre = [-31000, 75000];
        let tiles = plan(centre, MAX_RADIUS, [16384, worldgen::TALL, 16384]);
        assert_eq!(tiles.len(), 101 * 101);
        assert_eq!(tiles[&tile([centre[0], 0, centre[1]])], 0);
        assert_eq!(tiles[&tile([centre[0] - 200, 0, centre[1] + 200])], 32);
    }
    #[test]
    fn near_handoff_and_square_coverage_at_every_alignment() {
        for x in 256..260 {
            for z in 256..260 {
                let wanted = plan([x, z], 48, SIZE);
                // Only exact tiles can hold a covered mesh.
                assert_eq!(wanted.values().filter(|&&s| s == 0).count(), 4);
                for dx in -2..=2 {
                    for dz in -2..=2 {
                        assert_eq!(wanted.get(&tile([x + dx, 0, z + dz])), Some(&0));
                    }
                }
                for [dx, dz] in [
                    [48, 0],
                    [-48, 0],
                    [0, 48],
                    [0, -48],
                    [33, 33],
                    [-33, -33],
                    [48, 48],
                    [-48, 48],
                ] {
                    assert!(wanted.contains_key(&tile([x + dx, 0, z + dz])));
                }
                let next = plan([x + 1, z], 48, SIZE);
                assert!(
                    wanted
                        .iter()
                        .filter(|(t, s)| next.get(*t) == Some(*s))
                        .count()
                        > wanted.len() * 9 / 10
                );
            }
        }
        assert!(
            plan([511, 511], 96, SIZE)
                .keys()
                .flatten()
                .all(|v| (0..128).contains(v))
        );
    }

    #[test]
    fn a_turn_does_not_submit_another_job_or_drop_coverage() {
        let settings = crate::Settings {
            noise: vec!["noise foothills scale 112 octaves 3 amplitude 44 seed 11".into()],
            size: SIZE.map(f64::from),
            preset: "infinite".into(),
            streamed: true,
            distant_chunks: 48,
            packed_terrain: true,
            ..default()
        };
        let mut w = crate::World::new(&settings).unwrap();
        w.centre = [256, 3, 256];
        let view = |z: f32| crate::json!({"position":[0,115,0],"forward":[0,0,z]});
        w.visual_frame(&view(-1.), &default());
        let first = INPUT.with_borrow_mut(|i| {
            assert!(i.reset.take().is_some());
            (i.centre, i.radius)
        });
        w.visual_frame(&view(1.), &default());
        INPUT.with_borrow(|i| {
            assert_eq!(first, (i.centre, i.radius));
            assert!(i.reset.is_none() && i.changes.is_empty());
        });
        w.reset_lod_meshes();
        w.visual_frame(&view(1.), &default());
        INPUT.with_borrow(|i| assert!(i.reset.is_some()));
        w.distant.clear();
    }

    #[test]
    fn packed_stream_keeps_shallow_top_and_full_bottom_edges() {
        for face in [0, 1, 4, 5] {
            let mut surface = Surface::default();
            surface.face([0, 127, 0], [1, 128, 1], face, 32, 0);
            for v in surface.quads.into_flattened() {
                let y = (v & 0x3fffff) / 129 % 129;
                assert_eq!((v >> 25) & 31, 0);
                assert_eq!(v >> 30, if y == 127 { 3 } else { 0 });
            }
        }
    }

    #[test]
    fn top_build_layer_and_slab_seams_keep_outside_faces_only() {
        let source = Source {
            cutouts: 1 << 6 | 1 << 38,
            seed: worldgen::seed32(15679),
            above: None,
            texels: 16,
            packed: true,
            terrain: Worldgen::parse(
                &["noise foothills scale 112 octaves 3 amplitude 44 seed 11".into()],
                &[],
                &[],
                &[],
            )
            .unwrap(),
            ids: BTreeMap::new(),
            pack: default(),
            palette: Palette::new(&[], &[]).unwrap(),
            size: [16384, 512, 16384],
            origin: [0.; 3],
        };
        let edits = vec![
            ([8200, 255, 8211], 7),
            ([8200, 256, 8211], 7),
            ([8200, 511, 8211], 7),
        ];
        let pieces = built(source.build([64, 64], 8, ALL_SIDES, &edits));
        let mut faces = Vec::new();
        for piece in pieces {
            let blockloom_engine::bevy::mesh::VertexAttributeValues::Uint32(vertices) =
                piece.mesh.attribute(CORNER).unwrap()
            else {
                panic!()
            };
            for q in vertices.chunks_exact(4) {
                if (q[0] >> 25) & 31 == 7 {
                    faces.push((
                        piece.base + ((q[0] & 0x3fffff) / 129 % 129) as i32,
                        (q[0] >> 22) & 7,
                    ));
                }
            }
        }
        assert_eq!(faces.len(), 16);
        assert!(faces.contains(&(512, 3)));
        assert!(!faces.contains(&(256, 2)) && !faces.contains(&(256, 3)));
    }

    #[test]
    fn an_arch_stays_open_at_the_coarsest_level() {
        let mut source = Source {
            cutouts: 1 << 6 | 1 << 38,
            seed: worldgen::seed32(15679),
            above: None,
            texels: 16,
            packed: false,
            terrain: Worldgen::parse(
                &["noise foothills scale 112 octaves 3 amplitude 44 seed 11".into()],
                &[],
                &[],
                &[],
            )
            .unwrap(),
            ids: BTreeMap::new(),
            pack: default(),
            palette: Palette::new(&[], &[]).unwrap(),
            size: SIZE,
            origin: [0.; 3],
        };
        let mut edits = Vec::new();
        for x in 8200..=8208 {
            edits.push(([x, 125, 8211], 7));
            for y in 120..125 {
                edits.push(([x, y, 8211], if x == 8200 || x == 8208 { 1 } else { 0 }));
            }
        }
        for packed in [false, true] {
            source.packed = packed;
            let pieces = built(source.build([64, 64], 8, ALL_SIDES, &edits));
            if packed {
                assert_eq!(pieces.len(), 1);
            }
            let piece = pieces
                .iter()
                .find(|p| p.page == if packed { None } else { Some([256, 3, 256]) })
                .unwrap();
            let blockloom_engine::bevy::mesh::VertexAttributeValues::Uint32(vertices) =
                piece.mesh.attribute(CORNER).unwrap()
            else {
                panic!()
            };
            assert!(vertices.chunks_exact(4).any(|q| {
                let a = q[0] & 0x3fffff;
                let b = q[2] & 0x3fffff;
                (q[0] >> 22) & 7 == 2 && a / 129 % 129 == 125 && a % 129 == 9 && b % 129 == 16
            }));
        }
        assert!(
            built(source.build([64, 64], 8, ALL_SIDES, &vec![]))
                .iter()
                .all(|p| p.page.is_none())
        );
    }
}
