//! A finite supply paired with one point tank. Only installed solver revisions commit.

pub(crate) mod blocks;
pub(crate) mod carried;
mod moments;
#[cfg(test)]
mod tests;

use super::{Assembly, Authority, Error, Grid, MAX_ID, Value, World, json, mass_and_center, name};
use blockloom_plugin_api::mesh::MeshMass;
use blockloom_plugin_sdk::Host;
use moments::{Moments, V, dot, times};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Declare stock when lifting the carrier, never on a transfer.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub owner: String,
    pub cell: [i32; 3],
    pub capacity: u32,
    pub grams_per_unit: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Command {
    owner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    field_tick: Option<u64>,
    sequence: u64,
    amount: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    velocity: Option<[f32; 3]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: u64,
    owner: String,
    sequence: u64,
    amount: i64,
    #[serde(default)]
    velocity: Option<[f32; 3]>,
    expected: Value,
    expected_pose: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    command: Command,
    tick: u64,
    accepted_tick: u64,
    assembly: u64,
    epoch: u64,
    collider_generation: u64,
    incarnation: u64,
    shape_revision: u64,
    stored: u32,
    point: V,
    velocity: V,
    impulse: V,
    work_j: f64,
    dissipated_j: f64,
    intake_units: u64,
    returned_units: u64,
    net_work_j: f64,
    total_dissipated_j: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tank {
    pub spec: Spec,
    receipt: Option<Receipt>,
    #[serde(skip)]
    pending: Option<Box<Receipt>>,
    #[serde(skip)]
    installed: bool,
    #[serde(skip)]
    ordinary_frame: bool,
    #[serde(skip)]
    pub(super) collider_generation: u64,
}

fn invalid() -> Error {
    Error::bad_argument(
        "Invalid tank: use a unique supply, a dynamic full box of one material and a bearing cell inside it",
    )
}

fn carrier<'a>(world: &'a World, owner: &str) -> Result<(&'a Assembly, &'a Tank), Error> {
    world
        .assemblies
        .values()
        .find_map(|body| {
            let tank = body.tank.as_deref()?;
            (tank.spec.owner == owner).then_some((body, tank))
        })
        .ok_or_else(|| Error::bad_argument("Unknown tank: use its supply name on the authority"))
}

fn waiting() -> Error {
    Error::bad_argument(
        "Tank is awaiting the native mass and collider: wait for a matching fixed step before changing or saving it",
    )
}

pub(super) fn locked() -> Error {
    Error::bad_argument(
        "This assembly holds a finite tank: split along a cell plane or edit another member",
    )
}

fn linked_room() -> Error {
    Error::bad_argument(
        "Tank transfer across doorways is unsupported: use a scene without linked rooms",
    )
}

fn invalid_inlet(v: [f32; 3]) -> bool {
    v.iter().any(|n| !n.is_finite() || n.abs() > 1e4)
}

pub(crate) fn support(host: &Host) -> Result<u64, Error> {
    let status = host.call_json("world.mesh_installation", &json!({"material":true}));
    let Some(status) = status.ok().filter(|answer| {
        answer["mesh_mass"] == 1
            && answer["epoch"].as_u64().is_some_and(|id| id > 0)
            && answer["session"]
                .as_array()
                .is_some_and(|id| id.len() == 16)
    }) else {
        return Err(Error::bad_argument(
            "Tank physics is unavailable: use a matching native desktop player",
        ));
    };
    let tick = status["tick"].as_u64().ok_or_else(waiting)?;
    if status["ordinary_frame"] != true {
        return Err(linked_room());
    }
    Ok(tick)
}

fn effect(mass: MeshMass) -> Result<Value, Error> {
    mass.check().map_err(Error::bad_argument)?;
    let mut out = json!(mass);
    out["effect"] = json!("mesh_mass");
    Ok(out)
}

impl Tank {
    pub(super) fn invalidate(&mut self) {
        self.installed = false;
    }

    pub fn new(spec: Spec) -> Box<Self> {
        Box::new(Self {
            spec,
            receipt: None,
            pending: None,
            installed: false,
            ordinary_frame: false,
            collider_generation: 0,
        })
    }

    fn stored(&self) -> u32 {
        self.receipt.as_ref().map_or(0, |r| r.stored)
    }

    pub fn revision(&self) -> u64 {
        self.receipt.as_ref().map_or(1, |r| r.command.sequence + 1)
    }

