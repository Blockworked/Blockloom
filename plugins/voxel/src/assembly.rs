//! Assemblies: a piece of the world lifted into its own small grid and moved
//! as one kinematic body, like a ferry. Riders stand on its exact surface,
//! edits and rays work in its local cells, block entities ride along, and
//! docking writes it back into the main grid at the nearest quarter turn.
use crate::entities::BlockEntity;
use crate::fracture::{rotate, surface};
use crate::{Grid, Surface, World, grid, serde_value};
use blockloom_plugin_api::mesh::{ColliderKind, MeshBody, MeshData};
use blockloom_plugin_sdk::{Error, Value, json};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The most assemblies one world moves at once.
pub const MAX_ASSEMBLIES: usize = 16;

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
    /// The point it turns about, in metres from its grid's low corner.
    pub pivot: [f32; 3],
    /// Block entities by local cell.
    #[serde(default)]
    pub entities: Vec<([i32; 3], BlockEntity)>,
    /// Ticks scheduled in its cells, as (local cell, steps left).
    #[serde(default)]
    pub ticks: Vec<([i32; 3], u64)>,
    /// A pose the world has not heard yet.
    #[serde(skip)]
    pub moved: bool,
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
fn turn_cell(d: [i32; 3], quarters: i32) -> [i32; 3] {
    let mut d = d;
    for _ in 0..quarters.rem_euclid(4) {
        d = [d[2], d[1], -d[0]];
    }
    d
}

fn is_fluid(world: &World, block: grid::Block) -> bool {
    world.registry.get(block).is_some_and(|d| d.fluid.is_some())
}

fn open(world: &World, block: grid::Block) -> bool {
    block == 0 || world.registry.get(block).is_some_and(|d| d.replaceable)
}

impl Assembly {
    fn restore(&self, world: &World) -> Result<Grid, Error> {
        Grid::restore(self.grid.clone(), world.palette.len()).map_err(Error::new)
    }

    fn cells(&self, world: &World) -> u64 {
        self.restore(world).map_or(0, |g| g.solid_count())
    }

    pub fn mesh(&self, world: &World) -> Result<Value, Error> {
        let grid = self.restore(world)?;
        let (mut merged, emission, mass) = surface(world, &grid);
        for p in merged.positions.as_chunks_mut::<3>().0 {
            for a in 0..3 {
                p[a] -= self.pivot[a];
            }
        }
        let data = MeshData {
            name: name(self.id),
            positions: merged.positions,
            normals: merged.normals,
            colors: merged.colors,
            indices: merged.indices,
            origin: self.position,
            emission,
            roughness: 0.9,
            transition_ms: 0,
            collider: true,
            // Kinematic: the exact surface, so a cabin stays hollow.
            collider_kind: ColliderKind::Trimesh,
            blend: Default::default(),
            texture_layers: Vec::new(),
            layers: Vec::new(),
            gpu: None,
            uvs: Vec::new(),
            // It moves, so it sits in no cave cell.
            cull_cell: None,
            texture: None,
            body: Some(MeshBody {
                mass: mass.max(0.001),
                velocity: self.velocity,
                angular_velocity: self.angular_velocity,
                rotation: self.rotation,
                kinematic: true,
            }),
        };
        data.check().map_err(Error::new)?;
        let mut value = serde_value(&data);
        value["effect"] = json!("mesh");
        Ok(value)
    }

    fn pose(&self) -> Value {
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

    fn summary(&self, world: &World) -> Value {
        let (yaw, _) = yaw_and_lean(self.rotation);
        json!({"id":self.id,"label":self.label,"position":self.position,"rotation":self.rotation,
            "yaw":crate::round(yaw.to_degrees()),"velocity":self.velocity,
            "turn":crate::round(self.angular_velocity[1].to_degrees()),
            "size":self.grid.size,"cells":self.cells(world),"entities":self.entities.len()})
    }
}

fn get<'a>(world: &'a World, id: u64) -> Result<&'a Assembly, Error> {
    world
        .assemblies
        .get(&id)
        .ok_or_else(|| Error::bad_argument("No assembly has that id: list them with assemblies"))
}

