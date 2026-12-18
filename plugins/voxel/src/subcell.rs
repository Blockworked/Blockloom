//! Which eighths of a cell along each axis something fills: the 8x8x8
//! lattice carved cells and the parts set into them share.
//!
//! A [`Mask`] is 512 bits, one per subcell, indexed `(z * 8 + y) * 8 + x`.
//! Ordinary cells never hold one; only a carved cell keeps the host's mask
//! and one per part (see `grid::Contents`). Because every mask sits on the
//! same lattice, two materials in one cell meet along whole subcell faces,
//! so [`faces`] can draw exactly the boundary between them with no clipping.

use crate::shape::{Face, Shape};

/// Subcells along one axis.
pub const N: usize = 8;
const CELLS: usize = N * N * N;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Mask(pub [u64; 8]);

fn index(x: usize, y: usize, z: usize) -> usize {
    (z * N + y) * N + x
}

impl Mask {
    pub const EMPTY: Mask = Mask([0; 8]);
    pub const FULL: Mask = Mask([u64::MAX; 8]);

    /// The subcells in the box from `lo` (inclusive) to `hi` (exclusive),
    /// in eighths of the cell.
    pub fn block(lo: [usize; 3], hi: [usize; 3]) -> Mask {
        let mut mask = Mask::EMPTY;
        for z in lo[2]..hi[2].min(N) {
            for y in lo[1]..hi[1].min(N) {
                for x in lo[0]..hi[0].min(N) {
                    mask.insert(x, y, z);
                }
            }
        }
        mask
    }

    /// The subcells a built-in shape fills, or `None` for a ramp, whose
    /// slope doesn't sit on the lattice.
    pub fn of_shape(shape: Shape) -> Option<Mask> {
        use crate::shape::Facing;
        let half = N / 2;
        Some(match shape {
            Shape::Cube => Mask::FULL,
            Shape::Slab => Mask::block([0; 3], [N, half, N]),
            Shape::TopSlab => Mask::block([0, half, 0], [N; 3]),
            Shape::Post => Mask::block([2, 0, 2], [6, N, 6]),
            Shape::Stair(facing) => {
                let low = Mask::block([0; 3], [N, half, N]);
                let tall = match facing {
                    Facing::South => Mask::block([0, 0, half], [N; 3]),
                    Facing::North => Mask::block([0; 3], [N, N, half]),
                    Facing::West => Mask::block([0; 3], [half, N, N]),
                    Facing::East => Mask::block([half, 0, 0], [N; 3]),
                };
                low.or(tall)
            }
            Shape::Ramp(_) | Shape::Carved => return None,
        })
    }

    pub fn get(&self, x: usize, y: usize, z: usize) -> bool {
        let i = index(x, y, z);
        self.0[i / 64] >> (i % 64) & 1 == 1
    }

    fn get_signed(&self, p: [i32; 3]) -> bool {
        p.iter().all(|c| (0..N as i32).contains(c))
            && self.get(p[0] as usize, p[1] as usize, p[2] as usize)
    }

    pub fn insert(&mut self, x: usize, y: usize, z: usize) {
        let i = index(x, y, z);
        self.0[i / 64] |= 1 << (i % 64);
    }

    pub fn or(self, other: Mask) -> Mask {
        Mask(std::array::from_fn(|i| self.0[i] | other.0[i]))
    }

    pub fn and(self, other: Mask) -> Mask {
        Mask(std::array::from_fn(|i| self.0[i] & other.0[i]))
    }