    pub fn summary(&self, world: &World) -> Value {
        json!({"owner":self.spec.owner, "cell":self.spec.cell, "capacity":self.spec.capacity,
            "source":if carried::bound(world, &self.spec.owner) {"field"} else {"injector"},
            "grams_per_unit":self.spec.grams_per_unit, "stored":self.stored(),
            "remaining":self.spec.capacity-self.stored(), "revision":self.revision(),
            "installed":self.installed, "ordinary_frame":self.ordinary_frame,
            "pending":self.pending.as_ref().map(|p| p.command.sequence), "receipt":self.receipt})
    }

    fn quantity(&self, amount: i64) -> f64 {
        amount as f64 * f64::from(self.spec.grams_per_unit) / 1000.
    }

    pub fn ready(&self) -> Result<(), Error> {
        if self.pending.is_some() || !self.installed {
            return Err(waiting());
        }
        if !self.ordinary_frame {
            return Err(linked_room());
        }
        Ok(())
    }

    pub fn check(&self, world: &World, body: &Assembly, grid: &Grid) -> Result<(), Error> {
        let spec = &self.spec;
        let bound = carried::check_spec(world, spec)?;
        let block = grid.get([0; 3]);
        crate::pilot::check_name(&spec.owner, "tank owner")?;
        if !world.solid
            || world.settings.packed_terrain
            || world.settings.streamed
            || body.authority != Authority::Dynamic
            || body.trip.is_some()
            || !body.sockets.is_empty()
            || !body.seats.is_empty()
            || !body.ticks.is_empty()
            || !body.entities.is_empty()
            || spec.capacity == 0
            || spec.grams_per_unit == 0
            || u64::from(spec.capacity) * u64::from(spec.grams_per_unit) > 1_000_000_000
            || !grid.contains(spec.cell)
            || block == 0
            || !grid.block_stops(block)
            || grid.solid_count() != grid.size().into_iter().map(|i| i as u64).product::<u64>()
            || grid.solid_cells().into_iter().any(|(cell, id)| {
                id != block
                    || grid.contents(cell).is_some()
                    || grid.shape_of(cell, id) != crate::Shape::Cube
            })
        {
            return Err(invalid());
        }
        if let Some(r) = &self.receipt {
            let c = &r.command;
            let previous = i64::from(r.stored).checked_sub(c.amount);
            let dm = self.quantity(c.amount);
            if r.stored > spec.capacity
                || previous.is_none_or(|p| !(0..=i64::from(spec.capacity)).contains(&p))
                || r.intake_units.checked_sub(r.returned_units) != Some(u64::from(r.stored))
                || r.intake_units < c.amount.max(0) as u64
                || r.returned_units < c.amount.min(0).unsigned_abs()
                || r.intake_units > c.sequence.saturating_mul(u64::from(spec.capacity))
                || r.returned_units
                    > c.sequence
                        .saturating_sub(1)
                        .saturating_mul(u64::from(spec.capacity))
                || c.owner != spec.owner
                || c.field_tick.is_some() != bound
                || c.field_tick.is_some_and(|t| t == 0 || t < c.sequence)
                || bound && c.velocity.is_some_and(|v| v != [0.; 3])
                || !(1..MAX_ID).contains(&c.sequence)
                || (c.sequence == 1 && previous != Some(0))
                || c.amount == 0
                || (c.amount > 0) != c.velocity.is_some()
                || c.velocity.is_some_and(invalid_inlet)
                || r.tick == 0
                || r.accepted_tick <= r.tick
                || r.epoch == 0
                || r.collider_generation == 0
                || !(1..MAX_ID).contains(&r.assembly)
                || !(1..=MAX_ID).contains(&r.incarnation)
                || !(1..=MAX_ID).contains(&r.shape_revision)
                || r.point
                    .iter()
                    .chain(&r.velocity)
                    .chain(&r.impulse)
                    .any(|n| !n.is_finite())
                || !r.work_j.is_finite()
                || !r.dissipated_j.is_finite()
                || !r.total_dissipated_j.is_finite()
                || r.total_dissipated_j < r.dissipated_j
                || !r.net_work_j.is_finite()
                || (c.sequence == 1
                    && (r.total_dissipated_j != r.dissipated_j || r.net_work_j != r.work_j))
                || r.dissipated_j < 0.
                || (c.amount < 0 && r.dissipated_j != 0.)
                || c.velocity
                    .is_some_and(|u| u != r.velocity.map(|v| v as f32))
                || (r.work_j - 0.5 * dm * dot(r.velocity, r.velocity)).abs()
                    > 1e-9 * r.work_j.abs().max(1.)
                || (0..3).any(|i| {
                    (r.impulse[i] - dm * r.velocity[i]).abs() > 1e-9 * r.impulse[i].abs().max(1.)
                })
            {
                return Err(Error::bad_argument(
                    "Invalid tank receipt: restore a complete checkpoint",
                ));
            }
        }
        for held in [0, self.stored(), spec.capacity] {
            self.moments(world, body, grid, held)?
                .packet(body, self.revision())
                .check()
                .map_err(Error::bad_argument)?;
        }
        Ok(())
    }

