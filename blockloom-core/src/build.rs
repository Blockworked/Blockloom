//! Building a project into a game that runs on its own.
//!
//! A build is the player binary, the project's [`crate::pack::GamePack`], its
//! assets, a baked sprite atlas, compiled scripts, optional native block
//! logic, platform wrapper, icons and shareable ZIP (see [`crate::pack`] for
//! the shape).
//!
//! Which platforms an install can build for is a question about what it has
//! beside it. The player is a native binary that nothing here can produce, so
//! another desktop's comes with its export platform ([`crate::export`]), or
//! is staged by hand under `players/<triple>/` next to the editor
//! (`just player`). The machine doing the building always has its own.
//! Scripts are the other half: they are native too, and an export platform
//! carries what linking them needs. [`targets`] answers both questions at
//! once, which is what the Build dialog shows.

mod checkpoint;
pub use checkpoint::check_checkpoint_target;

use crate::android;
use crate::codegen;
use crate::distribution;
use crate::export;
use crate::pack::{self, GamePack};
use crate::project::{self, Project};
use crate::script;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// One platform a game can be built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// The rustc target triple, which doubles as the `players/` folder name.
    pub triple: &'static str,
    /// What the Build dialog calls it.
    pub label: &'static str,
    /// Whether an executable there wants `.exe` on the end.
    pub windows: bool,
}

impl Target {
    pub fn is_macos(self) -> bool {
        self.triple.ends_with("apple-darwin")
    }

    pub fn is_linux(self) -> bool {
        self.triple.ends_with("linux-gnu")
    }

    /// The browser: one `.html` file rather than a folder with a binary.
    pub fn is_web(self) -> bool {
        script::is_web(self.triple)
    }

    /// An installable APK cross-built through the NDK, never a staged
    /// player binary.
    pub fn is_android(self) -> bool {
        android::is_android(self.triple)
    }

    /// Whether a build for it renders HDR unless told otherwise, and why.
    /// ARM64 Linux is mostly single-board computers, where FP16 targets cost
    /// more than they give and HDR displays are rare. Android is SDR-only in
    /// v1 like the web player: weak mobile GPUs with no HDR output.
    pub fn hdr_default(self) -> (bool, &'static str) {
        if self.is_web() {
            (false, "SDR only: browsers give a page no HDR output yet.")
        } else if self.is_android() {
            (
                false,
                "SDR only: Android v1 targets weak mobile GPUs with no HDR output.",
            )
        } else if self.triple == "aarch64-unknown-linux-gnu" {
            (
                false,
                "SDR only by default: ARM64 Linux boards rarely have the GPU for FP16 frames.",
            )
        } else {
            (
                true,
                "HDR frames, and HDR output where the display offers it.",
            )
        }
    }
}

/// Every platform Blockloom knows how to lay a build out for. Whether one is
/// available on this machine is a separate question - see [`targets`].
pub const TARGETS: &[Target] = &[
    Target {
        triple: "x86_64-pc-windows-msvc",
        label: "Windows x64",
        windows: true,
    },
    Target {
        triple: "aarch64-pc-windows-msvc",
        label: "Windows ARM64",
        windows: true,
    },
    Target {
        triple: "x86_64-unknown-linux-gnu",
        label: "Linux x64",
        windows: false,
    },
    Target {
        triple: "aarch64-unknown-linux-gnu",
        label: "Linux ARM64",
        windows: false,
    },
    Target {
        triple: "x86_64-apple-darwin",
        label: "macOS Intel",
        windows: false,
    },
    Target {
        triple: "aarch64-apple-darwin",
        label: "macOS Apple Silicon",
        windows: false,
    },
    Target {
        triple: "wasm32-unknown-unknown",
        label: "Web",
        windows: false,
    },
    Target {
        triple: "aarch64-linux-android",
        label: "Android (arm64)",
        windows: false,
    },
    Target {
        triple: "x86_64-linux-android",
        label: "Android Emulator (x64)",
        windows: false,
    },
];

/// The target `triple` names, if it is one Blockloom knows.
pub fn target(triple: &str) -> Option<&'static Target> {
    TARGETS.iter().find(|target| target.triple == triple)
}

/// The platform doing the building. `None` means one Blockloom has no name
/// for, which leaves it unable to say what it would even be building.
pub fn host() -> Option<&'static Target> {
    let triple = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        ("windows", "aarch64") => "aarch64-pc-windows-msvc",
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        _ => return None,
    };
    target(triple)
}

pub fn is_host(target: &Target) -> bool {
    host().is_some_and(|host| host.triple == target.triple)
}

/// How a script is compiled for `target`: this machine's own build is the one
/// Play already made, anywhere else is a cross build of its own.
pub fn script_target(target: &Target) -> Option<&'static str> {
    (!is_host(target)).then_some(target.triple)
}

/// What one platform can do for this project right now, as the Build dialog
/// lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct TargetStatus {
    pub triple: String,
    pub label: String,
    /// Whether this is the machine doing the building.
    pub host: bool,
    /// Whether a build for it would get anywhere.
    pub ready: bool,
    /// What it would build with, or what is missing.
    pub note: String,
    /// Whether this project can compile its blocks natively for the target.
    pub fast_ready: bool,
    /// Why native blocks are or are not available.
    pub fast_note: String,
    /// Whether a build renders HDR unless told otherwise.
    pub hdr: bool,
    /// Why, for the dialog.
    pub hdr_note: String,
    /// What a 2D game keeps on this target: lights, shadows, sprite sheet.
    pub look2d_note: String,
    /// The MiB to download to build for it, when an export platform for it
    /// would make it available.
    #[serde(default)]
    pub download_mib: Option<u64>,
}

/// The sprite sheet size a target bakes.
pub fn atlas_size(target: &Target) -> u32 {
    if target.is_web() {
        WEB_ATLAS
    } else if target.is_android() {
        ANDROID_ATLAS
    } else {
        DESKTOP_ATLAS
    }
}

/// What a 2D game keeps on a target, for the dialog. Lights and shadows are
/// a screen-space layer built on the CPU, so every target keeps them.
fn look2d_note(target: &Target) -> String {
    let size = atlas_size(target);
    let cost = if target.is_web() {
        " Shadow maps rebuild in the browser's single thread, so keep shadow casters few."
    } else if target.is_android() {
        " Keep lights to a handful on phones."
    } else {
        ""
    };
    format!("2D lights and shadows are kept. Sprites bake into a sheet up to {size} px.{cost}")
}

/// Every platform, in the order the dialog lists them: this machine first,
/// since it is the one that always works.
///
/// `has_scripts` is whether the project has any Rust in it, which is what
/// decides whether a toolchain gets a say.
pub fn targets(
    has_scripts: bool,
    fast_source: Result<(), String>,
    fallback_player: &Path,
) -> Vec<TargetStatus> {
    let mut statuses: Vec<TargetStatus> = TARGETS
        .iter()
        .map(|target| status(target, has_scripts, &fast_source, fallback_player))
        .collect();
    statuses.sort_by_key(|status| !status.host);
    statuses
}

/// The editor uses a stock Android player or builds one locally.
/// Native block logic ships as another `.so` with the VM as fallback.
fn android_status(
    target: &Target,
    host: bool,
    ready: bool,
    note: String,
    fast_source: &Result<(), String>,
) -> TargetStatus {
    let (fast_ready, fast_note) = if !ready {
        (
            false,
            "The platform is not available for a build.".to_string(),
        )
    } else if let Err(error) = fast_source {
        (false, error.clone())
    } else if let Err(error) = script::target_installed(target.triple) {
        (false, error)
    } else {
        (
            true,
            "Blocks will be compiled to a native Android library.".to_string(),
        )
    };
    TargetStatus {
        triple: target.triple.to_string(),
        label: target.label.to_string(),
        host,
        ready,
        note,
        fast_ready,
        fast_note,
        hdr: target.hdr_default().0,
        hdr_note: target.hdr_default().1.to_string(),
        look2d_note: look2d_note(target),
        download_mib: None,
    }
}

/// Why there is no player for `target`, and how to get one.
pub fn missing_player(target: &Target) -> String {
    match export::find(target.triple) {
        Some(Err(error)) => error,
        _ if export::published(target.triple).is_some() => format!(
            "{} isn't set up on this computer: download it here or under Export platforms in Blockloom Hub.",
            target.label
        ),
        _ => format!(
            "No player for this platform. Stage one in players/{}/ beside Blockloom.",
            target.triple
        ),
    }
}

fn status(
    target: &Target,
    has_scripts: bool,
    fast_source: &Result<(), String>,
    fallback_player: &Path,
) -> TargetStatus {
    let host = is_host(target);
    // Both the downloadable and source players need the SDK, NDK, JDK
    // and Rust target to package game code.
    if target.is_android() {
        let (ready, note) = android::readiness_for(target.triple);
        return android_status(target, host, ready, note, fast_source);
    }
    let player = player_for(target, fallback_player);
    let download_mib = export::published(target.triple)
        .filter(|_| player.is_none() && !host)
        .map(|platform| platform.approx_mib);
    let (ready, note) = match player {
        None => (false, missing_player(target)),
        Some(_) if target.is_web() && !has_scripts => (
            true,
            "One .html file with the whole game inside; opens in any browser with WebGPU."
                .to_string(),
        ),
        Some(_) if !has_scripts => (
            true,
            if host {
                "This machine.".to_string()
            } else {
                "Ready to build from this computer.".to_string()
            },
        ),
        // A script is native code like the player is, so it has to be built
        // for wherever the game is going.
        Some(_) => match script_target(target) {
            None => match script::toolchain_version() {
                Ok(_) => (true, "This machine, scripts included.".to_string()),
                Err(e) => (false, e),
            },
            Some(triple) => match script::target_installed(triple) {
                Ok(()) if target.is_web() => (
                    true,
                    "One .html file with the whole game inside; scripts compile to wasm."
                        .to_string(),
                ),
                Ok(()) => (true, "Scripts will be cross-compiled for it.".to_string()),
                Err(e) => (false, format!("This project has scripts, and {e}.")),
            },
        },
    };
    let fast_toolchain = match script_target(target) {
        None => script::toolchain_version().map(|_| ()),
        Some(triple) => script::target_installed(triple),
    };
    let (fast_ready, fast_note) = if download_mib.is_some() {
        (
            false,
            "Blocks will be compiled for speed once the platform is downloaded.".to_string(),
        )
    } else if !ready {
        (
            false,
            "The platform is not available for a build.".to_string(),
        )
    } else if target.is_web() {
        (false, "Blocks run on the VM in a browser.".to_string())
    } else if let Err(error) = fast_source {
        (false, error.clone())
    } else if let Err(error) = fast_toolchain {
        (false, error)
    } else {
        (
            true,
            "Blocks will be compiled to optimized native code.".to_string(),
        )
    };
    TargetStatus {
        triple: target.triple.to_string(),
        label: target.label.to_string(),
        host,
        ready,
        note,
        fast_ready,
        fast_note,
        hdr: target.hdr_default().0,
        hdr_note: target.hdr_default().1.to_string(),
        look2d_note: look2d_note(target),
        download_mib,
    }
}

/// The player to copy into a build for `target`: the payload staged for it,
/// or its export platform's, or, for this machine, the newer of the staged
/// payload and the editor's runtime. `fallback` names the runtime the editor
/// itself plays with.
pub fn player_for(target: &Target, fallback: &Path) -> Option<PathBuf> {
    if let Some(staged) = staged_player(target, fallback) {
        return Some(select_player(target, staged, fallback));
    }
    if is_host(target) && fallback.is_file() {
        return Some(fallback.to_path_buf());
    }
    // A platform for another Blockloom can't run this one's games.
    let platform = export::find(target.triple)?.ok()?;
    Some(platform.player()).filter(|player| player.is_file())
}

fn select_player(target: &Target, staged: PathBuf, fallback: &Path) -> PathBuf {
    if is_host(target) && fallback.is_file() {
        let modified = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if let (Some(local_time), Some(staged_time)) = (modified(fallback), modified(&staged))
            && local_time > staged_time
        {
            return fallback.to_path_buf();
        }
    }
    staged
}

/// A payload under `players/<triple>/` beside this executable, or under
/// `BLOCKLOOM_PLAYERS` when that is set. A newer local runtime supersedes an
/// older host payload. The web player is its
/// wasm file, with its JS glue beside it (`just web-player`).
fn staged_player(target: &Target, fallback: &Path) -> Option<PathBuf> {
    let stem = fallback.file_stem()?.to_string_lossy().into_owned();
    let name = if target.is_web() {
        crate::web_build::PLAYER_WASM.to_string()
    } else if target.windows {
        format!("{stem}.exe")
    } else {
        stem
    };
    let players = match std::env::var_os("BLOCKLOOM_PLAYERS") {
        Some(dir) => PathBuf::from(dir),
        None => crate::process::editor_directory()?.join("players"),
    };
    let path = players.join(target.triple).join(name);
    let complete = !target.is_web() || path.with_file_name(crate::web_build::PLAYER_GLUE).is_file();
    (path.is_file() && complete).then_some(path)
}

/// What a build carries beyond the project itself.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct BuildOptions {
    /// Pin a queued checkpoint build to its initiating editor, revision and controls.
    pub checkpoint_receipt: Option<String>,
    /// Package the headless host and its game data as a separate distribution.
    pub dedicated: bool,
    /// Ship the blocks as one native library as well as the document.
    pub fast: bool,
    /// Hosted Web export with these additional asset paths kept at startup.
    pub stream_scenes: Option<Vec<String>>,
    /// Clamp the player to an 8-bit SDR frame, for targets too weak for
    /// FP16 targets and HDR output.
    pub sdr_only: bool,
    /// Release keystore password for this build only. `None` reads the env,
    /// then the OS keyring (see `android::STORE_PASS_ENV`); ignored off
    /// Android. Never stored unless `remember_passwords` says so.
    pub store_pass: Option<String>,
    /// Release key password when it differs from the store's. Falls back
    /// to the store password; ignored off Android. Never stored unless
    /// `remember_passwords` says so.
    pub key_pass: Option<String>,
    /// Keep the release passwords in the OS keyring after a successful
    /// build, so the next one can skip typing them. Opt-in per build, and
    /// only written when the APK signed: a failed build remembers nothing.
    pub remember_passwords: bool,
    /// Release AAB instead of an APK. An optional second ABI shares its assets.
    pub play_bundle: bool,
    pub play_asset_packs: bool,
    pub play_x64_runtime: Option<PathBuf>,
    /// The plugins the game ships with, resolved by the editor from the
    /// project's lock: what to record in the pack and which files to copy.
    pub plugins: Vec<PluginPayload>,
    /// Files a plugin's build hooks made, to add to the game folder.
    pub extras: Vec<ExtraFile>,
    /// Seal this export as play-only: strip Workbench settings to `Off` so no
    /// creation UI, shortcuts or write routes ship in the pack.
    pub seal_workbench: bool,
}

impl std::fmt::Debug for BuildOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuildOptions")
            .field("dedicated", &self.dedicated)
            .field("fast", &self.fast)
            .field("play_bundle", &self.play_bundle)
            .field("sdr_only", &self.sdr_only)
            .field("seal_workbench", &self.seal_workbench)
            .finish_non_exhaustive()
    }
}

/// Builds the `GamePack` for an export target, applying the shared sealed
/// export policy and refusing Workbench on unsupported non-desktop targets.
fn pack_for_export(
    project: &Project,
    project_dir: &Path,
    target: &Target,
    plugins: Vec<pack::PackedPlugin>,
    sdr_only: bool,
    seal_workbench: bool,
) -> Result<GamePack, String> {
    crate::captured::may_leave(project, project_dir)?;
    let mut exported = pack::prepare_for_export(project, seal_workbench);
    exported.android.keystore.clear();
    exported.android.key_alias.clear();
    if exported.workbench.is_enabled() && (target.is_web() || target.is_android()) {
        return Err(format!(
            "In-game Workbench is not supported on {} yet: set Workbench mode to Off in Project Settings, or pass sealWorkbench: true when building",
            target.label
        ));
    }
    let mut game_pack = GamePack::new(exported).with_plugins(plugins);
    if !target.is_web() {
        game_pack.bind_multiplayer(project_dir)?;
    }
    game_pack.hdr = !sdr_only && !target.is_web() && !target.is_android();
    Ok(game_pack)
}

/// A file a build hook produced: where it is now and where in the game
/// folder it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraFile {
    /// Relative to the game folder, forward slashes.
    pub to: String,
    pub from: PathBuf,
}

/// Copies the build hooks' files into the game folder. A destination that
/// leaves it, or lands on a file the build already made, fails the build.
fn copy_extras(extras: &[ExtraFile], game: &Path) -> Result<usize, String> {
    for extra in extras {
        let bad = extra.to.is_empty()
            || extra.to.starts_with('/')
            || extra.to.contains('\\')
            || extra
                .to
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..");
        if bad {
            return Err(format!("a build hook file can't go to \"{}\"", extra.to));
        }
        let to = game.join(&extra.to);
        if to.exists() {
            return Err(format!("a build hook file would overwrite {}", extra.to));
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::copy(&extra.from, &to)
            .map_err(|e| format!("{}: couldn't copy {}: {e}", extra.to, extra.from.display()))?;
    }
    Ok(extras.len())
}

/// One plugin to ship: what the pack records and where its files are now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginPayload {
    pub entry: pack::PackedPlugin,
    /// The verified package folder the files are copied from.
    pub root: PathBuf,
}

/// Copies each plugin's manifest and shipped files to `game/plugins/<id>/`.
/// A file that is not where the verified package says it is fails the build.
fn copy_plugins(plugins: &[PluginPayload], game: &Path) -> Result<usize, String> {
    for plugin in plugins {
        let dest = game.join(&plugin.entry.dir);
        // The player verifies the rest against the manifest, so it ships too.
        let manifest = blockloom_plugin_api::manifest::MANIFEST_FILE;
        for file in std::iter::once(manifest).chain(plugin.entry.files.iter().map(String::as_str)) {
            let from = plugin.root.join(file);
            let to = dest.join(file);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            std::fs::copy(&from, &to)
                .map_err(|e| format!("plugin {}: couldn't copy {file}: {e}", plugin.entry.id))?;
        }
    }
    Ok(plugins.len())
}

/// Copies the data each shipped plugin keeps in the project to the game's own
/// `.blockloom/plugin-data`, and writes the index a player lists it by.
fn copy_plugin_data(
    plugins: &[PluginPayload],
    project_dir: &Path,
    game: &Path,
) -> Result<usize, String> {
    use blockloom_plugin_api::data::{DATA_DIR, DataIndex, INDEX_FILE};
    let mut index = DataIndex::default();
    for plugin in plugins {
        let from = project_dir.join(DATA_DIR).join(&plugin.entry.id);
        if from.is_dir() {
            copy_data_tree(
                &from,
                &game.join(DATA_DIR).join(&plugin.entry.id),
                &plugin.entry.id,
                &mut index,
            )?;
        }
    }
    if !index.files.is_empty() {
        let to = game.join(DATA_DIR).join(INDEX_FILE);
        let json = serde_json::to_vec(&index).map_err(|e| e.to_string())?;
        std::fs::write(&to, json).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    Ok(index.files.len())
}

fn copy_data_tree(
    from: &Path,
    to: &Path,
    key: &str,
    index: &mut blockloom_plugin_api::data::DataIndex,
) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // Half-finished commits are not data.
        if name.ends_with(".blockloom-tmp") || name.ends_with(".blockloom-bak") {
            continue;
        }
        let meta = entry.metadata().map_err(|e| e.to_string())?;
        let child = format!("{key}/{name}");
        if meta.is_dir() {
            copy_data_tree(&entry.path(), &to.join(&name), &child, index)?;
        } else {
            std::fs::copy(entry.path(), to.join(&name))
                .map_err(|e| format!("{}: {e}", entry.path().display()))?;
            index.files.insert(child, meta.len());
        }
    }
    Ok(())
}

