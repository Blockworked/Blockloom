//! First-person forearm and held item, drawn close to the eye so it never reaches a wall.
mod avatar;
use blockloom_engine::{
    WorldCamera,
    bevy::{
        asset::RenderAssetUsages,
        image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
        light::NotShadowCaster,
        mesh::{Indices, PrimitiveTopology},
        prelude::*,
        render::render_resource::{Extent3d, TextureDimension, TextureFormat},
        transform::TransformSystems,
    },
};
use std::{cell::RefCell, f32::consts::PI};

const WATER: u16 = 28;
// Screen anchor of the fist in NDC, and its depth in rig units.
const ANCHOR: [f32; 3] = [0.64, -0.66, 1.3];
// Rig units to metres. The farthest part stays inside the 0.36 m player box.
const SCALE: f32 = 0.18;

#[derive(Clone, PartialEq)]
struct Paint {
    // 16x16 RGBA, or None for a soft procedural grain.
    pixels: Option<Vec<u8>>,
    rgb: [f32; 3],
    emission: f32,
    alpha: f32,
}
#[derive(Clone, PartialEq)]
enum Held {
    Empty,
    // Top, side, bottom.
    Block([Paint; 3], bool),
    Pail {
        stave: Paint,
        band: Paint,
        water: Paint,
    },
}
#[derive(Default)]
struct Shared {
    visible: bool,
    moving: bool,
    swing: bool,
    selection: Option<(u64, u16)>,
    held: Option<Held>,
    generation: u32,
}
thread_local! {
    static SHARED: RefCell<Shared> = RefCell::new(Shared::default());
}

pub(super) fn install(app: &mut App) {
    if app.world().contains_resource::<Assets<StandardMaterial>>() {
        app.add_systems(PostUpdate, draw.before(TransformSystems::Propagate));
    }
}

/// Call every game tick. None hides the hand, Some(0) is an empty hand.
pub(super) fn update(w: &crate::World, item: Option<u16>, moving: bool, swing: bool) {
    SHARED.with_borrow_mut(|s| {
        s.visible = item.is_some();
        s.moving = moving;
        s.swing |= swing && s.visible;
        if let Some(id) = item
            && s.selection != Some((w.lod_generation, id))
        {
            s.selection = Some((w.lod_generation, id));
            s.held = Some(look(w, id));
            s.generation = s.generation.wrapping_add(1);
        }
    });
}

fn paint(w: &crate::World, id: u16, face: &str) -> Paint {
    let material = w.palette.get(id as crate::grid::Block);
    let emission = material.map_or(0., |m| m.emission);
    let name = w
        .registry
        .get(id as crate::grid::Block)
        .map(|d| d.name.as_str());
    if let Some(tile) = name.and_then(|n| w.registry.pack.tile(n, face))
        && let Some(pixels) = w.registry.pack.pixels.get(&tile.file)
    {
        return Paint {
            pixels: Some(pixels.clone()),
            rgb: tile.tint,
            emission,
            alpha: 1.,
        };
    }
    Paint {
        pixels: (id == crate::palette::LEAVES).then(super::blocks::fallback_leaves),
        rgb: material.map_or([0.6; 3], |m| m.color),
        emission,
        alpha: 1.,
    }
}

// Bake the same tint as the held block into the small ray volume.
#[cfg(target_arch = "wasm32")]
pub(super) fn ray_tiles(w: &crate::World, id: u16, out: &mut Vec<u32>) -> u32 {
    let faces = ["top", "side", "bottom"].map(|face| paint(w, id, face));
    if faces.iter().all(|f| f.pixels.is_none()) {
        return 0;
    }
    let index = out.len() / 768 + 1;
    for f in faces {
        let tint = Vec3::from_array(f.rgb);
        for p in f.pixels.as_deref().unwrap_or(&[255; 1024]).chunks_exact(4) {
            let color = LinearRgba::from(Srgba::rgba_u8(p[0], p[1], p[2], p[3]));
            let rgb = color.to_vec4().truncate() * tint;
            let [r, g, b] = rgb.to_array().map(|v| (v * 255.).round() as u8);
            out.push(u32::from_le_bytes([r, g, b, p[3]]));
        }
    }
    index as u32
}

fn named(w: &crate::World, name: &str) -> Option<u16> {
    w.registry.defs().find(|d| d.name == name).map(|d| d.id)
}

