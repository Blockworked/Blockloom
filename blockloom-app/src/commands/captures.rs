//! Captures in the editor: a creator's own photos, depth maps and scans of a
//! place, kept beside the project where no build looks, and what is made
//! from them put in the scene as ordinary actors.
//!
//! Working a capture out takes a while, so nobody waits on the project for
//! it: it is worked out on a copy, and adopting it is turned down if the
//! capture or the scene moved on meanwhile. What it came to is held until
//! something it hangs on changes.

mod files;
mod make;
pub(crate) mod samples;

use super::{auto_save, emit, lock, project_dir, push_undo, reindex, sync_runtime};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use base64::Engine as _;
use blockloom_capture::calibrate::{Calibration, Claim, Standing, calibrate};
use blockloom_capture::camera::{Lens, Pose};
use blockloom_capture::check::{Body, Way, check};
use blockloom_capture::draw::{NOTHING, plain};
use blockloom_capture::pieces::Segment;
use blockloom_capture::score::score;
use blockloom_capture::show::{Mode as Show, Shown, orbit, show, tint};
use blockloom_capture::spec::Capture;
use blockloom_capture::view::View;
use blockloom_capture::work::{LAND, Names, Piece, Ready, Worked, finish, names, work};
use blockloom_capture::{score, splat};
use blockloom_core::captured::{self, Change, settle};
use blockloom_core::physics::motor::MotorOwner;
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::Mode;
use glam::{DVec2, DVec3, Vec3};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const NO_PROJECT: &str = "No project is open: open or create one on the Dashboard";
const MOVED_ON: &str = "The capture changed meanwhile: look at it again, then go on";

/// What the shots come to, whatever anybody decides about it.
struct Evidence {
    ready: Ready,
    worked: Worked,
}

struct Made {
    names: Names,
    pieces: Vec<Piece>,
}

/// The last capture that was worked out, and what may be taken back.
#[derive(Default)]
pub(crate) struct Bench {
    seen: Option<(String, Arc<Evidence>)>,
    made: Option<(String, Arc<Made>)>,
    /// Documents as they were before an edit, by path.
    before: Vec<(PathBuf, Box<Capture>)>,
}

impl std::fmt::Debug for Bench {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bench").finish_non_exhaustive()
    }
}

pub(crate) type Shared = Arc<Mutex<Bench>>;

/// The most edits of a capture that can be taken back.
const BACK: usize = 60;

fn place(state: &SharedState) -> Result<(PathBuf, Shared), String> {
    let s = lock(state)?;
    if s.project().is_none() {
        return Err(NO_PROJECT.into());
    }
    Ok((project_dir(&s)?, s.captures.clone()))
}

fn locked(bench: &Shared) -> std::sync::MutexGuard<'_, Bench> {
    bench.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tells whoever looks at a capture that one changed.
fn moved(state: &SharedState, app: &AppHandle) -> Result<(), String> {
    let mut s = lock(state)?;
    s.captures_moved += 1;
    emit(app, &mut s);
    Ok(())
}

/// What working it out hangs on: everything but what its author decided.
fn evidence_key(dir: &Path, path: &str, capture: &Capture) -> String {
    let mut bare = capture.clone();
    bare.name.clear();
    (bare.revision, bare.leave) = (0, Default::default());
    bare.decisions.clear();
    bare.added.clear();
    bare.known.clear();
    files::hash(format!("{}|{path}|{}", dir.display(), bare.write()).as_bytes())
}

fn made_key(seen: &str, capture: &Capture) -> String {
    let own = json!([capture.decisions, capture.added, capture.known]);
    files::hash(format!("{seen}|{own}").as_bytes())
}

/// The capture as it stands, worked out, or as it was if nothing it hangs on
/// changed.
fn worked_out(
    dir: &Path,
    bench: &Shared,
    path: &str,
) -> Result<(Capture, Arc<Evidence>, Arc<Made>), String> {
    let capture = files::open(dir, path)?;
    capture.allowed()?;
    let key = evidence_key(dir, path, &capture);
    let held = locked(bench).seen.clone().filter(|(k, _)| *k == key);
    let seen = match held {
        Some((_, seen)) => seen,
        None => {
            let quiet = |_: &str, _: f32| {};
            let ready = files::load(dir, path, &capture, &quiet)?;
            let worked = work(&capture, &ready, &quiet)?;
            let seen = Arc::new(Evidence { ready, worked });
            locked(bench).seen = Some((key.clone(), seen.clone()));
            seen
        }
    };
    let key = made_key(&key, &capture);
    let held = locked(bench).made.clone().filter(|(k, _)| *k == key);
    let made = match held {
        Some((_, made)) => made,
        None => {
            let names = names(&capture, &seen.worked.segments);
            let pieces = finish(&capture, &seen.ready, &seen.worked, &names);
            let made = Arc::new(Made { names, pieces });
            locked(bench).made = Some((key, made.clone()));
            made
        }
    };
    Ok((capture, seen, made))
}

/// The actors of the open scene that carry this capture's pieces.
fn owner<'a>(project: &'a Project, path: &str) -> Option<&'a Actor> {
    project.actors.iter().find(|a| {
        let captured = a.components.captured();
        captured.is_some_and(|c| c.capture == path)
    })
}

