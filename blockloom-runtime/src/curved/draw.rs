//! Draws a curved scene as an eye standing on it sees it.
//!
//! Each frame every drawn point goes where its bearing and its distance from
//! the eye say. Lines of sight are straight there, so the ordinary renderer's
//! perspective, depth, culling and shadows from straight overhead are all
//! true. In the editor the eye is the scene's middle, which makes the same
//! picture a map: every place where its author typed it.
//!
//! Boxes and floors are cut into pieces short enough that the bend between
//! two corners doesn't show. Models keep their own shape and are placed,
//! turned and stretched by what the picture does at their middle.

use super::CurvedGround;
use crate::engine::{ActorId, Engine};
use crate::world::{WorldCamera, WorldLight};
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use blockloom_core::curved::ground::Ground;
use blockloom_core::curved::kernel::{Patch, Place, Point, Space, View, split_for};
use blockloom_core::curved::upright;
use blockloom_core::scene::Visual;
use std::collections::HashMap;

/// An actor whose drawing is laid on curved ground anew each frame.
#[derive(Component)]
pub(crate) struct Laid {
    mesh: Handle<Mesh>,
    cut: Cut,
    /// Where it stood when its points were worked out.
    stood: Option<(Transform, [f32; 3])>,
    spots: Vec<Spot>,
    /// What it was last drawn for.
    drawn: Option<Point>,
}

/// The same drawing once more, seen the long way round a ball.
#[derive(Component)]
pub(crate) struct Behind {
    of: Entity,
    mesh: Handle<Mesh>,
}

/// One point of a drawing's footprint, on the ground.
struct Spot {
    at: Point,
    /// Heading of the drawing's own x there.
    facing: f64,
}

/// A drawing cut small: every corner names a footprint point, a height and
/// the way its face looks.
struct Cut {
    /// How long a box is along its own x and z; nothing for a round floor.
    sides: Option<Vec2>,
    flat: Vec<[f32; 2]>,
    corners: Vec<Corner>,
    faces: Vec<[u32; 3]>,
    uvs: Vec<[f32; 2]>,
}

#[derive(Clone, Copy)]
struct Corner {
    spot: u32,
    y: f32,
    normal: Vec3,
}

#[derive(Default)]
struct Cutter {
    found: HashMap<[i32; 2], u32>,
    flat: Vec<[f32; 2]>,
    corners: Vec<Corner>,
    faces: Vec<[u32; 3]>,
    uvs: Vec<[f32; 2]>,
}

impl Cutter {
    fn corner(&mut self, at: Vec3, normal: Vec3, uv: Vec2) -> u32 {
        let key = [at.x, at.z].map(|v| (v * 4096.0).round() as i32);
        let spot = *self.found.entry(key).or_insert_with(|| {
            self.flat.push([at.x, at.z]);
            self.flat.len() as u32 - 1
        });
        self.corners.push(Corner {
            spot,
            y: at.y,
            normal,
        });
        self.uvs.push(uv.to_array());
        self.corners.len() as u32 - 1
    }

    /// A flat four-cornered piece, cut so no part is longer than `most` over
    /// the ground. Upright edges bend nowhere and stay whole.
    fn quad(&mut self, at: [Vec3; 4], uv: [Vec2; 4], normal: Vec3, most: f32) {
        let over = |a: Vec3, b: Vec3| (b - a).xz().length();
        let parts = |a: f32| (a / most).ceil().clamp(1.0, 512.0) as u32;
        let across = parts(over(at[0], at[1]).max(over(at[3], at[2])));
        let along = parts(over(at[0], at[3]).max(over(at[1], at[2])));
        let base = self.corners.len() as u32;
        for j in 0..=along {
            let v = j as f32 / along as f32;
            for i in 0..=across {
                let u = i as f32 / across as f32;
                let p = at[0].lerp(at[1], u).lerp(at[3].lerp(at[2], u), v);
                let t = uv[0].lerp(uv[1], u).lerp(uv[3].lerp(uv[2], u), v);
                self.corner(p, normal, t);
            }
        }
        let row = across + 1;
        for j in 0..along {
            for i in 0..across {
                let a = base + j * row + i;
                self.faces.push([a, a + 1, a + row + 1]);
                self.faces.push([a + row + 1, a + row, a]);
            }
        }
    }

