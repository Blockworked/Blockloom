//! Light on planets: one record of each that the ground, the sea and the
//! air over them read, and the pass that lays the air, the clouds and the
//! stars over the finished picture.
//!
//! While a scene has a planet in it this pass is its whole sky. The
//! engine's own sky, fog and clouds are off then, so there is no second one
//! to fade to on the way up.

use super::draw::{GroundLook, GroundMaterial, SeaLook, SeaMaterial};
use super::{Live, Planets};
use crate::environment::Environment;
use bevy::asset::RenderAssetUsages;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::math::DQuat;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_2d_array, texture_3d, texture_depth_2d,
    texture_depth_2d_multisampled, uniform_buffer,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::storage::ShaderBuffer;
use bevy::render::texture::GpuImage;
use bevy::render::view::{ExtractedView, Msaa, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use blockloom_core::planet::kernel::air::{COLUMNS, Optics, ROWS, Table};
use blockloom_core::planet::kernel::doc;
use blockloom_core::planet::kernel::noise::{share, stir};
use std::sync::{Arc, OnceLock};

/// Most planets one scene draws. `bodies` in `planet_air.wesl`.
pub const MOST: usize = blockloom_core::planet::MOST_IN_SCENE;
/// The sine of half the sun's width, a little more than the real one so it
/// is a disk and not a dot.
const SUN_WIDTH: f32 = 0.0085;
/// The share of sunlight a clear night has, from everything else up there.
const NIGHT: f32 = 0.0016;
/// Drift of waves starts over after this long, when every one of them has
/// gone a whole number of times round the noise.
const WAVES: f64 = 10_000.0;

/// `PlanetBody` in `blockloom::planet`, field for field.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct BodyData {
    pub middle: Vec4,
    pub turn: Vec4,
    pub cloud_turn: Vec4,
    pub sun: Vec4,
    pub light: Vec4,
    pub scatter: Vec4,
    pub haze: Vec4,
    pub air: Vec4,
    pub clouds: Vec4,
    pub cloud_color: Vec4,
    pub sea: Vec4,
    pub shallow: Vec4,
    pub deep: Vec4,
    pub star: Vec4,
    pub before: [Vec4; BEFORE],
}

/// Bodies that may stand before the star of one planet at once.
pub const BEFORE: usize = 3;

/// `Ball` in `planet_air.wesl`, field for field.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct Ball {
    pub at: Vec4,
    pub glow: Vec4,
    pub light: Vec4,
    pub color: Vec4,
}

/// Most bodies without ground that one picture shows, the largest in the sky.
pub const BALLS: usize = 32;

/// What the light of the scene's planets is worked out from.
#[derive(Resource)]
pub struct PlanetLight {
    bodies: Vec<Lit>,
    pub data: [BodyData; MOST],
    buffer: Handle<ShaderBuffer>,
    tables: Handle<Image>,
    noise: Option<Handle<Image>>,
    grounds: Vec<((usize, Option<u8>), Handle<GroundMaterial>)>,
    seas: Vec<(usize, Handle<SeaMaterial>)>,
}

struct Lit {
    body: String,
    made: (Option<doc::Air>, f64),
    table: Arc<Table>,
}

impl FromWorld for PlanetLight {
    fn from_world(world: &mut World) -> Self {
        let buffer = world
            .resource_mut::<Assets<ShaderBuffer>>()
            .add(ShaderBuffer::from(vec![BodyData::default(); MOST]));
        let tables = world.resource_mut::<Assets<Image>>().add(table_image(&[]));
        Self {
            bodies: Vec::new(),
            data: [BodyData::default(); MOST],
            buffer,
            tables,
            noise: None,
            grounds: Vec::new(),
            seas: Vec::new(),
        }
    }
}

impl PlanetLight {
    /// A body's place in the records.
    pub fn slot(&self, body: &str) -> Option<usize> {
        self.bodies.iter().position(|b| b.body == body)
    }

    pub fn ground(
        &self,
        assets: &mut Assets<GroundMaterial>,
        slot: usize,
        level: Option<u8>,
    ) -> Handle<GroundMaterial> {
        let key = (slot, level);
        if let Some((_, handle)) = self.grounds.iter().find(|(k, _)| *k == key) {
            return handle.clone();
        }
        assets.add(self.ground_look(key))
    }

