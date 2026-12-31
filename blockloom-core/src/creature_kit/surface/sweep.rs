//! Check the actual local extents along explicitly authored list tracks.
mod contact;
mod payload;
use super::{loft::Form, *};
use crate::{
    blocks::ListItem,
    creature_kit::swept_overlap,
    project::{Actor, Project},
    scene::Visual,
};
use glam::{EulerRot, Quat};

#[derive(Clone, Copy)]
struct Pose {
    at: Vec3,
    turn: Quat,
}
impl Pose {
    fn point(self, p: Vec3) -> Vec3 {
        self.at + self.turn * p
    }
    fn blend(self, b: Self, t: f32) -> Self {
        Self {
            at: self.at.lerp(b.at, t),
            turn: self.turn.slerp(b.turn, t),
        }
    }
}

fn poses(actor: &Actor, flat: bool) -> Result<Vec<Pose>, String> {
    let at = actor.placement();
    if at.scale3() != [1.; 3] {
        return Err(format!(
            "{} is scaled: apply the size in its sections",
            actor.name
        ));
    }
    let tracks = ["X", "Y", "Z", "Pitch", "Yaw", "Roll"]
        .map(|axis| actor.graph.lists.iter().find(|l| l.name == axis));
    let count = tracks
        .iter()
        .flatten()
        .map(|l| l.items.len())
        .max()
        .unwrap_or(1);
    let invalid = || {
        format!(
            "{} has incomplete motion: use equal-length numeric tracks of 1 to 4096 keys",
            actor.name
        )
    };
    if !(1..=4096).contains(&count) || tracks.iter().flatten().any(|l| l.items.len() != count) {
        return Err(invalid());
    }
    let mut poses = Vec::with_capacity(count);
    for i in 0..count {
        let mut v = [0.; 6];
        v[..3].copy_from_slice(&at.position);
        v[3..].copy_from_slice(&at.rotation);
        for (j, list) in tracks.iter().enumerate() {
            if let Some(l) = list {
                let ListItem::Number(x) = &l.items[i] else {
                    return Err(invalid());
                };
                v[j] = *x as f32;
            }
        }
        if v.iter().any(|n| !n.is_finite() || n.abs() > 1e6) {
            return Err(invalid());
        }
        let p = Vec3::new(v[0], v[1], v[2]);
        poses.push(Pose {
            at: if flat {
                p.truncate().extend(0.)
            } else {
                p * 100.
            },
            turn: Quat::from_euler(
                EulerRot::XYZ,
                v[3].to_radians(),
                v[4].to_radians(),
                v[5].to_radians(),
            ),
        });
    }
    Ok(poses)
}

pub(super) struct Shape<'a> {
    pub form: Form<'a>,
    pub min: Vec3,
    pub max: Vec3,
    pub cells: BTreeSet<[i16; 3]>,
    poses: Vec<Pose>,
    flat: bool,
}
impl<'a> Shape<'a> {
    pub fn new(
        form: Form<'a>,
        min: Vec3,
        max: Vec3,
        cells: Vec<[i16; 3]>,
        actor: &Actor,
        flat: bool,
    ) -> Result<Self, String> {
        Ok(Self {
            form,
            min,
            max,
            cells: cells.into_iter().collect(),
            poses: poses(actor, flat)?,
            flat,
        })
    }
    fn pose(&self, i: usize) -> Pose {
        self.poses[i.min(self.poses.len() - 1)]
    }
    fn contains(&self, p: Vec3) -> bool {
        if self.cells.is_empty() {
            self.form.strips.iter().any(|s| {
                s.cap(p.truncate())
                    .is_some_and(|(a, b)| self.flat || p.z >= a && p.z <= b)
            })
        } else {
            self.cells
                .contains(&(p / 3.125).floor().to_array().map(|x| x as i16))
        }
    }
    fn overlaps(&self, wall: Vec3, extent: Vec3) -> Option<usize> {
        let local = (self.min + self.max) * 0.5;
        let half = (self.max - self.min) * 0.5;
        for i in 0..self.poses.len() {
            let a = self.pose(i);
            let b = self.pose(i + 1);
            let angle = a.turn.angle_between(b.turn);
            let bounds = |pose: Pose| {
                let m = glam::Mat3::from_quat(pose.turn);
                (m.x_axis * half.x).abs() + (m.y_axis * half.y).abs() + (m.z_axis * half.z).abs()
            };
            // A point on an interpolated rigid arc deviates from its chord by at most r angle^2 / 8.
            let r = (local.abs() + half).length();
            let pad = r * angle * angle * 0.125;
            let h = bounds(a).max(bounds(b)) + Vec3::splat(pad);
            if swept_overlap(a.point(local), b.point(local), h, wall, extent) {
                return Some(i);
            }
        }
        None
    }
}

