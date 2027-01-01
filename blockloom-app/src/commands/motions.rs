//! Examples of motion in the editor: a creator shows how a prop should move,
//! gets ordinary settings that bring it there, sees them played in the real
//! game beside the example, and puts them in or turns them down.
//!
//! What was seen stays under `references/`, where no build looks. Playing
//! takes a while, so nobody waits on the project for it, and putting values
//! in is refused when the scene or the example moved on meanwhile.

mod clip;
pub(crate) mod fields;
mod files;
mod next;
mod play;

use super::{auto_save, emit, lock, project_dir, push_undo, sync_runtime};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use blockloom_core::motions::{self, DIR, EXTENSION, current, same};
use blockloom_core::physics::side;
use blockloom_core::physics::watch::{Ask, Cast, SOLID, Test};
use blockloom_core::project::Project;
use blockloom_core::scene::Mode;
use blockloom_motion::direct::Mix;
use blockloom_motion::example::{
    Applied, Basis, Clip, FORMAT, Follows, Leave, Load, Made, Motion, Prop, Range, Role, Start,
    Touches, Track, Trial, Unit,
};
use blockloom_motion::film::Film;
use blockloom_motion::hold::{Against, Case, Heard, Place, ready as readied, usual_near};
use blockloom_motion::report::{Match, Standing, said, weigh};
use blockloom_motion::search::{Candidate, Found, Job, MOST, Origin, find};
use blockloom_motion::{Quantity, Reach, Recipe, Run, Stage, round};
use play::{Game, Player};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const NO_PROJECT: &str = "No project is open: open or create one on the Dashboard";
const MOVED_ON: &str = "The example changed meanwhile: look at it again, then go on";
/// The most edits of an example that can be taken back.
const BACK: usize = 60;

/// What is going on with a project's examples.
#[derive(Default)]
pub(crate) struct Desk {
    /// Documents as they were before an edit, by path.
    before: Vec<(PathBuf, Box<Motion>)>,
    /// The runtime, still up with a scene in it.
    warm: Option<(String, Player)>,
    /// Goes played, the most there can be, and how near the best is.
    progress: Option<(usize, usize, f64)>,
    stop: Arc<AtomicBool>,
}

impl std::fmt::Debug for Desk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Desk").finish_non_exhaustive()
    }
}

pub(crate) type Shared = Arc<Mutex<Desk>>;

/// How a candidate moved in a trial, for drawing it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Curve {
    values: Vec<f32>,
    landings: Vec<u32>,
}

/// By candidate, then by trial.
type Curves = BTreeMap<String, BTreeMap<String, Curve>>;

/// A match as it is kept.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    engine: String,
    #[serde(rename = "match")]
    found: Match,
    curves: Curves,
    /// What the prop had then. Putting a match in doesn't change that.
    was: Recipe,
}

fn place(state: &SharedState) -> Result<(PathBuf, Shared), String> {
    let s = lock(state)?;
    if s.project().is_none() {
        return Err(NO_PROJECT.into());
    }
    Ok((project_dir(&s)?, s.motions.clone()))
}

fn locked(desk: &Shared) -> std::sync::MutexGuard<'_, Desk> {
    desk.lock().unwrap_or_else(|e| e.into_inner())
}

fn moved(state: &SharedState, app: &AppHandle) -> Result<(), String> {
    let mut s = lock(state)?;
    s.motions_moved += 1;
    emit(app, &mut s);
    Ok(())
}

/// What a scene is to physics. With a recipe, the settings in it are left
/// out, so putting one in doesn't make the match it came from an old one.
fn scene_sum(
    project: &Project,
    prop: &Prop,
    follows: Follows,
    but: Option<&Recipe>,
) -> Result<String, String> {
    let mut project = project.clone();
    if let Some(but) = but {
        fields::put(&mut project, prop, follows, but)?;
    }
    let scene = project.scene(&prop.scene);
    let scene = scene.ok_or("The scene of this example is gone: pick another prop for it")?;
    // The first three only say where, and a lamp may go anywhere.
    let solid = |name: &str| SOLID[3..].contains(&name);
    let holds: Vec<&str> = scene.actors.iter().filter_map(|a| a.parent()).collect();
    let all: Vec<Value> = scene
        .actors
        .iter()
        .filter(|a| a.components.iter().any(|c| solid(c.name())) || holds.contains(&a.id.as_str()))
        .map(|a| {
            let own = a.components.iter().filter(|c| SOLID.contains(&c.name()));
            json!([a.id, own.collect::<Vec<_>>()])
        })
        .collect();
    let world = &scene.world;
    let whole = json!([
        env!("CARGO_PKG_VERSION"),
        prop,
        all,
        project.physics,
        world.gravity,
        world.fixed_rate,
    ]);
    Ok(files::hash(whole.to_string().as_bytes()))
}

/// Of everything a match hangs on.
fn key(project: &Project, motion: &Motion) -> Result<String, String> {
    let middle: Recipe = motion
        .sought()
        .into_iter()
        .map(|q| (q, if q == Quantity::Rest { 0.0 } else { 0.5 }))
        .collect();
    let scene = scene_sum(project, &motion.prop, motion.follows, Some(&middle))?;
    let trials: Vec<Value> = motion
        .trials
        .iter()
        .filter(|t| !t.off)
        .map(|t| json!([t.id, t.role, t.track.sha256, t.lift, t.start, t.load]))
        .collect();
    let ranges: Vec<Value> = motion
        .sought()
        .into_iter()
        .map(|q| json!([q, motion.range(q)]))
        .collect();
    let whole = json!([scene, trials, ranges, motion.near]);
    Ok(files::hash(whole.to_string().as_bytes()))
}

fn where_to(project: &Project, prop: &Prop) -> Place {
    let rate = project.scene(&prop.scene).map(|s| s.world.fixed_rate);
    Place {
        // It is kept as a 32-bit number, and 60 is 60.
        rate: f64::from(rate.unwrap_or(60.0)),
        flat: project.world.mode == Mode::TwoD,
    }
}

/// An example with everything it takes to play it.
struct Set {
    motion: Motion,
    project: Project,
    dir: PathBuf,
    runtime: PathBuf,
    key: String,
    learn: Vec<Case>,
    check: Vec<Case>,
    unused: Vec<(String, String)>,
}

fn cases(
    dir: &Path,
    path: &str,
    motion: &Motion,
    place: Place,
) -> Vec<(String, Result<Case, String>)> {
    let on = motion.trials.iter().filter(|t| !t.off);
    on.map(|trial| {
        let case = files::track(dir, path, &trial.track)
            .and_then(|track| readied(motion, trial, &track, place));
        (trial.id.clone(), case)
    })
    .collect()
}

fn gather(state: &SharedState, path: &str) -> Result<Set, String> {
    let (dir, _) = place(state)?;
    let motion = files::open(&dir, path)?;
    let (project, runtime) = {
        let s = lock(state)?;
        let project = s.project().cloned().ok_or(NO_PROJECT)?;
        (project, play::runtime(&s)?)
    };
    fields::fits(&project, &motion.prop, motion.follows)?;
    let (mut learn, mut check, mut unused) = (vec![], vec![], vec![]);
    let place = where_to(&project, &motion.prop);
    for (id, case) in cases(&dir, path, &motion, place) {
        match case {
            Ok(case) if case.role == Role::Learn => learn.push(case),
            Ok(case) => check.push(case),
            Err(why) => unused.push((id, why)),
        }
    }
    Ok(Set {
        key: key(&project, &motion)?,
        motion,
        project,
        dir,
        runtime,
        learn,
        check,
        unused,
    })
}

