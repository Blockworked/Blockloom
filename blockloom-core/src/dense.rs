//! Detail streaming: which models draw from a pack of clusters instead of
//! their own file, and whether that pack still matches it.
//!
//! What an author asks for is kept with the file's id in `assets.index`. What
//! was baked is under `.blockloom/geometry/`, with a shelf that says what it
//! was made from. The pack is only ever a copy: a model whose pack is missing
//! or out of date draws the ordinary way, and [`find`] says why.

pub mod view;

use crate::resources::ResourceIndex;
use crate::{files, vfs};
use blockloom_geometry::budget::Limits;
use blockloom_geometry::edit::Stroke;
pub use blockloom_geometry::spec::{Receipt, Refusal, Settings};
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

/// Where packs are kept in a project, and in a game made from it.
pub const DIR: &str = ".blockloom/geometry";
pub const SHELF: &str = "shelf.json";
const SHELF_FORMAT: u32 = 1;
/// How long a pack is safe without being on the shelf.
const NEW: std::time::Duration = std::time::Duration::from_secs(600);

/// What an author chose for a model file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DenseSpec {
    /// Off keeps the strokes for when it is turned on again.
    pub on: bool,
    pub settings: Settings,
    /// Changes made to the model in Studio, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<Stroke>,
    /// Model files with the same shape and origin, such as a simple one to
    /// collide with, that the strokes change too. Project-relative.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub companions: Vec<String>,
}

/// The most strokes a model can carry.
pub const MOST_STROKES: usize = 4096;

impl DenseSpec {
    pub fn check(&self) -> Result<(), String> {
        self.settings.check()?;
        if self.strokes.len() > MOST_STROKES {
            return Err(format!(
                "A model can carry {MOST_STROKES} strokes: make the change in the model file instead"
            ));
        }
        self.strokes.iter().try_for_each(Stroke::check)
    }
}

/// What streamed models may take altogether, and how fine they get.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct DetailSettings {
    /// Triangles on the graphics card, in MiB. Includes what is on its way in
    /// and what is on its way out.
    #[schema(label = "Graphics memory (MiB)", min = 1.0, max = 65536.0)]
    pub gpu_mb: u32,
    /// Everything being loaded, in MiB, with the tables of what there is.
    #[schema(label = "Loading memory (MiB)", min = 1.0, max = 65536.0)]
    pub cpu_mb: u32,
    /// The most that is sent to the graphics card in one frame, in MiB.
    #[schema(label = "Sent per frame (MiB)", min = 0.25, max = 1024.0)]
    pub upload_mb: f32,
    /// How far a surface may be from the real one, in pixels.
    #[schema(label = "Error (pixels)", min = 0.25, max = 64.0)]
    pub pixels: f32,
}

impl Default for DetailSettings {
    fn default() -> Self {
        Self {
            gpu_mb: 256,
            cpu_mb: 96,
            upload_mb: 4.0,
            pixels: 1.0,
        }
    }
}

impl DetailSettings {
    pub fn normalize(&mut self) {
        let other = Self::default();
        let keep = |v: f32, low: f32, high: f32, other: f32| match v.is_finite() {
            true => v.clamp(low, high),
            false => other,
        };
        self.gpu_mb = self.gpu_mb.clamp(1, 65536);
        self.cpu_mb = self.cpu_mb.clamp(1, 65536);
        self.upload_mb = keep(self.upload_mb, 0.25, 1024.0, other.upload_mb);
        self.pixels = keep(self.pixels, 0.25, 64.0, other.pixels);
    }

    pub fn limits(&self) -> Limits {
        Limits {
            gpu: (self.gpu_mb as u64) << 20,
            cpu: (self.cpu_mb as u64) << 20,
            upload: (self.upload_mb as f64 * f64::from(1 << 20)) as u64,
            pixels: self.pixels,
            ..Limits::default()
        }
    }
}

/// A file a pack was made from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    /// Project-relative.
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    /// When it was last written, in nanoseconds since 1970. Only says whether
    /// it is worth reading again.
    pub modified: u64,
}

/// A pack on the shelf.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    /// File names in [`DIR`]. Never written to twice, so whoever has the old
    /// one open can go on reading it.
    pub pack: String,
    pub look: String,
    pub bytes: u64,
    /// Names this bake.
    pub digest: String,
    pub baker: u32,
    pub made_from: Vec<Seen>,
    pub settings: Settings,
    pub strokes: Vec<Stroke>,
    /// Around the model's own origin.
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub triangles: u64,
    /// Sections that were kept from the bake before, of how many.
    #[serde(default)]
    pub reused: (u32, u32),
    /// Parts drawn the ordinary way, and why.
    #[serde(default)]
    pub ordinary: Vec<Refusal>,
}

