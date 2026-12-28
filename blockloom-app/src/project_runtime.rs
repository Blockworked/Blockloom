//! Engine-tier (adapter) plugins: a project whose plugins carry engine
//! crates gets its own runtime, the stock one with those crates linked in,
//! built into `.blockloom/runtime/` and started as the editor's child.
//! Exact installed adapter sets can use a prelinked player. Other projects
//! build with Cargo from source or link their adapters against the engine kit.

pub(crate) mod stock;

use crate::engine_kit;
use blockloom_core::build_control;
use blockloom_core::export::{self, Platform};
use blockloom_plugin_api::manifest::Tier;
use blockloom_plugin_host::active::ActivePlugins;
use blockloom_plugin_host::source::Source;
use blockloom_plugin_host::trust::TrustLedger;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// One plugin crate a project runtime links.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineCrate {
    pub plugin: String,
    pub dir: PathBuf,
    /// The crate's library name (`-` as `_`).
    pub lib: String,
    /// The package's content hash, which a trust grant and the build stamp name.
    pub hash: String,
    /// Installed from a folder on this machine (`path:`): the author's own code.
    pub local: bool,
}

impl EngineCrate {
    /// The crate's package name.
    pub fn package(&self) -> String {
        self.lib.replace('_', "-")
    }
}

/// The engine crates the active plugins carry, in plugin-id order.
pub fn engine_crates(active: &ActivePlugins) -> Result<Vec<EngineCrate>, String> {
    let mut crates = Vec::new();
    for (id, loaded) in &active.plugins {
        let manifest = &loaded.package.manifest;
        let Some(adapter) = manifest.runtime.adapter.as_ref() else {
            continue;
        };
        if manifest.tier != Tier::Adapter {
            continue;
        }
        let dir = loaded.package.root.join(&adapter.crate_dir);
        let lib = package_name(&dir.join("Cargo.toml"))
            .ok_or_else(|| format!("{id}: no package name in {}", dir.display()))?
            .replace('-', "_");
        crates.push(EngineCrate {
            plugin: id.clone(),
            dir,
            lib,
            hash: loaded.package.content_hash.clone(),
            local: matches!(loaded.locked.source, Source::Path(_)),
        });
    }
    Ok(crates)
}

fn package_name(manifest: &Path) -> Option<String> {
    let text = std::fs::read_to_string(manifest).ok()?;
    let mut in_package = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_package = line == "[package]";
        } else if in_package && let Some(rest) = line.strip_prefix("name") {
            let value = rest.trim_start().strip_prefix('=')?.trim();
            return Some(value.trim_matches('"').to_string());
        }
    }
    None
}

/// The engine's source tree: `BLOCKLOOM_ENGINE_SOURCE`, else the tree this
/// editor was built from.
pub fn engine_source() -> Option<PathBuf> {
    let dir = std::env::var_os("BLOCKLOOM_ENGINE_SOURCE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
    dir.join("blockloom-engine/Cargo.toml")
        .exists()
        .then(|| dunce::canonicalize(&dir).unwrap_or(dir))
}

/// Why the engine plugins cannot be built on this machine yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineIssue {
    /// "missing" or "incompatible".
    pub kind: &'static str,
    pub message: String,
}

/// Where engine plugins are built.
#[derive(Debug, Clone)]
pub struct Engine {
    /// The engine's sources (an author's crate patches onto them).
    pub src: PathBuf,
    /// The generated crate (a source tree) or the link's work folder (a kit).
    pub build: PathBuf,
    pub target: PathBuf,
    /// An install's kit, linked with rustc rather than built with Cargo.
    pub kit: Option<PathBuf>,
    /// "source" for a checkout, "kit" for an installed kit.
    pub kind: &'static str,
    /// The engine source tree or kit root that was selected.
    pub path: PathBuf,
    /// Editor version the build is tied to.
    pub version: String,
    /// Changes when the editor, engine source or kit changes.
    pub identity: String,
    /// Compiler recorded by the kit (none for a source build).
    pub rustc: Option<String>,
}

fn source_identity(src: &Path, version: &str) -> String {
    let mut bytes = Vec::new();
    for name in ["Cargo.toml", "Cargo.lock", "blockloom-engine/Cargo.toml"] {
        if let Ok(data) = std::fs::read(src.join(name)) {
            bytes.extend_from_slice(name.as_bytes());
            bytes.extend_from_slice(&data);
        }
    }
    format!("source:{version}:{}", short_hash(&bytes))
}

/// The engine to build against: a source tree when there is one, else the
/// install's kit, read in place, with its link folder in the data folder.
/// An unavailable or incompatible kit is reported with its kind so a
/// frontend can show why Build cannot run.
pub fn engine_status() -> Result<Engine, EngineIssue> {
    if let Some(src) = engine_source() {
        let target = std::env::var_os("BLOCKLOOM_ENGINE_TARGET")
            .map(PathBuf::from)
            .unwrap_or_else(|| src.join("target"));
        let version = env!("CARGO_PKG_VERSION").to_string();
        let identity = source_identity(&src, &version);
        return Ok(Engine {
            build: target.join("project-runtime"),
            path: src.clone(),
            src,
            target,
            kit: None,
            kind: "source",
            identity,
            version,
            rustc: None,
        });
    }
    engine_from_kit(installed_kit()?)
}

fn installed_kit() -> Result<PathBuf, EngineIssue> {
    engine_dir_with(Path::new(engine_kit::KIT_FILE)).ok_or_else(|| EngineIssue {
        kind: "missing",
        message: "No engine kit was found beside the editor: reinstall Blockloom or set BLOCKLOOM_ENGINE_SOURCE to a Blockloom source checkout.".into(),
    })
}

// A prelinked desktop player can validate resources without any Android sources.
pub(crate) fn check_android_sources() -> Result<(), String> {
    if engine_source().is_none() {
        let kit = installed_kit().map_err(|issue| issue.message)?;
        android_kit_config(&kit)?;
    }
    Ok(())
}

fn android_kit_config(kit: &Path) -> Result<String, String> {
    let vendor = kit.join("vendor");
    let populated = std::fs::read_dir(&vendor).is_ok_and(|mut entries| {
        entries.any(|entry| entry.is_ok_and(|e| e.path().join("Cargo.toml").is_file()))
    });
    if !populated
        || [
            "src/Cargo.toml",
            "src/Cargo.lock",
            "src/blockloom-engine/Cargo.toml",
        ]
        .iter()
        .any(|file| !kit.join(file).is_file())
    {
        return Err("The engine kit lacks Android sources or dependencies: reinstall the full editor or set BLOCKLOOM_ENGINE_SOURCE to its matching checkout".into());
    }
    let config = std::fs::read_to_string(kit.join(".cargo/config.toml")).map_err(|e| {
        format!("Missing Android build dependencies ({e}): reinstall the engine kit")
    })?;
    vendor_config(&config, &vendor)
}

