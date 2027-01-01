//! Level of detail and occlusion, 3D only. `LodGroup` is the one selector:
//! anything with levels (primitives, later terrain chunks, trees, VFX) hands
//! it thresholds and meshes rather than picking its own. Occlusion is a
//! software Hi-Z over solid `Occluder` boxes, pruning the world camera's (or a
//! headset's eyes') visible list after Bevy's frustum pass, beside Bevy's own
//! GPU occlusion.
//! Cave culling drops plugin tiles no line of sight through air reaches.

use crate::batching::InstancedMaterial;
use crate::materials::BoxMaterial;
use crate::world::WorldCamera;
use bevy::camera::primitives::{Aabb, Frustum};
use bevy::camera::visibility::{
    CascadesVisibleEntities, NoCpuCulling, NoFrustumCulling, VisibleEntities,
};
use bevy::core_pipeline::{Core3d, mip_generation::experimental::depth::late_downsample_depth};
use bevy::ecs::entity::EntityHashSet;
use bevy::ecs::schedule::ScheduleCleanupPolicy;
use bevy::light::CascadeShadowConfig;
use bevy::math::{Affine3A, Mat3A, Vec3A};
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::occlusion_culling::OcclusionCulling;
use bevy::render::view::StereoEye;
use bevy::tasks::ComputeTaskPool;
use std::any::TypeId;
use std::collections::HashSet;

pub fn register(app: &mut App) {
    app.init_resource::<LodPolicy>()
        .init_resource::<OcclusionPolicy>()
        .init_resource::<Culling>()
        .init_resource::<CaveCulling>();
    // The next frame's early cull is only a first guess, and the late one puts
    // back what it got wrong. The early depth pyramid is guide enough, so skip
    // building a second one after the frame is drawn.
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        let _ = render.remove_systems_in_set(
            Core3d,
            late_downsample_depth,
            ScheduleCleanupPolicy::RemoveSystemsOnly,
        );
    }
}

/// One level: used while the screen size is at least `min_screen`. A level
/// without a mesh only reports itself, for things that thin out rather than
/// swap geometry.
#[derive(Clone, Debug)]
pub struct LodLevel {
    pub min_screen: f32,
    pub mesh: Option<Handle<Mesh>>,
}

/// Screen size is the bounding sphere's diameter over the viewport height.
/// Below the last level's `min_screen` the entity is culled from the main view.
#[derive(Component, Clone, Debug)]
pub struct LodGroup {
    levels: Vec<LodLevel>,
    radius: f32,
    current: Option<usize>,
    /// The lens it was last looked at through, and how far the eye may have
    /// travelled before its level could differ.
    settled: (u32, f64),
}

impl LodGroup {
    /// `radius` bounds the level-0 geometry in local space.
    pub fn new(radius: f32) -> Self {
        Self {
            levels: Vec::new(),
            radius,
            current: Some(0),
            settled: (0, 0.0),
        }
    }

    /// Says how big it really is, once that is known.
    pub fn set_radius(&mut self, radius: f32) {
        if self.radius != radius {
            self.radius = radius;
            self.settled = (0, 0.0);
        }
    }

    pub fn level(mut self, min_screen: f32, mesh: Option<Handle<Mesh>>) -> Self {
        self.levels.push(LodLevel { min_screen, mesh });
        self.levels
            .sort_by(|a, b| b.min_screen.total_cmp(&a.min_screen));
        self
    }

    // Read by content that hooks in; nothing in the runtime does yet.
    #[allow(dead_code)]
    pub fn levels(&self) -> &[LodLevel] {
        &self.levels
    }

    /// The level drawn now, or `None` while culled.
    #[cfg(test)]
    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// True once selection has pushed the group past its last level.
    /// Batching reads this so a culled prop never joins a merge it would
    /// still cost tris inside of.
    pub fn is_culled(&self) -> bool {
        !self.levels.is_empty() && self.current.is_none()
    }

    pub fn swaps_meshes(&self) -> bool {
        self.levels
            .iter()
            .filter(|level| level.mesh.is_some())
            .count()
            > 1
    }
}

/// Fired on an entity whose level changed, for consumers that react to it.
#[allow(dead_code)]
#[derive(EntityEvent, Clone, Copy, Debug)]
pub struct LodChanged {
    pub entity: Entity,
    pub level: Option<usize>,
    pub previous: Option<usize>,
}

/// The numbers LOD selection works to. Phase 5 tunes these.
#[derive(Resource, Clone, Debug)]
pub struct LodPolicy {
    pub enabled: bool,
    /// Multiplies every screen size: above 1 keeps detail further out.
    pub bias: f32,
    /// Relative band around each threshold, so a level never flickers.
    pub hysteresis: f32,
}

impl Default for LodPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            bias: 1.0,
            hysteresis: 0.1,
        }
    }
}

/// A solid box in the entity's local space that hides what is behind it.
/// It must be opaque and filled: a hollow shape would cull its contents.
#[derive(Component, Clone, Copy, Debug)]
pub struct Occluder(pub Aabb);

#[derive(Resource, Clone, Debug)]
pub struct OcclusionPolicy {
    /// The CPU Hi-Z pass over `Occluder`s.
    pub software: bool,
    /// Depth buffer width in texels; height follows the aspect.
    pub width: u32,
    pub max_occluders: usize,
    /// Occluders smaller than this on screen aren't drawn into the buffer.
    pub min_occluder_screen: f32,
    /// Bevy's two-phase GPU occlusion on the world camera, once the world
    /// has `gpu_occlusion_meshes` meshes. Its depth pyramid costs ~3 ms a
    /// frame on an integrated GPU, more than it saves in a small scene.
    pub gpu_occlusion: bool,
    pub gpu_occlusion_meshes: usize,
    /// Frustum culling on the GPU instead of the CPU, for scenes with many
    /// thousands of instances.
    pub gpu_frustum: bool,
    /// Skip plugin tiles (VOXEL caves) no line of sight through air reaches.
    /// Off until it is measured on an integrated GPU and the web player.
    pub caves: bool,
}