    fn ground_look(&self, (slot, level): (usize, Option<u8>)) -> GroundMaterial {
        let shown = level.map_or(Vec2::ZERO, |l| Vec2::new(1.0, f32::from(l)));
        GroundMaterial {
            base: StandardMaterial {
                opaque_render_method: bevy::material::OpaqueRendererMethod::Forward,
                ..default()
            },
            extension: GroundLook {
                which: Vec4::new(slot as f32, shown.x, shown.y, 0.0),
                bodies: self.buffer.clone(),
                tables: self.tables.clone(),
                noise: self.noise.clone().unwrap_or_default(),
            },
        }
    }

    pub fn sea(&self, assets: &mut Assets<SeaMaterial>, slot: usize) -> Handle<SeaMaterial> {
        if let Some((_, handle)) = self.seas.iter().find(|(k, _)| *k == slot) {
            return handle.clone();
        }
        assets.add(self.sea_look(slot))
    }

    fn sea_look(&self, slot: usize) -> SeaMaterial {
        SeaMaterial {
            base: StandardMaterial {
                alpha_mode: AlphaMode::Premultiplied,
                cull_mode: None,
                double_sided: true,
                ..default()
            },
            extension: SeaLook {
                which: Vec4::new(slot as f32, 0.0, 0.0, 0.0),
                bodies: self.buffer.clone(),
                tables: self.tables.clone(),
                noise: self.noise.clone().unwrap_or_default(),
            },
        }
    }

    /// Light at a place of the scene, for everything that isn't a planet.
    /// None without one.
    pub fn at(
        &self,
        planets: &Planets,
        eye: Vec3,
        scene_sun: Vec3,
        brightness: f32,
    ) -> Option<Shine> {
        let (live, _) = planets
            .nearest(eye)
            .or_else(|| Some((planets.home()?, 0.0)))?;
        let lit = self.bodies.iter().find(|b| b.body == live.body)?;
        let lamp = planets.lamp_at(eye, live, brightness);
        let sun = match &lamp {
            Some(lamp) => lamp.way,
            None => planets.star().unwrap_or(scene_sun),
        };
        let from = eye.as_dvec3() - live.frame.at;
        let far = from.length();
        let up = if far > 1e-3 {
            (from / far).dot(sun.as_dvec3())
        } else {
            1.0
        };
        let height = (far - live.ground.radius()).max(0.0);
        let out = lit
            .made
            .0
            .as_ref()
            .map_or(0.0, |air| (-height / air.thinning).exp());
        let sky = lit.table.sky(up).as_vec3() * (0.12 + 0.88 * out as f32);
        let (gain, share) = lamp.map_or((Vec3::ONE, 1.0), |l| (l.gain, l.share));
        Some(Shine {
            sun,
            left: lit.table.sun(height, up).as_vec3() * gain * share,
            sky: (sky * share + NIGHT) * gain,
        })
    }
}

/// How a place is lit, as shares of the sunlight over the air.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shine {
    pub sun: Vec3,
    pub left: Vec3,
    pub sky: Vec3,
}

impl Shine {
    /// Lays it on everything else in the scene, and turns off whatever
    /// else would be a sky.
    pub fn onto(&self, env: &mut Environment) {
        let color = env.sun.color.to_linear();
        let above = Vec3::new(color.red, color.green, color.blue) * env.sun.illuminance;
        env.sun.direction = self.sun;
        env.sun.above_air = above;
        let hue = |v: Vec3| {
            let peak = v.max_element();
            let c = if peak > 0.0 { v / peak } else { Vec3::ONE };
            (Color::from(LinearRgba::rgb(c.x, c.y, c.z)), peak)
        };
        (env.sun.color, env.sun.illuminance) = hue(above * self.left);
        (env.ambient_color, env.ambient_brightness) = hue(above * self.sky / std::f32::consts::PI);
        env.background = Color::BLACK;
        env.fog_density = 0.0;
        env.volumetric_density = 0.0;
        env.haze = 0.0;
        env.clouds.coverage = 0.0;
    }
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<PlanetLight>()
        .init_resource::<AirRender>()
        .add_systems(
            Update,
            light_up
                .after(super::stand)
                .before(crate::environment::blend_environment),
        )
        .add_systems(
            Update,
            dress_cameras.after(crate::environment::apply_environment),
        );
    crate::materials::embed_planet_shaders(app);
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    app.add_plugins(ExtractResourcePlugin::<AirRender>::default());
    let render = app.get_sub_app_mut(RenderApp).unwrap();
    render
        .init_gpu_resource::<SpecializedRenderPipelines<AirPipeline>>()
        .init_resource::<AirViews>()
        .add_systems(
            RenderStartup,
            init_pipeline.run_if(crate::passes::can_load_depth),
        )
        .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
        .add_systems(
            Core3d,
            draw_air
                .after(Core3dSystems::Prepass)
                .after(Core3dSystems::MainPass)
                .before(crate::fog::FogPass)
                .before(Core3dSystems::EarlyPostProcess)
                .before(Core3dSystems::PostProcess),
        );
}

