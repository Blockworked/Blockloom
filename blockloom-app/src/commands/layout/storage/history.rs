//! Restore interrupted history steps only from the local editor's own journal.
use super::*;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    revision: u64,
    entries: BTreeMap<String, Entry>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    before: String,
    after: String,
}

fn bucket(dir: &Path) -> Result<PathBuf, String> {
    let root = dunce::canonicalize(dir).map_err(|e| e.to_string())?;
    Ok(project::data_dir()
        .join("layout-history")
        .join(hash(root.as_os_str().as_encoded_bytes())))
}

fn location(dir: &Path) -> Result<PathBuf, String> {
    #[derive(Deserialize)]
    struct Identity {
        id: String,
    }
    let mut limit = LIMIT;
    let index = read(dir, project::PROJECT_FILE, &mut limit)?;
    let identity: Identity = serde_json::from_slice(&index)
        .map_err(|_| "Missing project ID: restore the layout's project file")?;
    Ok(bucket(dir)?.join(hash(identity.id.as_bytes())))
}

pub(crate) fn pending(dir: &Path) -> Result<bool, String> {
    let exists = |path: &Path| {
        path.try_exists().map_err(|e| {
            format!("Cannot check layout recovery data ({e}): check the data directory")
        })
    };
    if !dir.is_dir()
        || !exists(&project::data_dir().join("layout-history"))?
        || !exists(&bucket(dir)?)?
    {
        return Ok(false);
    }
    exists(&location(dir)?)
}

fn conflict(path: &Path) -> String {
    format!(
        "The layout changed during recovery: keep both the project and {} for review",
        path.display()
    )
}

impl Journal {
    fn prepare(dir: &Path, current: &Files, updates: &Files) -> Result<Self, String> {
        let revision = sync::read_revision(dir);
        if revision == 0 || revision == u64::MAX {
            return Err("No usable project revision: reopen the project".into());
        }
        let mut entries = BTreeMap::new();
        for (name, bytes) in updates {
            if current[name] != *bytes {
                entries.insert(
                    name.clone(),
                    Entry {
                        before: String::from_utf8(current[name].clone())
                            .map_err(|e| e.to_string())?,
                        after: hash(bytes),
                    },
                );
            }
        }
        Ok(Self { revision, entries })
    }

    // A durable revision is the commit point. Check every path before rolling back.
    fn reconcile(&self, dir: &Path, path: &Path) -> Result<(), String> {
        let revision = sync::read_revision(dir);
        let committed = self.revision.checked_add(1) == Some(revision);
        if self.revision == 0 || (!committed && revision != self.revision) {
            return Err(conflict(path));
        }
        let mut restore = Vec::new();
        let mut budget = LIMIT;
        for (name, entry) in &self.entries {
            let allowed = name == SIDECAR
                || name == project::PROJECT_FILE
                || name.strip_prefix("assets/scenes/").is_some_and(|file| {
                    assets::is_valid_name(file) && project::is_scene_asset(name)
                });
            if !allowed {
                return Err(conflict(path));
            }
            let bytes = read(dir, name, &mut budget)?;
            if hash(&bytes) == entry.after {
                if !committed {
                    restore.push((name, &entry.before));
                }
            } else if committed || bytes != entry.before.as_bytes() {
                return Err(conflict(path));
            }
        }
        for (name, before) in restore {
            files::write_atomic(&dir.join(name), before.as_bytes())?;
        }
        clear(path)
    }
}

fn clear(path: &Path) -> Result<(), String> {
    fs::remove_file(path).map_err(|e| {
        format!("Cannot retire layout recovery data ({e}): check the data directory")
    })?;
    if let Some(parent) = path.parent() {
        files::sync_dir(parent);
    }
    Ok(())
}

pub(crate) fn recover(dir: &Path, session: &str) -> Result<(), String> {
    if !pending(dir)? {
        return Ok(());
    }
    let path = location(dir)?;
    if sync::live_owner(dir, session).is_some() {
        return Err(
            "The layout is still in use: close the other editor and reopen this copy".into(),
        );
    }
    let file = fs::File::open(&path).map_err(|_| conflict(&path))?;
    let journal: Journal =
        serde_json::from_reader(file.take((2 * LIMIT) as u64)).map_err(|_| conflict(&path))?;
    journal.reconcile(dir, &path)
}

pub(super) fn apply(
    dir: &Path,
    current: &Files,
    updates: &Files,
    owner: impl Fn() -> Result<(), String>,
) -> Result<u64, String> {
    let path = location(dir)?;
    if path.try_exists().map_err(|e| e.to_string())? {
        return Err("A prior layout edit needs recovery: reopen the project first".into());
    }
    let journal = Journal::prepare(dir, current, updates)?;
    owner()?;
    files::write_atomic(&path, encode(&journal)?)?;
    if let Some(parent) = path.parent().and_then(Path::parent) {
        files::sync_dir(parent);
    }
    let write = || {
        let mut budget = LIMIT;
        for name in journal.entries.keys() {
            owner()?;
            if read(dir, name, &mut budget)? != current[name] {
                return Err(conflict(&path));
            }
            files::write_atomic(&dir.join(name), &updates[name])?;
        }
        owner()?;
        sync::advance_revision(dir, journal.revision)
    };
    match write() {
        Ok(revision) => {
            if let Err(message) = clear(&path) {
                tracing::warn!("{message}");
            }
            Ok(revision)
        }
        Err(error) => {
            owner()?;
            journal.reconcile(dir, &path)?;
            Err(format!(
                "Could not save the layout edit ({error}): check folder permissions"
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs(value: &str) -> Files {
        [
            SIDECAR,
            project::PROJECT_FILE,
            "assets/scenes/Garden.blockscene",
        ]
        .into_iter()
        .map(|k| (k.into(), value.as_bytes().to_vec()))
        .collect()
    }

    #[test]
    fn reopen_at_each_history_write_recovers_a_whole_revision() {
        for stop in 0..=4 {
            let temp = tempfile::tempdir().unwrap();
            let dir = temp.path();
            let before = docs("old");
            let after = docs("new");
            let path = dir.join("journal");
            sync::advance_revision(dir, 0).unwrap();
            write(dir, &before).unwrap();
            let journal = Journal::prepare(dir, &before, &after).unwrap();
            files::write_atomic(&path, encode(&journal).unwrap()).unwrap();
            for (name, bytes) in after.iter().take(stop) {
                files::write_atomic(&dir.join(name), bytes).unwrap();
            }
            if stop == 4 {
                sync::advance_revision(dir, 1).unwrap();
            }
            let pending: Journal = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            pending.reconcile(dir, &path).unwrap();
            for (name, bytes) in if stop < 4 { &before } else { &after } {
                assert_eq!(fs::read(dir.join(name)).unwrap(), *bytes);
            }
            assert!(!path.exists());
        }
    }

    #[test]
    fn external_edit_stops_recovery_before_any_file_is_replaced() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let path = dir.join("journal");
        sync::advance_revision(dir, 0).unwrap();
        let after = docs("new");
        let journal = Journal::prepare(dir, &docs("old"), &after).unwrap();
        files::write_atomic(&path, encode(&journal).unwrap()).unwrap();
        write(dir, &after).unwrap();
        fs::write(dir.join(project::PROJECT_FILE), "mine").unwrap();
        assert!(journal.reconcile(dir, &path).is_err());
        assert_eq!(fs::read(dir.join(SIDECAR)).unwrap(), b"new");
        assert_eq!(fs::read(dir.join(project::PROJECT_FILE)).unwrap(), b"mine");
        assert!(path.exists());
    }
}