impl Default for OcclusionPolicy {
    fn default() -> Self {
        Self {
            software: true,
            width: 256,
            max_occluders: 64,
            min_occluder_screen: 0.05,
            gpu_occlusion: true,
            gpu_occlusion_meshes: 2000,
            gpu_frustum: false,
            caves: false,
        }
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct CullStats {
    pub lod_groups: usize,
    pub lod_reduced: usize,
    pub lod_culled: usize,
    pub occluders: usize,
    pub tested: usize,
    pub occluded: usize,
    /// Plugin tiles cave culling took out of the world camera's view.
    pub caves_hidden: usize,
}

/// Which tile of a plugin's cave map a mesh draws.
#[derive(Component, Clone, Copy, Debug)]
pub struct CullTile {
    pub map: usize,
    pub tile: [i32; 3],
}

/// Each plugin's cave map, by the index its `CullTile`s carry.
#[derive(Resource, Default)]
pub struct CaveCulling {
    pub maps: Vec<(String, blockloom_plugin_api::cull::CaveMap)>,
}

impl CaveCulling {
    pub fn index(&mut self, plugin: &str) -> usize {
        self.maps
            .iter()
            .position(|(p, _)| p == plugin)
            .unwrap_or_else(|| {
                self.maps.push((plugin.to_string(), Default::default()));
                self.maps.len() - 1
            })
    }

    /// Per map, the tiles the eye may see, or `None` to keep them all.
    fn reach(&self, eye: Vec3) -> Vec<Option<HashSet<[i32; 3]>>> {
        self.maps
            .iter()
            .map(|(_, map)| map.reach(map.tile_of(eye.to_array())))
            .collect()
    }
}

#[derive(Resource, Default)]
pub struct Culling {
    /// One for each camera: a headset has two.
    hiz: Vec<HiZ>,
    /// Everything past its last level, as `select_lod` left it.
    lod_hidden: EntityHashSet,
    pub stats: CullStats,
}

/// The screen size of a sphere of `radius` at `distance`.
fn screen_size(projection: &Projection, distance: f32, radius: f32) -> f32 {
    match projection {
        Projection::Perspective(p) => {
            if distance <= radius {
                f32::INFINITY
            } else {
                radius / (distance * (p.fov * 0.5).tan())
            }
        }
        Projection::Orthographic(o) => 2.0 * radius / o.area.height().max(f32::EPSILON),
        _ => f32::INFINITY,
    }
}

fn pick(levels: &[LodLevel], screen: f32) -> Option<usize> {
    levels.iter().position(|level| screen >= level.min_screen)
}

/// The level for `screen`, only leaving `current` once past the band.
fn next_level(
    levels: &[LodLevel],
    current: Option<usize>,
    screen: f32,
    hysteresis: f32,
) -> Option<usize> {
    let rank = |level: Option<usize>| level.unwrap_or(levels.len());
    let finer = pick(levels, screen / (1.0 + hysteresis));
    if rank(finer) < rank(current) {
        return finer;
    }
    let coarser = pick(levels, screen * (1.0 + hysteresis));
    if rank(coarser) > rank(current) {
        return coarser;
    }
    current
}

fn max_scale(transform: &GlobalTransform) -> f32 {
    let m = transform.affine().matrix3;
    m.x_axis
        .length()
        .max(m.y_axis.length())
        .max(m.z_axis.length())
}

/// What every group's level depends on besides where it and the eye stand.
#[derive(Clone, Copy, Default, PartialEq)]
struct LodLens {
    /// Tangent of half the view angle, or zero when size ignores distance.
    tan: f32,
    /// The orthographic view's height.
    height: f32,
    bias: f32,
    factors: [f32; 3],
    hysteresis: f32,
    enabled: bool,
    doorway_views: usize,
    /// Which way a headset player looks. Far from it they see little detail.
    looks: Option<Vec3>,
}

/// How far a headset player's head turns before levels are looked at again.
const LOOKED_AWAY: f32 = 0.07;

/// How much of its size something `away` radians from the middle of the view
/// is worth: all of it in the middle, less towards the edges, where neither
/// the eye nor the headset's lens shows the difference.
fn edge_worth(away: f32) -> f32 {
    let out = ((away - 0.45) / 0.5).clamp(0.0, 1.0);
    1.0 - 0.6 * out
}

/// How far the eye has come, which says whose level could have changed.
#[derive(Default)]
pub struct LodTravel {
    lens: LodLens,
    /// Counts lenses. Zero is a group never looked at.
    epoch: u32,
    eye: Vec3,
    distance: f64,
}

/// How far the eye can move before a group `distance` away leaves `level`.
fn lod_margin(
    levels: &[LodLevel],
    level: Option<usize>,
    distance: f32,
    radius: f32,
    scale: f32,
    lens: &LodLens,
) -> f32 {
    if lens.tan <= 0.0 || !lens.enabled {
        return f32::INFINITY;
    }
    let at = |screen: f32| radius * scale / (screen.max(1e-9) * lens.tan);
    let band = 1.0 + lens.hysteresis;
    let level = level.unwrap_or(levels.len());
    let farther = levels
        .get(level)
        .map_or(f32::INFINITY, |l| at(l.min_screen / band) - distance);
    let nearer = level.checked_sub(1).map_or(f32::INFINITY, |finer| {
        distance - at(levels[finer].min_screen * band).max(radius)
    });
    // Short of the edge, so rounding only ever looks a little early.
    farther.min(nearer) * 0.999 - 1e-3
}

pub fn select_lod(
    mut commands: Commands,
    policy: Res<LodPolicy>,
    scaling: Option<Res<crate::quality::Scaling>>,
    headset: Option<Res<crate::xr::Headset>>,
    mut culling: ResMut<Culling>,
    mut travel: Local<LodTravel>,
    cameras: Query<(&GlobalTransform, &Projection, &Camera), With<WorldCamera>>,
    doors: Query<(&GlobalTransform, Ref<Frustum>), With<crate::doorways3::camera::DoorCamera>>,
    mut groups: Query<(
        Entity,
        Ref<GlobalTransform>,
        &mut LodGroup,
        Option<&mut Mesh3d>,
        Has<crate::terrain::TerrainChunk>,
        Has<crate::terrain::vegetation::ScatterInstance>,
    )>,
) {
    // A headset's eyes draw for the world camera, which rests.
    let camera = cameras
        .iter()
        .find(|(.., camera)| camera.is_active || headset.is_some());
    let mut lens = LodLens {
        bias: policy.bias,
        factors: scaling.as_ref().map_or([1.0; 3], |s| {
            let [terrain, vegetation, rest, ..] = s.geometry.factors;
            [terrain, vegetation, rest]
        }),
        hysteresis: policy.hysteresis,
        enabled: policy.enabled && camera.is_some(),
        doorway_views: doors.iter().len(),
        ..default()
    };
    if let Some((eye, projection, _)) = camera {
        match projection {
            Projection::Perspective(p) => lens.tan = (p.fov * 0.5).tan(),
            Projection::Orthographic(o) => lens.height = o.area.height(),
            _ => {}
        }
        if headset.is_some() {
            let looks = *eye.forward();
            let before = travel
                .lens
                .looks
                .filter(|was| was.dot(looks) > LOOKED_AWAY.cos());
            lens.looks = Some(before.unwrap_or(looks));
        }
        travel.distance += f64::from(eye.translation().distance(travel.eye));
        travel.eye = eye.translation();
    }
    if travel.epoch == 0 || travel.lens != lens || doors.iter().any(|(_, f)| f.is_changed()) {
        travel.lens = lens;
        travel.epoch = travel.epoch.wrapping_add(1).max(1);
    }
    let mut stats = CullStats::default();
    for (entity, transform, mut group, mesh, terrain, vegetation) in &mut groups {
        if group.levels.is_empty() {
            continue;
        }
        stats.lod_groups += 1;
        let settled = group.settled.0 == travel.epoch
            && travel.distance < group.settled.1
            && !group.is_changed()
            && !transform.is_changed();
        let level = match camera {
            _ if settled => group.current,
            Some((eye, projection, _)) if policy.enabled => {
                let centre = transform.translation();
                let mut distance = eye.translation().distance(centre);
                let radius = group.radius * max_scale(&transform);
                // An exit can be far across the world but only one step past the opening.
                if lens.doorway_views != 0 {
                    let sphere = bevy::camera::primitives::Sphere {
                        center: centre.into(),
                        radius,
                    };
                    for (other, frustum) in &doors {
                        if frustum.intersects_sphere(&sphere, true) {
                            distance = distance.min(other.translation().distance(centre));
                        }
                    }
                }
                let scale = policy.bias
                    * if terrain {
                        lens.factors[0]
                    } else if vegetation {
                        lens.factors[1]
                    } else {
                        lens.factors[2]
                    };
                let worth = lens
                    .looks
                    .filter(|_| distance > radius)
                    .map_or(1.0, |looks| {
                        let to = transform.translation() - eye.translation();
                        // By its nearest edge, so nothing beside the player counts.
                        let wide = (radius / distance).asin();
                        edge_worth(to.angle_between(looks) - wide)
                    });
                let whole = screen_size(projection, distance, radius) * scale;
                let scale = scale * worth;
                let mut level = next_level(
                    &group.levels,
                    group.current,
                    whole * worth,
                    policy.hysteresis,
                );
                // Coarser at the edges, but never gone from them.
                if level.is_none() && worth < 1.0 && pick(&group.levels, whole).is_some() {
                    level = Some(group.levels.len() - 1);
                }
                let margin = lod_margin(&group.levels, level, distance, radius, scale, &lens);
                // Not a change anyone after a level is waiting for.
                group.bypass_change_detection().settled =
                    (travel.epoch, travel.distance + f64::from(margin));
                level
            }
            _ => Some(0),
        };
        match level {
            None => stats.lod_culled += 1,
            Some(level) if level > 0 => stats.lod_reduced += 1,
            _ => {}
        }
        if level == group.current {
            continue;
        }
        let previous = group.current;
        group.current = level;
        if level.is_none() {
            culling.lod_hidden.insert(entity);
        } else {
            culling.lod_hidden.remove(&entity);
        }
        if let (Some(level), Some(mut mesh)) = (level, mesh)
            && let Some(handle) = &group.levels[level].mesh
            && mesh.0 != *handle
        {
            mesh.0 = handle.clone();
        }
        commands.trigger(LodChanged {
            entity,
            level,
            previous,
        });
    }
    // Groups that went away while culled are still listed.
    if culling.lod_hidden.len() != stats.lod_culled {
        culling.lod_hidden = groups
            .iter()
            .filter(|(_, _, group, ..)| group.is_culled())
            .map(|(entity, ..)| entity)
            .collect();
    }
    culling.stats.lod_groups = stats.lod_groups;
    culling.stats.lod_reduced = stats.lod_reduced;
    culling.stats.lod_culled = stats.lod_culled;
}

/// Whether GPU occlusion should be on for `meshes` meshes. It turns off
/// again only below half the threshold, so a scene near it doesn't flip.
pub fn gpu_occlusion_wanted(policy: &OcclusionPolicy, meshes: usize, on: bool) -> bool {
    let at = if on {
        policy.gpu_occlusion_meshes / 2
    } else {
        policy.gpu_occlusion_meshes
    };
    policy.gpu_occlusion && meshes >= at
}

/// Keeps the world camera's GPU culling in step with the policy.
pub fn configure_cameras(
    mut commands: Commands,
    policy: Res<OcclusionPolicy>,
    cameras: Query<(Entity, Has<OcclusionCulling>, Has<NoCpuCulling>), With<WorldCamera>>,
    meshes: Query<(), With<Mesh3d>>,
    dense: Query<(), With<crate::dense::DenseModel>>,
) {
    let count = meshes.iter().len();
    // It tests against the last frame's depth, where the coarse side of a
    // streamed piece hides the fine one that takes its place.
    let swaps = !dense.is_empty();
    for (entity, occlusion, gpu_frustum) in &cameras {
        let mut camera = commands.entity(entity);
        let want = !swaps && gpu_occlusion_wanted(&policy, count, occlusion);
        match (want, occlusion) {
            (true, false) => {
                camera.insert(OcclusionCulling);
            }
            (false, true) => {
                camera.remove::<OcclusionCulling>();
            }
            _ => {}
        }
        match (policy.gpu_frustum, gpu_frustum) {
            (true, false) => {
                camera.insert(NoCpuCulling);
            }
            (false, true) => {
                camera.remove::<NoCpuCulling>();
            }
            _ => {}
        }
    }
}

/// How many meshes one task tests against the occlusion buffer.
const TESTS_PER_TASK: usize = 512;

/// A camera drawing the world, and the list of what it draws.
type Watching = (
    &'static GlobalTransform,
    &'static Projection,
    &'static Camera,
    &'static mut VisibleEntities,
    Option<&'static StereoEye>,
);

/// The cameras the player sees the world through.
type Watchers = Or<(With<WorldCamera>, With<crate::xr::EyeCamera>)>;

/// Takes LOD-culled and occluded meshes out of the world camera's visible
/// list, or both eyes' with a headset on. Shadow views keep their own lists, so
/// hidden casters still cast.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn cull_views(
    policy: Res<OcclusionPolicy>,
    mut culling: ResMut<Culling>,
    mut cameras: Query<Watching, Watchers>,
    occluders: Query<(
        &Occluder,
        &GlobalTransform,
        &InheritedVisibility,
        Option<&MeshMaterial3d<StandardMaterial>>,
        Option<&MeshMaterial3d<InstancedMaterial>>,
        Option<&MeshMaterial3d<BoxMaterial>>,
    )>,
    bounds: Query<(&Aabb, &GlobalTransform)>,
    tiles: Query<&CullTile>,
    caves: Option<Res<CaveCulling>>,
    standard: Res<Assets<StandardMaterial>>,
    instanced: Res<Assets<InstancedMaterial>>,
    boxes: Res<Assets<BoxMaterial>>,
    warmup: Option<Res<crate::streaming::Warmup>>,
) {
    let culling = &mut *culling;
    culling.stats.occluders = 0;
    culling.stats.tested = 0;
    culling.stats.occluded = 0;
    culling.stats.caves_hidden = 0;
    // Warming draws everything, so every pipeline compiles up front.
    if warmup.is_some_and(|warmup| warmup.active()) {
        return;
    }
    let mut views: Vec<_> = cameras
        .iter_mut()
        .filter(|(_, _, camera, ..)| camera.is_active)
        .collect();
    let Culling {
        hiz,
        lod_hidden,
        stats,
    } = &mut *culling;
    let lod_hidden = &*lod_hidden;

    let reached: Vec<_> = views
        .iter()
        .map(|(eye, ..)| {
            caves
                .as_deref()
                .filter(|caves| policy.caves && !caves.maps.is_empty())
                .map(|caves| caves.reach(eye.translation()))
        })
        .collect();

    hiz.resize_with(views.len(), HiZ::default);
    let mut drawn = Vec::with_capacity(views.len());
    for ((eye, projection, ..), hiz) in views.iter().zip(&mut *hiz) {
        let lens = Lens::through(eye, projection).filter(|_| policy.software);
        let Some(lens) = lens else {
            drawn.push(false);
            continue;
        };
        let opaque = |alpha: AlphaMode| alpha == AlphaMode::Opaque;
        // Squared, so the many small boxes are turned down without a root.
        let least = (lens.tan_y * policy.min_occluder_screen).powi(2);
        let mut chosen: Vec<(f32, Aabb, Affine3A)> = occluders
            .iter()
            .filter(|(_, _, visible, ..)| visible.get())
            .filter_map(|(occluder, transform, _, s, i, b)| {
                let affine = transform.affine();
                let center = affine.transform_point3a(occluder.0.center);
                let radius = (affine.matrix3 * occluder.0.half_extents).length_squared();
                let distance = center.distance_squared(eye.translation_vec3a());
                if radius < distance * least && radius < distance {
                    return None;
                }
                let screen = lens.screen_size(distance.sqrt(), radius.sqrt());
                (screen >= policy.min_occluder_screen)
                    .then_some((screen, occluder.0, affine, s, i, b))
            })
            .filter(|(.., s, i, b)| {
                s.and_then(|m| standard.get(&m.0))
                    .map(|m| opaque(m.alpha_mode))
                    .or_else(|| {
                        i.and_then(|m| instanced.get(&m.0))
                            .map(|m| opaque(m.base.alpha_mode))
                    })
                    .or_else(|| {
                        b.and_then(|m| boxes.get(&m.0))
                            .map(|m| opaque(m.base.alpha_mode))
                    })
                    .unwrap_or(false)
            })
            .map(|(screen, aabb, affine, ..)| (screen, aabb, affine))
            .collect();
        chosen.sort_by(|a, b| b.0.total_cmp(&a.0));
        chosen.truncate(policy.max_occluders);
        drawn.push(!chosen.is_empty());
        if chosen.is_empty() {
            continue;
        }
        stats.occluders = stats.occluders.max(chosen.len());
        let width = policy.width.clamp(16, 2048) as usize;
        let aspect = (lens.tan_x / lens.tan_y).max(0.01);
        let height = ((width as f32 / aspect).round() as usize).clamp(8, 2048);
        hiz.begin(width, height, lens);
        for (_, aabb, affine) in &chosen {
            hiz.draw_box(aabb, affine);
        }
        hiz.finish();
    }

    let hiz = &*hiz;
    let both: Vec<usize> = (0..views.len()).collect();
    for (index, (.., visible, eye)) in views.iter_mut().enumerate() {
        // An eye that draws for both keeps what either can see.
        let looking = if eye.is_some_and(StereoEye::draws_both) {
            &both[..]
        } else {
            &both[index..=index]
        };
        let mut removed = EntityHashSet::default();

        if looking.iter().any(|&eye| reached[eye].is_some()) {
            for entity in visible.get(TypeId::of::<Mesh3d>()) {
                let Ok(tile) = tiles.get(*entity) else {
                    continue;
                };
                let sealed = looking.iter().all(|&eye| {
                    let seen = reached[eye].as_ref().and_then(|maps| maps.get(tile.map));
                    matches!(seen, Some(Some(seen)) if !seen.contains(&tile.tile))
                });
                if sealed && removed.insert(*entity) {
                    stats.caves_hidden += 1;
                }
            }
        }

        if looking.iter().all(|&eye| drawn[eye]) {
            let test = |entities: &[Entity]| {
                let (mut tested, mut occluded) = (0, Vec::new());
                for entity in entities {
                    if removed.contains(entity) || lod_hidden.contains(entity) {
                        continue;
                    }
                    let Ok((aabb, transform)) = bounds.get(*entity) else {
                        continue;
                    };
                    tested += 1;
                    let world = transform.affine();
                    let mut behind = false;
                    let nowhere = looking.iter().all(|&eye| {
                        let look = hiz[eye].look(aabb, &world);
                        behind |= look == Look::Behind;
                        look != Look::Seen
                    });
                    // Off every screen is for the frustum to say.
                    if nowhere && behind {
                        occluded.push(*entity);
                    }
                }
                (tested, occluded)
            };
            let entities = visible.get(TypeId::of::<Mesh3d>());
            // Handing work out costs more than a short list takes.
            let results = if entities.len() <= TESTS_PER_TASK {
                vec![test(entities)]
            } else {
                ComputeTaskPool::get_or_init(Default::default).scope(|scope| {
                    for part in entities.chunks(TESTS_PER_TASK) {
                        scope.spawn(async { test(part) });
                    }
                })
            };
            for (tested, occluded) in results {
                stats.tested += tested;
                stats.occluded += occluded.len();
                removed.extend(occluded);
            }
        }
        if !removed.is_empty() || !lod_hidden.is_empty() {
            visible
                .get_mut(TypeId::of::<Mesh3d>())
                .retain(|entity| !removed.contains(entity) && !lod_hidden.contains(entity));
        }
    }
}

/// Takes casters whose shadow can't land in the world camera's view (or either
/// eye's) out of the sun's cascades: Bevy keeps every mesh in the box around
/// each cascade.
pub fn cull_casters(
    mut suns: Query<(
        &DirectionalLight,
        &GlobalTransform,
        &CascadeShadowConfig,
        &mut CascadesVisibleEntities,
    )>,
    cameras: Query<
        (
            Entity,
            &GlobalTransform,
            &Frustum,
            Option<&crate::xr::BothSee>,
        ),
        Watchers,
    >,
    bounds: Query<(&Aabb, &GlobalTransform), Without<NoFrustumCulling>>,
) {
    for (sun, transform, cascades, mut casters) in &mut suns {
        if !sun.shadow_maps_enabled {
            continue;
        }
        let light = transform.forward().as_vec3();
        // Room for the shadow filter and bias to reach past the view's edge.
        let margin = cascades.bounds.last().map_or(1.0, |far| 1.0 + far * 0.05);
        for (camera, eye, frustum, both) in &cameras {
            let Some(views) = casters.entities.get_mut(&camera) else {
                continue;
            };
            let forward = eye.forward().as_vec3();
            let depth = forward.dot(eye.translation());
            let mut work = Vec::with_capacity(views.len());
            for (i, view) in views.iter_mut().enumerate() {
                let Some(far) = cascades.bounds.get(i) else {
                    continue;
                };
                let near = i.checked_sub(1).map_or(0.0, |i| {
                    cascades.bounds[i] * (1.0 - cascades.overlap_proportion)
                });
                let mut planes = [Vec4::ZERO; 8];
                // Eyes that face apart don't share these two.
                if both.is_none_or(|both| both.parallel) {
                    planes[0] = forward.extend(-depth - near);
                    planes[1] = (-forward).extend(depth + far);
                }
                let sides = both.map_or(&frustum.half_spaces, |both| &both.view.half_spaces);
                for (plane, side) in planes[2..].iter_mut().zip(sides) {
                    *plane = side.normal_d();
                }
                work.push((planes, &mut view.entities));
            }
            let keep = |planes: &[Vec4; 8], entities: &mut Vec<Entity>| {
                entities.retain(|&caster| {
                    bounds.get(caster).map_or(true, |(aabb, transform)| {
                        shadow_reaches(planes, aabb, &transform.affine(), light, margin)
                    })
                });
            };
            if work.iter().map(|(_, list)| list.len()).sum::<usize>() <= TESTS_PER_TASK {
                for (planes, entities) in work {
                    keep(&planes, entities);
                }
            } else {
                ComputeTaskPool::get_or_init(Default::default).scope(|scope| {
                    for (planes, entities) in work {
                        let keep = &keep;
                        scope.spawn(async move { keep(&planes, entities) });
                    }
                });
            }
        }
    }
}

/// Whether a box swept along the light can meet the space inside `planes`.
fn shadow_reaches(
    planes: &[Vec4],
    aabb: &Aabb,
    transform: &Affine3A,
    light: Vec3,
    margin: f32,
) -> bool {
    let center = transform.transform_point3a(aabb.center);
    planes.iter().all(|plane| {
        let normal = plane.truncate();
        let reach = (transform.matrix3.transpose() * Vec3A::from(normal))
            .abs()
            .dot(aabb.half_extents);
        normal.dot(light) > 0.0 || normal.dot(center.into()) + plane.w + reach + margin >= 0.0
    })
}

#[derive(Clone, Copy)]
struct Lens {
    view: Affine3A,
    tan_x: f32,
    tan_y: f32,
    near: f32,
}

impl Lens {
    /// How a camera sees, if it sees in perspective.
    fn through(eye: &GlobalTransform, projection: &Projection) -> Option<Self> {
        let view = eye.affine().inverse();
        match projection {
            Projection::Perspective(perspective) => {
                let tan_y = (perspective.fov * 0.5).tan();
                Some(Self {
                    view,
                    tan_x: tan_y * perspective.aspect_ratio.max(0.01),
                    tan_y,
                    near: perspective.near.max(1e-3),
                })
            }
            Projection::Orthographic(_) => None,
            // A headset's eye sees further to one side than the other. Leaning
            // the world over by the middle of its picture makes it even.
            Projection::Custom(custom) => {
                let corners = custom.get_frustum_corners(-1.0, -1.0);
                let corners = &corners[..4];
                let min = corners.iter().fold(Vec3A::MAX, |a, b| a.min(*b));
                let max = corners.iter().fold(Vec3A::MIN, |a, b| a.max(*b));
                let middle = (min + max) * 0.5;
                let half = (max - min) * 0.5;
                if !half.is_finite() || half.x <= 0.0 || half.y <= 0.0 {
                    return None;
                }
                let lean =
                    Mat3A::from_cols(Vec3A::X, Vec3A::Y, Vec3A::new(middle.x, middle.y, 1.0));
                Some(Self {
                    view: Affine3A::from_mat3(lean.into()) * view,
                    tan_x: half.x,
                    tan_y: half.y,
                    near: custom.get_clip_from_view().w_axis.z.max(1e-3),
                })
            }
        }
    }