    fn done(self, sides: Option<Vec2>) -> Cut {
        Cut {
            sides,
            flat: self.flat,
            corners: self.corners,
            faces: self.faces,
            uvs: self.uvs,
        }
    }
}

/// The corners, face directions and picture coordinates of a stock box.
fn box_faces(mesh: &Mesh) -> Option<Vec<([Vec3; 4], [Vec2; 4], Vec3)>> {
    let Some(VertexAttributeValues::Float32x3(at)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return None;
    };
    let Some(VertexAttributeValues::Float32x3(out)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else {
        return None;
    };
    let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else {
        return None;
    };
    (at.len() == 24).then(|| {
        (0..6)
            .map(|f| {
                let i = |k: usize| f * 4 + k;
                (
                    [0, 1, 2, 3].map(|k| Vec3::from(at[i(k)])),
                    [0, 1, 2, 3].map(|k| Vec2::from(uv[i(k)])),
                    Vec3::from(out[i(0)]),
                )
            })
            .collect()
    })
}

fn cut_box(mesh: &Mesh, size: Vec3, most: f32) -> Option<Cut> {
    let mut cutter = Cutter::default();
    for (at, uv, normal) in box_faces(mesh)? {
        cutter.quad(at, uv, normal, most);
    }
    Some(cutter.done(Some(size.xz())))
}

/// A round floor as wide as a stock plane.
fn cut_floor(mesh: &Mesh, size: Vec3, most: f32, space: &Space) -> Option<Cut> {
    let (at, uv, _) = (box_faces(mesh)?.into_iter()).find(|(_, _, out)| out.y > 0.5)?;
    // Where the picture of the square lies, for any spot of it.
    let (o, a, b) = (at[0], at[1] - at[0], at[3] - at[0]);
    let paint = |p: Vec2| {
        let from = p - o.xz();
        let u = from.dot(a.xz()) / a.xz().length_squared();
        let v = from.dot(b.xz()) / b.xz().length_squared();
        uv[0] + (uv[1] - uv[0]) * u + (uv[3] - uv[0]) * v
    };
    let radius = size.x.max(size.z) * 0.5;
    let top = size.y * 0.5;
    let rings = (radius / most).ceil().clamp(1.0, 400.0) as u32;
    let mut cutter = Cutter::default();
    let middle = cutter.corner(Vec3::Y * top, Vec3::Y, paint(Vec2::ZERO));
    let mut last = vec![middle];
    for ring in 1..=rings {
        let r = radius * ring as f32 / rings as f32;
        let round = std::f64::consts::TAU * space.sn(f64::from(r)).abs();
        let count = ((round / f64::from(most)).ceil() as usize).clamp(12, 720);
        let next: Vec<u32> = (0..count)
            .map(|i| {
                let turn = std::f32::consts::TAU * i as f32 / count as f32;
                let p = Vec2::new(turn.cos(), turn.sin()) * r;
                cutter.corner(Vec3::new(p.x, top, p.y), Vec3::Y, paint(p))
            })
            .collect();
        stitch(&mut cutter.faces, &last, &next);
        last = next;
    }
    // Its rim, so the edge of the ground looks like one.
    let rim: Vec<(u32, u32)> = last
        .iter()
        .map(|&i| {
            let [x, z] = cutter.flat[cutter.corners[i as usize].spot as usize];
            let out = Vec3::new(x, 0.0, z).normalize_or_zero();
            let uv = Vec2::from(cutter.uvs[i as usize]);
            (
                cutter.corner(Vec3::new(x, top, z), out, uv),
                cutter.corner(Vec3::new(x, top - size.y.max(0.4), z), out, uv),
            )
        })
        .collect();
    for (i, &(a, b)) in rim.iter().enumerate() {
        let (c, d) = rim[(i + 1) % rim.len()];
        cutter.faces.push([a, c, d]);
        cutter.faces.push([d, b, a]);
    }
    Some(cutter.done(None))
}

/// Joins two rings of points, whatever their counts.
fn stitch(faces: &mut Vec<[u32; 3]>, inner: &[u32], outer: &[u32]) {
    if inner.len() == 1 {
        for i in 0..outer.len() {
            faces.push([inner[0], outer[(i + 1) % outer.len()], outer[i]]);
        }
        return;
    }
    let (n, m) = (inner.len(), outer.len());
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        let (a, b) = (inner[i % n], outer[j % m]);
        if j < m && (i == n || (j + 1) * n <= (i + 1) * m) {
            faces.push([a, outer[(j + 1) % m], b]);
            j += 1;
        } else {
            faces.push([a, inner[(i + 1) % n], b]);
            i += 1;
        }
    }
}

