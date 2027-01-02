//! The project's star system in the editor. Every edit is one undo step of
//! the ordinary document. What is worked out ahead says which system it is
//! of, and is thrown away when that one has changed meanwhile.

use super::{auto_save, emit, lock, push_undo, sync_runtime};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use blockloom_core::celestial::kernel::check::stops;
use blockloom_core::celestial::kernel::edit::{Edit, edit as edited};
use blockloom_core::celestial::kernel::run::Run;
use blockloom_core::celestial::kernel::{forecast, orbit, starter};
use blockloom_core::celestial::view::{Ask, Watch};
use blockloom_core::celestial::{self, System};
use blockloom_core::project::Project;
use blockloom_protocol::EditorMessage;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const NO_PROJECT: &str = "No project is open: open or create one on the Dashboard";
const NO_SYSTEM: &str = "This project has no star system: make one with create-star-system";
/// Pairs of bodies a look ahead works out at most, some seconds of it.
const LOOK: u64 = 60_000_000;
/// Eclipses told of one post.
const ECLIPSES: usize = 4;

/// For the Problems panel.
pub(crate) fn problems(project: &Project) -> Vec<(&'static str, String)> {
    let used = celestial::used(project);
    (celestial::check(project).into_iter())
        .map(|t| {
            let severity = if t.stops && used { "error" } else { "warning" };
            (severity, format!("{}. Open it in Star system", t.say))
        })
        .collect()
}

/// What the world should show, as the project stands.
pub(crate) fn watch(s: &AppState) -> Watch {
    let there = s.project().is_some_and(|p| p.celestial.is_some());
    if there {
        s.system_watch.clone()
    } else {
        Watch::default()
    }
}

fn change<T>(
    s: &mut AppState,
    app: &AppHandle,
    change: impl FnOnce(&mut Project) -> Result<T, String>,
) -> Result<T, String> {
    let mut next = s.project().ok_or(NO_PROJECT)?.clone();
    if next.checkpoint.is_some() {
        return Err(
            "Checkpoint rooms can't hold a star system: make another project for it".into(),
        );
    }
    let out = change(&mut next)?;
    if s.project() == Some(&next) {
        return Ok(out);
    }
    push_undo(s);
    if let Some(project) = s.project_mut() {
        *project = next;
    }
    auto_save(s);
    sync_runtime(s);
    emit(app, s);
    Ok(out)
}

/// Makes a star with the project's planets round it. They are moved by
/// gravity from then on, and what their own Motion says is kept for when the
/// system is turned off or taken out.
pub(crate) fn create(state: &SharedState, app: &AppHandle) -> Result<Value, String> {
    let mut s = lock(state)?;
    change(&mut s, app, |project| {
        if project.celestial.is_some() {
            return Err("This project has a star system already: change that one".into());
        }
        if project.planets.is_empty() {
            return Err("A star system needs a planet to stand on: make one in Planets".into());
        }
        let grounds: Vec<_> = project.planets.iter().map(celestial::ground_of).collect();
        let system = starter::around(&grounds);
        let out = json!({"bodies": system.bodies.iter().map(|b| &b.id).collect::<Vec<_>>()});
        project.celestial = Some(system);
        celestial::validate(project)?;
        Ok(out)
    })
}

pub(crate) fn remove(state: &SharedState, app: &AppHandle) -> Result<(), String> {
    let mut s = lock(state)?;
    change(&mut s, app, |project| {
        project.celestial.take().map(|_| ()).ok_or(NO_SYSTEM.into())
    })
}

/// Lays changes over the system in order, all or none of them. With a digest
/// only over the system that it is of.
pub(crate) fn alter(
    state: &SharedState,
    app: &AppHandle,
    changes: Vec<Edit>,
    of: Option<String>,
) -> Result<Value, String> {
    if changes.is_empty() {
        return Err("There is nothing to change: give at least one change".into());
    }
    let mut s = lock(state)?;
    if of.is_some_and(|of| picture(&s).is_ok_and(|(.., now)| now.to_string() != of)) {
        return Err(
            "The star system changed since: look at it again with check-star-system".into(),
        );
    }
    let made = change(&mut s, app, |project| {
        let mut made = Vec::new();
        let mut next = project.celestial.clone().ok_or(NO_SYSTEM)?;
        for one in &changes {
            if let Edit::Body { body } = one
                && !body.id.is_empty()
                && blockloom_core::planet::find(project, &body.id).is_none()
            {
                return Err(format!(
                    "No planet has the id {}: leave the id out for a body without ground",
                    body.id
                ));
            }
            let id;
            (next, id) = edited(&next, one)?;
            if !id.is_empty() {
                made.push(id);
            }
        }
        project.celestial = Some(next);
        Ok(made)
    })?;
    Ok(json!({ "made": made }))
}

/// What a look goes by: the system as it runs, who has ground, and a number
/// that changes with either.
fn picture(s: &AppState) -> Result<(System, Vec<String>, u64), String> {
    let project = s.project().ok_or(NO_PROJECT)?;
    let mut on = project.clone();
    on.celestial.as_mut().ok_or(NO_SYSTEM)?.on = true;
    let system = celestial::resolved(&on).ok_or(NO_SYSTEM)?;
    let digest = system.digest();
    Ok((system, celestial::grounded(project), digest))
}

