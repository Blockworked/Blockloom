//! A generator's land as it stands in a scene, read back out of the actors
//! and files it is made of: its ground, what covers it, the water over it and
//! everything standing on it. A picture is drawn from it, an example of the
//! land is taken from it, and it can be walked, by the search characters
//! find their way with.
//!
//! A solid is seen from above: its highest ground, with one more look at the
//! meshes themselves in [`Skin`] for what lies under that.
//!
//! Everything here is in metres from the generator's own actor.

use super::actors::footprint;
use super::skin::Skin;
use super::solid::Room as Box3;
use super::{Form, Space};
use crate::corridor::kernel::{Ends, Footprint, FootprintRule, Inputs, Track, compile};
use crate::corridor::measure::stood;
use crate::nav::ground::{Body, Face, Ground as Floors, Survey};
use crate::nav::search::{Goal, Outcome, Rules, Search, Start};
use crate::prefab;
use crate::project::Actor;
use crate::scene::Placement;
use crate::terrain::scatter::{Ground, placed_instances, scatter_instances};
use crate::terrain::store::{self, Grid};
use crate::terrain::{Heightfield, Shape, bake_weights};
use crate::water::WaterKind;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

/// The most of one scatter layer that is looked at.
const MOST: usize = 200_000;
/// Samples along a side a solid is seen by.
const SOLID: u32 = 257;
/// Water this deep can't be waded.
const WADE: f32 = 0.7;

/// A tree or a rock.
#[derive(Debug, Clone, PartialEq)]
pub struct Thing {
    /// Which of the terrain's scatter layers it is of.
    pub layer: usize,
    pub at: [f32; 3],
    pub scale: f32,
    /// The part of its scale it was placed with, before the layer's own.
    pub given: f32,
    /// The room it takes at its foot, or none when it can be walked through.
    pub radius: f32,
}

/// Something a prefab stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub actor: String,
    pub prefab: String,
    /// One of the graph's objects, not a structure.
    pub object: bool,
    /// Where its root stands.
    pub at: [f32; 3],
    /// Radians it is turned about up, past how it was saved.
    pub turn: f32,
    /// Its box in its own turn, around where it stands.
    pub lo: [f32; 3],
    pub hi: [f32; 3],
}

impl Built {
    /// A spot in its own turn, from its middle.
    fn inward(&self, x: f32, z: f32) -> [f32; 2] {
        let (dx, dz) = (x - self.at[0], z - self.at[2]);
        let p = glam::Quat::from_rotation_y(-self.turn) * glam::vec3(dx, 0.0, dz);
        [p.x, p.z]
    }

    /// How far a spot is outside its walls.
    pub fn off(&self, x: f32, z: f32) -> f32 {
        let p = self.inward(x, z);
        let past = |v: f32, a: usize| (self.lo[a] - v).max(v - self.hi[a]).max(0.0);
        past(p[0], 0).hypot(past(p[1], 2))
    }
}

/// A corridor over the land.
#[derive(Debug, Clone)]
pub struct Way {
    pub actor: String,
    /// It is a river's water, with nothing solid to it.
    pub river: bool,
    track: Track,
    at: Placement,
    print: Footprint,
}

impl Way {
    /// Its middle, a point every `step` metres.
    pub fn line(&self, step: f64) -> Vec<[f32; 3]> {
        let on = stood(&self.track, &self.at);
        let long = self.track.length();
        let points = (0..=(long / step) as usize).filter_map(|k| {
            let pose = self.track.at(k as f64 * step, Ends::Clamp)?;
            Some(on.out(pose.place).as_vec3().to_array())
        });
        points.collect()
    }

    /// How high it lies over a spot on it.
    pub fn over(&self, x: f32, z: f32) -> Option<f32> {
        let on = self.print.at(f64::from(x), f64::from(z));
        let top = on.iter().filter(|i| i.weight >= 1.0).map(|i| i.height);
        top.reduce(f64::max).map(|h| h as f32)
    }
}

