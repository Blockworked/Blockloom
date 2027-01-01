//! Detail streaming in the editor: which models stream, baking them, and the
//! strokes an author makes on one. What is asked for is in `assets.index`;
//! what was baked is on the shelf (see `blockloom_core::dense`).

use super::{lock, project_dir, resync_runtime};
use crate::state::SharedState;
use blockloom_core::dense::{
    self, DenseSpec, Kept, Look, MOST_STROKES, Not, Refusal, Settings, Shelf, Turned, seen,
};
use blockloom_core::resources::ResourceIndex;
use blockloom_core::{assets, build_control};
use blockloom_geometry::bake::{self, Fresh, Old, Progress};
use blockloom_geometry::edit::Stroke;
use blockloom_geometry::{gltf, pack};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const NO_MODEL: &str = "That isn't a glTF model in this project: pick a .glb or .gltf file";

// --- Baking ---------------------------------------------------------------------

/// Bakes on their way, and how the last of each went.
#[derive(Clone, Default)]
pub(crate) struct Jobs(Arc<Mutex<HashMap<(PathBuf, String), Job>>>);

struct Job {
    turn: u64,
    progress: Arc<Progress>,
    ended: Option<Result<(), String>>,
}

#[derive(Serialize)]
struct Doing {
    done: usize,
    all: usize,
}

/// A few cores stay free for the editor and the game.
fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        rayon::ThreadPoolBuilder::new()
            .num_threads((cores - cores / 4).max(1))
            .thread_name(|n| format!("detail-bake-{n}"))
            .build()
            .expect("threads for baking")
    })
}

impl Jobs {
    /// Starts a bake in the background, in place of one already running for
    /// the same model.
    pub(crate) fn start(&self, dir: &Path, source: &str) {
        static TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let turn = TURN.fetch_add(1, Ordering::Relaxed);
        let key = (dir.to_path_buf(), source.to_string());
        let progress = Arc::new(Progress::default());
        let job = Job {
            turn,
            progress: progress.clone(),
            ended: None,
        };
        if let Some(old) = self.0.lock().unwrap().insert(key.clone(), job) {
            old.progress.stop.store(true, Ordering::Relaxed);
        }
        let jobs = self.clone();
        std::thread::spawn(move || {
            // A job that never ends would be waited for, and never done again.
            let work = std::panic::AssertUnwindSafe(|| {
                let mut kept = bake(&key.0, &key.1, &progress)?;
                // Saved over while it was being baked, a few times at most.
                for _ in 0..3 {
                    let found = dense::find(&key.0, &key.1, Look::Quick);
                    if !matches!(found, Err(Not::SourceChanged { .. })) {
                        break;
                    }
                    kept = bake(&key.0, &key.1, &progress)?;
                }
                Ok(kept)
            });
            let ended = std::panic::catch_unwind(work).unwrap_or_else(|_| {
                Err("The bake stopped on a mistake of Blockloom's own: please report it".into())
            });
            if let Err(error) = &ended
                && !progress.stop.load(Ordering::Relaxed)
            {
                tracing::warn!("{}: {error}", key.1);
            }
            let mut jobs = jobs.0.lock().unwrap();
            if let Some(job) = jobs.get_mut(&key).filter(|job| job.turn == turn) {
                job.ended = Some(ended.map(|_| ()));
            }
        });
    }

    fn stop(&self, dir: &Path, source: &str) -> bool {
        let jobs = self.0.lock().unwrap();
        let job = jobs.get(&(dir.to_path_buf(), source.to_string()));
        job.filter(|job| job.ended.is_none())
            .inspect(|job| job.progress.stop.store(true, Ordering::Relaxed))
            .is_some()
    }

    fn doing(&self, dir: &Path, source: &str) -> Option<Doing> {
        let jobs = self.0.lock().unwrap();
        let job = jobs.get(&(dir.to_path_buf(), source.to_string()))?;
        job.ended.is_none().then(|| Doing {
            done: job.progress.done.load(Ordering::Relaxed),
            all: job.progress.all.load(Ordering::Relaxed),
        })
    }

    fn failed(&self, dir: &Path, source: &str) -> Option<String> {
        let jobs = self.0.lock().unwrap();
        let job = jobs.get(&(dir.to_path_buf(), source.to_string()))?;
        job.ended.as_ref()?.as_ref().err().cloned()
    }

    pub(crate) fn busy(&self) -> bool {
        self.0
            .lock()
            .unwrap()
            .values()
            .any(|job| job.ended.is_none())
    }
}

