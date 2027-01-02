//! Streamed models. A model whose author turned detail streaming on draws
//! from its pack (see `blockloom_core::dense`): the coarsest level always, and
//! finer pieces where the picture would show the difference and the memory set
//! aside has room. `blockloom_geometry::budget` decides; this carries it out.
//!
//! What a game collides with, picks, saves and counts is the actor. None of
//! that looks at the pieces here.

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod compare;
mod gpu;
mod load;
mod lods;
#[cfg(all(
    feature = "meshlet-trial",
    not(any(target_arch = "wasm32", target_os = "android"))
))]
mod meshlets;
mod show;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub mod trial;

use load::Faults;

use crate::engine::Engine;
use crate::model::{ModelChild, scene_transform};
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::VisibilitySystems;
use bevy::gltf::{Gltf, GltfAssetLabel, GltfMaterialName};
use bevy::prelude::*;
use bevy::world_serialization::WorldAssetRoot;
use blockloom_core::dense::{self, Kept, Look, Not, Shelf};
use blockloom_core::resources::ResourceIndex;
use blockloom_geometry::budget::{Change, Keeper, Limits, ModelKey, PackKey, PageKey, Want};
use blockloom_geometry::glam;
use blockloom_geometry::pack::Head;
use blockloom_geometry::screen::{Ball, Lens, Stand, View};
use gpu::{Said, Told};
use load::{Answer, Ask, Loader, Pack};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Detail out of the picture is only got ready once it would be this many
/// times too coarse, and after everything that is in it.
const ASIDE: f32 = 4.0;
const ASIDE_RANK: f32 = 0.05;
/// Out of the picture but with a shadow in it: coarser than what is seen, and
/// after it.
const SHADE: f32 = 2.0;
const SHADE_RANK: f32 = 0.4;

pub fn register(app: &mut App) {
    gpu::register(app);
    app.init_resource::<Detail>()
        .add_systems(
            PostUpdate,
            (stream, show::paint)
                .chain()
                .after(bevy::transform::TransformSystems::Propagate)
                .before(VisibilitySystems::VisibilityPropagate)
                .run_if(crate::is_3d),
        )
        .add_systems(Startup, name_card)
        .add_systems(
            Update,
            (watch, finish_swatches, repaint)
                .chain()
                .run_if(crate::is_3d),
        );
    show::register(app);
    if forced() == Force::Lods {
        app.init_resource::<lods::Whole>()
            .add_systems(Update, lods::build)
            .add_systems(
                PostUpdate,
                lods::choose
                    .after(bevy::transform::TransformSystems::Propagate)
                    .before(VisibilitySystems::VisibilityPropagate),
            );
    } else {
        app.init_resource::<lods::Whole>();
    }
}

fn name_card(
    mut detail: ResMut<Detail>,
    card: Option<Res<bevy::render::renderer::RenderAdapterInfo>>,
) {
    if let Some(card) = card {
        detail.adapter = format!("{} ({:?})", card.name, card.backend);
    }
}

/// How dense models are drawn. Anything but streaming is for trials.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Force {
    #[default]
    Streamed,
    /// Whole, the way Bevy loads them.
    Stock,
    /// Whole versions, one of them shown.
    Lods,
    /// The engine's experimental meshlets, where they are built in.
    Meshlets,
}

impl Force {
    pub fn name(self) -> &'static str {
        match self {
            Self::Streamed => "streamed",
            Self::Stock => "stock",
            Self::Lods => "lods",
            Self::Meshlets => "meshlets",
        }
    }
}

static FORCE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Set once, before the world is made.
pub fn force(way: Force) {
    FORCE.store(way as u8, Ordering::Relaxed);
}

fn forced() -> Force {
    match FORCE.load(Ordering::Relaxed) {
        1 => Force::Stock,
        2 => Force::Lods,
        3 => Force::Meshlets,
        _ => Force::Streamed,
    }
}

/// On the child a streamed model's pieces hang off, where an ordinary one has
/// its scene.
#[derive(Component)]
pub struct DenseModel {
    pub actor: Entity,
    pub id: String,
    pub source: String,
    dir: PathBuf,
    scale: Vec3,
    /// What is on show or on its way, and what comes after it.
    kept: Kept,
    /// Why this isn't the latest.
    pub behind: Option<Not>,
    key: Option<ModelKey>,
    drawn: Option<Drawn>,
}

impl DenseModel {
    /// Whether nothing of it shows yet.
    pub fn starting(&self) -> bool {
        self.drawn.is_none()
    }
}

/// What a model has in the world.
struct Drawn {
    pack: PackKey,
    pieces: HashMap<(u32, u16), Entity>,
    /// One for each material, with the material and no mesh. Whatever changes
    /// a model's materials changes these, and the pieces follow.
    swatches: Vec<Entity>,
    ordinary: Option<Entity>,
}

/// On a piece: where in the pack it is from.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct DensePiece {
    pub model: Entity,
    pub page: u32,
    pub piece: u16,
    pub material: u16,
    /// A cluster in it, for asking why it isn't finer.
    pub cluster: u32,
}