/// What is wrong with the system, and what its numbers come to.
pub(crate) fn look(state: &SharedState) -> Result<Value, String> {
    let (system, project, digest) = {
        let s = lock(state)?;
        let (system, _, digest) = picture(&s)?;
        (system, s.project().ok_or(NO_PROJECT)?.clone(), digest)
    };
    let (stopping, odd): (Vec<_>, Vec<_>) = celestial::check(&project)
        .into_iter()
        .partition(|t| t.stops);
    let say = |all: Vec<celestial::Trouble>| -> Vec<Value> {
        (all.into_iter())
            .map(|t| json!({"about": t.about, "field": t.field, "say": t.say}))
            .collect()
    };
    let facts = (stops(&system).is_none())
        .then(|| orbit::begin(&system).ok())
        .flatten()
        .map(|front| {
            let facts = |(k, body): (usize, &celestial::kernel::doc::Body)| {
                let around = match &body.start {
                    celestial::kernel::doc::Start::Orbit(o) => {
                        system.bodies.iter().position(|b| b.id == o.around)
                    }
                    _ => None,
                };
                let round = around.and_then(|a| {
                    let way = front.places[k].from(&front.places[a], f64::MAX)?;
                    let v = |k: usize| glam(&front.speed[k * 3..k * 3 + 3]);
                    let pull = celestial::kernel::doc::G * (body.mass + system.bodies[a].mass);
                    orbit::shape(way, v(k) - v(a), pull).round
                });
                let surface = starter::surface(body.mass, body.radius);
                json!({
                    "id": body.id,
                    "surface": surface,
                    "escape": (2.0 * surface * body.radius).sqrt(),
                    "round": round,
                })
            };
            system
                .bodies
                .iter()
                .enumerate()
                .map(facts)
                .collect::<Vec<_>>()
        });
    Ok(json!({
        "digest": digest.to_string(),
        "problems": say(stopping),
        "warnings": say(odd),
        "facts": facts,
    }))
}

fn glam(v: &[f64]) -> celestial::kernel::glam::DVec3 {
    celestial::kernel::glam::DVec3::new(v[0], v[1], v[2])
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Far {
    pub seconds: f64,
    pub points: usize,
    /// The body everybody is seen from. Empty for the system's middle.
    pub around: String,
}

impl Default for Far {
    fn default() -> Self {
        Self {
            seconds: 1200.0,
            points: 256,
            around: String::new(),
        }
    }
}

/// Where everybody would go if nobody did anything, and the next eclipses at
/// each post. Takes a while, so the project stays free meanwhile; an edit in
/// that time makes the answer worth nothing and it is turned down.
pub(crate) fn preview(state: &SharedState, far: Far) -> Result<Value, String> {
    if !(far.seconds > 0.0 && far.seconds <= 1e9) {
        return Err("Look 1 second to 1 billion seconds ahead".into());
    }
    let (system, grounded, digest) = picture(&*lock(state)?)?;
    let run = Run::new(Arc::new(system.clone()), grounded)?;
    let around = Some(far.around.as_str()).filter(|a| !a.is_empty());
    let ahead = forecast::ahead(&run, around, far.seconds, far.points, LOOK);
    let eclipses: Vec<Value> = (system.posts.iter())
        .map(|post| {
            let found = forecast::eclipses(
                &run,
                &post.body,
                post.at,
                far.seconds,
                ECLIPSES,
                LOOK / system.posts.len().max(1) as u64,
            );
            let (next, why) = match found {
                Ok(next) => (next, None),
                Err(why) => (Vec::new(), Some(why)),
            };
            json!({"post": post.id, "name": post.name, "next": next, "unknown": why})
        })
        .collect();
    if picture(&*lock(state)?)?.2 != digest {
        return Err("The star system changed while this was worked out: look again".into());
    }
    Ok(json!({
        "kind": "forecast",
        "digest": digest.to_string(),
        "ahead": ahead,
        "eclipses": eclipses,
    }))
}

pub(crate) fn watch_system(
    state: &SharedState,
    app: &AppHandle,
    watch: Watch,
) -> Result<(), String> {
    if !(0.0..=1e9).contains(&watch.ahead) {
        return Err("Look 0 to 1 billion seconds ahead".into());
    }
    let mut s = lock(state)?;
    s.system_watch = watch;
    app.publish(&mut s);
    Ok(())
}

/// Asks the system of the running game for something. Nothing of it gets
/// into the project.
pub(crate) fn ask(state: &SharedState, ask: Ask) -> Result<(), String> {
    let mut s = lock(state)?;
    if !celestial::used(s.project().ok_or(NO_PROJECT)?) {
        return Err(NO_SYSTEM.into());
    }
    let playing = s.running;
    let runtime = s.runtime.as_mut().filter(|_| playing);
    let sent = runtime.is_some_and(|r| r.send(&EditorMessage::AskSystem(ask)));
    if sent {
        Ok(())
    } else {
        Err("Nothing is playing: press Play first".into())
    }
}

pub(crate) fn export(state: &SharedState, path: &str) -> Result<Value, String> {
    let system = {
        let s = lock(state)?;
        let project = s.project().ok_or(NO_PROJECT)?;
        project.celestial.clone().ok_or(NO_SYSTEM)?
    };
    let mut path = PathBuf::from(path);
    if path.extension().is_none() {
        path.set_extension("blocksystem");
    }
    blockloom_core::files::write_atomic(&path, system.write())?;
    Ok(json!({ "path": path }))
}

/// Brings a system in from a file. One that is here is only replaced when
/// asked to.
pub(crate) fn import(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    replace: bool,
) -> Result<(), String> {
    let text = std::fs::read_to_string(Path::new(path))
        .map_err(|e| format!("{path} can't be read: {e}"))?;
    let system = System::read(&text)?;
    if let Some(why) = stops(&system) {
        return Err(format!("{path}: {why}"));
    }
    let mut s = lock(state)?;
    change(&mut s, app, |project| {
        if project.celestial.is_some() && !replace {
            return Err("This project has a star system: use replace to put this one there".into());
        }
        project.celestial = Some(system);
        Ok(())
    })
}
