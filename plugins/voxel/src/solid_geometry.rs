//! The cell-local geometry shared by the editor, mesher and precise picker.
use super::solid_format::{self, EighthBox, Facing};

/// Subcells along one axis.
pub const N: usize = solid_format::SIDE;
const CELLS: usize = N * N * N;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Mask(pub [u64; 8]);

fn index(x: usize, y: usize, z: usize) -> usize {
    (z * N + y) * N + x
}

impl Mask {
    pub const EMPTY: Mask = Mask([0; 8]);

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

    pub fn get(&self, x: usize, y: usize, z: usize) -> bool {
        let i = index(x, y, z);
        self.0[i / 64] >> (i % 64) & 1 == 1
    }

    pub fn insert(&mut self, x: usize, y: usize, z: usize) {
        let i = index(x, y, z);
        self.0[i / 64] |= 1 << (i % 64);
    }

    pub fn or(self, other: Mask) -> Mask {
        Mask(std::array::from_fn(|i| self.0[i] | other.0[i]))
    }

    pub fn count(&self) -> u32 {
        self.0.iter().map(|w| w.count_ones()).sum()
    }

    /// The fraction of the cell it fills.
    pub fn fraction(&self) -> f32 {
        self.count() as f32 / CELLS as f32
    }
}
/// One flat piece of a shape's surface, in cell units.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub points: Vec<[f32; 3]>,
    pub normal: [f32; 3],
    /// Hidden when the neighbour in this direction is a whole cube.
    pub edge: Option<[i32; 3]>,
}

pub(crate) const EPS: f32 = 1e-4;

pub(crate) type CellBox = ([f32; 3], [f32; 3]);

pub(crate) enum Primitive<'a> {
    Boxes(&'a [EighthBox]),
    Wedge,
}

pub(crate) struct Geometry {
    pub faces: Vec<Face>,
    pub parts: Vec<Vec<Face>>,
    pub boxes: Vec<CellBox>,
    pub mask: Option<Mask>,
    pub volume: f32,
    pub center: [f32; 3],
}

impl Geometry {
    pub(crate) fn cast(
        &self,
        origin: [f32; 3],
        dir: [f32; 3],
        start: f32,
        end: f32,
        reach: f32,
    ) -> Option<(f32, Option<&Face>)> {
        self.parts
            .iter()
            .filter_map(|part| clip_solid(part, origin, dir, start, end, reach))
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }
}

/// Clip to one convex piece. Preserve its entering plane when the grid
/// walk lands on the same boundary a few ulps late.
fn clip_solid(
    faces: &[Face],
    origin: [f32; 3],
    dir: [f32; 3],
    start: f32,
    end: f32,
    reach: f32,
) -> Option<(f32, Option<&Face>)> {
    let mut near = 0.0;
    let mut far = reach;
    let mut entry = None;
    for face in faces {
        let dot =
            |v: [f32; 3]| v[0] * face.normal[0] + v[1] * face.normal[1] + v[2] * face.normal[2];
        let gap = dot([0, 1, 2].map(|a| face.points[0][a] - origin[a]));
        let speed = dot(dir);
        if speed == 0.0 {
            if gap < 0.0 {
                return None;
            }
            continue;
        }
        let t = gap / speed;
        if speed < 0.0 {
            if t > near {
                near = t;
                entry = Some(face);
            }
        } else {
            far = far.min(t);
        }
        if near > far {
            return None;
        }
    }
    (near <= end + 1e-5 && far >= start - 1e-5).then_some((near, entry))
}

pub(crate) fn compile_solid(data: &solid_format::Primitive) -> Result<[Geometry; 4], String> {
    let primitive = match data {
        solid_format::Primitive::Boxes(boxes) => Primitive::Boxes(boxes),
        solid_format::Primitive::Wedge => Primitive::Wedge,
        solid_format::Primitive::Extrusion(prism) => {
            prism.check()?;
            return Ok(Facing::ALL.map(|f| extrude(prism, f.turns())));
        }
    };
    let [south, west, north, east] = Facing::ALL.map(|f| primitive.compile(f));
    Ok([south?, west?, north?, east?])
}

