//! The picture of a planet: its tiles as meshes, as fine as the cameras
//! need, and never with a hole in them however late something comes.
//!
//! All cameras see one cut of the ball. What changes on the ground is made
//! whole first and then swapped in at once, so new ground never stands next
//! to old. Nothing in here is read by physics or blocks.

use super::{Live, Planets, Stands, solid};
use crate::world::WorldCamera;
use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::light::NotShadowCaster;
use bevy::math::{DQuat, DVec3};
use bevy::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::ShaderRef;
use bevy::tasks::{AsyncComputeTaskPool, Task, futures_lite::future};
use blockloom_core::planet::kernel::Ground;
use blockloom_core::planet::kernel::cut::{self, Cut, Known, Look, TileMap, Tiles};
use blockloom_core::planet::kernel::mesh::{Opening, Patch};
use blockloom_core::planet::kernel::sphere::Tile;
use blockloom_core::planet::kernel::volume::Volume;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Most pixels the ground may be off where it stands, by quality.
const ALLOW: [f64; 4] = [3.2, 2.2, 1.5, 1.0];
/// Most tiles shown of one planet, by quality.
const MOST: [usize; 4] = [500, 900, 1500, 2400];
/// Tiles kept that nobody asks for now.
const SPARE: usize = 320;

pub type GroundMaterial = ExtendedMaterial<StandardMaterial, GroundLook>;
pub type SeaMaterial = ExtendedMaterial<StandardMaterial, SeaLook>;

/// What the ground's shader reads besides its corners.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct GroundLook {
    /// Which body, 1 to show levels, the level.
    #[uniform(100)]
    pub which: Vec4,
    #[storage(101, read_only)]
    pub bodies: Handle<ShaderBuffer>,
    #[texture(102, dimension = "2d_array")]
    #[sampler(103)]
    pub tables: Handle<Image>,
    #[texture(104, dimension = "3d")]
    #[sampler(105)]
    pub noise: Handle<Image>,
}

impl MaterialExtension for GroundLook {
    fn fragment_shader() -> ShaderRef {
        crate::materials::planet_shader("planet_ground.wesl")
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct SeaLook {
    #[uniform(100)]
    pub which: Vec4,
    #[storage(101, read_only)]
    pub bodies: Handle<ShaderBuffer>,
    #[texture(102, dimension = "2d_array")]
    #[sampler(103)]
    pub tables: Handle<Image>,
    #[texture(104, dimension = "3d")]
    #[sampler(105)]
    pub noise: Handle<Image>,
}

impl MaterialExtension for SeaLook {
    fn fragment_shader() -> ShaderRef {
        crate::materials::planet_shader("planet_sea.wesl")
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // The air over it has to know where it is.
        if let Some(depth) = &mut descriptor.depth_stencil {
            depth.depth_write_enabled = Some(true);
        }
        Ok(())
    }
}

/// What a tool wants to see of a planet besides its picture.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Overlay {
    pub levels: bool,
    pub seams: bool,
    pub support: bool,
    pub gravity: bool,
}

/// Everything drawn of the scene's planets.
#[derive(Resource, Default)]
pub struct Drawn {
    pub sheets: HashMap<String, Sheet>,
}

/// One planet's tiles.
pub struct Sheet {
    root: Entity,
    stands: Stands,
    /// What the corners were turned by when they were made.
    turn: DQuat,
    /// The ground that is shown now.
    ground: Arc<Ground>,
    have: TileMap<Kept>,
    openings: HashMap<String, (u64, Arc<Opening>)>,
    pub cut: Cut,
    shown: HashMap<Tile, Shown>,
    sites: HashMap<String, (u64, Entity)>,
    /// What comes on screen next, all of it at once.
    batch: Option<Batch>,
    /// Changed ground, until all of it that shows is ready.
    next: Option<Next>,
    coming: HashMap<(Tile, u64), Task<Arc<Patch>>>,
    digging: HashMap<(String, u64), Task<Arc<Opening>>>,
    frame: u64,
    levels: bool,
    pub stats: Stats,
}

struct Kept {
    patch: Arc<Patch>,
    digest: u64,
    used: u64,
}

struct Shown {
    ground: Entity,
    sea: Option<Entity>,
    digest: u64,
    coarser: u8,
    known: Known,
}

/// New pieces go to the graphics card unseen and take the place of the old
/// ones together. A piece shown in the frame it is made in is a hole for that
/// frame.
struct Batch {
    due: u64,
    tiles: HashMap<Tile, Shown>,
    sites: HashMap<String, (u64, Entity)>,
    gone: Vec<Tile>,
    closed: Vec<String>,
}

/// Frames a batch waits.
const WAIT: u64 = 2;

struct Next {
    ground: Arc<Ground>,
    have: HashMap<Tile, (u64, Arc<Patch>)>,
    openings: HashMap<String, (u64, Arc<Opening>)>,
    waits: Vec<(Tile, u64)>,
    digs: Vec<(String, u64)>,
}

/// What a frame's picture took, for the tools and for measuring.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Stats {
    pub tiles: usize,
    pub hidden: usize,
    pub triangles: usize,
    pub missing: usize,
    pub coming: usize,
    pub kept: usize,
    /// Megabytes of corners kept to draw from.
    pub megabytes: f32,
    /// How many times more than asked the ground may be off right now.
    pub allowed: f32,
    /// Microseconds the choice of tiles took.
    pub choose: f32,
    pub finest: u8,
}