/// Stands for one material of a model.
#[derive(Component)]
pub struct Swatch {
    model: Entity,
    material: u16,
}

/// On an actor that would stream and draws the ordinary way.
#[derive(Component, Clone, Debug)]
pub struct NotStreamed(pub String);

struct Open {
    pack: Option<Arc<Pack>>,
    key: Option<PackKey>,
    look: Handle<Gltf>,
    materials: Vec<Handle<StandardMaterial>>,
    failed: Option<String>,
}

struct Refused {
    limits: Limits,
    written: SystemTime,
    why: String,
}

#[derive(Resource)]
pub struct Detail {
    pub keeper: Keeper,
    server: AssetServer,
    loader: Loader,
    /// Packs that are open or opening, by file.
    packs: HashMap<PathBuf, Open>,
    by_key: HashMap<PackKey, PathBuf>,
    /// Pages read and not sent yet.
    unpacked: HashMap<PageKey, Vec<Mesh>>,
    meshes: HashMap<PageKey, Vec<Handle<Mesh>>>,
    /// Which page each mesh on its way is from, and how many of a page are
    /// still to come.
    coming: HashMap<AssetId<Mesh>, PageKey>,
    left: HashMap<PageKey, usize>,
    models: HashMap<ModelKey, Entity>,
    /// Packs that were opened and can't stream, and why. Nothing is tried
    /// again until the file or the limits are others.
    refused: HashMap<PathBuf, Refused>,
    life: u64,
    /// Limits for a trial, in place of the project's.
    pub trial: Option<Limits>,
    /// What the card says it holds.
    pub held: u64,
    pub most_held: u64,
    /// The longest `stream` took, and the last.
    pub took: Duration,
    pub longest: Duration,
    /// Views the last plan was made for.
    eyes: Eyes,
    pub adapter: String,
}

impl FromWorld for Detail {
    fn from_world(world: &mut World) -> Self {
        Self {
            keeper: Keeper::new(Limits::default()),
            server: world.resource::<AssetServer>().clone(),
            loader: Loader::default(),
            packs: HashMap::new(),
            by_key: HashMap::new(),
            unpacked: HashMap::new(),
            meshes: HashMap::new(),
            coming: HashMap::new(),
            left: HashMap::new(),
            models: HashMap::new(),
            refused: HashMap::new(),
            life: 0,
            trial: None,
            held: 0,
            most_held: 0,
            took: Duration::ZERO,
            longest: Duration::ZERO,
            eyes: Eyes::default(),
            adapter: String::new(),
        }
    }
}

impl Detail {
    pub fn set_faults(&self, faults: Faults) {
        *self.loader.faults.lock().unwrap() = faults;
    }

    fn limits(&self, engine: &Engine) -> Limits {
        (self.trial).unwrap_or_else(|| engine.project.settings.detail.limits())
    }

    /// Why this pack couldn't be used a moment ago, while that still holds.
    fn refusal(&self, path: &Path, limits: &Limits) -> Option<&str> {
        let refused = self.refused.get(path)?;
        (refused.limits == *limits && refused.written == written(path))
            .then_some(refused.why.as_str())
    }

    fn refuse(&mut self, path: &Path, limits: Limits, why: String) {
        let written = written(path);
        self.refused.insert(
            path.to_path_buf(),
            Refused {
                limits,
                written,
                why,
            },
        );
    }

    /// Bytes of packs held whole where there are no files to read pieces of.
    pub fn whole(&self) -> u64 {
        let packs = self.packs.values().filter_map(|open| open.pack.as_ref());
        packs.map(|pack| pack.whole()).sum()
    }

    /// Triangles in a piece.
    pub fn triangles(&self, model: &DenseModel, piece: &DensePiece) -> Option<u64> {
        let pack = self.open(model.drawn.as_ref()?.pack)?.pack.as_ref()?;
        let pieces = pack.head.pieces(piece.page);
        let clusters = &pieces.get(piece.piece as usize)?.clusters;
        Some(pack.head.triangles(clusters.iter().copied()))
    }
}

// --- Which pack ------------------------------------------------------------------

fn written(path: &Path) -> SystemTime {
    (std::fs::metadata(path).and_then(|m| m.modified())).unwrap_or(SystemTime::UNIX_EPOCH)
}

fn pack_of(dir: &Path, kept: &Kept) -> PathBuf {
    dir.join(dense::DIR).join(&kept.pack)
}

type Shelved = (SystemTime, SystemTime, Arc<(Shelf, Option<ResourceIndex>)>);

