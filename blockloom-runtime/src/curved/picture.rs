//! Draws a scene whose whole space curves, from wherever the eye is in it.
//!
//! Every drawn thing gets a picture: the same mesh with a surface whose shader
//! works in the eye's own frame (`shaders/space.wesl`). The thing's ordinary
//! drawing is turned off, since it would be a flat one. The camera itself
//! stands at the middle looking ahead, and everything is brought to it by the
//! one pose the simulation uses, so what is drawn is where it is.

use super::shade::{Bits, Boxed, Kept, MOST_SHADES};
use super::space::{CurvedSpace, SpaceSeen, pose_of, typed};
use crate::batching::{InstanceSlot, InstanceTable, InstancedMaterial};
use crate::engine::{ActorId, Engine, PhysicsPose};
use crate::materials::BoxMaterial;
use crate::world::WorldCamera;
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::light::NotShadowCaster;
use bevy::mesh::{MeshTag, MeshVertexBufferLayoutRef, VertexAttributeValues};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::ShaderRef;
use blockloom_core::components::LightKind;
use blockloom_core::curved::kernel::volume::{Core, Pose, Ray, Shape, V4};
use blockloom_core::curved::space::{SpaceWorld, look_of};
use blockloom_core::scene::Visual;
use std::collections::{HashMap, HashSet};

/// The near end of sight, metres.
const NEAR: f64 = 0.03;
/// Lamps worked out for each point.
const LAMPS: usize = blockloom_core::curved::check::space::MOST_LIGHTS;

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct SpaceMaterial {
    #[uniform(0)]
    surface: SurfaceData,
    #[texture(1)]
    #[sampler(2)]
    color_map: Option<Handle<Image>>,
    #[texture(3)]
    normal_map: Option<Handle<Image>>,
    #[texture(4)]
    feel_map: Option<Handle<Image>>,
    #[texture(5)]
    hollow_map: Option<Handle<Image>>,
    #[texture(6)]
    glow_map: Option<Handle<Image>>,
    #[storage(10, read_only)]
    space: Handle<ShaderBuffer>,
    #[storage(11, read_only)]
    objects: Handle<ShaderBuffer>,
    #[storage(12, read_only)]
    shades: Handle<ShaderBuffer>,
    #[storage(13, read_only)]
    between: Handle<ShaderBuffer>,
}

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
struct SurfaceData {
    color: Vec4,
    emissive: Vec4,
    feel: Vec4,
    maps: Vec4,
    /// For a picture laid on by the metre: repeats a metre each way, and
    /// where it starts.
    lie: Vec4,
    /// Whether it is, and how far it is turned, radians.
    how: Vec4,
}

impl Material for SpaceMaterial {
    fn vertex_shader() -> ShaderRef {
        shader()
    }

    fn fragment_shader() -> ShaderRef {
        shader()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        shader()
    }

    fn enable_shadows() -> bool {
        false
    }