impl Primitive<'_> {
    pub(crate) fn compile(&self, facing: Facing) -> Result<Geometry, String> {
        let turns = facing.turns();

        let rotate = |faces: Vec<Face>| -> Vec<_> {
            faces.into_iter().map(|face| turned(face, turns)).collect()
        };
        let &Primitive::Boxes(pieces) = self else {
            let faces = rotate(wedge_faces());
            let mut center = [0.5, 1. / 3., 2. / 3.];
            for _ in 0..turns {
                center = [1. - center[2], center[1], center[0]];
            }
            return Ok(Geometry {
                center,
                parts: vec![faces.clone()],
                faces,
                boxes: Vec::new(),
                mask: None,
                volume: 0.5,
            });
        };
        solid_format::check_boxes(pieces)?;
        let unit = |p: [usize; 3]| p.map(|v| v as f32 / N as f32);
        let mut boxes: Vec<_> = pieces
            .iter()
            .map(|&(lo, hi)| (unit(lo), unit(hi)))
            .collect();
        let faces = rotate(boxes_faces(&boxes));
        let parts = boxes
            .iter()
            .map(|b| rotate(boxes_faces(std::slice::from_ref(b))))
            .collect();
        let mut mask = Mask::EMPTY;
        for (&(mut lo, mut hi), b) in pieces.iter().zip(&mut boxes) {
            for _ in 0..turns {
                (lo, hi) = ([N - hi[2], lo[1], lo[0]], [N - lo[2], hi[1], hi[0]]);
            }
            *b = (unit(lo), unit(hi));
            mask = mask.or(Mask::block(lo, hi));
        }
        let mut center = [0.; 3];
        for &(lo, hi) in &boxes {
            let volume = (0..3).map(|a| hi[a] - lo[a]).product::<f32>();
            for a in 0..3 {
                center[a] += volume * (lo[a] + hi[a]) * 0.5;
            }
        }
        Ok(Geometry {
            center: center.map(|m| m / mask.fraction()),
            faces,
            parts,
            boxes,
            mask: Some(mask),
            volume: mask.fraction(),
        })
    }
}

fn extrude(prism: &solid_format::Prism, turns: usize) -> Geometry {
    let unit = |n| f32::from(n) / f32::from(solid_format::SCALE);
    let [lo, hi] = prism.y.map(unit);
    let vertices: Vec<_> = prism.polygon.iter().map(|p| p.map(unit)).collect();
    let mut faces = Vec::with_capacity(vertices.len() + 2);
    let mut twice_area = 0.;
    let mut moment = [0.; 2];
    for (i, &[x, z]) in vertices.iter().enumerate() {
        let [u, v] = vertices[(i + 1) % vertices.len()];
        let (dx, dz) = (u - x, v - z);
        let length = (dx * dx + dz * dz).sqrt();
        let normal = [dz / length, 0., -dx / length];
        let edge = if x == u && (x == 0. || x == 1.) {
            Some([if x == 0. { -1 } else { 1 }, 0, 0])
        } else if z == v && (z == 0. || z == 1.) {
            Some([0, 0, if z == 0. { -1 } else { 1 }])
        } else {
            None
        };
        faces.push(Face {
            points: vec![[x, lo, z], [x, hi, z], [u, hi, v], [u, lo, v]],
            normal,
            edge,
        });
        let [x, z, u, v] = [x, z, u, v].map(f64::from);
        let cross = x * v - u * z;
        twice_area += cross;
        moment[0] += (x + u) * cross;
        moment[1] += (z + v) * cross;
    }
    for (y, sign, boundary) in [(lo, -1, lo == 0.), (hi, 1, hi == 1.)] {
        let mut points: Vec<_> = vertices.iter().map(|&[x, z]| [x, y, z]).collect();
        if sign > 0 {
            points.reverse();
        }
        faces.push(Face {
            points,
            normal: [0., sign as f32, 0.],
            edge: boundary.then_some([0, sign, 0]),
        });
    }
    let [x, z] = moment.map(|n| (n / (3. * twice_area)) as f32);
    let mut center = [x, (lo + hi) * 0.5, z];
    for _ in 0..turns {
        center = [1. - center[2], center[1], center[0]];
    }
    let faces: Vec<_> = faces.into_iter().map(|face| turned(face, turns)).collect();
    Geometry {
        center,
        volume: (twice_area * 0.5) as f32 * (hi - lo),
        parts: vec![faces.clone()],
        faces,
        boxes: Vec::new(),
        mask: None,
    }
}