/// The shelf and the index of a project, read again only when they change.
fn shelved(dir: &Path) -> Arc<(Shelf, Option<ResourceIndex>)> {
    static SEEN: Mutex<Option<HashMap<PathBuf, Shelved>>> = Mutex::new(None);
    let index = dir.join(blockloom_core::resources::INDEX_FILE);
    let times = (
        written(&dir.join(dense::DIR).join(dense::SHELF)),
        written(&index),
    );
    let mut seen = SEEN.lock().unwrap();
    let seen = seen.get_or_insert_default();
    if let Some((shelf, listed, both)) = seen.get(dir)
        && (*shelf, *listed) == times
    {
        return both.clone();
    }
    let both = Arc::new((
        Shelf::load(dir),
        index.is_file().then(|| ResourceIndex::load(dir)),
    ));
    seen.insert(dir.to_path_buf(), (times.0, times.1, both.clone()));
    both
}

/// The pack to draw `source` from, and why it isn't the latest. In Studio the
/// last bake stays on show until the next one is ready.
fn pick(dir: &Path, source: &str) -> Result<(Kept, Option<Not>), Not> {
    let both = shelved(dir);
    let (shelf, index) = (&both.0, &both.1);
    let Some(index) = index else {
        return shelf
            .packs
            .get(source)
            .map(|kept| (kept.clone(), None))
            .ok_or(Not::Off);
    };
    let spec = dense::spec_of(index, source);
    match dense::check(dir, shelf, source, spec.as_ref(), Look::Quick) {
        Ok(kept) => Ok((kept, None)),
        Err(not @ (Not::SourceChanged { .. } | Not::SettingsChanged | Not::StrokesChanged)) => {
            let kept = shelf.packs.get(source).cloned();
            kept.map(|kept| (kept, Some(not.clone()))).ok_or(not)
        }
        Err(not) => Err(not),
    }
}

/// Starts streaming `source` under `entity`, when that is what its author
/// asked for and there is a pack to do it from. Answers whether it did.
pub fn attach(
    commands: &mut Commands,
    entity: Entity,
    actor: &str,
    source: &str,
    scale: [f32; 3],
    dir: Option<&Path>,
) -> bool {
    let Some(dir) = dir.filter(|_| !matches!(forced(), Force::Stock | Force::Meshlets)) else {
        return false;
    };
    let (kept, behind) = match pick(dir, source) {
        Ok(found) => found,
        Err(Not::Off) => {
            commands.entity(entity).remove::<NotStreamed>();
            return false;
        }
        Err(not) => {
            commands.entity(entity).insert(NotStreamed(not.to_string()));
            return false;
        }
    };
    if forced() == Force::Lods {
        lods::attach(commands, entity, dir, &kept, scale);
        return true;
    }
    let child = commands
        .spawn((
            scene_transform(scale),
            Visibility::Inherited,
            DenseModel {
                actor: entity,
                id: actor.to_string(),
                source: source.to_string(),
                dir: dir.to_path_buf(),
                scale: Vec3::from(scale),
                kept,
                behind,
                key: None,
                drawn: None,
            },
        ))
        .id();
    commands
        .entity(entity)
        .add_child(child)
        .insert(ModelChild(child))
        .remove::<NotStreamed>();
    true
}

/// In Studio, follows what is baked and what is turned on and off.
#[allow(clippy::type_complexity)]
fn watch(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut next: Local<Duration>,
    server: Res<AssetServer>,
    engine: NonSend<Engine>,
    detail: Res<Detail>,
    mut streamed: Query<&mut DenseModel>,
    ordinary: Query<(
        Entity,
        &crate::engine::ActorId,
        &ModelChild,
        Option<&NotStreamed>,
    )>,
    scenes: Query<&crate::model::ModelScene>,
) {
    let studio = crate::bridge::attached() || engine.cooks;
    if !studio || forced() != Force::Streamed || time.elapsed() < *next {
        return;
    }
    *next = time.elapsed() + Duration::from_millis(300);
    for mut model in &mut streamed {
        match pick(&model.dir, &model.source) {
            Ok((kept, behind)) => {
                if model.kept != kept || model.behind != behind {
                    model.kept = kept;
                    model.behind = behind;
                }
            }
            Err(not) => {
                let why = (not != Not::Off).then(|| not.to_string());
                go_ordinary(&mut commands, &server, &model, why);
            }
        }
    }
    let Some(dir) = engine.project_dir.as_deref() else {
        return;
    };
    for (entity, id, child, not) in &ordinary {
        let Ok(scene) = scenes.get(child.0) else {
            continue;
        };
        let source = scene.source().to_string();
        let found = pick(dir, &source);
        let limits = detail.limits(&engine);
        if let Ok((kept, _)) = &found
            && detail.refusal(&pack_of(dir, kept), &limits).is_some()
        {
            // It says why already, and would only be turned away again.
            continue;
        }
        match found {
            Ok(_) => {
                let Some(blockloom_core::scene::Visual::Model { scale, .. }) =
                    engine.actor(&id.0).and_then(|actor| actor.visual())
                else {
                    continue;
                };
                commands.entity(child.0).despawn();
                attach(&mut commands, entity, &id.0, &source, *scale, Some(dir));
            }
            Err(Not::Off) if not.is_some() => {
                commands.entity(entity).remove::<NotStreamed>();
            }
            Err(Not::Off) => {}
            Err(why) => {
                let why = why.to_string();
                if not.is_none_or(|not| not.0 != why) {
                    commands.entity(entity).insert(NotStreamed(why));
                }
            }
        }
    }
}

