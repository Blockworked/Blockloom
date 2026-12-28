//! Seats, pilot leases and bounded joint input for powered assemblies.
//!
//! One host-owned actor sits in one seat at a time. A mount issues a lease
//! and incarnation, input must carry that lease and increasing sequence, a
//! timeout switches the driven motor off without touching body velocity, and
//! seat loss emits a forced eject for the runtime to sweep clear.

use crate::World;
use crate::assembly::{self, Assembly, JointMotorMode};
use crate::fracture::rotate;
use blockloom_plugin_sdk::{Error, Host, Value, json};
use serde::{Deserialize, Serialize};

mod groups;

/// Fixed ticks without input before the driven motor switches off.
pub const PILOT_TIMEOUT_TICKS: u64 = 12;
/// How far in metres a player may stand from a seat and still mount.
pub const MOUNT_REACH: f32 = 6.0;
/// Fixed solver ticks a stalled command takes before it reports blocked.
const BLOCKED_TICKS: u32 = 3;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Seat {
    pub name: String,
    /// Local bearing cell; edits and split keep this cell with the seat.
    pub cell: [i32; 3],
    /// Actor anchor in the assembly's body frame, metres from the pivot.
    pub anchor: [f32; 3],
    /// Exit offset from the anchor in the body frame, metres.
    #[serde(default)]
    pub exit: [f32; 3],
    /// Joint this seat drives; zero after a split until the seat is redefined.
    #[serde(default)]
    pub joint: u64,
    /// Additional sliders in command order. A group must form a tree.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<u64>,
    /// Maximum velocity in degrees or metres per second.
    #[serde(default = "default_speed")]
    pub speed: f32,
}

fn default_speed() -> f32 {
    90.0
}

#[derive(Clone, Debug)]
pub struct ActivePilot {
    pub actor: String,
    pub guest_epoch: Option<u64>,
    pub assembly: u64,
    pub seat: String,
    pub lease: u64,
    pub incarnation: u64,
    pub joint: u64,
    pub links: Vec<u64>,
    pub anchor: [f32; 3],
    pub exit: [f32; 3],
    pub last_seq: u64,
    pub last_input_tick: u64,
    pub drive_active: bool,
    pub mode: JointMotorMode,
    pub target: f32,
    pub stall_ticks: u32,
    pub blocked: bool,
    pub reason: String,
    pub timed_out: bool,
}

fn vec_add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn world_point(assembly: &Assembly, local: [f32; 3]) -> [f32; 3] {
    vec_add(assembly.position, rotate(assembly.rotation, local))
}

fn assembly_of(world: &World, id: u64) -> Result<&Assembly, Error> {
    world
        .assemblies
        .get(&id)
        .ok_or_else(|| Error::bad_argument("No assembly has that id: list them with assemblies"))
}

pub(super) fn check_name(name: &str, what: &str) -> Result<(), Error> {
    if name.is_empty() || name.len() > 64 {
        return Err(Error::bad_argument(format!(
            "A {what} name is 1 to 64 characters: give it a short name"
        )));
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(Error::bad_argument(format!(
            "A {what} name uses letters, digits, underscores or hyphens: rename it"
        )));
    }
    Ok(())
}

fn pilot_effect(active: &ActivePilot, action: &str) -> Value {
    json!({
        "effect": "pilot",
        "action": action,
        "body": assembly::name(active.assembly),
        "incarnation": active.incarnation,
        "seat": active.seat,
        "actor": active.actor,
        "lease": active.lease,
        "anchor": active.anchor,
        "exit": active.exit,
    })
}

fn set_joint_motor(
    world: &mut World,
    joint_id: u64,
    mode: JointMotorMode,
    target: f32,
) -> Vec<Value> {
    let changed = {
        let Some(joint) = world.joints.get_mut(&joint_id) else {
            return Vec::new();
        };
        joint.motor.mode = mode;
        joint.motor.target = target;
        joint.clone()
    };
    assembly::joint_effect(world, &changed)
        .map(|effect| vec![effect])
        .unwrap_or_default()
}