/// Every pack there is, by the model it is for.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    pub format: u32,
    pub packs: BTreeMap<String, Kept>,
    /// Models that couldn't be baked as they were, and why.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub refused: BTreeMap<String, Turned>,
}

/// A bake that was refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turned {
    pub made_from: Vec<Seen>,
    pub settings: Settings,
    pub strokes: Vec<Stroke>,
    pub why: Vec<Refusal>,
}

impl Shelf {
    pub fn load(dir: &Path) -> Self {
        vfs::read_to_string(&dir.join(DIR).join(SHELF))
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .filter(|shelf| shelf.format == SHELF_FORMAT)
            .unwrap_or_default()
    }

    pub fn save(&mut self, dir: &Path) -> Result<(), String> {
        self.format = SHELF_FORMAT;
        let to = dir.join(DIR);
        std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        files::write_atomic(&to.join(SHELF), text + "\n")
    }

    /// Deletes packs nothing on the shelf names. A new one may be another
    /// editor's that is about to name it, and one that is still open on
    /// Windows can't be: both stay until next time.
    pub fn sweep(&self, dir: &Path) {
        self.sweep_older(dir, NEW);
    }

    fn sweep_older(&self, dir: &Path, than: std::time::Duration) {
        let Ok(files) = std::fs::read_dir(dir.join(DIR)) else {
            return;
        };
        for file in files.flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            let ours = name.ends_with(".blockgeo") || name.ends_with(".look.glb");
            let age =
                (file.metadata().and_then(|m| m.modified()).ok()).and_then(|at| at.elapsed().ok());
            if ours
                && age.is_some_and(|age| age >= than)
                && !self
                    .packs
                    .values()
                    .any(|k| k.pack == name || k.look == name)
            {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }
}

/// Why a model isn't streaming.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Not {
    /// Nobody asked for it.
    Off,
    Unbaked,
    SourceChanged {
        file: String,
    },
    SettingsChanged,
    StrokesChanged,
    OtherVersion,
    Missing,
    Refused {
        why: Vec<Refusal>,
    },
}

impl std::fmt::Display for Not {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const AGAIN: &str = "bake its detail again";
        match self {
            Self::Off => write!(out, "Detail streaming is off for this model: turn it on"),
            Self::Unbaked => write!(out, "Its detail isn't baked yet: bake it"),
            Self::SourceChanged { file } => write!(out, "{file} changed since the bake: {AGAIN}"),
            Self::SettingsChanged => write!(out, "Its settings changed since the bake: {AGAIN}"),
            Self::StrokesChanged => write!(out, "It was edited since the bake: {AGAIN}"),
            Self::OtherVersion => write!(out, "Another version of Blockloom baked it: {AGAIN}"),
            Self::Missing => write!(out, "Its detail pack is gone: {AGAIN}"),
            Self::Refused { why } => {
                let all: Vec<String> = why.iter().map(ToString::to_string).collect();
                write!(out, "{}", all.join(". "))
            }
        }
    }
}

/// How hard to look at the files a pack was made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Read a file again only when its length or date moved.
    Quick,
    /// Read all of them.
    Close,
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn modified(meta: &std::fs::Metadata) -> u64 {
    (meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos() as u64)
}

/// Notes a file as it was read: `bytes` is what the bake used.
pub fn seen(dir: &Path, path: &str, receipt: &Receipt) -> Seen {
    Seen {
        path: path.to_string(),
        bytes: receipt.bytes,
        sha256: receipt.sha256.clone(),
        modified: std::fs::metadata(dir.join(path)).map_or(0, |m| modified(&m)),
    }
}

/// The first of `made_from` that isn't the same any more.
fn changed<'a>(dir: &Path, made_from: &'a [Seen], look: Look) -> Option<&'a Seen> {
    made_from.iter().find(|seen| {
        let path = dir.join(&seen.path);
        let Ok(meta) = std::fs::metadata(&path) else {
            return true;
        };
        if meta.len() != seen.bytes {
            return true;
        }
        if look == Look::Quick && modified(&meta) == seen.modified {
            return false;
        }
        std::fs::read(&path).map_or(true, |bytes| hex(&bytes) != seen.sha256)
    })
}

