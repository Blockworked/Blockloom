//! The `Worldgen` component: a `.blockgen` graph grown into what an ordinary
//! 3D or 2D scene is made of. The graph is the same one a cube world reads
//! (see `blockloom-worldgen`); here its ground becomes a [`Terrain`] with
//! layers and plants, a solid mesh, or a tilemap, and its structures, water
//! and ways become ordinary actors.
//!
//! What grows is saved into the scene like anything made by hand, so every
//! tool goes on working on it. The component keeps a receipt of what it made
//! ([`Grown`]), and growing again changes only that: brush strokes are laid
//! back over the new ground, anything moved, changed or deleted by hand stays
//! that way, and a kept area keeps its land.
//!
//! [`grow`] is a function of the scene and the project's files. An editor
//! writes what it answers to disk and a running game holds it in memory, so a
//! seed gives one world in either.
//!
//! [`Terrain`]: crate::terrain::TerrainSpec

mod actors;
mod ground;
mod keep;
mod names;
pub mod seen;
pub mod skin;
mod solid;
mod tiles;

use crate::project::Actor;
use crate::scene::Placement;
use crate::terrain::sculpt::Erosion;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub use actors::{footprint, rooms};
pub use blockloom_worldgen as kernel;
pub use names::{Names, WATER, admit, adopt};

pub const EXTENSION: &str = "blockgen";
/// The most areas one generator keeps.
const MAX_KEPT: usize = 64;
const MAX_WEAR: usize = 8;
/// The most looks a solid's ground has.
const MAX_SURFACES: usize = 64;
/// Metres a side of a solid.
const MAX_SIZE: f32 = 8192.0;

/// What the land is made of in this scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum Form {
    /// The actor's Terrain: one height a spot, layers, plants, buildings,
    /// rivers and roads.
    #[default]
    Terrain,
    /// Real 3D ground in the box over the actor, as meshes: cliffs that
    /// hang, caves to walk through, arches and floating islands.
    #[schema(label = "3D mesh")]
    Solid,
    /// The actor's Tilemap, showing the land cut through at the actor: one
    /// step of the graph a tile, its caves and floating ledges too.
    #[schema(label = "Tiles, from the side")]
    Side,
    /// The actor's Tilemap, showing what covers the ground from above.
    #[schema(label = "Tiles, from above")]
    Above,
}

/// What some of a solid's ground is made of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Surface {
    pub name: String,
    pub color: String,
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            name: "Rock".into(),
            color: "#77736C".into(),
        }
    }
}

/// Land that stays as it is whatever is grown around it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Kept {
    pub name: String,
    /// Its middle, metres east and south of the actor.
    pub at: [f32; 2],
    #[schema(min = 0.0)]
    pub size: [f32; 2],
    /// Metres around it over which the new land runs into it.
    #[schema(min = 0.0)]
    pub fade: f32,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            name: "Kept land".into(),
            at: [0.0; 2],
            size: [32.0; 2],
            fade: 12.0,
        }
    }
}