/// `list-captures`.
pub(crate) fn list(state: &SharedState) -> Result<Value, String> {
    let (dir, _) = place(state)?;
    let s = lock(state)?;
    let project = s.project().ok_or(NO_PROJECT)?;
    let all: Vec<Value> = files::all(&dir)
        .into_iter()
        .map(|path| match files::open(&dir, &path) {
            Ok(c) => json!({
                "capture": path,
                "name": c.name,
                "revision": c.revision,
                "shots": c.shots.len(),
                "scans": c.scans.len(),
                "actor": owner(project, &path).map(|a| a.id.clone()),
                "adopted": owner(project, &path)
                    .and_then(|a| a.components.captured())
                    .map(|c| c.revision),
            }),
            Err(why) => json!({"capture": path, "trouble": why}),
        })
        .collect();
    Ok(json!({"captures": all}))
}

/// `create-capture`: an empty capture in a folder of its own.
pub(crate) fn create(state: &SharedState, app: &AppHandle, name: &str) -> Result<Value, String> {
    let (dir, _) = place(state)?;
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the capture a name".into());
    }
    let word: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let word = word.trim_matches('-').to_string();
    let word = if word.is_empty() {
        "capture".into()
    } else {
        word
    };
    let slug = (1..)
        .map(|n| {
            if n == 1 {
                word.clone()
            } else {
                format!("{word}-{n}")
            }
        })
        .find(|slug| !dir.join(captured::DIR).join(slug).exists())
        .unwrap_or(word);
    let path = format!("{}/{slug}/{slug}.{}", captured::DIR, captured::EXTENSION);
    let capture = Capture {
        id: slug,
        name: name.into(),
        ..Capture::default()
    };
    files::save(&dir, &path, &capture)?;
    moved(state, app)?;
    read(state, &path)
}

fn claim(claim: &Claim) -> Value {
    json!({"standing": claim.standing, "why": claim.why, "holds": claim.holds()})
}

fn calibrated(c: &Calibration) -> Value {
    json!({
        "size": claim(&c.size),
        "up": claim(&c.up),
        "scale": c.frame.scale,
        "pixels": c.pixels,
        "waiting": c.waiting,
        "marks": c.marks,
        "rulers": c.rulers,
        "poses": c.poses,
    })
}

/// `read-capture`: its document, and what marks and rulers say of it.
pub(crate) fn read(state: &SharedState, path: &str) -> Result<Value, String> {
    let (dir, bench) = place(state)?;
    let capture = files::open(&dir, path)?;
    let folder = files::folder(path)?.to_string();
    let missing: Vec<&str> = capture
        .sources()
        .filter(|s| !dir.join(&folder).join(&s.file).is_file())
        .map(|s| s.file.as_str())
        .collect();
    let key = evidence_key(&dir, path, &capture);
    let bench = locked(&bench);
    let s = lock(state)?;
    let own = s.project().and_then(|p| owner(p, path));
    Ok(json!({
        "capture": path,
        "revision": capture.revision,
        "document": capture,
        "calibration": calibrated(&calibrate(&capture)),
        "allowed": capture.allowed().err(),
        "missing": missing,
        "workedOut": bench.seen.as_ref().is_some_and(|(k, _)| *k == key),
        "canUndo": bench.before.iter().any(|(p, _)| *p == dir.join(path)),
        "actor": own.map(|a| a.id.clone()),
        "adopted": own.and_then(|a| a.components.captured()).map(|c| c.revision),
    }))
}

/// Writes a changed capture, moves its revision on and keeps the one before.
fn rework(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    revision: Option<u64>,
    change: impl FnOnce(&Path, &mut Capture) -> Result<Value, String>,
) -> Result<Value, String> {
    let (dir, bench) = place(state)?;
    let before = files::open(&dir, path)?;
    if revision.is_some_and(|r| r != before.revision) {
        return Err(MOVED_ON.into());
    }
    let mut capture = before.clone();
    let mut told = change(&dir, &mut capture)?;
    capture.check()?;
    capture.revision = before.revision + 1;
    files::save(&dir, path, &capture)?;
    {
        let mut bench = locked(&bench);
        bench.before.push((dir.join(path), Box::new(before)));
        let over = bench.before.len().saturating_sub(BACK);
        bench.before.drain(..over);
    }
    told["revision"] = capture.revision.into();
    moved(state, app)?;
    Ok(told)
}

/// `add-capture-files`: copies photos, depth maps, scans, splats and camera
/// lists in.
pub(crate) fn add_files(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    from: Vec<PathBuf>,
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
    rework(state, app, path, None, |dir, capture| {
        let told = files::bring(dir, path, capture, &from, &wish)?;
        Ok(json!({"added": told}))
    })
}

/// Lays a change over a document: objects are joined, `null` takes away and
/// anything else takes the place of what was there.
pub(super) fn lay(over: &mut Value, change: &Value) {
    match (over, change) {
        (Value::Object(over), Value::Object(change)) => {
            for (key, value) in change {
                if value.is_null() {
                    over.remove(key);
                } else {
                    lay(over.entry(key.clone()).or_insert(Value::Null), value);
                }
            }
        }
        (over, change) => *over = change.clone(),
    }
}