    fn enable_oit() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Sight past the far end of a sphere turns faces inside out.
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

fn shader() -> ShaderRef {
    ShaderRef::Path(
        bevy::asset::AssetPath::from_path_buf(bevy::asset::embedded_path!("../shaders/space.wesl"))
            .with_source("embedded"),
    )
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct LampData {
    at: [f32; 4],
    color: [f32; 4],
    aim: [f32; 4],
    shape: [f32; 4],
    shades: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct SpaceData {
    shape: [f32; 4],
    sight: [f32; 4],
    up: [f32; 4],
    background: [f32; 4],
    ambient: [f32; 4],
    lamps: [LampData; LAMPS],
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct ObjectData {
    place: [[f32; 4]; 4],
    own: [[f32; 4]; 4],
    tint: [f32; 4],
    uv: [f32; 4],
    half: [f32; 4],
    kind: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct ShadeData {
    place: [[f32; 4]; 4],
    half: [f32; 4],
}

/// For one picture and each lamp, the shades that can come between.
type Rows = [Bits; LAMPS];

/// Where the eye is, as the last picture had it.
#[derive(Resource, Clone, Copy)]
pub struct SpaceEye {
    pub pose: Pose,
}

impl Default for SpaceEye {
    fn default() -> Self {
        Self { pose: Pose::MIDDLE }
    }
}

/// A drawn part of an actor, whose own flat drawing is off.
#[derive(Component)]
pub(crate) struct Pictured {
    mesh: AssetId<Mesh>,
    pictures: [Option<Entity>; 2],
    actor: String,
}

/// One sight of a part: the near way, or past the far end of a sphere.
#[derive(Component)]
pub(crate) struct Picture {
    of: Entity,
    far: bool,
    slot: u32,
    metric: bool,
}

/// The buffers all pictures share, and which surface stands in for which.
#[derive(Resource, Default)]
pub struct SpaceArt {
    buffers: Option<[Handle<ShaderBuffer>; 4]>,
    sizes: [usize; 2],
    made: HashMap<bevy::asset::UntypedAssetId, Handle<SpaceMaterial>>,
    white: Option<Handle<Image>>,
    kept: Kept,
    /// What the last frame cost, for anyone who measures.
    pub counts: Counts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    pub pictures: usize,
    pub lamps: usize,
    pub shades: usize,
    /// Solids asked about for a thing and a lamp, all of them together.
    pub asked: usize,
    /// Things and lamps worked out anew.
    pub fresh: usize,
}

pub(super) fn register(app: &mut App) {
    use bevy::camera::visibility::VisibilitySystems;
    use bevy::transform::TransformSystems;
    bevy::asset::embedded_asset!(app, "../shaders/space.wesl");
    app.add_plugins(MaterialPlugin::<SpaceMaterial>::default())
        .init_resource::<SpaceEye>()
        .init_resource::<SpaceArt>()
        .add_systems(
            Update,
            (
                depth_first,
                follow,
                adopt.after(crate::dim3::realize_looks),
                refresh,
                shrink,
            )
                .chain()
                .after(crate::world::interpolate_poses)
                .run_if(super::space::is_space),
        )
        .add_systems(
            PostUpdate,
            draw.after(TransformSystems::Propagate)
                .before(VisibilitySystems::CalculateBounds)
                .before(VisibilitySystems::UpdateFrusta)
                .before(VisibilitySystems::CheckVisibility)
                .run_if(super::space::is_space),
        )
        .add_systems(Update, clear.run_if(not(super::space::is_space)));
}

/// What shows is lit by many lamps, each with its shadows: depth goes first, so
/// that nothing hidden is.
fn depth_first(
    mut commands: Commands,
    cameras: Query<Entity, (With<WorldCamera>, Without<DepthPrepass>)>,
) {
    for camera in &cameras {
        commands.entity(camera).insert(DepthPrepass);
    }
}

/// Ends the pictures of a scene that isn't in space any more.
fn clear(
    mut commands: Commands,
    pictures: Query<Entity, With<Picture>>,
    mut art: ResMut<SpaceArt>,
) {
    for picture in &pictures {
        commands.entity(picture).despawn();
    }
    if !art.made.is_empty() {
        art.made.clear();
    }
}

/// Keeps this world's own copy of the space where the last step left it, so
/// that pointing and measuring here see what is drawn.
fn follow(
    engine: NonSend<Engine>,
    mut space: ResMut<CurvedSpace>,
    seen: Res<SpaceSeen>,
    places: Query<(&ActorId, &PhysicsPose), Changed<PhysicsPose>>,
) {
    if engine.authority && engine.running {
        return;
    }
    let Some(space) = space.bypass_change_detection().0.as_mut() else {
        return;
    };
    for (id, at) in &places {
        let pose = pose_of(space, &at.0);
        space.put(&id.0, pose, false);
    }
    if engine.running
        && let Some(now) = &seen.now
    {
        for (id, pose) in &now.poses {
            space.put(id, *pose, false);
        }
    }
}

fn buffers(art: &mut SpaceArt, all: &mut Assets<ShaderBuffer>) -> [Handle<ShaderBuffer>; 4] {
    art.buffers
        .get_or_insert_with(|| {
            art.sizes = [256, 64];
            [
                all.add(buffer(&[SpaceData::default()], 1)),
                all.add(buffer::<ObjectData>(&[], 256)),
                all.add(buffer::<ShadeData>(&[], 64)),
                all.add(buffer::<Rows>(&[], 256)),
            ]
        })
        .clone()
}

fn buffer<T: bytemuck::Pod + Default>(data: &[T], room: usize) -> ShaderBuffer {
    let mut all = data.to_vec();
    all.resize(room, T::default());
    ShaderBuffer::new(
        bytemuck::cast_slice::<T, u8>(&all).to_vec(),
        RenderAssetUsages::default(),
    )
}

/// What a boxed surface keeps by the side of its base, put back on it, and
/// how it lies.
fn unboxed(boxed: &BoxMaterial) -> (StandardMaterial, [Vec4; 2]) {
    let (mut base, more) = (boxed.base.clone(), &boxed.extension);
    for (to, from) in [
        (&mut base.base_color_texture, &more.albedo),
        (&mut base.normal_map_texture, &more.normal),
        (&mut base.metallic_roughness_texture, &more.roughness),
    ] {
        if from.is_some() {
            to.clone_from(from);
        }
    }
    let [x, y, u, v] = more.scale_offset.to_array();
    let each = more.options.y;
    let by = if each > 0.0 { each } else { 1.0 };
    let lie = Vec4::new(x * by, y * by, u, v);
    let on = f32::from(u8::from(each > 0.0));
    (base, [lie, Vec4::new(on, more.options.x, 0.0, 0.0)])
}

/// A surface with nothing special about how its pictures lie.
const PLAIN: [Vec4; 2] = [Vec4::new(1.0, 1.0, 0.0, 0.0), Vec4::ZERO];

/// The surface to draw one with, from the one it has.
fn stand_in(
    base: &StandardMaterial,
    [lie, how]: [Vec4; 2],
    buffers: &[Handle<ShaderBuffer>; 4],
    white: &Handle<Image>,
) -> SpaceMaterial {
    let is = |map: &Option<Handle<Image>>| f32::from(u8::from(map.is_some()));
    let or = |map: &Option<Handle<Image>>| Some(map.clone().unwrap_or_else(|| white.clone()));
    SpaceMaterial {
        surface: SurfaceData {
            color: base.base_color.to_linear().to_vec4(),
            emissive: base.emissive.to_vec4(),
            feel: Vec4::new(
                base.perceptual_roughness,
                base.metallic,
                base.reflectance,
                1.0,
            ),
            maps: Vec4::new(
                is(&base.normal_map_texture),
                is(&base.metallic_roughness_texture),
                is(&base.occlusion_texture),
                is(&base.emissive_texture),
            ),
            lie,
            how,
        },
        color_map: or(&base.base_color_texture),
        normal_map: or(&base.normal_map_texture),
        feel_map: or(&base.metallic_roughness_texture),
        hollow_map: or(&base.occlusion_texture),
        glow_map: or(&base.emissive_texture),
        space: buffers[0].clone(),
        objects: buffers[1].clone(),
        shades: buffers[2].clone(),
        between: buffers[3].clone(),
    }
}

type Drawn<'a> = (
    Entity,
    &'a Mesh3d,
    Option<&'a MeshMaterial3d<InstancedMaterial>>,
    Option<&'a MeshMaterial3d<BoxMaterial>>,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a ActorId>,
    Option<&'a mut Pictured>,
);
type Redrawn = (
    Without<Picture>,
    Or<(
        Changed<Mesh3d>,
        Changed<MeshMaterial3d<InstancedMaterial>>,
        Changed<MeshMaterial3d<BoxMaterial>>,
        Changed<MeshMaterial3d<StandardMaterial>>,
    )>,
);

/// Gives each drawn part its pictures, and takes its flat drawing away.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn adopt(
    mut commands: Commands,
    space: Res<CurvedSpace>,
    mut art: ResMut<SpaceArt>,
    mut all: ResMut<Assets<ShaderBuffer>>,
    mut images: ResMut<Assets<Image>>,
    mut made: ResMut<Assets<SpaceMaterial>>,
    (instanced, boxed, plain): (
        Res<Assets<InstancedMaterial>>,
        Res<Assets<BoxMaterial>>,
        Res<Assets<StandardMaterial>>,
    ),
    meshes: Res<Assets<Mesh>>,
    mut drawn: Query<Drawn, Redrawn>,
    above: Query<(&ChildOf, Option<&ActorId>)>,
    actors: Query<&ActorId>,
    engine: NonSend<Engine>,
) {
    let Some(space) = space.get() else {
        return;
    };
    let art = &mut *art;
    let shared = buffers(art, &mut all);
    let white = art
        .white
        .get_or_insert_with(|| images.add(Image::default()))
        .clone();
    for (entity, mesh, a, b, c, id, pictured) in &mut drawn {
        let (key, base) = match (a, b, c) {
            (Some(m), ..) => (
                m.0.id().untyped(),
                instanced.get(&m.0).map(|m| (m.base.clone(), PLAIN)),
            ),
            (_, Some(m), _) => (m.0.id().untyped(), boxed.get(&m.0).map(unboxed)),
            (.., Some(m)) => (
                m.0.id().untyped(),
                plain.get(&m.0).map(|m| (m.clone(), PLAIN)),
            ),
            _ => continue,
        };
        let Some((base, lies)) = base else {
            continue;
        };
        // A model's parts hang somewhere under their actor.
        let owner = id.map(|id| id.0.clone()).or_else(|| {
            let mut at = entity;
            while let Ok((up, _)) = above.get(at) {
                at = up.parent();
                if let Ok(id) = actors.get(at) {
                    return Some(id.0.clone());
                }
            }
            None
        });
        let Some(actor) = owner else {
            continue;
        };
        let surface = art
            .made
            .entry(key)
            .or_insert_with(|| made.add(stand_in(&base, lies, &shared, &white)))
            .clone();
        if let Some(mut pictured) = pictured {
            pictured.mesh = mesh.0.id();
            for picture in pictured.pictures.into_iter().flatten() {
                commands
                    .entity(picture)
                    .insert((Mesh3d(mesh.0.clone()), MeshMaterial3d(surface.clone())));
            }
            continue;
        }
        let metric = (engine.actor(&actor))
            .and_then(|a| a.visual())
            .is_some_and(|v| by_the_metre(v, meshes.get(&mesh.0)));
        let sights = if space.geometry.passes() > 1 { 2 } else { 1 };
        let mut pictures = [None; 2];
        for (i, slot) in pictures.iter_mut().enumerate().take(sights) {
            let picture = commands
                .spawn((
                    Mesh3d(mesh.0.clone()),
                    MeshMaterial3d(surface.clone()),
                    Transform::IDENTITY,
                    Visibility::Hidden,
                    NoFrustumCulling,
                    NotShadowCaster,
                    MeshTag::new(0),
                    Picture {
                        of: entity,
                        far: i == 1,
                        slot: 0,
                        metric,
                    },
                ))
                .id();
            *slot = Some(picture);
        }
        let mut e = commands.entity(entity);
        e.insert((
            Pictured {
                mesh: mesh.0.id(),
                pictures,
                actor,
            },
            RenderLayers::none(),
        ));
        e.remove::<(crate::culling::LodGroup, crate::culling::Occluder)>();
    }
}

/// Whether a stock box's texture is laid out by the metre rather than once
/// over each face.
fn by_the_metre(visual: &Visual, mesh: Option<&Mesh>) -> bool {
    let size = match visual {
        Visual::Cuboid { size, .. } => *size,
        Visual::Plane { size, .. } => [size[0], crate::dim3::PLANE_THICKNESS, size[1]],
        _ => return false,
    };
    let Some(VertexAttributeValues::Float32x2(uv)) =
        mesh.and_then(|m| m.attribute(Mesh::ATTRIBUTE_UV_0))
    else {
        return false;
    };
    let most = uv.iter().fold(0.0f32, |a, uv| a.max(uv[0]).max(uv[1]));
    let longest = size[0].max(size[1]).max(size[2]);
    (most - longest).abs() < 1e-3 && (most - 1.0).abs() > 1e-3
}

/// A surface that changed, or whose picture came in, changes its stand-in.
fn refresh(
    art: Res<SpaceArt>,
    mut made: ResMut<Assets<SpaceMaterial>>,
    (instanced, boxed, plain): (
        Res<Assets<InstancedMaterial>>,
        Res<Assets<BoxMaterial>>,
        Res<Assets<StandardMaterial>>,
    ),
    mut events: (
        MessageReader<AssetEvent<InstancedMaterial>>,
        MessageReader<AssetEvent<BoxMaterial>>,
        MessageReader<AssetEvent<StandardMaterial>>,
    ),
) {
    let (Some(buffers), Some(white)) = (&art.buffers, &art.white) else {
        return;
    };
    let mut changed: Vec<(bevy::asset::UntypedAssetId, (StandardMaterial, [Vec4; 2]))> = Vec::new();
    for event in events.0.read() {
        if let AssetEvent::Modified { id } = event
            && let Some(m) = instanced.get(*id)
        {
            changed.push((id.untyped(), (m.base.clone(), PLAIN)));
        }
    }
    for event in events.1.read() {
        if let AssetEvent::Modified { id } = event
            && let Some(m) = boxed.get(*id)
        {
            changed.push((id.untyped(), unboxed(m)));
        }
    }
    for event in events.2.read() {
        if let AssetEvent::Modified { id } = event
            && let Some(m) = plain.get(*id)
        {
            changed.push((id.untyped(), (m.clone(), PLAIN)));
        }
    }
    for (id, (base, lies)) in changed {
        if let Some(handle) = art.made.get(&id)
            && let Some(mut it) = made.get_mut(handle)
        {
            *it = stand_in(&base, lies, buffers, white);
        }
    }
}

/// Gives the pictures on surfaces their smaller copies. A curved hall shows its
/// far end for a long way, and there a full one would shimmer.
fn shrink(
    mut made: ResMut<Assets<SpaceMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut events: MessageReader<AssetEvent<Image>>,
    mut done: Local<HashSet<AssetId<Image>>>,
) {
    for event in events.read() {
        if let AssetEvent::Modified { id } | AssetEvent::Removed { id } = event {
            done.remove(id);
        }
    }
    let mut any = false;
    for (_, surface) in made.iter() {
        for map in [
            &surface.color_map,
            &surface.normal_map,
            &surface.feel_map,
            &surface.hollow_map,
            &surface.glow_map,
        ]
        .into_iter()
        .flatten()
        {
            if done.contains(&map.id()) || images.get(map).is_none() {
                continue;
            }
            done.insert(map.id());
            if images.get(map).is_some_and(can_shrink)
                && let Some(mut image) = images.get_mut(map)
            {
                smaller(&mut image);
                any = true;
            }
        }
    }
    if !any {
        return;
    }
    // A surface keeps the picture it was bound with until it changes itself.
    let all: Vec<_> = made.ids().collect();
    for id in all {
        let _ = made.get_mut(id);
    }
}

fn can_shrink(image: &Image) -> bool {
    use bevy::render::render_resource::TextureFormat::{Rgba8Unorm, Rgba8UnormSrgb};
    let it = &image.texture_descriptor;
    it.mip_level_count == 1
        && it.size.depth_or_array_layers == 1
        && it.size.width.max(it.size.height) > 1
        && matches!(it.format, Rgba8Unorm | Rgba8UnormSrgb)
        && (image.data.as_ref())
            .is_some_and(|d| d.len() == (it.size.width * it.size.height * 4) as usize)
}

/// Each half as wide as the one before, down to one dot, averaged as light is.
fn smaller(image: &mut Image) {
    let srgb = image.texture_descriptor.format.is_srgb();
    let light = |v: u8| {
        let v = f32::from(v) / 255.0;
        if srgb { v.powf(2.2) } else { v }
    };
    let byte = |v: f32| {
        let v = if srgb { v.powf(1.0 / 2.2) } else { v };
        (v * 255.0).round().clamp(0.0, 255.0) as u8
    };
    let size = image.texture_descriptor.size;
    let (mut wide, mut high) = (size.width as usize, size.height as usize);
    let Some(data) = &mut image.data else {
        return;
    };
    let (mut start, mut count) = (0, 1);
    while wide > 1 || high > 1 {
        let (w, h) = ((wide / 2).max(1), (high / 2).max(1));
        let mut next = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let dot = |dx: usize, dy: usize| {
                        let (x, y) = ((x * 2 + dx).min(wide - 1), (y * 2 + dy).min(high - 1));
                        let v = data[start + (y * wide + x) * 4 + c];
                        if c == 3 {
                            f32::from(v) / 255.0
                        } else {
                            light(v)
                        }
                    };
                    let mean = (dot(0, 0) + dot(1, 0) + dot(0, 1) + dot(1, 1)) / 4.0;
                    next.push(if c == 3 {
                        (mean * 255.0).round() as u8
                    } else {
                        byte(mean)
                    });
                }
            }
        }
        start = data.len();
        data.extend(next);
        (wide, high, count) = (w, h, count + 1);
    }
    image.texture_descriptor.mip_level_count = count;
}

