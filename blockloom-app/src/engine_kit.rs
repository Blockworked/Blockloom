//! The engine kit an install carries: the engine's sources and vendored
//! crates (for an author's own `cargo test`) and the compiled engine, every
//! rlib a project runtime links. Cargo's target can't move (its fingerprints
//! hold absolute paths), so a kit keeps only the artifacts plus the rustc
//! flags Cargo used for them, and a project's plugin crates and the final
//! link are plain rustc runs over those. The kit itself is never written.

use crate::project_runtime::{self, EngineCrate};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

pub const KIT_FILE: &str = "kit.json";
/// Stands for the kit's root in recorded flags.
const ROOT: &str = "{kit}";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Kit {
    pub engine_build: String,
    /// `rustc --version` of the compiler that built it; only that one links it.
    pub rustc: String,
    pub profile: String,
    /// Codegen and search flags for a plugin library, from the engine's own.
    pub lib_args: Vec<String>,
    /// The runtime binary's flags, minus its source and output.
    pub bin_args: Vec<String>,
    /// Crate name to each build of it the engine linked.
    pub externs: BTreeMap<String, Vec<Extern>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Extern {
    pub version: String,
    pub file: String,
}

pub fn read(root: &Path) -> Result<Kit, String> {
    let bytes = std::fs::read(root.join(KIT_FILE)).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", root.join(KIT_FILE).display()))
}

/// Builds a runtime with no plugins in `root` (sources in `src`, vendored
/// crates set up) and records what a later link needs. Prunes the target
/// down to the artifacts.
pub fn capture(root: &Path) -> Result<Kit, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    // MSBuild runs cmd.exe from Cargo's OUT_DIR. Use a regular drive path when possible.
    let native = dunce::simplified(&root);
    let src = native.join("src");
    let build = native.join("build");
    let target = native.join("target");
    let profile = profile_dir();
    let dir = project_runtime::generate(&build, &src, &[])?;
    // Only units that compile print their command, so these two always do.
    for name in ["blockloom-engine", "blockloom-project-runtime"] {
        let units = target.join(profile).join("build").join(name);
        if let Ok(entries) = std::fs::read_dir(units) {
            for entry in entries.flatten() {
                let _ = std::fs::remove_dir_all(entry.path().join("fingerprint"));
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(target.join(profile).join(".fingerprint")) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("blockloom-engine-")
                || name.starts_with("blockloom-project-runtime-")
            {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    let mut cargo = blockloom_core::process::background_command(
        std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()),
    );
    cargo
        .current_dir(&dir)
        .args(["build", "-v", "--offline", "--message-format=json"])
        .arg("--manifest-path")
        .arg(dir.join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", &target)
        // The log is read below, which colour codes would hide.
        .env("CARGO_TERM_COLOR", "never")
        .env("CARGO_INCREMENTAL", "0");
    if profile == "release" {
        cargo.arg("--release");
    }
    let output = cargo
        .output()
        .map_err(|e| format!("Couldn't run cargo: {e}"))?;
    let log = String::from_utf8_lossy(&output.stderr);
    let messages = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        return Err(cargo_failure(&messages, &log));
    }
    let versions = versions(&messages);
    let mut lib = None;
    let mut bin = None;
    let mut externs: BTreeMap<String, Vec<Extern>> = BTreeMap::new();
    for line in log.lines() {
        let Some(command) = line
            .trim_start()
            .strip_prefix("Running `")
            .and_then(|c| c.strip_suffix('`'))
        else {
            continue;
        };
        let words = split_words(command);
        let Some(name) = value_of(&words, "--crate-name") else {
            continue;
        };
        let kind = value_of(&words, "--crate-type").unwrap_or("lib");
        if name == "blockloom_engine" {
            lib = Some(words.clone());
        } else if name == "blockloom_runtime" && kind == "bin" {
            bin = Some(words.clone());
        }
        // Host-side builds (build scripts, proc macros' own deps) aren't linked.
        if kind == "proc-macro" || name.starts_with("build_script_") {
            continue;
        }
        let mut words = words.iter();
        while let Some(word) = words.next() {
            if word != "--extern" {
                continue;
            }
            let Some((crate_name, file)) = words.next().and_then(|w| w.split_once('=')) else {
                continue;
            };
            let file = link_artifact(file);
            let entry = Extern {
                version: versions.get(&file).cloned().unwrap_or_default(),
                file: hide_root(&file, &root),
            };
            let list = externs.entry(crate_name.to_string()).or_default();
            if !list.contains(&entry) {
                list.push(entry);
            }
        }
    }
    let lib = lib.ok_or("cargo didn't compile blockloom-engine")?;
    let bin = bin.ok_or("cargo didn't compile the runtime binary")?;
    if let Some(file) = lib_file(&versions, "blockloom_engine") {
        externs.insert(
            "blockloom_engine".into(),
            vec![Extern {
                version: env!("CARGO_PKG_VERSION").into(),
                file: hide_root(&file, &root),
            }],
        );
    }
    let kit = Kit {
        engine_build: env!("CARGO_PKG_VERSION").into(),
        rustc: rustc_version(Command::new("rustc").current_dir(&src))?,
        profile: profile.into(),
        lib_args: clean(&lib, false, &root),
        bin_args: clean(&bin, true, &root),
        externs,
    };
    prune(&target, profile)?;
    let _ = std::fs::remove_dir_all(&build);
    Ok(kit)
}

// Cargo 1.100 gives each crate its own directory. The engine's direct
// dependencies become transitive dependencies of plugins that import it.
fn plugin_args(kit: &Kit) -> Vec<String> {
    let mut args = kit.lib_args.clone();
    let mut paths: BTreeSet<_> = kit.lib_args.iter().map(String::as_str).collect();
    for pair in kit.bin_args.windows(2) {
        if pair[0] == "-L" && pair[1].starts_with("dependency=") && paths.insert(&pair[1]) {
            args.extend_from_slice(pair);
        }
    }
    args
}

/// Compiles each plugin crate against the kit and links the runtime, in
/// `build` (writable, one build at a time). Returns the binary.
pub fn link(root: &Path, build: &Path, crates: &[EngineCrate]) -> Result<PathBuf, String> {
    let kit = read(root)?;
    let root = dunce::canonicalize(root).map_err(|e| e.to_string())?;
    let build = dunce::simplified(build);
    let deps = build.join("deps");
    std::fs::create_dir_all(&deps).map_err(|e| e.to_string())?;
    let lock = std::fs::File::create(build.join(".lock")).map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let rustc = rustc_for(&root, &kit)?;
    let expand = |args: &[String]| -> Vec<String> {
        args.iter()
            .map(|a| a.replace(ROOT, &root.to_string_lossy()))
            .collect()
    };
    let lib_args = expand(&plugin_args(&kit));
    let mut plugins: Vec<(String, PathBuf)> = Vec::new();
    for (engine_crate, manifest) in in_build_order(crates)? {
        blockloom_core::build_control::step(&format!("Compiling {}", engine_crate.plugin))?;
        let tag = &engine_crate.hash[..engine_crate.hash.len().min(16)];
        let (mut command, _flags) = kit_compiler(&rustc, build, &lib_args)?;
        command
            .current_dir(&engine_crate.dir)
            .arg("--crate-name")
            .arg(&engine_crate.lib)
            .arg(format!("--edition={}", manifest.edition))
            .arg(&manifest.lib)
            .args(["--crate-type", "rlib", "--emit=link"])
            .arg(format!("-Cmetadata={tag}"))
            .arg(format!("-Cextra-filename=-{tag}"))
            .arg("--out-dir")
            .arg(&deps)
            .arg("-L")
            .arg(format!("dependency={}", deps.display()))
            .env("CARGO_MANIFEST_DIR", &engine_crate.dir)
            .env("CARGO_MANIFEST_PATH", engine_crate.dir.join("Cargo.toml"))
            .env("CARGO_PKG_NAME", &manifest.name)
            .env("CARGO_PKG_VERSION", &manifest.version)
            .env("CARGO_CRATE_NAME", &engine_crate.lib);
        for feature in &manifest.features {
            command.arg("--cfg").arg(format!("feature={feature:?}"));
        }
        for dep in &manifest.deps {
            let sibling = dep.package.replace('-', "_");
            if let Some((_, file)) = plugins.iter().find(|(lib, _)| *lib == sibling) {
                command
                    .arg("--extern")
                    .arg(format!("{}={}", dep.name, file.display()));
                continue;
            }
            let found = pick(&kit, dep).ok_or_else(|| {
                format!(
                    "{}: uses the crate {}, which this engine doesn't have (an engine plugin can only use the engine's own crates and those of the project's other engine plugins)",
                    engine_crate.plugin, dep.package
                )
            })?;
            command.arg("--extern").arg(format!(
                "{}={}",
                dep.name,
                found.replace(ROOT, &root.to_string_lossy())
            ));
        }
        run(&mut command, &engine_crate.plugin)?;
        plugins.push((
            engine_crate.lib.clone(),
            deps.join(format!("lib{}-{tag}.rlib", engine_crate.lib)),
        ));
    }
    blockloom_core::build_control::step("Linking the project runtime")?;
    let main = build.join("main.rs");
    blockloom_core::files::write_atomic(&main, project_runtime::main_source(crates).as_bytes())
        .map_err(|e| e.to_string())?;
    let binary = build.join(blockloom_protocol::RUNTIME_BINARY);
    let (mut command, _flags) = kit_compiler(&rustc, build, &expand(&kit.bin_args))?;
    command
        .current_dir(build)
        .args(["--crate-name", "blockloom_runtime", "--edition=2024"])
        .arg(&main)
        .args(["--crate-type", "bin", "--emit=link", "-o"])
        .arg(&binary)
        .arg("-L")
        .arg(format!("dependency={}", deps.display()))
        .env("CARGO_MANIFEST_DIR", build)
        .env("CARGO_PKG_NAME", "blockloom-project-runtime")
        .env("CARGO_PKG_VERSION", "0.0.0")
        .env("CARGO_CRATE_NAME", "blockloom_runtime");
    for (lib, file) in &plugins {
        command
            .arg("--extern")
            .arg(format!("{lib}={}", file.display()));
    }
    run(&mut command, "the runtime")?;
    Ok(binary)
}

// Cargo can pass hundreds of dependency paths, well beyond CreateProcess's limit.
fn kit_compiler(
    rustc: &Path,
    build: &Path,
    args: &[String],
) -> Result<(Command, tempfile::TempPath), String> {
    let mut command = blockloom_core::process::background_command(rustc);
    if cfg!(all(target_env = "msvc", target_arch = "x86_64"))
        && let Some(linker) = std::env::var_os("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER")
    {
        command
            .arg("-C")
            .arg(format!("linker={}", linker.to_string_lossy()));
    }
    if args.iter().any(|s| s.contains(['\r', '\n'])) {
        return Err(
            "Line break in compiler options: use an engine path without line breaks".into(),
        );
    }
    let mut flags = tempfile::NamedTempFile::new_in(build)
        .map_err(|e| format!("Cannot create the engine compiler options: {e}"))?;
    flags
        .write_all(args.join("\n").as_bytes())
        .map_err(|e| format!("Cannot write the engine compiler options: {e}"))?;
    let path = flags.into_temp_path();
    let absolute = std::path::absolute(&path).map_err(|e| e.to_string())?;
    let mut argument = std::ffi::OsString::from("@");
    argument.push(absolute);
    command.arg(argument);
    Ok((command, path))
}

/// Each plugin after the plugins whose crates it uses.
fn in_build_order(crates: &[EngineCrate]) -> Result<Vec<(&EngineCrate, Manifest)>, String> {
    let mut waiting = Vec::new();
    for engine_crate in crates {
        let manifest = Manifest::read(&engine_crate.dir)
            .map_err(|e| format!("{}: {e}", engine_crate.plugin))?;
        waiting.push((engine_crate, manifest));
    }
    let mut ordered = Vec::new();
    while !waiting.is_empty() {
        let ready = waiting.iter().position(|(_, manifest)| {
            !waiting.iter().any(|(other, _)| {
                let used = |dep: &Dep| dep.package.replace('-', "_") == other.lib;
                manifest.deps.iter().any(used)
            })
        });
        let Some(ready) = ready else {
            let names: Vec<_> = waiting.iter().map(|(c, _)| c.plugin.as_str()).collect();
            return Err(format!(
                "Engine plugins that need each other: remove one of {}",
                names.join(", ")
            ));
        };
        ordered.push(waiting.remove(ready));
    }
    Ok(ordered)
}

fn run(command: &mut Command, what: &str) -> Result<(), String> {
    let output = blockloom_core::build_control::output(command)
        .map_err(|e| format!("Couldn't run rustc: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "Compiling {what} failed:\n{}",
        tail(&String::from_utf8_lossy(&output.stderr))
    ))
}

/// Checks the kit's compiler here against the one that built it, cached so
/// status snapshots do not spawn rustc on every edit.
pub fn check_rustc(root: &Path, kit: &Kit) -> Result<(), String> {
    static CACHE: OnceLock<Mutex<HashMap<String, Result<(), String>>>> = OnceLock::new();
    let key = format!("{}|{}|{}", root.display(), kit.rustc, kit.engine_build);
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = cache.lock()
        && let Some(result) = map.get(&key)
    {
        return result.clone();
    }
    let result = rustc_for(root, kit).map(|_| ());
    if let Ok(mut map) = cache.lock() {
        map.insert(key, result.clone());
    }
    result
}

fn tail(log: &str) -> String {
    let lines: Vec<_> = log.lines().rev().take(40).collect();
    lines.into_iter().rev().collect::<Vec<_>>().join("\n")
}

// Cargo puts rustc's diagnostics on stdout alongside the artifact metadata.
fn cargo_failure(messages: &str, log: &str) -> String {
    let mut errors = Vec::new();
    for line in messages.lines() {
        let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let detail = &event["message"];
        if event["reason"] == "compiler-message"
            && detail["level"] == "error"
            && let Some(error) = detail["rendered"]
                .as_str()
                .or_else(|| detail["message"].as_str())
        {
            errors.push(error.trim_end().to_owned());
        }
    }
    let context = log
        .lines()
        .filter(|line| !line.trim_start().starts_with("Running `"))
        .collect::<Vec<_>>()
        .join("\n");
    errors.push(tail(&context));
    errors.join("\n")
}

/// The install's rustc, else the kit's toolchain through rustup, held to the
/// exact version that built the kit.
fn rustc_for(root: &Path, kit: &Kit) -> Result<PathBuf, String> {
    let (program, channel) = match blockloom_core::script::bundled_rustc() {
        Some(rustc) => (rustc, None),
        None => (PathBuf::from("rustc"), channel(&root.join("src"))),
    };
    let mut probe = Command::new(&program);
    if let Some(channel) = &channel {
        probe.env("RUSTUP_TOOLCHAIN", channel);
    }
    let found = rustc_version(&mut probe)?;
    if found != kit.rustc {
        return Err(format!(
            "This engine kit was built with {}, but the compiler here is {found}",
            kit.rustc
        ));
    }
    match channel {
        Some(channel) => Ok(which_toolchain(&program, &channel).unwrap_or(program)),
        None => Ok(program),
    }
}

/// The real rustc rustup would run for `channel`, so later runs need no env.
fn which_toolchain(program: &Path, channel: &str) -> Option<PathBuf> {
    let output = Command::new(program)
        .env("RUSTUP_TOOLCHAIN", channel)
        .args(["--print", "sysroot"])
        .output()
        .ok()?;
    let sysroot = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    let rustc = sysroot
        .join("bin")
        .join(if cfg!(windows) { "rustc.exe" } else { "rustc" });
    rustc.is_file().then_some(rustc)
}

fn channel(src: &Path) -> Option<String> {
    let text = std::fs::read_to_string(src.join("rust-toolchain.toml")).ok()?;
    text.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("channel")?;
        Some(
            rest.trim_start()
                .strip_prefix('=')?
                .trim()
                .trim_matches('"')
                .to_string(),
        )
    })
}

fn rustc_version(command: &mut Command) -> Result<String, String> {
    let output = command
        .arg("--version")
        .output()
        .map_err(|e| format!("Couldn't run rustc: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn profile_dir() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

/// Artifact file to its package's version, from Cargo's JSON messages.
fn versions(stdout: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in stdout.lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if message["reason"] != "compiler-artifact" {
            continue;
        }
        let id = message["package_id"].as_str().unwrap_or_default();
        let fragment = id.rsplit('#').next().unwrap_or_default();
        let version = fragment.rsplit('@').next().unwrap_or_default().to_string();
        for file in message["filenames"].as_array().into_iter().flatten() {
            if let Some(file) = file.as_str() {
                out.insert(file.to_string(), version.clone());
            }
        }
    }
    out
}

fn lib_file(versions: &HashMap<String, String>, lib: &str) -> Option<String> {
    let prefix = format!("lib{lib}-");
    versions
        .keys()
        .find(|file| {
            Path::new(file)
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(&prefix))
                && file.ends_with(".rlib")
        })
        .cloned()
}

fn hide_root(text: &str, root: &Path) -> String {
    let root = root.to_string_lossy();
    let text = text.replace(&*root, ROOT);
    if let Some(drive) = root.strip_prefix(r"\\?\") {
        // A native build script can print a CMake search path with forward slashes.
        return text
            .replace(&root.replace('\\', "/"), ROOT)
            .replace(drive, ROOT)
            .replace(&drive.replace('\\', "/"), ROOT);
    }
    text
}

fn value_of<'a>(words: &'a [String], flag: &str) -> Option<&'a str> {
    let at = words.iter().position(|w| w == flag)?;
    words.get(at + 1).map(String::as_str)
}