fn look(w: &crate::World, id: u16) -> Held {
    let name = w
        .registry
        .get(id as crate::grid::Block)
        .map(|d| d.name.clone());
    if id == 0 || (name.is_none() && id != WATER) {
        return Held::Empty;
    }
    if id == WATER || name.as_deref() == Some("water") {
        let solid = |names: &[&str], rgb: [f32; 3]| {
            names
                .iter()
                .find_map(|n| named(w, n))
                .map(|i| paint(w, i, "side"))
                .unwrap_or(Paint {
                    pixels: None,
                    rgb,
                    emission: 0.,
                    alpha: 1.,
                })
        };
        let mut water = paint(w, id, "top");
        if water.pixels.is_none() {
            water.rgb = w
                .palette
                .get(id as crate::grid::Block)
                .map_or([0.08, 0.26, 0.5], |m| m.color);
        }
        water.alpha = 0.82;
        return Held::Pail {
            stave: solid(&["boards", "cedar"], [0.42, 0.24, 0.11]),
            band: solid(&["copper", "brass"], [0.55, 0.3, 0.16]),
            water,
        };
    }
    let faces = [
        paint(w, id, "top"),
        paint(w, id, "side"),
        paint(w, id, "bottom"),
    ];
    let cutout = faces.iter().any(|f| {
        f.pixels
            .as_ref()
            .is_some_and(|p| p.chunks_exact(4).any(|t| t[3] < 255))
    });
    Held::Block(faces, cutout)
}

// Deterministic per-texel grain, so untextured parts still read as pixel art.
fn grain(seed: u32, base: [u8; 3], spread: i32, rows: impl Fn(usize) -> i32) -> Vec<u8> {
    (0..256usize)
        .flat_map(|i| {
            let mut h = (i as u32 ^ seed).wrapping_mul(0x9e37_79b9);
            h ^= h >> 15;
            h = h.wrapping_mul(0x85eb_ca6b);
            let n = (h >> 24) as i32 % (spread * 2 + 1) - spread + rows(i / 16);
            let c = base.map(|b| (i32::from(b) + n).clamp(0, 255) as u8);
            [c[0], c[1], c[2], 255]
        })
        .collect()
}

fn image(images: &mut Assets<Image>, pixels: Vec<u8>) -> Handle<Image> {
    let mut image = Image::new(
        Extent3d {
            width: 16,
            height: 16,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Nearest,
        min_filter: ImageFilterMode::Nearest,
        ..default()
    });
    images.add(image)
}

fn material(world: &mut World, p: &Paint, cutout: bool) -> Handle<StandardMaterial> {
    let pixels = p.pixels.clone().unwrap_or_else(|| {
        grain(
            p.rgb
                .iter()
                .fold(0u32, |h, c| h.rotate_left(7) ^ c.to_bits()),
            [236; 3],
            12,
            |_| 0,
        )
    });
    let texture = image(&mut world.resource_mut::<Assets<Image>>(), pixels);
    let [r, g, b] = p.rgb;
    world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color: Color::linear_rgba(r, g, b, p.alpha),
            base_color_texture: Some(texture.clone()),
            emissive: LinearRgba::rgb(r, g, b) * p.emission,
            emissive_texture: (p.emission > 0.).then_some(texture),
            perceptual_roughness: if p.alpha < 1. { 0.15 } else { 0.95 },
            reflectance: if p.alpha < 1. { 0.4 } else { 0.05 },
            alpha_mode: if p.alpha < 1. {
                AlphaMode::Blend
            } else if cutout {
                AlphaMode::Mask(0.5)
            } else {
                AlphaMode::Opaque
            },
            cull_mode: if cutout {
                None
            } else {
                StandardMaterial::default().cull_mode
            },
            double_sided: cutout,
            fog_enabled: false,
            ..default()
        })
}

// Faces: +X, -X, +Y, -Y, +Z, -Z. One texture tile spans one unit, so thin parts keep true texel size.
fn cuboid(size: Vec3, faces: &[usize]) -> Mesh {
    let h = size / 2.;
    let (mut pos, mut nor, mut uv, mut idx) = (vec![], vec![], vec![], vec![]);
    for &f in faces {
        let (n, u, v) = match f {
            0 => (Vec3::X, Vec3::NEG_Z, Vec3::Y),
            1 => (Vec3::NEG_X, Vec3::Z, Vec3::Y),
            2 => (Vec3::Y, Vec3::X, Vec3::NEG_Z),
            3 => (Vec3::NEG_Y, Vec3::X, Vec3::Z),
            4 => (Vec3::Z, Vec3::X, Vec3::Y),
            _ => (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
        };
        let (hn, hu, hv) = (n.abs().dot(h), u.abs().dot(h), v.abs().dot(h));
        let base = pos.len() as u32;
        for (a, b) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
            pos.push((n * hn + u * hu * a + v * hv * b).to_array());
            nor.push(n.to_array());
            // V runs down the tile, so grass edges and bark sit the right way up.
            uv.push([(a + 1.) * hu, (1. - b) * hv]);
        }
        idx.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, nor)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
    .with_inserted_indices(Indices::U32(idx))
}