    pub fn without(self, other: Mask) -> Mask {
        Mask(std::array::from_fn(|i| self.0[i] & !other.0[i]))
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|w| *w == 0)
    }

    pub fn is_full(&self) -> bool {
        self.0.iter().all(|w| *w == u64::MAX)
    }

    pub fn overlaps(&self, other: &Mask) -> bool {
        !self.and(*other).is_empty()
    }

    pub fn count(&self) -> u32 {
        self.0.iter().map(|w| w.count_ones()).sum()
    }

    /// The fraction of the cell it fills.
    pub fn fraction(&self) -> f32 {
        self.count() as f32 / CELLS as f32
    }
    /// Its separate pieces, each a set of subcells joined face to face,
    /// ordered by their lowest subcell.
    pub fn pieces(&self) -> Vec<Mask> {
        let mut left = *self;
        let mut pieces = Vec::new();
        for start in Mask::low_order() {
            let [x, y, z] = start;
            if !left.get(x, y, z) {
                continue;
            }
            let mut piece = Mask::EMPTY;
            let mut stack = vec![start.map(|c| c as i32)];
            piece.insert(x, y, z);
            left = left.without(piece);
            while let Some(p) = stack.pop() {
                for d in [
                    [1, 0, 0],
                    [-1, 0, 0],
                    [0, 1, 0],
                    [0, -1, 0],
                    [0, 0, 1],
                    [0, 0, -1],
                ] {
                    let q = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
                    if left.get_signed(q) {
                        let q_ = q.map(|c| c as usize);
                        left = left.without(Mask::single(q_));
                        piece.insert(q_[0], q_[1], q_[2]);
                        stack.push(q);
                    }
                }
            }
            pieces.push(piece);
        }
        pieces
    }

    /// Its `count` lowest subcells: bottom layer first, and across a layer
    /// in a fixed order, so the same pocket always settles the same way.
    pub fn lowest(&self, count: u32) -> Mask {
        let mut out = Mask::EMPTY;
        let mut left = count;
        for [x, y, z] in Mask::low_order() {
            if left == 0 {
                break;
            }
            if self.get(x, y, z) {
                out.insert(x, y, z);
                left -= 1;
            }
        }
        out
    }

    /// The layer of subcells at `at` along `axis`.
    pub fn layer(axis: usize, at: usize) -> Mask {
        let mut lo = [0; 3];
        let mut hi = [N; 3];
        lo[axis] = at;
        hi[axis] = at + 1;
        Mask::block(lo, hi)
    }

    /// Turned `quarters` quarter turns of positive yaw about the cell's up
    /// axis: `(x, z)` goes to `(z, N - 1 - x)` each step.
    pub fn yawed(&self, quarters: i32) -> Mask {
        let quarters = quarters.rem_euclid(4);
        if quarters == 0 {
            return *self;
        }
        let mut out = Mask::EMPTY;
        for [x, y, z] in self.cells() {
            let (mut px, mut pz) = (x, z);
            for _ in 0..quarters {
                (px, pz) = (pz, N - 1 - px);
            }
            out.insert(px, y, pz);
        }
        out
    }

    /// Mirrored along `axis`, so a cell's face layer lands where the
    /// neighbour across that face keeps its own.
    pub fn flipped(&self, axis: usize) -> Mask {
        let mut out = Mask::EMPTY;
        for [x, y, z] in self.cells() {
            let mut p = [x, y, z];
            p[axis] = N - 1 - p[axis];
            out.insert(p[0], p[1], p[2]);
        }
        out
    }

    /// Its subcells, bottom layer first.
    pub fn cells(&self) -> impl Iterator<Item = [usize; 3]> + '_ {
        Mask::low_order().filter(|&[x, y, z]| self.get(x, y, z))
    }

    fn single(p: [usize; 3]) -> Mask {
        let mut m = Mask::EMPTY;
        m.insert(p[0], p[1], p[2]);
        m
    }

    /// Every subcell, bottom layer first, then by z, then by x.
    fn low_order() -> impl Iterator<Item = [usize; 3]> {
        (0..N).flat_map(|y| (0..N).flat_map(move |z| (0..N).map(move |x| [x, y, z])))
    }
}

