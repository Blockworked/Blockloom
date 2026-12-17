//! `Parent`: every move a parent makes is made to its children, as on desktop.

use std::collections::HashMap;

use blockloom_core::{project::Project, scene::Placement};
use rapier3d::glamx::{EulerRot, Quat, Vec3};

/// Each child's pose in its parent's frame, parents before children.
#[derive(Default)]
pub struct Links(Vec<Link>);

struct Link {
    child: String,
    parent: String,
    offset: Vec3,
    turn: Quat,
    /// Where `follow` last put the child, so a block's move is kept.
    placed: Option<([f32; 3], [f32; 3])>,
}

fn pose(p: &Placement) -> (Vec3, Quat, Vec3) {
    let [x, y, z] = p.rotation.map(f32::to_radians);
    let scale = Vec3::from(p.scale3().map(|s| if s.abs() < 1e-6 { 1. } else { s }));
    (
        Vec3::from(p.position),
        Quat::from_euler(EulerRot::XYZ, x, y, z),
        scale,
    )
}

impl Links {
    /// Stands authored offsets in their parent's frame, as the desktop world is built.
    pub fn new(project: &mut Project) -> Self {
        let parents: HashMap<String, String> = project
            .actors
            .iter()
            .filter_map(|a| Some((a.id.clone(), a.parent()?.to_owned())))
            .collect();
        let depth = |id: &String| {
            let mut at = id;
            let mut n = 0;
            while let Some(up) = parents.get(at)
                && n <= parents.len()
            {
                at = up;
                n += 1;
            }
            n
        };
        let mut order: Vec<_> = parents.keys().cloned().collect();
        order.sort_by_key(|id| (depth(id), id.clone()));
        let mut links = Self::default();
        for child in order {
            // A loop would never settle; desktop refuses one too.
            if depth(&child) <= parents.len() {
                links.attach(project, &child, &parents[&child]);
            }
        }
        links
    }

    /// A clone hangs where its template hangs, from where it stands now.
    pub fn adopt(&mut self, project: &mut Project, child: &str) {
        let Some(parent) = project
            .actor(child)
            .and_then(|a| a.parent())
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
        else {
            return;
        };
        self.attach(project, child, &parent);
    }

    /// Drops every link that names a deleted actor.
    pub fn forget(&mut self, id: &str) {
        self.0.retain(|l| l.child != id && l.parent != id);
    }

    fn attach(&mut self, project: &mut Project, child: &str, parent: &str) {
        self.0.retain(|l| l.child != child);
        let (Some(p), Some(c)) = (project.actor(parent), project.actor(child)) else {
            return;
        };
        let (at, rot, scale) = pose(&p.placement());
        let offset = c.parent_offset();
        let Some(c) = project.actor_mut(child) else {
            return;
        };
        if let Some(offset) = offset {
            c.components.placement_mut().position =
                (at + rot * (scale * Vec3::from(offset))).to_array();
        }
        let (mine, turn, _) = pose(&c.placement());
        self.0.push(Link {
            child: child.to_owned(),
            parent: parent.to_owned(),
            offset: rot.inverse() * (mine - at) / scale,
            turn: rot.inverse() * turn,
            placed: None,
        });
    }

    /// `set my parent to`: an empty name takes the child off. Loops are refused.
    pub fn set(&mut self, project: &mut Project, child: &str, wanted: &str) {
        let wanted = wanted.trim();
        if wanted.is_empty() {
            self.0.retain(|l| l.child != child);
            if let Some(a) = project.actor_mut(child) {
                a.components.set_parent("");
            }
            return;
        }
        let parent = if wanted.eq_ignore_ascii_case("myself") || wanted.eq_ignore_ascii_case("me")
        {
            child.to_owned()
        } else if project.actor(wanted).is_some() {
            wanted.to_owned()
        } else {
            match project
                .actors
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(wanted))
            {
                Some(a) => a.id.clone(),
                None => return,
            }
        };
        let mut at = parent.as_str();
        loop {
            if at == child {
                return;
            }
            match self.0.iter().find(|l| l.child == at) {
                Some(l) => at = &l.parent,
                None => break,
            }
        }
        if let Some(a) = project.actor_mut(child) {
            a.components.set_parent(&parent);
        }
        self.attach(project, child, &parent);
        // Keep parents ahead of their children after a relink.
        let mut sorted = Vec::with_capacity(self.0.len());
        while !self.0.is_empty() {
            let ready = self
                .0
                .iter()
                .position(|l| !self.0.iter().any(|other| other.child == l.parent))
                .unwrap_or(0);
            sorted.push(self.0.remove(ready));
        }
        self.0 = sorted;
    }

    /// Carries each child with its parent, keeping any move made to the child itself.
    pub fn follow(&mut self, project: &mut Project) {
        for link in &mut self.0 {
            let (Some(p), Some(c)) = (project.actor(&link.parent), project.actor(&link.child))
            else {
                continue;
            };
            let (at, rot, scale) = pose(&p.placement());
            let now = c.placement();
            if link
                .placed
                .is_some_and(|placed| placed != (now.position, now.rotation))
            {
                let (mine, turn, _) = pose(&now);
                link.offset = rot.inverse() * (mine - at) / scale;
                link.turn = rot.inverse() * turn;
            }
            let (x, y, z) = (rot * link.turn).to_euler(EulerRot::XYZ);
            let Some(c) = project.actor_mut(&link.child) else {
                continue;
            };
            let place = c.components.placement_mut();
            place.position = (at + rot * (scale * link.offset)).to_array();
            place.rotation = [x, y, z].map(f32::to_degrees);
            link.placed = Some((place.position, place.rotation));
        }
    }

    /// Where a child stands in its parent's frame, for the local position reporters.
    pub fn local(&self, child: &str) -> Option<[f32; 3]> {
        self.0
            .iter()
            .find(|l| l.child == child)
            .map(|l| l.offset.to_array())
    }
}
