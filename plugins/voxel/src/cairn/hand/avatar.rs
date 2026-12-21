//! Six joint meshes. Small trim pieces share the parent mesh and material.
use super::*;
use crate::cairn::view::Body;

const COAT: u32 = 0x405e80;
const CUFF: u32 = 0x273c59;
const SKIN: u32 = 0xd29871;
const BRASS: u32 = 0xe4b866;
const HAIR: u32 = 0x56372e;
const LEATHER: u32 = 0x784733;
const STRAP: u32 = 0x492e28;
const SCARF: u32 = 0x35a59e;

fn part(boxes: &[(u32, [f32; 3], [f32; 3])]) -> Mesh {
    boxes
        .iter()
        .map(|&(rgb, size, at)| {
            let [_, r, g, b] = rgb.to_be_bytes();
            let color = Color::srgb_u8(r, g, b).to_linear().to_f32_array();
            cuboid(size.into(), &ALL)
                .translated_by(at.into())
                .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![color; 24])
        })
        .reduce(|mut mesh, b| {
            mesh.merge(&b).unwrap();
            mesh
        })
        .unwrap()
}

fn head() -> Mesh {
    let mut boxes = vec![
        (SKIN, [0.43, 0.42, 0.42], [0., 0.21, 0.]),
        (HAIR, [0.46, 0.17, 0.46], [0., 0.4, 0.]),
        (HAIR, [0.46, 0.27, 0.16], [0., 0.21, 0.15]),
        (0x724637, [0.18, 0.12, 0.08], [-0.13, 0.33, -0.205]),
        (0x704537, [0.2, 0.22, 0.08], [0.07, 0.22, 0.21]),
        (CUFF, [0.48, 0.09, 0.48], [0., 0.39, 0.]),
        (0x925248, [0.1, 0.025, 0.01], [0., 0.075, -0.211]),
    ];
    for s in [-1., 1.] {
        boxes.extend([
            (HAIR, [0.05, 0.18, 0.3], [s * 0.21, 0.27, 0.]),
            (BRASS, [0.16, 0.13, 0.065], [s * 0.10, 0.39, -0.24]),
            (0x336273, [0.115, 0.09, 0.04], [s * 0.10, 0.39, -0.27]),
            (0xdef6ec, [0.09, 0.06, 0.02], [s * 0.111, 0.2, -0.21]),
            (0x24353c, [0.045, 0.07, 0.02], [s * 0.09, 0.2, -0.218]),
        ]);
    }
    part(&boxes)
}
fn coat() -> Mesh {
    let mut boxes = vec![
        (COAT, [0.46, 0.61, 0.28], [0., 0.305, 0.]),
        (CUFF, [0.49, 0.11, 0.31], [0., 0.045, 0.]),
        (LEATHER, [0.48, 0.085, 0.32], [0., 0.14, 0.]),
        (BRASS, [0.10, 0.08, 0.03], [0., 0.14, -0.17]),
        (SCARF, [0.49, 0.1, 0.34], [0., 0.59, 0.]),
        (0x237e80, [0.16, 0.18, 0.04], [0.11, 0.49, -0.17]),
        (STRAP, [0.36, 0.39, 0.14], [0., 0.33, 0.21]),
        (LEATHER, [0.33, 0.24, 0.1], [0., 0.29, 0.25]),
        (0xad6b43, [0.37, 0.14, 0.1], [0., 0.46, 0.26]),
        (STRAP, [0.07, 0.17, 0.02], [0., 0.41, 0.315]),
        (BRASS, [0.085, 0.068, 0.025], [0., 0.36, 0.33]),
        (0x97c7ba, [0.43, 0.092, 0.11], [0., 0.155, 0.274]),
    ];
    for s in [-1., 1.] {
        boxes.push((STRAP, [0.053, 0.38, 0.34], [s * 0.16, 0.38, 0.]));
        boxes.push((LEATHER, [0.044, 0.101, 0.125], [s * 0.135, 0.155, 0.274]));
    }
    part(&boxes)
}
fn build(world: &mut World) -> [Entity; 6] {
    let arm = part(&[
        (COAT, [0.21, 0.42, 0.25], [0., -0.14, 0.]),
        (CUFF, [0.22, 0.12, 0.26], [0., -0.4, 0.]),
        (BRASS, [0.224, 0.033, 0.264], [0., -0.365, 0.]),
        (SKIN, [0.19, 0.16, 0.216], [0., -0.54, 0.]),
    ]);
    let leg = part(&[
        (0x293548, [0.214, 0.5, 0.255], [0., -0.24, 0.]),
        (STRAP, [0.22, 0.22, 0.3], [0., -0.595, -0.025]),
        (LEATHER, [0.227, 0.065, 0.28], [0., -0.48, 0.]),
        (0x282331, [0.225, 0.055, 0.32], [0., -0.685, -0.035]),
    ]);
    let cloth = image(
        &mut world.resource_mut::<Assets<Image>>(),
        grain(17, [237, 237, 237], 14, |y| if y % 4 == 0 { -9 } else { 0 }),
    );
    let material = world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color_texture: Some(cloth),
            perceptual_roughness: 0.98,
            reflectance: 0.08,
            ..default()
        });
    let [head, body, arm, leg] =
        [head(), coat(), arm, leg].map(|mesh| world.resource_mut::<Assets<Mesh>>().add(mesh));
    [head, body, arm.clone(), arm, leg.clone(), leg].map(|mesh| {
        world
            .spawn((
                Mesh3d(mesh),
                MeshMaterial3d(material.clone()),
                Transform::IDENTITY,
                Visibility::Hidden,
            ))
            .id()
    })
}