#[derive(Default)]
struct Rig {
    camera: super::view::CameraRig,
    avatar: avatar::Avatar,
    others: [Remote; 4],
    arm: Vec<(Entity, Transform)>,
    item: Vec<(Entity, Transform)>,
    generation: u32,
    clock: f32,
    phase: f32,
    walk: f32,
    swing: f32,
    equip: f32,
    lag: Option<Quat>,
}

fn spawn(
    world: &mut World,
    mesh: Mesh,
    material: Handle<StandardMaterial>,
    local: Transform,
) -> (Entity, Transform) {
    let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
    let e = world
        .spawn((
            Mesh3d(mesh),
            MeshMaterial3d(material),
            NotShadowCaster,
            Transform::IDENTITY,
            Visibility::Hidden,
        ))
        .id();
    (e, local)
}

const ALL: [usize; 6] = [0, 1, 2, 3, 4, 5];

fn build_arm(world: &mut World) -> Vec<(Entity, Transform)> {
    // Warm skin with faint knuckle rows, and an original ribbed slate-blue sleeve.
    let skin = Paint {
        pixels: Some(grain(7, [204, 150, 112], 5, |y| {
            if y % 5 == 0 { -8 } else { 0 }
        })),
        rgb: [1.; 3],
        emission: 0.,
        alpha: 1.,
    };
    let sleeve = Paint {
        pixels: Some(grain(
            19,
            [70, 98, 126],
            6,
            |y| if y % 4 < 2 { -14 } else { 4 },
        )),
        rgb: [1.; 3],
        emission: 0.,
        alpha: 1.,
    };
    let (skin, sleeve) = (
        material(world, &skin, false),
        material(world, &sleeve, false),
    );
    let at = |x, y, z| Transform::from_xyz(x, y, z);
    vec![
        // Fist, forearm and sleeve run from the anchor back toward the eye.
        spawn(
            world,
            cuboid(Vec3::new(0.27, 0.25, 0.16), &ALL),
            skin.clone(),
            at(0., 0., -0.05),
        ),
        spawn(
            world,
            cuboid(Vec3::new(0.07, 0.08, 0.13), &ALL),
            skin.clone(),
            at(-0.155, 0.05, -0.03),
        ),
        spawn(
            world,
            cuboid(Vec3::new(0.23, 0.23, 0.22), &ALL),
            skin,
            at(0., -0.01, 0.14),
        ),
        spawn(
            world,
            cuboid(Vec3::new(0.29, 0.29, 0.8), &ALL),
            sleeve,
            at(0., -0.01, 0.62),
        ),
    ]
}

