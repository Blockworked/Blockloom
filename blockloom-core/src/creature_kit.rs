//! Offline authoring shared by native primitive rigs. No runtime registration.
pub mod appearance;
pub mod family;
#[cfg(not(target_arch = "wasm32"))]
pub mod history;
pub mod provider;
pub mod refs;
pub mod surface;
use crate::{project::Project, scene::Visual};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Profile {
    Blocks,
    Smooth,
    Cubic,
    Planar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Function {
    Body,
    Hinge,
    Contact,
    Signal,
    Mark,
    Eye,
    Wing,
    Cargo,
    Support,
    Limb,
}

impl std::str::FromStr for Function {
    type Err = String;
    fn from_str(word: &str) -> Result<Self, String> {
        serde_json::from_value(word.into()).map_err(|_| {
            format!("Unknown function {word}: use Body, Hinge, Contact, Signal, Eye, Wing, Support or Limb")
        })
    }
}

/// Role paths belong to the family. Actor ids belong to just this bake.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub function: Function,
    pub socket: Option<String>,
    pub actor: String,
    pub cells: Option<CellBlock>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rig {
    pub family: String,
    pub profile: Profile,
    pub motion: String,
    pub behavior: String,
    pub roles: BTreeMap<String, Binding>,
}

impl Rig {
    pub fn bind(
        &mut self,
        path: &str,
        function: Function,
        socket: Option<&str>,
        actor: String,
    ) -> Result<(), String> {
        if path.is_empty() || self.roles.keys().any(|key| key.eq_ignore_ascii_case(path)) {
            return Err(format!("Ambiguous role {path}: supply a unique path"));
        }
        self.roles.insert(
            path.into(),
            Binding {
                function,
                socket: socket.map(String::from),
                actor,
                cells: None,
            },
        );
        Ok(())
    }

    /// Follow the actual persisted bindings through the selected scene.
    pub fn verify(&self, project: &Project, required: &[(&str, Function)]) -> Result<(), String> {
        self.verify_surfaces(project, required, &BTreeSet::new())
    }

    fn verify_surfaces(
        &self,
        project: &Project,
        required: &[(&str, Function)],
        painted: &BTreeSet<String>,
    ) -> Result<(), String> {
        use Profile::*;
        let scene = project.active_scene();
        if self.family.is_empty()
            || self.behavior.is_empty()
            || self.motion.is_empty()
            || self.roles.is_empty()
        {
            return Err("Incomplete family: name its behavior, motion and roles".into());
        }
        if (self.profile == Planar) != (scene.world.mode == crate::scene::Mode::TwoD) {
            return Err("Scene dimension mismatch: choose the corresponding profile".into());
        }
        for &(path, kind) in required {
            if self.roles.get(path).map(|r| r.function) != Some(kind) {
                return Err(format!("Missing or mistyped {path}: bind a {kind:?}"));
            }
        }
        let mut ids = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for (path, r) in &self.roles {
            if !ids.insert(&r.actor) || !keys.insert(path.to_ascii_lowercase()) {
                return Err(format!("Duplicate {path}: use a distinct part and role"));
            }
            let mut next = r.socket.as_deref();
            let mut seen = BTreeSet::new();
            while let Some(parent) = next {
                if !seen.insert(parent) {
                    return Err(format!("Cycle at {parent}: remove the repeated socket"));
                }
                next = self
                    .roles
                    .get(parent)
                    .ok_or_else(|| format!("Missing {parent}: reconnect {path}"))?
                    .socket
                    .as_deref();
            }
            let mut matches = scene.actors.iter().filter(|a| a.id == r.actor);
            let a = matches
                .next()
                .ok_or_else(|| format!("Missing actor for {path}: restore the named part"))?;
            let grip =
                !painted.is_empty() && r.function == Function::Cargo && surface::grip_sensor(a);
            if path.is_empty()
                || (!grip
                    && (a.components.colliders().count() != 1
                        || !a.components.colliders().all(|c| {
                            c.enabled
                                && !c.trigger
                                && (painted.contains(path)
                                    || matches!(
                                        c.geometry,
                                        crate::physics::ColliderGeometry::FromLook
                                    ))
                        })))
            {
                return Err(format!(
                    "{path} has no matching solid: restore its FromLook collider"
                ));
            }
            if matches.next().is_some()
                || scene
                    .actors
                    .iter()
                    .filter(|p| p.name.eq_ignore_ascii_case(&a.name))
                    .count()
                    != 1
            {
                return Err(format!(
                    "Ambiguous actor for {path}: give it a unique name and id"
                ));
            }
            if painted.contains(path) {
                if !surface::binding(a, self.profile) {
                    return Err(format!(
                        "{path} lost its surface or solid: restore the matching sprite polygon or model mesh"
                    ));
                }
                continue;
            }
            let supported = match (self.profile, a.visual()) {
                (Smooth, Some(Visual::Cuboid { .. }))
                    if matches!(r.function, Function::Mark | Function::Cargo) =>
                {
                    true
                }
                (Smooth, Some(Visual::Sphere { .. } | Visual::Capsule { .. })) => true,
                (Cubic, Some(Visual::Cuboid { size, color })) => r
                    .cells
                    .as_ref()
                    .is_some_and(|grid| grid.matches(*size, color)),
                (Blocks, Some(Visual::Cuboid { .. })) => true,
                (Planar, Some(Visual::Circle { .. } | Visual::Rect { .. })) => true,
                _ => false,
            };
            if !supported {
                return Err(format!(
                    "{path} shape mismatch: use a {:?} part",
                    self.profile
                ));
            }
        }
        Ok(())
    }
}

/// A named drawing stream is independent of the order or number of siblings.
pub fn draw(seed: u64, family: &str, role: &str) -> u32 {
    let bytes = Sha256::digest(format!("1/{seed}/{family}/{role}"));
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

/// Sweep a translating box over one linear interval. Touching counts as a hit.
pub fn swept_overlap(
    a: glam::Vec3,
    b: glam::Vec3,
    half: glam::Vec3,
    centre: glam::Vec3,
    extent: glam::Vec3,
) -> bool {
    let radius = half + extent;
    if (a.min(b) - centre).cmpgt(radius).any() || (centre - a.max(b)).cmpgt(radius).any() {
        return false;
    }
    let delta = b - a;
    let offset = centre - a;
    let (mut start, mut end) = (0.0_f32, 1.0_f32);
    for i in 0..3 {
        if delta[i] != 0. {
            let lo = (offset[i] - radius[i]) / delta[i];
            let hi = (offset[i] + radius[i]) / delta[i];
            start = start.max(lo.min(hi));
            end = end.min(lo.max(hi));
        }
    }
    start <= end
}

/// Sweep a sphere against a box, or a disk against a rectangle with both Z values zero.
pub fn swept_ball(
    a: glam::Vec3,
    b: glam::Vec3,
    radius: f32,
    centre: glam::Vec3,
    extent: glam::Vec3,
) -> bool {
    if !swept_overlap(a, b, glam::Vec3::splat(radius), centre, extent) {
        return false;
    }
    let origin = a.as_dvec3() - centre.as_dvec3();
    let step = b.as_dvec3() - a.as_dvec3();
    let bound = extent.as_dvec3();
    let delta = |t: f64| {
        let p = origin + t * step;
        p - p.clamp(-bound, bound)
    };
    // Squared distance to a convex solid has a monotone derivative along the segment.
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..44 {
        let mid = (lo + hi) * 0.5;
        if step.dot(delta(mid)) < 0. {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    delta(lo).length_squared().min(delta(hi).length_squared()) <= f64::from(radius).powi(2) + 1e-12
}

#[cfg(test)]
mod sweeps {
    use super::*;
    use glam::Vec3 as V;

    #[test]
    fn corner_misses_and_between_key_contacts() {
        let p = V::new(1.9, 1.9, 0.);
        assert!(swept_overlap(p, p, V::ONE, V::ZERO, V::ONE));
        assert!(!swept_ball(p, p, 1., V::ZERO, V::ONE));
        assert!(swept_ball(
            V::new(-3., 2., 0.),
            V::new(3., 2., 0.),
            1.,
            V::ZERO,
            V::ONE
        ));
        assert!(swept_overlap(
            -3. * V::X,
            3. * V::X,
            V::ONE,
            V::ZERO,
            V::ONE
        ));
        assert!(!swept_overlap(
            5. * V::X,
            5. * V::Y,
            V::ONE,
            V::ZERO,
            V::ONE
        ));
    }
}

/// One filled run per x row on a part-local eighth-metre lattice.
/// A rigid translation can carry the entire lattice off the world grid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellBlock {
    pub dimensions: [u8; 3],
    pub material: String,
}
impl CellBlock {
    pub fn occupied(&self, cell: [i32; 3]) -> bool {
        cell.iter()
            .zip(self.dimensions)
            .all(|(&c, n)| c >= 0 && c < i32::from(n))
    }
    pub fn size(&self) -> Result<[f32; 3], String> {
        if self.dimensions.iter().any(|n| !(1..=16).contains(n)) {
            return Err("Invalid lattice: use 1 to 16 cells on each axis".into());
        }
        Ok(self.dimensions.map(|n| f32::from(n) / 8.))
    }
    fn matches(&self, size: [f32; 3], color: &str) -> bool {
        self.size() == Ok(size) && self.material == color
    }
}