    /// The screen size of a sphere of `radius` at `distance`.
    fn screen_size(&self, distance: f32, radius: f32) -> f32 {
        if distance <= radius {
            f32::INFINITY
        } else {
            radius / (distance * self.tan_y)
        }
    }
}

impl Default for Lens {
    fn default() -> Self {
        Self {
            view: Affine3A::IDENTITY,
            tan_x: 1.0,
            tan_y: 1.0,
            near: 0.1,
        }
    }
}

/// A software depth pyramid of reciprocal view distances, zero where nothing
/// is. Level 0 holds the nearest occluder per texel, each level above the
/// farthest of four below, so one lookup bounds a whole screen rectangle.
#[derive(Default)]
struct HiZ {
    lens: Lens,
    levels: Vec<(usize, usize, Vec<f32>)>,
    raw: Vec<f32>,
    /// `raw` with each texel the farthest of its row neighbours.
    across: Vec<f32>,
    /// Pixel centres along a row.
    columns: Vec<f32>,
}

impl HiZ {
    fn begin(&mut self, width: usize, height: usize, lens: Lens) {
        self.lens = lens;
        self.raw.clear();
        self.raw.resize(width * height, 0.0);
        if self.columns.len() != width {
            self.columns = (0..width).map(|x| x as f32 + 0.5).collect();
        }
        self.levels.truncate(1);
        if self.levels.is_empty() {
            self.levels.push((0, 0, Vec::new()));
        }
        self.levels[0].0 = width;
        self.levels[0].1 = height;
    }

