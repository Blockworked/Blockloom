//! The 3D sky (`blockloom_core::sky`): the background, the ambient light and
//! the reflections, all from one source.
//!
//! Whenever the sky changes, a compute pass (`shaders/sky_cube.wesl`) writes
//! its light into two cubes: a full one and a small one scaled by the ambient
//! dimmer. Bevy's generated environment light filters them on two helper
//! entities - reflections from the full one, diffuse from the small one - and
//! the world camera takes one map from each, or a black cube for whichever
//! the sky doesn't give. Filtering stops once the cubes have settled, so a
//! still sky is filtered once rather than every frame.
//!
//! The background is drawn per pixel in Bevy's opaque pass, where its skybox
//! would go (`shaders/sky_background.wesl`), so gradients dither, the sun and
//! moon stay sharp and an HDRI can be blurred by the filtered light's mips.
//! An HDRI's file loads on a background task; a build ships it baked to a
//! BC6H cube with its mips (see `blockloom_core::build`).

use crate::engine::SceneDocument;
use crate::environment::Environment;
use crate::space::{SpaceParams, SpaceRender};
use crate::streaming::{CellTasks, GLOBAL_CELL, StreamingCells};
use crate::world::{WorldCamera, parse_color};
use bevy::asset::RenderAssetUsages;
use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::skybox::{SkyboxBindGroup, SkyboxPipelineId};
use bevy::light::{EnvironmentMapLight, GeneratedEnvironmentMapLight};
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    self, texture_2d, texture_cube, texture_storage_2d_array, uniform_buffer,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::sync_component::{SyncComponent, SyncComponentPlugin};
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::{ExtractedView, Msaa, ViewUniform, ViewUniforms};
use bevy::render::{
    Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems,
};
use bevy::shader::Shader;
use blockloom_core::bounce::SkyMap;
use blockloom_core::pipeline::{self, bc6h, hdr};
use blockloom_core::sky::{PhysicalSky, Sky, SkyKind};
use blockloom_protocol::RuntimeMessage;
use std::f32::consts::PI;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Cubes hold radiance over this many nits; `SKY_UNIT` in `shaders/sky.wesl`.
pub const SKY_UNIT: f32 = 1000.0;
/// The light cube's face.
const LIGHT_FACE: u32 = 256;
/// The diffuse cube's, `DIFFUSE_RATIO` smaller in `shaders/sky_cube.wesl`.
const DIFFUSE_FACE: u32 = LIGHT_FACE / 8;
/// Frames the filter keeps running after the cubes were last written. The
/// write and the filter share a frame, so this only covers pipelining.
const SETTLE_FRAMES: u32 = 1;
/// Largest relative change in the sky's light the cubes may lag by: under
/// half a step of an 8-bit display.
const CUBE_TOLERANCE: f32 = 0.004;
/// Directions the light is compared along.
const CUBE_SAMPLES: usize = 5;

const KIND_PHYSICAL: u32 = 1;
const KIND_GRADIENT: u32 = 2;
const KIND_HDRI: u32 = 3;
const FLAG_DISKS: u32 = 1;
const FLAG_MOON: u32 = 2;
const FLAG_DITHER: u32 = 4;

pub fn register(app: &mut App) {
    app.init_resource::<SkyState>()
        .init_resource::<BounceSky>()
        .add_systems(
            Update,
            (load_hdri, resolve_sky, apply_sky, bounce_sky)
                .chain()
                .after(crate::environment::blend_environment),
        );
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    bevy::asset::embedded_asset!(app, "shaders/sky_cube.wesl");
    bevy::asset::embedded_asset!(app, "shaders/sky_background.wesl");
    app.add_plugins((
        ExtractResourcePlugin::<SkyRender>::default(),
        SyncComponentPlugin::<SkyView, SkyPlugin>::default(),
    ));
    let render = app.get_sub_app_mut(RenderApp).unwrap();
    render
        .init_gpu_resource::<SpecializedRenderPipelines<SkyBackground>>()
        .init_resource::<SkyUniforms>()
        .add_systems(ExtractSchedule, extract_sky_views)
        .add_systems(RenderStartup, init_pipelines)
        .add_systems(
            Render,
            (
                prepare_sky_views.in_set(RenderSystems::PrepareBindGroups),
                write_cubes
                    .after(RenderSystems::PrepareBindGroups)
                    .before(bevy::pbr::generate::downsampling_system)
                    .before(RenderSystems::Render),
            ),
        );
}

/// Marker for the sky's render-world plumbing.
pub struct SkyPlugin;

/// Draws the sky behind a camera. Probe faces leave the sun and moon out,
/// since the sun already lights what they capture.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct SkyView {
    pub disks: bool,
}

impl SyncComponent<RenderApp, SkyPlugin> for SkyView {
    type Target = (SkyView, SkyboxPipelineId, SkyboxBindGroup);
}

/// Which of the two filtered cubes a helper entity holds.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
enum SkyProbe {
    Light,
    Diffuse,
}

/// `SkyParams` in `shaders/sky.wesl`, field for field.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct SkyParams {
    pub info: UVec4,
    pub sun: Vec4,
    pub sun_dir: Vec4,
    pub sun_disk: Vec4,
    pub moon_dir: Vec4,
    pub moon: Vec4,
    pub rayleigh: Vec4,
    pub mie: Vec4,
    pub ozone: Vec4,
    pub planet: Vec4,
    pub ground: Vec4,
    pub night: Vec4,
    pub top: Vec4,
    pub middle: Vec4,
    pub bottom: Vec4,
    pub warm: Vec4,
    pub horizon: Vec4,
    pub hdri_x: Vec4,
    pub hdri_y: Vec4,
    pub hdri_z: Vec4,
    pub hdri: Vec4,
    pub scale: Vec4,
}

fn linear(hex: &str) -> Vec3 {
    let color = parse_color(hex).to_linear();
    Vec3::new(color.red, color.green, color.blue)
}