/// Define a seat on a solid bearing cell and bind its drives.
#[allow(clippy::too_many_arguments)]
pub fn define_seat(
    world: &mut World,
    id: u64,
    name: &str,
    cell: [i32; 3],
    offset: [f32; 3],
    exit: [f32; 3],
    joint_id: u64,
    speed: f32,
    links: Option<&Value>,
) -> Result<Value, Error> {
    check_name(name, "seat")?;
    if offset.iter().chain(&exit).any(|v| !v.is_finite()) || !speed.is_finite() {
        return Err(Error::bad_argument(
            "Seat anchor, exit and speed must be finite: check the numbers",
        ));
    }
    if speed <= 0.0 || speed > 720.0 {
        return Err(Error::bad_argument(
            "Invalid seat speed: use a positive value up to 720 units per second",
        ));
    }
    let assembly = assembly_of(world, id)?.clone();
    let grid = assembly.restore(world)?;
    if !grid.contains(cell) || !grid.stops(cell) {
        return Err(Error::bad_argument(format!(
            "Seat {name} needs a solid bearing cell at {} {} {}: pick a solid block",
            cell[0], cell[1], cell[2]
        )));
    }
    if world
        .pilot
        .as_ref()
        .is_some_and(|active| active.assembly == id && active.seat == name)
    {
        return Err(Error::bad_argument(format!(
            "Pilot is seated on assembly {id} seat {name}: dismount before redefining it"
        )));
    }
    let joint = world.joints.get(&joint_id).ok_or_else(|| {
        Error::bad_argument(format!(
            "Seat {name} binds joint {joint_id}, which does not exist: join the assembly first"
        ))
    })?;
    if joint.kind == assembly::JointKind::Fixed || (joint.a != id && joint.b != id) {
        return Err(Error::bad_argument(format!(
            "Seat {name} has no drive on assembly {id}: bind a hinge or slider joined to it"
        )));
    }
    let v = world.voxel;
    let point = [
        cell[0] as f32 + offset[0],
        cell[1] as f32 + offset[1],
        cell[2] as f32 + offset[2],
    ];
    let anchor = [0, 1, 2].map(|a| point[a] * v - assembly.pivot[a]);
    if anchor.iter().any(|v| !v.is_finite()) {
        return Err(Error::bad_argument(
            "Seat anchor out of range: move it closer to the assembly",
        ));
    }
    let seat = Seat {
        name: name.to_string(),
        cell,
        anchor,
        exit,
        joint: joint_id,
        links: groups::links(world, links)?,
        speed,
    };
    if !seat.connected(id, &world.joints) {
        return Err(Error::bad_argument(
            "Disconnected or repeated drives: list up to seven more limited sliders from the seat outwards without loops",
        ));
    }
    {
        let assembly = world.assemblies.get_mut(&id).unwrap();
        if let Some(existing) = assembly.seats.iter_mut().find(|s| s.name == name) {
            *existing = seat.clone();
        } else {
            assembly.seats.push(seat.clone());
        }
    }
    Ok(json!({
        "id": id,
        "seat": name,
        "cell": cell,
        "anchor": anchor,
        "exit": exit,
        "joint": joint_id,
        "speed": speed,
        "seats": world.assemblies.get(&id).map_or(0, |a| a.seats.len()),
        "effects": [],
    }))
}

/// Removes an unoccupied seat.
pub fn remove_seat(world: &mut World, id: u64, name: &str) -> Result<Value, Error> {
    if assembly_of(world, id)?.seats.iter().all(|s| s.name != name) {
        return Err(Error::bad_argument(format!(
            "Assembly {id} has no seat called {name}: list assemblies for its seats"
        )));
    }
    if world
        .pilot
        .as_ref()
        .is_some_and(|active| active.assembly == id && active.seat == name)
    {
        return Err(Error::bad_argument(format!(
            "Pilot is seated on assembly {id} seat {name}: dismount before removing it"
        )));
    }
    let assembly = world.assemblies.get_mut(&id).unwrap();
    assembly.seats.retain(|seat| seat.name != name);
    Ok(json!({"id": id, "removed": name, "effects": []}))
}