/// Bakes `source` from what is on disk right now and puts it on the shelf.
/// Every file is read once, so what is baked is what the receipts name even
/// if somebody saves over it meanwhile.
pub(crate) fn bake(dir: &Path, source: &str, progress: &Progress) -> Result<Kept, String> {
    // One at a time: a bake holds its whole model and uses every core.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if progress.stop.load(Ordering::Relaxed) {
        return Err("The bake was stopped: start it again".into());
    }
    let index = ResourceIndex::load(dir);
    let entry = index.resources.get(source).ok_or(NO_MODEL)?;
    let spec = entry
        .dense
        .clone()
        .filter(|spec| spec.on)
        .ok_or_else(|| Not::Off.to_string())?;
    spec.check()?;
    // Dates first: a file saved over while it is baked then shows as newer.
    let stamps = std::cell::RefCell::new(HashMap::from([(
        source.to_string(),
        dense::stamp(dir, source),
    )]));
    let bytes = std::fs::read(dir.join(source)).map_err(|e| format!("{source}: {e}"))?;
    let beside = |name: &str| assets::normalize(&format!("{}/{name}", assets::parent_of(source)));
    let resolve = |name: &str| {
        let path = beside(name)?;
        let stamp = dense::stamp(dir, &path);
        stamps.borrow_mut().entry(path.clone()).or_insert(stamp);
        std::fs::read(dir.join(path)).ok()
    };
    let made_from = |receipts: &[dense::Receipt]| {
        receipts
            .iter()
            .filter_map(|receipt| {
                let path = match receipt.name.as_str() {
                    "" => source.to_string(),
                    name => beside(name)?,
                };
                let stamp = stamps.borrow().get(&path).copied().unwrap_or(0);
                Some(seen(&path, receipt, stamp))
            })
            .collect::<Vec<_>>()
    };
    let refuse = |why: Vec<Refusal>, receipts: &[dense::Receipt]| {
        let text = Not::Refused { why: why.clone() }.to_string();
        let turned = Turned {
            made_from: made_from(receipts),
            settings: spec.settings,
            strokes: spec.strokes.clone(),
            why,
        };
        publish(dir, source, &spec, &[], |shelf| {
            shelf.packs.remove(source);
            shelf.refused.insert(source.to_string(), turned);
        })
        .and(Err(text))
    };
    let model = match gltf::read(&bytes, &resolve) {
        Ok(model) => model,
        Err(why) => return refuse(why, &[gltf::receipt("", &bytes)]),
    };
    drop(bytes);

    let old = Shelf::load(dir).packs.get(source).cloned();
    let old = old.and_then(|kept| std::fs::read(dir.join(dense::DIR).join(kept.pack)).ok());
    let before = old.as_deref().and_then(|file| Old::open(file).ok());
    let baked = pool().install(|| match &before {
        Some(before) => bake::bake(&model, &spec.strokes, &spec.settings, before, progress),
        None => bake::bake(&model, &spec.strokes, &spec.settings, &Fresh, progress),
    });
    let baked = match baked {
        Ok(baked) => baked,
        Err(why) if progress.stop.load(Ordering::Relaxed) => return Err(why.to_string()),
        Err(why) => return refuse(vec![why], &model.receipts),
    };
    let file = pool()
        .install(|| bake::pack(&model, &spec.strokes, &spec.settings, &baked))
        .bytes();
    let reused = (baked.report.reused as u32, baked.report.sections as u32);
    drop((baked, before));
    // Opened the way a game will, before anything can name it.
    let pack = Old::open(&file).map_err(|why| format!("{source} didn't come out right: {why}"))?;
    let head = pack.head();
    for page in 0..head.pages.len() as u32 {
        pack.page(page)
            .map_err(|why| format!("{source} didn't come out right: {why}"))?;
    }
    let short = |bytes: &[u8]| {
        let digest = pack::digest16(bytes);
        digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let digest = short(&file);
    let bounds = |of: fn(&blockloom_geometry::cut::ClusterRow) -> [f32; 3],
                  pick: fn(f32, f32) -> f32| {
        (head.graph.clusters.iter().map(of))
            .reduce(|a, b| std::array::from_fn(|i| pick(a[i], b[i])))
            .unwrap_or_default()
    };
    let kept = Kept {
        pack: format!("{}-{digest}.blockgeo", entry.id),
        look: format!("{}-{}.look.glb", entry.id, short(&model.look)),
        bytes: file.len() as u64,
        digest,
        baker: blockloom_geometry::BAKER_VERSION,
        made_from: made_from(&model.receipts),
        settings: spec.settings,
        strokes: spec.strokes.clone(),
        low: bounds(|c| c.low, f32::min),
        high: bounds(|c| c.high, f32::max),
        triangles: model
            .parts
            .iter()
            .map(|part| part.triangles.len() as u64)
            .sum(),
        reused,
        ordinary: model.kept.clone(),
    };
    let files = [(&kept.pack, &file[..]), (&kept.look, &model.look[..])];
    publish(dir, source, &spec, &files, |shelf| {
        shelf.refused.remove(source);
        shelf.packs.insert(source.to_string(), kept.clone());
    })?;
    Ok(kept)
}