/// The land, one entry a terrain sample.
#[derive(Debug, Clone)]
pub struct Seen {
    pub shape: Shape,
    pub ground: Heightfield,
    /// How much of each layer covers a sample.
    pub covers: Vec<[u8; 4]>,
    /// How high water stands over a sample.
    pub water: Vec<Option<f32>>,
    pub things: Vec<Thing>,
    pub built: Vec<Built>,
    pub ways: Vec<Way>,
}

/// The first of `dirs` that answers.
fn first<T>(dirs: &[&Path], read: impl Fn(&Path) -> Option<T>) -> Option<T> {
    dirs.iter().find_map(|dir| read(dir))
}

impl Seen {
    /// The land of `owner` among a scene's actors, its files in any of
    /// `dirs`.
    pub fn read(dirs: &[&Path], actors: &[Actor], owner: &str) -> Result<Self, String> {
        let owner = actors
            .iter()
            .find(|a| a.id == owner)
            .ok_or("That actor isn't in this scene")?;
        let solid = owner.components.worldgen();
        if let Some(spec) = solid.filter(|w| w.form == Form::Solid) {
            let shape = Shape {
                side: SOLID,
                ..Box3::of(spec).shape(spec)
            };
            let skin = Skin::read(dirs, actors, owner)?;
            let samples = (0..SOLID * SOLID).map(|k| {
                let [x, z] = shape.local((k % SOLID) as f32, (k / SOLID) as f32);
                // The very edge is cut straight up: a look just inside it.
                let [x, z] = [x, z].map(|v| v * 0.9995 + 0.0013);
                skin.top(x, z).map_or(0.0, |top| top.height / shape.height)
            });
            let ground = Heightfield {
                side: SOLID,
                samples: samples.collect(),
            };
            let covers = vec![[255, 0, 0, 0]; ground.samples.len()];
            return Ok(Self::with(dirs, actors, owner, (shape, ground, covers)));
        }
        let spec = super::ground::terrain(owner)?;
        let shape = spec.shape();
        let ground = match spec.heights.is_empty() {
            true => store::heights_for(None, spec),
            false => {
                let grid = first(dirs, |d| {
                    store::grid_for(Some(d), &spec.heights, shape.side)
                });
                grid.and_then(|g| g.to_heights())
                    .ok_or("The Terrain's heights are missing")?
            }
        };
        let grid = |name: &str| -> Option<Grid> {
            let named = !name.is_empty();
            first(dirs, |d| store::grid_for(Some(d), name, shape.side)).filter(|_| named)
        };
        let paint = grid(&spec.splat).and_then(|g| g.to_weights());
        let covers = bake_weights(&ground, &shape, &spec.layers, paint.as_deref());

        let mut seen = Self::with(dirs, actors, owner, (shape, ground, covers));
        seen.grown(dirs, spec);
        Ok(seen)
    }