impl Set {
    /// The runtime with this scene in it, the one that is up if it has.
    fn player(&self, desk: &Shared) -> Result<(String, Player), String> {
        let prop = &self.motion.prop;
        let sum = scene_sum(&self.project, prop, self.motion.follows, None)?;
        let sum = format!("{}|{sum}", self.runtime.display());
        match locked(desk).warm.take() {
            Some((own, player)) if own == sum => Ok((own, player)),
            _ => {
                let player = Player::start(&self.runtime, &self.project, prop, &self.dir)?;
                Ok((sum, player))
            }
        }
    }

    fn game<'a>(&'a self, player: &'a mut Player, cases: &[Case]) -> Game<'a> {
        Game {
            player,
            project: &self.project,
            motion: &self.motion,
            tests: cases.iter().map(play::test).collect(),
        }
    }

    fn no_learning(&self) -> String {
        match self.unused.first() {
            Some((id, why)) => {
                let name = self.motion.trial(id).map_or(id.as_str(), |t| &t.name);
                format!("{name} can't be used. {why}")
            }
            None => "There is no trial to learn from: record, draw or add one first".into(),
        }
    }
}

fn curves(cases: &[Case], runs: &[Run]) -> BTreeMap<String, Curve> {
    let all = cases.iter().zip(runs);
    all.map(|(case, run)| {
        let least = (blockloom_motion::HOP * case.rate).round() as u32;
        let values = run.values.iter().map(|v| (v * 1e4).round() / 1e4);
        let curve = Curve {
            values: values.collect(),
            landings: run
                .landings
                .iter()
                .filter(|l| l.1 >= least)
                .map(|l| l.0)
                .collect(),
        };
        (case.trial.clone(), curve)
    })
    .collect()
}

/// `list-motions`.
pub(crate) fn list(state: &SharedState) -> Result<Value, String> {
    let (dir, _) = place(state)?;
    let s = lock(state)?;
    let project = s.project().ok_or(NO_PROJECT)?;
    let all: Vec<Value> = motions::all(&dir)
        .into_iter()
        .map(|path| match files::open(&dir, &path) {
            Ok(m) => json!({
                "motion": path,
                "name": m.name,
                "follows": m.follows,
                "trials": m.trials.len(),
                "actor": m.prop.actor,
                "prop": fields::actor(project, &m.prop).ok().map(|a| a.name.clone()),
                "applied": m.applied.is_some(),
            }),
            Err(why) => json!({"motion": path, "trouble": why}),
        })
        .collect();
    Ok(json!({"motions": all}))
}

fn slug(dir: &Path, name: &str) -> String {
    let word: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let word = match word.trim_matches('-') {
        "" => "motion",
        word => word,
    };
    let taken = |slug: &String| dir.join(DIR).join(slug).exists();
    std::iter::once(word.to_string())
        .chain((2..).map(|n| format!("{word}-{n}")))
        .find(|slug| !taken(slug))
        .unwrap_or_default()
}

/// `create-motion`: an empty example for an actor of the open scene.
pub(crate) fn create(
    state: &SharedState,
    app: &AppHandle,
    name: &str,
    actor: &str,
    follows: Option<Follows>,
) -> Result<Value, String> {
    let (dir, _) = place(state)?;
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the example a name".into());
    }
    let (prop, follows) = {
        let s = lock(state)?;
        let project = s.project().ok_or(NO_PROJECT)?;
        let scene = project.active_scene();
        let own = scene
            .actors
            .iter()
            .find(|a| a.id == actor || a.name == actor)
            .ok_or("That actor isn't in the open scene: pick one that is")?;
        let prop = Prop {
            scene: scene.id.clone(),
            actor: own.id.clone(),
        };
        // What holds it says what it does, unless somebody says otherwise.
        let usual = fields::usual(project, &prop);
        (prop, follows.unwrap_or(usual))
    };
    let slug = slug(&dir, name);
    let path = format!("{DIR}/{slug}/{slug}.{EXTENSION}");
    let mut motion = Motion::new(&slug, name, prop, follows);
    leave_off(state, &mut motion)?;
    files::save(&dir, &path, &motion)?;
    moved(state, app)?;
    read(state, &path)
}

/// Something that has no spring at all isn't given a weak one to explain what
/// it does, unless its author looks for one.
fn leave_off(state: &SharedState, motion: &mut Motion) -> Result<(), String> {
    let s = lock(state)?;
    let project = s.project().ok_or(NO_PROJECT)?;
    let own = motion.range(Quantity::Stiffness);
    let now = fields::now(project, &motion.prop, motion.follows);
    let none = now.is_ok_and(|now| now.get(&Quantity::Stiffness) == Some(&0.0));
    if motion.follows == Follows::Turn && none {
        motion
            .ranges
            .entry(Quantity::Stiffness)
            .or_insert(Range { on: false, ..own });
    }
    Ok(())
}

/// How often what was put in still stands in the project.
fn stands(project: &Project, applied: &Applied) -> usize {
    let all = applied.puts.iter();
    all.filter(|put| {
        let (s, a) = (&applied.scene, &applied.actor);
        let now = current(project, s, a, &put.component, &put.id, &put.field);
        now.is_some_and(|now| same(&now, &put.after))
    })
    .count()
}

fn candidate(found: &Match, one: &Candidate) -> Value {
    let name = match one.from {
        Origin::Now => "As it is now",
        Origin::Hand => "By hand",
        Origin::Direct => "Read off",
        Origin::Fitted => "Searched",
        Origin::Other => "Would do as well",
    };
    let standing = found.stands(&one.id);
    json!({
        "id": one.id,
        "name": name,
        "from": one.from,
        "recipe": one.recipe,
        "said": one.recipe.iter().map(|(q, v)| json!([q.name(), said(*q, *v)])).collect::<Vec<_>>(),
        "learn": one.learn,
        "check": one.check,
        "standing": standing,
        "says": standing.says(),
        "settled": standing.settled(),
    })
}

fn told(kept: &Kept, old: bool) -> Value {
    let found = &kept.found;
    json!({
        "key": found.key,
        "old": old,
        "standing": found.standing,
        "says": found.standing.says(),
        "next": found.standing.next(),
        "settled": found.standing.settled() && !old,
        "pick": found.found.picked().map(|c| c.id.clone()),
        "candidates": found.found.candidates.iter()
            .map(|c| candidate(found, c)).collect::<Vec<_>>(),
        "known": found.found.known,
        "plays": found.found.plays,
        "looked": found.found.looked,
        "spent": found.found.spent,
        "rate": found.rate,
        "learn": found.learn,
        "check": found.check,
        "unused": found.unused,
        "notes": found.notes,
        "ask": found.ask,
        "probe": found.probe,
        "took": found.took,
        "engine": kept.engine,
        "curves": kept.curves,
        "was": kept.was,
    })
}

fn kept(dir: &Path, path: &str) -> Option<Kept> {
    serde_json::from_str(&files::read_match(dir, path)?).ok()
}