/// A quarter turn about the cell's vertical axis, `n` times: (x, z) goes to
/// (1 - z, x), and a direction to (-z, x).
fn turned(mut face: Face, n: usize) -> Face {
    for _ in 0..n {
        for p in &mut face.points {
            *p = [1.0 - p[2], p[1], p[0]];
        }
        face.normal = [-face.normal[2], face.normal[1], face.normal[0]];
        face.edge = face.edge.map(|e| [-e[2], e[1], e[0]]);
    }
    face
}

type Rect = ([f32; 2], [f32; 2]);

/// Peel off up to four strips around a coplanar contact.
fn subtract(mut rect: Rect, cut: Rect, out: &mut Vec<Rect>) {
    if (0..2).any(|d| cut.0[d] >= rect.1[d] || cut.1[d] <= rect.0[d]) {
        out.push(rect);
        return;
    }
    for d in 0..2 {
        if rect.0[d] < cut.0[d] {
            let mut strip = rect;
            strip.1[d] = cut.0[d];
            out.push(strip);
            rect.0[d] = cut.0[d];
        }
        if rect.1[d] > cut.1[d] {
            let mut strip = rect;
            strip.0[d] = cut.1[d];
            out.push(strip);
            rect.1[d] = cut.1[d];
        }
    }
}

/// Every outward face of a set of boxes that do not overlap, with the faces
/// they press together taken out.
fn boxes_faces(boxes: &[CellBox]) -> Vec<Face> {
    let mut out = Vec::new();
    for (i, (lo, hi)) in boxes.iter().enumerate() {
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for sign in [1i32, -1] {
                let plane = if sign > 0 { hi[axis] } else { lo[axis] };
                let mut visible = vec![([lo[u], lo[v]], [hi[u], hi[v]])];
                for (j, (olo, ohi)) in boxes.iter().enumerate() {
                    if i == j {
                        continue;
                    }
                    let other_plane = if sign > 0 { olo[axis] } else { ohi[axis] };
                    if (other_plane - plane).abs() > EPS {
                        continue;
                    }
                    let theirs: Rect = ([olo[u], olo[v]], [ohi[u], ohi[v]]);
                    for rect in std::mem::take(&mut visible) {
                        subtract(rect, theirs, &mut visible);
                    }
                }
                let corner = |a: f32, b: f32| {
                    let mut p = [0.0; 3];
                    p[axis] = plane;
                    p[u] = a;
                    p[v] = b;
                    p
                };
                let mut normal = [0.0; 3];
                normal[axis] = sign as f32;
                let on_edge = if sign > 0 {
                    plane >= 1.0 - EPS
                } else {
                    plane <= EPS
                };
                let mut edge = [0; 3];
                edge[axis] = sign;
                for rect in visible {
                    out.push(Face {
                        points: vec![
                            corner(rect.0[0], rect.0[1]),
                            corner(rect.1[0], rect.0[1]),
                            corner(rect.1[0], rect.1[1]),
                            corner(rect.0[0], rect.1[1]),
                        ],
                        normal,
                        edge: on_edge.then_some(edge),
                    });
                }
            }
        }
    }
    out
}

/// The wedge that rises towards +z: low at z = 0, a full wall at z = 1.
fn wedge_faces() -> Vec<Face> {
    let s = std::f32::consts::FRAC_1_SQRT_2;
    vec![
        Face {
            points: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 0.0, 1.0],
                [0.0, 0.0, 1.0],
            ],
            normal: [0.0, -1.0, 0.0],
            edge: Some([0, -1, 0]),
        },
        Face {
            points: vec![
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
                [1.0, 1.0, 1.0],
                [0.0, 1.0, 1.0],
            ],
            normal: [0.0, 0.0, 1.0],
            edge: Some([0, 0, 1]),
        },
        Face {
            points: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 1.0]],
            normal: [-1.0, 0.0, 0.0],
            edge: Some([-1, 0, 0]),
        },
        Face {
            points: vec![[1.0, 0.0, 0.0], [1.0, 1.0, 1.0], [1.0, 0.0, 1.0]],
            normal: [1.0, 0.0, 0.0],
            edge: Some([1, 0, 0]),
        },
        Face {
            points: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 1.0],
                [0.0, 1.0, 1.0],
            ],
            normal: [0.0, s, -s],
            edge: None,
        },
    ]
}