/// Where a build landed, and what went into it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Build {
    /// The build folder itself.
    pub dir: PathBuf,
    /// What somebody launches: the executable, wrapper, or app binary.
    pub binary: PathBuf,
    /// The ZIP somebody can send to another machine.
    pub archive: PathBuf,
    pub target: &'static str,
    pub assets: usize,
    pub scripts: usize,
    pub compiled: bool,
    /// How many Image looks the baked sprite atlas carries. 0 means none
    /// was worth baking and every sprite draws from its own file.
    pub atlas: usize,
    /// How many surface shader files were checked before shipping.
    pub shaders: usize,
    /// Whether the HDR sky was baked to BC6H.
    pub sky: bool,
    /// Whether the DLSS redistributable rode along beside the player.
    /// True when the staged player had its DLLs and they were copied;
    /// a false here just means the game falls back to TAA plus spatial.
    #[serde(default)]
    pub dlss: bool,
    /// The APK's package id, for the Build dialog's install step to launch.
    /// Empty on every non-Android target.
    #[serde(default)]
    pub application_id: String,
    /// `debug` or `release` on Android, empty everywhere else.
    #[serde(default)]
    pub signed: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play: Option<android::play::Summary>,
    /// Bytes of what ships: the ZIP, or for the web the one `.html`.
    pub size: u64,
    /// True when nothing changed and the previous output was reused.
    /// Only Android sets this; other targets always rebuild.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cached: bool,
    /// Things the build did that whoever ships it should know, such as a
    /// web page made much bigger by a script language's runtime.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// What the build folder is called. The platform is in the name because one
/// output folder holds a build per platform, and three folders called the
/// same thing would be three chances to ship the wrong one.
pub fn build_name(project: &Project, target: &Target) -> String {
    format!("{} ({})", project::folder_name(&project.name), target.label)
}

/// Builds `project` for `target` into a folder under `parent`, replacing a
/// previous build for the same platform.
///
/// Scripts are shipped as the libraries the editor already built for that
/// platform, so whoever calls this compiles them first: a script with no
/// library is an error here rather than an actor that quietly does nothing in
/// the shipped game.
pub fn build(
    project: &Project,
    project_dir: &Path,
    target: &'static Target,
    player: &Path,
    parent: &Path,
    options: BuildOptions,
) -> Result<Build, String> {
    check_checkpoint_target(project, target, options.dedicated)?;
    let prepared;
    let project = if project.checkpoint.is_some() {
        prepared = crate::checkpoint_room::prepare(project, project_dir)?;
        &prepared
    } else {
        project
    };
    pack::validate_native_physics_target(project, !target.is_web() && !target.is_android())?;
    crate::terrain::store::check_supports(project, Some(project_dir))?;
    if options.dedicated {
        check_dedicated(project, target)?;
        if options.plugins.iter().any(|p| p.entry.tier == "adapter") {
            return Err(
                "Dedicated servers need portable plugins: remove native engine adapters first"
                    .into(),
            );
        }
    }
    if options.play_bundle {
        android::play::check_project(project, target.triple)?;
    }
    if let Ok(assets) = project_dir.join(project::ASSETS_DIR).canonicalize()
        && parent
            .ancestors()
            .find_map(|dir| dir.canonicalize().ok())
            .is_some_and(|dir| dir.starts_with(assets))
    {
        return Err(
            "Build destination is inside the game assets: choose an output folder outside assets"
                .into(),
        );
    }
    if project.checkpoint.is_some() {
        return checkpoint::build_room(project, project_dir, target, player, parent, options);
    }
    check_script_languages(project, target)?;
    check_score_target(project, target)?;
    for scene in &project.scenes {
        let soundscape = &scene.world.soundscape;
        check_soundscape_audio(soundscape, project_dir)
            .map_err(|reason| format!("{}: {reason}", scene.name))?;
        if let Some(score) = &soundscape.score {
            crate::build_control::step("Checking score stems")?;
            score
                .load(project_dir)
                .map_err(|reason| format!("{}: {reason}", scene.name))?;
        }
    }
    if target.is_web() {
        return build_web(project, project_dir, target, player, parent, &options);
    }
    if target.is_android() {
        return build_android(project, project_dir, target, player, parent, options);
    }
    let fast = options.fast;
    crate::build_control::step("Checking shaders")?;
    let shaders = check_shaders(project, project_dir)?;
    let output = if options.dedicated {
        format!(
            "{} ({} server)",
            project::folder_name(&project.name),
            target.label
        )
    } else {
        build_name(project, target)
    };
    let staging = options
        .dedicated
        .then(|| ExportStaging::new(parent, &output))
        .transpose()?;
    let root = staging
        .as_ref()
        .map_or(parent, |stage| stage.root.as_path());
    let dir = root.join(&output);
    clear_build_dir(&dir)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(dir.join(BUILD_MARKER), target.triple)
        .map_err(|error| format!("{}: {error}", dir.display()))?;

    let name = project::folder_name(&project.name);
    let layout = if options.dedicated {
        server_layout(&dir, target)?
    } else {
        layout(&dir, &name, target)?
    };
    std::fs::copy(player, &layout.player).map_err(|e| {
        format!(
            "couldn't copy the player {} -> {}: {e}",
            player.display(),
            layout.player.display()
        )
    })?;
    // Copying a file doesn't carry its mode everywhere, and a game nobody can
    // execute isn't one.
    make_executable(&layout.player)?;
    // The DLSS redistributable, when the staged player carries it: the DLLs
    // live beside the player payload, and ship beside the built one.
    let dlss = !options.dedicated && copy_dlss_redistributable(player, &layout.player)?;

    let game = layout.game.clone();
    std::fs::create_dir_all(&game).map_err(|e| format!("{}: {e}", game.display()))?;
    let game_pack = pack_for_export(
        project,
        project_dir,
        target,
        options.plugins.iter().map(|p| p.entry.clone()).collect(),
        options.sdr_only || options.dedicated,
        options.seal_workbench || options.dedicated,
    )?;
    game_pack.write(&pack::pack_path(&game))?;

    crate::build_control::step("Copying game assets")?;
    let assets = copy_assets(project_dir, &game)?;
    copy_plugins(&options.plugins, &game)?;
    copy_plugin_data(&options.plugins, project_dir, &game)?;
    copy_extras(&options.extras, &game)?;
    crate::build_control::step("Baking sprite atlas")?;
    let atlas = bake_sprite_atlas(&project.scenes, project_dir, &game, DESKTOP_ATLAS)?;
    crate::build_control::step("Baking sky")?;
    let sky = bake_sky(project, project_dir, &game)?;
    copy_probes(project, project_dir, &game)?;
    crate::build_control::step("Packing terrain and scripts")?;
    copy_terrain(project, project_dir, &game)?;
    let scripts = copy_scripts(project, project_dir, &game, target)?;
    let compiled = if fast {
        copy_logic(project_dir, &game, target)?;
        true
    } else {
        false
    };
    if !options.dedicated {
        ship_dense(project, project_dir, &game)?;
    }
    crate::captured::leaks(project_dir, &game)?;

    if !options.dedicated {
        let icons = distribution::Icons::load(project_dir, &project.icon)?;
        decorate(project, target, &layout, &icons)?;
    }
    let archive = root.join(format!("{output}.zip"));
    crate::build_control::step("Creating shareable archive")?;
    distribution::archive(&dir, &archive, &layout.executables)?;
    let size = file_size(&archive);
    let (dir, binary, archive) = if let Some(staging) = staging {
        crate::build_control::step("Saving dedicated server build")?;
        staging.publish(parent, &output)?;
        let dir = parent.join(&output);
        let binary = dir.join(server_binary(target));
        (dir, binary, parent.join(format!("{output}.zip")))
    } else {
        (dir, layout.binary, archive)
    };

    Ok(Build {
        dir,
        binary,
        archive,
        size,
        target: target.triple,
        assets,
        scripts,
        compiled,
        atlas,
        shaders,
        sky,
        dlss,
        application_id: String::new(),
        signed: String::new(),
        play: None,
        cached: false,
        warnings: Vec::new(),
    })
}

/// Copies the DLSS redistributable beside a built player, when the staged
/// player carries it. The SDK is fetched per clone (`just dlss-sdk`), so a
/// DLSS build stages its DLLs beside the player payload (`just player-dlss`
/// copies them there); a build then carries them beside its own player, and
/// the run-time probe picks them up. Answers whether anything rode along -
/// missing DLLs are not an error, the game just falls back to TAA.
///
/// Windows carries `nvngx_dlss.dll` (plus `nvngx_dlssd.dll` for ray
/// reconstruction); Linux carries `libnvidia-ngx-dlss.so.*` (plus the
/// `dlssd` twin). Frame generation (`dlssg`) stays behind: nothing here
/// uses it. A license blurb beside the player (`DLSS_LICENSE.txt`,
/// the section 9.5 text the SDK license asks shippers to include) rides too.
fn copy_dlss_redistributable(player: &Path, built: &Path) -> Result<bool, String> {
    let Some(payload_dir) = player.parent() else {
        return Ok(false);
    };
    let Some(built_dir) = built.parent() else {
        return Ok(false);
    };
    let mut carried = false;
    let mut entries: Vec<String> = Vec::new();
    if let Ok(listing) = std::fs::read_dir(payload_dir) {
        for entry in listing.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();
            let dll = dlss_binary(&lower)
                || lower == "dlss_license.txt"
                || lower == "nvngx_license.txt"
                || lower == "license.dlss.txt";
            if dll {
                entries.push(name);
            }
        }
    }
    entries.sort();
    for name in entries {
        let from = payload_dir.join(&name);
        // Directories named like a DLL never ride; only files do.
        if !from.is_file() {
            continue;
        }
        let to = built_dir.join(&name);
        // The player copy above already made the dir, but a macOS bundle
        // lays the player two levels deep; make sure either way.
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::copy(&from, &to)
            .map_err(|e| format!("{} -> {}: {e}", from.display(), to.display()))?;
        if dlss_binary(&name.to_ascii_lowercase()) {
            carried = true;
        }
        // Linux players run through a wrapper that must stay executable,
        // and the .so files need no such bit; DLLs never need it either.
    }
    Ok(carried)
}

/// A DLSS super-resolution or ray-reconstruction binary, lowercased:
/// exactly what the probe can load, and nothing else (frame generation
/// stays behind).
fn dlss_binary(lower: &str) -> bool {
    lower == "nvngx_dlss.dll"
        || lower == "nvngx_dlssd.dll"
        || (!lower.ends_with(".debug")
            && (lower.starts_with("libnvidia-ngx-dlss.so")
                || lower.starts_with("libnvidia-ngx-dlssd.so")))
}

/// Web builds stage the same game files for offline and hosted pages.
/// Both run the VM and render in SDR.
fn build_web(
    project: &Project,
    project_dir: &Path,
    target: &'static Target,
    player: &Path,
    parent: &Path,
    options: &BuildOptions,
) -> Result<Build, String> {
    let plugins = &options.plugins;
    let extras = &options.extras;
    crate::build_control::step("Checking shaders")?;
    let shaders = check_shaders(project, project_dir)?;
    let glue_path = player.with_file_name(crate::web_build::PLAYER_GLUE);
    let player_wasm = std::fs::read(player).map_err(|e| format!("{}: {e}", player.display()))?;
    let player_glue =
        std::fs::read(&glue_path).map_err(|e| format!("{}: {e}", glue_path.display()))?;

    let dir = parent.join(build_name(project, target));
    clear_build_dir(&dir)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(dir.join(BUILD_MARKER), target.triple)
        .map_err(|error| format!("{}: {error}", dir.display()))?;

    let game = dir.join(".game");
    std::fs::create_dir_all(&game).map_err(|e| format!("{}: {e}", game.display()))?;
    let game_pack = pack_for_export(
        project,
        project_dir,
        target,
        plugins.iter().map(|p| p.entry.clone()).collect(),
        true,
        options.seal_workbench,
    )?;
    game_pack.write(&pack::pack_path(&game))?;
    crate::build_control::step("Copying game assets")?;
    let assets = copy_assets(project_dir, &game)?;
    crate::build_control::step("Baking sprite atlas")?;
    // The atlas loads at boot. Keep later scenes' sprites out of that download.
    let scenes = if options.stream_scenes.is_some() {
        project
            .scene(&project.boot_scene_id())
            .map(std::slice::from_ref)
            .unwrap_or_default()
    } else {
        &project.scenes
    };
    let atlas = bake_sprite_atlas(scenes, project_dir, &game, WEB_ATLAS)?;
    crate::build_control::step("Baking sky")?;
    let sky = bake_sky(project, project_dir, &game)?;
    copy_probes(project, project_dir, &game)?;
    crate::build_control::step("Packing terrain and scripts")?;
    copy_terrain(project, project_dir, &game)?;
    let scripts = copy_scripts(project, project_dir, &game, target)?;
    let warnings = runtime_warnings(project, &game);
    copy_plugins(plugins, &game)?;
    copy_plugin_data(plugins, project_dir, &game)?;
    copy_extras(extras, &game)?;
    ship_dense(project, project_dir, &game)?;
    crate::captured::leaks(project_dir, &game)?;

    let mut paths = Vec::new();
    distribution::collect_files(&game, &mut paths)?;
    let mut files = Vec::new();
    for path in paths {
        let relative = path
            .strip_prefix(&game)
            .map_err(|_| format!("{} is outside the game folder", path.display()))?;
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        files.push((crate::vfs::key(relative), bytes));
    }
    files.sort();
    let icons = distribution::Icons::load(project_dir, &project.icon)?;
    crate::build_control::step("Packaging web page")?;
    let page = crate::web_build::Page {
        title: &project.name,
        icon: &icons.png,
        player_wasm,
        player_glue,
        files,
    };
    let (html, parts_size) = match &options.stream_scenes {
        None => (crate::web_build::page(page)?, 0),
        #[cfg(target_arch = "wasm32")]
        Some(_) => {
            return Err("Hosted Web builds require the desktop exporter: build on desktop".into());
        }
        #[cfg(not(target_arch = "wasm32"))]
        Some(shared) => {
            crate::build_control::step("Tracking scene dependencies")?;
            crate::web_build::stream::write(page, &game_pack, project_dir, &dir, shared)?
        }
    };
    std::fs::remove_dir_all(&game).map_err(|e| format!("{}: {e}", game.display()))?;

    let binary = dir.join(format!("{}.html", project::folder_name(&project.name)));
    std::fs::write(&binary, &html).map_err(|e| format!("{}: {e}", binary.display()))?;
    let archive = parent.join(format!("{}.zip", build_name(project, target)));
    crate::build_control::step("Creating shareable archive")?;
    distribution::archive(&dir, &archive, &[])?;

    Ok(Build {
        dir,
        size: file_size(&binary) + parts_size,
        binary,
        archive,
        target: target.triple,
        assets,
        scripts,
        compiled: false,
        atlas,
        shaders,
        sky,
        // No DLSS in a browser: WebGPU has no SDK path.
        dlss: false,
        application_id: String::new(),
        signed: String::new(),
        play: None,
        cached: false,
        warnings,
    })
}

/// An Android build: the same game-folder staging desktop and web share,
/// then APK assembly straight from the installed SDK build-tools (see
/// `android`). `runtime_so` is the NDK cross-build of `blockloom-runtime`
/// the caller resolved - the APK's `lib/<abi>/` entry everything runs
/// through. Scripts and native logic ride beside it as more `.so` files;
/// whoever calls this compiled them first, same as every other target.
fn build_android(
    project: &Project,
    project_dir: &Path,
    target: &'static Target,
    runtime_so: &Path,
    parent: &Path,
    options: BuildOptions,
) -> Result<Build, String> {
    let config = android::load();
    build_android_with_config(
        project,
        project_dir,
        target,
        runtime_so,
        parent,
        options,
        &config,
    )
}

