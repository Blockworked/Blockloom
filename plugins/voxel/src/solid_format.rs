//! Data shared by .blockdef authoring and VOXEL's solid compiler.

use serde::{Deserialize, Serialize};

pub const MAX_SOLIDS: usize = 256;
pub const SIDE: usize = 8;
pub type EighthBox = ([usize; 3], [usize; 3]);
pub const SCALE: u16 = 4096;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Extrusion {
    pub polygon: Vec<[f64; 2]>,
    pub y: [f64; 2],
}

/// Exact fixed-point recipe, with positive XZ area and the least vertex first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prism {
    pub polygon: Vec<[u16; 2]>,
    pub y: [u16; 2],
}

fn cross(a: [u16; 2], b: [u16; 2], c: [u16; 2]) -> i64 {
    let [ax, az] = a.map(i64::from);
    let [bx, bz] = b.map(i64::from);
    let [cx, cz] = c.map(i64::from);
    (bx - ax) * (cz - az) - (bz - az) * (cx - ax)
}

impl Extrusion {
    fn recipe(&self) -> Result<Prism, String> {
        fn unit(n: f64) -> Result<u16, String> {
            let value = n * f64::from(SCALE);
            if !(0.0..=1.0).contains(&n) || value.fract() != 0.0 {
                return Err(
                    "Invalid extrusion coordinate: use multiples of 1/4096 from 0 to 1".into(),
                );
            }
            Ok(value as u16)
        }
        if !(3..=8).contains(&self.polygon.len()) {
            return Err(
                "Invalid outline: use three to eight XZ points without repeating the first".into(),
            );
        }
        let mut polygon = Vec::with_capacity(self.polygon.len());
        for &[x, z] in &self.polygon {
            polygon.push([unit(x)?, unit(z)?]);
        }
        if cross(polygon[0], polygon[1], polygon[2]) < 0 {
            polygon.reverse();
        }
        let first = polygon
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| **p)
            .unwrap()
            .0;
        polygon.rotate_left(first);
        let prism = Prism {
            polygon,
            y: [unit(self.y[0])?, unit(self.y[1])?],
        };
        prism.check()?;
        Ok(prism)
    }
}

impl Prism {
    pub fn check(&self) -> Result<(), String> {
        let n = self.polygon.len();
        if !(3..=8).contains(&n) || self.polygon.iter().flatten().any(|&v| v > SCALE) {
            return Err("Invalid outline: supply three to eight points inside the cell".into());
        }
        if self.y[1] > SCALE || self.y[1].saturating_sub(self.y[0]) < SCALE / 64 {
            return Err(
                "Invalid extrusion height: set increasing Y bounds at least 1/64 apart".into(),
            );
        }
        for (i, &a) in self.polygon.iter().enumerate() {
            let next = (i + 1) % n;
            let b = self.polygon[next];
            let length2 =
                i64::from(a[0].abs_diff(b[0])).pow(2) + i64::from(a[1].abs_diff(b[1])).pow(2);
            if length2 < i64::from(SCALE / 64).pow(2) {
                return Err(
                    "Short extrusion edge: keep adjacent points at least 1/64 apart".into(),
                );
            }
            // Every other vertex must lie strictly inside this edge, even on star polygons.
            for (j, &c) in self.polygon.iter().enumerate() {
                if i == j || j == next {
                    continue;
                }
                let area = cross(a, b, c);
                if area <= 0 || area * area < 16 * length2 {
                    return Err("Invalid extrusion: use a convex outline with corners at least 1/1024 from the other edges".into());
                }
            }
        }
        Ok(())
    }
}

/// Positive Z is south. The unturned wedge rises toward it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Facing {
    #[default]
    South,
    West,
    North,
    East,
}

impl Facing {
    pub const ALL: [Facing; 4] = [Facing::South, Facing::West, Facing::North, Facing::East];

    pub fn all() -> [Facing; 4] {
        Self::ALL
    }

