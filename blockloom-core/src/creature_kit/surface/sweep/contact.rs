//! Verify the cargo track and the prescribed grip in addition to the world clearance.
use super::*;
use crate::creature_kit::{Function, swept_ball};

pub(super) struct Load {
    pub(super) poses: Vec<Pose>,
    pub(super) half: Vec3,
    round: bool,
}

impl Load {
    pub fn new(a: &Actor, flat: bool) -> Result<Self, String> {
        let poses = poses(a, flat)?;
        let (half, round) = match a.visual() {
            Some(Visual::Cuboid { size, .. }) if !flat => (Vec3::from(*size) * 50., false),
            Some(Visual::Sphere { radius, .. }) if !flat => (Vec3::splat(radius * 100.), true),
            Some(Visual::Rect { size, .. }) if flat => (v(*size).extend(0.) * 0.5, false),
            Some(Visual::Circle { radius, .. }) if flat => (Vec3::splat(*radius), true),
            _ => return Err(format!("Unknown cargo shape {}: use a box or ball", a.name)),
        };
        if !half.is_finite()
            || (if flat {
                half.truncate().min_element()
            } else {
                half.min_element()
            }) <= 0.
            || poses.iter().any(|p| !p.turn.is_near_identity())
        {
            return Err(format!(
                "Unsupported cargo transform on {}: use a positive size without rotation",
                a.name
            ));
        }
        Ok(Self { poses, half, round })
    }

    pub fn hits(&self, wall: Vec3, extent: Vec3) -> Option<usize> {
        (0..self.poses.len()).find(|&i| {
            let a = self.poses[i].at;
            let b = self.poses[(i + 1).min(self.poses.len() - 1)].at;
            if self.round {
                swept_ball(a, b, self.half.x, wall, extent)
            } else {
                swept_overlap(a, b, self.half, wall, extent)
            }
        })
    }

    pub fn check(&self, pad: &Contact, shape: &Shape) -> Result<(), String> {
        let path = &pad.part;
        let point = Vec3::from_array(pad.point);
        let face = Vec3::from_array(pad.face);
        let axis = if shape.flat {
            if face.x.abs() / self.half.x > face.y.abs() / self.half.y {
                0
            } else {
                1
            }
        } else {
            let rel = (face / self.half).abs();
            (0..3).max_by(|&a, &b| rel[a].total_cmp(&rel[b])).unwrap()
        };
        let mut normal = Vec3::ZERO;
        normal[axis] = face[axis].signum();
        if self.round
            || !point.is_finite()
            || !face.is_finite()
            || (face[axis].abs() - self.half[axis]).abs() > 0.0001
            || (face.abs() - self.half).max_element() > 0.0001
            || pad.first > pad.last
            || self.poses.len() <= pad.last
            || shape.poses.len() <= pad.last
        {
            return Err(format!(
                "Invalid grip on {path}: choose a face of a cargo box and an interval covered by both tracks"
            ));
        }
        let held = self.poses.iter().enumerate().take(pad.last + 1);
        for (i, cargo) in held.skip(pad.first) {
            let pose = shape.pose(i);
            let at = cargo.at + face;
            let outward = pose.turn.inverse() * normal;
            if (pose.point(point) - at).length() > 0.025
                || !shape.contains(point + 0.05 * outward)
                || shape.contains(point - 0.3 * outward)
            {
                return Err(format!(
                    "Lost contact on {path} at key {i}: align the exposed pad with {}",
                    pad.target
                ));
            }
            if i < pad.last {
                // The face translates along the segment. Bound the pin's intervening arc.
                let angle = pose.turn.angle_between(shape.pose(i + 1).turn);
                if point.length() * angle * angle * 0.125 > 0.025 {
                    return Err(format!(
                        "Uncertain grip on {path} after key {i}: add a contact key"
                    ));
                }
            }
        }
        Ok(())
    }
}

pub(super) fn loads(
    book: &Book,
    game: &Project,
    rig: &Rig,
    shapes: &BTreeMap<String, Shape>,
) -> Result<BTreeMap<String, Load>, String> {
    let mut loads = BTreeMap::new();
    if book.contacts.is_empty() {
        return Ok(loads);
    }
    for (path, binding) in &rig.roles {
        if binding.function == Function::Cargo {
            let a = game
                .actor(&binding.actor)
                .ok_or_else(|| format!("Missing {path}: restore this cargo actor"))?;
            loads.insert(path.clone(), Load::new(a, book.profile == Profile::Planar)?);
        }
    }
    for pad in &book.contacts {
        let shape = shapes
            .get(&pad.part)
            .filter(|_| rig.roles[&pad.part].function == Function::Contact)
            .ok_or_else(|| format!("Unknown pad {}: select a painted contact", pad.part))?;
        let cargo = loads.get(&pad.target).ok_or_else(|| {
            format!(
                "Unknown load {}: choose the matching cargo role",
                pad.target
            )
        })?;
        cargo.check(pad, shape)?;
    }
    Ok(loads)
}