/// Writes `files` and changes the shelf to name them, unless the author has
/// asked for something else since `spec` was read.
fn publish(
    dir: &Path,
    source: &str,
    spec: &DenseSpec,
    files: &[(&String, &[u8])],
    change: impl FnOnce(&mut Shelf),
) -> Result<(), String> {
    let _alone = dense::alone();
    if dense::spec_of(&ResourceIndex::load(dir), source).as_ref() != Some(spec) {
        return Err("It was changed while it was being baked: bake it again".into());
    }
    // While nobody else can sweep away what the shelf doesn't name yet.
    for (name, bytes) in files {
        let to = dir.join(dense::DIR).join(name);
        std::fs::create_dir_all(dir.join(dense::DIR)).map_err(|e| e.to_string())?;
        if !to.is_file() {
            blockloom_core::files::write_atomic(&to, bytes)?;
        }
    }
    let index = ResourceIndex::load(dir);
    let mut shelf = Shelf::load(dir);
    change(&mut shelf);
    // A model that was deleted takes its pack with it.
    let there = |path: &String| index.resources.contains_key(path);
    shelf.packs.retain(|path, _| there(path));
    shelf.refused.retain(|path, _| there(path));
    shelf.save(dir)?;
    shelf.sweep(dir);
    Ok(())
}

/// Bakes whatever is out of date, for a build that is about to copy it.
pub(crate) fn bake_all(dir: &Path) -> Result<(), String> {
    for source in streamed(dir) {
        if !is_due(&dense::find(dir, &source, Look::Close)) {
            continue;
        }
        build_control::step(&format!("Baking detail of {source}"))?;
        let progress = Arc::new(Progress::default());
        let over = Arc::new(std::sync::atomic::AtomicBool::new(false));
        // The bake has threads of its own, so somebody has to pass on Cancel.
        let watch = build_control::current().map(|control| {
            let (progress, over) = (progress.clone(), over.clone());
            std::thread::spawn(move || {
                while !over.load(Ordering::Relaxed) {
                    if control.cancelled() {
                        progress.stop.store(true, Ordering::Relaxed);
                    }
                    let (done, all) = (&progress.done, &progress.all);
                    let share = (done.load(Ordering::Relaxed), all.load(Ordering::Relaxed));
                    control.detail(&format!("{} of {} parts", share.0, share.1));
                    std::thread::sleep(Duration::from_millis(100));
                }
            })
        });
        let baked = bake(dir, &source, &progress);
        over.store(true, Ordering::Relaxed);
        if let Some(watch) = watch {
            let _ = watch.join();
        }
        build_control::check()?;
        // One that can't stream ships as it is.
        if let Err(error) = baked
            && !matches!(
                dense::find(dir, &source, Look::Quick),
                Err(Not::Refused { .. })
            )
        {
            return Err(format!("{source}: {error}"));
        }
    }
    Ok(())
}

fn streamed(dir: &Path) -> Vec<String> {
    (ResourceIndex::load(dir).resources.into_iter())
        .filter(|(_, entry)| entry.dense.as_ref().is_some_and(|spec| spec.on))
        .map(|(path, _)| path)
        .collect()
}

/// Whether baking would change the answer.
fn is_due(found: &Result<Kept, Not>) -> bool {
    !matches!(found, Ok(_) | Err(Not::Off | Not::Refused { .. }))
}

/// Starts a bake of every streamed model whose file changed.
pub(crate) fn refresh(jobs: &Jobs, dir: &Path) {
    for source in streamed(dir) {
        // One that is running looks again when it is done.
        if jobs.doing(dir, &source).is_none() && is_due(&dense::find(dir, &source, Look::Quick)) {
            jobs.start(dir, &source);
        }
    }
}

// --- Commands -------------------------------------------------------------------

