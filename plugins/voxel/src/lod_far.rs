//! Streamed cubes keep their near meshes. Distant sections draw independently,
//! with edited sections ahead of the procedural terrain queue.

use crate::{
    World,
    grid::{SECTION, SectionAddress as Page},
    lod_select::{Camera, View},
    mesher,
};
use blockloom_plugin_api::mesh::{ColliderKind, MeshBlend, MeshData, MeshSubmission};
use blockloom_plugin_sdk::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
pub(crate) mod handoff;

const MAX_PAGES: usize = 4096;
pub const MAX_WORDS: usize = 8 * 1024 * 1024;
const MAX_VISITS: usize = 256;

#[derive(Clone, Copy, Ord, PartialOrd, PartialEq, Eq)]
struct Job {
    generated: bool,
    unedited: bool,
    distance: u64,
    span: i32,
    page: Page,
}

struct Draw {
    names: Vec<String>,
    words: usize,
    stride: usize,
}

#[derive(Default)]
pub struct Far {
    pub handoffs: bool,
    pub(super) trace: crate::trace::Costs,
    holding: BTreeSet<Page>,
    detail_chunks: i32,
    pub limited: bool,
    pub revision: u64,
    pub(crate) highlands: bool,
    generation: u64,
    view: Option<View>,
    queue: BTreeSet<Job>,
    drawn: BTreeMap<Page, Draw>,
    changed: BTreeSet<Page>,
    empty: BTreeSet<Page>,
    tops: BTreeMap<[i32; 2], i32>,
    words: usize,
}

fn project(world: &World, camera: &Camera, page: Page, span: i32) -> Option<(f64, f64)> {
    let max = world.grid.max();
    let lo = page.map(|v| v * SECTION);
    if (0..3).any(|a| lo[a] >= max[a]) {
        return None;
    }
    let point =
        |a: usize, cell| f64::from(world.origin[a]) + f64::from(world.voxel) * f64::from(cell);
    camera.project(
        [0, 1, 2].map(|a| point(a, lo[a])),
        [0, 1, 2].map(|a| point(a, (lo[a] + span * SECTION).min(max[a]))),
        world.voxel,
    )
}

impl Far {
    pub fn bytes(&self) -> usize {
        self.words * 4
    }
    pub fn detailed(&self) -> usize {
        self.drawn.values().filter(|draw| draw.stride == 1).count()
    }
    pub fn reduced(&self) -> usize {
        self.drawn.values().filter(|draw| draw.stride > 1).count()
    }
    pub fn active(&self) -> bool {
        self.highlands || self.view.is_some()
    }
    pub fn tiles(&self) -> usize {
        #[cfg(feature = "engine")]
        if self.highlands {
            return crate::horizon::counts().0;
        }
        self.drawn.len()
    }
    pub fn pending(&self) -> usize {
        #[cfg(feature = "engine")]
        if self.highlands {
            return crate::horizon::counts().1;
        }
        self.queue.len() + self.changed.len()
    }

    pub fn relight(&mut self) {
        self.changed.extend(self.drawn.keys().copied());
    }

    pub fn dirty(&mut self, page: Page) {
        self.empty.remove(&page);
        if self.active() {
            self.changed.insert(page);
        }
    }

    fn retire(&mut self, page: Page, effects: &mut Vec<Value>) {
        if self.handoffs && (self.holding.remove(&page) || self.drawn.contains_key(&page)) {
            handoff::show(page, &[], effects);
        }
        self.remove_draw(page, effects);
    }

    fn remove_draw(&mut self, page: Page, effects: &mut Vec<Value>) {
        if let Some(draw) = self.drawn.remove(&page) {
            self.words -= draw.words;
            for name in draw.names {
                effects.push(json!({"effect":"remove_mesh","name":name}));
            }
        }
    }

    pub fn clear(&mut self) -> Vec<Value> {
        #[cfg(feature = "engine")]
        if self.highlands {
            crate::horizon::stop();
        }
        let old = std::mem::take(self);
        self.handoffs = old.handoffs;
        self.trace.enabled = old.trace.enabled;
        let mut effects = Vec::new();
        if old.handoffs {
            for &page in old.holding.iter().chain(old.drawn.keys()) {
                handoff::show(page, &[], &mut effects);
            }
        }
        effects.extend(
            old.drawn
                .into_values()
                .flat_map(|draw| draw.names)
                .map(|name| json!({"effect":"remove_mesh","name":name})),
        );
        effects
    }

    fn enqueue(&mut self, world: &World, camera: &Camera, page: Page, span: i32, urgent: bool) {
        let Some((d, _)) = project(world, camera, page, span) else {
            return;
        };
        let job = Job {
            generated: !urgent,
            unedited: !urgent || !world.grid.authored(page),
            distance: d.to_bits(),
            span,
            page,
        };
        self.queue.insert(job);
        if self.queue.len() > MAX_PAGES * 2 {
            self.limited = true;
            self.queue.pop_last();
        }
    }

