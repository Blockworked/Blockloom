//! Bounded connectivity and conservative support across page borders.
use crate::{Grid, Surface, World, grid, mesher, rigid};
use blockloom_plugin_api::mesh::{ColliderKind, MeshBody, MeshMember};
use blockloom_plugin_sdk::{Error, Value, json};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

pub(crate) const ID_LIMIT: u64 = 1_000_000_000;

#[derive(Serialize, Deserialize, Clone)]
pub struct Fragment {
    pub id: u64,
    #[serde(default = "initial_revision", skip_serializing_if = "is_initial")]
    pub shape_revision: u64,
    pub grid: grid::Snapshot,
    pub origin: [f32; 3],
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    #[serde(default)]
    pub angular_velocity: [f32; 3],
}

fn initial_revision() -> u64 {
    1
}
fn is_initial(value: &u64) -> bool {
    *value == 1
}

pub fn name(id: u64) -> String {
    format!("fragment/{id}")
}

/// Flattened preview for callers with a single untextured material.
pub fn surface(world: &World, grid: &Grid) -> (mesher::Group, Option<[f32; 3]>, f32) {
    let (mass, _) = rigid::mass_and_center(world, grid, [0.; 3]);
    let Ok(surface) = rigid::surface(world, grid, [0.; 3]) else {
        return (Default::default(), None, mass);
    };
    let mut geometry = surface.geometry;
    geometry.uvs.clear();
    geometry.texture = None;
    geometry.layers.clear();
    geometry.tile_texture = false;
    let mut emission = [0.; 3];
    let mut glowing = false;
    let count = geometry.positions.len() / 3;
    for group in surface.materials {
        if let Some(rgb) = group.emission {
            glowing = true;
            for a in 0..3 {
                emission[a] += rgb[a] * group.vertices as f32 / count as f32;
            }
        }
    }
    (geometry, glowing.then_some(emission), mass)
}

impl Fragment {
    pub fn mesh(&self, world: &World) -> Result<Value, Error> {
        let grid = Grid::restore_for(self.grid.clone(), world).map_err(Error::new)?;
        let (mass, center) = rigid::mass_and_center(world, &grid, [0.; 3]);
        let compound = world.surface == Surface::Cubes
            && (grid.solid_count() != 1
                || !grid.plain_cubes()
                || grid.has_contents()
                || rigid::separate_collider(world, &grid));
        rigid::effect(
            world,
            &grid,
            name(self.id),
            self.origin,
            MeshMember {
                incarnation: 1,
                shape_revision: self.shape_revision,
                center_of_mass: center.filter(|_| world.surface == Surface::Cubes),
                grid_origin: [0.; 3],
                sockets: Default::default(),
            },
            MeshBody {
                mass: mass.max(0.001),
                velocity: self.velocity,
                angular_velocity: self.angular_velocity,
                rotation: self.rotation,
                kinematic: false,
            },
            if compound {
                ColliderKind::Compound
            } else {
                ColliderKind::ConvexHull
            },
        )
    }
}

