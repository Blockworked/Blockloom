//! World generators in a running game. A scene ships with the world saved in
//! it, so an ordinary game grows nothing. One that asks for a new world every
//! run grows it here when the run starts, before anything reads the project,
//! and holds the files it made in memory. From there on it is a project like
//! any other. An integrated server is told the seeds and grows the same one.

use crate::bridge;
use crate::engine::Engine;
use bevy::asset::io::{AssetReader, AssetReaderError, AssetSourceBuilder, PathStream, VecReader};
use bevy::prelude::*;
use blockloom_core::components::ActorComponent;
use blockloom_core::project::{Project, Scene};
use blockloom_core::value::Evaluated;
use blockloom_core::vfs;
use blockloom_core::worldgen::{Growth, Place, grow};
use blockloom_protocol::RuntimeMessage;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The asset source of files a run made for itself.
const HELD: &str = "held";

/// Lets the asset server find what [`vfs::hold`] holds. Goes in before the
/// asset plugin.
pub(crate) fn add_source(app: &mut App) {
    use bevy::asset::AssetApp;
    let reader = || Box::new(HeldFiles) as Box<dyn bevy::asset::io::ErasedAssetReader>;
    app.register_asset_source(HELD, AssetSourceBuilder::new(reader));
}

/// Where the asset server finds a file: on disk, or among those held.
pub(crate) fn asset_path(file: PathBuf) -> bevy::asset::AssetPath<'static> {
    match vfs::held(&file) {
        Some(_) => bevy::asset::AssetPath::from(vfs::key(&file)).with_source(HELD),
        None => file.into(),
    }
}

struct HeldFiles;

impl AssetReader for HeldFiles {
    async fn read<'a>(&'a self, path: &'a Path) -> Result<VecReader, AssetReaderError> {
        match vfs::held(path) {
            Some(bytes) => Ok(VecReader::new(bytes.to_vec())),
            None => Err(AssetReaderError::NotFound(path.to_path_buf())),
        }
    }

    async fn read_meta<'a>(&'a self, path: &'a Path) -> Result<VecReader, AssetReaderError> {
        Err(AssetReaderError::NotFound(path.to_path_buf()))
    }

    async fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<Box<PathStream>, AssetReaderError> {
        Err(AssetReaderError::NotFound(path.to_path_buf()))
    }

    async fn is_directory<'a>(&'a self, _path: &'a Path) -> Result<bool, AssetReaderError> {
        Ok(false)
    }
}

/// Every generator that asks for a new world, as its scene and its actor.
fn asking(project: &Project) -> Vec<(String, String)> {
    let of = |scene: &Scene| -> Vec<(String, String)> {
        let actors = scene.actors.iter();
        actors
            .filter(|a| a.components.worldgen().is_some_and(|w| w.each_run))
            .map(|a| (scene.id.clone(), a.id.clone()))
            .collect()
    };
    project.scenes.iter().flat_map(of).collect()
}

/// A seed nobody has had: short enough to write down.
fn fresh() -> i64 {
    use std::hash::{BuildHasher, Hasher};
    let now = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |t| t.as_nanos() as u64);
    // The hasher's own keys are random, where there is anything random.
    let mut roll = std::hash::RandomState::new().build_hasher();
    roll.write_u64(now);
    (roll.finish() % 1_000_000_000) as i64 + 1
}

/// What grew last, by everything it was grown from. A client and its server
/// share a process on a desktop, and grow the same world a moment apart.
static LAST: Mutex<Vec<(u64, Arc<Growth>)>> = Mutex::new(Vec::new());

fn grow_once(place: Place, id: &str, seed: i64) -> Result<Arc<Growth>, String> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    let scene = serde_json::to_vec(place.actors).map_err(|e| e.to_string())?;
    (place.dir, id, seed, scene).hash(&mut hasher);
    let key = hasher.finish();
    let mut last = LAST.lock().map_err(|e| e.to_string())?;
    if let Some((_, growth)) = last.iter().find(|(k, _)| *k == key) {
        return Ok(growth.clone());
    }
    let growth = Arc::new(grow(place, id, Some(seed))?);
    last.truncate(3);
    last.insert(0, (key, growth.clone()));
    Ok(growth)
}