/// How bright a face looking `normal` is painted. Light falls straight down,
/// so the sides of a box would all look the same: a slanted sun tints them,
/// and one overhead stands in for a slight slant.
fn shade(sun: Vec3, normal: Vec3) -> f32 {
    let over = sun.xz().length_squared() < 1e-9;
    let from = if over {
        Vec3::new(0.48, 0.8, 0.36)
    } else {
        sun
    };
    (0.72 + 0.35 * from.dot(normal)).clamp(0.5, 1.0)
}

impl Cut {
    /// The line of a solid runs its longer way, and so does its drawing.
    fn patch(&self, scale: Vec3) -> Patch {
        match self.sides.map(|s| (s * scale.xz()).abs()) {
            None => Patch::Round,
            Some(s) if s.x >= s.y => Patch::Along,
            Some(_) => Patch::Across,
        }
    }
}

impl Laid {
    fn place(&mut self, ground: &Ground, at: &Transform, sun: Vec3, mesh: &mut Mesh) {
        let place = ground.place(at.translation.to_array(), upright(at.rotation.to_array()).0);
        let space = ground.space();
        let patch = self.cut.patch(at.scale);
        self.spots = (self.cut.flat.iter())
            .map(|[x, z]| {
                let local = [f64::from(x * at.scale.x), f64::from(z * at.scale.z)];
                Spot {
                    at: patch.lay(space, &place, local),
                    facing: patch.facing(space, &place, local),
                }
            })
            .collect();
        let colors: Vec<[f32; 4]> = (self.cut.corners.iter())
            .map(|c| {
                let facing = self.spots[c.spot as usize].facing;
                let light = shade(sun, Quat::from_rotation_y(facing as f32) * c.normal);
                [light, light, light, 1.0]
            })
            .collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
        self.stood = Some((*at, sun.to_array()));
        self.drawn = None;
    }

    /// Writes the drawing as `view` has it, about its own middle there.
    fn draw(&self, view: &View, space: &Space, at: &Transform, from: Vec3, mesh: &mut Mesh) {
        let eye = view.place(view.eye());
        let seen: Vec<(Vec2, Mat2)> = (self.spots.iter())
            .map(|spot| {
                let p = view.place(spot.at);
                let to = Vec2::new(p.x as f32, p.z as f32);
                // Across the line of sight the paper is wider than the ground.
                let wide = if p.distance > 1e-6 {
                    (space.sn(p.distance).abs() / p.distance) as f32
                } else {
                    1.0
                };
                let ahead = Vec2::new((p.x - eye.x) as f32, (p.z - eye.z) as f32)
                    .try_normalize()
                    .unwrap_or(Vec2::X);
                let side = ahead.perp();
                let turn = view.heading(spot.at, spot.facing) as f32;
                let (sin, cos) = turn.sin_cos();
                // The drawing's own x and z there, and how their faces tilt.
                let tilt = |v: Vec2| ahead * ahead.dot(v) + side * (side.dot(v) * wide);
                let axes = Mat2::from_cols(tilt(Vec2::new(cos, -sin)), tilt(Vec2::new(sin, cos)));
                (to, axes)
            })
            .collect();
        let mut points = Vec::with_capacity(self.cut.corners.len());
        let mut normals = Vec::with_capacity(self.cut.corners.len());
        for corner in &self.cut.corners {
            let (to, axes) = seen[corner.spot as usize];
            let y = at.translation.y + corner.y * at.scale.y;
            points.push([to.x - from.x, y - from.y, to.y - from.z]);
            let n = axes * corner.normal.xz();
            normals.push(
                Vec3::new(n.x, corner.normal.y, n.y)
                    .normalize_or(Vec3::Y)
                    .to_array(),
            );
        }
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, points);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        if space.is_sphere() {
            // A piece right round the far side from the eye has its corners
            // all round the picture, and is left out.
            let far = space.half_turn() * 0.5;
            let ways: Vec<(Vec2, bool)> = (self.spots.iter().zip(&seen))
                .map(|(spot, (to, _))| {
                    let way = *to - Vec2::new(eye.x as f32, eye.z as f32);
                    (way, view.place(spot.at).distance > far)
                })
                .collect();
            let torn = |f: &[u32; 3]| {
                let [a, b, c] = f.map(|i| ways[self.cut.corners[i as usize].spot as usize]);
                (a.1 || b.1 || c.1)
                    && (a.0.dot(b.0) < 0.0 || b.0.dot(c.0) < 0.0 || c.0.dot(a.0) < 0.0)
            };
            let kept = (self.cut.faces.iter())
                .flat_map(|f| if torn(f) { [f[0]; 3] } else { *f })
                .collect();
            mesh.insert_indices(Indices::U32(kept));
        }
    }

    fn fresh_mesh(cut: &Cut) -> Mesh {
        let empty = vec![[0.0f32; 3]; cut.corners.len()];
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, empty.clone())
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, empty)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, cut.uvs.clone())
        .with_inserted_indices(Indices::U32(cut.faces.iter().flatten().copied().collect()))
    }
}

