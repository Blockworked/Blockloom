//! The desktops a game can be built for from this one. Each Blockloom
//! release publishes an export platform per desktop (`blockloom_core::export`
//! says what is in one), which is downloaded on request into
//! `export-platforms/<version>/` in the Hub's folder. Every editor of that
//! version shares them. A project with engine plugins also needs the
//! platform's engine, a larger download of its own.

use crate::fetch::{self, Checksum, Extract, MAX_ARCHIVE, MAX_EXTRACTED};
use crate::installs::host_target;
use crate::oplock::OperationLock;
use crate::{Error, Hub, Result, checkpoint, github, read_json, say};
use blockloom_core::build;
use blockloom_core::export::{self, MANIFEST_FILE};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const MIB: f64 = 1024.0 * 1024.0;
/// What the editor's engine kits describe themselves in.
const KIT_FILE: &str = "kit.json";
const CATALOG_LIMIT: u64 = 2 * 1024 * 1024;

/// One download: a platform, or its engine as built on one kind of computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Platform,
    Engine,
}

/// The catalog's entry for `part` of `triple`, checked as releases are.
fn entry(catalog: &Value, version: &str, triple: &str, part: Part) -> Result<Value> {
    if catalog["schema"].as_i64() != Some(1) {
        return Err(Error::new("Expected a schema 1 Blockloom release catalog"));
    }
    let host = match part {
        Part::Platform => Value::Null,
        Part::Engine => json!(host_target()),
    };
    let label = build::target(triple).map_or(triple, |target| target.label);
    let found = catalog["platforms"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|e| e["version"] == version && e["target"] == triple && e["host"] == host)
        .ok_or_else(|| match part {
            Part::Platform => Error::new(format!(
                "Blockloom {version} was released without files to build for {label}: install a newer Blockloom"
            )),
            Part::Engine => Error::new(format!(
                "Blockloom {version} has no engine to build plugins for {label} on this computer: build this project on {label} instead"
            )),
        })?;
    fetch::secure_url(found["url"].as_str().unwrap_or(""))?;
    fetch::digest(found["sha256"].as_str().unwrap_or(""))?;
    let bounded = |name: &str, max| found[name].as_u64().is_some_and(|n| n > 0 && n <= max);
    if !bounded("size", MAX_ARCHIVE)
        || !bounded("unpacked_size", MAX_EXTRACTED)
        || found["format"] != "zip"
    {
        return Err(Error::new(
            "The release catalog doesn't describe this download properly",
        ));
    }
    Ok(found.clone())
}

fn known(triple: &str) -> Result<&'static str> {
    let platform = export::published(triple).ok_or_else(|| {
        let known: Vec<_> = export::PUBLISHED.iter().map(|p| p.triple).collect();
        Error::new(format!(
            "{triple} is not an export platform: use one of {}",
            known.join(", ")
        ))
    })?;
    if platform.triple == host_target() {
        return Err(Error::new(
            "Games for this computer need nothing extra: choose another platform",
        ));
    }
    Ok(platform.triple)
}

impl Hub {
    /// The editor version an installation is, or `text` when it is a version.
    pub fn version_of(&self, text: &str) -> Result<String> {
        if fetch::version(text).is_ok() {
            return Ok(text.to_string());
        }
        let manifest = self.installation(text, false)?;
        Ok(manifest["version"].as_str().unwrap_or("").to_string())
    }

    /// Where the export platforms for editors of `version` are.
    pub fn export_platforms_dir(&self, version: &str) -> Result<PathBuf> {
        fetch::version(version)?;
        Ok(export::hub_folder(&self.root, version))
    }

