//! What part of its cell a solid cell fills, and the faces that draws.
//!
//! A shape is a few boxes (and a wedge for ramps) in a cell of unit size.
//! `faces` lists what to draw: a face lying on the cell's edge says which
//! direction a whole-cube neighbour would hide it from, and faces that two
//! boxes of one shape press together are dropped. Facing turns the shape a
//! quarter turn at a time about the cell's vertical axis.

/// Which side of the cell a stair or ramp rises towards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Facing {
    #[default]
    South,
    West,
    North,
    East,
}

impl Facing {
    const ALL: [Facing; 4] = [Facing::South, Facing::West, Facing::North, Facing::East];

    pub fn all() -> [Facing; 4] {
        Self::ALL
    }

    fn name(self) -> &'static str {
        match self {
            Facing::South => "south",
            Facing::West => "west",
            Facing::North => "north",
            Facing::East => "east",
        }
    }

    fn turns(self) -> usize {
        Facing::ALL.iter().position(|&f| f == self).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shape {
    #[default]
    Cube,
    /// The lower half.
    Slab,
    /// The upper half.
    TopSlab,
    /// A half-width column through the middle.
    Post,
    /// A low step with the tall half on one side.
    Stair(Facing),
    /// A wedge rising towards one side.
    Ramp(Facing),
    /// Carved on the 8x8x8 lattice: the cell's `grid::Contents` says which
    /// subcells it still fills and what parts sit in the rest. Carving is
    /// saved with those contents, never by this name.
    Carved,
}

/// One flat piece of a shape's surface, in cell units.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub points: Vec<[f32; 3]>,
    pub normal: [f32; 3],
    /// Hidden when the neighbour in this direction is a whole cube.
    pub edge: Option<[i32; 3]>,
}

const EPS: f32 = 1e-4;

impl Shape {
    /// The shape after `quarters` quarter turns of positive yaw (counter-clockwise
    /// seen from above); one step of `Facing` is a quarter turn the other way.
    pub fn yawed(self, quarters: i32) -> Shape {
        let turn = |f: Facing| Facing::ALL[(f.turns() + 3 * quarters.rem_euclid(4) as usize) % 4];
        match self {
            Shape::Stair(f) => Shape::Stair(turn(f)),
            Shape::Ramp(f) => Shape::Ramp(turn(f)),
            other => other,
        }
    }

    pub fn from_name(name: &str) -> Result<Shape, String> {
        let lowered = name.trim().to_ascii_lowercase().replace(['_', '-'], " ");
        let mut words = lowered.split_whitespace();
        let first = words.next().unwrap_or("");
        let (first, second) = match first {
            "top" if words.next() == Some("slab") => ("top slab", words.next()),
            _ => (first, words.next()),
        };
        let facing = || match second {
            None => Ok(Facing::South),
            Some(w) => Facing::ALL
                .into_iter()
                .find(|f| f.name() == w)
                .ok_or_else(|| format!("no side called {w} (south, west, north or east)")),
        };
        match (first, second) {
            ("cube" | "full", None) => Ok(Shape::Cube),
            ("slab", None) => Ok(Shape::Slab),
            ("top slab", None) => Ok(Shape::TopSlab),
            ("post", None) => Ok(Shape::Post),
            ("stair" | "stairs", _) => Ok(Shape::Stair(facing()?)),
            ("ramp", _) => Ok(Shape::Ramp(facing()?)),
            _ => Err(format!(
                "no shape called {}; try cube, slab, top slab, post, stair or ramp (with south, west, north or east)",
                lowered.trim()
            )),
        }
    }

    pub fn name(self) -> String {
        match self {
            Shape::Cube => "cube".to_string(),
            Shape::Slab => "slab".to_string(),
            Shape::TopSlab => "top slab".to_string(),
            Shape::Post => "post".to_string(),
            Shape::Stair(f) => format!("stair {}", f.name()),
            Shape::Ramp(f) => format!("ramp {}", f.name()),
            Shape::Carved => "carved".to_string(),
        }
    }

