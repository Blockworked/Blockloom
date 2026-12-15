//! Browser brushes, live map sensors, regions and 2D platform collisions.
use std::{collections::BTreeSet, sync::Arc};

use blockloom_core::{
    material::{TileRect, Tilemap},
    physics::{ContactKind, ContactPhase},
    scene::{Physics, Placement},
    tilemap::{AutotileSet, LevelSense, RegionKind, TileBrush, TilemapSense, region_touching},
    vm::{Effect, Event, Vm},
};
use rapier3d::glamx::{Quat, Vec2};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

use super::{Actor, ActorComponent, HashMap, Motion, Project, Scene, Visual};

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
            !scene.world.mode.is_3d() && total <= 4096 && bounded(tilemap)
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

struct Layer {
    index: usize,
    sense: TilemapSense,
    physics: Physics,
    solids: Vec<TileRect>,
    dirty: bool,
}

impl Layer {
    fn place(&mut self, p: Placement) {
        self.sense.center = p.position;
        self.sense.rotation = Quat::from_rotation_z(p.rotation[2].to_radians()).to_array();
        self.sense.scale = p.scale3();
    }
}

#[derive(Default)]
pub(super) struct Maps {
    layers: Vec<Layer>,
    contacts: BTreeSet<(usize, usize)>,
}

