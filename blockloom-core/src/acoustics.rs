//! Early arrivals in a single frozen, metre-scale scene of opaque boxes.
//! Compute on the presentation thread, after local voice admission.

use crate::physics::doorway3::Frame3;
use crate::sound::{distance_gain, max_audible_distance};
use glam::{DMat3, DVec3};
pub use glam::{Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};

pub const MAX_OBSTACLES: usize = 32;
pub const MAX_REFLECTORS: usize = 8;
pub const MAX_REFLECTIONS: usize = 4;
pub const SOUND_SPEED: f32 = 343.;

// Keep f32 placement resolution within a millimetre. Solve the submitted
// geometry in f64 and exclude grazing contacts within one micrometre.
const EXTENT: f32 = 8192.;
const EPS: f64 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    /// Immediate clear direct plus at most one tap at its excess travel time.
    Pilot,
    /// Absolute travel times. A reflection may arrive without a clear direct.
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    /// Fractions of incident energy lost at low, middle and high frequencies.
    pub absorption: [f32; 3],
}

impl Material {
    pub fn validate(self) -> Result<(), Unavailable> {
        if self.absorption.iter().all(|a| (0.0..=1.0).contains(a)) {
            Ok(())
        } else {
            Err(Unavailable::InvalidMaterial)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Obstacle {
    /// Unique scene slot in 1..2^29, stable through material and pose changes.
    pub id: u64,
    pub center: Vec3,
    pub rotation: Quat,
    pub half: Vec3,
    /// No material means a blocker only. Each box has six finite faces.
    pub material: Option<Material>,
}

impl Obstacle {
    pub fn validate(&self) -> Result<(), Unavailable> {
        if !(1..(1 << 29)).contains(&self.id) {
            return Err(Unavailable::InvalidId);
        }
        if !in_bounds(self.center)
            || !in_bounds(self.half)
            || f64::from(self.half.min_element()) <= EPS
            || !self.rotation.is_normalized()
        {
            return Err(Unavailable::InvalidGeometry);
        }
        if let Some(material) = self.material {
            material.validate()?;
        }
        Ok(())
    }

    /// Place a local box from its owner's current pose, with scale already
    /// applied to dimensions and offset. Reject shear, scale and handedness flips.
    pub fn in_frame(self, frame: Frame3) -> Result<Self, Unavailable> {
        self.validate()?;
        let r = frame.rotation;
        if !in_bounds(frame.translation)
            || !r.is_finite()
            || !(r.transpose() * r).abs_diff_eq(Mat3::IDENTITY, 1e-5)
            || r.determinant() <= 0.
        {
            return Err(Unavailable::InvalidFrame);
        }
        let placed = Self {
            center: frame.point(self.center),
            rotation: (Quat::from_mat3(&r) * self.rotation).normalize(),
            ..self
        };
        placed.validate()?;
        Ok(placed)
    }
}

fn in_bounds(v: Vec3) -> bool {
    v.is_finite() && v.abs().max_element() <= EXTENT
}

#[derive(Clone, Copy, Debug)]
pub struct Snapshot<'a> {
    /// The provider advances this on world, ownership, pose, shape or material changes.
    pub revision: u64,
    /// All the declared acoustic geometry is present in this frame.
    pub covered: bool,
    pub obstacles: &'a [Obstacle],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    Incomplete,
    OverBudget,
    InvalidId,
    InvalidGeometry,
    InvalidMaterial,
    InvalidFrame,
    InvalidEndpoint,
    OutOfRange,
    Grazing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reflection {
    pub obstacle: u64,
    /// Local faces in order -X, +X, -Y, +Y, -Z, +Z.
    pub face: u8,
    /// The actual point used by both leg checks.
    pub point: DVec3,
}

impl Reflection {
    fn key(self) -> u64 {
        self.obstacle << 3 | u64::from(self.face)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrival {
    pub distance: f32,
    /// Listener toward the final contact, or toward the source for direct.
    pub direction: Vec3,
    /// Pressure multipliers, before distance falloff and mix controls.
    pub response: [f32; 3],
    pub delay_seconds: f32,
    /// In travel order from source to listener.
    pub bounces: [Option<Reflection>; 2],
}

impl Arrival {
    /// Ordered face identity within one world and voice. Equal time is not identity.
    pub fn key(&self) -> u64 {
        match self.bounces {
            [Some(a), Some(b)] => a.key() << 32 | b.key(),
            [Some(a), None] => a.key(),
            _ => 1,
        }
    }

    pub fn gain(&self) -> f32 {
        distance_gain(self.distance, true)
    }

    fn strength(&self) -> f32 {
        self.gain() * Vec3::from_array(self.response).max_element()
    }
}

/// No arrivals means no usable path in this finite family.
#[derive(Debug, PartialEq)]
pub struct Paths {
    pub revision: u64,
    pub source: Vec3,
    pub listener: Vec3,
    pub mode: Mode,
    pub direct: Option<Arrival>,
    pub reflected: Vec<Arrival>,
    /// Segment checks including rejected candidates.
    pub rays: u32,
}

impl Paths {
    pub fn is_current(
        &self,
        scene: Snapshot<'_>,
        source: Vec3,
        listener: Vec3,
        mode: Mode,
    ) -> bool {
        scene.covered
            && scene.revision == self.revision
            && self.source == source
            && self.listener == listener
            && self.mode == mode
    }

    fn keep(&mut self, arrival: Arrival, limit: usize) {
        let strength = arrival.strength();
        if strength <= 0. {
            return;
        }
        let rank = self.reflected.partition_point(|old| {
            old.strength() > strength || (old.strength() == strength && old.key() < arrival.key())
        });
        if rank < limit {
            if self.reflected.len() == limit {
                self.reflected.pop();
            }
            self.reflected.insert(rank, arrival);
        }
    }
}

/// The snapshot holds still for this solve. No retarded motion or Doppler.
pub fn solve(
    scene: Snapshot<'_>,
    source: Vec3,
    listener: Vec3,
    mode: Mode,
) -> Result<Paths, Unavailable> {
    if !scene.covered {
        return Err(Unavailable::Incomplete);
    }
    if scene.obstacles.len() > MAX_OBSTACLES
        || scene
            .obstacles
            .iter()
            .filter(|o| o.material.is_some())
            .count()
            > MAX_REFLECTORS
    {
        return Err(Unavailable::OverBudget);
    }
    let s = source.as_dvec3();
    let l = listener.as_dvec3();
    let d = s.distance(l);
    if !in_bounds(source) || !in_bounds(listener) || d <= EPS {
        return Err(Unavailable::InvalidEndpoint);
    }
    if d as f32 >= max_audible_distance(true) {
        return Err(Unavailable::OutOfRange);
    }
    let mut solids = Vec::with_capacity(scene.obstacles.len());
    for (index, obstacle) in scene.obstacles.iter().enumerate() {
        obstacle.validate()?;
        if scene.obstacles[..index].iter().any(|o| o.id == obstacle.id) {
            return Err(Unavailable::InvalidId);
        }
        let solid = Solid::new(*obstacle);
        if solid.contains(s) || solid.contains(l) {
            return Err(Unavailable::InvalidEndpoint);
        }
        solids.push(solid);
    }
    let limit = if mode == Mode::Pilot {
        1
    } else {
        MAX_REFLECTIONS
    };
    let mut paths = Paths {
        revision: scene.revision,
        source,
        listener,
        mode,
        direct: None,
        reflected: Vec::with_capacity(limit),
        rays: 0,
    };
    let mut trace = Trace {
        solids: &solids,
        source: s,
        listener: l,
        reference: if mode == Mode::Pilot { d } else { 0. },
        rays: 0,
    };
    if trace.visible(None, None)? {
        paths.direct = Some(Arrival {
            distance: d as f32,
            direction: (s - l).normalize().as_vec3(),
            response: [1.; 3],
            delay_seconds: (d - trace.reference) as f32 / SOUND_SPEED,
            bounces: [None, None],
        });
    } else if mode == Mode::Pilot {
        paths.rays = trace.rays;
        return Ok(paths);
    }

    // Each endpoint can face at most three faces per box. Convexity
    // excludes consecutive bounces on a single box.
    let mut last_faces = Vec::new();
    if mode == Mode::Full {
        last_faces.extend(solids.iter().flat_map(|solid| solid.images(l)));
    }
    for first in solids.iter().flat_map(|solid| solid.images(s)) {
        if let Some(arrival) = trace.reflection(first, None) {
            paths.keep(arrival, limit);
        }
        for &last in &last_faces {
            if first.solid.id != last.solid.id
                && let Some(arrival) = trace.reflection(first, Some(last))
            {
                paths.keep(arrival, limit);
            }
        }
    }
    paths.rays = trace.rays;
    Ok(paths)
}

struct Solid {
    id: u64,
    center: DVec3,
    to_local: DMat3,
    half: DVec3,
    response: Vec3,
}

impl Solid {
    fn new(obstacle: Obstacle) -> Self {
        Self {
            id: obstacle.id,
            center: obstacle.center.as_dvec3(),
            to_local: DMat3::from_quat(obstacle.rotation.as_dquat().normalize()).transpose(),
            half: obstacle.half.as_dvec3(),
            response: obstacle.material.map_or(Vec3::ZERO, |m| {
                Vec3::from_array(m.absorption.map(|a| (1. - a).sqrt()))
            }),
        }
    }

    fn local(&self, p: DVec3) -> DVec3 {
        self.to_local * (p - self.center)
    }

    fn contains(&self, p: DVec3) -> bool {
        (self.local(p).abs() - self.half).max_element() <= EPS
    }

    fn images(&self, p: DVec3) -> impl Iterator<Item = Image<'_>> {
        let local = self.local(p);
        (0..3).filter_map(move |axis| {
            let depth = local[axis].abs() - self.half[axis];
            if self.response == Vec3::ZERO || depth <= EPS {
                return None;
            }
            let normal = self.to_local.row(axis) * local[axis].signum();
            Some(Image {
                solid: self,
                point: p - 2. * depth * normal,
                normal,
                axis,
                face: (2 * axis + usize::from(local[axis] > 0.)) as u8,
            })
        })
    }
}

#[derive(Clone, Copy)]
struct Image<'a> {
    solid: &'a Solid,
    point: DVec3,
    normal: DVec3,
    axis: usize,
    face: u8,
}

impl Image<'_> {
    fn depth(self, p: DVec3) -> f64 {
        (p - self.solid.center).dot(self.normal) - self.solid.half[self.axis]
    }

    fn hit(self, target: DVec3) -> Option<Reflection> {
        let h = -self.depth(self.point);
        let k = self.depth(target);
        if k <= EPS {
            return None;
        }
        let point = self.point.lerp(target, h / (h + k));
        let border = self.solid.half - self.solid.local(point).abs();
        if border[(self.axis + 1) % 3] <= EPS || border[(self.axis + 2) % 3] <= EPS {
            return None;
        }
        Some(Reflection {
            obstacle: self.solid.id,
            face: self.face,
            point,
        })
    }
}

struct Trace<'a> {
    solids: &'a [Solid],
    source: DVec3,
    listener: DVec3,
    reference: f64,
    rays: u32,
}

impl Trace<'_> {
    fn reflection(&mut self, first: Image<'_>, last: Option<Image<'_>>) -> Option<Arrival> {
        // Unfold both ends. The straight line must cross the first face,
        // then the last face, strictly inside each rectangle.
        let target = last.map_or(self.listener, |image| image.point);
        let distance = first.point.distance(target);
        if distance as f32 >= max_audible_distance(true) {
            return None;
        }
        let a = first.hit(target)?;
        let mut response = first.solid.response;
        let b = if let Some(last) = last {
            let b = last.hit(first.point)?;
            if first.depth(b.point) <= EPS || last.depth(a.point) <= EPS {
                return None;
            }
            if !self.visible(Some(a), Some(b)).ok()? {
                return None;
            }
            response *= last.solid.response;
            Some(b)
        } else {
            None
        };
        let end = b.unwrap_or(a);
        if !self.visible(None, Some(a)).ok()? || !self.visible(Some(end), None).ok()? {
            return None;
        }

        Some(Arrival {
            distance: distance as f32,
            direction: (end.point - self.listener).normalize().as_vec3(),
            response: response.to_array(),
            delay_seconds: (distance - self.reference).max(0.) as f32 / SOUND_SPEED,
            bounces: [Some(a), b],
        })
    }