/// `edit-capture`: changes a capture's document. Raw files only come in by
/// `add-capture-files`, so a document can't be made to name another one.
pub(crate) fn edit(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    change: &Value,
    revision: Option<u64>,
) -> Result<Value, String> {
    rework(state, app, path, revision, |_, capture| {
        if !change.is_object() {
            return Err("A change is an object with the parts of the capture that change".into());
        }
        let mut document = serde_json::to_value(&*capture).map_err(|e| e.to_string())?;
        lay(&mut document, change);
        let mut next: Capture = serde_json::from_value(document)
            .map_err(|e| format!("That change doesn't fit a capture: {e}"))?;
        let known: Vec<_> = capture.sources().cloned().collect();
        if let Some(other) = next.sources().find(|s| !known.contains(s)) {
            return Err(format!(
                "{} wasn't brought in: add it with add-capture-files",
                other.file
            ));
        }
        next.id.clone_from(&capture.id);
        next.version = capture.version;
        next.known.clone_from(&capture.known);
        *capture = next;
        Ok(json!({}))
    })
}

/// `undo-capture`: takes the last change of a capture's document back.
pub(crate) fn undo(state: &SharedState, app: &AppHandle, path: &str) -> Result<Value, String> {
    let (dir, bench) = place(state)?;
    let now = files::open(&dir, path)?;
    let before = {
        let mut bench = locked(&bench);
        let full = dir.join(path);
        let last = bench.before.iter().rposition(|(p, _)| *p == full);
        last.map(|n| bench.before.remove(n).1)
    };
    let mut before = *before.ok_or("There is no change of this capture to take back")?;
    // What was adopted stays bound to the revision it was adopted at.
    before.revision = now.revision + 1;
    before.known.clone_from(&now.known);
    files::save(&dir, path, &before)?;
    moved(state, app)?;
    Ok(json!({"revision": before.revision}))
}

fn round3(v: Vec3) -> [f32; 3] {
    v.to_array().map(|v| (v * 1000.0).round() / 1000.0)
}

fn told(piece: &Piece, capture: &Capture, unsure: Option<&Vec<String>>) -> Value {
    let [lo, hi] = piece.model.mesh().bounds();
    let decided = capture.decisions.get(&piece.id);
    let empty = piece.model.triangles.is_empty();
    json!({
        "id": piece.id,
        "name": piece.name,
        "role": piece.role,
        "form": piece.form,
        "skip": piece.skip,
        "standing": piece.standing,
        "at": round3(piece.at),
        "lo": if empty { [0.0; 3] } else { round3(lo) },
        "hi": if empty { [0.0; 3] } else { round3(hi) },
        "seen": piece.seen,
        "word": piece.word,
        "spread": piece.spread,
        "triangles": piece.model.triangles.len(),
        "texture": piece.texture.size,
        "colorSeen": piece.texture.share,
        "solids": piece.solids.len(),
        "reach": piece.slab.as_ref().map(|s| s.reach.size()),
        "openings": piece.openings.iter().map(|o| json!({
            "at": piece.slab.as_ref().map(|s| (o.shape.lo - s.reach.lo).to_array()),
            "size": o.shape.size().to_array(),
            "clear": o.clear.to_array(),
            "toFloor": o.to_floor,
            "authored": o.authored,
        })).collect::<Vec<_>>(),
        "notes": piece.notes,
        "decided": decided,
        "unsure": unsure,
    })
}

/// `work-out-capture`: what the shots come to, as pieces.
pub(crate) fn work_out(state: &SharedState, app: &AppHandle, path: &str) -> Result<Value, String> {
    let (dir, bench) = place(state)?;
    let started = std::time::Instant::now();
    let (mut capture, seen, made) = worked_out(&dir, &bench, path)?;
    let mut known = capture.known.clone();
    for (id, segment) in made.names.ids.iter().zip(&seen.worked.segments) {
        if !made.names.unsure.contains_key(id) {
            known.insert(id.clone(), Segment::known(segment));
        }
    }
    if known != capture.known {
        // So the same things are called the same after the next shots. It is
        // nobody's decision, so the revision stays.
        let now = files::open(&dir, path)?;
        if now.revision != capture.revision {
            return Err(MOVED_ON.into());
        }
        capture.known = known;
        files::save(&dir, path, &capture)?;
        let key = made_key(&evidence_key(&dir, path, &capture), &capture);
        locked(&bench).made = Some((key, made.clone()));
        moved(state, app)?;
    }
    Ok(report(
        &capture,
        &seen,
        &made,
        started.elapsed().as_millis() as u64,
    ))
}

fn report(capture: &Capture, seen: &Evidence, made: &Made, ms: u64) -> Value {
    let worked = &seen.worked;
    let pieces: Vec<Value> = made
        .pieces
        .iter()
        .map(|p| told(p, capture, made.names.unsure.get(&p.id)))
        .collect();
    json!({
        "revision": capture.revision,
        "cell": worked.cell,
        "region": worked.region,
        "calibration": calibrated(&seen.ready.calibration),
        "surface": {
            "unseen": worked.counts[0],
            "conflicted": worked.counts[1],
            "thin": worked.counts[2],
            "seen": worked.counts[3],
        },
        "crumbs": worked.crumbs,
        "pieces": pieces,
        "key": key(),
        "missing": made.names.missing,
        "ms": ms,
    })
}

