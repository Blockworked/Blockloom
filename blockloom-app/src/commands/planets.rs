//! Planets in the editor. Every edit is one undo step of the ordinary
//! document, made from the planet as it stands now, so an edit that was
//! meant for an older one is laid over what came since or turned down by
//! name, and never puts the older one back.

use super::{auto_save, emit, lock, push_undo, sync_runtime};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use blockloom_core::components::ActorComponent;
use blockloom_core::planet::kernel::doc::{Act, Feature, Kind, Site};
use blockloom_core::planet::kernel::edit::{Change, change};
use blockloom_core::planet::kernel::starter::Starter;
use blockloom_core::planet::kernel::volume::Volume;
use blockloom_core::planet::kernel::{Ground, check, sphere};
use blockloom_core::planet::{Planet, Stands, actor_standing, find, in_scene, new_body, troubles};
use blockloom_core::project::Project;
use blockloom_core::scene::Mode;
use blockloom_protocol::PlanetWatch;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

const NO_PROJECT: &str = "No project is open: open or create one on the Dashboard";

/// What the Planets panel has open and in hand.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Bench {
    pub(crate) watch: PlanetWatch,
    pub(crate) hand: Hand,
}

/// What a stroke over the ground does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tool {
    #[default]
    Raise,
    Lower,
    Level,
    Soften,
    PaintShore,
    PaintLow,
    PaintRock,
    PaintSnow,
    Dig,
    Fill,
    /// Puts a new landmark down.
    Feature,
    /// Moves the chosen landmark or dig site there.
    Move,
    /// Makes the scene stand there.
    Stand,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Hand {
    pub tool: Tool,
    /// Metres from the middle to the edge.
    pub size: f64,
    /// Metres to raise or lower, or a share of the way for softening.
    pub amount: f64,
    /// The landmark `Feature` puts down.
    pub kind: Kind,
    /// The one `Move` moves.
    pub chosen: String,
}

impl Default for Hand {
    fn default() -> Self {
        Self {
            tool: Tool::default(),
            size: 20.0,
            amount: 4.0,
            kind: Kind::default(),
            chosen: String::new(),
        }
    }
}

/// What the world should show, as the project stands.
pub(crate) fn watch(s: &AppState) -> PlanetWatch {
    let Some(project) = s.project() else {
        return PlanetWatch::default();
    };
    let bench = &s.planets;
    let mut watch = bench.watch.clone();
    if watch
        .body
        .as_ref()
        .is_some_and(|b| find(project, b).is_none())
    {
        return PlanetWatch::default();
    }
    watch.brush = bench.hand.size;
    watch
}

/// For the Problems panel.
pub(crate) fn problems(project: &Project) -> Vec<(&'static str, String)> {
    let used = blockloom_core::planet::used(project);
    let severity = if used { "error" } else { "warning" };
    let mut all: Vec<_> = (troubles(project).into_iter())
        .map(|line| (severity, format!("{line}. Open it in Planets")))
        .collect();
    for planet in &project.planets {
        for trouble in check::check(planet) {
            if !trouble.stops {
                all.push(("warning", format!("{}: {}", planet.name, trouble.say)));
            }
        }
    }
    all
}

fn missing(project: &Project, body: &str) -> String {
    let all: Vec<_> = (project.planets.iter())
        .map(|p| format!("{} ({})", p.name, p.body))
        .collect();
    if all.is_empty() {
        return "This project has no planets: make one with create-planet".into();
    }
    format!("There is no planet {body}: use one of {}", all.join(", "))
}

/// A planet by its body id, or by name when only one has it.
fn planet_of<'a>(project: &'a Project, body: &str) -> Result<&'a Planet, String> {
    if let Some(planet) = find(project, body) {
        return Ok(planet);
    }
    let named: Vec<_> = project.planets.iter().filter(|p| p.name == body).collect();
    match named[..] {
        [one] => Ok(one),
        _ => Err(missing(project, body)),
    }
}

/// A name none of the others has.
fn name_for(project: &Project, wish: &str) -> String {
    let wish = if wish.trim().is_empty() {
        "Planet"
    } else {
        wish.trim()
    };
    let taken = |name: &str| project.planets.iter().any(|p| p.name == name);
    if !taken(wish) {
        return wish.into();
    }
    (2..)
        .map(|k| format!("{wish} {k}"))
        .find(|name| !taken(name))
        .expect("numbers don't run out")
}