// Pipelined builds can name metadata that's already inside the final library.
fn link_artifact(file: &str) -> String {
    if file.ends_with(".rmeta") {
        let rlib = Path::new(file).with_extension("rlib");
        if rlib.is_file() {
            return rlib.to_string_lossy().into_owned();
        }
    }
    file.to_string()
}

/// A recorded command without its program, crate, source, outputs and
/// per-build hashes. A library keeps no `--extern`s or `--cfg`s either,
/// since a plugin names its own.
fn clean(words: &[String], keep_externs: bool, root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut words = words.iter().skip(1);
    while let Some(word) = words.next() {
        let dropped_with_value = [
            "--crate-name",
            "--crate-type",
            "--out-dir",
            "--cfg",
            "--check-cfg",
        ];
        if dropped_with_value.contains(&word.as_str()) {
            words.next();
            continue;
        }
        if word == "--extern" {
            let value = words.next();
            if keep_externs && let Some(value) = value {
                out.push(word.clone());
                let value = match value.split_once('=') {
                    Some((name, file)) => format!("{name}={}", link_artifact(file)),
                    None => value.clone(),
                };
                out.push(hide_root(&value, root));
            }
            continue;
        }
        if word == "-C" {
            let Some(value) = words.next() else { break };
            if !per_build(value) {
                out.push(word.clone());
                out.push(hide_root(value, root));
            }
            continue;
        }
        if let Some(value) = word.strip_prefix("-C")
            && per_build(value)
        {
            continue;
        }
        let dropped = ["--error-format=", "--json=", "--emit=", "--edition="];
        if dropped.iter().any(|p| word.starts_with(p)) || word.ends_with(".rs") {
            continue;
        }
        out.push(hide_root(word, root));
    }
    out
}

