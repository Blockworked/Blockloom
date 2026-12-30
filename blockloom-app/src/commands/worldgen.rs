//! World generation for scenes: the World generation panel of a scene that
//! has a World generator, and growing one into the scene.
//!
//! The panel is the one a plugin declares, out of the same schemas (see
//! `worldgen/tools.json`), so a cube world and a scene are generated through
//! one editor. What a plugin's own player answers for a cube world is
//! answered here, beside the editor, for a scene.

mod fitting;
mod preview;

use super::{auto_save, emit, lock, project_dir, push_undo, sync_runtime};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use blockloom_core::components::ActorComponent;
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::Visual;
use blockloom_core::terrain::store;
use blockloom_core::worldgen::kernel::{catalog, edit};
use blockloom_core::worldgen::{self, Form, Place};
use blockloom_plugin_api::schema::{CommandSchema, Contributions};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::LazyLock;

/// Where the panel says it comes from, like a plugin's id.
pub(crate) const ID: &str = "blockloom.worldgen";

const GROW: &str = "worldgen.grow";
const USE: &str = "worldgen.use";
/// The commands of these tools that change the scene.
pub(super) const CHANGES: [&str; 2] = [GROW, USE];

static TOOLS: LazyLock<Contributions> = LazyLock::new(|| {
    serde_json::from_str(include_str!("worldgen/tools.json")).expect("the worldgen tools parse")
});

/// The panels a project has for its World generators: none without one.
pub(crate) fn tools(project: &Project) -> Option<&'static Contributions> {
    generators(project).next().map(|_| &*TOOLS)
}

/// A command of these tools, by `plugin/name`.
pub(crate) fn command(name: &str) -> Option<&'static CommandSchema> {
    TOOLS.command(name.strip_prefix(ID)?.strip_prefix('/')?)
}

/// The generators of the open scene.
fn generators(project: &Project) -> impl Iterator<Item = &Actor> {
    let actors = project.actors.iter();
    actors.filter(|a| a.components.contains("Worldgen"))
}

/// The lists its choices offer.
pub(crate) fn choices(project: &Project) -> Value {
    let mut layers: Vec<&str> = Vec::new();
    let mut wet = false;
    for actor in generators(project) {
        let spec = actor.components.worldgen();
        match (spec.map(|w| w.form), actor.visual()) {
            (Some(Form::Side | Form::Above), Some(Visual::Tilemap { tilemap })) => {
                layers.extend(tilemap.autotiles.iter().map(|set| set.name.as_str()));
                continue;
            }
            (Some(Form::Solid), _) => {
                let surfaces = spec.iter().flat_map(|w| &w.surfaces);
                layers.extend(surfaces.map(|s| s.name.as_str()));
            }
            _ => {
                let terrain = actor.components.terrain();
                let all = terrain.iter().flat_map(|t| &t.layers);
                layers.extend(all.map(|l| l.name.as_str()));
            }
        }
        wet = true;
    }
    if wet {
        layers.push("water");
    }
    let things: Vec<&str> = generators(project)
        .filter_map(|a| a.components.terrain())
        .flat_map(|t| t.scatter.iter().map(|l| l.name.as_str()))
        .collect();
    json!({"blocks": layers, "things": things})
}

/// The part of the project a question is about, so an answer to an older
/// one can be told apart.
pub(super) fn scene_of(project: &Project) -> Value {
    json!({"actors": project.actors})
}

/// Answers a question of the panel. `scene` is [`scene_of`] the project.
pub(super) fn answer(dir: &Path, scene: &Value, op: &str, args: &Value) -> Result<Value, String> {
    if op == "worldgen.catalog" {
        return Ok(catalog::to_json());
    }
    let actors: Vec<Actor> =
        serde_json::from_value(scene["actors"].clone()).map_err(|e| e.to_string())?;
    let owner = picked(&actors, args)?;
    let spec = owner.components.worldgen().ok_or(NO_GENERATOR)?;
    let place = Place {
        dir: Some(dir),
        actors: &actors,
    };
    let names = |text: &str| worldgen::names(place, &owner.id, text);
    let world = |text: &str| {
        let names = names(text);
        move |name: &str| {
            let same = |known: &str| known.eq_ignore_ascii_case(name);
            same("air") || names.as_ref().is_ok_and(|n| n.resolve(name).is_ok())
        }
    };
    // Which names are known hangs on the draft: a first look is added for
    // every layer it asks for.
    let read = |path: &str| worldgen::read_graph(Some(dir), path);
    let compile = |text: &str| worldgen::compile(place, &owner.id, text);
    let mut asked = edit::World {
        file: &spec.graph,
        read: &read,
        knows: &|_| true,
        compile: &compile,
    };
    match op {
        "reference.capture" => return fitting::capture(place, owner, args),
        "reference.match" => return fitting::fit(place, owner, args),
        _ => {}
    }
    let (text, source) = edit::text(args, &asked)?;
    match op {
        "worldgen.preview" => {
            let mut answer = preview::answer(place, owner, &text, args)?;
            answer["source"] = source;
            Ok(answer)
        }
        _ => {
            let knows = world(&text);
            asked.knows = &knows;
            edit::answer(op, args, &asked)
        }
    }
}

