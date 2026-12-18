//! Browser brushes, live map sensors, regions and merged solids.
use std::sync::Arc;

use blockloom_core::{
    material::Tilemap,
    scene::Placement,
    tilemap::{
        AutotileSet, LevelSense, RegionKind, RoomSense, TileBrush, TilemapSense, region_touching,
    },
    vm::{Effect, Event, Vm},
};
use rapier3d::glamx::Quat;
use serde::Deserialize;
use wasm_bindgen::prelude::*;

use super::{Actor, ActorComponent, Motion, Project, Scene, Visual};

const ERROR: &str = "Invalid tilemap: check the sheet, map size and brush coordinates";

fn bounded(map: &Tilemap) -> bool {
    (1..=256).contains(&map.width)
        && (1..=256).contains(&map.height)
        && map.tiles.len() == (map.width * map.height) as usize
        && map.tiles.len() <= 4096
        && matches!(
            map.sheet_columns.checked_mul(map.sheet_rows),
            Some(1..=1024)
        )
        && map.tile_size.iter().all(|v| v.is_finite() && *v >= 1.)
        && map.passable.len() <= 1024
        && map.regions.len() <= 1024
        && map.animations.len() <= 1024
        && map.autotiles.len() <= 16
        && map.autotiles.iter().all(|set| set.rules.len() <= 47)
}

pub(super) fn valid(scene: &Scene) -> bool {
    let mut total = 0;
    scene.actors.iter().all(|a| match a.visual() {
        Some(Visual::Tilemap { tilemap }) => {
            total += tilemap.tiles.len();
            total <= 4096 && bounded(tilemap)
        }
        _ => true,
    })
}

#[derive(Deserialize)]
struct Stroke {
    from: (i32, i32),
    to: (i32, i32),
    #[serde(flatten)]
    brush: TileBrush,
}

#[wasm_bindgen]
pub fn tile_strip(mode: &str, first: i32) -> Result<String, JsValue> {
    if !(0..1024).contains(&first) {
        return Err(ERROR.into());
    }
    let name = format!("{mode} {}", first + 1);
    let set = match mode {
        "Edge" => AutotileSet::edge_strip(&name, first),
        "Blob" => AutotileSet::blob_strip(&name, first),
        _ => return Err(ERROR.into()),
    };
    serde_json::to_string(&set).map_err(|_| ERROR.into())
}

#[wasm_bindgen]
pub fn apply_tile_brush(source: &str, stroke: &str) -> Result<String, JsValue> {
    if source.len() > 2 * 1024 * 1024 || stroke.len() > 8192 {
        return Err(ERROR.into());
    }
    let mut map: Tilemap = serde_json::from_str(source).map_err(|_| ERROR)?;
    let Stroke { from, to, brush } = serde_json::from_str(stroke).map_err(|_| ERROR)?;
    // Bound the stroke before native line/rectangle expansion, even off the grid.
    if !bounded(&map)
        || [from.0, from.1, to.0, to.1]
            .iter()
            .any(|v| !(-16..=271).contains(v))
        || brush
            .tiles
            .iter()
            .any(|&n| n < -1 || n >= (map.sheet_columns * map.sheet_rows) as i32)
    {
        return Err(ERROR.into());
    }
    map.normalize();
    map.apply_brush(&brush, from, to);
    serde_json::to_string(&map).map_err(|_| ERROR.into())
}

pub(super) fn collider(
    map: &Tilemap,
    scale: [f32; 3],
) -> Option<rapier3d::prelude::ColliderBuilder> {
    use rapier3d::prelude::{ColliderBuilder, Pose, SharedShape};
    let [x, y, z] = scale.map(|v| v.abs().clamp(0.0001, 1e5));
    // As on desktop, a plane is 0.2 units thick along its local Z axis.
    let parts: Vec<_> = map
        .solid_rects()
        .into_iter()
        .map(|rect| {
            (
                Pose::translation(rect.center[0] * x, rect.center[1] * y, 0.),
                SharedShape::cuboid(rect.half[0] * x, rect.half[1] * y, 0.1 * z),
            )
        })
        .collect();
    (!parts.is_empty()).then(|| ColliderBuilder::compound(parts))
}