fn actor_info(host: &Host, actor: &str) -> Result<Value, Error> {
    host.call_json("world.actor", &json!({"actor": actor}))
        .map_err(|why| Error::new(format!("Pilot actor {actor} could not be read: {why}")))
}

fn check_owner(host: &Host, active: &ActivePilot) -> Result<(), Error> {
    let info = actor_info(host, &active.actor)?;
    if info["found"] != true || info["guest_epoch"].as_u64() != active.guest_epoch {
        return Err(Error::bad_argument(
            "Pilot assignment expired: join the game and mount again",
        ));
    }
    Ok(())
}

pub fn check_assignment(world: &mut World, host: &Host) -> Vec<Value> {
    if world
        .pilot
        .as_ref()
        .is_some_and(|active| check_owner(host, active).is_err())
    {
        return revoke(world);
    }
    Vec::new()
}

fn actor_position(info: &Value) -> Option<[f32; 3]> {
    let list = info["position"].as_array()?;
    if list.len() != 3 {
        return None;
    }
    let mut out = [0.0f32; 3];
    for (slot, value) in out.iter_mut().zip(list) {
        let n = value.as_f64()? as f32;
        if !n.is_finite() {
            return None;
        }
        *slot = n;
    }
    Some(out)
}

/// Seats a host-owned actor on a seat and binds a fresh lease to it.
pub fn mount(
    world: &mut World,
    host: &Host,
    id: u64,
    seat_name: &str,
    actor: &str,
) -> Result<Value, Error> {
    if actor.is_empty() || actor.len() > 128 {
        return Err(Error::bad_argument(
            "A pilot mount needs an actor: run the block from the seated player",
        ));
    }
    if let Some(active) = &world.pilot {
        return Err(Error::bad_argument(format!(
            "A pilot is already seated on assembly {} seat {}: dismount them before mounting another",
            active.assembly, active.seat
        )));
    }
    let assembly = assembly_of(world, id)?.clone();
    let seat = assembly
        .seats
        .iter()
        .find(|seat| seat.name == seat_name)
        .cloned()
        .ok_or_else(|| {
            Error::bad_argument(format!(
                "Assembly {id} has no seat called {seat_name}: define the seat first"
            ))
        })?;
    if seat.joint == 0 {
        return Err(Error::bad_argument(format!(
            "Seat {seat_name} on assembly {id} is unbound: bind a drive with assembly_seat"
        )));
    }
    if !seat.connected(id, &world.joints) {
        return Err(Error::bad_argument(format!(
            "Seat {seat_name} is disconnected: bind the seat again"
        )));
    }
    if !seat.links.is_empty()
        && std::iter::once(&seat.joint).chain(&seat.links).any(|axis| {
            let joint = &world.joints[axis];
            !joint.enabled || joint.motor.max_force <= 0.
        })
    {
        return Err(Error::bad_argument(
            "Inactive drive group: enable each slider and set a positive force limit",
        ));
    }
    let info = actor_info(host, actor)?;
    if info["found"] != true {
        return Err(Error::bad_argument(format!(
            "Pilot actor {actor} is not in this world: spawn it before seating them"
        )));
    }
    let guest_epoch = info["guest_epoch"].as_u64();
    if guest_epoch == Some(0) {
        return Err(Error::bad_argument(
            "Empty guest seat: join the game before mounting",
        ));
    }
    if info["clone"] == true {
        return Err(Error::bad_argument(format!(
            "Pilot actor {actor} is a clone: seat the host-owned player"
        )));
    }
    if info["controller"].is_null() {
        return Err(Error::bad_argument(format!(
            "Pilot actor {actor} has no CharacterController: add one before seating them"
        )));
    }
    let anchor_world = world_point(&assembly, seat.anchor);
    let actor_at = actor_position(&info)
        .ok_or_else(|| Error::new(format!("Pilot actor {actor} has no finite position")))?;
    let distance = ((actor_at[0] - anchor_world[0]).powi(2)
        + (actor_at[1] - anchor_world[1]).powi(2)
        + (actor_at[2] - anchor_world[2]).powi(2))
    .sqrt();
    if distance > MOUNT_REACH {
        return Err(Error::bad_argument(format!(
            "Pilot actor {actor} is {distance:.1} m from seat {seat_name}: move within {MOUNT_REACH:.0} m and mount again"
        )));
    }
    let lease = world.next_lease;
    if !(1..assembly::MAX_ID).contains(&lease) {
        return Err(Error::new("Pilot leases are exhausted: use a new world"));
    }
    world.next_lease += 1;
    let incarnation = assembly.incarnation;
    let active = ActivePilot {
        actor: actor.to_string(),
        guest_epoch,
        assembly: id,
        seat: seat_name.to_string(),
        lease,
        incarnation,
        joint: seat.joint,
        links: seat.links,
        anchor: seat.anchor,
        exit: seat.exit,
        last_seq: 0,
        last_input_tick: world.pilot_tick,
        drive_active: false,
        mode: JointMotorMode::Off,
        target: 0.0,
        stall_ticks: 0,
        blocked: false,
        reason: String::new(),
        timed_out: false,
    };
    let mut effects = active.stop(world);
    effects.push(pilot_effect(&active, "mount"));
    let answer = json!({
        "id": id,
        "seat": seat_name,
        "actor": actor,
        "lease": lease,
        "incarnation": incarnation,
        "joint": seat.joint,
        "anchor": seat.anchor,
        "exit": seat.exit,
        "speed": seat.speed,
        "effects": effects,
    });
    world.pilot = Some(active);
    Ok(answer)
}

