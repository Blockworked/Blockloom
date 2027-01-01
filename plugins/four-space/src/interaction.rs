//! A single local hand. Selection, hover, grabbing and contact are independent.
use crate::{
    Domain,
    edit::text,
    ray,
    space::{Result, Role},
    view::Cut,
};
use glam::{DVec3, DVec4};
use serde_json::Value;

pub(crate) struct Grip {
    pub part: String,
    pub root: String,
    local: DVec4,
}

impl Domain {
    pub(crate) fn anchor(&self) -> Result<DVec4> {
        let grip = self
            .grip
            .as_ref()
            .ok_or("Empty hand: grab a visible part first")?;
        let leaf = self.scene.leaves()?[self.scene.find(&grip.part)?];
        Ok(leaf.solid.pose.point(grip.local))
    }

    pub(crate) fn grab(&self, args: &Value, cast: bool) -> Result<Grip> {
        if self.grip.is_some() {
            return Err("Hand in use: release the current grip first".into());
        }
        let scene = &self.scene;
        let hit = if cast {
            Some(
                scene
                    .probe(ray(args)?)?
                    .ok_or("Missed the section: aim at a visible part")?,
            )
        } else {
            None
        };
        let id = match &hit {
            Some(p) => &p.object,
            None => text(args, "object")?,
        };
        let target = scene.leaves()?[scene.find(id)?];
        if target.root.role != Role::Moving {
            return Err("Fixed shape or sensor: grab a moving part".into());
        }
        let local = if let Some(p) = hit {
            p.local
        } else {
            let s = scene.in_view(target.solid);
            let anchor = match s.cut(scene.slice) {
                Cut::Sphere(center, _) => center,
                Cut::Polyhedron(faces) => {
                    // A convex combination of section vertices lies inside.
                    let points = faces.iter().flat_map(|f| f.points.iter().copied());
                    let count = points.clone().count();
                    points.sum::<DVec3>() / count as f64
                }
                _ => return Err("Outside slice: reveal the handle first".into()),
            };
            s.pose.inverse().point(anchor.extend(scene.slice))
        };
        Ok(Grip {
            part: target.node.id.clone(),
            root: target.root.id.clone(),
            local,
        })
    }
}