// Seven params because the test seam takes what production loads globally;
// splitting the struct up further would just move the list.
#[allow(clippy::too_many_arguments)]
fn build_android_with_config(
    project: &Project,
    project_dir: &Path,
    target: &'static Target,
    runtime_so: &Path,
    parent: &Path,
    options: BuildOptions,
    config: &android::AppConfig,
) -> Result<Build, String> {
    let play = options.play_bundle;
    let name = if play {
        format!(
            "{} (Google Play{} {})",
            project::folder_name(&project.name),
            if project.android.headset { " XR" } else { "" },
            project.android.version_code
        )
    } else {
        build_name(project, target)
    };
    let dir = parent.join(&name);
    // Fast path first: when nothing changed the previous APK is still good,
    // so skip staging, baking and signing entirely. No passwords needed in
    // that case since nothing signs.
    if !play
        && let Some(cached) = android_cached_build(
            project,
            project_dir,
            target,
            runtime_so,
            &options,
            config,
            &dir,
        )
    {
        return Ok(cached);
    }
    let (ready, note) = android::readiness_for_config(config, target.triple);
    if !ready {
        return Err(format!("Can't build for {} yet: {note}", target.label));
    }
    // The key before anything expensive: a release row with no password
    // stops the build now, not after minutes of baking.
    let signing = android::resolve_signing(
        &project.android,
        options.store_pass.as_deref(),
        options.key_pass.as_deref(),
    )?;
    if signing.release
        && signing.keystore.canonicalize().is_ok_and(|key| {
            [project_dir.join(project::ASSETS_DIR), dir.clone()]
                .iter()
                .any(|root| root.canonicalize().is_ok_and(|path| key.starts_with(path)))
        })
    {
        return Err("The upload key is inside the game's assets or output: move it to a private folder before building".into());
    }
    let staging = ExportStaging::new(parent, &name)?;
    let build_root = &staging.root;
    let dir = build_root.join(&name);
    if !runtime_so.is_file() {
        return Err(format!(
            "The runtime library {} is missing, so there is nothing to run.",
            runtime_so.display()
        ));
    }
    // Resolve the tools before staging anything: a missing binary stops
    // the build now, not after minutes of baking.
    let tools = android::apk_tools_for(config)?;

    crate::build_control::step("Checking shaders")?;
    let shaders = check_shaders(project, project_dir)?;
    clear_build_dir(&dir)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(dir.join(BUILD_MARKER), target.triple)
        .map_err(|error| format!("{}: {error}", dir.display()))?;

    // The staged game folder becomes the APK's `assets/`, read through
    // Bevy's Android asset reader rather than the disk.
    let game = dir.join("assets");
    std::fs::create_dir_all(&game).map_err(|e| format!("{}: {e}", game.display()))?;
    write_engine_license(&game)?;
    let game_pack = pack_for_export(
        project,
        project_dir,
        target,
        options.plugins.iter().map(|p| p.entry.clone()).collect(),
        true,
        options.seal_workbench,
    )?;
    game_pack.write(&pack::pack_path(&game))?;

    crate::build_control::step("Copying game assets")?;
    let assets = copy_assets(project_dir, &game)?;
    crate::build_control::step("Baking sprite atlas")?;
    let atlas = bake_sprite_atlas(&project.scenes, project_dir, &game, ANDROID_ATLAS)?;
    crate::build_control::step("Baking sky")?;
    let sky = bake_sky(project, project_dir, &game)?;
    copy_probes(project, project_dir, &game)?;
    crate::build_control::step("Packing terrain and scripts")?;
    copy_terrain(project, project_dir, &game)?;
    copy_plugins(&options.plugins, &game)?;
    copy_plugin_data(&options.plugins, project_dir, &game)?;
    copy_extras(&options.extras, &game)?;
    let scripts = android::modules::Modules::plan(project)?.stage(project_dir, &game)?;
    ship_dense(project, project_dir, &game)?;
    crate::captured::leaks(project_dir, &game)?;
    let mut native_libs =
        android_native_libs(project, project_dir, target, runtime_so, options.fast)?;
    if play && let Some(x64) = &options.play_x64_runtime {
        let emulator = self::target(android::EMULATOR_TRIPLE)
            .ok_or("Android x64 target missing: reinstall Blockloom")?;
        native_libs.extend(android_native_libs(
            project,
            project_dir,
            emulator,
            x64,
            options.fast,
        )?);
    }
    if project.android.headset {
        let mut loader = |triple| -> Result<(), String> {
            let abi = android::abi(triple).ok_or("Unknown headset ABI: select Android")?;
            native_libs.push((abi.into(), android::openxr_loader(triple)?));
            Ok(())
        };
        loader(target.triple)?;
        if play && options.play_x64_runtime.is_some() {
            loader(android::EMULATOR_TRIPLE)?;
        }
    }
    android::native::prepare(
        &mut native_libs,
        config,
        project.multiplayer.enabled,
        project.android.headset,
    )?;
    if signing.release {
        let marker = game.join(android::RELEASE_MARKER);
        std::fs::create_dir_all(marker.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(marker, b"1").map_err(|e| e.to_string())?;
    }
    if options.fast {
        let marker = game.join(android::LOGIC_MARKER);
        std::fs::create_dir_all(marker.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(marker, b"1").map_err(|e| e.to_string())?;
    }

    let manifest = android::export_manifest(
        &project.android,
        &project.name,
        project.multiplayer.enabled,
        play,
    )?;
    let icons = android::launcher_icons(project_dir, &project.icon)?;
    let contents = android::ApkContents {
        manifest,
        icons,
        assets_dir: game,
        native_libs,
    };
    let ext = if play { "aab" } else { "apk" };
    let binary = dir.join(format!("{}.{ext}", project::folder_name(&project.name)));
    let work = dir.join("apk-work");
    let mut warnings = Vec::new();
    let mut summary = None;
    let size = if play {
        let delivery = android::play::Delivery {
            app: project.android.application_id.trim(),
            asset_packs: options.play_asset_packs,
        };
        let report = android::play::assemble(
            &contents, &work, &tools, config, &signing, &binary, delivery,
        )?;
        let icon = distribution::Icons::load(project_dir, &project.icon)?;
        std::fs::write(dir.join("play-icon.png"), icon.png).map_err(|e| e.to_string())?;
        summary = Some(report.write(&binary, &project.android, project.multiplayer.enabled)?);
        warnings = report.warnings;
        report.bytes
    } else {
        let size = android::assemble_apk(&contents, &work, &tools, &signing, &binary)?.size;
        android::verify_apk(&tools, &binary)?;
        size
    };
    std::fs::remove_dir_all(&work).map_err(|e| e.to_string())?;
    std::fs::remove_dir_all(dir.join("assets")).map_err(|e| e.to_string())?;
    let archive = build_root.join(format!("{name}.zip"));
    crate::build_control::step("Creating shareable archive")?;
    android::archive(&dir, &archive)?;
    crate::build_control::step("Saving Android build")?;
    staging.publish(parent, &name)?;
    let dir = parent.join(&name);
    let binary = dir.join(binary.file_name().unwrap());
    let archive = parent.join(format!("{name}.zip"));
    if options.remember_passwords
        && signing.release
        && let Err(error) = android::remember_signing(
            &project.android,
            Some(&signing.store_pass),
            Some(&signing.key_pass),
        )
    {
        warnings.push(format!(
            "Game signed but passwords could not be saved: {error}"
        ));
    }

    let built = Build {
        dir: dir.clone(),
        binary: binary.clone(),
        archive: archive.clone(),
        size,
        target: target.triple,
        assets,
        scripts,
        compiled: options.fast,
        atlas,
        shaders,
        sky,
        dlss: false,
        application_id: project.android.application_id_for(&project.name)?,
        signed: signing.label().into(),
        play: summary,
        cached: false,
        warnings,
    };
    if play {
        return Ok(built);
    }
    write_android_cache(
        &dir,
        project,
        project_dir,
        target,
        runtime_so,
        &options,
        config,
        &built,
    );
    Ok(built)
}

/// Build and verify beside the destination. A failed export leaves the last release intact.
struct ExportStaging {
    root: PathBuf,
}

impl ExportStaging {
    fn check(parent: &Path, name: &str) -> Result<(), String> {
        let output = parent.join(name);
        if output.is_symlink() || (output.exists() && !output.join(BUILD_MARKER).is_file()) {
            return Err(format!(
                "{} is not a Blockloom build: choose a different destination",
                output.display()
            ));
        }
        let archive = parent.join(format!("{name}.zip"));
        if archive.is_symlink() || (archive.exists() && (!archive.is_file() || !output.is_dir())) {
            return Err(format!(
                "{} is already in use: choose a different destination",
                archive.display()
            ));
        }
        Ok(())
    }

    fn new(parent: &Path, name: &str) -> Result<Self, String> {
        Self::check(parent, name)?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let root = parent.join(format!(".export-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).map_err(|e| e.to_string())?;
        Ok(Self { root })
    }

    fn publish(self, parent: &Path, name: &str) -> Result<(), String> {
        Self::check(parent, name)?;
        let dir = parent.join(name);
        let archive = parent.join(format!("{name}.zip"));
        // Keep the backups outside scratch so even a failed rollback cannot erase them.
        let previous = self.root.with_extension("previous");
        let old_zip = self.root.with_extension("previous-zip");
        let rename = |from: &Path, to: &Path| {
            std::fs::rename(from, to).map_err(|e| {
                format!(
                    "Couldn't move {} to {} ({e}): check the destination and retry",
                    from.display(),
                    to.display()
                )
            })
        };
        if dir.exists() {
            rename(&dir, &previous)?;
        }
        let install = || {
            if archive.exists() {
                rename(&archive, &old_zip)?;
            }
            rename(&self.root.join(name), &dir)?;
            if let Err(e) = rename(&self.root.join(format!("{name}.zip")), &archive) {
                rename(&dir, &self.root.join(name))?;
                return Err(e);
            }
            Ok(())
        };
        if let Err(e) = install() {
            if previous.exists() {
                rename(&previous, &dir)?;
            }
            if old_zip.exists() {
                rename(&old_zip, &archive)?;
            }
            return Err(e);
        }
        let _ = std::fs::remove_dir_all(previous);
        let _ = std::fs::remove_file(old_zip);
        Ok(())
    }
}

impl Drop for ExportStaging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The fingerprint sidecar in an Android output dir. Rebuilding deletes the
/// dir, so a missing file just means a first build.
const ANDROID_FINGERPRINT_FILE: &str = ".blockloom-android-fingerprint.json";

/// What a cache hit returns without rebuilding: the counts a fresh build
/// would have reported, plus the fingerprint they were built from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
struct AndroidBuildCache {
    fingerprint: String,
    apk_sha256: String,
    archive_sha256: String,
    assets: usize,
    scripts: usize,
    compiled: bool,
    atlas: usize,
    shaders: usize,
    sky: bool,
    application_id: String,
    signed: String,
}

/// The previous APK when nothing changed: its fingerprint still matches and
/// both outputs still match. Passwords are not needed since nothing
/// signs; a missing file is not an error, just a rebuild.
fn android_cached_build(
    project: &Project,
    project_dir: &Path,
    target: &'static Target,
    runtime_so: &Path,
    options: &BuildOptions,
    config: &android::AppConfig,
    dir: &Path,
) -> Option<Build> {
    let wanted = android_build_fingerprint(
        project,
        project_dir,
        target,
        runtime_so,
        options,
        config,
        dir,
    )
    .ok()?;
    let text = std::fs::read_to_string(dir.join(ANDROID_FINGERPRINT_FILE)).ok()?;
    let cache: AndroidBuildCache = serde_json::from_str(&text).ok()?;
    if cache.fingerprint != wanted {
        return None;
    }
    let apk_name = format!("{}.apk", project::folder_name(&project.name));
    let binary = dir.join(&apk_name);
    let archive = dir
        .parent()
        .map(|parent| parent.join(format!("{}.zip", build_name(project, target))))
        .unwrap_or_else(|| dir.join("build.zip"));
    if !binary.is_file()
        || !archive.is_file()
        || android::play::digest(&binary).ok()? != cache.apk_sha256
        || android::play::digest(&archive).ok()? != cache.archive_sha256
    {
        return None;
    }
    Some(Build {
        dir: dir.to_path_buf(),
        binary,
        archive,
        size: file_size(&dir.join(&apk_name)),
        target: target.triple,
        assets: cache.assets,
        scripts: cache.scripts,
        compiled: cache.compiled,
        atlas: cache.atlas,
        shaders: cache.shaders,
        sky: cache.sky,
        dlss: false,
        application_id: cache.application_id,
        signed: cache.signed,
        play: None,
        cached: true,
        warnings: Vec::new(),
    })
}

/// Records a fresh Android build for the next launch to reuse. Best effort:
/// a write failure just means the next build rebuilds.
#[allow(clippy::too_many_arguments)]
fn write_android_cache(
    dir: &Path,
    project: &Project,
    project_dir: &Path,
    target: &Target,
    runtime_so: &Path,
    options: &BuildOptions,
    config: &android::AppConfig,
    built: &Build,
) {
    let Ok(fingerprint) = android_build_fingerprint(
        project,
        project_dir,
        target,
        runtime_so,
        options,
        config,
        dir,
    ) else {
        return;
    };
    let (Ok(apk_sha256), Ok(archive_sha256)) = (
        android::play::digest(&built.binary),
        android::play::digest(&built.archive),
    ) else {
        return;
    };
    let cache = AndroidBuildCache {
        fingerprint,
        apk_sha256,
        archive_sha256,
        assets: built.assets,
        scripts: built.scripts,
        compiled: built.compiled,
        atlas: built.atlas,
        shaders: built.shaders,
        sky: built.sky,
        application_id: built.application_id.clone(),
        signed: built.signed.clone(),
    };
    if let Ok(text) = serde_json::to_string_pretty(&cache) {
        let _ = std::fs::write(dir.join(ANDROID_FINGERPRINT_FILE), text);
    }
}

/// What an Android APK is built from, as one hash. Project JSON covers
/// blocks and settings; the file walk covers assets on disk; native lib
/// mtimes cover the compiled inputs; toolchain and NDK cover the tools.
/// Passwords never land here since they do not change the bytes.
#[allow(clippy::too_many_arguments)]
fn android_build_fingerprint(
    project: &Project,
    project_dir: &Path,
    target: &Target,
    runtime_so: &Path,
    options: &BuildOptions,
    config: &android::AppConfig,
    output_dir: &Path,
) -> Result<String, String> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let project_json =
        serde_json::to_string(project).map_err(|e| format!("couldn't hash the project: {e}"))?;
    project_json.hash(&mut hasher);
    target.triple.hash(&mut hasher);
    options.fast.hash(&mut hasher);
    // A plugin's package is named by its content hash.
    for plugin in &options.plugins {
        plugin.entry.id.hash(&mut hasher);
        plugin.entry.hash.hash(&mut hasher);
    }
    // Hook output is restaged on every build, so its bytes count, not its mtimes.
    for extra in &options.extras {
        extra.to.hash(&mut hasher);
        std::fs::read(&extra.from)
            .unwrap_or_default()
            .hash(&mut hasher);
    }
    hash_file_meta(&mut hasher, runtime_so);
    serde_json::to_string(&crate::dense::Shelf::load(project_dir))
        .unwrap_or_default()
        .hash(&mut hasher);
    let scripts = android::modules::Modules::plan(project)?;
    for relative in scripts.native {
        let library = script::library_path_for(project_dir, relative, Some(target.triple));
        hash_file_meta(&mut hasher, &library);
    }
    for module in scripts.wasm.keys() {
        hash_file_meta(&mut hasher, &project_dir.join(module));
    }
    if options.fast {
        hash_file_meta(
            &mut hasher,
            &codegen::library_path_for(project_dir, Some(target.triple)),
        );
    }
    hash_project_files(&mut hasher, project_dir, output_dir)?;
    // Toolchain moves rebuild the runtime first, whose mtime then busts
    // this too; still hash them so a tools-only change is caught directly.
    script::toolchain_version()
        .unwrap_or_default()
        .hash(&mut hasher);
    "android-apk-v3".hash(&mut hasher);
    android::PLATFORM.hash(&mut hasher);
    android::BUILD_TOOLS.hash(&mut hasher);
    options.seal_workbench.hash(&mut hasher);
    if !project.android.keystore.is_empty() {
        hash_file_meta(&mut hasher, Path::new(&project.android.keystore));
    }
    android::ndk_revision(config).hash(&mut hasher);
    config.sdk_path.hash(&mut hasher);
    config.ndk_path.hash(&mut hasher);
    Ok(format!("{:016x}", hasher.finish()))
}

/// A file's identity for the fingerprint: its bytes when small enough to
/// hash cheaply are ideal, but mtime plus size is enough here since the
/// runtime and script stamps already guard content. Missing hashes as
/// missing so a first build never hits.
fn hash_file_meta(hasher: &mut std::collections::hash_map::DefaultHasher, path: &Path) {
    match std::fs::metadata(path) {
        Ok(meta) => {
            path.to_string_lossy().hash(&mut *hasher);
            meta.len().hash(&mut *hasher);
            if let Ok(mtime) = meta.modified()
                && let Ok(age) = mtime.duration_since(std::time::UNIX_EPOCH)
            {
                age.as_secs().hash(&mut *hasher);
                age.subsec_nanos().hash(&mut *hasher);
            }
        }
        Err(_) => {
            path.to_string_lossy().hash(&mut *hasher);
            "missing".hash(&mut *hasher);
        }
    }
}

/// Every file under the project folder, sorted, minus the script build
/// cache, staged hook output and the output dir. Host Play builds touch that cache constantly;
/// the triple libs above already cover what Android ships. The output dir
/// is skipped since a previous APK inside the project would bust every
/// fingerprint on its own mtime.
fn hash_project_files(
    hasher: &mut std::collections::hash_map::DefaultHasher,
    project_dir: &Path,
    output_dir: &Path,
) -> Result<(), String> {
    let build_cache = project_dir.join(".blockloom").join("build");
    let cooked = project_dir.join(".blockloom").join("cooked");
    let mut files: Vec<(String, u64, u64, u32)> = Vec::new();
    let mut stack = vec![project_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if dir.starts_with(&build_cache) || dir.starts_with(&cooked) || dir.starts_with(output_dir)
        {
            continue;
        }
        let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_symlink() {
                if path.starts_with(project_dir.join(project::ASSETS_DIR)) {
                    return Err(format!(
                        "Linked asset {}: copy the file into the project",
                        path.display()
                    ));
                }
                continue;
            }
            if path.starts_with(&build_cache)
                || path.starts_with(&cooked)
                || path.starts_with(output_dir)
            {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let Ok(relative) = path.strip_prefix(project_dir) else {
                continue;
            };
            let (len, secs, nanos) = match std::fs::metadata(&path) {
                Ok(meta) => {
                    let (secs, nanos) = meta
                        .modified()
                        .ok()
                        .and_then(|mtime| mtime.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|age| (age.as_secs(), age.subsec_nanos()))
                        .unwrap_or((0, 0));
                    (meta.len(), secs, nanos)
                }
                Err(_) => continue,
            };
            files.push((
                relative.to_string_lossy().replace('\\', "/"),
                len,
                secs,
                nanos,
            ));
        }
    }
    files.sort();
    for (relative, len, secs, nanos) in files {
        relative.hash(&mut *hasher);
        len.hash(&mut *hasher);
        secs.hash(&mut *hasher);
        nanos.hash(&mut *hasher);
    }
    Ok(())
}

/// Every script's prebuilt `.so` for `target`, runtime first: the exact
/// files the APK packs under `lib/<abi>/`. A script nobody compiled for
/// the target stops the build here, the way `copy_scripts` does.
fn android_native_libs(
    project: &Project,
    project_dir: &Path,
    target: &Target,
    runtime_so: &Path,
    fast: bool,
) -> Result<Vec<(String, PathBuf)>, String> {
    let abi = android::abi(target.triple)
        .ok_or_else(|| format!("{} isn't an Android target", target.triple))?
        .to_string();
    let triple = Some(target.triple);
    let mut libs = vec![(abi.clone(), runtime_so.to_path_buf())];
    for relative in android::modules::Modules::plan(project)?.native {
        let library = script::library_path_for(project_dir, relative, triple);
        if !library.is_file() {
            return Err(format!(
                "{relative} hasn't been built for {}, so the game would ship without it",
                target.label
            ));
        }
        libs.push((abi.clone(), library));
    }
    if fast {
        let logic = crate::codegen::library_path_for(project_dir, triple);
        if !logic.is_file() {
            return Err(format!(
                "the blocks haven't been compiled for {}, so a fast build can't be made",
                target.label
            ));
        }
        libs.push((abi, logic));
    }
    Ok(libs)
}

/// A byte count the way the Build dialog says it.
pub fn size_text(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.0} KB", b as f64 / 1024.0),
        b => format!("{b} bytes"),
    }
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0)
}

/// Validates every `.wesl` surface file the project's looks draw with, the
/// way the GPU will compile it. The player warms its pipelines before its
/// first frame, so a file that won't compile has to stop the build here
/// rather than reach a player's screen.
pub fn check_shaders(project: &Project, project_dir: &Path) -> Result<usize, String> {
    if let Some(graph) = &project.simulation {
        graph
            .compile()
            .map_err(|e| format!("Simulation graph: {e}"))?;
    }
    // Per scene, since a 2D scene and a 3D scene check against different heads.
    let mut sources: Vec<(&str, bool)> = Vec::new();
    for scene in &project.scenes {
        crate::build_control::check()?;
        let dim3 = scene.world.mode.is_3d();
        for actor in &scene.actors {
            let Some(material) = actor.components.material() else {
                continue;
            };
            let Some(shader) = material.shader.as_ref() else {
                continue;
            };
            let source = shader.source.trim();
            if source.is_empty()
                || sources
                    .iter()
                    .any(|(known, d)| *known == source && *d == dim3)
            {
                continue;
            }
            sources.push((source, dim3));
        }
    }
    sources.sort_unstable();
    sources.dedup();
    let mut errors = Vec::new();
    for (source, dim3) in &sources {
        let verdict = crate::assets::resolve(project_dir, source)
            .ok_or_else(|| "isn't a path in this project".to_string())
            .and_then(|full| {
                std::fs::read_to_string(&full).map_err(|error| format!("couldn't be read: {error}"))
            })
            .and_then(|text| crate::material::check_surface_wesl(&text, *dim3));
        if let Err(error) = verdict {
            errors.push(format!("{source}: {error}"));
        }
    }
    if errors.is_empty() {
        Ok(sources.len())
    } else {
        Err(format!(
            "A surface shader doesn't compile, so the game wasn't built:\n{}",
            errors.join("\n")
        ))
    }
}

const BUILD_MARKER: &str = ".blockloom-build";

struct Layout {
    /// What the user launches: an executable, a Linux wrapper, or the binary
    /// inside a macOS app.
    binary: PathBuf,
    /// The native player copied from the payload.
    player: PathBuf,
    game: PathBuf,
    resources: PathBuf,
    executables: Vec<PathBuf>,
}

pub fn check_dedicated(project: &Project, target: &Target) -> Result<(), String> {
    check_checkpoint_target(project, target, true)?;
    if !is_host(target) {
        return Err(
            "Unsupported server platform: build on the desktop OS that will run this server".into(),
        );
    }
    if !project.multiplayer.enabled {
        return Err(
            "Multiplayer is disabled: turn on LAN multiplayer before building a server".into(),
        );
    }
    project.multiplayer.validate()?;
    crate::multiplayer::players::check_inputs(&project.settings.input)
}

pub fn server_binary(target: &Target) -> String {
    binary_name("blockloom-server", target)
}

fn write_engine_license(dir: &Path) -> Result<(), String> {
    std::fs::write(
        dir.join("Blockloom-LICENSE.txt"),
        include_bytes!("../../LICENSE"),
    )
    .map_err(|e| format!("Could not include the engine license ({e}): check the output folder"))
}

fn server_layout(dir: &Path, target: &Target) -> Result<Layout, String> {
    let player = dir.join(server_binary(target));
    let run = if target.windows {
        r".\blockloom-server.exe"
    } else {
        "./blockloom-server"
    };
    write_engine_license(dir)?;
    std::fs::write(dir.join("README.txt"), format!(
        "Start a private server from this folder on {}.\n\n{run} --game . --data ../world --bind 127.0.0.1:7777\n\n\
        For other devices, replace 127.0.0.1 with the server's reachable network address.\n\
        Use a separate save folder outside this build for each world. Share its join.txt\n\
        privately with players using matching game builds. Never distribute a live invite.\n\n\
        For a private relay, replace --bind and its address with --host-pass followed by\n\
        the path to your private host file. Do not send that file to guests. To run a\n\
        relay separately, see {run} --relay --help.\n\n\
        Type status, lock, unlock, kick <guest id> or stop. Run {run} --help for options.\n",target.label))
        .map_err(|e|format!("Could not write server instructions ({e}): check the output folder"))?;
    Ok(Layout {
        binary: player.clone(),
        player: player.clone(),
        game: pack::game_dir(dir),
        resources: dir.to_owned(),
        executables: vec![player],
    })
}

