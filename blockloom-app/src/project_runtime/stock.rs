//! A native player the installer already linked for one exact set of adapters.

use super::{EngineCrate, PreparedRuntime};
use blockloom_plugin_host::package::{self, Package};
use blockloom_protocol::{PROTOCOL_VERSION, RUNTIME_BINARY};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const RECEIPT: &str = "player.json";
const FORMAT: u32 = 1;
const ABI: u32 = blockloom_plugin_api::versions::PLUGIN_ABI;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    format: u32,
    target: String,
    editor: String,
    protocol: u32,
    abi: u32,
    plugins: BTreeMap<String, String>,
    sha256: String,
}

pub(crate) struct Player {
    pub path: PathBuf,
    pub identity: String,
    receipt: Receipt,
}

impl Player {
    fn check_file(&self) -> Result<(), String> {
        if package::hash_file(&self.path).map_err(damaged)? != self.receipt.sha256 {
            return Err(damaged("the executable does not match its recorded hash"));
        }
        Ok(())
    }

    pub fn verify(self) -> Result<PreparedRuntime, String> {
        self.check_file()?;
        Ok(PreparedRuntime {
            binary: self.path,
            identity: self.identity,
        })
    }
}

#[derive(PartialEq)]
struct DisplayedPlayer {
    path: PathBuf,
    identity: String,
    size: u64,
    modified: std::time::SystemTime,
}

/// Only for project snapshots. Running a player always calls `Player::verify`.
#[derive(Default)]
pub(crate) struct DisplayStatus(std::cell::RefCell<Option<DisplayedPlayer>>);

impl DisplayStatus {
    pub(crate) fn check(&self, player: &Player) -> Result<(), String> {
        let metadata = fs::metadata(&player.path).map_err(damaged)?;
        let Ok(modified) = metadata.modified() else {
            return player.check_file();
        };
        let key = DisplayedPlayer {
            path: player.path.clone(),
            identity: player.identity.clone(),
            size: metadata.len(),
            modified,
        };
        if self.0.borrow().as_ref() != Some(&key) {
            player.check_file()?;
            self.0.replace(Some(key));
        }
        Ok(())
    }
}

fn damaged(reason: impl std::fmt::Display) -> String {
    format!(
        "The installed player is incompatible ({reason}): reinstall the matching Blockloom release"
    )
}

fn packages(crates: &[EngineCrate]) -> BTreeMap<String, String> {
    crates
        .iter()
        .map(|c| (c.plugin.clone(), c.hash.clone()))
        .collect()
}

// A damaged installation must only affect projects requesting that adapter set.
fn directory(crates: &[EngineCrate]) -> PathBuf {
    let bytes = serde_json::to_vec(&packages(crates)).expect("string map");
    Path::new("stock").join(package::sha256_hex(&bytes))
}

/// Only installation paths can supply a prelinked executable.
pub(crate) fn find(crates: &[EngineCrate]) -> Result<Option<Player>, String> {
    if crates.is_empty() {
        return Ok(None);
    }
    let Some(root) = super::engine_dir_with(&directory(crates)) else {
        return Ok(None);
    };
    from_root(&root, crates)
}

fn from_root(root: &Path, crates: &[EngineCrate]) -> Result<Option<Player>, String> {
    let folder = root.join(directory(crates));
    if !folder.try_exists().map_err(damaged)? {
        return Ok(None);
    }
    let bytes = fs::read(folder.join(RECEIPT)).map_err(damaged)?;
    let receipt: Receipt = serde_json::from_slice(&bytes).map_err(damaged)?;
    if crates.len() != receipt.plugins.len()
        || crates
            .iter()
            .any(|c| receipt.plugins.get(&c.plugin) != Some(&c.hash))
    {
        return Err(damaged("adapter set mismatch"));
    }
    let target = blockloom_core::build::host().ok_or_else(|| damaged("unknown host target"))?;
    if receipt.format != FORMAT
        || receipt.target != target.triple
        || receipt.editor != env!("CARGO_PKG_VERSION")
        || receipt.protocol != PROTOCOL_VERSION
        || receipt.abi != ABI
    {
        return Err(damaged("target, editor, protocol or plugin ABI mismatch"));
    }
    let path = folder.join(RUNTIME_BINARY);
    if !path.is_file() {
        return Err(damaged("missing executable"));
    }
    let identity = format!("prelinked:{}", package::sha256_hex(&bytes));
    Ok(Some(Player {
        path,
        identity,
        receipt,
    }))
}