fn turn(q: DQuat) -> Vec4 {
    Vec4::from(q.as_quat())
}

/// Writes down how each planet is lit now.
#[allow(clippy::too_many_arguments)]
pub(super) fn light_up(
    planets: Res<Planets>,
    environment: Res<Environment>,
    engine: NonSend<crate::engine::Engine>,
    time: Res<Time>,
    mut light: ResMut<PlanetLight>,
    mut images: ResMut<Assets<Image>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut grounds: ResMut<Assets<GroundMaterial>>,
    mut seas: ResMut<Assets<SeaMaterial>>,
    mut air: ResMut<AirRender>,
) {
    let light = &mut *light;
    if planets.all.is_empty() {
        if !light.bodies.is_empty() {
            (light.bodies, light.grounds, light.seas) = default();
            *air = default();
        }
        return;
    }
    let first = light.noise.is_none();
    if first {
        light.noise = Some(images.add(noise_image()));
    }
    let same = light.bodies.len() == planets.all.len().min(MOST)
        && (light.bodies.iter().zip(&planets.all)).all(|(b, p)| {
            b.body == p.body && b.made.0 == p.authored.air && b.made.1 == p.authored.radius
        });
    if !same {
        light.bodies = (planets.all.iter().take(MOST))
            .map(|p| {
                let optics =
                    Optics::new(&p.authored).unwrap_or_else(|| Optics::none(p.authored.radius));
                Lit {
                    body: p.body.clone(),
                    made: (p.authored.air.clone(), p.authored.radius),
                    table: Arc::new(Table::new(&optics)),
                }
            })
            .collect();
        let tables: Vec<&Table> = light.bodies.iter().map(|b| &*b.table).collect();
        // A new image each time: a material holds on to what it was made of.
        light.tables = images.add(table_image(&tables));
        light.grounds.clear();
        light.seas.clear();
    }
    for slot in 0..light.bodies.len() {
        if !light.seas.iter().any(|(k, _)| *k == slot) {
            let sea = seas.add(light.sea_look(slot));
            light.seas.push((slot, sea));
            for level in [None].into_iter().chain((0..=16).map(Some)) {
                let ground = grounds.add(light.ground_look((slot, level)));
                light.grounds.push(((slot, level), ground));
            }
        }
    }
    let color = environment.sun.above_air;
    let color = if color == Vec3::ZERO {
        Vec3::ONE
    } else {
        color
    };
    let brightness = (engine.project.celestial.as_ref()).map_or(1.0, |s| s.brightness);
    // Everybody at one tick sees the clouds and the waves of that tick.
    let now = match planets.sky.epoch() {
        Some(epoch) if engine.running => epoch.seconds(),
        _ => time.elapsed_secs_f64(),
    };
    let mut data = [BodyData::default(); MOST];
    for (slot, live) in planets.all.iter().take(MOST).enumerate() {
        let Some(frame) = planets.seen(&live.body) else {
            continue;
        };
        let sun = planets.star().unwrap_or(environment.sun.direction);
        data[slot] = record(live, slot, &frame, sun, color, now);
        if let Some(lamp) = planets.lamp_of(&live.body, &frame, brightness) {
            lamp.onto(&mut data[slot], color);
        }
    }
    if data != light.data || first {
        light.data = data;
        if let Some(mut buffer) = buffers.get_mut(&light.buffer) {
            *buffer = ShaderBuffer::from(data.to_vec());
        }
    }
    let wanted = AirRender {
        system: planets.system.is_some(),
        turn: planets.stars_turn(),
        balls: planets.balls(color, brightness),
        bodies: data,
        count: light.bodies.len(),
        exposure: crate::fog::exposure_scale(environment.exposure),
        tables: light.tables.clone(),
        noise: light.noise.clone().unwrap_or_default(),
    };
    air.set_if_neq(wanted);
}