    /// A land with everything that stands on it.
    fn with(
        dirs: &[&Path],
        actors: &[Actor],
        owner: &Actor,
        (shape, ground, covers): (Shape, Heightfield, Vec<[u8; 4]>),
    ) -> Self {
        // Objects of the graph that are prefabs are told from its buildings.
        let grown = owner.components.worldgen().and_then(|w| w.grown.as_deref());
        let objects: HashSet<&str> = grown
            .into_iter()
            .flat_map(|g| &g.made)
            .filter(|m| m.key.starts_with("thing/"))
            .flat_map(|m| m.actors.first().map(String::as_str))
            .collect();
        let space = Space::of(&owner.placement());
        let mut seen = Self {
            water: vec![None; covers.len()],
            things: Vec::new(),
            built: Vec::new(),
            ways: Vec::new(),
            shape,
            ground,
            covers,
        };
        let mut rooms: BTreeMap<&str, Option<Room>> = BTreeMap::new();
        for actor in actors.iter().filter(|a| a.id != owner.id) {
            let at = space.within(&actor.placement());
            if let Some(corridor) = actor.components.corridor() {
                let Ok(bake) = compile(&corridor.source, &Inputs::default()) else {
                    continue;
                };
                let solid = |s: &crate::corridor::kernel::Strip| s.solid;
                let on = stood(&bake.track, &at);
                let print = Footprint::new(&bake.track, FootprintRule::default(), |p| {
                    on.out(p.into()).to_array()
                });
                seen.ways.push(Way {
                    actor: actor.id.clone(),
                    river: !corridor.source.profile.strips.iter().any(solid),
                    print,
                    track: bake.track,
                    at,
                });
            } else if let Some(water) = actor.components.water() {
                seen.flood(water.kind, water.size, &at);
            } else if let Some(link) = prefab::link(actor).filter(|l| l.member.is_empty()) {
                let path = link.source.path.as_str();
                let room = rooms
                    .entry(path)
                    .or_insert_with(|| first(dirs, |d| Room::read(d, path)));
                if let Some(room) = room
                    && shape.contains(at.position[0], at.position[2])
                {
                    seen.built.push(Built {
                        object: objects.contains(actor.id.as_str()),
                        ..room.stand(&actor.id, path, &at)
                    });
                }
            }
        }
        seen.streams();
        seen
    }

    /// Water of a body standing here.
    fn flood(&mut self, kind: WaterKind, size: [f32; 2], at: &Placement) {
        let level = at.position[1];
        let turn = Space::of(at).turn.inverse();
        let half = size.map(|s| s * at.scale / 2.0);
        for k in 0..self.water.len() {
            let [x, z] = self.spot(k);
            if self.ground.samples[k] * self.shape.height >= level {
                continue;
            }
            let p = turn * glam::vec3(x - at.position[0], 0.0, z - at.position[2]);
            if kind == WaterKind::Ocean || p.x.abs() <= half[0] && p.z.abs() <= half[1] {
                let over = &mut self.water[k];
                *over = Some(over.map_or(level, |w| w.max(level)));
            }
        }
    }

    /// The water of rivers.
    fn streams(&mut self) {
        for way in self.ways.iter().filter(|w| w.river) {
            for k in 0..self.water.len() {
                let [x, z] = self.spot(k);
                let Some(level) = way.over(x, z) else {
                    continue;
                };
                if self.ground.samples[k] * self.shape.height < level {
                    let over = &mut self.water[k];
                    *over = Some(over.map_or(level, |w| w.max(level)));
                }
            }
        }
    }

    fn grown(&mut self, dirs: &[&Path], spec: &crate::terrain::TerrainSpec) {
        let mask = |name: &str| {
            let read = |d: &Path| store::grid_for(Some(d), name, self.shape.side);
            let grid = first(dirs, read).filter(|_| !name.is_empty())?;
            grid.mask().map(<[u8]>::to_vec)
        };
        let holes = mask(&spec.holes);
        let ground = Ground {
            field: &self.ground,
            shape: &self.shape,
            weights: Some(&self.covers),
            holes: holes.as_deref(),
        };
        for (n, layer) in spec.scatter.iter().enumerate() {
            let map = mask(&layer.density_map);
            let mut all = scatter_instances(&ground, layer, map.as_deref(), &[], MOST);
            let mut given = HashMap::new();
            if !layer.placed.is_empty() {
                let spots = first(dirs, |d| store::spots_for(Some(d), &layer.placed));
                let spots = spots.unwrap_or_default();
                given = spots
                    .iter()
                    .map(|s| (s.at.map(f32::to_bits), s.scale))
                    .collect();
                all.extend(placed_instances(
                    &ground,
                    layer,
                    &spots,
                    map.as_deref(),
                    &[],
                    MOST,
                ));
            }
            self.things.extend(all.into_iter().map(|i| {
                Thing {
                    layer: n,
                    at: i.position,
                    scale: i.scale,
                    given: *given
                        .get(&[i.position[0], i.position[2]].map(f32::to_bits))
                        .unwrap_or(&1.0),
                    radius: if layer.collide {
                        layer.radius * i.scale
                    } else {
                        0.0
                    },
                }
            }));
        }
    }