fn is_model(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".glb") || lower.ends_with(".gltf")
}

fn model_path(dir: &Path, path: &str) -> Result<String, String> {
    assets::normalize(path)
        .filter(|path| is_model(path) && dir.join(path).is_file())
        .ok_or_else(|| NO_MODEL.to_string())
}

fn row(jobs: &Jobs, dir: &Path, shelf: &Shelf, index: &ResourceIndex, path: &str) -> Value {
    let spec = dense::spec_of(index, path);
    let found = dense::check(dir, shelf, path, spec.as_ref(), Look::Quick);
    let doing = jobs.doing(dir, path);
    let state = match (&found, &doing) {
        (_, Some(_)) => "baking",
        (Ok(_), _) => "ready",
        (Err(Not::Off), _) => "off",
        (Err(Not::Refused { .. }), _) => "refused",
        (Err(_), _) => "due",
    };
    let why = found.as_ref().err().map(ToString::to_string);
    let failed = (state == "due").then(|| jobs.failed(dir, path)).flatten();
    let kept = shelf.packs.get(path);
    json!({
        "path": path,
        "state": state,
        "why": failed.or(why),
        "spec": spec.unwrap_or_default(),
        "progress": doing,
        "pack": kept,
        "report": kept.and_then(|kept| report(dir, kept)),
    })
}

/// What the bake said about itself, from the head of the pack.
fn report(dir: &Path, kept: &Kept) -> Option<Value> {
    // Packs are never written to twice, so what one said it will say again.
    static KNOWN: Mutex<Option<HashMap<PathBuf, Value>>> = Mutex::new(None);
    let path = dir.join(dense::DIR).join(&kept.pack);
    let known = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(value) = known().get_or_insert_default().get(&path) {
        return Some(value.clone());
    }
    let head = dense::head(dir, kept).ok()?;
    let triangles = head.triangles(0..head.graph.coarsest);
    let value = json!({
        "bake": head.about.notes.get("report"),
        "notes": head.about.notes.get("notes"),
        "pages": head.pages.len(),
        "clusters": head.graph.clusters.len(),
        "coarsestTriangles": triangles,
        "coarsestBytes": head.gpu_bytes(0),
        "allBytes": (0..head.pages.len() as u32).map(|p| head.gpu_bytes(p)).sum::<u64>(),
        "tableBytes": head.memory(),
        "unit": head.about.lattice.size(),
    });
    known().get_or_insert_default().insert(path, value.clone());
    Some(value)
}

/// Every model that could stream, or the one at `path`.
pub(crate) fn dense_models(state: &SharedState, path: Option<String>) -> Result<Value, String> {
    let (dir, jobs, run) = {
        let s = lock(state)?;
        let run = s.runtime.as_ref().and(s.detail_report.clone());
        (project_dir(&s)?, s.dense.clone(), run)
    };
    let (index, shelf) = (ResourceIndex::load(&dir), Shelf::load(&dir));
    let all = path.is_none();
    let paths = match path {
        Some(path) => vec![model_path(&dir, &path)?],
        None => (index.resources.keys())
            .filter(|path| is_model(path))
            .cloned()
            .collect(),
    };
    let rows: Vec<Value> = paths
        .iter()
        .map(|path| row(&jobs, &dir, &shelf, &index, path))
        .collect();
    Ok(json!({ "models": rows, "all": all, "busy": jobs.busy(), "run": run }))
}

/// Changes what streamed models may take in this project.
pub(crate) fn set_detail(
    state: &SharedState,
    app: &crate::AppHandle,
    mut detail: dense::DetailSettings,
) -> Result<(), String> {
    detail.normalize();
    super::registry::write_settings_with(state, app, |settings| {
        let mut settings = settings.clone();
        settings.detail = detail;
        Ok(settings)
    })
}

/// Has the scene view say how its streamed models are doing, and colour them.
pub(crate) fn watch_detail(
    state: &SharedState,
    app: &crate::AppHandle,
    watch: blockloom_core::dense::view::Watch,
) -> Result<(), String> {
    let mut s = lock(state)?;
    if !watch.on {
        s.detail_report = None;
    }
    s.detail_watch = watch;
    app.publish(&mut s);
    Ok(())
}