pub(super) fn register(app: &mut App) {
    app.add_plugins((
        MaterialPlugin::<GroundMaterial>::default(),
        MaterialPlugin::<SeaMaterial>::default(),
    ))
    .init_resource::<Drawn>()
    .init_resource::<Overlay>()
    .add_systems(
        Update,
        draw.after(super::stand)
            .after(crate::world::drive_camera)
            .after(crate::edit::apply_view)
            .after(super::air::light_up),
    );
}

fn known(kept: &Kept) -> Known {
    kept.patch.known
}

/// The looks of all cameras that draw the scene, from a body's middle.
pub fn looks(
    cameras: &Query<
        (
            &Camera,
            &Transform,
            &GlobalTransform,
            &Projection,
            Has<WorldCamera>,
        ),
        With<Camera3d>,
    >,
    frame: &blockloom_core::planet::kernel::place::Frame,
    allow: f64,
) -> Vec<Look> {
    (cameras.iter())
        .filter(|(camera, ..)| camera.is_active)
        .filter_map(|(camera, own, global, projection, main)| {
            // The world's camera was moved this very frame.
            let at = if main {
                own.translation
            } else {
                global.translation()
            };
            let size = camera.physical_viewport_size()?.as_dvec2();
            let pixels = match projection {
                Projection::Perspective(p) => size.y / (2.0 * (f64::from(p.fov) * 0.5).tan()),
                _ => size.y,
            };
            Some(Look {
                eye: frame.local(at.as_dvec3()),
                pixels,
                allow,
            })
        })
        .collect()
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn draw(
    mut commands: Commands,
    planets: Res<Planets>,
    mut drawn: ResMut<Drawn>,
    light: Res<super::air::PlanetLight>,
    overlay: Res<Overlay>,
    scaling: Option<Res<crate::quality::Scaling>>,
    cameras: Query<
        (
            &Camera,
            &Transform,
            &GlobalTransform,
            &Projection,
            Has<WorldCamera>,
        ),
        With<Camera3d>,
    >,
    mut roots: Query<&mut Transform, (Without<Camera>, With<PlanetRoot>)>,
    mut seen: Query<&mut Visibility, With<PlanetPiece>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut grounds: ResMut<Assets<GroundMaterial>>,
    mut seas: ResMut<Assets<SeaMaterial>>,
) {
    drawn.sheets.retain(|body, sheet| {
        // One that was stood on and is in the sky of the next scene, or the
        // other way round, is drawn from the start.
        let stays = (planets.all.iter()).any(|p| p.body == *body && p.stands == sheet.stands);
        if !stays {
            commands.entity(sheet.root).despawn();
        }
        stays
    });
    let quality = scaling.map_or(2, |s| s.controller.quality as usize).min(3);
    for live in &planets.all {
        let Some(frame) = planets.seen(&live.body) else {
            continue;
        };
        let Some(slot) = light.slot(&live.body) else {
            continue;
        };
        // The ground stood on is made turned, so its corners are exact. What
        // is only looked at turns as a whole.
        let turn = match live.stands {
            Stands::Here => frame.turn,
            Stands::Sky => DQuat::IDENTITY,
        };
        let place = Transform {
            translation: frame.at.as_vec3(),
            rotation: match live.stands {
                Stands::Here => Quat::IDENTITY,
                Stands::Sky => frame.turn.as_quat(),
            },
            scale: Vec3::ONE,
        };
        let sheet = drawn.sheets.entry(live.body.clone()).or_insert_with(|| {
            let root = commands
                .spawn((
                    PlanetRoot,
                    Name::new(format!("planet {}", live.authored.name)),
                    place,
                    Visibility::default(),
                ))
                .id();
            Sheet::new(root, live, turn)
        });
        if sheet.turn != turn {
            sheet.start_over(&mut commands, live, turn);
        }
        if let Ok(mut at) = roots.get_mut(sheet.root) {
            at.set_if_neq(place);
        }
        sheet.frame += 1;
        sheet.follow(live);
        sheet.collect();
        let looks = looks(&cameras, &frame, ALLOW[quality]);
        if looks.is_empty() {
            continue;
        }
        let wanted = sheet.choose(&looks, MOST[quality]);
        sheet.ask(wanted);
        if sheet.levels != overlay.levels {
            sheet.levels = overlay.levels;
            sheet.clear(&mut commands);
        }
        let mut made = Maker {
            commands: &mut commands,
            meshes: &mut meshes,
            grounds: &mut grounds,
            seas: &mut seas,
            light: &light,
            slot,
        };
        sheet.show(&mut made, &looks, &mut seen);
    }
}

/// On the entity all of a planet's tiles hang from.
#[derive(Component)]
pub struct PlanetRoot;

/// On each of its meshes.
#[derive(Component)]
pub struct PlanetPiece;

struct Maker<'a, 'w, 's> {
    commands: &'a mut Commands<'w, 's>,
    meshes: &'a mut Assets<Mesh>,
    grounds: &'a mut Assets<GroundMaterial>,
    seas: &'a mut Assets<SeaMaterial>,
    light: &'a super::air::PlanetLight,
    slot: usize,
}