/// Lifts the blocks in a box (fluids stay) into a new assembly.
pub fn assemble(world: &mut World, a: [i32; 3], b: [i32; 3], label: &str) -> Result<Value, Error> {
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
    let lo = [0, 1, 2].map(|i| a[i].min(b[i]).max(0));
    let hi = [0, 1, 2].map(|i| a[i].max(b[i]).min(world.grid.size()[i] - 1));
    crate::check_edit_bounds(lo, hi).map_err(Error::bad_argument)?;
    let mut cells = Vec::new();
    for z in lo[2]..=hi[2] {
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                let block = world.grid.get([x, y, z]);
                if block != 0 && !is_fluid(world, block) {
                    cells.push([x, y, z]);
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
    let mut local = Grid::new(size);
    let mut entities = Vec::new();
    for &cell in &cells {
        let at = [0, 1, 2].map(|i| cell[i] - min[i]);
        local.set_shaped(at, world.grid.get(cell), world.grid.shape_at(cell));
        if let Some(entity) = world.entities.take_at(cell) {
            entities.push((at, entity));
        }
    }
    let ticks = world
        .ticks
        .take_in(min, max)
        .into_iter()
        .map(|(cell, left)| ([0, 1, 2].map(|i| cell[i] - min[i]), left))
        .collect();
    for &cell in &cells {
        world.grid.set(cell, 0);
    }
    world.touch(min, max);
    let v = world.voxel;
    // It turns about the middle of its floor.
    let pivot = [size[0] as f32 * v / 2.0, 0.0, size[2] as f32 * v / 2.0];
    let id = world.next_assembly.max(1);
    world.next_assembly = id + 1;
    let assembly = Assembly {
        id,
        label: label.to_string(),
        grid: local.snapshot(),
        position: [0, 1, 2].map(|i| world.origin[i] + min[i] as f32 * v + pivot[i]),
        rotation: [0.0, 0.0, 0.0, 1.0],
        velocity: [0.0; 3],
        angular_velocity: [0.0; 3],
        pivot,
        entities,
        ticks,
        moved: false,
    };
    let mesh = assembly.mesh(world)?;
    world.assemblies.insert(id, assembly);
    let mut effects = world.flush();
    effects.push(mesh);
    effects.push(json!({"effect":"nav_dirty"}));
    effects.push(json!({"effect":"event","name":"assembled","args":[id, cells.len()]}));
    Ok(json!({"id":id,"value":id,"cells":cells.len(),"effects":effects}))
}

/// Sets how it moves: metres a second and degrees a second about up.
pub fn motion(world: &mut World, id: u64, velocity: [f32; 3], turn: f32) -> Result<Value, Error> {
    get(world, id)?;
    if velocity.iter().any(|v| v.abs() > 200.0) || turn.abs() > 720.0 {
        return Err(Error::bad_argument(
            "An assembly moves at most 200 m/s and turns at most 720 degrees/s: slow it down",
        ));
    }
    let assembly = world.assemblies.get_mut(&id).unwrap();
    assembly.velocity = velocity;
    assembly.angular_velocity = [0.0, turn.to_radians(), 0.0];
    assembly.moved = true;
    Ok(json!({"effects":[]}))
}

/// Puts its pivot at a world point, turned `yaw` degrees about up.
pub fn place(world: &mut World, id: u64, at: [f32; 3], yaw: f32) -> Result<Value, Error> {
    get(world, id)?;
    let assembly = world.assemblies.get_mut(&id).unwrap();
    assembly.position = at;
    assembly.rotation = yaw_rotation(yaw.to_radians());
    assembly.moved = true;
    Ok(json!({"effects":[]}))
}

/// One fixed step: moves every assembly and tells the world where they went.
pub fn tick(world: &mut World, dt: f32) -> Vec<Value> {
    let mut effects = Vec::new();
    for assembly in world.assemblies.values_mut() {
        let spin = assembly.angular_velocity;
        if assembly.velocity.iter().chain(&spin).any(|v| *v != 0.0) {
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
fn grown(world: &World, grid: &Grid, cell: [i32; 3]) -> Result<(Grid, [i32; 3]), Error> {
    let size = grid.size();
    let shift = [0, 1, 2].map(|a| (-cell[a]).max(0));
    let new = [0, 1, 2].map(|a| (size[a] + shift[a]).max(cell[a] + shift[a] + 1));
    if new == size {
        return Ok((
            Grid::restore(grid.snapshot(), world.palette.len()).map_err(Error::new)?,
            [0; 3],
        ));
    }
    if new.iter().any(|s| *s > 128) {
        return Err(Error::bad_argument(
            "An assembly spans at most 128 blocks a side: build closer to the deck",
        ));
    }
    let mut bigger = Grid::new(new);
    for (at, block) in grid.solid_cells() {
        bigger.set_shaped(
            [0, 1, 2].map(|a| at[a] + shift[a]),
            block,
            grid.shape_at(at),
        );
    }
    Ok((bigger, shift))
}

/// Sets one local cell, growing the assembly when the cell is just outside it.
pub fn set(
    world: &mut World,
    id: u64,
    cell: [i32; 3],
    block: grid::Block,
    shape: Option<crate::Shape>,
) -> Result<Value, Error> {
    let assembly = get(world, id)?.clone();
    let old = assembly.restore(world)?;
    let inside = old.contains(cell);
    let (mut grid, shift) = if inside || block == 0 {
        if !inside {
            return Ok(json!({"changed":0,"effects":[]}));
        }
        (old, [0; 3])
    } else {
        grown(world, &old, cell)?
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
    if let Some(i) = assembly.entities.iter().position(|(c, _)| *c == cell) {
        let (_, entity) = assembly.entities.remove(i);
        effects.push(json!({"effect":"event","name":"entity_broken",
            "args":[entity.kind, cell[0], cell[1], cell[2], entity.contents()]}));
    }
    assembly.ticks.retain(|(c, _)| *c != cell);
    if grid.solid_count() == 0 {
        world.assemblies.remove(&id);
        effects.push(json!({"effect":"remove_mesh","name":name(id)}));
        return Ok(json!({"changed":1,"effects":effects,"removed":true}));
    }
    assembly.grid = grid.snapshot();
    effects.push(assembly.mesh(world)?);
    world.assemblies.insert(id, assembly);
    Ok(json!({"changed":1,"effects":effects,"cell":cell}))
}

/// Writes it back into the main grid at the nearest quarter turn, or changes
/// nothing and says what is in the way.
pub fn dock(world: &mut World, id: u64) -> Result<Value, Error> {
    let assembly = get(world, id)?.clone();
    let (yaw, lean) = yaw_and_lean(assembly.rotation);
    if lean > 10f32.to_radians() {
        return Err(Error::bad_argument(
            "This assembly leans more than 10 degrees: level it before docking",
        ));
    }
    let quarters = (yaw / std::f32::consts::FRAC_PI_2).round() as i32;
    let snapped = yaw_rotation(quarters as f32 * std::f32::consts::FRAC_PI_2);
    let grid = assembly.restore(world)?;
    let solid = grid.solid_cells();
    let Some(&(first, _)) = solid.first() else {
        return Err(Error::bad_argument(
            "This assembly is empty: nothing to dock",
        ));
    };
    let v = world.voxel;
    let centre = [0, 1, 2].map(|a| (first[a] as f32 + 0.5) * v - assembly.pivot[a]);
    let turned = rotate(snapped, centre);
    let anchor = [0, 1, 2]
        .map(|a| ((assembly.position[a] + turned[a] - world.origin[a]) / v).floor() as i32);
    let mut targets = Vec::with_capacity(solid.len());
    let mut blocked = Vec::new();
    for &(cell, block) in &solid {
        let d = turn_cell([0, 1, 2].map(|a| cell[a] - first[a]), quarters);
        let at = [0, 1, 2].map(|a| anchor[a] + d[a]);
        if !world.grid.contains(at) || !open(world, world.grid.get(at)) {
            blocked.push(at);
        }
        targets.push((cell, at, block));
    }
    if let Some(at) = blocked.first() {
        return Err(Error::bad_argument(format!(
            "{} of its blocks would land on solid blocks or outside the world, first at {} {} {}: move it clear and dock again",
            blocked.len(),
            at[0],
            at[1],
            at[2]
        )));
    }
    let mut entities: BTreeMap<_, _> = assembly.entities.into_iter().collect();
    let mut lo = [i32::MAX; 3];
    let mut hi = [i32::MIN; 3];
    let mut ticks = Vec::new();
    for (cell, at, block) in &targets {
        world
            .grid
            .set_shaped(*at, *block, grid.shape_at(*cell).yawed(quarters));
        if let Some(entity) = entities.remove(cell) {
            world.entities.put_at(*at, entity);
        }
        if let Some((_, left)) = assembly.ticks.iter().find(|(c, _)| c == cell) {
            ticks.push((*at, *left));
        }
        for a in 0..3 {
            lo[a] = lo[a].min(at[a]);
            hi[a] = hi[a].max(at[a]);
        }
    }
    world.ticks.put_back(ticks);
    world.touch(lo, hi);
    world.assemblies.remove(&id);
    let mut effects = vec![json!({"effect":"remove_mesh","name":name(id)})];
    effects.extend(world.flush());
    effects.push(json!({"effect":"nav_dirty"}));
    effects.push(json!({"effect":"event","name":"docked","args":[id, targets.len()]}));
    Ok(
        json!({"docked":targets.len(),"value":targets.len(),"yaw":quarters.rem_euclid(4) * 90,
        "min":lo,"max":hi,"effects":effects}),
    )
}

pub fn list(world: &World) -> Value {
    json!({"assemblies":world.assemblies.values().map(|a| a.summary(world)).collect::<Vec<_>>(),
        "value":world.assemblies.len()})
}

/// Checks assemblies read from a save against this world's limits.
pub fn decode(world: &World, value: &Value) -> Result<BTreeMap<u64, Assembly>, Error> {
    let list: Vec<Assembly> =
        crate::serde_json_from(value.get("assemblies").cloned().unwrap_or(json!([])))
            .map_err(Error::new)?;
    if list.len() > MAX_ASSEMBLIES {
        return Err(Error::new("voxel checkpoint holds too many assemblies"));
    }
    let mut table = BTreeMap::new();
    for assembly in list {
        let grid = assembly.restore(world)?;
        if assembly.grid.generator.is_some()
            || assembly.id == 0
            || table.contains_key(&assembly.id)
            || assembly.grid.size.iter().any(|s| *s > 128)
            || grid.solid_count() > world.settings.max_fragment_cells as u64
            || assembly
                .position
                .iter()
                .chain(&assembly.rotation)
                .chain(&assembly.velocity)
                .chain(&assembly.angular_velocity)
                .chain(&assembly.pivot)
                .any(|v| !v.is_finite())
        {
            return Err(Error::new("invalid checkpoint assembly"));
        }
        let mut assembly = assembly;
        assembly.rotation = normalized(assembly.rotation);
        table.insert(assembly.id, assembly);
    }
    Ok(table)
}

impl World {
    /// Swaps in assemblies from a save, with the mesh changes that takes.
    pub(crate) fn replace_assemblies(
        &mut self,
        assemblies: BTreeMap<u64, Assembly>,
    ) -> Result<Vec<Value>, Error> {
        let mut effects: Vec<_> = self
            .assemblies
            .keys()
            .map(|id| json!({"effect":"remove_mesh","name":name(*id)}))
            .collect();
        for assembly in assemblies.values() {
            effects.push(assembly.mesh(self)?);
        }
        self.next_assembly = assemblies.keys().next_back().copied().unwrap_or(0) + 1;
        self.assemblies = assemblies;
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