/// Changes what is asked for and bakes it. Waits for the bake when told to.
fn ask(
    state: &SharedState,
    path: &str,
    wait: bool,
    change: impl FnOnce(&mut DenseSpec) -> Result<(), String>,
) -> Result<Value, String> {
    let (dir, jobs) = {
        let s = lock(state)?;
        (project_dir(&s)?, s.dense.clone())
    };
    let path = model_path(&dir, path)?;
    let on = {
        // From reading it to writing it, or one of two edits would be lost.
        let _alone = dense::alone();
        let mut spec = dense::spec_of(&ResourceIndex::load(&dir), &path).unwrap_or_default();
        change(&mut spec)?;
        spec.check()?;
        let on = spec.on;
        ResourceIndex::update(&dir, |index| {
            index.entry(&path).dense = (spec != DenseSpec::default()).then_some(spec);
        })?;
        on
    };
    if !on {
        jobs.stop(&dir, &path);
    } else if is_due(&dense::find(&dir, &path, Look::Quick)) {
        if wait {
            jobs.stop(&dir, &path);
            bake(&dir, &path, &Progress::default())?;
        } else {
            jobs.start(&dir, &path);
        }
    }
    follow(state)?;
    dense_models(state, Some(path))
}

/// The world shows a new bake by itself. What collides is only worked out when
/// it is built, which is left for later while somebody is playing.
fn follow(state: &SharedState) -> Result<(), String> {
    let mut s = lock(state)?;
    if !s.running {
        resync_runtime(&mut s);
    }
    Ok(())
}

/// Turns streaming on or off for a model, with settings when given.
pub(crate) fn set_dense(
    state: &SharedState,
    path: String,
    on: bool,
    settings: Option<Settings>,
    companions: Option<Vec<String>>,
    wait: bool,
) -> Result<Value, String> {
    let companions = companions.map(|all| {
        all.iter()
            .map(|one| assets::normalize(one).filter(|one| is_model(one)))
            .collect::<Option<Vec<_>>>()
            .ok_or("A companion is a .glb or .gltf in this project: name its file")
    });
    let companions = companions.transpose()?;
    ask(state, &path, wait, |spec| {
        spec.on = on;
        if let Some(companions) = companions {
            spec.companions = companions;
        }
        if let Some(settings) = settings {
            spec.settings = settings;
        }
        Ok(())
    })
}

/// Moves the surface of a model inside a ball. Only the parts it touches are
/// baked again.
pub(crate) fn edit_dense(
    state: &SharedState,
    path: String,
    stroke: Stroke,
    wait: bool,
) -> Result<Value, String> {
    ask(state, &path, wait, |spec| {
        if !spec.on {
            return Err(
                "Only a streamed model can be edited here: turn detail streaming on".into(),
            );
        }
        if spec.strokes.len() >= MOST_STROKES {
            return Err(format!(
                "A model can carry {MOST_STROKES} strokes: undo some first"
            ));
        }
        spec.strokes.push(stroke);
        Ok(())
    })
}

/// Takes back the last `count` strokes, or all of them.
pub(crate) fn undo_dense_edit(
    state: &SharedState,
    path: String,
    count: Option<usize>,
    wait: bool,
) -> Result<Value, String> {
    ask(state, &path, wait, |spec| {
        if spec.strokes.is_empty() {
            return Err("That model has no strokes to take back: make one first".into());
        }
        let keep = spec.strokes.len().saturating_sub(count.unwrap_or(1));
        spec.strokes.truncate(keep);
        Ok(())
    })
}

/// Bakes a model whatever its state, or every one that is out of date.
pub(crate) fn bake_dense(
    state: &SharedState,
    path: Option<String>,
    wait: bool,
) -> Result<Value, String> {
    let (dir, jobs) = {
        let s = lock(state)?;
        (project_dir(&s)?, s.dense.clone())
    };
    let paths = match &path {
        Some(path) => vec![model_path(&dir, path)?],
        None => (streamed(&dir).into_iter())
            .filter(|path| is_due(&dense::find(&dir, path, Look::Close)))
            .collect(),
    };
    for path in &paths {
        if !wait {
            jobs.start(&dir, path);
            continue;
        }
        jobs.stop(&dir, path);
        bake(&dir, path, &Progress::default()).map_err(|error| format!("{path}: {error}"))?;
    }
    if wait {
        follow(state)?;
    }
    dense_models(state, path)
}

pub(crate) fn cancel_dense(state: &SharedState, path: String) -> Result<Value, String> {
    let (dir, jobs) = {
        let s = lock(state)?;
        (project_dir(&s)?, s.dense.clone())
    };
    if !jobs.stop(&dir, &model_path(&dir, &path)?) {
        return Err("That model isn't being baked: nothing to stop".into());
    }
    dense_models(state, Some(path))
}