fn small(v: V4) -> [f32; 4] {
    v.map(|v| v as f32)
}

fn matrix(pose: &Pose) -> [[f32; 4]; 4] {
    pose.0.map(small)
}

/// The eye of this frame: a player's between its last two steps, the editor's,
/// or the scene's own camera.
pub(crate) fn eye_of(
    engine: &Engine,
    editor: Option<&crate::edit::SceneEditor>,
    world: &SpaceWorld,
    seen: &SpaceSeen,
    share: f64,
) -> Pose {
    let space = world.space();
    if let Some(editor) = editor.filter(|e| crate::edit::editing(engine, e))
        && let Some(eye) = editor.space_eye()
    {
        return eye;
    }
    if engine.running
        && let Some(now) = &seen.now
        && let Some((who, pose)) = &now.view
    {
        if let Some(before) = seen.before.as_ref().filter(|b| b.cuts == now.cuts)
            && let Some((was, from)) = &before.view
            && was == who
        {
            return space.between(from, pose, share);
        }
        return *pose;
    }
    if let Some(eye) = (world.movers().iter())
        .find(|(_, m)| m.spec.camera)
        .and_then(|(id, _)| world.view(id))
    {
        return eye;
    }
    super::studio::looking(
        world,
        engine.project.world.camera.position,
        engine.project.world.camera.look_at,
    )
}

