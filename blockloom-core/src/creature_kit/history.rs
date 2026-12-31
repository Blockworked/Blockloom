//! Append-only revisions. A draft has one exact base and one frozen payload.
mod files;
use files::Files;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
use crate::{pack::GamePack, project};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Base {
    path: PathBuf,
    revision: String,
}

fn hash(h: &mut Sha256, bytes: &[u8]) {
    h.update((bytes.len() as u64).to_le_bytes());
    h.update(bytes);
}

fn revision(path: &Path) -> Result<String> {
    let mut h = Sha256::new();
    hash(&mut h, &fs::read(path)?);
    let dir = path.parent().ok_or("Missing parent: use a recipe file")?;
    for file in [
        dir.join("rig.json"),
        dir.join("game.pack"),
        dir.join("rejected.txt"),
        project::project_file(dir),
    ] {
        if file.try_exists()? {
            hash(&mut h, file.file_name().unwrap().as_encoded_bytes());
            hash(&mut h, &fs::read(&file)?);
        }
    }
    if project::project_file(dir).try_exists()? {
        let p = project::read_project_dir(dir)?;
        hash(&mut h, &serde_json::to_vec(&p.scenes)?);
        Files::read(dir)?.hash(&mut h);
    } else if dir.join("surfaces.json").try_exists()? {
        Files::read(dir)?.hash(&mut h);
    }
    Ok(format!("{:x}", h.finalize()))
}
impl Base {
    pub fn read(path: &Path) -> Result<Self> {
        let path = path.canonicalize()?;
        Ok(Self {
            revision: revision(&path)?,
            path,
        })
    }
    pub fn check(&self) -> Result<()> {
        if self.revision != revision(&self.path)? {
            return Err("Source revision changed: review against the current asset".into());
        }
        Ok(())
    }
}

struct Snapshot {
    source: String,
    pack: String,
    rig: String,
    base: String,
    files: Files,
}
impl Snapshot {
    fn read(dir: &Path) -> Result<Self> {
        if dir.join("rejected.txt").try_exists()? {
            return Err("Rejected draft: make another proposal".into());
        }
        let read = |path: &str| fs::read_to_string(dir.join(path));
        Ok(Self {
            source: read("recipe.json")?,
            pack: read("game.pack")?,
            rig: read("rig.json")?,
            base: read("base.json")?,
            files: Files::read(dir)?,
        })
    }
    fn digest(&self) -> String {
        let mut h = Sha256::new();
        for s in [&self.source, &self.pack, &self.rig, &self.base] {
            hash(&mut h, s.as_bytes());
        }
        self.files.hash(&mut h);
        format!("{:x}", h.finalize())
    }
    fn current(&self, dir: &Path, digest: &str) -> Result<()> {
        if self.digest() != digest || Snapshot::read(dir)?.digest() != digest {
            return Err("Draft changed: review it again".into());
        }
        if let Some(base) = serde_json::from_str::<Option<Base>>(&self.base)? {
            base.check()?
        }
        Ok(())
    }
}

/// A slot of any look kept here still means what it meant.
pub fn check_slots(dir: &Path, rig: &super::Rig) -> std::result::Result<(), String> {
    super::appearance::Edition::keeps_slots(dir, rig)
}

/// Preserve project assets in a private draft, including earlier baked looks.
pub fn copy_assets(from: &Path, draft: &Path) -> Result<()> {
    Files::read(from)?.write(draft)
}

pub fn freeze(dir: &Path, base: Option<Base>, rig: &str) -> Result<String> {
    if let Some(b) = &base {
        b.check()?
    }
    if dir.join("surfaces.json").is_file() {
        let game = GamePack::from_json(
            &fs::read_to_string(dir.join("game.pack"))?,
            "surface preview",
        )?;
        collision_files(&game.project, dir)?;
    }
    fs::write(dir.join("base.json"), serde_json::to_vec_pretty(&base)?)?;
    fs::write(dir.join("rig.json"), rig)?;
    Ok(Snapshot::read(dir)?.digest())
}

pub fn seal(dir: &Path, base: Option<Base>, rig: &str) -> Result<String> {
    let digest = freeze(dir, base, rig)?;
    println!(
        "Preview {} then accept {} {digest} NEW_FOLDER",
        dir.join("game.pack").display(),
        dir.display()
    );
    Ok(digest)
}