    fn select(&mut self, world: &World, camera: &Camera, view: View, effects: &mut Vec<Value>) {
        self.limited = false;
        self.detail_chunks = world.settings.detail_chunks;
        self.trace.cancelled = self.queue.len();
        self.queue.clear();
        let (lo, hi) = world.grid.section_bounds();
        let span = (0..3)
            .map(|a| (hi[a] - lo[a]) as u32)
            .max()
            .unwrap()
            .next_power_of_two() as i32;
        if !world.grid.empty_generator() {
            self.enqueue(world, camera, lo, span, false);
        }
        // A turn can cancel work after the last override on a page was erased.
        let stale: Vec<_> = self
            .drawn
            .iter()
            .filter(|(_, draw)| draw.stride == 0)
            .map(|(&page, _)| page)
            .chain(self.holding.iter().copied())
            .collect();
        for page in stale {
            self.enqueue(world, camera, page, 1, true);
        }
        for page in world.grid.authored_pages() {
            self.enqueue(world, camera, page, 1, true);
        }
        let gone: Vec<_> = self
            .drawn
            .keys()
            .chain(self.holding.iter())
            .copied()
            .filter(|&page| project(world, camera, page, 1).is_none())
            .collect();
        for page in gone {
            self.retire(page, effects);
        }
        self.view = Some(view);
    }

    fn column_top(&mut self, grid: &crate::grid::Grid, page: Page) -> (i32, bool) {
        let key = [page[0], page[2]];
        let lo = page.map(|x| x * SECTION);
        if !self.tops.contains_key(&key) {
            if self.tops.len() >= MAX_PAGES {
                self.tops.pop_first();
            }
            let mut top = -1;
            for x in lo[0]..(lo[0] + SECTION).min(grid.max()[0]) {
                for z in lo[2]..(lo[2] + SECTION).min(grid.max()[2]) {
                    if let Some(c) = grid.infinite_column(x, z) {
                        top = top.max(c.highest());
                    }
                }
            }
            self.tops.insert(key, top);
            return (top, true);
        }
        (self.tops[&key], false)
    }

    #[cfg(feature = "engine")]
    pub fn highlands_frame(&mut self, w: &World) {
        self.highlands = true;
        crate::horizon::submit(w, std::mem::take(&mut self.changed));
        self.revision = w.grid.revision();
    }

    pub fn warm(&mut self, grid: &crate::grid::Grid, centre: Page, generation: u64) {
        if !grid.procedural_infinite() {
            return;
        }
        if self.generation != generation {
            self.tops.clear();
            self.generation = generation;
        }
        let (first, last) = grid.section_bounds();
        for z in (centre[2] - 2).max(first[2])..(centre[2] + 3).min(last[2]) {
            for x in (centre[0] - 2).max(first[0])..(centre[0] + 3).min(last[0]) {
                if self.column_top(grid, [x, 0, z]).1 {
                    return;
                }
            }
        }
    }

    pub fn advance(&mut self, world: &World, view: View) -> Result<Vec<Value>, String> {
        let camera = Camera::new(&view)?;
        let mut effects = if self.generation != world.lod_generation {
            let effects = self.clear();
            self.generation = world.lod_generation;
            // Retire the old world's names before reusing them for the new seed.
            if !effects.is_empty() {
                return Ok(effects);
            }
            effects
        } else {
            Vec::new()
        };
        let moved = self.view.as_ref().is_none_or(|old| {
            old.render_distance != view.render_distance
                || old.viewport_height != view.viewport_height
                || old.viewport_width != view.viewport_width
                || old.fov_y != view.fov_y
                || (0..3).any(|a| {
                    (old.position[a] - view.position[a]).abs() >= 4.0 * f64::from(world.voxel)
                        || (old.forward[a] - view.forward[a]).abs() >= 0.025
                        || (old.up[a] - view.up[a]).abs() >= 0.025
                })
        });
        if moved || self.detail_chunks != world.settings.detail_chunks {
            self.select(world, &camera, view, &mut effects);
        }
        for page in std::mem::take(&mut self.changed) {
            if let Some(draw) = self.drawn.get_mut(&page) {
                draw.stride = 0;
            }
            if !world.visible.contains(&page) {
                self.enqueue(world, &camera, page, 1, true);
            }
        }
        let mut made = false;
        for _ in 0..MAX_VISITS {
            let Some(job) = self.queue.pop_first() else {
                break;
            };
            let Job { page, span, .. } = job;
            self.trace.visited += 1;
            if job.generated && world.grid.procedural_infinite() && page[1] * SECTION > 128 {
                continue;
            }
            if span > 1 {
                let half = span / 2;
                for octant in 0..8 {
                    let child = [0, 1, 2].map(|a| page[a] + ((octant >> a) & 1) * half);
                    self.enqueue(world, &camera, child, half, false);
                }
                continue;
            }
            if world.visible.contains(&page) || self.empty.contains(&page) {
                continue;
            }
            let Some((distance_squared, area)) = project(world, &camera, page, 1) else {
                continue;
            };
            let authored = world.grid.authored(page);
            if authored && !job.generated && world.grid.procedural_infinite() {
                // A far build can be outside the ordinary terrain budget.
                // Draw its supporting strata before sweeping the intervening land.
                for y in 0..page[1].min(5) {
                    let below = [page[0], y, page[2]];
                    if !world.grid.authored(below)
                        && !self.drawn.contains_key(&below)
                        && !self.empty.contains(&below)
                    {
                        self.enqueue(world, &camera, below, 1, true);
                    }
                }
            }
            let previous = self.drawn.get(&page).map_or(0, |draw| draw.stride);
            let threshold = |detail| {
                if previous != 0 && previous <= detail {
                    world.settings.lod_merge_pixels
                } else {
                    world.settings.lod_split_pixels
                }
            };
            let detail = f64::from(self.detail_chunks * SECTION) * f64::from(world.voxel);
            let full = detail > 0.0 && distance_squared <= detail * detail;
            let stride = if authored || full || area >= threshold(1).powi(2) {
                1
            } else if area >= threshold(2).powi(2) / 4.0 {
                2
            } else {
                4
            };
            if previous == stride {
                continue;
            }
            if !authored && world.grid.empty_generator() {
                self.retire(page, &mut effects);
                continue;
            }
            let lo = page.map(|x| x * SECTION);
            if !authored && world.grid.procedural_infinite() {
                let start = self.trace.start();
                let (top, fresh) = self.column_top(&world.grid, page);
                self.trace.sampling += crate::trace::elapsed(start);
                if top < lo[1] {
                    self.retire(page, &mut effects);
                    if fresh {
                        break;
                    }
                    continue;
                }
            }
            if !authored
                && world
                    .grid
                    .graph_air_until([lo[0], lo[2]], [lo[0] + 31, lo[2] + 31], lo[1])
                    .is_some_and(|air| air >= lo[1] + SECTION)
            {
                self.retire(page, &mut effects);
                continue;
            }
            // Share a single prefetch across the section and its six face neighbours.
            for p in std::iter::once(page).chain((0..6).map(|face| {
                let mut p = page;
                p[face / 2] += if face % 2 == 0 { -1 } else { 1 };
                p
            })) {
                if !world.grid.page_ready(p) {
                    if made {
                        self.queue.insert(job);
                        return Ok(effects);
                    }
                    let start = self.trace.start();
                    world.grid.prefetch(p);
                    self.trace.paging += crate::trace::elapsed(start);
                    made = true;
                }
            }
            let start = self.trace.start();
            self.publish(world, &camera, job, stride, &mut effects);
            self.trace.meshing += crate::trace::elapsed(start);
            break;
        }
        if self.queue.is_empty() {
            self.revision = world.grid.revision();
        }
        Ok(effects)
    }

