//! Texture sets in the editor: a folder or a handful of maps of one real
//! surface, looked over, put right by whoever knows better, and made into a
//! `.blockmaterial` any number of actors can follow. Made again when the maps
//! change, around what its author changed since.
//!
//! Reading and making pictures takes a while, so nobody waits on the project
//! for it. What came of it is written as one step: every file or none, and
//! undone with the actor it was put on.

use super::{
    auto_save, commit, emit, lock, materials, project_dir, push_undo, reindex, resync_runtime,
};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use base64::Engine as _;
use blockloom_core::change::{self, Change};
use blockloom_core::components::ActorComponent;
use blockloom_core::file_step::{self, FileStep, Write};
use blockloom_core::linked::AssetLink;
use blockloom_core::material::SurfaceMaterial;
use blockloom_core::material_asset as asset;
use blockloom_core::pipeline;
use blockloom_core::project::Project;
use blockloom_core::resources::{ResourceIndex, ResourceRef};
use blockloom_core::texture_set::look::{self, Facts, Picture};
use blockloom_core::texture_set::make::{self, CANCELLED, Made, Pictures};
use blockloom_core::texture_set::record::{self, Output, Record, Source};
use blockloom_core::texture_set::show::{self, Look, Scene};
use blockloom_core::texture_set::{
    self as set, Candidate, Channel, Level, MATERIALS, Role, SOURCES, Set, Slot,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const NO_PROJECT: &str = "No project is open: open or create one on the Dashboard";
const NO_ACTOR: &str = "That actor isn't in this scene: pick one from the actor list";
const PLAYING: &str = "Stop the game first: it is playing with the textures that are there now";
/// Where each map was copied from, on this machine only.
const ORIGINS: &str = ".blockloom/texture-origins.json";
const PREVIEWS: &str = ".blockloom/texture-preview";
/// How big a stand-in for a map is while a set is only looked at.
const SMALL: u32 = 1024;
/// The most files one look goes through, and how deep into folders.
const MOST: usize = 2000;
const DEPTH: usize = 5;
/// The most stand-ins that are held.
const HELD: usize = 96;

/// A file as it was last read.
struct Known {
    stamp: (u64, u128),
    facts: Result<Facts, String>,
    small: Option<Picture>,
}

/// An actor shown with a set it doesn't have, and what puts it back.
struct Tried {
    actor: String,
    back: Change,
}

/// A set's textures and the preview they are shown in.
type Drawn = (Vec<Made>, Scene);

#[derive(Default)]
pub(crate) struct Bench {
    known: BTreeMap<PathBuf, Arc<Known>>,
    made: Option<(String, Arc<Drawn>)>,
    tried: Option<Tried>,
}

/// What the commands of texture sets share between threads.
#[derive(Default, Clone)]
pub(crate) struct Shared {
    bench: Arc<Mutex<Bench>>,
    /// Goes up when the work at hand is called off.
    stops: Arc<AtomicU64>,
    progress: Arc<Mutex<Option<(f32, String)>>>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextureSets").finish_non_exhaustive()
    }
}

/// One piece of work that can be called off.
struct Job {
    shared: Shared,
    began: u64,
}

impl Job {
    fn of(shared: &Shared) -> Self {
        Self {
            shared: shared.clone(),
            began: shared.stops.load(Ordering::SeqCst),
        }
    }