impl SkyParams {
    /// The sky as the passes read it, `None` for no sky. `hdri_mips` is the
    /// loaded image's mip count.
    pub fn resolve(sky: &Sky, env: &Environment, hdri_mips: u32) -> Option<SkyParams> {
        let kind = match sky.active_kind() {
            SkyKind::Flat => return None,
            SkyKind::Physical => KIND_PHYSICAL,
            SkyKind::Gradient => KIND_GRADIENT,
            SkyKind::Hdri => KIND_HDRI,
        };
        let sun = env.sun.direction;
        let mut params = SkyParams {
            sun: env.sun.above_air.extend(0.0),
            sun_dir: sun.extend(0.0),
            scale: Vec4::new(
                env.sky_exposure.exp2(),
                env.ambient_dimmer.max(0.0),
                0.0,
                0.0,
            ),
            hdri_x: Vec4::X,
            hdri_y: Vec4::Y,
            hdri_z: Vec4::Z,
            ..default()
        };
        let mut flags = 0;
        match kind {
            KIND_PHYSICAL => {
                let p = &sky.physical;
                let radius = (p.sun_size.to_radians() * 0.5).sin();
                let solid_angle = std::f32::consts::TAU * (1.0 - radius.asin().cos());
                let [r, g, b] = p.air_transmittance(sun.to_array());
                let disk = env.sun.above_air * Vec3::new(r, g, b) * p.sun_intensity
                    / solid_angle.max(1e-9);
                params.sun_dir.w = radius;
                params.sun_disk = disk.extend(p.limb_darkening);
                params.moon_dir = Vec3::from_array(sky.moon_direction())
                    .extend((p.moon_size.to_radians() * 0.5).sin());
                params.moon = Vec4::new(
                    p.moon_brightness,
                    p.moon_phase,
                    p.moon_halo,
                    p.moon_halo_power,
                );
                params.rayleigh = Vec3::from_array(p.rayleigh).extend(p.rayleigh_height);
                params.mie = Vec4::new(p.mie, p.mie_g, p.mie_height, p.horizon_curve);
                params.ozone = Vec3::from_array(p.ozone).extend(0.0);
                params.planet = Vec4::new(
                    p.planet_radius,
                    p.planet_radius + p.atmosphere_height,
                    PhysicalSky::EYE_HEIGHT,
                    p.horizon_sine(),
                );
                params.ground = linear(&p.ground_albedo).extend(0.0);
                params.night =
                    (linear(&p.night_color) * p.night_brightness * p.night(sun.to_array()))
                        .extend(0.0);
                if p.moon {
                    flags |= FLAG_MOON;
                }
            }
            KIND_GRADIENT => {
                let g = &sky.gradient;
                let nits = |hex: &str| (linear(hex) * g.brightness).extend(0.0);
                params.top = nits(&g.top);
                params.middle = nits(&g.middle);
                params.bottom = nits(&g.bottom);
                // Warmest with the sun low, gone by day and by night.
                let low = (1.0 - smoothstep(0.1, 0.5, sun.y)) * smoothstep(-0.2, 0.0, sun.y);
                params.warm = (linear(&g.warm_color) * g.brightness).extend(g.warmth * low);
                params.horizon = Vec4::new(g.horizon_offset, g.softness, 0.0, 0.0);
                if g.dither {
                    flags |= FLAG_DITHER;
                }
            }
            _ => {
                let h = &sky.hdri;
                // The image turned into the world, so the world is turned back
                // to look it up.
                let placed = Quat::from_rotation_y(-h.rotation.to_radians())
                    * Quat::from_rotation_x(h.tilt.to_radians());
                let lookup = Mat3::from_quat(placed.inverse());
                params.hdri_x = lookup.x_axis.extend(0.0);
                params.hdri_y = lookup.y_axis.extend(0.0);
                params.hdri_z = lookup.z_axis.extend(0.0);
                let light_mips = LIGHT_FACE.ilog2() as f32;
                params.hdri = (linear(&h.tint) * h.brightness).extend(h.blur * light_mips);
                params.scale.z = if h.blur > 0.0 { 1.0 } else { 0.0 };
            }
        }
        params.info = UVec4::new(kind, flags, LIGHT_FACE, hdri_mips.max(1));
        Some(params)
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// What an HDRI's cube was made from; a change starts a new load.
#[derive(Clone, Debug, PartialEq)]
struct HdriKey {
    dir: PathBuf,
    path: String,
    bias: f32,
    seam: f32,
    max_side: u32,
}

impl HdriKey {
    fn of(document: &SceneDocument) -> Option<HdriKey> {
        let sky = &document.world.sky;
        if sky.active_kind() != SkyKind::Hdri {
            return None;
        }
        let dir = document.dir.clone()?;
        let path =
            blockloom_core::assets::normalize(&sky.hdri.path).filter(|path| !path.is_empty())?;
        let bias = pipeline::load_manifest(&dir).bias_of(&path);
        Some(HdriKey {
            dir,
            path,
            bias,
            seam: sky.hdri.seam_fix,
            max_side: hdr::HdrCube::MAX_FACE,
        })
    }
}

/// The cubes the sky is written into, and the helpers that filter them.
struct SkyCubes {
    light: Handle<Image>,
    diffuse: Handle<Image>,
    /// Stands in for a missing image and for light the sky doesn't give.
    black: Handle<Image>,
    light_probe: Entity,
    diffuse_probe: Entity,
}

#[derive(Resource, Default)]
pub struct SkyState {
    key: Option<HdriKey>,
    tasks: CellTasks<(), Result<Image, String>>,
    hdri: Option<Handle<Image>>,
    /// A few texels a side of the HDRI, kept on the CPU for `BounceSky`.
    hdri_light: Option<SkyMap>,
    cubes: Option<SkyCubes>,
    /// Where and what the cubes' sky was sampled as when last written.
    samples: [(Vec3, Vec3); CUBE_SAMPLES],
    generation: u64,
    /// Frames since the render world caught up with `generation`.
    quiet: u32,
}

/// What the render world draws the sky from.
#[derive(Resource, Clone)]
pub struct SkyRender {
    pub params: Option<SkyParams>,
    /// The sky the cubes hold, which `params` leaves behind once the
    /// difference shows.
    pub cube: Option<SkyParams>,
    pub light: Handle<Image>,
    pub diffuse: Handle<Image>,
    /// The HDRI, or black.
    pub source: Handle<Image>,
    /// The light cube's filtered reflections, once Bevy has made them.
    pub blurred: Option<Handle<Image>>,
    /// Bumped on every change of the above; the cubes are rewritten for it.
    pub generation: u64,
    /// The generation the cubes last were written for, set by the render world.
    pub written: Arc<AtomicU64>,
}

impl ExtractResource<RenderApp> for SkyRender {
    type Source = SkyRender;

    fn extract_resource(source: &Self::Source) -> Self {
        source.clone()
    }
}

/// Starts loading an HDRI when the sky names a new one, and picks the cube
/// up when its task lands.
fn load_hdri(
    document: Res<SceneDocument>,
    scaling: Option<Res<crate::quality::Scaling>>,
    mut state: ResMut<SkyState>,
    mut cells: ResMut<StreamingCells>,
    mut images: ResMut<Assets<Image>>,
    device: Option<Res<RenderDevice>>,
) {
    let mut key = HdriKey::of(&document);
    if let (Some(key), Some(scaling)) = (&mut key, scaling) {
        key.max_side = (scaling.budget().reflection * 4).min(hdr::HdrCube::MAX_FACE);
    }
    if key != state.key {
        state.hdri = None;
        state.hdri_light = None;
        state.tasks.cancel(&mut cells, &());
        if let Some(key) = key.clone() {
            let compressed = device
                .as_ref()
                .is_some_and(|d| d.features().contains(WgpuFeatures::TEXTURE_COMPRESSION_BC));
            state
                .tasks
                .spawn(&mut cells, (), GLOBAL_CELL, move || load(&key, compressed));
        }
        state.key = key;
    }
    for (_, result) in state.tasks.poll(&mut cells) {
        match result {
            Ok(image) => {
                state.hdri_light = hdri_light(&image);
                state.hdri = Some(images.add(image));
            }
            Err(error) => crate::bridge::send(&RuntimeMessage::Error {
                actor: "Blockloom".into(),
                message: format!("The sky didn't load: {error}"),
            }),
        }
    }
}

/// Works out this frame's sky, bumps the generation when it changed, and
/// keeps the filter running only until the cubes have settled.
#[allow(clippy::too_many_arguments)]
fn resolve_sky(
    mut commands: Commands,
    document: Res<SceneDocument>,
    environment: Res<Environment>,
    mut state: ResMut<SkyState>,
    mut images: ResMut<Assets<Image>>,
    render: Option<ResMut<SkyRender>>,
    backlog: Option<Res<crate::streaming::PipelineBacklog>>,
    planets: Option<Res<crate::planet::Planets>>,
    probes: Query<(
        &SkyProbe,
        Option<&EnvironmentMapLight>,
        Has<GeneratedEnvironmentMapLight>,
    )>,
) {
    let state = &mut *state;
    let cubes = state.cubes.get_or_insert_with(|| {
        let light = images.add(storage_cube(LIGHT_FACE, "sky_light"));
        let diffuse = images.add(storage_cube(DIFFUSE_FACE, "sky_diffuse"));
        let black = images.add(black_cube());
        let light_probe = commands
            .spawn((SkyProbe::Light, Name::new("sky light")))
            .id();
        let diffuse_probe = commands
            .spawn((SkyProbe::Diffuse, Name::new("sky diffuse")))
            .id();
        SkyCubes {
            light,
            diffuse,
            black,
            light_probe,
            diffuse_probe,
        }
    });
    let hdri_mips = state
        .hdri
        .as_ref()
        .and_then(|hdri| images.get(hdri))
        .map_or(1, |image| image.texture_descriptor.mip_level_count);
    let mut params = SkyParams::resolve(&document.world.sky, &environment, hdri_mips);
    // A planet's air is the whole sky over it.
    if planets.is_some_and(|p| !p.all.is_empty()) {
        params = None;
    }
    // An HDRI still loading is no sky yet.
    if params.is_some_and(|p| p.info.x == KIND_HDRI) && state.hdri.is_none() {
        params = None;
    }
    let source = state.hdri.clone().unwrap_or_else(|| cubes.black.clone());
    let blurred = probes
        .iter()
        .find(|(probe, ..)| **probe == SkyProbe::Light)
        .and_then(|(_, filtered, _)| filtered.map(|f| f.specular_map.clone()));

    let Some(mut render) = render else {
        let written = Arc::new(AtomicU64::new(0));
        commands.insert_resource(SkyRender {
            params,
            cube: params,
            light: cubes.light.clone(),
            diffuse: cubes.diffuse.clone(),
            source,
            blurred,
            generation: 1,
            written,
        });
        state.generation = 1;
        if let Some(params) = &params {
            state.samples = params.samples();
        }
        return;
    };
    if render.params != params {
        render.params = params;
    }
    let changed = render.source != source
        || match (&render.cube, &params) {
            (Some(was), Some(now)) => now.outgrows(was, &state.samples),
            (was, now) => was.is_some() != now.is_some(),
        };
    if changed {
        state.generation += 1;
        if let Some(params) = &params {
            state.samples = params.samples();
        }
        render.cube = params;
        render.source = source;
        render.generation = state.generation;
    }
    if render.blurred != blurred {
        render.blurred = blurred;
    }

    let caught_up = render.written.load(Ordering::Relaxed) == state.generation;
    state.quiet = if caught_up && !changed {
        state.quiet.saturating_add(1)
    } else {
        0
    };
    let compiling = backlog.is_some_and(|backlog| backlog.get() > 0);
    let filtering = render.params.is_some() && (state.quiet < SETTLE_FRAMES || compiling);
    for (entity, cube) in [
        (cubes.light_probe, &cubes.light),
        (cubes.diffuse_probe, &cubes.diffuse),
    ] {
        let has = probes.get(entity).is_ok_and(|(_, _, generated)| generated);
        if filtering && !has {
            commands
                .entity(entity)
                .insert(GeneratedEnvironmentMapLight {
                    environment_map: cube.clone(),
                    intensity: SKY_UNIT,
                    ..default()
                });
        } else if !filtering && has {
            commands
                .entity(entity)
                .remove::<GeneratedEnvironmentMapLight>();
        }
    }
}

/// Keeps every world camera's sky and environment light matching the sky,
/// the light scaled by the volumes' `reflections`.
#[allow(clippy::type_complexity)]
fn apply_sky(
    mut commands: Commands,
    document: Res<SceneDocument>,
    state: Res<SkyState>,
    render: Option<Res<SkyRender>>,
    environment: Res<Environment>,
    traced_ambient: Option<Res<crate::ray_tracing::TracedAmbient>>,
    probes: Query<(&SkyProbe, &EnvironmentMapLight)>,
    cameras: Query<
        (Entity, Option<&SkyView>, Option<&EnvironmentMapLight>),
        (With<WorldCamera>, Without<SkyProbe>),
    >,
) {
    let (Some(render), Some(cubes)) = (render, state.cubes.as_ref()) else {
        return;
    };
    let sky = &document.world.sky;
    let active = render.params.is_some();
    let wanted_view = (active && sky.background).then_some(SkyView { disks: true });
    let filtered = |which: SkyProbe| {
        probes
            .iter()
            .find(|(probe, _)| **probe == which)
            .map(|(_, light)| light)
    };
    let tracing = traced_ambient
        .as_ref()
        .is_some_and(|ambient| ambient.light.is_some());
    let wanted_light = match (filtered(SkyProbe::Light), filtered(SkyProbe::Diffuse)) {
        (Some(light), Some(diffuse)) if active && (sky.lighting || sky.reflections) => {
            Some(EnvironmentMapLight {
                diffuse_map: if sky.lighting {
                    diffuse.diffuse_map.clone()
                } else {
                    cubes.black.clone()
                },
                // Traced rays read only this one; a sky that lights but
                // doesn't reflect shows them its blurred light.
                specular_map: if sky.reflections {
                    light.specular_map.clone()
                } else if tracing && sky.lighting {
                    diffuse.diffuse_map.clone()
                } else {
                    cubes.black.clone()
                },
                intensity: SKY_UNIT * environment.reflections.max(0.0),
                ..default()
            })
        }
        _ => None,
    };
    // Traced rays that escape a skyless world see its flat ambient.
    let wanted_light = wanted_light.or_else(|| traced_ambient.and_then(|a| a.light.clone()));
    for (camera, view, light) in &cameras {
        let mut camera = commands.entity(camera);
        match wanted_view {
            Some(wanted) if view != Some(&wanted) => {
                camera.insert(wanted);
            }
            None if view.is_some() => {
                camera.remove::<SkyView>();
            }
            _ => {}
        }
        match &wanted_light {
            Some(wanted) if !same_light(light, wanted) => {
                camera.insert(wanted.clone());
            }
            None if light.is_some() => {
                camera.remove::<EnvironmentMapLight>();
            }
            _ => {}
        }
    }
}

/// Texels a side of the sky the dynamic bounce probes see.
pub(crate) const BOUNCE_SKY_FACE: u32 = 8;

/// The sky's diffuse light as the dynamic bounce probes' escaped rays see
/// it: what the world camera's diffuse environment light gives, worked out
/// on the CPU, since a probe's light stands in for that light inside its
/// box. Black when the sky doesn't light the world; the flat ambient is
/// left out, as Bevy adds it on top of every irradiance volume anyway.
#[derive(Resource, Clone, Debug)]
pub struct BounceSky {
    pub map: SkyMap,
    /// Off while no dynamic probe reads it, so it isn't kept up to date.
    pub wanted: bool,
    /// What `map` was made from; `None` until it first is.
    made_for: Option<Option<(SkyParams, f32, bool)>>,
}

impl Default for BounceSky {
    fn default() -> Self {
        BounceSky {
            map: SkyMap::black(),
            wanted: true,
            made_for: None,
        }
    }
}

/// Remakes `BounceSky` when the sky, its light or the HDRI changes.
fn bounce_sky(
    document: Res<SceneDocument>,
    environment: Res<Environment>,
    state: Res<SkyState>,
    render: Option<Res<SkyRender>>,
    mut bounce: ResMut<BounceSky>,
) {
    if !bounce.wanted {
        return;
    }
    let params = render
        .and_then(|render| render.cube)
        .filter(|_| document.world.sky.lighting);
    let scale = environment.reflections.max(0.0);
    let made_for = Some(params.map(|p| (p, scale, state.hdri_light.is_some())));
    if made_for == bounce.made_for {
        return;
    }
    bounce.map = match params {
        Some(params) => params.diffuse_map(state.hdri_light.as_ref(), scale),
        None => SkyMap::black(),
    };
    bounce.made_for = made_for;
}

impl SkyParams {
    /// The light along the directions a moving sun changes first: overhead,
    /// beside the sun, both horizons and the ground.
    fn samples(&self) -> [(Vec3, Vec3); CUBE_SAMPLES] {
        let sun = self.sun_dir.truncate();
        let flat = Vec3::new(sun.x, 0.0, sun.z).normalize_or(Vec3::X);
        [
            Vec3::Y,
            (sun + Vec3::new(0.0, 0.12, 0.0)).normalize_or(Vec3::Y),
            (flat + Vec3::Y * 0.06).normalize(),
            (Vec3::Y * 0.06 - flat).normalize(),
            (flat - Vec3::Y * 0.3).normalize(),
        ]
        .map(|dir| (dir, self.radiance(dir)))
    }

    /// Whether this sky's light differs visibly from cubes written for
    /// `was`, which gave `samples`. The disks aren't in the cubes.
    fn outgrows(&self, was: &SkyParams, samples: &[(Vec3, Vec3)]) -> bool {
        let look = |p: &SkyParams| SkyParams {
            info: UVec4::new(p.info.x, 0, p.info.z, p.info.w),
            sun: Vec4::ZERO,
            sun_dir: Vec4::ZERO,
            sun_disk: Vec4::ZERO,
            moon_dir: Vec4::ZERO,
            moon: Vec4::ZERO,
            night: Vec4::ZERO,
            warm: Vec4::ZERO,
            scale: Vec4::new(0.0, 0.0, p.scale.z, p.scale.w),
            ..*p
        };
        let far = |a: f32, b: f32| (a - b).abs() > a.abs().max(b.abs()) * CUBE_TOLERANCE;
        if look(self) != look(was) || far(self.scale.y, was.scale.y) {
            return true;
        }
        if self.info.x == KIND_HDRI {
            return far(self.scale.x, was.scale.x);
        }
        samples.iter().any(|&(dir, held)| {
            let now = self.radiance(dir);
            (now - held).abs().max_element()
                > now.max_element().max(held.max_element()) * CUBE_TOLERANCE
        })
    }

    /// The small cube of the sky's diffuse light, nits: the sky's radiance
    /// times its ambient dimmer and `scale`, read from `hdri` for an HDRI.
    pub(crate) fn diffuse_map(&self, hdri: Option<&SkyMap>, scale: f32) -> SkyMap {
        let gain = self.scale.y.max(0.0) * scale;
        SkyMap::from_fn(BOUNCE_SKY_FACE, |dir| {
            let dir = Vec3::from_array(dir.to_array());
            let light = if self.info.x == KIND_HDRI {
                let lookup = Mat3::from_cols(
                    self.hdri_x.truncate(),
                    self.hdri_y.truncate(),
                    self.hdri_z.truncate(),
                );
                let image_dir = (lookup * dir) * Vec3::new(1.0, 1.0, -1.0);
                let texel = hdri.map_or([0.0; 3], |map| {
                    map.lookup(blockloom_core::bounce::Vec3::from_array(
                        image_dir.to_array(),
                    ))
                });
                Vec3::from_array(texel) * self.hdri.truncate() * self.scale.x
            } else {
                self.radiance(dir)
            };
            (light * gain)
                .min(Vec3::splat(60000.0 * SKY_UNIT))
                .to_array()
        })
    }

    /// `sky_radiance` in `shaders/sky.wesl` on the CPU: the physical or
    /// gradient sky's radiance along `dir`, nits times the exposure bias,
    /// disks left out. Nothing for an HDRI, which reads its image.
    pub(crate) fn radiance(&self, dir: Vec3) -> Vec3 {
        match self.info.x {
            KIND_PHYSICAL => self.physical_radiance(dir) * self.scale.x,
            KIND_GRADIENT => self.gradient_radiance(dir) * self.scale.x,
            _ => Vec3::ZERO,
        }
    }

    fn densities(&self, p: Vec3) -> Vec3 {
        let h = (p.length() - self.planet.x).max(0.0);
        Vec3::new(
            (-h / self.rayleigh.w).exp(),
            (-h / self.mie.z).exp(),
            (1.0 - (h - 25.0).abs() / 15.0).max(0.0),
        )
    }

    fn extinction(&self, depth: Vec3) -> Vec3 {
        (self.rayleigh.truncate() * depth.x
            + Vec3::splat(self.mie.x * PhysicalSky::MIE_EXTINCTION * depth.y)
            + self.ozone.truncate() * depth.z)
            * 1.0e-3
    }

    fn depth_to_sun(&self, p: Vec3) -> Option<Vec3> {
        let sun = self.sun_dir.truncate();
        if sphere_entry(p, sun, self.planet.x) > 0.0 {
            return None;
        }
        let span = sphere_exit(p, sun, self.planet.y).max(0.0);
        let steps = 6;
        let ds = span / steps as f32;
        Some(
            (0..steps)
                .map(|i| self.densities(p + sun * ((i as f32 + 0.5) * ds)) * ds)
                .sum(),
        )
    }

    fn physical_radiance(&self, view_dir: Vec3) -> Vec3 {
        let curve = self.mie.w;
        let dir = if view_dir.y <= 0.0 || curve == 1.0 {
            view_dir
        } else {
            let y = view_dir.y.powf(curve);
            let flat = Vec2::new(view_dir.x, view_dir.z)
                / Vec2::new(view_dir.x, view_dir.z).length().max(1e-6);
            let r = (1.0 - y * y).max(0.0).sqrt();
            Vec3::new(flat.x * r, y, flat.y * r)
        };
        let origin = Vec3::new(0.0, self.planet.x + self.planet.z, 0.0);
        let ground = sphere_entry(origin, dir, self.planet.x);
        let span = if ground > 0.0 {
            ground
        } else {
            sphere_exit(origin, dir, self.planet.y).max(0.0)
        };
        let steps = 16;
        let ds = span / steps as f32;
        let mut view_depth = Vec3::ZERO;
        let mut rayleigh = Vec3::ZERO;
        let mut mie = Vec3::ZERO;
        for i in 0..steps {
            let p = origin + dir * ((i as f32 + 0.5) * ds);
            let density = self.densities(p);
            view_depth += density * ds * 0.5;
            if let Some(to_sun) = self.depth_to_sun(p) {
                let through = (-self.extinction(view_depth + to_sun)).exp();
                rayleigh += density.x * through * ds;
                mie += density.y * through * ds;
            }
            view_depth += density * ds * 0.5;
        }
        let mu = dir.dot(self.sun_dir.truncate());
        let rayleigh_phase = 3.0 / (16.0 * PI) * (1.0 + mu * mu);
        let g = self.mie.y;
        let g2 = g * g;
        let denom = (1.0 + g2 - 2.0 * g * mu).max(1e-4);
        let mie_phase =
            3.0 / (8.0 * PI) * (1.0 - g2) * (1.0 + mu * mu) / ((2.0 + g2) * denom * denom.sqrt());
        let mut radiance = self.sun.truncate()
            * 1.0e-3
            * (self.rayleigh.truncate() * rayleigh * rayleigh_phase + self.mie.x * mie * mie_phase);
        if ground > 0.0 {
            let hit = origin + dir * ground;
            let up = hit.normalize();
            if let Some(to_sun) = self.depth_to_sun(hit) {
                let lit = self.sun.truncate()
                    * (-self.extinction(to_sun)).exp()
                    * up.dot(self.sun_dir.truncate()).max(0.0);
                radiance +=
                    (-self.extinction(view_depth)).exp() * self.ground.truncate() / PI * lit;
            }
        }
        let night_shape = if view_dir.y > self.planet.w {
            1.0
        } else {
            0.25
        };
        radiance + self.night.truncate() * night_shape
    }

    fn gradient_radiance(&self, dir: Vec3) -> Vec3 {
        let h = dir.y - self.horizon.x;
        let soft = self.horizon.y.max(1e-3);
        let mut color = if h >= 0.0 {
            self.middle
                .truncate()
                .lerp(self.top.truncate(), smoothstep(0.0, soft, h))
        } else {
            self.middle
                .truncate()
                .lerp(self.bottom.truncate(), smoothstep(0.0, soft, -h))
        };
        if self.warm.w > 0.0 {
            let band = (-h.abs() / (soft * 0.35)).exp();
            let flat_dir = Vec2::new(dir.x, dir.z) / Vec2::new(dir.x, dir.z).length().max(1e-6);
            let sun = self.sun_dir;
            let flat_sun = Vec2::new(sun.x, sun.z) / Vec2::new(sun.x, sun.z).length().max(1e-6);
            let facing = 0.35 + 0.65 * (0.5 + 0.5 * flat_dir.dot(flat_sun));
            color = color.lerp(
                self.warm.truncate(),
                (band * facing * self.warm.w).clamp(0.0, 1.0),
            );
        }
        color
    }
}

fn sphere_exit(origin: Vec3, dir: Vec3, radius: f32) -> f32 {
    let b = origin.dot(dir);
    let c = origin.dot(origin) - radius * radius;
    let d = b * b - c;
    if d < 0.0 { -1.0 } else { -b + d.sqrt() }
}

fn sphere_entry(origin: Vec3, dir: Vec3, radius: f32) -> f32 {
    let b = origin.dot(dir);
    let c = origin.dot(origin) - radius * radius;
    let d = b * b - c;
    if d < 0.0 || c < 0.0 {
        return -1.0;
    }
    let t = -b - d.sqrt();
    if t > 0.0 { t } else { -1.0 }
}

/// The HDRI's level nearest `BOUNCE_SKY_FACE` texels a side, read back
/// from its cube (decoding BC6H), in the cube's own face layout.
fn hdri_light(image: &Image) -> Option<SkyMap> {
    let data = image.data.as_ref()?;
    let size = image.texture_descriptor.size.width;
    let mips = image.texture_descriptor.mip_level_count.max(1);
    let compressed = image.texture_descriptor.format == TextureFormat::Bc6hRgbUfloat;
    let level_size = |mip: u32| {
        let side = (size >> mip).max(1);
        if compressed { side.max(4) } else { side }
    };
    let level_bytes = |mip: u32| {
        let side = level_size(mip);
        if compressed {
            ((side / 4) * (side / 4) * 16) as usize
        } else {
            (side * side * 8) as usize
        }
    };
    let pick = (0..mips)
        .find(|&mip| level_size(mip) <= BOUNCE_SKY_FACE)
        .unwrap_or(mips - 1);
    let face_bytes: usize = (0..mips).map(level_bytes).sum();
    let before: usize = (0..pick).map(level_bytes).sum();
    let side = level_size(pick);
    let mut texels = Vec::with_capacity((6 * side * side) as usize);
    for face in 0..6 {
        let start = face * face_bytes + before;
        let level = data.get(start..start + level_bytes(pick))?;
        let rgba = if compressed {
            bc6h::decode_face(level, side).ok()?
        } else {
            level.to_vec()
        };
        texels.extend(rgba.chunks_exact(8).map(|t| {
            let c = |i: usize| half::f16::from_le_bytes([t[i], t[i + 1]]).to_f32();
            [c(0), c(2), c(4)]
        }));
    }
    Some(SkyMap::from_texels(side, texels))
}

fn same_light(have: Option<&EnvironmentMapLight>, wanted: &EnvironmentMapLight) -> bool {
    have.is_some_and(|have| {
        have.diffuse_map == wanted.diffuse_map
            && have.specular_map == wanted.specular_map
            && have.intensity == wanted.intensity
    })
}

/// An uninitialised FP16 cube the compute pass writes.
fn storage_cube(size: u32, label: &'static str) -> Image {
    let mut image = Image::new_uninit(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        },
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage |= TextureUsages::STORAGE_BINDING;
    image.texture_descriptor.label = Some(label);
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    image
}

fn black_cube() -> Image {
    cube_image(1, 1, vec![0; 8 * 6], TextureFormat::Rgba16Float)
}

/// The baked BC6H cube where a build left one, else the source file.
fn load(key: &HdriKey, compressed: bool) -> Result<Image, String> {
    let baked = key.dir.join(pipeline::baked_sky_path(&key.path));
    if let Ok(bytes) = blockloom_core::vfs::read(&baked) {
        let cube = bc6h::read_dds_cube_levels(&bytes)?;
        let first = (0..cube.mips)
            .find(|&mip| cube.level_size(mip) <= key.max_side)
            .unwrap_or(cube.mips - 1);
        let mut texels = Vec::new();
        let mut at = 0;
        for _face in 0..6 {
            for mip in 0..cube.mips {
                let bytes = cube.level_bytes(mip);
                if mip >= first {
                    let level = &cube.blocks[at..at + bytes];
                    if compressed {
                        texels.extend_from_slice(level);
                    } else {
                        texels.extend(bc6h::decode_face(level, cube.level_size(mip))?);
                    }
                }
                at += bytes;
            }
        }
        return Ok(cube_image(
            cube.level_size(first),
            cube.mips - first,
            texels,
            if compressed {
                TextureFormat::Bc6hRgbUfloat
            } else {
                TextureFormat::Rgba16Float
            },
        ));
    }
    source_cube(&key.dir, &key.path, key.bias, key.seam, key.max_side)
}

/// The file itself as an FP16 cube with its whole mip chain.
fn source_cube(
    dir: &Path,
    path: &str,
    bias: f32,
    seam: f32,
    max_side: u32,
) -> Result<Image, String> {
    let mut image = hdr::load_hdr(dir, path)?;
    image.bias(bias);
    image.fix_seam(seam);
    let levels = hdr::HdrCube::from_image(&image, max_side).mip_chain(1);
    let one = half::f16::ONE.to_le_bytes();
    let size = levels[0].size;
    let mut texels = Vec::with_capacity((size * size * 8 * 8) as usize);
    for face in 0..6 {
        for level in &levels {
            for texel in &level.faces[face] {
                for channel in texel {
                    texels.extend_from_slice(&half::f16::from_f32(*channel).to_le_bytes());
                }
                texels.extend_from_slice(&one);
            }
        }
    }
    Ok(cube_image(
        size,
        levels.len() as u32,
        texels,
        TextureFormat::Rgba16Float,
    ))
}

/// A cube from data laid out face by face, each face's mips in turn.
pub(crate) fn cube_image(size: u32, mips: u32, data: Vec<u8>, format: TextureFormat) -> Image {
    let mut image = Image::new_uninit(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        },
        TextureDimension::D2,
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = mips.max(1);
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    image
}

fn extract_sky_views(
    mut commands: Commands,
    mut previous: Local<usize>,
    views: Extract<Query<(RenderEntity, &SkyView)>>,
) {
    let mut values = Vec::with_capacity(*previous);
    for (entity, view) in &views {
        values.push((entity, *view));
    }
    *previous = values.len();
    commands.try_insert_batch(values);
}

#[derive(Resource)]
struct SkyPipelines {
    cube_layout: BindGroupLayoutDescriptor,
    cube: CachedComputePipelineId,
    sampler: Sampler,
}

/// The background pipeline, specialized per view like Bevy's skybox.
#[derive(Resource)]
struct SkyBackground {
    layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
}

#[derive(PartialEq, Eq, Hash, Clone, Copy)]
struct SkyBackgroundKey {
    target_format: TextureFormat,
    samples: u32,
    depth_format: TextureFormat,
}

impl SpecializedRenderPipeline for SkyBackground {
    type Key = SkyBackgroundKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("sky_background".into()),
            layout: vec![self.layout.clone()],
            vertex: VertexState {
                shader: self.shader.clone(),
                entry_point: Some("vertex".into()),
                ..default()
            },
            // Only where nothing was drawn: reverse Z puts the far plane at 0.
            depth_stencil: Some(DepthStencilState {
                format: key.depth_format,
                depth_write_enabled: Some(false),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: StencilState::default(),
                bias: DepthBiasState::default(),
            }),
            multisample: MultisampleState {
                count: key.samples,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                entry_point: Some("fragment".into()),
                targets: vec![Some(ColorTargetState {
                    format: key.target_format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }
    }
}

/// The background's parameters: one entry with the sun and moon, one
/// without, and each view binds the one it wants.
#[derive(Resource, Default)]
struct SkyUniforms {
    buffer: DynamicUniformBuffer<SkyParams>,
    offsets: [u32; 2],
    /// The compute pass's own copy.
    cube: UniformBuffer<SkyParams>,
    /// Stars, aurora and flash, which move every frame.
    space: UniformBuffer<SpaceParams>,
}

fn init_pipelines(
    mut commands: Commands,
    assets: Res<AssetServer>,
    device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
) {
    let cube_layout = BindGroupLayoutDescriptor::new(
        "sky_cube_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer::<SkyParams>(false),
                texture_cube(TextureSampleType::Float { filterable: true }),
                binding_types::sampler(SamplerBindingType::Filtering),
                texture_storage_2d_array(
                    TextureFormat::Rgba16Float,
                    StorageTextureAccess::WriteOnly,
                ),
                texture_storage_2d_array(
                    TextureFormat::Rgba16Float,
                    StorageTextureAccess::WriteOnly,
                ),
            ),
        ),
    );
    let cube = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("sky_cube".into()),
        layout: vec![cube_layout.clone()],
        shader: bevy::asset::load_embedded_asset!(assets.as_ref(), "shaders/sky_cube.wesl"),
        entry_point: Some("write_sky".into()),
        ..default()
    });
    let sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("sky_sampler"),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..default()
    });
    let background = BindGroupLayoutDescriptor::new(
        "sky_background_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<ViewUniform>(true).visibility(ShaderStages::VERTEX_FRAGMENT),
                uniform_buffer::<SkyParams>(true),
                texture_cube(TextureSampleType::Float { filterable: true }),
                texture_cube(TextureSampleType::Float { filterable: true }),
                texture_cube(TextureSampleType::Float { filterable: true }),
                binding_types::sampler(SamplerBindingType::Filtering),
                uniform_buffer::<SpaceParams>(false),
                texture_2d(TextureSampleType::Float { filterable: true }),
            ),
        ),
    );
    commands.insert_resource(SkyPipelines {
        cube_layout,
        cube,
        sampler,
    });
    commands.insert_resource(SkyBackground {
        layout: background,
        shader: bevy::asset::load_embedded_asset!(assets.as_ref(), "shaders/sky_background.wesl"),
    });
}