/// What `source` asks for, by its entry in the index.
pub fn spec_of(index: &ResourceIndex, source: &str) -> Option<DenseSpec> {
    index.resources.get(source)?.dense.clone()
}

/// The pack for `source`, or why it has to draw the ordinary way. A game that
/// was built has no index and no sources: what is on its shelf was checked
/// when it was built.
pub fn find(dir: &Path, source: &str, look: Look) -> Result<Kept, Not> {
    let shelf = Shelf::load(dir);
    if shelf.packs.is_empty() && shelf.refused.is_empty() && !has_index(dir) {
        return Err(Not::Off);
    }
    let index = has_index(dir).then(|| ResourceIndex::load(dir));
    match index {
        None => shelf.packs.get(source).cloned().ok_or(Not::Off),
        Some(index) => check(dir, &shelf, source, spec_of(&index, source).as_ref(), look),
    }
}

fn has_index(dir: &Path) -> bool {
    dir.join(crate::resources::INDEX_FILE).is_file()
}

/// [`find`] with the index and the shelf already read.
pub fn check(
    dir: &Path,
    shelf: &Shelf,
    source: &str,
    spec: Option<&DenseSpec>,
    look: Look,
) -> Result<Kept, Not> {
    let Some(spec) = spec.filter(|spec| spec.on) else {
        return Err(Not::Off);
    };
    let Some(kept) = shelf.packs.get(source) else {
        let turned = shelf.refused.get(source).filter(|turned| {
            turned.settings == spec.settings
                && turned.strokes == spec.strokes
                && changed(dir, &turned.made_from, look).is_none()
        });
        return Err(turned.map_or(Not::Unbaked, |turned| Not::Refused {
            why: turned.why.clone(),
        }));
    };
    if kept.baker != blockloom_geometry::BAKER_VERSION {
        return Err(Not::OtherVersion);
    }
    if kept.settings != spec.settings {
        return Err(Not::SettingsChanged);
    }
    if kept.strokes != spec.strokes {
        return Err(Not::StrokesChanged);
    }
    if let Some(seen) = changed(dir, &kept.made_from, look) {
        return Err(Not::SourceChanged {
            file: seen.path.clone(),
        });
    }
    let there = |name: &str| dir.join(DIR).join(name).is_file();
    if !there(&kept.pack) || !there(&kept.look) {
        return Err(Not::Missing);
    }
    Ok(kept.clone())
}

/// Follows a file or folder that went from `from` to `to`, so that nothing has
/// to be baked again for it.
pub fn moved(dir: &Path, from: &str, to: &str) -> Result<(), String> {
    let follow = |path: &str| match path.strip_prefix(from) {
        Some("") => Some(to.to_string()),
        Some(rest) if rest.starts_with('/') => Some(format!("{to}{rest}")),
        _ => None,
    };
    if !dir.join(DIR).join(SHELF).is_file() {
        return Ok(());
    }
    let index = ResourceIndex::load(dir);
    let names = |spec: &DenseSpec| spec.companions.iter().any(|path| follow(path).is_some());
    if (index.resources.values()).any(|entry| entry.dense.as_ref().is_some_and(names)) {
        ResourceIndex::update(dir, |index| {
            let all = index.resources.values_mut();
            for path in all
                .filter_map(|e| e.dense.as_mut())
                .flat_map(|s| &mut s.companions)
            {
                *path = follow(path).unwrap_or_else(|| path.clone());
            }
        })
        .map_err(|e| e.to_string())?;
    }
    let mut shelf = Shelf::load(dir);
    let old = shelf.clone();
    let seen = |files: &mut Vec<Seen>| {
        for file in files {
            file.path = follow(&file.path).unwrap_or_else(|| file.path.clone());
        }
    };
    for (path, mut kept) in std::mem::take(&mut shelf.packs) {
        seen(&mut kept.made_from);
        shelf.packs.insert(follow(&path).unwrap_or(path), kept);
    }
    for (path, mut turned) in std::mem::take(&mut shelf.refused) {
        seen(&mut turned.made_from);
        shelf.refused.insert(follow(&path).unwrap_or(path), turned);
    }
    if shelf != old {
        shelf.save(dir)?;
    }
    Ok(())
}