pub fn stage(dir: &Path, digest: &str, out: &Path) -> Result<PathBuf> {
    let review = Snapshot::read(dir)?;
    review.current(dir, digest)?;
    let game = GamePack::from_json(&review.pack, "reviewed draft")?;
    fs::create_dir(out)?;
    let stage = tempfile::tempdir_in(out)?;
    let folder = project::create_project(&game.project, stage.path())?;
    fs::write(folder.join("recipe.json"), &review.source)?;
    fs::write(folder.join("rig.json"), &review.rig)?;
    fs::write(folder.join("base.json"), &review.base)?;
    review.files.write(&folder)?;
    let loaded = project::read_project_dir(&folder)?;
    if loaded.scenes != game.project.scenes || loaded.physics != game.project.physics {
        return Err("Reopen mismatch: inspect the saved project".into());
    }
    if folder.join("surfaces.json").is_file() {
        collision_files(&loaded, &folder)?;
    }
    let destination = out.join(project::folder_name(&loaded.name));
    review.current(dir, digest)?;
    fs::rename(folder, &destination)?;
    Ok(destination)
}

pub fn accept(dir: &Path, digest: &str, out: &Path) -> Result<()> {
    let destination = stage(dir, digest, out)?;
    println!("Open {}", project::project_file(&destination).display());
    Ok(())
}

pub fn compare(a: &Path, b: &Path) -> Result<()> {
    let load = |p: &Path| -> Result<serde_json::Value> {
        Ok(serde_json::from_slice(&fs::read(p.join("recipe.json"))?)?)
    };
    fn diff(key: &str, a: &serde_json::Value, b: &serde_json::Value) {
        if a == b {
            return;
        }
        if let (Some(x), Some(y)) = (a.as_object(), b.as_object()) {
            for k in x
                .keys()
                .chain(y.keys())
                .collect::<std::collections::BTreeSet<_>>()
            {
                diff(&format!("{key}/{k}"), &a[k], &b[k])
            }
        } else {
            println!("{key}  {a} -> {b}");
        }
    }
    diff("", &load(a)?, &load(b)?);
    for dir in [a, b] {
        if let Ok(reason) = fs::read_to_string(dir.join("rejected.txt")) {
            println!("{} rejected: {reason}", dir.display());
        }
    }
    Ok(())
}

pub fn undo(dir: &Path, out: &Path) -> Result<()> {
    let base: Base = serde_json::from_slice(&fs::read(dir.join("base.json"))?)
        .map_err(|_| "No parent revision: use the authored controls")?;
    base.check()?;
    let previous = base.path.parent().unwrap();
    let recipe = fs::read(&base.path)?;
    let rig = fs::read_to_string(previous.join("rig.json"))?;
    fs::create_dir(out)?;
    fs::write(out.join("recipe.json"), recipe)?;
    if project::project_file(previous).exists() {
        GamePack::new(project::read_project_dir(previous)?).write(&out.join("game.pack"))?;
    } else {
        fs::copy(previous.join("game.pack"), out.join("game.pack"))?;
    }
    base.check()?;
    copy_assets(previous, out)?;
    let older = serde_json::from_slice(&fs::read(previous.join("base.json"))?)?;
    seal(out, older, &rig)?;
    Ok(())
}

pub fn reject(dir: &Path) -> Result<()> {
    Snapshot::read(dir)?;
    fs::File::create_new(dir.join("rejected.txt"))?;
    Ok(())
}

/// A standalone preview reads the shipped manifest. Use the same cook as a Studio build.
pub fn collision_files(
    project: &project::Project,
    dir: &Path,
) -> Result<Vec<crate::build::ExtraFile>> {
    use crate::physics::cook::{CookControl, cook_project, lookup::MANIFEST};
    let (lookup, report) = cook_project(project, dir, CookControl::new());
    if let Some(error) = report.errors.first() {
        return Err(format!("Cannot cook creature collision: {error}").into());
    }
    let mut files = vec![];
    for (to, bytes) in lookup.manifest_files()? {
        let from = dir.join(&to);
        if to.ends_with(MANIFEST) {
            fs::write(&from, bytes)?
        }
        files.push(crate::build::ExtraFile { from, to })
    }
    Ok(files)
}