/// Accept one command per sequence for the entire drive group.
#[allow(clippy::too_many_arguments)]
pub fn input(
    world: &mut World,
    host: &Host,
    actor: &str,
    lease: Option<u64>,
    seq: Option<u64>,
    mode: Option<JointMotorMode>,
    target: Option<f32>,
    targets: Option<&Value>,
) -> Result<Value, Error> {
    let active = world
        .pilot
        .clone()
        .ok_or_else(|| Error::bad_argument("No pilot is seated: mount a seat first"))?;
    if active.actor != actor {
        return Err(Error::bad_argument(format!(
            "Pilot actor {actor} does not hold assembly {} seat {}: use the seated player",
            active.assembly, active.seat
        )));
    }
    check_owner(host, &active)?;
    if lease.unwrap_or(0) == 0 && seq.unwrap_or(0) != 0 {
        return Err(Error::bad_argument(
            "Pilot input has no lease: send the current lease with its sequence",
        ));
    }
    if let Some(lease) = lease
        && lease != 0
        && lease != active.lease
    {
        return Err(Error::bad_argument(format!(
            "Stale pilot lease {lease} for {actor}: mount again or use lease {}",
            active.lease
        )));
    }
    let next_seq = match seq {
        Some(0) | None if active.last_seq < assembly::MAX_ID => active.last_seq + 1,
        Some(0) | None => {
            return Err(Error::bad_argument(
                "Pilot sequence exhausted: dismount and mount to start another lease",
            ));
        }
        Some(seq) if seq <= active.last_seq => {
            return Err(Error::bad_argument(format!(
                "Stale pilot input sequence {seq} after {}: send increasing sequences",
                active.last_seq
            )));
        }
        Some(seq) => seq,
    };
    if targets.is_some() && (mode.is_some() || target.is_some()) {
        return Err(Error::bad_argument(
            "Conflicting drive inputs: send either a group or a single command",
        ));
    }
    let target = target.unwrap_or(0.0);
    if !target.is_finite() {
        return Err(Error::bad_argument(
            "A pilot motor target must be finite: check the number",
        ));
    }
    let seat = {
        let assembly = assembly_of(world, active.assembly)?;
        assembly
            .seats
            .iter()
            .find(|seat| seat.name == active.seat)
            .cloned()
            .ok_or_else(|| {
                Error::bad_argument(format!(
                    "Pilot seat {} is gone: mount a seat again",
                    active.seat
                ))
            })?
    };
    let joint = world.joints.get(&active.joint).ok_or_else(|| {
        Error::bad_argument(format!(
            "Seat {} drives joint {}, which is gone: mount a seat again",
            active.seat, active.joint
        ))
    })?;
    let (mode, target, effects) = if let Some(targets) = targets {
        let (first, effects) = groups::drive(world, &active, targets)?;
        (JointMotorMode::Position, first, effects)
    } else {
        let mode = mode.unwrap_or(JointMotorMode::Velocity);
        if !active.links.is_empty() && mode != JointMotorMode::Off {
            return Err(Error::bad_argument(
                "Multiple drives are bound: send every position together or switch all drives off",
            ));
        }
        let target = match mode {
            JointMotorMode::Off => 0.0,
            JointMotorMode::Velocity => target.clamp(-seat.speed, seat.speed),
            JointMotorMode::Position => {
                if joint.limit_enabled {
                    target.clamp(joint.limit_min, joint.limit_max)
                } else {
                    target
                }
            }
        };
        let effects = if active.mode == mode && active.target == target {
            Vec::new()
        } else if mode == JointMotorMode::Off {
            active.stop(world)
        } else {
            set_joint_motor(world, active.joint, mode, target)
        };
        (mode, target, effects)
    };
    let changed = !effects.is_empty();
    let active = world.pilot.as_mut().unwrap();
    active.last_seq = next_seq;
    active.last_input_tick = world.pilot_tick;
    active.drive_active = mode != JointMotorMode::Off;
    active.mode = mode;
    active.target = target;
    // Holding a control can refresh the lease every tick, even against a dead stop.
    if changed {
        active.stall_ticks = 0;
        active.blocked = false;
        active.reason.clear();
    }
    active.timed_out = false;
    Ok(json!({
        "id": active.assembly,
        "seat": active.seat,
        "actor": active.actor,
        "lease": active.lease,
        "joint": active.joint,
        "seq": next_seq,
        "mode": mode.name(),
        "target": target,
        "speed_limit": seat.speed,
        "blocked": active.blocked,
        "reason": active.reason,
        "effects": effects,
    }))
}

