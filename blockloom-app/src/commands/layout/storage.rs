//! The reviewed bytes live in memory. Only a fresh folder joins the project library.
mod history;
use blockloom_core::{
    assets, checkout, files,
    layout::{self, Candidate, Record},
    project::{self, Project},
    resources::{INDEX_FILE, ResourceIndex},
    script::ide,
    sync,
};
pub(crate) use history::{pending, recover};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub(super) const SIDECAR: &str = ".blockloom/layout.json";
const LIMIT: usize = 32 * 1024 * 1024;
const MAX_FILES: usize = 256;
const TOO_LARGE: &str = "Layout copy is too large: keep the project under 32 MiB and 256 files";
type Files = BTreeMap<String, Vec<u8>>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Archive {
    version: u32,
    project: String,
    pub operation: String,
    source: String,
    resources: BTreeMap<String, String>,
    pub record: Option<Record>,
}

pub(super) struct Snapshot {
    pub archive: Archive,
    index: ResourceIndex,
    pub files: Files,
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn digest(files: &Files) -> String {
    let mut sha = Sha256::new();
    for (path, contents) in files {
        for bytes in [path.as_bytes(), contents] {
            sha.update((bytes.len() as u64).to_le_bytes());
            sha.update(bytes);
        }
    }
    format!("{:x}", sha.finalize())
}

// Replacing a file and restoring its bytes still expires the original review.
pub(super) fn observation(dir: &Path, files: &Files) -> Result<String, String> {
    let mut sha = Sha256::new();
    let root = dunce::canonicalize(dir).map_err(|_| super::stale())?;
    sha.update(root.as_os_str().as_encoded_bytes());
    for path in files.keys() {
        let meta = root
            .join(path)
            .symlink_metadata()
            .map_err(|_| super::stale())?;
        if !meta.is_file() {
            return Err(super::stale());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            sha.update(meta.dev().to_le_bytes());
            sha.update(meta.ino().to_le_bytes());
            sha.update(meta.ctime().to_le_bytes());
            sha.update(meta.ctime_nsec().to_le_bytes());
        }
        #[cfg(not(unix))]
        {
            let modified = meta.modified().map_err(|_| super::stale())?;
            let elapsed = modified
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| super::stale())?;
            sha.update(elapsed.as_nanos().to_le_bytes());
        }
    }
    Ok(format!("{:x}", sha.finalize()))
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(value).map_err(|e| e.to_string())
}

fn module_path(relative: &str) -> bool {
    relative
        .strip_prefix("assets/prefabs/")
        .and_then(|name| name.strip_suffix(".blockprefab"))
        .is_some_and(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn scene_path(p: &Project) -> Result<String, String> {
    let [scene] = p.scenes.as_slice() else {
        return Err("This layout needs one scene: open a single-scene layout project".into());
    };
    let path = scene.asset_path();
    if !path
        .strip_prefix("assets/scenes/")
        .is_some_and(|name| assets::is_valid_name(name) && project::is_scene_asset(&path))
    {
        return Err("Unsupported scene path: keep the layout scene in assets/scenes".into());
    }
    Ok(path)
}

fn read(dir: &Path, name: &str, budget: &mut usize) -> Result<Vec<u8>, String> {
    let fail = |e| format!("Cannot read {name} ({e}): restore the project files");
    let mut path = dir.to_path_buf();
    for part in name.split('/') {
        path.push(part);
        let meta = path.symlink_metadata().map_err(fail)?;
        if meta.is_symlink() || !(meta.is_file() || meta.is_dir()) {
            return Err(format!(
                "Unsupported file {name}: use regular files without links"
            ));
        }
    }
    let limit = match name {
        SIDECAR => 512 * 1024,
        INDEX_FILE => 256 * 1024,
        _ if module_path(name) => 256 * 1024,
        _ => LIMIT,
    }
    .min(*budget);
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .map_err(fail)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(fail)?;
    if bytes.len() > limit && *budget > limit {
        return Err(format!(
            "Excessive layout file size for {name}: restore the original kit"
        ));
    }
    *budget = budget.checked_sub(bytes.len()).ok_or(TOO_LARGE)?;
    Ok(bytes)
}

fn inventory(dir: &Path, expected: &Files) -> Result<(), String> {
    // A sibling omits local tooling and caches. Never silently drop another project input.
    let mut pending = vec![String::new()];
    while let Some(folder) = pending.pop() {
        let entries = fs::read_dir(dir.join(&folder)).map_err(|e| e.to_string())?;
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let name = name
                .to_str()
                .ok_or("Unrecognized asset: use UTF-8 filenames")?;
            let relative = if folder.is_empty() {
                name.to_owned()
            } else {
                format!("{folder}/{name}")
            };
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_dir()
                && matches!(
                    relative.as_str(),
                    ".blockloom" | "assets" | "assets/scenes" | "assets/prefabs"
                )
            {
                pending.push(relative);
            } else if kind.is_dir()
                && matches!(
                    relative.as_str(),
                    ".git"
                        | ".svn"
                        | "target"
                        | ".blockloom/ide"
                        | ".blockloom/build"
                        | ".blockloom/cooked"
                        | ".blockloom/runtime"
                        | ".blockloom/backups"
                )
            {
                continue;
            } else if kind.is_file()
                && matches!(
                    relative.as_str(),
                    ".git"
                        | "Cargo.lock"
                        | ".blockloom/lock.json"
                        | ".blockloom/revision.json"
                        | ".blockloom/hub.json"
                        | ".blockloom/focus.json"
                )
            {
                continue;
            } else if kind.is_file() && relative == ide::MANIFEST_FILE {
                let mut limit = 64 * 1024;
                if read(dir, &relative, &mut limit)? != ide::root_manifest(dir, &[]).as_bytes() {
                    return Err("Edited Cargo.toml: keep this project and regenerate from an unmodified script manifest".into());
                }
            } else if !kind.is_file() || !expected.contains_key(&relative) {
                return Err(format!(
                    "Unchecked project data at {relative}: keep this project and generate from a copy with only the layout kit"
                ));
            }
        }
    }
    Ok(())
}

fn compare(bytes: &[u8], value: &impl Serialize) -> Result<(), String> {
    let parse = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes);
    if parse(bytes).map_err(|e| e.to_string())?
        != parse(&encode(value)?).map_err(|e| e.to_string())?
    {
        return Err(
            "The saved project differs from the open scene: review external edits and reopen it"
                .into(),
        );
    }
    Ok(())
}

