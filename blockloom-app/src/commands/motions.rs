//! Examples of motion in the editor: a creator shows how a prop should move,
//! gets ordinary settings that bring it there, sees them played in the real
//! game beside the example, and puts them in or turns them down.
//!
//! What was seen stays under `references/`, where no build looks. Playing
//! takes a while, so nobody waits on the project for it, and putting values
//! in is refused when the scene or the example moved on meanwhile.

pub(crate) mod fields;
mod files;
mod play;

use super::{auto_save, emit, lock, project_dir, push_undo, sync_runtime};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use blockloom_core::motions::{self, DIR, EXTENSION, current, same};
use blockloom_core::physics::watch::{Ask, Cast, SOLID, Test};
use blockloom_core::project::Project;
use blockloom_core::scene::Mode;
use blockloom_motion::example::{
    Applied, Basis, FORMAT, Follows, Load, Made, Motion, Prop, Role, Start, Touches, Track, Trial,
    Unit,
};
use blockloom_motion::hold::{Against, Case, Place, ready as readied, usual_near};
use blockloom_motion::report::{Match, Standing, said, weigh};
use blockloom_motion::search::{Candidate, Found, Job, MOST, Origin, find};
use blockloom_motion::suggest;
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
            prop: &self.motion.prop,
            follows: self.motion.follows,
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
        // One with a hinge swings, unless somebody says otherwise.
        let hinged = fields::fits(project, &prop, Follows::Turn).is_ok();
        let usual = if hinged {
            Follows::Turn
        } else {
            Follows::Height
        };
        (prop, follows.unwrap_or(usual))
    };
    let slug = slug(&dir, name);
    let path = format!("{DIR}/{slug}/{slug}.{EXTENSION}");
    files::save(&dir, &path, &Motion::new(&slug, name, prop, follows))?;
    moved(state, app)?;
    read(state, &path)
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
        "took": found.took,
        "engine": kept.engine,
        "curves": kept.curves,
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
        "unit": match (motion.follows, own.flat) {
            (Follows::Turn, _) => "degrees",
            (Follows::Height, true) => "px",
            (Follows::Height, false) => "m",
        },
        "rate": own.rate,
        "trials": shown,
        "match": last.as_ref().map(|k| told(k, own_key.as_ref() != Some(&k.found.key))),
        "applied": applied,
        "canUndo": desk.before.iter().any(|(p, _)| *p == dir.join(path)),
        "busy": desk.progress.is_some(),
        "running": running,
    }))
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
            start: start.at.unwrap_or_default(),
            speed: start.speed,
            load: how.load,
            notes: vec![],
        }),
    };
    let seen = player.ask(&Ask {
        actor: prop.actor.clone(),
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
            Follows::Height => format!("{name} was never there while it was recorded"),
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
    let height = motion.follows == Follows::Height;
    let least = (blockloom_motion::HOP * own.rate).round() as u32;
    let track = Track {
        version: FORMAT,
        follows: motion.follows,
        rate: Some(own.rate),
        steps: Some(own.rate),
        unit: match (height, own.flat) {
            (false, _) => Unit::Degree,
            (true, true) => Unit::Pixel,
            (true, false) => Unit::Metre,
        },
        samples,
        last: seen.ticks,
        capped: hi - lo > near / 2.0,
        touches: if height && !run.lost {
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
    let speed = if height { seen.speed[1] } else { seen.spin };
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
        let id = add(dir, path, motion, &track, trial)?;
        Ok(json!({"trial": id, "capped": track.capped, "touches": track.touches}))
    })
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

/// Trials somebody could do that may tell recipes apart.
fn proposals(set: &Set, mass: f64) -> Vec<suggest::Ask> {
    let learn = &set.learn;
    let far = learn.iter().map(|c| c.start.abs()).fold(0.0, f64::max);
    let seconds = learn.iter().map(|c| f64::from(c.last) / c.rate);
    let seconds = (seconds.fold(1.0, f64::max) * 10.0).round() / 10.0;
    let ask = |what: String, start: Start, load, seconds| suggest::Ask {
        what,
        start,
        load,
        seconds,
        gap: 0.0,
    };
    let at = |at: f64| Start {
        at: Some(at),
        speed: 0.0,
    };
    match set.motion.follows {
        Follows::Turn => {
            let own = fields::actor(&set.project, &set.motion.prop).ok();
            let hinge = own.and_then(|a| {
                let mut all = a.components.constraints();
                all.find(|c| c.enabled).map(|c| c.anchor)
            });
            // Past its middle from where it hangs.
            let below = hinge
                .unwrap_or_default()
                .map(|v| round(f64::from(-v) * 0.75) + 0.0);
            let weights = [0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0];
            let weight = weights
                .into_iter()
                .min_by(|a, b| (a - mass).abs().total_cmp(&(b - mass).abs()))
                .unwrap_or(1.0);
            let turn = far.clamp(10.0, 60.0).round();
            let wide = (turn * 1.5).min(80.0).round();
            vec![
                ask(
                    format!("Let it go from {wide} degrees and watch it for {seconds} s"),
                    at(wide),
                    None,
                    seconds,
                ),
                ask(
                    format!(
                        "Hang {weight} kg on it at {}, {}, {} from its middle and let it go from {turn} degrees",
                        below[0], below[1], below[2]
                    ),
                    at(turn),
                    Some(Load {
                        mass: weight,
                        at: below,
                    }),
                    seconds,
                ),
            ]
        }
        Follows::Height => {
            let high = round(far * 1.5);
            let long = seconds.max(2.0) * 2.0;
            vec![
                ask(
                    format!("Drop it from {high} and watch it for {long} s"),
                    at(high),
                    None,
                    long,
                ),
                ask(
                    format!(
                        "Drop it from {} again and watch it for {long} s",
                        round(far)
                    ),
                    at(far),
                    None,
                    long,
                ),
            ]
        }
    }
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
    let recipes: Vec<Recipe> = out
        .found
        .candidates
        .iter()
        .map(|c| c.recipe.clone())
        .collect();
    if out.standing == Standing::Several {
        let pick = out.found.pick;
        let apart: Vec<Recipe> = out
            .found
            .candidates
            .iter()
            .enumerate()
            .filter(|(n, c)| *n == pick || c.from == Origin::Other)
            .map(|(_, c)| c.recipe.clone())
            .collect();
        let asks = proposals(set, mass);
        let tests = asks.iter().map(|ask| {
            let mut case = set.learn[0].clone();
            case.start = ask.start.at.unwrap_or_default();
            (case.speed, case.load) = (0.0, ask.load);
            case.last = (ask.seconds * case.rate).round() as u32;
            play::test(&case)
        });
        let mut tries = set.game(player, &[]);
        tries.tests = tests.collect();
        out.ask = suggest::best(&asks, &apart, motion.follows, set.learn[0].near, &mut tries)?;
    }
    let all: Vec<Case> = set.learn.iter().chain(&set.check).cloned().collect();
    let runs = set.game(player, &all).play(&recipes)?;
    let ids = out.found.candidates.iter().map(|c| c.id.clone());
    let drawn = ids.zip(runs.iter().map(|runs| curves(&all, runs)));
    let drawn: Curves = drawn.collect();
    Ok((out, drawn))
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