    fn recipe(self) -> Option<(&'static StockRecipe, Facing)> {
        static CUBE: StockRecipe = StockRecipe::boxes(&[([0; 3], [8; 3])]);
        static SLAB: StockRecipe = StockRecipe::boxes(&[([0; 3], [8, 4, 8])]);
        static TOP: StockRecipe = StockRecipe::boxes(&[([0, 4, 0], [8; 3])]);
        static POST: StockRecipe = StockRecipe::boxes(&[([2, 0, 2], [6, 8, 6])]);
        static STAIR: StockRecipe = StockRecipe::boxes(&[([0; 3], [8, 4, 4]), ([0, 0, 4], [8; 3])]);
        static RAMP: StockRecipe = StockRecipe::new(Primitive::Wedge);
        Some(match self {
            Shape::Cube => (&CUBE, Facing::South),
            Shape::Slab => (&SLAB, Facing::South),
            Shape::TopSlab => (&TOP, Facing::South),
            Shape::Post => (&POST, Facing::South),
            Shape::Stair(f) => (&STAIR, f),
            Shape::Ramp(f) => (&RAMP, f),
            Shape::Carved => return None,
        })
    }

    pub(crate) fn geometry(self) -> Option<&'static Geometry> {
        let (recipe, facing) = self.recipe()?;
        Some(recipe.geometry(facing))
    }

    pub(crate) fn solids(self) -> &'static [Vec<Face>] {
        self.geometry().map_or(&[], |g| &g.parts)
    }

    /// Dynamic assemblies still approximate ramps and carved cells with a full box.
    pub(crate) fn collision_boxes(self) -> Vec<CellBox> {
        match self.geometry() {
            Some(g) if !g.boxes.is_empty() => g.boxes.clone(),
            _ => vec![([0.0; 3], [1.0; 3])],
        }
    }

    pub(crate) fn mask(self) -> Option<crate::subcell::Mask> {
        if self == Self::Cube {
            return Some(crate::subcell::Mask::FULL);
        }
        self.geometry()?.mask
    }

    /// The faces to draw, before any neighbour hides one.
    pub fn faces(self) -> Vec<Face> {
        self.surface().to_vec()
    }

    pub(crate) fn surface(self) -> &'static [Face] {
        self.geometry().map_or(&[], |g| &g.faces)
    }

    pub(crate) fn volume(self) -> Option<f32> {
        if self == Self::Cube {
            return Some(1.0);
        }
        Some(self.geometry()?.volume)
    }
}

type CellBox = ([f32; 3], [f32; 3]);
type EighthBox = ([usize; 3], [usize; 3]);

enum Primitive<'a> {
    Boxes(&'a [EighthBox]),
    Wedge,
}

struct StockRecipe {
    primitive: Primitive<'static>,
    rotations: [std::sync::OnceLock<Geometry>; 4],
}

pub(crate) struct Geometry {
    faces: Vec<Face>,
    parts: Vec<Vec<Face>>,
    boxes: Vec<CellBox>,
    mask: Option<crate::subcell::Mask>,
    volume: f32,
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

impl StockRecipe {
    const fn boxes(boxes: &'static [EighthBox]) -> Self {
        Self::new(Primitive::Boxes(boxes))
    }

    const fn new(primitive: Primitive<'static>) -> Self {
        Self {
            primitive,
            rotations: [const { std::sync::OnceLock::new() }; 4],
        }
    }

