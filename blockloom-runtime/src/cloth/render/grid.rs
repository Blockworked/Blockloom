//! Render indices follow the authored lattice, even where a fold brings vertices together.
use super::*;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};

pub(super) fn mesh(sheet: &Sheet, [cols, rows]: [u32; 2]) -> Mesh {
    let count = (cols * rows) as usize;
    let uv: Vec<_> = (0..cols)
        .flat_map(|i| {
            (0..rows).map(move |j| [i as f32 / (cols - 1) as f32, j as f32 / (rows - 1) as f32])
        })
        .collect();
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_indices(Indices::U32(
        sheet.triangles.iter().flatten().copied().collect(),
    ))
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0_f32; 3]; count])
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0_f32; 3]; count])
    .with_inserted_attribute(Mesh::ATTRIBUTE_TANGENT, vec![[0_f32; 4]; count])
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
}

pub(super) fn unchanged(mesh: &Mesh, points: &[Vec3]) -> bool {
    mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        .unwrap()
        .as_float3()
        .unwrap()
        .iter()
        .copied()
        .eq(points.iter().map(|p| p.to_array()))
}

pub(super) fn deform(
    mesh: &mut Mesh,
    triangles: &[[u32; 3]],
    [_, rows]: [u32; 2],
    scratch: &mut Scratch,
) {
    let points = &scratch.points;
    let normals = &mut scratch.normals;
    normals.clear();
    normals.resize(points.len(), Vec3::ZERO);
    for &tri in triangles {
        let [a, b, c] = tri.map(|id| points[id as usize]);
        let area = (b - a).cross(c - a);
        for id in tri {
            normals[id as usize] += area;
        }
    }
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
    else {
        unreachable!()
    };
    for (dst, p) in positions.iter_mut().zip(points) {
        *dst = p.to_array();
    }
    let Some(VertexAttributeValues::Float32x3(out)) = mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL)
    else {
        unreachable!()
    };
    for (dst, n) in out.iter_mut().zip(normals.iter_mut()) {
        // During a tight fold opposing triangles can cancel at a shared vertex.
        *n = n
            .try_normalize()
            .unwrap_or_else(|| Vec3::from(*dst).try_normalize().unwrap_or(Vec3::NEG_Z));
        *dst = n.to_array();
    }
    let Some(VertexAttributeValues::Float32x4(tangents)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_TANGENT)
    else {
        unreachable!()
    };
    let stride = rows as usize;
    for (i, (dst, n)) in tangents.iter_mut().zip(normals).enumerate() {
        // U follows columns. Rapier's consistent winding takes V down the sheet.
        let left = i.checked_sub(stride).unwrap_or(i);
        let right = if i + stride < points.len() {
            i + stride
        } else {
            i
        };
        let across = points[right] - points[left];
        let t = (across - *n * n.dot(across))
            .try_normalize()
            .unwrap_or_else(|| n.any_orthonormal_vector());
        *dst = t.extend(1.).to_array();
    }
}
