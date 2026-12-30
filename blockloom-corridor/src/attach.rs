//! Things set along a corridor by distance: sleepers, posts, lamps. They are
//! baked in with it, so they move, collide and ship as one with it.

use crate::compile::{Inputs, Trouble, TroubleKind};
use crate::path::{arr, vec};
use crate::profile::Profile;
use crate::sweep::{Page, Solid};
use crate::track::{Ends, Pose, Track};
use blockloom_schema_derive::Schema;
use glam::DVec3;
use serde::{Deserialize, Serialize};

pub const MAX_PLACED: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(tag = "kind")]
pub enum AttachShape {
    /// A box standing on its place.
    Box {
        /// Across, up and along.
        #[schema(unit = "m")]
        size: [f32; 3],
        /// The name of the profile surface it is made of.
        #[serde(default)]
        surface: String,
    },
    /// A model from the project. Its front looks along the corridor.
    Model {
        #[schema(asset = "model")]
        path: String,
        #[serde(default = "one")]
        #[schema(min = 0.001)]
        scale: f32,
    },
}

fn one() -> f32 {
    1.0
}

impl Default for AttachShape {
    fn default() -> Self {
        Self::Box {
            size: [2.4, 0.14, 0.25],
            surface: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Attachment {
    pub name: String,
    pub shape: AttachShape,
    /// Metres from one to the next. 0 sets a single one at the start.
    #[schema(unit = "m", min = 0)]
    pub every: f32,
    /// Spaces them a little wider or closer so the last one ends up at the end.
    #[schema(label = "Fit to the length", show_if = "every")]
    pub fit: bool,
    /// Metres from the start to the first.
    #[schema(label = "Starts at", unit = "m", min = 0)]
    pub start: f32,
    /// Metres left free at the end.
    #[schema(label = "Stops before the end", unit = "m", min = 0)]
    pub stop: f32,
    /// Metres to the right of the path and above it.
    #[schema(unit = "m")]
    pub offset: [f32; 2],
    /// Sets another one on the other side.
    #[schema(label = "Both sides")]
    pub both_sides: bool,
    /// Turned about its own up.
    #[schema(unit = "°")]
    pub turn: f32,
    /// Stands straight up however the corridor leans or climbs.
    #[schema(label = "Stands upright")]
    pub upright: bool,
    #[schema(label = "Solid")]
    pub solid: bool,
}

impl Default for Attachment {
    fn default() -> Self {
        Self {
            name: String::new(),
            shape: AttachShape::default(),
            every: 0.0,
            fit: true,
            start: 0.0,
            stop: 0.0,
            offset: [0.0; 2],
            both_sides: false,
            turn: 0.0,
            upright: false,
            solid: false,
        }
    }
}

impl Attachment {
    pub(crate) fn normalize(&mut self) {
        let least = |v: &mut f32| *v = if v.is_finite() { v.max(0.0) } else { 0.0 };
        least(&mut self.every);
        least(&mut self.start);
        least(&mut self.stop);
        if !self.turn.is_finite() {
            self.turn = 0.0;
        }
        for v in &mut self.offset {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
        match &mut self.shape {
            AttachShape::Box { size, surface } => {
                for v in size {
                    *v = if v.is_finite() {
                        v.clamp(0.001, 1000.0)
                    } else {
                        1.0
                    };
                }
                *surface = surface.trim().to_owned();
            }
            AttachShape::Model { path, scale } => {
                *path = path.trim().replace('\\', "/");
                *scale = if scale.is_finite() {
                    scale.clamp(0.001, 1000.0)
                } else {
                    1.0
                };
            }
        }
    }

    pub(crate) fn model(&self) -> Option<&str> {
        match &self.shape {
            AttachShape::Model { path, .. } if !path.is_empty() => Some(path),
            _ => None,
        }
    }

    /// Where they go, in metres along.
    fn stops(&self, length: f64) -> Vec<f64> {
        let (from, to) = (self.start as f64, length - self.stop as f64);
        // One that starts right at the end is still on the corridor.
        let to = to.max(from.min(length));
        if from > length + 1e-9 {
            return Vec::new();
        }
        let every = self.every as f64;
        if every <= 0.0 {
            return vec![from.min(length)];
        }
        let room = to - from;
        // A hair of give, so 10 m holds eleven posts a metre apart.
        let mut steps = (room / every + 1e-6).floor();
        let mut every = every;
        if self.fit && room > 0.0 {
            steps = (room / every).round().max(1.0);
            every = room / steps;
        }
        let count = (steps as usize).min(MAX_PLACED);
        (0..=count)
            .map(|i| (from + every * i as f64).min(length))
            .collect()
    }
}

/// One thing set along a corridor.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// Which attachment it is one of.
    pub attachment: usize,
    pub along: f64,
    pub place: DVec3,
    /// Its own right, up and back.
    pub axes: [DVec3; 3],
    shape: AttachShape,
    solid: bool,
}

impl Placed {
    pub(crate) fn drawn(&self, inputs: &Inputs) -> usize {
        match &self.shape {
            // Already in the pages.
            AttachShape::Box { .. } => 0,
            AttachShape::Model { path, .. } => {
                inputs.models.get(path).map_or(0, |m| m.indices.len() / 3)
            }
        }
    }

    /// The model drawn here and its scale, if it is one.
    pub fn model(&self) -> Option<(&str, f32)> {
        match &self.shape {
            AttachShape::Model { path, scale } => Some((path, *scale)),
            AttachShape::Box { .. } => None,
        }
    }
}

fn stand(pose: &Pose, attachment: &Attachment) -> Option<[DVec3; 3]> {
    let (mut right, mut up) = (pose.right, pose.up);
    if attachment.upright {
        let level = pose.forward.cross(DVec3::Y);
        let long = level.length();
        if long < 1e-6 {
            return None;
        }
        (right, up) = (level / long, DVec3::Y);
    }
    let back = right.cross(up);
    let angle = (attachment.turn as f64).to_radians();
    let (sin, cos) = (libm::sin(angle), libm::cos(angle));
    Some([right * cos - back * sin, up, back * cos + right * sin])
}

pub(crate) fn place(
    attachments: &[Attachment],
    track: &Track,
    profile: &Profile,
    inputs: &Inputs,
) -> Result<Vec<Placed>, Trouble> {
    let mut out = Vec::new();
    for (i, attachment) in attachments.iter().enumerate() {
        let bad = |why: String| {
            let name = match attachment.name.as_str() {
                "" => format!("Attachment {}", i + 1),
                name => format!("Attachment \"{name}\""),
            };
            Err(Trouble::new(
                TroubleKind::Attachment,
                format!("{name} {why}"),
            ))
        };
        match &attachment.shape {
            AttachShape::Box { surface, .. } => {
                if !surface.is_empty() && !profile.surfaces.iter().any(|s| s.name == *surface) {
                    return bad(format!(
                        "is made of \"{surface}\", which the profile doesn't have: add that surface or pick another"
                    ));
                }
            }
            AttachShape::Model { path, .. } => {
                if path.is_empty() {
                    return bad("has no model: pick one".into());
                }
                if !inputs.models.contains_key(path) {
                    return bad(format!(
                        "uses {path}, which can't be read: pick another model"
                    ));
                }
            }
        }
        let mut stops = attachment.stops(track.length());
        if track.is_closed() && stops.len() > 1 && stops[stops.len() - 1] >= track.length() - 1e-6 {
            // The end is the start again.
            stops.pop();
        }
        for along in stops {
            let pose = track.at(along, Ends::Clamp).expect("a finite distance");
            let Some(axes) = stand(&pose, attachment) else {
                return bad(format!(
                    "can't stand upright at {along:.1} m, where the corridor goes straight up: turn off Stands upright"
                ));
            };
            let [x, y] = attachment.offset.map(f64::from);
            for side in [1.0, -1.0] {
                if side < 0.0 && !attachment.both_sides {
                    continue;
                }
                if out.len() >= MAX_PLACED {
                    return bad(format!(
                        "makes more than {MAX_PLACED} things along the corridor: space them wider"
                    ));
                }
                out.push(Placed {
                    attachment: i,
                    along,
                    place: pose.beside(x * side, y),
                    axes: if side < 0.0 {
                        // Its other side faces out over there.
                        [-axes[0], axes[1], -axes[2]]
                    } else {
                        axes
                    },
                    shape: attachment.shape.clone(),
                    solid: attachment.solid,
                });
            }
        }
    }
    Ok(out)
}

/// The sides of a box: the axis each faces along and the two it spans, so
/// that they turn the right way.
const SIDES: [(usize, f64, usize, usize); 6] = [
    (0, 1.0, 1, 2),
    (0, -1.0, 2, 1),
    (1, 1.0, 2, 0),
    (1, -1.0, 0, 2),
    (2, 1.0, 0, 1),
    (2, -1.0, 1, 0),
];

pub(crate) fn build(
    placed: &[Placed],
    profile: &Profile,
    inputs: &Inputs,
    pages: &mut [Page],
    solid: &mut Solid,
) {
    for one in placed {
        match &one.shape {
            AttachShape::Box { size, surface } => {
                let surface = profile
                    .surfaces
                    .iter()
                    .position(|s| s.name == *surface)
                    .unwrap_or(0);
                let half = size.map(|v| f64::from(v) * 0.5);
                let middle = one.place + one.axes[1] * half[1];
                let corner = |s: [f64; 3]| {
                    middle
                        + one.axes[0] * (s[0] * half[0])
                        + one.axes[1] * (s[1] * half[1])
                        + one.axes[2] * (s[2] * half[2])
                };
                let at = pages
                    .partition_point(|p| p.to < one.along)
                    .min(pages.len() - 1);
                let repeat = profile
                    .surfaces
                    .get(surface)
                    .map_or(1.0, |s| f64::from(s.repeat[1]).max(1e-3));
                let batch = pages[at].batch(surface);
                for (face, sign, a, b) in SIDES {
                    let base = batch.positions.len() as u32;
                    for (u, v) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                        let mut s = [0.0; 3];
                        (s[face], s[a], s[b]) = (sign, u, v);
                        batch.positions.push(arr(corner(s)));
                        batch.normals.push(arr(one.axes[face] * sign));
                        batch.uvs.push([
                            (u * half[a] / repeat) as f32,
                            (-v * half[b] / repeat) as f32,
                        ]);
                    }
                    batch.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
                }
                if one.solid {
                    let base = solid.positions.len() as u32;
                    for i in 0..8 {
                        let s = [0, 1, 2].map(|bit| if i >> bit & 1 == 1 { 1.0 } else { -1.0 });
                        solid.positions.push(arr(corner(s)));
                    }
                    for (face, sign, a, b) in SIDES {
                        let at = |u: u32, v: u32| {
                            base + (u32::from(sign > 0.0) << face) + (u << a) + (v << b)
                        };
                        let (p, q, r, s) = (at(0, 0), at(1, 0), at(1, 1), at(0, 1));
                        solid.indices.extend([p, q, r, p, r, s]);
                    }
                }
            }
            AttachShape::Model { path, scale } => {
                let Some(model) = inputs.models.get(path).filter(|_| one.solid) else {
                    continue;
                };
                let base = solid.positions.len() as u32;
                for p in &model.positions {
                    let p = vec(*p) * f64::from(*scale);
                    // Its front, +Z, looks forwards.
                    solid.positions.push(arr(
                        one.place - one.axes[0] * p.x + one.axes[1] * p.y - one.axes[2] * p.z
                    ));
                }
                solid.indices.extend(model.indices.iter().map(|i| base + i));
            }
        }
    }
}
