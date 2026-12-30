//! Partition a primitive's surface at the opening without changing its shared mesh.
use super::*;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use blockloom_core::physics::doorway3::Opening3;

#[derive(Clone, Copy)]
struct Vertex {
    point: Vec3,
    normal: Vec3,
    uv: Vec2,
    tangent: Vec4,
}

impl Vertex {
    fn lerp(self, b: Self, t: f32) -> Self {
        Self {
            point: self.point.lerp(b.point, t),
            normal: self.normal.lerp(b.normal, t),
            uv: self.uv.lerp(b.uv, t),
            tangent: self.tangent.lerp(b.tangent, t),
        }
    }
}

#[derive(Default)]
struct Part {
    points: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    tangents: Option<Vec<[f32; 4]>>,
    indices: Vec<u32>,
}

impl Part {
    fn polygon(&mut self, vertices: &[Vertex]) {
        if vertices.len() < 3 {
            return;
        }
        let start = self.points.len() as u32;
        for v in vertices {
            self.points.push(v.point.to_array());
            self.normals.push(v.normal.to_array());
            self.uvs.push(v.uv.to_array());
            if let Some(tangents) = &mut self.tangents {
                tangents.push(v.tangent.to_array());
            }
        }
        for i in 2..vertices.len() as u32 {
            self.indices.extend([start, start + i - 1, start + i]);
        }
    }

    fn mesh(self) -> Option<Mesh> {
        if self.indices.is_empty() {
            return None;
        }
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.points)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs)
        .with_inserted_indices(Indices::U32(self.indices));
        if let Some(tangents) = self.tangents {
            mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
        }
        Some(mesh)
    }
}

// Peel off each outside polygon once. Only the inside remainder can go through.
fn partition(
    input: &[Vertex],
    plane: Vec4,
    face: bool,
    epsilon: f32,
    inside: &mut Vec<Vertex>,
    outside: &mut Vec<Vertex>,
) {
    inside.clear();
    outside.clear();
    let depth = |v: Vertex| {
        let d = plane.dot(v.point.extend(1.));
        if d.abs() <= epsilon { 0. } else { d }
    };
    let mut a = *input.last().unwrap();
    let mut da = depth(a);
    let (mut positive, mut negative) = (false, false);
    for &b in input {
        let db = depth(b);
        positive |= db > 0.;
        negative |= db < 0.;
        if (da < 0. && db > 0.) || (da > 0. && db < 0.) {
            // Adjacent triangles can traverse the same edge in opposite directions.
            let edge = if da < 0. {
                a.lerp(b, da / (da - db))
            } else {
                b.lerp(a, db / (db - da))
            };
            inside.push(edge);
            outside.push(edge);
        }
        if db >= 0. {
            inside.push(b);
        }
        if db <= 0. {
            outside.push(b);
        }
        a = b;
        da = db;
    }
    // Keep a flush face at home, but carry the sides of an exact fit.
    if !positive && (negative || face) {
        inside.clear();
    } else if !negative {
        outside.clear();
    }
}

pub(super) fn split(
    mesh: &Mesh,
    pose: &Transform,
    opening: Opening3,
    canonical: Option<Side>,
) -> Option<(Option<Mesh>, Mesh)> {
    split_with_flush(mesh, pose, opening, canonical, true)
}

