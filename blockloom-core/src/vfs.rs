//! Reading a project's files. Natively that is the disk. In the browser there
//! is no disk: the single-file web build carries every file inside its page,
//! and the player mounts them here before the world starts (see
//! `blockloom-runtime/src/web.rs`), so a read that names `assets/cloud.png`
//! finds the same bytes either way. On Android the APK's assets are read
//! through the asset manager instead (see `blockloom-runtime/src/android.rs`):
//! the runtime registers a reader hook at boot, and the game folder is the
//! empty path exactly like a web run.
//!
//! A running game can also [`hold`] files it made itself. Reads find those
//! where nothing else is.
//!
//! Only reads go through here. Writes stay `std::fs`, which neither a web
//! build nor an APK reaches for its own game files.

use std::io;
use std::path::Path;

/// The table key for `path`: forward slashes, no leading `./` or `/`. A web
/// run's project folder is the empty path, so a joined path is already one.
pub fn key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut rest = text.as_str();
    loop {
        if let Some(stripped) = rest.strip_prefix("./") {
            rest = stripped;
        } else if let Some(stripped) = rest.strip_prefix('/') {
            rest = stripped;
        } else {
            break;
        }
    }
    rest.to_string()
}

#[cfg(any(target_arch = "wasm32", target_os = "android"))]
mod table {
    use std::collections::HashMap;
    use std::sync::{Arc, RwLock};

    pub static FILES: RwLock<Option<HashMap<String, Arc<[u8]>>>> = RwLock::new(None);

    pub fn get(key: &str) -> Option<Arc<[u8]>> {
        FILES.read().ok()?.as_ref()?.get(key).cloned()
    }
}

/// Mounts the files a web page carried, keyed by their path in the game
/// folder. Replaces whatever was mounted before.
#[cfg(any(target_arch = "wasm32", target_os = "android"))]
pub fn mount(files: impl IntoIterator<Item = (String, Vec<u8>)>) {
    let files = files
        .into_iter()
        .map(|(path, bytes)| (key(Path::new(&path)), std::sync::Arc::from(bytes)))
        .collect();
    if let Ok(mut table) = table::FILES.write() {
        *table = Some(files);
    }
}

/// Add one scene atomically. Never shadow boot files or an earlier scene.
#[cfg(target_arch = "wasm32")]
pub fn mount_assets(batch: Vec<(String, Vec<u8>)>) -> Result<(), &'static str> {
    let mut table = table::FILES
        .write()
        .map_err(|_| "Cannot access game files: reload the game")?;
    let files = table
        .as_mut()
        .ok_or("Missing game files: reload the game")?;
    for (path, _) in &batch {
        if !path.starts_with("assets/")
            || crate::assets::normalize(path).as_ref() != Some(path)
            || files.contains_key(path)
        {
            return Err("Invalid scene asset: rebuild the game");
        }
    }
    files.extend(
        batch
            .into_iter()
            .map(|(path, bytes)| (path, std::sync::Arc::from(bytes))),
    );
    Ok(())
}

/// Whether any files are mounted. Without them a web player fetches what it
/// needs from the server instead (a folder deploy).
#[cfg(target_arch = "wasm32")]
pub fn is_mounted() -> bool {
    table::FILES.read().is_ok_and(|table| table.is_some())
}

/// The APK asset reader the runtime registered at boot, or `None` on every
/// other platform. Kept as a plain function: the asset manager behind it is
/// a process-global handle, so a closure would buy nothing.
#[cfg(target_os = "android")]
static ASSET_READER: std::sync::RwLock<Option<fn(&str) -> Option<Vec<u8>>>> =
    std::sync::RwLock::new(None);

/// Registers how APK asset reads resolve: `key` is [`key`] of the path, the
/// answer its bytes. Called once at boot before the pack is read.
#[cfg(target_os = "android")]
pub fn set_asset_reader(reader: fn(&str) -> Option<Vec<u8>>) {
    if let Ok(mut slot) = ASSET_READER.write() {
        *slot = Some(reader);
    }
}

#[cfg(target_os = "android")]
fn read_asset(key: &str) -> Option<Vec<u8>> {
    ASSET_READER.read().ok()?.as_ref()?(key)
}

