//! Limited linear drives share one seat lease, sequence and timeout.

use super::{ActivePilot, Seat};
use crate::World;
use crate::assembly::{self, AssemblyJoint, JointKind, JointMotorMode};
use blockloom_plugin_sdk::{Error, Value, serde_json};
use std::collections::BTreeMap;

const MAX_DRIVES: usize = 8;

impl ActivePilot {
    pub fn drives(&self, id: u64) -> bool {
        self.joint == id || self.links.contains(&id)
    }

    pub(super) fn axes(&self) -> impl Iterator<Item = u64> + '_ {
        std::iter::once(self.joint).chain(self.links.iter().copied())
    }

    pub(super) fn stop(&self, world: &mut World) -> Vec<Value> {
        self.axes()
            .flat_map(|id| super::set_joint_motor(world, id, JointMotorMode::Off, 0.))
            .collect()
    }
}

fn list<T: serde::de::DeserializeOwned>(input: &Value) -> Result<Vec<T>, Error> {
    let values: Vec<T> = match input {
        Value::String(text) if text.len() <= 2048 => serde_json::from_str(text),
        Value::Array(values) if values.len() <= MAX_DRIVES => serde_json::from_value(input.clone()),
        _ => {
            return Err(Error::bad_argument(
                "Invalid axis list: send a JSON array of at most eight items",
            ));
        }
    }
    .map_err(|_| {
        Error::bad_argument("Invalid axis values: use names for binding and numbers for targets")
    })?;
    if values.is_empty() || values.len() > MAX_DRIVES {
        return Err(Error::bad_argument(
            "Invalid axis count: list one to eight values",
        ));
    }
    Ok(values)
}

pub(super) fn links(world: &World, names: Option<&Value>) -> Result<Vec<u64>, Error> {
    let Some(input) = names else {
        return Ok(Vec::new());
    };
    list::<String>(input)?
        .iter()
        .map(|name| {
            world
                .joints
                .values()
                .find(|joint| joint.name == *name)
                .map(|joint| joint.id)
                .ok_or_else(|| {
                    Error::bad_argument(format!(
                        "Missing joint {name}: join the members before binding the seat"
                    ))
                })
        })
        .collect()
}

impl Seat {
    // Each new axis reaches one new member, starting with the seated assembly.
    pub(crate) fn connected(&self, id: u64, joints: &BTreeMap<u64, AssemblyJoint>) -> bool {
        if self.joint == 0 {
            return self.links.is_empty();
        }
        if self.links.len() >= MAX_DRIVES {
            return false;
        }
        let mut reached = vec![id];
        for axis in std::iter::once(&self.joint).chain(&self.links) {
            let Some(joint) = joints.get(axis) else {
                return false;
            };
            if joint.kind == JointKind::Fixed
                || (!self.links.is_empty()
                    && (joint.kind != JointKind::Slider
                        || !joint.limit_enabled
                        || joint.limit_min >= joint.limit_max))
            {
                return false;
            }
            match (reached.contains(&joint.a), reached.contains(&joint.b)) {
                (true, false) => reached.push(joint.b),
                (false, true) => reached.push(joint.a),
                _ => return false,
            }
        }
        true
    }
}

/// Stage all motor effects before changing any target or consuming the sequence.
pub(super) fn drive(
    world: &mut World,
    active: &ActivePilot,
    targets: &Value,
) -> Result<(f32, Vec<Value>), Error> {
    let values = list::<f32>(targets)?;
    if active.links.is_empty() || values.len() != active.links.len() + 1 {
        return Err(Error::bad_argument(
            "Incomplete drive group: supply the primary slider and every linked target in order",
        ));
    }
    let mut pending = Vec::new();
    let mut effects = Vec::new();
    for (id, &target) in active.axes().zip(&values) {
        let Some(joint) = world.joints.get(&id) else {
            return Err(Error::bad_argument(
                "Missing drive: repair the machine and mount again",
            ));
        };
        if joint.kind != JointKind::Slider
            || !joint.limit_enabled
            || !joint.enabled
            || joint.motor.max_force <= 0.
        {
            return Err(Error::bad_argument(format!(
                "Disabled or unbounded drive {}: enable a limited slider and set positive force",
                joint.name
            )));
        }
        if !target.is_finite() || !(joint.limit_min..=joint.limit_max).contains(&target) {
            return Err(Error::bad_argument(format!(
                "Target outside {} travel: use {} to {}",
                joint.name, joint.limit_min, joint.limit_max
            )));
        }
        if joint.motor.mode != JointMotorMode::Position || joint.motor.target != target {
            let mut next = joint.clone();
            next.motor.mode = JointMotorMode::Position;
            next.motor.target = target;
            effects.push(assembly::joint_effect(world, &next)?);
            pending.push(next);
        }
    }
    for joint in pending {
        world.joints.insert(joint.id, joint);
    }
    Ok((values[0], effects))
}