    fn size(&self) -> (usize, usize) {
        (self.levels[0].0, self.levels[0].1)
    }

    /// View-space point to pixel coordinates and view distance.
    fn project(&self, p: Vec3) -> Vec3 {
        let (w, h) = self.size();
        let d = -p.z;
        Vec3::new(
            (p.x / (d * self.lens.tan_x) * 0.5 + 0.5) * w as f32,
            (0.5 - p.y / (d * self.lens.tan_y) * 0.5) * h as f32,
            d,
        )
    }

    /// A view-space direction's dot with the ray through a pixel, as its
    /// slope along x, its slope along y and its value at the origin.
    fn over_screen(&self, normal: Vec3) -> Vec3 {
        let (w, h) = self.size();
        let (x, y) = (normal.x * self.lens.tan_x, normal.y * self.lens.tan_y);
        Vec3::new(2.0 * x / w as f32, -2.0 * y / h as f32, y - x - normal.z)
    }

    /// Draws the faces of a solid box that face the camera. From inside it
    /// every face points away, so it hides nothing.
    fn draw_box(&mut self, aabb: &Aabb, world: &Affine3A) {
        let to_view = self.lens.view * *world;
        let normals = to_view.matrix3.inverse().transpose();
        let center = Vec3::from(aabb.center);
        let half = Vec3::from(aabb.half_extents);
        for axis in 0..3 {
            let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
            for sign in [-1.0f32, 1.0] {
                let mut face = center;
                face[axis] += sign * half[axis];
                let mut normal = Vec3::ZERO;
                normal[axis] = sign;
                let normal = Vec3::from(normals * Vec3A::from(normal));
                let face_view = to_view.transform_point3(face);
                if normal.dot(face_view) >= 0.0 {
                    continue;
                }
                let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(u, v)| {
                    let mut p = face;
                    p[b] += u * half[b];
                    p[c] += v * half[c];
                    to_view.transform_point3(p)
                });
                self.draw_face(&corners, face_view, normal);
            }
        }
    }