fn record(
    live: &Live,
    slot: usize,
    frame: &blockloom_core::planet::kernel::place::Frame,
    sun: Vec3,
    color: Vec3,
    now: f64,
) -> BodyData {
    let planet = &live.authored;
    let radius = planet.radius;
    let optics = Optics::new(planet);
    let has_air = optics.is_some();
    let optics = optics.unwrap_or_else(|| Optics::none(radius));
    let back = frame.turn.inverse();
    let clouds = planet
        .clouds
        .as_ref()
        .filter(|c| c.cover > 0.0 && c.density > 0.0);
    let drift = clouds.map_or(0.0, |c| (c.drift * now).rem_euclid(360.0).to_radians());
    let seed = clouds.map_or(0.0, |c| {
        share(stir(u64::from(c.seed))) * std::f64::consts::TAU
    });
    let sea = planet.sea.as_ref();
    BodyData {
        middle: frame.at.as_vec3().extend(radius as f32),
        turn: turn(back),
        cloud_turn: turn(DQuat::from_rotation_x(seed) * DQuat::from_rotation_y(-drift) * back),
        sun: sun.extend(SUN_WIDTH),
        light: color.extend(NIGHT),
        scatter: Vec3::from_array(optics.scatter.map(|s| s as f32)).extend(optics.thinning as f32),
        haze: Vec4::new(
            optics.haze as f32,
            optics.haze_thinning as f32,
            optics.glow as f32,
            optics.fill as f32,
        ),
        air: Vec4::new(
            optics.top as f32,
            slot as f32,
            f32::from(has_air),
            now.rem_euclid(WAVES) as f32,
        ),
        clouds: clouds.map_or(Vec4::ZERO, |c| {
            Vec4::new(
                (radius + c.low) as f32,
                (radius + c.high) as f32,
                c.cover,
                c.size as f32,
            )
        }),
        cloud_color: clouds.map_or(Vec4::ZERO, |c| Vec3::from(c.color).extend(c.density)),
        sea: sea.map_or(Vec4::ZERO, |s| {
            Vec4::new(
                (radius + s.height) as f32,
                s.clear as f32,
                s.wave_height as f32,
                s.wave_size as f32,
            )
        }),
        shallow: sea.map_or(Vec4::ZERO, |s| Vec3::from(s.shallow).extend(0.0)),
        deep: sea.map_or(Vec4::ZERO, |s| Vec3::from(s.deep).extend(s.foam)),
        ..default()
    }
}

/// Both tables of each body, a layer for each.
fn table_image(tables: &[&Table]) -> Image {
    let mut data = Vec::with_capacity(MOST * COLUMNS * (ROWS + 1) * 8);
    for k in 0..MOST {
        let texels = match tables.get(k) {
            Some(t) => t.sun.iter().chain(&t.sky).copied().collect(),
            None => vec![[0.0; 3]; COLUMNS * (ROWS + 1)],
        };
        for [r, g, b] in texels {
            for v in [r, g, b, 1.0] {
                data.extend(half::f16::from_f32(v).to_le_bytes());
            }
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: COLUMNS as u32,
            height: ROWS as u32 + 1,
            depth_or_array_layers: MOST as u32,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..default()
    });
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::linear());
    image
}

/// Texels along a side of the noise, and its lattice cells, which
/// `blockloom::planet` counts on.
const SIDE: usize = 64;
const CELLS: usize = 8;