impl Maps {
    pub fn new(project: &Project) -> Self {
        let mut maps = Self::default();
        for (index, actor) in project.actors.iter().enumerate() {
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
                    flat: true,
                    map: Arc::new(tilemap.clone()),
                },
                physics: actor.physics(),
                solids: tilemap.solid_rects(),
                dirty: false,
            };
            layer.place(actor.placement());
            maps.layers.push(layer);
        }
        maps
    }

    pub fn publish(&mut self, actors: &[Actor], level: &mut LevelSense) {
        for layer in &mut self.layers {
            layer.place(actors[layer.index].placement());
            level.tilemaps.push(layer.sense.clone());
        }
        level.tilemaps.sort_by(|a, b| a.id.cmp(&b.id));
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
    pub fn refresh(&mut self, actors: &mut [Actor]) {
        for layer in &mut self.layers {
            let a = &mut actors[layer.index];
            layer.place(a.placement());
            layer.physics = a.physics();
            if layer.dirty {
                layer.dirty = false;
                layer.solids = layer.sense.map.solid_rects();
                if let Some(ActorComponent::Look {
                    visual: Visual::Tilemap { tilemap },
                }) = a.components.get_mut("Look")
                {
                    tilemap.tiles.copy_from_slice(&layer.sense.map.tiles);
                }
            }
        }
    }

    pub fn region(&self, p: &mut Placement, half: [f32; 2], state: &mut Motion, dt: f32) -> f32 {
        if self.layers.is_empty() {
            return 1.;
        }
        let regions = self
            .layers
            .iter()
            .map(|l| &l.sense)
            .filter(|s| !s.map.regions.is_empty());
        let [x, y, z] = p.position;
        let (s, c) = p.rotation[2].to_radians().sin_cos();
        let hx = 0.98 * (c.abs() * half[0] + s.abs() * half[1]);
        let hy = 0.98 * (s.abs() * half[0] + c.abs() * half[1]);
        let Some(hit) = region_touching(regions.clone(), [x - hx, y - hy, z], [x + hx, y + hy, z])
        else {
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
                p.position[2] = z;
                state.before = p.position;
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

    pub fn collide(
        &mut self,
        index: usize,
        physics: Physics,
        p: &mut Placement,
        half: [f32; 2],
        state: &mut Motion,
    ) {
        if self.layers.is_empty() {
            return;
        }
        let mut at = Vec2::new(state.before[0], state.before[1]);
        let mut delta = Vec2::new(p.position[0], p.position[1]) - at;
        let mut velocity = Vec2::new(state.velocity[0], state.velocity[1]);
        // Sweep to the first surface, then use the remaining motion to slide.
        for _ in 0..3 {
            if delta.length_squared() < 1e-12 {
                break;
            }
            let mut hit = None;
            let mut limit = 1.;
            for layer in &self.layers {
                let other = layer.physics;
                if layer.index == index
                    || other.trigger
                    || layer.solids.is_empty()
                    || !physics.sees_layer(other.layer())
                    || !other.sees_layer(physics.layer())
                {
                    continue;
                }
                let sense = &layer.sense;
                let [x, y, _] = sense.center;
                let [_, _, s, c] = sense.rotation;
                let right = Vec2::new(c * c - s * s, 2. * s * c);
                let up = right.perp();
                let scale = Vec2::new(sense.scale[0], sense.scale[1]).abs();
                let local = at - Vec2::new(x, y);
                for rect in &layer.solids {
                    let center = Vec2::from(rect.center) * scale;
                    let offset = local - right * center.x - up * center.y;
                    if let Some((t, normal)) = sweep(
                        offset,
                        delta,
                        half.into(),
                        right,
                        Vec2::from(rect.half) * scale,
                        limit,
                    ) && (!other.one_way || normal.y > 0.5)
                    {
                        hit = Some((layer.index, normal));
                        limit = t;
                    }
                }
            }
            at += delta * limit;
            let Some((other, normal)) = hit else { break };
            self.contacts.insert((index, other));
            state.grounded |= normal.y > 0.5;
            velocity -= normal * velocity.dot(normal).min(0.);
            delta = (delta - normal * delta.dot(normal)) * (1. - limit);
        }
        p.position[..2].copy_from_slice(&at.to_array());
        state.velocity[..2].copy_from_slice(&velocity.to_array());
    }

    pub fn finish(&mut self, actors: &[Actor], motion: &mut HashMap<String, Motion>, vm: &mut Vm) {
        if self.layers.is_empty() {
            return;
        }
        let mut touching = HashMap::<usize, Vec<usize>>::new();
        for (i, j) in std::mem::take(&mut self.contacts) {
            touching.entry(i).or_default().push(j);
            touching.entry(j).or_default().push(i);
        }
        for (i, a) in actors.iter().enumerate() {
            let state = motion.get_mut(&a.id).unwrap();
            let mut previous = std::mem::take(&mut state.touching);
            let mut notify = |with: &str, phase| {
                if vm.pending_events().len() < 128 {
                    vm.fire(Event::Collision {
                        actor: a.id.clone(),
                        with: with.into(),
                        phase,
                        kind: ContactKind::Collision,
                        impulse: 0.,
                        speed: 0.,
                    });
                }
            };
            for &j in touching.get(&i).into_iter().flatten() {
                let id = &actors[j].id;
                state.touching.insert(id.clone());
                notify(
                    id,
                    if previous.remove(id) {
                        ContactPhase::Stay
                    } else {
                        ContactPhase::Enter
                    },
                );
            }
            for id in previous {
                notify(&id, ContactPhase::Exit);
            }
        }
    }
}

// Continuous separating-axis test for the browser's axis-aligned player
// against a merged solid rectangle, including rotated maps.
fn sweep(
    offset: Vec2,
    delta: Vec2,
    half: Vec2,
    right: Vec2,
    tile: Vec2,
    mut leave: f32,
) -> Option<(f32, Vec2)> {
    let mut enter = f32::NEG_INFINITY;
    let mut normal = Vec2::ZERO;
    for axis in [Vec2::X, Vec2::Y, right, right.perp()] {
        let radius = axis.abs().dot(half)
            + axis.dot(right).abs() * tile.x
            + axis.dot(right.perp()).abs() * tile.y;
        let distance = offset.dot(axis);
        let travel = delta.dot(axis);
        if travel.abs() < 1e-6 {
            if distance.abs() >= radius - 0.0001 {
                return None;
            }
            continue;
        }
        let near = (-radius * travel.signum() - distance) / travel;
        let far = (radius * travel.signum() - distance) / travel;
        if near > enter {
            enter = near;
            normal = -travel.signum() * axis;
        }
        leave = leave.min(far);
        if enter > leave || leave < 0. {
            return None;
        }
    }
    (enter.is_finite() && enter * delta.dot(normal).abs() >= -0.001)
        .then_some((enter.max(0.), normal))
}