struct Layer {
    index: usize,
    sense: TilemapSense,
    dirty: bool,
}

impl Layer {
    fn place(&mut self, p: Placement) {
        self.sense.center = p.position;
        self.sense.rotation = if self.sense.flat {
            Quat::from_rotation_z(p.rotation[2].to_radians())
        } else {
            super::physics::rotation(p.rotation)
        }
        .to_array();
        self.sense.scale = p.scale3();
    }
}

#[derive(Default)]
pub(super) struct Maps {
    layers: Vec<Layer>,
    flat: bool,
    rooms: Vec<usize>,
    occupants: Vec<(usize, Option<String>)>,
    initialized: bool,
}

impl Maps {
    pub fn new(project: &Project) -> Self {
        let mut maps = Self {
            flat: !project.world.mode.is_3d(),
            ..Self::default()
        };
        for (index, actor) in project.actors.iter().enumerate() {
            if actor.components.room().is_some() {
                maps.rooms.push(index);
            } else {
                maps.occupants.push((index, None));
            }
            let Some(Visual::Tilemap { tilemap }) = actor.visual() else {
                continue;
            };
            let mut layer = Layer {
                index,
                sense: TilemapSense {
                    id: actor.id.clone(),
                    name: actor.name.clone(),
                    center: [0.; 3],
                    scale: [1.; 3],
                    rotation: Quat::IDENTITY.to_array(),
                    flat: !project.world.mode.is_3d(),
                    map: Arc::new(tilemap.clone()),
                },
                dirty: false,
            };
            layer.place(actor.placement());
            maps.layers.push(layer);
        }
        maps.rooms.sort_by_key(|&i| &project.actors[i].id);
        maps.occupants.sort_by_key(|(i, _)| &project.actors[*i].id);
        maps
    }

    /// The actor at `index` came or went mid-run. `alive` is false for the
    /// empty slot a deleted actor leaves, which is no room and no occupant.
    pub fn replace(&mut self, actors: &[Actor], index: usize, alive: bool) {
        self.rooms.retain(|&i| i != index);
        self.occupants.retain(|&(i, _)| i != index);
        self.layers.retain(|layer| layer.index != index);
        if !alive {
            return;
        }
        let actor = &actors[index];
        if actor.components.room().is_some() {
            self.rooms.push(index);
            self.rooms.sort_by_key(|&i| &actors[i].id);
        } else {
            self.occupants.push((index, None));
            self.occupants.sort_by_key(|(i, _)| &actors[*i].id);
        }
        if let Some(Visual::Tilemap { tilemap }) = actor.visual() {
            let mut layer = Layer {
                index,
                sense: TilemapSense {
                    id: actor.id.clone(),
                    name: actor.name.clone(),
                    center: [0.; 3],
                    scale: [1.; 3],
                    rotation: Quat::IDENTITY.to_array(),
                    flat: self.flat,
                    map: Arc::new(tilemap.clone()),
                },
                dirty: false,
            };
            layer.place(actor.placement());
            self.layers.push(layer);
        }
    }

    pub fn publish(&mut self, actors: &[Actor], level: &mut LevelSense, vm: &mut Vm) {
        for layer in &mut self.layers {
            layer.place(actors[layer.index].placement());
            level.tilemaps.push(layer.sense.clone());
        }
        level.tilemaps.sort_by(|a, b| a.id.cmp(&b.id));
        if self.rooms.is_empty() {
            return;
        }
        for &index in &self.rooms {
            let actor = &actors[index];
            let p = actor.placement();
            let room = actor.components.room().unwrap();
            level.rooms.push(RoomSense {
                id: actor.id.clone(),
                name: actor.name.clone(),
                bounds: room.bounds(p.position, p.scale3(), self.flat),
            });
        }
        if vm.is_paused() {
            return;
        }
        for (index, last) in &mut self.occupants {
            let actor = &actors[*index];
            let current = level.room_at(actor.placement().position);
            if current.map(|room| &room.id) == last.as_ref() {
                continue;
            }
            *last = current.map(|room| room.id.clone());
            if self.initialized
                && let Some(r) = current
            {
                let name = r.name.clone();
                level.entered.insert(actor.id.clone(), name.clone());
                if vm.pending_events().len() < 128 {
                    vm.fire(Event::EnteredRoom {
                        actor: actor.id.clone(),
                        room: name,
                    });
                }
            }
        }
        self.initialized = true;
    }

