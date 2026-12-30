//! References for a scene's land: keeping an example of it, and matching a
//! graph to examples. The tools are the ones a cube world uses; this answers
//! for what a scene is made of. An example comes out of its Terrain, plants
//! and prefabs as they stand, and a creator's rule is checked on land really
//! grown, by walking it the way the engine's characters do.

use super::preview::{grown, hex};
use blockloom_core::nav::search::body;
use blockloom_core::physics::controller::CharacterControllerSpec;
use blockloom_core::private;
use blockloom_core::project::Actor;
use blockloom_core::terrain::{MAX_LAYERS, TerrainSpec};
use blockloom_core::worldgen::kernel::fit::ask::{self, Files, Wish, World};
use blockloom_core::worldgen::kernel::fit::evidence::{Evidence, Picture, Shown, Stamped};
use blockloom_core::worldgen::kernel::fit::land::{self, Land, MAX_SIDE, Mark, Spot};
use blockloom_core::worldgen::kernel::fit::search::{Column, Ground, Kinds, Place as Ask, alike};
use blockloom_core::worldgen::kernel::fit::want::{Area, Finished, Found, Miss, Trip};
use blockloom_core::worldgen::kernel::graph::Graph;
use blockloom_core::worldgen::kernel::graph::corridor::Print;
use blockloom_core::worldgen::kernel::graph::prefab::Prefabs;
use blockloom_core::worldgen::kernel::{Matter, revision};
use blockloom_core::worldgen::seen::{Seen, Walked};
use blockloom_core::worldgen::{self, Names, Place, WATER, Worldgen, admit, adopt, rooms};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The finest land is grown to check a rule on.
const FINE: u32 = 513;
/// How much height a match may use when nothing says how high land is.
const ROOM: f64 = 192.0;
/// Places a walk looks at before it gives up.
const PLACES: usize = 3_000_000;
/// Metres around a building or a way whose ground says nothing of the land.
const BESIDE: f32 = 2.0;

/// A scene's land, as the reference tools ask about it.
struct Scene<'a> {
    place: Place<'a>,
    owner: &'a Actor,
    spec: &'a Worldgen,
    /// The Terrain, with the layers the examples need beside its own.
    terrain: TerrainSpec,
    names: Names,
    top: f64,
    /// Land grown for one rule, kept for the next.
    done: Mutex<HashMap<(u64, i64), Arc<Stood>>>,
}

impl<'a> Scene<'a> {
    fn new(place: Place<'a>, owner: &'a Actor, terrain: TerrainSpec, top: f64) -> Self {
        let spec = owner.components.worldgen().expect("only a generator asks");
        Self {
            names: Names::of(&terrain),
            place,
            owner,
            spec,
            terrain,
            top,
            done: Mutex::default(),
        }
    }

    /// Where a column of the graph lies, metres from the actor.
    fn spot(&self, x: i32, z: i32) -> [f32; 2] {
        let at = self.spec.spot_of([x, z].map(f64::from));
        at.map(|v| v as f32)
    }

    /// The column a place lies in.
    fn column(&self, x: f32, z: f32) -> [i32; 2] {
        let at = self.spec.graph_at(f64::from(x), f64::from(z));
        at.map(|v| v.round() as i32)
    }

    fn seen(&self, text: &str, seed: i64) -> Result<Arc<Stood>, String> {
        let key = (revision(text), seed);
        let done = || self.done.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(land) = done().get(&key) {
            return Ok(Arc::clone(land));
        }
        let (seen, actors, _) = grown(self.place, &self.owner.id, text, seed, FINE)?;
        let terrain = actors
            .iter()
            .find(|a| a.id == self.owner.id)
            .and_then(|a| a.components.terrain())
            .ok_or("Nothing grew")?;
        let layers = terrain.layers.iter().take(MAX_LAYERS);
        let land = Arc::new(Stood {
            layers: layers
                .map(|l| self.names.resolve(&l.name).unwrap_or(0))
                .collect(),
            things: terrain.scatter.iter().map(|l| l.name.clone()).collect(),
            seen,
        });
        done().insert(key, Arc::clone(&land));
        Ok(land)
    }
}

/// Land one seed grew.
struct Stood {
    seen: Seen,
    /// What each of its layers goes by.
    layers: Vec<Matter>,
    things: Vec<String>,
}