/// The faces `mask` shows: every subcell face whose neighbour inside the
/// cell is neither `mask` itself nor in `covers` (other opaque solids in the
/// cell). Faces on the cell's edge carry that direction, so a whole-cube
/// neighbour still hides them. Coplanar faces merge into rectangles.
pub fn faces(mask: &Mask, covers: &Mask) -> Vec<Face> {
    let hidden = mask.or(*covers);
    let unit = 1.0 / N as f32;
    let mut out = Vec::new();
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for side in [-1i32, 1] {
            for layer in 0..N {
                // Which subcells of this layer show a face on this side.
                let mut open = [[false; N]; N];
                for (a, row) in open.iter_mut().enumerate() {
                    for (b, slot) in row.iter_mut().enumerate() {
                        let mut p = [0i32; 3];
                        p[axis] = layer as i32;
                        p[u] = a as i32;
                        p[v] = b as i32;
                        if !mask.get_signed(p) {
                            continue;
                        }
                        let mut q = p;
                        q[axis] += side;
                        *slot = !hidden.get_signed(q);
                    }
                }
                let on_edge = (side < 0 && layer == 0) || (side > 0 && layer == N - 1);
                let plane = if side > 0 { layer + 1 } else { layer } as f32 * unit;
                for (a0, b0, a1, b1) in rectangles(&mut open) {
                    let corner = |a: usize, b: usize| {
                        let mut p = [0.0; 3];
                        p[axis] = plane;
                        p[u] = a as f32 * unit;
                        p[v] = b as f32 * unit;
                        p
                    };
                    let mut points = vec![
                        corner(a0, b0),
                        corner(a1, b0),
                        corner(a1, b1),
                        corner(a0, b1),
                    ];
                    // (u, v, axis) is right-handed, so this winds outward
                    // along +axis; flip it for the -axis side.
                    if side < 0 {
                        points.reverse();
                    }
                    let mut normal = [0.0; 3];
                    normal[axis] = side as f32;
                    let mut edge = [0; 3];
                    edge[axis] = side;
                    out.push(Face {
                        points,
                        normal,
                        edge: on_edge.then_some(edge),
                    });
                }
            }
        }
    }
    out
}

