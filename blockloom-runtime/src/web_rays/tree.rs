// Stackless BVHs. A missed node skips its whole subtree in one step.
use bevy::mesh::{PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;

#[derive(Clone, Copy)]
pub(super) struct Bounds(pub Vec3, pub Vec3);

impl Bounds {
    fn union(self, other: Self) -> Self {
        Self(self.0.min(other.0), self.1.max(other.1))
    }

    pub fn world(self, transform: &GlobalTransform) -> Self {
        let matrix = transform.affine();
        let center = matrix.transform_point3((self.0 + self.1) * 0.5);
        let extent = (self.1 - self.0) * 0.5;
        let m = matrix.matrix3;
        let radius: Vec3 =
            (m.x_axis.abs() * extent.x + m.y_axis.abs() * extent.y + m.z_axis.abs() * extent.z)
                .into();
        Self(center - radius, center + radius)
    }
}

pub(super) struct Element<const N: usize>(pub Bounds, pub [Vec4; N]);

pub(super) fn build<const N: usize>(
    items: &mut [Element<N>],
    leaf: usize,
    out: &mut Vec<Vec4>,
) -> Bounds {
    let bounds = items.iter().map(|v| v.0).reduce(Bounds::union).unwrap();
    let start = out.len();
    out.extend([bounds.0.extend(0.), bounds.1.extend(0.)]);
    if items.len() <= leaf {
        out[start + 1].w = items.len() as f32;
        for item in items {
            out.extend(item.1);
        }
    } else {
        let axis = (bounds.1 - bounds.0).max_position();
        let middle = items.len() / 2;
        let center = |item: &Element<N>| item.0.0[axis] + item.0.1[axis];
        items.select_nth_unstable_by(middle, |a, b| center(a).total_cmp(&center(b)));
        let (left, right) = items.split_at_mut(middle);
        build(left, leaf, out);
        build(right, leaf, out);
    }
    out[start].w = (out.len() - start) as f32;
    bounds
}

pub(super) fn triangle_count(mesh: &Mesh) -> Option<usize> {
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return None;
    }
    let VertexAttributeValues::Float32x3(points) =
        mesh.try_attribute(Mesh::ATTRIBUTE_POSITION).ok()?
    else {
        return None;
    };
    let count = mesh.indices().map_or(points.len(), |i| i.len());
    (count >= 3).then_some(count / 3)
}

pub(super) fn mesh_tree(mesh: &Mesh) -> Option<(Bounds, Vec<Vec4>)> {
    let count = triangle_count(mesh)? * 3;
    let VertexAttributeValues::Float32x3(points) =
        mesh.try_attribute(Mesh::ATTRIBUTE_POSITION).ok()?
    else {
        return None;
    };
    let normals = mesh.try_attribute(Mesh::ATTRIBUTE_NORMAL).ok();
    let texcoords = mesh.try_attribute(Mesh::ATTRIBUTE_UV_0).ok();
    let colors = mesh.try_attribute(Mesh::ATTRIBUTE_COLOR).ok();
    let indices: Vec<_> = mesh
        .indices()
        .map_or_else(|| (0..count).collect(), |i| i.iter().collect());
    let mut triangles = Vec::with_capacity(count / 3);
    for &ids in indices.as_chunks::<3>().0 {
        if ids.iter().any(|&i| i >= points.len()) {
            return None;
        }
        let [a, b, c] = ids.map(|i| Vec3::from_array(points[i]));
        let face = (b - a).cross(c - a).normalize_or_zero();
        if face == Vec3::ZERO {
            continue;
        }
        let [na, nb, nc] = ids.map(|i| match normals {
            Some(VertexAttributeValues::Float32x3(v)) if i < v.len() => Vec3::from_array(v[i]),
            _ => face,
        });
        let uv = ids.map(|i| match texcoords {
            Some(VertexAttributeValues::Float32x2(v)) if i < v.len() => {
                let [x, y] = v[i].map(|f| half::f16::from_f32(f).to_bits() as u32);
                f32::from_bits(x | (y << 16))
            }
            _ => 0.,
        });
        let tint = match colors {
            Some(VertexAttributeValues::Float32x4(v)) if ids[0] < v.len() => {
                Vec4::from_array(v[ids[0]]).truncate()
            }
            _ => Vec3::ONE,
        };
        let bounds = Bounds(a.min(b).min(c), a.max(b).max(c));
        triangles.push(Element(
            bounds,
            [
                a.extend(tint.x),
                (b - a).extend(tint.y),
                (c - a).extend(tint.z),
                na.extend(uv[0]),
                nb.extend(uv[1]),
                nc.extend(uv[2]),
            ],
        ));
    }
    if triangles.is_empty() {
        return None;
    }
    let mut data = Vec::new();
    let bounds = build(&mut triangles, 4, &mut data);
    Some((bounds, data))
}

// Match the tree's leaf records, transformed into world space for light sampling.
pub(super) fn emitter(
    data: &[Vec4],
    transform: Mat4,
    glow: Vec4,
    cutoff: f32,
    out: &mut Vec<Vec4>,
) -> bool {
    let start = out.len();
    let mut index = 0;
    while index < data.len() {
        let count = data[index + 1].w as usize;
        index += 2;
        for _ in 0..count {
            if out.len() >= 4 * 120_000 {
                out.truncate(start);
                return false;
            }
            out.extend([
                transform
                    .transform_point3(data[index].truncate())
                    .extend(cutoff),
                transform
                    .transform_vector3(data[index + 1].truncate())
                    .extend(0.),
                transform
                    .transform_vector3(data[index + 2].truncate())
                    .extend(0.),
                glow,
            ]);
            index += 6;
        }
    }
    true
}