    fn geometry(&self, facing: Facing) -> &Geometry {
        let turns = facing.turns();
        self.rotations[turns].get_or_init(|| {
            self.primitive
                .compile(facing)
                .expect("valid stock voxel geometry")
        })
    }
}

impl Primitive<'_> {
    fn compile(&self, facing: Facing) -> Result<Geometry, String> {
        let turns = facing.turns();
        use crate::subcell::{Mask, N};
        let rotate = |faces: Vec<Face>| -> Vec<_> {
            faces.into_iter().map(|face| turned(face, turns)).collect()
        };
        let &Primitive::Boxes(pieces) = self else {
            let faces = rotate(wedge_faces());
            return Ok(Geometry {
                parts: vec![faces.clone()],
                faces,
                boxes: Vec::new(),
                mask: None,
                volume: 0.5,
            });
        };
        if !(1..=8).contains(&pieces.len()) {
            return Err("Invalid solid shape: supply one to eight boxes".into());
        }
        for (i, &(lo, hi)) in pieces.iter().enumerate() {
            if (0..3).any(|a| lo[a] >= hi[a] || hi[a] > N) {
                return Err(format!(
                    "Invalid box {}: use increasing bounds from 0 to {N} on each axis",
                    i + 1
                ));
            }
            for (j, &(other_lo, other_hi)) in pieces[..i].iter().enumerate() {
                if (0..3).all(|a| lo[a] < other_hi[a] && other_lo[a] < hi[a]) {
                    return Err(format!(
                        "Boxes {} and {} overlap: move or resize them so only their boundaries touch",
                        j + 1,
                        i + 1
                    ));
                }
            }
        }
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
        Ok(Geometry {
            faces,
            parts,
            boxes,
            mask: Some(mask),
            volume: mask.fraction(),
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    fn area(face: &Face) -> f32 {
        // Fan area of a convex polygon.
        let p = &face.points;
        (1..p.len() - 1)
            .map(|i| {
                let a = [p[i][0] - p[0][0], p[i][1] - p[0][1], p[i][2] - p[0][2]];
                let b = [
                    p[i + 1][0] - p[0][0],
                    p[i + 1][1] - p[0][1],
                    p[i + 1][2] - p[0][2],
                ];
                let c = [
                    a[1] * b[2] - a[2] * b[1],
                    a[2] * b[0] - a[0] * b[2],
                    a[0] * b[1] - a[1] * b[0],
                ];
                (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt() / 2.0
            })
            .sum()
    }

    #[test]
    fn names_round_trip_and_bad_ones_are_refused() {
        for shape in [
            Shape::Cube,
            Shape::Slab,
            Shape::TopSlab,
            Shape::Post,
            Shape::Stair(Facing::West),
            Shape::Ramp(Facing::East),
            Shape::Ramp(Facing::South),
        ] {
            assert_eq!(Shape::from_name(&shape.name()), Ok(shape), "{shape:?}");
        }
        assert_eq!(Shape::from_name("Top_Slab"), Ok(Shape::TopSlab));
        assert_eq!(Shape::from_name("stair"), Ok(Shape::Stair(Facing::South)));
        assert!(Shape::from_name("ramp up").is_err());
        assert!(Shape::from_name("dome").is_err());
        assert!(Shape::from_name("slab north").is_err());
    }

    #[test]
    fn a_stair_drops_the_faces_its_two_boxes_press_together() {
        let faces = Shape::Stair(Facing::South).faces();
        // Front step 6 - 1 hidden, back block 6 with its front cut to the upper half.
        assert_eq!(faces.len(), 11);
        let front_of_back = faces
            .iter()
            .find(|f| f.normal == [0.0, 0.0, -1.0] && f.points.iter().all(|p| p[2] == 0.5))
            .unwrap();
        assert!((area(front_of_back) - 0.5).abs() < 1e-5);
        // Step 2.0 plus back block 3.5 square cells of surface.
        let total: f32 = faces.iter().map(area).sum();
        assert!((total - 5.5).abs() < 1e-4, "{total}");
    }

    #[test]
    fn a_ramp_has_a_slope_and_triangular_sides() {
        let faces = Shape::Ramp(Facing::South).faces();
        assert_eq!(faces.len(), 5);
        assert_eq!(faces.iter().filter(|f| f.points.len() == 3).count(), 2);
        let slope = faces.iter().find(|f| f.edge.is_none()).unwrap();
        assert!((area(slope) - 2f32.sqrt()).abs() < 1e-5);
    }

    #[test]
    fn facing_turns_the_shape_and_its_edges() {
        for turns in 0..4 {
            let f = Facing::ALL[turns];
            for face in Shape::Ramp(f).faces() {
                // Every point stays inside the cell, and a face on the edge
                // really lies on the plane its edge names.
                assert!(
                    face.points
                        .iter()
                        .flatten()
                        .all(|&c| (-EPS..=1.0 + EPS).contains(&c))
                );
                if let Some(e) = face.edge {
                    let axis = (0..3).find(|&a| e[a] != 0).unwrap();
                    let want = if e[axis] > 0 { 1.0 } else { 0.0 };
                    assert!(
                        face.points.iter().all(|p| (p[axis] - want).abs() < EPS),
                        "{f:?}"
                    );
                }
            }
        }
        // South rises towards +z, east towards +x.
        let high = |s: Shape| {
            let wall = s
                .faces()
                .into_iter()
                .find(|f| f.normal[1] == 0.0 && f.points.len() == 4)
                .unwrap();
            wall.normal
        };
        assert_eq!(high(Shape::Ramp(Facing::South)), [0.0, 0.0, 1.0]);
        assert_eq!(high(Shape::Ramp(Facing::East)), [1.0, 0.0, 0.0]);
    }

    #[test]
    fn l_step_clips_multiple_contacts_without_internal_faces() {
        // Start with the corner piece so the first contact splits the base.
        let boxes: Vec<EighthBox> = serde_json::from_str(
            r#"[
            [[0,0,0], [8,2,8]],
            [[0,2,0], [2,8,2]],
            [[0,2,2], [2,8,8]],
            [[2,2,0], [8,8,2]]
        ]"#,
        )
        .unwrap();
        for facing in Facing::all() {
            let g = Primitive::Boxes(&boxes).compile(facing).unwrap();
            assert_eq!(g.mask.unwrap().count(), 128 + 6 * 28);
            assert_eq!(g.parts.len(), 4);
            for x in 0..8 {
                for z in 0..8 {
                    let origin = [(x as f32 + 0.5) / 8.0, 2.0, (z as f32 + 0.5) / 8.0];
                    let (distance, face) = g.cast(origin, [0.0, -1.0, 0.0], 1.0, 2.0, 2.0).unwrap();
                    let tall = g.mask.unwrap().get(x, 7, z);
                    assert_eq!(distance, if tall { 1.0 } else { 1.75 });
                    assert_eq!(face.unwrap().edge, tall.then_some([0, 1, 0]));
                }
            }
            let inset = g
                .faces
                .iter()
                .filter(|f| f.normal[1] == 1.0 && f.edge.is_none())
                .map(area)
                .sum::<f32>();
            assert_eq!(inset, 36.0 / 64.0);
            assert_eq!(g.faces.iter().map(area).sum::<f32>(), 6.0);
        }
    }

    #[test]
    fn an_inset_post_leaves_a_ring_on_the_base() {
        let recipe = StockRecipe::boxes(&[([0; 3], [8, 2, 8]), ([2, 2, 2], [6, 8, 6])]);
        let g = recipe.geometry(Facing::South);
        let ring: Vec<_> = g
            .faces
            .iter()
            .filter(|f| f.normal[1] == 1.0 && f.edge.is_none())
            .collect();
        assert_eq!(ring.len(), 4);
        assert_eq!(ring.into_iter().map(area).sum::<f32>(), 0.75);
    }

    #[test]
    fn box_validation_precedes_rotation_and_mask_generation() {
        let check = |pieces: &[EighthBox]| Primitive::Boxes(pieces).compile(Facing::West);
        assert!(check(&[]).is_err());
        assert!(check(&[([0; 3], [8, 0, 8])]).is_err());
        assert!(check(&[([2; 3], [1; 3])]).is_err());
        assert!(check(&[([0; 3], [8, 8, 9])]).is_err());
        assert!(check(&[([0; 3], [5; 3]), ([4; 3], [8; 3])]).is_err());
        let strips: Vec<_> = (0..8).map(|x| ([x, 0, 0], [x + 1, 8, 8])).collect();
        assert_eq!(check(&strips).unwrap().volume, 1.0);
        assert!(
            check(&[([0; 3], [1; 3]); 9])
                .err()
                .unwrap()
                .contains("eight")
        );
    }
}