/// Grows what asks for a new world, before a run reads the project. The
/// project as it was authored waits in `engine.authored`.
pub(crate) fn begin(engine: &mut Engine) {
    let asking = asking(&engine.project);
    if asking.is_empty() {
        return;
    }
    let say = |message: String| {
        bridge::send(&RuntimeMessage::Error {
            actor: String::new(),
            message,
        });
    };
    if engine.project.multiplayer.enabled {
        say("A multiplayer game plays the world saved in its scene, so every player stands on the same land".into());
        return;
    }
    let started = web_time::Instant::now();
    let mut project = engine.project.clone();
    let told = std::mem::take(&mut engine.world_seeds);
    let mut shared = std::collections::HashMap::<String, i64>::new();
    let mut files = Vec::new();
    for (scene, id) in asking {
        let Some(scene) = project.scene_mut(&scene) else {
            continue;
        };
        let from = scene
            .actors
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| a.components.worldgen())
            .map(|w| w.seed_from.clone())
            .unwrap_or_default();
        let own = || {
            let kept = match engine.variables.read("", &from) {
                Evaluated::Number(n) if !from.is_empty() => n as i64,
                Evaluated::Text(t) if !from.is_empty() => t.trim().parse().unwrap_or(0),
                _ => 0,
            };
            if kept == 0 { fresh() } else { kept }
        };
        let seed = match told.get(&id) {
            Some(seed) => *seed,
            // Generators that share a variable share its seed.
            None if from.is_empty() => own(),
            None => *shared.entry(from.clone()).or_insert_with(own),
        };
        let place = Place {
            dir: engine.project_dir.as_deref(),
            actors: &scene.actors,
        };
        match grow_once(place, &id, seed) {
            Ok(growth) => {
                growth.apply(&mut scene.actors);
                files.extend(growth.files.iter().cloned());
                engine.world_seeds.insert(id.clone(), seed);
                let grown = scene.actors.iter_mut().find(|a| a.id == id);
                if let Some(ActorComponent::Worldgen { worldgen }) =
                    grown.and_then(|a| a.components.get_mut("Worldgen"))
                {
                    // Whoever this project is handed to plays it as it is.
                    worldgen.each_run = false;
                }
            }
            // The saved world is still a world.
            Err(why) => say(format!(
                "Couldn't grow a new world, so this run plays the saved one: {why}"
            )),
        }
    }
    let keep: HashSet<String> = files.iter().map(|(path, _)| path.clone()).collect();
    let dir = engine.project_dir.clone().unwrap_or_default();
    vfs::hold(&dir, files);
    vfs::release(&dir, |path| keep.contains(path));
    let scripted = |p: &Project| {
        let actors = p.scenes.iter().flat_map(|s| &s.actors);
        let scripted = actors.filter(|a| !a.graph.strands.is_empty());
        scripted.map(|a| a.id.clone()).collect::<HashSet<_>>()
    };
    // Compiled blocks only know the actors they were compiled with.
    if scripted(&project) != scripted(&engine.project) {
        engine.logic = None;
    }
    let authored = std::mem::replace(&mut engine.project, project);
    engine.authored = Some(Box::new(authored));
    info!(
        "grew a new world in {:.0} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
}

/// Tells the blocks which seed they play on.
pub(crate) fn tell_seeds(engine: &Engine) {
    let actors = engine.project.scenes.iter().flat_map(|s| &s.actors);
    for worldgen in actors.filter_map(|a| a.components.worldgen()) {
        if let Some(grown) = &worldgen.grown
            && !worldgen.seed_from.is_empty()
        {
            let seed = Evaluated::Number(grown.seed as f64);
            engine.variables.write("", &worldgen.seed_from, seed);
        }
    }
}

/// Puts the project back as it was authored.
pub(crate) fn restore(engine: &mut Engine) {
    let Some(authored) = engine.authored.take() else {
        return;
    };
    let scene = std::mem::take(&mut engine.project.active_scene);
    engine.project = *authored;
    if engine.project.scene(&scene).is_some() {
        engine.project.active_scene = scene;
    }
}