fn engine_from_kit(kit: PathBuf) -> Result<Engine, EngineIssue> {
    let path = kit.join(engine_kit::KIT_FILE);
    let bytes = std::fs::read(&path).map_err(|e| EngineIssue {
        kind: "incompatible",
        message: format!(
            "The engine kit at {} can't be read ({e}): reinstall Blockloom or set BLOCKLOOM_ENGINE_SOURCE.",
            path.display()
        ),
    })?;
    let kit_data: engine_kit::Kit = serde_json::from_slice(&bytes).map_err(|e| EngineIssue {
        kind: "incompatible",
        message: format!(
            "The engine kit at {} is damaged ({e}): reinstall Blockloom or set BLOCKLOOM_ENGINE_SOURCE.",
            path.display()
        ),
    })?;
    let version = env!("CARGO_PKG_VERSION").to_string();
    if kit_data.engine_build != version {
        return Err(EngineIssue {
            kind: "incompatible",
            message: format!(
                "The engine kit was built for Blockloom {}, but this editor is {version}: reinstall Blockloom or set BLOCKLOOM_ENGINE_SOURCE.",
                kit_data.engine_build
            ),
        });
    }
    for ext in kit_data.externs.values().flatten() {
        let file = ext.file.replace("{kit}", &kit.to_string_lossy());
        if !Path::new(&file).is_file() {
            return Err(EngineIssue {
                kind: "incompatible",
                message: format!(
                    "The engine kit is missing {}: reinstall Blockloom or set BLOCKLOOM_ENGINE_SOURCE.",
                    file
                ),
            });
        }
    }
    engine_kit::check_rustc(&kit, &kit_data).map_err(|reason| EngineIssue {
        kind: "incompatible",
        message: format!("{reason}: reinstall Blockloom or set BLOCKLOOM_ENGINE_SOURCE."),
    })?;
    let digest = short_hash(&bytes);
    let name = format!("{version}-{digest}");
    let identity = format!("kit:{version}:{digest}");
    Ok(Engine {
        src: kit.join("src"),
        build: blockloom_core::project::data_dir()
            .join("engine-build")
            .join(name),
        target: kit.join("target"),
        path: kit.clone(),
        kit: Some(kit),
        kind: "kit",
        version,
        identity,
        rustc: Some(kit_data.rustc),
    })
}

pub fn engine() -> Result<Engine, String> {
    engine_status().map_err(|issue| issue.message)
}

fn short_hash(bytes: &[u8]) -> String {
    blockloom_plugin_host::package::sha256_hex(bytes)[..12].to_string()
}

/// `engine/` beside the editor (or one level up, as `tools/rust` is found).
fn engine_dir_with(file: &Path) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("BLOCKLOOM_ENGINE_KIT").map(PathBuf::from) {
        return dir.join(file).exists().then_some(dir);
    }
    blockloom_core::process::editor_directory()?
        .ancestors()
        .take(2)
        .map(|dir| dir.join("engine"))
        .find(|dir| dir.join(file).exists())
}

pub(crate) fn copy_keeping_times(from: &Path, to: &Path) -> Result<(), String> {
    let fail = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(to).map_err(|e| fail(to, e))?;
    for entry in std::fs::read_dir(from).map_err(|e| fail(from, e))? {
        let entry = entry.map_err(|e| fail(from, e))?;
        let source = entry.path();
        let dest = to.join(entry.file_name());
        let kind = entry.file_type().map_err(|e| fail(&source, e))?;
        if kind.is_dir() {
            copy_keeping_times(&source, &dest)?;
        } else if kind.is_file() {
            std::fs::copy(&source, &dest).map_err(|e| fail(&source, e))?;
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .map_err(|e| fail(&source, e))?;
            std::fs::File::options()
                .write(true)
                .open(&dest)
                .and_then(|f| f.set_modified(modified))
                .map_err(|e| fail(&dest, e))?;
        }
    }
    Ok(())
}