    pub fn name(self) -> &'static str {
        match self {
            Facing::South => "south",
            Facing::West => "west",
            Facing::North => "north",
            Facing::East => "east",
        }
    }

    pub fn turns(self) -> usize {
        Self::ALL.iter().position(|&f| f == self).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
pub enum Kind {
    #[serde(rename = "solid_v1")]
    Solid,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SolidSpec {
    pub kind: Kind,
    pub id: String,
    pub revision: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boxes: Option<Vec<[[f64; 3]; 2]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wedge: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extrusion: Option<Extrusion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facing: Option<Facing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facing_property: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Primitive {
    Boxes(Vec<EighthBox>),
    Wedge,
    Extrusion(Prism),
}

/// Stable, lossless form of a definition. State bindings carry the facing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub id: String,
    pub revision: u32,
    pub primitive: Primitive,
}

fn name_part(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c))
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
}

impl SolidSpec {
    pub fn resolve_facing(&self, values: &[(String, String)]) -> Result<Facing, String> {
        let Some(property) = &self.facing_property else {
            return Ok(self.facing.unwrap_or_default());
        };
        if self.facing.is_some() {
            return Err("Ambiguous orientation: choose facing or facing_property".into());
        }
        let direction = values
            .iter()
            .find(|(p, _)| p == property)
            .map(|(_, v)| v.as_str());
        Facing::ALL
            .into_iter()
            .find(|f| Some(f.name()) == direction)
            .ok_or_else(|| {
                format!(
                    "Unknown {} direction for {}: use south, west, north or east",
                    property, self.id
                )
            })
    }

    pub fn recipe(&self) -> Result<Recipe, String> {
        if self.id.len() > 80
            || !self
                .id
                .split_once(':')
                .is_some_and(|(ns, name)| name_part(ns) && name_part(name))
        {
            return Err("Invalid solid ID: use a lowercase namespace and name such as workshop:corner, up to 80 bytes".into());
        }
        if self.revision == 0 {
            return Err("Invalid solid revision: start with revision 1".into());
        }
        let primitive = match (&self.boxes, self.wedge, &self.extrusion) {
            (None, Some(true), None) => Primitive::Wedge,
            (None, None, Some(spec)) => Primitive::Extrusion(spec.recipe()?),
            (Some(boxes), None, None) if (1..=8).contains(&boxes.len()) => {
                let mut pieces = Vec::<EighthBox>::with_capacity(boxes.len());
                for (i, [min, max]) in boxes.iter().enumerate() {
                    let point = |xyz: &[f64; 3]| {
                        if xyz
                            .iter()
                            .any(|&c| !(0.0..=1.0).contains(&c) || (c * SIDE as f64).fract() != 0.0)
                        {
                            return Err(format!(
                                "Invalid box {}: use multiples of 0.125 between 0 and 1",
                                i + 1
                            ));
                        }
                        Ok(xyz.map(|c| (c * SIDE as f64) as usize))
                    };
                    pieces.push((point(min)?, point(max)?));
                }
                check_boxes(&pieces)?;
                Primitive::Boxes(pieces)
            }
            _ => {
                return Err(
                    "Invalid solid: choose one to eight boxes, a wedge or a convex extrusion"
                        .into(),
                );
            }
        };
        Ok(Recipe {
            id: self.id.clone(),
            revision: self.revision,
            primitive,
        })
    }
}

pub fn check_boxes(pieces: &[EighthBox]) -> Result<(), String> {
    if !(1..=8).contains(&pieces.len()) {
        return Err("Invalid solid shape: supply one to eight boxes".into());
    }
    for (i, &(lo, hi)) in pieces.iter().enumerate() {
        if (0..3).any(|a| lo[a] >= hi[a] || hi[a] > SIDE) {
            return Err(format!(
                "Invalid box {}: use increasing bounds from 0 to 1 on each axis",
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
    Ok(())
}
