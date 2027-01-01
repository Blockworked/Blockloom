//! Texture sets: the maps of one real surface (color, normal, roughness,
//! metal, occlusion) made into the textures a `.blockmaterial` draws with,
//! and made again when the maps change.
//!
//! What the player samples is fixed, so a set is turned into exactly that:
//! an sRGB color map, a linear normal map whose green points up the image
//! (OpenGL's way), and one linear map with occlusion in red, roughness in
//! green and metal in blue. A channel nobody gave is white, which the
//! material's own dials multiply to no change. Everything a set holds that
//! the player doesn't draw is kept beside the project and said so.
//!
//! - [`names`] and [`look`] say what each file seems to be, and how sure that
//!   is. Nothing unsure is settled for the author: [`check`] asks.
//! - [`make`] turns the maps into PNGs, byte for byte the same each time.
//! - [`show`] draws the made maps on a ball or a flat piece, off screen.
//! - [`record`] is what a `.blockmaterial` keeps of the import, so it can be
//!   done again around whatever its author changed since.

pub mod fixture;
pub mod look;
pub mod make;
pub mod names;
pub mod record;
pub mod show;

mod check;
pub mod find;

pub use check::{Issue, Level, check, drawn};
pub use find::{Candidate, Found, find};

use crate::material::{MapReading, NormalGreen, SurfaceMaterial, TextureSampler};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Where a project keeps the files a set was made from. Builds never look
/// under `references/`.
pub const SOURCES: &str = "references/textures";
/// Where the made textures and the materials go.
pub const MATERIALS: &str = "assets/materials";

/// What a map is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    BaseColor,
    Normal,
    Roughness,
    /// Roughness the other way round: white is smooth.
    Gloss,
    Metallic,
    AmbientOcclusion,
    /// Several of these in one picture's channels.
    Packed,
    Height,
    Emissive,
    Opacity,
    Specular,
    /// A map of something no material here has: sheen, a coat, thickness.
    Other,
    /// A picture of the finished surface, which is no map.
    Preview,
    /// A channel that holds nothing.
    Unused,
    Unknown,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Role::BaseColor => "Base color",
            Role::Normal => "Normal",
            Role::Roughness => "Roughness",
            Role::Gloss => "Gloss",
            Role::Metallic => "Metallic",
            Role::AmbientOcclusion => "Ambient occlusion",
            Role::Packed => "Packed",
            Role::Height => "Height",
            Role::Emissive => "Emissive",
            Role::Opacity => "Opacity",
            Role::Specular => "Specular",
            Role::Other => "Other",
            Role::Preview => "Preview picture",
            Role::Unused => "Unused",
            Role::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    R,
    G,
    B,
    A,
}

impl Channel {
    pub const ALL: [Channel; 4] = [Channel::R, Channel::G, Channel::B, Channel::A];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn label(self) -> &'static str {
        ["red", "green", "blue", "alpha"][self.index()]
    }
}

/// Which way a normal map's green points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Green {
    /// Up the image.
    OpenGl,
    /// Down the image.
    DirectX,
}

impl Green {
    pub fn label(self) -> &'static str {
        match self {
            Green::OpenGl => "OpenGL",
            Green::DirectX => "DirectX",
        }
    }
}

/// One channel of one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    /// A file: a full path before it is imported, one inside the project
    /// after.
    pub source: String,
    #[serde(default)]
    pub channel: Channel,
    /// White means the least of it, as in a gloss map.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalPick {
    pub source: String,
    /// `None` until somebody said. A set isn't made without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green: Option<Green>,
}

/// A file of the set that nothing is drawn from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub source: String,
    pub role: Role,
}

/// What lays the picture over an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mapping {
    /// In metres from the object's own middle, moving, turning and growing
    /// with it: each side gets its own upright picture.
    #[default]
    Object,
    /// In metres from the world's own axes, on any shape. The picture stays
    /// put while the object moves.
    World,
    /// By the object's own UVs, once over, for a picture painted for one
    /// model. The UVs of a box or a flat piece run in metres.
    Unwrapped,
}

/// Everything an author decides of a set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Set {
    pub name: String,
    /// How wide and how tall the picture is in the real world, in metres.
    pub coverage: [f32; 2],
    pub mapping: Mapping,
    /// The longest side of what is made. Bigger pictures are made smaller.
    pub max_size: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_color: Option<Pick>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal: Option<NormalPick>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roughness: Option<Pick>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metallic: Option<Pick>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occlusion: Option<Pick>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<Kept>,
    /// The questions of [`check`] that were answered with yes, by their id.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub confirmed: Vec<String>,
}

pub const MAX_SIZES: [u32; 5] = [8192, 4096, 2048, 1024, 512];

impl Default for Set {
    fn default() -> Self {
        Self {
            name: String::new(),
            coverage: [1.0, 1.0],
            mapping: Mapping::Object,
            max_size: 4096,
            base_color: None,
            normal: None,
            roughness: None,
            metallic: None,
            occlusion: None,
            kept: Vec::new(),
            confirmed: Vec::new(),
        }
    }
}