    fn make_room(
        &mut self,
        world: &World,
        camera: &Camera,
        page: Page,
        words: usize,
        effects: &mut Vec<Value>,
    ) -> bool {
        let replaced = self.drawn.get(&page).map_or(0, |draw| draw.words);
        let mut needed = (self.words - replaced + words).saturating_sub(MAX_WORDS);
        let extra = words > 0 && self.drawn.len() >= MAX_PAGES && !self.drawn.contains_key(&page);
        if needed == 0 && !extra {
            return true;
        }
        self.limited = true;
        let priority = |p: Page| {
            let build = world.grid.authored(p);
            let support = world.grid.procedural_infinite() && world.grid.authored_above(p);
            (
                !build,
                !support && !build,
                project(world, camera, p, 1).map_or(u64::MAX, |(d, _)| d.to_bits()),
            )
        };
        // Plan all evictions first. A failed upgrade must leave valid draws intact.
        let candidate = priority(page);
        let mut victims: Vec<_> = self
            .drawn
            .keys()
            .copied()
            .filter(|&p| p != page)
            .map(|p| (priority(p), p))
            .filter(|(rank, _)| *rank > candidate)
            .collect();
        victims.sort_unstable_by(|a, b| b.cmp(a));
        for (index, &(_, victim)) in victims.iter().enumerate() {
            needed = needed.saturating_sub(self.drawn[&victim].words);
            if needed == 0 {
                for &(_, old) in &victims[..=index] {
                    self.retire(old, effects);
                }
                return true;
            }
        }
        false
    }

    fn publish(
        &mut self,
        world: &World,
        camera: &Camera,
        job: Job,
        stride: usize,
        effects: &mut Vec<Value>,
    ) {
        let page = job.page;
        let meshes = match render(world, page, stride) {
            Ok(meshes) => meshes,
            Err(why) => {
                if self.holding.remove(&page) {
                    handoff::show(page, &[], effects);
                }
                effects.push(
                    json!({"effect":"error","message":format!("Distant section {page:?}: {why}")}),
                );
                return;
            }
        };
        let words = meshes
            .iter()
            .map(|m| {
                m.positions.len()
                    + m.normals.len()
                    + m.colors.len()
                    + m.indices.len()
                    + m.uvs.len()
                    + m.layers.len()
            })
            .sum::<usize>();
        if !self.make_room(world, camera, page, words, effects) {
            if self.drawn.get(&page).is_some_and(|d| d.stride == 0) || self.holding.contains(&page)
            {
                self.retire(page, effects);
            }
            if words > MAX_WORDS {
                effects.push(json!({"effect":"error","message":"Distant section too large: reduce the number of exposed faces"}));
            } else if job.generated {
                self.queue.clear();
                self.revision = world.grid.revision();
            }
            return;
        }
        let names = meshes.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
        let held = self.handoffs
            && (self.holding.remove(&page)
                || self
                    .drawn
                    .get(&page)
                    .is_some_and(|old| handoff::hold(page, &old.names, effects)));
        for mut mesh in meshes {
            if self.handoffs {
                mesh.data.transition_ms = 0;
            }
            effects.push(crate::terrain_effect(&mesh, mesh.tile_texture));
        }
        if let Some(old) = self.drawn.remove(&page) {
            self.words -= old.words;
            for name in old.names {
                if !names.contains(&name) {
                    effects.push(json!({"effect":"remove_mesh","name":name}));
                }
            }
        }
        if held {
            handoff::show(page, &names, effects);
        }
        if names.is_empty() {
            if self.empty.len() >= MAX_PAGES {
                self.empty.pop_first();
            }
            self.empty.insert(page);
        } else {
            self.words += words;
            self.drawn.insert(
                page,
                Draw {
                    names,
                    words,
                    stride,
                },
            );
        }
    }
}