/// Puts the ordinary scene in place of a streamed one, and says why.
fn go_ordinary(
    commands: &mut Commands,
    server: &AssetServer,
    model: &DenseModel,
    why: Option<String>,
) {
    let Ok(mut actor) = commands.get_entity(model.actor) else {
        return;
    };
    match &why {
        Some(why) => actor.insert(NotStreamed(why.clone())),
        None => actor.remove::<NotStreamed>(),
    };
    if let Some(why) = why {
        tracing::warn!("{} draws the ordinary way. {why}", model.source);
    }
    crate::model::attach_scene(
        commands,
        model.actor,
        &model.id,
        &model.source,
        model.scale.to_array(),
        "",
        Some(&model.dir),
        server,
    );
    let (child, gone) = (model.actor, model.source.clone());
    // The old child is the one this model is on.
    commands.queue(move |world: &mut World| {
        let keep = world.get::<ModelChild>(child).map(|c| c.0);
        let old: Vec<Entity> = world
            .query::<(Entity, &DenseModel)>()
            .iter(world)
            .filter(|(e, m)| m.actor == child && m.source == gone && Some(*e) != keep)
            .map(|(e, _)| e)
            .collect();
        for entity in old {
            world.entity_mut(entity).despawn();
        }
    });
}

// --- Materials -------------------------------------------------------------------

/// Gives swatches the finishes an actor's Material lists, as a loaded model's
/// own parts get them.
fn finish_swatches(
    mut commands: Commands,
    engine: NonSend<Engine>,
    document: Option<Res<crate::engine::SceneDocument>>,
    added: Query<(Entity, &Swatch, &GltfMaterialName), Added<Swatch>>,
    models: Query<&DenseModel>,
    dressed: Query<&crate::model::Dress>,
) {
    for (entity, swatch, name) in &added {
        let Ok(model) = models.get(swatch.model) else {
            continue;
        };
        if let Ok(dress) = dressed.get(model.actor) {
            let handle = dress.0.clone();
            commands.entity(entity).insert(MeshMaterial3d(handle));
        }
        let finish = engine
            .actor(&model.id)
            .and_then(|actor| actor.components.material())
            .filter(|_| document.as_ref().is_some_and(|d| d.allow_finishes))
            .and_then(|material| material.finish_for(&name.0).cloned());
        if let Some(finish) = finish {
            commands
                .queue(move |world: &mut World| crate::finish::model_slot(world, entity, finish));
        }
    }
}

type Paint<'a> = (
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a MeshMaterial3d<crate::finish::Coated>>,
);

/// Pieces take after their swatch.
#[allow(clippy::type_complexity)]
fn repaint(
    mut commands: Commands,
    changed: Query<
        (&Swatch, Paint),
        Or<(
            Changed<MeshMaterial3d<StandardMaterial>>,
            Changed<MeshMaterial3d<crate::finish::Coated>>,
        )>,
    >,
    models: Query<&DenseModel>,
    pieces: Query<&DensePiece>,
    engine: NonSend<Engine>,
) {
    if show::painting(&engine) {
        return;
    }
    for (swatch, paint) in &changed {
        let Ok(DenseModel {
            drawn: Some(drawn), ..
        }) = models.get(swatch.model)
        else {
            continue;
        };
        for &entity in drawn.pieces.values() {
            if pieces
                .get(entity)
                .is_ok_and(|p| p.material == swatch.material)
            {
                lay(&mut commands.entity(entity), paint);
            }
        }
    }
}

fn lay(entity: &mut EntityCommands, paint: Paint) {
    match paint {
        (_, Some(coated)) => {
            entity
                .remove::<MeshMaterial3d<StandardMaterial>>()
                .insert(coated.clone());
        }
        (Some(plain), None) => {
            entity
                .remove::<MeshMaterial3d<crate::finish::Coated>>()
                .insert(plain.clone());
        }
        (None, None) => {}
    }
}

// --- One frame ---------------------------------------------------------------------

/// Where the player, or a doorway, looks at the world from.
fn view_of(camera: &Camera, at: &GlobalTransform, projection: &Projection) -> Option<View> {
    let size = camera.physical_viewport_size()?;
    let clip = camera.clip_from_view();
    let (near, far) = match projection {
        Projection::Perspective(p) => (p.near, p.far),
        Projection::Orthographic(o) => (o.near, o.far),
        Projection::Custom(_) => (0.01, f32::INFINITY),
    };
    let pixels = size.y as f32;
    let lens = if clip.w_axis.w == 0.0 {
        // An eye of a headset sees further to one side than to the other.
        let (right, up) = (1.0 + clip.z_axis.x.abs(), 1.0 + clip.z_axis.y.abs());
        Lens::Perspective {
            right: right / clip.x_axis.x.abs(),
            up: up / clip.y_axis.y.abs(),
            pixels: pixels * up,
        }
    } else {
        Lens::Flat {
            right: (1.0 + clip.w_axis.x.abs()) / clip.x_axis.x.abs(),
            up: (1.0 + clip.w_axis.y.abs()) / clip.y_axis.y.abs(),
            pixels: pixels * (1.0 + clip.w_axis.y.abs()),
        }
    };
    Some(View {
        eye: at.translation().to_array().into(),
        right: at.right().to_array().into(),
        up: at.up().to_array().into(),
        forward: at.forward().to_array().into(),
        lens,
        near: near.max(0.0),
        // The far side of the picture isn't what hides things.
        far: far.max(near) * 4.0,
    })
}