    /// Fills the texels whose ray passes inside every edge. An edge and the
    /// eye span a plane, so a face reaching behind the camera needs no clip.
    fn draw_face(&mut self, corners: &[Vec3; 4], center: Vec3, normal: Vec3) {
        let (w, h) = self.size();
        let near = self.lens.near;
        let (mut top, mut bottom) = (0.0, h as f32);
        if corners.iter().all(|p| -p.z >= near) {
            let rows = corners.map(|p| self.project(p).y);
            top = rows.iter().copied().fold(f32::MAX, f32::min);
            bottom = rows.iter().copied().fold(f32::MIN, f32::max);
        } else if corners.iter().all(|p| -p.z < near) {
            return;
        }
        let mut edges = [Vec3::ZERO; 4];
        for (i, edge) in edges.iter_mut().enumerate() {
            let side = corners[i].cross(corners[(i + 1) % 4]);
            *edge = self.over_screen(if side.dot(center) < 0.0 { -side } else { side });
        }
        // Reciprocal distance is linear across the screen.
        let depth = self.over_screen(normal / normal.dot(center));
        if !depth.is_finite() {
            return;
        }
        let nearest = 1.0 / near;
        // A shared edge must not drop the centres on it.
        const SLACK: f32 = 1e-3;
        let first = top.floor().max(0.0) as usize;
        let last = (bottom.ceil().max(0.0) as usize).min(h);
        for y in first..last {
            let row = y as f32 + 0.5;
            let (mut from, mut to) = (0.0f32, w as f32);
            for edge in &edges {
                let at = edge.y * row + edge.z;
                if edge.x > 0.0 {
                    from = from.max(-at / edge.x - SLACK);
                } else if edge.x < 0.0 {
                    to = to.min(-at / edge.x + SLACK);
                } else if at < 0.0 {
                    to = 0.0;
                }
            }
            let start = (from - 0.5).ceil().max(0.0) as usize;
            let end = ((to + 0.5).floor().max(0.0) as usize).min(w);
            if start >= end {
                continue;
            }
            let at = depth.y * row + depth.z;
            let texels = &mut self.raw[y * w + start..y * w + end];
            for (texel, x) in texels.iter_mut().zip(&self.columns[start..end]) {
                let depth = depth.x * x + at;
                // Nearer than the near plane is never drawn.
                let depth = if depth <= nearest { depth } else { 0.0 };
                *texel = if depth > *texel { depth } else { *texel };
            }
        }
    }

    /// Erodes coverage by a texel, since a sampled pixel centre says nothing
    /// about its edges, then builds the pyramid.
    fn finish(&mut self) {
        let (w, h) = self.size();
        let least = |a: f32, b: f32| if a < b { a } else { b };
        self.across.resize(w * h, 0.0);
        for (out, row) in self
            .across
            .chunks_exact_mut(w)
            .zip(self.raw.chunks_exact(w))
        {
            out.copy_from_slice(row);
            for (out, right) in out.iter_mut().zip(&row[1..]) {
                *out = least(*out, *right);
            }
            for (out, left) in out[1..].iter_mut().zip(row) {
                *out = least(*out, *left);
            }
        }
        let mut base = std::mem::take(&mut self.levels[0].2);
        base.clear();
        base.extend_from_slice(&self.across);
        for y in 0..h {
            let out = &mut base[y * w..(y + 1) * w];
            for other in [y.checked_sub(1), (y + 1 < h).then_some(y + 1)] {
                let Some(other) = other else { continue };
                for (out, near) in out.iter_mut().zip(&self.across[other * w..]) {
                    *out = least(*out, *near);
                }
            }
        }
        self.levels[0].2 = base;
        let (mut lw, mut lh) = (w, h);
        let mut level = 0;
        while lw > 1 || lh > 1 {
            let (nw, nh) = (lw.div_ceil(2), lh.div_ceil(2));
            let mut next = match self.levels.get_mut(level + 1) {
                Some(slot) => std::mem::take(&mut slot.2),
                None => Vec::new(),
            };
            next.clear();
            next.resize(nw * nh, 0.0);
            let below = &self.levels[level].2;
            for (y, out) in next.chunks_exact_mut(nw).enumerate() {
                let upper = &below[y * 2 * lw..][..lw];
                let lower = &below[(y * 2 + 1).min(lh - 1) * lw..][..lw];
                for ((out, a), b) in out.iter_mut().zip(upper.chunks(2)).zip(lower.chunks(2)) {
                    *out = least(least(a[0], a[a.len() - 1]), least(b[0], b[b.len() - 1]));
                }
            }
            if self.levels.len() == level + 1 {
                self.levels.push((nw, nh, next));
            } else {
                self.levels[level + 1] = (nw, nh, next);
            }
            (lw, lh) = (nw, nh);
            level += 1;
        }
        self.levels.truncate(level + 1);
    }