/// Read only this recipe's closed set of linked prefabs. No live aliases survive.
pub(super) fn capture(dir: &Path, p: &Project) -> Result<Snapshot, String> {
    let mut budget = LIMIT;
    let mut bytes = Files::new();
    let scene = scene_path(p)?;
    for path in [SIDECAR, project::PROJECT_FILE, INDEX_FILE, scene.as_str()] {
        bytes.insert(path.to_owned(), read(dir, path, &mut budget)?);
    }
    compare(&bytes[project::PROJECT_FILE], &project::project_to_file(p))?;
    compare(&bytes[&scene], &p.active_scene().to_file())?;
    let archive: Archive = serde_json::from_slice(&bytes[SIDECAR])
        .map_err(|e| format!("Cannot read layout ({e}): restore its original design file"))?;
    if archive.version != 1 || archive.project != p.id {
        return Err(
            "Different layout or project version: open the original generated project".into(),
        );
    }
    let index: ResourceIndex = serde_json::from_slice(&bytes[INDEX_FILE])
        .map_err(|e| format!("Invalid asset index ({e}): restore assets.index"))?;
    compare(&bytes[INDEX_FILE], &index)?;
    if archive.resources.len() + bytes.len() > MAX_FILES {
        return Err(TOO_LARGE.into());
    }
    if let Some(record) = &archive.record {
        if record.spec.rooms.len() > 24
            || record.resolved.rooms.len() > 24
            || record.spec.links.len() > 48
            || record.resolved.links.len() > 48
            || record.ids.len() > 1024
            || record.sources.len() > 32
        {
            return Err("Layout limits exceeded: use a kit with at most 24 rooms, 48 passages and 1024 actors".into());
        }
        if record.sources.keys().ne(archive.resources.keys())
            || record.sources.iter().any(|(path, source)| {
                *path != source.path || index.id_of(path) != Some(source.id.as_str())
            })
        {
            return Err(
                "Prefab links changed: review the layout record and restore its linked assets"
                    .into(),
            );
        }
    }
    if index.resources.keys().ne(archive.resources.keys()) {
        return Err(
            "The kit's resources changed: review the asset index before regenerating".into(),
        );
    }
    for (path, expected) in &archive.resources {
        if !module_path(path) {
            return Err(format!(
                "Unsupported module {path}: use prefab files in assets/prefabs"
            ));
        }
        let data = read(dir, path, &mut budget)?;
        if hash(&data) != *expected || *path != format!("assets/prefabs/{expected}.blockprefab") {
            return Err(format!(
                "Prefab {path} changed: review its instances and restore the approved kit before regenerating"
            ));
        }
        bytes.insert(path.clone(), data);
    }
    inventory(dir, &bytes)?;
    Ok(Snapshot {
        archive,
        index,
        files: bytes,
    })
}

fn private_dir() -> tempfile::Builder<'static, 'static> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder
}