/// Greedy rectangles over a grid of open slots, clearing what it takes:
/// `(a0, b0, a1, b1)` with exclusive upper bounds.
fn rectangles(open: &mut [[bool; N]; N]) -> Vec<(usize, usize, usize, usize)> {
    let mut out = Vec::new();
    for a in 0..N {
        for b in 0..N {
            if !open[a][b] {
                continue;
            }
            let mut b1 = b + 1;
            while b1 < N && open[a][b1] {
                b1 += 1;
            }
            let mut a1 = a + 1;
            while a1 < N && (b..b1).all(|y| open[a1][y]) {
                a1 += 1;
            }
            for row in open.iter_mut().take(a1).skip(a) {
                for slot in row.iter_mut().take(b1).skip(b) {
                    *slot = false;
                }
            }
            out.push((a, b, a1, b1));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(faces: &[Face]) -> f32 {
        faces
            .iter()
            .map(|f| {
                let p = &f.points;
                let d1 = [0, 1, 2].map(|a| p[1][a] - p[0][a]);
                let d2 = [0, 1, 2].map(|a| p[3][a] - p[0][a]);
                let c = [
                    d1[1] * d2[2] - d1[2] * d2[1],
                    d1[2] * d2[0] - d1[0] * d2[2],
                    d1[0] * d2[1] - d1[1] * d2[0],
                ];
                // Winding agrees with the normal.
                let dot: f32 = (0..3).map(|a| c[a] * f.normal[a]).sum();
                assert!(dot > 0.0, "a face winds inward: {f:?}");
                dot
            })
            .sum()
    }

    /// The 2x2x2 recess in the middle of the top, as eighths.
    fn recess(depth: usize) -> Mask {
        Mask::block([3, N - depth, 3], [5, N, 5])
    }

    #[test]
    fn a_whole_cube_shows_its_six_sides_as_six_edge_faces() {
        let faces = faces(&Mask::FULL, &Mask::EMPTY);
        assert_eq!(faces.len(), 6);
        assert!(faces.iter().all(|f| f.edge.is_some()));
        assert!((area(&faces) - 6.0).abs() < 1e-4);
    }

    #[test]
    fn a_mask_turns_with_its_shape_and_returns_after_four_quarters() {
        let single = Mask::block([0, 2, 0], [1, 3, 1]);
        assert_eq!(single.yawed(1), Mask::block([0, 2, 7], [1, 3, 8]));
        assert_eq!(single.yawed(4), single);
        assert_eq!(single.yawed(-1), single.yawed(3));
        for shape in [
            Shape::Cube,
            Shape::Slab,
            Shape::TopSlab,
            Shape::Post,
            Shape::Stair(crate::shape::Facing::South),
            Shape::Stair(crate::shape::Facing::West),
        ] {
            let mask = Mask::of_shape(shape).unwrap();
            for quarters in 0..4 {
                assert_eq!(
                    mask.yawed(quarters),
                    Mask::of_shape(shape.yawed(quarters)).unwrap(),
                    "{shape:?} turned {quarters}"
                );
            }
        }
    }

    #[test]
    fn shapes_on_the_lattice_match_their_volume() {
        assert_eq!(Mask::of_shape(Shape::Slab).unwrap().fraction(), 0.5);
        assert_eq!(Mask::of_shape(Shape::Post).unwrap().fraction(), 0.25);
        assert_eq!(
            Mask::of_shape(Shape::Stair(crate::shape::Facing::North))
                .unwrap()
                .fraction(),
            0.75
        );
        assert!(Mask::of_shape(Shape::Ramp(crate::shape::Facing::North)).is_none());
    }

    /// The research's recess areas: a flush opaque insert restores the
    /// outer surface, a sunken one adds the walls it exposes.
    #[test]
    fn a_recess_shows_its_walls_and_a_flush_insert_hides_them() {
        let stone = Mask::FULL.without(recess(2));
        let open = area(&faces(&stone, &Mask::EMPTY));
        // Six sides, less the 2x2 hole, plus four 2x2 walls and the floor.
        assert!((open - (6.0 - 4.0 / 64.0 + 16.0 / 64.0 + 4.0 / 64.0)).abs() < 1e-4);

        let copper = recess(2);
        let with_copper = area(&faces(&stone, &copper)) + area(&faces(&copper, &stone));
        assert!((with_copper - 6.0).abs() < 1e-4, "{with_copper}");
        let top: f32 = area(
            &faces(&copper, &stone)
                .into_iter()
                .filter(|f| f.normal == [0.0, 1.0, 0.0])
                .collect::<Vec<_>>(),
        );
        assert!((top - 4.0 / 64.0).abs() < 1e-4);

        // Lower the insert one step: the stone rim above it shows.
        let low = Mask::block([3, N - 2, 3], [5, N - 1, 5]);
        let sunk = area(&faces(&stone, &low)) + area(&faces(&low, &stone));
        assert!((sunk - (6.0 + 8.0 / 64.0)).abs() < 1e-4, "{sunk}");

        // A clear insert covers nothing: the stone walls behind it stay.
        assert!((area(&faces(&stone, &Mask::EMPTY)) - open).abs() < 1e-4);
    }

    #[test]
    fn only_faces_on_the_cell_boundary_can_be_hidden_by_a_neighbour() {
        let stone = Mask::FULL.without(recess(2));
        for face in faces(&stone, &Mask::EMPTY) {
            let on_boundary = face
                .points
                .iter()
                .all(|p| (0..3).any(|a| face.normal[a] != 0.0 && (p[a] == 0.0 || p[a] == 1.0)));
            assert_eq!(face.edge.is_some(), on_boundary, "{face:?}");
        }
    }
}