    fn tick(&self, share: f32, what: &str) -> Result<(), String> {
        if self.shared.stops.load(Ordering::SeqCst) != self.began {
            return Err(CANCELLED.into());
        }
        *self
            .shared
            .progress
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some((share, what.to_string()));
        Ok(())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        *self
            .shared
            .progress
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn place(state: &SharedState) -> Result<(PathBuf, Shared), String> {
    let s = lock(state)?;
    if s.project().is_none() {
        return Err(NO_PROJECT.into());
    }
    Ok((project_dir(&s)?, s.textures.clone()))
}

fn locked(shared: &Shared) -> std::sync::MutexGuard<'_, Bench> {
    shared.bench.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where a source is on the disk: a full path, or one inside the project.
fn located(dir: &Path, source: &str) -> Result<PathBuf, String> {
    let path = Path::new(source);
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    blockloom_core::assets::resolve(dir, source)
        .ok_or_else(|| format!("\"{source}\" isn't a full path or one in this project"))
}

/// A path inside the project as the project writes it, if it is one.
fn inside(dir: &Path, path: &Path) -> Option<String> {
    let under = path.strip_prefix(dir).ok()?;
    let text = under.to_string_lossy().replace('\\', "/");
    (text.starts_with("assets/") || text.starts_with("references/")).then_some(text)
}

fn stamp(path: &Path) -> Option<(u64, u128)> {
    let meta = std::fs::metadata(path).ok()?;
    let at = meta.modified().ok()?;
    let at = at.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some((meta.len(), at.as_nanos()))
}

/// Reads a file, or answers how it was if it hasn't changed.
fn known(shared: &Shared, dir: &Path, source: &str) -> Arc<Known> {
    let fail = |why: String| {
        Arc::new(Known {
            stamp: (0, 0),
            facts: Err(why),
            small: None,
        })
    };
    let path = match located(dir, source) {
        Ok(path) => path,
        Err(why) => return fail(why),
    };
    let name = set::file_name(source);
    let Some(now) = stamp(&path) else {
        return fail(format!("{name} isn't there any more"));
    };
    if let Some(held) = locked(shared).known.get(&path).filter(|k| k.stamp == now) {
        return held.clone();
    }
    let read = std::fs::read(&path)
        .map_err(|e| format!("{name} can't be opened: {e}"))
        .and_then(|bytes| Picture::read(name, &bytes));
    let fresh = Arc::new(match read {
        Ok(picture) => Known {
            stamp: now,
            facts: Ok(look::facts(&picture)),
            small: Some(picture.reduced(SMALL)),
        },
        Err(why) => Known {
            stamp: now,
            facts: Err(why),
            small: None,
        },
    });
    let mut bench = locked(shared);
    while bench.known.len() >= HELD {
        bench.known.pop_first();
    }
    bench.known.insert(path, fresh.clone());
    fresh
}

/// What is known of every source, several read at once.
fn all_known(
    shared: &Shared,
    dir: &Path,
    sources: &[String],
    job: &Job,
) -> Result<Vec<Arc<Known>>, String> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let mut out = Vec::with_capacity(sources.len());
    for part in sources.chunks(threads.clamp(1, 6)) {
        let share = out.len() as f32 / sources.len().max(1) as f32;
        job.tick(share, &format!("Reading {}", set::file_name(&part[0])))?;
        let read = std::thread::scope(|scope| {
            let all: Vec<_> = part
                .iter()
                .map(|source| scope.spawn(move || known(shared, dir, source)))
                .collect();
            all.into_iter().map(|t| t.join()).collect::<Vec<_>>()
        });
        for (read, source) in read.into_iter().zip(part) {
            out.push(
                read.map_err(|_| format!("{} broke the picture reader", set::file_name(source)))?,
            );
        }
    }
    Ok(out)
}

fn facts_of(
    shared: &Shared,
    dir: &Path,
    set: &Set,
    job: &Job,
) -> Result<BTreeMap<String, Result<Facts, String>>, String> {
    let sources = set.sources();
    let read = all_known(shared, dir, &sources, job)?;
    let facts = read.iter().map(|k| k.facts.clone());
    Ok(sources.into_iter().zip(facts).collect())
}

/// Every file under what was picked that may be a map, sorted.
fn listed(dir: &Path, paths: &[String]) -> Result<(Vec<String>, usize), String> {
    fn walk(at: &Path, depth: usize, out: &mut BTreeSet<PathBuf>, other: &mut usize) {
        let Ok(entries) = std::fs::read_dir(at) else {
            return;
        };
        for entry in entries.flatten() {
            let (path, name) = (entry.path(), entry.file_name());
            if name.to_string_lossy().starts_with('.') || out.len() >= MOST {
                continue;
            }
            if path.is_dir() {
                if depth > 0 {
                    walk(&path, depth - 1, out, other);
                }
            } else if look::mapish(&name.to_string_lossy()) {
                out.insert(path);
            } else {
                *other += 1;
            }
        }
    }
    let (mut out, mut other) = (BTreeSet::new(), 0);
    for picked in paths {
        let path = located(dir, picked)?;
        if path.is_dir() {
            walk(&path, DEPTH, &mut out, &mut other);
        } else if path.is_file() {
            out.insert(path);
        } else {
            return Err(format!("{} isn't there", set::file_name(picked)));
        }
    }
    let named =
        |path: PathBuf| inside(dir, &path).unwrap_or_else(|| path.to_string_lossy().into_owned());
    Ok((out.into_iter().map(named).collect(), other))
}

fn told(set: &Set, facts: &BTreeMap<String, Result<Facts, String>>) -> Value {
    let issues = set::check(set, facts);
    let sizes = make::sizes(set, |source| {
        facts.get(source)?.as_ref().ok().map(|f| f.size)
    });
    json!({
        "issues": issues,
        "drawn": set::drawn(set),
        "sizes": sizes,
        "ready": issues.iter().all(|i| i.level == Level::Note),
    })
}

/// `find-texture-sets`: what sets a folder or a few files hold.
pub(crate) fn find(state: &SharedState, paths: Vec<String>) -> Result<Value, String> {
    let (dir, shared) = place(state)?;
    if paths.is_empty() {
        return Err("Pick a folder, or the maps themselves".into());
    }
    let job = Job::of(&shared);
    let (sources, other) = listed(&dir, &paths)?;
    if sources.is_empty() {
        return Err("There are no pictures in there".into());
    }
    let full = sources.len() >= MOST;
    let read = all_known(&shared, &dir, &sources, &job)?;
    let files: Vec<(String, Result<Facts, String>)> = sources
        .into_iter()
        .zip(read.iter().map(|k| k.facts.clone()))
        .collect();
    let facts: BTreeMap<_, _> = files.iter().cloned().collect();
    let sets: Vec<Value> = set::find(&files)
        .into_iter()
        .map(|Candidate { set, files, notes }| {
            let mut out = told(&set, &facts);
            out["set"] = json!(set);
            out["files"] = json!(files);
            out["notes"] = json!(notes);
            out
        })
        .collect();
    Ok(json!({
        "sets": sets,
        "others": other,
        "full": full.then(|| format!("Only the first {MOST} pictures were looked at")),
    }))
}

/// `check-texture-set`: what stands in its way, and what of it is drawn.
pub(crate) fn check(state: &SharedState, set: &Set) -> Result<Value, String> {
    let (dir, shared) = place(state)?;
    let facts = facts_of(&shared, &dir, set, &Job::of(&shared))?;
    let mut out = told(set, &facts);
    out["facts"] = facts
        .iter()
        .filter_map(|(source, f)| Some((source.clone(), json!(f.as_ref().ok()?))))
        .collect::<serde_json::Map<_, _>>()
        .into();
    Ok(out)
}

/// A set made small, to look at. A normal map nobody has said the direction
/// of is left out rather than guessed.
fn sketch(
    shared: &Shared,
    dir: &Path,
    set: &Set,
    job: &Job,
) -> Result<Arc<(Vec<Made>, Scene)>, String> {
    let mut set = set.clone();
    set.max_size = set.max_size.min(SMALL);
    if set.normal.as_ref().is_some_and(|n| n.green.is_none()) {
        set.normal = None;
    }
    set.kept.clear();
    let sources = set.sources();
    let read = all_known(shared, dir, &sources, job)?;
    let stamps: Vec<_> = read.iter().map(|k| k.stamp).collect();
    (set.name, set.confirmed) = (String::new(), Vec::new());
    let key = json!([set, format!("{stamps:?}"), dir]).to_string();
    if let Some((_, made)) = locked(shared).made.as_ref().filter(|(k, _)| *k == key) {
        return Ok(made.clone());
    }
    let mut pictures = Pictures::new();
    for (source, known) in sources.iter().zip(&read) {
        let small = known.small.clone().ok_or_else(|| match &known.facts {
            Err(why) => why.clone(),
            Ok(_) => format!("{} can't be drawn", set::file_name(source)),
        })?;
        pictures.insert(source.clone(), small);
    }
    let made = make::make(&set, &pictures, &|share, what| job.tick(share, what))?;
    let scene = Scene::of(&set, &made);
    let made = Arc::new((made, scene));
    locked(shared).made = Some((key, made.clone()));
    Ok(made)
}

fn png(size: [u32; 2], rgba: &[[u8; 4]]) -> Result<String, String> {
    use image::ImageEncoder as _;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            rgba.as_flattened(),
            size[0],
            size[1],
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(out))
}