impl Kept {
    /// How firmly it holds a spot, 0 to 1.
    pub fn hold(&self, x: f32, z: f32) -> f32 {
        let past = |v: f32, at: f32, size: f32| ((v - at).abs() - size / 2.0).max(0.0);
        let off = past(x, self.at[0], self.size[0]).hypot(past(z, self.at[1], self.size[1]));
        let t = (1.0 - off / self.fade.max(1e-3)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

/// Grows a graph into this scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Worldgen {
    /// The graph to grow.
    #[schema(asset = "blockgen")]
    pub graph: String,
    /// The same seed always grows the same world.
    pub seed: i64,
    pub form: Form,
    /// The box of land it fills, metres east, up and south, standing on the
    /// actor.
    #[schema(min = 1.0, show_if = "form=Solid")]
    pub size: [f32; 3],
    /// What the graph's materials look like.
    #[schema(show_if = "form=Solid")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub surfaces: Vec<Surface>,
    /// Grow from a seed of its own every time the game starts, over the
    /// world saved here.
    #[schema(label = "New every run")]
    pub each_run: bool,
    /// A shared variable that says which world a run gets. A number in it
    /// grows that seed. With 0 in it a new seed is drawn and written there,
    /// so a saved variable keeps a player's world.
    #[schema(label = "Seed variable", show_if = "each_run")]
    #[serde(skip_serializing_if = "String::is_empty")]
    pub seed_from: String,
    /// Metres one step of the graph covers.
    #[schema(
        min = 0.05,
        max = 100.0,
        advanced,
        show_if = "form in [Terrain, Solid]"
    )]
    pub metres: f32,
    /// The graph's X and Z that lie at the actor.
    #[schema(advanced)]
    pub centre: [f32; 2],
    /// The graph's height that lies at the actor's own.
    #[schema(advanced)]
    pub floor: f32,
    /// Weather to wear the ground with before anything is built on it.
    #[schema(show_if = "form in [Terrain, Solid]")]
    pub wear: Vec<Erosion>,
    /// Lay what was sculpted and painted by hand since it last grew over the
    /// new ground.
    #[schema(label = "Keep brush strokes", show_if = "form!=Solid")]
    pub strokes: bool,
    #[schema(show_if = "form!=Solid")]
    pub kept: Vec<Kept>,
    /// What it made last.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(skip)]
    pub grown: Option<Box<Grown>>,
}

impl Default for Worldgen {
    fn default() -> Self {
        Self {
            graph: String::new(),
            seed: 1,
            form: Form::default(),
            size: [128.0, 64.0, 128.0],
            surfaces: Vec::new(),
            each_run: false,
            seed_from: String::new(),
            metres: 1.0,
            centre: [0.0; 2],
            floor: 0.0,
            wear: Vec::new(),
            strokes: true,
            kept: Vec::new(),
            grown: None,
        }
    }
}

/// What a generator made, so growing again can tell its own work from yours.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grown {
    pub seed: i64,
    /// Names the graph it was grown from.
    pub graph: String,
    /// The ground as it grew, by its name in the terrain store, and the
    /// height a full sample stood at.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub heights: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub splat: String,
    pub height: f32,
    /// How much land it was, in metres east and south or tiles across and
    /// down.
    pub size: [f32; 2],
    /// A map's tiles as they grew, in runs of one tile.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tiles: Vec<(i32, u32)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub made: Vec<Made>,
}

/// One thing a generator put in the scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Made {
    /// The same for the same thing whenever the same seed grows.
    pub key: String,
    /// Its actors, the one the others hang off first.
    pub actors: Vec<String>,
    /// What each of them was when it was made.
    pub sums: Vec<String>,
    /// Changed or deleted by hand since: never touched or made again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub yours: bool,
}

impl Worldgen {
    pub fn normalize(&mut self) {
        let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        self.graph = self.graph.trim().to_string();
        self.seed_from = self.seed_from.trim().to_string();
        self.metres = finite(self.metres, 1.0).clamp(0.05, 100.0);
        self.centre = self.centre.map(|v| finite(v, 0.0).clamp(-8e6, 8e6));
        self.floor = finite(self.floor, 0.0).clamp(-8e6, 8e6);
        self.size = self.size.map(|v| finite(v, 64.0).clamp(1.0, MAX_SIZE));
        self.surfaces.truncate(MAX_SURFACES);
        self.wear.truncate(MAX_WEAR);
        self.kept.truncate(MAX_KEPT);
        for kept in &mut self.kept {
            kept.at = kept.at.map(|v| finite(v, 0.0));
            kept.size = kept.size.map(|v| finite(v, 0.0).max(0.0));
            kept.fade = finite(kept.fade, 0.0).max(0.0);
        }
    }