/// `same-capture-piece`: says which piece of before one that could be either
/// is, or that it is new.
pub(crate) fn same(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    piece: &str,
    was: Option<String>,
) -> Result<Value, String> {
    let (dir, bench) = place(state)?;
    let (_, seen, made) = worked_out(&dir, &bench, path)?;
    let n = made.names.ids.iter().position(|id| id == piece);
    let n =
        n.ok_or_else(|| format!("There is no piece \"{piece}\": work the capture out first"))?;
    let known = seen.worked.segments[n].known();
    rework(state, app, path, None, |_, capture| {
        let id = was.unwrap_or_else(|| piece.to_string());
        if id != piece {
            if !capture.known.contains_key(&id) {
                return Err(format!("There was no piece \"{id}\" before"));
            }
            capture.known.remove(piece);
        }
        capture.known.insert(id.clone(), known);
        Ok(json!({"piece": id}))
    })
}

fn png(size: [u32; 2], rgb: &[[u8; 3]]) -> Result<String, String> {
    let raw: Vec<u8> = rgb.iter().flatten().copied().collect();
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_raw(size[0], size[1], raw)
        .ok_or("The picture came out empty")?
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(out.into_inner()))
}

/// What to look at, and from where.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Look {
    /// `look`, `support`, `pieces`, `solids`, `splats` or `photo`.
    mode: String,
    /// From where this shot was taken.
    shot: Option<String>,
    yaw: f64,
    pitch: f64,
    /// How far off, in lengths of the place.
    far: f64,
    /// Looks at this spot in place of the middle.
    at: Option<[f64; 3]>,
    size: [u32; 2],
    piece: Option<String>,
    /// The part of a photo to show, in its own pixels: left, top, right and
    /// bottom.
    part: Option<[f64; 4]>,
    /// Pixels of the picture to say more about.
    pick: Option<[f64; 2]>,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            mode: "look".into(),
            shot: None,
            yaw: 35.0,
            pitch: 35.0,
            far: 0.9,
            at: None,
            size: [640, 480],
            piece: None,
            part: None,
            pick: None,
        }
    }
}

/// `view-capture`: a picture of a capture or of what came of it.
pub(crate) fn view(state: &SharedState, path: &str, look: Option<Look>) -> Result<Value, String> {
    let look = look.unwrap_or_default();
    let (dir, bench) = place(state)?;
    let size = look.size.map(|v| v.clamp(16, 1600));
    if look.mode == "photo" {
        let capture = files::open(&dir, path)?;
        let id = look
            .shot
            .as_deref()
            .ok_or("Say which shot's photo to show")?;
        let shot = capture
            .shot(id)
            .ok_or_else(|| format!("There is no shot \"{id}\""))?;
        let photo = files::photo(&dir, path, shot)?;
        let whole = photo.size.map(f64::from);
        let [x0, y0, x1, y1] = look.part.unwrap_or([0.0, 0.0, whole[0], whole[1]]);
        let lo = [x0.clamp(0.0, whole[0] - 1.0), y0.clamp(0.0, whole[1] - 1.0)];
        let wide = [
            (x1.min(whole[0]) - lo[0]).max(1.0),
            (y1.min(whole[1]) - lo[1]).max(1.0),
        ];
        let fit = (f64::from(size[0]) / wide[0]).min(f64::from(size[1]) / wide[1]);
        let fit = if look.part.is_some() {
            fit
        } else {
            fit.min(1.0)
        };
        let size = wide.map(|v| ((v * fit).round() as u32).max(1));
        let rgb: Vec<[u8; 3]> = (0..size[0] * size[1])
            .map(|n| {
                let px = [n % size[0], n / size[0]].map(|v| (f64::from(v) + 0.5) / fit);
                let px = DVec2::new(px[0] + lo[0], px[1] + lo[1]);
                photo.near(px).map(|v| v as u8)
            })
            .collect();
        return Ok(json!({"png": png(size, &rgb)?, "size": size, "photo": photo.size, "fit": fit}));
    }
    let (capture, seen, made) = worked_out(&dir, &bench, path)?;
    let region = seen.worked.region;
    let (mut lo, mut hi) = (DVec3::from(region.lo), DVec3::from(region.hi));
    if let Some(at) = look.at.map(DVec3::from) {
        let half = (hi - lo) / 2.0;
        (lo, hi) = (at - half, at + half);
    }
    let (lens, pose) = match look.shot.as_deref() {
        Some(id) => {
            let view = seen.ready.views.iter().find(|v| v.id == id);
            let view = view.ok_or_else(|| format!("Shot \"{id}\" has no place yet"))?;
            let [w, h] = view.lens.size.map(f64::from);
            let fit = (f64::from(size[0]) / w).min(f64::from(size[1]) / h);
            let size = [w * fit, h * fit].map(|v| (v.round() as u32).max(1));
            (plain(&view.lens.sized(size)), view.pose)
        }
        None => {
            let lens = Lens::flat("look", size, f64::from(size[1]) * 0.9);
            (lens, orbit(lo, hi, look.yaw, look.pitch, look.far))
        }
    };
    let shown = if look.mode == "splats" {
        let all = files::splats(&dir, path, &capture)?;
        // How a place looks is only shown where photos that were kept out
        // bear it out.
        splat::judge(&all, &seen.ready.views).good()?;
        let (rgb, _) = splat::paint(&all, &lens, &pose);
        Shown {
            size: lens.size,
            piece: vec![NOTHING; rgb.len()],
            deep: vec![0.0; rgb.len()],
            rgb: rgb
                .into_iter()
                .map(|c| c.map(|v| v.clamp(0.0, 255.0) as u8))
                .collect(),
        }
    } else {
        let mode = match look.mode.as_str() {
            "look" | "" => Show::Look,
            "support" => Show::Support,
            "pieces" => Show::Pieces,
            "solids" => Show::Solids,
            other => {
                return Err(format!(
                    "There is no way to look called \"{other}\": look, support, pieces, solids, splats or photo"
                ));
            }
        };
        let picked = look.piece.as_ref();
        let picked = picked.and_then(|id| made.pieces.iter().position(|p| p.id == *id));
        show(&seen.worked, &made.pieces, &lens, &pose, mode, picked)
    };
    let mut answer = json!({"png": png(shown.size, &shown.rgb)?, "size": shown.size});
    if let Some([x, y]) = look.pick {
        answer["picked"] = true.into();
        answer["pick"] = pick(&lens, &pose, &shown, &made, [x, y]);
    }
    Ok(answer)
}

