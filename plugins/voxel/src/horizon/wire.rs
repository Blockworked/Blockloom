//! Each rectangle travels as two opposite corners. The renderer restores the other two and winding.
use super::*;

pub(super) fn encode(pieces: &[Batch]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pieces.iter().map(|p| p.mesh.len() * 8 + 48).sum());
    for piece in pieces {
        let flags =
            piece.face as u32 | (piece.solid as u32) << 8 | (piece.page.is_some() as u32) << 9;
        for word in [piece.mesh.len() as u32, piece.base as u32, flags]
            .into_iter()
            .chain(piece.page.unwrap_or_default().map(|x| x as u32))
            .chain(piece.bounds.center.to_array().map(f32::to_bits))
            .chain(piece.bounds.half_extents.to_array().map(f32::to_bits))
        {
            out.extend_from_slice(&word.to_le_bytes());
        }
        for &[a, _, c, _] in &piece.mesh {
            out.extend_from_slice(&a.to_le_bytes());
            out.extend_from_slice(&c.to_le_bytes());
        }
    }
    out
}

fn rectangle(a: u32, c: u32) -> Option<[u32; 4]> {
    // Move along a horizontal edge to keep the water shade of each endpoint.
    let end = c & 0x3fffff;
    if end >= 129 * 129 * 129 {
        return None;
    }
    let delta = end.checked_sub(a & 0x3fffff)?;
    let dx = delta % 129;
    let dz = delta / 16641 * 16641;
    // The lattice has a constant x, z or y coordinate on each face.
    Some(if dx == 0 {
        [a, c - dz, c, a + dz]
    } else if dz == 0 {
        [a, a + dx, c, c - dx]
    } else {
        [a, a + dz, c, c - dz]
    })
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
        if n == 0 || flags & 255 >= 6 {
            return None;
        }
        let words = data.split_off(..n.checked_mul(8)?)?.as_chunks::<4>().0;
        let mut quads = Vec::with_capacity(n);
        for &[a, c] in words.as_chunks::<2>().0 {
            quads.push(rectangle(u32::from_le_bytes(a), u32::from_le_bytes(c))?);
        }
        pieces.push(Piece {
            mesh: geometry(quads),
            bytes: upload_bytes(n),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagonals_restore_all_faces_and_water_levels() {
        for id in (1..=42).chain([44, 255, 65534]) {
            for face in 0..6 {
                for shade in 0..4 {
                    let mut surface = Surface::default();
                    surface.face([3, 7, 13], [128, 128, 128], face, id, shade);
                    let quad = surface.quads[0];
                    if id <= 42 {
                        assert_eq!(orientation(quad[0]), face as u32);
                    }
                    assert_eq!(rectangle(quad[0], quad[2]), Some(quad));
                }
            }
        }
        assert!(rectangle(3, 2).is_none());
        assert!(rectangle(0, 129 * 129 * 129).is_none());
    }

    #[test]
    fn compact_tiles_keep_index_width_and_upload_cost() {
        let mut surface = Surface::default();
        surface.face([0; 3], [1; 3], 0, 1, 0);
        surface.face([2; 3], [4; 3], 5, 41, 1);
        for n in [16384, 16385] {
            let quads = surface.quads.iter().copied().cycle().take(n).collect();
            let piece = Batch {
                mesh: quads,
                bytes: upload_bytes(n),
                base: -128,
                page: Some([-1, 0, 2]),
                bounds: default(),
                face: 3,
                solid: true,
            };
            let encoded = encode(std::slice::from_ref(&piece));
            assert_eq!(encoded.len(), 48 + 8 * n);
            let result = decode(&encoded).unwrap().pop().unwrap();
            assert_eq!(result.page, piece.page);
            assert_eq!(result.base, piece.base);
            assert_eq!(result.bytes, n * if n == 16384 { 28 } else { 40 });
            let index = result.mesh.indices().unwrap();
            assert_eq!(matches!(index, Indices::U16(_)), n == 16384);
            assert_eq!(
                index.iter().take(12).collect::<Vec<_>>(),
                [0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7]
            );
            assert_eq!(index.iter().max(), Some(n * 4 - 1));
        }
    }
}