    /// The other desktops an editor of `version` can build for, and which
    /// are here.
    pub fn export_platforms(&self, version: &str) -> Result<Value> {
        let root = self.export_platforms_dir(version)?;
        let rows: Vec<Value> = export::PUBLISHED
            .iter()
            .filter(|platform| platform.triple != host_target())
            .map(|platform| {
                let folder = root.join(platform.triple);
                json!({
                    "id": platform.triple,
                    "label": build::target(platform.triple).map_or(platform.triple, |t| t.label),
                    "approx_mib": platform.approx_mib,
                    "engine_mib": platform.engine_mib,
                    "installed": folder.join(MANIFEST_FILE).is_file(),
                    "engine": export::engine_folder(&folder, host_target()).is_dir(),
                })
            })
            .collect();
        Ok(json!({"platforms": rows, "version": version, "folder": root.to_string_lossy()}))
    }

    /// The release catalog that describes `version`.
    fn catalog_for(&self, version: &str) -> Result<(Value, Option<String>)> {
        let config = self.release_settings(None, None, None)?;
        let explicit = std::env::var("BLOCKLOOM_HUB_CATALOG_URL")
            .ok()
            .or_else(|| config["url"].as_str().map(str::to_string))
            .filter(|url| !url.is_empty());
        let repo = config["repo"].as_str().unwrap_or(github::DEFAULT_REPO);
        let read = |url: &str| -> Result<Value> {
            Ok(serde_json::from_slice(&fetch::read_remote(
                url,
                CATALOG_LIMIT,
            )?)?)
        };
        if let Some(url) = explicit {
            return Ok((read(&url)?, None));
        }
        if config["source"] == "github-cli" && github::available() {
            let temporary = tempfile::Builder::new().prefix("hub-catalog-").tempdir()?;
            let path = temporary.path().join(github::CATALOG_ASSET);
            github::asset(repo, version, github::CATALOG_ASSET, &path, None)?;
            return Ok((read_json(&path)?, Some(repo.to_string())));
        }
        // A public release needs no sign-in.
        let repo = github::repository(repo)?;
        let url = format!(
            "https://github.com/{repo}/releases/download/{version}/{}",
            github::CATALOG_ASSET
        );
        Ok((read(&url)?, None))
    }

    /// Downloads what an editor of `version` needs to build games for
    /// `triple`, with the engine too for a project with engine plugins.
    pub fn add_export_platform(&self, version: &str, triple: &str, engine: bool) -> Result<Value> {
        let triple = known(triple)?;
        let root = self.export_platforms_dir(version)?;
        let folder = root.join(triple);
        let _lock = OperationLock::acquire(&self.root)?;
        let mut parts = vec![];
        if !folder.join(MANIFEST_FILE).is_file() {
            parts.push(Part::Platform);
        }
        if engine && !export::engine_folder(&folder, host_target()).is_dir() {
            parts.push(Part::Engine);
        }
        if parts.is_empty() {
            return self.export_platforms(version);
        }
        say(&format!("Checking the files for Blockloom {version}"));
        let (catalog, repo) = self.catalog_for(version)?;
        // Both are looked up first, so half an answer downloads nothing.
        let entries = parts
            .into_iter()
            .map(|part| Ok((part, entry(&catalog, version, triple, part)?)))
            .collect::<Result<Vec<_>>>()?;
        std::fs::create_dir_all(&root)?;
        for (part, entry) in entries {
            let temporary = tempfile::Builder::new()
                .prefix(".download-")
                .tempdir_in(&root)?;
            let archive = temporary.path().join("platform.zip");
            let declared = entry["sha256"].as_str().unwrap_or("");
            let size = entry["size"].as_u64().unwrap_or(0);
            let label = build::target(triple).map_or(triple, |target| target.label);
            say(&format!(
                "Downloading files for {label} ({:.0} MiB)",
                size as f64 / MIB
            ));
            match &repo {
                Some(repo) => {
                    let name = entry["asset"].as_str().unwrap_or("");
                    github::asset(repo, version, name, &archive, Some(size))?;
                    fetch::verify_file(&archive, declared, size)?;
                }
                None => fetch::download(
                    entry["url"].as_str().unwrap_or(""),
                    &archive,
                    declared,
                    Some(size),
                    MAX_ARCHIVE,
                    Checksum::Sha256,
                )?,
            }
            say(&format!("Unpacking files for {label}"));
            let unpacked = temporary.path().join("platform");
            let limit = entry["unpacked_size"].as_u64().unwrap_or(0);
            fetch::extract(&archive, &unpacked, "zip", Extract::bundle(limit))?;
            place(&unpacked, &folder, version, triple, part)?;
        }
        self.export_platforms(version)
    }