    /// Where a sample lies.
    pub fn spot(&self, k: usize) -> [f32; 2] {
        let side = self.shape.side as usize;
        self.shape.local((k % side) as f32, (k / side) as f32)
    }

    /// The sample nearest a spot, or none off the land.
    pub fn nearest(&self, x: f32, z: f32) -> Option<usize> {
        if !self.shape.contains(x, z) {
            return None;
        }
        let last = (self.shape.side - 1) as f32;
        let [i, j] = self.shape.sample(x, z).map(|v| v.round().clamp(0.0, last));
        Some(j as usize * self.shape.side as usize + i as usize)
    }

    /// The ground at a spot.
    pub fn height(&self, x: f32, z: f32) -> Option<f32> {
        self.ground.height_at(&self.shape, x, z)
    }

    /// The layer that covers most of a sample.
    pub fn cover(&self, k: usize) -> usize {
        let w = &self.covers[k];
        (0..w.len()).rev().max_by_key(|n| w[*n]).unwrap_or_default()
    }

    /// Looks for a way on foot between two spots for `body`, looking at no
    /// more than `most` places in all.
    pub fn walk(&self, body: Body, from: [f32; 2], to: [f32; 2], most: usize) -> Walked {
        // On whatever is on top there: a road over a hollow, not under it.
        let feet = |[x, z]: [f32; 2]| {
            let over = self.ways.iter().filter(|w| !w.river);
            let deck = over.filter_map(|w| w.over(x, z)).reduce(f32::max);
            self.height(x, z)
                .map(|h| [x, deck.map_or(h, |d| d.max(h)), z])
        };
        let (Some(a), Some(b)) = (feet(from), feet(to)) else {
            return Walked::NoFooting;
        };
        let goal = Goal::Near {
            at: [b[0], b[2]],
            low: b[1],
            high: b[1],
            reach: body.radius,
        };
        let rules = Rules {
            speed: 1.0,
            most,
            ..Rules::default()
        };
        let mut survey = Standing::of(self, body);
        let mut floors = Floors::new(body);
        let mut search = Search::new(Start::Feet(a), goal, rules);
        loop {
            match search.advance(&mut floors, &mut survey, 20_000) {
                Outcome::Looking => {}
                Outcome::Found(route) => return Walked::There(route.cost),
                Outcome::OffGround => return Walked::NoFooting,
                Outcome::TooFar => return Walked::TooFar,
                Outcome::NoWay | Outcome::Unknown => return Walked::NoWay,
            }
        }
    }
}

/// How a walk over the land came out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Walked {
    /// It gets there, in this many metres.
    There(f32),
    NoWay,
    /// Nobody could stand at one of its ends.
    NoFooting,
    /// It was given up as too far to look.
    TooFar,
}

/// What a prefab takes up, however often it stands.
struct Room {
    lo: glam::Vec3,
    hi: glam::Vec3,
    turn: glam::Quat,
}

impl Room {
    fn read(dir: &Path, path: &str) -> Option<Self> {
        let members = prefab::read_members(dir, path).ok()?;
        let [lo, hi] = footprint(Some(dir), &members)?;
        let turn = Space::of(&members.first()?.actor.placement()).turn;
        Some(Self { lo, hi, turn })
    }

    fn stand(&self, actor: &str, path: &str, at: &Placement) -> Built {
        let turned = Space::of(at).turn * self.turn.inverse();
        let ahead = turned * glam::Vec3::X;
        Built {
            actor: actor.into(),
            prefab: path.into(),
            object: false,
            at: at.position,
            turn: (-ahead.z).atan2(ahead.x),
            lo: self.lo.to_array(),
            hi: self.hi.to_array(),
        }
    }
}

/// The land as something a body meets.
struct Standing<'a> {
    seen: &'a Seen,
    /// Solid things and buildings by square, each with how far it reaches.
    near: BTreeMap<[i32; 2], Vec<Solid>>,
}