/// Gives every sky view the background pipeline and bind group, in the
/// components Bevy's opaque pass draws its skybox from.
#[allow(clippy::too_many_arguments)]
fn prepare_sky_views(
    mut commands: Commands,
    sky: Option<Res<SkyRender>>,
    pipelines: Option<Res<SkyPipelines>>,
    background: Option<Res<SkyBackground>>,
    mut specialized: ResMut<SpecializedRenderPipelines<SkyBackground>>,
    pipeline_cache: Res<PipelineCache>,
    view_uniforms: Res<ViewUniforms>,
    images: Res<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut uniforms: ResMut<SkyUniforms>,
    space: Option<Res<SpaceRender>>,
    fallback: Res<FallbackImage>,
    views: Query<(Entity, &SkyView, &ExtractedView, &Msaa)>,
) {
    let ready = (|| {
        let sky = sky.as_ref()?;
        let params = sky.params?;
        let light = images.get(&sky.light)?;
        let source = images.get(&sky.source)?;
        let blurred = sky
            .blurred
            .as_ref()
            .and_then(|blurred| images.get(blurred))
            .unwrap_or(light);
        Some((params, light, source, blurred))
    })();
    let (
        Some((params, light, source, blurred)),
        Some(pipelines),
        Some(background),
        Some(view_binding),
    ) = (
        ready,
        pipelines,
        background,
        view_uniforms.uniforms.binding(),
    )
    else {
        for (entity, ..) in &views {
            commands
                .entity(entity)
                .remove::<(SkyboxPipelineId, SkyboxBindGroup)>();
        }
        return;
    };
    let uniforms = &mut *uniforms;
    uniforms.buffer.clear();
    let with_disks = SkyParams {
        info: params.info | UVec4::new(0, FLAG_DISKS, 0, 0),
        ..params
    };
    uniforms.offsets = [
        uniforms.buffer.push(&params),
        uniforms.buffer.push(&with_disks),
    ];
    uniforms.buffer.write_buffer(&device, &queue);
    let space = space.map(|space| space.clone()).unwrap_or_default();
    uniforms.space.set(space.params);
    uniforms.space.write_buffer(&device, &queue);
    let (Some(sky_binding), Some(space_binding)) =
        (uniforms.buffer.binding(), uniforms.space.binding())
    else {
        return;
    };
    let milky_way = space
        .milky_way
        .as_ref()
        .and_then(|handle| images.get(handle))
        .map_or(&fallback.d2.texture_view, |image| &image.texture_view);
    let bind_group = device.create_bind_group(
        "sky_background",
        &pipeline_cache.get_bind_group_layout(&background.layout),
        &BindGroupEntries::sequential((
            view_binding,
            sky_binding,
            &light.texture_view,
            &source.texture_view,
            &blurred.texture_view,
            &pipelines.sampler,
            space_binding,
            milky_way,
        )),
    );
    for (entity, view, extracted, msaa) in &views {
        let pipeline = specialized.specialize(
            &pipeline_cache,
            &background,
            SkyBackgroundKey {
                target_format: extracted.target_format,
                samples: msaa.samples(),
                depth_format: CORE_3D_DEPTH_FORMAT,
            },
        );
        let offset = uniforms.offsets[view.disks as usize];
        commands.entity(entity).insert((
            SkyboxPipelineId(pipeline),
            SkyboxBindGroup((bind_group.clone(), offset)),
        ));
    }
}

