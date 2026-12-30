//! Corridors in the editor: every edit is baked before it is filed (see
//! `blockloom_core::corridor`), so an undo step, a save and the world all
//! hold the same one. The rest here is ways to make those edits.

use super::{auto_save, emit, lock, project_dir, push_undo, push_undo_for, reindex, sync_runtime};
use crate::AppHandle;
use crate::state::{AppState, EditSession, SharedState};
use blockloom_core::assets;
use blockloom_core::components::ActorComponent;
use blockloom_core::corridor::kernel::Ends;
use blockloom_core::corridor::{
    Corridor, Join, JoinEnd, Knot, KnotMode, Look, Path as Way, Preset, Profile, measure::stood,
    profile_asset as asset, shelf, source_key,
};
use blockloom_core::linked::AssetLink;
use blockloom_core::physics::spec::{ColliderShape, ColliderSpec};
use blockloom_core::project::{Actor, Project};
use blockloom_core::resources::{ResourceIndex, ResourceRef};
use blockloom_core::scene::Mode;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;

const NO_ACTOR: &str = "That actor isn't in this scene: pick one from the actor list";
const NO_CORRIDOR: &str =
    "That actor has no Corridor: add the component, or make one with create-corridor";

// ─── Baking what was edited ────────────────────────────────────────────────

/// Bakes every corridor whose source changed since it was baked, before the
/// edit is filed. One that can't be keeps its last bake.
pub(crate) fn settle(s: &mut AppState, look: Look) {
    let Some(open) = &mut s.open else {
        return;
    };
    let dir = open.dir.clone();
    let shadow = open.tracker.shadow();
    let mut files: HashMap<String, Option<Profile>> = HashMap::new();
    let mut index: Option<ResourceIndex> = None;
    for scene in &mut open.project.scenes {
        let before_scene = shadow.and_then(|p| p.scene(&scene.id));
        for actor in &mut scene.actors {
            let id = &actor.id;
            let Some(corridor) = actor.components.corridor_mut() else {
                continue;
            };
            let before = before_scene
                .and_then(|scene| scene.actors.iter().find(|a| a.id == *id))
                .and_then(|a| a.components.corridor());
            if let Some(before) = before {
                corridor.carry(before);
                if let Some(link) = &mut corridor.follows
                    && before.source.profile != corridor.source.profile
                {
                    let index = index.get_or_insert_with(|| ResourceIndex::load(&dir));
                    let path = source_path(index, link);
                    let file = files
                        .entry(path.clone())
                        .or_insert_with(|| asset::read(&dir, &path).ok());
                    if let Some(file) = file {
                        asset::mark(&before.source.profile, &corridor.source.profile, file, link);
                    }
                }
            }
            corridor.settle(&dir, look);
        }
    }
}

/// On opening, reloading, Play and Build: the files corridors read may have
/// changed, and so may the profiles they follow. Answers whether anything
/// did.
pub(crate) fn refresh(s: &mut AppState) -> bool {
    let Some(open) = &mut s.open else {
        return false;
    };
    let has = |p: &Project| {
        p.scenes
            .iter()
            .any(|s| s.actors.iter().any(|a| a.components.contains("Corridor")))
    };
    if !has(&open.project) {
        return false;
    }
    let dir = open.dir.clone();
    let was = receipts(&open.project);
    sync_profiles(&mut open.project, &dir, None);
    settle(s, Look::Files);
    s.project().is_some_and(|p| receipts(p) != was)
}

fn receipts(project: &Project) -> Vec<Corridor> {
    project
        .scenes
        .iter()
        .flat_map(|s| s.actors.iter())
        .filter_map(|a| a.components.corridor().cloned())
        .collect()
}

/// Clears bakes nothing in the project names. Only when undo is empty.
pub(crate) fn tidy(project: &Project, dir: &Path) {
    let used = project
        .scenes
        .iter()
        .flat_map(|s| s.actors.iter())
        .filter_map(|a| a.components.corridor());
    shelf::tidy(dir, used);
}