/// Stage exactly the tree that the package registry seals.
fn voxel_crate(source: &Path, out: &Path) -> Result<EngineCrate, String> {
    let path = source.join("plugins/voxel");
    package::copy_dir(&path.join("package"), out)?;
    fs::copy(source.join("LICENSE"), out.join("LICENSE")).map_err(|e| e.to_string())?;
    package::copy_dir(&path.join("src"), &out.join("engine/src"))?;
    package::seal(out)?;
    let voxel = Package::load(out)?;
    let dir = out.join("engine");
    let lib = super::package_name(&dir.join("Cargo.toml"))
        .ok_or("Missing VOXEL crate name: check the packaged engine manifest")?
        .replace('-', "_");
    Ok(EngineCrate {
        plugin: voxel.manifest.id,
        dir,
        lib,
        hash: voxel.content_hash,
        local: true,
    })
}

fn stage(root: &Path, binary: &Path, crates: &[EngineCrate]) -> Result<serde_json::Value, String> {
    let target = blockloom_core::build::host()
        .ok_or("Unknown host: package on a supported desktop target")?;
    let folder = root.join(directory(crates));
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let path = folder.join(RUNTIME_BINARY);
    fs::copy(binary, &path).map_err(|e| format!("{}: {e}", binary.display()))?;
    let receipt = Receipt {
        format: FORMAT,
        target: target.triple.into(),
        editor: env!("CARGO_PKG_VERSION").into(),
        protocol: PROTOCOL_VERSION,
        abi: ABI,
        plugins: packages(crates),
        sha256: package::hash_file(&path)?,
    };
    let bytes = serde_json::to_vec_pretty(&receipt).map_err(|e| e.to_string())?;
    blockloom_core::files::replace_file(&folder.join(RECEIPT), &bytes)
        .map_err(|e| e.to_string())?;
    serde_json::to_value(&receipt).map_err(|e| e.to_string())
}