    pub fn paint(&mut self, actors: &[Actor], vm: &Vm, effect: &Effect) {
        let Effect::PaintTile {
            actor,
            map,
            tile,
            x,
            y,
            z,
        } = effect
        else {
            return;
        };
        let explicit = if !map.is_empty() {
            let Some(id) = vm.actor_for(actor, map) else {
                return;
            };
            Some(id)
        } else {
            self.layers
                .iter()
                .any(|l| l.sense.id == *actor)
                .then(|| actor.clone())
        };
        for layer in &mut self.layers {
            if explicit.as_ref().is_some_and(|id| *id != layer.sense.id) {
                continue;
            }
            layer.place(actors[layer.index].placement());
            let Some((cx, cy)) = layer.sense.cell_at([*x, *y, *z]) else {
                continue;
            };
            let live = &mut layer.sense.map;
            if *tile < -1
                || *tile >= (live.sheet_columns * live.sheet_rows) as i32
                || live.tile_at(cx, cy) == Some(*tile)
            {
                return;
            }
            let live = Arc::make_mut(live);
            live.set_tile(cx, cy, *tile);
            if !live.autotiles.is_empty() {
                live.retile(&[(cx as i32, cy as i32)]);
            }
            layer.dirty = true;
            return;
        }
    }

    // Rebuild only once after a batch of PaintTile effects. The document's
    // authored map stays in the host and is restored on Stop or scene reentry.
    pub fn refresh(&mut self, actors: &mut [Actor]) -> Vec<usize> {
        let mut changed = Vec::new();
        for layer in &mut self.layers {
            let a = &mut actors[layer.index];
            layer.place(a.placement());
            if layer.dirty {
                layer.dirty = false;
                if let Some(ActorComponent::Look {
                    visual: Visual::Tilemap { tilemap },
                }) = a.components.get_mut("Look")
                {
                    tilemap.tiles.copy_from_slice(&layer.sense.map.tiles);
                    changed.push(layer.index);
                }
            }
        }
        changed
    }

    pub fn region(&self, p: &mut Placement, half: [f32; 3], state: &mut Motion, dt: f32) -> f32 {
        if self.layers.is_empty() {
            return 1.;
        }
        let regions = self
            .layers
            .iter()
            .map(|l| &l.sense)
            .filter(|s| !s.map.regions.is_empty());
        let [x, y, z] = p.position;
        let flat = self.layers[0].sense.flat;
        let rotation = if flat {
            Quat::from_rotation_z(p.rotation[2].to_radians())
        } else {
            super::physics::rotation(p.rotation)
        };
        use rapier3d::math::Vector;
        let extent = (rotation * Vector::X).abs() * half[0]
            + (rotation * Vector::Y).abs() * half[1]
            + (rotation * Vector::Z).abs() * half[2];
        let [hx, hy, hz] = (extent * 0.98).to_array();
        let Some(hit) = region_touching(
            regions.clone(),
            [x - hx, y - hy, z - hz],
            [x + hx, y + hy, z + hz],
        ) else {
            return 1.;
        };
        match hit.kind {
            RegionKind::Spawn | RegionKind::Checkpoint => {
                state.checkpoint = Some(hit.at(p.position))
            }
            RegionKind::Kill => {
                let spawn = || {
                    regions.clone().find_map(|sense| {
                        let (x, y) = sense.map.first_region_cell(RegionKind::Spawn)?;
                        Some(sense.beside(sense.map.cell_center_local(x, y), p.position))
                    })
                };
                p.position = state.checkpoint.or_else(spawn).unwrap_or(state.start);
                if flat {
                    p.position[2] = z;
                }
                state.walk = [None; 3];
                state.velocity = [0.; 3];
                state.glide = None;
                return 0.;
            }
            RegionKind::Water => {
                for v in &mut state.velocity {
                    *v *= (1. - 2. * dt).clamp(0., 1.);
                }
                return 0.3;
            }
            RegionKind::Ladder => {
                state.velocity[1] *= (1. - 6. * dt).clamp(0., 1.);
                return 0.;
            }
        }
        1.
    }
}
