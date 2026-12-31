use super::*;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

type Opened = (KitRef, Result<Arc<Edition>, String>);

/// The looks one running game wears. Each is read and checked once, missing ones too.
/// Make a new one for every Play and every check in the editor.
pub struct Closet {
    dir: PathBuf,
    opened: Mutex<Vec<Opened>>,
}

impl Closet {
    /// `dir` is the project or game folder. It is empty in a web page and on Android.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            opened: Mutex::default(),
        }
    }

    /// Reading a big look takes a moment, so ask before the game starts.
    pub fn edition(&self, key: &KitRef) -> Result<Arc<Edition>, String> {
        let mut opened = self.opened.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, found)) = opened.iter().find(|(k, _)| k == key) {
            return found.clone();
        }
        let found = Edition::open(&self.dir, key).map(Arc::new);
        opened.push((key.clone(), found.clone()));
        found
    }

    pub fn fit(&self, key: &KitRef, ask: &Fit) -> Result<Visual, String> {
        self.edition(key)?.fit(ask)
    }
}