    /// The graph's X and Z under a spot of the actor's own space.
    pub fn graph_at(&self, x: f64, z: f64) -> [f64; 2] {
        let metres = f64::from(self.metres);
        [
            f64::from(self.centre[0]) + x / metres,
            f64::from(self.centre[1]) + z / metres,
        ]
    }

    /// The spot a graph's X and Z lies at in the actor's own space.
    pub fn spot_of(&self, [x, z]: [f64; 2]) -> [f64; 2] {
        let metres = f64::from(self.metres);
        [
            (x - f64::from(self.centre[0])) * metres,
            (z - f64::from(self.centre[1])) * metres,
        ]
    }

    /// How far over the actor one of the graph's heights lies.
    pub fn metres_up(&self, y: f64) -> f64 {
        (y - f64::from(self.floor)) * f64::from(self.metres)
    }

    /// The graph's height that lies this far over the actor.
    pub fn steps_up(&self, metres: f64) -> f64 {
        metres / f64::from(self.metres) + f64::from(self.floor)
    }
}

/// A finished growth: the scene's changes and the files they name.
#[derive(Debug, Clone, Default)]
pub struct Growth {
    /// Actors as they should now be: ones there already, then new ones.
    pub actors: Vec<Actor>,
    /// Actors to take away.
    pub gone: Vec<String>,
    /// By their path in the project.
    pub files: Vec<(String, Vec<u8>)>,
    pub report: Report,
}

/// What a growth came to.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Report {
    pub seed: i64,
    /// Lengths and heights are in tiles, not metres.
    pub tiles: bool,
    /// Lowest and highest ground, metres over the actor.
    pub ground: [f32; 2],
    /// How much of the ground each layer covers, by name.
    pub covers: Vec<(String, f32)>,
    /// How much of it lies under water.
    pub water: f32,
    /// How many of each thing stand on it.
    pub things: Vec<(String, usize)>,
    pub buildings: usize,
    pub rivers: usize,
    pub ways: Vec<WayReport>,
    /// Things left alone because they were changed by hand.
    pub yours: usize,
    /// How much of the ground has brush strokes laid back over it.
    pub strokes: f32,
    /// What the graph asks for that this form can't hold, and anything else
    /// worth knowing before it is kept.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WayReport {
    pub name: String,
    pub metres: f32,
    /// The most it climbs over a hundred metres of way.
    pub steepest: f32,
    /// Metres of it over water.
    pub bridged: f32,
}

/// Where a growth reads from.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub dir: Option<&'a Path>,
    /// The actors of its scene.
    pub actors: &'a [Actor],
}

/// Grows the generator on `actor` from `seed`, or from its own.
pub fn grow(place: Place, actor: &str, seed: Option<i64>) -> Result<Growth, String> {
    grow_from(place, actor, seed, None)
}

/// [`grow`] from a graph that isn't saved yet.
pub fn grow_from(
    place: Place,
    actor: &str,
    seed: Option<i64>,
    draft: Option<&str>,
) -> Result<Growth, String> {
    let (owner, spec) = owner(&place, actor)?;
    let text = match draft {
        Some(text) => text.to_string(),
        None => read_graph(place.dir, &spec.graph)?,
    };
    let seed = seed.unwrap_or(spec.seed);
    match spec.form {
        Form::Terrain => ground::grow(&place, owner, spec, &text, seed),
        Form::Solid => solid::grow(&place, owner, spec, &text, seed),
        Form::Side | Form::Above => tiles::grow(&place, owner, spec, &text, seed),
    }
}

/// `text` compiled for the generator on `actor`, with the names it knows.
pub fn compile(place: Place, actor: &str, text: &str) -> Result<kernel::graph::Graph, String> {
    let (owner, spec) = owner(&place, actor)?;
    let names = names(place, actor, text)?;
    let prefabs = match spec.form {
        Form::Terrain | Form::Solid => actors::prefabs(place.dir, text, spec.metres)?,
        Form::Side | Form::Above => actors::prefabs_on(place.dir, text, spec, tiles::map(owner)?)?,
    };
    kernel::graph::parse_with(text, spec.seed, &|name| names.resolve(name), &prefabs)
}