/// Noise that repeats without a seam: how high it is, and how it slopes.
fn noise_image() -> Image {
    static MADE: OnceLock<Vec<u8>> = OnceLock::new();
    let data = MADE.get_or_init(|| {
        let rows = bevy::tasks::ComputeTaskPool::get_or_init(Default::default).scope(|s| {
            for z in 0..SIDE {
                s.spawn(async move {
                    (0..SIDE * SIDE)
                        .map(|k| rolling([k % SIDE, k / SIDE, z]))
                        .collect::<Vec<f32>>()
                });
            }
        });
        with_mips(&rows.concat())
    });
    let mut image = Image::new_uninit(
        Extent3d {
            width: SIDE as u32,
            height: SIDE as u32,
            depth_or_array_layers: SIDE as u32,
        },
        TextureDimension::D3,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.data = Some(data.clone());
    image.texture_descriptor.mip_level_count = SIDE.ilog2() + 1;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// Three sizes of gradient noise at a texel, about -1 to 1.
fn rolling(at: [usize; 3]) -> f32 {
    let p = at.map(|c| c as f32 / SIDE as f32);
    let (mut sum, mut part, mut cells) = (0.0, 0.58, CELLS);
    for octave in 0..3u64 {
        let q = p.map(|c| c * cells as f32);
        let low = q.map(|c| c.floor());
        let f: [f32; 3] = std::array::from_fn(|k| q[k] - low[k]);
        let fade = f.map(|t| t * t * t * (t * (t * 6.0 - 15.0) + 10.0));
        let mut v = 0.0;
        for corner in 0..8 {
            let bit = |k: usize| (corner >> k & 1) as f32;
            let cell: [u64; 3] =
                std::array::from_fn(|k| ((low[k] + bit(k)) as usize % cells) as u64);
            let h = stir(octave << 40 | cell[0] << 20 | cell[1] << 10 | cell[2] | 1 << 50);
            let z = share(h) as f32 * 2.0 - 1.0;
            let a = share(stir(h)) as f32 * std::f32::consts::TAU;
            let r = (1.0 - z * z).sqrt();
            let slope = [r * a.cos(), r * a.sin(), z];
            let weight: f32 = (0..3)
                .map(|k| if bit(k) > 0.5 { fade[k] } else { 1.0 - fade[k] })
                .product();
            let rise: f32 = (0..3).map(|k| slope[k] * (f[k] - bit(k))).sum();
            v += weight * rise;
        }
        sum += v * 1.15 * part;
        part *= 0.5;
        cells *= 2;
    }
    sum
}

fn with_mips(heights: &[f32]) -> Vec<u8> {
    let at = |x: usize, y: usize, z: usize| {
        heights[(z % SIDE) * SIDE * SIDE + (y % SIDE) * SIDE + x % SIDE]
    };
    let mut level: Vec<[f32; 4]> = Vec::with_capacity(SIDE * SIDE * SIDE);
    for z in 0..SIDE {
        for y in 0..SIDE {
            for x in 0..SIDE {
                let back = SIDE - 1;
                let d = [
                    at(x + 1, y, z) - at(x + back, y, z),
                    at(x, y + 1, z) - at(x, y + back, z),
                    at(x, y, z + 1) - at(x, y, z + back),
                ];
                let slope = d.map(|d| (d * 1.1 + 0.5).clamp(0.0, 1.0));
                let high = (at(x, y, z) * 0.95 + 0.5).clamp(0.0, 1.0);
                level.push([slope[0], slope[1], slope[2], high]);
            }
        }
    }
    let mut out = Vec::new();
    let mut side = SIDE;
    loop {
        out.extend(level.iter().flatten().map(|v| (v * 255.0 + 0.5) as u8));
        if side == 1 {
            return out;
        }
        let half = side / 2;
        let mut next = Vec::with_capacity(half * half * half);
        for z in 0..half {
            for y in 0..half {
                for x in 0..half {
                    let mut sum = [0.0; 4];
                    for k in 0..8 {
                        let (i, j, l) = (x * 2 + (k & 1), y * 2 + (k >> 1 & 1), z * 2 + (k >> 2));
                        let v = level[(l * side + j) * side + i];
                        for c in 0..4 {
                            sum[c] += v[c] * 0.125;
                        }
                    }
                    next.push(sum);
                }
            }
        }
        (level, side) = (next, half);
    }
}

/// The air pass reads how far everything is, the sea included.
fn dress_cameras(air: Res<AirRender>, mut cameras: Query<&mut Camera3d>) {
    if air.count == 0 {
        return;
    }
    for mut camera in &mut cameras {
        let usages = TextureUsages::from(camera.depth_texture_usages);
        if !usages.contains(TextureUsages::TEXTURE_BINDING) {
            camera.depth_texture_usages = (usages | TextureUsages::TEXTURE_BINDING).into();
        }
    }
}

/// What the pass draws this frame. Nothing with no bodies.
#[derive(Resource, Clone, Default, Debug, PartialEq)]
pub struct AirRender {
    pub bodies: [BodyData; MOST],
    pub count: usize,
    /// A star system's bodies without ground here, and how its sky lies.
    pub system: bool,
    pub balls: Vec<Ball>,
    turn: Vec4,
    exposure: f32,
    tables: Handle<Image>,
    noise: Handle<Image>,
}

impl ExtractResource<RenderApp> for AirRender {
    type Source = AirRender;

    fn extract_resource(source: &Self::Source) -> Self {
        source.clone()
    }
}

/// `AirView` in `planet_air.wesl`, field for field.
#[derive(Clone, Copy, Debug, Default, ShaderType)]
struct AirView {
    eye_from_clip: Mat4,
    eye: Vec4,
    size: Vec4,
    count: UVec4,
    order: UVec4,
    sun: Vec4,
    light: Vec4,
    bodies: [BodyData; MOST],
    turn: Vec4,
    star: Vec4,
    more: Vec4,
    balls: [Ball; BALLS],
}

#[derive(Resource, Default)]
struct AirViews(DynamicUniformBuffer<AirView>);

#[derive(Component)]
struct ViewAir {
    offset: u32,
    pipeline: CachedRenderPipelineId,
    multisampled: bool,
}

#[derive(Resource)]
struct AirPipeline {
    layouts: [BindGroupLayoutDescriptor; 2],
    shader: Handle<Shader>,
    fullscreen: FullscreenShader,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct AirKey {
    format: TextureFormat,
    multisampled: bool,
}

impl SpecializedRenderPipeline for AirPipeline {
    type Key = AirKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        let mut shader_defs = Vec::new();
        if key.multisampled {
            shader_defs.push("MULTISAMPLED".into());
        }
        RenderPipelineDescriptor {
            label: Some("planet_air".into()),
            layout: vec![self.layouts[key.multisampled as usize].clone()],
            vertex: self.fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                shader_defs,
                targets: vec![Some(ColorTargetState {
                    format: key.format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }
    }
}

fn init_pipeline(
    mut commands: Commands,
    assets: Res<AssetServer>,
    fullscreen: Res<FullscreenShader>,
) {
    let layout = |multisampled: bool| {
        let depth = if multisampled {
            texture_depth_2d_multisampled()
        } else {
            texture_depth_2d()
        };
        BindGroupLayoutDescriptor::new(
            "planet_air_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (
                    uniform_buffer::<AirView>(true),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    depth,
                    texture_2d_array(TextureSampleType::Float { filterable: true }),
                    sampler(SamplerBindingType::Filtering),
                    texture_3d(TextureSampleType::Float { filterable: true }),
                    sampler(SamplerBindingType::Filtering),
                ),
            ),
        )
    };
    commands.insert_resource(AirPipeline {
        layouts: [layout(false), layout(true)],
        shader: crate::materials::load_planet_air(&assets),
        fullscreen: fullscreen.clone(),
    });
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn prepare(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    cache: Res<PipelineCache>,
    air: Option<Res<AirRender>>,
    pipeline: Option<Res<AirPipeline>>,
    mut pipelines: ResMut<SpecializedRenderPipelines<AirPipeline>>,
    mut buffer: ResMut<AirViews>,
    views: Query<(Entity, &ExtractedView, Option<&Msaa>, Has<ViewAir>), With<ExtractedCamera>>,
) {
    buffer.0.clear();
    let (Some(air), Some(pipeline)) = (air, pipeline) else {
        return;
    };
    for (entity, view, msaa, had) in &views {
        if air.count == 0 {
            if had {
                commands.entity(entity).remove::<ViewAir>();
            }
            continue;
        }
        let eye = view.world_from_view.translation();
        // Counted from the eye: a pixel's way is told from two spots a hand
        // apart, which single precision blurs kilometres from the origin.
        let clip_from_eye = match view.clip_from_world {
            Some(whole) => whole * Mat4::from_translation(eye),
            None => {
                let mut turned = view.world_from_view.to_matrix();
                turned.w_axis = Vec4::W;
                view.clip_from_view * turned.inverse()
            }
        };
        let size = view.viewport.zw().max(UVec2::ONE).as_vec2();
        let mut order: Vec<u32> = (0..air.count as u32).collect();
        let far = |k: &u32| {
            let body = &air.bodies[*k as usize];
            eye.distance(body.middle.truncate()) - body.middle.w
        };
        order.sort_by(|a, b| far(a).total_cmp(&far(b)));
        order.resize(4, 0);
        // Long ways through the air need more steps than a phone has.
        let (steps, cloud) = (12, 14);
        let first = &air.bodies[0];
        let mut lot = air.balls.clone();
        let away = |b: &Ball| eye.distance(b.at.truncate()) - b.at.w;
        lot.sort_by(|a, b| away(b).total_cmp(&away(a)));
        let mut balls = [Ball::default(); BALLS];
        balls[..lot.len()].copy_from_slice(&lot);
        let near = first.middle.truncate() + first.sun.truncate() * first.star.x;
        let offset = buffer.0.push(&AirView {
            eye_from_clip: clip_from_eye.inverse(),
            eye: eye.extend(air.exposure),
            size: Vec4::new(size.x, size.y, 1.0 / size.x, 1.0 / size.y),
            count: UVec4::new(air.count as u32, steps, cloud, 1 + u32::from(air.system)),
            order: UVec4::from_slice(&order),
            sun: first.sun,
            light: first.light.truncate().extend(STARS),
            bodies: air.bodies,
            turn: if air.system { air.turn } else { Vec4::W },
            star: near.extend(first.star.y),
            more: Vec4::new(
                lot.len() as f32,
                first.star.w.max(f32::from(!air.system)),
                0.0,
                0.0,
            ),
            balls,
        });
        let multisampled = msaa.is_some_and(|msaa| msaa.samples() > 1);
        let id = pipelines.specialize(
            &cache,
            &pipeline,
            AirKey {
                format: view.target_format,
                multisampled,
            },
        );
        commands.entity(entity).insert(ViewAir {
            offset,
            pipeline: id,
            multisampled,
        });
    }
    buffer.0.write_buffer(&device, &queue);
}

/// How bright the stars are, in the picture's own light.
const STARS: f32 = 260.0;

fn draw_air(
    view: ViewQuery<(&ViewTarget, &ViewAir, Option<&ViewDepthStencilTexture>)>,
    pipeline: Option<Res<AirPipeline>>,
    air: Option<Res<AirRender>>,
    buffer: Res<AirViews>,
    cache: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>,
    mut ctx: RenderContext,
) {
    let (target, view_air, depth) = view.into_inner();
    let (Some(shared), Some(air)) = (pipeline, air) else {
        return;
    };
    let depth = depth
        .map(ViewDepthStencilTexture::texture)
        .filter(|texture| texture.usage().contains(TextureUsages::TEXTURE_BINDING))
        .map(|texture| {
            texture.create_view(&TextureViewDescriptor {
                label: Some("planet_air_depth"),
                aspect: TextureAspect::DepthOnly,
                ..default()
            })
        });
    let (Some(pipeline), Some(uniforms), Some(depth), Some(tables), Some(noise)) = (
        cache.get_render_pipeline(view_air.pipeline),
        buffer.0.binding(),
        depth,
        images.get(&air.tables),
        images.get(&air.noise),
    ) else {
        return;
    };
    let device = ctx.render_device().clone();
    let layout = cache.get_bind_group_layout(&shared.layouts[view_air.multisampled as usize]);
    let post = target.post_process_write();
    let group = device.create_bind_group(
        "planet_air",
        &layout,
        &BindGroupEntries::sequential((
            uniforms,
            post.source,
            &depth,
            &tables.texture_view,
            &tables.sampler,
            &noise.texture_view,
            &noise.sampler,
        )),
    );
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("planet_air"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    let span = diagnostics.pass_span(&mut pass, "planet_air");
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &group, &[view_air.offset]);
    pass.draw(0..3, 0..1);
    span.end(&mut pass);
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::shader_lib;

    #[test]
    fn the_air_links_and_validates() {
        let source = include_str!("../shaders/planet_air.wesl");
        for multisampled in [false, true] {
            shader_lib::validate(source, &[("MULTISAMPLED", multisampled)])
                .unwrap_or_else(|error| panic!("{error}"));
        }
    }

    #[test]
    fn the_noise_has_no_seam_and_no_lean() {
        let edge = |k: usize| (rolling([SIDE, k, 3]) - rolling([0, k, 3])).abs();
        assert!((0..SIDE).all(|k| edge(k) < 1e-5));
        let heights: Vec<f32> = (0..SIDE * SIDE * SIDE)
            .step_by(7)
            .map(|k| rolling([k % SIDE, k / SIDE % SIDE, k / SIDE / SIDE]))
            .collect();
        let middle = heights.iter().sum::<f32>() / heights.len() as f32;
        assert!(middle.abs() < 0.02, "{middle}");
        assert!(heights.iter().any(|h| *h > 0.35) && heights.iter().any(|h| *h < -0.35));
    }
}