/// `view-texture-set`: a picture of it as PNG.
pub(crate) fn view(state: &SharedState, set: &Set, view: Option<Value>) -> Result<Value, String> {
    let (dir, shared) = place(state)?;
    let job = Job::of(&shared);
    let mut view = view.unwrap_or_else(|| json!({}));
    let taken = view
        .as_object_mut()
        .map(|v| (v.remove("source"), v.remove("channel")));
    let (source, channel) = taken.ok_or("What to look at is an object")?;
    let text = |v: Option<Value>| v.and_then(|v| v.as_str().map(str::to_string));
    if let Some(source) = text(source) {
        let known = known(&shared, &dir, &source);
        let small = known
            .small
            .as_ref()
            .ok_or_else(|| known.facts.clone().err().unwrap_or_default())?;
        let channel: Option<Channel> = match channel {
            Some(c) if !c.is_null() => Some(serde_json::from_value(c).map_err(|e| e.to_string())?),
            _ => None,
        };
        let side = view["side"].as_u64().unwrap_or(128) as u32;
        let (size, rgba) = show::swatch(small, channel, side);
        return Ok(json!({"png": png(size, &rgba)?, "size": size}));
    }
    let look: Look =
        serde_json::from_value(view).map_err(|e| format!("That can't be drawn: {e}"))?;
    let made = sketch(&shared, &dir, set, &job)?;
    let size = look.size.map(|v| v.clamp(16, 1024));
    Ok(json!({"png": png(size, &made.1.draw(&Look { size, ..look }))?, "size": size}))
}