/// One undoable edit of the project.
fn edit<T>(
    s: &mut AppState,
    app: &AppHandle,
    change: impl FnOnce(&mut Project) -> Result<T, String>,
) -> Result<T, String> {
    let mut next = s.project().ok_or(NO_PROJECT)?.clone();
    if next.checkpoint.is_some() {
        return Err("Checkpoint rooms cannot hold planets: make another project for them".into());
    }
    let out = change(&mut next)?;
    push_undo(s);
    if let Some(project) = s.project_mut() {
        *project = next;
    }
    auto_save(s);
    sync_runtime(s);
    emit(app, s);
    Ok(out)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Wish {
    pub name: String,
    pub starter: Starter,
    pub radius: f64,
    pub seed: Option<u32>,
    /// Stands it in the open scene too.
    pub add: bool,
    pub at: [f64; 2],
}

impl Default for Wish {
    fn default() -> Self {
        Self {
            name: String::new(),
            starter: Starter::default(),
            radius: 2000.0,
            seed: None,
            add: true,
            at: [20.0, 0.0],
        }
    }
}

pub(crate) fn create(state: &SharedState, app: &AppHandle, wish: Wish) -> Result<Value, String> {
    let mut s = lock(state)?;
    let out = edit(&mut s, app, |project| {
        if wish.add && project.world.mode != Mode::ThreeD {
            return Err("Planets are 3D: open or make a 3D scene, or use add: false".into());
        }
        let seed = (wish.seed).unwrap_or_else(|| 1 + project.planets.len() as u32 * 7);
        let name = name_for(project, &wish.name);
        let mut planet = wish.starter.planet(&name, wish.radius, seed);
        planet.body = new_body();
        if let Some(why) = check::stops(&planet) {
            return Err(why);
        }
        let body = planet.body.clone();
        // A scene stands on one planet. The next one made for it goes into
        // its sky, round the one that is there.
        let scene = project.active_scene();
        let ground = in_scene(scene)
            .find(|(_, p)| p.stands == Stands::Here)
            .and_then(|(_, p)| find(project, &p.body))
            .map(|p| (p.body.clone(), p.radius));
        let stands = if ground.is_some() {
            Stands::Sky
        } else {
            Stands::Here
        };
        let room = in_scene(scene).count() < blockloom_core::planet::MOST_IN_SCENE;
        if let Some((around, radius)) = ground.filter(|_| wish.add) {
            planet.motion.around = around;
            planet.motion.distance = (radius + planet.radius) * 4.0;
            planet.motion.year = 2400.0;
            planet.motion.along = (project.planets.len() as f64 * 0.17).fract();
            planet.motion.slant = 12.0;
        }
        blockloom_core::celestial::take_in(project, &planet);
        project.planets.push(planet);
        let actor = if wish.add && room {
            Some(stand(project, &body, wish.at, stands)?)
        } else {
            None
        };
        Ok(
            json!({"body": body, "name": name, "actor": actor, "stands": actor.is_some().then_some(stands)}),
        )
    })?;
    open(&mut s, app, out["body"].as_str().unwrap_or_default());
    Ok(out)
}

/// The panel and the scene turn to a planet.
fn open(s: &mut AppState, app: &AppHandle, body: &str) {
    s.planets.watch.body = Some(body.to_string());
    s.planets.hand.chosen.clear();
    app.publish(s);
}

pub(crate) fn copy(
    state: &SharedState,
    app: &AppHandle,
    body: &str,
    name: &str,
) -> Result<Value, String> {
    let mut s = lock(state)?;
    let out = edit(&mut s, app, |project| {
        let mut planet = planet_of(project, body)?.clone();
        let wish = if name.trim().is_empty() {
            &planet.name
        } else {
            name
        };
        planet.name = name_for(project, wish);
        planet.body = new_body();
        let out = json!({"body": planet.body, "name": planet.name});
        project.planets.push(planet);
        Ok(out)
    })?;
    open(&mut s, app, out["body"].as_str().unwrap_or_default());
    Ok(out)
}

/// Takes a planet out of the project. One that a scene still shows stays
/// unless `force` takes it out of the scenes too.
pub(crate) fn remove(
    state: &SharedState,
    app: &AppHandle,
    body: &str,
    force: bool,
) -> Result<(), String> {
    let mut s = lock(state)?;
    edit(&mut s, app, |project| {
        let planet = planet_of(project, body)?;
        let (body, name) = (planet.body.clone(), planet.name.clone());
        let mut scenes = Vec::new();
        for scene in &project.scenes {
            if in_scene(scene).any(|(_, p)| p.body == body) {
                scenes.push(scene.name.clone());
            }
        }
        if (project.celestial.as_ref()).is_some_and(|s| s.body(&body).is_some()) {
            return Err(format!(
                "{name} is in the star system: take it out of there first"
            ));
        }
        if let Some(moon) = project.planets.iter().find(|p| p.motion.around == body) {
            return Err(format!(
                "{} goes round {name}: change what it goes round first",
                moon.name
            ));
        }
        if !scenes.is_empty() && !force {
            return Err(format!(
                "{name} is in {}: take it out of there first, or use force",
                scenes.join(" and ")
            ));
        }
        for scene in &mut project.scenes {
            let gone: Vec<String> = (in_scene(scene).filter(|(_, p)| p.body == body))
                .map(|(a, _)| a.id.clone())
                .collect();
            for id in gone {
                scene.remove_actor(&id);
            }
        }
        project.planets.retain(|p| p.body != body);
        Ok(())
    })
}

/// Lays changes over a planet in order, all or none of them.
pub(crate) fn alter(
    state: &SharedState,
    app: &AppHandle,
    body: &str,
    changes: Vec<Change>,
) -> Result<Value, String> {
    let mut s = lock(state)?;
    let made = alter_in(&mut s, app, body, changes)?;
    Ok(json!({ "made": made }))
}

fn alter_in(
    s: &mut AppState,
    app: &AppHandle,
    body: &str,
    changes: Vec<Change>,
) -> Result<Vec<String>, String> {
    if changes.is_empty() {
        return Err("There is nothing to change: give at least one change".into());
    }
    let planet = planet_of(s.project().ok_or(NO_PROJECT)?, body)?;
    let body = planet.body.clone();
    let mut next = planet.clone();
    let mut made = Vec::new();
    for one in changes {
        let id;
        (next, id) = change(&next, one)?;
        if !id.is_empty() {
            made.push(id);
        }
    }
    if next == *planet {
        return Ok(made);
    }
    edit(s, app, |project| {
        if let Some(slot) = project.planets.iter_mut().find(|p| p.body == body) {
            *slot = next;
        }
        Ok(())
    })?;
    Ok(made)
}

/// Stands a planet in the open scene so that the ground at a place is at
/// the scene's origin. The one that was there already is moved.
pub(crate) fn add(
    state: &SharedState,
    app: &AppHandle,
    body: &str,
    at: [f64; 2],
    stands: Stands,
) -> Result<Value, String> {
    let mut s = lock(state)?;
    let actor = edit(&mut s, app, |project| {
        let body = planet_of(project, body)?.body.clone();
        stand(project, &body, at, stands)
    })?;
    Ok(json!({ "actor": actor }))
}

fn stand(
    project: &mut Project,
    body: &str,
    at: [f64; 2],
    stands: Stands,
) -> Result<String, String> {
    if project.world.mode != Mode::ThreeD {
        return Err("Planets are 3D: open or make a 3D scene".into());
    }
    if !(-90.0..=90.0).contains(&at[0]) || !at[1].is_finite() {
        return Err("Use a latitude of -90 to 90 and a longitude in degrees".into());
    }
    let planet = planet_of(project, body)?.clone();
    if let Some(why) = check::stops(&planet) {
        return Err(why);
    }
    let ground = Ground::new(Arc::new(planet.clone()));
    let mut made = actor_standing(&planet, at, &ground);
    let scene = project.active_scene_mut();
    let old = (in_scene(scene).find(|(_, p)| p.body == planet.body)).map(|(a, _)| a.id.clone());
    let id = match old.and_then(|id| scene.actor_mut(&id)) {
        Some(actor) => {
            let (from, to) = (made.placement(), actor.components.placement_mut());
            (to.position, to.rotation) = (from.position, from.rotation);
            actor.id.clone()
        }
        None => scene.add_actor(std::mem::replace(
            &mut made,
            blockloom_core::project::Actor::blank("", Mode::ThreeD),
        )),
    };
    let actor = scene.actor_mut(&id).ok_or("The planet's actor is gone")?;
    let spec = actor.components.planet().cloned().unwrap_or_default();
    actor.components.insert(ActorComponent::Planet {
        planet: blockloom_core::planet::PlanetSpec { stands, ..spec },
    });
    let most = blockloom_core::planet::MOST_IN_SCENE;
    if in_scene(scene).count() > most {
        return Err(format!(
            "A scene holds up to {most} planets: take one out of it"
        ));
    }
    Ok(id)
}

/// What is wrong with a planet, and what it comes to.
pub(crate) fn look(state: &SharedState, body: &str) -> Result<Value, String> {
    let (planet, scenes) = {
        let s = lock(state)?;
        let project = s.project().ok_or(NO_PROJECT)?;
        let planet = planet_of(project, body)?.clone();
        let scenes: Vec<String> = (project.scenes.iter())
            .filter(|scene| in_scene(scene).any(|(_, p)| p.body == planet.body))
            .map(|scene| scene.name.clone())
            .collect();
        (planet, scenes)
    };
    let (stops, odd): (Vec<_>, Vec<_>) = check::check(&planet).into_iter().partition(|t| t.stops);
    let facts = stops.is_empty().then(|| {
        let ground = Ground::new(Arc::new(planet.clone()));
        json!({
            "highest": ground.highest().round(),
            "lowest": ground.lowest().round(),
            "round": (planet.radius * std::f64::consts::TAU).round(),
            "levels": ground.finest,
            "cell": blockloom_core::planet::kernel::ground::cell_width(planet.radius, ground.finest),
        })
    });
    Ok(json!({
        "planet": planet,
        "problems": stops,
        "warnings": odd,
        "facts": facts,
        "scenes": scenes,
    }))
}

pub(crate) fn watch_planet(
    state: &SharedState,
    app: &AppHandle,
    watch: PlanetWatch,
) -> Result<(), String> {
    let mut s = lock(state)?;
    if let Some(body) = &watch.body {
        planet_of(s.project().ok_or(NO_PROJECT)?, body)?;
    }
    if s.planets.watch.body != watch.body {
        s.planets.hand.chosen.clear();
    }
    s.planets.watch = watch;
    app.publish(&mut s);
    Ok(())
}

pub(crate) fn hold(state: &SharedState, app: &AppHandle, hand: Hand) -> Result<(), String> {
    if !(0.5..=20_000.0).contains(&hand.size) {
        return Err("Use a size of 0.5 to 20000 metres".into());
    }
    let mut s = lock(state)?;
    s.planets.hand = hand;
    app.publish(&mut s);
    Ok(())
}

/// What the tool in hand does over latitudes and longitudes, for those who
/// have no pointer.
pub(crate) fn stroke_at(
    state: &SharedState,
    app: &AppHandle,
    body: &str,
    along: &[[f64; 2]],
) -> Result<Value, String> {
    let mut s = lock(state)?;
    let planet = planet_of(s.project().ok_or(NO_PROJECT)?, body)?.clone();
    let ground = Ground::new(Arc::new(planet));
    let points: Vec<[f64; 3]> = (along.iter())
        .map(|at| {
            let way = sphere::from_lat_lon(*at);
            (way * (ground.radius() + ground.height(way))).to_array()
        })
        .collect();
    stroke(&mut s, app, body, &points)
}

/// The Planet tool went over the ground: does what is in hand there.
pub(crate) fn stroke(
    s: &mut AppState,
    app: &AppHandle,
    body: &str,
    points: &[[f64; 3]],
) -> Result<Value, String> {
    let hand = s.planets.hand.clone();
    let planet = planet_of(s.project().ok_or(NO_PROJECT)?, body)?.clone();
    let along: Vec<_> = (points.iter())
        .map(|p| sphere::unit((*p).into()))
        .filter(|p| p.is_finite())
        .collect();
    let Some(last) = along.last().copied() else {
        return Err("The stroke went over no ground".into());
    };
    let at = sphere::lat_lon(last);
    let ways: Vec<[f64; 3]> = along.iter().map(|p| p.to_array()).collect();
    let paint = |act, amount| Change::Stroke {
        act,
        size: hand.size,
        amount,
        along: ways.clone(),
    };
    let share = hand.amount.clamp(0.0, 1.0);
    let changes = match hand.tool {
        Tool::Raise => vec![paint(Act::Raise, hand.amount)],
        Tool::Lower => vec![paint(Act::Raise, -hand.amount)],
        Tool::Level => {
            let first = Ground::new(Arc::new(planet.clone())).height(along[0]);
            vec![paint(Act::Level, first)]
        }
        Tool::Soften => vec![paint(Act::Soften, share)],
        Tool::PaintShore => vec![paint(Act::PaintShore, 1.0)],
        Tool::PaintLow => vec![paint(Act::PaintLow, 1.0)],
        Tool::PaintRock => vec![paint(Act::PaintRock, 1.0)],
        Tool::PaintSnow => vec![paint(Act::PaintSnow, 1.0)],
        Tool::Dig | Tool::Fill => digs(&planet, points, hand.tool == Tool::Fill, hand.size)?,
        Tool::Feature => vec![Change::Feature {
            feature: Feature {
                name: format!("{:?}", hand.kind),
                kind: hand.kind,
                at,
                size: hand.size,
                height: hand.amount,
                ..Feature::default()
            },
        }],
        Tool::Move => {
            let list = if planet.sites.iter().any(|s| s.id == hand.chosen) {
                "sites"
            } else {
                "features"
            };
            if hand.chosen.is_empty() {
                return Err("Choose a landmark or dig site in Planets first".into());
            }
            vec![Change::Set {
                at: format!("{list}.{}.at", hand.chosen),
                to: json!(at),
            }]
        }
        Tool::Stand => {
            let actor = edit(s, app, |project| stand(project, body, at, Stands::Here))?;
            return Ok(json!({ "actor": actor }));
        }
    };
    let made = alter_in(s, app, &planet.body, changes)?;
    Ok(json!({ "made": made }))
}

/// Digs along points, in a dig site that is there or in a new one.
fn digs(
    planet: &Planet,
    points: &[[f64; 3]],
    fill: bool,
    size: f64,
) -> Result<Vec<Change>, String> {
    let ground = Ground::new(Arc::new(planet.clone()));
    let first = points[0].into();
    let mut changes = Vec::new();
    let inside = (ground.dug()).find(|v| v.holds(first, 0.0)).cloned();
    let (site, volume) = match inside {
        Some(volume) => (volume.id.clone(), volume),
        None => {
            let mut site = Site {
                // The id `change` gives the next thing that is made.
                id: format!("s{}", planet.made + 1),
                at: sphere::lat_lon(sphere::unit(first)),
                down: (size * 4.0).clamp(16.0, 40.0),
                up: (size * 3.0).clamp(16.0, 40.0),
                ..Site::default()
            };
            let volume = Volume::new(&ground, &site)
                .map_err(|why| format!("A dig site doesn't fit there. {why}"))?;
            let id = std::mem::take(&mut site.id);
            changes.push(Change::Site { site });
            (id, Arc::new(volume))
        }
    };
    let held: Vec<[f64; 3]> = (points.iter())
        .map(|p| (*p).into())
        .filter(|p| volume.holds(*p, 0.0))
        .map(|p| volume.local(p))
        .collect();
    for k in 0..held.len().max(2) - 1 {
        changes.push(Change::Dig {
            site: site.clone(),
            fill,
            from: held[k],
            to: *held.get(k + 1).unwrap_or(&held[k]),
            size,
        });
    }
    Ok(changes)
}

/// Writes a planet to a file of its own, whole or not at all.
pub(crate) fn export(state: &SharedState, body: &str, path: &str) -> Result<Value, String> {
    let planet = {
        let s = lock(state)?;
        planet_of(s.project().ok_or(NO_PROJECT)?, body)?.clone()
    };
    let mut path = std::path::PathBuf::from(path);
    if path.extension().is_none() {
        path.set_extension("blockplanet");
    }
    blockloom_core::files::write_atomic(&path, planet.write())?;
    Ok(json!({ "path": path }))
}

/// Brings a planet in from a file. One with the body id of a planet that is
/// here takes its place with `replace`, and otherwise becomes another one.
pub(crate) fn import(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    replace: bool,
) -> Result<Value, String> {
    let text = std::fs::read_to_string(Path::new(path))
        .map_err(|e| format!("{path} can't be read: {e}"))?;
    let mut planet = Planet::read(&text)?;
    if planet.body.trim().is_empty() {
        planet.body = new_body();
    }
    if let Some(why) = check::stops(&planet) {
        return Err(format!("{path}: {why}"));
    }
    let mut s = lock(state)?;
    let out = edit(&mut s, app, |project| {
        let here = project.planets.iter().position(|p| p.body == planet.body);
        match here {
            Some(k) if replace => project.planets[k] = planet.clone(),
            here => {
                if here.is_some() {
                    planet.body = new_body();
                }
                planet.name = name_for(project, &planet.name);
                project.planets.push(planet.clone());
            }
        }
        Ok(json!({"body": planet.body, "name": planet.name}))
    })?;
    open(&mut s, app, out["body"].as_str().unwrap_or_default());
    Ok(out)
}