/// Works out the whole picture for this frame's eye.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw(
    engine: NonSend<Engine>,
    editor: Option<Res<crate::edit::SceneEditor>>,
    space: Res<CurvedSpace>,
    seen: Res<SpaceSeen>,
    (time, fixed): (Res<Time<Real>>, Res<Time<Fixed>>),
    mut eye: ResMut<SpaceEye>,
    mut art: ResMut<SpaceArt>,
    mut all: ResMut<Assets<ShaderBuffer>>,
    mut made: ResMut<Assets<SpaceMaterial>>,
    environment: Res<crate::environment::Environment>,
    table: Option<Res<InstanceTable>>,
    mut cameras: Query<(&mut Transform, &mut GlobalTransform), With<WorldCamera>>,
    mut pictures: Query<(&mut Picture, &mut MeshTag, &mut Visibility)>,
    parts: Query<
        (
            &Pictured,
            Option<&ActorId>,
            &Transform,
            Option<&InstanceSlot>,
            &InheritedVisibility,
        ),
        (Without<Picture>, Without<WorldCamera>),
    >,
    actors: Query<
        (
            &ActorId,
            &Transform,
            Option<&PhysicsPose>,
            &InheritedVisibility,
            Option<&crate::lights::Lit>,
        ),
        (Without<Picture>, Without<WorldCamera>),
    >,
    above: Query<(&ChildOf, &Transform), Without<WorldCamera>>,
) {
    let Some(world) = space.get() else {
        return;
    };
    let space = world.space();
    let share = if engine.running && !engine.paused {
        f64::from(fixed.overstep_fraction())
    } else {
        1.0
    };
    let pose = eye_of(&engine, editor.as_deref(), world, &seen, share);
    eye.pose = pose;
    // The camera stands at the middle of its own frame, and its Transform says
    // where that is.
    for (mut at, mut global) in &mut cameras {
        let (to, turn) = typed(world, &pose);
        let now = Transform::from_translation(to).with_rotation(turn);
        at.set_if_neq(now);
        *global = GlobalTransform::IDENTITY;
    }
    let to_eye = space.back(&pose);

    // Everyone, where this frame has them.
    struct Spot {
        on: Pose,
        scale: Vec3,
        look: Option<Shape>,
        hides: bool,
        number: u32,
        still: bool,
    }
    let art = &mut *art;
    art.kept.now = time.elapsed_secs_f64();
    let mut spots: HashMap<&str, Spot> = HashMap::new();
    let own = (engine.running && seen.now.is_some())
        .then(|| seen.now.as_ref()?.view.as_ref())
        .flatten()
        .map(|(id, _)| id.as_str())
        .filter(|id| (world.movers().get(*id)).is_some_and(|m| m.spec.boom <= 0.0));
    for (id, at, settled, visible, _) in &actors {
        let at = settled.map_or(*at, |p| p.0);
        let on = match seen.now.as_ref().filter(|_| engine.running) {
            Some(now) if now.poses.contains_key(&id.0) => {
                let end = now.poses[&id.0];
                match (seen.before.as_ref())
                    .filter(|b| b.cuts == now.cuts)
                    .and_then(|b| b.poses.get(&id.0))
                {
                    Some(from) if from != &end => space.between(from, &end, share),
                    _ => end,
                }
            }
            _ => pose_of(world, &at),
        };
        let look = (engine.actor(&id.0)).and_then(|a| look_of(a.visual(), at.scale.to_array()));
        let hides = visible.get() && own != Some(id.0.as_str());
        let (number, still) = art.kept.stand(&id.0, &on, look);
        spots.insert(
            &id.0,
            Spot {
                on,
                scale: at.scale,
                look,
                hides,
                number,
                still,
            },
        );
    }

    let reach = f64::from(world.geometry.sight);
    let mut objects: Vec<ObjectData> = Vec::new();
    let mut lit_up: Vec<(u32, bool)> = Vec::new();
    for (mut picture, mut tag, mut visibility) in &mut pictures {
        let hide = |v: &mut Mut<Visibility>| {
            v.set_if_neq(Visibility::Hidden);
        };
        let Ok((part, is_actor, at, slot, shown)) = parts.get(picture.of) else {
            hide(&mut visibility);
            continue;
        };
        let Some(spot) = spots.get(part.actor.as_str()) else {
            hide(&mut visibility);
            continue;
        };
        if !shown.get() || own == Some(part.actor.as_str()) {
            hide(&mut visibility);
            continue;
        }
        let here = space.times(&to_eye, &spot.on);
        let size = spot.look.map_or(1.0, |l| l.reach(space));
        let far = space.log(here.at()).distance;
        let gone = if picture.far {
            2.0 * space.half_turn() - far - size > reach
        } else {
            far - size > reach
        };
        if gone {
            hide(&mut visibility);
            continue;
        }
        let record = slot
            .and_then(|s| table.as_ref()?.record(s.0))
            .unwrap_or(crate::batching::InstanceRecord::IDENTITY);
        // A model's part is laid out flat about its actor's middle first.
        let (kind, half, mine) = if is_actor.is_some() {
            let (kind, half) = match spot.look.map(|l| (l.core, l.skin)) {
                Some((Core::Block(h), _)) => (0.0, [h[0], h[1], h[2], 0.0]),
                Some((Core::Line(h), skin)) => (1.0, [skin, h, skin, 0.0]),
                Some((Core::Point, skin)) => (1.0, [skin, 0.0, skin, 0.0]),
                None => (2.0, [0.0; 4]),
            };
            (kind, half, Mat4::from_scale(spot.scale))
        } else {
            let mut own = at.to_matrix();
            let mut of = picture.of;
            while let Ok((up, _)) = above.get(of) {
                of = up.parent();
                if actors.contains(of) {
                    break;
                }
                if let Ok((_, at)) = above.get(of) {
                    own = at.to_matrix() * own;
                }
            }
            (2.0, [0.0; 4], Mat4::from_scale(spot.scale) * own)
        };
        let index = objects.len() as u32;
        lit_up.push((spot.number, spot.still && is_actor.is_some()));
        objects.push(ObjectData {
            place: matrix(&here),
            own: mine.to_cols_array_2d(),
            tint: record.tint.to_array(),
            uv: record.uv.to_array(),
            half: half.map(|v| v as f32),
            kind: [
                kind,
                f32::from(u8::from(picture.metric)),
                if picture.far { -1.0 } else { 1.0 },
                record.options.x,
            ],
        });
        if picture.slot != index || tag.value != index {
            picture.slot = index;
            *tag = MeshTag::new(index);
        }
        visibility.set_if_neq(Visibility::Visible);
    }

    let (k, radius) = (space.sign(), space.radius());
    let near = NEAR / radius;
    let linear = |c: Color| c.to_linear().to_f32_array();
    let mut data = SpaceData {
        shape: [k as f32, radius as f32, near as f32, near as f32],
        background: linear(environment.background),
        ..SpaceData::default()
    };
    let up = space.back(&pose).of([0.0, 1.0, 0.0, 0.0]);
    data.up = small(if k == 0.0 {
        [up[0], up[1], up[2], 0.0]
    } else {
        up
    });
    let mut ambient = linear(environment.ambient_color).map(|v| v * environment.ambient_brightness);
    ambient[3] = 1.0;
    data.ambient = ambient;

    // Lamps, with where each is in the scene's own frame.
    struct Lamp {
        strong: f64,
        data: LampData,
        number: u32,
        at: V4,
        range: f64,
        throws: bool,
    }
    let mut lamps: Vec<Lamp> = Vec::new();
    let sun = &environment.sun;
    if sun.illuminance > 0.0 && k <= 0.0 {
        let d = sun.direction.to_array().map(f64::from);
        let w = if k < 0.0 { 1.0 } else { 0.0 };
        let at = [d[0], d[1], d[2], w];
        let c = linear(sun.color);
        // Anything between a spot and a sun is on a way with no end, so the
        // mix of its two ends holds here too.
        let strong = sun.illuminance;
        lamps.push(Lamp {
            strong: f64::INFINITY,
            data: LampData {
                at: small(to_eye.of(at)),
                color: [c[0] * strong, c[1] * strong, c[2] * strong, f32::MAX],
                shape: [2.0, 0.0, 0.0, 0.0],
                ..LampData::default()
            },
            number: 0,
            at,
            range: f64::INFINITY,
            throws: true,
        });
    }
    for (id, _, _, visible, lit) in &actors {
        let (Some(lit), Some(spot)) = (lit.filter(|_| visible.get()), spots.get(id.0.as_str()))
        else {
            continue;
        };
        let spec = &lit.spec;
        let on = space.times(&to_eye, &spot.on);
        let at = on.at();
        let range = f64::from(spec.range);
        let far = space.log(at).distance;
        if far - range > reach {
            continue;
        }
        let c = linear(crate::world::parse_color(&spec.color));
        let strong = spec.intensity / (4.0 * std::f32::consts::PI);
        let spot_light = spec.kind == LightKind::Spot;
        let (inner, outer) = (
            spec.inner_angle.to_radians().cos(),
            spec.outer_angle.to_radians().cos(),
        );
        lamps.push(Lamp {
            strong: f64::from(strong) / (far - range).max(0.3).powi(2),
            data: LampData {
                at: small(at),
                color: [c[0] * strong, c[1] * strong, c[2] * strong, spec.range],
                aim: small(on.along([0.0, 0.0, -1.0])),
                shape: [
                    f32::from(u8::from(spot_light)),
                    outer,
                    1.0 / (inner - outer).max(1e-3),
                    spec.radius,
                ],
                shades: [0; 4],
            },
            number: spot.number,
            at: spot.on.at(),
            range,
            throws: spec.shadows,
        });
    }
    lamps.sort_by(|a, b| b.strong.total_cmp(&a.strong));
    lamps.truncate(LAMPS);

    // What throws shadows, for each lamp that does.
    let mut shades: Vec<ShadeData> = Vec::new();
    for (to, lamp) in data.lamps.iter_mut().zip(&mut lamps) {
        *to = lamp.data;
        if !lamp.throws {
            continue;
        }
        let mut near: Vec<(f64, &Spot, Shape)> = Vec::new();
        for spot in spots.values() {
            let Some(look) = (spot.look).filter(|_| spot.hides && spot.number != lamp.number)
            else {
                continue;
            };
            let apart = if lamp.range.is_infinite() {
                0.0
            } else {
                space.distance(spot.on.at(), lamp.at) - look.reach(space)
            };
            if apart <= lamp.range {
                near.push((apart, spot, look));
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.number.cmp(&b.1.number)));
        near.truncate(MOST_SHADES);
        to.shades = [shades.len() as u32, near.len() as u32, 0, 0];
        let solids = near.iter().map(|n| (n.1.number, n.1.still)).collect();
        (art.kept).lamp(lamp.number, lamp.at, lamp.range, solids);
        shades.extend(near.iter().map(|(_, spot, look)| {
            let half = match look.core {
                Core::Block(h) => {
                    let t = h.map(|h| space.tn(h / radius) as f32);
                    [t[0], t[1], t[2], 0.0]
                }
                core => {
                    let r = look.skin / radius;
                    let size = if k == 0.0 {
                        r
                    } else {
                        space.go([look.skin, 0.0, 0.0]).at()[3]
                    };
                    let line = match core {
                        Core::Line(h) => h / radius,
                        _ => 0.0,
                    };
                    [size as f32, line as f32, 0.0, 1.0]
                }
            };
            ShadeData {
                place: matrix(&space.back(&space.times(&to_eye, &spot.on))),
                half,
            }
        }));
    }

    // And for each picture, which of those can come between at all.
    let solids: HashMap<u32, Boxed> = (spots.values())
        .filter_map(|s| Some((s.number, Boxed::of(space, &s.look?, s.on))))
        .collect();
    let lift = lifted(k, radius, reach);
    art.kept.fresh = 0;
    let rows: Vec<Rows> = (lit_up.iter())
        .map(|(number, still)| {
            let mut row = Rows::default();
            for ((to, lamp), data) in row.iter_mut().zip(&lamps).zip(&data.lamps) {
                *to = match solids.get(number).filter(|_| *still && lamp.throws) {
                    Some(it) => {
                        (art.kept).between(space, lamp.number, (*number, it), &solids, lift)
                    }
                    None => Kept::every(data.shades[1] as usize),
                };
            }
            row
        })
        .collect();
    data.sight = [
        world.geometry.sight,
        environment.fog_density.max(0.0),
        lamps.len() as f32,
        0.0,
    ];

    art.counts = Counts {
        pictures: objects.len(),
        lamps: lamps.len(),
        shades: shades.len(),
        asked: (rows.iter().flatten().flatten())
            .map(|b| b.count_ones() as usize)
            .sum(),
        fresh: art.kept.fresh,
    };
    let shared = buffers(art, &mut all);
    let rooms = [objects.len(), shades.len()].map(|n| n.next_power_of_two().max(64));
    let rooms = [rooms[0].max(art.sizes[0]), rooms[1].max(art.sizes[1])];
    if let Some(mut b) = all.get_mut(&shared[0]) {
        *b = buffer(&[data], 1);
    }
    if let Some(mut b) = all.get_mut(&shared[1]) {
        *b = buffer(&objects, rooms[0]);
    }
    if let Some(mut b) = all.get_mut(&shared[2]) {
        *b = buffer(&shades, rooms[1]);
    }
    if let Some(mut b) = all.get_mut(&shared[3]) {
        *b = buffer(&rows, rooms[0]);
    }
    if rooms != art.sizes {
        // A bigger buffer is another one to the GPU: bind everything again.
        art.sizes = rooms;
        for (_, material) in made.iter_mut() {
            material.objects = shared[1].clone();
            material.shades = shared[2].clone();
            material.between = shared[3].clone();
        }
    }
}