/// `read-motion`: an example, its trials as they fit the scene, and the last
/// match if there is one.
pub(crate) fn read(state: &SharedState, path: &str) -> Result<Value, String> {
    let (dir, desk) = place(state)?;
    let motion = files::open(&dir, path)?;
    let (project, running) = {
        let s = lock(state)?;
        let project = s.project().cloned().ok_or(NO_PROJECT)?;
        (project, s.running || s.paused)
    };
    let own = where_to(&project, &motion.prop);
    let mut shown = BTreeMap::new();
    for trial in &motion.trials {
        let track = files::track(&dir, path, &trial.track);
        let case = track
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|track| readied(&motion, trial, track, own));
        let about = track.ok().map(|t| {
            json!({
                "made": t.made, "rate": t.rate, "steps": t.steps, "unit": t.unit,
                "samples": t.samples.len(), "last": t.last, "capped": t.capped,
                "touches": t.touches, "fuzz": t.fuzz, "note": t.note,
            })
        });
        let case = match case {
            Ok(case) => json!({
                "points": case.points.iter()
                    .map(|(at, v)| [at / case.rate, round_to(*v)]).collect::<Vec<_>>(),
                "landed": case.landed.as_ref()
                    .map(|all| all.iter().map(|at| at / case.rate).collect::<Vec<_>>()),
                "missed": case.missed.iter()
                    .map(|m| m.map(|at| at / case.rate)).collect::<Vec<_>>(),
                "seconds": f64::from(case.last) / case.rate,
                "start": case.start,
                "notes": case.notes,
            }),
            Err(why) => json!({"trouble": why}),
        };
        shown.insert(trial.id.clone(), json!({"track": about, "case": case}));
    }
    let clips: BTreeMap<&str, Value> = motion
        .clips
        .iter()
        .map(|own| {
            let film = &own.film;
            let seen = own.seen.as_ref().and_then(|s| files::seen(&dir, path, s));
            let trial = motion.trial(&own.trial);
            let track = trial.and_then(|t| files::track(&dir, path, &t.track).ok());
            let fresh = track.is_some_and(
                |t| matches!(&t.made, Made::Filmed { marks: m, .. } if *m == marks(film)),
            );
            let home = files::folder(path).unwrap_or_default();
            let told = json!({
                "folder": dir.join(home).join(clip::folder(film)),
                "here": dir.join(home).join(clip::picture(film, 0)).is_file(),
                "seen": seen,
                // Something was marked anew since it was followed.
                "stale": own.seen.is_some() && !fresh,
                "trouble": film.check(motion.follows).err(),
                "scale": seen.as_ref().and_then(|s| film.scale(motion.follows, s)),
                // Seconds from its first picture to when it was let go.
                "lead": seen.as_ref().and_then(|s| film.lead(motion.follows, s)).map(|l| l.0),
            });
            (own.id.as_str(), told)
        })
        .collect();
    let now = fields::now(&project, &motion.prop, motion.follows);
    let own_key = key(&project, &motion).ok();
    let last = kept(&dir, path);
    let all = motion.follows.quantities().iter().map(|(q, _)| {
        let range = motion.range(*q);
        json!({
            "quantity": q, "name": q.name(), "unit": q.unit(), "limits": q.limits(),
            "on": range.on, "lo": range.lo, "hi": range.hi, "times": q.usual().times,
            "now": now.as_ref().ok().and_then(|now| now.get(q)),
            "hand": motion.hand.get(q),
        })
    });
    let applied = motion.applied.as_ref().map(|a| {
        json!({
            "recipe": a.recipe,
            "values": a.values,
            "standing": a.standing,
            "chosen": a.chosen,
            "puts": a.puts,
            "stands": stands(&project, a),
            "of": a.puts.len(),
        })
    });
    let desk = locked(&desk);
    Ok(json!({
        "motion": path,
        "revision": motion.revision,
        "document": motion,
        "prop": fields::actor(&project, &motion.prop).ok().map(|a| a.name.clone()),
        "trouble": fields::fits(&project, &motion.prop, motion.follows).err(),
        "allowed": motion.allowed().err(),
        "settings": all.collect::<Vec<_>>(),
        "near": motion.near.unwrap_or_else(|| usual_near(motion.follows, own.flat)),
        "unit": motion.follows.unit(own.flat),
        "rate": own.rate,
        "trials": shown,
        "clips": clips,
        "look": look(&project, &motion),
        "match": last.as_ref().map(|k| told(k, own_key.as_ref() != Some(&k.found.key))),
        "applied": applied,
        "canUndo": desk.before.iter().any(|(p, _)| *p == dir.join(path)),
        "busy": desk.progress.is_some(),
        "running": running,
    }))
}

/// The prop and what is around it as somebody sees them who watches it.
fn look(project: &Project, motion: &Motion) -> Option<side::Side> {
    let scene = project.scene(&motion.prop.scene)?;
    let way = motion.way.unwrap_or_default().map(|v| v as f32);
    let watched = match motion.follows {
        Follows::Height => side::Watched::Height,
        Follows::Turn => side::Watched::Turn,
        Follows::Slide | Follows::Spring => side::Watched::Along(way),
    };
    let (mode, physics) = (project.world.mode, &project.physics);
    side::side(&scene.actors, mode, physics, &motion.prop.actor, watched)
}

