//! Author cross-sections in centimetres (one pixel in a planar rig).
//! The output is a set of ordinary textured models or sprite images.
mod bake;
mod loft;
mod mesh;
mod paint;
mod panels;
mod raster;
mod sheet;
mod size;
mod sweep;
mod template;
pub use sheet::SheetSlot;
pub use template::Template;
#[cfg(test)]
mod tests;

use super::{Profile, Rig, draw};
pub use bake::{Baked, Metrics, load, verify};
pub(super) use bake::{binding, grip_sensor};
use glam::{Vec2, Vec3};
pub use raster::{Drawing, Proof};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Color = [u8; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Grain {
    Satin,
    Vane,
    Keratin,
    Scale,
    Fold,
    Speckle,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    pub name: String,
    pub base: Color,
    pub edge: Color,
    pub grain: Grain,
    pub roughness: u8,
}

/// X, centre Y, centre Z, vertical radius, depth radius. Ordered from left to right.
pub type Ring = [f32; 5];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub name: String,
    pub region: usize,
    pub rings: Vec<Ring>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bend: Option<Bend>,
}

/// The opposite end stays put. Offsets are in tenths of a centimetre or a drawing unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bend {
    pub left: bool,
    pub limit: u16,
    pub offset: i16,
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stencil {
    pub ink: Color,
    pub points: Vec<[f32; 2]>,
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    /// An optional partner across the local XY plane shares a physical paint chart.
    pub mate: Option<String>,
    pub layers: Vec<Layer>,
    pub materials: Vec<Material>,
    pub stencil: Option<Stencil>,
    pub seed: u32,
    /// Stretch about the local socket, as a percentage.
    pub span: u16,
    pub height: u16,
    /// Pitch of the brush in tenths of a centimetre.
    pub pitch: u16,
    pub protect_size: bool,
    /// Also bake the mirror image across local X, for the right side of a body.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub right: bool,
    /// How far a body may stretch this part. Without it only the baked size fits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stretch: Option<Stretch>,
}

/// Percent of the baked size, across, along and through the part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stretch {
    pub low: [u16; 3],
    pub high: [u16; 3],
}