fn default_controller(info: &Value) -> (f32, f32, [f32; 3], [f32; 3]) {
    let controller = &info["controller"];
    let radius = controller["radius"].as_f64().unwrap_or(0.5) as f32;
    let height = controller["height"].as_f64().unwrap_or(2.0) as f32;
    let center = controller["center"]
        .as_array()
        .filter(|list| list.len() == 3)
        .map(|list| {
            [
                list[0].as_f64().unwrap_or(0.0) as f32,
                list[1].as_f64().unwrap_or(0.0) as f32,
                list[2].as_f64().unwrap_or(0.0) as f32,
            ]
        })
        .unwrap_or([0.0; 3]);
    let up = controller["up"]
        .as_array()
        .filter(|list| list.len() == 3)
        .map(|list| {
            [
                list[0].as_f64().unwrap_or(0.0) as f32,
                list[1].as_f64().unwrap_or(1.0) as f32,
                list[2].as_f64().unwrap_or(0.0) as f32,
            ]
        })
        .unwrap_or([0.0, 1.0, 0.0]);
    (radius, height, center, up)
}

/// Checks that the seat's exit sweep is clear before a voluntary dismount.
fn exit_clear(world: &World, host: &Host, active: &ActivePilot) -> Result<(), Error> {
    let assembly = assembly_of(world, active.assembly)?;
    if assembly.incarnation != active.incarnation {
        return Err(Error::bad_argument(
            "Pilot seat body changed: dismount the lost seat or mount again",
        ));
    }
    let info = actor_info(host, &active.actor)?;
    let (radius, height, center, up) = default_controller(&info);
    let half_height = ((height - 2.0 * radius) * 0.5).max(0.0);
    let center_offset = rotate(assembly.rotation, center);
    let from = vec_add(world_point(assembly, active.anchor), center_offset);
    let to = vec_add(
        world_point(assembly, vec_add(active.anchor, active.exit)),
        center_offset,
    );
    let hit = host
        .call_json(
            "physics.cast",
            &json!({
                "shape": "capsule",
                "radius": radius,
                "half_height": half_height,
                "up": up,
                "from": from,
                "to": to,
                "skip": active.actor,
                "triggers": "ignore",
            }),
        )
        .map_err(|why| {
            Error::new(format!(
                "Pilot exit could not be swept: {why}; move clear and try again"
            ))
        })?;
    if hit["hit"] == true {
        let blocked = hit["actor"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or("geometry");
        return Err(Error::bad_argument(format!(
            "Pilot exit is blocked by {blocked}: move clear or choose another seat"
        )));
    }
    Ok(())
}

/// Stands the seated actor up at its seat exit, refusing a blocked sweep.
pub fn dismount(
    world: &mut World,
    host: &Host,
    actor: &str,
    lease: Option<u64>,
) -> Result<Value, Error> {
    let active = world
        .pilot
        .clone()
        .ok_or_else(|| Error::bad_argument("No pilot is seated: mount a seat first"))?;
    if active.actor != actor {
        return Err(Error::bad_argument(format!(
            "Pilot actor {actor} does not hold assembly {} seat {}: use the seated player",
            active.assembly, active.seat
        )));
    }
    if let Some(lease) = lease
        && lease != 0
        && lease != active.lease
    {
        return Err(Error::bad_argument(format!(
            "Stale pilot lease {lease} for {actor}: mount again or use lease {}",
            active.lease
        )));
    }
    check_owner(host, &active)?;
    exit_clear(world, host, &active)?;
    let mut effects = active.stop(world);
    effects.push(pilot_effect(&active, "dismount"));
    let answer = json!({
        "id": active.assembly,
        "seat": active.seat,
        "actor": active.actor,
        "lease": active.lease,
        "joint": active.joint,
        "dismounted": true,
        "effects": effects,
    });
    world.pilot = None;
    Ok(answer)
}

/// Revokes the current lease, switching the driven motor off before eject.
pub fn revoke(world: &mut World) -> Vec<Value> {
    let Some(active) = world.pilot.take() else {
        return Vec::new();
    };
    let mut effects = active.stop(world);
    effects.push(pilot_effect(&active, "eject"));
    effects
}

/// Revokes only a pilot seated on `assembly`.
pub fn revoke_for(world: &mut World, assembly: u64) -> Vec<Value> {
    if world
        .pilot
        .as_ref()
        .is_some_and(|active| active.assembly == assembly)
    {
        revoke(world)
    } else {
        Vec::new()
    }
}

/// Checks timeout, revocation and seat loss once per fixed simulation tick.
pub fn tick(world: &mut World) -> Vec<Value> {
    let Some(active) = world.pilot.clone() else {
        return Vec::new();
    };
    let valid = world
        .assemblies
        .get(&active.assembly)
        .is_some_and(|assembly| {
            assembly.incarnation == active.incarnation
                && assembly.seats.iter().any(|seat| {
                    seat.name == active.seat
                        && seat.joint == active.joint
                        && seat.joint != 0
                        && seat.links == active.links
                })
        })
        && active.links.iter().all(|id| world.joints.contains_key(id))
        && world.joints.get(&active.joint).is_some_and(|joint| {
            joint.kind != assembly::JointKind::Fixed
                && (joint.a == active.assembly || joint.b == active.assembly)
        });
    if !valid {
        return revoke(world);
    }
    if active.drive_active
        && world.pilot_tick.saturating_sub(active.last_input_tick) >= PILOT_TIMEOUT_TICKS
    {
        let effects = active.stop(world);
        if let Some(active) = world.pilot.as_mut() {
            active.drive_active = false;
            active.mode = JointMotorMode::Off;
            active.target = 0.0;
            active.stall_ticks = 0;
            active.blocked = false;
            active.reason.clear();
            active.timed_out = true;
        }
        return effects;
    }
    Vec::new()
}

/// Reads the latest solver joint state and updates the blocked report.
pub fn observe(world: &mut World) {
    let Some(active) = world.pilot.as_mut() else {
        return;
    };
    if !active.drive_active {
        active.stall_ticks = 0;
        active.blocked = false;
        active.reason.clear();
        return;
    }
    let blocked = active.axes().find(|id| {
        world
            .joints
            .get(id)
            .zip(world.joint_status.get(id))
            .is_some_and(|(joint, status)| stalled(joint, status))
    });
    if let Some(id) = blocked {
        active.stall_ticks = active.stall_ticks.saturating_add(1);
        if active.stall_ticks >= BLOCKED_TICKS {
            active.blocked = true;
            active.reason = format!(
                "{} motor stalled: clear the obstruction or reverse",
                world.joints[&id].name
            );
        }
    } else {
        active.stall_ticks = 0;
        active.blocked = false;
        active.reason.clear();
    }
}

fn stalled(joint: &assembly::AssemblyJoint, status: &Value) -> bool {
    let target = joint.motor.target;
    let enabled = status["enabled"].as_bool().unwrap_or(false);
    let speed = status["speed"].as_f64().unwrap_or(0.0) as f32;
    let position = status["position"].as_f64().unwrap_or(0.0) as f32;
    let load = status["torque"]
        .as_f64()
        .unwrap_or(0.0)
        .abs()
        .max(status["force"].as_f64().unwrap_or(0.0).abs()) as f32;
    let linear = joint.kind == assembly::JointKind::Slider;
    let tolerance = if linear { 0.01 } else { 1. };
    let limit_push = joint.limit_enabled
        && ((target > 0.0 && position >= joint.limit_max - tolerance)
            || (target < 0.0 && position <= joint.limit_min + tolerance));
    if !enabled {
        return false;
    }
    match joint.motor.mode {
        JointMotorMode::Off => false,
        JointMotorMode::Velocity => {
            let wanted = target.abs();
            if wanted <= 0.05 * tolerance {
                false
            } else {
                let progress = speed * target.signum();
                progress < wanted * 0.2 + 0.15 * tolerance && (load > 0.001 || limit_push)
            }
        }
        JointMotorMode::Position => {
            (target - position).abs() > 2.0 * tolerance
                && speed.abs() < tolerance
                && (linear || load > 0.001)
        }
    }
}

/// Reports the active pilot, its lease and its latest solver state.
pub fn status(world: &World, actor: Option<&str>) -> Value {
    let Some(active) = world.pilot.as_ref() else {
        return json!({
            "seated": false,
            "active": false,
            "state": "none",
            "value": "none",
            "blocked": false,
            "reason": "",
            "timed_out": false,
            "tick": world.pilot_tick,
        });
    };
    if actor.is_some_and(|actor| !actor.is_empty() && actor != active.actor) {
        return json!({
            "seated": false,
            "active": false,
            "state": "none",
            "value": "none",
            "blocked": false,
            "reason": "",
            "timed_out": false,
            "tick": world.pilot_tick,
        });
    }
    let state = if active.blocked {
        "blocked"
    } else if active.drive_active {
        "driving"
    } else {
        "seated"
    };
    let joint = world.joint_status.get(&active.joint);
    json!({
        "seated": true,
        "active": true,
        "state": state,
        "value": state,
        "actor": active.actor,
        "assembly": active.assembly,
        "seat": active.seat,
        "lease": active.lease,
        "incarnation": active.incarnation,
        "joint": active.joint,
        "links": active.links,
        "mode": active.mode.name(),
        "target": active.target,
        "blocked": active.blocked,
        "reason": active.reason,
        "timed_out": active.timed_out,
        "tick": world.pilot_tick,
        "speed": joint.and_then(|state| state["speed"].as_f64()),
        "position": joint.and_then(|state| state["position"].as_f64()),
        "torque": joint.and_then(|state| state["torque"].as_f64()),
        "seats": world
            .assemblies
            .get(&active.assembly)
            .map_or(0, |assembly| assembly.seats.len()),
    })
}

/// Boolean blocked reporter sharing the status fields.
pub fn blocked_status(world: &World, actor: Option<&str>) -> Value {
    let full = status(world, actor);
    let blocked = full["blocked"].as_bool().unwrap_or(false);
    json!({
        "value": blocked,
        "blocked": blocked,
        "state": full["state"].clone(),
        "reason": full["reason"].clone(),
        "actor": full.get("actor").cloned().unwrap_or(json!("")),
        "tick": world.pilot_tick,
    })
}