fn stand_of(at: &GlobalTransform) -> Stand {
    Stand::new(glam::Affine3A::from_cols_array(
        &at.affine().to_cols_array(),
    ))
}

/// Everybody who looks at the world, and the way each light's shadows fall,
/// as long as they are drawn.
#[derive(Default)]
struct Eyes {
    views: Vec<View>,
    suns: Vec<Vec3>,
}

/// How much one group of a model matters to everybody looking.
fn want(head: &Head, group: u32, stand: &Stand, eyes: &Eyes) -> Want {
    let row = &head.graph.groups[group as usize];
    let lattice = &head.about.lattice;
    let step = lattice.size();
    let ball = stand.ball(glam::DVec3::from(row.centre) * step, row.radius * step);
    // A texture that slides is half as easy to see as an edge that moves.
    let error = (row.error * step + lattice.rounding()).max(row.slide * step * 0.5);
    let error = error as f32 * stand.stretch;
    let mut best = Want::default();
    for view in &eyes.views {
        let seen = view.sees(&ball);
        let (pixels, rank) = match seen {
            true => {
                let pixels = view.pixels(&ball, error);
                (pixels, pixels)
            }
            false => {
                let shown = |way: &Vec3| view.sees_shadow(&ball, glam::Vec3::from(way.to_array()));
                let (less, after) = match eyes.suns.iter().any(shown) {
                    true => (SHADE, SHADE_RANK),
                    false => (ASIDE, ASIDE_RANK),
                };
                let pixels = view.pixels_if_faced(&ball, error) / less;
                (pixels, pixels * after)
            }
        };
        // So close that nothing bounds it: nearest first.
        let rank = match rank.is_finite() {
            true => rank,
            false => 1e9 / (1.0 + gap(view, &ball)) * if seen { 1.0 } else { ASIDE_RANK },
        };
        best.pixels = best.pixels.max(pixels);
        best.rank = best.rank.max(rank);
    }
    best
}

fn gap(view: &View, ball: &Ball) -> f32 {
    ((ball.centre - view.eye).length() - ball.radius).max(0.0) + ball.radius * 0.01
}

type Cameras<'w, 's> = Query<
    'w,
    's,
    (
        &'static Camera,
        &'static GlobalTransform,
        &'static Projection,
    ),
    With<Camera3d>,
>;

type Suns<'w, 's> = Query<
    'w,
    's,
    (
        &'static GlobalTransform,
        &'static DirectionalLight,
        &'static bevy::light::CascadeShadowConfig,
    ),
>;

#[allow(clippy::too_many_arguments)]
fn stream(
    mut commands: Commands,
    mut detail: ResMut<Detail>,
    mut told: ResMut<Told>,
    engine: NonSend<Engine>,
    server: Res<AssetServer>,
    gltfs: Res<Assets<Gltf>>,
    mut meshes: ResMut<Assets<Mesh>>,
    cameras: Cameras,
    suns: Suns,
    mut models: Query<(Entity, &mut DenseModel, &GlobalTransform)>,
    paints: Query<Paint, With<Swatch>>,
    mut lods: Query<&mut crate::culling::LodGroup>,
) {
    // Once the last one is gone there may still be pages on the card to let go.
    if models.is_empty() && detail.packs.is_empty() && detail.keeper.ledger() == default() {
        return;
    }
    let start = bevy::platform::time::Instant::now();
    let detail = &mut *detail;
    let limits = detail.limits(&engine);
    if *detail.keeper.limits() != limits {
        detail.keeper.set_limits(limits);
        detail.shrink();
    }
    let said = told.said.clone();
    detail.hear(&said, &mut commands, &mut models);
    detail.stand(&mut commands, &server, &gltfs, &mut models, &mut lods);

    detail.eyes.suns.clear();
    detail
        .eyes
        .suns
        .extend((suns.iter()).filter_map(|(at, sun, reach)| {
            let far = reach.bounds.last().copied().unwrap_or(0.0);
            sun.shadow_maps_enabled.then(|| at.forward() * far)
        }));
    detail.eyes.views.clear();
    let active = cameras.iter().filter(|(camera, ..)| camera.is_active);
    detail
        .eyes
        .views
        .extend(active.filter_map(|(camera, at, lens)| view_of(camera, at, lens)));
    let stands: HashMap<ModelKey, Stand> = (models.iter())
        .filter_map(|(_, model, at)| Some((model.key?, stand_of(at))))
        .collect();
    let frozen = detail.trial.is_none() && engine.detail_watch.on && engine.detail_watch.frozen;
    if !frozen {
        let eyes = &detail.eyes;
        detail
            .keeper
            .plan(&|model, head, group| match stands.get(&model) {
                Some(stand) => want(head, group, stand, eyes),
                None => Want::default(),
            });
    }
    detail.draw(&mut commands, &mut models, &paints);
    detail.send(&mut meshes, &mut told);

    told.frame = detail.keeper.frame();
    told.limit = limits.gpu;
    // Small enough that a few kinds of vertex can share the limit, and big
    // enough for any page.
    told.slab = (limits.gpu / 16).clamp(256 << 10, 16 << 20);
    detail.took = start.elapsed();
    detail.longest = detail.longest.max(detail.took);
}