/// Writes the sky into its cubes when the main world has moved it on,
/// ahead of Bevy filtering them.
#[allow(clippy::too_many_arguments)]
fn write_cubes(
    sky: Option<Res<SkyRender>>,
    pipelines: Option<Res<SkyPipelines>>,
    pipeline_cache: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut uniforms: ResMut<SkyUniforms>,
    mut ctx: RenderContext,
) {
    let (Some(sky), Some(pipelines)) = (sky, pipelines) else {
        return;
    };
    let Some(params) = sky.cube else {
        return;
    };
    if sky.written.load(Ordering::Relaxed) == sky.generation {
        return;
    }
    let (Some(pipeline), Some(light), Some(diffuse), Some(source)) = (
        pipeline_cache.get_compute_pipeline(pipelines.cube),
        images.get(&sky.light),
        images.get(&sky.diffuse),
        images.get(&sky.source),
    ) else {
        return;
    };
    uniforms.cube.set(params);
    uniforms.cube.write_buffer(&device, &queue);
    let Some(binding) = uniforms.cube.binding() else {
        return;
    };
    let layers = |image: &GpuImage| {
        image.texture.create_view(&TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array),
            mip_level_count: Some(1),
            ..default()
        })
    };
    let bind_group = device.create_bind_group(
        "sky_cube",
        &pipeline_cache.get_bind_group_layout(&pipelines.cube_layout),
        &BindGroupEntries::sequential((
            binding,
            &source.texture_view,
            &pipelines.sampler,
            &layers(light),
            &layers(diffuse),
        )),
    );
    {
        let diagnostics = ctx.diagnostic_recorder();
        let diagnostics = diagnostics.as_deref();
        let mut pass = ctx
            .command_encoder()
            .begin_compute_pass(&ComputePassDescriptor {
                label: Some("sky_cube"),
                timestamp_writes: None,
            });
        let span = diagnostics.pass_span(&mut pass, "sky_cube");
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        let groups = LIGHT_FACE.div_ceil(8);
        pass.dispatch_workgroups(groups, groups, 6);
        span.end(&mut pass);
    }
    sky.written.store(sky.generation, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::sky::SunMode;

    fn write_panorama(dir: &Path) {
        let (width, height) = (64u32, 32u32);
        let pixels: Vec<image::Rgb<f32>> = (0..width * height)
            .map(|i| image::Rgb([1.0 + (i % width) as f32 / 8.0, 2.0, 0.5]))
            .collect();
        let file = std::fs::File::create(dir.join("assets/sky.hdr")).unwrap();
        image::codecs::hdr::HdrEncoder::new(file)
            .encode(&pixels, width as usize, height as usize)
            .unwrap();
    }

    fn project() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "blockloom-sky-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        write_panorama(&dir);
        dir
    }

    fn key(dir: &Path, bias: f32) -> HdriKey {
        HdriKey {
            dir: dir.to_path_buf(),
            path: "assets/sky.hdr".into(),
            bias,
            seam: 0.0,
            max_side: hdr::HdrCube::MAX_FACE,
        }
    }

    #[test]
    fn a_source_panorama_becomes_an_fp16_cube_with_mips() {
        let dir = project();
        let image = load(&key(&dir, 1.0), true).unwrap();
        assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba16Float);
        assert_eq!(image.texture_descriptor.size.depth_or_array_layers, 6);
        let size = image.texture_descriptor.size.width;
        assert!(size.is_power_of_two());
        assert_eq!(image.texture_descriptor.mip_level_count, size.ilog2() + 1);
        // Every face's whole chain is there.
        let texels: u32 = (0..=size.ilog2()).map(|mip| (size >> mip).pow(2)).sum();
        assert_eq!(
            image.data.as_ref().unwrap().len(),
            (texels * 8 * 6) as usize
        );
        // The bias doubled a green channel of 2.
        let data = image.data.as_ref().unwrap();
        let green = half::f16::from_le_bytes([data[2], data[3]]).to_f32();
        assert_eq!(green, 4.0);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_baked_cube_loads_compressed_or_decoded() {
        let dir = project();
        let image = hdr::load_hdr(&dir, "assets/sky.hdr").unwrap();
        let cube = hdr::HdrCube::from_image(&image, 16);
        let baked = dir.join(pipeline::baked_sky_path("assets/sky.hdr"));
        std::fs::create_dir_all(baked.parent().unwrap()).unwrap();
        std::fs::write(&baked, bc6h::write_dds_cube_levels(&cube.mip_chain(4))).unwrap();

        let compressed = load(&key(&dir, 0.0), true).unwrap();
        assert_eq!(
            compressed.texture_descriptor.format,
            TextureFormat::Bc6hRgbUfloat
        );
        assert_eq!(compressed.texture_descriptor.mip_level_count, 3);
        // A byte a texel: 16x16, 8x8 and 4x4 on each face.
        assert_eq!(compressed.data.as_ref().unwrap().len(), (256 + 64 + 16) * 6);

        let decoded = load(&key(&dir, 0.0), false).unwrap();
        assert_eq!(
            decoded.texture_descriptor.format,
            TextureFormat::Rgba16Float
        );
        assert_eq!(
            decoded.data.as_ref().unwrap().len(),
            (256 + 64 + 16) * 8 * 6
        );
        let mut reduced = key(&dir, 0.0);
        reduced.max_side = 8;
        for compressed in [true, false] {
            let image = load(&reduced, compressed).unwrap();
            assert_eq!(image.texture_descriptor.size.width, 8);
            assert_eq!(image.texture_descriptor.mip_level_count, 2);
            assert_eq!(
                image.data.unwrap().len(),
                (64 + 16) * 6 * if compressed { 1 } else { 8 }
            );
        }
        std::fs::remove_dir_all(dir).ok();
    }

    fn environment(sky: &Sky) -> Environment {
        let mut world = blockloom_core::scene::World {
            sky: sky.clone(),
            ..default()
        };
        world.mode = blockloom_core::scene::Mode::ThreeD;
        let mut env = Environment::from_world(&world);
        env.through_air(sky);
        env
    }

    #[test]
    fn a_flat_sky_or_an_hdri_without_a_file_is_nothing() {
        let sky = Sky::default();
        assert!(SkyParams::resolve(&sky, &environment(&sky), 1).is_none());
        let hdri = Sky {
            kind: SkyKind::Hdri,
            ..default()
        };
        assert!(SkyParams::resolve(&hdri, &environment(&hdri), 1).is_none());
    }

    #[test]
    fn the_physical_sky_follows_the_blended_sun() {
        let mut sky = Sky {
            kind: SkyKind::Physical,
            ..default()
        };
        sky.sun.mode = SunMode::Manual;
        sky.sun.elevation = 30.0;
        sky.exposure = 1.0;
        let env = environment(&sky);
        let params = SkyParams::resolve(&sky, &env, 1).unwrap();
        assert_eq!(params.info.x, KIND_PHYSICAL);
        assert!((params.sun_dir.y - 0.5).abs() < 1e-4);
        assert_eq!(params.scale.x, 2.0);
        // The sky scatters the sun above the air; the light keeps what's left.
        assert!(params.sun.x > env.sun.illuminance * 0.5);
        assert!(env.sun.above_air.z > env.sun.illuminance * env.sun.color.to_linear().blue);
        // The disk is far brighter than the sky's lux spread over the sky.
        assert!(params.sun_disk.x > params.sun.x * 1000.0);
        assert_eq!(params.info.y & FLAG_MOON, 0);
        // Day has no night glow.
        assert_eq!(params.night.x, 0.0);
    }

    #[test]
    fn the_cubes_follow_a_moving_sun_only_when_it_shows() {
        let mut sky = Sky {
            kind: SkyKind::Physical,
            ..default()
        };
        sky.sun.mode = SunMode::Manual;
        let at = |elevation: f32, sky: &mut Sky| {
            sky.sun.elevation = elevation;
            SkyParams::resolve(sky, &environment(sky), 1).unwrap()
        };
        for elevation in [70.0, 30.0, 4.0, -4.0] {
            let was = at(elevation, &mut sky);
            let samples = was.samples();
            assert!(!was.outgrows(&was, &samples));
            // Walk the sun until the cubes are due: nothing sampled may have
            // jumped by more than a hair over the tolerance.
            let mut step = 0;
            let due = loop {
                step += 1;
                let now = at(elevation + step as f32 * 0.005, &mut sky);
                if now.outgrows(&was, &samples) {
                    break now;
                }
                assert!(step < 400, "stuck at {elevation}");
            };
            assert!(
                step > 1 || elevation < 5.0,
                "every step shows at {elevation}"
            );
            for (dir, held) in samples {
                let now = due.radiance(dir);
                let far = (now - held).abs().max_element() / held.max_element().max(1e-9);
                assert!(far < CUBE_TOLERANCE * 4.0, "{far} at {elevation}");
            }
        }
        // Edits always show; the moon's disk isn't in the cubes.
        let was = at(30.0, &mut sky);
        let samples = was.samples();
        let mut dimmed = was;
        dimmed.scale.y *= 0.9;
        assert!(dimmed.outgrows(&was, &samples));
        let mut haze = was;
        haze.mie.x *= 1.01;
        assert!(haze.outgrows(&was, &samples));
        let mut moon = was;
        moon.moon.x += 100.0;
        moon.info.y |= FLAG_MOON;
        assert!(!moon.outgrows(&was, &samples));
    }

    #[test]
    fn night_glows_once_the_sun_is_down() {
        let mut sky = Sky {
            kind: SkyKind::Physical,
            ..default()
        };
        sky.sun.mode = SunMode::Manual;
        sky.sun.elevation = -20.0;
        sky.physical.moon = true;
        let env = environment(&sky);
        let params = SkyParams::resolve(&sky, &env, 1).unwrap();
        assert!(params.night.z > 0.0);
        assert_ne!(params.info.y & FLAG_MOON, 0);
        // And the sun no longer lights the world.
        assert_eq!(env.sun.illuminance, 0.0);
    }

    #[test]
    fn a_gradient_warms_only_with_the_sun_low() {
        let mut sky = Sky {
            kind: SkyKind::Gradient,
            ..default()
        };
        sky.sun.mode = SunMode::Manual;
        let warmth = |elevation: f32, sky: &mut Sky| {
            sky.sun.elevation = elevation;
            SkyParams::resolve(sky, &environment(sky), 1)
                .unwrap()
                .warm
                .w
        };
        assert_eq!(warmth(60.0, &mut sky), 0.0);
        assert!(warmth(3.0, &mut sky) > 0.3);
        assert_eq!(warmth(-30.0, &mut sky), 0.0);
        let params = SkyParams::resolve(&sky, &environment(&sky), 1).unwrap();
        assert_ne!(params.info.y & FLAG_DITHER, 0);
        // Colors are nits: white at 1000 nits is 1000.
        sky.gradient.top = "#FFFFFF".into();
        let params = SkyParams::resolve(&sky, &environment(&sky), 1).unwrap();
        assert!((params.top.x - 1000.0).abs() < 0.5);
    }

    #[test]
    fn the_bounce_probes_see_the_physical_sky_blue_above_the_ground() {
        let mut sky = Sky {
            kind: SkyKind::Physical,
            ..default()
        };
        sky.sun.mode = SunMode::Manual;
        sky.sun.elevation = 50.0;
        let params = SkyParams::resolve(&sky, &environment(&sky), 1).unwrap();
        let map = params.diffuse_map(None, 1.0);
        let at = |d: Vec3| {
            Vec3::from_array(map.lookup(blockloom_core::bounce::Vec3::from_array(d.to_array())))
        };
        let zenith = at(Vec3::Y);
        // A clear sky at midday: a few hundred nits, bluer than red.
        assert!(zenith.z > 50.0 && zenith.z > zenith.x * 1.5, "{zenith}");
        // The CPU port agrees with itself through the map.
        let direct = params.radiance(Vec3::Y) * params.scale.y;
        assert!(
            (zenith - direct).length() < direct.length() * 0.3,
            "{zenith} vs {direct}"
        );
        // Low sky towards the sun is brighter than the zenith away from it.
        let sun = Vec3::from_array(params.sun_dir.truncate().to_array());
        assert!(at(Vec3::new(sun.x, 0.15, sun.z).normalize()).length() > zenith.length());
        // The dimmer and the volumes' reflections scale it.
        let dimmed = params.diffuse_map(None, 0.5);
        let half = dimmed.lookup(blockloom_core::bounce::Vec3::Y);
        assert!((half[2] - zenith.z * 0.5).abs() < 1e-2 * zenith.z);
    }

    #[test]
    fn the_bounce_probes_see_the_gradient_stops() {
        let mut sky = Sky {
            kind: SkyKind::Gradient,
            ..default()
        };
        sky.sun.mode = SunMode::Manual;
        sky.sun.elevation = 60.0;
        sky.gradient.top = "#FFFFFF".into();
        sky.gradient.bottom = "#000000".into();
        let params = SkyParams::resolve(&sky, &environment(&sky), 1).unwrap();
        let map = params.diffuse_map(None, 1.0);
        let top = map.lookup(blockloom_core::bounce::Vec3::Y);
        let bottom = map.lookup(-blockloom_core::bounce::Vec3::Y);
        let want = 1000.0 * params.scale.x * params.scale.y;
        assert!((top[0] - want).abs() < want * 0.02, "{top:?} vs {want}");
        assert!(bottom[0] < want * 0.01, "{bottom:?}");
        // No sky, no light: flat skies leave it to the ambient.
        let flat = Sky {
            kind: SkyKind::Flat,
            ..default()
        };
        assert!(SkyParams::resolve(&flat, &environment(&flat), 1).is_none());
    }

    #[test]
    fn an_hdri_keeps_a_few_texels_for_the_bounce_probes() {
        let dir = project();
        // The source cube: the bias doubled the panorama's green of 2.
        let image = load(&key(&dir, 1.0), false).unwrap();
        let map = hdri_light(&image).unwrap();
        assert!(map.size() <= BOUNCE_SKY_FACE);
        for texel in map.texels() {
            assert!((texel[1] - 4.0).abs() < 0.05, "{texel:?}");
        }
        // A baked BC6H cube reads back the same way.
        let source = hdr::load_hdr(&dir, "assets/sky.hdr").unwrap();
        let cube = hdr::HdrCube::from_image(&source, 16);
        let baked = dir.join(pipeline::baked_sky_path("assets/sky.hdr"));
        std::fs::create_dir_all(baked.parent().unwrap()).unwrap();
        std::fs::write(&baked, bc6h::write_dds_cube_levels(&cube.mip_chain(4))).unwrap();
        let compressed = load(&key(&dir, 0.0), true).unwrap();
        let map = hdri_light(&compressed).unwrap();
        assert_eq!(map.size(), 8);
        for texel in map.texels() {
            assert!((texel[1] - 2.0).abs() < 0.1, "{texel:?}");
        }
        // Read through the sky's tint, brightness and turn.
        let mut sky = Sky {
            kind: SkyKind::Hdri,
            ..default()
        };
        sky.hdri.path = "assets/sky.hdr".into();
        sky.hdri.brightness = 3.0;
        let params = SkyParams::resolve(&sky, &environment(&sky), 1).unwrap();
        let lit = params.diffuse_map(Some(&map), 1.0);
        let green = lit.lookup(blockloom_core::bounce::Vec3::X)[1];
        let want = 2.0 * 3.0 * params.scale.x * params.scale.y;
        assert!((green - want).abs() < want * 0.06, "{green} vs {want}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_hdri_turns_the_world_back_to_look_itself_up() {
        let mut sky = Sky {
            kind: SkyKind::Hdri,
            ..default()
        };
        sky.hdri.path = "assets/sky.hdr".into();
        sky.hdri.rotation = 90.0;
        sky.hdri.blur = 0.5;
        let params = SkyParams::resolve(&sky, &environment(&sky), 5).unwrap();
        assert_eq!(params.info.w, 5);
        let lookup = Mat3::from_cols(
            params.hdri_x.truncate(),
            params.hdri_y.truncate(),
            params.hdri_z.truncate(),
        );
        // Turned a quarter, what was straight ahead in the image is now
        // off to one side.
        let ahead = lookup * Vec3::NEG_Z;
        assert!(ahead.z.abs() < 1e-5 && ahead.x.abs() > 0.99, "{ahead}");
        assert_eq!(params.scale.z, 1.0);
        assert_eq!(params.hdri.w, 4.0);
    }

    #[test]
    fn sky_params_match_the_wesl_layout() {
        let source = blockloom_core::shader_lib::module("sky").unwrap();
        let body = source.split("struct SkyParams {").nth(1).unwrap();
        let body = &body[..body.find("\n}").unwrap()];
        let fields = body.lines().filter(|line| line.contains(": vec4<")).count();
        // Every field is one vec4.
        assert_eq!(SkyParams::min_size().get(), fields as u64 * 16);
        assert_eq!(fields, 22);
    }

    #[test]
    fn the_sky_shaders_compile() {
        blockloom_core::shader_lib::validate(include_str!("shaders/sky_cube.wesl"), &[])
            .unwrap_or_else(|error| panic!("{error}"));
        // Bevy's modules only exist on the GPU side, so stand in for the two
        // things the background takes from them.
        let background = include_str!("shaders/sky_background.wesl")
            .replace("import bevy_render::view::View;", "")
            .replace("import bevy_pbr::render::utils::coords_to_viewport_uv;", "")
            + "struct View { view_from_clip: mat4x4<f32>, world_from_view: mat4x4<f32>, \
               main_pass_viewport: vec4<f32>, exposure: f32 }\n\
               fn coords_to_viewport_uv(p: vec2<f32>, v: vec4<f32>) -> vec2<f32> \
               { return (p - v.xy) / v.zw; }\n";
        blockloom_core::shader_lib::validate(&background, &[])
            .unwrap_or_else(|error| panic!("{error}"));
    }
}