pub(super) fn package_voxel(root: &Path) -> Result<serde_json::Value, String> {
    let work = tempfile::tempdir_in(root).map_err(|e| e.to_string())?;
    let crates = [voxel_crate(&root.join("src"), &work.path().join("voxel"))?];
    let binary = crate::engine_kit::link(root, &work.path().join("link"), &crates, None)?;
    stage(root, &binary, &crates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_player_moves_with_the_editor_and_rejects_mismatches() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("editor/engine");
        let binary = temp.path().join("test-player");
        fs::write(&binary, b"native player").unwrap();
        let engine = EngineCrate {
            plugin: "com.example.a".into(),
            dir: temp.path().join("unused"),
            lib: "plugin_a".into(),
            hash: "first".into(),
            local: false,
        };
        let one = std::slice::from_ref(&engine);
        let receipt = stage(&root, &binary, one).unwrap();
        let moved = temp.path().join("another editor");
        fs::rename(&root, &moved).unwrap();
        let found = || from_root(&moved, one).unwrap().unwrap();
        let display = DisplayStatus::default();
        display.check(&found()).unwrap();
        display.check(&found()).unwrap();
        let checked = found().verify().unwrap();
        assert!(checked.binary.starts_with(&moved));
        assert!(checked.identity.starts_with("prelinked:"));
        let mut different = engine.clone();
        different.hash = "second".into();
        assert!(from_root(&moved, &[different]).unwrap().is_none());
        let mut extra = engine.clone();
        extra.plugin = "com.example.b".into();
        assert!(
            from_root(&moved, &[engine.clone(), extra])
                .unwrap()
                .is_none()
        );
        let receipt_file = moved.join(directory(one)).join(RECEIPT);
        let original = fs::read(&receipt_file).unwrap();
        fs::write(&receipt_file, b"broken").unwrap();
        assert!(from_root(&moved, one).is_err());
        assert!(from_root(&moved, &[]).unwrap().is_none());
        let mut wrong = receipt.clone();
        wrong["plugins"][&engine.plugin] = "updated".into();
        fs::write(&receipt_file, serde_json::to_vec(&wrong).unwrap()).unwrap();
        assert!(from_root(&moved, one).is_err());
        for field in ["editor", "protocol", "abi", "format", "target"] {
            let mut wrong = receipt.clone();
            wrong[field] = if wrong[field].is_string() {
                serde_json::json!("incompatible")
            } else {
                serde_json::json!(0)
            };
            fs::write(&receipt_file, serde_json::to_vec(&wrong).unwrap()).unwrap();
            assert!(from_root(&moved, one).is_err(), "{field}");
        }
        let mut wrong = receipt.clone();
        wrong["sha256"] = serde_json::json!("0".repeat(64));
        fs::write(&receipt_file, serde_json::to_vec(&wrong).unwrap()).unwrap();
        assert!(display.check(&found()).is_err());
        fs::write(&receipt_file, original).unwrap();
        let time = fs::metadata(&checked.binary).unwrap().modified().unwrap();
        fs::write(&checked.binary, b"broken player").unwrap();
        fs::File::options()
            .write(true)
            .open(&checked.binary)
            .unwrap()
            .set_modified(time)
            .unwrap();
        // Even a same-length edit with a restored timestamp must fail at launch.
        assert!(found().verify().is_err());
        fs::write(&checked.binary, b"other player").unwrap();
        assert!(display.check(&found()).is_err());
        assert!(found().verify().is_err());
        fs::remove_file(&checked.binary).unwrap();
        assert!(from_root(&moved, one).is_err());
    }

    #[test]
    fn the_packaged_adapter_matches_the_source_and_manifest() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let work = tempfile::tempdir().unwrap();
        let voxel = voxel_crate(source, &work.path().join("adapter")).unwrap();
        assert_eq!(voxel.plugin, "com.blockworked.voxel");
        assert_eq!(voxel.lib, "blockloom_voxel");
        assert!(voxel.dir.join("src/lib.rs").is_file());
        let loaded = Package::load(voxel.dir.parent().unwrap()).unwrap();
        assert_eq!(loaded.content_hash, voxel.hash);
    }

    #[test]
    #[ignore = "builds and stages the host player in a fresh BLOCKLOOM_STOCK_TEST_DIR"]
    fn stage_development_player_for_installed_smoke() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let out = PathBuf::from(
            std::env::var_os("BLOCKLOOM_STOCK_TEST_DIR").expect("set BLOCKLOOM_STOCK_TEST_DIR"),
        );
        fs::create_dir(&out).unwrap();
        let out = out.canonicalize().unwrap();
        let crates = [voxel_crate(source, &out.join("adapter")).unwrap()];
        let dir = super::super::generate(&out.join("build"), source, &crates).unwrap();
        let manifest = dir.join("Cargo.toml");
        let content = fs::read_to_string(&manifest).unwrap();
        let name = "blockloom-stock-smoke";
        fs::write(
            &manifest,
            content.replace(
                "name = \"blockloom-runtime\"",
                &format!("name = \"{name}\""),
            ),
        )
        .unwrap();
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| source.join("target"));
        let status = std::process::Command::new("cargo")
            .current_dir(&dir)
            .env("CARGO_TARGET_DIR", &target)
            .env("CARGO_INCREMENTAL", "0")
            .args(["build", "--release", "--bin", name])
            .status()
            .unwrap();
        assert!(status.success());
        let binary = target
            .join("release")
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let engine = out.join("editor/engine");
        stage(&engine, &binary, &crates).unwrap();
        from_root(&engine, &crates)
            .unwrap()
            .unwrap()
            .verify()
            .unwrap();
    }
}