impl Detail {
    /// Takes in what the reader and the renderer have to say.
    fn hear(
        &mut self,
        said: &Said,
        commands: &mut Commands,
        models: &mut Query<(Entity, &mut DenseModel, &GlobalTransform)>,
    ) {
        for answer in self.loader.answers() {
            match answer {
                Answer::Opened(path, pack) => {
                    if let Some(open) = self.packs.get_mut(&path) {
                        match pack {
                            Ok(pack) => open.pack = Some(pack),
                            Err(why) => {
                                open.failed = Some(format!(
                                    "Its detail pack is damaged, {why}: bake its detail again"
                                ))
                            }
                        }
                    }
                }
                Answer::Page(read, Ok(page)) => {
                    if self.keeper.unpacked(read.key) {
                        self.unpacked.insert(read.key, page);
                    }
                }
                Answer::Page(read, Err(why)) => {
                    tracing::warn!("A page of detail couldn't be read: {why}");
                    self.keeper.failed(read);
                }
            }
        }
        let life = said.life.load(Ordering::Acquire);
        if life != std::mem::replace(&mut self.life, life) && !self.meshes.is_empty() {
            self.lose(commands, models);
        }
        for (mesh, there) in said.placed.lock().unwrap().drain(..) {
            let Some(page) = self.coming.remove(&mesh) else {
                continue;
            };
            if !there {
                self.keeper.refused(page);
                self.left.remove(&page);
                continue;
            }
            let Some(left) = self.left.get_mut(&page) else {
                continue;
            };
            *left -= 1;
            if *left == 0 {
                self.left.remove(&page);
                self.keeper.uploaded(page);
            }
        }
        self.held = said.held.load(Ordering::Acquire);
        self.most_held = self.most_held.max(self.held);
        self.keeper.finished(said.done.load(Ordering::Acquire));
    }

    /// The graphics card went away and came back empty.
    fn lose(
        &mut self,
        commands: &mut Commands,
        models: &mut Query<(Entity, &mut DenseModel, &GlobalTransform)>,
    ) {
        self.keeper.lost();
        for (_, mut model, _) in models.iter_mut() {
            if let Some(drawn) = model.drawn.take() {
                clear(commands, drawn);
            }
        }
        self.coming.clear();
        self.left.clear();
    }

    /// After the limits were lowered: when the coarsest levels alone don't fit
    /// any more, the last pack opened stops streaming, and so on.
    fn shrink(&mut self) {
        while let Err(why) = self.keeper.enough() {
            let Some((&key, path)) = self.by_key.iter().max_by_key(|(key, _)| **key) else {
                return;
            };
            let (path, limits) = (path.clone(), *self.keeper.limits());
            self.refuse(&path, limits, why);
            self.by_key.remove(&key);
            self.packs.remove(&path);
            self.keeper.close_pack(key);
        }
    }