/// One of the textures a set is made into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    Color,
    Normal,
    /// Occlusion, roughness and metal.
    Surface,
}

impl Slot {
    pub const ALL: [Slot; 3] = [Slot::Color, Slot::Normal, Slot::Surface];

    /// What its file's name ends in.
    pub fn suffix(self) -> &'static str {
        match self {
            Slot::Color => "color",
            Slot::Normal => "normal",
            Slot::Surface => "orm",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Slot::Color => "Color",
            Slot::Normal => "Normal",
            Slot::Surface => "Occlusion, roughness and metal",
        }
    }
}

impl Set {
    /// Every source the set names, once each, in the order it names them.
    pub fn sources(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let picks = [
            self.base_color.as_ref().map(|p| &p.source),
            self.normal.as_ref().map(|p| &p.source),
            self.roughness.as_ref().map(|p| &p.source),
            self.metallic.as_ref().map(|p| &p.source),
            self.occlusion.as_ref().map(|p| &p.source),
        ];
        let kept = self.kept.iter().map(|k| &k.source);
        for source in picks.into_iter().flatten().chain(kept) {
            if !out.contains(source) {
                out.push(source.clone());
            }
        }
        out
    }

    /// Calls every source by what `name` makes of it.
    pub fn rename(&mut self, name: impl Fn(&str) -> String) {
        for pick in [
            &mut self.base_color,
            &mut self.roughness,
            &mut self.metallic,
            &mut self.occlusion,
        ]
        .into_iter()
        .flatten()
        {
            pick.source = name(&pick.source);
        }
        if let Some(pick) = &mut self.normal {
            pick.source = name(&pick.source);
        }
        for kept in &mut self.kept {
            kept.source = name(&kept.source);
        }
    }

    /// The file a map is read from.
    pub fn source(&self, role: Role) -> Option<&str> {
        let pick = match role {
            Role::BaseColor => &self.base_color,
            Role::Roughness => &self.roughness,
            Role::Metallic => &self.metallic,
            Role::AmbientOcclusion => &self.occlusion,
            Role::Normal => return self.normal.as_ref().map(|n| n.source.as_str()),
            _ => return None,
        };
        pick.as_ref().map(|p| p.source.as_str())
    }

    /// The one channel a map is read from, if it is read from one.
    pub fn lane(&mut self, role: Role) -> Option<&mut Pick> {
        match role {
            Role::Roughness => self.roughness.as_mut(),
            Role::Metallic => self.metallic.as_mut(),
            Role::AmbientOcclusion => self.occlusion.as_mut(),
            _ => None,
        }
    }

    /// Reads a map from another file, on its author's word: what the name
    /// says settles the channel, and isn't asked about again. A file nothing
    /// is read from any more is kept.
    pub fn assign(&mut self, role: Role, source: Option<&str>) {
        let before = self.source(role).map(str::to_string);
        let pick = source.map(|source| {
            let said = names::read(stem(source));
            let order = names::packing(stem(source)).filter(|_| said.role == Role::Packed);
            let at = |role| order.and_then(|order| names::channel_of(&order, role));
            let (channel, gloss) = match role {
                Role::Roughness => match (at(Role::Roughness), at(Role::Gloss)) {
                    (None, Some(channel)) => (Some(channel), true),
                    (channel, _) => (channel, said.role == Role::Gloss),
                },
                _ => (at(role), false),
            };
            let pick = Pick {
                source: source.to_string(),
                channel: channel.unwrap_or_default(),
                invert: gloss,
            };
            (pick, said.green)
        });
        let word = role.label().to_lowercase();
        self.confirmed
            .retain(|id| !id.contains(&format!(":{word}:")));
        if let Some((pick, _)) = &pick {
            self.confirmed
                .push(format!("name:{word}:{}", file_name(&pick.source)));
            self.kept.retain(|k| k.source != pick.source);
        }
        match role {
            Role::Normal => {
                self.normal = pick.map(|(pick, green)| NormalPick {
                    source: pick.source,
                    green,
                });
            }
            Role::BaseColor => self.base_color = pick.map(|p| p.0),
            Role::Roughness => self.roughness = pick.map(|p| p.0),
            Role::Metallic => self.metallic = pick.map(|p| p.0),
            Role::AmbientOcclusion => self.occlusion = pick.map(|p| p.0),
            _ => return,
        }
        if let Some(before) = before.filter(|b| !self.sources().contains(b)) {
            self.kept.push(Kept {
                role: names::read(stem(&before)).role,
                source: before,
            });
        }
    }

    /// What sits in each channel of [`Slot::Surface`].
    pub fn surface(&self) -> [Option<&Pick>; 3] {
        [
            self.occlusion.as_ref(),
            self.roughness.as_ref(),
            self.metallic.as_ref(),
        ]
    }