    fn moments(
        &self,
        world: &World,
        body: &Assembly,
        grid: &Grid,
        stored: u32,
    ) -> Result<Moments, Error> {
        let (dry, center) = mass_and_center(world, grid, body.pivot);
        if center.is_none() || dry < 0.001 {
            return Err(invalid());
        }
        Ok(Moments::for_load(
            body,
            world.voxel,
            f64::from(dry),
            &self.spec,
            stored,
        ))
    }

    pub fn packet(&self, world: &World, body: &Assembly, grid: &Grid) -> Result<MeshMass, Error> {
        Ok(self
            .moments(world, body, grid, self.stored())?
            .packet(body, self.revision()))
    }

    pub fn partition(&self, min: [i32; 3]) -> Box<Self> {
        let mut next = self.clone();
        next.spec.cell = [0, 1, 2].map(|i| next.spec.cell[i] - min[i]);
        next.collider_generation = 0;
        next.installed = false;
        Box::new(next)
    }

    fn prepare(
        &mut self,
        body: &Assembly,
        world: &World,
        command: Command,
    ) -> Result<Value, Error> {
        self.ready()?;
        if command.sequence != self.revision()
            || command.sequence >= MAX_ID
            || command.amount == 0
            || (command.amount > 0) != command.velocity.is_some()
            || command.velocity.is_some_and(invalid_inlet)
        {
            return Err(Error::bad_argument(
                "Invalid tank transfer: send the next sequence, a signed nonzero amount and a world velocity only for intake",
            ));
        }
        let stored = i64::from(self.stored())
            .checked_add(command.amount)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n <= self.spec.capacity)
            .ok_or_else(|| {
                Error::bad_argument("Insufficient tank or supply inventory: reduce the amount")
            })?;
        let grid = body.restore(world)?;
        let old = self.moments(world, body, &grid, self.stored())?;
        let new = self.moments(world, body, &grid, stored)?;
        let exchange = old.exchange(new, body, self.revision() + 1, command.velocity)?;
        let mass = effect(exchange.mass)?;
        let dm = self.quantity(command.amount);
        let velocity = command
            .velocity
            .map_or(exchange.velocity, |p| p.map(f64::from));
        let old_receipt = self.receipt.as_ref();
        let work_j = 0.5 * dm * dot(velocity, velocity);
        let overflow = || Error::new("Tank counters are exhausted: start a fresh world");
        let receipt = Receipt {
            intake_units: old_receipt
                .map_or(0, |r| r.intake_units)
                .checked_add(command.amount.max(0) as u64)
                .ok_or_else(overflow)?,
            returned_units: old_receipt
                .map_or(0, |r| r.returned_units)
                .checked_add(command.amount.min(0).unsigned_abs())
                .ok_or_else(overflow)?,
            net_work_j: old_receipt.map_or(0., |r| r.net_work_j) + work_j,
            total_dissipated_j: old_receipt.map_or(0., |r| r.total_dissipated_j) + exchange.loss,
            command,
            tick: body.solver_tick,
            accepted_tick: 0,
            assembly: body.id,
            epoch: world.coverage.epoch,
            collider_generation: self.collider_generation,
            incarnation: body.incarnation,
            shape_revision: body.shape_revision,
            stored,
            point: exchange.point,
            velocity,
            impulse: times(velocity, dm),
            work_j,
            dissipated_j: exchange.loss,
        };
        self.pending = Some(Box::new(receipt));
        Ok(json!({"pending":true, "effects":[mass]}))
    }
}

impl Assembly {
    pub(crate) fn material_effect(
        &self,
        world: &World,
        effects: &mut Vec<Value>,
    ) -> Result<(), Error> {
        if let Some(tank) = &self.tank {
            let grid = self.restore(world)?;
            tank.check(world, self, &grid)?;
            effects.push(effect(tank.packet(world, self, &grid)?)?);
        }
        Ok(())
    }