    /// Opens packs for models that are new or have a new bake, and lets go of
    /// the ones nobody draws.
    fn stand(
        &mut self,
        commands: &mut Commands,
        server: &AssetServer,
        gltfs: &Assets<Gltf>,
        models: &mut Query<(Entity, &mut DenseModel, &GlobalTransform)>,
        lods: &mut Query<&mut crate::culling::LodGroup>,
    ) {
        let limits = *self.keeper.limits();
        for (entity, mut model, _) in models.iter_mut() {
            let path = pack_of(&model.dir, &model.kept);
            if model.key.is_some_and(|key| !self.keeper.knows(key)) {
                model.key = None;
                if let Some(drawn) = model.drawn.take() {
                    clear(commands, drawn);
                }
            }
            if model.key.is_some_and(|key| self.keeper.hopeless(key)) {
                let why = "Its detail pack is damaged where it starts: bake its detail again";
                self.refuse(&path, limits, why.into());
            }
            if let Some(why) = self.refusal(&path, &limits) {
                let why = why.to_string();
                go_ordinary(commands, server, &model, Some(why));
                continue;
            }
            if let Some(open) = self.packs.get(&path)
                && open.key.is_some()
                && model.key.is_some()
            {
                // Nothing to do unless this is a newer one.
                let (model, pack) = (model.key.expect("seen"), open.key.expect("seen"));
                self.keeper.change_pack(model, pack);
                continue;
            }
            if !self.packs.contains_key(&path) {
                let look = model.dir.join(dense::DIR).join(&model.kept.look);
                self.loader.ask(Ask::Open(path.clone()));
                self.packs.insert(
                    path.clone(),
                    Open {
                        pack: None,
                        key: None,
                        look: server.load(crate::worldgen::asset_path(look)),
                        materials: Vec::new(),
                        failed: None,
                    },
                );
            }
            let open = self.packs.get_mut(&path).expect("just put there");
            if let bevy::asset::LoadState::Failed(error) = server.load_state(&open.look) {
                open.failed = Some(format!(
                    "Its materials can't be read ({error}): bake its detail again"
                ));
            }
            if let (None, Some(pack)) = (&open.failed, &open.pack)
                && open.key.is_none()
            {
                // Materials first, so that nothing shows without them.
                if gltfs.get(&open.look).is_none()
                    || !server.is_loaded_with_dependencies(&open.look)
                {
                    continue;
                }
                let file = open.look.path().cloned();
                open.materials = (pack.head.about.materials.iter())
                    .filter_map(|look| {
                        let label = format!("Material{}/std", look.index);
                        Some(server.load(file.clone()?.with_label(label)))
                    })
                    .collect();
                match self.keeper.add_pack(pack.head.clone()) {
                    Ok(key) => {
                        open.key = Some(key);
                        self.by_key.insert(key, path.clone());
                    }
                    Err(why) => open.failed = Some(why),
                }
            }
            if let Some(why) = open.failed.clone() {
                self.refuse(&path, limits, why.clone());
                go_ordinary(commands, server, &model, Some(why));
                continue;
            }
            let Some(pack) = open.key else { continue };
            match model.key {
                Some(key) => self.keeper.change_pack(key, pack),
                None => {
                    let key = self.keeper.add_model(pack);
                    self.models.insert(key, entity);
                    model.key = Some(key);
                }
            }
            if let Ok(mut lod) = lods.get_mut(model.actor) {
                let (low, high) = (Vec3::from(model.kept.low), Vec3::from(model.kept.high));
                let reach = low.abs().max(high.abs()) * model.scale.abs();
                lod.set_radius(reach.length());
            }
        }
        // After the new ones, so that a world made again keeps what it had.
        let gone: Vec<ModelKey> = (self.models.iter())
            .filter(|(_, entity)| !models.contains(**entity))
            .map(|(&key, _)| key)
            .collect();
        for key in gone {
            self.models.remove(&key);
            self.keeper.remove_model(key);
        }
        // A pack stays open while its keeper knows it or somebody waits for it.
        let wanted: Vec<PathBuf> = (models.iter())
            .map(|(_, model, _)| pack_of(&model.dir, &model.kept))
            .collect();
        let keeper = &self.keeper;
        self.packs.retain(|path, open| match open.key {
            Some(key) => keeper.head(key).is_some(),
            None => open.failed.is_none() && wanted.contains(path),
        });
        let packs = &self.packs;
        self.by_key.retain(|_, path| packs.contains_key(path));
    }

    /// Carries out the plan's changes, in order.
    fn draw(
        &mut self,
        commands: &mut Commands,
        models: &mut Query<(Entity, &mut DenseModel, &GlobalTransform)>,
        paints: &Query<Paint, With<Swatch>>,
    ) {
        for change in self.keeper.take_changes() {
            let (Change::Start { model: key, .. }
            | Change::Open { model: key, .. }
            | Change::Close { model: key, .. }) = change;
            let Some(Ok((root, mut model, at))) = self.models.get(&key).map(|e| models.get_mut(*e))
            else {
                continue;
            };
            if let Change::Start { pack, .. } = change {
                match model.drawn.take() {
                    Some(old) => clear(commands, old),
                    None => crate::model::drop_stand_in(commands, model.actor),
                }
                model.drawn = self.begin(commands, root, pack);
            }
            let Some(drawn) = model.drawn.as_mut() else {
                continue;
            };
            let Some(open) = self.open(drawn.pack) else {
                continue;
            };
            let Some(pack) = &open.pack else { continue };
            let head = &pack.head;
            let (out, back) = match change {
                Change::Start { .. } => (Vec::new(), all_pieces(head, 0)),
                Change::Open { group, .. } => {
                    (coarse_pieces(head, group), all_pieces(head, group + 1))
                }
                Change::Close { group, .. } => {
                    (all_pieces(head, group + 1), coarse_pieces(head, group))
                }
            };
            for id in out {
                if let Some(entity) = drawn.pieces.remove(&id) {
                    commands.entity(entity).despawn();
                }
            }
            for (page, n) in back {
                // A page that is gone again was let go later in the same plan,
                // and what shows in its place comes with that step.
                let ready = self.keeper.ready(drawn.pack, page);
                let Some(mesh) = ready.and_then(|key| self.meshes.get(&key)?.get(n as usize))
                else {
                    continue;
                };
                let piece = &head.pieces(page)[n as usize];
                let mut entity = commands.spawn((
                    Mesh3d(mesh.clone()),
                    bounds(head, &piece.clusters),
                    Transform::IDENTITY,
                    *at,
                    Visibility::Inherited,
                    DensePiece {
                        model: root,
                        page,
                        piece: n,
                        material: piece.material,
                        cluster: piece.clusters[0],
                    },
                    ChildOf(root),
                ));
                match paints.get(drawn.swatches[piece.material as usize]) {
                    Ok(paint) => lay(&mut entity, paint),
                    // The swatches were made this very frame.
                    Err(_) => {
                        let own = open.materials[piece.material as usize].clone();
                        entity.insert(MeshMaterial3d(own));
                    }
                }
                drawn.pieces.insert((page, n), entity.id());
            }
        }
    }