pub(super) fn scratch() -> Result<tempfile::TempDir, String> {
    private_dir()
        .prefix("layout-review-")
        .tempdir()
        .map_err(|e| format!("Cannot stage a layout ({e}): check temporary storage"))
}

fn write(dir: &Path, documents: &Files) -> Result<(), String> {
    for (path, bytes) in documents {
        files::write_atomic(&dir.join(path), bytes)?;
    }
    Ok(())
}

impl Snapshot {
    pub fn stage(&self, dir: &Path) -> Result<(), String> {
        write(dir, &self.files)
    }
}

pub(super) fn bake(
    dir: &Path,
    previous: Option<Snapshot>,
    candidate: &Candidate,
    operation: String,
    source: String,
) -> Result<(Snapshot, Vec<u8>), String> {
    let p = &candidate.project;
    scene_path(p)?;
    let (mut index, mut resources, mut old) = match previous {
        Some(s) => (s.index, s.archive.resources, s.archive.record),
        None => (ResourceIndex::default(), BTreeMap::new(), None),
    };
    for (path, contents) in &candidate.files {
        if !module_path(path) {
            return Err(format!(
                "Invalid generated path {path}: choose a supported room kit"
            ));
        }
        let digest = hash(contents);
        if let Some(existing) = resources.get(path) {
            if existing != &digest {
                return Err(format!(
                    "Prefab conflict at {path}: keep the original kit or use a fresh project"
                ));
            }
        } else {
            files::write_atomic(&dir.join(path), contents)?;
            resources.insert(path.clone(), digest);
        }
    }
    for (path, linked) in &candidate.record.sources {
        let id = &linked.id;
        if !resources.contains_key(path)
            || id.is_empty()
            || index.id_of(path).is_some_and(|prior| prior != id)
        {
            return Err(format!(
                "Prefab identity conflict at {path}: restore the linked kit"
            ));
        }
        index.entry(path).id.clone_from(id);
    }
    index.save(dir)?;
    project::save_project(p, dir)?;
    if let Some(record) = &mut old {
        record.sources.clone_from(&candidate.record.sources);
    }
    let mut archive = Archive {
        version: 1,
        project: p.id.clone(),
        operation,
        source,
        resources,
        record: old,
    };
    let undo = encode(&archive)?;
    archive.record = Some(candidate.record.clone());
    files::write_atomic(&dir.join(SIDECAR), encode(&archive)?)?;
    if let Some(issue) = checkout::validate(dir).first() {
        return Err(issue.message.clone());
    }
    let snapshot = capture(dir, p)?;
    reopen(dir, &snapshot.archive, &candidate.report.digest)?;
    Ok((snapshot, undo))
}

fn reopen(dir: &Path, archive: &Archive, expected: &str) -> Result<Project, String> {
    let mut actual = project::read_project_dir(dir)?;
    let record = archive
        .record
        .as_ref()
        .ok_or("No layout: return to Projects to start one")?;
    if archive.project != actual.id
        || super::super::prefabs::sync_instances(&mut actual, dir, None) != 0
    {
        return Err("Reopening changed a prefab: review its links and overrides".into());
    }
    let report = layout::verify(&actual, dir, record).map_err(|e| e.to_string())?;
    if report.digest != expected {
        return Err(
            "Reopened layout differs from its preview: review the scene and try again".into(),
        );
    }
    Ok(actual)
}

pub(super) fn destination(
    source: Option<&Path>,
    location: Option<PathBuf>,
    name: &str,
) -> Result<PathBuf, String> {
    if !assets::is_valid_name(name) || name.len() > 128 {
        return Err("Invalid project name: use a short name without a folder path".into());
    }
    let parent = if let Some(source) = source {
        if location.is_some() {
            return Err("Regeneration makes a sibling project: omit the location".into());
        }
        source
            .parent()
            .ok_or("No parent folder: reopen the project by its path")?
            .to_owned()
    } else {
        location.unwrap_or_else(project::default_projects_dir)
    };
    let parent = resolve_parent(&parent)?;
    if parent.ancestors().any(project::is_project_dir) {
        return Err("Another project contains this folder: choose a separate location".into());
    }
    Ok(project::unused_project_dir(&parent, name))
}