fn round_to(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

/// Writes a changed example, moves its revision on and keeps the one before.
fn rework(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    revision: Option<u64>,
    change: impl FnOnce(&Path, &mut Motion) -> Result<Value, String>,
) -> Result<Value, String> {
    let (dir, desk) = place(state)?;
    let before = files::open(&dir, path)?;
    if revision.is_some_and(|r| r != before.revision) {
        return Err(MOVED_ON.into());
    }
    let mut motion = before.clone();
    let mut told = change(&dir, &mut motion)?;
    motion.check()?;
    motion.revision = before.revision + 1;
    files::save(&dir, path, &motion)?;
    {
        let mut desk = locked(&desk);
        desk.before.push((dir.join(path), Box::new(before)));
        let over = desk.before.len().saturating_sub(BACK);
        desk.before.drain(..over);
    }
    told["revision"] = motion.revision.into();
    moved(state, app)?;
    Ok(told)
}

/// `edit-motion`: changes an example's document. What was seen only comes in
/// by recording, drawing or adding a file.
pub(crate) fn edit(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    change: &Value,
    revision: Option<u64>,
) -> Result<Value, String> {
    rework(state, app, path, revision, |_, motion| {
        if !change.is_object() {
            return Err("A change is an object with the parts of the example that change".into());
        }
        let mut document = serde_json::to_value(&*motion).map_err(|e| e.to_string())?;
        // What a change leaves out of a range stays as it is, or as it usually is.
        for (key, range) in change["ranges"].as_object().into_iter().flatten() {
            let own = document["ranges"].get(key).is_some();
            if let (false, true, Ok(q)) =
                (own, range.is_object(), serde_json::from_value(json!(key)))
            {
                if document["ranges"].is_null() {
                    document["ranges"] = json!({});
                }
                document["ranges"][key] = json!(motion.range(q));
            }
        }
        super::captures::lay(&mut document, change);
        let mut next: Motion = serde_json::from_value(document)
            .map_err(|e| format!("That change doesn't fit an example: {e}"))?;
        for trial in &mut next.trials {
            let own = motion.trials.iter().find(|t| t.track == trial.track);
            let own = own.ok_or_else(|| {
                format!(
                    "What {} names wasn't brought in: record, draw or add it",
                    trial.name
                )
            })?;
            // Nobody can unsee one.
            trial.looked.clone_from(&own.looked);
        }
        for clip in &mut next.clips {
            let own = motion.clip(&clip.id);
            let own = own.ok_or("A clip has to be brought in first: add it")?;
            // What the file says of itself stands, and only following it says
            // what was seen.
            let (is, was) = (&mut clip.film, &own.film);
            is.sha256.clone_from(&was.sha256);
            is.times.clone_from(&was.times);
            (is.size, is.pictures, is.rate) = (was.size, was.pictures, was.rate);
            clip.seen.clone_from(&own.seen);
            clip.trial.clone_from(&own.trial);
        }
        if next.follows != motion.follows || next.prop != motion.prop {
            leave_off(state, &mut next)?;
        }
        next.id.clone_from(&motion.id);
        next.version = motion.version;
        next.applied.clone_from(&motion.applied);
        *motion = next;
        Ok(json!({}))
    })
}

/// `undo-motion`: takes the last change of an example's document back.
pub(crate) fn undo(state: &SharedState, app: &AppHandle, path: &str) -> Result<Value, String> {
    let (dir, desk) = place(state)?;
    let now = files::open(&dir, path)?;
    let before = {
        let mut desk = locked(&desk);
        let full = dir.join(path);
        let last = desk.before.iter().rposition(|(p, _)| *p == full);
        last.map(|n| desk.before.remove(n).1)
    };
    let mut before = *before.ok_or("There is no change of this example to take back")?;
    before.revision = now.revision + 1;
    before.applied.clone_from(&now.applied);
    for trial in &mut before.trials {
        if let Some(own) = now.trials.iter().find(|t| t.track == trial.track) {
            trial.looked.clone_from(&own.looked);
        }
    }
    files::save(&dir, path, &before)?;
    moved(state, app)?;
    Ok(json!({"revision": before.revision}))
}

/// Adds a trial with what was seen in it.
fn add(
    dir: &Path,
    path: &str,
    motion: &mut Motion,
    track: &Track,
    mut trial: Trial,
) -> Result<String, String> {
    trial.track = files::keep(dir, path, track)?;
    trial.id = (1..)
        .map(|n| format!("t{n}"))
        .find(|id| motion.trial(id).is_none())
        .unwrap_or_default();
    if trial.name.trim().is_empty() {
        trial.name = format!("Trial {}", motion.trials.len() + 1);
    }
    let id = trial.id.clone();
    motion.trials.push(trial);
    Ok(id)
}

/// What to record, and how.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Recording {
    name: String,
    seconds: f64,
    role: Role,
    /// Lets it go like this, in place of playing the scene as it is.
    start: Option<Start>,
    load: Option<Load>,
}

impl Default for Recording {
    fn default() -> Self {
        Self {
            name: String::new(),
            seconds: 4.0,
            role: Role::Learn,
            start: None,
            load: None,
        }
    }
}

/// `record-motion`: plays the scene from the start, blocks and all, and
/// keeps how the prop moved as a trial. What moves it doesn't matter.
pub(crate) fn record(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    how: Option<Recording>,
) -> Result<Value, String> {
    let how = how.unwrap_or_default();
    let (dir, _) = place(state)?;
    let motion = files::open(&dir, path)?;
    let (project, runtime) = {
        let s = lock(state)?;
        (s.project().cloned().ok_or(NO_PROJECT)?, play::runtime(&s)?)
    };
    let own = where_to(&project, &motion.prop);
    let prop = &motion.prop;
    let name = fields::actor(&project, prop)?.name.clone();
    if !(how.seconds > 0.05 && how.seconds <= 120.0) {
        return Err("A recording is from 0.05 to 120 seconds long".into());
    }
    let ticks = (how.seconds * own.rate).round() as u32;
    let mut player = Player::start(&runtime, &project, prop, &dir)?;
    let test = match how.start {
        None => Test {
            ticks,
            blocks: true,
            ..Test::default()
        },
        Some(start) => play::test(&Case {
            trial: String::new(),
            name: String::new(),
            role: how.role,
            follows: motion.follows,
            rate: own.rate,
            points: vec![],
            near: 1.0,
            fuzz: 0.0,
            last: ticks,
            capped: false,
            landed: None,
            missed: vec![],
            heed: 1.0,
            faint: 0.0,
            start: start.at.unwrap_or_default(),
            speed: start.speed,
            load: how.load,
            notes: vec![],
        }),
    };
    let seen = player.ask(&Ask {
        actor: prop.actor.clone(),
        along: play::along(&motion),
        casts: vec![Cast::default()],
        tests: vec![test],
    })?;
    let seen = seen.into_iter().flatten().next();
    let seen = seen.ok_or("The game didn't answer: try it again")?;
    if let Some(why) = &seen.trouble {
        return Err(why.clone());
    }
    let run = play::run(&seen, motion.follows);
    let samples: Vec<(u32, f64)> = run
        .values
        .iter()
        .enumerate()
        .filter(|(_, v)| v.is_finite())
        .map(|(n, v)| (n as u32, f64::from(*v)))
        .collect();
    if samples.is_empty() {
        return Err(match motion.follows {
            Follows::Turn => format!("{name} has no hinge to measure a turn about: add one"),
            _ => format!("{name} was never there while it was recorded"),
        });
    }
    let near = motion
        .near
        .unwrap_or_else(|| usual_near(motion.follows, own.flat));
    // Still on its way when time was up, so there was more to come.
    let end = &samples[samples.len().saturating_sub((own.rate / 4.0) as usize)..];
    let (lo, hi) = end.iter().fold((f64::MAX, f64::MIN), |(lo, hi), s| {
        (lo.min(s.1), hi.max(s.1))
    });
    let length = motion.follows.length();
    let least = (blockloom_motion::HOP * own.rate).round() as u32;
    let track = Track {
        version: FORMAT,
        follows: motion.follows,
        rate: Some(own.rate),
        steps: Some(own.rate),
        unit: match (length, own.flat) {
            (false, _) => Unit::Degree,
            (true, true) => Unit::Pixel,
            (true, false) => Unit::Metre,
        },
        samples,
        last: seen.ticks,
        capped: hi - lo > near / 2.0,
        touches: if motion.follows != Follows::Slide && !run.lost {
            let all = run.landings.iter().filter(|l| l.1 >= least);
            Touches::Yes {
                at: all.map(|l| l.0).collect(),
                missed: vec![],
            }
        } else {
            Touches::No
        },
        made: Made::Recorded {
            engine: env!("CARGO_PKG_VERSION").into(),
            project: project.name.clone(),
            scene: project
                .scene(&prop.scene)
                .map_or_else(String::new, |s| s.name.clone()),
            actor: name,
        },
        ..Track::default()
    };
    let speed = match motion.follows {
        Follows::Height => seen.speed[1],
        Follows::Turn => seen.spin,
        Follows::Slide | Follows::Spring => {
            let both = seen.speed.iter().zip(&seen.way);
            both.map(|(a, b)| a * b).sum()
        }
    };
    rework(state, app, path, None, |dir, motion| {
        own_word(motion);
        let trial = Trial {
            name: how.name.trim().into(),
            role: how.role,
            start: how.start.unwrap_or(Start {
                at: None,
                speed: round(f64::from(speed)),
            }),
            load: how.load,
            ..Trial::default()
        };
        hears(motion, &track);
        let id = add(dir, path, motion, &track, trial)?;
        Ok(json!({"trial": id, "capped": track.capped, "touches": track.touches}))
    })
}