fn build_item(world: &mut World, held: &Held) -> Vec<(Entity, Transform)> {
    let turn =
        Quat::from_rotation_z(0.08) * Quat::from_rotation_x(0.12) * Quat::from_rotation_y(0.33);
    match held {
        Held::Empty => vec![],
        Held::Block(faces, cutout) => {
            let place = Transform::from_xyz(-0.06, 0.29, -0.16)
                .with_rotation(turn)
                .with_scale(Vec3::splat(0.39));
            let mut out = vec![];
            let groups: [&[usize]; 3] = [&[2], &[0, 1, 4, 5], &[3]];
            for (paint, sides) in faces.iter().zip(groups) {
                let m = material(world, paint, *cutout);
                out.push(spawn(world, cuboid(Vec3::ONE, sides), m, place));
            }
            out
        }
        Held::Pail { stave, band, water } => {
            let place = Transform::from_xyz(-0.06, 0.27, -0.16)
                .with_rotation(turn)
                .with_scale(Vec3::splat(1.05));
            let (stave, band, water) = (
                material(world, stave, false),
                material(world, band, false),
                material(world, water, false),
            );
            let mut out = vec![];
            let mut part = |world: &mut World, m: &Handle<StandardMaterial>, size, x, y, z| {
                out.push(spawn(
                    world,
                    cuboid(size, &ALL),
                    m.clone(),
                    place * Transform::from_xyz(x, y, z),
                ));
            };
            let v = Vec3::new;
            part(world, &stave, v(0.34, 0.04, 0.34), 0., -0.16, 0.);
            for s in [-1., 1.] {
                part(world, &stave, v(0.38, 0.34, 0.04), 0., 0., s * 0.17);
                part(world, &stave, v(0.04, 0.34, 0.3), s * 0.17, 0., 0.);
            }
            for y in [-0.09, 0.12] {
                for s in [-1., 1.] {
                    part(world, &band, v(0.4, 0.035, 0.012), 0., y, s * 0.196);
                    part(world, &band, v(0.012, 0.035, 0.4), s * 0.196, y, 0.);
                }
            }
            for s in [-1., 1.] {
                part(world, &band, v(0.02, 0.13, 0.02), s * 0.205, 0.23, 0.);
            }
            part(world, &band, v(0.43, 0.02, 0.02), 0., 0.3, 0.);
            part(world, &water, v(0.3, 0.01, 0.3), 0., 0.12, 0.);
            out
        }
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

#[derive(Default)]
struct Remote {
    model: avatar::Avatar,
    feet: Option<Vec3>,
    yaw: f32,
    stride: f32,
}
impl Remote {
    fn update(&mut self, world: &mut World, target: Option<[f64; 7]>, dt: f32) {
        let Some(data) = target else {
            if self.feet.take().is_some() {
                self.model.hide(world);
            }
            return;
        };
        let [x, y, z, yaw, pitch, h, air] = data.map(|v| v as f32);
        let end = Vec3::new(x, y - h * 0.5, z);
        let start = self.feet.unwrap_or(end);
        let a = if self.feet.is_none() || start.distance_squared(end) > 144. {
            1.
        } else {
            1. - (-dt * 16.).exp()
        };
        let feet = start.lerp(end, a);
        let angle = yaw - self.yaw;
        self.yaw += angle.sin().atan2(angle.cos()) * a;
        self.feet = Some(feet);
        let step = (feet - start).xz().length();
        self.stride += step * 2.6;
        self.model.draw(
            world,
            super::view::Body {
                feet,
                yaw: self.yaw,
                pitch,
                crouch: ((1.8 - h) / 0.6).clamp(0., 1.),
                airborne: air > 0.,
            },
            self.stride.sin() * (step / dt.max(0.001) / 4.).min(1.),
            0.,
        );
    }
}
fn draw(world: &mut World, mut rig: Local<Rig>) {
    if !super::ACTIVE.get() {
        return;
    }
    let dt = world.resource::<Time>().delta_secs();
    for (model, pose) in rig.others.iter_mut().zip(super::room::OTHERS.get()) {
        model.update(world, pose, dt);
    }
    let (visible, moving, swing, held, generation) = SHARED.with_borrow_mut(|s| {
        let swing = std::mem::take(&mut s.swing);
        (
            s.visible,
            s.moving,
            swing,
            if rig.generation != s.generation {
                s.held.clone()
            } else {
                None
            },
            s.generation,
        )
    });
    let alpha = world.resource::<Time<Fixed>>().overstep_fraction();
    let mut body = None;
    let camera = world
        .query_filtered::<(&mut Transform, &Projection), With<WorldCamera>>()
        .iter_mut(world)
        .next()
        .map(|(mut t, p)| {
            body = rig.camera.place(&mut t, p, alpha);
            (*t, p.clone())
        });
    if body.is_none() {
        rig.avatar.hide(world);
    }
    let show = (visible || body.is_some()) && camera.is_some();
    if rig.arm.is_empty() && show {
        rig.arm = build_arm(world);
    }
    if visible && show && rig.generation != generation {
        for (e, _) in std::mem::take(&mut rig.item) {
            world.despawn(e);
        }
        rig.item = build_item(world, held.as_ref().unwrap_or(&Held::Empty));
        rig.generation = generation;
        rig.equip = 0.;
    }
    let Some((eye, projection)) = camera.filter(|_| show) else {
        if rig.lag.is_none() {
            return;
        }
        for &(e, _) in rig.arm.iter().chain(&rig.item) {
            if let Ok(mut entity) = world.get_entity_mut(e) {
                entity.insert(Visibility::Hidden);
            }
        }
        rig.lag = None;
        rig.equip = 0.;
        return;
    };
    let dt = world.resource::<Time>().delta_secs().min(0.05);
    let r = &mut *rig;
    r.clock += dt;
    r.walk += ((if moving { 1. } else { 0. }) - r.walk) * (1. - (-dt * 6.).exp());
    r.phase = (r.phase + dt * 7.4 * r.walk) % (2. * PI);
    r.equip = (r.equip + dt / 0.22).min(1.);
    if swing && (r.swing <= 0. || r.swing > 0.65) {
        r.swing = 1e-4;
    }
    if r.swing > 0. {
        r.swing += dt / 0.27;
        if r.swing >= 1. {
            r.swing = 0.;
        }
    }

    if let Some(body) = body {
        let anchor = r
            .avatar
            .draw(world, body, r.walk * r.phase.sin(), (PI * r.swing).sin());
        for &(e, _) in &r.arm {
            if let Some(mut v) = world.get_mut::<Visibility>(e)
                && *v != Visibility::Hidden
            {
                *v = Visibility::Hidden;
            }
        }
        for &(e, local) in &r.item {
            if let Ok(mut entity) = world.get_entity_mut(e) {
                entity.insert((
                    anchor * local,
                    if visible {
                        Visibility::Visible
                    } else {
                        Visibility::Hidden
                    },
                ));
            }
        }
        r.lag = Some(eye.rotation);
        return;
    }
    // Anchor follows field of view and aspect so it holds its screen corner.
    let (fov, aspect, near) = match &projection {
        Projection::Perspective(p) => (p.fov, p.aspect_ratio, p.near),
        _ => (1.2, 1.6, 0.1),
    };
    let tan = (fov * 0.5).tan();
    let [nx, ny, depth] = ANCHOR;
    let mut at = Vec3::new(nx * depth * tan * aspect, ny * depth * tan, -depth);

    // Idle breath, walk bob, equip dip and swing.
    let breath = (r.clock * 1.7).sin();
    at.y += breath * 0.012;
    at.x += r.phase.sin() * 0.045 * r.walk;
    at.y += (0.5 - (r.phase.sin()).abs()) * 0.06 * r.walk;
    at.y -= (1. - smooth(r.equip)) * 0.6;
    let (p, q) = if r.swing > 0. {
        ((PI * r.swing).sin(), (PI * r.swing.sqrt()).sin())
    } else {
        (0., 0.)
    };
    at += Vec3::new(-0.26 * q, 0.1 * (2. * PI * r.swing.sqrt()).sin(), -0.22 * p);
    let pose = Quat::from_rotation_y(-0.17 + 0.45 * q)
        * Quat::from_rotation_x(0.18 - 0.85 * p + (r.clock * 1.1).sin() * 0.012)
        * Quat::from_rotation_z(-0.12 - 0.35 * (1. - smooth(r.equip)));
    let root = Transform::from_translation(at).with_rotation(pose);

    // Lag a little behind fast turns, then catch up.
    let lag = r.lag.unwrap_or(eye.rotation);
    let lag = if lag.angle_between(eye.rotation) > 0.5 {
        eye.rotation
    } else {
        lag.slerp(eye.rotation, 1. - (-dt * 16.).exp())
    };
    r.lag = Some(lag);
    let (axis, mut angle) = (eye.rotation.inverse() * lag).to_axis_angle();
    if angle > PI {
        angle -= 2. * PI;
    }
    let sway = Quat::from_axis_angle(axis, angle.clamp(-0.07, 0.07));

    // Scale the rig about the eye: same picture, but always nearer than any wall.
    let scale = SCALE.max(near * 1.7);
    let view =
        eye * Transform::from_scale(Vec3::splat(scale)) * Transform::from_rotation(sway) * root;
    for (e, local) in r.arm.iter().chain(&r.item) {
        if let Ok(mut entity) = world.get_entity_mut(*e) {
            entity.insert((view * *local, Visibility::Visible));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn faces_point_outward_and_tile_per_unit() {
        let mesh = cuboid(Vec3::new(2., 1., 0.5), &ALL);
        let Some(blockloom_engine::bevy::mesh::VertexAttributeValues::Float32x3(pos)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions");
        };
        let Some(Indices::U32(idx)) = mesh.indices() else {
            panic!("indices");
        };
        for tri in idx.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from_array(pos[tri[i] as usize]));
            let n = (b - a).cross(c - a);
            assert!(n.dot((a + b + c) / 3.) > 0., "inward face");
        }
        let Some(blockloom_engine::bevy::mesh::VertexAttributeValues::Float32x2(uv)) =
            mesh.attribute(Mesh::ATTRIBUTE_UV_0)
        else {
            panic!("uvs");
        };
        // +X face is 0.5 deep and 1 tall.
        assert_eq!(uv[2], [0.5, 0.]);
    }
    #[test]
    fn grain_is_stable() {
        assert_eq!(grain(3, [100; 3], 4, |_| 0), grain(3, [100; 3], 4, |_| 0));
        assert_eq!(grain(3, [100; 3], 4, |_| 0).len(), 1024);
    }
}