fn render(world: &World, page: Page, stride: usize) -> Result<Vec<MeshSubmission>, String> {
    let base = page.map(|x| x * SECTION);
    let extent = [0, 1, 2].map(|a| (world.grid.max()[a] - base[a]).min(SECTION));
    let rules = crate::light::LightRules::new(&world.registry, &world.palette);
    let levels = crate::water::Levels::new(&world.registry);
    let family = world.registry.families();
    let looks = world.registry.looks_at(world.seed);
    let layers = world
        .settings
        .texture_arrays
        .then(|| world.registry.texture_layers())
        .filter(|l| !l.is_empty() && l.len() <= blockloom_plugin_api::mesh::MAX_TEXTURE_LAYERS);
    let shading = mesher::Shading {
        ambient: world
            .settings
            .lighting
            .then(|| (world.settings.daylight.clamp(0., 1.) * 15.).round() as u8),
        rules: Some(&rules),
        family: Some(&family),
        looks: (!looks.is_empty()).then_some(&looks),
        water: (!levels.is_empty()).then_some(&levels),
        array: layers.as_deref(),
        ..Default::default()
    };
    let groups = mesher::mesh_region_lod(
        &world.grid,
        &world.palette,
        Some(&world.registry),
        shading,
        base,
        extent,
        world.voxel,
        Some(stride),
    );
    let mut meshes = Vec::new();
    for ((material, texture), group) in groups {
        if group.indices.is_empty() {
            continue;
        }
        let name = format!(
            "visual/{}",
            crate::chunk_name(page, material, texture.as_deref())
        );
        let blend = match group.layer {
            crate::registry::Layer::Opaque => MeshBlend::Opaque,
            crate::registry::Layer::Cutout => MeshBlend::Cutout,
            crate::registry::Layer::Translucent => MeshBlend::Translucent,
        };
        let gpu = if world.settings.gpu_meshing && blend.is_opaque() {
            crate::gpu_mesh::visual(&group, world.voxel)
        } else {
            None
        };
        let arrayed = texture.as_deref() == Some(mesher::ARRAY);
        let mesh = MeshData {
            name,
            positions: group.positions,
            normals: group.normals,
            colors: group.colors,
            indices: group.indices,
            origin: [0, 1, 2].map(|a| world.origin[a] + base[a] as f32 * world.voxel),
            emission: material
                .and_then(|m| world.palette.get(m))
                .filter(|m| m.emission > 0.0)
                .map(|m| m.color.map(|c| c * m.emission)),
            roughness: 0.9,
            // Translucent water already blends with the bed underneath.
            transition_ms: if blend == MeshBlend::Translucent {
                0
            } else {
                150
            },
            collider: false,
            collider_kind: ColliderKind::Trimesh,
            collider_boxes: Vec::new(),
            member: None,
            blend,
            texture_layers: if arrayed {
                layers.clone().unwrap_or_default()
            } else {
                Vec::new()
            },
            layers: group.layers,
            uvs: group.uvs,
            texture: group.texture.filter(|_| !arrayed),
            gpu,
            body: None,
            cull_cell: None,
        };
        mesh.check()?;
        meshes.push(MeshSubmission {
            tile_texture: group.tile_texture,
            ..MeshSubmission::from(mesh)
        });
    }
    Ok(meshes)
}

// Average the four corners so a greedy rectangle still fits one GPU record.
pub fn occlude(
    group: &mut mesher::Group,
    cells: &[crate::grid::Block],
    [nx, ny, _]: [usize; 3],
    voxel: f32,
    rules: Option<&crate::light::LightRules>,
) {
    let solid = |p: [usize; 3]| {
        let id = cells[(p[2] * ny + p[1]) * nx + p[0]];
        u32::from(id != 0 && rules.is_none_or(|r| !r.is_clear(id)))
    };
    for ((points, normals), colors) in group
        .positions
        .chunks_exact(12)
        .zip(group.normals.chunks_exact(12))
        .zip(group.colors.chunks_exact_mut(16))
    {
        let axis = if normals[0] != 0. {
            0
        } else if normals[1] != 0. {
            1
        } else {
            2
        };
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut total = 0;
        for (corner, p) in points.chunks_exact(3).enumerate() {
            let mut at = [0, 1, 2].map(|a| (p[a] / voxel).round() as usize);
            at[axis] += usize::from(normals[axis] > 0.);
            let mut side = |axis, low: bool| {
                let edge = at[axis];
                at[axis] += usize::from(low);
                edge + usize::from(!low)
            };
            let outer_u = side(u, corner == 0 || corner == 3);
            let outer_v = side(v, corner < 2);
            let mut a = at;
            a[u] = outer_u;
            let mut b = at;
            b[v] = outer_v;
            let sides = solid(a) + solid(b);
            a[v] = outer_v;
            total += if sides == 2 { 3 } else { sides + solid(a) };
        }
        let shade = 1. - (total as f32) * 0.025;
        for rgba in colors.chunks_exact_mut(4) {
            for c in &mut rgba[..3] {
                *c *= shade;
            }
        }
    }
}