pub(super) fn validate(
    book: &Book,
    game: &Project,
    rig: &Rig,
    shapes: &BTreeMap<String, Shape>,
) -> Result<(), String> {
    let cargo = contact::loads(book, game, rig, shapes)?;
    for id in &book.obstacles {
        let wall = game
            .actor(id)
            .ok_or("Missing obstacle: restore the named clearance actor")?;
        let pos = wall.placement();
        if pos.rotation != [0.; 3] || pos.scale3() != [1.; 3] || !wall.graph.lists.is_empty() {
            return Err(format!(
                "{} moves or turns: use a fixed box for offline clearance",
                wall.name
            ));
        }
        let at = Vec3::from(pos.position);
        let (p, h) = match wall.visual() {
            Some(Visual::Rect { size, .. }) => {
                (at.truncate().extend(0.), v(*size).extend(0.) * 0.5)
            }
            Some(Visual::Cuboid { size, .. }) => (at * 100., Vec3::from(*size) * 50.),
            _ => return Err("Invalid obstacle: choose an axis-aligned solid box".into()),
        };
        for (path, load) in &cargo {
            if let Some(i) = load.hits(p, h) {
                return Err(format!(
                    "Cargo {path} strikes {} at key {i}: widen the route or choose a smaller load",
                    wall.name
                ));
            }
        }
        for (path, shape) in shapes {
            if let Some(i) = shape.overlaps(p, h) {
                return Err(format!(
                    "{path} strikes {} at key {i}: shrink the section or widen the route",
                    wall.name
                ));
            }
        }
    }
    payload::validate(book, shapes, &cargo)?;
    for seam in &book.seams {
        let path = &seam.child;
        let parent = rig
            .roles
            .get(path)
            .and_then(|r| r.socket.as_ref())
            .ok_or_else(|| format!("{path} has no socket: choose an attached child"))?;
        let get = |s: &str| {
            shapes
                .get(s)
                .ok_or_else(|| format!("{s} has no contour: define both sides of the joint"))
        };
        let (a, b) = (get(path)?, get(parent)?);
        let anchor = Vec3::from_array(seam.anchor);
        if !anchor.is_finite() || !a.contains(anchor) {
            return Err(format!(
                "{path} misses its pin: put the anchor inside its solid"
            ));
        }
        let other = seam.other.map(Vec3::from);
        if other.is_some_and(|v| !v.is_finite() || !b.contains(v)) {
            return Err(format!(
                "{parent} misses the {path} pin: place both ends inside the joint"
            ));
        }
        let count = a.poses.len().max(b.poses.len());
        if [a, b]
            .iter()
            .any(|s| s.poses.len() != 1 && s.poses.len() != count)
        {
            return Err(format!("{path} has unmatched keys: align the two tracks"));
        }
        for i in 0..count {
            for k in 0..4 {
                let u = k as f32 * 0.25;
                let t = a.pose(i).blend(a.pose(i + 1), u);
                let p = t.point(anchor);
                let q = b.pose(i).blend(b.pose(i + 1), u);
                let p = other.map_or(p, |pin| p.lerp(q.point(pin), 0.5));
                if !b.contains(q.turn.inverse() * (p - q.at))
                    || (other.is_some() && !a.contains(t.turn.inverse() * (p - t.at)))
                {
                    return Err(format!(
                        "Open seam {path} to {parent} at key {i}: move the pin or widen the joint"
                    ));
                }
            }
        }
    }
    Ok(())
}