fn pick(lens: &Lens, pose: &Pose, shown: &Shown, made: &Made, [x, y]: [f64; 2]) -> Value {
    let [w, h] = shown.size;
    if x < 0.0 || y < 0.0 || x >= f64::from(w) || y >= f64::from(h) {
        return Value::Null;
    }
    let n = (y as u32 * w + x as u32) as usize;
    let deep = shown.deep[n];
    if deep <= 0.0 {
        return Value::Null;
    }
    let spot = lens
        .ray(DVec2::new(x, y))
        .map(|r| pose.out(r * f64::from(deep)));
    let piece = made.pieces.get(shown.piece[n] as usize);
    // Where it is along a wall, for cutting an opening there.
    let along = piece.zip(spot).and_then(|(p, spot)| {
        let slab = p.slab.as_ref()?;
        Some((slab.face.take(spot.as_vec3()) - slab.reach.lo).to_array())
    });
    json!({
        "piece": piece.map(|p| p.id.clone()),
        "at": spot.map(|p| round3(p.as_vec3())),
        "along": along,
    })
}

fn steered(project: &Project) -> Option<&Actor> {
    project.active_scene().actors.iter().find(|a| {
        let motor = a.components.character_motor();
        motor.is_some_and(|m| m.owner == MotorOwner::Player)
    })
}

/// The body that has to fit: the project's own player, or a person where it
/// has none.
fn player(project: &Project) -> Body {
    let own = steered(project).and_then(|a| a.components.character_controller());
    own.map_or_else(Body::default, |c| Body {
        radius: c.radius,
        height: c.height.max(c.radius * 2.0),
        step: c.step_offset,
    })
}

/// `check-capture`: how the pieces hold up against shots nothing was made
/// from, and whether what stops a body is where something was seen.
pub(crate) fn check_it(
    state: &SharedState,
    path: &str,
    body: Option<Body>,
) -> Result<Value, String> {
    let (dir, bench) = place(state)?;
    let (capture, seen, made) = worked_out(&dir, &bench, path)?;
    let body = match body {
        Some(body) => body,
        None => lock(state)?.project().map_or_else(Body::default, player),
    };
    if !(body.radius > 0.01 && body.height >= body.radius * 2.0 && body.step >= 0.0) {
        return Err("A body needs a radius and a height of twice that or more".into());
    }
    let views: Vec<&View> = seen.ready.views.iter().collect();
    let held: Vec<score::Score> = views
        .iter()
        .filter(|v| v.held)
        .map(|v| score(v, &made.pieces, seen.worked.cell, &seen.worked.region))
        .collect();
    let said = check(&seen.worked, &made.names, &made.pieces, &views, &body);
    let mut troubles = Vec::new();
    let name = |id: &str| {
        let piece = made.pieces.iter().find(|p| p.id == id);
        piece.map_or_else(|| id.to_string(), |p| p.name.clone())
    };
    if held.is_empty() {
        troubles
            .push("Nothing was kept out to check with: hold back a shot or two in ten".to_string());
    }
    for score in held
        .iter()
        .filter(|s| s.spots > 0 && (s.right < 0.75 || s.false_solid > 0.05))
    {
        troubles.push(format!(
            "From shot {}, {:.0} percent is where it should be and {:.0} percent is solid where it was empty",
            score.id,
            score.right * 100.0,
            score.false_solid * 100.0
        ));
    }
    for s in &said.pieces {
        if s.air > 0.15 {
            troubles.push(format!(
                "{:.0} percent of what stops a body at {} is where the shots looked through",
                s.air * 100.0,
                name(&s.id)
            ));
        }
        if s.bare > 0.1 {
            troubles.push(format!(
                "Nothing stops a body at {:.0} percent of {}",
                s.bare * 100.0,
                name(&s.id)
            ));
        }
    }
    for passage in &said.passages {
        let wall = name(&passage.piece);
        match &passage.way {
            Way::Clear { .. } => {}
            Way::Tight => troubles.push(format!(
                "The opening in {wall} is {:.2} by {:.2} m, too small for a body {:.2} m wide and {:.2} m tall",
                passage.clear[0],
                passage.clear[1],
                body.radius * 2.0,
                body.height
            )),
            Way::Blocked { by } => {
                troubles.push(format!("{by} is in the way of the opening in {wall}"));
            }
            Way::NoFloor { .. } => {
                troubles.push(format!("There is no floor at the opening in {wall}"));
            }
            Way::Unseen => troubles.push(format!("Nobody saw where the opening in {wall} goes")),
        }
    }
    let splats = capture.splats.as_ref().map(|_| {
        let judged =
            files::splats(&dir, path, &capture).map(|all| splat::judge(&all, &seen.ready.views));
        match judged {
            Ok(judged) => json!({"judged": judged, "why": judged.good().err()}),
            Err(why) => json!({"why": why}),
        }
    });
    Ok(json!({
        "revision": capture.revision,
        "held": held,
        "pieces": said.pieces,
        "passages": said.passages,
        "troubles": troubles,
        "splats": splats,
    }))
}