    // Derive both segment endpoints from the same contacts the caller receives.
    fn visible(
        &mut self,
        from: Option<Reflection>,
        to: Option<Reflection>,
    ) -> Result<bool, Unavailable> {
        self.rays += 1;
        let a = from.map_or(self.source, |c| c.point);
        let b = to.map_or(self.listener, |c| c.point);
        let mut grazing = false;
        for solid in self.solids {
            let start = solid.local(a);
            let end = solid.local(b);
            // A segment leaving a convex box strictly into its face's outer
            // half-space meets it only at the verified contact.
            let outward = |contact: Reflection, other: DVec3| {
                let axis = usize::from(contact.face / 2);
                let sign = if contact.face.is_multiple_of(2) {
                    -1.
                } else {
                    1.
                };
                contact.obstacle == solid.id && sign * other[axis] > solid.half[axis] + EPS
            };
            if from.is_some_and(|c| outward(c, end)) || to.is_some_and(|c| outward(c, start)) {
                continue;
            }
            if intersects(start, end, solid.half + EPS) {
                if intersects(start, end, solid.half - EPS) {
                    return Ok(false);
                }
                grazing = true;
            }
        }
        if grazing {
            Err(Unavailable::Grazing)
        } else {
            Ok(true)
        }
    }
}

fn intersects(a: DVec3, b: DVec3, half: DVec3) -> bool {
    let (mut enter, mut exit) = (0_f64, 1_f64);
    for i in 0..3 {
        let d = b[i] - a[i];
        if d == 0. {
            if a[i].abs() > half[i] {
                return false;
            }
            continue;
        }
        let lo = (-half[i] - a[i]) / d;
        let hi = (half[i] - a[i]) / d;
        enter = enter.max(lo.min(hi));
        exit = exit.min(lo.max(hi));
        if enter > exit {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests;
