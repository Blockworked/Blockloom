// Right handed XYZ, then W. Active rotations act on column vectors. Units are cm.
use glam::{DMat4, DVec4};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const LIMIT: f64 = 100_000.;
pub const MAX_NODES: usize = 128;
pub const PLANES: [&str; 6] = ["XY", "XZ", "XW", "YZ", "YW", "ZW"];
pub type Result<T> = std::result::Result<T, String>;

// One polar iteration after multiplying already validated rotations.
// Never use this to admit a stored basis with shear or reflection.
pub(crate) fn rotation_product(m: DMat4) -> DMat4 {
    m + m * (DMat4::IDENTITY - m.transpose() * m) * 0.5
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pose {
    pub at: DVec4,
    pub basis: DMat4,
}

impl Default for Pose {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Pose {
    pub const IDENTITY: Self = Self {
        at: DVec4::ZERO,
        basis: DMat4::IDENTITY,
    };

    pub fn point(self, p: DVec4) -> DVec4 {
        self.at + self.basis * p
    }

    pub fn compose(self, local: Self) -> Self {
        Self {
            at: self.point(local.at),
            basis: self.basis * local.basis,
        }
    }

    pub fn inverse(self) -> Self {
        let basis = self.basis.transpose();
        Self {
            basis,
            at: basis * -self.at,
        }
    }

    pub fn check(self) -> Result<()> {
        if !self.at.is_finite() || self.at.abs().max_element() > LIMIT {
            return Err("Position outside the room: keep XYZW within 100000 cm".into());
        }
        if !self.basis.is_finite()
            || !(self.basis.transpose() * self.basis).abs_diff_eq(DMat4::IDENTITY, 1e-11)
            || (self.basis.determinant() - 1.).abs() > 1e-11
        {
            return Err(
                "Invalid 4D frame: use proper rotations without reflection, stretch or shear"
                    .into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Turn {
    axes: [[usize; 2]; 2],
    degrees: [f64; 2],
}

impl Turn {
    pub fn new(first: &str, a: f64, second: &str, b: f64) -> Result<Self> {
        let plane = |name| {
            PLANES
                .iter()
                .position(|p| *p == name)
                .map(|i| [[0, 1], [0, 2], [0, 3], [1, 2], [1, 3], [2, 3]][i])
                .ok_or_else(|| format!("Invalid plane {name}: choose XY, XZ, XW, YZ, YW or ZW"))
        };
        let axes = [plane(first)?, plane(second)?];
        if a != 0. && b != 0. && axes[0].iter().any(|i| axes[1].contains(i)) {
            return Err(
                "Overlapping planes: use two separate turns or choose disjoint planes".into(),
            );
        }
        if ![a, b].iter().all(|d| d.is_finite() && d.abs() <= 720.) {
            return Err("Invalid turn: enter -720 to 720 degrees".into());
        }
        Ok(Self {
            axes,
            degrees: [a, b],
        })
    }

    pub fn radians(self) -> f64 {
        self.degrees[0]
            .abs()
            .max(self.degrees[1].abs())
            .to_radians()
    }

    pub(crate) fn fixed(self, mut p: DVec4) -> DVec4 {
        for ([i, j], angle) in self.axes.into_iter().zip(self.degrees) {
            if angle != 0. {
                p[i] = 0.;
                p[j] = 0.;
            }
        }
        p
    }

    pub fn at(self, t: f64) -> DMat4 {
        let mut m = DMat4::IDENTITY;
        for ([i, j], angle) in self.axes.into_iter().zip(self.degrees) {
            if angle == 0. {
                continue;
            }
            let d = angle * t;
            let (s, c) = if d % 90. == 0. {
                [(0., 1.), (1., 0.), (0., -1.), (-1., 0.)]
                    [((d / 90.) as i32).rem_euclid(4) as usize]
            } else {
                d.to_radians().sin_cos()
            };
            m.col_mut(i)[i] = c;
            m.col_mut(i)[j] = s;
            m.col_mut(j)[i] = -s;
            m.col_mut(j)[j] = c;
        }
        m
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "kind")]
pub enum Shape {
    Box { half: DVec4 },
    Ball { radius: f64 },
}

impl Shape {
    pub fn radius(self) -> f64 {
        match self {
            Self::Box { half } => half.length(),
            Self::Ball { radius } => radius,
        }
    }

    pub fn check(self) -> Result<()> {
        let sizes = match self {
            Self::Box { half } => half,
            Self::Ball { radius } => DVec4::splat(radius),
        };
        if sizes.is_finite() && sizes.min_element() >= 1. && sizes.max_element() <= 10000. {
            Ok(())
        } else {
            Err("Invalid size: use half extents or radius of 1 to 10000 cm".into())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Fixed,
    Moving,
    Sensor,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub plane: String,
    pub period: f64,
    pub roughness: f64,
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            plane: "Faces".into(),
            period: 100.,
            roughness: 0.65,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub parent: String,
    pub local: Pose,
    pub shape: Shape,
    pub role: Role,
    pub color: String,
    #[serde(default)]
    pub surface: Surface,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Space {
    pub nodes: Vec<Node>,
    pub slice: f64,
    pub hints: bool,
    pub selected: String,
    pub revision: u64,
    #[serde(default)]
    pub generation: String,
    /// Maps section coordinates (x, y, z, offset) to the physical chart.
    #[serde(default)]
    pub frame: Pose,
    #[serde(default)]
    pub picked: Option<[f64; 7]>,
    // Kept in the component's typed asset map so project moves and Build can see them.
    #[serde(skip)]
    pub textures: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solid {
    pub pose: Pose,
    pub shape: Shape,
}

#[derive(Clone, Copy, Debug)]
pub struct Leaf<'a> {
    pub node: &'a Node,
    pub root: &'a Node,
    pub(crate) relative: Pose,
    pub solid: Solid,
}

impl Space {
    pub fn in_view(&self, s: Solid) -> Solid {
        Solid {
            pose: self.frame.inverse().compose(s.pose),
            ..s
        }
    }

    pub fn stamp(&self) -> String {
        format!("{}:{}", self.revision, self.generation)
    }

    pub fn find(&self, id: &str) -> Result<usize> {
        let id = if id.is_empty() { &self.selected } else { id };
        self.nodes
            .iter()
            .position(|n| n.id == id)
            .ok_or_else(|| format!("Unknown object '{id}': select an object or enter its ID"))
    }

    // Resolve the whole tree before returning even one leaf.
    pub fn leaves(&self) -> Result<Vec<Leaf<'_>>> {
        self.frame.check()?;
        if !self.generation.is_empty()
            && (self.generation.len() != 32
                || !self.generation.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err("Invalid scene generation: restore the last saved edit".into());
        }
        if self.nodes.len() > MAX_NODES || !self.slice.is_finite() || self.slice.abs() > LIMIT {
            return Err("Scene limit: use up to 128 objects and a slice within 100000 cm".into());
        }
        let mut ids = BTreeMap::new();
        for node in &self.nodes {
            blockloom_plugin_api::id::validate_type_id(&node.id)?;
            if ids.insert(node.id.as_str(), node).is_some() {
                return Err(format!(
                    "Duplicate ID {}: give every object its own ID",
                    node.id
                ));
            }
            if node.color.len() != 7
                || !node.color.starts_with('#')
                || !node.color[1..].bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Invalid color: use #RRGGBB".into());
            }
            node.local.check()?;
            node.shape.check()?;
            let surface = &node.surface;
            if !(1.0..=100_000.).contains(&surface.period)
                || !(0.05..=1.).contains(&surface.roughness)
                || (surface.plane != "Faces" && !PLANES.contains(&surface.plane.as_str()))
            {
                return Err("Invalid material: choose a plane, period of 1 to 100000 cm and roughness of 0.05 to 1".into());
            }
        }
        for (id, path) in &self.textures {
            let extension = path.rsplit_once('.').map_or("", |(_, ext)| ext);
            if !ids.contains_key(id.as_str())
                || !matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "png"
                        | "jpg"
                        | "jpeg"
                        | "gif"
                        | "bmp"
                        | "webp"
                        | "ktx2"
                        | "basis"
                        | "tga"
                        | "dds"
                )
                || path.len() > 256
                || blockloom_plugin_api::id::validate_package_path(path).is_err()
            {
                return Err(
                    "Invalid texture: choose an existing object and a project image".into(),
                );
            }
        }
        if !self.selected.is_empty() {
            self.find(&self.selected)?;
        }
        self.nodes
            .iter()
            .map(|node| {
                let mut root = node;
                let mut pose = node.local;
                let mut relative = Pose::IDENTITY;
                let mut depth = 0;
                while !root.parent.is_empty() {
                    depth += 1;
                    if depth > 16 {
                        return Err("Cyclic or deep parent chain: keep at most 16 ancestors".into());
                    }
                    root = ids.get(root.parent.as_str()).copied().ok_or_else(|| {
                        format!("Unknown parent {}: choose an existing ID", root.parent)
                    })?;
                    if root.role != node.role {
                        return Err("Mixed compound: use the parent's role for every part".into());
                    }
                    // Keep the authored path to the root for samples within a turn.
                    relative = pose;
                    pose = root.local.compose(relative);
                }
                pose.check()?;
                Ok(Leaf {
                    node,
                    root,
                    relative,
                    solid: Solid {
                        pose,
                        shape: node.shape,
                    },
                })
            })
            .collect()
    }
}