/// What the scene has to be like for an adoption to still be the one that
/// was looked at.
fn moment(s: &AppState) -> Option<(u64, String)> {
    let open = s.open.as_ref()?;
    Some((
        open.tracker.generation,
        open.project.active_scene().id.clone(),
    ))
}

/// `adopt-capture`: puts a capture's pieces in the scene as one undo step, or
/// says what that would change. It goes by the very revision somebody looked
/// at.
pub(crate) fn adopt(
    state: &SharedState,
    app: &AppHandle,
    path: &str,
    revision: u64,
    again: Vec<String>,
    plan: bool,
) -> Result<Value, String> {
    let (dir, bench) = place(state)?;
    let (capture, seen, made) = worked_out(&dir, &bench, path)?;
    if capture.revision != revision {
        return Err(MOVED_ON.into());
    }
    if let Some((id, like)) = made.names.unsure.iter().next() {
        return Err(format!(
            "\"{id}\" could be {} of before: say which with same-capture-piece, or that it is new",
            like.join(" or ")
        ));
    }
    let (project, root, before) = {
        let s = lock(state)?;
        ready(&s)?;
        let project = s.project().ok_or(NO_PROJECT)?;
        if project.world.mode != Mode::ThreeD {
            return Err("Captured places are 3D: open or make a 3D scene".into());
        }
        (project.clone(), owner(project, path).cloned(), moment(&s))
    };
    let fresh = root.is_none();
    let root = root.unwrap_or_else(|| {
        let mut root = Actor::blank(
            project.active_scene().unique_actor_name(&capture.name),
            Mode::ThreeD,
        );
        for part in ["Look", "Body"] {
            root.components.remove(part);
        }
        root
    });
    let slug = &capture.id;
    let spot = make::Spot::of(&root.placement());
    let land = seen.worked.land.as_ref();
    let (wanted, new) = make::actors(&capture, slug, &made.pieces, land, &spot)?;
    if wanted.is_empty() {
        return Err("Every piece is left out: take one in first".into());
    }
    // A piece that is only part of another now, or was left out, goes.
    let out: BTreeSet<String> = made
        .pieces
        .iter()
        .filter(|p| p.skip)
        .map(|p| p.id.clone())
        .chain(
            capture
                .decisions
                .iter()
                .filter(|(_, d)| d.into.is_some())
                .map(|(id, _)| id.clone()),
        )
        .collect();
    let again: BTreeSet<String> = again.into_iter().collect();
    let settled = settle(&project.actors, &root, wanted, &out, &again);
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for line in &settled.lines {
        *counts
            .entry(format!("{:?}", line.change).to_lowercase())
            .or_default() += 1;
    }
    let mut answer = json!({
        "revision": revision,
        "actor": root.id,
        "lines": settled.lines,
        "counts": counts,
        "changes": settled.changes(),
        "summary": summary(&settled.lines),
    });
    if plan {
        return Ok(answer);
    }
    // One that is there already was made by the same bytes, unless somebody
    // painted on it, and then it stays theirs.
    let new: Vec<_> = new
        .into_iter()
        .filter(|(file, _)| !dir.join(file).exists())
        .collect();
    for (file, bytes) in &new {
        let file = dir.join(file);
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        blockloom_core::files::write_atomic(&file, bytes)?;
    }
    reindex(&dir);
    let mut s = lock(state)?;
    ready(&s)?;
    if moment(&s) != before || project_dir(&s)? != dir {
        return Err("The scene changed meanwhile: look at what would change again".into());
    }
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        let id = root.id.clone();
        let scene = project.active_scene_mut();
        if fresh {
            scene.actors.push(root);
        }
        settled.apply(scene, &id, path, revision);
        answer["actor"] = id.into();
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(answer)
}

