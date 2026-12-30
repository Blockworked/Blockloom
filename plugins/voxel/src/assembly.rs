//! Assemblies: a piece of the world lifted into its own small grid and moved
//! as one kinematic body, like a ferry. Riders stand on its exact surface,
//! edits and rays work in its local cells, block entities ride along, and
//! docking writes it back into the main grid at the nearest quarter turn.
pub mod material;
#[cfg(test)]
mod transfer_tests;
pub(crate) mod travel;

use crate::edit::transfer::Transfer;
use crate::entities::BlockEntity;
use crate::fracture::rotate;
use crate::grid::patch::Payload;
use crate::pilot::Seat;
use crate::rigid::{self, mass_and_center};
use crate::{Grid, Surface, World, grid};
use blockloom_plugin_api::mesh::{ColliderBox, ColliderKind, MeshBody, MeshMember, MeshSocket};
use blockloom_plugin_sdk::{Error, Value, json};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) mod feedback;

/// The most bodies one save holds, detached pieces included.
pub const BODY_LIMIT: usize = 128;
pub const MAX_ASSEMBLIES: usize = 16;

pub(crate) const MAX_ID: u64 = (1 << 53) - 1;

fn next_id(value: u64) -> Result<u64, Error> {
    if value >= MAX_ID {
        return Err(Error::new("Assembly IDs are exhausted: use a new world"));
    }
    Ok(value.max(1))
}