pub fn detach(world: &mut World, a: [i32; 3], b: [i32; 3]) -> Result<Value, Error> {
    let (min, max) = (world.grid.min(), world.grid.max());
    let lo = [0, 1, 2].map(|i| a[i].min(b[i]).max(min[i]));
    let hi = [0, 1, 2].map(|i| a[i].max(b[i]).min(max[i] - 1));
    let volume: i64 = (0..3)
        .map(|i| (i64::from(hi[i]) - i64::from(lo[i]) + 1).max(0))
        .product();
    if volume > 262144 {
        return Err(Error::bad_argument(
            "fracture region holds at most 262144 cells",
        ));
    }
    let mut unseen = BTreeSet::new();
    for z in lo[2]..=hi[2] {
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                let block = world.grid.get([x, y, z]);
                if world.grid.block_stops(block) {
                    unseen.insert([x, y, z]);
                }
            }
        }
    }
    let directions = [
        [1, 0, 0],
        [-1, 0, 0],
        [0, 1, 0],
        [0, -1, 0],
        [0, 0, 1],
        [0, 0, -1],
    ];
    let mut regions = Vec::new();
    while let Some(&first) = unseen.first() {
        unseen.remove(&first);
        let mut queue = VecDeque::from([first]);
        let mut region = Vec::new();
        let mut anchored = false;
        while let Some(cell) = queue.pop_front() {
            region.push(cell);
            anchored |= cell[1] <= world.settings.anchor_y;
            for d in directions {
                let next = [0, 1, 2].map(|i| cell[i] + d[i]);
                if unseen.remove(&next) {
                    queue.push_back(next);
                } else if (0..3).any(|i| next[i] < lo[i] || next[i] > hi[i])
                    && world.grid.stops(next)
                {
                    anchored = true;
                }
            }
        }
        if !anchored {
            regions.push(region);
        }
    }
    let mut detached = Vec::new();
    let mut pending = 0;
    let mut cells = 0;
    let mut meshes = Vec::new();
    for region in regions {
        if world.fragments.len() + detached.len() >= world.settings.max_fragments
            || region.len() > world.settings.max_fragment_cells
        {
            pending += 1;
            continue;
        }
        let min = [0, 1, 2].map(|i| region.iter().map(|c| c[i]).min().unwrap());
        let max = [0, 1, 2].map(|i| region.iter().map(|c| c[i]).max().unwrap());
        if (0..3)
            .any(|i| max[i] - min[i] + 1 + i32::from(world.surface == Surface::Smooth) * 2 > 128)
        {
            pending += 1;
            continue;
        }
        if region
            .iter()
            .any(|cell| world.entities.peek(*cell).is_some())
        {
            return Err(Error::bad_argument(
                "Fragment contains inventory: lift it as an assembly to carry its contents",
            ));
        }
        let mut grid = world
            .grid
            .local_grid([0, 1, 2].map(|i| max[i] - min[i] + 1));
        // Preserve a smooth fragment's positive interpolation halo too.
        if world.surface == Surface::Smooth {
            // Use one-cell padding so the fragment retains surface positions.
            grid = world
                .grid
                .local_grid([0, 1, 2].map(|i| max[i] - min[i] + 3));
        }
        let offset = min.map(|v| v - i32::from(world.surface == Surface::Smooth));
        let region_set: BTreeSet<_> = region.iter().copied().collect();
        for &cell in &region {
            let local = [0, 1, 2].map(|i| cell[i] - offset[i]);
            grid.copy_local(local, &world.grid, cell);
            if world.surface == Surface::Smooth {
                for z in -1..=1 {
                    for y in -1..=1 {
                        for x in -1..=1 {
                            let next = [cell[0] + x, cell[1] + y, cell[2] + z];
                            if !region_set.contains(&next) && world.grid.density(next) > 0 {
                                let at = [0, 1, 2].map(|i| next[i] - offset[i]);
                                grid.set_density(at, world.grid.density(next), 0);
                            }
                        }
                    }
                }
            }
        }
        let id = world.next_fragment + detached.len() as u64;
        if id >= ID_LIMIT {
            return Err(Error::new("Fragment IDs are exhausted: use a new world"));
        }
        let fragment = Fragment {
            id,
            shape_revision: 1,
            grid: grid.snapshot(),
            origin: [0, 1, 2]
                .map(|i| world.origin[i] + (offset[i] - world.shift[i]) as f32 * world.voxel),
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0; 3],
            angular_velocity: [0.0; 3],
        };
        meshes.push(fragment.mesh(world)?);
        detached.push((fragment, region));
    }
    for ((fragment, region), mesh) in detached.into_iter().zip(meshes) {
        cells += region.len();
        let mut pages = BTreeSet::new();
        for cell in region {
            // Wait for every old source collider, including the smooth halo.
            let lo = cell.map(|v| (v - 2).div_euclid(grid::SECTION));
            let hi = cell.map(|v| (v + 1).div_euclid(grid::SECTION));
            for z in lo[2]..=hi[2] {
                for y in lo[1]..=hi[1] {
                    for x in lo[0]..=hi[0] {
                        pages.insert([x, y, z]);
                    }
                }
            }
            // Its parts left with the fragment, so none drop here.
            world.grid.take_contents(cell);
            world.grid.set(cell, 0);
            world.touch(cell, cell);
        }
        world.next_fragment = fragment.id + 1;
        world.pending_fragments.insert(fragment.id, (pages, mesh));
        world.fragments.insert(fragment.id, fragment);
    }
    let mut effects = world.flush();
    if cells > 0 {
        effects.push(json!({"effect":"nav_dirty"}));
    }
    if cells > 0 {
        effects.push(json!({"effect":"event","name":"fractured","args":[cells,world.fragments.len(),pending]}));
    }
    Ok(
        json!({"effects":effects,"detached_cells":cells,"fragments":world.fragments.len(),"pending":pending}),
    )
}

pub fn poses(world: &mut World, host: &blockloom_plugin_sdk::Host) {
    for fragment in world.fragments.values_mut() {
        if let Ok(pose) = host.call_json("world.mesh_pose", &json!({"name":name(fragment.id)})) {
            if let Ok(position) = crate::serde_json_from(pose["position"].clone()) {
                fragment.origin = position;
            }
            if let Ok(rotation) = crate::serde_json_from(pose["rotation"].clone()) {
                fragment.rotation = rotation;
            }
            if let Ok(spin) = crate::serde_json_from(pose["angular_velocity"].clone()) {
                fragment.angular_velocity = spin;
            }
            if let Ok(velocity) = crate::serde_json_from(pose["velocity"].clone()) {
                fragment.velocity = velocity;
            }
        }
    }
}