fn layout(dir: &Path, name: &str, target: &Target) -> Result<Layout, String> {
    if target.is_macos() {
        let contents = dir.join(format!("{name}.app")).join("Contents");
        let macos = contents.join("MacOS");
        let resources = contents.join("Resources");
        std::fs::create_dir_all(&macos).map_err(|e| format!("{}: {e}", macos.display()))?;
        std::fs::create_dir_all(&resources).map_err(|e| format!("{}: {e}", resources.display()))?;
        let player = macos.join(name);
        return Ok(Layout {
            binary: player.clone(),
            player: player.clone(),
            game: pack::game_dir(&resources),
            resources,
            executables: vec![player],
        });
    }
    if target.is_linux() {
        let wrapper = dir.join(name);
        let player = dir.join(".blockloom-player");
        return Ok(Layout {
            binary: wrapper.clone(),
            player: player.clone(),
            game: pack::game_dir(dir),
            resources: dir.to_path_buf(),
            executables: vec![wrapper, player],
        });
    }
    let player = dir.join(binary_name(name, target));
    Ok(Layout {
        binary: player.clone(),
        player: player.clone(),
        game: pack::game_dir(dir),
        resources: dir.to_path_buf(),
        executables: vec![player],
    })
}

fn decorate(
    project: &Project,
    target: &Target,
    layout: &Layout,
    icons: &distribution::Icons,
) -> Result<(), String> {
    let name = project::folder_name(&project.name);
    if target.windows {
        std::fs::write(layout.resources.join(format!("{name}.ico")), &icons.ico)
            .map_err(|error| format!("couldn't write the Windows icon: {error}"))?;
        return distribution::apply_windows_icon(&layout.player, &icons.ico);
    }
    if target.is_macos() {
        std::fs::write(layout.resources.join("GameIcon.icns"), &icons.icns)
            .map_err(|error| format!("couldn't write the macOS icon: {error}"))?;
        let contents = layout
            .resources
            .parent()
            .ok_or("the macOS app has no Contents folder")?;
        std::fs::write(contents.join("Info.plist"), info_plist(project, &name))
            .map_err(|error| format!("couldn't write Info.plist: {error}"))?;
        return std::fs::write(contents.join("PkgInfo"), "APPL????")
            .map_err(|error| format!("couldn't write PkgInfo: {error}"));
    }
    if target.is_linux() {
        std::fs::write(layout.resources.join(format!("{name}.png")), &icons.png)
            .map_err(|error| format!("couldn't write the Linux icon: {error}"))?;
        std::fs::write(
            &layout.binary,
            "#!/bin/sh\nHERE=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\nexec \"$HERE/.blockloom-player\" \"$@\"\n",
        )
        .map_err(|error| format!("couldn't write the Linux launcher: {error}"))?;
        make_executable(&layout.binary)?;
        let desktop = layout.resources.join(format!("{name}.desktop"));
        std::fs::write(&desktop, desktop_entry(&name))
            .map_err(|error| format!("couldn't write the Linux desktop launcher: {error}"))?;
        make_executable(&desktop)?;
    }
    Ok(())
}

fn info_plist(project: &Project, executable: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"https://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\"><dict>\n\
<key>CFBundleDisplayName</key><string>{}</string>\n\
<key>CFBundleExecutable</key><string>{}</string>\n\
<key>CFBundleIconFile</key><string>GameIcon</string>\n\
<key>CFBundleIdentifier</key><string>com.blockloom.game.{}</string>\n\
<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>\n\
<key>CFBundleName</key><string>{}</string>\n\
<key>CFBundlePackageType</key><string>APPL</string>\n\
<key>CFBundleShortVersionString</key><string>1.0</string>\n\
<key>CFBundleVersion</key><string>1</string>\n\
<key>NSHighResolutionCapable</key><true/>\n\
</dict></plist>\n",
        xml(&project.name),
        xml(executable),
        xml(&project.id),
        xml(&project.name),
    )
}

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn desktop_entry(name: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName={name}\nComment=Built with Blockloom\n\
Exec=sh -c 'cd \"$(dirname \"$1\")\" && exec \"./$(basename \"${{1%.desktop}}\")\"' sh %k\n\
Icon=./{name}.png\nTerminal=false\nCategories=Game;\n"
    )
}

fn copy_logic(project_dir: &Path, game: &Path, target: &Target) -> Result<(), String> {
    let library = codegen::library_path_for(project_dir, script_target(target));
    if !library.is_file() {
        return Err(format!(
            "the blocks haven't been compiled for {}, so a fast build can't be made",
            target.label
        ));
    }
    let build = script::build_dir(game);
    std::fs::create_dir_all(&build).map_err(|error| format!("{}: {error}", build.display()))?;
    let file = library
        .file_name()
        .ok_or_else(|| format!("{} has no file name", library.display()))?;
    let target = build.join(file);
    std::fs::copy(&library, &target)
        .map_err(|error| format!("{} -> {}: {error}", library.display(), target.display()))?;
    make_executable(&target)
}

fn binary_name(name: &str, target: &Target) -> String {
    if target.windows {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// Makes room for a fresh build. A folder that isn't a previous build is left
/// alone: this deletes things, and the only thing it may delete is its own
/// output.
fn clear_build_dir(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        return Ok(());
    }
    if !dir.join(BUILD_MARKER).is_file() && !pack::pack_path(&pack::game_dir(dir)).is_file() {
        return Err(format!(
            "{} is already there and isn't a built game, so it won't be replaced",
            dir.display()
        ));
    }
    std::fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

/// Copies the project's `assets/` into the build, minus the script sources -
/// what a built game runs is the library or module built from them, not the
/// `.rs` or `.py` - and minus the scene assets, which the pack already
/// carries embedded.
fn copy_assets(project_dir: &Path, game: &Path) -> Result<usize, String> {
    let from = project_dir.join(project::ASSETS_DIR);
    if !from.is_dir() {
        return Ok(0);
    }
    let scripts = script::scripts_dir(project_dir);
    // What was made from a capture and isn't in the game stays behind.
    let document = std::fs::read_to_string(pack::pack_path(game)).unwrap_or_default();
    let spare = crate::captured::spare(project_dir, &document);
    copy_tree(&from, &game.join(project::ASSETS_DIR), &|path| {
        !spare.contains(path) &&
        // Script sources stay behind; what a built game runs is the library or
        // the wasm module built from them. A `.wasm` script is that artifact,
        // so it ships.
        !(path.starts_with(&scripts)
            && path
                .to_str()
                .and_then(script::lang::Language::of)
                .is_some_and(|language| !language.is_prebuilt()))
            // Scene assets ride in the pack, wherever the tray keeps them.
            && !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(project::SCENE_EXTENSION))
    })
}

/// Largest sprite sheet a target bakes: the texture size every GPU it
/// runs on is sure to take, and a memory budget on phones.
pub const DESKTOP_ATLAS: u32 = 4096;
pub const WEB_ATLAS: u32 = 2048;
pub const ANDROID_ATLAS: u32 = 2048;

/// Bakes the project's Image looks into one sheet the player draws them out
/// of. The files still ship, since a block or a material can name them too.
/// Sprites too big to share a sheet stay out, and if the rest overflow one
/// sheet the biggest are dropped until they fit; one sprite alone gains
/// nothing, so it bakes no atlas at all.
fn bake_sprite_atlas(
    scenes: &[project::Scene],
    project_dir: &Path,
    game: &Path,
    sheet: u32,
) -> Result<usize, String> {
    use crate::pipeline;
    let mut sprites: Vec<(String, u64)> = Vec::new();
    for scene in scenes {
        for actor in &scene.actors {
            let Some(crate::scene::Visual::Image { path, .. }) = actor.visual() else {
                continue;
            };
            let Some(relative) = crate::assets::normalize(path) else {
                continue;
            };
            if sprites.iter().any(|(known, _)| *known == relative) {
                continue;
            }
            // A file that won't decode is left to fail the way it does in Play.
            let Some(full) = crate::assets::resolve(project_dir, &relative) else {
                continue;
            };
            let Ok((width, height)) = image::image_dimensions(&full) else {
                continue;
            };
            if width.max(height) > pipeline::ATLAS_SPRITE_MAX {
                continue;
            }
            sprites.push((relative, width as u64 * height as u64));
        }
    }
    // Smallest first, so dropping from the end drops the biggest.
    sprites.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    while sprites.len() >= 2 {
        let paths: Vec<String> = sprites.iter().map(|(path, _)| path.clone()).collect();
        match pipeline::bake_atlas(project_dir, &paths, sheet, 2) {
            Ok(atlas) => {
                pipeline::write_atlas(
                    &atlas,
                    &game.join(pipeline::BAKED_ATLAS_IMAGE),
                    &game.join(pipeline::BAKED_ATLAS_LAYOUT),
                )?;
                return Ok(paths.len());
            }
            Err(_) => {
                sprites.pop();
            }
        }
    }
    Ok(0)
}

/// Bakes a 3D HDRI sky's file into a BC6H cube with its mip chain, which
/// the player loads as is, with its exposure bias and seam fix applied, and
/// drops the source from the build. A file that won't decode ships as it is
/// and fails the way it does in Play.
fn bake_sky(project: &Project, project_dir: &Path, game: &Path) -> Result<bool, String> {
    use crate::pipeline::{self, bc6h, hdr};
    // Every 3D scene with an HDRI sky bakes its own cube; scenes sharing one
    // file bake it once.
    let mut baked_any = false;
    let mut done: Vec<String> = Vec::new();
    for scene in &project.scenes {
        if scene.world.mode != crate::scene::Mode::ThreeD {
            continue;
        }
        let sky = &scene.world.sky;
        if sky.active_kind() != crate::sky::SkyKind::Hdri {
            continue;
        }
        let Some(relative) = crate::assets::normalize(&sky.hdri.path) else {
            continue;
        };
        if done.contains(&relative) {
            baked_any = true;
            continue;
        }
        done.push(relative.clone());
        let Ok(mut image) = hdr::load_hdr(project_dir, &relative) else {
            continue;
        };
        let manifest = pipeline::load_manifest(project_dir);
        image.bias(manifest.bias_of(&relative));
        image.fix_seam(sky.hdri.seam_fix);
        let cube = hdr::HdrCube::from_image(&image, (manifest.settings.hdr_max / 2).max(64));
        let out = game.join(pipeline::baked_sky_path(&relative));
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let bytes = bc6h::write_dds_cube_levels(&cube.mip_chain(4));
        crate::build_control::check()?;
        std::fs::write(&out, bytes).map_err(|e| format!("{}: {e}", out.display()))?;
        if let Some(copied) = crate::assets::resolve(game, &relative) {
            let _ = std::fs::remove_file(copied);
        }
        baked_any = true;
    }
    Ok(baked_any)
}

/// Puts the packs of streamed models in the build, and leaves out a model file
/// that nothing but its pack and its cooked collision was made from.
fn ship_dense(project: &Project, project_dir: &Path, game: &Path) -> Result<usize, String> {
    let index = crate::resources::ResourceIndex::load(project_dir);
    let wanted: Vec<String> = (index.resources.iter())
        .filter(|(_, entry)| entry.dense.as_ref().is_some_and(|spec| spec.on))
        .map(|(path, _)| path.clone())
        .collect();
    if wanted.is_empty() {
        return Ok(0);
    }
    crate::build_control::step("Packing streamed models")?;
    let mut document = serde_json::to_value(project).map_err(|e| e.to_string())?;
    if let Some(document) = document.as_object_mut() {
        // The active scene's, which are among the scenes too.
        document.remove("actors");
    }
    let document = document.to_string();
    let mut drawn: Vec<&str> = Vec::new();
    for actor in project.scenes.iter().flat_map(|scene| &scene.actors) {
        if let Some(crate::scene::Visual::Model { path, .. }) = actor.visual() {
            drawn.push(path);
        }
        for collider in actor.components.colliders() {
            if let Some(
                crate::physics::ColliderShape::TriangleMesh { mesh }
                | crate::physics::ColliderShape::ConvexHull { mesh },
            ) = collider.shape()
            {
                drawn.push(mesh);
            }
        }
    }
    let mut files = Vec::new();
    distribution::collect_files(game, &mut files)?;
    // Scripts, prefabs, other models and the like, which may name a file to
    // read it. What is cooked from a model only says what it was.
    let cooked = game.join(crate::physics::cook::lookup::COOKED_DIR);
    let naming: Vec<(String, String)> = files
        .iter()
        .filter(|path| {
            let kind = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            !path.ends_with(pack::pack_path(Path::new("")))
                && !path.starts_with(&cooked)
                && !crate::dense::is_media(&kind.to_lowercase())
        })
        .filter_map(|path| {
            let bytes = std::fs::read(path).ok()?;
            let name = path.strip_prefix(game).ok()?.to_string_lossy();
            Some((
                name.replace('\\', "/"),
                String::from_utf8_lossy(&bytes).into_owned(),
            ))
        })
        .collect();
    let used = |path: &str, going: &BTreeSet<String>| {
        let quoted = serde_json::to_string(path).unwrap_or_default();
        document.matches(&quoted).count() > drawn.iter().filter(|p| **p == path).count()
            || names_it(&naming, path, going)
    };
    let scenes: Vec<BTreeSet<String>> = (project.scenes.iter())
        .map(|scene| {
            let shown = scene
                .actors
                .iter()
                .filter_map(|actor| match actor.visual() {
                    Some(crate::scene::Visual::Model { path, .. }) => Some(path.clone()),
                    _ => None,
                });
            shown.filter(|path| wanted.contains(path)).collect()
        })
        .collect();
    let limits = project.settings.detail.limits();
    crate::dense::ship(project_dir, game, &wanted, &scenes, &limits, &used)
}

/// Whether a file in `naming`, but for itself and the ones in `going`, has the
/// name of `path` in it. A model names its files from where it is, and may
/// escape them, so the last part of the path has to do.
fn names_it(naming: &[(String, String)], path: &str, going: &BTreeSet<String>) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let names = [name.to_string(), name.replace(' ', "%20")];
    (naming.iter())
        .filter(|(file, _)| file != path && !going.contains(file))
        .any(|(_, text)| names.iter().any(|name| text.contains(name)))
}

/// Copies the light probes' bakes, so a built game lights the way the
/// editor did. A probe that was never baked ships dark, as it plays.
fn copy_probes(project: &Project, project_dir: &Path, game: &Path) -> Result<(), String> {
    use crate::probe;
    for scene in &project.scenes {
        for actor in &scene.actors {
            if actor.components.probe().is_none() {
                continue;
            }
            for path in [
                probe::info_path(project_dir, &actor.id),
                probe::cube_path(project_dir, &actor.id),
                probe::grid_path(project_dir, &actor.id),
            ] {
                let Ok(relative) = path.strip_prefix(project_dir) else {
                    continue;
                };
                if !path.is_file() {
                    continue;
                }
                let to = game.join(relative);
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("{}: {e}", parent.display()))?;
                }
                std::fs::copy(&path, &to)
                    .map_err(|e| format!("{} -> {}: {e}", path.display(), to.display()))?;
            }
        }
    }
    Ok(())
}

/// Copies the terrain grids the document names, so a built game stands on
/// the same ground the editor sculpted. Without them the runtime loads
/// nothing and falls back to flat.
fn copy_terrain(project: &Project, project_dir: &Path, game: &Path) -> Result<usize, String> {
    use crate::terrain::store;
    use std::collections::HashSet;
    let names = store::project_names(project);
    if names.is_empty() {
        return Ok(0);
    }
    let from = store::dir(project_dir);
    if !from.is_dir() {
        return Ok(0);
    }
    let to = store::dir(game);
    let mut copied: HashSet<String> = HashSet::new();
    let mut count = 0;
    for name in &names {
        let tiles =
            store::read_manifest(project_dir, name).map_or_else(|_| Vec::new(), |m| m.tiles);
        let files = ["json", "spots", "glb"]
            .map(|kind| format!("{name}.{kind}"))
            .into_iter()
            .chain(tiles.iter().map(|tile| format!("{tile}.tile")));
        for file in files {
            if !copied.insert(file.clone()) {
                continue;
            }
            let src = from.join(&file);
            if !src.is_file() {
                continue;
            }
            if count == 0 {
                std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
            }
            std::fs::copy(&src, to.join(&file))
                .map_err(|e| format!("{} -> {}: {e}", src.display(), to.join(&file).display()))?;
            count += 1;
        }
    }
    Ok(count)
}

/// Recheck sound links before replacing an export. Older scenes may still
/// have unresolved paths, which do not add files to the package.
fn check_soundscape_audio(scene: &crate::soundscape::Soundscape, dir: &Path) -> Result<(), String> {
    use crate::soundscape::DuckTrigger;
    let triggers = scene.ducking.iter().filter_map(|rule| match &rule.trigger {
        DuckTrigger::Sound(path) => Some(path),
        DuckTrigger::Paused => None,
    });
    for path in std::iter::once(&scene.reverb_impulse)
        .chain(scene.weather.iter().map(|row| &row.sound))
        .chain(scene.hearing.iter().map(|cue| &cue.sound))
        .chain(triggers)
        .filter(|path| crate::assets::is_audio_asset(path))
    {
        crate::assets::audio_file(dir, path)?;
    }
    Ok(())
}

/// Reject a desktop-only score before compiling a player or replacing an export.
pub fn check_score_target(project: &Project, target: &Target) -> Result<(), String> {
    if !target.is_web() && !target.is_android() {
        return Ok(());
    }
    for scene in &project.scenes {
        if scene.world.soundscape.score.is_some() {
            return Err(format!(
                "{} has an adaptive score that {} cannot play: use a desktop player or replace the score with a premixed loop",
                scene.name, target.label
            ));
        }
        for actor in &scene.actors {
            let mut changes_score = false;
            actor.graph.walk_instructions(&mut |instruction| {
                changes_score |= matches!(
                    instruction.kind,
                    crate::blocks::InstructionKind::SetScoreIntensity { .. }
                );
            });
            if changes_score {
                return Err(format!(
                    "{} in {} changes score intensity on {}: remove the score intensity block or build for desktop",
                    actor.name, scene.name, target.label
                ));
            }
        }
    }
    Ok(())
}

/// Refuse unsupported scripts before starting a slow cross-build.
pub fn check_script_languages(project: &Project, target: &Target) -> Result<(), String> {
    if target.is_android() {
        android::modules::Modules::plan(project)?;
    }
    Ok(())
}

/// Whether wasm `bytes` are a component rather than a core module: the
/// version field's layer half is 1 for a component.
fn is_component(bytes: &[u8]) -> bool {
    bytes.get(6..8) == Some(&[0x01, 0x00])
}

/// A core wasm module the web player will run, as the build ships it: with
/// the work budget the player fills, since in a browser only the module can
/// stop itself (see `script::meter`).
fn metered(relative: &str, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    return script::meter::instrument(&bytes).map_err(|e| format!("{relative}: {e}"));
    #[cfg(target_arch = "wasm32")]
    {
        let _ = relative;
        Ok(bytes)
    }
}

/// Whether a component's core module holds code that needs the work budget
/// (see `script::meter::keeps_state`).
fn keeps_state(bytes: &[u8]) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return script::meter::keeps_state(bytes);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = bytes;
        false
    }
}