impl Maker<'_, '_, '_> {
    fn ground(
        &mut self,
        root: Entity,
        at: DVec3,
        mesh: Mesh,
        bounds: Aabb,
        level: Option<u8>,
    ) -> Entity {
        let material = self.light.ground(self.grounds, self.slot, level);
        let mesh = self.meshes.add(mesh);
        self.commands
            .spawn((
                PlanetPiece,
                Mesh3d(mesh),
                MeshMaterial3d(material),
                Transform::from_translation(at.as_vec3()),
                bounds,
                Visibility::Hidden,
                ChildOf(root),
            ))
            .id()
    }

    fn sea(&mut self, root: Entity, at: DVec3, mesh: Mesh, bounds: Aabb) -> Entity {
        let material = self.light.sea(self.seas, self.slot);
        let mesh = self.meshes.add(mesh);
        self.commands
            .spawn((
                PlanetPiece,
                NotShadowCaster,
                Mesh3d(mesh),
                MeshMaterial3d(material),
                Transform::from_translation(at.as_vec3()),
                bounds,
                Visibility::Hidden,
                ChildOf(root),
            ))
            .id()
    }
}

fn bounds(points: &[Vec3]) -> Aabb {
    let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
    for p in points {
        (low, high) = (low.min(*p), high.max(*p));
    }
    Aabb::from_min_max(low, high)
}

fn arrays(v: &[Vec3]) -> Vec<[f32; 3]> {
    v.iter().map(Vec3::to_array).collect()
}

/// A tile's ground as a mesh, for the sides in `coarser`.
pub fn ground_mesh(patch: &Patch, coarser: u8) -> Mesh {
    let indices: Vec<u16> = (patch.triangles(coarser).into_iter().flatten())
        .map(|k| k as u16)
        .collect();
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, arrays(&patch.points))
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, arrays(&patch.normals))
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, patch.colors.clone())
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, patch.more.clone())
    .with_inserted_indices(Indices::U16(indices))
}