/// The files a build ships for its corridors, by path in the project. Fails
/// on one with nothing to ship.
pub(crate) fn build_files(project: &Project, dir: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for scene in &project.scenes {
        for actor in &scene.actors {
            if let Some(corridor) = actor.components.corridor() {
                let files = shelf::files(dir, corridor)
                    .map_err(|why| format!("\"{}\" in {}: {why}", actor.name, scene.name))?;
                out.extend(files);
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// What is worth saying about the corridors of a project before it is
/// played or built.
pub(crate) fn drafts(project: &Project) -> Vec<String> {
    let mut out = Vec::new();
    for scene in &project.scenes {
        for actor in &scene.actors {
            let Some(corridor) = actor.components.corridor() else {
                continue;
            };
            let place = format!("\"{}\" in {}", actor.name, scene.name);
            match (&corridor.refused, corridor.is_draft()) {
                (Some(refused), _) => out.push(format!(
                    "{place} uses its last good bake. {}",
                    refused.trouble.message
                )),
                (None, true) => out.push(format!(
                    "{place} has edits that wait for a bake: run bake-corridor to use them"
                )),
                _ => {}
            }
        }
    }
    out
}

// ─── Reading and editing one ───────────────────────────────────────────────

fn report_of(actor: &Actor) -> Value {
    let Some(corridor) = actor.components.corridor() else {
        return Value::Null;
    };
    let baked = corridor.baked.as_ref();
    json!({
        "actor": actor.id,
        "name": actor.name,
        "state": match (&corridor.refused, baked, corridor.is_draft()) {
            (Some(_), Some(_), _) => "last good bake",
            (Some(_), None, _) => "not baked",
            (None, _, true) => "waiting for a bake",
            _ => "baked",
        },
        "trouble": corridor.refused.as_ref().map(|r| &r.trouble),
        "length": baked.map(|b| b.stats.length),
        "stats": baked.map(|b| &b.stats),
        "revision": baked.map(|b| &b.key),
        "knots": corridor.source.path.knots.iter().map(|k| k.id).collect::<Vec<_>>(),
    })
}

fn report(s: &AppState, id: &str) -> Value {
    s.project()
        .and_then(|p| p.actor(id))
        .map_or(Value::Null, report_of)
}

/// One undoable edit of an actor's corridor. Answers what became of it.
fn edit(
    state: &SharedState,
    app: &AppHandle,
    id: &str,
    session: Option<String>,
    change: impl FnOnce(&mut Corridor) -> Result<(), String>,
) -> Result<Value, String> {
    let mut s = lock(state)?;
    let mut next = s
        .project()
        .and_then(|p| p.actor(id))
        .ok_or(NO_ACTOR)?
        .components
        .corridor()
        .ok_or(NO_CORRIDOR)?
        .clone();
    change(&mut next)?;
    next.normalize();
    push_undo_for(
        &mut s,
        session.map(|comment_id| EditSession::Comment { comment_id }),
    );
    if let Some(corridor) = s
        .project_mut()
        .and_then(|p| p.actor_mut(id))
        .and_then(|a| a.components.corridor_mut())
    {
        *corridor = next;
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(report(&s, id))
}

/// `create-corridor`: an actor with a corridor through `points` and a
/// collider of its shape. Points are places in the world.
pub(crate) fn create_corridor(
    state: &SharedState,
    app: &AppHandle,
    preset: Preset,
    points: Option<Vec<[f32; 3]>>,
    closed: bool,
    name: Option<String>,
) -> Result<Value, String> {
    let mut s = lock(state)?;
    let Some(project) = s.project() else {
        return Err("No project is open: open or create one on the Dashboard".into());
    };
    if project.world.mode != Mode::ThreeD {
        return Err("Corridors are 3D: open or make a 3D scene".into());
    }
    let mut corridor = Corridor::starter(preset);
    let mut actor = Actor::new(
        name.filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| preset.name().to_owned()),
        super::default_visual("Cuboid").ok_or("There is no cuboid")?,
    );
    if let Some(points) = points {
        if points.len() < 2 {
            return Err(
                "A corridor needs two points at least: give where it starts and ends".into(),
            );
        }
        // The actor stands at the start, so it can be found and moved.
        let start = points[0];
        actor.components.placement_mut().position = start;
        let own = points
            .iter()
            .map(|p| [p[0] - start[0], p[1] - start[1], p[2] - start[2]]);
        let upright = corridor.source.path.upright;
        corridor.source.path = Way::through(own);
        corridor.source.path.upright = upright;
    }
    corridor.source.path.closed = closed;
    corridor.normalize();
    actor.components.remove("Look");
    actor.components.remove("Body");
    let solid = corridor.source.profile.strips.iter().any(|s| s.solid);
    actor.components.insert(ActorComponent::Corridor {
        corridor: Box::new(corridor),
    });
    if solid {
        actor.components.insert(ActorComponent::Collider {
            collider: ColliderSpec::new(ColliderShape::Corridor),
        });
    }
    push_undo(&mut s);
    let id = s.project_mut().expect("a project is open").add_actor(actor);
    s.selected_actor = Some(id.clone());
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(report(&s, &id))
}

/// What to change about a knot. Anything left out stays.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct KnotEdit {
    at: Option<[f32; 3]>,
    mode: Option<KnotMode>,
    back: Option<[f32; 3]>,
    ahead: Option<[f32; 3]>,
    width: Option<f32>,
    bank: Option<f32>,
}

impl KnotEdit {
    fn apply(self, knot: &mut Knot) {
        knot.at = self.at.unwrap_or(knot.at);
        if self.back.is_some() || self.ahead.is_some() {
            knot.mode = KnotMode::Smooth;
        }
        knot.mode = self.mode.unwrap_or(knot.mode);
        knot.back = self.back.unwrap_or(knot.back);
        knot.ahead = self.ahead.unwrap_or(knot.ahead);
        knot.width = self.width.unwrap_or(knot.width);
        knot.bank = self.bank.unwrap_or(knot.bank);
    }
}

fn knot_of(corridor: &Corridor, knot: u32) -> Result<usize, String> {
    corridor.source.path.index(knot).ok_or_else(|| {
        let ids: Vec<String> = corridor
            .source
            .path
            .knots
            .iter()
            .map(|k| k.id.to_string())
            .collect();
        format!("There is no knot {knot}: it has {}", ids.join(", "))
    })
}

/// `add-knot`: carries the corridor on past an end.
pub(crate) fn add_knot(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    start: bool,
    knot: KnotEdit,
) -> Result<Value, String> {
    edit(state, app, &actor_id, None, |corridor| {
        let path = &mut corridor.source.path;
        let at = match (knot.at, path.knots.len()) {
            (Some(at), _) => at,
            // On in a straight line, as far as the last two were apart.
            (None, n) if n >= 2 => {
                let (end, before) = if start { (0, 1) } else { (n - 1, n - 2) };
                let (a, b) = (path.knots[before].at, path.knots[end].at);
                [0, 1, 2].map(|i| b[i] * 2.0 - a[i])
            }
            _ => return Err("Say where the knot goes: at, as [x, y, z]".into()),
        };
        let mut new = Knot::at(at);
        KnotEdit {
            at: Some(at),
            ..knot
        }
        .apply(&mut new);
        let id = path.push(new);
        if start {
            let knot = path.knots.pop().expect("just added");
            debug_assert_eq!(knot.id, id);
            path.knots.insert(0, knot);
        }
        Ok(())
    })
}

/// `insert-knot`: a knot part way along that leaves the shape alone.
pub(crate) fn insert_knot(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    metres: f64,
) -> Result<Value, String> {
    edit(state, app, &actor_id, None, |corridor| {
        let rings = blockloom_core::corridor::kernel::compile::rings(&corridor.source)
            .map_err(|t| t.message)?;
        let long = rings.last().map_or(0.0, |r| r.along);
        if !(metres > 0.0 && metres < long) {
            return Err(format!(
                "It is {long:.1} m long: pick somewhere between its ends"
            ));
        }
        let i = rings.partition_point(|r| r.along < metres).max(1);
        let (a, b) = (&rings[i - 1], &rings[i]);
        let share = (metres - a.along) / (b.along - a.along);
        // A ring on a knot belongs to the piece before it.
        let from = if a.segment == b.segment { a.t } else { 0.0 };
        let t = from + (b.t - from) * share;
        corridor
            .source
            .path
            .insert(b.segment, t as f32)
            .map(|_| ())
            .ok_or_else(|| "That is too close to a knot it already has: pick another place".into())
    })
}

/// `set-knot`: moves a knot, or changes its handles, width or bank.
pub(crate) fn set_knot(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    knot: u32,
    change: KnotEdit,
) -> Result<Value, String> {
    let session = Some(format!("corridor-knot:{actor_id}:{knot}"));
    edit(state, app, &actor_id, session, |corridor| {
        let i = knot_of(corridor, knot)?;
        let path = &mut corridor.source.path;
        // The handles it had worked out are where setting them starts from.
        if path.knots[i].mode == KnotMode::Auto
            && (change.mode == Some(KnotMode::Smooth)
                || change.back.is_some()
                || change.ahead.is_some())
        {
            (path.knots[i].back, path.knots[i].ahead) = path.handles(i);
        }
        change.apply(&mut path.knots[i]);
        Ok(())
    })
}

pub(crate) fn remove_knot(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    knot: u32,
) -> Result<Value, String> {
    edit(state, app, &actor_id, None, |corridor| {
        let i = knot_of(corridor, knot)?;
        if corridor.source.path.knots.len() <= 2 {
            return Err("A corridor needs two knots: delete the actor instead".into());
        }
        corridor.source.path.knots.remove(i);
        Ok(())
    })
}

/// A drag in the scene view ended. `base` is the path it started from: if
/// the document has another by now, the drag is told so and dropped.
pub(crate) fn shape_from_view(
    s: &mut AppState,
    actor_id: &str,
    base: &str,
    path: Way,
) -> Result<(), String> {
    if s.running {
        return Ok(());
    }
    let Some(corridor) = s
        .project()
        .and_then(|p| p.actor(actor_id))
        .and_then(|a| a.components.corridor())
    else {
        return Ok(());
    };
    if source_key(&corridor.source) != base {
        return Err("The corridor changed while it was being dragged: drag it again".into());
    }
    let mut next = corridor.clone();
    // Drags land on float noise; the inspector shouldn't show it.
    let tidy = |v: [f32; 3]| v.map(|v| (v / 1e-3).round() * 1e-3);
    next.source.path = path;
    for knot in &mut next.source.path.knots {
        knot.at = tidy(knot.at);
        knot.back = tidy(knot.back);
        knot.ahead = tidy(knot.ahead);
    }
    next.normalize();
    push_undo(s);
    if let Some(corridor) = s
        .project_mut()
        .and_then(|p| p.actor_mut(actor_id))
        .and_then(|a| a.components.corridor_mut())
    {
        *corridor = next;
    }
    s.selected_actor = Some(actor_id.to_owned());
    auto_save(s);
    sync_runtime(s);
    Ok(())
}

/// `join-corridor`: ties an end to another corridor, at the place there that
/// is nearest or `at` metres along it.
pub(crate) fn join_corridor(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    end: JoinEnd,
    to: Option<String>,
    at: Option<f32>,
) -> Result<Value, String> {
    let at = {
        let s = lock(state)?;
        let dir = project_dir(&s)?;
        match (&to, at) {
            (Some(to), None) => Some(nearest_place(&s, &dir, &actor_id, end, to)?),
            (_, at) => at,
        }
    };
    edit(state, app, &actor_id, None, |corridor| {
        corridor.joins.retain(|join| join.end != end);
        if let Some(to) = to {
            corridor.joins.push(Join {
                end,
                to,
                at: at.unwrap_or(0.0),
            });
        }
        Ok(())
    })
}

/// Where on `to` the end of a corridor comes, in metres along it. An end
/// that isn't there is refused: a join isn't a jump.
fn nearest_place(
    s: &AppState,
    dir: &Path,
    from: &str,
    end: JoinEnd,
    to: &str,
) -> Result<f32, String> {
    let project = s
        .project()
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let find = |id: &str| -> Result<_, String> {
        let actor = project.actor(id).ok_or(NO_ACTOR)?;
        let corridor = actor.components.corridor().ok_or(NO_CORRIDOR)?;
        let track = shelf::track(dir, corridor, shelf::From::Cook)?;
        Ok((actor.placement(), track))
    };
    let ((a, own), (b, other)) = (find(from)?, find(to)?);
    let along = match end {
        JoinEnd::Start => 0.0,
        JoinEnd::End => own.length(),
    };
    let here = stood(&own, &a).at(along, Ends::Clamp).ok_or(NO_CORRIDOR)?;
    let near = stood(&other, &b).nearest(here.place);
    let reach = other.section().1[0].abs().max(other.section().0[0].abs()) * other.widest();
    if near.distance > reach * f64::from(b.scale.abs()) + 0.5 {
        return Err(format!(
            "That end is {:.1} m from it: move the end onto it, or say where with at",
            near.distance
        ));
    }
    Ok(near.along as f32)
}

/// `bake-corridor`: bakes now, whatever files changed. One actor or all.
pub(crate) fn bake_corridor(
    state: &SharedState,
    app: &AppHandle,
    actor_id: Option<String>,
) -> Result<Value, String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    push_undo(&mut s);
    let project = s
        .project_mut()
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let mut found = false;
    for actor in project.scenes.iter_mut().flat_map(|s| &mut s.actors) {
        if actor_id.as_ref().is_some_and(|id| *id != actor.id) {
            continue;
        }
        if let Some(corridor) = actor.components.corridor_mut() {
            found = true;
            corridor.settle(&dir, Look::Bake);
        }
    }
    if let (Some(_), false) = (&actor_id, found) {
        return Err(NO_CORRIDOR.into());
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(reports(&s, actor_id.as_deref()))
}

fn reports(s: &AppState, only: Option<&str>) -> Value {
    let all = s.project().into_iter().flat_map(|p| {
        p.scenes
            .iter()
            .flat_map(|s| &s.actors)
            .filter(|a| only.is_none_or(|id| id == a.id))
            .filter(|a| a.components.contains("Corridor"))
            .map(report_of)
    });
    Value::Array(all.collect())
}

/// `corridor-report`: what each corridor came to, or why it didn't.
pub(crate) fn corridor_report(
    state: &SharedState,
    actor_id: Option<String>,
) -> Result<Value, String> {
    Ok(reports(&*lock(state)?, actor_id.as_deref()))
}

/// `discard-corridor-edit`: back to the source of the bake in use.
pub(crate) fn discard_edit(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
) -> Result<Value, String> {
    edit(state, app, &actor_id, None, |corridor| {
        if corridor.discard() {
            Ok(())
        } else {
            Err("There is no edit to drop: what you see is what it is".into())
        }
    })
}

// ─── Profiles as files ─────────────────────────────────────────────────────

fn source_path(index: &ResourceIndex, link: &AssetLink) -> String {
    let mut source = link.source.clone();
    source.resolve(index);
    source.path
}

/// Rebuilds the profile of every corridor following `only` (or any file).
/// Answers how many changed.
fn sync_profiles(project: &mut Project, dir: &Path, only: Option<&str>) -> usize {
    let index = ResourceIndex::load(dir);
    let mut files: HashMap<String, Option<Profile>> = HashMap::new();
    let mut changed = 0;
    for actor in project.scenes.iter_mut().flat_map(|s| &mut s.actors) {
        let Some(corridor) = actor.components.corridor_mut() else {
            continue;
        };
        let Some(link) = &mut corridor.follows else {
            continue;
        };
        let path = source_path(&index, link);
        if only.is_some_and(|only| only != path) {
            continue;
        }
        if link.source.path != path || link.source.id.is_empty() {
            link.source = ResourceRef::to(&index, &path);
        }
        let file = files
            .entry(path.clone())
            .or_insert_with(|| asset::read(dir, &path).ok());
        if let Some(file) = file
            && asset::rebuild(corridor, file)
        {
            changed += 1;
        }
    }
    changed
}

fn checked_path(path: &str) -> Result<String, String> {
    let path = assets::normalize(path).ok_or(
        "That isn't a path in this project: use one like assets/profiles/road.blockprofile",
    )?;
    if !asset::is_profile(&path) {
        return Err(format!(
            "A profile's file ends in .{0}: call it something.{0}",
            asset::EXTENSION
        ));
    }
    Ok(path)
}

/// `save-corridor-profile`: saves a corridor's profile as a file others can
/// follow, and follows it. Answers the path.
pub(crate) fn save_profile(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    path: Option<String>,
) -> Result<String, String> {
    let (dir, path, profile) = {
        let s = lock(state)?;
        let dir = project_dir(&s)?;
        let actor = s
            .project()
            .and_then(|p| p.actor(&actor_id))
            .ok_or(NO_ACTOR)?;
        let corridor = actor.components.corridor().ok_or(NO_CORRIDOR)?;
        let path = match path.filter(|p| !p.trim().is_empty()) {
            Some(path) => checked_path(&path)?,
            None => super::new_asset_path(&dir, "assets/profiles", &actor.name, asset::EXTENSION),
        };
        (dir, path, corridor.source.profile.clone())
    };
    asset::write(&dir, &path, &profile)?;
    reindex(&dir);
    follow(state, app, actor_id, path.clone(), profile)?;
    Ok(path)
}

fn follow(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    path: String,
    profile: Profile,
) -> Result<Value, String> {
    let dir = project_dir(&lock(state)?)?;
    let source = ResourceRef::to(&ResourceIndex::load(&dir), &path);
    edit(state, app, &actor_id, None, |corridor| {
        corridor.source.profile = profile;
        corridor.follows = Some(AssetLink {
            source,
            ..Default::default()
        });
        Ok(())
    })
}

/// `use-corridor-profile`: gives a corridor a stock profile by name, or
/// makes it follow a profile file.
pub(crate) fn use_profile(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    profile: String,
) -> Result<Value, String> {
    let named = serde_json::from_value::<Preset>(json!(profile.trim()));
    if let Ok(preset) = named {
        return edit(state, app, &actor_id, None, |corridor| {
            corridor.source.profile = preset.profile();
            corridor.follows = None;
            // What stood along it was made of the old profile's surfaces.
            if corridor.source.attachments.is_empty() {
                corridor.source.attachments = preset.attachments();
            }
            Ok(())
        });
    }
    let path = checked_path(&profile)?;
    let dir = project_dir(&lock(state)?)?;
    let file = asset::read(&dir, &path)?;
    follow(state, app, actor_id, path, file)
}

/// `apply-corridor-profile`: writes a corridor's profile into the file it
/// follows and rebuilds every other one following it. Answers how many
/// changed.
pub(crate) fn apply_profile(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
) -> Result<usize, String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let corridor = s
        .project()
        .and_then(|p| p.actor(&actor_id))
        .ok_or(NO_ACTOR)?
        .components
        .corridor()
        .ok_or(NO_CORRIDOR)?
        .clone();
    let link = corridor
        .follows
        .ok_or("That corridor's profile follows no file: save it as one first")?;
    let path = source_path(&ResourceIndex::load(&dir), &link);
    // A profile this corridor itself can't use would reach all the others.
    if let Some(refused) = &corridor.refused {
        return Err(format!(
            "This corridor isn't baked yet, so its profile stays here. {}",
            refused.trouble.message
        ));
    }
    asset::write(&dir, &path, &corridor.source.profile)?;
    push_undo(&mut s);
    let project = s
        .project_mut()
        .ok_or("No project is open: open or create one on the Dashboard")?;
    if let Some(link) = project
        .actor_mut(&actor_id)
        .and_then(|a| a.components.corridor_mut())
        .and_then(|c| c.follows.as_mut())
    {
        link.overrides.clear();
    }
    let changed = sync_profiles(project, &dir, Some(&path));
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(changed)
}

/// `unlink-corridor-profile`: keeps the profile, drops the file.
pub(crate) fn unlink_profile(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
) -> Result<Value, String> {
    edit(state, app, &actor_id, None, |corridor| {
        corridor.follows.take().map(|_| ()).ok_or_else(|| {
            "That corridor's profile follows no file: there is nothing to unlink".into()
        })
    })
}