/// The strokes what collides with `mesh` has to follow: the ones on show on
/// it, or on the model it is a companion of.
pub fn strokes(dir: &Path, mesh: &str) -> Vec<Stroke> {
    if !has_index(dir) {
        return Vec::new();
    }
    let index = ResourceIndex::load(dir);
    let own = spec_of(&index, mesh).filter(|spec| spec.on);
    let other = || {
        let all = index.resources.values().filter_map(|e| e.dense.as_ref());
        all.filter(|spec| spec.on && spec.companions.iter().any(|c| c == mesh))
            .find(|spec| !spec.strokes.is_empty())
            .cloned()
    };
    own.filter(|spec| !spec.strokes.is_empty())
        .or_else(other)
        .map_or_else(Vec::new, |spec| spec.strokes)
}

/// Kinds of file that can't name another one a game reads.
pub fn is_media(extension: &str) -> bool {
    const KINDS: [&str; 20] = [
        "blockgeo", "bmp", "cook", "dds", "exr", "flac", "gif", "hdr", "jpeg", "jpg", "ktx2",
        "mp3", "ogg", "otf", "png", "tga", "tile", "ttf", "wav", "webp",
    ];
    KINDS.contains(&extension)
}

/// Puts every pack a game needs in it, and takes out the model files nothing
/// but their pack reads. `used` says whether a file is named anywhere else.
pub fn ship(
    project_dir: &Path,
    game: &Path,
    wanted: &[String],
    used: &dyn Fn(&str) -> bool,
) -> Result<usize, String> {
    let index = ResourceIndex::load(project_dir);
    let shelf = Shelf::load(project_dir);
    let mut out = Shelf::default();
    for source in wanted {
        let kept = match check(
            project_dir,
            &shelf,
            source,
            spec_of(&index, source).as_ref(),
            Look::Close,
        ) {
            Ok(kept) => kept,
            // It ships as it is and draws the ordinary way.
            Err(Not::Off | Not::Refused { .. }) => continue,
            Err(not) => return Err(format!("{source}: {not}")),
        };
        let to = game.join(DIR);
        std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
        for name in [&kept.pack, &kept.look] {
            crate::build_control::check()?;
            let from = project_dir.join(DIR).join(name);
            std::fs::copy(&from, to.join(name)).map_err(|e| format!("{}: {e}", from.display()))?;
        }
        // Where it came from is nobody's business in a built game.
        out.packs.insert(
            source.clone(),
            Kept {
                made_from: Vec::new(),
                ..kept.clone()
            },
        );
        for seen in &kept.made_from {
            if !used(&seen.path)
                && let Some(copied) = crate::assets::resolve(game, &seen.path)
            {
                let _ = std::fs::remove_file(copied);
            }
        }
    }
    let count = out.packs.len();
    if count > 0 {
        out.save(game)?;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(std::path::PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn folder(name: &str) -> Folder {
        let dir =
            std::env::temp_dir().join(format!("blockloom-dense-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::create_dir_all(dir.join(DIR)).unwrap();
        std::fs::write(dir.join("assets/cliff.glb"), b"first").unwrap();
        Folder(dir)
    }

    fn receipt(bytes: &[u8]) -> Receipt {
        Receipt {
            name: String::new(),
            bytes: bytes.len() as u64,
            sha256: hex(bytes),
        }
    }

    /// A project whose cliff is baked from what is there now.
    fn baked(dir: &Path) {
        let spec = DenseSpec {
            on: true,
            ..DenseSpec::default()
        };
        ResourceIndex::update(dir, |index| {
            index.reconcile(dir);
            index.entry("assets/cliff.glb").dense = Some(spec);
        })
        .unwrap();
        let mut shelf = Shelf::default();
        let bytes = std::fs::read(dir.join("assets/cliff.glb")).unwrap();
        shelf.packs.insert(
            "assets/cliff.glb".into(),
            Kept {
                pack: "a.blockgeo".into(),
                look: "a.look.glb".into(),
                bytes: 4,
                digest: "a".into(),
                baker: blockloom_geometry::BAKER_VERSION,
                made_from: vec![seen(dir, "assets/cliff.glb", &receipt(&bytes))],
                settings: Settings::default(),
                strokes: Vec::new(),
                low: [0.0; 3],
                high: [1.0; 3],
                triangles: 2,
                reused: (0, 1),
                ordinary: Vec::new(),
            },
        );
        shelf.save(dir).unwrap();
        for name in ["a.blockgeo", "a.look.glb", "old.blockgeo"] {
            std::fs::write(dir.join(DIR).join(name), b"pack").unwrap();
        }
        shelf.sweep(dir);
        assert!(dir.join(DIR).join("old.blockgeo").exists(), "it is new");
        shelf.sweep_older(dir, std::time::Duration::ZERO);
    }

    #[test]
    fn a_pack_counts_only_while_it_matches() {
        let held = folder("fresh");
        let dir = &held.0;
        let find = |look| super::find(dir, "assets/cliff.glb", look);
        assert_eq!(find(Look::Quick), Err(Not::Off));
        baked(dir);
        assert!(!dir.join(DIR).join("old.blockgeo").exists());
        assert!(find(Look::Quick).is_ok() && find(Look::Close).is_ok());

        // Something else of the same length, then the first one again.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("assets/cliff.glb"), b"other").unwrap();
        assert!(matches!(find(Look::Quick), Err(Not::SourceChanged { .. })));
        std::fs::write(dir.join("assets/cliff.glb"), b"first").unwrap();
        assert!(
            find(Look::Quick).is_ok(),
            "the same bytes are the same model"
        );

        ResourceIndex::update(dir, |index| {
            let spec = index.entry("assets/cliff.glb").dense.as_mut().unwrap();
            spec.strokes.push(Stroke {
                at: [0.0; 3],
                radius: 1.0,
                push: [0.1, 0.0, 0.0],
            });
        })
        .unwrap();
        assert_eq!(find(Look::Quick), Err(Not::StrokesChanged));
        assert_eq!(strokes(dir, "assets/cliff.glb").len(), 1);
        std::fs::remove_file(dir.join(DIR).join("a.look.glb")).unwrap();
        ResourceIndex::update(dir, |index| {
            index
                .entry("assets/cliff.glb")
                .dense
                .as_mut()
                .unwrap()
                .strokes
                .clear();
        })
        .unwrap();
        assert_eq!(find(Look::Quick), Err(Not::Missing));
    }

    #[test]
    fn a_rename_keeps_what_was_asked_for() {
        let held = folder("rename");
        let dir = &held.0;
        baked(dir);
        let stroke = Stroke {
            at: [0.0; 3],
            radius: 1.0,
            push: [0.1, 0.0, 0.0],
        };
        std::fs::write(dir.join("assets/simple.glb"), b"simple").unwrap();
        ResourceIndex::update(dir, |index| {
            index.reconcile(dir);
            let spec = index.entry("assets/cliff.glb").dense.as_mut().unwrap();
            spec.companions = vec!["assets/simple.glb".into()];
        })
        .unwrap();
        for (from, to) in [
            ("assets/cliff.glb", "assets/coast.glb"),
            ("assets/simple.glb", "assets/plain.glb"),
        ] {
            let name = to.rsplit('/').next().unwrap();
            assert_eq!(crate::assets::rename(dir, from, name).unwrap(), to);
            ResourceIndex::update(dir, |index| index.moved(from, to)).unwrap();
            moved(dir, from, to).unwrap();
        }
        assert!(find(dir, "assets/coast.glb", Look::Close).is_ok());
        assert_eq!(find(dir, "assets/cliff.glb", Look::Close), Err(Not::Off));
        ResourceIndex::update(dir, |index| {
            let spec = index.entry("assets/coast.glb").dense.as_mut().unwrap();
            spec.strokes.push(stroke);
        })
        .unwrap();
        assert_eq!(strokes(dir, "assets/plain.glb"), [stroke]);
    }

    #[test]
    fn a_built_game_carries_the_pack_and_not_the_model() {
        let (held, game) = (folder("ship"), folder("game"));
        let dir = &held.0;
        baked(dir);
        let wanted = ["assets/cliff.glb".to_string()];
        assert_eq!(ship(dir, &game.0, &wanted, &|_| false), Ok(1));
        assert!(!game.0.join("assets/cliff.glb").exists());
        let kept = find(&game.0, "assets/cliff.glb", Look::Quick).unwrap();
        assert!(kept.made_from.is_empty() && game.0.join(DIR).join(&kept.pack).is_file());

        // Something else in the game still reads it.
        std::fs::write(game.0.join("assets/cliff.glb"), b"first").unwrap();
        ship(dir, &game.0, &wanted, &|_| true).unwrap();
        assert!(game.0.join("assets/cliff.glb").exists());

        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("assets/cliff.glb"), b"other").unwrap();
        let error = ship(dir, &game.0, &wanted, &|_| false).unwrap_err();
        assert!(error.contains("bake its detail again"), "{error}");
    }
}