impl World for Scene<'_> {
    fn seed(&self) -> i64 {
        self.spec.seed
    }

    fn graph_file(&self) -> &str {
        &self.spec.graph
    }

    fn resolve(&self, name: &str) -> Result<Matter, String> {
        self.names.resolve(name)
    }

    fn kinds(&self) -> Kinds {
        let mut of = vec![(String::new(), false); usize::from(WATER) + 1];
        of[0].0 = "air".into();
        of[usize::from(WATER)] = (land::WATER.into(), true);
        for (slot, layer) in of[1..=MAX_LAYERS].iter_mut().zip(&self.terrain.layers) {
            slot.0 = layer.name.clone();
        }
        Kinds {
            of,
            things: self
                .terrain
                .scatter
                .iter()
                .map(|l| l.name.clone())
                .collect(),
            ground: Ground {
                smooth: true,
                // Somebody who set the graph's own step counts in those.
                unit: if self.spec.metres == 1.0 {
                    "metre"
                } else {
                    "step"
                },
                cover: "layer",
            },
        }
    }

    fn colours(&self) -> BTreeMap<String, [u8; 3]> {
        let layers = self.terrain.layers.iter().map(|l| (&l.name, &l.color));
        let things = self.terrain.scatter.iter().map(|l| (&l.name, &l.color));
        let named = things.chain(layers).map(|(n, c)| (n.clone(), hex(c)));
        named.collect()
    }

    fn within(&self) -> [i32; 2] {
        let floor = self.spec.floor.floor();
        let tall = f64::from(self.terrain.height) / f64::from(self.spec.metres);
        let top = self.top.max(tall).max(ROOM);
        [floor as i32, floor as i32 + top.ceil() as i32]
    }

    fn take(&self, wish: &Wish) -> Result<Evidence, String> {
        let dir = self.place.dir.ok_or("Save the project first")?;
        let seen = Seen::read(&[dir], self.place.actors, &self.owner.id)?;
        take(self, &seen, wish)
    }

    fn compile(&self, text: &str, _: &Prefabs) -> Result<Graph, String> {
        worldgen::compile(self.place, &self.owner.id, text)
    }

    fn finish<'a>(
        &'a self,
        text: &str,
        _: Graph,
        seed: i64,
        _: &'a Ask<'a>,
    ) -> Result<Box<dyn Finished + 'a>, String> {
        let land = self.seen(text, seed)?;
        Ok(Box::new(Grown { scene: self, land }))
    }
}

/// Everything a seed made, with whose it is.
struct Grown<'a> {
    scene: &'a Scene<'a>,
    land: Arc<Stood>,
}

impl Finished for Grown<'_> {
    fn ground(&self, x: i32, z: i32) -> Option<Column> {
        let (seen, spec) = (&self.land.seen, self.scene.spec);
        let [x, z] = self.scene.spot(x, z);
        let k = seen.nearest(x, z)?;
        let up = |m: f32| spec.steps_up(f64::from(m));
        Some(Column {
            height: up(seen.height(x, z)?),
            cover: self.land.layers.get(seen.cover(k)).copied().unwrap_or(0),
            water: seen.water[k].map(up),
        })
    }

    fn count(&self, what: &str, [lo, hi]: &Area) -> usize {
        let things = self.land.seen.things.iter();
        let named = things.filter(|t| alike(&self.land.things[t.layer], what));
        named
            .filter(|t| {
                let at = self.scene.column(t.at[0], t.at[2]);
                (0..2).all(|a| (lo[a]..=hi[a]).contains(&at[a]))
            })
            .count()
    }

    fn clear(&self, _: [i32; 3], _: [i32; 3]) -> Found {
        Err(Miss::Untold(
            "keep land clear with a Kept land of the World generator instead".into(),
        ))
    }

    fn way(&self, _: &Print) -> Found {
        Err(Miss::Untold(
            "a Corridor under the World generator is kept as it is drawn".into(),
        ))
    }

    fn walk(&self, trip: &Trip) -> Found {
        let own = CharacterControllerSpec::default();
        let body = body(
            own.radius,
            own.height,
            own.step_offset,
            own.slope_limit,
            1.0,
        )
        .expect("the engine's own character has a body");
        let [from, to] = trip.ends.map(|p| self.scene.spot(p[0], p[1]));
        match self.land.seen.walk(body, from, to, PLACES) {
            Walked::There(_) => Ok(()),
            Walked::NoFooting => Err(Miss::Failed("nobody could stand at one of its ends".into())),
            Walked::NoWay => Err(Miss::Failed(
                "it is too steep, too wet or built over all the way across".into(),
            )),
            Walked::TooFar => Err(Miss::Untold("the way was too long to search".into())),
        }
    }

    fn reach(&self) -> Option<Area> {
        let half = self.land.seen.shape.size.map(|s| f64::from(s) / 2.0);
        let spec = self.scene.spec;
        Some([
            spec.graph_at(-half[0], -half[1]).map(|v| v.ceil() as i32),
            spec.graph_at(half[0], half[1]).map(|v| v.floor() as i32),
        ])
    }
}