    /// Installs a platform, or its engine, from a ZIP already here, such as
    /// one a source checkout made with `just export-platform`.
    pub fn add_export_platform_file(&self, version: &str, archive: &Path) -> Result<Value> {
        let root = self.export_platforms_dir(version)?;
        let _lock = OperationLock::acquire(&self.root)?;
        std::fs::create_dir_all(&root)?;
        let temporary = tempfile::Builder::new()
            .prefix(".download-")
            .tempdir_in(&root)?;
        let unpacked = temporary.path().join("platform");
        fetch::extract(archive, &unpacked, "zip", Extract::bundle(MAX_EXTRACTED))?;
        let engine = export::engine_folder(&unpacked, host_target()).join(KIT_FILE);
        let (part, manifest) = if engine.is_file() {
            (Part::Engine, engine)
        } else {
            (Part::Platform, unpacked.join(MANIFEST_FILE))
        };
        let manifest = read_json(&manifest).map_err(|_| {
            Error::new(
                "This ZIP isn't an export platform for this computer: choose a blockloom-export file",
            )
        })?;
        let triple = known(manifest["target"].as_str().unwrap_or(""))?;
        let folder = root.join(triple);
        if part == Part::Engine && !folder.join(MANIFEST_FILE).is_file() {
            return Err(Error::new(
                "This is a platform's engine: add the platform itself first",
            ));
        }
        place(&unpacked, &folder, version, triple, part)?;
        self.export_platforms(version)
    }

    pub fn remove_export_platform(&self, version: &str, triple: &str) -> Result<Value> {
        let triple = known(triple)?;
        let folder = self.export_platforms_dir(version)?.join(triple);
        let _lock = OperationLock::acquire(&self.root)?;
        if folder.exists() {
            std::fs::remove_dir_all(&folder)?;
        }
        self.export_platforms(version)
    }