#[derive(Default)]
pub(super) struct Avatar(Option<[Entity; 6]>);
impl Avatar {
    pub(super) fn hide(&self, world: &mut World) {
        if let Some(entities) = self.0 {
            for e in entities {
                if let Some(mut vis) = world.get_mut::<Visibility>(e)
                    && *vis != Visibility::Hidden
                {
                    *vis = Visibility::Hidden;
                }
            }
        }
    }
    pub(super) fn draw(
        &mut self,
        world: &mut World,
        body: Body,
        stride: f32,
        swing: f32,
    ) -> Transform {
        let entities = self.0.get_or_insert_with(|| build(world));
        let t = Transform::from_xyz;
        let bend = |x| Transform::from_rotation(Quat::from_rotation_x(x));
        let c = body.crouch;
        let base =
            Transform::from_translation(body.feet).with_rotation(Quat::from_rotation_y(body.yaw));
        let hip = base * t(0., 0.71 - c * 0.34, c * 0.10);
        let torso = hip * bend(-0.76 * c);
        let head = torso * t(0., 0.61, 0.) * bend(0.76 * c + body.pitch * 0.72);
        let walk = if body.airborne { 0.32 } else { stride * 0.62 };
        let arm =
            |s: f32, hand: f32| torso * t(0.345 * s, 0.52, 0.) * bend(-walk * s + hand + 0.24 * c);
        let leg = |s: f32| {
            hip * t(0.115 * s, 0., 0.)
                * bend(walk * s + 0.48 * c)
                * Transform::from_scale(Vec3::new(1., 1. - 0.42 * c, 1.))
        };
        let right =
            arm(1., 0.24 + 1.3 * swing) * Transform::from_rotation(Quat::from_rotation_z(0.24));
        for (e, pose) in entities
            .iter()
            .zip([head, torso, arm(-1., 0.), right, leg(-1.), leg(1.)])
        {
            if let Ok(mut part) = world.get_entity_mut(*e) {
                part.insert((pose, Visibility::Visible));
            }
        }
        right * t(0.08, -0.51, -0.09) * bend(-1.55) * Transform::from_scale(Vec3::splat(0.78))
    }
}