    /// Whether any of the box shows past the drawn occluders. Anything
    /// crossing the near plane is taken to.
    fn look(&self, aabb: &Aabb, world: &Affine3A) -> Look {
        let (w, h) = self.size();
        let to_view = self.lens.view * *world;
        let (mut min, mut max) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        let mut nearest = f32::MAX;
        let center = to_view.transform_point3a(aabb.center);
        let x = to_view.matrix3.x_axis * aabb.half_extents.x;
        let y = to_view.matrix3.y_axis * aabb.half_extents.y;
        let z = to_view.matrix3.z_axis * aabb.half_extents.z;
        for i in 0..8 {
            let along = |bit: i32, axis: Vec3A| if i & bit == 0 { -axis } else { axis };
            let view = Vec3::from(center + along(1, x) + along(2, y) + along(4, z));
            if -view.z < self.lens.near {
                return Look::Seen;
            }
            let p = self.project(view);
            min = min.min(p.truncate());
            max = max.max(p.truncate());
            nearest = nearest.min(p.z);
        }
        if max.x < 0.0 || max.y < 0.0 || min.x >= w as f32 || min.y >= h as f32 {
            return Look::Outside;
        }
        let x0 = min.x.max(0.0) as usize;
        let y0 = min.y.max(0.0) as usize;
        let x1 = (max.x as usize).min(w - 1);
        let y1 = (max.y as usize).min(h - 1);
        let mut level = 0;
        while level + 1 < self.levels.len()
            && ((x1 >> level) - (x0 >> level) > 1 || (y1 >> level) - (y0 >> level) > 1)
        {
            level += 1;
        }
        let (lw, _, texels) = &self.levels[level];
        let mut far = f32::MAX;
        for y in (y0 >> level)..=(y1 >> level) {
            for x in (x0 >> level)..=(x1 >> level) {
                far = far.min(texels[y * lw + x]);
            }
        }
        if nearest * far > 1.0 {
            Look::Behind
        } else {
            Look::Seen
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Seen,
    /// Wholly behind occluders.
    Behind,
    /// Past the edge of the picture.
    Outside,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(thresholds: &[f32]) -> Vec<LodLevel> {
        thresholds
            .iter()
            .map(|&min_screen| LodLevel {
                min_screen,
                mesh: None,
            })
            .collect()
    }

    #[test]
    fn casters_stay_whenever_their_shadow_lands_in_view() {
        // A 90 degree view down -Z, between 10 and 50 metres out.
        let planes = [
            Vec4::new(0.0, 0.0, -1.0, -10.0),
            Vec4::new(0.0, 0.0, 1.0, 50.0),
            Vec4::new(1.0, 0.0, -1.0, 0.0) * 0.5f32.sqrt(),
            Vec4::new(-1.0, 0.0, -1.0, 0.0) * 0.5f32.sqrt(),
            Vec4::new(0.0, 1.0, -1.0, 0.0) * 0.5f32.sqrt(),
            Vec4::new(0.0, -1.0, -1.0, 0.0) * 0.5f32.sqrt(),
        ];
        let aabb = Aabb::from_min_max(Vec3::splat(-4.0), Vec3::splat(4.0));
        let mut culled = 0;
        for light in [
            Vec3::new(0.3, -1.0, 0.2),
            Vec3::new(0.9, -0.3, -0.4),
            Vec3::NEG_Y,
        ] {
            let light = light.normalize();
            for x in -8..=8 {
                for y in -2..=8 {
                    for z in -8..=8 {
                        let at = Affine3A::from_scale_rotation_translation(
                            Vec3::new(1.0, 2.0, 1.0),
                            Quat::from_rotation_y(x as f32),
                            Vec3::new(x as f32, y as f32, z as f32) * 9.0,
                        );
                        let lands = (0..8).any(|corner| {
                            let corner = Vec3::from_array(std::array::from_fn(|a| {
                                if corner >> a & 1 == 0 { -4.0 } else { 4.0 }
                            }));
                            let from = at.transform_point3(corner);
                            (0..400).any(|step| {
                                let p = (from + light * step as f32 * 0.5).extend(1.0);
                                planes.iter().all(|plane| plane.dot(p) >= 0.0)
                            })
                        });
                        let kept = shadow_reaches(&planes, &aabb, &at, light, 0.0);
                        assert!(kept || !lands, "{light} {x} {y} {z}");
                        culled += usize::from(!kept);
                    }
                }
            }
        }
        assert!(culled > 3000, "only {culled} culled");
    }

    #[test]
    fn gpu_occlusion_waits_for_a_big_scene_and_holds_near_the_line() {
        let policy = OcclusionPolicy::default();
        let line = policy.gpu_occlusion_meshes;
        assert!(!gpu_occlusion_wanted(&policy, 40, false));
        assert!(gpu_occlusion_wanted(&policy, line, false));
        assert!(gpu_occlusion_wanted(&policy, line / 2 + 1, true));
        assert!(!gpu_occlusion_wanted(&policy, line / 2 - 1, true));
        let off = OcclusionPolicy {
            gpu_occlusion: false,
            ..policy
        };
        assert!(!gpu_occlusion_wanted(&off, line * 4, false));
    }

    #[test]
    fn doorway_lod_only_promotes_objects_inside_the_exit_frustum() {
        use bevy::camera::CameraProjection;
        let mut app = App::new();
        app.init_resource::<LodPolicy>()
            .init_resource::<Culling>()
            .add_systems(Update, select_lod);
        let lens = PerspectiveProjection {
            fov: std::f32::consts::FRAC_PI_2,
            ..default()
        };
        app.world_mut().spawn((
            WorldCamera,
            Camera::default(),
            GlobalTransform::default(),
            Projection::Perspective(lens.clone()),
        ));
        let group = LodGroup::new(1.).level(0.1, None);
        let inside = app
            .world_mut()
            .spawn((GlobalTransform::from_xyz(500., 0., -4.), group.clone()))
            .id();
        let behind = app
            .world_mut()
            .spawn((GlobalTransform::from_xyz(500., 0., 4.), group))
            .id();
        let level = |app: &App, entity| app.world().get::<LodGroup>(entity).unwrap().current();
        app.update();
        assert_eq!(level(&app, inside), None);
        let eye = GlobalTransform::from_xyz(500., 0., 0.);
        let camera = app
            .world_mut()
            .spawn((
                crate::doorways3::camera::DoorCamera,
                eye,
                lens.compute_frustum(&eye),
            ))
            .id();
        app.update();
        assert_eq!(level(&app, inside), Some(0));
        assert_eq!(level(&app, behind), None);
        app.world_mut().despawn(camera);
        app.update();
        assert_eq!(level(&app, inside), None);
    }

    #[test]
    fn vegetation_throttle_changes_its_lod_without_changing_props() {
        let mut app = App::new();
        app.init_resource::<LodPolicy>()
            .init_resource::<Culling>()
            .init_resource::<crate::quality::Scaling>()
            .add_systems(Update, select_lod);
        app.world_mut()
            .resource_mut::<crate::quality::Scaling>()
            .geometry
            .factors[1] = 0.5;
        app.world_mut().spawn((
            WorldCamera,
            Camera::default(),
            GlobalTransform::default(),
            Projection::Perspective(PerspectiveProjection {
                fov: std::f32::consts::FRAC_PI_2,
                ..default()
            }),
        ));
        let group = LodGroup::new(1.0).level(0.15, None).level(0.05, None);
        let pose = GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -5.0));
        let tree = app
            .world_mut()
            .spawn((
                pose,
                group.clone(),
                crate::terrain::vegetation::ScatterInstance {
                    levels: Vec::new(),
                    parts: Vec::new(),
                },
            ))
            .id();
        let prop = app.world_mut().spawn((pose, group)).id();
        app.update();
        assert_eq!(
            app.world().get::<LodGroup>(tree).unwrap().current(),
            Some(1)
        );
        assert_eq!(
            app.world().get::<LodGroup>(prop).unwrap().current(),
            Some(0)
        );
    }