/// `cancel-texture-set`: calls off whatever is being read or made.
pub(crate) fn cancel(state: &SharedState) -> Result<(), String> {
    let (_, shared) = place(state)?;
    shared.stops.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

/// `texture-set-progress`: how far along the work at hand is.
pub(crate) fn progress(state: &SharedState) -> Result<Value, String> {
    let (_, shared) = place(state)?;
    let now = shared
        .progress
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    Ok(match now {
        Some((share, what)) => json!({"busy": true, "share": share, "what": what}),
        None => json!({"busy": false}),
    })
}

fn dress(
    project: &mut Project,
    id: &str,
    material: SurfaceMaterial,
    link: Option<AssetLink>,
    white: bool,
) -> bool {
    let Some(actor) = project.actor_mut(id) else {
        return false;
    };
    actor.components.insert(ActorComponent::Material {
        material,
        source: link,
    });
    if white {
        for component in actor.components.iter_mut() {
            if let ActorComponent::Look { visual } = component {
                visual.set_color("#FFFFFF".into());
            }
        }
    }
    true
}

/// `preview-texture-set`: shows the set on a real actor in the Scene view.
/// The project isn't touched.
pub(crate) fn preview(
    state: &SharedState,
    set: &Set,
    actor: &str,
    white: bool,
) -> Result<Value, String> {
    let (dir, shared) = place(state)?;
    let made = sketch(&shared, &dir, set, &Job::of(&shared))?;
    let mut files = BTreeMap::new();
    for made in &made.0 {
        let bytes = made.png()?;
        let at = format!("{PREVIEWS}/{}.png", set::hash(&bytes));
        let full = dir.join(&at);
        if !full.is_file() {
            blockloom_core::files::replace_file(&full, bytes)?;
        }
        files.insert(made.slot, at);
    }
    let mut s = lock(state)?;
    if s.running || s.paused {
        return Err(PLAYING.into());
    }
    stop_preview(&mut s);
    commit(&mut s);
    let project = s.project().ok_or(NO_PROJECT)?;
    let before = project
        .actor(actor)
        .ok_or(NO_ACTOR)?
        .components
        .material()
        .cloned()
        .unwrap_or_default();
    let mut material = set.material(&before, |slot| {
        files.get(&slot).cloned().unwrap_or_default()
    });
    // A normal map that waits for an answer isn't among them.
    material.normal_texture = files.get(&Slot::Normal).cloned().unwrap_or_default();
    let mut shown = project.clone();
    dress(&mut shown, actor, material, None, white);
    let (there, back) = (change::diff(project, &shown), change::diff(&shown, project));
    // Whatever the world is owed goes first, so this lands on top of it.
    super::sync_runtime(&mut s);
    let seen = s.runtime.as_mut().is_some_and(|r| {
        r.send(&blockloom_protocol::EditorMessage::Patch {
            change: Box::new(there),
        })
    });
    if seen {
        locked(&shared).tried = Some(Tried {
            actor: actor.to_string(),
            back,
        });
    }
    Ok(json!({"shown": seen}))
}

/// Puts an actor that was shown with a set back to how it is.
fn stop_preview(s: &mut AppState) -> bool {
    let tried = locked(&s.textures).tried.take();
    let Some(tried) = tried else {
        return false;
    };
    if s.running || s.paused {
        return false;
    }
    let there = s.project().is_some_and(|p| p.actor(&tried.actor).is_some());
    if let Some(runtime) = s.runtime.as_mut().filter(|_| there) {
        runtime.send(&blockloom_protocol::EditorMessage::Patch {
            change: Box::new(tried.back),
        });
    }
    there
}

/// `stop-texture-preview`.
pub(crate) fn end_preview(state: &SharedState) -> Result<(), String> {
    let mut s = lock(state)?;
    if stop_preview(&mut s) {
        // The actor may have been edited while it was dressed up.
        resync_runtime(&mut s);
    }
    if let Some(dir) = s.project_dir() {
        let _ = std::fs::remove_dir_all(dir.join(".blockloom").join("texture-preview"));
    }
    Ok(())
}

/// Turns a set down that isn't ready, with everything there is to say.
fn settled(set: &Set, facts: &BTreeMap<String, Result<Facts, String>>) -> Result<(), String> {
    let open: Vec<set::Issue> = set::check(set, facts)
        .into_iter()
        .filter(|i| i.level != Level::Note)
        .collect();
    if open.is_empty() {
        return Ok(());
    }
    let lines = open.iter().map(|i| match i.level {
        Level::Ask => format!("{} (confirm \"{}\")", i.text, i.id),
        _ => i.text.clone(),
    });
    Err(lines.collect::<Vec<_>>().join("\n"))
}

type Origins = BTreeMap<String, BTreeMap<String, String>>;

fn origins(dir: &Path) -> Origins {
    std::fs::read(dir.join(ORIGINS))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Everything a set comes to, ready to be written.
struct Work {
    set: Set,
    sources: Vec<Source>,
    /// Copies of originals, and the made textures.
    writes: Vec<Write>,
    outputs: BTreeMap<Slot, (String, String)>,
    /// Where copies came from.
    origins: BTreeMap<String, String>,
}

/// Reads a set's maps in full, makes its textures and says what to write.
/// `folder` is where its sources go, and `file` where each texture does.
fn work(
    dir: &Path,
    set: &Set,
    folder: &str,
    file: impl Fn(Slot) -> String,
    job: &Job,
) -> Result<Work, String> {
    let mut made_from = set.clone();
    made_from.kept.clear();
    let wanted = made_from.sources();
    let all = set.sources();
    let roles = set.roles();
    let (mut pictures, mut sources, mut writes) = (Pictures::new(), Vec::new(), Vec::new());
    let (mut names, mut from) = (BTreeMap::new(), BTreeMap::new());
    // What is in the project already stays what it is.
    let mut taken: BTreeSet<String> = all
        .iter()
        .filter_map(|source| inside(dir, &located(dir, source).ok()?))
        .map(|path| path.to_lowercase())
        .collect();
    for (n, source) in all.iter().enumerate() {
        let name = set::file_name(source).to_string();
        job.tick(
            n as f32 / all.len() as f32 * 0.3,
            &format!("Reading {name}"),
        )?;
        let at = located(dir, source)?;
        let bytes = std::fs::read(&at).map_err(|e| format!("{name} can't be opened: {e}"))?;
        let picture = Picture::read(&name, &bytes);
        let size = picture.as_ref().map_or([0; 2], |p| p.size);
        if wanted.contains(source) {
            pictures.insert(source.clone(), picture?);
        }
        let kept = match inside(dir, &at) {
            Some(path) => path,
            None => {
                // Two folders can hold files of one name.
                let free = (1..)
                    .map(|n| match n {
                        1 => format!("{folder}/{name}"),
                        n => {
                            let stem = set::stem(&name);
                            format!("{folder}/{stem} {n}{}", &name[stem.len()..])
                        }
                    })
                    .find(|path| !taken.contains(&path.to_lowercase()));
                let path = free.unwrap_or_default();
                from.insert(path.clone(), at.to_string_lossy().into_owned());
                path
            }
        };
        taken.insert(kept.to_lowercase());
        sources.push(Source {
            file: kept.clone(),
            name,
            role: roles.get(source).copied().unwrap_or(Role::Unknown),
            sha256: set::hash(&bytes),
            size,
        });
        if from.contains_key(&kept) {
            writes.push(Write::new(kept.clone(), bytes));
        }
        names.insert(source.clone(), kept);
    }
    let made = make::make(&made_from, &pictures, &|share, what| {
        job.tick(0.3 + share * 0.5, what)
    })?;
    drop(pictures);
    let mut outputs = BTreeMap::new();
    for (n, one) in made.iter().enumerate() {
        job.tick(0.8 + n as f32 / made.len() as f32 * 0.18, "Saving")?;
        let bytes = one.png()?;
        let path = file(one.slot);
        outputs.insert(one.slot, (path.clone(), set::hash(&bytes)));
        writes.push(Write::new(path, bytes));
    }
    let mut set = set.clone();
    set.rename(|source| {
        names
            .get(source)
            .cloned()
            .unwrap_or_else(|| source.to_string())
    });
    job.tick(0.99, "Saving")?;
    Ok(Work {
        set,
        sources,
        writes,
        outputs,
        origins: from,
    })
}

/// Gives every texture its id ahead of time, so the record can name it.
fn claimed(
    dir: &Path,
    outputs: &BTreeMap<Slot, (String, String)>,
) -> Result<BTreeMap<Slot, Output>, String> {
    ResourceIndex::update(dir, |index| {
        let out = outputs.iter().map(|(slot, (file, sha256))| {
            let id = index.entry(file).id.clone();
            let (file, sha256) = (file.clone(), sha256.clone());
            (*slot, Output { file, id, sha256 })
        });
        out.collect()
    })
}

/// The editor still has the same project open, standing still.
fn still<'a>(s: &'a mut AppState, dir: &Path) -> Result<&'a mut Project, String> {
    if s.project_dir() != Some(dir) {
        return Err("Another project was opened meanwhile. Nothing was changed".into());
    }
    if s.running || s.paused {
        return Err(PLAYING.into());
    }
    let open = s.open.as_mut().ok_or(NO_PROJECT)?;
    if open.tracker.in_group() {
        return Err("A texture set can't be part of a batch: make it on its own".into());
    }
    Ok(&mut open.project)
}