// Resolve aliases before review, even for a new projects folder.
fn resolve_parent(parent: &Path) -> Result<PathBuf, String> {
    let path = std::path::absolute(parent).map_err(|e| e.to_string())?;
    if path
        .components()
        .any(|p| p == std::path::Component::ParentDir)
    {
        return Err("Unsafe folder path: choose the projects folder directly".into());
    }
    for root in path.ancestors() {
        match root.symlink_metadata() {
            Ok(_) => {
                let resolved = dunce::canonicalize(root)
                    .map_err(|e| format!("Cannot resolve the folder ({e}): choose a local path"))?;
                if !resolved.is_dir() {
                    return Err("Destination is a file: choose a projects folder".into());
                }
                let tail = path.strip_prefix(root).map_err(|_| super::stale())?;
                return Ok(resolved.join(tail));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => {
                return Err(format!(
                    "Cannot inspect the folder ({e}): check its permissions"
                ));
            }
        }
    }
    Err("No projects folder: choose an accessible location".into())
}

#[cfg(target_os = "linux")]
fn publish_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: Both absolute paths are NUL-terminated and live for the syscall.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "linux"))]
fn publish_new(from: &Path, to: &Path) -> std::io::Result<()> {
    // Unix rename can replace empty directories. Reserve this name first.
    #[cfg(unix)]
    fs::create_dir(to)?;
    fs::rename(from, to)
}

/// The project index appears only after all verified dependencies are present.
pub(super) fn publish(
    destination: &Path,
    prepared: &Snapshot,
    expected: &str,
    session: &str,
    check: impl FnOnce() -> Result<(), String>,
) -> Result<Project, String> {
    let parent = destination.parent().ok_or_else(super::stale)?;
    if resolve_parent(parent)? != parent || parent.ancestors().any(project::is_project_dir) {
        return Err(super::stale());
    }
    fs::create_dir_all(parent)
        .map_err(|e| format!("Cannot create project parent ({e}): choose a writable folder"))?;
    let root = dunce::canonicalize(parent).map_err(|e| e.to_string())?;
    if root != parent || root.ancestors().any(project::is_project_dir) {
        return Err("The destination moved inside a project: choose a separate location".into());
    }
    let folder = destination.file_name().ok_or_else(super::stale)?;
    let stage = private_dir()
        .prefix(".layout-")
        .tempdir_in(&root)
        .map_err(|e| format!("Cannot stage a layout ({e}): choose a writable folder"))?;
    prepared.stage(stage.path())?;
    let actual = reopen(stage.path(), &prepared.archive, expected)?;
    if capture(stage.path(), &actual)?.files != prepared.files {
        return Err(super::stale());
    }
    sync::write_lock(stage.path(), &super::super::owner_lock(session))?;
    sync::advance_revision(stage.path(), 0)?;
    if sync::read_revision(stage.path()) != 1 {
        return Err("Cannot save the new revision: choose a writable folder".into());
    }
    files::sync_dir(&stage.path().join("assets"));
    files::sync_dir(stage.path());
    check()?;
    let path = root.join(folder);
    if path.symlink_metadata().is_ok() {
        return Err("The destination is taken: preview again to select a new folder".into());
    }
    publish_new(stage.path(), &path)
        .map_err(|e| format!("Cannot open the new project ({e}): select an unused folder"))?;
    let _ = stage.keep();
    files::sync_dir(&root);
    Ok(actual)
}

#[derive(Debug)]
pub(crate) struct Inverse {
    before: String,
    after: String,
    base: Vec<u8>,
    accepted: Vec<u8>,
}

fn documents(project: &Project, recipe: Vec<u8>) -> Result<Files, String> {
    Ok(BTreeMap::from([
        (
            project::PROJECT_FILE.into(),
            encode(&project::project_to_file(project))?,
        ),
        (
            scene_path(project)?,
            encode(&project.active_scene().to_file())?,
        ),
        (SIDECAR.into(), recipe),
    ]))
}

impl Inverse {
    pub(super) fn new(
        project: &Project,
        base: Vec<u8>,
        snapshot: &Snapshot,
    ) -> Result<Self, String> {
        let mut prior = snapshot.files.clone();
        prior.extend(documents(project, base.clone())?);
        Ok(Self {
            before: digest(&prior),
            after: digest(&snapshot.files),
            base,
            accepted: snapshot.files[SIDECAR].clone(),
        })
    }

    /// Undo in the new copy retains both immutable kits, just like ordinary asset assignment.
    pub(super) fn save(
        &self,
        dir: &Path,
        current: Snapshot,
        next: &Project,
        back: bool,
        owner: impl Fn() -> Result<(), String>,
    ) -> Result<u64, String> {
        let (from, to, sidecar) = if back {
            (&self.after, &self.before, &self.base)
        } else {
            (&self.before, &self.after, &self.accepted)
        };
        let updates = documents(next, sidecar.clone())?;
        let mut target = current.files.clone();
        target.extend(updates.clone());
        if digest(&current.files) != *from || digest(&target) != *to {
            return Err("The layout or its authoring files changed: keep these changes and open the source project separately".into());
        }
        history::apply(dir, &current.files, &updates, owner)
    }
}