fn sea_mesh(patch: &Patch, coarser: u8) -> Option<Mesh> {
    let triangles = patch.sea_triangles(coarser);
    if triangles.is_empty() {
        return None;
    }
    let up = (patch.sea.iter())
        .map(|p| {
            (patch.origin + p.as_dvec3())
                .normalize()
                .as_vec3()
                .to_array()
        })
        .collect::<Vec<_>>();
    let depth: Vec<[f32; 2]> = patch.depth.iter().map(|d| [*d, 0.0]).collect();
    let indices: Vec<u16> = triangles.into_iter().flatten().map(|k| k as u16).collect();
    Some(
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, arrays(&patch.sea))
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, up)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, depth)
        .with_inserted_indices(Indices::U16(indices)),
    )
}

fn opening_mesh(open: &Opening) -> Mesh {
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, arrays(&open.points))
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, arrays(&open.normals))
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, open.colors.clone())
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, open.more.clone())
    .with_inserted_indices(Indices::U32(
        open.triangles.iter().flatten().copied().collect(),
    ))
}

impl Sheet {
    fn new(root: Entity, live: &Live, turn: DQuat) -> Self {
        let mut sheet = Self {
            root,
            stands: live.stands,
            turn,
            ground: live.ground.clone(),
            have: TileMap::default(),
            openings: HashMap::new(),
            cut: Cut::default(),
            shown: HashMap::new(),
            sites: HashMap::new(),
            batch: None,
            next: None,
            coming: HashMap::new(),
            digging: HashMap::new(),
            frame: 0,
            levels: false,
            stats: Stats::default(),
        };
        sheet.first();
        sheet
    }

    /// The whole ball, coarsely, before anything is shown of it.
    fn first(&mut self) {
        let (ground, turn) = (&self.ground, self.turn);
        let roots = AsyncComputeTaskPool::get_or_init(Default::default).scope(|s| {
            for tile in Tile::roots() {
                s.spawn(async move { (tile, solid::patch(ground, tile, turn)) });
            }
        });
        for (tile, patch) in roots {
            self.have.insert(
                tile,
                Kept {
                    digest: self.ground.digest_of(&tile),
                    patch,
                    used: 0,
                },
            );
        }
    }

    fn clear(&mut self, commands: &mut Commands) {
        if let Some(batch) = self.batch.take() {
            for shown in batch.tiles.values() {
                shown.remove(commands);
            }
            for (_, entity) in batch.sites.values() {
                commands.entity(*entity).despawn();
            }
        }
        for (_, shown) in self.shown.drain() {
            shown.remove(commands);
        }
        for (_, (_, entity)) in self.sites.drain() {
            commands.entity(entity).despawn();
        }
    }

    fn start_over(&mut self, commands: &mut Commands, live: &Live, turn: DQuat) {
        self.clear(commands);
        *self = Self::new(self.root, live, turn);
    }

    /// Goes after changed ground, one change at a time: what is done
    /// meanwhile waits for the one under way, which soon lands.
    fn follow(&mut self, live: &Live) {
        if self.next.is_some() || Arc::ptr_eq(&self.ground, &live.ground) {
            return;
        }
        let ground = live.ground.clone();
        let waits = (self.have.iter())
            .filter(|(t, _)| t.level == 0 || self.cut.split.contains(t) || self.cut.shows(t))
            .filter_map(|(t, kept)| {
                let digest = ground.digest_of(t);
                (digest != kept.digest).then_some((*t, digest))
            })
            .collect();
        let digs = (ground.dug())
            .filter(|v| self.sites.contains_key(&v.id) || self.cut.opens(v))
            .filter(|v| (self.openings.get(&v.id)).is_none_or(|(of, _)| *of != v.digest()))
            .map(|v| (v.id.clone(), v.digest()))
            .collect();
        self.next = Some(Next {
            ground,
            have: HashMap::new(),
            openings: HashMap::new(),
            waits,
            digs,
        });
    }