/// Something that is held and hits something says how bouncy it is as well,
/// so that is looked for unless its author decided about it.
fn hears(motion: &mut Motion, track: &Track) {
    let hits = matches!(&track.touches, Touches::Yes { at, .. } if !at.is_empty());
    if hits && motion.follows.held() {
        let own = motion.range(Quantity::Bounce);
        motion
            .ranges
            .entry(Quantity::Bounce)
            .or_insert(Range { on: true, ..own });
    }
}

/// What somebody makes here themselves is theirs to use.
fn own_word(motion: &mut Motion) {
    if motion.leave.basis == Basis::Unsaid && motion.trials.is_empty() {
        motion.leave.basis = Basis::Own;
        motion.leave.share = true;
    }
}

/// Where a prop should be and when, put down by hand.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Drawing {
    /// Changes this trial in place of adding one.
    trial: Option<String>,
    name: String,
    role: Option<Role>,
    /// Seconds and a height or a turn.
    points: Vec<[f64; 2]>,
    /// The seconds it lands at. None says nothing of landings.
    landings: Option<Vec<f64>>,
    /// How long it goes on, if that is past the last point.
    seconds: f64,
}

/// `draw-motion`: a trial made of points somebody put down.
pub(crate) fn draw(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    drawn: Drawing,
) -> Result<Value, String> {
    let own = {
        let (dir, _) = place(state)?;
        let motion = files::open(&dir, path)?;
        let s = lock(state)?;
        where_to(s.project().ok_or(NO_PROJECT)?, &motion.prop)
    };
    rework(state, app, path, None, |dir, motion| {
        let instant = |t: f64| (t.max(0.0) * own.rate).round() as u32;
        let samples: BTreeMap<u32, f64> = drawn
            .points
            .iter()
            .map(|[t, v]| (instant(*t), *v))
            .collect();
        let last = samples.keys().next_back().copied().unwrap_or(0);
        let mut at: Vec<u32> = drawn
            .landings
            .iter()
            .flatten()
            .map(|t| instant(*t))
            .collect();
        at.sort_unstable();
        at.dedup();
        let track = Track {
            version: FORMAT,
            follows: motion.follows,
            rate: Some(own.rate),
            unit: match (motion.follows, own.flat) {
                (Follows::Turn, _) => Unit::Degree,
                (_, true) => Unit::Pixel,
                _ => Unit::Metre,
            },
            samples: samples.into_iter().collect(),
            last: last
                .max(instant(drawn.seconds))
                .max(at.last().copied().unwrap_or(0)),
            touches: match drawn.landings {
                Some(_) => Touches::Yes { at, missed: vec![] },
                None => Touches::No,
            },
            made: Made::Drawn,
            ..Track::default()
        };
        own_word(motion);
        let id = match &drawn.trial {
            None => {
                let trial = Trial {
                    name: drawn.name.trim().into(),
                    role: drawn.role.unwrap_or_default(),
                    ..Trial::default()
                };
                add(dir, path, motion, &track, trial)?
            }
            Some(id) => {
                let trial = motion.trials.iter_mut().find(|t| t.id == *id);
                let trial = trial.ok_or("That trial isn't there any more")?;
                if files::track(dir, path, &trial.track)?.made != Made::Drawn {
                    return Err(
                        "What was seen stays as it was: draw a trial of its own instead".into(),
                    );
                }
                trial.track = files::keep(dir, path, &track)?;
                if let Some(role) = drawn.role {
                    trial.role = role;
                }
                id.clone()
            }
        };
        Ok(json!({"trial": id}))
    })
}

/// `add-motion-files`: trials that were written down elsewhere.
pub(crate) fn add_files(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    from: Vec<PathBuf>,
    role: Option<Role>,
    wish: Option<Value>,
) -> Result<Value, String> {
    let wish: files::Wish = match wish {
        Some(wish) => serde_json::from_value(wish)
            .map_err(|e| format!("What you said of the files can't be read: {e}"))?,
        None => files::Wish::default(),
    };
    if from.is_empty() {
        return Err("Pick one file or more".into());
    }
    rework(state, app, path, None, |dir, motion| {
        let mut all = Vec::new();
        for file in &from {
            let (name, track) = files::bring(file, motion.follows, &wish)?;
            let stem = name
                .rsplit_once('.')
                .map_or(name.as_str(), |(stem, _)| stem);
            let trial = Trial {
                name: stem.into(),
                role: role.unwrap_or_default(),
                ..Trial::default()
            };
            all.push(add(dir, path, motion, &track, trial)?);
        }
        Ok(json!({"trials": all}))
    })
}

/// Of what somebody marked in a clip, to tell whether a track is from that.
fn marks(film: &Film) -> String {
    let text = serde_json::to_string(film).unwrap_or_default();
    files::hash(text.as_bytes())[..16].into()
}

/// `add-motion-clip`: brings in a local clip to follow a prop in.
pub(crate) fn add_clip(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    source: &str,
) -> Result<Value, String> {
    let (dir, _) = place(state)?;
    let home = dir.join(files::folder(path)?);
    files::open(&dir, path)?;
    let film = clip::bring(&home, Path::new(source))?;
    rework(state, app, path, None, |_, motion| {
        if let Some(own) = motion.clips.iter().find(|c| c.film.sha256 == film.sha256) {
            return Ok(json!({"clip": own.id}));
        }
        // Whose it is isn't for anybody here to guess.
        if motion.clips.is_empty() && motion.trials.is_empty() {
            motion.leave = Leave::default();
        }
        let id = (1..)
            .map(|n| format!("c{n}"))
            .find(|id| motion.clip(id).is_none())
            .unwrap_or_default();
        motion.clips.push(Clip {
            id: id.clone(),
            film,
            ..Clip::default()
        });
        Ok(json!({"clip": id}))
    })
}

/// `follow-motion-clip`: follows the mark through a clip, and makes a trial of
/// it if nothing stands against that. Done again, it changes that trial.
pub(crate) fn follow_clip(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    id: &str,
    role: Option<Role>,
) -> Result<Value, String> {
    let (dir, desk) = place(state)?;
    let motion = files::open(&dir, path)?;
    let own = motion.clip(id).ok_or("There is no such clip: add it")?;
    let (film, follows) = (own.film.clone(), motion.follows);
    let home = dir.join(files::folder(path)?);
    let (busy, stop) = Busy::new(&desk, film.pictures as usize)?;
    let mut reel = clip::Pictures {
        home: &home,
        film: &film,
    };
    let seen = film.follow(follows, &mut reel, &mut |n, of| {
        locked(&desk).progress = Some((n as usize, of as usize, f64::MAX));
        !stop.load(Ordering::Relaxed)
    })?;
    drop(busy);
    // How high it lies in the scene is how high it lies in the clip.
    let lift = match follows {
        Follows::Height => lies(state, &motion)?,
        _ => 0.0,
    };
    let track = film.track(follows, &seen, &marks(&film));
    rework(state, app, path, Some(motion.revision), |dir, motion| {
        let kept = files::keep_seen(dir, path, &seen)?;
        let mut told =
            json!({"seen": seen.places.len(), "lost": seen.lost.len(), "signs": seen.signs});
        let trial = match &track {
            Err(why) => {
                told["trouble"] = why.clone().into();
                None
            }
            Ok(track) => {
                let mut start = film.start(track).unwrap_or_default();
                start.at = start.at.map(|at| at + lift);
                hears(motion, track);
                let had = motion.clip(id).map(|c| c.trial.clone()).unwrap_or_default();
                let at = motion.trials.iter().position(|t| t.id == had);
                Some(if let Some(at) = at {
                    let source = files::keep(dir, path, track)?;
                    let own = &mut motion.trials[at];
                    (own.track, own.start, own.lift) = (source, start, lift);
                    own.role = role.unwrap_or(own.role);
                    // What is seen in it now nobody saw before.
                    own.looked.clear();
                    had
                } else {
                    let stem = film
                        .name
                        .rsplit_once('.')
                        .map_or(film.name.as_str(), |n| n.0);
                    let trial = Trial {
                        name: stem.into(),
                        role: role.unwrap_or_default(),
                        start,
                        lift,
                        ..Trial::default()
                    };
                    add(dir, path, motion, track, trial)?
                })
            }
        };
        told["trial"] = json!(trial);
        if let Some(own) = motion.clips.iter_mut().find(|c| c.id == id) {
            own.seen = Some(kept);
            own.trial = trial.unwrap_or_else(|| own.trial.clone());
        }
        Ok(told)
    })
}