/// One mounted file, shared rather than copied. Always `None` natively.
pub fn mounted(path: &Path) -> Option<std::sync::Arc<[u8]>> {
    #[cfg(any(target_arch = "wasm32", target_os = "android"))]
    {
        table::get(&key(path))
    }
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    {
        let _ = path;
        None
    }
}

/// Files a running game made for itself, such as the land a new seed grew.
/// They live as long as the process and are only looked at for a path
/// nothing else has, so they never stand in for a file of the project.
mod held {
    use std::collections::HashMap;
    use std::sync::{Arc, RwLock};

    static FILES: RwLock<Option<HashMap<String, Arc<[u8]>>>> = RwLock::new(None);

    pub fn get(key: &str) -> Option<Arc<[u8]>> {
        FILES.read().ok()?.as_ref()?.get(key).cloned()
    }

    pub fn put(files: impl Iterator<Item = (String, Vec<u8>)>) {
        if let Ok(mut held) = FILES.write() {
            let held = held.get_or_insert_default();
            held.extend(files.map(|(key, bytes)| (key, Arc::from(bytes))));
        }
    }

    pub fn drop_under(folder: &str, keep: &dyn Fn(&str) -> bool) {
        if let Ok(mut held) = FILES.write()
            && let Some(held) = held.as_mut()
        {
            held.retain(|key, _| !key.starts_with(folder) || keep(&key[folder.len()..]));
        }
    }
}

fn folder(dir: &Path) -> String {
    match key(dir) {
        dir if dir.is_empty() => dir,
        dir => format!("{dir}/"),
    }
}

/// Keeps `files`, by their path in the project at `dir`, for this process to
/// read as if they were there.
pub fn hold(dir: &Path, files: impl IntoIterator<Item = (String, Vec<u8>)>) {
    let folder = folder(dir);
    held::put(
        files
            .into_iter()
            .map(|(path, bytes)| (format!("{folder}{path}"), bytes)),
    );
}

/// Lets go of the held files of the project at `dir` that `keep` refuses.
pub fn release(dir: &Path, keep: impl Fn(&str) -> bool) {
    held::drop_under(&folder(dir), &keep);
}

/// One held file, shared rather than copied.
pub fn held(path: &Path) -> Option<std::sync::Arc<[u8]>> {
    held::get(&key(path))
}

pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    match mounted(path) {
        Some(bytes) => Ok(bytes.to_vec()),
        None => {
            #[cfg(target_os = "android")]
            if let Some(bytes) = read_asset(&key(path)) {
                return Ok(bytes);
            }
            std::fs::read(path).or_else(|e| held(path).map(|b| b.to_vec()).ok_or(e))
        }
    }
}

pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub fn is_file(path: &Path) -> bool {
    #[cfg(target_os = "android")]
    if read_asset(&key(path)).is_some() {
        return true;
    }
    mounted(path).is_some() || path.is_file() || held(path).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_the_path_inside_the_game_folder() {
        assert_eq!(key(Path::new("assets/a.png")), "assets/a.png");
        assert_eq!(key(Path::new("./assets/a.png")), "assets/a.png");
        assert_eq!(key(Path::new("/assets/a.png")), "assets/a.png");
        assert_eq!(key(&Path::new("").join("assets/a.png")), "assets/a.png");
        assert_eq!(
            key(Path::new(".blockloom\\atlas.png")),
            ".blockloom/atlas.png"
        );
    }

    #[test]
    fn a_native_read_is_the_disk() {
        let dir = std::env::temp_dir().join(format!("blockloom-vfs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "hi").unwrap();
        assert!(is_file(&file));
        assert_eq!(read_to_string(&file).unwrap(), "hi");
        // A held file fills a gap and never stands in for one that is there.
        hold(
            &dir,
            [
                ("a.txt".to_string(), b"no".to_vec()),
                ("grown/b.txt".to_string(), b"new".to_vec()),
            ],
        );
        assert_eq!(read(&file).unwrap(), b"hi");
        assert_eq!(read(&dir.join("grown/b.txt")).unwrap(), b"new");
        assert!(is_file(&dir.join("grown/b.txt")));
        release(&dir, |path| path != "grown/b.txt");
        assert!(!is_file(&dir.join("grown/b.txt")));
        assert!(!is_file(&dir.join("missing")));
        std::fs::remove_dir_all(&dir).ok();
    }
}