/// Ships the guest-language script or system at `relative` for the web
/// player: a core module flat in the build folder, where a Rust script's
/// goes, or a component turned into its browser files
/// (`script::web_component`). Every module that keeps state carries the work
/// budget; jco's small glue modules keep none and only pass calls through.
fn ship_web_guest(
    project_dir: &Path,
    game: &Path,
    relative: &str,
    language: script::lang::Language,
    shipped: &mut std::collections::BTreeMap<std::ffi::OsString, String>,
) -> Result<(), String> {
    let module = if language.is_prebuilt() {
        project_dir.join(relative)
    } else {
        script::lang::guest_wasm_path(project_dir, relative)
    };
    let bytes = std::fs::read(&module)
        .map_err(|_| format!("{relative} hasn't been built, so the game would ship without it"))?;
    let library = script::library_path_for(project_dir, relative, Some(script::WEB_TARGET));
    let Some(file) = library.file_name() else {
        return Ok(());
    };
    if let Some(other) = shipped.insert(file.to_os_string(), relative.to_string()) {
        return Err(format!(
            "{other} and {relative} would ship as the same module: rename one"
        ));
    }
    let build = script::build_dir(game);
    std::fs::create_dir_all(&build).map_err(|e| format!("{}: {e}", build.display()))?;
    if !is_component(&bytes) {
        let to = build.join(file);
        return std::fs::write(&to, metered(relative, bytes)?)
            .map_err(|e| format!("{}: {e}", to.display()));
    }
    let name = script::web_component::name(relative);
    let files =
        script::web_component::transpile(&bytes, &name).map_err(|e| format!("{relative}: {e}"))?;
    let dir = script::web_component::dir(game, relative);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for (file, bytes) in files {
        let bytes = if file.ends_with(".wasm") && keeps_state(&bytes) {
            metered(relative, bytes)?
        } else {
            bytes
        };
        let to = dir.join(file);
        std::fs::write(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    Ok(())
}

/// One line for each script or system in a language that carries its whole
/// runtime, saying how much it adds to the web page, so the size of the page
/// is never a surprise.
fn runtime_warnings(project: &Project, game: &Path) -> Vec<String> {
    let mut paths: Vec<&str> = project
        .scenes
        .iter()
        .flat_map(|scene| scene.actors.iter())
        .flat_map(|actor| actor.components.scripts())
        .chain(crate::systems::script_paths(project))
        .collect();
    paths.sort_unstable();
    paths.dedup();
    paths
        .into_iter()
        .filter_map(|relative| {
            let language = script::lang::Language::of(relative)?;
            if !language.carries_runtime() {
                return None;
            }
            let dir = script::web_component::dir(game, relative);
            let size: u64 = std::fs::read_dir(&dir)
                .ok()?
                .filter_map(|entry| entry.ok()?.metadata().ok())
                .map(|meta| meta.len())
                .sum();
            Some(format!(
                "{relative} is {}, which brings its whole runtime into the web page: it adds {} that players download before the game starts. A Rust, C, C#, Go or Kotlin script adds far less",
                language.name(),
                size_text(size)
            ))
        })
        .collect()
}

/// Copies each scripted actor's library for this platform to where the
/// runtime looks for it. The build's own copy is flat, the way a project's
/// is: which platform it was built for stops mattering once it has shipped.
fn copy_scripts(
    project: &Project,
    project_dir: &Path,
    game: &Path,
    target: &Target,
) -> Result<usize, String> {
    let systems = copy_system_modules(project, project_dir, game, target)?;
    let mut paths: Vec<&str> = project
        .scenes
        .iter()
        .flat_map(|scene| scene.actors.iter())
        .flat_map(|actor| actor.components.scripts())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    if paths.is_empty() {
        return Ok(systems);
    }

    let build = script::build_dir(game);
    std::fs::create_dir_all(&build).map_err(|e| format!("{}: {e}", build.display()))?;
    let mut shipped = std::collections::BTreeMap::new();
    for relative in &paths {
        // A browser finds every script's module where a Rust script's goes,
        // by its name, so a guest language's goes there too.
        if target.is_web()
            && let Some(language) = script::lang::Language::of(relative).filter(|l| !l.is_rust())
        {
            ship_web_guest(project_dir, game, relative, language, &mut shipped)?;
            continue;
        }
        // A guest language ships the one wasm module its toolchain built,
        // which runs on every desktop. A prebuilt `.wasm` already rides along
        // in `assets/`, where the runtime loads it from.
        if let Some(language) = script::lang::Language::of(relative).filter(|l| !l.is_rust()) {
            if language.is_prebuilt() {
                continue;
            }
            let module = script::lang::guest_wasm_path(project_dir, relative);
            if !module.is_file() {
                return Err(format!(
                    "{relative} hasn't been built, so the game would ship without it"
                ));
            }
            let to = script::lang::guest_wasm_path(game, relative);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            std::fs::copy(&module, &to)
                .map_err(|e| format!("{} -> {}: {e}", module.display(), to.display()))?;
            continue;
        }
        let library = script::library_path_for(project_dir, relative, script_target(target));
        if !library.is_file() {
            return Err(format!(
                "{relative} hasn't been built for {}, so the game would ship without it",
                target.label
            ));
        }
        let Some(file) = library.file_name() else {
            continue;
        };
        if let Some(other) = shipped.insert(file.to_os_string(), relative.to_string()) {
            return Err(format!(
                "{other} and {relative} would ship as the same module: rename one"
            ));
        }
        let to = build.join(file);
        std::fs::copy(&library, &to)
            .map_err(|e| format!("{} -> {}: {e}", library.display(), to.display()))?;
        make_executable(&to)?;
    }
    Ok(paths.len() + systems)
}

/// Copies each game system's module: a Rust system's core wasm build, or the
/// one a guest language's toolchain built. Systems run in the sandbox on
/// every desktop and as the page's own module in a browser, so the one
/// module serves them all. A browser finds a Rust system's module where it
/// finds actor scripts: flat in the build folder, under the name a wasm
/// player looks for. A prebuilt `.wasm` already rides along in `assets/`.
fn copy_system_modules(
    project: &Project,
    project_dir: &Path,
    game: &Path,
    target: &Target,
) -> Result<usize, String> {
    let paths = crate::systems::script_paths(project);
    if paths.is_empty() {
        return Ok(0);
    }
    if let Err(problems) = crate::systems::validate(project) {
        return Err(problems.join("\n"));
    }
    let wasm = Some(script::WEB_TARGET);
    let mut shipped = std::collections::BTreeMap::new();
    for relative in &paths {
        // A browser finds a system's module where an actor script's goes.
        if target.is_web()
            && let Some(language) = script::lang::Language::of(relative).filter(|l| !l.is_rust())
        {
            ship_web_guest(project_dir, game, relative, language, &mut shipped)?;
            continue;
        }
        if let Some(language) = script::lang::Language::of(relative).filter(|l| !l.is_rust()) {
            if language.is_prebuilt() {
                continue;
            }
            let module = script::lang::guest_wasm_path(project_dir, relative);
            if !module.is_file() {
                return Err(format!(
                    "System script {relative} hasn't been built, so the game would ship without its rules: press Play once with the {} toolchain installed",
                    language.name()
                ));
            }
            let to = script::lang::guest_wasm_path(game, relative);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            std::fs::copy(&module, &to)
                .map_err(|e| format!("{} -> {}: {e}", module.display(), to.display()))?;
            continue;
        }
        let module = script::library_path_for(project_dir, relative, wasm);
        if !module.is_file() {
            return Err(format!(
                "System script {relative} hasn't been built for {}, so the game would ship without its rules: press Play once with the wasm32-unknown-unknown target installed",
                target.label
            ));
        }
        let to = if target.is_web() {
            script::build_dir(game).join(module.file_name().unwrap_or_default())
        } else {
            script::library_path_for(game, relative, wasm)
        };
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::copy(&module, &to)
            .map_err(|e| format!("{} -> {}: {e}", module.display(), to.display()))?;
    }
    Ok(paths.len())
}

/// Copies a folder recursively, keeping the files `wanted` says yes to.
/// Returns how many files were copied.
fn copy_tree(from: &Path, to: &Path, wanted: &dyn Fn(&Path) -> bool) -> Result<usize, String> {
    if from.is_symlink() {
        return Err(format!(
            "Linked asset folder {}: copy the files into the project",
            from.display()
        ));
    }
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let entries = std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    let mut copied = 0;
    for entry in entries {
        crate::build_control::check()?;
        let entry = entry.map_err(|e| format!("{}: {e}", from.display()))?;
        let path = entry.path();
        if !wanted(&path) {
            continue;
        }
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if !kind.is_file() && !kind.is_dir() {
            return Err(format!(
                "Unsupported asset {}: copy a regular file into the project",
                path.display()
            ));
        }
        let Some(file) = path.file_name() else {
            continue;
        };
        let target = to.join(file);
        if kind.is_dir() {
            copied += copy_tree(&path, &target, wanted)?;
        } else {
            android::check_asset_path(&path)?;
            std::fs::copy(&path, &target)
                .map_err(|e| format!("{} -> {}: {e}", path.display(), target.display()))?;
            copied += 1;
        }
    }
    Ok(copied)
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .permissions();
    permissions.set_mode(permissions.mode() | 0o755);
    std::fs::set_permissions(path, permissions).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Mode;

    #[test]
    fn a_picture_two_models_share_stays_with_the_one_that_ships() {
        let model = |images: &str| format!(r#"{{"images": [{{"uri": "{images}"}}]}}"#);
        let naming = [
            ("assets/t/cliff.gltf".to_string(), model("wet%20rock.png")),
            ("assets/t/hut.gltf".to_string(), model("wet%20rock.png")),
            ("assets/t/boat.gltf".to_string(), model("hull.png")),
        ];
        let going = BTreeSet::from(["assets/t/cliff.gltf".to_string(), naming[2].0.clone()]);
        assert!(names_it(&naming, "assets/t/wet rock.png", &going));
        assert!(!names_it(&naming, "assets/t/hull.png", &going));
        assert!(!names_it(&naming, "assets/t/cliff.gltf", &BTreeSet::new()));
    }

    #[test]
    fn a_model_that_only_its_actor_names_stays_home() {
        use crate::project::Actor;
        let (dir, game) = (temp("dense-project"), temp("dense-game"));
        for at in [&dir, &game] {
            std::fs::create_dir_all(at.join("assets")).unwrap();
            std::fs::create_dir_all(at.join(crate::dense::DIR)).unwrap();
            std::fs::write(at.join("assets/cliff.glb"), b"first").unwrap();
        }
        crate::dense::tests::baked(&dir);
        crate::dense::tests::real_pack(&dir);
        let mut project = Project::starter("Coast", Mode::ThreeD);
        let look = crate::scene::Visual::Model {
            path: "assets/cliff.glb".into(),
            tint: "#FFFFFF".into(),
            scale: [1.0; 3],
            animation: String::new(),
        };
        project
            .active_scene_mut()
            .add_actor(Actor::new("Cliff", look));
        assert_eq!(ship_dense(&project, &dir, &game), Ok(1));
        assert!(!game.join("assets/cliff.glb").exists());

        // A script that reads it needs it.
        std::fs::write(game.join("assets/cliff.glb"), b"first").unwrap();
        std::fs::write(game.join("assets/load.txt"), b"assets/cliff.glb").unwrap();
        assert_eq!(ship_dense(&project, &dir, &game), Ok(1));
        assert!(game.join("assets/cliff.glb").exists());
        for at in [dir, game] {
            std::fs::remove_dir_all(at).unwrap();
        }
    }

    #[test]
    fn android_play_replaces_only_an_existing_export_and_rolls_back_on_error() {
        let dir = temp("play-staging");
        let last = dir.join("Game");
        let archive = dir.join("Game.zip");
        std::fs::create_dir(&last).unwrap();
        assert!(ExportStaging::new(&dir, "Game").is_err());
        std::fs::write(last.join(BUILD_MARKER), b"target").unwrap();
        std::fs::write(last.join("Game.aab"), b"release").unwrap();
        std::fs::write(&archive, b"backup").unwrap();
        let stage = ExportStaging::new(&dir, "Game").unwrap();
        let scratch = stage.root.clone();
        std::fs::create_dir(scratch.join("Game")).unwrap();
        // Force the last rename to fail by omitting the staged archive.
        assert!(stage.publish(&dir, "Game").is_err());
        assert_eq!(std::fs::read(last.join("Game.aab")).unwrap(), b"release");
        assert_eq!(std::fs::read(&archive).unwrap(), b"backup");
        assert!(!scratch.exists());
        let stage = ExportStaging::new(&dir, "Game").unwrap();
        std::fs::create_dir(stage.root.join("Game")).unwrap();
        std::fs::write(stage.root.join("Game/Game.aab"), b"new").unwrap();
        std::fs::write(stage.root.join("Game.zip"), b"latest").unwrap();
        stage.publish(&dir, "Game").unwrap();
        assert_eq!(std::fs::read(last.join("Game.aab")).unwrap(), b"new");
        assert_eq!(std::fs::read(archive).unwrap(), b"latest");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn android_assets_cannot_link_to_a_signing_key_or_the_output() {
        let dir = temp("linked-key");
        let key = dir.join("private.jks");
        std::fs::write(&key, b"private").unwrap();
        std::fs::create_dir(dir.join("assets")).unwrap();
        std::os::unix::fs::symlink(&key, dir.join("assets/play.bin")).unwrap();
        assert!(copy_assets(&dir, &dir.join("export")).is_err());
        assert!(!dir.join("export/assets/play.bin").exists());
        let project = Project::starter("Game", Mode::TwoD);
        let error = build(
            &project,
            &dir,
            a_target(),
            &key,
            &dir.join("assets/some/folder"),
            BuildOptions::default(),
        )
        .unwrap_err();
        assert!(error.contains("outside assets"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn spare_upload_keys_cannot_ship_as_game_media() {
        let dir = temp("extra-key");
        let from = dir.join("assets");
        std::fs::create_dir(&from).unwrap();
        for suffix in ["JKS", "keystore", "p12", "pfx", "jceks", "bks"] {
            let file = from.join(format!("test.{suffix}"));
            std::fs::write(&file, b"fixture").unwrap();
            let error = copy_assets(&dir, &dir.join("export")).unwrap_err();
            assert!(error.contains("signing key"));
            std::fs::remove_file(file).unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn android_signing_details_stay_out_of_debug_and_game_packs() {
        let mut project = Project::starter("Game", Mode::TwoD);
        project.android.keystore = "/private/key.jks".into();
        project.android.key_alias = "my-local-alias".into();
        let packed = pack_for_export(
            &project,
            Path::new("."),
            target(android::ARM64_TRIPLE).unwrap(),
            Vec::new(),
            true,
            false,
        )
        .unwrap();
        let data = serde_json::to_string(&packed).unwrap();
        assert!(!data.contains(&project.android.keystore));
        assert!(!data.contains(&project.android.key_alias));
        let options = BuildOptions {
            store_pass: Some("private-one".into()),
            key_pass: Some("private-two".into()),
            ..Default::default()
        };
        assert!(!format!("{options:?}").contains("private-"));
    }

    #[test]
    fn host_exports_use_the_newer_runtime_but_cross_exports_keep_their_payload() {
        use std::fs::{File, FileTimes};
        use std::time::{Duration, UNIX_EPOCH};
        let root = temp("player-freshness");
        let staged = root.join("staged");
        let local = root.join("local");
        let write_at = |path: &Path, seconds| {
            std::fs::write(path, b"runtime").unwrap();
            File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)))
                .unwrap();
        };
        let host = host().unwrap();
        write_at(&staged, 100);
        write_at(&local, 200);
        assert_eq!(select_player(host, staged.clone(), &local), local);
        write_at(&staged, 300);
        assert_eq!(select_player(host, staged.clone(), &local), staged);
        write_at(&local, 400);
        let cross = TARGETS
            .iter()
            .find(|t| !is_host(t) && !t.is_web() && !t.is_android())
            .unwrap();
        assert_eq!(select_player(cross, staged.clone(), &local), staged);
        std::fs::remove_file(&local).unwrap();
        assert_eq!(select_player(host, staged.clone(), &local), staged);
        assert_eq!(select_player(host, staged.clone(), &root), staged);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_shipped_plugin_carries_its_manifest_beside_its_files() {
        let root = temp("plugin-src");
        let game = temp("plugin-game");
        std::fs::create_dir_all(root.join("schemas")).unwrap();
        std::fs::write(root.join("plugin.json"), "{}").unwrap();
        std::fs::write(root.join("schemas/a.json"), "{}").unwrap();
        let payload = PluginPayload {
            entry: pack::PackedPlugin {
                id: "com.example.a".to_string(),
                version: "1.0.0".to_string(),
                hash: "h".to_string(),
                tier: "portable".to_string(),
                dir: "plugins/com.example.a".to_string(),
                files: vec!["schemas/a.json".to_string()],
            },
            root,
        };
        copy_plugins(&[payload], &game).unwrap();
        let there = game.join("plugins/com.example.a");
        assert!(
            there.join("plugin.json").is_file(),
            "the player verifies against it"
        );
        assert!(there.join("schemas/a.json").is_file());
    }

    #[test]
    fn plugin_data_ships_with_an_index() {
        use blockloom_plugin_api::data::{DATA_DIR, DataIndex, INDEX_FILE};
        let dir = temp("plugin-data");
        let project = dir.join("project");
        let game = dir.join("game");
        let data = project.join(DATA_DIR).join("com.example.a");
        std::fs::create_dir_all(data.join("deep")).unwrap();
        std::fs::write(data.join("one"), b"1").unwrap();
        std::fs::write(data.join("deep/two"), b"22").unwrap();
        std::fs::write(data.join("half.blockloom-tmp"), b"x").unwrap();
        // Another plugin's data is not shipped unless that plugin is.
        let other = project.join(DATA_DIR).join("com.example.b");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("nope"), b"x").unwrap();
        let payload = PluginPayload {
            entry: pack::PackedPlugin {
                id: "com.example.a".to_string(),
                version: "1.0.0".to_string(),
                hash: "h".to_string(),
                tier: "portable".to_string(),
                dir: "plugins/com.example.a".to_string(),
                files: Vec::new(),
            },
            root: project.clone(),
        };
        assert_eq!(copy_plugin_data(&[payload], &project, &game).unwrap(), 2);
        let index: DataIndex =
            serde_json::from_slice(&std::fs::read(game.join(DATA_DIR).join(INDEX_FILE)).unwrap())
                .unwrap();
        assert_eq!(index.files.get("com.example.a/deep/two"), Some(&2));
        assert!(!game.join(DATA_DIR).join("com.example.b").exists());
        assert!(
            !game
                .join(DATA_DIR)
                .join("com.example.a/half.blockloom-tmp")
                .exists()
        );
    }

    #[test]
    fn build_hook_files_land_in_the_game_and_cannot_escape_or_overwrite() {
        let from = temp("extra-src");
        let game = temp("extra-game");
        std::fs::write(from.join("cooked.bin"), b"cooked").unwrap();
        let extra = |to: &str| ExtraFile {
            to: to.to_string(),
            from: from.join("cooked.bin"),
        };
        copy_extras(&[extra("plugins/a/cooked/x.bin")], &game).unwrap();
        assert_eq!(
            std::fs::read(game.join("plugins/a/cooked/x.bin")).unwrap(),
            b"cooked"
        );
        for bad in ["../x", "/x", "a/../x", "a\\b", "", "a//b"] {
            assert!(copy_extras(&[extra(bad)], &game).is_err(), "{bad}");
        }
        let again = copy_extras(&[extra("plugins/a/cooked/x.bin")], &game);
        assert!(again.unwrap_err().contains("overwrite"));
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "blockloom-build-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A project folder with one asset, one script source, and a stand-in for
    /// the player binary.
    fn a_project(root: &Path) -> (Project, PathBuf, PathBuf) {
        let project_dir = root.join("project");
        std::fs::create_dir_all(project_dir.join("assets/sprites")).unwrap();
        std::fs::create_dir_all(script::scripts_dir(&project_dir)).unwrap();
        std::fs::write(project_dir.join("assets/sprites/ball.png"), b"png").unwrap();
        std::fs::write(project_dir.join("assets/scripts/player.rs"), b"// rust").unwrap();

        let player = root.join(if cfg!(windows) {
            "player-binary.exe"
        } else {
            "player-binary"
        });
        // macOS signing and Windows resources need a native executable.
        #[cfg(any(windows, target_os = "macos"))]
        std::fs::copy(std::env::current_exe().unwrap(), &player).unwrap();
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            std::fs::write(&player, b"player fixture").unwrap();
            make_executable(&player).unwrap();
        }

        (
            Project::starter("Pond Game", Mode::TwoD),
            project_dir,
            player,
        )
    }

    #[test]
    fn a_dedicated_export_has_its_own_archive_without_a_desktop_player_or_live_invite() {
        let Some(target) = host() else { return };
        let root = temp("dedicated-export");
        let dir = root.join("project");
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        let mut game = Project::starter("Forest", Mode::TwoD);
        let server = root.join("fixture");
        std::fs::write(&server, b"headless fixture").unwrap();
        let options = BuildOptions {
            dedicated: true,
            ..Default::default()
        };
        assert!(build(&game, &dir, target, &server, &root, options.clone()).is_err());
        game.multiplayer.enabled = true;
        assert!(check_dedicated(&game, super::target(android::ARM64_TRIPLE).unwrap()).is_err());
        let regular = root.join(build_name(&game, target));
        std::fs::create_dir_all(&regular).unwrap();
        let result = build(&game, &dir, target, &server, &root, options.clone()).unwrap();
        assert_ne!(result.dir, regular);
        assert_eq!(std::fs::read(&result.binary).unwrap(), b"headless fixture");
        assert!(result.dir.join("README.txt").is_file());
        let pack = GamePack::read(&pack::pack_path(&pack::game_dir(&result.dir))).unwrap();
        assert!(pack.multiplayer_content.is_some());
        assert!(!pack.hdr && !pack.requires_workbench());
        let zip = zip::ZipArchive::new(std::fs::File::open(&result.archive).unwrap()).unwrap();
        let names = zip.file_names().collect::<Result<Vec<_>, _>>().unwrap();
        assert!(names.iter().any(|n| n.ends_with(&server_binary(target))));
        assert!(
            !names
                .iter()
                .any(|n| n.ends_with("join.txt") || n.contains(".blockloom-player"))
        );
        drop(zip);
        std::fs::remove_file(&server).unwrap();
        assert!(build(&game, &dir, target, &server, &root, options).is_err());
        assert!(result.binary.exists() && result.archive.exists() && regular.is_dir());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn nothing_kept_for_reference_ships() {
        const MARK: &[u8] = b"REFERENCE_SENTINEL";
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.push(path);
                }
            }
        }
        let root = temp("references");
        let (project, dir, player) = a_project(&root);
        let kept = dir.join(project::REFERENCES_DIR);
        std::fs::create_dir_all(kept.join("photos")).unwrap();
        std::fs::create_dir_all(kept.join("captures/barn")).unwrap();
        for file in [
            "valley.blockref",
            "matched.blockmatch",
            "photos/valley.png",
            "captures/barn/north.jpg",
        ] {
            std::fs::write(kept.join(file), MARK).unwrap();
        }
        let made = build(
            &project,
            &dir,
            a_target(),
            &player,
            &root,
            BuildOptions::default(),
        )
        .unwrap();
        let mut files = Vec::new();
        walk(&made.dir, &mut files);
        assert!(files.iter().any(|f| f.ends_with("sprites/ball.png")));
        for file in &files {
            let data = std::fs::read(file).unwrap();
            assert!(
                !data.windows(MARK.len()).any(|w| w == MARK),
                "{}",
                file.display()
            );
        }
        let zip = zip::ZipArchive::new(std::fs::File::open(&made.archive).unwrap()).unwrap();
        for name in zip.file_names() {
            let name = name.unwrap();
            assert!(
                !name.contains("valley") && !name.contains("matched") && !name.contains("barn"),
                "{name}"
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_capture_ships_only_what_was_adopted_and_only_with_leave() {
        use crate::components::ActorComponent;
        use crate::project::Actor;
        let root = temp("captured");
        let (mut project, dir, player) = a_project(&root);
        let make = |project: &Project| {
            build(
                project,
                &dir,
                a_target(),
                &player,
                &root,
                BuildOptions::default(),
            )
        };
        let home = dir.join("references/captures/barn");
        std::fs::create_dir_all(home.join("photos")).unwrap();
        // Bytes with no pattern, like a compressed photo.
        let photo: Vec<u8> = (0..6000u64)
            .map(|n| (n.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 41) as u8)
            .collect();
        std::fs::write(home.join("photos/north.jpg"), &photo).unwrap();
        let document = home.join("barn.blockcapture");
        let say = |share: bool| {
            let leave = format!(r#"{{"name":"Barn","leave":{{"basis":"Own","share":{share}}}}}"#);
            std::fs::write(&document, leave).unwrap();
        };
        say(false);
        let made = dir.join("assets/captured/barn");
        std::fs::create_dir_all(&made).unwrap();
        for file in ["crate-1.jpg", "wall-1.jpg", "old-1.jpg"] {
            std::fs::write(made.join(file), file).unwrap();
        }
        // One is on an actor, one in a prefab and one nowhere.
        std::fs::write(
            dir.join("assets/Wall.blockprefab"),
            r#"{"m":"assets/captured/barn/wall-1.jpg"}"#,
        )
        .unwrap();
        let mut barn = Actor::blank("Barn", project.world.mode);
        barn.components.insert(ActorComponent::Captured {
            captured: Box::new(crate::captured::Captured {
                capture: "references/captures/barn/barn.blockcapture".into(),
                revision: 7,
                made: vec![],
            }),
        });
        let mut crated = Actor::blank("Crate", project.world.mode);
        crated.components.insert(ActorComponent::Material {
            material: crate::material::SurfaceMaterial {
                albedo_texture: "assets/captured/barn/crate-1.jpg".into(),
                ..Default::default()
            },
            source: None,
        });
        let scene = project.active_scene_mut();
        scene.add_actor(barn);
        scene.add_actor(crated);
        assert!(
            make(&project)
                .unwrap_err()
                .contains("may not leave this computer")
        );
        say(true);
        let built = make(&project).unwrap();
        let game = pack::game_dir(&built.dir);
        let shipped = game.join("assets/captured/barn");
        assert!(shipped.join("crate-1.jpg").exists() && shipped.join("wall-1.jpg").exists());
        assert!(!shipped.join("old-1.jpg").exists());
        let pack = std::fs::read_to_string(pack::pack_path(&game)).unwrap();
        assert!(!pack.contains("blockcapture") && !pack.contains("Captured"));

        // Somebody copied a raw photo into the assets, even inside of
        // something else.
        let mut inside = b"wrapped".to_vec();
        inside.extend(&photo);
        std::fs::write(dir.join("assets/holiday.bin"), inside).unwrap();
        let why = make(&project).unwrap_err();
        assert!(
            why.contains("holiday.bin") && why.contains("north.jpg"),
            "{why}"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The platform under test: this machine, so the paths a build reads from
    /// are the ones Play writes to.
    fn a_target() -> &'static Target {
        host().expect("the tests run on a platform Blockloom knows")
    }

    #[test]
    fn clearing_the_score_still_flags_unsupported_intensity_blocks() {
        use crate::blocks::{Instruction, InstructionKind, Strand};
        let mut project = Project::starter("Score", Mode::TwoD);
        project.actors[0].push_strand(Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::Forever {
                    body: vec![Instruction::new(InstructionKind::SetScoreIntensity {
                        intensity: crate::value::Value::number(100.),
                    })]
                    .into(),
                }),
            ],
        ));
        for target in TARGETS {
            let check = check_score_target(&project, target);
            if target.is_web() || target.is_android() {
                assert!(
                    check
                        .unwrap_err()
                        .contains("remove the score intensity block")
                );
            } else {
                check.unwrap();
            }
        }
    }

    #[test]
    fn desktop_score_stems_follow_asset_moves_and_survive_packaging() {
        let root = temp("score");
        let mut project = Project::starter("Score", Mode::TwoD);
        let mut score = crate::score::Score {
            base: "assets/base.wav".into(),
            layer: "assets/layer.wav".into(),
            ..Default::default()
        };
        project.world.soundscape.score = Some(score.clone());
        assert!(project.repoint_asset(&score.layer, "assets/accent.wav"));
        score.layer = "assets/accent.wav".into();
        for target in TARGETS {
            assert_eq!(
                check_score_target(&project, target).is_err(),
                target.is_web() || target.is_android()
            );
        }
        let dir = root.join("project");
        let game = root.join("game");
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        for path in [&score.base, &score.layer] {
            let mut file = hound::WavWriter::create(
                dir.join(path),
                hound::WavSpec {
                    channels: 1,
                    sample_rate: 8_000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .unwrap();
            for i in 0..16_000 {
                file.write_sample(if i == 0 { 8192i16 } else { 0 }).unwrap();
            }
            file.finalize().unwrap();
        }
        assert_eq!(copy_assets(&dir, &game).unwrap(), 2);
        let pack = pack_for_export(&project, &dir, a_target(), Vec::new(), false, false).unwrap();
        let path = pack::pack_path(&game);
        pack.write(&path).unwrap();
        let shipped = GamePack::read(&path)
            .unwrap()
            .project
            .world
            .soundscape
            .score
            .clone()
            .unwrap();
        assert_eq!(shipped, score);
        let decoded = shipped.load(&game).unwrap();
        assert_eq!(decoded.sample(0, 1.0), 0.25);
        std::fs::remove_file(dir.join(&score.layer)).unwrap();
        let err = build(
            &project,
            &dir,
            a_target(),
            &root.join("unused"),
            &root,
            BuildOptions::default(),
        )
        .unwrap_err();
        assert!(err.contains("assets/accent.wav"), "{err}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn score_and_soundscape_preflight_reject_linked_audio_files_and_folders() {
        use std::os::unix::fs::symlink;
        let root = temp("score-links");
        let dir = root.join("project");
        let mut project = Project::starter("Score", Mode::TwoD);
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::create_dir(root.join("extra")).unwrap();
        std::fs::write(root.join("extra/sample.wav"), []).unwrap();
        symlink(root.join("extra/sample.wav"), dir.join("assets/file.wav")).unwrap();
        symlink(root.join("extra"), dir.join("assets/folder")).unwrap();
        project.world.soundscape.reverb_impulse = "assets/missing.wav".into();
        check_soundscape_audio(&project.world.soundscape, &dir).unwrap();
        for linked in ["assets/file.wav", "assets/folder/sample.wav"] {
            let score = crate::score::Score {
                base: linked.into(),
                layer: "assets/layer.wav".into(),
                ..Default::default()
            };
            let error = score.load(&dir).unwrap_err();
            assert!(error.contains(linked) && error.contains("links"), "{error}");
            project.world.soundscape.reverb_impulse = linked.into();
            let error = build(
                &project,
                &dir,
                a_target(),
                &root.join("unused"),
                &root,
                BuildOptions::default(),
            )
            .unwrap_err();
            assert!(error.contains(linked) && error.contains("links"), "{error}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn weak_targets_build_sdr_unless_told_otherwise() {
        for target in TARGETS {
            let (hdr, note) = target.hdr_default();
            assert_eq!(
                hdr,
                target.triple != "aarch64-unknown-linux-gnu"
                    && !target.is_web()
                    && !target.is_android(),
                "{}",
                target.triple
            );
            assert!(!note.is_empty());
        }
    }

    #[test]
    fn a_build_is_a_binary_beside_a_pack_and_the_projects_assets() {
        let root = temp("layout");
        let (project, project_dir, player) = a_project(&root);
        let out = root.join("out");
        let target = a_target();

        let built = build(
            &project,
            &project_dir,
            target,
            &player,
            &out,
            BuildOptions::default(),
        )
        .unwrap();

        assert_eq!(built.dir, out.join(format!("Pond Game ({})", target.label)));
        assert!(built.binary.is_file());
        assert!(built.archive.is_file());
        assert_eq!(&std::fs::read(&built.archive).unwrap()[..2], b"PK");
        assert!(
            built
                .binary
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("Pond Game")
        );
        let game = pack::game_dir(&built.dir);
        assert!(pack::pack_path(&game).is_file());
        assert!(game.join("assets/sprites/ball.png").is_file());
        assert_eq!(built.assets, 1);
        // The source stays behind; a build runs the library, not the `.rs`.
        assert!(!game.join("assets/scripts/player.rs").exists());
        // No DLSS DLLs staged, so none ride along - and that is fine.
        assert!(!built.dlss);

        let pack = GamePack::read(&pack::pack_path(&game)).unwrap();
        assert_eq!(pack.title(), "Pond Game");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_build_carries_dlss_dlls_staged_beside_its_player() {
        let root = temp("dlss");
        let (project, project_dir, player) = a_project(&root);
        // What `just player-dlss` stages beside the payload: the SDK DLLs
        // plus the license blurb the SDK asks shippers to include.
        let dll = if cfg!(windows) {
            "nvngx_dlss.dll"
        } else {
            "libnvidia-ngx-dlss.so.310.9.1"
        };
        std::fs::write(player.parent().unwrap().join(dll), b"dlss").unwrap();
        std::fs::write(
            player.parent().unwrap().join("DLSS_LICENSE.txt"),
            b"license",
        )
        .unwrap();
        // Frame generation rides in the same SDK folder but stays behind:
        // nothing here uses it.
        let fg = if cfg!(windows) {
            "nvngx_dlssg.dll"
        } else {
            "libnvidia-ngx-dlssg.so.310.9.1"
        };
        std::fs::write(player.parent().unwrap().join(fg), b"fg").unwrap();
        let out = root.join("out");
        let target = a_target();

        let built = build(
            &project,
            &project_dir,
            target,
            &player,
            &out,
            BuildOptions::default(),
        )
        .unwrap();

        assert!(built.dlss);
        // The DLLs sit beside the built player - which for Linux is behind
        // the wrapper, but in the same folder as the binary either way
        // (and inside Contents/MacOS on macOS).
        let player_dir = built.binary.parent().unwrap();
        assert!(player_dir.join(dll).is_file());
        assert!(player_dir.join("DLSS_LICENSE.txt").is_file());
        assert!(!player_dir.join(fg).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_web_build_is_one_page_carrying_the_player_and_the_game() {
        let root = temp("web");
        let (project, project_dir, _) = a_project(&root);
        let player = root.join(crate::web_build::PLAYER_WASM);
        std::fs::write(&player, b"\0asm-player").unwrap();
        std::fs::write(
            root.join(crate::web_build::PLAYER_GLUE),
            b"function init() {}\nexport { init as default };",
        )
        .unwrap();
        let target = target("wasm32-unknown-unknown").unwrap();
        let out = root.join("out");

        let built = build(
            &project,
            &project_dir,
            target,
            &player,
            &out,
            BuildOptions::default(),
        )
        .unwrap();

        assert_eq!(built.dir, out.join("Pond Game (Web)"));
        assert_eq!(built.binary, built.dir.join("Pond Game.html"));
        assert!(built.archive.is_file());
        assert!(!built.compiled);
        assert_eq!(built.size, std::fs::metadata(&built.binary).unwrap().len());
        // Only the page ships; the scratch game folder is gone.
        assert!(!built.dir.join(".game").exists());

        let html = std::fs::read_to_string(&built.binary).unwrap();
        let open = "id=\"blockloom-data\">";
        let start = html.find(open).unwrap() + open.len();
        let end = start + html[start..].find("</script>").unwrap();
        use base64::Engine;
        let gzipped = base64::engine::general_purpose::STANDARD
            .decode(&html[start..end])
            .unwrap();
        let entries = crate::web_build::unarchive(&gzipped);
        let find = |name: &str| entries.iter().find(|(n, _)| n == name).map(|(_, b)| b);
        assert_eq!(find("player.wasm").unwrap(), b"\0asm-player");
        assert_eq!(find("game/assets/sprites/ball.png").unwrap(), b"png");
        assert!(find("game/assets/scripts/player.rs").is_none());
        let pack = GamePack::from_json(
            std::str::from_utf8(find("game/game.pack").unwrap()).unwrap(),
            "game.pack",
        )
        .unwrap();
        // A browser has no HDR output.
        assert!(!pack.hdr);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pinned_creature_look_opens_from_every_kind_of_build() {
        use crate::creature_kit::{
            Function, Profile,
            appearance::{Closet, Edition, Fit},
            surface::Template,
        };
        let root = temp("creature-look");
        let (mut project, project_dir, player) = a_project(&root);
        let start = Template {
            name: "Foot".into(),
            function: Function::Support,
            profile: Profile::Smooth,
            diameter: 140,
        };
        let publish = |paint| {
            let mut book = start.begin().unwrap();
            book.family = "mossback".into();
            book.parts.get_mut("part/1").unwrap().materials[0].base = paint;
            let (game, rig) = book.lay_out("Foot", None).unwrap();
            let baked = book.bake(&game, &rig).unwrap();
            baked.write(&book, &project_dir).unwrap();
            baked.edition.key().clone()
        };
        let pinned = publish([40, 90, 70]);
        let newest = publish([190, 60, 40]);
        assert_ne!(pinned, newest);
        let ask = |reflected| Fit {
            slot: "part/1",
            function: Function::Support,
            role: "foot",
            reflected,
            size_mm: [140; 3],
        };
        let home = Closet::new(&project_dir);
        let opens = |game: &Path| {
            let away = Closet::new(game);
            for key in [&pinned, &newest] {
                for side in [false, true] {
                    let look = away.fit(key, &ask(side)).unwrap();
                    assert_eq!(look, home.fit(key, &ask(side)).unwrap());
                }
            }
            // Which look is newest is a question for the editor.
            assert!(Edition::current(game).is_err());
        };
        let out = root.join("out");
        let make = |project: &Project, target: &'static Target, player: &Path, options| {
            build(project, &project_dir, target, player, &out, options).unwrap()
        };
        if let Some(target) = host() {
            let built = make(&project, target, &player, BuildOptions::default());
            opens(&pack::game_dir(&built.dir));
        }
        // What an Android package is made from.
        let staged = root.join("staged");
        std::fs::create_dir_all(&staged).unwrap();
        copy_assets(&project_dir, &staged).unwrap();
        opens(&staged);

        // A page has no disk. A later scene shows the foot too, and must not take it along.
        let wasm = root.join(crate::web_build::PLAYER_WASM);
        std::fs::write(&wasm, b"wasm").unwrap();
        std::fs::write(
            root.join(crate::web_build::PLAYER_GLUE),
            "export function mount_scene_assets() {}\nexport function configure_scene_assets() {}",
        )
        .unwrap();
        project.add_scene("Lake", None);
        project.actors.push(project::Actor::new(
            "Foot",
            home.fit(&pinned, &ask(false)).unwrap(),
        ));
        let web = target(script::WEB_TARGET).unwrap();
        let built = make(
            &project,
            web,
            &wasm,
            BuildOptions {
                stream_scenes: Some(Vec::new()),
                ..Default::default()
            },
        );
        let read = |file: &str| std::fs::read(built.dir.join(file)).unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&read("scenes.json")).unwrap();
        let opening = read(manifest["opening"]["file"].as_str().unwrap());
        let page = root.join("no folder");
        let files = crate::web_build::unarchive(&opening).into_iter();
        crate::vfs::hold(
            &page,
            files.map(|(name, bytes)| (name.trim_start_matches("game/").to_string(), bytes)),
        );
        opens(&page);
        crate::vfs::release(&page, |_| false);
        assert!(Edition::open(&page, &pinned).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hosted_web_build_keeps_the_boot_scene_separate_from_the_editor_selection() {
        let root = temp("hosted-web");
        let (mut project, project_dir, _) = a_project(&root);
        let player = root.join(crate::web_build::PLAYER_WASM);
        std::fs::write(&player, b"wasm").unwrap();
        let glue = root.join(crate::web_build::PLAYER_GLUE);
        std::fs::write(&glue, "export function init() {}").unwrap();
        let target = target(script::WEB_TARGET).unwrap();
        let id = project.add_scene("Lake", None);
        let path = "assets/sprites/ball.png";
        project.actors.push(project::Actor::new(
            "Ball",
            crate::scene::Visual::Image {
                path: path.into(),
                size: [32., 32.],
            },
        ));
        let export = || {
            build(
                &project,
                &project_dir,
                target,
                &player,
                &root.join("out"),
                BuildOptions {
                    stream_scenes: Some(Vec::new()),
                    ..Default::default()
                },
            )
        };
        assert!(export().unwrap_err().contains("restage"));
        std::fs::write(
            &glue,
            "export function mount_scene_assets() {}\nexport function configure_scene_assets() {}",
        )
        .unwrap();
        let built = export().unwrap();
        let read = |file: &str| std::fs::read(built.dir.join(file)).unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&read("scenes.json")).unwrap();
        assert_eq!(manifest["boot"], project.default_scene);
        let lake = &manifest["scenes"][&id];
        assert_eq!(lake["files"][path], 3);
        let entries = |part: &serde_json::Value| {
            let bytes = read(part["file"].as_str().unwrap());
            assert_eq!(part["bytes"], bytes.len());
            crate::web_build::unarchive(&bytes)
        };
        assert_eq!(
            entries(&lake["part"]),
            vec![(path.to_string(), b"png".to_vec())]
        );
        assert!(
            entries(&manifest["opening"])
                .iter()
                .all(|(name, _)| !name.ends_with(path))
        );
        assert!(
            entries(&manifest["player"])
                .iter()
                .any(|(name, _)| name == "player.wasm")
        );
        let html = std::fs::read_to_string(&built.binary).unwrap();
        assert!(html.contains("async function hostedGame()"));
        assert!(built.archive.is_file());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_web_build_ships_a_portable_plugin_and_records_it() {
        let root = temp("web-plugin");
        let (project, project_dir, _) = a_project(&root);
        let player = root.join(crate::web_build::PLAYER_WASM);
        std::fs::write(&player, b"\0asm-player").unwrap();
        std::fs::write(
            root.join(crate::web_build::PLAYER_GLUE),
            b"function init() {}\nexport { init as default };",
        )
        .unwrap();
        let source = root.join("plugin-src");
        std::fs::create_dir_all(source.join("portable")).unwrap();
        std::fs::write(source.join("plugin.json"), "{}").unwrap();
        std::fs::write(source.join("portable/a.wasm"), b"\0asm-plugin").unwrap();
        let entry = pack::PackedPlugin {
            id: "com.example.a".to_string(),
            version: "1.0.0".to_string(),
            hash: "h".to_string(),
            tier: "portable".to_string(),
            dir: "plugins/com.example.a".to_string(),
            files: vec!["portable/a.wasm".to_string()],
        };
        let options = BuildOptions {
            plugins: vec![PluginPayload {
                entry: entry.clone(),
                root: source,
            }],
            ..BuildOptions::default()
        };
        let built = build(
            &project,
            &project_dir,
            target("wasm32-unknown-unknown").unwrap(),
            &player,
            &root.join("out"),
            options,
        )
        .unwrap();

        let html = std::fs::read_to_string(&built.binary).unwrap();
        let open = "id=\"blockloom-data\">";
        let start = html.find(open).unwrap() + open.len();
        let end = start + html[start..].find("</script>").unwrap();
        use base64::Engine;
        let gzipped = base64::engine::general_purpose::STANDARD
            .decode(&html[start..end])
            .unwrap();
        let entries = crate::web_build::unarchive(&gzipped);
        let find = |name: &str| entries.iter().find(|(n, _)| n == name).map(|(_, b)| b);
        assert_eq!(
            find("game/plugins/com.example.a/portable/a.wasm").unwrap(),
            b"\0asm-plugin"
        );
        assert!(find("game/plugins/com.example.a/plugin.json").is_some());
        let pack = GamePack::from_json(
            std::str::from_utf8(find("game/game.pack").unwrap()).unwrap(),
            "game.pack",
        )
        .unwrap();
        assert_eq!(pack.plugins, vec![entry]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_shader_that_wont_compile_stops_the_build() {
        use crate::components::ActorComponent;
        use crate::material::{GraphEffect, SurfaceMaterial};
        let root = temp("shaders");
        let (mut project, project_dir, player) = a_project(&root);
        std::fs::create_dir_all(project_dir.join("assets/shaders")).unwrap();
        std::fs::write(
            project_dir.join("assets/shaders/bad.wesl"),
            "fn graph_main(uv: vec2<f32>, time: f32) -> vec4<f32> { return nope; }",
        )
        .unwrap();
        let material = SurfaceMaterial {
            shader: Some(GraphEffect {
                source: "assets/shaders/bad.wesl".into(),
                ..GraphEffect::default()
            }),
            ..SurfaceMaterial::default()
        };
        project.actors[0]
            .components
            .insert(ActorComponent::Material {
                material,
                source: None,
            });
        let out = root.join("out");

        let error = build(
            &project,
            &project_dir,
            a_target(),
            &player,
            &out,
            BuildOptions::default(),
        )
        .unwrap_err();
        assert!(error.contains("assets/shaders/bad.wesl"), "{error}");
        assert!(!out.exists());

        std::fs::write(
            project_dir.join("assets/shaders/bad.wesl"),
            "fn graph_main(uv: vec2<f32>, time: f32) -> vec4<f32> { return tint; }",
        )
        .unwrap();
        let built = build(
            &project,
            &project_dir,
            a_target(),
            &player,
            &out,
            BuildOptions::default(),
        )
        .unwrap();
        assert_eq!(built.shaders, 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_build_bakes_its_image_looks_into_one_sheet() {
        use crate::scene::Visual;
        let root = temp("atlas");
        let (mut project, project_dir, player) = a_project(&root);
        for (name, size) in [("a", 8), ("b", 16), ("huge", 600)] {
            image::RgbaImage::new(size, size)
                .save(project_dir.join(format!("assets/sprites/{name}.png")))
                .unwrap();
            project.actors.push(crate::project::Actor::new(
                name,
                Visual::Image {
                    path: format!("assets/sprites/{name}.png"),
                    size: [32.0, 32.0],
                },
            ));
        }

        let built = build(
            &project,
            &project_dir,
            a_target(),
            &player,
            &root.join("out"),
            BuildOptions::default(),
        )
        .unwrap();

        let game = pack::game_dir(&built.dir);
        assert!(game.join(crate::pipeline::BAKED_ATLAS_IMAGE).is_file());
        let layout = crate::pipeline::read_baked_layout(&game).unwrap();
        assert_eq!(built.atlas, 2);
        assert!(layout.entry("assets/sprites/a.png").is_some());
        assert!(layout.entry("assets/sprites/b.png").is_some());
        // Too big to share a sheet: it keeps its own texture.
        assert!(layout.entry("assets/sprites/huge.png").is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_3d_sky_ships_as_a_bc6h_cube_and_an_sdr_build_says_so() {
        let root = temp("sky");
        let (mut project, project_dir, player) = a_project(&root);
        project.world.mode = Mode::ThreeD;
        project.world.sky.kind = crate::sky::SkyKind::Hdri;
        project.world.sky.hdri.path = "assets/sky.hdr".to_string();
        let mut bytes = Vec::new();
        image::codecs::hdr::HdrEncoder::new(&mut bytes)
            .encode(&vec![image::Rgb([4.0f32, 2.0, 1.0]); 64 * 32], 64, 32)
            .unwrap();
        std::fs::write(project_dir.join("assets/sky.hdr"), bytes).unwrap();

        let options = BuildOptions {
            fast: false,
            sdr_only: true,
            ..BuildOptions::default()
        };
        let built = build(
            &project,
            &project_dir,
            a_target(),
            &player,
            &root.join("out"),
            options,
        )
        .unwrap();

        assert!(built.sky);
        let game = pack::game_dir(&built.dir);
        let baked =
            std::fs::read(game.join(crate::pipeline::baked_sky_path("assets/sky.hdr"))).unwrap();
        let cube = crate::pipeline::bc6h::read_dds_cube_levels(&baked).unwrap();
        // 16 down to one 4x4 block.
        assert_eq!((cube.size, cube.mips), (16, 3));
        assert!(!game.join("assets/sky.hdr").exists());
        assert!(!GamePack::read(&pack::pack_path(&game)).unwrap().hdr);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn building_twice_replaces_the_first_build() {
        let root = temp("replace");
        let (project, project_dir, player) = a_project(&root);
        let out = root.join("out");

        let first = build(
            &project,
            &project_dir,
            a_target(),
            &player,
            &out,
            BuildOptions::default(),
        )
        .unwrap();
        std::fs::write(first.dir.join("leftover.txt"), b"old").unwrap();
        let second = build(
            &project,
            &project_dir,
            a_target(),
            &player,
            &out,
            BuildOptions::default(),
        )
        .unwrap();

        assert_eq!(first.dir, second.dir);
        assert!(!second.dir.join("leftover.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_fast_build_carries_the_native_block_library() {
        let root = temp("native-logic");
        let (project, project_dir, player) = a_project(&root);
        let library = codegen::library_path(&project_dir);
        std::fs::create_dir_all(library.parent().unwrap()).unwrap();
        std::fs::write(&library, b"native logic").unwrap();

        let built = build(
            &project,
            &project_dir,
            a_target(),
            &player,
            &root.join("out"),
            BuildOptions {
                fast: true,
                ..BuildOptions::default()
            },
        )
        .unwrap();

        assert!(built.compiled);
        assert!(
            codegen::library_path(&pack::game_dir(&built.dir)).is_file(),
            "the player must find native logic in its normal build folder"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_build_carries_the_terrain_it_stands_on() {
        use crate::terrain::{Heightfield, store};
        let root = temp("terrain");
        let (mut project, project_dir, player) = a_project(&root);
        let mut field = Heightfield::flat(129, 0.0);
        field.samples[64 * 129 + 64] = 1.0;
        let grid = store::Grid::from_heights(&field);
        let name = store::save(&project_dir, &grid).unwrap();
        let spec = crate::terrain::TerrainSpec {
            resolution: 129,
            heights: name.clone(),
            ..Default::default()
        };
        project.actors[0]
            .components
            .insert(crate::components::ActorComponent::Terrain { terrain: spec });

        let built = build(
            &project,
            &project_dir,
            a_target(),
            &player,
            &root.join("out"),
            BuildOptions::default(),
        )
        .unwrap();

        let game = pack::game_dir(&built.dir);
        assert!(
            store::dir(&game).join(format!("{name}.json")).is_file(),
            "the built game must ship the heights manifest"
        );
        let back = store::heights_for(Some(&game), project.actors[0].components.terrain().unwrap());
        assert!(
            back.samples.iter().any(|s| *s > 0.5),
            "the shipped heights must still hold the sculpted hill"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn macos_is_a_real_app_bundle() {
        let root = temp("mac-app");
        let (project, project_dir, player) = a_project(&root);
        let target = target("aarch64-apple-darwin").unwrap();

        let built = build(
            &project,
            &project_dir,
            target,
            &player,
            &root.join("out"),
            BuildOptions::default(),
        )
        .unwrap();

        let contents = built.dir.join("Pond Game.app/Contents");
        assert_eq!(built.binary, contents.join("MacOS/Pond Game"));
        assert!(contents.join("Info.plist").is_file());
        assert_eq!(
            std::fs::read(contents.join("PkgInfo")).unwrap(),
            b"APPL????"
        );
        assert!(contents.join("Resources/GameIcon.icns").is_file());
        assert!(
            pack::pack_path(&contents.join("Resources/game")).is_file(),
            "the app keeps game data in Resources"
        );
        assert!(built.archive.is_file());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn linux_gets_a_portable_launcher_and_desktop_entry() {
        let root = temp("linux-wrapper");
        let (project, project_dir, player) = a_project(&root);
        let target = target("x86_64-unknown-linux-gnu").unwrap();

        let built = build(
            &project,
            &project_dir,
            target,
            &player,
            &root.join("out"),
            BuildOptions::default(),
        )
        .unwrap();

        assert!(built.binary.is_file());
        assert!(built.dir.join(".blockloom-player").is_file());
        assert!(built.dir.join("Pond Game.desktop").is_file());
        assert!(built.dir.join("Pond Game.png").is_file());
        let launcher = std::fs::read_to_string(&built.binary).unwrap();
        assert!(launcher.contains(".blockloom-player"), "{launcher}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_folder_that_isnt_a_build_is_never_replaced() {
        let root = temp("stranger");
        let (project, project_dir, player) = a_project(&root);
        let out = root.join("out");
        let target = a_target();
        let taken = out.join(build_name(&project, target));
        std::fs::create_dir_all(&taken).unwrap();
        std::fs::write(taken.join("taxes.txt"), b"mine").unwrap();

        let error = build(
            &project,
            &project_dir,
            target,
            &player,
            &out,
            BuildOptions::default(),
        )
        .unwrap_err();

        assert!(error.contains("isn't a built game"), "{error}");
        assert!(taken.join("taxes.txt").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn each_platform_gets_a_build_folder_of_its_own() {
        let project = Project::starter("Pond Game", Mode::TwoD);
        let names: Vec<String> = TARGETS
            .iter()
            .map(|target| build_name(&project, target))
            .collect();
        let mut unique = names.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(names.len(), unique.len(), "{names:?}");
    }

    #[test]
    fn a_platform_with_no_player_staged_for_it_is_not_ready() {
        let root = temp("targets");
        let fallback = root.join("blockloom-runtime");
        std::fs::write(&fallback, b"MZ").unwrap();

        let statuses = targets(false, Ok(()), &fallback);
        let host = statuses.first().expect("at least one target");

        // This machine comes first and can always build, since the runtime the
        // editor plays with is a player.
        assert!(host.host);
        assert!(host.ready);
        assert_eq!(host.download_mib, None);
        // Nothing is staged in this test's folder, so no other platform is
        // ready, unless this machine's Hub has it. Android rows never mention
        // a staged player: they report the toolchain instead (checked below).
        for status in statuses.iter().filter(|status| {
            !status.host
                && !android::is_android(&status.triple)
                && export::find(&status.triple).is_none()
        }) {
            assert!(!status.ready, "{status:?}");
            // One a release publishes files for is a download away.
            let published = export::published(&status.triple);
            assert_eq!(status.download_mib, published.map(|p| p.approx_mib));
            let fix = published.map_or("players/", |_| "Export platforms");
            assert!(status.note.contains(fix), "{status:?}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn android_play_staging_preserves_last_release_on_failure() {
        let root = temp("android-stage");
        let name = "My game (Google Play 1)";
        let dir = root.join(name);
        std::fs::create_dir(&dir).unwrap();
        assert!(ExportStaging::new(&root, name).is_err());
        std::fs::write(dir.join(BUILD_MARKER), "old").unwrap();
        let archive = root.join(format!("{name}.zip"));
        std::fs::write(&archive, "old").unwrap();
        for complete in [false, true] {
            let stage = ExportStaging::new(&root, name).unwrap();
            let staged = stage.root.join(name);
            std::fs::create_dir(&staged).unwrap();
            std::fs::write(staged.join(BUILD_MARKER), "new").unwrap();
            if complete {
                std::fs::write(stage.root.join(format!("{name}.zip")), "new").unwrap();
            }
            assert_eq!(stage.publish(&root, name).is_ok(), complete);
            let expected = if complete { "new" } else { "old" };
            assert_eq!(
                std::fs::read_to_string(dir.join(BUILD_MARKER)).unwrap(),
                expected
            );
            assert_eq!(std::fs::read_to_string(&archive).unwrap(), expected);
            assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn android_rows_report_the_toolchain_not_a_staged_player() {
        let root = temp("android-targets");
        let fallback = root.join("blockloom-runtime");
        std::fs::write(&fallback, b"MZ").unwrap();

        let statuses = targets(false, Ok(()), &fallback);
        let android: Vec<_> = statuses
            .iter()
            .filter(|status| android::is_android(&status.triple))
            .collect();
        assert_eq!(android.len(), 2, "{statuses:?}");
        for status in android {
            assert!(!status.host);
            assert!(!status.note.contains("players/"), "{status:?}");
            assert!(!status.hdr, "{status:?}");
            assert!(!status.hdr_note.is_empty());
            assert!(status.look2d_note.contains("2D lights"));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_android_build_without_a_toolchain_says_so() {
        let root = temp("android-toolchain");
        let (project, project_dir, player) = a_project(&root);
        let target = target(android::ARM64_TRIPLE).unwrap();
        // An empty SDK row is never ready, on any machine.
        let config = android::AppConfig {
            sdk_path: Some(root.join("no-sdk-here")),
            ndk_path: None,
            licenses_accepted: false,
        };
        let error = build_android_with_config(
            &project,
            &project_dir,
            target,
            &player,
            &root.join("out"),
            BuildOptions::default(),
            &config,
        )
        .unwrap_err();
        assert!(
            error.contains("Can't build for Android (arm64) yet"),
            "{error}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn android_native_libs_start_with_the_runtime_then_the_scripts() {
        let root = temp("android-libs");
        let (mut project, project_dir, _) = a_project(&root);
        let target = target(android::ARM64_TRIPLE).unwrap();
        let runtime = root.join("libblockloom_runtime.so");
        std::fs::write(&runtime, b"fake-so").unwrap();

        // No scripts: the runtime rides alone.
        let libs = android_native_libs(&project, &project_dir, target, &runtime, false).unwrap();
        assert_eq!(libs, vec![("arm64-v8a".to_string(), runtime.clone())]);

        // A script nobody compiled for the target stops the build.
        project.scenes[0].actors[0]
            .components
            .insert(crate::components::ActorComponent::Script {
                path: "assets/scripts/player.rs".to_string(),
            });
        let error =
            android_native_libs(&project, &project_dir, target, &runtime, false).unwrap_err();
        assert!(
            error.contains("hasn't been built for Android (arm64)"),
            "{error}"
        );

        // Compiled (a stand-in file at the cross-build path), it rides along.
        let library = crate::script::library_path_for(
            &project_dir,
            "assets/scripts/player.rs",
            Some(target.triple),
        );
        std::fs::create_dir_all(library.parent().unwrap()).unwrap();
        std::fs::write(&library, b"fake-script").unwrap();
        let libs = android_native_libs(&project, &project_dir, target, &runtime, false).unwrap();
        assert_eq!(
            libs,
            vec![
                ("arm64-v8a".to_string(), runtime.clone()),
                ("arm64-v8a".to_string(), library),
            ]
        );

        // Fast asks for the logic library too.
        let error =
            android_native_libs(&project, &project_dir, target, &runtime, true).unwrap_err();
        assert!(error.contains("haven't been compiled"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn desktop_web_and_android_ship_each_system_module() {
        let root = temp("system-modules");
        let (mut project, project_dir, _) = a_project(&root);
        let desktop = host().unwrap();
        let game = root.join("game");
        project.systems.push(crate::systems::GameSystem::new(
            "waves",
            "assets/scripts/waves.rs",
        ));

        // Not built yet: the build stops and says how to build it.
        let error = copy_scripts(&project, &project_dir, &game, desktop).unwrap_err();
        assert!(error.contains("wasm32-unknown-unknown"), "{error}");

        let module = crate::script::library_path_for(
            &project_dir,
            "assets/scripts/waves.rs",
            Some(crate::script::WEB_TARGET),
        );
        std::fs::create_dir_all(module.parent().unwrap()).unwrap();
        std::fs::write(&module, b"fake-wasm").unwrap();
        assert_eq!(
            copy_scripts(&project, &project_dir, &game, desktop).unwrap(),
            1
        );
        let shipped = crate::script::library_path_for(
            &game,
            "assets/scripts/waves.rs",
            Some(crate::script::WEB_TARGET),
        );
        assert_eq!(std::fs::read(shipped).unwrap(), b"fake-wasm");

        // A broken list stops the build with its fix.
        project.systems.push(project.systems[0].clone());
        let error = copy_scripts(&project, &project_dir, &game, desktop).unwrap_err();
        assert!(error.contains("rename one of them"), "{error}");
        project.systems.pop();

        // The web ships it flat in the build folder, under the name the
        // player looks up, which is where the page compiles script modules.
        let web = target(crate::script::WEB_TARGET).unwrap();
        let web_game = root.join("web-game");
        assert_eq!(
            copy_scripts(&project, &project_dir, &web_game, web).unwrap(),
            1
        );
        let flat = crate::script::build_dir(&web_game).join(module.file_name().unwrap());
        assert_eq!(flat.file_name().unwrap(), "waves.wasm");
        assert_eq!(std::fs::read(flat).unwrap(), b"fake-wasm");

        let modules = android::modules::Modules::plan(&project).unwrap();
        let android_game = root.join("android");
        let error = modules.stage(&project_dir, &android_game).unwrap_err();
        assert!(error.contains("core WebAssembly"), "{error}");
        let bytes = core_module("waves");
        std::fs::write(&module, &bytes).unwrap();
        assert_eq!(modules.stage(&project_dir, &android_game).unwrap(), 1);
        let path = crate::script::library_path_for(
            &android_game,
            "assets/scripts/waves.rs",
            Some(crate::script::WEB_TARGET),
        );
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_guest_language_system_ships_the_module_its_toolchain_built() {
        let root = temp("guest-systems");
        let (mut project, project_dir, _) = a_project(&root);
        let desktop = host().unwrap();
        let game = root.join("game");
        project.systems = vec![
            crate::systems::GameSystem::new("waves", "assets/scripts/waves.py"),
            crate::systems::GameSystem::new("ready", "assets/scripts/ready.wasm"),
        ];

        let error = copy_scripts(&project, &project_dir, &game, desktop).unwrap_err();
        assert!(error.contains("Python toolchain"), "{error}");

        let module = crate::script::lang::guest_wasm_path(&project_dir, "assets/scripts/waves.py");
        std::fs::create_dir_all(module.parent().unwrap()).unwrap();
        std::fs::write(&module, b"fake-component").unwrap();
        assert_eq!(
            copy_scripts(&project, &project_dir, &game, desktop).unwrap(),
            2
        );
        let shipped = crate::script::lang::guest_wasm_path(&game, "assets/scripts/waves.py");
        assert_eq!(std::fs::read(shipped).unwrap(), b"fake-component");
        // A web build takes the component language too; Android refuses it
        // before it starts.
        assert!(check_script_languages(&project, desktop).is_ok());
        let web = super::target("wasm32-unknown-unknown").unwrap();
        assert!(check_script_languages(&project, web).is_ok());
        let android = super::target("aarch64-linux-android").unwrap();
        let error = check_script_languages(&project, android).unwrap_err();
        assert!(error.contains("Android"), "{error}");

        // A C system and a prebuilt core one ship where the browser finds an
        // actor script's module, with their work budget.
        project.systems[0] = crate::systems::GameSystem::new("waves", "assets/scripts/waves.c");
        assert!(check_script_languages(&project, web).is_ok());
        let sources = project_dir.join("assets/scripts");
        std::fs::create_dir_all(&sources).unwrap();
        std::fs::write(sources.join("waves.c"), b"// source").unwrap();
        std::fs::write(sources.join("ready.wasm"), core_module("core")).unwrap();
        let module = crate::script::lang::guest_wasm_path(&project_dir, "assets/scripts/waves.c");
        std::fs::write(&module, core_module("c-guest")).unwrap();
        let web_game = root.join("web-game");
        assert_eq!(
            copy_scripts(&project, &project_dir, &web_game, web).unwrap(),
            2
        );
        let build = crate::script::build_dir(&web_game);
        assert_metered(&build.join("waves.wasm"), b"c-guest");
        assert_metered(&build.join("ready.wasm"), b"core");
        assert_android_modules(&project, &project_dir, &root, "assets/scripts/waves.c");

        let _ = std::fs::remove_dir_all(&root);
    }

    fn assert_android_modules(project: &Project, project_dir: &Path, root: &Path, source: &str) {
        let android_game = root.join("android-game");
        copy_assets(project_dir, &android_game).unwrap();
        let modules = android::modules::Modules::plan(project).unwrap();
        assert!(modules.native.is_empty());
        assert_eq!(modules.stage(project_dir, &android_game).unwrap(), 2);
        let guest = script::lang::guest_wasm_path(&android_game, source);
        assert_eq!(std::fs::read(guest).unwrap(), core_module("c-guest"));
        assert!(!android_game.join(source).exists());
        let ready = android_game.join("assets/scripts/ready.wasm");
        assert_eq!(std::fs::read(&ready).unwrap(), core_module("core"));
        std::fs::write(ready, b"\0asm\x0d\0\x01\0").unwrap();
        assert!(
            modules
                .stage(project_dir, &android_game)
                .unwrap_err()
                .contains("ready.wasm")
        );
    }

    #[test]
    fn a_guest_script_ships_its_module_and_a_prebuilt_one_rides_in_assets() {
        let root = temp("guest-scripts");
        let (mut project, project_dir, _) = a_project(&root);
        let target = host().unwrap();
        let game = root.join("game");
        for path in ["assets/scripts/walker.py", "assets/scripts/ready.wasm"] {
            project.scenes[0].actors[0].components.insert(
                crate::components::ActorComponent::Script {
                    path: path.to_string(),
                },
            );
        }
        let sources = project_dir.join("assets/scripts");
        std::fs::create_dir_all(&sources).unwrap();
        std::fs::write(sources.join("walker.py"), b"# source").unwrap();
        std::fs::write(sources.join("ready.wasm"), b"\0asm").unwrap();

        // Unbuilt, the guest stops the build rather than ship without it.
        let error = copy_scripts(&project, &project_dir, &game, target).unwrap_err();
        assert!(error.contains("walker.py hasn't been built"), "{error}");

        let module = script::lang::guest_wasm_path(&project_dir, "assets/scripts/walker.py");
        std::fs::create_dir_all(module.parent().unwrap()).unwrap();
        std::fs::write(&module, b"\0asm-guest").unwrap();
        assert_eq!(
            copy_scripts(&project, &project_dir, &game, target).unwrap(),
            2
        );
        let shipped = script::lang::guest_wasm_path(&game, "assets/scripts/walker.py");
        assert_eq!(std::fs::read(shipped).unwrap(), b"\0asm-guest");

        // Assets keep the prebuilt module and drop the guest's source.
        copy_assets(&project_dir, &game).unwrap();
        assert!(game.join("assets/scripts/ready.wasm").is_file());
        assert!(!game.join("assets/scripts/walker.py").exists());

        // Desktops and browsers run every language; Android refuses a guest
        // up front, before any long step, naming the script.
        assert!(check_script_languages(&project, target).is_ok());
        let web = super::target("wasm32-unknown-unknown").unwrap();
        assert!(check_script_languages(&project, web).is_ok());

        // Python needs the component host.
        let android = super::target(android::ARM64_TRIPLE).unwrap();
        assert!(check_script_languages(&project, android).is_err());
        let runtime = root.join("libblockloom_runtime.so");
        std::fs::write(&runtime, b"fake-so").unwrap();
        let error =
            android_native_libs(&project, &project_dir, android, &runtime, false).unwrap_err();
        assert!(error.contains("walker.py is a Python script"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A core module with a stack pointer and an export, as C and Rust build,
    /// the export named `marker` so a test can tell which one shipped.
    fn core_module(marker: &str) -> Vec<u8> {
        use wasm_encoder::*;
        let mut module = Module::new();
        let mut globals = GlobalSection::new();
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(0),
        );
        module.section(&globals);
        let mut exports = ExportSection::new();
        exports.export(marker, ExportKind::Global, 0);
        module.section(&exports);
        module.finish()
    }

    /// The module at `path` is valid, carries the browser's work budget and
    /// is the one marked `marker`.
    fn assert_metered(path: &Path, marker: &[u8]) {
        let bytes = std::fs::read(path).unwrap();
        wasmparser::Validator::new().validate_all(&bytes).unwrap();
        let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
        assert!(
            has(script::abi::WASM_FUEL.as_bytes()),
            "{} has no budget",
            path.display()
        );
        assert!(
            has(marker),
            "{} isn't the module it should be",
            path.display()
        );
    }

    #[test]
    fn a_web_build_ships_c_and_core_modules_where_rust_scripts_go() {
        let root = temp("web-guest-scripts");
        let (mut project, project_dir, _) = a_project(&root);
        let web = super::target("wasm32-unknown-unknown").unwrap();
        let game = root.join("game");
        let add = |project: &mut Project, path: &str| {
            project.scenes[0].actors[0].components.insert(
                crate::components::ActorComponent::Script {
                    path: path.to_string(),
                },
            );
        };
        add(&mut project, "assets/scripts/walker.c");
        add(&mut project, "assets/scripts/ready.wasm");
        let sources = project_dir.join("assets/scripts");
        std::fs::create_dir_all(&sources).unwrap();
        std::fs::write(sources.join("walker.c"), b"// source").unwrap();
        let core = &core_module("core");
        std::fs::write(sources.join("ready.wasm"), core).unwrap();
        assert!(check_script_languages(&project, web).is_ok());

        // Unbuilt, the C script stops the build rather than ship without it.
        let error = copy_scripts(&project, &project_dir, &game, web).unwrap_err();
        assert!(error.contains("walker.c hasn't been built"), "{error}");
        let module = script::lang::guest_wasm_path(&project_dir, "assets/scripts/walker.c");
        std::fs::create_dir_all(module.parent().unwrap()).unwrap();
        std::fs::write(&module, core_module("c-guest")).unwrap();
        assert_eq!(copy_scripts(&project, &project_dir, &game, web).unwrap(), 2);
        let build = script::build_dir(&game);
        assert_metered(&build.join("walker.wasm"), b"c-guest");
        assert_metered(&build.join("ready.wasm"), b"core");
        assert_android_modules(&project, &project_dir, &root, "assets/scripts/walker.c");

        // A component ships turned into JS and core modules, and a prebuilt
        // one carries no runtime warning.
        let component = script::web_component::tests::tiny_component();
        std::fs::write(sources.join("ready.wasm"), &component).unwrap();
        assert_eq!(copy_scripts(&project, &project_dir, &game, web).unwrap(), 2);
        let js = script::web_component::script(&game, "assets/scripts/ready.wasm");
        assert!(
            std::fs::read_to_string(&js)
                .unwrap()
                .ends_with("return instantiate;\n")
        );
        assert!(runtime_warnings(&project, &game).is_empty());

        // A broken component stops the build, naming the script.
        std::fs::write(sources.join("ready.wasm"), b"\0asm\x0d\0\x01\0broken").unwrap();
        let error = copy_scripts(&project, &project_dir, &game, web).unwrap_err();
        assert!(error.contains("ready.wasm: couldn't turn it"), "{error}");

        // Two scripts that would land on one module name stop the build.
        std::fs::write(sources.join("ready.wasm"), core).unwrap();
        add(&mut project, "assets/other/walker.wasm");
        std::fs::create_dir_all(project_dir.join("assets/other")).unwrap();
        std::fs::write(project_dir.join("assets/other/walker.wasm"), core).unwrap();
        let error = copy_scripts(&project, &project_dir, &game, web).unwrap_err();
        assert!(error.contains("would ship as the same module"), "{error}");

        std::fs::remove_file(project_dir.join("assets/other/walker.wasm")).unwrap();
        project.scenes[0].actors[0]
            .components
            .remove_script("assets/other/walker.wasm");

        // Every language runs on the web; one that brings its runtime along
        // ships with a warning that says how much it adds.
        add(&mut project, "assets/scripts/mover.py");
        assert!(check_script_languages(&project, web).is_ok());
        std::fs::write(sources.join("mover.py"), b"# source").unwrap();
        let module = script::lang::guest_wasm_path(&project_dir, "assets/scripts/mover.py");
        std::fs::write(&module, &component).unwrap();
        assert_eq!(copy_scripts(&project, &project_dir, &game, web).unwrap(), 3);
        let warnings = runtime_warnings(&project, &game);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0]
                .starts_with("assets/scripts/mover.py is Python, which brings its whole runtime"),
            "{}",
            warnings[0]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A fabricated SDK tree with stub tools: aapt2 `compile` touches its
    /// `-o`, `link` writes an empty zip there, zipalign/apksigner copy
    /// input to output. Unix-only, like the assembly test it exercises.
    #[cfg(unix)]
    fn stub_apk_tools(root: &Path) -> android::AppConfig {
        use std::os::unix::fs::PermissionsExt;
        let sdk = root.join("sdk");
        let bin = sdk.join("build-tools").join(android::BUILD_TOOLS);
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(sdk.join("cmdline-tools/latest/bin")).unwrap();
        std::fs::write(sdk.join("cmdline-tools/latest/bin/sdkmanager"), b"fake").unwrap();
        std::fs::create_dir_all(sdk.join("platforms").join(android::PLATFORM)).unwrap();
        std::fs::write(
            sdk.join("platforms")
                .join(android::PLATFORM)
                .join("android.jar"),
            b"fake",
        )
        .unwrap();
        std::fs::create_dir_all(sdk.join("platform-tools")).unwrap();
        std::fs::write(sdk.join("platform-tools").join("adb"), b"fake").unwrap();
        let aapt2_body = "#!/bin/sh\nout=\"\"\nprev=\"\"\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=\"$a\"; fi\n  prev=\"$a\"\ndone\nif [ \"$1\" = \"link\" ]; then\n  printf '\\120\\113\\005\\006\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000' > \"$out\"\nelse\n  touch \"$out\"\nfi\n";
        let aapt2 = bin.join("aapt2");
        std::fs::write(&aapt2, aapt2_body).unwrap();
        std::fs::set_permissions(&aapt2, std::fs::Permissions::from_mode(0o755)).unwrap();
        let zipalign = bin.join("zipalign");
        std::fs::write(
            &zipalign,
            "#!/bin/sh\n[ \"$1\" != -c ] || exit 0\ncp \"$5\" \"$6\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&zipalign, std::fs::Permissions::from_mode(0o755)).unwrap();
        let apksigner = bin.join("apksigner");
        std::fs::write(
            &apksigner,
            "#!/bin/sh\n[ \"$1\" != verify ] || exit 0\nout=\"\"\nprev=\"\"\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"--out\" ]; then out=\"$a\"; fi\n  prev=\"$a\"\ndone\nlast=\"\"\nfor a in \"$@\"; do last=\"$a\"; done\ncp \"$last\" \"$out\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&apksigner, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A matching-major NDK with a linker wrapper for the probes.
        let ndk_bin = sdk
            .join("ndk/27.0.0/toolchains/llvm/prebuilt")
            .join(android::host_tag())
            .join("bin");
        std::fs::create_dir_all(&ndk_bin).unwrap();
        let metadata = sdk.join("ndk/27.0.0/meta");
        std::fs::create_dir_all(&metadata).unwrap();
        std::fs::write(metadata.join("system_libs.json"), "{}").unwrap();
        let reader = ndk_bin.join("llvm-readelf");
        let versions = android::PLAYER_ABI
            .map(|v| format!("{:08x}", v.swap_bytes()))
            .join(" ");
        std::fs::write(&reader, format!(
            "#!/bin/sh\ncat <<'EOF'\nMachine: AArch64\nType: DYN\nLOAD R E 0x4000\n1 ANativeActivity_onCreate\nHex dump of section '.blockloom.abi':\n0x00000488 {versions} ................\nEOF\n"
        )).unwrap();
        std::fs::set_permissions(&reader, std::fs::Permissions::from_mode(0o755)).unwrap();
        let strip = ndk_bin.join("llvm-strip");
        std::fs::write(&strip, "#!/bin/sh\ncp \"$4\" \"$3\"\n").unwrap();
        std::fs::set_permissions(&strip, std::fs::Permissions::from_mode(0o755)).unwrap();
        for name in [
            format!("{}{}-clang", android::ARM64_TRIPLE, android::MIN_SDK),
            "llvm-ar".to_string(),
        ] {
            std::fs::write(ndk_bin.join(name), b"fake").unwrap();
        }
        std::fs::write(
            sdk.join("ndk/27.0.0/source.properties"),
            b"Pkg.Revision = 27.0.0\n",
        )
        .unwrap();
        android::AppConfig {
            sdk_path: Some(sdk),
            ndk_path: None,
            licenses_accepted: true,
        }
    }

    #[test]
    #[cfg(unix)]
    fn an_android_build_stages_the_game_and_assembles_an_apk() {
        if !android::jdk_status().ok
            || !android::rust_target_status(android::ARM64_TRIPLE).ok
            || android::keytool().is_err()
        {
            eprintln!("SKIP: needs JDK 25, the Android Rust std and keytool");
            return;
        }
        let root = temp("android-apk");
        let (project, project_dir, _) = a_project(&root);
        let target = target(android::ARM64_TRIPLE).unwrap();
        let config = stub_apk_tools(&root);
        let runtime = root.join("libblockloom_runtime.so");
        std::fs::write(&runtime, b"fake-so").unwrap();

        let cooked = root.join("cooked.bin");
        std::fs::write(&cooked, b"cooked").unwrap();
        let built = build_android_with_config(
            &project,
            &project_dir,
            target,
            &runtime,
            &root.join("out"),
            BuildOptions {
                extras: vec![ExtraFile {
                    to: "plugins/a/cooked/x.bin".to_string(),
                    from: cooked,
                }],
                ..BuildOptions::default()
            },
            &config,
        )
        .unwrap();

        assert!(!built.dir.join("assets").exists());
        assert!(!built.dir.join("apk-work").exists());
        assert!(built.binary.is_file());
        assert_eq!(built.binary.extension().unwrap().to_string_lossy(), "apk");
        assert!(built.size > 0);
        assert!(built.archive.is_file());
        assert!(!built.compiled);
        assert!(!built.cached);
        let zip = zip::ZipArchive::new(std::fs::File::open(&built.archive).unwrap()).unwrap();
        let names = zip.file_names().collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(names.iter().filter(|n| n.ends_with(".apk")).count(), 1);
        assert!(!names.iter().any(|path| path.contains("apk-work/")));
        let file = std::fs::File::open(&built.binary).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        assert!(archive.by_name("assets/plugins/a/cooked/x.bin").is_ok());
        assert!(archive.by_name("assets/assets/sprites/ball.png").is_ok());
        let mut pack = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("assets/game.pack").unwrap(), &mut pack)
            .unwrap();
        let pack = GamePack::from_json(&pack, "test APK").unwrap();
        assert_eq!(pack.title(), "Pond Game");
        assert!(!pack.hdr);
        assert!(
            archive
                .by_name("lib/arm64-v8a/libblockloom_runtime.so")
                .is_ok()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn an_android_build_reuses_the_apk_when_nothing_changed() {
        if !android::jdk_status().ok
            || !android::rust_target_status(android::ARM64_TRIPLE).ok
            || android::keytool().is_err()
        {
            eprintln!("SKIP: needs JDK 25, the Android Rust std and keytool");
            return;
        }
        let root = temp("android-cache");
        let (project, project_dir, _) = a_project(&root);
        let target = target(android::ARM64_TRIPLE).unwrap();
        let config = stub_apk_tools(&root);
        let runtime = root.join("libblockloom_runtime.so");
        std::fs::write(&runtime, b"fake-so").unwrap();
        let out = root.join("out");

        let first = build_android_with_config(
            &project,
            &project_dir,
            target,
            &runtime,
            &out,
            BuildOptions::default(),
            &config,
        )
        .unwrap();
        assert!(!first.cached);
        // A leftover proves the second build did not clear the dir.
        std::fs::write(first.dir.join("leftover.txt"), b"old").unwrap();

        let second = build_android_with_config(
            &project,
            &project_dir,
            target,
            &runtime,
            &out,
            BuildOptions::default(),
            &config,
        )
        .unwrap();
        assert!(second.cached);
        assert_eq!(second.binary, first.binary);
        assert!(second.dir.join("leftover.txt").is_file());

        for file in [&second.binary, &second.archive] {
            let original = std::fs::read(file).unwrap();
            std::fs::write(file, vec![0; original.len()]).unwrap();
            assert!(
                android_cached_build(
                    &project,
                    &project_dir,
                    target,
                    &runtime,
                    &BuildOptions::default(),
                    &config,
                    &second.dir
                )
                .is_none()
            );
            std::fs::write(file, original).unwrap();
        }

        // A new asset busts the fingerprint, so the next build rebuilds
        // and clears the leftover.
        std::fs::write(project_dir.join("assets/sprites/new.png"), b"png").unwrap();
        let third = build_android_with_config(
            &project,
            &project_dir,
            target,
            &runtime,
            &out,
            BuildOptions::default(),
            &config,
        )
        .unwrap();
        assert!(!third.cached);
        assert!(!third.dir.join("leftover.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