/// Files the step for undo and tells everyone what changed on the disk.
fn filed(s: &mut AppState, app: &AppHandle, dir: &Path, step: FileStep) {
    told_disk(dir, &step);
    if !step.is_empty() {
        let recorded = commit(s);
        if let Some(open) = &mut s.open
            && open.tracker.coedit.is_none()
        {
            open.tracker.history.link_files(step, recorded);
        }
    }
    auto_save(s);
    resync_runtime(s);
    emit(app, s);
}

/// The import pipeline and the index learn what a step did to the files.
pub(super) fn told_disk(dir: &Path, step: &FileStep) {
    for path in step.paths().filter(|p| p.starts_with("assets/")) {
        if !dir.join(path).is_file() {
            pipeline::note_removed(dir, path);
        } else if !asset::is_material(path) {
            let detail = pipeline::inspect_asset(dir, path).map(|r| r.summary);
            let _ = pipeline::note_imported(dir, path, &detail.unwrap_or_default());
        }
    }
    reindex(dir);
    // A texture that came back is the one its material knows.
    let materials = step.paths().filter(|p| asset::is_material(p));
    let known: Vec<Output> = materials
        .filter_map(|path| asset::read_whole(dir, path).ok()?.1)
        .flat_map(|record| record.outputs.into_values())
        .collect();
    let named = ResourceIndex::update(dir, |index| {
        for output in known.iter().filter(|o| dir.join(&o.file).is_file()) {
            if !output.id.is_empty() && index.path_of(&output.id).is_none() {
                index.entry(&output.file).id.clone_from(&output.id);
            }
        }
    });
    if let Err(why) = named {
        tracing::warn!("Couldn't name the textures again: {why}");
    }
}