const NO_PROJECT: &str = "No project is open: open or create one on the Dashboard";
const NO_GENERATOR: &str = "That actor has no World generator: add the component to it first";

fn picked<'a>(actors: &'a [Actor], args: &Value) -> Result<&'a Actor, String> {
    match args["actor"].as_str().filter(|id| !id.is_empty()) {
        Some(id) => actors
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| "That actor isn't in this scene".to_string()),
        None => actors
            .iter()
            .find(|a| a.components.contains("Worldgen"))
            .ok_or_else(|| "Add a World generator to an actor of this scene first".to_string()),
    }
}

/// Runs one of [`CHANGES`] from the panel's own arguments.
pub(super) fn change(
    state: &SharedState,
    app: &AppHandle,
    op: &str,
    args: &Value,
) -> Result<Value, String> {
    if op == USE {
        let id = {
            let s = lock(state)?;
            let project = s.project().ok_or(NO_PROJECT)?;
            picked(&project.actors, args)?.id.clone()
        };
        let path = args["file"].as_str().unwrap_or("").to_string();
        use_graph(state, app, id, path.clone())?;
        return Ok(json!({"summary": format!("{path} grows the next time you grow it.")}));
    }
    let text = args["seed"].as_str().unwrap_or("").trim();
    let seed = match text {
        "" => None,
        text => Some(text.parse().map_err(|_| "a seed is a whole number")?),
    };
    let actor = args["actor"].as_str().filter(|id| !id.is_empty());
    grow_world(state, app, actor.map(str::to_string), seed)
}

/// `grow-world`: grows a generator into the scene, as one undo step. A new
/// `seed` becomes the generator's own.
pub(crate) fn grow_world(
    state: &SharedState,
    app: &AppHandle,
    actor_id: Option<String>,
    seed: Option<i64>,
) -> Result<Value, String> {
    let (dir, actors, id, before) = {
        let s = lock(state)?;
        ready(&s)?;
        let project = s.project().ok_or(NO_PROJECT)?;
        let id = picked(&project.actors, &json!({"actor": actor_id}))?
            .id
            .clone();
        (project_dir(&s)?, project.actors.clone(), id, moment(&s))
    };
    // It takes a while on big land, so nobody waits on the project for it.
    let started = std::time::Instant::now();
    let place = Place {
        dir: Some(&dir),
        actors: &actors,
    };
    let growth = worldgen::grow(place, &id, seed)?;
    store::put(&dir, &growth.files)?;

    let mut s = lock(state)?;
    ready(&s)?;
    if moment(&s) != before || project_dir(&s)? != dir {
        return Err("The project changed while the world grew: grow it again".into());
    }
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        growth.apply(&mut project.actors);
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    let mut answer = json!(growth.report);
    answer["actor"] = id.into();
    answer["ms"] = json!(started.elapsed().as_millis() as u64);
    answer["summary"] = summary(&growth.report).into();
    Ok(answer)
}

/// `add-land`: a new graph to start from, an actor that grows it and what it
/// grew, as one undo step. The graph's file stays after an undo, as any new
/// asset does.
pub(crate) fn add_land(
    state: &SharedState,
    app: &AppHandle,
    form: Option<Form>,
    name: Option<String>,
) -> Result<Value, String> {
    let mut s = lock(state)?;
    ready(&s)?;
    let dir = project_dir(&s)?;
    let project = s.project().ok_or(NO_PROJECT)?;
    if !project.world.mode.is_3d() {
        return Err(
            "Land grows on a Tilemap in a 2D scene: add one, then use-worldgen-graph".into(),
        );
    }
    let form = form.unwrap_or_default();
    let (stem, called, text) = match form {
        Form::Terrain => ("land", "Land", include_str!("worldgen/land.blockgen")),
        Form::Solid => ("crags", "Crags", include_str!("worldgen/crags.blockgen")),
        Form::Side | Form::Above => {
            return Err("Tiles grow on a Tilemap: add one, then use-worldgen-graph".into());
        }
    };
    let path = (1..)
        .map(|n| match n {
            1 => format!("assets/worlds/{stem}.blockgen"),
            n => format!("assets/worlds/{stem}-{n}.blockgen"),
        })
        .find(|path| !dir.join(path).exists())
        .ok_or("There is no name left for the graph")?;
    let mut actor = Actor::blank(
        name.filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| called.into()),
        project.world.mode,
    );
    actor.components.remove("Look");
    let id = actor.id.clone();
    if form == Form::Terrain {
        let mut terrain = blockloom_core::terrain::TerrainSpec::default();
        terrain.normalize();
        actor.components.insert(ActorComponent::Terrain { terrain });
    }
    actor.components.insert(ActorComponent::Worldgen {
        worldgen: Box::new(worldgen::Worldgen {
            graph: path.clone(),
            form,
            ..Default::default()
        }),
    });
    let mut actors = project.actors.clone();
    actors.push(actor);
    let place = Place {
        dir: Some(&dir),
        actors: &actors,
    };
    let growth = worldgen::grow_from(place, &id, None, Some(text))?;
    blockloom_core::files::write_atomic(&dir.join(&path), text)?;
    store::put(&dir, &growth.files)?;
    super::reindex(&dir);
    growth.apply(&mut actors);

    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        project.actors = actors;
    }
    s.selected_actor = Some(id.clone());
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(json!({"actor": id, "graph": path, "summary": summary(&growth.report)}))
}

