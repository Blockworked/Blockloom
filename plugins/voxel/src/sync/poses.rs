//! Moving a member only changes its pose record. Its collider and material groups stay installed.
use crate::{
    World,
    assembly::{Assembly, travel::Trip},
    fracture::Fragment,
};
use blockloom_plugin_sdk::{Value, json};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pose {
    id: u64,
    incarnation: u64,
    revision: u64,
    tick: u64,
    position: [f32; 3],
    rotation: [f32; 4],
    velocity: [f32; 3],
    angular_velocity: [f32; 3],
    trip: Option<Trip>,
}

impl From<&Assembly> for Pose {
    fn from(body: &Assembly) -> Self {
        Self {
            id: body.id,
            incarnation: body.incarnation,
            revision: body.shape_revision,
            tick: body.solver_tick,
            position: body.position,
            rotation: body.rotation,
            velocity: body.velocity,
            angular_velocity: body.angular_velocity,
            trip: body.trip,
        }
    }
}

impl From<&Fragment> for Pose {
    fn from(body: &Fragment) -> Self {
        Self {
            id: body.id,
            incarnation: 1,
            revision: body.shape_revision,
            tick: 0,
            position: body.origin,
            rotation: body.rotation,
            velocity: body.velocity,
            angular_velocity: body.angular_velocity,
            trip: None,
        }
    }
}

impl Pose {
    fn matches(&self, expected: Self) -> bool {
        self.id == expected.id
            && self.incarnation == expected.incarnation
            && self.revision == expected.revision
            && self.tick >= expected.tick
            && self
                .position
                .iter()
                .chain(&self.velocity)
                .chain(&self.angular_velocity)
                .all(|v| v.is_finite())
            && (self.rotation.iter().map(|x| x * x).sum::<f32>() - 1.).abs() <= 0.001
    }
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Poses {
    assemblies: Vec<Pose>,
    fragments: Vec<Pose>,
}

impl Poses {
    /// The solver clock advances even when a sleeping body is unchanged.
    pub(super) fn same_motion(&self, next: &Self) -> bool {
        self.fragments == next.fragments
            && self.assemblies.len() == next.assemblies.len()
            && self
                .assemblies
                .iter()
                .zip(&next.assemblies)
                .all(|(a, b)| b.tick >= a.tick && *b == Pose { tick: b.tick, ..*a })
    }

    pub(super) fn sample(world: &World) -> Self {
        Self {
            assemblies: world.assemblies.values().map(Pose::from).collect(),
            fragments: world.fragments.values().map(Pose::from).collect(),
        }
    }

    pub(super) fn check(
        &self,
        assemblies: &BTreeMap<u64, Assembly>,
        fragments: &BTreeMap<u64, Fragment>,
    ) -> Result<(), String> {
        let bad = || "Invalid member pose: request the matching host snapshot".to_owned();
        if self.assemblies.len() != assemblies.len() || self.fragments.len() != fragments.len() {
            return Err(bad());
        }
        // An ordered, complete list binds each pose to exactly one live shape.
        for (p, body) in self.assemblies.iter().zip(assemblies.values()) {
            if !p.matches(body.into()) {
                return Err(bad());
            }
            if let Some(trip) = p.trip {
                trip.check_pose(
                    body.authority,
                    p.position,
                    p.rotation,
                    p.velocity,
                    p.angular_velocity,
                )
                .map_err(|e| e.to_string())?;
            }
        }
        for (p, body) in self.fragments.iter().zip(fragments.values()) {
            if !p.matches(body.into()) || p.tick != 0 || p.trip.is_some() {
                return Err(bad());
            }
        }
        Ok(())
    }

    pub(super) fn apply(
        self,
        assemblies: &mut BTreeMap<u64, Assembly>,
        fragments: &mut BTreeMap<u64, Fragment>,
        mut effects: Option<&mut Vec<Value>>,
    ) {
        for (p, body) in self.assemblies.into_iter().zip(assemblies.values_mut()) {
            let changed = p != Pose::from(&*body);
            body.position = p.position;
            body.rotation = p.rotation;
            body.velocity = p.velocity;
            body.angular_velocity = p.angular_velocity;
            body.solver_tick = p.tick;
            body.trip = p.trip;
            body.moved = false;
            if changed && let Some(out) = effects.as_mut() {
                out.push(body.pose());
            }
        }
        for (p, body) in self.fragments.into_iter().zip(fragments.values_mut()) {
            let changed = p != Pose::from(&*body);
            body.origin = p.position;
            body.rotation = p.rotation;
            body.velocity = p.velocity;
            body.angular_velocity = p.angular_velocity;
            if changed && let Some(out) = effects.as_mut() {
                out.push(
                    json!({"effect":"mesh_pose","name":crate::fracture::name(body.id),
                    "position":body.origin,"rotation":body.rotation,
                    "velocity":body.velocity,"angular_velocity":body.angular_velocity}),
                );
            }
        }
    }
}