fn ready(s: &AppState) -> Result<(), String> {
    match s.running || s.paused {
        true => Err("Stop the game to adopt a capture".into()),
        false => Ok(()),
    }
}

fn summary(lines: &[captured::Line]) -> String {
    let count = |change: Change| lines.iter().filter(|l| l.change == change).count();
    let mut out = Vec::new();
    for (change, what) in [
        (Change::Added, "new"),
        (Change::Updated, "brought up to date"),
        (Change::Merged, "brought up to date around your changes"),
        (Change::Same, "the same"),
        (Change::Removed, "taken out"),
        (
            Change::Kept,
            "left out of the capture but changed by you, so kept",
        ),
        (Change::Unseen, "not seen this time, so kept"),
        (Change::Deleted, "deleted by you, so left out"),
    ] {
        match count(change) {
            0 => {}
            n => out.push(format!("{n} {what}")),
        }
    }
    out.join(", ")
}

/// `delete-capture`: takes a capture's document and raw files off the disk.
/// What was adopted from it stays in the scene.
pub(crate) fn delete(state: &SharedState, app: &AppHandle, path: &str) -> Result<(), String> {
    let (dir, bench) = place(state)?;
    let folder = files::folder(path)?.to_string();
    let home = dir.join(&folder);
    // Only ever the capture's own folder, one under where they are kept.
    let own = Path::new(&folder).parent() == Some(Path::new(captured::DIR));
    let real = home
        .canonicalize()
        .map_err(|_| "There is no such capture")?;
    let kept = dir
        .join(captured::DIR)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !own || real.parent() != Some(&kept) || !dir.join(path).is_file() {
        return Err("That isn't a capture of this project".into());
    }
    std::fs::remove_dir_all(&real).map_err(|e| format!("{folder}: {e}"))?;
    let mut bench = locked(&bench);
    (bench.seen, bench.made) = (None, None);
    let full = dir.join(path);
    bench.before.retain(|(p, _)| *p != full);
    drop(bench);
    moved(state, app)?;
    Ok(())
}

/// `capture-land-reference`: the ground that was seen as an example a world
/// graph can be matched to. Where nobody saw it, it says nothing.
pub(crate) fn land_reference(state: &SharedState, path: &str) -> Result<Value, String> {
    use blockloom_worldgen::fit::evidence::{Evidence as Example, Shown};
    use blockloom_worldgen::fit::land::{Land, Spot};
    let (dir, bench) = place(state)?;
    let (capture, seen, made) = worked_out(&dir, &bench, path)?;
    let land = seen.worked.land.as_ref();
    let land = land.ok_or("This capture has no open land: turn Open land on in its settings")?;
    let (lo, wide) = (
        land.lo,
        [0, 1].map(|a| (land.size[a] - 1) as f32 * land.step),
    );
    let origin = [lo.x, lo.y].map(|v| v.ceil() as i32);
    let size = [0, 1]
        .map(|a| ((lo.to_array()[a] + wide[a]).floor() as i32 - origin[a] + 1).max(0) as usize);
    if size.iter().any(|v| *v < 16) {
        return Err(format!(
            "A world graph needs 16 metres of land or more each way to learn from, and this is {} by {}",
            size[0], size[1]
        ));
    }
    let spots = (0..size[0] * size[1])
        .map(|n| {
            let (x, z) = (
                (origin[0] + (n % size[0]) as i32) as f32,
                (origin[1] + (n / size[0]) as i32) as f32,
            );
            let near = [x - lo.x, z - lo.y].map(|v| (v / land.step).round() as usize);
            let seen = near[0] < land.size[0]
                && near[1] < land.size[1]
                && land.known[near[1] * land.size[0] + near[0]];
            Spot {
                height: land.at(x, z).filter(|_| seen).map(f64::from),
                ..Spot::default()
            }
        })
        .collect();
    let file = format!("{}/{}-land.blockref", files::folder(path)?, capture.id);
    let example = Example {
        source: "heights".into(),
        note: format!(
            "Ground seen in the capture {}. {}",
            capture.name, capture.leave.note
        )
        .trim()
        .into(),
        assumed: vec!["One step of a graph is one metre.".into()],
        shown: Shown::Land(Land {
            origin,
            size,
            scale: 1,
            level: true,
            names: Vec::new(),
            spots,
            marks: None,
        }),
        soil: BTreeMap::new(),
        rock: None,
        water: None,
        stamps: Vec::new(),
    };
    let known = made.pieces.iter().find(|p| p.id == LAND);
    let share = known.map_or(0.0, |p| p.seen / (p.seen + p.word).max(1e-3));
    blockloom_core::files::write_atomic(&dir.join(&file), example.write())?;
    Ok(json!({"file": file, "size": size, "seen": share}))
}