    fn open(&self, pack: PackKey) -> Option<&Open> {
        self.packs.get(self.by_key.get(&pack)?)
    }

    /// What a model has besides its pieces.
    fn begin(&self, commands: &mut Commands, root: Entity, key: PackKey) -> Option<Drawn> {
        let open = self.open(key)?;
        let about = &open.pack.as_ref()?.head.about;
        let swatches = (about.materials.iter().enumerate())
            .map(|(n, look)| {
                commands
                    .spawn((
                        Swatch {
                            model: root,
                            material: n as u16,
                        },
                        GltfMaterialName(look.name.clone()),
                        MeshMaterial3d(open.materials[n].clone()),
                        ChildOf(root),
                    ))
                    .id()
            })
            .collect();
        let has_rest = (about.notes.get("kept").and_then(|k| k.as_array()))
            .is_some_and(|kept| !kept.is_empty());
        let rest = has_rest.then(|| open.look.path().cloned()).flatten();
        let ordinary = rest.map(|file| {
            let scene = self.server.load(GltfAssetLabel::Scene(0).from_asset(file));
            commands.spawn((WorldAssetRoot(scene), ChildOf(root))).id()
        });
        Some(Drawn {
            pack: key,
            pieces: HashMap::new(),
            swatches,
            ordinary,
        })
    }

    /// Asks for pages, hands over the ones that were read and lets go of what
    /// nobody wants.
    fn send(&mut self, meshes: &mut Assets<Mesh>, told: &mut Told) {
        for read in self.keeper.take_reads() {
            let pack = self.open(read.pack).and_then(|open| open.pack.clone());
            match pack {
                Some(pack) => self.loader.ask(Ask::Page(read, pack)),
                None => self.keeper.failed(read),
            }
        }
        for key in self.keeper.take_frees() {
            self.unpacked.remove(&key);
            self.left.remove(&key);
            for mesh in self.meshes.remove(&key).unwrap_or_default() {
                self.coming.remove(&mesh.id());
                told.gone.push(mesh.id());
            }
        }
        for key in self.keeper.take_uploads() {
            let Some(page) = self.unpacked.remove(&key) else {
                continue;
            };
            let handles: Vec<Handle<Mesh>> =
                page.into_iter().map(|mesh| meshes.add(mesh)).collect();
            for handle in &handles {
                self.coming.insert(handle.id(), key);
                told.new.push(handle.id());
            }
            self.left.insert(key, handles.len());
            self.meshes.insert(key, handles);
        }
    }
}

fn clear(commands: &mut Commands, drawn: Drawn) {
    let all = (drawn.pieces.into_values())
        .chain(drawn.swatches)
        .chain(drawn.ordinary);
    for entity in all {
        commands.entity(entity).try_despawn();
    }
}

fn all_pieces(head: &Head, page: u32) -> Vec<(u32, u16)> {
    (0..head.pieces(page).len() as u16)
        .map(|n| (page, n))
        .collect()
}

/// The pieces a group's fine side takes the place of.
fn coarse_pieces(head: &Head, group: u32) -> Vec<(u32, u16)> {
    let mut pages: Vec<u32> = (head.graph.coarse_of(group).iter())
        .map(|&cluster| head.page_of(cluster))
        .collect();
    pages.sort_unstable();
    pages.dedup();
    let mut out = Vec::new();
    for page in pages {
        for (n, piece) in head.pieces(page).iter().enumerate() {
            if piece.maker == group {
                out.push((page, n as u16));
            }
        }
    }
    out
}

fn bounds(head: &Head, clusters: &[u32]) -> Aabb {
    let rows = clusters.iter().map(|&c| &head.graph.clusters[c as usize]);
    let (low, high) = rows.fold((Vec3::MAX, Vec3::MIN), |(low, high), row| {
        (low.min(row.low.into()), high.max(row.high.into()))
    });
    Aabb::from_min_max(low, high)
}