fn ready(s: &AppState) -> Result<(), String> {
    match s.running || s.paused {
        true => Err("Stop the game to grow a world".into()),
        false => Ok(()),
    }
}

/// Moves on every edit and undo, and names the scene.
fn moment(s: &AppState) -> Option<(u64, String)> {
    let open = s.open.as_ref()?;
    Some((
        open.tracker.generation,
        open.project.active_scene().id.clone(),
    ))
}

/// What a growth came to, in a few lines.
pub(super) fn summary(report: &worldgen::Report) -> String {
    let unit = if report.tiles { "tiles" } else { "metres" };
    let mut lines = vec![format!(
        "Seed {}. Ground from {:.0} to {:.0} {unit}.",
        report.seed, report.ground[0], report.ground[1]
    )];
    let covers: Vec<String> = report
        .covers
        .iter()
        .filter(|(_, share)| *share >= 0.005)
        .map(|(name, share)| format!("{name} {:.0}%", share * 100.0))
        .collect();
    if !covers.is_empty() {
        lines.push(format!("Covered by {}.", covers.join(", ")));
    }
    if report.water >= 0.005 {
        lines.push(format!("{:.0}% under water.", report.water * 100.0));
    }
    let mut on: Vec<String> = report
        .things
        .iter()
        .map(|(name, n)| format!("{n} {name}"))
        .collect();
    for (n, what) in [(report.buildings, "building"), (report.rivers, "river")] {
        if n > 0 {
            on.push(format!("{n} {what}{}", if n == 1 { "" } else { "s" }));
        }
    }
    if !on.is_empty() {
        lines.push(format!("On it: {}.", on.join(", ")));
    }
    for way in &report.ways {
        lines.push(format!(
            "{}: {:.0} {unit}, {:.0}% at its steepest.",
            way.name,
            way.metres,
            way.steepest * 100.0
        ));
    }
    if report.yours > 0 {
        lines.push(format!("Left as you changed them: {}.", report.yours));
    }
    if report.strokes > 0.0005 {
        lines.push(format!(
            "Brush strokes laid back over {:.1}% of the ground.",
            report.strokes * 100.0
        ));
    }
    lines.extend(report.notes.iter().cloned());
    lines.join("\n")
}

/// The generators whose land isn't what their graph, file and seed grow now.
pub(crate) fn stale(project: &Project, dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for scene in &project.scenes {
        for actor in &scene.actors {
            let Some(spec) = actor.components.worldgen() else {
                continue;
            };
            let place = format!("\"{}\" in {}", actor.name, scene.name);
            if spec.graph.is_empty() {
                out.push(format!(
                    "{place} has a World generator with no graph: pick one"
                ));
                continue;
            }
            let here = Place {
                dir: Some(dir),
                actors: &scene.actors,
            };
            let compiled = worldgen::read_graph(Some(dir), &spec.graph)
                .and_then(|text| worldgen::compile(here, &actor.id, &text));
            match (compiled, &spec.grown) {
                (Err(why), _) => out.push(format!("{place} can't grow: {why}")),
                (Ok(_), None) => out.push(format!("{place} hasn't grown its world yet")),
                (Ok(graph), Some(grown))
                    if grown.seed != spec.seed
                        || grown.graph != format!("{:016x}", graph.generator_id()) =>
                {
                    out.push(format!(
                        "{place} has a graph or seed that changed since it grew: grow it again"
                    ));
                }
                _ => {}
            }
        }
    }
    out
}

/// Sets which graph a generator reads, making one on its actor if it has
/// none. One on a Tilemap grows its tiles, and one with nothing to grow on
/// gets a Terrain.
pub(crate) fn use_graph(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    path: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let path = blockloom_core::assets::normalize(&path).unwrap_or(path);
    worldgen::read_graph(Some(&dir), &path)?;
    let project = s.project().ok_or(NO_PROJECT)?;
    let mut actor = project
        .actor(&actor_id)
        .ok_or("That actor isn't in this scene: pick one from the actor list")?
        .clone();
    let map = matches!(actor.visual(), Some(Visual::Tilemap { .. }));
    let fresh = || worldgen::Worldgen {
        form: if map { Form::Side } else { Form::Terrain },
        ..Default::default()
    };
    let mut spec = actor.components.worldgen().cloned().unwrap_or_else(fresh);
    spec.graph = path;
    if spec.form == Form::Terrain && !actor.components.contains("Terrain") {
        let mut terrain = blockloom_core::terrain::TerrainSpec::default();
        terrain.normalize();
        actor.components.insert(ActorComponent::Terrain { terrain });
    }
    let worldgen = Box::new(spec);
    actor
        .components
        .insert(ActorComponent::Worldgen { worldgen });
    push_undo(&mut s);
    if let Some(there) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) {
        *there = actor;
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}