/// Takes over the drawing of every box and floor of a curved scene.
pub(crate) fn adopt(
    mut commands: Commands,
    engine: NonSend<Engine>,
    ground: Res<CurvedGround>,
    mut meshes: ResMut<Assets<Mesh>>,
    drawn: Query<(Entity, &ActorId, &Mesh3d, Option<&Laid>), Changed<Mesh3d>>,
    lods: Query<(), With<crate::culling::LodGroup>>,
    ghosts: Query<(Entity, &Behind)>,
) {
    let Some(ground) = ground.get() else {
        return;
    };
    let space = ground.space();
    let most = split_for(space) as f32;
    for (entity, id, mesh, laid) in &drawn {
        if laid.is_some_and(|l| l.mesh == mesh.0) {
            continue;
        }
        let Some(visual) = engine.actor(&id.0).and_then(|a| a.visual()) else {
            continue;
        };
        let Some(stock) = meshes.get(&mesh.0) else {
            continue;
        };
        let cut = match visual {
            Visual::Cuboid { size, .. } => cut_box(stock, Vec3::from(*size), most),
            Visual::Plane { size, .. } => cut_floor(
                stock,
                Vec3::new(size[0], crate::dim3::PLANE_THICKNESS, size[1]),
                most,
                space,
            ),
            _ => None,
        };
        let Some(cut) = cut else {
            continue;
        };
        let fresh = Laid::fresh_mesh(&cut);
        let behind = (ground.geometry.passes() > 1).then(|| meshes.add(fresh.clone()));
        let mesh = meshes.add(fresh);
        for (ghost, behind) in &ghosts {
            if behind.of == entity {
                commands.entity(ghost).despawn();
            }
        }
        if let Some(mesh) = behind {
            commands.queue(move |world: &mut World| haunt(world, entity, mesh));
        }
        let mut e = commands.entity(entity);
        e.insert((
            Mesh3d(mesh.clone()),
            Laid {
                mesh,
                cut,
                stood: None,
                spots: Vec::new(),
                drawn: None,
            },
        ));
        e.remove::<crate::culling::Occluder>();
        if lods.contains(entity) {
            e.remove::<crate::culling::LodGroup>();
        }
    }
}

/// Draws an actor a second time, for the sight of it from behind.
fn haunt(world: &mut World, of: Entity, mesh: Handle<Mesh>) {
    if world.get_entity(of).is_err() {
        return;
    }
    let ghost = world
        .spawn((
            Mesh3d(mesh.clone()),
            Transform::IDENTITY,
            Visibility::default(),
            Behind { of, mesh },
        ))
        .id();
    dress(world, of, ghost);
}