fn remember(dir: &Path, material: &str, from: &BTreeMap<String, String>) {
    if from.is_empty() {
        return;
    }
    let mut all = origins(dir);
    all.entry(material.to_string())
        .or_default()
        .extend(from.iter().map(|(k, v)| (k.clone(), v.clone())));
    if let Ok(text) = serde_json::to_vec_pretty(&all)
        && let Err(why) = blockloom_core::files::replace_file(&dir.join(ORIGINS), text)
    {
        tracing::warn!("Couldn't remember where the maps came from: {why}");
    }
}

/// `create-texture-set`: makes the material, and puts it on an actor if one
/// is named.
pub(crate) fn create(
    state: &SharedState,
    app: &AppHandle,
    set: &Set,
    actor: Option<String>,
    white: bool,
) -> Result<Value, String> {
    let (dir, shared) = place(state)?;
    {
        let mut s = lock(state)?;
        let project = still(&mut s, &dir)?;
        if let Some(actor) = &actor {
            project.actor(actor).ok_or(NO_ACTOR)?;
        }
    }
    let job = Job::of(&shared);
    let facts = facts_of(&shared, &dir, set, &job)?;
    settled(set, &facts)?;
    let mut set = set.clone();
    set.name = set.name.trim().to_string();
    let path = super::new_asset_path(&dir, MATERIALS, &set.name, asset::EXTENSION);
    let word = set::stem(&path).to_string();
    let slug = set::slug(&word);
    let folder = (1..)
        .map(|n| match n {
            1 => format!("{SOURCES}/{slug}"),
            n => format!("{SOURCES}/{slug}-{n}"),
        })
        .find(|folder| !dir.join(folder).exists())
        .unwrap_or_default();
    let file = |slot: Slot| format!("{MATERIALS}/{word}/{slug}_{}.png", slot.suffix());
    let work = work(&dir, &set, &folder, file, &job)?;

    let mut s = lock(state)?;
    // Called off at the last moment: nothing was written yet.
    job.tick(1.0, "Saving")?;
    stop_preview(&mut s);
    let project = still(&mut s, &dir)?;
    if actor.as_ref().is_some_and(|id| project.actor(id).is_none()) {
        return Err(NO_ACTOR.into());
    }
    if dir.join(&path).exists() {
        return Err(format!("{path} was made meanwhile. Try again"));
    }
    let outputs = claimed(&dir, &work.outputs)?;
    let at = |slot: Slot| {
        outputs
            .get(&slot)
            .map(|o| o.file.clone())
            .unwrap_or_default()
    };
    let material = work.set.material(&SurfaceMaterial::default(), at);
    let record = Record {
        version: record::VERSION,
        set: work.set.clone(),
        sources: work.sources,
        outputs: outputs.clone(),
        made: record::made(&material),
    };
    let mut writes = work.writes;
    writes.push(Write::new(
        path.clone(),
        asset::text(&material, Some(&record))?,
    ));
    let step = match file_step::run(&dir, writes) {
        Ok(step) => step,
        Err(why) => {
            reindex(&dir);
            return Err(why);
        }
    };
    remember(&dir, &path, &work.origins);
    reindex(&dir);
    if let Some(id) = &actor {
        push_undo(&mut s);
        let link = AssetLink {
            source: ResourceRef::to(&ResourceIndex::load(&dir), &path),
            ..AssetLink::default()
        };
        if let Some(project) = s.project_mut() {
            dress(project, id, material, Some(link), white);
        }
    }
    filed(&mut s, app, &dir, step);
    Ok(json!({
        "material": path,
        "textures": outputs.values().map(|o| &o.file).collect::<Vec<_>>(),
        "sources": record.sources.iter().map(|s| &s.file).collect::<Vec<_>>(),
        "actor": actor,
        "drawn": set::drawn(&record.set),
    }))
}

