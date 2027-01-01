//! Several project files changed as one: all of them or none, and taken back
//! or done again as one.
//!
//! What a file held before and after is kept by its hash under
//! `.blockloom/file-steps/` for as long as the project is open. A journal
//! stands there while files are being written, so a crash in the middle is
//! put right by [`recover`] the next time the project opens.

use crate::texture_set::hash;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DIR: &str = ".blockloom/file-steps";
const JOURNAL: &str = "journal.json";

/// One file, inside the project, and what it is to hold. `None` takes it
/// away.
#[derive(Debug, Clone)]
pub struct Write {
    pub path: String,
    pub bytes: Option<Vec<u8>>,
}

impl Write {
    pub fn new(path: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            path: path.into(),
            bytes: Some(bytes.into()),
        }
    }
}

/// A file that changed, by the hashes of what it held. `None` is no file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Moved {
    path: String,
    before: Option<String>,
    after: Option<String>,
}

/// Files that changed together.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStep {
    files: Vec<Moved>,
    /// Folders made for them, outermost first.
    #[serde(default)]
    folders: Vec<String>,
}

fn store(dir: &Path) -> PathBuf {
    dir.join(DIR)
}

fn full(dir: &Path, path: &str) -> Result<PathBuf, String> {
    crate::assets::resolve(dir, path)
        .ok_or_else(|| format!("\"{path}\" isn't a path in this project"))
}

fn held(dir: &Path, path: &str) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(full(dir, path)?) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{path}: {e}")),
    }
}

fn keep(dir: &Path, bytes: &[u8]) -> Result<String, String> {
    let name = hash(bytes);
    let at = store(dir).join(&name);
    if !at.is_file() {
        crate::files::write_atomic(&at, bytes)?;
    }
    Ok(name)
}

/// Puts a file to what was kept as `to`.
fn put(dir: &Path, path: &str, to: Option<&str>) -> Result<(), String> {
    let at = full(dir, path)?;
    match to {
        Some(name) => {
            let bytes = std::fs::read(store(dir).join(name))
                .map_err(|e| format!("What {path} held before isn't kept any more: {e}"))?;
            crate::files::write_atomic(&at, bytes)
        }
        None => match std::fs::remove_file(&at) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{path}: {e}")),
            _ => Ok(()),
        },
    }
}

/// The folders on the way to `path` that aren't there yet.
fn absent(dir: &Path, path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = Path::new(path).parent();
    while let Some(folder) = at.filter(|f| !f.as_os_str().is_empty()) {
        if dir.join(folder).is_dir() {
            break;
        }
        out.push(folder.to_string_lossy().replace('\\', "/"));
        at = folder.parent();
    }
    out.reverse();
    out
}

impl FileStep {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The files it changed.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|f| f.path.as_str())
    }

    /// Puts every file to how it was, whatever it holds now.
    fn restore(&self, dir: &Path) -> Result<(), String> {
        let mut trouble = Ok(());
        for file in self.files.iter().rev() {
            let done = put(dir, &file.path, file.before.as_deref());
            trouble = trouble.and(done);
        }
        self.clear_folders(dir);
        trouble
    }

    /// Takes away the folders it made, where nothing else moved in.
    fn clear_folders(&self, dir: &Path) {
        for folder in self.folders.iter().rev() {
            let _ = std::fs::remove_dir(dir.join(folder));
        }
    }

    /// Takes the step back, or does it again. A file somebody changed since
    /// is left alone and named in the answer. An error leaves every file as
    /// it was.
    pub fn swap(&self, dir: &Path, back: bool) -> Result<Vec<String>, String> {
        let (mut writes, mut left) = (Vec::new(), Vec::new());
        for file in &self.files {
            let (from, to) = match back {
                true => (&file.after, &file.before),
                false => (&file.before, &file.after),
            };
            let now = held(dir, &file.path)?.map(|bytes| hash(&bytes));
            if now == *to {
                continue;
            }
            if now != *from {
                left.push(file.path.clone());
                continue;
            }
            let bytes = match to {
                Some(name) => Some(
                    std::fs::read(store(dir).join(name))
                        .map_err(|e| format!("What {} held isn't kept any more: {e}", file.path))?,
                ),
                None => None,
            };
            writes.push(Write {
                path: file.path.clone(),
                bytes,
            });
        }
        run(dir, writes)?;
        if back {
            self.clear_folders(dir);
        }
        Ok(left)
    }
}

/// Writes every file or, when one fails, none.
pub fn run(dir: &Path, writes: Vec<Write>) -> Result<FileStep, String> {
    let (step, due) = plan(dir, writes).map_err(|why| format!("Nothing was changed. {why}"))?;
    if step.is_empty() {
        return Ok(step);
    }
    let journal = store(dir).join(JOURNAL);
    let text = serde_json::to_vec(&step).map_err(|e| e.to_string())?;
    crate::files::write_atomic(&journal, text)?;
    for (bytes, file) in due.iter().zip(&step.files) {
        let done = match bytes {
            Some(bytes) => {
                full(dir, &file.path).and_then(|at| crate::files::write_atomic(&at, bytes))
            }
            None => put(dir, &file.path, None),
        };
        if let Err(why) = done {
            // The journal stays where putting it right failed too, so the
            // next open has another go.
            return match step.restore(dir) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&journal);
                    Err(format!("Nothing was changed. {why}"))
                }
                Err(also) => Err(format!(
                    "{why}. Putting the files back failed too ({also}): reopen the project to finish that"
                )),
            };
        }
    }
    let _ = std::fs::remove_file(&journal);
    Ok(step)
}