/// Gives the second drawing the first one's surface.
fn dress(world: &mut World, of: Entity, ghost: Entity) {
    fn copy<C: Component + Clone>(world: &mut World, of: Entity, ghost: Entity) {
        if let Some(part) = world.get::<C>(of).cloned() {
            world.entity_mut(ghost).insert(part);
        }
    }
    copy::<MeshMaterial3d<StandardMaterial>>(world, of, ghost);
    copy::<MeshMaterial3d<crate::batching::InstancedMaterial>>(world, of, ghost);
    copy::<MeshMaterial3d<crate::materials::BoxMaterial>>(world, of, ghost);
    copy::<MeshMaterial3d<crate::materials::GraphMaterial3d>>(world, of, ghost);
    copy::<bevy::mesh::MeshTag>(world, of, ghost);
}

type Surface = Or<(
    Changed<MeshMaterial3d<StandardMaterial>>,
    Changed<MeshMaterial3d<crate::batching::InstancedMaterial>>,
    Changed<MeshMaterial3d<crate::materials::BoxMaterial>>,
    Changed<MeshMaterial3d<crate::materials::GraphMaterial3d>>,
    Changed<bevy::mesh::MeshTag>,
)>;

/// Second drawings follow their actor's surface and whether it shows, and go
/// when it does.
pub(crate) fn follow_ghosts(
    mut commands: Commands,
    mut ghosts: Query<(Entity, &Behind, &mut Visibility)>,
    changed: Query<(), Surface>,
    shown: Query<&InheritedVisibility, Without<Behind>>,
) {
    for (ghost, behind, mut visible) in &mut ghosts {
        let Ok(of) = shown.get(behind.of) else {
            commands.entity(ghost).despawn();
            continue;
        };
        visible.set_if_neq(if of.get() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        if changed.contains(behind.of) {
            let of = behind.of;
            commands.queue(move |world: &mut World| dress(world, of, ghost));
        }
    }
}

/// Second drawings don't outlast their curved scene.
pub(crate) fn drop_ghosts(mut commands: Commands, ghosts: Query<Entity, With<Behind>>) {
    for ghost in &ghosts {
        commands.entity(ghost).despawn();
    }
}

/// Puts every actor's pose back to where it stands on the map, before
/// anything of a new frame reads it.
pub(crate) fn unbend(
    mut actors: Query<(&Transform, &mut GlobalTransform), (With<ActorId>, Without<ChildOf>)>,
) {
    for (at, mut global) in &mut actors {
        global.set_if_neq(GlobalTransform::from(*at));
    }
}

/// The eye the picture is for: the camera's while the scene plays, and the
/// scene's middle in the editor, which makes the picture a map.
pub(crate) fn view_of(ground: &Ground, eye: Option<&Transform>) -> View {
    let space = ground.space();
    let at = eye.map_or(space.middle(), |eye| {
        ground.place(eye.translation.to_array(), 0.0).at
    });
    View::new(space, at)
}

/// Whether the editor shows the scene as a map now.
pub(crate) fn as_map(engine: &Engine, editor: Option<&crate::edit::SceneEditor>) -> bool {
    editor.is_some_and(|editor| crate::edit::editing(engine, editor))
}

/// How a small thing at a place is set into the picture.
fn pose(view: &View, space: &Space, place: &Place, at: &Transform) -> Mat4 {
    const SMALL: f64 = 0.02;
    let seen = |x: f64, z: f64| {
        let p = view.place(space.out(place, [x, z]));
        Vec2::new(p.x as f32, p.z as f32)
    };
    let here = seen(0.0, 0.0);
    let x = (seen(SMALL, 0.0) - seen(-SMALL, 0.0)) / (2.0 * SMALL as f32);
    let z = (seen(0.0, SMALL) - seen(0.0, -SMALL)) / (2.0 * SMALL as f32);
    Mat4::from_cols(
        Vec4::new(x.x, 0.0, x.y, 0.0) * at.scale.x,
        Vec4::Y * at.scale.y,
        Vec4::new(z.x, 0.0, z.y, 0.0) * at.scale.z,
        Vec4::new(here.x, at.translation.y, here.y, 1.0),
    )
}

type Parts<'w, 's> = Query<
    'w,
    's,
    (
        &'static Transform,
        &'static mut GlobalTransform,
        Option<&'static Children>,
    ),
    (Without<ActorId>, Without<WorldLight>, Without<Behind>),
>;

/// Carries a bent pose down to a model's own parts.
fn hang(parts: &mut Parts, children: Vec<Entity>, over: GlobalTransform) {
    for entity in children {
        let Ok((at, mut global, below)) = parts.get_mut(entity) else {
            continue;
        };
        let now = over.mul_transform(*at);
        *global = now;
        let below = below.map_or_else(Vec::new, |c| c.iter().collect());
        hang(parts, below, now);
    }
}

/// Bends the picture for this frame's eye.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn bend(
    engine: NonSend<Engine>,
    editor: Option<Res<crate::edit::SceneEditor>>,
    ground: Res<CurvedGround>,
    cameras: Query<&Transform, With<WorldCamera>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut actors: Query<
        (
            &Transform,
            &mut GlobalTransform,
            Option<&mut Laid>,
            Option<&Children>,
        ),
        (With<ActorId>, Without<ChildOf>),
    >,
    mut ghosts: Query<(&Behind, &mut GlobalTransform), (Without<ActorId>, Without<WorldLight>)>,
    mut suns: Query<
        &mut GlobalTransform,
        (With<WorldLight>, With<DirectionalLight>, Without<ActorId>),
    >,
    mut parts: Parts,
) {
    let Some(ground) = ground.get() else {
        return;
    };
    let space = ground.space();
    let eye = if as_map(&engine, editor.as_deref()) {
        None
    } else {
        cameras.iter().next()
    };
    let view = view_of(ground, eye);
    let sun = Vec3::from(engine.project.world.lighting.light_direction).normalize_or(Vec3::Y);
    // What light falls comes from overhead, where "overhead" is the same
    // everywhere.
    for mut light in &mut suns {
        let down = Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2));
        light.set_if_neq(GlobalTransform::from(down));
    }
    for (at, mut global, laid, children) in &mut actors {
        let place = ground.place(at.translation.to_array(), upright(at.rotation.to_array()).0);
        let Some(mut laid) = laid else {
            let bent = GlobalTransform::from(pose(&view, space, &place, at));
            *global = bent;
            hang(
                &mut parts,
                children.map_or_else(Vec::new, |c| c.iter().collect()),
                bent,
            );
            continue;
        };
        let seen = view.place(place.at);
        let from = Vec3::new(seen.x as f32, at.translation.y, seen.z as f32);
        global.set_if_neq(GlobalTransform::from_translation(from));
        let laid = &mut *laid;
        if laid.stood != Some((*at, sun.to_array()))
            && let Some(mut mesh) = meshes.get_mut(&laid.mesh)
        {
            laid.place(ground, at, sun, &mut mesh);
        }
        if laid.drawn != Some(view.eye())
            && let Some(mut mesh) = meshes.get_mut(&laid.mesh)
        {
            laid.draw(&view, space, at, from, &mut mesh);
            laid.drawn = Some(view.eye());
        }
    }
    let behind = view.from_behind();
    for (ghost, mut global) in &mut ghosts {
        let Ok((at, _, Some(laid), _)) = actors.get(ghost.of) else {
            continue;
        };
        let Some(mut mesh) = meshes.get_mut(&ghost.mesh) else {
            continue;
        };
        global.set_if_neq(GlobalTransform::IDENTITY);
        laid.draw(&behind, space, at, Vec3::ZERO, &mut mesh);
    }
}

/// Gives a second drawing the first one's shading.
pub(crate) fn shade_ghosts(
    ghosts: Query<&Behind>,
    laid: Query<&Laid>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut done: Local<HashMap<AssetId<Mesh>, [f32; 3]>>,
) {
    for ghost in &ghosts {
        let Ok(laid) = laid.get(ghost.of) else {
            continue;
        };
        let Some((at, _)) = laid.stood else {
            continue;
        };
        let mark = at.rotation.to_array();
        let mark = [mark[1], mark[3], at.translation.x + at.translation.z];
        if done.get(&ghost.mesh.id()) == Some(&mark) {
            continue;
        }
        let colors = (meshes.get(&laid.mesh))
            .and_then(|m| m.attribute(Mesh::ATTRIBUTE_COLOR))
            .cloned();
        if let (Some(colors), Some(mut mesh)) = (colors, meshes.get_mut(&ghost.mesh)) {
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
            done.insert(ghost.mesh.id(), mark);
        }
    }
}