fn per_build(codegen: &str) -> bool {
    // The release runner's Visual Studio installation is private to that machine.
    if codegen.starts_with("linker=") && codegen.ends_with(r"\link.exe") {
        return true;
    }
    ["incremental=", "metadata=", "extra-filename="]
        .iter()
        .any(|p| codegen.starts_with(p))
}

/// Cargo uses shell quotes in verbose logs, including for MSVC paths.
fn split_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                started = true;
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    word.push(c);
                }
            }
            '"' => {
                started = true;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' if matches!(chars.peek(), Some('"' | '\\')) => {
                            word.extend(chars.next());
                        }
                        c => word.push(c),
                    }
                }
            }
            '\\' if !cfg!(windows) || chars.peek() == Some(&'\'') => {
                started = true;
                word.extend(chars.next());
            }
            c if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c => {
                started = true;
                word.push(c);
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

fn prune(target: &Path, profile: &str) -> Result<(), String> {
    let dir = target.join(profile);
    for name in [".fingerprint", "incremental", "examples", ".cargo-lock"] {
        let path = dir.join(name);
        let _ = std::fs::remove_dir_all(&path);
        let _ = std::fs::remove_file(&path);
    }
    for entry in std::fs::read_dir(&dir)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        if entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    if dir.join("deps").is_dir() {
        prune_legacy_outputs(&dir)?;
    } else {
        // Cargo 1.100 keeps both library artifacts and generated native
        // libraries in build/<package>/<unit>/out. Keep those paths intact
        // because they are embedded in rustc's --extern and -L arguments.
        for package in std::fs::read_dir(dir.join("build"))
            .map_err(|e| e.to_string())?
            .flatten()
        {
            for unit in std::fs::read_dir(package.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                let _ = std::fs::remove_dir_all(unit.path().join("fingerprint"));
                let _ = std::fs::remove_dir_all(unit.path().join("run"));
                prune_artifacts(&unit.path().join("out"))?;
            }
        }
    }
    // Any other profile was left by someone else.
    for entry in std::fs::read_dir(target)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        if entry.file_name() != profile {
            let path = entry.path();
            let _ = std::fs::remove_dir_all(&path);
            let _ = std::fs::remove_file(&path);
        }
    }
    Ok(())
}