/// Writes an engine kit into `out` from the source tree `source`: the
/// tracked sources, every crate they use vendored, and the engine's compiled
/// crates with the flags that link them (`engine_kit::capture`). With a
/// `platform` it is that export platform's engine: only the compiled crates.
pub fn make_kit(source: &Path, out: &Path, platform: Option<&Platform>) -> Result<Value, String> {
    let source = dunce::simplified(source);
    let out = dunce::simplified(out);
    let src = out.join("src");
    std::fs::create_dir_all(&src).map_err(|e| e.to_string())?;
    let listed = Command::new("git")
        .arg("-C")
        .arg(source)
        .args(["ls-files", "-z"])
        .output()
        .map_err(|e| format!("Couldn't run git: {e}"))?;
    if !listed.status.success() {
        return Err(format!("{} is not a git checkout", source.display()));
    }
    let mut files = 0;
    for name in listed.stdout.split(|b| *b == 0).filter(|n| !n.is_empty()) {
        let name = String::from_utf8_lossy(name);
        let from = source.join(&*name);
        if !from.is_file() {
            continue;
        }
        let to = src.join(&*name);
        std::fs::create_dir_all(to.parent().unwrap_or(&src)).map_err(|e| e.to_string())?;
        std::fs::copy(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
        files += 1;
    }
    // Patched copies of upstream crates, made by prepare-patched-deps.
    let patched = source.join(".patched-deps");
    if patched.is_dir() {
        copy_keeping_times(&patched, &src.join(".patched-deps"))?;
    }
    // Only the browser player is a `cdylib`. Natively it is a second full link
    // that nothing loads, and one Windows' 65,535 exports can't hold.
    let runtime = src.join("blockloom-runtime/Cargo.toml");
    let manifest =
        std::fs::read_to_string(&runtime).map_err(|e| format!("{}: {e}", runtime.display()))?;
    std::fs::write(
        &runtime,
        manifest.replace(r#"["cdylib", "rlib"]"#, r#"["rlib"]"#),
    )
    .map_err(|e| format!("{}: {e}", runtime.display()))?;
    let mut cargo = blockloom_core::process::background_command(
        std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()),
    );
    let vendored = cargo
        .current_dir(&src)
        .args(["vendor", "--versioned-dirs"])
        .arg(out.join("vendor"))
        .output()
        .map_err(|e| format!("Couldn't run cargo vendor: {e}"))?;
    if !vendored.status.success() {
        return Err(String::from_utf8_lossy(&vendored.stderr).into_owned());
    }
    repair_vendored_libs(&src, &out.join("vendor"))?;
    let config = vendor_config(
        &String::from_utf8_lossy(&vendored.stdout),
        Path::new("vendor"),
    )?;
    let dot_cargo = out.join(".cargo");
    std::fs::create_dir_all(&dot_cargo).map_err(|e| e.to_string())?;
    std::fs::write(dot_cargo.join("config.toml"), config).map_err(|e| e.to_string())?;
    let kit = engine_kit::capture(out, platform)?;
    std::fs::write(
        out.join(engine_kit::KIT_FILE),
        serde_json::to_vec_pretty(&kit).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if platform.is_some() {
        // The editor's own kit has these.
        for name in ["src", "vendor", ".cargo"] {
            std::fs::remove_dir_all(out.join(name)).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    // The kit has to link as an install will use it, from its own files.
    let check = out.join("link-check");
    let linked = engine_kit::link(out, &check, &[], platform).map(|binary| binary.exists());
    let _ = std::fs::remove_dir_all(&check);
    let linked = linked?;
    // An installed player is for the editor's own desktop.
    let player = match platform {
        Some(_) => Value::Null,
        None => stock::package_voxel(out)?,
    };
    Ok(serde_json::json!({
        "player": player,
        "kit": out.to_string_lossy(),
        "files": files,
        "rustc": kit.rustc,
        "linked": linked,
    }))
}

// Cargo prints forward slashes on Windows. Rewrite just the TOML field when moving a kit.
fn vendor_config(config: &str, path: &Path) -> Result<String, String> {
    let mut config: toml::Table = toml::from_str(config)
        .map_err(|e| format!("Invalid engine dependency settings ({e}): rebuild the engine kit"))?;
    let directory = config
        .get_mut("source")
        .and_then(|s| s.get_mut("vendored-sources"))
        .and_then(|s| s.get_mut("directory"))
        .ok_or("Missing vendor directory in Cargo settings: rebuild the engine kit")?;
    *directory = toml::Value::String(path.to_string_lossy().into_owned());
    toml::to_string(&config).map_err(|e| e.to_string())
}

/// `cargo vendor` keeps only a git crate's own folder, so one whose library
/// lives elsewhere in its repository (`path = "../../src/lib.rs"`, as Rapier's
/// do) arrives with no library. Copies that source in and names it again.
fn repair_vendored_libs(src: &Path, vendor: &Path) -> Result<(), String> {
    let output = blockloom_core::process::background_command(
        std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()),
    )
    .current_dir(src)
    .args(["metadata", "--format-version", "1"])
    .output()
    .map_err(|e| format!("Couldn't run cargo metadata: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let metadata: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    let packages = metadata["packages"].as_array().cloned().unwrap_or_default();
    for package in packages {
        let git = package["source"]
            .as_str()
            .is_some_and(|s| s.starts_with("git+"));
        let (Some(name), Some(version), Some(manifest)) = (
            package["name"].as_str(),
            package["version"].as_str(),
            package["manifest_path"].as_str(),
        ) else {
            continue;
        };
        let home = Path::new(manifest).parent().unwrap_or(Path::new(manifest));
        let dest = vendor.join(format!("{name}-{version}"));
        if !git || !dest.is_dir() {
            continue;
        }
        let targets = package["targets"].as_array().cloned().unwrap_or_default();
        for target in targets {
            let kinds: Vec<&str> = target["kind"]
                .as_array()
                .map(|k| k.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let is_lib = kinds.iter().any(|k| {
                matches!(
                    *k,
                    "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro"
                )
            });
            let Some(lib_src) = target["src_path"].as_str().map(lexical) else {
                continue;
            };
            let lib_src = lib_src.as_path();
            if !is_lib || lib_src.starts_with(home) {
                continue;
            }
            // The repository folder both share, and the first folder under it.
            let common: PathBuf = home
                .components()
                .zip(lib_src.components())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a)
                .collect();
            let rest = lib_src.strip_prefix(&common).map_err(|e| e.to_string())?;
            let Some(top) = rest.components().next() else {
                continue;
            };
            copy_keeping_times(&common.join(top), &dest.join(top))?;
            let lib_name = target["name"].as_str().unwrap_or(name).replace('-', "_");
            let mut table = format!(
                "\n[lib]\nname = \"{lib_name}\"\npath = {:?}\n",
                rest.to_string_lossy().replace('\\', "/")
            );
            if kinds != ["lib"] {
                table.push_str(&format!("crate-type = {kinds:?}\n"));
            }
            if let Some(features) = target["required-features"].as_array() {
                let features: Vec<&str> = features.iter().filter_map(Value::as_str).collect();
                table.push_str(&format!("required-features = {features:?}\n"));
            }
            let toml = dest.join("Cargo.toml");
            let mut text = std::fs::read_to_string(&toml).map_err(|e| e.to_string())?;
            text = text.replace("autolib = false\n", "");
            text.push_str(&table);
            std::fs::write(&toml, text).map_err(|e| e.to_string())?;
            // The manifest no longer matches its recorded hash; unlisted files go unchecked.
            let sums = dest.join(".cargo-checksum.json");
            if let Ok(bytes) = std::fs::read(&sums) {
                let mut json: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                if let Some(files) = json["files"].as_object_mut() {
                    files.remove("Cargo.toml");
                }
                std::fs::write(&sums, serde_json::to_vec(&json).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

/// `a/b/../c` as `a/c`, without touching the disk.
fn lexical(path: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for part in Path::new(path).components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// An engine crate is compiled into the runtime with the editor's own access,
/// so one that came from elsewhere must be trusted at this exact content
/// first. A `path:` package is the author's own folder and needs none.
pub fn needs_trust(engine_crate: &EngineCrate, ledger: &TrustLedger) -> bool {
    !engine_crate.local && !ledger.is_trusted(&engine_crate.plugin, &engine_crate.hash)
}

const STAMP_FORMAT: u32 = 2;

/// What the runtime was last built from: the editor/engine identity and each
/// plugin's content hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RuntimeStamp {
    format: u32,
    engine: String,
    plugins: BTreeMap<String, String>,
}

/// What the runtime was last built from, for a frontend or test.
fn stamp_path(project: &Path) -> PathBuf {
    crate_dir(project).join("bin/plugins.json")
}

fn stamp_of(crates: &[EngineCrate], engine: &str) -> RuntimeStamp {
    RuntimeStamp {
        format: STAMP_FORMAT,
        engine: engine.to_string(),
        plugins: crates
            .iter()
            .map(|c| (c.plugin.clone(), c.hash.clone()))
            .collect(),
    }
}

/// Whether the built runtime is missing, or was built from other packages
/// or another editor/engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Built {
    Missing,
    Stale,
    Current,
}

pub fn built(project: &Path, crates: &[EngineCrate]) -> Built {
    if !binary(project).exists() {
        return Built::Missing;
    }
    let engine = match engine_status() {
        Ok(engine) => engine.identity,
        Err(_) => "unavailable".to_string(),
    };
    let expected = stamp_of(crates, &engine);
    let stamp = std::fs::read(stamp_path(project))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<RuntimeStamp>(&bytes).ok());
    if stamp.as_ref() == Some(&expected) {
        Built::Current
    } else {
        Built::Stale
    }
}

/// Where a project's runtime binary and its stamp land.
pub fn crate_dir(project: &Path) -> PathBuf {
    project.join(".blockloom/runtime")
}

pub fn binary(project: &Path) -> PathBuf {
    crate_dir(project)
        .join("bin")
        .join(blockloom_protocol::RUNTIME_BINARY)
}

/// The generated crate: a `main` that adds each plugin's module and runs
/// the world, and a manifest carrying the engine's patches and profiles.
pub fn generate(dir: &Path, engine: &Path, crates: &[EngineCrate]) -> Result<PathBuf, String> {
    let dir = dir.to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // The engine's paths are written relative to the build crate, so a kit
    // still builds after it is copied somewhere else.
    let quote = |path: &Path| format!("{:?}", relative(&dir, path).to_string_lossy());
    let mut manifest = format!(
        "# Generated by Blockloom for this project's engine plugins. Do not edit.\n\
         [package]\nname = \"blockloom-project-runtime\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n\
         [lib]\nname = \"blockloom_project_runtime\"\npath = \"lib.rs\"\n\n\
         [[bin]]\nname = \"blockloom-runtime\"\npath = \"main.rs\"\n\n\
         [features]\ndefault = [\"desktop\"]\ndesktop = [\"blockloom-engine/desktop\"]\n\
         portable = [\"blockloom-engine/portable\"]\n\n\
         [dependencies]\nblockloom-engine = {{ path = {}, default-features = false }}\n",
        quote(&engine.join("blockloom-engine"))
    );
    for engine_crate in crates {
        manifest.push_str(&format!(
            "{} = {{ path = {} }}\n",
            engine_crate.package(),
            quote(&engine_crate.dir)
        ));
    }
    manifest.push_str("\n[workspace]\n\n");
    manifest.push_str(&with_sibling_patches(
        &engine_tables_from(engine, &relative(&dir, engine))?,
        crates,
        quote,
    ));
    let main = main_source(crates);
    blockloom_core::files::write_atomic(&dir.join("Cargo.toml"), manifest.as_bytes())
        .map_err(|e| e.to_string())?;
    blockloom_core::files::write_atomic(&dir.join("main.rs"), main.as_bytes())
        .map_err(|e| e.to_string())?;
    blockloom_core::files::write_atomic(&dir.join("lib.rs"), lib_source(crates).as_bytes())
        .map_err(|e| e.to_string())?;
    // The engine's own toolchain and lock, so the shared target's artifacts fit.
    if let Ok(toolchain) = std::fs::read(engine.join("rust-toolchain.toml")) {
        let _ = blockloom_core::files::replace_file(&dir.join("rust-toolchain.toml"), &toolchain);
    }
    if let Ok(lock) = std::fs::read(engine.join("Cargo.lock")) {
        let _ = blockloom_core::files::replace_file(&dir.join("Cargo.lock"), &lock);
    }
    Ok(dir)
}

/// The patch tables with every plugin's crate in them, so a plugin can name
/// another's crate by version and get the one this project installed.
fn with_sibling_patches(
    tables: &str,
    crates: &[EngineCrate],
    quote: impl Fn(&Path) -> String,
) -> String {
    if crates.len() < 2 {
        return tables.to_string();
    }
    const PATCH: &str = "[patch.crates-io]\n";
    let siblings: String = crates
        .iter()
        .map(|c| format!("{} = {{ path = {} }}\n", c.package(), quote(&c.dir)))
        .collect();
    match tables.split_once(PATCH) {
        Some((before, after)) => format!("{before}{PATCH}{siblings}{after}"),
        None => format!("{tables}\n{PATCH}{siblings}"),
    }
}

/// The library a web or Android player is built from: the same modules,
/// added from the page (`register_engine_modules`) or the Android entry.
pub fn lib_source(crates: &[EngineCrate]) -> String {
    let mut lib = String::from(
        "// Generated by Blockloom for this project's engine plugins. Do not edit.\n\
         pub fn add_modules() {\n",
    );
    for engine_crate in crates {
        lib.push_str(&format!(
            "    blockloom_engine::add_engine_module({}::blockloom_module());\n",
            engine_crate.lib
        ));
    }
    lib.push_str(
        "}\n\n\
         #[cfg(target_arch = \"wasm32\")]\n\
         #[blockloom_engine::wasm_bindgen::prelude::wasm_bindgen(wasm_bindgen = blockloom_engine::wasm_bindgen)]\n\
         pub fn register_engine_modules() {\n    add_modules();\n}\n\n\
         #[cfg(target_os = \"android\")]\n\
         #[unsafe(no_mangle)]\n\
         fn android_main(app: blockloom_engine::AndroidApp) {\n    add_modules();\n    blockloom_engine::android_entry(app);\n}\n",
    );
    lib
}

/// The runtime's `main`: adds each plugin's module and runs the world.
pub fn main_source(crates: &[EngineCrate]) -> String {
    let mut main = String::from(
        "// Generated by Blockloom for this project's engine plugins. Do not edit.\n\
         fn main() {\n    blockloom_engine::run(|| {\n",
    );
    for engine_crate in crates {
        main.push_str(&format!(
            "        blockloom_engine::add_engine_module({}::blockloom_module());\n",
            engine_crate.lib
        ));
    }
    main.push_str("    });\n}\n");
    main
}

/// `to` as seen from `from`: relative when the two share a root, else `to`.
fn relative(from: &Path, to: &Path) -> PathBuf {
    let from = dunce::canonicalize(from).unwrap_or_else(|_| from.to_path_buf());
    let to = dunce::canonicalize(to).unwrap_or_else(|_| to.to_path_buf());
    let common = from
        .components()
        .zip(to.components())
        .take_while(|(a, b)| a == b)
        .count();
    // Only the filesystem root in common: nothing is gained by walking up.
    if common <= 1 {
        return to;
    }
    let mut out = PathBuf::new();
    for _ in from.components().skip(common) {
        out.push("..");
    }
    for part in to.components().skip(common) {
        out.push(part);
    }
    out
}

/// The engine workspace's profile and patch tables, paths made absolute.
fn engine_tables(engine: &Path) -> Result<String, String> {
    engine_tables_from(engine, engine)
}

/// The same tables with their paths under `root` (absolute, or relative to
/// the manifest they land in).
fn engine_tables_from(engine: &Path, root: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(engine.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let start = text
        .lines()
        .position(|line| line.starts_with("[profile.") || line.starts_with("[patch"))
        .unwrap_or(usize::MAX);
    // Insert the prefix inside a TOML basic string, including Windows separators.
    let quoted = serde_json::to_string(&root.to_string_lossy()).map_err(|e| e.to_string())?;
    let root = &quoted[1..quoted.len() - 1];
    Ok(text
        .lines()
        .skip(start)
        .map(|line| line.replace("path = \"", &format!("path = \"{root}/")))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// A Cargo config for a plugin author's own crate, so `cargo test` in it
/// finds `blockloom-engine` (and the engine's patched and vendored crates)
/// on this machine.
pub fn author_config(engine: &Engine) -> Result<String, String> {
    let tables = engine_tables(&engine.src)?;
    let mut out = String::from(
        "# Points this crate at this machine's Blockloom engine. Local, not packaged.\n",
    );
    let mut keep = false;
    for line in tables.lines() {
        if line.starts_with('[') {
            keep = line.starts_with("[patch");
        }
        if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    if engine.kit.is_some() {
        // The kit's vendored crates, named absolutely from here.
        let root = engine.src.parent().unwrap_or(&engine.src);
        let kit = std::fs::read_to_string(root.join(".cargo/config.toml"))
            .map_err(|e| format!("Missing engine dependencies ({e}): reinstall the engine kit"))?;
        out.push('\n');
        out.push_str(&vendor_config(&kit, &root.join("vendor"))?);
        out.push_str("\n[net]\noffline = true\n");
    }
    Ok(out)
}

/// A compiled runtime not yet published into a project, and the engine
/// identity it was built against.
#[derive(Debug, Clone)]
pub struct PreparedRuntime {
    pub binary: PathBuf,
    pub identity: String,
}

/// Compiles the project runtime without touching the project folder, so a
/// longer build can be checked against the project's current state before it
/// is published.
pub fn prepare(crates: &[EngineCrate]) -> Result<PreparedRuntime, String> {
    if let Some(player) = stock::find(crates)? {
        build_control::step("Verifying the installed player")?;
        return player.verify();
    }
    let engine = engine()?;
    build_control::step("Compiling the project runtime")?;
    let binary = compile(&engine, crates)?;
    Ok(PreparedRuntime {
        binary,
        identity: engine.identity,
    })
}

pub(crate) fn runtime_identity(crates: &[EngineCrate]) -> Result<String, String> {
    match stock::find(crates)? {
        Some(player) => Ok(player.identity),
        None => engine().map(|engine| engine.identity),
    }
}

/// Copies a compiled runtime into `.blockloom/runtime/bin/` and stamps what
/// it was built from.
pub fn publish(
    project: &Path,
    crates: &[EngineCrate],
    prepared: &PreparedRuntime,
) -> Result<PathBuf, String> {
    if let Some(player) = stock::find(crates)? {
        if player.identity != prepared.identity || player.path != prepared.binary {
            return Err(
                "The installed player changed: reopen the project to use its new player".into(),
            );
        }
        return Ok(player.verify()?.binary);
    }
    build_control::step("Publishing the project runtime")?;
    let out = binary(project);
    std::fs::create_dir_all(out.parent().unwrap_or(project)).map_err(|e| e.to_string())?;
    // Copied rather than linked: the shared target is rebuilt by others.
    std::fs::copy(&prepared.binary, &out)
        .map_err(|e| format!("{}: {e}", prepared.binary.display()))?;
    let stamp = serde_json::to_vec_pretty(&stamp_of(crates, &prepared.identity))
        .map_err(|e| e.to_string())?;
    blockloom_core::files::replace_file(&stamp_path(project), &stamp).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Where another platform's player of the project runtime lands, under
/// `bin/<triple>/`: a program, the wasm and its glue, or the `.so`.
pub fn target_player(project: &Path, triple: &str) -> PathBuf {
    let dir = crate_dir(project).join("bin").join(triple);
    if triple == blockloom_plugin_api::manifest::WEB_TARGET {
        dir.join(blockloom_core::web_build::PLAYER_WASM)
    } else if export::published(triple).is_some() {
        dir.join(export::player_name(triple))
    } else {
        dir.join("libblockloom_runtime.so")
    }
}

fn target_stamp(project: &Path, triple: &str) -> PathBuf {
    crate_dir(project)
        .join("bin")
        .join(triple)
        .join("plugins.json")
}

/// The engine an export platform links engine plugins with here, or what to
/// do to get one.
pub fn platform_engine(triple: &str) -> Result<(Platform, PathBuf), String> {
    let label = blockloom_core::build::target(triple).map_or(triple, |target| target.label);
    let platform = export::find(triple).ok_or_else(|| {
        format!(
            "{label} isn't set up on this computer: add it under Export platforms in Blockloom Hub"
        )
    })??;
    let engine = platform.engine().ok_or_else(|| {
        if triple.ends_with("apple-darwin") {
            // Linking the engine needs Apple's SDK, which only a Mac may use.
            format!("This project has engine plugins, and those build for {label} only on a Mac")
        } else {
            format!(
                "This project has engine plugins, which need the engine for {label}: add the platform's engine under Export platforms in Blockloom Hub"
            )
        }
    })?;
    Ok((platform, engine))
}

/// Links the project runtime for another desktop with that platform's
/// engine, reusing the last one while its packages are the same.
pub fn build_for_desktop(
    project: &Path,
    crates: &[EngineCrate],
    triple: &str,
) -> Result<PathBuf, String> {
    let (platform, kit) = platform_engine(triple)?;
    let bytes = std::fs::read(kit.join(engine_kit::KIT_FILE)).map_err(|e| e.to_string())?;
    let version = env!("CARGO_PKG_VERSION");
    let found = engine_kit::read(&kit)?;
    if found.engine_build != version || found.target.as_deref() != Some(triple) {
        return Err(format!(
            "The engine for this platform was built for Blockloom {}, but this editor is {version}: add it again under Export platforms in Blockloom Hub",
            found.engine_build
        ));
    }
    let digest = short_hash(&bytes);
    let identity = format!("kit:{version}:{digest}");
    let out = target_player(project, triple);
    let stamp =
        serde_json::to_vec_pretty(&stamp_of(crates, &identity)).map_err(|e| e.to_string())?;
    if out.is_file()
        && std::fs::read(target_stamp(project, triple)).ok().as_deref() == Some(&stamp[..])
    {
        return Ok(out);
    }
    let build = blockloom_core::project::data_dir()
        .join("engine-build")
        .join(format!("{version}-{digest}"));
    let built = engine_kit::link(&kit, &build, crates, Some(&platform))?;
    std::fs::create_dir_all(out.parent().unwrap_or(project)).map_err(|e| e.to_string())?;
    std::fs::copy(&built, &out).map_err(|e| format!("{}: {e}", built.display()))?;
    blockloom_core::files::replace_file(&target_stamp(project, triple), &stamp)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// Builds the project runtime as a web or Android player (portable feature
/// set, one `cdylib`), reusing the last one while its packages are the same.
/// Android can also cross-compile the sources in an installed kit.
/// `env` is the NDK's for Android.
pub fn build_for(
    project: &Path,
    crates: &[EngineCrate],
    triple: &str,
    env: &[(String, String)],
    multiplayer: bool,
) -> Result<PathBuf, String> {
    let out = target_player(project, triple);
    let engine = engine()?;
    let android = blockloom_core::android::is_android(triple);
    if engine.kit.is_some() && !android {
        return Err(format!(
            "Engine plugins build for {triple} only from the Blockloom source tree (set BLOCKLOOM_ENGINE_SOURCE)"
        ));
    }
    let features = if multiplayer && android {
        "portable,blockloom-engine/multiplayer"
    } else {
        "portable"
    };
    let stamp = serde_json::to_vec_pretty(&(
        stamp_of(crates, &engine.identity),
        features,
        env,
        blockloom_core::android::NATIVE_LINK_ARGS,
    ))
    .map_err(|e| e.to_string())?;
    if out.is_file()
        && std::fs::read(target_stamp(project, triple)).ok().as_deref() == Some(&stamp[..])
        && (!android || blockloom_core::android::runtime_sources_current(&engine.src, &out))
    {
        return Ok(out);
    }
    let web = triple == blockloom_plugin_api::manifest::WEB_TARGET;
    std::fs::create_dir_all(&engine.build).map_err(|e| e.to_string())?;
    let lock = std::fs::File::create(engine.build.join(".lock")).map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let dir = generate(&engine.build, &engine.src, crates)?;
    // Web artifacts keep their own target, as `just web-player` does.
    let target = if let Some(kit) = &engine.kit {
        let config = android_kit_config(kit)?;
        let dot = dir.join(".cargo");
        std::fs::create_dir_all(&dot).map_err(|e| e.to_string())?;
        blockloom_core::files::write_atomic(&dot.join("config.toml"), config.as_bytes())
            .map_err(|e| e.to_string())?;
        engine.build.join("android-target")
    } else if web {
        engine.target.join("web-build")
    } else {
        engine.target.clone()
    };
    let mut cargo = if let Some(rustc) =
        blockloom_core::script::bundled_rustc().filter(|_| engine.kit.is_some())
    {
        let mut cmd =
            Command::new(rustc.with_file_name(if cfg!(windows) { "cargo.exe" } else { "cargo" }));
        cmd.env("RUSTC", rustc);
        cmd
    } else {
        Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
    };
    cargo
        .current_dir(&dir)
        .args(["rustc", "--lib", "--crate-type", "cdylib", "--release"])
        .arg("--manifest-path")
        .arg(dir.join("Cargo.toml"))
        .args([
            "--target",
            triple,
            "--no-default-features",
            "--features",
            features,
        ])
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_INCREMENTAL", "0");
    if engine.kit.is_some() {
        cargo.arg("--offline");
    }
    if !web {
        cargo
            .args(["--", "-Cstrip=none"])
            .args(blockloom_core::android::NATIVE_LINK_ARGS);
    }
    for (key, value) in env {
        cargo.env(key, value);
    }
    let output = blockloom_core::build_control::output(&mut cargo)
        .map_err(|e| format!("Couldn't run cargo: {e}"))?;
    if !output.status.success() {
        let log = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<_> = log.lines().rev().take(40).collect();
        return Err(tail.into_iter().rev().collect::<Vec<_>>().join("\n"));
    }
    let built = target.join(triple).join("release").join(if web {
        "blockloom_project_runtime.wasm"
    } else {
        "libblockloom_project_runtime.so"
    });
    let folder = out.parent().unwrap_or(project).to_path_buf();
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    if web {
        // The page loads `blockloom_runtime.js`, so the glue takes that name.
        let mut bindgen = Command::new("wasm-bindgen");
        bindgen
            .args([
                "--target",
                "web",
                "--no-typescript",
                "--remove-name-section",
            ])
            .args([
                "--remove-producers-section",
                "--out-name",
                "blockloom_runtime",
            ])
            .arg("--out-dir")
            .arg(&folder)
            .arg(&built);
        let output = blockloom_core::build_control::output(&mut bindgen)
            .map_err(|e| format!("Couldn't run wasm-bindgen (install wasm-bindgen-cli): {e}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
    } else {
        std::fs::copy(&built, &out).map_err(|e| format!("{}: {e}", built.display()))?;
    }
    blockloom_core::files::replace_file(&target_stamp(project, triple), &stamp)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// Links the kit, or generates the build crate and runs Cargo on it, one
/// build at a time per engine. Returns the binary.
fn compile(engine: &Engine, crates: &[EngineCrate]) -> Result<PathBuf, String> {
    if let Some(kit) = &engine.kit {
        build_control::step("Linking engine plugins against the engine kit")?;
        return engine_kit::link(kit, &engine.build, crates, None);
    }
    build_control::step("Compiling project runtime with Cargo")?;
    std::fs::create_dir_all(&engine.build).map_err(|e| e.to_string())?;
    let lock = std::fs::File::create(engine.build.join(".lock")).map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let dir = generate(&engine.build, &engine.src, crates)?;
    let release = !cfg!(debug_assertions);
    let mut cargo = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo
        .current_dir(&dir)
        .arg("build")
        .arg("--manifest-path")
        .arg(dir.join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", &engine.target)
        // Nobody iterates on the generated crate; incremental caches only fill the disk.
        .env("CARGO_INCREMENTAL", "0");
    if release {
        cargo.arg("--release");
    }
    let output =
        build_control::output(&mut cargo).map_err(|e| format!("Couldn't run cargo: {e}"))?;
    if !output.status.success() {
        let log = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<_> = log.lines().rev().take(40).collect();
        return Err(tail.into_iter().rev().collect::<Vec<_>>().join("\n"));
    }
    Ok(engine
        .target
        .join(if release { "release" } else { "debug" })
        .join(blockloom_protocol::RUNTIME_BINARY))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_requires_a_source_kit_even_with_a_desktop_player() {
        let root = tempfile::tempdir().unwrap();
        let kit = root.path().join("installed editor/engine");
        let write = |name: &str, text: &str| {
            let file = kit.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        write("stock/example/player.json", "{}");
        write(
            ".cargo/config.toml",
            "[source.vendored-sources]\ndirectory = 'vendor'",
        );
        assert!(
            android_kit_config(&kit)
                .unwrap_err()
                .contains("BLOCKLOOM_ENGINE_SOURCE")
        );
        write("src/Cargo.toml", "[workspace]");
        write("src/Cargo.lock", "");
        write("src/blockloom-engine/Cargo.toml", "[package]");
        std::fs::create_dir_all(kit.join("vendor")).unwrap();
        assert!(android_kit_config(&kit).is_err());
        write("vendor/example-1.0.0/Cargo.toml", "[package]");
        let config: toml::Table = toml::from_str(&android_kit_config(&kit).unwrap()).unwrap();
        assert_eq!(
            config["source"]["vendored-sources"]["directory"]
                .as_str()
                .unwrap(),
            kit.join("vendor").to_string_lossy()
        );
        write(".cargo/config.toml", "[source]");
        assert!(android_kit_config(&kit).is_err());
    }

    #[test]
    fn moving_a_windows_kit_relocates_cargo_sources_for_android() {
        let config = r#"[source.crates-io]
replace-with = "vendored-sources"
[source.vendored-sources]
directory = "D:/a/_temp/build/engine/vendor"
[source.other]
branch = "vendor"
git = "https://example.org/engine""#;
        let packed = vendor_config(config, Path::new("vendor")).unwrap();
        assert!(!packed.contains("_temp"));
        let directory = r"C:\My Games\Blockloom\engine\vendor";
        let installed = vendor_config(&packed, Path::new(directory)).unwrap();
        let parsed: toml::Value = toml::from_str(&installed).unwrap();
        let source = &parsed["source"];
        assert_eq!(
            source["vendored-sources"]["directory"].as_str(),
            Some(directory)
        );
        assert_eq!(source["other"]["branch"].as_str(), Some("vendor"));
        assert_eq!(
            source["crates-io"]["replace-with"].as_str(),
            Some("vendored-sources")
        );
        assert!(vendor_config("[source]", Path::new("vendor")).is_err());
    }

    fn patched_path(manifest: &str) -> String {
        let table: toml::Value = toml::from_str(manifest).unwrap();
        table["patch"]["crates-io"]["foo"]["path"]
            .as_str()
            .unwrap()
            .into()
    }

    #[test]
    fn engine_patches_escape_windows_separators_and_quotes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[patch.crates-io]\nfoo = { path = \"vendor/foo\" }\n",
        )
        .unwrap();
        for root in [r"..\src", r"C:\Games\Blockloom", r#"games/"example""#] {
            let manifest = engine_tables_from(dir.path(), Path::new(root)).unwrap();
            assert_eq!(patched_path(&manifest), format!("{root}/vendor/foo"));
        }
    }

    #[test]
    fn the_generated_main_adds_every_module() {
        let project = tempfile::tempdir().unwrap();
        let engine = tempfile::tempdir().unwrap();
        std::fs::write(
            engine.path().join("Cargo.toml"),
            "[workspace]\n\n[profile.release]\nlto = true\n\n[patch.crates-io]\nfoo = { path = \"vendor/foo\" }\n",
        )
        .unwrap();
        let crates = vec![EngineCrate {
            plugin: "com.example.tally".into(),
            dir: PathBuf::from("/plugins/tally/engine"),
            lib: "tally_engine".into(),
            hash: "h1".into(),
            local: false,
        }];
        let dir = generate(&project.path().join("build"), engine.path(), &crates).unwrap();
        let main = std::fs::read_to_string(dir.join("main.rs")).unwrap();
        assert!(main.contains("add_engine_module(tally_engine::blockloom_module())"));
        // The lib is what web and Android players load: each has its own entry.
        let lib = std::fs::read_to_string(dir.join("lib.rs")).unwrap();
        assert!(lib.contains("add_engine_module(tally_engine::blockloom_module())"));
        assert!(lib.contains("pub fn register_engine_modules()"));
        assert!(lib.contains("fn android_main(app: blockloom_engine::AndroidApp)"));
        let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("portable = [\"blockloom-engine/portable\"]"));
        assert!(manifest.contains("default-features = false"));
        assert!(manifest.contains("tally-engine = { path = \"/plugins/tally/engine\" }"));
        let root = engine.path().to_string_lossy();
        let near = relative(&dir, engine.path());
        let near = near.to_string_lossy();
        assert_eq!(patched_path(&manifest), format!("{near}/vendor/foo"));
        assert!(manifest.contains("[profile.release]\nlto = true"));
        let config = author_config(&Engine {
            src: engine.path().to_path_buf(),
            build: PathBuf::new(),
            target: PathBuf::new(),
            kit: None,
            kind: "source",
            path: engine.path().to_path_buf(),
            version: "test".into(),
            identity: "test".into(),
            rustc: None,
        })
        .unwrap();
        assert_eq!(patched_path(&config), format!("{root}/vendor/foo"));
        assert!(!config.contains("[profile"));
    }

    #[test]
    fn patch_paths_preserve_windows_separators() {
        let engine = tempfile::tempdir().unwrap();
        std::fs::write(
            engine.path().join("Cargo.toml"),
            r#"[patch.crates-io]
foo = { path = "vendor/foo" }
"#,
        )
        .unwrap();
        for root in [r"..\..\..", r"C:\new tools\runtime"] {
            let tables = engine_tables_from(engine.path(), Path::new(root)).unwrap();
            let parsed: toml::Table = toml::from_str(&tables).unwrap();
            assert_eq!(
                parsed["patch"]["crates-io"]["foo"]["path"]
                    .as_str()
                    .unwrap(),
                format!("{root}/vendor/foo")
            );
        }
    }

    #[test]
    fn a_plugin_can_name_another_plugins_crate() {
        let temp = tempfile::tempdir().unwrap();
        let engine = temp.path().join("engine");
        std::fs::create_dir_all(&engine).unwrap();
        std::fs::write(
            engine.join("Cargo.toml"),
            "[workspace]\n\n[patch.crates-io]\nfoo = { path = \"vendor/foo\" }\n",
        )
        .unwrap();
        let plugin = |lib: &str| EngineCrate {
            plugin: format!("com.example.{lib}"),
            dir: PathBuf::from(format!("/plugins/{lib}/engine")),
            lib: lib.into(),
            hash: "h1".into(),
            local: false,
        };
        let build = temp.path().join("build");
        let made = |crates: &[EngineCrate]| {
            let dir = generate(&build, &engine, crates).unwrap();
            std::fs::read_to_string(dir.join("Cargo.toml")).unwrap()
        };
        let both = made(&[plugin("a_game"), plugin("a_world")]);
        let (_, patches) = both.split_once("[patch.crates-io]").unwrap();
        assert!(patches.contains("a-world = { path = \"/plugins/a_world/engine\" }"));
        assert!(patches.contains("foo = "));
        assert!(
            !made(&[plugin("a_game")])
                .contains("\na-game = { path = \"/plugins/a_game/engine\" }\nfoo")
        );
    }

    #[test]
    fn a_stamp_says_whether_the_runtime_matches_its_packages() {
        let project = tempfile::tempdir().unwrap();
        let mut crates = vec![EngineCrate {
            plugin: "com.example.tally".into(),
            dir: PathBuf::new(),
            lib: "tally".into(),
            hash: "h1".into(),
            local: false,
        }];
        assert_eq!(built(project.path(), &crates), Built::Missing);
        std::fs::create_dir_all(binary(project.path()).parent().unwrap()).unwrap();
        std::fs::write(binary(project.path()), b"").unwrap();
        assert_eq!(built(project.path(), &crates), Built::Stale);
        let engine = engine_status().unwrap().identity;
        let stamp = serde_json::to_vec(&stamp_of(&crates, &engine)).unwrap();
        std::fs::write(stamp_path(project.path()), stamp).unwrap();
        assert_eq!(built(project.path(), &crates), Built::Current);
        // A newer editor or engine kit with the same plugins invalidates it.
        let other_engine = serde_json::to_vec(&stamp_of(&crates, "kit:other")).unwrap();
        std::fs::write(stamp_path(project.path()), other_engine).unwrap();
        assert_eq!(built(project.path(), &crates), Built::Stale);
        let old_format = serde_json::to_vec(&BTreeMap::from([(
            "com.example.tally".to_string(),
            "h1".to_string(),
        )]))
        .unwrap();
        std::fs::write(stamp_path(project.path()), old_format).unwrap();
        assert_eq!(built(project.path(), &crates), Built::Stale);
        crates[0].hash = "h2".into();
        assert_eq!(built(project.path(), &crates), Built::Stale);
        let stamp = serde_json::to_vec(&stamp_of(&crates, &engine)).unwrap();
        std::fs::write(stamp_path(project.path()), stamp).unwrap();
        assert_eq!(built(project.path(), &crates), Built::Current);
    }

    #[test]
    fn a_damaged_or_outdated_kit_is_reported_with_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        let kit = dir.path().join("engine");
        std::fs::create_dir_all(&kit).unwrap();
        std::fs::write(kit.join(engine_kit::KIT_FILE), "{ broken").unwrap();
        let issue = engine_from_kit(kit.clone()).unwrap_err();
        assert_eq!(issue.kind, "incompatible");
        assert!(issue.message.contains("reinstall Blockloom"));
        let old_kit = engine_kit::Kit {
            engine_build: "0.0.0".into(),
            target: None,
            rustc: "rustc 0.0.0".into(),
            profile: "release".into(),
            lib_args: vec![],
            bin_args: vec![],
            externs: BTreeMap::new(),
        };
        std::fs::write(
            kit.join(engine_kit::KIT_FILE),
            serde_json::to_vec(&old_kit).unwrap(),
        )
        .unwrap();
        let issue = engine_from_kit(kit).unwrap_err();
        assert_eq!(issue.kind, "incompatible");
        assert!(issue.message.contains("built for Blockloom 0.0.0"));
        assert!(issue.message.contains("reinstall Blockloom"));
    }

    #[test]
    fn only_a_package_from_elsewhere_needs_trust() {
        let mut ledger = TrustLedger::default();
        let mut engine_crate = EngineCrate {
            plugin: "com.example.tally".into(),
            dir: PathBuf::new(),
            lib: "tally".into(),
            hash: "h1".into(),
            local: true,
        };
        assert!(!needs_trust(&engine_crate, &ledger));
        engine_crate.local = false;
        assert!(needs_trust(&engine_crate, &ledger));
        ledger.grant("com.example.tally", "h1");
        assert!(!needs_trust(&engine_crate, &ledger));
        engine_crate.hash = "h2".into();
        assert!(needs_trust(&engine_crate, &ledger));
    }

    #[test]
    fn engine_paths_are_relative_inside_one_root() {
        assert_eq!(
            relative(
                Path::new("/kit/build"),
                Path::new("/kit/src/blockloom-engine")
            ),
            PathBuf::from("../src/blockloom-engine")
        );
        assert_eq!(
            relative(Path::new("/kit/build"), Path::new("/plugins/x")),
            PathBuf::from("/plugins/x")
        );
    }

    #[test]
    fn package_names_come_from_the_package_table() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Cargo.toml");
        std::fs::write(
            &path,
            "[lib]\nname = \"x\"\n[package]\nname = \"my-plugin\"\n",
        )
        .unwrap();
        assert_eq!(package_name(&path).as_deref(), Some("my-plugin"));
    }
}