/// What the names in `text` can mean on `actor`.
pub fn names(place: Place, actor: &str, text: &str) -> Result<Names, String> {
    let (owner, spec) = owner(&place, actor)?;
    match spec.form {
        Form::Terrain => {
            let mut terrain = ground::terrain(owner)?.clone();
            names::adopt(&mut terrain, text);
            Ok(Names::of(&terrain))
        }
        Form::Solid => {
            let mut surfaces = spec.surfaces.clone();
            names::adopt_surfaces(&mut surfaces, text);
            Ok(Names::of_surfaces(&surfaces))
        }
        Form::Side | Form::Above => Ok(Names::of_tiles(tiles::map(owner)?, spec.form)),
    }
}

fn owner<'a>(place: &Place<'a>, actor: &str) -> Result<(&'a Actor, &'a Worldgen), String> {
    let owner = place
        .actors
        .iter()
        .find(|a| a.id == actor)
        .ok_or("That actor isn't in this scene")?;
    let spec = owner
        .components
        .worldgen()
        .ok_or("That actor has no World generator")?;
    Ok((owner, spec))
}

/// The text of a graph in the project.
pub fn read_graph(dir: Option<&Path>, path: &str) -> Result<String, String> {
    if path.is_empty() {
        return Err("The World generator has no graph: pick a .blockgen file".into());
    }
    let dir = dir.ok_or("Save the project first: a graph is a file in it")?;
    let full = crate::assets::resolve(dir, path)
        .ok_or_else(|| format!("\"{path}\" isn't a file in this project"))?;
    crate::vfs::read_to_string(&full).map_err(|e| format!("{path}: {e}"))
}

impl Growth {
    /// Puts it into a scene's actors.
    pub fn apply(&self, actors: &mut Vec<Actor>) {
        actors.retain(|a| !self.gone.contains(&a.id));
        for actor in &self.actors {
            match actors.iter_mut().find(|a| a.id == actor.id) {
                Some(there) => *there = actor.clone(),
                None => actors.push(actor.clone()),
            }
        }
    }
}

/// An actor's own space in the world.
#[derive(Debug, Clone, Copy)]
struct Space {
    at: glam::Vec3,
    turn: glam::Quat,
    scale: f32,
}

impl Space {
    fn of(at: &Placement) -> Self {
        let [x, y, z] = at.rotation.map(f32::to_radians);
        Self {
            at: at.position.into(),
            turn: glam::Quat::from_euler(glam::EulerRot::XYZ, x, y, z),
            scale: at.scale,
        }
    }

    /// The world placement of something at `p` in this space.
    fn place(&self, p: [f64; 3], turn: glam::Quat, scale: f32) -> Placement {
        let turn = self.turn * turn;
        let (x, y, z) = turn.to_euler(glam::EulerRot::XYZ);
        let p = glam::Vec3::from(p.map(|v| v as f32));
        Placement {
            position: (self.at + self.turn * (p * self.scale)).to_array(),
            rotation: [x, y, z].map(|v| (v.to_degrees() * 1e4).round() / 1e4),
            scale: scale * self.scale,
            ..Placement::default()
        }
    }

    /// Something's world placement as it is in this space.
    fn within(&self, at: &Placement) -> Placement {
        let turn = self.turn.inverse() * Space::of(at).turn;
        let (x, y, z) = turn.to_euler(glam::EulerRot::XYZ);
        Placement {
            position: self.inward(at.position).to_array(),
            rotation: [x, y, z].map(f32::to_degrees),
            scale: at.scale / self.scale.max(1e-6),
            stretch: at.stretch,
        }
    }

    fn inward(&self, p: [f32; 3]) -> glam::Vec3 {
        self.turn.inverse() * (glam::Vec3::from(p) - self.at) / self.scale.max(1e-6)
    }
}

#[cfg(test)]
mod tests;