    /// Drops a version's platforms once no installed editor is that version.
    pub(crate) fn drop_unused_export_platforms(&self, version: &str) {
        let used = self
            .installations()
            .is_ok_and(|all| all.iter().any(|i| i["version"] == version));
        if !used && let Ok(folder) = self.export_platforms_dir(version) {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

/// Moves an unpacked download into the platform's folder, whole or not at
/// all, after checking it is for this editor.
fn place(unpacked: &Path, folder: &Path, version: &str, triple: &str, part: Part) -> Result<()> {
    let (from, to, made_for) = match part {
        Part::Platform => {
            let manifest = read_json(&unpacked.join(MANIFEST_FILE))?;
            let fits = manifest["version"] == version && manifest["target"] == triple;
            (unpacked.to_path_buf(), folder.to_path_buf(), fits)
        }
        Part::Engine => {
            let from = export::engine_folder(unpacked, host_target());
            let kit = read_json(&from.join(KIT_FILE))?;
            let fits = kit["engine_build"] == version && kit["target"] == triple;
            (from, export::engine_folder(folder, host_target()), fits)
        }
    };
    if !made_for {
        return Err(Error::new(format!(
            "These files aren't for building {triple} games with Blockloom {version}: choose the ones from its release"
        )));
    }
    checkpoint()?;
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if to.exists() {
        std::fs::remove_dir_all(&to)?;
    }
    std::fs::rename(&from, &to)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const VERSION: &str = "1.2.3";

    /// A desktop this computer isn't.
    fn other() -> &'static str {
        let mut all = export::PUBLISHED.iter().map(|p| p.triple);
        all.find(|triple| *triple != host_target()).unwrap()
    }

    fn hub(root: &Path) -> Hub {
        Hub::new(Some(root.join("Hub")), Some(root.join("projects.json")))
    }

    fn archive(path: &Path, version: &str, target: &str) {
        let manifest = json!({"version": version, "target": target}).to_string();
        write_zip(path, &[(MANIFEST_FILE, &manifest), ("player/game", "exe")]);
    }

    fn write_zip(path: &Path, files: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, text) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    fn installed(rows: &Value, triple: &str) -> bool {
        let mut rows = rows["platforms"].as_array().unwrap().iter();
        rows.find(|row| row["id"] == triple).unwrap()["installed"] == true
    }

    #[test]
    fn a_platform_is_added_whole_for_its_own_version_and_removed() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("Hub")).unwrap();
        let hub = hub(temp.path());
        let zip = temp.path().join("platform.zip");
        archive(&zip, "9.9.9", other());
        let error = hub.add_export_platform_file(VERSION, &zip).unwrap_err();
        assert!(error.message.contains("Blockloom 1.2.3"), "{error}");
        assert!(!installed(&hub.export_platforms(VERSION).unwrap(), other()));
        archive(&zip, VERSION, other());
        let rows = hub.add_export_platform_file(VERSION, &zip).unwrap();
        assert!(installed(&rows, other()));
        let folder = hub.export_platforms_dir(VERSION).unwrap().join(other());
        assert!(folder.join("player/game").is_file());
        // Its engine joins it, and only it.
        let kit = format!("{}/{}/kit.json", export::ENGINE_DIR, host_target());
        let engine = temp.path().join("engine.zip");
        let text = json!({"engine_build": VERSION, "target": other()}).to_string();
        write_zip(&engine, &[(&kit, &text)]);
        hub.add_export_platform_file(VERSION, &engine).unwrap();
        assert!(folder.join(&kit).is_file() && folder.join(MANIFEST_FILE).is_file());
        // Nothing to download, so this needs no network.
        let rows = hub.add_export_platform(VERSION, other(), false).unwrap();
        assert!(installed(&rows, other()));
        let rows = hub.remove_export_platform(VERSION, other()).unwrap();
        assert!(!installed(&rows, other()) && !folder.exists());
        let error = hub.add_export_platform_file(VERSION, &engine).unwrap_err();
        assert!(error.message.contains("platform itself first"), "{error}");
        hub.add_export_platform_file(VERSION, &zip).unwrap();
        hub.drop_unused_export_platforms(VERSION);
        assert!(!folder.exists());
        for triple in [host_target(), "riscv64-unknown-linux-gnu"] {
            assert!(hub.add_export_platform(VERSION, triple, false).is_err());
        }
    }

    #[test]
    fn an_engine_is_the_one_for_this_kind_of_computer() {
        let row = |host: Value, name: &str| {
            json!({"version": VERSION, "target": other(), "host": host, "asset": name,
                "url": format!("https://example.org/{name}"), "sha256": "a".repeat(64),
                "size": 10, "unpacked_size": 20, "format": "zip"})
        };
        let mut platform = row(Value::Null, "platform");
        platform.as_object_mut().unwrap().remove("host");
        let mut catalog = json!({"schema": 1, "releases": [], "platforms": [
            row(json!("another-computer"), "wrong"), platform, row(json!(host_target()), "engine")]});
        let name = |catalog: &Value, part| {
            entry(catalog, VERSION, other(), part).map(|found| found["asset"].clone())
        };
        assert_eq!(name(&catalog, Part::Platform).unwrap(), "platform");
        assert_eq!(name(&catalog, Part::Engine).unwrap(), "engine");
        catalog["platforms"][1]["url"] = json!("http://example.org/platform");
        assert!(name(&catalog, Part::Platform).is_err());
        catalog["platforms"].as_array_mut().unwrap().pop();
        let error = name(&catalog, Part::Engine).unwrap_err();
        assert!(error.message.contains("build this project on"), "{error}");
    }
}