    /// Takes in what was worked out since, and changes the ground over once
    /// all that shows of it is there.
    fn collect(&mut self) {
        let mut came = Vec::new();
        self.coming.retain(
            |key, task| match future::block_on(future::poll_once(task)) {
                Some(patch) => {
                    came.push((*key, patch));
                    false
                }
                None => true,
            },
        );
        for ((tile, digest), patch) in came {
            if self.ground.digest_of(&tile) == digest {
                let kept = Kept {
                    patch: patch.clone(),
                    digest,
                    used: self.frame,
                };
                self.have.insert(tile, kept);
            }
            if let Some(next) = &mut self.next
                && next.ground.digest_of(&tile) == digest
            {
                next.have.insert(tile, (digest, patch));
            }
        }
        let mut dug = Vec::new();
        self.digging.retain(
            |key, task| match future::block_on(future::poll_once(task)) {
                Some(open) => {
                    dug.push((key.clone(), open));
                    false
                }
                None => true,
            },
        );
        let of =
            |ground: &Ground, id: &str| (ground.dug().find(|v| v.id == id)).map(|v| v.digest());
        for ((id, digest), open) in dug {
            if of(&self.ground, &id) == Some(digest) {
                self.openings.insert(id.clone(), (digest, open.clone()));
            }
            if let Some(next) = &mut self.next
                && of(&next.ground, &id) == Some(digest)
            {
                next.openings.insert(id, (digest, open));
            }
        }
        let ready = self.next.as_ref().is_some_and(|next| {
            next.waits.iter().all(|(t, _)| next.have.contains_key(t))
                && next
                    .digs
                    .iter()
                    .all(|(id, _)| next.openings.contains_key(id))
        });
        if ready && let Some(next) = self.next.take() {
            self.ground = next.ground;
            let ground = &self.ground;
            self.have
                .retain(|t, kept| ground.digest_of(t) == kept.digest);
            for (tile, (digest, patch)) in next.have {
                let used = self.frame;
                self.have.insert(
                    tile,
                    Kept {
                        patch,
                        digest,
                        used,
                    },
                );
            }
            self.openings
                .retain(|id, (digest, _)| of(ground, id) == Some(*digest));
            self.openings.extend(next.openings);
        }
    }

    /// Picks the tiles to show, and answers with what is missing for it.
    fn choose(&mut self, looks: &[Look], most: usize) -> cut::Plan {
        let began = std::time::Instant::now();
        let dug: Vec<Arc<Volume>> = self.ground.dug().cloned().collect();
        // A dig site opens in one go, so its tiles wait for its walls.
        let closed: HashSet<Tile> = (dug.iter())
            .filter(|v| !self.openings.contains_key(&v.id))
            .flat_map(|v| v.parents().iter().flat_map(|p| p.children()))
            .collect();
        let have = &self.have;
        let find = |t: &Tile| {
            (!closed.contains(t))
                .then(|| have.get(t).map(known))
                .flatten()
        };
        let scene = cut::Scene {
            radius: self.ground.radius(),
            finest: self.ground.finest,
            volumes: &dug,
            known: &find,
            most,
            allowed: f64::from(self.stats.allowed),
        };
        let plan = cut::plan(looks, &scene, &self.cut);
        self.cut = plan.cut.clone();
        for (tile, kept) in &mut self.have {
            if plan.wanted.contains(tile) || self.cut.split.contains(tile) || self.cut.shows(tile) {
                kept.used = self.frame;
            }
        }
        // What nobody asked for longest goes first.
        let idle = self.have.values().filter(|k| k.used != self.frame).count();
        if idle > SPARE {
            let mut ages: Vec<u64> = (self.have.values())
                .filter(|k| k.used != self.frame)
                .map(|k| k.used)
                .collect();
            ages.sort_unstable();
            let old = ages[idle - SPARE];
            let now = self.frame;
            self.have
                .retain(|t, k| k.used == now || k.used >= old || t.level == 0);
        }
        self.stats.choose = began.elapsed().as_secs_f32() * 1e6;
        self.stats.allowed = plan.allowed as f32;
        self.stats.missing = plan.missing.len();
        plan
    }