    #[test]
    fn props_throttle_swaps_meshes_and_leaves_terrain_and_trees_alone() {
        let mut app = App::new();
        app.init_resource::<LodPolicy>()
            .init_resource::<Culling>()
            .init_resource::<crate::quality::Scaling>()
            .init_resource::<Assets<Mesh>>()
            .add_systems(Update, select_lod);
        app.world_mut()
            .resource_mut::<crate::quality::Scaling>()
            .geometry
            .factors[2] = 0.5;
        app.world_mut().spawn((
            WorldCamera,
            Camera::default(),
            GlobalTransform::default(),
            Projection::Perspective(PerspectiveProjection {
                fov: std::f32::consts::FRAC_PI_2,
                ..default()
            }),
        ));
        let high = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Sphere::new(1.0).mesh().uv(24, 16));
        let low = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Sphere::new(1.0).mesh().uv(12, 8));
        let group = LodGroup::new(1.0)
            .level(0.15, Some(high.clone()))
            .level(0.0, Some(low.clone()));
        let pose = GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -5.0));
        let prop = app
            .world_mut()
            .spawn((pose, group.clone(), Mesh3d(high.clone())))
            .id();
        let terrain = app
            .world_mut()
            .spawn((pose, group.clone(), crate::terrain::TerrainChunk))
            .id();
        let tree = app
            .world_mut()
            .spawn((
                pose,
                group,
                crate::terrain::vegetation::ScatterInstance {
                    levels: Vec::new(),
                    parts: Vec::new(),
                },
            ))
            .id();
        app.update();
        assert_eq!(
            app.world().get::<LodGroup>(prop).unwrap().current(),
            Some(1)
        );
        assert_eq!(app.world().get::<Mesh3d>(prop).unwrap().0, low);
        for entity in [terrain, tree] {
            assert_eq!(
                app.world().get::<LodGroup>(entity).unwrap().current(),
                Some(0)
            );
        }

        // Moving close still restores detail under a sustained throttle.
        *app.world_mut().get_mut::<GlobalTransform>(prop).unwrap() =
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -2.0));
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(prop).unwrap().0, high);
    }

    #[test]
    fn cull_only_boxes_leave_the_view_far_out_and_earlier_under_throttle() {
        let mut app = App::new();
        app.init_resource::<LodPolicy>()
            .init_resource::<Culling>()
            .init_resource::<crate::quality::Scaling>()
            .add_systems(Update, select_lod);
        app.world_mut().spawn((
            WorldCamera,
            Camera::default(),
            GlobalTransform::default(),
            Projection::Perspective(PerspectiveProjection {
                fov: std::f32::consts::FRAC_PI_2,
                ..default()
            }),
        ));
        // A 2 m box bounds a 1.73 m sphere: visible at 5 m, gone past ~173 m.
        let group = LodGroup::new(1.732).level(0.01, None);
        assert!(!group.swaps_meshes());
        let near = app
            .world_mut()
            .spawn((
                GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -5.0)),
                group.clone(),
            ))
            .id();
        let far = app
            .world_mut()
            .spawn((
                GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -200.0)),
                group.clone(),
            ))
            .id();
        let mid = app
            .world_mut()
            .spawn((
                GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -100.0)),
                group,
            ))
            .id();
        app.update();
        assert_eq!(
            app.world().get::<LodGroup>(near).unwrap().current(),
            Some(0)
        );
        assert_eq!(app.world().get::<LodGroup>(far).unwrap().current(), None);
        assert_eq!(app.world().get::<LodGroup>(mid).unwrap().current(), Some(0));
        app.world_mut()
            .resource_mut::<crate::quality::Scaling>()
            .geometry
            .factors[2] = 0.5;
        app.update();
        assert_eq!(
            app.world().get::<LodGroup>(near).unwrap().current(),
            Some(0)
        );
        assert_eq!(app.world().get::<LodGroup>(mid).unwrap().current(), None);
    }

    #[test]
    fn levels_hold_inside_the_hysteresis_band() {
        let levels = levels(&[0.3, 0.1, 0.02]);
        assert_eq!(next_level(&levels, Some(0), 0.29, 0.1), Some(0));
        assert_eq!(next_level(&levels, Some(0), 0.25, 0.1), Some(1));
        assert_eq!(next_level(&levels, Some(1), 0.31, 0.1), Some(1));
        assert_eq!(next_level(&levels, Some(1), 0.34, 0.1), Some(0));
        assert_eq!(next_level(&levels, Some(2), 0.001, 0.1), None);
        assert_eq!(next_level(&levels, None, 0.021, 0.1), None);
        assert_eq!(next_level(&levels, None, 0.05, 0.1), Some(2));
    }

    #[test]
    fn group_levels_sort_finest_first() {
        let group = LodGroup::new(1.0)
            .level(0.0, None)
            .level(0.5, None)
            .level(0.1, None);
        let order: Vec<f32> = group.levels().iter().map(|l| l.min_screen).collect();
        assert_eq!(order, [0.5, 0.1, 0.0]);
        assert!(!group.swaps_meshes());
    }

    /// Camera at the origin looking down -Z, a wall 10 units out.
    fn scene() -> HiZ {
        let mut hiz = HiZ::default();
        let lens = Lens {
            view: Affine3A::IDENTITY,
            tan_x: 1.0,
            tan_y: 1.0,
            near: 0.1,
        };
        hiz.begin(128, 128, lens);
        let wall = Aabb::from_min_max(Vec3::new(-4.0, -4.0, -0.5), Vec3::new(4.0, 4.0, 0.5));
        hiz.draw_box(
            &wall,
            &Affine3A::from_translation(Vec3::new(0.0, 0.0, -10.0)),
        );
        hiz.finish();
        hiz
    }

    fn cube_at(position: Vec3) -> (Aabb, Affine3A) {
        (
            Aabb::from_min_max(Vec3::splat(-0.5), Vec3::splat(0.5)),
            Affine3A::from_translation(position),
        )
    }

    #[test]
    fn a_wall_hides_what_is_behind_it_only() {
        let hiz = scene();
        let (aabb, behind) = cube_at(Vec3::new(0.0, 0.0, -20.0));
        assert!(hiz.look(&aabb, &behind) == Look::Behind);
        let (aabb, front) = cube_at(Vec3::new(0.0, 0.0, -5.0));
        assert!(hiz.look(&aabb, &front) != Look::Behind);
        let (aabb, beside) = cube_at(Vec3::new(12.0, 0.0, -20.0));
        assert!(hiz.look(&aabb, &beside) != Look::Behind);
        // Peeking past the edge by a little still shows.
        let (aabb, edge) = cube_at(Vec3::new(8.2, 0.0, -20.0));
        assert!(hiz.look(&aabb, &edge) != Look::Behind);
    }

    /// Every texel against the ray through it, traced into the same boxes.
    #[test]
    fn the_depth_buffer_matches_traced_rays() {
        let mut seed = 7u32;
        let mut random = |from: f32, to: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            from + (to - from) * (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let (w, h) = (96usize, 54usize);
        for _ in 0..40 {
            let lens = Lens {
                view: Affine3A::from_rotation_y(random(-3.0, 3.0)),
                tan_x: 1.0,
                tan_y: h as f32 / w as f32,
                near: 0.1,
            };
            let mut hiz = HiZ::default();
            hiz.begin(w, h, lens);
            let mut boxes = Vec::new();
            for _ in 0..6 {
                let half = Vec3::new(random(0.2, 9.0), random(0.2, 3.0), random(0.2, 9.0));
                let at = Vec3::new(random(-14., 14.), random(-6., 6.), random(-14., 14.));
                let world =
                    Affine3A::from_rotation_translation(Quat::from_rotation_y(random(0., 3.)), at);
                let aabb = Aabb::from_min_max(-half, half);
                hiz.draw_box(&aabb, &world);
                boxes.push((half, (lens.view * world).inverse()));
            }
            let trace = |x: usize, y: usize| {
                let ray = Vec3::new(
                    ((x as f32 + 0.5) / w as f32 * 2.0 - 1.0) * lens.tan_x,
                    (1.0 - (y as f32 + 0.5) / h as f32 * 2.0) * lens.tan_y,
                    -1.0,
                );
                boxes
                    .iter()
                    .filter_map(|(half, inverse)| {
                        let from = inverse.transform_point3(Vec3::ZERO);
                        let along = inverse.transform_vector3(ray);
                        let (a, b) = ((-*half - from) / along, (*half - from) / along);
                        let (enter, leave) = (a.min(b).max_element(), a.max(b).min_element());
                        (enter <= leave && enter >= lens.near).then_some(1.0 / enter)
                    })
                    .fold(0.0, f32::max)
            };
            let wrong = (0..w * h)
                .filter(|i| {
                    let (want, got) = (trace(i % w, i / w), hiz.raw[*i]);
                    (want - got).abs() > want.max(got) * 0.01
                })
                .count();
            // Only a centre right on an edge may fall either way.
            assert!(wrong <= w * h / 500, "{wrong} texels are off");
            hiz.finish();
            for y in 0..h {
                for x in 0..w {
                    let mut far = f32::MAX;
                    for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                        for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                            far = far.min(hiz.raw[ny * w + nx]);
                        }
                    }
                    assert_eq!(hiz.levels[0].2[y * w + x], far);
                }
            }
            for level in 1..hiz.levels.len() {
                let (bw, _, below) = &hiz.levels[level - 1];
                let (lw, _, above) = &hiz.levels[level];
                for (i, texel) in below.iter().enumerate() {
                    assert!(above[i / bw / 2 * lw + i % bw / 2] <= *texel);
                }
            }
        }
    }

    #[test]
    fn a_box_around_the_camera_hides_nothing() {
        let mut hiz = HiZ::default();
        hiz.begin(64, 64, Lens::default());
        let room = Aabb::from_min_max(Vec3::splat(-5.0), Vec3::splat(5.0));
        hiz.draw_box(&room, &Affine3A::IDENTITY);
        hiz.finish();
        let (aabb, far) = cube_at(Vec3::new(0.0, 0.0, -20.0));
        assert!(hiz.look(&aabb, &far) != Look::Behind);
    }

    #[test]
    fn a_wall_through_the_near_plane_still_occludes() {
        let mut hiz = HiZ::default();
        hiz.begin(64, 64, Lens::default());
        let floor = Aabb::from_min_max(Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 0.0, 50.0));
        hiz.draw_box(
            &floor,
            &Affine3A::from_translation(Vec3::new(0.0, -1.0, 0.0)),
        );
        hiz.finish();
        let (aabb, under) = cube_at(Vec3::new(0.0, -6.0, -12.0));
        assert!(hiz.look(&aabb, &under) == Look::Behind);
        let (aabb, above) = cube_at(Vec3::new(0.0, 1.0, -8.0));
        assert!(hiz.look(&aabb, &above) != Look::Behind);
    }

    /// Two eyes 64 mm apart behind a post: each sees past one side of it.
    #[test]
    fn an_eye_drawing_for_both_keeps_what_either_sees() {
        use crate::xr::EyeCamera;
        use bevy::render::view::Eye;

        let mut app = App::new();
        app.init_resource::<OcclusionPolicy>()
            .init_resource::<Culling>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<InstancedMaterial>>()
            .init_resource::<Assets<BoxMaterial>>()
            .add_systems(Update, cull_views);
        let paint = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let thing = |app: &mut App, at: Vec3, half: Vec3| {
            app.world_mut()
                .spawn((
                    Aabb::from_min_max(-half, half),
                    GlobalTransform::from_translation(at),
                    InheritedVisibility::VISIBLE,
                ))
                .id()
        };
        // Half a metre off and 10 cm wide, so each eye sees a little past it.
        let post = thing(
            &mut app,
            Vec3::new(0.0, 0.0, -0.5),
            Vec3::new(0.05, 1.0, 0.01),
        );
        app.world_mut().entity_mut(post).insert((
            Occluder(Aabb::from_min_max(
                Vec3::new(-0.05, -1.0, -0.01),
                Vec3::new(0.05, 1.0, 0.01),
            )),
            MeshMaterial3d(paint),
        ));
        let small = Vec3::splat(0.02);
        let hidden = thing(&mut app, Vec3::new(0.0, 0.0, -1.5), small);
        let left_only = thing(&mut app, Vec3::new(-0.15, 0.0, -1.5), small);
        let right_only = thing(&mut app, Vec3::new(0.15, 0.0, -1.5), small);

        // Each sees further out than in, as a headset's do.
        let eye = |x: f32, slant: f32| {
            let mut visible = VisibleEntities::default();
            visible
                .get_mut(TypeId::of::<Mesh3d>())
                .extend([hidden, left_only, right_only]);
            (
                EyeCamera,
                Camera::default(),
                GlobalTransform::from_xyz(x, 0.0, 0.0),
                Projection::custom(Slanted(slant)),
                visible,
            )
        };
        let left = app.world_mut().spawn(eye(-0.032, -0.2)).id();
        let right = app.world_mut().spawn(eye(0.032, 0.2)).id();
        let kept = |app: &App, eye: Entity| {
            app.world()
                .get::<VisibleEntities>(eye)
                .unwrap()
                .get(TypeId::of::<Mesh3d>())
                .to_vec()
        };
        app.world_mut().entity_mut(left).insert(StereoEye {
            eye: Eye::Left,
            other: right,
        });
        app.world_mut().entity_mut(right).insert(StereoEye {
            eye: Eye::Right,
            other: left,
        });
        app.update();
        assert_eq!(kept(&app, left), [left_only, right_only]);
        assert_eq!(kept(&app, right), [right_only]);

        // Drawing on its own, the left eye drops what only the right one sees.
        app.world_mut().entity_mut(left).remove::<StereoEye>();
        app.update();
        assert_eq!(kept(&app, left), [left_only]);
    }

    /// A 90 degree lens whose picture leans this far to the side.
    #[derive(Clone, Debug)]
    struct Slanted(f32);

    impl bevy::camera::CameraProjection for Slanted {
        fn get_clip_from_view(&self) -> Mat4 {
            Mat4::from_cols(
                Vec4::X,
                Vec4::Y,
                Vec4::new(self.0, 0.0, 0.0, -1.0),
                Vec4::new(0.0, 0.0, 0.05, 0.0),
            )
        }

        fn get_clip_from_view_for_sub(&self, _: &bevy::camera::SubCameraView) -> Mat4 {
            self.get_clip_from_view()
        }

        fn update(&mut self, _: f32, _: f32) {}

        fn far(&self) -> f32 {
            1000.0
        }

        fn get_frustum_corners(&self, near: f32, far: f32) -> [Vec3A; 8] {
            let at = |z: f32| {
                [(1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0)]
                    .map(|(x, y): (f32, f32)| Vec3A::new((x + self.0) * -z, y * -z, z))
            };
            let ([a, b, c, d], [e, f, g, h]) = (at(near), at(far));
            [a, b, c, d, e, f, g, h]
        }
    }

    #[test]
    fn cave_culling_hides_tiles_behind_sealed_rock() {
        use blockloom_plugin_api::cull::{CullCells, OPEN};
        let mut app = App::new();
        app.insert_resource(OcclusionPolicy {
            software: false,
            caves: true,
            ..default()
        })
        .init_resource::<Culling>()
        .init_resource::<CaveCulling>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<InstancedMaterial>>()
        .init_resource::<Assets<BoxMaterial>>()
        .add_systems(Update, cull_views);
        {
            let mut caves = app.world_mut().resource_mut::<CaveCulling>();
            let map = caves.index("voxel");
            // Open air, sealed rock, then open air behind it along +x.
            caves.maps[map].1.apply(&CullCells {
                origin: [0.0; 3],
                tile: 16.0,
                reset: true,
                cells: vec![
                    [0, 0, 0, i32::from(OPEN)],
                    [1, 0, 0, 0],
                    [2, 0, 0, i32::from(OPEN)],
                ],
                forget: Vec::new(),
            });
        }
        let rock = app
            .world_mut()
            .spawn(CullTile {
                map: 0,
                tile: [1, 0, 0],
            })
            .id();
        let behind = app
            .world_mut()
            .spawn(CullTile {
                map: 0,
                tile: [2, 0, 0],
            })
            .id();
        let other = app.world_mut().spawn_empty().id();
        let mut visible = VisibleEntities::default();
        visible
            .get_mut(TypeId::of::<Mesh3d>())
            .extend([rock, behind, other]);
        let camera = app
            .world_mut()
            .spawn((
                WorldCamera,
                Camera::default(),
                GlobalTransform::from_translation(Vec3::new(8.0, 8.0, 8.0)),
                Projection::Perspective(PerspectiveProjection::default()),
                visible,
            ))
            .id();
        app.update();
        let left = app.world().get::<VisibleEntities>(camera).unwrap();
        let left = left.get(TypeId::of::<Mesh3d>());
        assert!(left.contains(&rock) && left.contains(&other));
        assert!(!left.contains(&behind));
        assert_eq!(app.world().resource::<Culling>().stats.caves_hidden, 1);
    }

    /// Skipping groups the eye hasn't come far enough for must give the levels
    /// that looking at every one would.
    #[test]
    fn a_headset_shows_less_detail_at_the_edges_of_the_view() {
        let mut app = App::new();
        app.init_resource::<LodPolicy>()
            .init_resource::<Culling>()
            .init_resource::<crate::xr::Headset>()
            .add_systems(Update, select_lod);
        // Off, as it is while the eyes draw.
        let camera = Camera {
            is_active: false,
            ..default()
        };
        let eye = app.world_mut().spawn((
            WorldCamera,
            camera,
            Projection::Perspective(PerspectiveProjection::default()),
            GlobalTransform::default(),
        ));
        let eye = eye.id();
        let mut group = |at: Vec3| {
            let levels = LodGroup::new(1.0).level(0.2, None).level(0.18, None);
            app.world_mut()
                .spawn((GlobalTransform::from_translation(at), levels))
                .id()
        };
        // The same size, ahead and to the side.
        let ahead = group(Vec3::NEG_Z * 9.0);
        let side = group(Vec3::X * 9.0);
        let mut levels = |looks: Quat| {
            *app.world_mut().get_mut::<GlobalTransform>(eye).unwrap() =
                GlobalTransform::from_rotation(looks);
            app.update();
            [ahead, side].map(|e| app.world().get::<LodGroup>(e).unwrap().current)
        };
        assert_eq!(levels(Quat::IDENTITY), [Some(0), Some(1)]);
        let right = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2);
        assert_eq!(levels(right), [Some(1), Some(0)]);
    }

    #[test]
    fn a_skipped_group_has_the_level_a_look_would_give() {
        let mut seed = 11u32;
        let mut random = move |from: f32, to: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            from + (seed >> 8) as f32 / (1 << 24) as f32 * (to - from)
        };
        let mut app = App::new();
        app.init_resource::<LodPolicy>()
            .init_resource::<Culling>()
            .add_systems(Update, select_lod);
        let eye = app
            .world_mut()
            .spawn((
                WorldCamera,
                Camera::default(),
                Projection::Perspective(PerspectiveProjection::default()),
                GlobalTransform::default(),
            ))
            .id();
        let groups: Vec<Entity> = (0..300)
            .map(|i| {
                let at = Vec3::new(random(-90.0, 90.0), 0.0, random(-90.0, 90.0));
                let group = LodGroup::new(random(0.1, 3.0))
                    .level(0.2, None)
                    .level(0.05, None)
                    .level(if i % 2 == 0 { 0.02 } else { 0.0 }, None);
                app.world_mut()
                    .spawn((GlobalTransform::from_translation(at), group))
                    .id()
            })
            .collect();
        let mut expected: Vec<Option<usize>> = vec![Some(0); groups.len()];
        let mut skipped = 0;
        for frame in 0..200 {
            // Mostly a walk, with a jump, a zoom and a moved prop now and then.
            let step = if frame % 50 == 49 { 40.0 } else { 0.4 };
            let by = Vec3::new(random(-step, step), 0.0, random(-step, step));
            let from = app
                .world()
                .get::<GlobalTransform>(eye)
                .unwrap()
                .translation();
            *app.world_mut().get_mut::<GlobalTransform>(eye).unwrap() =
                GlobalTransform::from_translation(from + by);
            if frame % 70 == 69
                && let Projection::Perspective(p) =
                    &mut *app.world_mut().get_mut::<Projection>(eye).unwrap()
            {
                p.fov = random(0.4, 1.4);
            }
            if frame % 7 == 0 {
                *app.world_mut()
                    .get_mut::<GlobalTransform>(groups[frame])
                    .unwrap() = GlobalTransform::from_translation(from);
            }
            app.update();
            let world = app.world();
            let projection = world.get::<Projection>(eye).unwrap();
            for (level, entity) in expected.iter_mut().zip(&groups) {
                let group = world.get::<LodGroup>(*entity).unwrap();
                let at = world.get::<GlobalTransform>(*entity).unwrap();
                let distance = (from + by).distance(at.translation());
                let screen = screen_size(projection, distance, group.radius);
                *level = next_level(&group.levels, *level, screen, 0.1);
                assert_eq!(group.current, *level, "frame {frame}");
                skipped += usize::from(group.settled.1 > 1.0);
            }
            let hidden = expected.iter().filter(|level| level.is_none()).count();
            assert_eq!(world.resource::<Culling>().lod_hidden.len(), hidden);
        }
        assert!(skipped > 0);
    }
}