/// An example of the land as it stands, edits by hand included.
fn take(scene: &Scene, seen: &Seen, wish: &Wish) -> Result<Evidence, String> {
    let [lo, hi] = wish.area;
    let every = wish.every.clamp(1, 64);
    let size = [0, 1].map(|a| ((hi[a] - lo[a]).max(0) / every + 1) as usize);
    if size.iter().any(|n| !(16..=MAX_SIDE).contains(n)) {
        return Err(format!(
            "an example is 16 to {MAX_SIDE} samples on each side: this one is {} by {}",
            size[0], size[1]
        ));
    }
    let up = |m: f32| scene.spec.steps_up(f64::from(m));
    let roads: Vec<_> = seen.ways.iter().filter(|w| !w.river).collect();
    // What was levelled for a building or a road isn't the land's own shape.
    let hidden = |x: f32, z: f32| {
        let beside = [
            [0.0, 0.0],
            [BESIDE, 0.0],
            [-BESIDE, 0.0],
            [0.0, BESIDE],
            [0.0, -BESIDE],
        ];
        seen.built.iter().any(|b| b.off(x, z) < BESIDE)
            || roads
                .iter()
                .any(|w| beside.iter().any(|d| w.over(x + d[0], z + d[1]).is_some()))
    };
    let terrain = scene.owner.components.terrain();
    let layers: Vec<String> = terrain
        .iter()
        .flat_map(|t| t.layers.iter().take(MAX_LAYERS))
        .map(|l| l.name.clone())
        .collect();
    let wet = layers.len() as u16;
    let mut names = layers;
    names.push(land::WATER.into());
    let mut spots = Vec::with_capacity(size[0] * size[1]);
    let mut covered = 0;
    for j in 0..size[1] {
        for i in 0..size[0] {
            let [x, z] = scene.spot(lo[0] + i as i32 * every, lo[1] + j as i32 * every);
            let (Some(k), Some(height)) = (seen.nearest(x, z), seen.height(x, z)) else {
                spots.push(Spot::default());
                continue;
            };
            if hidden(x, z) {
                covered += 1;
                spots.push(Spot::default());
                continue;
            }
            spots.push(Spot {
                height: Some(up(height)),
                cover: Some(match seen.water[k] {
                    Some(_) => wet,
                    None => seen.cover(k) as u16,
                }),
                water: seen.water[k].map(up),
            });
        }
    }
    if spots.iter().all(|s| s.height.is_none()) {
        return Err("none of the generator's land lies there".into());
    }

    let end = [0, 1].map(|a| lo[a] + size[a] as i32 * every);
    let inside = |at: [i32; 2]| (0..2).all(|a| (lo[a]..end[a]).contains(&at[a]));
    let mut marks: BTreeMap<String, Mark> = BTreeMap::new();
    for thing in &seen.things {
        let at = scene.column(thing.at[0], thing.at[2]);
        let layer = terrain.map(|t| &t.scatter[thing.layer]);
        let Some(layer) = layer.filter(|_| inside(at)) else {
            continue;
        };
        if !wish.things.is_empty() && !wish.things.iter().any(|n| alike(n, &layer.name)) {
            continue;
        }
        let mark = marks.entry(layer.name.clone()).or_insert_with(|| Mark {
            tall: (1, 1),
            ..Mark::default()
        });
        mark.at.push([at[0], up(thing.at[1]).round() as i32, at[1]]);
        let step = f64::from(scene.spec.metres);
        mark.sized(
            f64::from(thing.given),
            (f64::from(layer.radius) / step).max(0.5),
        );
    }

    let mut stamps = Vec::new();
    for b in &seen.built {
        let at = scene.column(b.at[0], b.at[2]);
        let wanted =
            wish.stamps.is_empty() || wish.stamps.iter().any(|(path, _)| *path == b.prefab);
        if wanted && inside(at) {
            stamps.push(Stamped {
                stamp: b.prefab.clone(),
                at: [at[0], up(b.at[1]).round() as i32, at[1]],
                turn: (b.turn / std::f32::consts::FRAC_PI_2)
                    .round()
                    .rem_euclid(4.0) as u8,
            });
        }
    }
    let mut assumed = Vec::new();
    if covered > 0 {
        assumed.push("the ground under roads and buildings is unknown".to_string());
    }
    if !scene.spec.wear.is_empty() {
        assumed.push("weather already wore this land".to_string());
    }
    Ok(Evidence {
        source: "world".into(),
        note: wish.note.clone(),
        assumed,
        shown: Shown::Land(Land {
            origin: lo,
            size,
            scale: every,
            level: true,
            names,
            spots,
            marks: Some(marks),
        }),
        soil: BTreeMap::new(),
        rock: None,
        water: None,
        stamps,
    })
}

/// The project's private files, and the assets a graph names.
struct Kept<'a> {
    dir: &'a Path,
    metres: f32,
}