/// How high the prop is once it has come down to lie in its scene.
fn lies(state: &SharedState, motion: &Motion) -> Result<f64, String> {
    let (dir, _) = place(state)?;
    let (project, runtime) = {
        let s = lock(state)?;
        (s.project().cloned().ok_or(NO_PROJECT)?, play::runtime(&s)?)
    };
    fields::fits(&project, &motion.prop, motion.follows)?;
    let rate = where_to(&project, &motion.prop).rate;
    let dull = Recipe::from([(Quantity::Bounce, 0.0)]);
    let mut player = Player::start(&runtime, &project, &motion.prop, &dir)?;
    let mut game = Game {
        player: &mut player,
        project: &project,
        motion,
        tests: vec![Test {
            ticks: (4.0 * rate) as u32,
            ..Test::default()
        }],
    };
    // One that can't be made dull is taken as it is.
    let seen = match game.seen(&[dull]) {
        Ok(seen) => seen,
        Err(_) => game.seen(&[Recipe::new()])?,
    };
    let seen = seen.into_iter().flatten().next().unwrap_or_default();
    if let Some(why) = seen.trouble {
        return Err(why);
    }
    let end = seen.places.last().map(|p| f64::from(p[1]));
    let end = end.filter(|v| v.is_finite() && !seen.touches.is_empty());
    end.map(round_to).ok_or_else(|| {
        "The prop never comes to lie on anything in its scene: put a floor under it".into()
    })
}

/// What a match is asked for beyond the example itself.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Wanted {
    /// Searches even when what was read off is near enough.
    always: bool,
    /// The most recipes it may play.
    most: usize,
}

/// Marks a match as under way, and as over however it ends.
struct Busy(Shared);

impl Busy {
    fn new(desk: &Shared, most: usize) -> Result<(Self, Arc<AtomicBool>), String> {
        let mut own = locked(desk);
        if own.progress.is_some() {
            return Err("A match is under way already: wait for it, or stop it".into());
        }
        own.progress = Some((0, most, f64::MAX));
        own.stop = Arc::default();
        Ok((Self(desk.clone()), own.stop.clone()))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        locked(&self.0).progress = None;
    }
}

/// `motion-progress`: how far a match is.
pub(crate) fn progress(state: &SharedState) -> Result<Value, String> {
    let (_, desk) = place(state)?;
    let progress = locked(&desk).progress;
    Ok(match progress {
        Some((plays, most, best)) => json!({
            "busy": true, "plays": plays, "most": most,
            "best": best.is_finite().then_some(best).filter(|b| *b < 1e6),
        }),
        None => json!({"busy": false}),
    })
}

/// `stop-motion-match`.
pub(crate) fn stop(state: &SharedState) -> Result<Value, String> {
    let (_, desk) = place(state)?;
    let own = locked(&desk);
    own.stop.store(true, Ordering::Relaxed);
    Ok(json!({"stopped": own.progress.is_some()}))
}

/// The kernel's question, from what the game said of the prop as it is.
fn job(set: &Set, game: &mut Game, wanted: &Wanted) -> Result<Job, String> {
    let motion = &set.motion;
    let now = fields::now(&set.project, &motion.prop, motion.follows)?;
    let seen = game.seen(&[Recipe::new()])?.pop().unwrap_or_default();
    if let Some(why) = seen.iter().find_map(|s| s.trouble.clone()) {
        return Err(why);
    }
    let on = seen.iter().flat_map(|s| &s.touches).find(|t| !t.trigger);
    let ground = on.map(|t| fields::ground(&set.project, &motion.prop, &t.with));
    let body = fields::actor(&set.project, &motion.prop)?;
    let body = body.components.rigidbody().cloned().unwrap_or_default();
    let sought = motion.sought().into_iter().map(|q| {
        let (range, usual) = (motion.range(q), q.usual());
        let reach = Reach {
            lo: if usual.times {
                range.lo.max(1e-4)
            } else {
                range.lo
            },
            hi: range.hi,
            times: usual.times,
        };
        (q, reach)
    });
    let mut now = now;
    if let Some(seen) = seen.first() {
        now.entry(Quantity::Mass).or_insert(seen.facts.mass.into());
    }
    Ok(Job {
        follows: motion.follows,
        now,
        hand: Some(motion.hand.clone()).filter(|h| !h.is_empty()),
        sought: sought.collect(),
        learn: set.learn.clone(),
        bodies: seen.iter().map(play::body).collect(),
        ground: ground.unwrap_or_default(),
        share: body.gravity_scale.into(),
        drag: body.linear_damping.into(),
        always: wanted.always,
        most: wanted.most,
    })
}