/// How far the shader lifts a lit spot off its surface at most, in units of
/// the radius: `lifted` in `space.wesl`.
fn lifted(k: f64, radius: f64, sight: f64) -> f64 {
    let far = sight / radius;
    let sine = match k {
        k if k < 0.0 => far.sinh(),
        k if k > 0.0 => 1.0,
        _ => far,
    };
    0.004 / radius + 2e-5 * sine
}

/// Pictures whose part is gone go too.
pub(super) fn sweep(
    mut commands: Commands,
    pictures: Query<(Entity, &Picture)>,
    parts: Query<(), With<Pictured>>,
) {
    for (entity, picture) in &pictures {
        if !parts.contains(picture.of) {
            commands.entity(entity).despawn();
        }
    }
}

/// What a line from the eye meets first of what is drawn, and how far off.
/// It is worked out from the very solids the shader covers pixels with.
pub(crate) fn pointed<'a>(
    engine: &Engine,
    world: &SpaceWorld,
    eye: &Pose,
    ahead: Vec3,
    shown: impl Iterator<Item = (&'a str, &'a Transform)>,
) -> Option<(String, f64)> {
    let ray = Ray::of(eye, ahead.to_array().map(f64::from));
    let reach = f64::from(world.geometry.sight);
    let own = (world.movers().iter())
        .find(|(_, m)| m.spec.camera && m.spec.boom <= 0.0 && engine.running)
        .map(|(id, _)| id.as_str());
    let mut best: Option<(f64, &str)> = None;
    for (id, at) in shown {
        let Some(look) = (engine.actor(id))
            .filter(|_| own != Some(id))
            .and_then(|a| look_of(a.visual(), at.scale.to_array()))
        else {
            continue;
        };
        let on = world
            .pose(id)
            .copied()
            .unwrap_or_else(|| pose_of(world, at));
        if let Some(met) = ray.meets(world.space(), &look, &on, reach).first()
            && best.is_none_or(|(far, _)| met.distance < far)
        {
            best = Some((met.distance, id));
        }
    }
    best.map(|(far, id)| (id.to_string(), far))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

    #[test]
    fn a_picture_gets_every_smaller_copy_down_to_one_dot() {
        let mut image = Image::new(
            Extent3d {
                width: 8,
                height: 2,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            [0u8, 0, 0, 255, 255, 255, 255, 255].repeat(8),
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::default(),
        );
        assert!(can_shrink(&image));
        smaller(&mut image);
        assert_eq!(image.texture_descriptor.mip_level_count, 4);
        let data = image.data.as_ref().unwrap();
        assert_eq!(data.len(), 4 * (16 + 4 + 2 + 1));
        assert_eq!(data[64..68], [128, 128, 128, 255]);
        assert!(!can_shrink(&image));
    }

    #[test]
    fn the_space_shader_compiles() {
        // Bevy's modules only exist on the GPU side.
        let stub = "struct View { clip_from_view: mat4x4<f32>, exposure: f32, color_grading: f32 }\n\
@group(0) @binding(0) var<uniform> view: View;\n\
struct Vertex { @builtin(instance_index) instance_index: u32, @location(0) position: vec3<f32>, \
@location(1) normal: vec3<f32>, @location(2) uv: vec2<f32> }\n\
struct FragmentOutput { @location(0) color: vec4<f32> }\n\
fn decompress_vertex(v: Vertex, i: u32) -> Vertex { return v; }\n\
fn get_tag(i: u32) -> u32 { return i; }\n\
fn tone_mapping(c: vec4<f32>, g: f32) -> vec4<f32> { return c; }\n";
        let source = crate::materials::tests::stubbed(include_str!("../shaders/space.wesl"), stub);
        for depth_alone in [false, true] {
            blockloom_core::shader_lib::validate(
                &source,
                &[
                    ("VERTEX_NORMALS", true),
                    ("VERTEX_UVS_A", true),
                    ("TONEMAP_IN_SHADER", true),
                    ("PREPASS_PIPELINE", depth_alone),
                ],
            )
            .unwrap_or_else(|error| panic!("{error}"));
        }
    }
}