impl Stretch {
    pub const NONE: Self = Self {
        low: [100; 3],
        high: [100; 3],
    };
    pub fn validate(&self) -> Result<(), String> {
        if self.low.iter().any(|n| !(50..=100).contains(n))
            || self.high.iter().any(|n| !(100..=200).contains(n))
        {
            return Err(
                "has invalid stretch limits: use 50 to 100 percent down and 100 to 200 percent up"
                    .into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Book {
    pub version: u16,
    pub family: String,
    pub profile: Profile,
    /// One stock world box per wall, named by its stable actor ID.
    pub obstacles: Vec<String>,
    #[serde(default)]
    pub seams: Vec<Seam>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contacts: Vec<Contact>,
    /// Names of separate parts that another system puts together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<BTreeMap<String, SheetSlot>>,
    pub parts: BTreeMap<String, Surface>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Detail,
    Size,
    Both,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seam {
    pub child: String,
    pub anchor: [f32; 3],
    /// For a flexible join, check a shared point halfway between both interior pins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<[f32; 3]>,
}

/// An exposed local point must meet a box face throughout a closed key interval.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contact {
    pub part: String,
    pub point: [f32; 3],
    pub target: String,
    pub face: [f32; 3],
    pub first: usize,
    pub last: usize,
}

impl Book {
    pub fn blank(rig: &Rig) -> Self {
        Self::new(rig.family.clone(), rig.profile)
    }

    fn new(family: String, profile: Profile) -> Self {
        Self {
            version: 1,
            family,
            profile,
            obstacles: vec![],
            seams: vec![],
            contacts: vec![],
            sheet: None,
            parts: BTreeMap::new(),
        }
    }
    pub fn validate(&self, rig: &Rig) -> Result<(), String> {
        if self.version != 1
            || self.family != rig.family
            || self.profile != rig.profile
            || self.parts.len() > 96
            || self.obstacles.len() > 64
            || self.seams.len() > 128
            || self.contacts.len() > 32
        {
            return Err("Incompatible surface book: use the saved family and matching profile within the part limits".into());
        }
        let mut seen = BTreeSet::new();
        let mut total = 0;
        for (path, face) in &self.parts {
            face.validate().map_err(|e| format!("{path} {e}"))?;
            for key in std::iter::once(path).chain(&face.mate) {
                if !rig.roles.contains_key(key) || !seen.insert(key) {
                    return Err(format!(
                        "{key} has an unknown or repeated surface: choose a free role on this rig"
                    ));
                }
                total += face.layers.len();
            }
            if face.mate.is_some() && self.profile == Profile::Planar {
                return Err(format!(
                    "{path} cannot reflect through the paper: author its other side separately"
                ));
            }
        }
        if self.profile == Profile::Planar
            && let Some((path, _)) =
                (self.parts.iter()).find(|(_, s)| s.right || s.stretch.is_some())
        {
            return Err(format!(
                "{path} is paper: choose Smooth or Cubic for a right side or stretch limits"
            ));
        }
        self.check_sheet(rig)?;
        if total > 320 {
            return Err("Too many layers: use at most 320 including reflected copies".into());
        }
        Ok(())
    }

    /// Only the selected channels change. Protected coordinates live in the socket frame.
    pub fn propose(&self, path: &str, seed: u32, change: Change) -> Result<Self, String> {
        let mut next = self.clone();
        let part = next
            .parts
            .get_mut(path)
            .ok_or("Missing surface: select a painted part")?;
        let n = |field: &str| draw(seed as u64, &self.family, &format!("{path}/{field}"));
        if change != Change::Size {
            part.seed = seed;
            for l in &mut part.layers {
                if let Some(bend) = &mut l.bend
                    && !bend.locked
                {
                    let limit = i32::from(bend.limit);
                    let sample = n(&format!("layer/{}/bend", l.name)) % (2 * limit + 1) as u32;
                    bend.offset = (sample as i32 - limit) as i16;
                }
            }
            if let Some(s) = &mut part.stencil
                && !s.locked
            {
                let delta = (n("stencil") % 7) as f32 - 3.;
                for p in &mut s.points {
                    p[0] += delta
                }
            }
        }
        if change != Change::Detail && !part.protect_size {
            part.span = 90 + (n("span") % 23) as u16;
            part.height = 93 + (n("height") % 15) as u16;
        }
        part.validate()?;
        if self == &next {
            return Err(
                "No change: release a size lock, choose another seed or vary detail".into(),
            );
        }
        Ok(next)
    }
}

impl Surface {
    pub fn validate(&self) -> Result<(), String> {
        let out = |n: f32| !n.is_finite() || n.abs() > 400.;
        let bad = |s: &str| s.is_empty() || s.len() > 80 || s.chars().any(char::is_control);
        if !(65..=150).contains(&self.span)
            || !(65..=150).contains(&self.height)
            || !(4..=160).contains(&self.pitch)
            || !(1..=32).contains(&self.layers.len())
            || !(1..=12).contains(&self.materials.len())
        {
            return Err("is out of bounds: use 65 to 150 percent size, 0.4 to 16 cm pitch, 1 to 32 layers and 1 to 12 regions".into());
        }
        if let Some(limits) = &self.stretch {
            limits.validate()?;
        }
        for m in &self.materials {
            if bad(&m.name) || !(8..=100).contains(&m.roughness) {
                return Err(
                    "has an invalid material: name each region and use 8 to 100 percent roughness"
                        .into(),
                );
            }
        }
        let mut names = BTreeSet::new();
        for layer in &self.layers {
            if let Some(b) = layer.bend
                && (!(1..=500).contains(&b.limit) || b.offset.unsigned_abs() > b.limit)
            {
                return Err(format!(
                    "layer {} has an invalid bend: set the range between 0.1 and 50 and keep the tip within it",
                    layer.name
                ));
            }
            if !names.insert(&layer.name)
                || bad(&layer.name)
                || layer.region >= self.materials.len()
                || !(2..=32).contains(&layer.rings.len())
                || layer
                    .rings
                    .iter()
                    .any(|r| r.iter().any(|v| out(*v)) || r[3] <= 0. || r[4] <= 0.)
                || layer.rings.windows(2).any(|r| r[1][0] - r[0][0] < 0.01)
            {
                return Err(format!(
                    "layer {} is invalid: use a unique name, a material and 2 to 32 increasing sections with positive radii",
                    layer.name
                ));
            }
        }
        if let Some(s) = &self.stencil {
            let q = &s.points;
            if !(3..=32).contains(&q.len())
                || q.iter().flatten().any(|x| out(*x))
                || !paint::simple(q)
            {
                return Err(
                    "has a folded marking: draw a simple outline with 3 to 32 points".into(),
                );
            }
        }
        Ok(())
    }
    pub fn plain(size: [f32; 3], base: Color) -> Self {
        let [x, y, z] = size.map(|v| (v * 0.5).clamp(0.5, 190.));
        Self {
            mate: None,
            seed: 0,
            span: 100,
            height: 100,
            pitch: 20,
            protect_size: false,
            right: false,
            stretch: None,
            stencil: None,
            layers: vec![Layer {
                name: "Contour".into(),
                bend: None,
                region: 0,
                rings: [-1., -0.7, 0., 0.7, 1.]
                    .map(|s: f32| {
                        let r = (1. - s * s).sqrt().max(0.06);
                        [x * s, 0., 0., y * r, z * r]
                    })
                    .to_vec(),
            }],
            materials: vec![Material {
                name: "Body".into(),
                base,
                edge: [242, 194, 123],
                grain: Grain::Satin,
                roughness: 67,
            }],
        }
    }
}

pub(crate) fn v(p: [f32; 2]) -> Vec2 {
    Vec2::from(p)
}
pub(crate) fn centre(r: Ring) -> Vec3 {
    Vec3::new(r[0], r[1], r[2])
}