// Keep the one-cell shell exact at every level. The halo then closes the same
// faces against a full, simplified or authored neighbour.
pub fn simplify(
    cells: &mut [crate::grid::Block],
    width: [usize; 3],
    stride: usize,
    registry: Option<&crate::registry::Registry>,
    infinite: bool,
) {
    let [nx, ny, nz] = width;
    let index = |x, y, z| (z * ny + y) * nx + x;
    if nx < 6 || nz < 6 || ny < 6 {
        return;
    }
    for z in (2..nz - 2).step_by(stride) {
        'patch: for x in (2..nx - 2).step_by(stride) {
            let end_x = (x + stride).min(nx - 2);
            let end_z = (z + stride).min(nz - 2);
            let mut profile = [(0, 0); 16];
            let mut count = 0;
            if infinite {
                // The infinite generator has solid strata and disconnected crowns.
                // Choose an actual column near the median silhouette, including its air gaps.
                for v in z..end_z {
                    for u in x..end_x {
                        let offset = index(u, 0, v);
                        let top = (1..ny - 1)
                            .rev()
                            .find(|&a| cells[offset + a * nx] != 0)
                            .unwrap_or(0);
                        profile[count] = (offset, top);
                        count += 1;
                    }
                }
                let columns = &mut profile[..count];
                let (source, _) = columns
                    .select_nth_unstable_by_key(count / 2, |&(_, top)| top)
                    .1
                    .to_owned();
                for &(offset, _) in columns.iter() {
                    if [1, ny - 2]
                        .into_iter()
                        .any(|a| (cells[offset + a * nx] == 0) != (cells[source + a * nx] == 0))
                    {
                        continue;
                    }
                    for a in 2..ny - 2 {
                        cells[offset + a * nx] = cells[source + a * nx];
                    }
                }
                continue;
            }
            let mut material = 0;
            let mut min = ny;
            let mut max = 0;
            for v in z..end_z {
                for u in x..end_x {
                    let Some(y) = (1..ny - 1).rev().find(|&y| cells[index(u, y, v)] != 0) else {
                        continue 'patch;
                    };
                    if y <= 1 || y >= ny - 2 {
                        continue 'patch;
                    }
                    let id = cells[index(u, y, v)];
                    if count == 0 {
                        material = id;
                        if registry.and_then(|r| r.get(id)).is_some_and(|d| {
                            !d.collide
                                || d.layer != crate::registry::Layer::Opaque
                                || !matches!(d.model, crate::registry::BlockModel::Cube)
                        }) {
                            continue 'patch;
                        }
                    }
                    if id != material {
                        continue 'patch;
                    }
                    min = min.min(y);
                    max = max.max(y);
                    if max - min > stride {
                        continue 'patch;
                    }
                    profile[count] = (index(u, 0, v), y);
                    count += 1;
                }
            }
            if max == min {
                continue;
            }
            let columns = &mut profile[..count];
            if columns
                .iter()
                .any(|&(i, y)| (min - 1..y).any(|a| cells[i + a * nx] == 0))
            {
                continue;
            }
            let target = columns
                .select_nth_unstable_by_key(count / 2, |&(_, y)| y)
                .1
                .1;
            for &(i, y) in columns.iter() {
                let below = cells[i + (y - 1) * nx];
                for a in y..target {
                    cells[i + a * nx] = below;
                }
                cells[i + target * nx] = material;
                for a in target + 1..=y {
                    cells[i + a * nx] = 0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Settings,
        grid::{Grid, Shape},
    };

    fn camera() -> Value {
        json!({"position":[16.0,16.0,3000.0],"forward":[0.0,0.0,-1.0],"up":[0.0,1.0,0.0],
        "fov_y":60.0,"viewport_width":1280,"viewport_height":720})
    }

    fn streamed(preset: &str) -> World {
        let settings = Settings {
            size: [8192., 160., 8192.],
            streamed: true,
            stream_radius: 0,
            vertical_radius: 0,
            max_pages: 1,
            preset: preset.into(),
            blocks: vec![r#"{"name":"brick","id":8,"textures":{"all":"brick.png"}}"#.to_owned()],
            ..Settings::default()
        };
        let mut world = World::new(&settings).unwrap();
        if preset == "graph" {
            world
                .load_graph(
                    r#"{"version":2,"domains":[{"name":"ground","priority":0,"transition":0,
            "climate":{"temperature":0,"moisture":0},"biomes":[{"name":"flat",
            "terrain":{"type":"less","inputs":[{"type":"y"},56]},
            "materials":{"type":"solidity","solid":"stone"}}]}]}"#,
                    7,
                    &Default::default(),
                )
                .unwrap();
        }
        world.generate(preset, 7).unwrap();
        world
    }

    fn frame(world: &mut World) -> Vec<Value> {
        let effects = world.visual_frame(&camera(), &Value::Null);
        for e in &effects {
            assert_ne!(e["effect"], "error", "{e}");
            assert_ne!(e["effect"], "mesh_visibility");
            if e["effect"] == "mesh" {
                let mesh = crate::unpack(e);
                mesh.check().unwrap();
                assert!(!mesh.collider && mesh.body.is_none());
            }
        }
        effects
    }

    #[test]
    fn switch_seed_retires_before_reuse() {
        let mut world = streamed("empty");
        world.grid.set([16, 22, 10], 8);
        let meshes = frame(&mut world);
        assert_eq!(meshes.len(), 1);
        world.generate("empty", 77).unwrap();
        world.grid.set([16, 24, 10], 8);
        let retired = frame(&mut world);
        assert_eq!(retired.len(), 1);
        assert_eq!(retired[0]["effect"], "remove_mesh");
        let replacement = frame(&mut world);
        assert_eq!(replacement.len(), 1);
        assert_eq!(replacement[0]["name"], meshes[0]["name"]);
        assert_ne!(replacement[0]["positions"], meshes[0]["positions"]);
    }

    #[test]
    fn an_evicted_section_hands_every_material_back_to_its_near_tiles() {
        let mut world = streamed("empty");
        world.distant.handoffs = true;
        world.invoke(&[[0; 3]]);
        world.grid.set([16, 4, 1], 8);
        world.grid.set([1, 4, 1], 7);
        let near = world.flush();
        assert!(frame(&mut world).is_empty());
        let names = |effects: &[Value]| -> BTreeSet<String> {
            effects
                .iter()
                .filter(|e| e["effect"] == "mesh")
                .map(|e| e["name"].as_str().unwrap().into())
                .collect()
        };
        let effect = |effects: &[Value], phase: &str| -> Value {
            let items = effects
                .iter()
                .filter(|e| {
                    e["effect"] == "mesh_handoff"
                        && e["phase"] == phase
                        && e["group"] == "section/0/0/0"
                })
                .collect::<Vec<_>>();
            assert_eq!(items.len(), 1, "{phase}");
            items[0].clone()
        };
        let change = |effects: &[Value], phase: &str| -> BTreeSet<String> {
            crate::serde_json_from(effect(effects, phase)["names"].clone()).unwrap()
        };
        let away = world.invoke(&[[0, 0, 93]]);
        assert_eq!(change(&away, "hold"), names(&near));
        assert_eq!(
            away.iter().filter(|e| e["effect"] == "remove_mesh").count(),
            names(&near).len()
        );
        assert!(world.distant.holding.contains(&[0; 3]));
        world.flush();
        let far = frame(&mut world);
        assert_eq!(change(&far, "show"), names(&far));
        assert_eq!(names(&far).len(), 2);
        assert!(
            far.iter()
                .filter(|e| e["effect"] == "mesh")
                .all(|e| e["transition_ms"] == 0 && e["collider"] == false)
        );
        assert!(world.distant.holding.is_empty());
        world.invoke(&[[0; 3]]);
        let back = world.flush();
        assert_eq!(change(&back, "hold"), names(&far));
        assert_eq!(change(&back, "show"), names(&near));
        assert_eq!(names(&back), names(&near));
        let before = world.invoke(&[[0, 0, 93]]);
        assert_eq!(change(&before, "hold"), names(&near));
        let mut look_away = camera();
        look_away["forward"] = json!([0., 0., 1.]);
        let away = world.visual_frame(&look_away, &Value::Null);
        assert!(change(&away, "show").is_empty());
        assert!(world.distant.holding.is_empty());
        assert!(world.distant.clear().is_empty());
        assert!(world.distant.handoffs);
    }

    #[test]
    fn arch_survives_eviction_checkpoint_and_promotion() {
        let mut world = streamed("empty");
        world.invoke(&[[0; 3]]);
        for x in 4..28 {
            world.grid.set([x, 22, 10], 8);
            if x == 4 || x == 27 {
                for y in 2..22 {
                    world.grid.set([x, y, 10], 8);
                }
            }
        }
        world.grid.set_shaped([16, 23, 10], 8, Shape::Slab);
        world.grid.set([16, 24, 10], 7);
        let near = world.flush();
        assert!(
            near.iter()
                .any(|e| e["effect"] == "mesh" && e["collider"] == true)
        );
        assert!(frame(&mut world).is_empty());
        world.invoke(&[[0, 0, 93]]);
        world.flush();
        let far = frame(&mut world);
        assert_eq!(world.grid.resident_pages(), 1);
        assert_eq!(far.len(), 2);
        assert!(far.iter().any(|e| !e["emission"].is_null()));
        let effect = far.iter().find(|e| e["texture"] == "brick.png").unwrap();
        assert_eq!(effect["tile_texture"], true);
        let brick = crate::unpack(effect);
        assert!(brick.positions.chunks_exact(3).any(|p| p[1] == 23.5));
        assert!(
            brick
                .positions
                .chunks_exact(3)
                .all(|p| p[2] == 10. || p[2] == 11.)
        );
        // The triangles face the camera over the lintel and posts only.
        let area: f32 = brick
            .indices
            .chunks_exact(3)
            .map(|t| {
                let [a, b, c] = [0, 1, 2].map(|i| &brick.positions[t[i] as usize * 3..]);
                ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).max(0.) * 0.5
            })
            .sum();
        assert_eq!(area, 64.5);
        assert!(frame(&mut world).is_empty());
        let mut saved = streamed("empty");
        saved.grid = Grid::restore(world.grid.snapshot(), world.palette.len()).unwrap();
        assert_eq!(frame(&mut saved), far);
        saved.invoke(&[[0; 3]]);
        let near = saved.flush();
        for e in far {
            assert!(
                near.iter()
                    .any(|n| n["effect"] == "remove_mesh" && n["name"] == e["name"])
            );
        }
        assert!(frame(&mut saved).is_empty());
    }

    #[test]
    fn build_and_remove_on_a_section_edge_replaces_both_sides() {
        let mut world = streamed("empty");
        world.grid.set([31, 10, 10], 1);
        world.flush();
        assert_eq!(crate::unpack(&frame(&mut world)[0]).indices.len(), 36);
        world.grid.set([32, 10, 10], 1);
        world.flush();
        let mut changed = frame(&mut world);
        changed.extend(frame(&mut world));
        assert_eq!(changed.len(), 2);
        assert!(changed.iter().all(|e| crate::unpack(e).indices.len() == 30));
        world.grid.set([31, 10, 10], 0);
        world.grid.set([32, 10, 10], 0);
        world.flush();
        let mut gone = frame(&mut world);
        gone.extend(frame(&mut world));
        assert_eq!(gone.len(), 2);
        assert!(gone.iter().all(|e| e["effect"] == "remove_mesh"));
        assert_eq!(world.distant.tiles(), 0);
        assert_eq!(world.grid.authored_pages().count(), 0);
    }

    #[test]
    fn built_sky_section_precedes_generated_terrain_and_distance_zero_clears() {
        let mut world = streamed("infinite");
        world.grid.set([12, 150, 12], 8);
        world.flush();
        let first = frame(&mut world);
        assert_eq!(first[0]["texture"], "brick.png");
        assert_eq!(first[0]["origin"][1], 128.0);
        assert!(world.distant.pending() > 0);
        assert!(
            frame(&mut world)
                .iter()
                .any(|e| e["effect"] == "mesh" && e["origin"][2] == 0.0)
        );
        world.settings.distant_chunks = 0;
        assert_eq!(frame(&mut world).len(), 2);
        assert!(!world.distant.active());
        assert_eq!(world.grid.resident_pages(), 0);
    }

    #[test]
    fn graph_prefetch_is_bounded_and_keeps_an_excavation() {
        let mut world = streamed("graph");
        world.grid.set([12, 55, 12], 0);
        world.flush();
        for _ in 0..8 {
            let before = world.grid.cached_graph_pages().len();
            let effects = frame(&mut world);
            assert!(world.grid.cached_graph_pages().len() <= before + 1);
            if let Some(e) = effects.first() {
                let mesh = crate::unpack(e);
                assert!(mesh.positions.chunks_exact(3).any(|p| p == [12., 23., 12.]));
                assert_eq!(world.grid.resident_pages(), 0);
                return;
            }
        }
        panic!("edited graph section never appeared");
    }

    #[test]
    fn face_masks_match_the_near_mesher_on_partial_sections() {
        let world = streamed("infinite");
        let rules = crate::light::LightRules::new(&world.registry, &world.palette);
        let shading = mesher::Shading {
            rules: Some(&rules),
            ..Default::default()
        };
        for extent in [[32; 3], [19, 28, 31], [1, 32, 7]] {
            let base = [32, 0, 64];
            let near = mesher::mesh_region_with(
                &world.grid,
                &world.palette,
                Some(&world.registry),
                shading,
                base,
                extent,
                1.,
            );
            let far = mesher::mesh_region_lod(
                &world.grid,
                &world.palette,
                Some(&world.registry),
                shading,
                base,
                extent,
                1.,
                Some(1),
            );
            assert_eq!(near, far);
        }
    }

    #[test]
    fn the_outer_shell_survives_mixed_resolution_and_daylight_changes() {
        let mut world = streamed("infinite");
        let page = [
            1,
            world.grid.height_at(48, 48).unwrap().div_euclid(SECTION),
            1,
        ];
        let base = page.map(|c| c * SECTION);
        let cells = world.grid.halo_cubes(base, [32; 3]);
        for stride in [2, 4] {
            let mut reduced = cells.clone();
            simplify(&mut reduced, [34; 3], stride, Some(&world.registry), true);
            assert!(reduced != cells);
            for (i, &b) in cells.iter().enumerate() {
                if [i % 34, i / 34 % 34, i / (34 * 34)]
                    .into_iter()
                    .any(|a| a <= 1 || a >= 32)
                {
                    assert_eq!(reduced[i], b);
                }
            }
        }
        world.settings.lighting = true;
        world.settings.gpu_meshing = true;
        let day = render(&world, page, 4).unwrap();
        assert!(day.iter().any(|m| m.gpu.is_some()));
        world.settings.daylight = 0.25;
        let night = render(&world, page, 4).unwrap();
        assert_eq!(day[0].positions, night[0].positions);
        assert!(day[0].colors[0] > night[0].colors[0]);
    }

    #[test]
    fn excavated_tree_column_uses_the_real_hole_even_at_the_coarsest_distance() {
        let mut world = streamed("infinite");
        let (x, z) = (2..30)
            .flat_map(|x| (2..30).map(move |z| (x, z)))
            .find(|&(x, z)| {
                let c = world.grid.infinite_column(x, z).unwrap();
                (1..c.highest()).any(|y| c.sample(y) == crate::palette::WOOD)
            })
            .expect("a real trunk");
        let top = world.grid.height_at(x, z).unwrap();
        for y in 0..=top {
            world.grid.set([x, y, z], 0);
        }
        world.flush();
        let page = [0, 0, 0];
        let expected = render(&world, page, 1).unwrap();
        let effects = frame(&mut world);
        assert_eq!(world.distant.drawn[&page].stride, 1);
        let mesh = crate::unpack(&effects[0]);
        assert_eq!(mesh.positions, expected[0].positions);
        assert_eq!(mesh.indices, expected[0].indices);
        assert!(
            mesh.positions
                .chunks_exact(3)
                .any(|p| p == [x as f32, 0., z as f32])
        );
        let mut saved = streamed("infinite");
        saved.grid = Grid::restore(world.grid.snapshot(), world.palette.len()).unwrap();
        saved.attach_generator();
        assert_eq!(frame(&mut saved), effects);
        assert_eq!(saved.grid.height_at(x, z), None);
    }

    #[test]
    fn full_detail_scales_with_the_world_and_does_not_grant_residency() {
        let mut world = World::new(&Settings {
            size: [32., 32., 256.],
            streamed: true,
            simulation_chunks: 0,
            stream_radius: 4,
            vertical_radius: 0,
            detail_chunks: 3,
            distant_chunks: 6,
            preset: "flat".into(),
            voxel_size: 0.5,
            origin: [-32., 1., -125.],
            lod_split_pixels: 100_000.,
            lod_merge_pixels: 50_000.,
            ..Default::default()
        })
        .unwrap();
        world.generate("flat", 7).unwrap();
        world.invoke(&[[0, 0, 7]]);
        world.flush();
        let mut view = camera();
        view["position"] = json!([-24., 9., -5.]);
        let settle = |w: &mut World| {
            for _ in 0..32 {
                let effects = w.visual_frame(&view, &Value::Null);
                for e in effects {
                    assert_ne!(e["effect"], "error", "{e}");
                    if e["effect"] == "mesh" {
                        assert!(!crate::unpack(&e).collider);
                    }
                }
                if w.distant.pending() == 0 {
                    break;
                }
            }
            assert_eq!(w.distant.pending(), 0);
            assert_eq!(w.grid.loaded_pages().collect::<Vec<_>>(), [[0, 0, 7]]);
            assert_eq!(w.visible, BTreeSet::from([[0, 0, 7]]));
            assert_eq!(
                w.collision_ready.keys().copied().collect::<Vec<_>>(),
                [[0, 0, 7]]
            );
        };
        settle(&mut world);
        assert_eq!(world.distant.drawn.len(), 6);
        for z in 1..=6 {
            assert_eq!(
                world.distant.drawn[&[0, 0, z]].stride,
                if z >= 4 { 1 } else { 4 }
            );
        }
        world
            .ranges(&json!({"simulation":0,"detail":1,"distant":6}))
            .unwrap();
        settle(&mut world);
        assert_eq!(world.distant.detailed(), 1);
        assert_eq!(world.range_status()["reduced_sections"], 5);
        world
            .ranges(&json!({"simulation":0,"detail":2,"distant":0}))
            .unwrap();
        settle(&mut world);
        assert_eq!(world.distant.drawn.len(), 2);
        assert_eq!(world.distant.detailed(), 2);
        world
            .ranges(&json!({"simulation":0,"detail":0,"distant":256}))
            .unwrap();
        settle(&mut world);
        assert_eq!(world.distant.drawn.len(), 7);
        assert_eq!(world.distant.detailed(), 0);
        assert!(!world.collision_region_ready([-24., 5., -26.], [-24., 6., -26.]));
        assert!(world.collision_needed.contains(&[0, 0, 6]));
    }

    #[test]
    fn a_failed_detail_upgrade_cannot_spend_a_different_sections_geometry() {
        let mut world = streamed("flat");
        let mut view = camera();
        view["render_distance"] = json!(4096.);
        view["split_pixels"] = json!(160.);
        view["merge_pixels"] = json!(120.);
        let camera = Camera::new(&crate::serde_json_from(view).unwrap()).unwrap();
        let mut far = Far::default();
        let page = [0, 0, 80];
        for (z, words) in [(70, 17), (80, 32), (90, MAX_WORDS - 49)] {
            far.drawn.insert(
                [0, 0, z],
                Draw {
                    names: vec![format!("draw/{z}")],
                    words,
                    stride: 4,
                },
            );
            far.words += words;
        }
        let mut effects = Vec::new();
        assert!(!far.make_room(&world, &camera, page, 50, &mut effects));
        assert!(far.limited);
        assert!(effects.is_empty());
        assert_eq!(far.drawn.len(), 3);
        assert_eq!(far.words, MAX_WORDS);
        let job = Job {
            page,
            span: 1,
            generated: true,
            unedited: true,
            distance: 0,
        };
        far.publish(&world, &camera, job, 1, &mut effects);
        assert!(effects.is_empty());
        assert_eq!(far.drawn[&page].stride, 4);
        world.grid.set([0, 9, 80 * SECTION], 8);
        far.drawn.get_mut(&page).unwrap().stride = 0;
        far.publish(&world, &camera, job, 1, &mut effects);
        assert_eq!(far.drawn[&page].stride, 1);
        assert!(effects.iter().any(|e| e["effect"] == "mesh"));
        assert!(far.words <= MAX_WORDS);
    }

    #[test]
    fn at_capacity_new_edits_take_priority_and_pre_generation_stays_visual() {
        let mut world = streamed("infinite");
        world.settings.pregen_distant = true;
        assert!(world.visual_frame(&Value::Null, &Value::Null).is_empty());
        assert_eq!(world.distant.tops.len(), 1);
        assert_eq!(world.grid.resident_pages(), 0);
        world.grid.set([10, 150, 12], 8);
        world.flush();
        world.distant.drawn.insert(
            [0, 0, 80],
            Draw {
                names: vec!["old".into()],
                words: MAX_WORDS,
                stride: 4,
            },
        );
        world.distant.words = MAX_WORDS;
        let events = frame(&mut world);
        assert!(
            events
                .iter()
                .any(|e| e["effect"] == "remove_mesh" && e["name"] == "old")
        );
        assert!(events.iter().any(|e| e["texture"] == "brick.png"));
        assert!(world.distant.words < MAX_WORDS);
    }

    #[test]
    #[ignore]
    fn compare_generated_sections() {
        let world = streamed("infinite");
        for stride in [None, Some(1), Some(2), Some(4)] {
            let rules = crate::light::LightRules::new(&world.registry, &world.palette);
            let shading = mesher::Shading {
                rules: Some(&rules),
                ..Default::default()
            };
            let mut times = Vec::new();
            let mut triangles = 0;
            for i in 0..64 {
                let base = [(i % 8 + 1) * 32, i / 32 * 32, (i / 8 % 4 + 1) * 32];
                let t = std::time::Instant::now();
                let groups = mesher::mesh_region_lod(
                    &world.grid,
                    &world.palette,
                    Some(&world.registry),
                    shading,
                    base,
                    [32; 3],
                    1.,
                    stride,
                );
                times.push(t.elapsed().as_micros());
                triangles += groups.values().map(|g| g.triangles()).sum::<usize>();
            }
            times.sort_unstable();
            eprintln!(
                "stride {stride:?}, {triangles} triangles, p50 {} us, p95 {} us",
                times[32], times[60]
            );
        }
    }
}