    /// Has what is missing worked out, most needed first, and lets go of
    /// what nobody wants any more.
    fn ask(&mut self, plan: cut::Plan) {
        let pool = AsyncComputeTaskPool::get();
        // Enough for a slow frame to come back to, and few enough to change
        // course when the view does.
        let most = (pool.thread_num() * 2).max(24);
        let mut queue: Vec<(Tile, u64, Arc<Ground>)> = Vec::new();
        let mut sites: Vec<(String, u64, Arc<Ground>)> = Vec::new();
        if let Some(next) = &self.next {
            let have = |t: &Tile| next.have.contains_key(t);
            queue.extend(
                (next.waits.iter().filter(|(t, _)| !have(t)))
                    .map(|(t, d)| (*t, *d, next.ground.clone())),
            );
            sites.extend(
                (next
                    .digs
                    .iter()
                    .filter(|(id, _)| !next.openings.contains_key(id)))
                .map(|(id, d)| (id.clone(), *d, next.ground.clone())),
            );
        }
        queue.extend(
            (plan.missing.iter())
                .filter(|t| !self.have.contains_key(t))
                .map(|t| (*t, self.ground.digest_of(t), self.ground.clone())),
        );
        for volume in self.ground.dug() {
            let near = volume.parents().iter().any(|p| plan.wanted.contains(p));
            if near && !self.openings.contains_key(&volume.id) {
                sites.push((volume.id.clone(), volume.digest(), self.ground.clone()));
            }
        }
        let keys: HashSet<(Tile, u64)> = queue.iter().map(|(t, d, _)| (*t, *d)).collect();
        self.coming.retain(|key, _| keys.contains(key));
        let turn = self.turn;
        for (id, digest, ground) in sites {
            let key = (id.clone(), digest);
            self.digging.entry(key).or_insert_with(|| {
                pool.spawn(async move {
                    let volume = ground.dug().find(|v| v.id == id);
                    Arc::new(
                        volume.map_or_else(Opening::default, |v| Opening::new(&ground, v, turn)),
                    )
                })
            });
        }
        for (tile, digest, ground) in queue {
            if self.coming.len() >= most {
                break;
            }
            self.coming
                .entry((tile, digest))
                .or_insert_with(|| pool.spawn(async move { solid::patch(&ground, tile, turn) }));
        }
        self.stats.coming = self.coming.len();
    }

    /// Makes what is on screen match the cut. What is new for that changes
    /// places with what is old in one frame.
    fn show(
        &mut self,
        make: &mut Maker,
        looks: &[Look],
        seen: &mut Query<&mut Visibility, With<PlanetPiece>>,
    ) {
        if self.batch.as_ref().is_some_and(|b| b.due <= self.frame)
            && let Some(batch) = self.batch.take()
        {
            self.swap(make.commands, batch);
        }
        let mut stats = Stats {
            kept: self.have.len(),
            ..self.stats
        };
        (stats.hidden, stats.triangles, stats.finest) = (0, 0, 0);
        let mut bytes = 0;
        for kept in self.have.values() {
            bytes += kept.patch.points.len() * 52 + kept.patch.sea.len() * 16;
        }
        stats.megabytes = bytes as f32 / 1e6;
        if self.batch.is_none() {
            self.batch = self.prepare(make);
        }
        let (radius, lowest) = (self.ground.radius(), self.ground.lowest());
        stats.tiles = self.shown.len();
        for (tile, shown) in &self.shown {
            let hidden = (looks.iter()).all(|look| look.hidden(radius, lowest, &shown.known));
            stats.hidden += usize::from(hidden);
            stats.finest = stats.finest.max(tile.level);
            stats.triangles += if hidden { 0 } else { 2048 };
            let want = if hidden {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            };
            for entity in [Some(shown.ground), shown.sea].into_iter().flatten() {
                if let Ok(mut now) = seen.get_mut(entity) {
                    now.set_if_neq(want);
                }
            }
        }
        for (_, entity) in self.sites.values() {
            if let Ok(mut now) = seen.get_mut(*entity) {
                now.set_if_neq(Visibility::Inherited);
            }
        }
        self.stats = stats;
    }