/// How a file stands next to what was written down of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Standing {
    Same,
    Changed,
    Missing,
}

fn standing(path: &Path, sha256: &str) -> Standing {
    match std::fs::read(path) {
        Ok(bytes) if set::hash(&bytes) == sha256 => Standing::Same,
        Ok(_) => Standing::Changed,
        Err(_) => Standing::Missing,
    }
}

/// Where a made texture is now: by its id, then by its path.
fn found(dir: &Path, index: &ResourceIndex, output: &Output) -> String {
    let by_id = index.path_of(&output.id).filter(|p| dir.join(p).is_file());
    by_id.unwrap_or(&output.file).to_string()
}

fn opened(dir: &Path, path: &str) -> Result<(SurfaceMaterial, Record), String> {
    let (material, record) = asset::read_whole(dir, path)?;
    let record =
        record.ok_or_else(|| format!("{} wasn't made from a texture set", set::file_name(path)))?;
    if record.version > record::VERSION {
        return Err(format!("{path} was made by a newer Blockloom"));
    }
    Ok((material, record))
}

/// `read-texture-set`: what a material was made from, and what changed since.
pub(crate) fn read(state: &SharedState, path: &str) -> Result<Value, String> {
    let (dir, _) = place(state)?;
    let (material, record) = opened(&dir, path)?;
    let index = ResourceIndex::load(&dir);
    let from = origins(&dir).remove(path).unwrap_or_default();
    let sources: Vec<Value> = record
        .sources
        .iter()
        .map(|s| {
            let origin = from.get(&s.file);
            json!({
                "file": s.file,
                "name": s.name,
                "role": s.role,
                "size": s.size,
                "standing": standing(&dir.join(&s.file), &s.sha256),
                "origin": origin,
                "originStanding": origin.map(|o| standing(Path::new(o), &s.sha256)),
            })
        })
        .collect();
    let outputs: Vec<Value> = record
        .outputs
        .iter()
        .map(|(slot, o)| {
            let at = found(&dir, &index, o);
            json!({
                "slot": slot,
                "label": slot.label(),
                "file": at,
                "standing": standing(&dir.join(&at), &o.sha256),
            })
        })
        .collect();
    let now = record::made(&material);
    let own: Vec<&String> = now
        .iter()
        .filter(|(key, value)| record.made.get(*key).is_some_and(|was| was != *value))
        .map(|(key, _)| key)
        .collect();
    let s = lock(state)?;
    let users = s.project().map_or(0, |p| {
        let actors = p.scenes.iter().flat_map(|scene| &scene.actors);
        actors
            .filter(|a| {
                asset::link(a).is_some_and(|link| {
                    let mut source = link.source.clone();
                    source.resolve(&index);
                    source.path == path
                })
            })
            .count()
    });
    Ok(json!({
        "material": path,
        "set": record.set,
        "sources": sources,
        "textures": outputs,
        "changed": own,
        "drawn": set::drawn(&record.set),
        "users": users,
    }))
}

