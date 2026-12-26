//! Data shared by .blockdef authoring and VOXEL's solid compiler.

use serde::{Deserialize, Serialize};

pub const MAX_SOLIDS: usize = 256;
pub const SIDE: usize = 8;
pub type EighthBox = ([usize; 3], [usize; 3]);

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
    pub facing: Option<Facing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facing_property: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Primitive {
    Boxes(Vec<EighthBox>),
    Wedge,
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
        let primitive = match (&self.boxes, self.wedge) {
            (None, Some(true)) => Primitive::Wedge,
            (Some(boxes), None) if (1..=8).contains(&boxes.len()) => {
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
                return Err("Invalid solid: choose one to eight boxes or set wedge to true".into());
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
