//! Packed horizon geometry. Vertex count determines both index count and width.
use super::*;
use blockloom_engine::bevy::mesh::VertexAttributeValues;

pub(super) fn encode(pieces: &[Piece]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(pieces.iter().map(|p| p.bytes + 48).sum());
    for piece in pieces {
        let VertexAttributeValues::Uint32(corners) = piece.mesh.attribute(CORNER)? else {
            return None;
        };
        let flags =
            piece.face as u32 | (piece.solid as u32) << 8 | (piece.page.is_some() as u32) << 9;
        for word in [corners.len() as u32, piece.base as u32, flags]
            .into_iter()
            .chain(piece.page.unwrap_or_default().map(|x| x as u32))
            .chain(piece.bounds.center.to_array().map(f32::to_bits))
            .chain(piece.bounds.half_extents.to_array().map(f32::to_bits))
        {
            out.extend_from_slice(&word.to_le_bytes());
        }
        for &corner in corners {
            out.extend_from_slice(&corner.to_le_bytes());
        }
        match piece.mesh.indices()? {
            Indices::U16(indices) => {
                for &index in indices {
                    out.extend_from_slice(&index.to_le_bytes());
                }
            }
            Indices::U32(indices) => {
                for &index in indices {
                    out.extend_from_slice(&index.to_le_bytes());
                }
            }
        }
    }
    Some(out)
}

pub(super) fn decode(mut data: &[u8]) -> Option<Vec<Piece>> {
    let mut pieces = Vec::new();
    while !data.is_empty() {
        let [count, base, flags, x, y, z, cx, cy, cz, hx, hy, hz] = data
            .split_off(..48)?
            .as_chunks::<4>()
            .0
            .first_chunk::<12>()?
            .map(u32::from_le_bytes);
        let n = count as usize;
        if n == 0 || !n.is_multiple_of(4) || flags & 255 >= 6 {
            return None;
        }
        let vertices = data.split_off(..n.checked_mul(4)?)?;
        let corners = vertices
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes)
            .collect::<Vec<_>>();
        let len = n / 4 * 6;
        let before = data.len();
        let indices = if n <= 65536 {
            Indices::U16(
                data.split_off(..len * 2)?
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect(),
            )
        } else {
            Indices::U32(
                data.split_off(..len.checked_mul(4)?)?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(u32::from_le_bytes)
                    .collect(),
            )
        };
        let mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(CORNER, corners)
        .with_inserted_indices(indices);
        pieces.push(Piece {
            mesh,
            bytes: vertices.len() + before - data.len(),
            base: base as i32,
            page: (flags & 512 != 0).then_some([x, y, z].map(|v| v as i32)),
            face: (flags & 255) as usize,
            solid: flags & 256 != 0,
            bounds: Aabb {
                center: [cx, cy, cz].map(f32::from_bits).into(),
                half_extents: [hx, hy, hz].map(f32::from_bits).into(),
            },
        });
    }
    Some(pieces)
}