    fn swap(&mut self, commands: &mut Commands, batch: Batch) {
        for tile in &batch.gone {
            if let Some(old) = self.shown.remove(tile) {
                old.remove(commands);
            }
        }
        for (tile, new) in batch.tiles {
            if let Some(old) = self.shown.insert(tile, new) {
                old.remove(commands);
            }
        }
        for id in &batch.closed {
            if let Some((_, old)) = self.sites.remove(id) {
                commands.entity(old).despawn();
            }
        }
        for (id, new) in batch.sites {
            if let Some((_, old)) = self.sites.insert(id, new) {
                commands.entity(old).despawn();
            }
        }
    }

    /// Makes what the cut shows and the screen doesn't, out of sight. None
    /// when they are the same.
    fn prepare(&self, make: &mut Maker) -> Option<Batch> {
        let leaves = self.cut.leaves();
        let wanted: Tiles = leaves.iter().copied().collect();
        let mut batch = Batch {
            // The first of all has nothing to wait behind.
            due: self.frame + if self.shown.is_empty() { 1 } else { WAIT },
            tiles: HashMap::new(),
            sites: HashMap::new(),
            gone: (self.shown.keys().copied())
                .filter(|t| !wanted.contains(t))
                .collect(),
            closed: Vec::new(),
        };
        for tile in leaves {
            let kept = self.have.get(&tile).expect("what is shown is there");
            let coarser = self.cut.coarser(&tile);
            let same = (self.shown.get(&tile))
                .is_some_and(|s| s.digest == kept.digest && s.coarser == coarser);
            if same {
                continue;
            }
            let patch = &kept.patch;
            let level = self.levels.then_some(tile.level);
            let mesh = ground_mesh(patch, coarser);
            let ground = make.ground(self.root, patch.origin, mesh, bounds(&patch.points), level);
            let sea = sea_mesh(patch, coarser)
                .map(|mesh| make.sea(self.root, patch.origin, mesh, bounds(&patch.sea)));
            batch.tiles.insert(
                tile,
                Shown {
                    ground,
                    sea,
                    digest: kept.digest,
                    coarser,
                    known: kept.patch.known,
                },
            );
        }
        let open: HashMap<&str, u64> = (self.ground.dug())
            .filter(|v| self.cut.opens(v))
            .map(|v| (v.id.as_str(), v.digest()))
            .collect();
        batch.closed = (self.sites.keys())
            .filter(|id| !open.contains_key(id.as_str()))
            .cloned()
            .collect();
        for (id, digest) in open {
            if self.sites.get(id).is_some_and(|(of, _)| *of == digest) {
                continue;
            }
            let Some((_, opening)) = self.openings.get(id) else {
                continue;
            };
            if opening.triangles.is_empty() {
                continue;
            }
            let level = self.levels.then_some(self.ground.finest + 1);
            let entity = make.ground(
                self.root,
                opening.origin,
                opening_mesh(opening),
                bounds(&opening.points),
                level,
            );
            batch.sites.insert(id.to_string(), (digest, entity));
        }
        let same = batch.tiles.is_empty()
            && batch.sites.is_empty()
            && batch.gone.is_empty()
            && batch.closed.is_empty();
        (!same).then_some(batch)
    }

    /// Whether all a look asks for is on screen.
    pub fn settled(&self) -> bool {
        self.next.is_none()
            && self.batch.is_none()
            && self.stats.missing == 0
            && self.coming.is_empty()
    }

    /// Whether a tile of the cut has its ground.
    pub fn has(&self, tile: &Tile) -> bool {
        self.have.contains_key(tile)
    }

    /// The tiles on screen, with what each was drawn from.
    pub fn patches(&self) -> impl Iterator<Item = (&Patch, u8)> {
        (self.shown.iter()).filter_map(|(t, s)| Some((&*self.have.get(t)?.patch, s.coarser)))
    }
}

impl Shown {
    fn remove(&self, commands: &mut Commands) {
        commands.entity(self.ground).despawn();
        if let Some(sea) = self.sea {
            commands.entity(sea).despawn();
        }
    }
}