    pub(super) fn material_readback(
        &mut self,
        host: &Host,
        epoch: u64,
        voxel: f32,
        generation: u64,
    ) {
        let Some(tank) = &self.tank else {
            return;
        };
        let request = json!({"group":name(self.id),"epoch":epoch,"revision":self.shape_revision,
            "incarnation":self.incarnation,"count":1,"material":true});
        let result = host
            .call_json("world.mesh_installation", &request)
            .unwrap_or(Value::Null);
        let matches = self.installed(&request, &result, voxel)
            && generation > 0
            && (tank.collider_generation == 0 || tank.collider_generation == generation)
            && result["collider_generation"] == generation
            && result["tick"] == self.solver_tick
            && self.solver_tick > 0
            && tank
                .pending
                .as_ref()
                .is_none_or(|p| self.solver_tick > p.tick);
        let tank = self.tank.as_mut().unwrap();
        tank.ordinary_frame = result["ordinary_frame"] == true;
        tank.installed = matches
            && tank.ordinary_frame
            && result["material_revision"] == tank.revision() + u64::from(tank.pending.is_some());
        if tank.installed {
            tank.collider_generation = generation;
        }
        if tank.installed
            && let Some(mut p) = tank.pending.take()
        {
            p.accepted_tick = self.solver_tick;
            tank.receipt = Some(*p);
        }
    }
}

/// A missing member, owner or receipt must invalidate the whole checkpoint.
pub(crate) fn manifest(assemblies: &BTreeMap<u64, Assembly>) -> Value {
    let rows: Vec<_> = assemblies
        .values()
        .filter_map(|body| {
            let t = body.tank.as_deref()?;
            Some(json!([
                body.id,
                t.spec,
                t.revision(),
                t.stored(),
                t.receipt
            ]))
        })
        .collect();
    json!(rows)
}

pub(crate) fn can_save(world: &World) -> Result<(), Error> {
    for body in world.assemblies.values() {
        if let Some(tank) = &body.tank {
            tank.ready()?;
        }
    }
    Ok(())
}

pub(crate) fn rebind(
    assemblies: &mut BTreeMap<u64, Assembly>,
    host: &Host,
    enabled: bool,
) -> Result<(), Error> {
    if !assemblies.values().any(|body| body.tank.is_some()) {
        return Ok(());
    }
    if !enabled {
        return Err(Error::new(
            "A tank needs 3D physics: reopen this checkpoint in a 3D world",
        ));
    }
    let after = support(host)?;
    for body in assemblies
        .values_mut()
        .filter(|b| b.authority == Authority::Dynamic)
    {
        body.pose_after = Some(after);
    }
    Ok(())
}

/// Stage a finite transfer. Poll assemblies for the receipt after fixed readback.
pub fn transfer(world: &mut World, host: &Host, args: &Value) -> Result<Value, Error> {
    if world.preview || world.sync.replica.is_some() {
        return Err(Error::bad_argument(
            "A tank needs simulation authority: run the transfer on its host",
        ));
    }
    let req: Request = crate::serde_json_from(args.clone()).map_err(|_| {
        Error::bad_argument("Invalid tank request: include the owner, member, version, pose, sequence and signed amount")
    })?;
    let command = Command {
        owner: req.owner,
        field_tick: None,
        sequence: req.sequence,
        amount: req.amount,
        velocity: req.velocity,
    };
    let (body, tank) = carrier(world, &command.owner)?;
    if carried::bound(world, &command.owner) {
        return Err(Error::bad_argument(
            "Water belongs to the field: use the carried cell's pump controls",
        ));
    }
    for r in tank.receipt.iter().chain(tank.pending.as_deref()) {
        if command.sequence == r.command.sequence {
            if command != r.command {
                return Err(Error::bad_argument(
                    "Tank sequence conflict: resend the original payload",
                ));
            }
            if tank.receipt.as_ref().is_some_and(|v| v.command == command) {
                return Ok(json!({"receipt":r,"effects":[]}));
            }
            return Ok(json!({"pending":true,"effects":[]}));
        }
    }
    if body.id != req.id
        || req.expected != body.version(world)
        || req.expected_pose != body.pose_stamp()
        || body.solver_tick == 0
        || support(host)? != body.solver_tick
    {
        return Err(Error::bad_argument(
            "Stale tank transfer: refresh the assembly version and pose",
        ));
    }
    let mut next = Box::new(tank.clone());
    let response = next.prepare(body, world, command)?;
    world.assemblies.get_mut(&req.id).unwrap().tank = Some(next);
    world.tank_save_due = true;
    Ok(response)
}
