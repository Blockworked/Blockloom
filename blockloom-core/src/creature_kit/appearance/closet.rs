use super::*;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

type Found = Result<Arc<Edition>, String>;

/// The looks one running game wears. Each is opened once, missing ones too, so nothing
/// changes under a game that runs. Make a new one for every Play and every check in the
/// editor: what is on disk as it was then costs nothing to open again.
pub struct Closet {
    dir: PathBuf,
    opened: Mutex<Vec<(KitRef, Found)>>,
}

impl Closet {
    /// `dir` is the project or game folder. It is empty in a web page and on Android.
    /// Nothing is read before somebody asks.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            opened: Mutex::default(),
        }
    }

    pub fn edition(&self, key: &KitRef) -> Found {
        let mut opened = self.opened.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, found)) = opened.iter().find(|(k, _)| k == key) {
            return found.clone();
        }
        let found = shelf::edition(&self.dir, key);
        opened.push((key.clone(), found.clone()));
        found
    }

    pub fn fit(&self, key: &KitRef, ask: &Fit) -> Result<Visual, String> {
        self.edition(key)?.fit(ask)
    }
}

/// A page and an Android package open their looks once, for the only game they have.
#[cfg(any(target_arch = "wasm32", target_os = "android"))]
mod shelf {
    use super::*;

    pub fn edition(dir: &Path, key: &KitRef) -> Found {
        Edition::open(dir, key).map(Arc::new)
    }
}

/// What this process has opened, by project folder and edition. The editor asks again at
/// every change, and hashing every model each time would be slow.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod shelf {
    use super::*;
    use std::time::SystemTime;

    /// More than one project shows at once.
    const KEPT: usize = 32;

    /// Differs once anything was written to a file, or it was put back or replaced.
    #[derive(PartialEq)]
    struct Stamp {
        len: u64,
        written: Option<SystemTime>,
        #[cfg(unix)]
        changed: (u64, i64, i64),
    }

    fn stamp(file: &Path) -> Option<Stamp> {
        let is = file.symlink_metadata().ok()?;
        Some(Stamp {
            len: is.len(),
            written: is.modified().ok(),
            #[cfg(unix)]
            changed: {
                use std::os::unix::fs::MetadataExt;
                (is.ino(), is.ctime(), is.ctime_nsec())
            },
        })
    }

    struct Kept {
        dir: PathBuf,
        key: KitRef,
        /// Every file it was read from, as it was just before.
        files: Vec<(PathBuf, Option<Stamp>)>,
        found: Found,
    }

    static SHELF: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

    pub fn edition(dir: &Path, key: &KitRef) -> Found {
        let mine = |k: &Kept| k.dir == dir && k.key == *key;
        let lock = || SHELF.lock().unwrap_or_else(|e| e.into_inner());
        let kept = {
            let mut shelf = lock();
            shelf.iter().position(mine).map(|at| shelf.remove(at))
        };
        let same = |(file, was): &(PathBuf, Option<Stamp>)| {
            stamp(file) == *was && (was.is_some() || !vfs::is_file(file))
        };
        let kept = kept.filter(|k| k.files.iter().all(same));
        // Reading is slow, so nobody else waits for it.
        let kept = kept.unwrap_or_else(|| {
            let mut files = Vec::new();
            let found = Edition::open_noting(dir, key, &mut |file| {
                files.push((file.into(), stamp(file)));
            });
            Kept {
                dir: dir.into(),
                key: key.clone(),
                files,
                found: found.map(Arc::new),
            }
        });
        let found = kept.found.clone();
        // A file that isn't on disk but was read all the same has nothing to compare.
        let known = kept.files.iter().all(|(_, was)| was.is_some());
        if known || found.is_err() {
            let mut shelf = lock();
            shelf.retain(|k| !mine(k));
            if shelf.len() >= KEPT {
                shelf.remove(0);
            }
            shelf.push(kept);
        }
        found
    }
}
