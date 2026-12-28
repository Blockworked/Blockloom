//! A release editor carries the trusted index. The Android libraries are optional.
use super::*;
use std::{collections::BTreeMap, fs};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const INDEX: &str = "android-players.json";
const LIB: &str = "libblockloom_runtime.so";

#[derive(Deserialize)]
struct Index {
    version: String,
    size: u64,
    sha256: String,
    players: BTreeMap<String, String>,
}

fn relative(triple: &str, multiplayer: bool) -> String {
    let variant = if multiplayer {
        "multiplayer"
    } else {
        "offline"
    };
    format!("{triple}/{variant}/{LIB}")
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit())
}

impl Index {
    fn read(path: &Path) -> Result<Self, String> {
        let invalid =
            || "Incompatible Android player index: reinstall this version of Blockloom".to_string();
        let index: Self = serde_json::from_slice(&fs::read(path).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
        if index.version != VERSION
            || index.size == 0
            || !valid_hash(&index.sha256)
            || index.players.len() != 4
        {
            return Err(invalid());
        }
        for triple in [ARM64_TRIPLE, EMULATOR_TRIPLE] {
            for multiplayer in [false, true] {
                if !index
                    .players
                    .get(&relative(triple, multiplayer))
                    .is_some_and(|hash| valid_hash(hash))
                {
                    return Err(invalid());
                }
            }
        }
        Ok(index)
    }

    fn cache(&self) -> PathBuf {
        project::data_dir()
            .join("android-tools")
            .join(format!("players-{}", self.sha256))
    }

    #[cfg(any(not(target_arch = "wasm32"), test))]
    fn extract(&self, archive: &Path, root: &Path) -> Result<(), String> {
        use std::io::Read;

        if fs::metadata(archive).map_err(|e| e.to_string())?.len() != self.size
            || play::digest(archive)? != self.sha256
        {
            return Err(
                "Android player archive does not match this editor: download the matching release"
                    .into(),
            );
        }
        let mut zip = zip::ZipArchive::new(fs::File::open(archive).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        for (entry, hash) in &self.players {
            let path = root.join(entry);
            fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
            let file = zip
                .by_name(entry)
                .map_err(|e| format!("Missing {entry} ({e}): reinstall the Android players"))?;
            {
                let mut output = fs::File::create(&path).map_err(|e| e.to_string())?;
                std::io::copy(&mut file.take(1024 * 1024 * 1024), &mut output)
                    .map_err(|e| e.to_string())?;
            }
            if play::digest(&path)? != *hash {
                return Err(format!("Damaged {entry}: reinstall the Android players"));
            }
        }
        Ok(())
    }

    fn player(
        &self,
        root: &Path,
        triple: &str,
        multiplayer: bool,
    ) -> Result<Option<PathBuf>, String> {
        let name = relative(triple, multiplayer);
        let expected = self
            .players
            .get(&name)
            .ok_or("Unknown player: choose arm64 or x86_64")?;
        let path = root.join(&name);
        if !root.exists() {
            return Ok(None);
        }
        if !path.is_file() || play::digest(&path)? != *expected {
            return Err(format!(
                "Missing or damaged {name}: reinstall the Android players in App settings"
            ));
        }
        Ok(Some(path))
    }
}

fn installed_index() -> Result<Option<Index>, String> {
    let Some(dir) = crate::process::editor_directory() else {
        return Ok(None);
    };
    let path = dir.join("players").join(INDEX);
    path.is_file().then(|| Index::read(&path)).transpose()
}

pub fn status() -> Option<ToolStatus> {
    let index = match installed_index() {
        Ok(Some(index)) => index,
        Ok(None) => return None,
        Err(error) => return Some(missing(error)),
    };
    let dir = index.cache();
    let ok = index.players.keys().all(|name| dir.join(name).is_file());
    let detail = if ok {
        format!("Stock Android players for Blockloom {VERSION} installed.")
    } else {
        format!(
            "Optional download ({:.0} MB) saves compiling the stock players.",
            index.size as f64 / 1e6
        )
    };
    Some(ToolStatus { ok, detail })
}

pub fn resolve(triple: &str, multiplayer: bool) -> Result<Option<PathBuf>, String> {
    let Some(index) = installed_index()? else {
        return Ok(None);
    };
    index.player(&index.cache(), triple, multiplayer)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn install(local: Option<&Path>) -> Result<PathBuf, String> {
    let index = installed_index()?
        .ok_or("No Android player index: use a release editor or compile the runtime locally")?;
    let dir = index.cache();
    let parent = dir.parent().unwrap();
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let work = parent.join(format!("install-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&work).map_err(|e| e.to_string())?;
    let result = (|| {
        let archive = work.join("players.zip");
        if local.is_none() {
            let url = format!(
                "https://github.com/Blockworked/Blockloom/releases/download/{VERSION}/blockloom-android-players-{VERSION}.zip"
            );
            download(&url, &archive)?;
        }
        let staged = work.join("players");
        index.extract(local.unwrap_or(&archive), &staged)?;
        let previous = parent.join(format!("previous-{}", uuid::Uuid::new_v4()));
        if dir.exists() {
            fs::rename(&dir, &previous).map_err(|e| e.to_string())?;
        }
        if let Err(error) = fs::rename(&staged, &dir) {
            if previous.exists() {
                let _ = fs::rename(&previous, &dir);
            }
            return Err(format!(
                "Cannot install the players ({error}): check disk space and permissions"
            ));
        }
        let _ = fs::remove_dir_all(previous);
        Ok(dir.clone())
    })();
    let _ = fs::remove_dir_all(work);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn verified_players_have_distinct_abis_and_network_modes() {
        let tmp = std::env::temp_dir().join(format!("blockloom players {}", uuid::Uuid::new_v4()));
        fs::create_dir(&tmp).unwrap();
        let archive = tmp.join("release.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        let mut players = BTreeMap::new();
        let sample = tmp.join("lib");
        for triple in [ARM64_TRIPLE, EMULATOR_TRIPLE] {
            for multiplayer in [true, false] {
                let name = relative(triple, multiplayer);
                zip.start_file(&name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(name.as_bytes()).unwrap();
                fs::write(&sample, &name).unwrap();
                players.insert(name, play::digest(&sample).unwrap());
            }
        }
        zip.finish().unwrap();
        let index = tmp.join(INDEX);
        let mut manifest = serde_json::json!({"version":VERSION,"size":fs::metadata(&archive).unwrap().len(),"sha256":play::digest(&archive).unwrap(),"players":players});
        fs::write(&index, manifest.to_string()).unwrap();
        let pinned = Index::read(&index).unwrap();
        let root = tmp.join("cache");
        assert_eq!(pinned.player(&root, ARM64_TRIPLE, false).unwrap(), None);
        pinned.extract(&archive, &root).unwrap();
        for triple in [ARM64_TRIPLE, EMULATOR_TRIPLE] {
            for multiplayer in [true, false] {
                let path = pinned.player(&root, triple, multiplayer).unwrap().unwrap();
                assert_eq!(
                    fs::read_to_string(path).unwrap(),
                    relative(triple, multiplayer)
                );
            }
        }
        fs::write(root.join(relative(ARM64_TRIPLE, false)), b"replaced").unwrap();
        assert!(pinned.player(&root, ARM64_TRIPLE, false).is_err());
        fs::write(&archive, b"replaced").unwrap();
        assert!(pinned.extract(&archive, &root).is_err());
        manifest["version"] = "another release".into();
        fs::write(&index, manifest.to_string()).unwrap();
        assert!(Index::read(&index).is_err());
        manifest["version"] = VERSION.into();
        manifest["players"]["../escape"] = "0".repeat(64).into();
        fs::write(&index, manifest.to_string()).unwrap();
        assert!(Index::read(&index).is_err());
        fs::remove_dir_all(&tmp).unwrap();
    }
}