/// `match-motion`: works out which settings bring the prop to its example.
/// The trials kept to check with are played once, at the very end.
pub(crate) fn match_it(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    wanted: Option<Wanted>,
) -> Result<Value, String> {
    let wanted = wanted.unwrap_or_default();
    let started = std::time::Instant::now();
    let (_, desk) = place(state)?;
    let set = gather(state, path)?;
    set.motion.allowed()?;
    if set.learn.is_empty() {
        return Err(set.no_learning());
    }
    let most = if wanted.most == 0 { MOST } else { wanted.most };
    let (busy, stop) = Busy::new(&desk, most)?;
    let (sum, mut player) = set.player(&desk)?;
    let (mut found, curves) = search(&set, &mut player, &desk, &stop, &wanted)?;
    found.unused.clone_from(&set.unused);
    for (id, why) in &set.unused {
        let name = set.motion.trial(id).map_or(id.as_str(), |t| &t.name);
        found.notes.push(format!("{name} wasn't used. {why}"));
    }
    found.took = (started.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    let mut own = locked(&desk);
    own.warm = Some((sum, player));
    drop(own);
    drop(busy);

    // A trial that was looked at can't surprise anybody again.
    let mut now = files::open(&set.dir, path)?;
    if key(&set.project, &now)? != found.key {
        return Err(MOVED_ON.into());
    }
    for trial in &mut now.trials {
        let used = set.check.iter().any(|c| c.trial == trial.id);
        if used && !trial.looked.contains(&found.key) {
            trial.looked.push(found.key.clone());
        }
    }
    let kept = Kept {
        engine: env!("CARGO_PKG_VERSION").into(),
        found,
        curves,
        was: fields::now(&set.project, &set.motion.prop, set.motion.follows)?,
    };
    files::save(&set.dir, path, &now)?;
    let text = serde_json::to_string(&kept).map_err(|e| e.to_string())?;
    files::save_match(&set.dir, path, text)?;
    moved(state, app)?;
    Ok(told(&kept, false))
}

fn search(
    set: &Set,
    player: &mut Player,
    desk: &Shared,
    stop: &AtomicBool,
    wanted: &Wanted,
) -> Result<(Match, Curves), String> {
    let motion = &set.motion;
    let mut game = set.game(player, &set.learn);
    let job = job(set, &mut game, wanted)?;
    let mass = job.bodies.first().map_or(1.0, |b| b.mass);
    let ground = job.ground;
    let found: Found = find(&job, &mut game, &mut |p| {
        locked(desk).progress = Some((p.plays, p.most, p.best));
        !stop.load(Ordering::Relaxed)
    })?;
    let mut checks = set.game(player, &set.check);
    let mut out = weigh(
        motion,
        &set.key,
        &set.learn,
        found,
        &set.check,
        Some(&mut checks),
    )?;
    // Two surfaces make one bounce, and a dull one can hold the other back.
    let high = out
        .found
        .picked()
        .and_then(|c| c.recipe.get(&Quantity::Bounce));
    let full = motion.range(Quantity::Bounce).hi >= 1.0 && high.is_some_and(|b| *b > 0.97);
    if full && ground.mix != Mix::Higher && ground.bounce < 1.0 {
        let much = round(ground.bounce);
        out.notes.push(format!(
            "It can't bounce more than this: what it hits has a bounce of {much}, which holds it back. Set how its Collider combines bounces to Maximum and match again"
        ));
    }
    out.notes.extend(late_by_a_step(set, &out));
    out.notes.extend(touchy(set, player, &out)?);
    let recipes: Vec<Recipe> = out
        .found
        .candidates
        .iter()
        .map(|c| c.recipe.clone())
        .collect();
    if out.standing == Standing::Several {
        next::apart(set, player, mass, &mut out)?;
    }
    let all: Vec<Case> = set.learn.iter().chain(&set.check).cloned().collect();
    let runs = set.game(player, &all).play(&recipes)?;
    let ids = out.found.candidates.iter().map(|c| c.id.clone());
    let drawn = ids.zip(runs.iter().map(|runs| curves(&all, runs)));
    let drawn: Curves = drawn.collect();
    Ok((out, drawn))
}

/// A landing may come a step early or late, and at speed a step is a long way.
/// So a path can fail by nothing but that, whatever its settings.
fn late_by_a_step(set: &Set, out: &Match) -> Option<String> {
    let one = out.found.picked()?;
    let cases = set.learn.iter().chain(&set.check);
    let held = one.learn.iter().chain(&one.check);
    let (case, worst) = cases
        .filter_map(|c| Some((c, held.clone().find(|h| h.trial == c.trial)?)))
        .filter(|(c, h)| {
            let step = h.when * c.rate;
            let near = |at: &f64| (step - at).abs() <= 2.0;
            let landed = c.landed.as_ref().is_some_and(|all| all.iter().any(near));
            !h.path() && matches!(h.landings, Heard::Same { .. }) && landed
        })
        .max_by(|a, b| a.1.worst.total_cmp(&b.1.worst))?;
    let unit = case.follows.unit(set.project.world.mode == Mode::TwoD);
    Some(format!(
        "{}: it is off the most by where it lands, at {} s. A step early or late is that far at such a speed. If that may pass, allow {} {unit} under Off by at most",
        case.name,
        round(worst.when),
        round((worst.worst * 12.0).ceil() / 10.0),
    ))
}

/// How something held comes back from a hit depends on where in a step the hit
/// falls, so letting it go a little elsewhere can send the game itself quite
/// another way. Nothing it is set to can be held to less than that.
fn touchy(set: &Set, player: &mut Player, out: &Match) -> Result<Option<String>, String> {
    let Some(one) = out.found.picked().filter(|_| set.motion.follows.held()) else {
        return Ok(None);
    };
    let mut cases = Vec::new();
    for case in &set.learn {
        for by in [0.0, -0.5, -0.25, 0.25, 0.5] {
            let start = case.start + by * case.near;
            cases.push(Case {
                start,
                ..case.clone()
            });
        }
    }
    let runs = set
        .game(player, &cases)
        .play(std::slice::from_ref(&one.recipe))?;
    let runs = runs.first().map_or(&[][..], Vec::as_slice);
    let (mut most, mut near) = (0.0f64, 0.0);
    for (own, case) in runs.chunks(5).zip(&set.learn) {
        let [as_is, others @ ..] = own else { continue };
        if as_is.landings.is_empty() {
            continue;
        }
        for other in others {
            let pairs = as_is.values.iter().zip(&other.values);
            let off = pairs.map(|(a, b)| f64::from((a - b).abs()));
            most = most.max(off.filter(|v| v.is_finite()).fold(0.0, f64::max));
        }
        near = case.near;
    }
    let unit = set
        .motion
        .follows
        .unit(set.project.world.mode == Mode::TwoD);
    let fine = if set.motion.follows.length() {
        1e3
    } else {
        10.0
    };
    Ok((near > 0.0 && most > near).then(|| {
        format!(
            "Let go up to {} {unit} elsewhere, the game itself ends up as much as {} {unit} away after a hit. Don't count on another release coming nearer than that",
            round(near / 2.0),
            (most * fine).round() / fine,
        )
    }))
}

/// `try-motion`: plays values somebody set by hand through the trials that
/// are learned from, and keeps them as the example's own hand try. The ones
/// kept to check with stay unseen.
pub(crate) fn try_hand(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    values: Recipe,
) -> Result<Value, String> {
    let (_, desk) = place(state)?;
    let set = gather(state, path)?;
    if set.learn.is_empty() {
        return Err(set.no_learning());
    }
    let mut probe = set.motion.clone();
    probe.hand.clone_from(&values);
    probe.check()?;
    let (sum, mut player) = set.player(&desk)?;
    let runs = set
        .game(&mut player, &set.learn)
        .play(std::slice::from_ref(&values))?;
    locked(&desk).warm = Some((sum, player));
    let runs = runs.into_iter().next().unwrap_or_default();
    if values != set.motion.hand {
        rework(state, app, path, Some(set.motion.revision), |_, motion| {
            motion.hand = values;
            Ok(json!({}))
        })?;
    }
    let learn: Vec<Against> = set
        .learn
        .iter()
        .zip(&runs)
        .map(|(c, r)| c.hold(r))
        .collect();
    Ok(json!({
        "learn": learn,
        "good": learn.iter().all(Against::bears),
        "curves": curves(&set.learn, &runs),
    }))
}

/// What the scene has to be like for an apply to still be the one that was
/// looked at.
fn ready(s: &AppState) -> Result<(), String> {
    match s.running || s.paused {
        true => Err("Stop the game to change its settings".into()),
        false => Ok(()),
    }
}

/// `apply-motion`: puts one candidate's values in the project as one undo
/// step, or says what that would change. Anything the trials don't settle
/// takes `mine`: somebody chose it knowing that.
pub(crate) fn apply(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    id: &str,
    match_key: &str,
    mine: bool,
    plan: bool,
) -> Result<Value, String> {
    let set = gather(state, path)?;
    set.motion.allowed()?;
    let old = "The scene or the example changed since this match: match again first";
    let kept = kept(&set.dir, path).ok_or("There is no match to apply: match it first")?;
    if kept.found.key != match_key || set.key != match_key {
        return Err(old.into());
    }
    let one = kept.found.candidate(id).cloned();
    let one = one.ok_or("That one isn't in the match any more: pick another")?;
    let standing = kept.found.stands(id);
    let (prop, follows) = (&set.motion.prop, set.motion.follows);
    let mut copy = set.project.clone();
    let puts = fields::put(&mut copy, prop, follows, &one.recipe)?;
    let mut answer = json!({
        "candidate": id,
        "standing": standing,
        "says": standing.says(),
        "settled": standing.settled(),
        "puts": puts,
    });
    if plan {
        return Ok(answer);
    }
    if puts.is_empty() {
        return Err("The prop has these values already, so there is nothing to change".into());
    }
    if !standing.settled() && !mine {
        return Err(format!(
            "{}, so it isn't put in by itself. {}, or say that it is your own choice",
            standing.says(),
            standing.next()
        ));
    }
    // Once more as it will be saved, with nothing laid over it.
    let all: Vec<Case> = set.learn.iter().chain(&set.check).cloned().collect();
    let mut player = Player::start(&set.runtime, &copy, prop, &set.dir)?;
    let runs = set.game(&mut player, &all).play(&[Recipe::new()])?;
    let runs = runs.into_iter().next().unwrap_or_default();
    let again: Vec<Against> = all.iter().zip(&runs).map(|(c, r)| c.hold(r)).collect();
    let before = one.learn.iter().chain(&one.check);
    if before
        .zip(&again)
        .any(|(was, is)| was.bears() && !is.bears())
    {
        return Err(
            "Played from a saved copy it moves differently, so it wasn't put in: match again"
                .into(),
        );
    }
    answer["played"] = json!(again);

    {
        let mut s = lock(state)?;
        ready(&s)?;
        if project_dir(&s)? != set.dir {
            return Err(old.into());
        }
        let project = s.project().ok_or(NO_PROJECT)?;
        let still = puts.iter().all(|put| {
            let (c, i, f) = (&put.component, &put.id, &put.field);
            let now = current(project, &prop.scene, &prop.actor, c, i, f);
            now.is_some_and(|now| same(&now, &put.before))
        });
        if !still || key(project, &set.motion)? != match_key {
            return Err(old.into());
        }
        let mut next = project.clone();
        if fields::put(&mut next, prop, follows, &one.recipe)? != puts {
            return Err(old.into());
        }
        next.physics.stamp();
        push_undo(&mut s);
        if let Some(project) = s.project_mut() {
            *project = next;
        }
        auto_save(&mut s);
        sync_runtime(&mut s);
        emit(app, &mut s);
    }
    let mut now = files::open(&set.dir, path)?;
    now.applied = Some(Applied {
        scene: prop.scene.clone(),
        actor: prop.actor.clone(),
        key: match_key.into(),
        recipe: id.into(),
        values: one.recipe,
        standing,
        chosen: !standing.settled(),
        puts,
    });
    files::save(&set.dir, path, &now)?;
    moved(state, app)?;
    Ok(answer)
}

/// `reject-motion`: turns the last match down. Nothing in the project
/// changes, and the example stays for another go.
pub(crate) fn reject(state: &SharedState, app: &AppHandle, path: &str) -> Result<Value, String> {
    let (dir, _) = place(state)?;
    files::drop_match(&dir, path)?;
    moved(state, app)?;
    Ok(json!({}))
}

/// `take-back-motion`: puts the settings back to what they were before they
/// were applied, also long after. Whatever somebody changed since stays.
pub(crate) fn take_back(state: &SharedState, app: &AppHandle, path: &str) -> Result<Value, String> {
    let (dir, _) = place(state)?;
    let mut motion = files::open(&dir, path)?;
    let applied = motion
        .applied
        .take()
        .ok_or("Nothing of this example was applied")?;
    let prop = Prop {
        scene: applied.scene.clone(),
        actor: applied.actor.clone(),
    };
    let left = {
        let mut s = lock(state)?;
        ready(&s)?;
        let mut next = s.project().cloned().ok_or(NO_PROJECT)?;
        let left = fields::take_back(&mut next, &prop, &applied.puts)?;
        next.physics.stamp();
        if left.len() < applied.puts.len() {
            push_undo(&mut s);
            if let Some(project) = s.project_mut() {
                *project = next;
            }
            auto_save(&mut s);
            sync_runtime(&mut s);
            emit(app, &mut s);
        }
        left
    };
    files::save(&dir, path, &motion)?;
    moved(state, app)?;
    Ok(json!({"left": left}))
}

/// `check-motion`: plays the prop as it is now through every trial, to see
/// whether it still moves like its example after anything else changed.
pub(crate) fn check(state: &SharedState, path: &str) -> Result<Value, String> {
    let (_, desk) = place(state)?;
    let set = gather(state, path)?;
    let all: Vec<Case> = set.learn.iter().chain(&set.check).cloned().collect();
    if all.is_empty() {
        return Err(set.no_learning());
    }
    let (sum, mut player) = set.player(&desk)?;
    let runs = set.game(&mut player, &all).play(&[Recipe::new()])?;
    locked(&desk).warm = Some((sum, player));
    let runs = runs.into_iter().next().unwrap_or_default();
    let held: Vec<Against> = all.iter().zip(&runs).map(|(c, r)| c.hold(r)).collect();
    Ok(json!({
        "trials": held,
        "good": held.iter().all(Against::bears),
        "unused": set.unused,
        "curves": curves(&all, &runs),
    }))
}

/// `delete-motion`: takes an example and everything seen for it off the
/// disk. What was applied stays in the project.
pub(crate) fn delete(state: &SharedState, app: &AppHandle, path: &str) -> Result<(), String> {
    let (dir, desk) = place(state)?;
    let folder = files::folder(path)?.to_string();
    let real = dir.join(&folder).canonicalize();
    let real = real.map_err(|_| "There is no such example")?;
    let kept = dir.join(DIR).canonicalize().map_err(|e| e.to_string())?;
    if real.parent() != Some(&kept) || !dir.join(path).is_file() {
        return Err("That isn't an example of this project".into());
    }
    std::fs::remove_dir_all(&real).map_err(|e| format!("{folder}: {e}"))?;
    let full = dir.join(path);
    locked(&desk).before.retain(|(p, _)| *p != full);
    moved(state, app)
}

/// What is wrong with a project's examples, for the Problems panel.
pub(crate) fn troubles(project: &Project, dir: &Path) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Err(why) = motions::may_leave(project, dir) {
        out.push(("warning", why));
    }
    for path in motions::all(dir) {
        let Ok(motion) = files::open(dir, &path) else {
            continue;
        };
        let Some(applied) = &motion.applied else {
            continue;
        };
        if stands(project, applied) < applied.puts.len() {
            continue;
        }
        // Another step rate or another floor, and it may not hold any more.
        if key(project, &motion).is_ok_and(|now| now != applied.key) {
            out.push((
                "warning",
                format!(
                    "{}: the scene or the example changed since its values were applied: play it again in the Motion panel",
                    motion.name
                ),
            ));
        }
    }
    out
}

/// Deletes what no example names any more, as a project opens.
pub(crate) fn tidy(dir: &Path) {
    files::tidy(dir);
}