/// `reimport-texture-set`: makes a material's textures again, from `set` or
/// as it was decided. What its author changed by hand stays. A made texture
/// that somebody painted on is only replaced when `edited` is `replace`, and
/// left as it is when it is `keep`.
pub(crate) fn reimport(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    set: Option<Set>,
    edited: Option<String>,
) -> Result<Value, String> {
    let (dir, shared) = place(state)?;
    still(&mut *lock(state)?, &dir)?;
    let job = Job::of(&shared);
    let (_, before) = opened(&dir, path)?;
    let set = set.unwrap_or_else(|| before.set.clone());
    let facts = facts_of(&shared, &dir, &set, &job)?;
    settled(&set, &facts)?;
    let index = ResourceIndex::load(&dir);
    let old: BTreeMap<Slot, String> = before
        .outputs
        .iter()
        .map(|(slot, o)| (*slot, found(&dir, &index, o)))
        .collect();
    let painted: Vec<Slot> = before
        .outputs
        .iter()
        .filter(|(slot, o)| standing(&dir.join(&old[slot]), &o.sha256) == Standing::Changed)
        .map(|(slot, _)| *slot)
        .collect();
    let keep = match edited.as_deref() {
        Some("keep") => painted.clone(),
        Some("replace") => Vec::new(),
        Some(other) => return Err(format!("\"{other}\" is neither keep nor replace")),
        None if painted.is_empty() => Vec::new(),
        None => {
            let names: Vec<&str> = painted.iter().map(|s| set::file_name(&old[s])).collect();
            return Err(format!(
                "{} changed since it was made. Say whether to keep it or replace it (edited)",
                names.join(" and ")
            ));
        }
    };
    // New ones go beside the others, under the name the set has there.
    let word = set::stem(path).to_string();
    let home = old
        .values()
        .next()
        .and_then(|p| p.rsplit_once('/'))
        .map_or_else(
            || format!("{MATERIALS}/{word}"),
            |(folder, _)| folder.to_string(),
        );
    let slug = set::slug(&word);
    let file = |slot: Slot| {
        let new = || format!("{home}/{slug}_{}.png", slot.suffix());
        old.get(&slot).cloned().unwrap_or_else(new)
    };
    for slot in set.slots() {
        if !old.contains_key(&slot) && dir.join(file(slot)).exists() {
            return Err(format!("{} is in the way: rename it first", file(slot)));
        }
    }
    let folder = before
        .sources
        .iter()
        .filter(|s| s.file.starts_with(&format!("{SOURCES}/")))
        .find_map(|s| s.file.rsplit_once('/'))
        .map_or_else(
            || format!("{SOURCES}/{slug}"),
            |(folder, _)| folder.to_string(),
        );
    let mut work = work(&dir, &set, &folder, file, &job)?;
    work.writes
        .retain(|w| !keep.iter().any(|slot| old[slot] == w.path));

    let mut s = lock(state)?;
    job.tick(1.0, "Saving")?;
    stop_preview(&mut s);
    still(&mut s, &dir)?;
    // Read again: the material may have been edited while this was made.
    let (now, latest) = opened(&dir, path)?;
    if latest.outputs != before.outputs || latest.sources != before.sources {
        return Err("It was imported again meanwhile. Nothing was changed".into());
    }
    let mut outputs = claimed(&dir, &work.outputs)?;
    for slot in &keep {
        // Still somebody's own the next time.
        if let (Some(out), Some(was)) = (outputs.get_mut(slot), latest.outputs.get(slot)) {
            out.sha256.clone_from(&was.sha256);
        }
    }
    let at = |slot: Slot| {
        outputs
            .get(&slot)
            .map(|o| o.file.clone())
            .unwrap_or_default()
    };
    let next = work.set.material(&now, at);
    // A texture that was moved is where it was put, which is no change.
    let mut baseline = latest.made.clone();
    for (slot, key) in [
        (Slot::Color, "albedo_texture"),
        (Slot::Normal, "normal_texture"),
        (Slot::Surface, "roughness_texture"),
    ] {
        if let (Some(was), Some(is)) = (latest.outputs.get(&slot), old.get(&slot))
            && baseline.get(key) == Some(&json!(was.file))
            && record::made(&now).get(key) == Some(&json!(is))
        {
            baseline.insert(key.into(), json!(is));
        }
    }
    let (material, own) = record::merge(&now, &baseline, &next);
    let record = Record {
        version: record::VERSION,
        set: work.set,
        sources: work.sources,
        outputs,
        made: record::made(&next),
    };
    let unused: Vec<String> = old
        .iter()
        .filter(|(slot, _)| !record.outputs.contains_key(slot))
        .map(|(_, file)| file.clone())
        .collect();
    let mut writes = work.writes;
    writes.push(Write::new(path, asset::text(&material, Some(&record))?));
    let step = match file_step::run(&dir, writes) {
        Ok(step) => step,
        Err(why) => {
            reindex(&dir);
            return Err(why);
        }
    };
    remember(&dir, path, &work.origins);
    let changed: Vec<String> = step.paths().map(str::to_string).collect();
    push_undo(&mut s);
    let followed = match s.project_mut() {
        Some(project) => materials::sync_instances(project, &dir, Some(path)),
        None => 0,
    };
    filed(&mut s, app, &dir, step);
    Ok(json!({
        "material": path,
        "changed": changed,
        "kept": own,
        "keptTextures": keep.iter().map(|slot| &old[slot]).collect::<Vec<_>>(),
        "unused": unused,
        "actors": followed,
        "drawn": set::drawn(&record.set),
    }))
}