    /// What each source of a set is used for. One used for several is packed.
    pub fn roles(&self) -> BTreeMap<String, Role> {
        let mut out: BTreeMap<String, Role> = BTreeMap::new();
        let mut put = |source: &str, role: Role| {
            out.entry(source.to_string())
                .and_modify(|r| *r = Role::Packed)
                .or_insert(role);
        };
        for (pick, role) in [
            (&self.base_color, Role::BaseColor),
            (&self.roughness, Role::Roughness),
            (&self.metallic, Role::Metallic),
            (&self.occlusion, Role::AmbientOcclusion),
        ] {
            if let Some(pick) = pick {
                let role = match (role, pick.invert) {
                    (Role::Roughness, true) => Role::Gloss,
                    _ => role,
                };
                put(&pick.source, role);
            }
        }
        if let Some(normal) = &self.normal {
            put(&normal.source, Role::Normal);
        }
        for kept in &self.kept {
            if !out.contains_key(&kept.source) {
                out.insert(kept.source.clone(), kept.role);
            }
        }
        out
    }

    /// The textures this set comes to.
    pub fn slots(&self) -> Vec<Slot> {
        let has = |slot: &Slot| match slot {
            Slot::Color => self.base_color.is_some(),
            Slot::Normal => self.normal.is_some(),
            Slot::Surface => self.surface().iter().any(Option::is_some),
        };
        Slot::ALL.into_iter().filter(has).collect()
    }

    /// The material this set is drawn with, over `before`: only what an
    /// import decides is set, the rest stays. `file` is where each texture
    /// is.
    pub fn material(
        &self,
        before: &SurfaceMaterial,
        file: impl Fn(Slot) -> String,
    ) -> SurfaceMaterial {
        let slots = self.slots();
        let at = |slot: Slot| match slots.contains(&slot) {
            true => file(slot),
            false => String::new(),
        };
        let plain = SurfaceMaterial::default();
        let mut out = before.clone();
        out.albedo_texture = at(Slot::Color);
        out.normal_texture = at(Slot::Normal);
        out.roughness_texture = at(Slot::Surface);
        out.maps = MapReading {
            roughness: true,
            metallic: true,
            occlusion: true,
            normal: NormalGreen::OpenGl,
            upright: self.mapping != Mapping::Unwrapped,
            object_space: self.mapping == Mapping::Object,
            mipmaps: true,
        };
        // A dial multiplies its map, so it stands at one where there is one.
        out.roughness = match self.roughness {
            Some(_) => 1.0,
            None => plain.roughness,
        };
        out.metallic = f32::from(self.metallic.is_some());
        out.sampler = TextureSampler::Repeat;
        out.anisotropy = 8;
        out.box_projection = self.mapping != Mapping::Unwrapped;
        out.texel_density = 1.0;
        out.tiling = match self.mapping {
            Mapping::Unwrapped => [1.0, 1.0],
            _ => self.coverage.map(|metres| 1.0 / metres),
        };
        out.normalize();
        out
    }
}

/// The word a set's files go by: lower case, with dashes.
pub fn slug(name: &str) -> String {
    let word: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let parts: Vec<&str> = word.split('-').filter(|p| !p.is_empty()).collect();
    match parts.is_empty() {
        true => "texture-set".into(),
        false => parts.join("-"),
    }
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn stem(path: &str) -> &str {
    let name = file_name(path);
    name.rfind('.')
        .filter(|cut| *cut > 0)
        .map_or(name, |cut| &name[..cut])
}

pub fn hash(bytes: &[u8]) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_put_elsewhere_by_hand_is_settled_and_nothing_is_lost() {
        let mut set = Set::default();
        set.assign(Role::Roughness, Some("/a/wall_ORM.png"));
        set.assign(Role::Metallic, Some("/a/wall_ORM.png"));
        let lanes = [set.roughness.clone(), set.metallic.clone()].map(|p| p.unwrap().channel);
        assert_eq!(lanes, [Channel::G, Channel::B]);
        set.assign(Role::Roughness, Some("/a/wall_gloss.png"));
        assert!(set.roughness.as_ref().unwrap().invert);
        assert!(set.kept.is_empty(), "the metal is still read from it");
        set.assign(Role::Metallic, None);
        assert_eq!(
            set.kept,
            [Kept {
                source: "/a/wall_ORM.png".into(),
                role: Role::Packed
            }]
        );
        set.assign(Role::AmbientOcclusion, Some("/a/wall_ORM.png"));
        assert!(set.kept.is_empty());
        set.assign(Role::BaseColor, Some("/a/what.png"));
        assert!(
            set.confirmed
                .contains(&"name:base color:what.png".to_string())
        );
        set.assign(Role::Normal, Some("/a/wall_nor_dx.png"));
        assert_eq!(set.normal.unwrap().green, Some(Green::DirectX));
    }
}