/// `try-capture`: walks a body through every opening of the adopted place, in
/// a world of its own with the game's real physics and nothing else of the
/// scene.
pub(crate) fn try_it(state: &SharedState, path: &str) -> Result<Value, String> {
    let (dir, bench) = place(state)?;
    let (_, seen, made) = worked_out(&dir, &bench, path)?;
    let (project, runtime, spot, body) = {
        let s = lock(state)?;
        let mut project = s.project().cloned().ok_or(NO_PROJECT)?;
        let own = owner(&project, path)
            .ok_or("Adopt the capture first: it is the scene that is walked")?;
        let spot = make::Spot::of(&own.placement());
        let body = player(&project);
        // Only the place itself: a door in it may well be shut.
        let mut kept = BTreeSet::from([own.id.clone()]);
        let made = own.components.captured().into_iter();
        kept.extend(made.flat_map(|c| c.made.iter().map(|m| m.actor.clone())));
        kept.extend(steered(&project).map(|a| a.id.clone()));
        let scene = project.active_scene_mut();
        scene.actors.retain(|a| kept.contains(&a.id));
        let runtime =
            super::project_runtime_for(&s)?.unwrap_or_else(blockloom_protocol::runtime_path);
        (project, runtime, spot, body)
    };
    let views: Vec<&View> = seen.ready.views.iter().collect();
    let said = check(&seen.worked, &made.names, &made.pieces, &views, &body);
    let mut walks = Vec::new();
    let mut done: Vec<Vec3> = Vec::new();
    for passage in &said.passages {
        // Both sides of a wall have the same opening.
        if done.iter().any(|p| p.distance(passage.middle) < 0.8) {
            continue;
        }
        done.push(passage.middle);
        let Some(piece) = made.pieces.iter().find(|p| p.id == passage.piece) else {
            continue;
        };
        let Some(slab) = &piece.slab else { continue };
        let way = slab.face.way();
        // Set down on it, not into it.
        let foot = passage.foot + Vec3::Y * 0.01;
        let aside = match passage.way {
            Way::Clear { aside } => slab.face.u * aside,
            _ => Vec3::ZERO,
        };
        let stops: Vec<[f32; 3]> = [1.0, 0.0, -1.0]
            .map(|far| spot.world(foot + aside + way * far))
            .to_vec();
        walks.push(json!({"name": piece.name, "stops": stops}));
    }
    if walks.is_empty() {
        return Err(
            "There is no opening that goes down to a floor, so nothing to walk through".into(),
        );
    }
    let pack = blockloom_core::pack::GamePack::new(project);
    let write = |ending: &str, text: String| {
        tempfile::Builder::new()
            .prefix("blockloom-capture-")
            .suffix(ending)
            .tempfile()
            .and_then(|file| std::fs::write(file.path(), text).map(|()| file))
            .map_err(|e| format!("couldn't write the scene to try: {e}"))
    };
    let scene = write(
        ".json",
        serde_json::to_string(&pack).map_err(|e| e.to_string())?,
    )?;
    let ways = write(".json", json!(walks).to_string())?;
    let output = blockloom_core::process::background_command(runtime)
        .arg("--try-walk")
        .arg(scene.path())
        .arg(ways.path())
        .arg(&dir)
        .output()
        .map_err(|e| format!("couldn't start the game runtime to try it: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let walked: Option<Value> = text
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line).ok());
    walked.map(|walks| json!({"walks": walks})).ok_or_else(|| {
        let why = String::from_utf8_lossy(&output.stderr);
        match why.trim().lines().last() {
            Some(why) if !why.is_empty() => why.to_string(),
            _ => "The try ended without a result: play it by hand".into(),
        }
    })
}

/// What is wrong with the captured places of a project, for the Problems
/// panel.
pub(crate) fn troubles(project: &Project, dir: &Path) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Err(why) = captured::may_leave(project, dir) {
        out.push(("warning", why));
    }
    for scene in &project.scenes {
        for actor in &scene.actors {
            let Some(own) = actor.components.captured() else {
                continue;
            };
            let Ok(capture) = files::open(dir, &own.capture) else {
                continue;
            };
            if capture.revision != own.revision {
                out.push((
                    "warning",
                    format!(
                        "{}: {} was adopted before its capture last changed: adopt it again",
                        scene.name, actor.name
                    ),
                ));
            }
        }
    }
    out
}

/// Deletes textures and models of pieces nothing uses any more. Only as a
/// project opens, when there is no undo that could want them back.
pub(crate) fn tidy(project: &Project, dir: &Path) {
    if !dir.join(captured::TEXTURES).is_dir() {
        return;
    }
    let document = serde_json::to_string(project).unwrap_or_default();
    for file in captured::spare(dir, &document) {
        // A name says what is in it. One that somebody worked on is theirs.
        let stem = file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let own = std::fs::read(&file).map(|bytes| files::hash(&bytes));
        if own.is_ok_and(|hash| stem.ends_with(&format!("-{}", &hash[..10])))
            && let Err(e) = std::fs::remove_file(&file)
        {
            tracing::warn!("Couldn't tidy {}: {e}", file.display());
        }
    }
}

/// What each way a claim can stand is shown in.
fn key() -> Value {
    [
        ("Seen well", Standing::Seen),
        ("Seen too little", Standing::Thin),
        ("Shots disagree", Standing::Conflicted),
        ("Your word", Standing::Authored),
    ]
    .map(|(name, standing)| json!({"name": name, "color": tint(standing)}))
    .to_vec()
    .into()
}