pub(super) fn split_with_flush(
    mesh: &Mesh,
    pose: &Transform,
    opening: Opening3,
    canonical: Option<Side>,
    keep_flush: bool,
) -> Option<(Option<Mesh>, Mesh)> {
    let (
        VertexAttributeValues::Float32x3(points),
        VertexAttributeValues::Float32x3(normals),
        VertexAttributeValues::Float32x2(uvs),
    ) = (
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)?,
        mesh.attribute(Mesh::ATTRIBUTE_NORMAL)?,
        mesh.attribute(Mesh::ATTRIBUTE_UV_0)?,
    )
    else {
        return None;
    };
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList
        || points.len() != normals.len()
        || points.len() != uvs.len()
    {
        return None;
    }
    let tangents = match mesh.attribute(Mesh::ATTRIBUTE_TANGENT) {
        None => None,
        Some(VertexAttributeValues::Float32x4(t)) if t.len() == points.len() => Some(t),
        _ => return None,
    };
    // Pull the five planes into mesh space after subtracting the lip origin.
    let delta = pose.translation - Vec3::from(opening.centre.to_array());
    let local = |axis: [f32; 3], inset: f32| {
        let n = Vec3::from(axis);
        (pose.rotation.inverse() * n * pose.scale).extend(inset + n.dot(delta))
    };
    // Keep jamb overhang in the canonical chart even when a rigid owner changes rooms.
    let reversed = canonical == Some(Side::B);
    let sign = if reversed { -1. } else { 1. };
    let epsilon = if canonical.is_some() {
        PLANE_EPSILON
    } else {
        0.
    };
    let planes = [
        local((sign * opening.normal).to_array(), 0.),
        local((sign * opening.right).to_array(), opening.half.x),
        local((-sign * opening.right).to_array(), opening.half.x),
        local(opening.up.to_array(), opening.half.y),
        local((-opening.up).to_array(), opening.half.y),
    ];
    let part = || Part {
        tangents: tangents.map(|_| Vec::new()),
        ..default()
    };
    let (mut near, mut far) = (part(), part());
    let [mut polygon, mut inside, mut outside] = std::array::from_fn(|_| Vec::with_capacity(8));
    let mut indices = mesh.indices()?.iter();
    while let (Some(a), Some(b), Some(c)) = (indices.next(), indices.next(), indices.next()) {
        polygon.clear();
        polygon.extend([a, b, c].map(|i| Vertex {
            point: points[i].into(),
            normal: normals[i].into(),
            uv: uvs[i].into(),
            tangent: tangents.map_or(Vec4::ZERO, |t| t[i].into()),
        }));
        for (i, plane) in planes.into_iter().enumerate() {
            partition(
                &polygon,
                plane,
                i == 0 && keep_flush,
                epsilon,
                &mut inside,
                &mut outside,
            );
            near.polygon(&outside);
            std::mem::swap(&mut polygon, &mut inside);
            if polygon.len() < 3 {
                break;
            }
        }
        far.polygon(&polygon);
    }
    if reversed {
        std::mem::swap(&mut near, &mut far);
    }
    let near = near.mesh();
    if near.is_none() && canonical.is_none() {
        return None;
    }
    Some((near, far.mesh()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opening(half: f32) -> Opening3 {
        Opening3 {
            centre: [0.; 3].into(),
            right: [0., 0., -1.].into(),
            up: [0., 1., 0.].into(),
            normal: [1., 0., 0.].into(),
            half: [half; 2].into(),
        }
    }

    fn area(mesh: &Mesh, pose: &Transform) -> f32 {
        let VertexAttributeValues::Float32x3(p) = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap()
        else {
            panic!()
        };
        let indices: Vec<_> = mesh.indices().unwrap().iter().collect();
        indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|face| {
                let [a, b, c] = face.map(|i| pose.transform_point(p[i].into()));
                (b - a).cross(c - a).length() * 0.5
            })
            .sum()
    }

    #[test]
    fn the_two_draws_partition_the_surface_even_at_an_exact_fit() {
        let cube = Mesh::from(Cuboid::new(1., 1., 1.));
        let pose = Transform::IDENTITY;
        for (half, expected) in [(0.25, 0.25), (0.5, 3.), (1., 3.)] {
            let (Some(near), far) = split(&cube, &pose, opening(half), None).unwrap() else {
                panic!()
            };
            assert!((area(&far, &pose) - expected).abs() < 0.00001);
            assert!((area(&near, &pose) + expected - 6.).abs() < 0.00001);
            let VertexAttributeValues::Float32x3(p) =
                far.attribute(Mesh::ATTRIBUTE_POSITION).unwrap()
            else {
                panic!()
            };
            assert!(
                p.iter()
                    .all(|&[x, y, z]| x >= 0. && y.abs() <= half && z.abs() <= half)
            );
        }
        assert!(split(&cube, &Transform::from_xyz(-0.5, 0., 0.), opening(1.), None).is_none());
    }

    #[test]
    fn rotated_scaled_primitives_preserve_area_winding_and_uvs() {
        let pose = Transform::from_xyz(-0.11, 0.2, -0.22)
            .with_rotation(Quat::from_euler(EulerRot::YXZ, 0.73, 0.17, 0.49))
            .with_scale(Vec3::new(1.2, 0.8, 1.1));
        for mesh in [
            Mesh::from(Cuboid::new(1., 1., 1.)),
            Mesh::from(Sphere::new(0.68)),
            Mesh::from(Capsule3d::new(0.35, 0.8)),
        ] {
            let (Some(near), far) = split(&mesh, &pose, opening(0.52), None).unwrap() else {
                panic!()
            };
            let total = area(&mesh, &pose);
            let pieces = area(&near, &pose) + area(&far, &pose);
            assert!(
                (pieces - total).abs() < 0.0001 * total,
                "{pieces} vs {total}"
            );
            for part in [near, far] {
                let p = part
                    .attribute(Mesh::ATTRIBUTE_POSITION)
                    .unwrap()
                    .as_float3()
                    .unwrap();
                let normals = part
                    .attribute(Mesh::ATTRIBUTE_NORMAL)
                    .unwrap()
                    .as_float3()
                    .unwrap();
                let VertexAttributeValues::Float32x2(uvs) =
                    part.attribute(Mesh::ATTRIBUTE_UV_0).unwrap()
                else {
                    panic!()
                };
                assert_eq!(uvs.len(), p.len());
                assert!(uvs.iter().flatten().all(|value| value.is_finite()));
                let indices: Vec<_> = part.indices().unwrap().iter().collect();
                for tri in indices.as_chunks::<3>().0 {
                    let [a, b, c] = tri.map(|i| Vec3::from(p[i]));
                    let n = Vec3::from(normals[tri[0]]);
                    assert!((b - a).cross(c - a).dot(n) >= -1e-6);
                }
            }
        }
    }

    #[test]
    fn jamb_overhang_and_coplanar_faces_stay_in_the_same_image_after_a_turn() {
        let mut cube = Mesh::from(Cuboid::new(1., 1., 1.));
        let vertices = cube.count_vertices();
        cube.insert_attribute(Mesh::ATTRIBUTE_TANGENT, vec![[0., 1., 0., -1.]; vertices]);
        let at = |center: Vec3, turn: Quat| {
            let mut lip = opening(0.5);
            let rotate = |v: [f32; 3]| (turn * Vec3::from(v)).to_array();
            lip.centre = center.to_array().into();
            lip.right = rotate(lip.right.to_array()).into();
            lip.up = rotate(lip.up.to_array()).into();
            lip.normal = rotate(lip.normal.to_array()).into();
            lip
        };
        let center = Vec3::new(1., -2., 3.);
        let turn = Quat::from_euler(EulerRot::XYZ, 0., 37_f32.to_radians(), 23_f32.to_radians());
        let lips = [
            at(center, turn),
            at(
                Vec3::new(21., 3., -2.),
                Quat::from_euler(EulerRot::XYZ, -0.38, 0.27, -0.71),
            ),
        ];
        let pair = Doorway3 { openings: lips };
        for depth in [-0.01, 0., 0.01, 0.5] {
            let a = Transform::from_translation(center + turn * Vec3::X * depth)
                .with_rotation(turn)
                .with_scale(Vec3::new(1., 1., 1.4));
            let b = mapped(a, pair.map(Side::A));
            let (Some(left_a), right_a) = split(&cube, &a, lips[0], Some(Side::A)).unwrap() else {
                panic!()
            };
            let (Some(right_b), left_b) = split(&cube, &b, lips[1], Some(Side::B)).unwrap() else {
                panic!()
            };
            assert!((area(&left_a, &a) + area(&right_a, &b) - area(&cube, &a)).abs() < 0.0001);
            assert!((area(&left_a, &a) - area(&left_b, &a)).abs() < 0.0001);
            assert!((area(&right_a, &b) - area(&right_b, &b)).abs() < 0.0001);
            for (before, after) in [(&left_a, &left_b), (&right_a, &right_b)] {
                let points = |mesh: &Mesh| {
                    mesh.attribute(Mesh::ATTRIBUTE_POSITION)
                        .unwrap()
                        .as_float3()
                        .unwrap()
                        .to_vec()
                };
                assert_eq!(before.count_vertices(), after.count_vertices());
                for (p, q) in points(before).into_iter().zip(points(after)) {
                    assert!(Vec3::from(p).abs_diff_eq(Vec3::from(q), 0.00001));
                }
                let VertexAttributeValues::Float32x4(tangents) =
                    after.attribute(Mesh::ATTRIBUTE_TANGENT).unwrap()
                else {
                    panic!()
                };
                assert_eq!(tangents.len(), after.count_vertices());
                assert!(tangents.iter().all(|t| *t == [0., 1., 0., -1.]));
            }
        }
        assert_eq!(cube.count_vertices(), vertices);
    }
}