impl Files for Kept<'_> {
    fn text(&self, path: &str) -> Result<String, String> {
        private::text(self.dir, path).map_err(|e| format!("{path}: {e}"))
    }

    fn picture(&self, path: &str) -> Result<Picture, String> {
        let picture = private::picture(self.dir, path).map_err(|e| format!("{path}: {e}"))?;
        Ok(Picture {
            width: picture.width() as usize,
            height: picture.height() as usize,
            rgba: picture.into_raw(),
        })
    }

    fn asset(&self, path: &str) -> Result<String, String> {
        worldgen::read_graph(Some(self.dir), path)
    }

    fn prefabs(&self, paths: &[String]) -> Result<Prefabs, String> {
        rooms(Some(self.dir), paths, self.metres)
    }
}

fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v[key].as_array().into_iter().flatten()
}

fn word<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("").trim()
}

/// Keeps an example.
pub(super) fn capture(place: Place, owner: &Actor, args: &Value) -> Result<Value, String> {
    let dir = place.dir.ok_or("Save the project first")?;
    let mut terrain = owner
        .components
        .terrain()
        .ok_or("A World generator grows on a Terrain: add one to its actor")?
        .clone();
    let from = &args["from"];
    let files = Kept {
        dir,
        metres: owner.components.worldgen().map_or(1.0, |w| w.metres),
    };
    match word(from, "kind") {
        // Another graph's land has that graph's own layers.
        "graph" => {
            terrain = TerrainSpec::default();
            adopt(&mut terrain, &files.asset(word(from, "file"))?);
        }
        "map" | "view" => {
            let names = list(from, "legend").map(|l| word(l, "block").to_string());
            let ground = names.filter(|n| !alike(n, land::WATER) && !alike(n, "sky"));
            admit(&mut terrain, ground.collect(), Vec::new());
        }
        _ => {}
    }
    ask::capture(&Scene::new(place, owner, terrain, 0.0), args, &files)
}

/// Fits a graph to examples.
pub(super) fn fit(place: Place, owner: &Actor, args: &Value) -> Result<Value, String> {
    let dir = place.dir.ok_or("Save the project first")?;
    let mut terrain = owner
        .components
        .terrain()
        .ok_or("A World generator grows on a Terrain: add one to its actor")?
        .clone();
    let files = Kept {
        dir,
        metres: owner.components.worldgen().map_or(1.0, |w| w.metres),
    };
    // An earlier match asks what it asked then.
    let old: Option<Value> = match word(args, "again") {
        "" => None,
        path => serde_json::from_str(&files.text(path)?).ok(),
    };
    let asked = old.as_ref().map_or(args, |old| &old["ask"]);
    let stand_in = |name: String| {
        let given = list(asked, "blocks").find(|b| word(b, "example") == name);
        let given = given.map(|b| word(b, "use")).filter(|u| !u.is_empty());
        given.map_or(name, str::to_string)
    };
    // A layer the Terrain lacks comes with the match, as it does when a
    // graph that names one is grown.
    let (mut grounds, mut things, mut top) = (Vec::new(), Vec::new(), 0.0f64);
    if word(asked, "start") == "file" {
        let path = match word(asked, "file") {
            "" => &owner.components.worldgen().ok_or("Nothing to match")?.graph,
            path => path,
        };
        adopt(&mut terrain, &files.asset(path)?);
    }
    for example in list(asked, "examples") {
        let path = word(example, "file");
        if path.is_empty() {
            continue;
        }
        let evidence = Evidence::read(&files.text(path)?).map_err(|e| format!("{path}: {e}"))?;
        match evidence.shown {
            Shown::Land(seen) => {
                let shown = |name: &str| {
                    let n = seen.cover(name);
                    n.is_some() && seen.spots.iter().any(|s| s.cover == n)
                };
                let named = seen.names.iter().filter(|n| *n != land::WATER && shown(n));
                grounds.extend(named.cloned());
                let marks = seen.marks.iter().flatten();
                things.extend(
                    marks
                        .filter(|(_, m)| m.model.is_some())
                        .map(|(n, _)| n.clone()),
                );
                if seen.level {
                    top = seen
                        .spots
                        .iter()
                        .filter_map(|s| s.height)
                        .fold(top, f64::max);
                }
            }
            Shown::View(view) => {
                let of = view.shares.into_iter().map(|(name, _)| name);
                grounds.extend(of.filter(|n| !alike(n, land::WATER) && !alike(n, "sky")));
            }
        }
    }
    let [grounds, things] = [grounds, things].map(|l| l.into_iter().map(stand_in).collect());
    admit(&mut terrain, grounds, things);
    let scene = Scene::new(place, owner, terrain, top * 1.5);
    let mut answer = ask::fit(&scene, args, &files)?;
    if answer["output"].is_string() {
        let lines = answer["summary"].as_str().unwrap_or_default();
        let next = "Create it, pick it as the generator's graph, then grow it.";
        answer["summary"] = format!("{lines}\n{next}").into();
    }
    Ok(answer)
}