fn prune_artifacts(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".d")
            || (name.ends_with(".rmeta") && entry.path().with_extension("rlib").is_file())
            || name.starts_with("blockloom_runtime-")
            || matches!(
                name.as_str(),
                "build_script_build" | "build_script_build.exe"
            )
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(())
}

fn prune_legacy_outputs(dir: &Path) -> Result<(), String> {
    prune_artifacts(&dir.join("deps"))?;
    // A build script's `out` may hold native libraries the link searches.
    for entry in std::fs::read_dir(dir.join("build"))
        .map_err(|e| e.to_string())?
        .flatten()
    {
        for inner in std::fs::read_dir(entry.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            if inner.file_name() == "out" {
                continue;
            }
            let path = inner.path();
            if inner.file_type().is_ok_and(|t| t.is_dir()) {
                let _ = std::fs::remove_dir_all(&path);
            } else {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    Ok(())
}

/// The parts of a plugin crate's manifest a direct rustc run needs.
#[derive(Debug, PartialEq)]
struct Manifest {
    name: String,
    version: String,
    edition: String,
    lib: PathBuf,
    deps: Vec<Dep>,
    features: BTreeSet<String>,
}

#[derive(Debug, PartialEq)]
struct Dep {
    /// What the crate's code calls it.
    name: String,
    /// The package it names.
    package: String,
    version: String,
}

impl Manifest {
    fn read(dir: &Path) -> Result<Self, String> {
        let path = dir.join("Cargo.toml");
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut manifest = Self::parse(&text)?;
        if dir.join("build.rs").exists() {
            return Err(format!(
                "{}: engine plugin crates can't have a build script",
                dir.display()
            ));
        }
        manifest.lib = dir.join(&manifest.lib);
        if manifest.name.is_empty() {
            return Err(format!("{}: no package name", path.display()));
        }
        Ok(manifest)
    }

    fn parse(text: &str) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Cargo {
            package: Package,
            lib: Option<Lib>,
            #[serde(default)]
            dependencies: BTreeMap<String, toml::Value>,
            #[serde(default)]
            features: BTreeMap<String, Vec<String>>,
        }
        #[derive(Deserialize)]
        struct Package {
            name: String,
            version: Option<String>,
            edition: Option<String>,
            build: Option<toml::Value>,
        }
        #[derive(Deserialize)]
        struct Lib {
            path: Option<PathBuf>,
        }
        let cargo: Cargo =
            toml::from_str(text).map_err(|e| format!("Invalid plugin manifest: {e}"))?;
        if cargo
            .package
            .build
            .is_some_and(|b| b.as_bool() != Some(false))
        {
            return Err("Engine plugins cannot run build scripts: remove package.build".into());
        }
        let mut deps = Vec::new();
        let mut optional = BTreeSet::new();
        for (key, value) in cargo.dependencies {
            if value.get("optional").and_then(|v| v.as_bool()) == Some(true) {
                optional.insert(key);
                continue;
            }
            deps.push(Dep {
                name: key.replace('-', "_"),
                package: value
                    .get("package")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&key)
                    .into(),
                version: value
                    .as_str()
                    .or_else(|| value.get("version")?.as_str())
                    .unwrap_or_default()
                    .into(),
            });
        }
        // A kit can set local cfgs, but its dependency artifacts are already built.
        let mut features = BTreeSet::new();
        let mut pending = Vec::new();
        if cargo.features.contains_key("default") || optional.contains("default") {
            pending.push("default");
        }
        while let Some(name) = pending.pop() {
            // The SDK's linked switch only changes wasm32. Native kits already use its C ABI.
            if let Some(sdk) = name.strip_suffix("/linked")
                && deps.iter().any(|dep| {
                    dep.package == "blockloom-plugin-sdk" && dep.name == sdk.replace('-', "_")
                })
            {
                continue;
            }
            if !features.insert(name.to_owned()) {
                continue;
            }
            let Some(children) = cargo
                .features
                .get(name)
                .filter(|_| !name.contains(['/', ':']))
            else {
                return Err(format!(
                    "Unsupported engine plugin feature {name:?}: use only local features in the default set"
                ));
            };
            pending.extend(children.iter().map(String::as_str));
        }
        Ok(Self {
            name: cargo.package.name,
            version: cargo.package.version.unwrap_or_else(|| "0.0.0".into()),
            edition: cargo.package.edition.unwrap_or_else(|| "2015".into()),
            lib: cargo
                .lib
                .and_then(|lib| lib.path)
                .unwrap_or_else(|| "src/lib.rs".into()),
            deps,
            features,
        })
    }
}

/// The kit's build of a dependency: the only one, or the one whose version
/// the requirement names.
fn pick<'a>(kit: &'a Kit, dep: &Dep) -> Option<&'a str> {
    let builds = kit.externs.get(&dep.package.replace('-', "_"))?;
    let wanted = dep.version.trim_start_matches(['^', '=', '~', ' ']);
    builds
        .iter()
        .find(|b| !wanted.is_empty() && b.version.starts_with(wanted))
        .or_else(|| builds.first())
        .map(|b| b.file.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_prune_metadata_when_the_link_can_use_the_library() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        for name in ["liba.rlib", "liba.rmeta", "libb.rmeta", "native.lib"] {
            std::fs::write(path.join(name), []).unwrap();
        }
        let words = vec![
            "rustc".into(),
            "--extern".into(),
            format!("a={}", path.join("liba.rmeta").display()),
        ];
        let args = clean(&words, true, path);
        assert!(args[1].ends_with("liba.rlib"));
        prune_artifacts(path).unwrap();
        assert!(!path.join("liba.rmeta").exists());
        for name in ["liba.rlib", "libb.rmeta", "native.lib"] {
            assert!(path.join(name).is_file());
        }
    }

    #[test]
    fn a_pruned_kit_can_link_a_fresh_runtime_after_moving() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("kit");
        let engine = root.join("src/blockloom-engine");
        std::fs::create_dir_all(engine.join("src")).unwrap();
        std::fs::write(
            engine.join("build.rs"),
            r#"fn main() {
                for key in ["OUT_DIR", "CARGO_MANIFEST_DIR"] {
                    let path = std::env::var(key).unwrap();
                    assert!(!path.starts_with(r"\\?\"), "{key} must work with MSBuild: {path}");
                }
            }"#,
        )
        .unwrap();
        std::fs::write(
            root.join("src/Cargo.toml"),
            "[workspace]\nmembers = [\"blockloom-engine\"]\n",
        )
        .unwrap();
        std::fs::write(
            engine.join("Cargo.toml"),
            r#"[package]
name = "blockloom-engine"
version = "0.0.1"
edition = "2024"
[features]
desktop = []
portable = []
"#,
        )
        .unwrap();
        std::fs::write(
            engine.join("src/lib.rs"),
            r#"pub fn run(f: impl FnOnce()) { f() }
               pub fn add_engine_module(marker: u32) { assert_eq!(marker, 42); }"#,
        )
        .unwrap();
        let kit = capture(&root).unwrap();
        std::fs::write(root.join(KIT_FILE), serde_json::to_vec(&kit).unwrap()).unwrap();
        let moved = temp.path().join("installed kit");
        std::fs::rename(root, &moved).unwrap();
        let runtime = link(&moved, &temp.path().join("check"), &[]).unwrap();
        assert!(Command::new(runtime).status().unwrap().success());
        let dir = temp.path().join("local plugin");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            r#"[package]
name = "marker"
version = "0.1.0"
edition = "2024"
[features]
default = ["engine"]
engine = ["register"]
register = []
dormant = []
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("src/lib.rs"),
            r#"
            #[cfg(all(feature="default",feature="engine",feature="register"))]
            pub fn blockloom_module() -> u32 { 42 }
            #[cfg(feature="dormant")]
            compile_error!("only reachable features should be enabled");
        "#,
        )
        .unwrap();
        let plugin = EngineCrate {
            plugin: "marker".into(),
            dir,
            lib: "marker".into(),
            hash: "abcd1234".into(),
            local: true,
        };
        let runtime = link(
            &moved,
            &temp.path().join("with plugin"),
            std::slice::from_ref(&plugin),
        )
        .unwrap();
        assert!(Command::new(runtime).status().unwrap().success());
        // One that builds on it, though its id sorts first.
        let dir = temp.path().join("dependent plugin");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let manifest = |uses: &str| {
            format!(
                "[package]\nname = \"dependent\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
                 [dependencies]\n{uses} = \"0.1\"\n"
            )
        };
        std::fs::write(dir.join("Cargo.toml"), manifest("marker")).unwrap();
        std::fs::write(
            dir.join("src/lib.rs"),
            "pub fn blockloom_module() -> u32 { marker::blockloom_module() }",
        )
        .unwrap();
        let dependent = EngineCrate {
            plugin: "dependent".into(),
            dir: dir.clone(),
            lib: "dependent".into(),
            hash: "dcba4321".into(),
            local: true,
        };
        let both = [dependent, plugin];
        let runtime = link(&moved, &temp.path().join("with both"), &both).unwrap();
        assert!(Command::new(runtime).status().unwrap().success());
        std::fs::write(dir.join("Cargo.toml"), manifest("dependent")).unwrap();
        assert!(
            in_build_order(&both)
                .unwrap_err()
                .contains("need each other")
        );
    }

    #[test]
    #[ignore = "requires a packaged BLOCKLOOM_ENGINE_KIT"]
    fn packaged_kit_links_stock_voxel() {
        let root = PathBuf::from(
            std::env::var_os("BLOCKLOOM_ENGINE_KIT")
                .expect("set BLOCKLOOM_ENGINE_KIT to the packaged engine directory"),
        );
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("voxel");
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../plugins/voxel");
        project_runtime::copy_keeping_times(&source.join("package/engine"), &dir).unwrap();
        project_runtime::copy_keeping_times(&source.join("src"), &dir.join("src")).unwrap();
        let plugin = EngineCrate {
            plugin: "com.blockworked.voxel".into(),
            dir,
            lib: "blockloom_voxel".into(),
            hash: "1234abcd".into(),
            local: true,
        };
        let binary = link(&root, &temp.path().join("runtime"), &[plugin]).unwrap();
        assert!(binary.is_file());
    }

    #[test]
    fn cargo_commands_split_like_a_shell() {
        let words =
            split_words(r#"/bin/rustc --cfg 'feature="std"' -C opt-level=3 a\ b 'it'\''s'"#);
        if cfg!(windows) {
            return;
        }
        assert_eq!(
            words,
            [
                "/bin/rustc",
                "--cfg",
                r#"feature="std""#,
                "-C",
                "opt-level=3",
                "a b",
                "it's"
            ]
        );
    }

    #[test]
    fn msvc_kit_paths_move_without_the_build_machines_linker() {
        let root = Path::new(r"\\?\D:\a\_temp\bABCDEFGH\e\engine");
        for prefix in ["D:/a/_temp", "//?/D:/a/_temp"] {
            let search = format!("native={prefix}/bABCDEFGH/e/engine/target/out");
            assert_eq!(hide_root(&search, root), "native={kit}/target/out");
        }
        let command = r"rustc.exe --crate-name blockloom_runtime -C 'linker=C:\Program Files\Microsoft Visual Studio\bin\link.exe' -L 'dependency=\\?\D:\a\_temp\bABCDEFGH\e\engine\target\out' --extern 'ab=D:\a\_temp\bABCDEFGH\e\engine\target\out\libab.rlib'";
        let words = split_words(command);
        assert_eq!(value_of(&words, "--crate-name"), Some("blockloom_runtime"));
        assert_eq!(
            clean(&words, true, root),
            [
                "-L",
                r"dependency={kit}\target\out",
                "--extern",
                r"ab={kit}\target\out\libab.rlib"
            ]
        );
    }

    #[test]
    fn kit_failure_shows_compiler_and_linker_diagnostics() {
        let messages = r#"{"reason":"compiler-artifact","message":"noise"}
{"reason":"compiler-message","message":{"level":"warning","message":"unrelated"}}
{"reason":"compiler-message","message":{"level":"error","rendered":"error: linking failed\nnote: missing file\n"}}
{"reason":"compiler-message","message":{"level":"error","message":"output path too long"}}"#;
        let result = cargo_failure(messages, "   Running `compiler`\nerror: could not compile");
        assert_eq!(
            result,
            "error: linking failed\nnote: missing file\noutput path too long\nerror: could not compile"
        );
        assert_eq!(cargo_failure("", "manifest missing"), "manifest missing");
    }

    #[test]
    fn rustc_reads_long_dependency_lists_from_a_private_argument_file() {
        let temp = tempfile::tempdir().unwrap();
        let build = temp.path().join("with spaces");
        std::fs::create_dir(&build).unwrap();
        let mut args = vec!["--cfg".into(), "feature=\"marker\"".into()];
        for i in 0..1200 {
            args.extend(["-L".into(), format!("dependency=path with spaces/{i}/out")]);
        }
        assert!(args.join(" ").len() > 32767);
        let (mut command, flags) = kit_compiler(Path::new("rustc"), &build, &args).unwrap();
        let src = temp.path().join("lib.rs");
        std::fs::write(
            &src,
            r#"#[cfg(not(feature="marker"))] compile_error!("missing option");"#,
        )
        .unwrap();
        let out = build.join("marker.rlib");
        command
            .current_dir(temp.path())
            .arg(src)
            .args(["--crate-type", "rlib", "-o"])
            .arg(&out);
        run(&mut command, "marker").unwrap();
        assert!(out.is_file());
        let file = flags.to_path_buf();
        drop(flags);
        assert!(!file.exists());
        assert!(kit_compiler(Path::new("rustc"), &build, &["bad\noption".into()]).is_err());
    }

    #[test]
    fn a_recorded_command_keeps_only_what_another_build_shares() {
        let root = Path::new("/kit");
        let words: Vec<String> = "rustc --crate-name blockloom_engine --edition=2024 /kit/src/e/lib.rs \
             --error-format=json --json=artifacts --crate-type lib --emit=dep-info,metadata,link \
             -C opt-level=3 -C embed-bitcode=no -C metadata=abc -C extra-filename=-abc \
             --out-dir /kit/target/debug/deps -L dependency=/kit/target/debug/deps \
             --extern bevy=/kit/target/debug/deps/libbevy-1.rlib --cfg feature=\"x\" -Cincremental=/tmp"
            .split_whitespace()
            .map(String::from)
            .collect();
        assert_eq!(
            clean(&words, false, root),
            [
                "-C",
                "opt-level=3",
                "-C",
                "embed-bitcode=no",
                "-L",
                "dependency={kit}/target/debug/deps"
            ]
        );
        assert!(
            clean(&words, true, root)
                .contains(&"bevy={kit}/target/debug/deps/libbevy-1.rlib".to_string())
        );
    }

    #[test]
    fn a_plugin_manifest_names_its_crates() {
        let manifest = Manifest::parse(
            "[package]\nname = \"my-plugin\"\nversion = \"0.2.0\"\nedition = \"2024\"\n\n\
             [lib]\npath = \"lib.rs\"\n\n\
             [dependencies]\nblockloom-engine = \"0.1\"\n\
             bevy = { version = \"0.20.1\", default-features = false }\n\
             rng = { package = \"rand\", version = \"0.9\" }\n\
             extra = { version = \"1\", optional = true }\n\n\
             [dependencies.serde]\nversion = \"1\"\n\n[dev-dependencies]\ntempfile = \"3\"\n",
        )
        .unwrap();
        assert!(manifest.features.is_empty());
        assert_eq!(manifest.name, "my-plugin");
        assert_eq!(manifest.edition, "2024");
        assert_eq!(manifest.lib, PathBuf::from("lib.rs"));
        let deps: Vec<_> = manifest
            .deps
            .iter()
            .map(|d| (d.name.as_str(), d.package.as_str(), d.version.as_str()))
            .collect();
        assert_eq!(
            deps,
            [
                ("bevy", "bevy", "0.20.1"),
                ("blockloom_engine", "blockloom-engine", "0.1"),
                ("rng", "rand", "0.9"),
                ("serde", "serde", "1"),
            ]
        );
    }

    #[test]
    fn default_features_follow_local_cycles_and_reject_dependency_changes() {
        let src = r#"[package]
name = "test"
[dependencies]
extra = { version="1", optional=true }
[features]
default = [
    "a", "b",
]
a = ["b"]
b = ["a"]
unused = ["dep:extra"]
"#;
        let manifest = Manifest::parse(src).unwrap();
        assert_eq!(
            manifest.features,
            BTreeSet::from(["a".into(), "b".into(), "default".into()])
        );
        for edge in ["dep:extra", "extra", "extra/derive", "extra?/derive"] {
            let err = Manifest::parse(&src.replace("a = [\"b\"]", &format!("a = [{edge:?}]")))
                .unwrap_err();
            assert!(err.contains(edge), "{err}");
        }
    }

    #[test]
    fn stock_voxel_can_use_the_native_sdk_without_changing_the_kit() {
        let src = include_str!("../../plugins/voxel/package/engine/Cargo.toml");
        let manifest = Manifest::parse(src).unwrap();
        assert_eq!(
            manifest.features,
            BTreeSet::from(["default".into(), "engine".into()])
        );
        for edge in [
            "blockloom-plugin-sdk/testing",
            "serde/linked",
            "unknown/linked",
        ] {
            let err =
                Manifest::parse(&src.replace("blockloom-plugin-sdk/linked", edge)).unwrap_err();
            assert!(err.contains(edge), "{err}");
        }
    }

    #[test]
    fn plugins_see_the_engines_dependencies_without_inheriting_binary_externs() {
        let kit = Kit {
            engine_build: String::new(),
            rustc: String::new(),
            profile: "debug".into(),
            lib_args: ["-L", "dependency=shared"].map(String::from).to_vec(),
            bin_args: [
                "-L",
                "dependency=shared",
                "-L",
                "dependency=engine-runtime",
                "-L",
                "native=lib",
                "--extern",
                "binary_only=path",
            ]
            .map(String::from)
            .to_vec(),
            externs: BTreeMap::new(),
        };
        assert_eq!(
            plugin_args(&kit),
            ["-L", "dependency=shared", "-L", "dependency=engine-runtime"]
        );
    }

    #[test]
    fn a_dependency_picks_the_build_its_version_names() {
        let kit = Kit {
            engine_build: String::new(),
            rustc: String::new(),
            profile: "debug".into(),
            lib_args: Vec::new(),
            bin_args: Vec::new(),
            externs: BTreeMap::from([(
                "rand".to_string(),
                vec![
                    Extern {
                        version: "0.8.5".into(),
                        file: "old".into(),
                    },
                    Extern {
                        version: "0.9.1".into(),
                        file: "new".into(),
                    },
                ],
            )]),
        };
        let dep = |version: &str| Dep {
            name: "rand".into(),
            package: "rand".into(),
            version: version.into(),
        };
        assert_eq!(pick(&kit, &dep("0.9")), Some("new"));
        assert_eq!(pick(&kit, &dep("^0.8")), Some("old"));
        assert_eq!(pick(&kit, &dep("")), Some("old"));
        assert_eq!(
            pick(
                &kit,
                &Dep {
                    package: "serde".into(),
                    ..dep("1")
                }
            ),
            None
        );
    }
}