/// What a step will change, with what was there before put by.
#[allow(clippy::type_complexity)]
fn plan(dir: &Path, writes: Vec<Write>) -> Result<(FileStep, Vec<Option<Vec<u8>>>), String> {
    let mut step = FileStep::default();
    let mut due = Vec::new();
    for write in writes {
        let before = held(dir, &write.path)?;
        if before == write.bytes {
            continue;
        }
        for folder in absent(dir, &write.path) {
            if write.bytes.is_some() && !step.folders.contains(&folder) {
                step.folders.push(folder);
            }
        }
        step.files.push(Moved {
            path: write.path,
            before: before.as_deref().map(|b| keep(dir, b)).transpose()?,
            after: write.bytes.as_deref().map(|b| keep(dir, b)).transpose()?,
        });
        due.push(write.bytes);
    }
    Ok((step, due))
}

/// Finishes what a crash cut short, by taking it back, and forgets what was
/// kept for undo. For a project that just opened. Answers the files that
/// were put back.
pub fn recover(dir: &Path) -> Vec<String> {
    let at = store(dir);
    if !at.is_dir() {
        return Vec::new();
    }
    let step: Option<FileStep> = std::fs::read(at.join(JOURNAL))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let mut back = Vec::new();
    if let Some(step) = step {
        match step.restore(dir) {
            Ok(()) => back = step.paths().map(str::to_string).collect(),
            Err(why) => {
                tracing::warn!("Couldn't put back a half-finished change: {why}");
                return Vec::new();
            }
        }
    }
    if let Err(why) = std::fs::remove_dir_all(&at) {
        tracing::warn!("Couldn't clear {}: {why}", at.display());
    }
    back
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> PathBuf {
        let name = format!("blockloom-step-{}", uuid::Uuid::new_v4().simple());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("assets/a.txt"), "old").unwrap();
        dir
    }

    fn text(dir: &Path, path: &str) -> Option<String> {
        std::fs::read_to_string(dir.join(path)).ok()
    }

    #[test]
    fn a_step_goes_back_and_forward_and_leaves_no_folder_behind() {
        let dir = project();
        let step = run(
            &dir,
            vec![
                Write::new("assets/deep/er/b.txt", "b"),
                Write::new("assets/a.txt", "new"),
            ],
        )
        .unwrap();
        assert_eq!(text(&dir, "assets/a.txt").unwrap(), "new");
        assert!(step.swap(&dir, true).unwrap().is_empty());
        assert_eq!(text(&dir, "assets/a.txt").unwrap(), "old");
        assert!(!dir.join("assets/deep").exists());
        assert!(step.swap(&dir, false).unwrap().is_empty());
        assert_eq!(text(&dir, "assets/deep/er/b.txt").unwrap(), "b");

        // A file somebody wrote since is theirs.
        std::fs::write(dir.join("assets/a.txt"), "theirs").unwrap();
        assert_eq!(step.swap(&dir, true).unwrap(), ["assets/a.txt"]);
        assert_eq!(text(&dir, "assets/a.txt").unwrap(), "theirs");
        assert_eq!(text(&dir, "assets/deep/er/b.txt"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_write_that_fails_halfway_changes_nothing() {
        let dir = project();
        // A file can't be written where a folder stands.
        std::fs::create_dir_all(dir.join("assets/taken/x")).unwrap();
        let writes = vec![
            Write::new("assets/a.txt", "new"),
            Write::new("assets/fresh/c.txt", "c"),
        ];
        let held = {
            let mut writes = writes.clone();
            writes.push(Write::new("assets/a.txt/below.txt", "never"));
            run(&dir, writes)
        };
        assert!(held.is_err());
        assert_eq!(text(&dir, "assets/a.txt").unwrap(), "old");
        assert!(!dir.join("assets/fresh").exists());
        assert!(!store(&dir).join(JOURNAL).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_crash_in_the_middle_is_put_right_on_the_next_open() {
        let dir = project();
        let step = run(&dir, vec![Write::new("assets/a.txt", "new")]).unwrap();
        // As if it died after the first rename.
        let journal = serde_json::to_vec(&step).unwrap();
        std::fs::write(store(&dir).join(JOURNAL), journal).unwrap();
        assert_eq!(recover(&dir), ["assets/a.txt"]);
        assert_eq!(text(&dir, "assets/a.txt").unwrap(), "old");
        assert!(!store(&dir).exists());
        assert!(recover(&dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