pub fn edit(
    world: &mut World,
    id: u64,
    change: impl FnOnce(&mut World) -> Result<u64, Error>,
) -> Result<Value, Error> {
    let mut fragment = world
        .fragments
        .get(&id)
        .ok_or_else(|| Error::bad_argument("unknown voxel fragment"))?
        .clone();
    let mut settings = world.settings.clone();
    settings.size = fragment.grid.size.map(f64::from);
    settings.streamed = false;
    settings.min_cell = [0.; 3];
    settings.preset = "empty".into();
    settings.gpu_meshing = false;
    let mut local = World::new(&settings).map_err(Error::new)?;
    local.grid = Grid::restore_for(fragment.grid.clone(), world).map_err(Error::new)?;
    local.attach_blocks();
    let changed = change(&mut local)?;
    if !local.grid.take_spilled().is_empty() {
        return Err(Error::bad_argument(
            "This change would spill held water: keep the pocket or scoop it before detaching",
        ));
    }
    if local.grid.solid_count() > world.settings.max_fragment_cells as u64 {
        return Err(Error::bad_argument("fragment cell budget exceeded"));
    }
    let mut effects = Vec::new();
    // Parts whose host was edited away fall out where that cell is now.
    for (cell, part) in local.grid.take_dropped() {
        let centre = rotate(
            fragment.rotation,
            cell.map(|c| (c as f32 + 0.5) * world.voxel),
        );
        let at: [f32; 3] = [0, 1, 2].map(|i| fragment.origin[i] + centre[i]);
        let block = world.registry.get(part.block).map_or_else(
            || part.block.to_string(),
            |d| crate::registry::state_name(&d.type_name, &d.state),
        );
        effects.push(json!({"effect":"event","name":"fragment_part_dropped",
            "args":[block, id, at[0], at[1], at[2], part.id]}));
    }
    if changed > 0 {
        if local.grid.solid_count() == 0 {
            world.fragments.remove(&id);
            world.pending_fragments.remove(&id);
            effects.push(json!({"effect":"remove_mesh","name":name(id)}));
        } else {
            fragment.grid = local.grid.snapshot();
            if fragment.shape_revision >= crate::assembly::MAX_ID {
                return Err(Error::bad_argument(
                    "Fragment revisions exhausted: replace the fragment",
                ));
            }
            fragment.shape_revision += 1;
            let mesh = fragment.mesh(world)?;
            if let Some((_, queued)) = world.pending_fragments.get_mut(&id) {
                *queued = mesh;
            } else {
                effects.push(mesh);
            }
            world.fragments.insert(id, fragment);
        }
    }
    Ok(json!({"changed":changed,"effects":effects}))
}

pub fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let axis = [q[0], q[1], q[2]];
    let t = cross(axis, v).map(|v| v * 2.0);
    let c = cross(axis, t);
    [0, 1, 2].map(|i| v[i] + q[3] * t[i] + c[i])
}

pub fn cast(
    world: &World,
    id: u64,
    origin: [f64; 3],
    direction: [f64; 3],
    reach: f64,
) -> Result<Value, Error> {
    let fragment = world
        .fragments
        .get(&id)
        .ok_or_else(|| Error::bad_argument("unknown voxel fragment"))?;
    let q = fragment.rotation;
    let inverse = [-q[0], -q[1], -q[2], q[3]];
    let origin = rotate(
        inverse,
        [0, 1, 2].map(|i| origin[i] as f32 - fragment.origin[i]),
    )
    .map(|v| v / world.voxel);
    let direction = rotate(inverse, direction.map(|v| v as f32));
    let grid = Grid::restore_for(fragment.grid.clone(), world).map_err(Error::new)?;
    let hit = if world.surface == Surface::Smooth {
        crate::ray::cast_smooth(
            &grid,
            origin,
            direction,
            (reach / world.voxel as f64) as f32,
        )
    } else {
        crate::ray::cast(
            &grid,
            origin,
            direction,
            (reach / world.voxel as f64) as f32,
        )
    };
    Ok(hit.map_or(json!({"hit":false,"value":-1}),|hit|json!({"hit":true,"cell":hit.cell,"before":hit.before(),"material":grid.get(hit.cell),"normal":rotate(q,hit.normal.map(|v|v as f32)),"distance":crate::round(hit.distance*world.voxel),"value":crate::round(hit.distance*world.voxel)})))
}