fn one() -> u64 {
    1
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Authority {
    #[default]
    Kinematic,
    Dynamic,
}

impl Authority {
    pub fn parse(text: &str) -> Result<Self, Error> {
        match text.trim().to_ascii_lowercase().as_str() {
            "kinematic" => Ok(Self::Kinematic),
            "dynamic" => Ok(Self::Dynamic),
            other => Err(Error::bad_argument(format!(
                "An assembly authority is kinematic or dynamic, not \"{other}\": choose one"
            ))),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Kinematic => "kinematic",
            Self::Dynamic => "dynamic",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Socket {
    pub name: String,
    /// The local cell that bears this socket; edits may not remove it.
    pub cell: [i32; 3],
    /// Anchor in the assembly's body frame (metres from the pivot).
    pub anchor: [f32; 3],
    /// Unit local axis in the body frame.
    pub axis: [f32; 3],
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
#[serde(rename_all = "snake_case")]
pub enum JointKind {
    #[default]
    Hinge,
    Fixed,
    Slider,
}

impl JointKind {
    pub fn parse(text: &str) -> Result<Self, Error> {
        match text.trim().to_ascii_lowercase().as_str() {
            "hinge" => Ok(Self::Hinge),
            "slider" => Ok(Self::Slider),
            "fixed" => Ok(Self::Fixed),
            other => Err(Error::bad_argument(format!(
                "Unknown joint kind {other}: choose hinge, slider or fixed"
            ))),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Hinge => "hinge",
            Self::Slider => "slider",
            Self::Fixed => "fixed",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
#[serde(rename_all = "snake_case")]
pub enum JointMotorMode {
    #[default]
    Off,
    Velocity,
    Position,
}

impl JointMotorMode {
    pub fn parse(text: &str) -> Result<Self, Error> {
        match text.trim().to_ascii_lowercase().as_str() {
            "off" => Ok(Self::Off),
            "velocity" | "speed" => Ok(Self::Velocity),
            "position" | "target" | "angle" => Ok(Self::Position),
            other => Err(Error::bad_argument(format!(
                "A joint motor mode is off, velocity or position, not \"{other}\": choose one"
            ))),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Velocity => "velocity",
            Self::Position => "position",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct JointMotor {
    #[serde(default)]
    pub mode: JointMotorMode,
    #[serde(default)]
    pub target: f32,
    #[serde(default)]
    pub max_force: f32,
    #[serde(default = "api_stiffness")]
    pub stiffness: f32,
    #[serde(default = "api_damping")]
    pub damping: f32,
}

fn api_stiffness() -> f32 {
    100.0
}

fn api_damping() -> f32 {
    10.0
}

impl Default for JointMotor {
    fn default() -> Self {
        Self {
            mode: JointMotorMode::Off,
            target: 0.0,
            max_force: 0.0,
            stiffness: api_stiffness(),
            damping: api_damping(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AssemblyJoint {
    pub id: u64,
    pub name: String,
    pub a: u64,
    pub socket_a: String,
    pub b: u64,
    pub socket_b: String,
    pub kind: JointKind,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub limit_enabled: bool,
    #[serde(default)]
    pub limit_min: f32,
    #[serde(default)]
    pub limit_max: f32,
    #[serde(default)]
    pub motor: JointMotor,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Assembly {
    pub id: u64,
    #[serde(default)]
    pub label: String,
    pub grid: grid::Snapshot,
    /// Where the pivot stands in the world.
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    /// Radians a second about each world axis.
    pub angular_velocity: [f32; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) trip: Option<travel::Trip>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) tank: Option<Box<material::Tank>>,
    /// The point it turns about, in metres from its grid's low corner.
    pub pivot: [f32; 3],
    /// Block entities by local cell.
    #[serde(default)]
    pub entities: Vec<([i32; 3], BlockEntity)>,
    /// Ticks scheduled in its cells, as (local cell, steps left).
    #[serde(default)]
    pub ticks: Vec<([i32; 3], u64)>,
    /// Whether the plugin drives the pose or Rapier solves it.
    #[serde(default)]
    pub authority: Authority,
    /// Stable body identity; replacement bodies increment it.
    #[serde(default = "one")]
    pub incarnation: u64,
    /// Shape/collider revision; shape-only edits keep the incarnation.
    #[serde(default = "one")]
    pub shape_revision: u64,
    /// Stable attachment sockets and their bearing cells.
    #[serde(default)]
    pub sockets: Vec<Socket>,
    /// Pilot seats bound to bearing cells and drives.
    #[serde(default)]
    pub seats: Vec<Seat>,
    /// A pose the world has not heard yet.
    #[serde(skip)]
    pub moved: bool,
    /// Last fixed tick copied back from the native solver.
    #[serde(skip)]
    pub solver_tick: u64,
    /// Reused member IDs can still have the prior body's pose on the lift or restore tick.
    #[serde(skip)]
    pose_after: Option<u64>,
}

pub fn name(id: u64) -> String {
    format!("assembly/{id}")
}

fn mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn normalized(q: [f32; 4]) -> [f32; 4] {
    let n = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    if n < 1e-6 {
        [0.0, 0.0, 0.0, 1.0]
    } else {
        q.map(|v| v / n)
    }
}

/// A turn about up by `yaw` radians.
pub fn yaw_rotation(yaw: f32) -> [f32; 4] {
    [0.0, (yaw / 2.0).sin(), 0.0, (yaw / 2.0).cos()]
}

/// The turn about up, and how far the up axis leans, in radians.
fn yaw_and_lean(q: [f32; 4]) -> (f32, f32) {
    let forward = rotate(q, [0.0, 0.0, 1.0]);
    let up = rotate(q, [0.0, 1.0, 0.0]);
    (forward[0].atan2(forward[2]), up[1].clamp(-1.0, 1.0).acos())
}

fn inverse(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

/// A local cell offset turned `quarters` quarter turns of positive yaw.
pub(crate) fn turn_cell(d: [i32; 3], quarters: i32) -> [i32; 3] {
    let mut d = d;
    for _ in 0..quarters.rem_euclid(4) {
        d = [d[2], d[1], -d[0]];
    }
    d
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn is_fluid(world: &World, block: grid::Block) -> bool {
    world.registry.get(block).is_some_and(|d| d.fluid.is_some())
}

fn open(world: &World, block: grid::Block) -> bool {
    block == 0 || world.registry.get(block).is_some_and(|d| d.replaceable)
}

/// Shortest rotation taking the joint frame's X axis to `axis`.
fn axis_rotation(axis: [f32; 3]) -> [f32; 4] {
    let n = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
    if n < 1e-6 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let a = axis.map(|v| v / n);
    if a[0] > 1.0 - 1e-6 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    if a[0] < -1.0 + 1e-6 {
        return [0.0, 0.0, 1.0, 0.0];
    }
    let scale = (2.0 * (1.0 + a[0])).sqrt();
    [0.0, -a[2] / scale, a[1] / scale, scale / 2.0]
}

pub use crate::rigid::{Compound, compound as compound_collider};

/// Box pieces only. Use compound_collider for slopes or admission errors.
pub fn compound_boxes(grid: &Grid, voxel: f32, pivot: [f32; 3]) -> Vec<ColliderBox> {
    rigid::compound(grid, voxel, pivot)
        .map(|c| c.boxes)
        .unwrap_or_default()
}

impl Assembly {
    fn member(&self, center_of_mass: Option<[f32; 3]>) -> MeshMember {
        MeshMember {
            incarnation: self.incarnation,
            shape_revision: self.shape_revision,
            grid_origin: [-self.pivot[0], -self.pivot[1], -self.pivot[2]],
            sockets: self
                .sockets
                .iter()
                .map(|socket| {
                    (
                        socket.name.clone(),
                        MeshSocket {
                            anchor: socket.anchor,
                            rotation: axis_rotation(socket.axis),
                        },
                    )
                })
                .collect(),
            center_of_mass,
        }
    }

    fn socket(&self, name: &str) -> Option<&Socket> {
        self.sockets.iter().find(|socket| socket.name == name)
    }

    pub fn restore(&self, world: &World) -> Result<Grid, Error> {
        Grid::restore_for(self.grid.clone(), world).map_err(Error::new)
    }

    fn cells(&self, world: &World) -> u64 {
        self.restore(world).map_or(0, |g| g.solid_count())
    }

    pub fn mesh(&self, world: &World) -> Result<Value, Error> {
        let grid = self.restore(world)?;
        self.mesh_from(world, &grid)
    }

    pub(crate) fn advance_revision(&mut self) -> Result<(), Error> {
        if self.tank.is_some() {
            return Err(material::locked());
        }
        self.shape_revision = next_id(self.shape_revision)? + 1;
        Ok(())
    }

    /// A new socket or edit can supersede a joint still waiting for this mesh.
    pub(crate) fn revised_effects(&self, world: &World, grid: &Grid) -> Result<Vec<Value>, Error> {
        let mut effects = vec![self.mesh_from(world, grid)?];
        for joint in world.joints.values() {
            if joint.a == self.id {
                effects.push(link_effect(joint, self, get(world, joint.b)?)?);
            } else if joint.b == self.id {
                effects.push(link_effect(joint, get(world, joint.a)?, self)?);
            }
        }
        Ok(effects)
    }

    pub(crate) fn mesh_from(&self, world: &World, grid: &Grid) -> Result<Value, Error> {
        let (mass, center_of_mass) = self.moving_mass(world, grid)?;
        let dynamic = self.authority == Authority::Dynamic;
        let compound = dynamic || rigid::separate_collider(world, grid);
        rigid::effect(
            world,
            grid,
            name(self.id),
            self.position,
            self.member(center_of_mass),
            MeshBody {
                mass: mass.max(0.001),
                velocity: self.velocity,
                angular_velocity: self.angular_velocity,
                rotation: self.rotation,
                kinematic: !dynamic,
            },
            if compound {
                ColliderKind::Compound
            } else {
                ColliderKind::Trimesh
            },
        )
    }

    fn moving_mass(&self, world: &World, grid: &Grid) -> Result<(f32, Option<[f32; 3]>), Error> {
        if let Some(tank) = &self.tank {
            let packet = tank.packet(world, self, grid)?;
            Ok((packet.mass, Some(packet.center)))
        } else {
            Ok(mass_and_center(world, grid, self.pivot))
        }
    }

    pub(crate) fn pose(&self) -> Value {
        json!({"effect":"mesh_pose","name":name(self.id),"position":self.position,
            "rotation":self.rotation,"velocity":self.velocity,"angular_velocity":self.angular_velocity})
    }

    /// Where a world point stands in local metres.
    pub fn to_local(&self, point: [f32; 3]) -> [f32; 3] {
        let r = rotate(
            inverse(self.rotation),
            [0, 1, 2].map(|a| point[a] - self.position[a]),
        );
        [0, 1, 2].map(|a| r[a] + self.pivot[a])
    }

    pub(crate) fn traveling(&self) -> bool {
        self.trip.is_some()
    }

    pub(crate) fn installed(&self, request: &Value, receipt: &Value, voxel: f32) -> bool {
        if receipt["ready"] != true
            || receipt["tick"]
                .as_u64()
                .is_none_or(|tick| tick == 0 || tick < self.solver_tick)
            || ["epoch", "incarnation", "revision", "group"]
                .iter()
                .any(|&key| receipt[key] != request[key])
        {
            return false;
        }
        let Ok(position) = crate::serde_json_from::<[f32; 3]>(receipt["position"].clone()) else {
            return false;
        };
        let Ok(rotation) = crate::serde_json_from::<[f32; 4]>(receipt["rotation"].clone()) else {
            return false;
        };
        let sign = if (0..4).map(|i| rotation[i] * self.rotation[i]).sum::<f32>() < 0. {
            -1.
        } else {
            1.
        };
        (0..3).all(|i| (position[i] - self.position[i]).abs() <= voxel * 0.0001)
            && (0..4).all(|i| (rotation[i] * sign - self.rotation[i]).abs() <= 0.00001)
    }

    pub(crate) fn version(&self, world: &World) -> Value {
        let mut version = json!({"generation":world.lod_generation,"epoch":world.coverage.epoch,
            "assembly":self.id,"incarnation":self.incarnation,"revision":self.shape_revision});
        if let Some(tank) = &self.tank {
            version["material_revision"] = json!(tank.revision());
            version["collider_generation"] = json!(tank.collider_generation);
            version["session"] = json!(world.material_session);
        }
        version
    }

    pub(crate) fn pose_stamp(&self) -> Value {
        json!({"position":self.position,"rotation":self.rotation,"pivot":self.pivot,"tick":self.solver_tick})
    }

    fn summary(&self, world: &World) -> Value {
        let (yaw, _) = yaw_and_lean(self.rotation);
        let mut summary = json!({"id":self.id,"label":self.label,"version":self.version(world),"pose":self.pose_stamp(),
            "position":self.position,"rotation":self.rotation,
            "yaw":crate::round(yaw.to_degrees()),"velocity":self.velocity,
            "turn":crate::round(self.angular_velocity[1].to_degrees()),
            "size":self.grid.size,"cells":self.cells(world),"entities":self.entities.len(),
            "authority":self.authority.name(),"incarnation":self.incarnation,
            "shape_revision":self.shape_revision,"sockets":self.sockets.len(),
            "seats":self.seats.len(),"solver_tick":self.solver_tick,"trip":self.trip});
        if let Some(tank) = &self.tank {
            summary["tank"] = tank.summary(world);
        }
        summary
    }
}

pub(crate) fn validate_expected(world: &World, id: Option<u64>, args: &Value) -> Result<(), Error> {
    if let Some(expected) = args.get("expected") {
        let body = id.map(|id| get(world, id)).transpose()?;
        let valid = if let Some(body) = body {
            let now = body.version(world);
            ["assembly", "incarnation", "revision", "generation", "epoch"]
                .iter()
                .all(|&k| expected[k] == now[k])
                && (body.tank.is_none()
                    || expected["session"] == now["session"]
                        && expected["material_revision"] == now["material_revision"]
                        && expected["collider_generation"] == now["collider_generation"])
                && args
                    .get("expected_pose")
                    .is_none_or(|pose| *pose == body.pose_stamp())
        } else {
            expected["assembly"].is_null()
                && expected["revision"].as_u64() == Some(world.grid.revision())
                && expected["generation"].as_u64() == Some(world.lod_generation)
                && (expected["epoch"].is_null()
                    || expected["epoch"].as_u64() == Some(world.coverage.epoch))
        };
        if !valid {
            return Err(Error::bad_argument(
                "Stale assembly operation: refresh the selection and try again",
            ));
        }
    } else if args.get("expected_pose").is_some() {
        return Err(Error::bad_argument(
            "Missing assembly version: send expected with expected_pose",
        ));
    }
    Ok(())
}

fn get(world: &World, id: u64) -> Result<&Assembly, Error> {
    world
        .assemblies
        .get(&id)
        .ok_or_else(|| Error::bad_argument("No assembly has that id: list them with assemblies"))
}

/// Lifts the blocks in a box (fluids stay) into a new assembly.
pub fn assemble(
    world: &mut World,
    a: [i32; 3],
    b: [i32; 3],
    label: &str,
    authority: Authority,
) -> Result<Value, Error> {
    lift(world, a, b, label, authority, None)
}

/// Lift a dynamic box and declare its finite supply and local point tank.
pub fn assemble_tank(
    world: &mut World,
    host: &blockloom_plugin_sdk::Host,
    a: [i32; 3],
    b: [i32; 3],
    label: &str,
    spec: material::Spec,
) -> Result<Value, Error> {
    let after = material::support(host)?;
    material::carried::check_spec(world, &spec)?;
    if world.preview
        || world.sync.replica.is_some()
        || world
            .assemblies
            .values()
            .any(|a| a.tank.as_ref().is_some_and(|t| t.spec.owner == spec.owner))
    {
        return Err(Error::bad_argument(
            "Tank owner is unavailable: choose a unique owner on the host",
        ));
    }
    lift(world, a, b, label, Authority::Dynamic, Some((spec, after)))
}

fn lift(
    world: &mut World,
    a: [i32; 3],
    b: [i32; 3],
    label: &str,
    authority: Authority,
    tank: Option<(material::Spec, u64)>,
) -> Result<Value, Error> {
    if world.surface == Surface::Smooth {
        return Err(Error::bad_argument(
            "Assemblies need a cube world: set the world's surface to cubes",
        ));
    }
    if world.assemblies.len() >= MAX_ASSEMBLIES {
        return Err(Error::bad_argument(format!(
            "A world moves at most {MAX_ASSEMBLIES} assemblies: dock one first"
        )));
    }
    if label.len() > 64 {
        return Err(Error::bad_argument(
            "An assembly's label is at most 64 characters: shorten it",
        ));
    }
    let bounds_min = world.grid.min();
    let bounds_max = world.grid.max();
    let lo = [0, 1, 2].map(|i| a[i].min(b[i]).max(bounds_min[i]));
    let hi = [0, 1, 2].map(|i| a[i].max(b[i]).min(bounds_max[i] - 1));
    crate::check_edit_bounds(lo, hi).map_err(Error::bad_argument)?;
    let mut cells = Vec::new();
    for z in lo[2]..=hi[2] {
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                let cell = [x, y, z];
                if !world.grid.resident_at(cell) {
                    return Err(Error::bad_argument(format!(
                        "Unloaded assembly cell {cell:?}: move closer and retry"
                    )));
                }
                let block = world.grid.get(cell);
                if block != 0 && !is_fluid(world, block) {
                    cells.push(cell);
                }
            }
        }
    }
    if cells.is_empty() {
        return Err(Error::bad_argument(
            "No blocks in that box: build the structure first, then assemble it",
        ));
    }
    let most = world.settings.max_fragment_cells;
    if cells.len() > most {
        return Err(Error::bad_argument(format!(
            "An assembly holds at most {most} blocks, this box has {}: assemble a smaller box",
            cells.len()
        )));
    }
    let min = [0, 1, 2].map(|i| cells.iter().map(|c| c[i]).min().unwrap());
    let max = [0, 1, 2].map(|i| cells.iter().map(|c| c[i]).max().unwrap());
    let size = [0, 1, 2].map(|i| max[i] - min[i] + 1);
    if size.iter().any(|s| *s > 128) {
        return Err(Error::bad_argument(
            "An assembly spans at most 128 blocks a side: assemble a smaller box",
        ));
    }
    let mut change = Transfer::new(world);
    let mut local = world.grid.local_grid(size);
    let mut entities = Vec::new();
    let mut ticks = Vec::new();
    for &cell in &cells {
        let at = [0, 1, 2].map(|i| cell[i] - min[i]);
        local.copy_local(at, &world.grid, cell);
        if let Some(entity) = world.entities.peek(cell) {
            entity
                .check(&world.registry, &local, at)
                .map_err(Error::bad_argument)?;
            entities.push((at, entity.clone()));
        }
        if let Some(due) = world.ticks.due_at(cell) {
            ticks.push((at, due.saturating_sub(world.ticks.now)));
        }
        change.stage(world, cell, Payload::whole(0), None, None)?;
    }
    let v = world.voxel;
    // It turns about the middle of its floor.
    let pivot = [size[0] as f32 * v / 2.0, 0.0, size[2] as f32 * v / 2.0];
    let id = next_id(world.next_assembly)?;
    let assembly = Assembly {
        id,
        label: label.to_string(),
        grid: local.snapshot(),
        position: [0, 1, 2]
            .map(|i| world.origin[i] + (min[i] - world.shift[i]) as f32 * v + pivot[i]),
        rotation: [0.0, 0.0, 0.0, 1.0],
        velocity: [0.0; 3],
        angular_velocity: [0.0; 3],
        pivot,
        entities,
        ticks,
        authority,
        incarnation: 1,
        shape_revision: 1,
        sockets: Vec::new(),
        seats: Vec::new(),
        trip: None,
        pose_after: tank.as_ref().map(|(_, after)| *after),
        tank: tank.map(|(spec, _)| material::Tank::new(spec)),
        moved: false,
        solver_tick: 0,
    };
    let mesh = assembly.mesh_from(world, &local)?;
    let mut binding = Vec::new();
    assembly.material_effect(world, &mut binding)?;
    let mut effects = change.commit(world)?;
    let version = assembly.version(world);
    world.next_assembly = id + 1;
    world.tank_save_due |= assembly.tank.is_some();
    world.assemblies.insert(id, assembly);
    effects.push(mesh);
    effects.extend(binding);
    effects.push(json!({"effect":"event","name":"assembled","args":[id, cells.len()]}));
    Ok(
        json!({"id":id,"value":id,"cells":cells.len(),"version":version,"authority":authority.name(),"effects":effects}),
    )
}

/// Sets how it moves: metres a second and degrees a second about up.
pub fn motion(world: &mut World, id: u64, velocity: [f32; 3], turn: f32) -> Result<Value, Error> {
    let assembly = get(world, id)?;
    if assembly.authority == Authority::Dynamic {
        return Err(Error::bad_argument(
            "A dynamic assembly is driven by its joints, not assembly_motion: set a joint motor or use a kinematic assembly",
        ));
    }
    if velocity.iter().any(|v| !v.is_finite() || v.abs() > 200.0)
        || !turn.is_finite()
        || turn.abs() > 720.0
    {
        return Err(Error::bad_argument(
            "An assembly moves at most 200 m/s and turns at most 720 degrees/s: slow it down",
        ));
    }
    let assembly = world.assemblies.get_mut(&id).unwrap();
    assembly.trip = None;
    assembly.velocity = velocity;
    assembly.angular_velocity = [0.0, turn.to_radians(), 0.0];
    assembly.moved = true;
    Ok(json!({"effects":[]}))
}

/// Puts its pivot at a world point, turned `yaw` degrees about up.
pub fn place(world: &mut World, id: u64, at: [f32; 3], yaw: f32) -> Result<Value, Error> {
    let assembly = get(world, id)?;
    if !yaw.is_finite() || at.iter().any(|v| !v.is_finite()) {
        return Err(Error::bad_argument(
            "Invalid assembly pose: use finite coordinates and yaw",
        ));
    }
    if assembly.authority == Authority::Dynamic {
        return Err(Error::bad_argument(
            "A dynamic assembly's pose belongs to the solver: change it while kinematic, then make it dynamic",
        ));
    }
    let assembly = world.assemblies.get_mut(&id).unwrap();
    if assembly.trip.take().is_some() {
        assembly.velocity = [0.; 3];
        assembly.angular_velocity = [0.; 3];
    }
    assembly.position = at;
    assembly.rotation = yaw_rotation(yaw.to_radians());
    assembly.moved = true;
    Ok(json!({"effects":[]}))
}

/// Switches an assembly between plugin-driven kinematic motion and a native
/// dynamic rigid body. Changing authority replaces the body incarnation.
pub fn authority(world: &mut World, id: u64, next: Authority) -> Result<Value, Error> {
    let current = get(world, id)?.authority;
    if current == next {
        return Ok(json!({"id":id,"authority":next.name(),"effects":[]}));
    }
    if get(world, id)?.tank.is_some() {
        return Err(material::locked());
    }
    if world
        .pilot
        .as_ref()
        .is_some_and(|active| active.assembly == id)
    {
        return Err(Error::bad_argument(format!(
            "Pilot is seated on assembly {id}: dismount before changing its physics authority"
        )));
    }
    if world
        .joints
        .values()
        .any(|joint| joint.a == id || joint.b == id)
    {
        return Err(Error::bad_argument(
            "Remove the assembly's joints before changing its physics authority: detach it first",
        ));
    }
    let mut candidate = get(world, id)?.clone();
    candidate.trip = None;
    candidate.authority = next;
    let incarnation = next_id(candidate.incarnation)? + 1;
    candidate.incarnation = incarnation;
    candidate.velocity = [0.0; 3];
    candidate.angular_velocity = [0.0; 3];
    candidate.moved = false;
    let mesh = candidate.mesh(world)?;
    world.assemblies.insert(id, candidate);
    Ok(
        json!({"id":id,"authority":next.name(),"incarnation":incarnation,
        "effects":[mesh]}),
    )
}

/// One fixed step: moves every kinematic assembly and tells the world where
/// it went. Dynamic assemblies are integrated by Rapier and read back later.
pub fn tick(world: &mut World, dt: f32) -> Vec<Value> {
    world.pilot_tick = world.pilot_tick.wrapping_add(1);
    let mut effects = crate::pilot::tick(world);
    for assembly in world.assemblies.values_mut() {
        if assembly.authority != Authority::Kinematic {
            continue;
        }
        let spin = assembly.angular_velocity;
        if let Some(trip) = assembly.trip
            && dt > 0.
        {
            trip.advance(assembly, dt);
        } else if dt > 0. && assembly.velocity.iter().chain(&spin).any(|v| *v != 0.0) {
            for a in 0..3 {
                assembly.position[a] += assembly.velocity[a] * dt;
            }
            let angle = spin.iter().map(|v| v * v).sum::<f32>().sqrt() * dt;
            if angle > 0.0 {
                let axis = spin.map(|v| v * dt / angle);
                let (s, c) = (angle / 2.0).sin_cos();
                let step = [axis[0] * s, axis[1] * s, axis[2] * s, c];
                assembly.rotation = normalized(mul(step, assembly.rotation));
            }
            assembly.moved = true;
        }
        if assembly.moved {
            assembly.moved = false;
            effects.push(assembly.pose());
        }
    }
    effects
}

/// A world ray against one assembly's cells.
pub fn cast(
    world: &World,
    id: u64,
    origin: [f64; 3],
    direction: [f64; 3],
    reach: f64,
) -> Result<Option<(crate::ray::Hit, Value)>, Error> {
    let assembly = get(world, id)?;
    let grid = assembly.restore(world)?;
    let local = assembly
        .to_local(origin.map(|v| v as f32))
        .map(|v| v / world.voxel);
    let dir = rotate(inverse(assembly.rotation), direction.map(|v| v as f32));
    let Some(hit) = crate::ray::cast(&grid, local, dir, (reach / f64::from(world.voxel)) as f32)
    else {
        return Ok(None);
    };
    let normal = rotate(assembly.rotation, hit.normal.map(|v| v as f32));
    let distance = crate::round(hit.distance * world.voxel);
    let answer = json!({"hit":true,"assembly":id,"cell":hit.cell,"before":hit.before(),
        "material":grid.get(hit.cell),"normal":normal,"distance":distance,"value":distance});
    Ok(Some((hit, answer)))
}

/// The nearest assembly a world ray hits within `reach` metres, if any.
pub fn nearest(
    world: &World,
    origin: [f64; 3],
    direction: [f64; 3],
    reach: f64,
) -> Result<Option<(u64, crate::ray::Hit, Value)>, Error> {
    let mut best: Option<(u64, crate::ray::Hit, Value)> = None;
    for &id in world.assemblies.keys() {
        if let Some((hit, answer)) = cast(world, id, origin, direction, reach)?
            && best
                .as_ref()
                .is_none_or(|(_, b, _)| hit.distance < b.distance)
        {
            best = Some((id, hit, answer));
        }
    }
    Ok(best)
}

/// Whether a local cell is empty enough to build in: outside the grid counts.
pub fn open_at(world: &World, id: u64, cell: [i32; 3]) -> Result<bool, Error> {
    let grid = get(world, id)?.restore(world)?;
    Ok(!grid.contains(cell) || open(world, grid.get(cell)))
}

/// Grows a grid so a local cell fits; returns the grid and how far the old
/// cells moved within it.
fn grown(grid: &Grid, cell: [i32; 3]) -> Result<(Grid, [i32; 3]), Error> {
    let size = grid.size();
    if cell.iter().any(|v| !(-127..=127).contains(v)) {
        return Err(Error::bad_argument(
            "This cell is too far from the assembly: build within 128 blocks",
        ));
    }
    let shift = [0, 1, 2].map(|a| (-cell[a]).max(0));
    let new = [0, 1, 2].map(|a| (size[a] + shift[a]).max(cell[a] + shift[a] + 1));
    if new.iter().any(|s| *s > 128) {
        return Err(Error::bad_argument(
            "An assembly spans at most 128 blocks a side: build closer to the deck",
        ));
    }
    let mut bigger = grid.local_grid(new);
    for (at, _) in grid.solid_cells() {
        let target = [0, 1, 2].map(|a| at[a] + shift[a]);
        bigger.copy_local(target, grid, at);
    }
    bigger.reserved_ids(grid.next_part_id(), 1);
    Ok((bigger, shift))
}

pub(super) fn socket_point(cell: [i32; 3], args: &Value) -> Result<[f32; 3], Error> {
    let mut point = cell.map(|c| c as f32 + 0.5);
    let face = match args.get("face") {
        None => "center",
        Some(face) => face.as_str().unwrap_or(""),
    };
    if face == "center" {
        for (i, key) in ["px", "py", "pz"].into_iter().enumerate() {
            if let Some(n) = args.get(key) {
                point[i] = n
                    .as_f64()
                    .map(|n| n as f32)
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| {
                        Error::bad_argument(
                            "Invalid socket point: enter three finite local coordinates",
                        )
                    })?;
            }
        }
        return Ok(point);
    }
    if ["px", "py", "pz"]
        .iter()
        .any(|key| args.get(*key).is_some())
    {
        return Err(Error::bad_argument(
            "Two socket points supplied: choose a face or local coordinates",
        ));
    }
    let (axis, delta) = match face {
        "west" => (0, -0.5),
        "east" => (0, 0.5),
        "bottom" => (1, -0.5),
        "top" => (1, 0.5),
        "north" => (2, -0.5),
        "south" => (2, 0.5),
        _ => {
            return Err(Error::bad_argument(
                "Unknown socket face: choose east, west, top, bottom, north or south",
            ));
        }
    };
    point[axis] += delta;
    Ok(point)
}

/// Adds a stable socket frame to an assembly. `cell` is the local bearing
/// cell; `point` and `axis` are in local grid cell units and local axes.
pub fn socket(
    world: &mut World,
    id: u64,
    name: &str,
    cell: [i32; 3],
    point: [f32; 3],
    axis: [f32; 3],
) -> Result<Value, Error> {
    crate::pilot::check_name(name, "socket")?;
    let mut assembly = get(world, id)?.clone();
    let grid = assembly.restore(world)?;
    if !grid.contains(cell) || !grid.stops(cell) {
        return Err(Error::bad_argument(format!(
            "Socket {name} needs a solid bearing cell at {} {} {}: mark a solid block first",
            cell[0], cell[1], cell[2]
        )));
    }
    if assembly.socket(name).is_some() {
        return Err(Error::bad_argument(format!(
            "Assembly {id} already has a socket called {name}: remove it or choose another name"
        )));
    }
    if point.iter().any(|v| !v.is_finite())
        || axis.iter().any(|v| !v.is_finite())
        || axis.iter().map(|v| v * v).sum::<f32>() < 1e-8
    {
        return Err(Error::bad_argument(
            "A socket needs a finite point and a nonzero axis: check its numbers",
        ));
    }
    let v = world.voxel;
    let n = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !n.is_finite() {
        return Err(Error::bad_argument("Axis too large: use a unit vector"));
    }
    let axis = axis.map(|a| a / n);
    let anchor = [0, 1, 2].map(|a| point[a] * v - assembly.pivot[a]);
    if anchor.iter().any(|v| !v.is_finite()) {
        return Err(Error::bad_argument(
            "Socket anchor out of range: move it closer to the assembly",
        ));
    }
    assembly.sockets.push(Socket {
        name: name.to_string(),
        cell,
        anchor,
        axis,
    });
    assembly.advance_revision()?;
    let effects = assembly.revised_effects(world, &grid)?;
    let version = assembly.version(world);
    world.assemblies.insert(id, assembly);
    Ok(
        json!({"id":id,"socket":name,"anchor":anchor,"axis":axis,"version":version,"effects":effects}),
    )
}

/// Removes an unloaded socket. Joints must be removed first.
pub fn remove_socket(world: &mut World, id: u64, name: &str) -> Result<Value, Error> {
    get(world, id)?.socket(name).ok_or_else(|| {
        Error::bad_argument(format!(
            "Assembly {id} has no socket called {name}: list assemblies for its sockets"
        ))
    })?;
    if world.joints.values().any(|joint| {
        (joint.a == id && joint.socket_a == name) || (joint.b == id && joint.socket_b == name)
    }) {
        return Err(Error::bad_argument(format!(
            "Socket {name} on assembly {id} carries a joint: remove the joint first"
        )));
    }
    let mut assembly = get(world, id)?.clone();
    assembly.sockets.retain(|socket| socket.name != name);
    assembly.advance_revision()?;
    let effects = assembly.revised_effects(world, &assembly.restore(world)?)?;
    let version = assembly.version(world);
    world.assemblies.insert(id, assembly);
    Ok(json!({"id":id,"removed":name,"version":version,"effects":effects}))
}

fn joint_version(world: &World, joint: &AssemblyJoint) -> Value {
    let version = |id| {
        world
            .assemblies
            .get(&id)
            .map(|member| member.version(world))
    };
    json!({"joint":joint.id,"a":version(joint.a),"b":version(joint.b)})
}

pub(super) fn validate_joint(
    world: &World,
    a: u64,
    b: u64,
    id: Option<u64>,
    args: &Value,
) -> Result<(), Error> {
    let Some(expected) = args.get("expected") else {
        if args.get("expected_pose").is_some() {
            return Err(Error::bad_argument(
                "Missing joint versions: supply both member versions with the poses",
            ));
        }
        return Ok(());
    };
    let current = |key: &str, member: &Assembly| {
        expected[key] == member.version(world)
            && args
                .get("expected_pose")
                .is_none_or(|poses| poses[key] == member.pose_stamp())
    };
    if expected.get("joint") != id.map(Value::from).as_ref()
        || !current("a", get(world, a)?)
        || !current("b", get(world, b)?)
    {
        return Err(Error::bad_argument(
            "Stale joint endpoints: refresh both members and their sockets",
        ));
    }
    Ok(())
}

pub(super) fn validate_drive(world: &World, id: u64, args: &Value) -> Result<(), Error> {
    let joint = world
        .joints
        .get(&id)
        .ok_or_else(|| Error::bad_argument("No joint has that id: list joints first"))?;
    validate_joint(world, joint.a, joint.b, Some(id), args)
}

pub(crate) fn joint_effect(world: &World, joint: &AssemblyJoint) -> Result<Value, Error> {
    link_effect(joint, get(world, joint.a)?, get(world, joint.b)?)
}

fn link_effect(joint: &AssemblyJoint, a: &Assembly, b: &Assembly) -> Result<Value, Error> {
    a.socket(&joint.socket_a).ok_or_else(|| {
        Error::new(format!(
            "Assembly {} lost socket {}: define it again before joining",
            joint.a, joint.socket_a
        ))
    })?;
    b.socket(&joint.socket_b).ok_or_else(|| {
        Error::new(format!(
            "Assembly {} lost socket {}: define it again before joining",
            joint.b, joint.socket_b
        ))
    })?;
    Ok(json!({
        "effect":"mesh_joint",
        "name":joint.name,
        "kind":joint.kind.name(),
        "enabled":joint.enabled,
        "a":{"body":name(joint.a),"socket":joint.socket_a,"incarnation":a.incarnation,"shape_revision":a.shape_revision},
        "b":{"body":name(joint.b),"socket":joint.socket_b,"incarnation":b.incarnation,"shape_revision":b.shape_revision},
        "limit":{"enabled":joint.limit_enabled,"min":joint.limit_min,"max":joint.limit_max},
        "motor":{"mode":joint.motor.mode.name(),"target":joint.motor.target,
            "max_force":joint.motor.max_force,"stiffness":joint.motor.stiffness,
            "damping":joint.motor.damping}
    }))
}

/// Joins two assembly sockets with a native joint.
pub fn join(
    world: &mut World,
    a: u64,
    socket_a: &str,
    b: u64,
    socket_b: &str,
    name: &str,
    kind: JointKind,
    limit: Option<(f32, f32)>,
) -> Result<Value, Error> {
    if a == b {
        return Err(Error::bad_argument(
            "A joint needs two different assemblies: select two sockets on different assemblies",
        ));
    }
    let first = get(world, a)?;
    let second = get(world, b)?;
    if first.socket(socket_a).is_none() {
        return Err(Error::bad_argument(format!(
            "Assembly {a} has no socket called {socket_a}: define the socket first"
        )));
    }
    if second.socket(socket_b).is_none() {
        return Err(Error::bad_argument(format!(
            "Assembly {b} has no socket called {socket_b}: define the socket first"
        )));
    }
    if let Some((lo, hi)) = limit
        && (!lo.is_finite() || !hi.is_finite() || lo > hi)
    {
        return Err(Error::bad_argument(
            "Invalid joint travel: set finite lower and upper bounds in order",
        ));
    }
    if kind != JointKind::Slider
        && let Some((lo, hi)) = limit
        && (lo < -180. || hi > 180.)
    {
        return Err(Error::bad_argument(
            "A hinge limit is ordered within -180 to 180 degrees: fix min and max",
        ));
    }
    let id = next_id(world.next_joint)?;
    let name = if name.trim().is_empty() {
        format!("joint/{id}")
    } else {
        name.trim().to_string()
    };
    if name.len() > 128 {
        return Err(Error::bad_argument(
            "A joint name is at most 128 characters: shorten it",
        ));
    }
    if world.joints.values().any(|joint| joint.name == name) {
        return Err(Error::bad_argument(format!(
            "A joint called {name} already exists: choose another name"
        )));
    }
    let joint = AssemblyJoint {
        id,
        name,
        a,
        socket_a: socket_a.to_string(),
        b,
        socket_b: socket_b.to_string(),
        kind,
        enabled: true,
        limit_enabled: limit.is_some(),
        limit_min: limit.map_or(0.0, |l| l.0),
        limit_max: limit.map_or(0.0, |l| l.1),
        motor: JointMotor::default(),
    };
    let effect = joint_effect(world, &joint)?;
    world.next_joint = id + 1;
    world.joints.insert(id, joint.clone());
    Ok(
        json!({"id":id,"value":id,"name":joint.name,"kind":joint.kind.name(),
        "version":joint_version(world,&joint),"effects":[effect]}),
    )
}

/// Changes a joint's bounded motor or enabled state and re-sends its spec.
#[allow(clippy::too_many_arguments)]
pub fn configure_joint(
    world: &mut World,
    id: u64,
    mode: Option<JointMotorMode>,
    target: Option<f32>,
    max_force: Option<f32>,
    stiffness: Option<f32>,
    damping: Option<f32>,
    enabled: Option<bool>,
) -> Result<Value, Error> {
    if world.pilot.as_ref().is_some_and(|active| active.drives(id)) {
        return Err(Error::bad_argument(format!(
            "Pilot is driving joint {id}: dismount before changing its motor directly"
        )));
    }
    let mut joint = world
        .joints
        .get(&id)
        .cloned()
        .ok_or_else(|| Error::bad_argument("No joint has that id: list joints first"))?;
    if let Some(mode) = mode {
        if mode != JointMotorMode::Off && joint.kind == JointKind::Fixed {
            return Err(Error::bad_argument(
                "Fixed joint has no motor: use a hinge or slider or leave the motor off",
            ));
        }
        joint.motor.mode = mode;
    }
    if let Some(target) = target {
        if !target.is_finite() {
            return Err(Error::bad_argument("A motor target must be finite"));
        }
        joint.motor.target = target;
    }
    for (value, label) in [
        (max_force, "max_force"),
        (stiffness, "stiffness"),
        (damping, "damping"),
    ] {
        if let Some(value) = value
            && (!value.is_finite() || value < 0.0)
        {
            return Err(Error::bad_argument(format!(
                "Motor {label} must be finite and non-negative"
            )));
        }
    }
    if let Some(value) = max_force {
        joint.motor.max_force = value;
    }
    if let Some(value) = stiffness {
        joint.motor.stiffness = value;
    }
    if let Some(value) = damping {
        joint.motor.damping = value;
    }
    if let Some(enabled) = enabled {
        joint.enabled = enabled;
    }
    let effect = joint_effect(world, &joint)?;
    world.joints.insert(id, joint.clone());
    Ok(
        json!({"id":id,"name":joint.name,"mode":joint.motor.mode.name(),
        "target":joint.motor.target,"max_force":joint.motor.max_force,
        "effects":[effect]}),
    )
}

// A seat belongs to its bearing cell even when the other end of its drive disappears.
fn detach(world: &mut World, id: u64) -> Option<AssemblyJoint> {
    let joint = world.joints.remove(&id)?;
    world.joint_status.remove(&id);
    for member in world.assemblies.values_mut() {
        for seat in &mut member.seats {
            if seat.joint == id || seat.links.contains(&id) {
                seat.joint = 0;
                seat.links.clear();
            }
        }
    }
    Some(joint)
}

/// Disconnects and removes a joint.
pub fn remove_joint(world: &mut World, id: u64) -> Result<Value, Error> {
    if world.pilot.as_ref().is_some_and(|active| active.drives(id)) {
        return Err(Error::bad_argument(format!(
            "Pilot is driving joint {id}: dismount before removing it"
        )));
    }
    let joint = detach(world, id)
        .ok_or_else(|| Error::bad_argument("No joint has that id: list joints first"))?;
    Ok(json!({"removed":id,"name":joint.name,
        "effects":[json!({"effect":"remove_mesh_joint","name":joint.name})]}))
}

/// Lists joints with the latest solver state when available.
pub fn joints(world: &World) -> Value {
    let list: Vec<_> = world
        .joints
        .values()
        .map(|joint| {
            json!({
                "id":joint.id,
                "version":joint_version(world,joint),
                "name":joint.name,
                "kind":joint.kind.name(),
                "enabled":joint.enabled,
                "a":joint.a,
                "socket_a":joint.socket_a,
                "b":joint.b,
                "socket_b":joint.socket_b,
                "limit_enabled":joint.limit_enabled,
                "limit_min":joint.limit_min,
                "limit_max":joint.limit_max,
                "motor":{"mode":joint.motor.mode.name(),"target":joint.motor.target,
                    "max_force":joint.motor.max_force,"stiffness":joint.motor.stiffness,
                    "damping":joint.motor.damping},
                "state":world.joint_status.get(&joint.id).cloned().unwrap_or(Value::Null)
            })
        })
        .collect();
    json!({"joints":list,"value":list.len()})
}

/// Copies fixed-tick solver poses, member revisions and joint state back from
/// the host service. Call after Rapier writeback.
pub fn poses(world: &mut World, host: &blockloom_plugin_sdk::Host) {
    for assembly in world.assemblies.values_mut() {
        if assembly.authority != Authority::Dynamic {
            continue;
        }
        if let Some(tank) = &mut assembly.tank {
            tank.invalidate();
        }
        if let Ok(pose) = host.call_json("world.mesh_pose", &json!({"name":name(assembly.id)})) {
            if pose["incarnation"].as_u64() != Some(assembly.incarnation)
                || pose["shape_revision"].as_u64() != Some(assembly.shape_revision)
                || pose["tick"].as_u64().is_none_or(|tick| {
                    tick < assembly.solver_tick || assembly.pose_after.is_some_and(|t| tick <= t)
                })
            {
                continue;
            }
            if let Ok(position) = crate::serde_json_from(pose["position"].clone()) {
                assembly.position = position;
            }
            if let Ok(rotation) = crate::serde_json_from(pose["rotation"].clone()) {
                assembly.rotation = normalized(rotation);
            }
            if let Ok(velocity) = crate::serde_json_from(pose["velocity"].clone()) {
                assembly.velocity = velocity;
            }
            if let Ok(spin) = crate::serde_json_from(pose["angular_velocity"].clone()) {
                assembly.angular_velocity = spin;
            }
            if let Some(tick) = pose["tick"].as_u64() {
                assembly.solver_tick = tick;
                assembly.pose_after = None;
            }
            assembly.material_readback(
                host,
                world.coverage.epoch,
                world.voxel,
                pose["collider_generation"].as_u64().unwrap_or(0),
            );
        }
    }
    let ids: Vec<u64> = world.joints.keys().copied().collect();
    for id in ids {
        let Some(name) = world.joints.get(&id).map(|joint| joint.name.clone()) else {
            continue;
        };
        if let Ok(state) = host.call_json("world.mesh_joint", &json!({"name":name}))
            && !state.is_null()
            && (world.joints[&id].kind != JointKind::Slider
                || feedback::agrees(world, &world.joints[&id], &state))
        {
            world.joint_status.insert(id, state);
        } else {
            world.joint_status.remove(&id);
        }
    }
    crate::pilot::observe(world);
}

/// Sets one local cell, growing the assembly when the cell is just outside it.
pub fn set(
    world: &mut World,
    id: u64,
    cell: [i32; 3],
    block: grid::Block,
    shape: Option<crate::Shape>,
) -> Result<Value, Error> {
    if is_fluid(world, block) {
        return Err(Error::bad_argument(
            "Open fluid cannot ride an assembly: put the water in a pocket first",
        ));
    }
    let assembly = get(world, id)?.clone();
    if assembly.tank.is_some() {
        return Err(material::locked());
    }
    let old = assembly.restore(world)?;
    let inside = old.contains(cell);
    if inside
        && old
            .contents(cell)
            .is_some_and(|c| !c.parts.is_empty() || c.water.is_some())
    {
        return Err(Error::bad_argument(
            "Cell holds parts or water: remove them before replacing its host",
        ));
    }
    if inside && let Some(socket) = assembly.sockets.iter().find(|socket| socket.cell == cell) {
        return Err(Error::bad_argument(format!(
            "Cell {} {} {} carries socket {}: edit another cell or remove the socket first",
            cell[0], cell[1], cell[2], socket.name
        )));
    }
    if inside && let Some(seat) = assembly.seats.iter().find(|seat| seat.cell == cell) {
        return Err(Error::bad_argument(format!(
            "Cell {} {} {} carries seat {}: edit another cell or remove the seat first",
            cell[0], cell[1], cell[2], seat.name
        )));
    }
    let (mut grid, shift) = if inside || block == 0 {
        if !inside {
            return Ok(json!({"changed":0,"effects":[]}));
        }
        (old, [0; 3])
    } else {
        grown(&old, cell)?
    };
    let cell = [0, 1, 2].map(|a| cell[a] + shift[a]);
    let changed = match shape {
        Some(shape) => grid.set_shaped(cell, block, shape),
        None => grid.set(cell, block),
    };
    if grid.solid_count() > world.settings.max_fragment_cells as u64 {
        return Err(Error::bad_argument(format!(
            "An assembly holds at most {} blocks: remove some first",
            world.settings.max_fragment_cells
        )));
    }
    let mut effects = Vec::new();
    if !changed {
        return Ok(json!({"changed":0,"effects":effects}));
    }
    let mut assembly = assembly;
    let v = world.voxel;
    let moved = |c: [i32; 3]| [0, 1, 2].map(|a| c[a] + shift[a]);
    assembly.entities = assembly
        .entities
        .into_iter()
        .map(|(c, e)| (moved(c), e))
        .collect();
    assembly.ticks = assembly
        .ticks
        .into_iter()
        .map(|(c, t)| (moved(c), t))
        .collect();
    // The pivot keeps its place in the world.
    assembly.pivot = [0, 1, 2].map(|a| assembly.pivot[a] + shift[a] as f32 * v);
    for socket in &mut assembly.sockets {
        socket.cell = moved(socket.cell);
    }
    for seat in &mut assembly.seats {
        seat.cell = moved(seat.cell);
    }
    if let Some(i) = assembly.entities.iter().position(|(c, _)| *c == cell) {
        let (_, entity) = assembly.entities.remove(i);
        effects.push(json!({"effect":"event","name":"entity_broken",
            "args":[entity.kind, cell[0], cell[1], cell[2], entity.contents()]}));
    }
    assembly.ticks.retain(|(c, _)| *c != cell);
    if grid.solid_count() == 0 {
        if world
            .joints
            .values()
            .any(|joint| joint.a == id || joint.b == id)
        {
            return Err(Error::bad_argument(
                "This jointed assembly cannot lose its last cell: remove its joints first",
            ));
        }
        effects.extend(crate::pilot::revoke_for(world, id));
        world.assemblies.remove(&id);
        effects.push(json!({"effect":"remove_mesh","name":name(id)}));
        return Ok(json!({"changed":1,"effects":effects,"removed":true}));
    }
    assembly.grid = grid.snapshot();
    // Shape-only edits increment the revision and keep the incarnation, so
    // the solver body and its joints survive.
    assembly.advance_revision()?;
    effects.extend(assembly.revised_effects(world, &grid)?);
    let version = assembly.version(world);
    world.assemblies.insert(id, assembly);
    Ok(json!({"changed":1,"effects":effects,"cell":cell,"shift":shift,"version":version}))
}

/// Writes it back into the main grid at the nearest quarter turn, or changes
/// nothing and says what is in the way.
pub fn dock(world: &mut World, id: u64) -> Result<Value, Error> {
    if get(world, id)?.tank.is_some() {
        return Err(material::locked());
    }
    if get(world, id)?.traveling() {
        return Err(Error::bad_argument(
            "Assembly in transit: wait for its trip or stop it first",
        ));
    }
    let assembly = get(world, id)?.clone();
    if world
        .pilot
        .as_ref()
        .is_some_and(|active| active.assembly == id)
    {
        return Err(Error::bad_argument(format!(
            "Pilot is seated on assembly {id}: dismount before docking it"
        )));
    }
    if world
        .joints
        .values()
        .any(|joint| joint.a == id || joint.b == id)
    {
        return Err(Error::bad_argument(
            "This assembly still carries joints: remove them before docking",
        ));
    }
    let (yaw, lean) = yaw_and_lean(assembly.rotation);
    if lean > 10f32.to_radians() {
        return Err(Error::bad_argument(
            "This assembly leans more than 10 degrees: level it before docking",
        ));
    }
    let quarters = (yaw / std::f32::consts::FRAC_PI_2).round() as i32;
    let grid = assembly.restore(world)?;
    let solid = grid.solid_cells();
    let Some(&(first, _)) = solid.first() else {
        return Err(Error::bad_argument(
            "This assembly is empty: nothing to dock",
        ));
    };
    let v = world.voxel;
    let centre = [0, 1, 2].map(|a| (first[a] as f32 + 0.5) * v - assembly.pivot[a]);
    let mut turned = centre;
    for _ in 0..quarters.rem_euclid(4) {
        turned = [turned[2], turned[1], -turned[0]];
    }
    let mut anchor = [0; 3];
    for a in 0..3 {
        let value = (f64::from(assembly.position[a]) - f64::from(world.origin[a])
            + f64::from(turned[a]))
            / f64::from(v)
            + f64::from(world.shift[a]);
        if !value.is_finite() || value.abs() > f64::from(1 << 30) {
            return Err(Error::bad_argument(
                "Dock outside the address range: move the assembly closer to the terrain",
            ));
        }
        anchor[a] = value.floor() as i32;
    }
    let mut targets = Vec::with_capacity(solid.len());
    let mut blocked = Vec::new();
    for &(cell, _) in &solid {
        let d = turn_cell([0, 1, 2].map(|a| cell[a] - first[a]), quarters);
        let at = [0, 1, 2].map(|a| anchor[a] + d[a]);
        if !world.grid.contains(at) {
            blocked.push(at);
            continue;
        }
        if !world.grid.resident_at(at) {
            return Err(Error::bad_argument(format!(
                "Unloaded dock cell {at:?}: move closer and retry"
            )));
        }
        let dest = world.grid.capture(at);
        if !open(world, dest.block)
            || is_fluid(world, dest.block)
            || dest.contents.is_some()
            || dest.source.is_some()
            || dest.color.is_some()
            || dest.density.is_some()
            || world.entities.peek(at).is_some()
        {
            blocked.push(at);
        }
        targets.push((cell, at));
    }
    if let Some(at) = blocked.first() {
        return Err(Error::bad_argument(format!(
            "{} dock cells are occupied or outside the world, first at {} {} {}: clear the destination and dock again",
            blocked.len(),
            at[0],
            at[1],
            at[2]
        )));
    }
    // Merging two grids gives any colliding part id a fresh world id once,
    // before the first write.
    let parts: BTreeSet<_> = grid
        .contents_iter()
        .flat_map(|(_, c)| c.parts.iter().map(|p| p.id))
        .collect();
    let mut fresh = world.grid.next_part_id().max(grid.next_part_id());
    let mut alias = BTreeMap::new();
    if !parts.is_empty() {
        for (_, contents) in world.grid.contents_iter() {
            for part in &contents.parts {
                if parts.contains(&part.id) {
                    alias.insert(part.id, next_id(fresh)?);
                    fresh += 1;
                }
            }
        }
    }
    let mut entities: BTreeMap<_, _> = assembly.entities.into_iter().collect();
    let deadlines: BTreeMap<_, _> = assembly.ticks.into_iter().collect();
    let mut lo = [i32::MAX; 3];
    let mut hi = [i32::MIN; 3];
    let mut change = Transfer::new(world);
    for &(cell, at) in &targets {
        let mut data = grid.capture(cell);
        data.block = world
            .registry
            .turned_solid(data.block, quarters)
            .map_err(Error::bad_argument)?;
        if let Some(contents) = &mut data.contents {
            *contents = contents.yawed(quarters);
            for part in &mut contents.parts {
                if let Some(&id) = alias.get(&part.id) {
                    part.id = id;
                }
            }
        } else if let Some(shape) = &mut data.shape {
            *shape = shape.yawed(quarters);
        } else {
            let implicit = grid.shape_at(cell);
            let rotated = implicit.yawed(quarters);
            if rotated != implicit && !matches!(rotated, crate::Shape::Defined(_)) {
                data.shape = Some(rotated);
            }
        }
        change.stage(
            world,
            at,
            data,
            entities.remove(&cell),
            deadlines.get(&cell).copied(),
        )?;
        for a in 0..3 {
            lo[a] = lo[a].min(at[a]);
            hi[a] = hi[a].max(at[a]);
        }
    }
    let mut effects = change.commit(world)?;
    world.grid.reserved_ids(fresh, 1);
    world.assemblies.remove(&id);
    effects.push(json!({"effect":"remove_mesh","name":name(id)}));
    effects.push(json!({"effect":"event","name":"docked","args":[id, targets.len()]}));
    Ok(
        json!({"docked":targets.len(),"value":targets.len(),"yaw":quarters.rem_euclid(4) * 90,
        "min":lo,"max":hi,"part_ids":alias,"effects":effects}),
    )
}

/// Splits an assembly along a local cell plane into two moving members.
/// Cells below `plane` on `axis` keep the original assembly id; cells at or
/// above it become a fresh assembly with a new id. Sockets follow their
/// bearing cell, rich cells stay whole, and joints touching either old member
/// are removed so old endpoints cannot rebind silently. A dynamic assembly's
/// new bodies inherit the old rigid velocity field at each piece's centre.
pub fn split(
    world: &mut World,
    id: u64,
    axis: usize,
    plane: i32,
    label: &str,
) -> Result<Value, Error> {
    if axis >= 3 {
        return Err(Error::bad_argument(
            "A split axis is x, y or z: choose an axis",
        ));
    }
    if label.len() > 64 {
        return Err(Error::bad_argument(
            "An assembly's label is at most 64 characters: shorten it",
        ));
    }
    if world.assemblies.len() >= MAX_ASSEMBLIES {
        return Err(Error::bad_argument(format!(
            "A world moves at most {MAX_ASSEMBLIES} assemblies: dock one first"
        )));
    }
    if get(world, id)?.traveling() {
        return Err(Error::bad_argument(
            "Assembly in transit: wait for its trip or stop it first",
        ));
    }
    let old = get(world, id)?.clone();
    if let Some(tank) = &old.tank {
        tank.ready()?;
    }
    let source = old.restore(world)?;
    let mut low_cells = Vec::new();
    let mut high_cells = Vec::new();
    for (cell, block) in source.solid_cells() {
        if block == 0 {
            continue;
        }
        if cell[axis] < plane {
            low_cells.push((cell, block));
        } else {
            high_cells.push((cell, block));
        }
    }
    if low_cells.is_empty() || high_cells.is_empty() {
        return Err(Error::bad_argument(
            "A split plane needs blocks on both sides inside the assembly: choose a plane between cells",
        ));
    }
    let min_low = [0, 1, 2].map(|a| low_cells.iter().map(|(c, _)| c[a]).min().unwrap());
    let max_low = [0, 1, 2].map(|a| low_cells.iter().map(|(c, _)| c[a]).max().unwrap());
    let min_high = [0, 1, 2].map(|a| high_cells.iter().map(|(c, _)| c[a]).min().unwrap());
    let max_high = [0, 1, 2].map(|a| high_cells.iter().map(|(c, _)| c[a]).max().unwrap());
    let size_low = [0, 1, 2].map(|a| max_low[a] - min_low[a] + 1);
    let size_high = [0, 1, 2].map(|a| max_high[a] - min_high[a] + 1);
    if size_low.iter().chain(&size_high).any(|s| *s > 128) {
        return Err(Error::bad_argument(
            "An assembly spans at most 128 blocks a side: split a smaller piece",
        ));
    }
    let fill =
        |cells: &[([i32; 3], grid::Block)], min: [i32; 3], size: [i32; 3]| -> Result<Grid, Error> {
            let mut grid = source.local_grid(size);
            for &(cell, _) in cells {
                let at = [0, 1, 2].map(|a| cell[a] - min[a]);
                grid.copy_local(at, &source, cell);
            }
            grid.reserved_ids(source.next_part_id(), 1);
            Ok(grid)
        };
    let grid_low = fill(&low_cells, min_low, size_low)?;
    let grid_high = fill(&high_cells, min_high, size_high)?;
    let valid_cells = |grid: &Grid, cell: [i32; 3]| grid.contains(cell) && grid.stops(cell);
    let low_side = |cell: [i32; 3]| cell[axis] < plane;
    for socket in &old.sockets {
        if !valid_cells(&source, socket.cell) {
            return Err(Error::bad_argument(format!(
                "Assembly {id} has a socket on an empty cell: redefine the socket first"
            )));
        }
    }
    for seat in &old.seats {
        if !valid_cells(&source, seat.cell) {
            return Err(Error::bad_argument(format!(
                "Assembly {id} has a seat on an empty cell: redefine the seat first"
            )));
        }
    }
    for (cell, _) in &old.entities {
        if !valid_cells(&source, *cell) {
            return Err(Error::bad_argument(format!(
                "Assembly {id} has a block entity outside its solid cells: fix the assembly first"
            )));
        }
    }
    for (cell, _) in &old.ticks {
        if !valid_cells(&source, *cell) {
            return Err(Error::bad_argument(format!(
                "Assembly {id} has a tick outside its solid cells: fix the assembly first"
            )));
        }
    }
    let remap = |cell: [i32; 3], min: [i32; 3]| [0, 1, 2].map(|a| cell[a] - min[a]);
    let sockets_low: Vec<Socket> = old
        .sockets
        .iter()
        .filter(|s| low_side(s.cell))
        .map(|s| Socket {
            name: s.name.clone(),
            cell: remap(s.cell, min_low),
            anchor: s.anchor,
            axis: s.axis,
        })
        .collect();
    let sockets_high: Vec<Socket> = old
        .sockets
        .iter()
        .filter(|s| !low_side(s.cell))
        .map(|s| Socket {
            name: s.name.clone(),
            cell: remap(s.cell, min_high),
            anchor: s.anchor,
            axis: s.axis,
        })
        .collect();
    let seats_low: Vec<Seat> = old
        .seats
        .iter()
        .filter(|seat| low_side(seat.cell))
        .map(|seat| Seat {
            name: seat.name.clone(),
            cell: remap(seat.cell, min_low),
            anchor: seat.anchor,
            exit: seat.exit,
            joint: 0,
            links: Vec::new(),
            speed: seat.speed,
        })
        .collect();
    let seats_high: Vec<Seat> = old
        .seats
        .iter()
        .filter(|seat| !low_side(seat.cell))
        .map(|seat| Seat {
            name: seat.name.clone(),
            cell: remap(seat.cell, min_high),
            anchor: seat.anchor,
            exit: seat.exit,
            joint: 0,
            links: Vec::new(),
            speed: seat.speed,
        })
        .collect();
    let entities_low: Vec<_> = old
        .entities
        .iter()
        .filter(|(c, _)| low_side(*c))
        .map(|(c, e)| (remap(*c, min_low), e.clone()))
        .collect();
    let entities_high: Vec<_> = old
        .entities
        .iter()
        .filter(|(c, _)| !low_side(*c))
        .map(|(c, e)| (remap(*c, min_high), e.clone()))
        .collect();
    let ticks_low: Vec<_> = old
        .ticks
        .iter()
        .filter(|(c, _)| low_side(*c))
        .map(|(c, t)| (remap(*c, min_low), *t))
        .collect();
    let ticks_high: Vec<_> = old
        .ticks
        .iter()
        .filter(|(c, _)| !low_side(*c))
        .map(|(c, t)| (remap(*c, min_high), *t))
        .collect();
    let v = world.voxel;
    let pivot_low = [0, 1, 2].map(|a| old.pivot[a] - min_low[a] as f32 * v);
    let pivot_high = [0, 1, 2].map(|a| old.pivot[a] - min_high[a] as f32 * v);
    let new_id = next_id(world.next_assembly)?;
    let new_label = if label.trim().is_empty() {
        if old.label.is_empty() {
            String::new()
        } else {
            let mut text = format!("{} 2", old.label);
            if text.len() > 64 {
                text.truncate(text.floor_char_boundary(64));
            }
            text
        }
    } else {
        label.trim().to_string()
    };
    let pose_after = old
        .tank
        .as_ref()
        .map(|_| old.solver_tick)
        .or(old.pose_after);
    let mut low = Assembly {
        id,
        label: old.label.clone(),
        grid: grid_low.snapshot(),
        position: old.position,
        rotation: old.rotation,
        velocity: old.velocity,
        angular_velocity: old.angular_velocity,
        pivot: pivot_low,
        entities: entities_low,
        ticks: ticks_low,
        authority: old.authority,
        incarnation: next_id(old.incarnation)? + 1,
        shape_revision: next_id(old.shape_revision)? + 1,
        sockets: sockets_low,
        seats: seats_low,
        tank: old
            .tank
            .as_ref()
            .filter(|t| low_side(t.spec.cell))
            .map(|t| t.partition(min_low)),
        pose_after,
        trip: None,
        moved: false,
        solver_tick: 0,
    };
    let mut high = Assembly {
        id: new_id,
        label: new_label,
        grid: grid_high.snapshot(),
        position: old.position,
        rotation: old.rotation,
        velocity: old.velocity,
        angular_velocity: old.angular_velocity,
        pivot: pivot_high,
        entities: entities_high,
        ticks: ticks_high,
        authority: old.authority,
        incarnation: 1,
        shape_revision: 1,
        sockets: sockets_high,
        seats: seats_high,
        tank: old
            .tank
            .as_ref()
            .filter(|t| !low_side(t.spec.cell))
            .map(|t| t.partition(min_high)),
        pose_after,
        trip: None,
        moved: false,
        solver_tick: 0,
    };
    if old.authority == Authority::Dynamic {
        let old_com = old.moving_mass(world, &source)?.1.unwrap_or([0.; 3]);
        for (child, grid) in [(&mut low, &grid_low), (&mut high, &grid_high)] {
            let (mass, center) = child.moving_mass(world, grid)?;
            if old.tank.is_some() && (mass < 0.001 || center.is_none()) {
                return Err(Error::bad_argument(
                    "Tank split would change mass: leave at least one gram of shell in each piece",
                ));
            }
            let center = center.unwrap_or(old_com);
            let delta = [0, 1, 2].map(|i| center[i] - old_com[i]);
            // Mass centres are local. The solver reports world angular velocity.
            let spin = cross(old.angular_velocity, rotate(old.rotation, delta));
            child.velocity = [0, 1, 2].map(|i| old.velocity[i] + spin[i]);
        }
    }
    // The old mesh names stay for the low piece, but its body is replaced so
    // the solver accepts the new field. Both meshes are validated before any
    // world membership or joint changes.
    let mut meshes = vec![low.mesh_from(world, &grid_low)?];
    low.material_effect(world, &mut meshes)?;
    meshes.push(high.mesh_from(world, &grid_high)?);
    high.material_effect(world, &mut meshes)?;
    let removed_joints: Vec<(u64, String)> = world
        .joints
        .values()
        .filter(|joint| joint.a == id || joint.b == id)
        .map(|joint| (joint.id, joint.name.clone()))
        .collect();
    let ejected = world.pilot.as_ref().is_some_and(|active| {
        active.assembly == id
            || removed_joints
                .iter()
                .any(|(joint, _)| active.drives(*joint))
    });
    let mut effects = if ejected {
        crate::pilot::revoke(world)
    } else {
        Vec::new()
    };
    for (joint_id, joint_name) in &removed_joints {
        detach(world, *joint_id);
        effects.push(json!({"effect":"remove_mesh_joint","name":joint_name}));
    }
    let axis_name = ["x", "y", "z"][axis];
    let low_count = low_cells.len();
    let high_count = high_cells.len();
    world.tank_save_due |= old.tank.is_some();
    world.assemblies.insert(id, low);
    world.assemblies.insert(new_id, high);
    world.next_assembly = new_id + 1;
    effects.extend(meshes);
    effects.push(json!({"effect":"event","name":"split","args":[id,new_id,axis_name,plane]}));
    Ok(json!({
        "id": id,
        "new_id": new_id,
        "low": id,
        "high": new_id,
        "axis": axis_name,
        "at": plane,
        "label": world.assemblies.get(&new_id).map(|a| a.label.clone()).unwrap_or_default(),
        "cells": [low_count, high_count],
        "sockets": [
            world.assemblies.get(&id).map_or(0, |a| a.sockets.len()),
            world.assemblies.get(&new_id).map_or(0, |a| a.sockets.len()),
        ],
        "seats": [
            world.assemblies.get(&id).map_or(0, |a| a.seats.len()),
            world.assemblies.get(&new_id).map_or(0, |a| a.seats.len()),
        ],
        "ejected": ejected,
        "removed_joints": removed_joints
            .iter()
            .map(|(id, name)| json!({"id":id,"name":name}))
            .collect::<Vec<_>>(),
        "effects": effects,
    }))
}

pub fn list(world: &World) -> Value {
    json!({"assemblies":world.assemblies.values().map(|a| a.summary(world)).collect::<Vec<_>>(),
        "value":world.assemblies.len()})
}

/// Checks assemblies read from a save against this world's limits.
pub fn decode(world: &World, value: &Value) -> Result<BTreeMap<u64, Assembly>, Error> {
    decode_members(world, value, true, &world.registry)
}

pub(crate) fn decode_members(
    world: &World,
    value: &Value,
    check_mesh: bool,
    layouts: &crate::registry::Registry,
) -> Result<BTreeMap<u64, Assembly>, Error> {
    let list: Vec<Assembly> =
        crate::serde_json_from(value.get("assemblies").cloned().unwrap_or(json!([])))
            .map_err(Error::new)?;
    if list.len()
        > if world.settings.packed_terrain {
            BODY_LIMIT
        } else {
            MAX_ASSEMBLIES
        }
    {
        return Err(Error::new("voxel checkpoint holds too many assemblies"));
    }
    let mut table = BTreeMap::new();
    let mut owners = BTreeSet::new();
    for assembly in list {
        if assembly.grid.generator.is_some()
            || assembly.grid.min != [0; 3]
            || !assembly.grid.sources.is_empty()
            || assembly.grid.next_source != 1
            || assembly.label.len() > 64
            || !(1..MAX_ID).contains(&assembly.id)
            || table.contains_key(&assembly.id)
            || assembly.grid.size.iter().any(|s| *s > 128)
            || (assembly.rotation.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() > 0.001
            || assembly
                .position
                .iter()
                .chain(&assembly.rotation)
                .chain(&assembly.velocity)
                .chain(&assembly.angular_velocity)
                .chain(&assembly.pivot)
                .any(|v| !v.is_finite())
        {
            return Err(Error::new(
                "Invalid assembly: restore its local grid, ID and pose",
            ));
        }
        let grid = assembly.restore(world)?;
        if let Some(tank) = &assembly.tank {
            if !owners.insert(tank.spec.owner.clone()) {
                return Err(Error::new(
                    "Duplicate tank supply: restore one carrier per owner",
                ));
            }
            tank.check(world, &assembly, &grid)?;
        }
        if !(1..=world.settings.max_fragment_cells as u64).contains(&grid.solid_count())
            || grid
                .solid_cells()
                .into_iter()
                .any(|(_, material)| is_fluid(world, material))
        {
            return Err(Error::new(
                "Invalid assembly blocks: restore a nonempty structure within the cell budget",
            ));
        }
        let mut seen = BTreeSet::new();
        if assembly.entities.len() > crate::entities::MAX_ENTITIES {
            return Err(Error::new(
                "Too many assembly entities: restore a smaller structure",
            ));
        }
        for (cell, entity) in &assembly.entities {
            if !seen.insert(*cell) {
                return Err(Error::new(
                    "Duplicate assembly entity: keep one inventory per cell",
                ));
            }
            entity.check(layouts, &grid, *cell).map_err(Error::new)?;
        }
        seen.clear();
        for &(cell, left) in &assembly.ticks {
            if !seen.insert(cell) || grid.get(cell) == 0 || left > u64::from(u32::MAX) {
                return Err(Error::new(
                    "Invalid assembly ticks: use one delay per occupied local cell",
                ));
            }
        }
        if let Some(trip) = assembly.trip {
            trip.check(&assembly)?;
        }
        let mut assembly = assembly;
        assembly.rotation = normalized(assembly.rotation);
        if !(1..=MAX_ID).contains(&assembly.incarnation)
            || !(1..=MAX_ID).contains(&assembly.shape_revision)
        {
            return Err(Error::new("invalid checkpoint assembly identity"));
        }
        let mut names = BTreeSet::new();
        for socket in &assembly.sockets {
            if crate::pilot::check_name(&socket.name, "socket").is_err()
                || (socket.axis.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() > 0.001
                || !names.insert(socket.name.clone())
                || socket.cell.iter().any(|c| *c < 0)
                || socket
                    .anchor
                    .iter()
                    .chain(&socket.axis)
                    .any(|v| !v.is_finite())
                || !grid.contains(socket.cell)
                || !grid.stops(socket.cell)
            {
                return Err(Error::new("invalid checkpoint assembly socket"));
            }
        }
        let mut seat_names = BTreeSet::new();
        for seat in &assembly.seats {
            if crate::pilot::check_name(&seat.name, "seat").is_err()
                || !seat_names.insert(seat.name.clone())
                || seat.cell.iter().any(|c| *c < 0)
                || seat.anchor.iter().chain(&seat.exit).any(|v| !v.is_finite())
                || !seat.speed.is_finite()
                || seat.speed <= 0.0
                || seat.speed > 720.0
                || !grid.contains(seat.cell)
                || !grid.stops(seat.cell)
            {
                return Err(Error::new("invalid checkpoint assembly seat"));
            }
        }
        if check_mesh {
            assembly.mesh_from(world, &grid)?;
        }
        table.insert(assembly.id, assembly);
    }
    Ok(table)
}

pub fn decode_joints(
    assemblies: &BTreeMap<u64, Assembly>,
    value: &Value,
) -> Result<(BTreeMap<u64, AssemblyJoint>, u64), Error> {
    let list: Vec<AssemblyJoint> =
        crate::serde_json_from(value.get("joints").cloned().unwrap_or(json!([])))
            .map_err(Error::new)?;
    let mut table = BTreeMap::new();
    let mut names = BTreeSet::new();
    for joint in list {
        let a = assemblies.get(&joint.a);
        let b = assemblies.get(&joint.b);
        let valid = (1..MAX_ID).contains(&joint.id)
            && !joint.name.trim().is_empty()
            && joint.name.len() <= 128
            && names.insert(joint.name.clone())
            && !table.contains_key(&joint.id)
            && joint.a != joint.b
            && joint.motor.target.is_finite()
            && joint.motor.max_force.is_finite()
            && joint.motor.max_force >= 0.0
            && joint.motor.stiffness.is_finite()
            && joint.motor.stiffness >= 0.0
            && joint.motor.damping.is_finite()
            && joint.motor.damping >= 0.0
            && joint.limit_min.is_finite()
            && joint.limit_max.is_finite()
            && (!joint.limit_enabled
                || (joint.limit_min <= joint.limit_max
                    && (joint.kind == JointKind::Slider
                        || (joint.limit_min >= -180.0 && joint.limit_max <= 180.0))))
            && a.is_some_and(|a| a.socket(&joint.socket_a).is_some())
            && b.is_some_and(|b| b.socket(&joint.socket_b).is_some())
            && (joint.motor.mode == JointMotorMode::Off || joint.kind != JointKind::Fixed);
        if !valid {
            return Err(Error::new("invalid checkpoint assembly joint"));
        }
        table.insert(joint.id, joint);
    }
    for assembly in assemblies.values() {
        for seat in &assembly.seats {
            if !seat.connected(assembly.id, &table) {
                return Err(Error::new("invalid checkpoint assembly joint"));
            }
        }
    }
    let next = table.keys().next_back().copied().unwrap_or(0) + 1;
    Ok((table, next))
}

impl World {
    /// Swaps in assemblies from a save, with the mesh changes that takes.
    pub fn replace_assemblies(
        &mut self,
        assemblies: BTreeMap<u64, Assembly>,
    ) -> Result<Vec<Value>, Error> {
        material::can_save(self)?;
        let mut effects = crate::pilot::revoke(self);
        effects.extend(
            self.assemblies
                .keys()
                .map(|id| json!({"effect":"remove_mesh","name":name(*id)})),
        );
        for assembly in assemblies.values() {
            effects.push(assembly.mesh(self)?);
            assembly.material_effect(self, &mut effects)?;
        }
        self.next_assembly = assemblies.keys().next_back().copied().unwrap_or(0) + 1;
        self.tank_save_due = false;
        self.assemblies = assemblies;
        Ok(effects)
    }

    /// Swaps in joint definitions from a save and tells the host to rebuild
    /// the old ones.
    pub(crate) fn replace_joints(
        &mut self,
        joints: BTreeMap<u64, AssemblyJoint>,
        next_joint: u64,
    ) -> Result<Vec<Value>, Error> {
        let mut effects: Vec<_> = self
            .joints
            .values()
            .map(|joint| json!({"effect":"remove_mesh_joint","name":joint.name}))
            .collect();
        for joint in joints.values() {
            effects.push(joint_effect(self, joint)?);
        }
        self.joints = joints;
        self.next_joint = next_joint.max(1);
        self.joint_status.clear();
        Ok(effects)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarter_turns_of_cells_match_quarter_turns_of_points() {
        let q = yaw_rotation(std::f32::consts::FRAC_PI_2);
        let p = rotate(q, [2.0, 1.0, 3.0]);
        let c = turn_cell([2, 1, 3], 1);
        assert!(
            (0..3).all(|a| (p[a] - c[a] as f32).abs() < 1e-5),
            "{p:?} {c:?}"
        );
        assert_eq!(turn_cell([2, 1, 3], 4), [2, 1, 3]);
        assert_eq!(turn_cell([2, 1, 3], -1), turn_cell([2, 1, 3], 3));
    }

    #[test]
    fn yaw_reads_back_from_a_rotation() {
        for degrees in [-170.0f32, -90.0, 0.0, 30.0, 90.0, 179.0] {
            let (yaw, lean) = yaw_and_lean(yaw_rotation(degrees.to_radians()));
            assert!((yaw.to_degrees() - degrees).abs() < 1e-3, "{degrees}");
            assert!(lean.abs() < 1e-3);
        }
    }
}