#[derive(Clone, Copy)]
enum Solid {
    Thing(usize),
    Built(usize),
}

/// How wide the squares are that solid things are kept by.
const SQUARE: f32 = 8.0;

impl<'a> Standing<'a> {
    fn of(seen: &'a Seen, body: Body) -> Self {
        let mut near: BTreeMap<[i32; 2], Vec<Solid>> = BTreeMap::new();
        let mut add = |x: f32, z: f32, reach: f32, solid: Solid| {
            let ends = |v: f32| {
                ((v - reach) / SQUARE).floor() as i32..=((v + reach) / SQUARE).floor() as i32
            };
            for i in ends(x) {
                for j in ends(z) {
                    near.entry([i, j]).or_default().push(solid);
                }
            }
        };
        let room = body.radius * 2.0;
        for (n, t) in seen
            .things
            .iter()
            .enumerate()
            .filter(|(_, t)| t.radius > 0.0)
        {
            add(t.at[0], t.at[2], t.radius + room, Solid::Thing(n));
        }
        for (n, b) in seen.built.iter().enumerate() {
            let far = [b.lo[0], b.hi[0]]
                .map(f32::abs)
                .into_iter()
                .fold(0.0, f32::max);
            let deep = [b.lo[2], b.hi[2]]
                .map(f32::abs)
                .into_iter()
                .fold(0.0, f32::max);
            add(b.at[0], b.at[2], far.hypot(deep) + room, Solid::Built(n));
        }
        Self { seen, near }
    }

    fn solids(&self, x: f32, z: f32) -> &[Solid] {
        let at = [x, z].map(|v| (v / SQUARE).floor() as i32);
        self.near.get(&at).map_or(&[], Vec::as_slice)
    }

    fn stands(&self, [x, y, z]: [f32; 3], body: &Body, extra: f32) -> bool {
        let r = body.radius + extra;
        !self.solids(x, z).iter().any(|solid| match solid {
            Solid::Thing(n) => {
                let t = &self.seen.things[*n];
                (t.at[0] - x).hypot(t.at[2] - z) < r + t.radius
            }
            Solid::Built(n) => {
                let b = &self.seen.built[*n];
                let (low, high) = (b.at[1] + b.lo[1], b.at[1] + b.hi[1]);
                b.off(x, z) < r && low < y + body.height && high > y + body.step + 1e-3
            }
        })
    }
}

impl Survey for Standing<'_> {
    fn open(&mut self, _: [f32; 2], _: [f32; 2], _: f32) -> bool {
        true
    }

    fn column(&mut self, x: f32, z: f32, out: &mut Vec<Face>) {
        let seen = self.seen;
        let Some(ground) = seen.height(x, z) else {
            return;
        };
        let mut face = |y: f32, level: f32, up: bool| {
            out.push(Face {
                y,
                level,
                up,
                owner: 0,
            });
        };
        let wet = seen.nearest(x, z).and_then(|k| seen.water[k]);
        // Nobody walks along the bottom of a lake.
        let dry = wet.is_none_or(|w| w - ground < WADE);
        face(ground, seen.ground.normal_at(&seen.shape, x, z)[1], dry);
        for way in seen.ways.iter().filter(|w| !w.river) {
            if let Some(y) = way.over(x, z).filter(|y| *y > ground) {
                face(y, 1.0, true);
                face(y - 0.3, 1.0, false);
            }
        }
        for solid in self.solids(x, z) {
            if let Solid::Built(n) = solid {
                let b = &seen.built[*n];
                if b.off(x, z) <= 0.0 {
                    face(b.at[1] + b.hi[1], 1.0, true);
                    face(b.at[1] + b.lo[1], 1.0, false);
                }
            }
        }
    }

    fn fits(&mut self, feet: [f32; 3], body: &Body, extra: f32) -> bool {
        self.stands(feet, body, extra)
    }

    fn free(&mut self, feet: [f32; 3], body: &Body) -> bool {
        self.stands(feet, body, 0.0)
    }
}
