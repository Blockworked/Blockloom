//! Android SDK, NDK and device tools for APK and Google Play exports.
//! Both targets run the SDR player with optional native multiplayer.

use crate::{project, script};
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub mod crashes;
mod device_log;
pub use device_log::{Startup, smoke};
mod icons;
#[path = "android_keyring.rs"]
mod keyring;
#[cfg(not(target_arch = "wasm32"))]
mod license;
pub mod listing;
pub mod modules;
pub(crate) mod native;
pub mod play;
pub mod players;
#[cfg(not(target_arch = "wasm32"))]
pub mod registration;
#[path = "android_tuning.rs"]
mod tuning;

pub use tuning::Acceleration;

/// arm64 phones and tablets, the v1 device target.
pub const ARM64_TRIPLE: &str = "aarch64-linux-android";
/// x86_64 emulator image, for the dev loop.
pub const EMULATOR_TRIPLE: &str = "x86_64-linux-android";

/// The four little-endian words in the Android player's .blockloom.abi section.
pub const PLAYER_ABI: [u32; 4] = [
    script::abi::ABI_VERSION,
    crate::codegen::LOGIC_ABI_VERSION,
    crate::pack::CROSS_PACK_VERSION,
    blockloom_plugin_api::versions::PLUGIN_ABI,
];

/// The one platform `sdkmanager` installs.
pub const PLATFORM: &str = "android-36";
/// The build-tools line matching that platform.
pub const BUILD_TOOLS: &str = "36.0.0";
/// The NDK major Blockloom pins. Patch bumps are fine; a new major is a
/// deliberate change, since the linker path below moves with it.
pub const NDK_MAJOR: &str = "27";
/// The lowest API a v1 APK runs on.
pub const MIN_SDK: u32 = 29;
/// The API a v1 APK targets, beside the platform pin.
pub const TARGET_SDK: u32 = 36;
/// Keep the player, engine plugins, scripts and compiled blocks aligned alike.
pub const NATIVE_LINK_ARGS: [&str; 2] = [
    "-Clink-arg=-Wl,-z,max-page-size=16384",
    "-Clink-arg=-Wl,--build-id=sha1",
];
/// SDK command line tools, keytool, jarsigner and bundletool share this JDK.
pub const JDK_MAJOR: u32 = 25;

/// Whether `triple` is one of the Android targets.
pub fn is_android(triple: &str) -> bool {
    triple == ARM64_TRIPLE || triple == EMULATOR_TRIPLE
}

/// The ABI folder an Android `.so` ships under inside the APK.
pub fn abi(triple: &str) -> Option<&'static str> {
    match triple {
        ARM64_TRIPLE => Some("arm64-v8a"),
        EMULATOR_TRIPLE => Some("x86_64"),
        _ => None,
    }
}

// ─── App config ──────────────────────────────────────────────────────────
// Paths are settings, never env lookups: Blockloom does not read
// `ANDROID_HOME`, `ANDROID_SDK_ROOT` or `ANDROID_NDK_HOME`.

/// What the App Settings dialog keeps: where the SDK and NDK live and
/// whether the user accepted their licenses. Keystore passwords never land
/// here; release signing asks on each build.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Schema)]
pub struct AppConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdk_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ndk_path: Option<PathBuf>,
    /// Set only through the licenses prompt, never by piping yes.
    #[serde(default)]
    pub licenses_accepted: bool,
}

fn config_path() -> PathBuf {
    project::data_dir().join("android.json")
}

fn load_from(path: &Path) -> AppConfig {
    let Ok(text) = std::fs::read_to_string(path) else {
        return AppConfig::default();
    };
    serde_json::from_str(&text).unwrap_or_else(|error| {
        tracing::warn!(
            "Ignoring an unreadable Android config ({}): {error}",
            path.display()
        );
        AppConfig::default()
    })
}

fn save_to(config: &AppConfig, path: &Path) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

/// The saved config, or defaults when nothing was saved yet.
pub fn load() -> AppConfig {
    load_from(&config_path())
}

/// Writes the config back to the data dir.
pub fn save(config: &AppConfig) -> Result<(), String> {
    save_to(config, &config_path())
}

/// Points the SDK row at `path` (empty clears back to the default) and
/// answers the resolved dir. Never touches `ANDROID_HOME` or friends: the
/// row is the only source of truth.
pub fn set_sdk_path(path: &str) -> Result<PathBuf, String> {
    let mut config = load();
    let trimmed = path.trim();
    config.sdk_path = if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    };
    let resolved = sdk_dir(&config);
    save(&config)?;
    Ok(resolved)
}

/// Points the NDK row at `path` (empty clears back to the pinned NDK inside
/// the SDK) and answers the resolved dir.
pub fn set_ndk_path(path: &str) -> Result<PathBuf, String> {
    let mut config = load();
    let trimmed = path.trim();
    config.ndk_path = if trimmed.is_empty() {
        None
    } else {
        let dir = PathBuf::from(trimmed);
        if !dir.is_dir() {
            return Err(format!("{} isn't a directory.", dir.display()));
        }
        Some(dir)
    };
    let resolved = ndk_dir(&config);
    save(&config)?;
    Ok(resolved)
}

/// `~/Blockloom/android-sdk`, or under `BLOCKLOOM_DATA_DIR` when set, so a
/// test run never touches the real one.
pub fn default_sdk_dir() -> PathBuf {
    if std::env::var_os("BLOCKLOOM_DATA_DIR").is_some() {
        return project::data_dir().join("android-sdk");
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Blockloom")
        .join("android-sdk")
}

/// The SDK row, or the default when the user never pointed it elsewhere.
pub fn sdk_dir(config: &AppConfig) -> PathBuf {
    // Hub paths apply to this editor process without changing saved settings.
    if let Some(path) = std::env::var_os("BLOCKLOOM_HUB_ANDROID_SDK") {
        return PathBuf::from(path);
    }
    config.sdk_path.clone().unwrap_or_else(default_sdk_dir)
}

/// The NDK row, or the pinned NDK inside the SDK when unset.
pub fn ndk_dir(config: &AppConfig) -> PathBuf {
    if let Some(path) = std::env::var_os("BLOCKLOOM_HUB_ANDROID_NDK") {
        return PathBuf::from(path);
    }
    config.ndk_path.clone().unwrap_or_else(|| {
        // The exact patch dir varies per install; prefer a matching major.
        let root = sdk_dir(config).join("ndk");
        if let Ok(entries) = std::fs::read_dir(&root) {
            let mut found: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .is_some_and(|name| name.to_string_lossy().starts_with(NDK_MAJOR))
                })
                .collect();
            found.sort();
            if let Some(newest) = found.pop() {
                return newest;
            }
        }
        root.join(format!("{NDK_MAJOR}.0.0"))
    })
}

// ─── Per-project Android settings ────────────────────────────────────────
// applicationId, version and icons stay in Project settings (the project
// file), while SDK/NDK paths and the license stamp stay in the app config
// above. Empty means the default: the id from the project name, version
// 1 / 1.0.0.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub enum Orientation {
    #[default]
    Automatic,
    Landscape,
    Portrait,
}

impl Orientation {
    fn manifest(self) -> &'static str {
        match self {
            Self::Automatic => "unspecified",
            Self::Landscape => "userLandscape",
            Self::Portrait => "userPortrait",
        }
    }
    fn automatic(&self) -> bool {
        *self == Self::Automatic
    }
}

fn is_allowed(enabled: &bool) -> bool {
    *enabled
}

/// The Play-store-style rows of Project settings. Old project files carry
/// none of these, so everything defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct AndroidSettings {
    /// Overrides `com.blockloom.game.<sanitized name>` when non-empty.
    pub application_id: String,
    /// 0 in an old file means 1.
    pub version_code: u32,
    /// Empty in an old file means `1.0.0`.
    pub version_name: String,
    #[serde(skip_serializing_if = "Orientation::automatic")]
    pub orientation: Orientation,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub keep_screen_on: bool,
    #[serde(skip_serializing_if = "is_allowed")]
    pub allow_backup: bool,
    /// Release keystore for this game, as an absolute path. Empty signs
    /// with the debug keystore instead. Passwords are never stored here;
    /// each build asks for them (or reads the env, see below).
    pub keystore: String,
    /// Which key inside that keystore signs the APK. Empty is only fine
    /// when no keystore is set.
    pub key_alias: String,
    /// The ARM64 build is for a VR headset that runs its own games, like a
    /// Quest, and opens in VR.
    #[serde(default)]
    pub headset: bool,
    /// Let an XR plugin ask the player to use physical room surfaces.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub room_surfaces: bool,
}

impl Default for AndroidSettings {
    fn default() -> Self {
        Self {
            application_id: String::new(),
            version_code: 1,
            version_name: "1.0.0".to_string(),
            orientation: Orientation::Automatic,
            keep_screen_on: false,
            allow_backup: true,
            keystore: String::new(),
            key_alias: String::new(),
            headset: false,
            room_surfaces: false,
        }
    }
}

impl AndroidSettings {
    /// The id the APK builds with: the override, or the project name made
    /// package-safe. An invalid override stops the build, not the default.
    pub fn application_id_for(&self, project_name: &str) -> Result<String, String> {
        let id = if self.application_id.trim().is_empty() {
            sanitize_application_id(project_name)
        } else {
            self.application_id.trim().to_string()
        };
        validate_application_id(&id)?;
        Ok(id)
    }

    pub fn version_code_or_default(&self) -> u32 {
        self.version_code.max(1)
    }

    pub fn version_name_or_default(&self) -> String {
        if self.version_name.trim().is_empty() {
            "1.0.0".to_string()
        } else {
            self.version_name.trim().to_string()
        }
    }
}

// ─── applicationId ───────────────────────────────────────────────────────

/// The Play-store-style id for a project: `com.blockloom.game.<name>` with
/// anything outside `[a-z0-9_]` turned into underscores, lowercased.
pub fn sanitize_application_id(project_name: &str) -> String {
    let mut stem: String = project_name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    while stem.starts_with('_') {
        stem.remove(0);
    }
    if stem.is_empty() || !stem.starts_with(|c: char| c.is_ascii_alphabetic()) {
        stem.insert(0, 'g');
    }
    format!("com.blockloom.game.{stem}")
}

/// An id is segments of letters, digits and underscores, starting with a
/// letter, at least two segments deep.
pub fn validate_application_id(id: &str) -> Result<(), String> {
    let segments: Vec<&str> = id.split('.').collect();
    if segments.len() < 2 {
        return Err(format!("\"{id}\" needs at least two dot-separated parts"));
    }
    for segment in &segments {
        let mut chars = segment.chars();
        match chars.next() {
            Some(first) if first.is_ascii_alphabetic() => {}
            _ => return Err(format!("\"{id}\": each part must start with a letter")),
        }
        if !segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(format!(
                "\"{id}\": use only letters, digits and underscores"
            ));
        }
    }
    Ok(())
}

// ─── Status probes ───────────────────────────────────────────────────────
// Every probe is read-only and needs no device. The Build dialog and
// `android-status` report these; the SDK install flow fixes them.

/// One row of the Settings dialog: what was found and whether it is enough.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct ToolStatus {
    pub ok: bool,
    pub detail: String,
}

fn missing(detail: impl Into<String>) -> ToolStatus {
    ToolStatus {
        ok: false,
        detail: detail.into(),
    }
}

/// `java -version` on PATH, parsed for the major version.
pub fn jdk_status() -> ToolStatus {
    let output = crate::process::background_command("java")
        .arg("-version")
        .output();
    let Ok(output) = output else {
        return missing(format!(
            "No `java` on PATH. Install JDK {JDK_MAJOR} (the latest LTS), then point the SDK rows at it."
        ));
    };
    // `java -version` writes to stderr, e.g. `openjdk version "25" ...`.
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    let version = text
        .split('"')
        .nth(1)
        .and_then(|v| v.split('.').next())
        .and_then(|v| v.parse::<u32>().ok());
    match version {
        Some(major) if major == JDK_MAJOR => ToolStatus {
            ok: true,
            detail: format!("JDK {major} on PATH."),
        },
        Some(major) => missing(format!(
            "Found JDK {major}, but the Android toolchain pins JDK {JDK_MAJOR}. Install it and put it first on PATH."
        )),
        None => missing("`java -version` didn't name a version. Install JDK 25 (the latest LTS)."),
    }
}

/// The SDK rows: cmdline-tools, the pinned platform and build-tools, and
/// platform-tools for adb. Pointing at an existing install reuses it; only
/// missing pieces download.
pub fn sdk_status(config: &AppConfig) -> ToolStatus {
    let sdk = sdk_dir(config);
    if !sdk.is_dir() {
        return missing(format!(
            "No SDK at {}. Install one in App Settings or point the row at an existing install.",
            sdk.display()
        ));
    }
    let mut absent: Vec<String> = Vec::new();
    if script_tool(&sdk.join("cmdline-tools/latest/bin"), "sdkmanager").is_none() {
        absent.push("cmdline-tools (sdkmanager)".to_string());
    }
    if !sdk.join("platforms").join(PLATFORM).is_dir() {
        absent.push(PLATFORM.to_string());
    }
    // An empty build-tools dir probes as present but assembles nothing: a
    // stopped download leaves exactly that behind. The APK assembly needs
    // these three, so each is named on its own (`apksigner.bat` on Windows).
    let build_tools = sdk.join("build-tools").join(BUILD_TOOLS);
    for tool in ["aapt2", "zipalign", "apksigner"] {
        let present = script_tool(&build_tools, tool)
            .or_else(|| {
                let native = build_tools.join(exe(tool));
                native.is_file().then_some(native)
            })
            .is_some();
        if !present {
            absent.push(format!("build-tools {BUILD_TOOLS} ({tool})"));
        }
    }
    let adb = sdk.join("platform-tools").join(exe("adb"));
    if !adb.is_file() {
        absent.push("platform-tools (adb)".to_string());
    }
    if absent.is_empty() {
        ToolStatus {
            ok: true,
            detail: format!(
                "SDK at {}: {PLATFORM}, build-tools {BUILD_TOOLS}, adb present.",
                sdk.display()
            ),
        }
    } else {
        missing(format!(
            "SDK at {} is missing: {}.",
            sdk.display(),
            absent.join(", ")
        ))
    }
}

fn exe(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}

/// Resolves a script-like SDK tool inside `dir`: `sdkmanager`, `avdmanager`,
/// `apksigner` and the NDK clang wrappers ship as `.bat`/`.cmd` on Windows
/// and as extensionless scripts elsewhere. All spellings are tried on every
/// host (Windows order first), so a Windows SDK unpacked on disk probes the
/// same however it is read, and tests cover the `.bat` layout on Linux too.
fn script_tool(dir: &Path, stem: &str) -> Option<PathBuf> {
    [
        dir.join(format!("{stem}.bat")),
        dir.join(format!("{stem}.cmd")),
        dir.join(exe(stem)),
        dir.join(stem),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file())
}

/// Builds a `Command` for an SDK tool path. `.bat`/`.cmd` files don't run
/// through `CreateProcess` directly, so on Windows they are invoked as
/// `cmd /C <tool> <args>`.
fn tool_command(tool: &Path) -> Command {
    let is_script = matches!(
        tool.extension().and_then(|ext| ext.to_str()),
        Some(ext) if ext.eq_ignore_ascii_case("bat") || ext.eq_ignore_ascii_case("cmd")
    );
    if cfg!(windows) && is_script {
        let mut command = crate::process::background_command("cmd");
        command.arg("/C").arg(tool);
        command
    } else {
        crate::process::background_command(tool)
    }
}

/// Finds `bash` the way `scripts/run-bash.py` does: PATH first, then the
/// default Git for Windows spots. The Android runtime build needs it for
/// `scripts/prepare-patched-deps.sh`, even when Git Bash isn't on PATH.
fn bash_program() -> PathBuf {
    // `bash --version` succeeding means PATH already resolves it.
    let on_path = crate::process::background_command("bash")
        .arg("--version")
        .output()
        .is_ok();
    if on_path {
        return PathBuf::from("bash");
    }
    #[cfg(windows)]
    {
        let program_files = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        let program_files_x86 = std::env::var_os("ProgramFiles(x86)")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
        for candidate in [
            program_files.join("Git/bin/bash.exe"),
            program_files.join("Git/usr/bin/bash.exe"),
            program_files_x86.join("Git/bin/bash.exe"),
        ] {
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from("bash")
}

/// The NDK row: the directory, its `source.properties` pin, and the clang
/// wrapper the Rust linker rides on.
pub fn ndk_status(config: &AppConfig) -> ToolStatus {
    let ndk = ndk_dir(config);
    if !ndk.is_dir() {
        return missing(format!(
            "No NDK at {}. Install NDK major {NDK_MAJOR} beside the SDK or point the row at one.",
            ndk.display()
        ));
    }
    let properties = std::fs::read_to_string(ndk.join("source.properties")).unwrap_or_default();
    let revision = properties
        .lines()
        .find_map(|line| line.strip_prefix("Pkg.Revision = "))
        .unwrap_or("unknown");
    if !revision
        .split('.')
        .next()
        .is_some_and(|major| major == NDK_MAJOR)
    {
        return missing(format!(
            "NDK at {} is revision {revision}, but Blockloom pins major {NDK_MAJOR}.",
            ndk.display()
        ));
    }
    match ndk_clang(&ndk, host_tag()) {
        Some(clang) => ToolStatus {
            ok: true,
            detail: format!(
                "NDK r{revision} at {}, linker {}.",
                ndk.display(),
                clang.display()
            ),
        },
        None => missing(format!(
            "NDK at {} has no prebuilt clang for this machine, so Rust can't link for Android.",
            ndk.display()
        )),
    }
}

/// The prebuilt tuple dir name for the machine doing the building.
pub fn host_tag() -> &'static str {
    match std::env::consts::OS {
        "windows" => "windows-x86_64",
        "macos" => "darwin-x86_64",
        _ => "linux-x86_64",
    }
}

/// The NDK clang wrapper Rust links Android targets through, if present.
/// On Windows these wrappers are `.cmd` files (`...-clang.cmd`), not the
/// `.exe` `exe()` would name, so both spellings are probed.
fn ndk_wrapper(bin: &Path, stem: &str) -> Option<PathBuf> {
    script_tool(bin, stem).or_else(|| {
        let native = bin.join(exe(stem));
        native.is_file().then_some(native)
    })
}

/// The NDK clang wrapper Rust links Android targets through, if present.
pub fn ndk_clang(ndk: &Path, host: &str) -> Option<PathBuf> {
    let prebuilt = ndk.join("toolchains/llvm/prebuilt").join(host).join("bin");
    // Either triple's wrapper probes whether this machine can link at all;
    // per-triple builds take `ndk_clang_for` below instead.
    [
        format!("{ARM64_TRIPLE}{MIN_SDK}-clang"),
        format!("{EMULATOR_TRIPLE}{MIN_SDK}-clang"),
    ]
    .iter()
    .find_map(|name| ndk_wrapper(&prebuilt, name))
}

/// Rust links through the wrapper whose default target matches the objects.
pub fn ndk_clang_for(ndk: &Path, host: &str, triple: &str) -> Option<PathBuf> {
    let bin = ndk.join("toolchains/llvm/prebuilt").join(host).join("bin");
    ndk_wrapper(&bin, &format!("{triple}{MIN_SDK}-clang"))
}

/// The `CARGO_TARGET_*_LINKER` env spelling for `triple`, pointed at the
/// NDK clang wrapper. Callers merge this into the environment (or a cargo
/// snippet beside the one `blockstitch-local` uses), never overwriting the
/// user's own linker choice.
pub fn cargo_linker_env(config: &AppConfig, triple: &str) -> Option<(String, PathBuf)> {
    let clang = ndk_clang_for(&ndk_dir(config), host_tag(), triple)?;
    let var = format!(
        "CARGO_TARGET_{}_LINKER",
        triple.to_uppercase().replace('-', "_")
    );
    Some((var, clang))
}

/// Whether rustc's `std` for `triple` is installed. The linker half is the
/// NDK probe above; this is the `std` half `script::target_installed`
/// already covers.
pub fn rust_target_status(triple: &str) -> ToolStatus {
    match script::target_installed(triple) {
        Ok(()) => ToolStatus {
            ok: true,
            detail: format!("rustc knows {triple} with its std installed."),
        },
        Err(error) => {
            // `target_installed` already names the fix when the std is
            // missing; only add it for the other failures.
            let detail = if error.contains("rustup target add") {
                error
            } else {
                format!("{error} (`rustup target add {triple}`).")
            };
            missing(detail)
        }
    }
}

/// Everything `just android-check` reports: no device needed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct AndroidStatus {
    pub sdk_path: PathBuf,
    pub ndk_path: PathBuf,
    pub licenses_accepted: bool,
    pub jdk: ToolStatus,
    pub sdk: ToolStatus,
    pub ndk: ToolStatus,
    pub bundletool: ToolStatus,
    #[serde(default)]
    pub players: Option<ToolStatus>,
    pub rust_arm64: ToolStatus,
    pub rust_emulator: ToolStatus,
    /// Whether each row could build today.
    pub ready_arm64: bool,
    pub ready_emulator: bool,
    /// The one-line reason when a row is not ready.
    pub note_arm64: String,
    pub note_emulator: String,
    /// The emulator dev loop: binary, image and AVDs with run state.
    pub emulator: EmulatorStatus,
}

/// Probes the machine as it stands. Pure reads, safe to call headless.
pub fn status() -> AndroidStatus {
    status_for(&load())
}

fn status_for(config: &AppConfig) -> AndroidStatus {
    let jdk = jdk_status();
    let sdk = sdk_status(config);
    let ndk = ndk_status(config);
    let rust_arm64 = rust_target_status(ARM64_TRIPLE);
    let rust_emulator = rust_target_status(EMULATOR_TRIPLE);
    let (ready_arm64, note_arm64) = readiness(config, ARM64_TRIPLE, &jdk, &sdk, &ndk, &rust_arm64);
    let (ready_emulator, note_emulator) =
        readiness(config, EMULATOR_TRIPLE, &jdk, &sdk, &ndk, &rust_emulator);
    AndroidStatus {
        sdk_path: sdk_dir(config),
        ndk_path: ndk_dir(config),
        licenses_accepted: config.licenses_accepted,
        bundletool: play::status(),
        players: players::status(),
        jdk,
        sdk,
        ndk,
        rust_arm64,
        rust_emulator,
        ready_arm64,
        ready_emulator,
        note_arm64,
        note_emulator,
        emulator: emulator_status_for(config),
    }
}

fn readiness(
    config: &AppConfig,
    triple: &str,
    jdk: &ToolStatus,
    sdk: &ToolStatus,
    ndk: &ToolStatus,
    rust: &ToolStatus,
) -> (bool, String) {
    for row in [jdk, sdk, ndk, rust] {
        if !row.ok {
            return (false, row.detail.clone());
        }
    }
    if cargo_linker_env(config, triple).is_none() {
        return (
            false,
            format!("No NDK linker for {triple}: reinstall the Android NDK in App settings."),
        );
    }
    if !config.licenses_accepted {
        return (
            false,
            "The SDK licenses aren't accepted yet. Read them in App Settings first.".to_string(),
        );
    }
    (true, "Ready to build for Android.".to_string())
}

/// Whether the Android toolchain can build for this target.
pub fn readiness_for(triple: &str) -> (bool, String) {
    readiness_for_config(&load(), triple)
}

/// [`readiness_for`] against an explicit config, so builds and tests name
/// a toolchain without touching the saved one.
pub fn readiness_for_config(config: &AppConfig, triple: &str) -> (bool, String) {
    let jdk = jdk_status();
    let sdk = sdk_status(config);
    let ndk = ndk_status(config);
    let rust = rust_target_status(triple);
    readiness(config, triple, &jdk, &sdk, &ndk, &rust)
}

/// One connected device or emulator, as `adb devices` names it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct Device {
    pub serial: String,
    pub state: String,
    pub emulator: bool,
    #[serde(default)]
    pub abis: Vec<String>,
    #[serde(default)]
    pub api_level: u32,
    #[serde(default)]
    pub page_size: u32,
}

impl Device {
    fn read_properties(&mut self, output: &str) {
        let mut lines = output.lines().map(str::trim);
        self.abis = lines
            .next()
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|abi| !abi.is_empty())
            .map(str::to_string)
            .collect();
        self.api_level = lines
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or_default();
        self.page_size = lines
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or_default();
    }

    /// Prefer the device's first supported ABI, including on ARM emulators.
    pub fn build_target(&self) -> Result<&'static str, &'static str> {
        if self.api_level != 0 && self.api_level < MIN_SDK {
            return Err("Android too old: use Android 10 or newer.");
        }
        for abi in &self.abis {
            match abi.as_str() {
                "arm64-v8a" => return Ok(ARM64_TRIPLE),
                "x86_64" => return Ok(EMULATOR_TRIPLE),
                _ => {}
            }
        }
        if self.abis.is_empty() {
            return Ok(if self.emulator && !cfg!(target_arch = "aarch64") {
                EMULATOR_TRIPLE
            } else {
                ARM64_TRIPLE
            });
        }
        Err("Unsupported CPU: choose an arm64 or x86_64 device.")
    }

    pub fn build_detail(&self) -> String {
        let mut text = match self.build_target() {
            Ok(ARM64_TRIPLE) => "Android arm64".to_string(),
            Ok(_) => "Android x86_64".to_string(),
            Err(error) => return error.to_string(),
        };
        if self.api_level > 0 {
            text.push_str(&format!(", API {}", self.api_level));
        }
        if self.page_size >= 1024 {
            text.push_str(&format!(", {} KB pages", self.page_size / 1024));
        }
        text
    }
}

// A stalled emulator may stay listed as online while every adb request blocks.
trait AdbCommand {
    fn adb_output(&mut self, seconds: u64) -> std::io::Result<std::process::Output>;
}

impl AdbCommand for Command {
    fn adb_output(&mut self, seconds: u64) -> std::io::Result<std::process::Output> {
        let limit = std::time::Duration::from_secs(seconds);
        crate::build_control::output_with_timeout(self, Some(limit)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::TimedOut {
                std::io::Error::new(error.kind(), format!(
                    "Device did not respond in {seconds} seconds: check the connection or restart the emulator"
                ))
            } else {
                error
            }
        })
    }
}

/// `adb devices` from the installed platform-tools, or why there is none.
pub fn device_status() -> Result<Vec<Device>, String> {
    let config = load();
    let adb = sdk_dir(&config).join("platform-tools").join(exe("adb"));
    if !adb.is_file() {
        return Err("No adb: install platform-tools in App Settings first.".to_string());
    }
    let mut devices = devices_with_adb(&adb)?;
    for device in devices.iter_mut().filter(|d| d.state == "device") {
        let output = crate::process::background_command(&adb)
            .args([
                "-s",
                &device.serial,
                "shell",
                "getprop ro.product.cpu.abilist; getprop ro.build.version.sdk; getconf PAGE_SIZE",
            ])
            .adb_output(6);
        if let Ok(output) = output {
            device.read_properties(&String::from_utf8_lossy(&output.stdout));
        }
    }
    Ok(devices)
}

fn devices_with_adb(adb: &Path) -> Result<Vec<Device>, String> {
    let output = crate::process::background_command(adb)
        .arg("devices")
        .adb_output(10)
        .map_err(|e| format!("Couldn't run {}: {e}", adb.display()))?;
    if !output.status.success() {
        return Err("`adb devices` failed. Is the SDK's platform-tools intact?".to_string());
    }
    let mut devices = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines().skip(1) {
        let mut parts = line.split_whitespace();
        let (Some(serial), Some(state)) = (parts.next(), parts.next()) else {
            continue;
        };
        devices.push(Device {
            emulator: serial.starts_with("emulator-"),
            serial: serial.to_string(),
            state: state.to_string(),
            abis: Vec::new(),
            api_level: 0,
            page_size: 0,
        });
    }
    Ok(devices)
}

// ─── Emulator ──────────────────────────────────────────────────────────
/// The default SDK image pin read by Hub catalogs.
pub const EMULATOR_IMAGE: &str = "system-images;android-35;google_apis;x86_64";
/// Optional Android 16 image for testing native code with 16 KB pages.
pub const PAGE_IMAGE: &str = "system-images;android-36;google_apis_ps16k;x86_64";

pub fn host_image(image: &str) -> String {
    if cfg!(target_arch = "aarch64")
        && let Some(prefix) = image.strip_suffix(";x86_64")
    {
        return format!("{prefix};arm64-v8a");
    }
    image.to_owned()
}
/// The AVD name used when none is given.
pub const DEFAULT_AVD: &str = "blockloom";
/// How long a start waits for boot by default: first boots are slow.
pub const BOOT_WAIT_SECS: u64 = 300;

/// One virtual device: its AVD name, the adb serial while running (empty
/// when off), and whether the boot completed. Joined from `emulator
/// -list-avds` and `adb devices`, so one command draws the whole section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct EmulatorState {
    pub name: String,
    pub serial: String,
    pub booted: bool,
    /// Why the last start of this AVD died, when it did. Empty otherwise.
    #[serde(default)]
    pub failure: String,
}

/// The emulator rows: whether this machine can boot anything, why not, and
/// every AVD with its run state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct EmulatorStatus {
    pub available: bool,
    #[serde(default)]
    pub default_image: bool,
    #[serde(default)]
    pub page_image: bool,
    pub detail: String,
    pub avds: Vec<EmulatorState>,
    /// Whether the host can run the guest with a hypervisor. Unset (None)
    /// until the emulator package is there to ask.
    #[serde(default)]
    pub acceleration: Option<Acceleration>,
}

/// What an emulator start did: the AVD, the adb serial once adb sees it
/// (empty when it hasn't yet), and whether the boot completed within the
/// wait. A started-but-booting emulator is not an error: the dialog keeps
/// polling `android_device_status` after it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct EmulatorBoot {
    pub avd: String,
    pub serial: String,
    pub booted: bool,
}

fn emulator_bin(config: &AppConfig) -> PathBuf {
    sdk_dir(config).join("emulator").join(exe("emulator"))
}

fn avdmanager_bin(config: &AppConfig) -> Option<PathBuf> {
    let dir = sdk_dir(config).join("cmdline-tools/latest/bin");
    script_tool(&dir, "avdmanager")
}

fn image_installed(sdk: &Path, image: &str) -> bool {
    let dir = sdk.join(image.split(';').collect::<PathBuf>());
    dir.join("package.xml").is_file() && dir.join("system.img").is_file()
}

/// The emulator rows as they stand: binary, image, and every AVD with its
/// run state. Pure reads, safe to call headless.
pub fn emulator_status() -> EmulatorStatus {
    emulator_status_for(&load())
}

fn emulator_status_for(config: &AppConfig) -> EmulatorStatus {
    let sdk = sdk_dir(config);
    let default_image = image_installed(&sdk, &host_image(EMULATOR_IMAGE));
    let page_image = image_installed(&sdk, &host_image(PAGE_IMAGE));
    if !emulator_bin(config).is_file() {
        return EmulatorStatus {
            available: false,
            default_image,
            page_image,
            detail: "No emulator package: run Install / update SDK to fetch it.".to_string(),
            avds: vec![],
            acceleration: None,
        };
    }
    if !default_image && !page_image {
        return EmulatorStatus {
            available: false,
            default_image,
            page_image,
            detail: "No system image: run Install or update SDK to fetch one.".to_string(),
            avds: vec![],
            acceleration: None,
        };
    }
    let names = match list_avds_with(&emulator_bin(config)) {
        Ok(names) => names,
        Err(error) => {
            return EmulatorStatus {
                available: false,
                default_image,
                page_image,
                detail: error,
                avds: vec![],
                acceleration: None,
            };
        }
    };
    // Run state is best effort: without adb the AVDs still list, just with
    // no serials. `emu avd name` maps each running emulator back to its AVD.
    let adb = sdk_dir(config).join("platform-tools").join(exe("adb"));
    let mut running: Vec<(String, String, bool)> = Vec::new();
    if adb.is_file() {
        for device in devices_with_adb(&adb).unwrap_or_default() {
            if device.emulator
                && let Some(name) = avd_name_with_adb(&adb, &device.serial)
            {
                let booted = device.state == "device" && booted_with_adb(&adb, &device.serial);
                running.push((name, device.serial, booted));
            }
        }
    }
    let failures = tuning::take_failures();
    if !failures.is_empty() {
        let mut kept = LAST_FAILURES.lock().unwrap_or_else(|e| e.into_inner());
        for (avd, why) in failures {
            kept.retain(|(name, _)| *name != avd);
            kept.push((avd, why));
        }
    }
    let kept = LAST_FAILURES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    EmulatorStatus {
        available: true,
        default_image,
        page_image,
        detail: if page_image {
            "Emulator ready, including the Android 16 image with 16 KB pages.".into()
        } else {
            "Emulator and the Android 15 image are installed.".into()
        },
        acceleration: Some(accel_cached(&emulator_bin(config))),
        avds: names
            .into_iter()
            .map(|name| {
                let (serial, booted) = running
                    .iter()
                    .find(|(avd, _, _)| avd == &name)
                    .map(|(_, serial, booted)| (serial.clone(), *booted))
                    .unwrap_or_default();
                let failure = if serial.is_empty() {
                    kept.iter()
                        .find(|(avd, _)| *avd == name)
                        .map(|(_, why)| why.clone())
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                EmulatorState {
                    name,
                    serial,
                    booted,
                    failure,
                }
            })
            .collect(),
    }
}

/// Why each AVD's last start died, until the AVD is started again.
static LAST_FAILURES: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// The accelerator probe. It spawns the emulator binary, so a good answer is
/// kept for the session; a bad one is asked again every half minute, since
/// joining the kvm group or turning on virtualization fixes it.
fn accel_cached(emulator: &Path) -> Acceleration {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, Acceleration)>> =
        std::sync::Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, accel)) = cache.as_ref()
        && (accel.ok || at.elapsed() < std::time::Duration::from_secs(30))
    {
        return accel.clone();
    }
    let accel = tuning::acceleration(emulator);
    *cache = Some((std::time::Instant::now(), accel.clone()));
    accel
}

/// Every AVD the emulator binary knows, one name per line.
pub fn list_avds() -> Result<Vec<String>, String> {
    list_avds_with(&emulator_bin(&load()))
}

fn list_avds_with(emulator: &Path) -> Result<Vec<String>, String> {
    if !emulator.is_file() {
        return Err("No emulator: run Install / update SDK to fetch it.".to_string());
    }
    let output = crate::process::background_command(emulator)
        .arg("-list-avds")
        .output()
        .map_err(|e| format!("Couldn't run {}: {e}", emulator.display()))?;
    if !output.status.success() {
        return Err(format!(
            "Couldn't list AVDs: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect())
}

/// Makes an AVD on the pinned image, answering its name. Empty names the
/// managed default. Refuses names avdmanager would choke on and ones
/// already taken, with the fix attached.
pub fn create_avd(name: Option<&str>) -> Result<String, String> {
    create_avd_for(name, false)
}

pub fn create_avd_for(name: Option<&str>, page_16k: bool) -> Result<String, String> {
    let config = load();
    let Some(manager) = avdmanager_bin(&config) else {
        return Err("No avdmanager: run Install / update SDK to fetch it.".to_string());
    };
    let image = if page_16k { PAGE_IMAGE } else { EMULATOR_IMAGE };
    create_avd_with(
        &emulator_bin(&config),
        &manager,
        image,
        image_installed(&sdk_dir(&config), &host_image(image)),
        name,
    )
}

fn valid_avd_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn create_avd_with(
    emulator: &Path,
    manager: &Path,
    image: &str,
    image_present: bool,
    name: Option<&str>,
) -> Result<String, String> {
    if !emulator.is_file() {
        return Err("No emulator: run Install / update SDK to fetch it.".to_string());
    }
    if !image_present {
        if image == PAGE_IMAGE {
            return Err("Missing 16 KB image: install it in App settings under Android.".into());
        }
        return Err(
            "No Android 15 system image: run Install or update SDK to fetch it.".to_string(),
        );
    }
    let name = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(if image == PAGE_IMAGE {
            "blockloom-16k"
        } else {
            DEFAULT_AVD
        });
    if !valid_avd_name(name) {
        return Err(format!(
            "\"{name}\" can't be an AVD name: letters, digits, dots, dashes and underscores only."
        ));
    }
    if list_avds_with(emulator)?.iter().any(|avd| avd == name) {
        return Err(format!("{name} already exists. Start it instead."));
    }
    // Decline the custom hardware profile prompt on stdin: the pinned
    // image's defaults are the dev loop.
    let mut child = tool_command(manager)
        .arg("create")
        .arg("avd")
        .arg("-n")
        .arg(name)
        .arg("-k")
        .arg(host_image(image))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't run {}: {e}", manager.display()))?;
    use std::io::Write;
    child
        .stdin
        .as_mut()
        .ok_or_else(|| "Couldn't answer avdmanager's hardware prompt.".to_string())?
        .write_all(b"no\n")
        .map_err(|e| format!("Couldn't answer avdmanager's hardware prompt: {e}"))?;
    let output = child
        .wait_with_output()
        .map_err(|e| format!("Couldn't run {}: {e}", manager.display()))?;
    if !output.status.success() || !list_avds_with(emulator)?.iter().any(|avd| avd == name) {
        return Err(format!(
            "avdmanager couldn't create {name}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    // avdmanager's defaults are a postage stamp: size a fresh AVD like the
    // phone it stands in for, the way Studio's Pixel template does.
    size_avd(&tuning::avd_dir(), name);
    Ok(name.to_string())
}

/// Renames a stopped virtual device through the SDK's AVD manager.
pub fn rename_avd(name: &str, new_name: &str) -> Result<String, String> {
    manage_avd(&load(), name, Some(new_name))
}

/// Deletes a stopped virtual device and its saved data.
pub fn delete_avd(name: &str) -> Result<String, String> {
    manage_avd(&load(), name, None)
}

fn manage_avd(config: &AppConfig, name: &str, new_name: Option<&str>) -> Result<String, String> {
    let manager = avdmanager_bin(config)
        .ok_or_else(|| "No avdmanager: run Install / update SDK to fetch it.".to_string())?;
    let adb = sdk_dir(config).join("platform-tools").join(exe("adb"));
    for device in devices_with_adb(&adb)? {
        if device.emulator {
            let running = avd_name_with_adb(&adb, &device.serial).ok_or_else(|| {
                "Wait for connected emulators to finish booting first.".to_string()
            })?;
            if running == name {
                return Err(format!("Stop {name} before renaming or deleting it."));
            }
        }
    }
    manage_avd_with(&emulator_bin(config), &manager, name, new_name)
}

fn manage_avd_with(
    emulator: &Path,
    manager: &Path,
    name: &str,
    new_name: Option<&str>,
) -> Result<String, String> {
    let names = list_avds_with(emulator)?;
    if !names.iter().any(|avd| avd == name) {
        return Err(format!("No AVD named {name}."));
    }
    let new_name = new_name.map(str::trim);
    if let Some(new_name) = new_name {
        if !valid_avd_name(new_name) {
            return Err(
                "Use letters, digits, dots, dashes and underscores for the device name."
                    .to_string(),
            );
        }
        if names.iter().any(|avd| avd == new_name) {
            return Err(format!("{new_name} already exists."));
        }
    }
    let mut command = tool_command(manager);
    command.args([
        if new_name.is_some() { "move" } else { "delete" },
        "avd",
        "-n",
        name,
    ]);
    if let Some(new_name) = new_name {
        command.args(["-r", new_name]);
    }
    let output = command
        .output()
        .map_err(|e| format!("Couldn't run {}: {e}", manager.display()))?;
    if !output.status.success() {
        return Err(format!(
            "Couldn't update {name}: {}\n{}",
            String::from_utf8_lossy(&output.stdout).trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(new_name.unwrap_or(name).to_string())
}

/// Sizes a fresh AVD to a phone screen (1080x2400): what avdmanager writes
/// by default is far too small to test a game on. Best effort after the
/// fact; a running emulator picks it up on its next boot.
fn size_avd(dir: &Path, name: &str) {
    let config = dir.join(format!("{name}.avd")).join("config.ini");
    let Ok(text) = std::fs::read_to_string(&config) else {
        return;
    };
    let mut rows: Vec<String> = text.lines().map(str::to_string).collect();
    for (key, value) in [
        ("hw.lcd.width", "1080"),
        ("hw.lcd.height", "2400"),
        ("hw.lcd.density", "420"),
    ] {
        match rows.iter_mut().find(|row| row.starts_with(key)) {
            Some(row) => *row = format!("{key}={value}"),
            None => rows.push(format!("{key}={value}")),
        }
    }
    rows.push(String::new());
    let _ = std::fs::write(&config, rows.join("\n"));
}

/// The argv an emulator boot takes: the AVD with the boot animation off,
/// so unattended starts reach the launcher sooner. Embedded boots add
/// `-no-window`: the host window never opens and the editor shows the
/// screen itself (see `mirror_frame`), Android Studio's tool-window mode.
pub fn emulator_spawn_args(avd: &str) -> Vec<String> {
    emulator_spawn_args_with(avd, false)
}

/// The argv an emulator boot takes, with or without its host window.
pub fn emulator_spawn_args_with(avd: &str, headless: bool) -> Vec<String> {
    let mut args = vec!["-avd".to_string(), avd.to_string()];
    if headless {
        args.push("-no-window".to_string());
    }
    args.push("-no-boot-anim".to_string());
    args
}

/// Boots `avd` (the managed default when unset, created on the spot when no
/// AVDs exist at all) and waits up to `wait_secs` (default 5 minutes, 0 to
/// return right after spawning) for adb to see it booted. Answers the
/// serial once adb sees it and whether the boot completed in time.
pub fn start_emulator(avd: Option<&str>, wait_secs: Option<u64>) -> Result<EmulatorBoot, String> {
    start_emulator_with_options(avd, wait_secs, false)
}

/// Boots `avd` the way `start_emulator` does, with its host window hidden
/// when `headless` is true. Embedded boots never open a window: the editor
/// shows the screen itself (see `mirror_frame`), like Android Studio's
/// embedded emulator tool window.
pub fn start_emulator_with_options(
    avd: Option<&str>,
    wait_secs: Option<u64>,
    headless: bool,
) -> Result<EmulatorBoot, String> {
    let config = load();
    start_emulator_with(
        &emulator_bin(&config),
        &sdk_dir(&config).join("platform-tools").join(exe("adb")),
        image_installed(&sdk_dir(&config), &host_image(EMULATOR_IMAGE)),
        avd,
        wait_secs.unwrap_or(BOOT_WAIT_SECS),
        headless,
    )
}

#[allow(clippy::too_many_arguments)]
fn start_emulator_with(
    emulator: &Path,
    adb: &Path,
    image_present: bool,
    avd: Option<&str>,
    wait_secs: u64,
    headless: bool,
) -> Result<EmulatorBoot, String> {
    if !emulator.is_file() {
        return Err("No emulator: run Install / update SDK to fetch it.".to_string());
    }
    let avd = avd
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(DEFAULT_AVD);
    let names = list_avds_with(emulator)?;
    if names.is_empty() && avd == DEFAULT_AVD {
        // The dev loop's first Start just works: make the managed AVD.
        // avdmanager sits beside the emulator binary's SDK; find it up.
        let manager = emulator
            .parent()
            .and_then(|bin| bin.parent())
            .and_then(|sdk| script_tool(&sdk.join("cmdline-tools/latest/bin"), "avdmanager"))
            .ok_or_else(|| "No avdmanager: run Install / update SDK to fetch it.".to_string())?;
        create_avd_with(emulator, &manager, EMULATOR_IMAGE, image_present, None)?;
    } else if !names.iter().any(|name| name == avd) {
        return Err(format!(
            "No AVD named {avd}. Create one in App Settings first."
        ));
    }
    let before: Vec<String> = devices_with_adb(adb)
        .unwrap_or_default()
        .into_iter()
        .map(|device| device.serial)
        .collect();
    let mut args = emulator_spawn_args_with(avd, headless);
    args.extend(tuning::tuning_for(avd).args());
    // The editor's screen view talks to this port (see `emulator_grpc_port`).
    let grpc_file = tuning::grpc_path(&project::data_dir(), avd);
    let _ = std::fs::remove_file(&grpc_file);
    if let Some(port) = tuning::free_port() {
        args.extend(["-grpc".to_string(), port.to_string()]);
        let _ = std::fs::create_dir_all(project::data_dir());
        let _ = std::fs::write(&grpc_file, port.to_string());
    }
    // The emulator's output goes to a log so a boot that dies says why.
    let log = tuning::log_path(&project::data_dir(), avd);
    let _ = std::fs::create_dir_all(project::data_dir());
    let sink = || {
        std::fs::File::create(&log)
            .map(std::process::Stdio::from)
            .unwrap_or_else(|_| std::process::Stdio::null())
    };
    let child = crate::process::background_command(emulator)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(sink())
        .stderr(sink())
        .spawn()
        .map_err(|e| format!("Couldn't start the emulator: {e}"))?;
    LAST_FAILURES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(name, _)| name != avd);
    tuning::track(avd, child, log);
    // The new serial is the emulator adb didn't know before the spawn.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(wait_secs);
    loop {
        let mut serial = String::new();
        for device in devices_with_adb(adb).unwrap_or_default() {
            if device.serial.starts_with("emulator-") && !before.contains(&device.serial) {
                serial = device.serial;
                break;
            }
        }
        if !serial.is_empty() && booted_with_adb(adb, &serial) {
            return Ok(EmulatorBoot {
                avd: avd.to_string(),
                serial,
                booted: true,
            });
        }
        if !serial.is_empty() && std::time::Instant::now() >= deadline {
            return Ok(EmulatorBoot {
                avd: avd.to_string(),
                serial,
                booted: false,
            });
        }
        if serial.is_empty() && (wait_secs == 0 || std::time::Instant::now() >= deadline) {
            return Ok(EmulatorBoot {
                avd: avd.to_string(),
                serial,
                booted: false,
            });
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
}

/// Whether `serial` finished booting: `sys.boot_completed` reads 1.
fn booted_with_adb(adb: &Path, serial: &str) -> bool {
    boot_prop_with_adb(adb, serial).is_some_and(|value| value == "1")
}

fn boot_prop_with_adb(adb: &Path, serial: &str) -> Option<String> {
    let output = crate::process::background_command(adb)
        .arg("-s")
        .arg(serial)
        .arg("shell")
        .arg("getprop")
        .arg("sys.boot_completed")
        .adb_output(4)
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// The AVD name a running emulator booted, through `adb emu avd name`.
/// Empty when adb can't say (offline emulator, old image).
fn avd_name_with_adb(adb: &Path, serial: &str) -> Option<String> {
    let output = crate::process::background_command(adb)
        .arg("-s")
        .arg(serial)
        .arg("emu")
        .arg("avd")
        .arg("name")
        .adb_output(4)
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && *line != "OK")
        .map(str::to_string)
}

/// Stops the running emulator on `serial` (`adb emu kill`), answering it.
/// Empty stops the only running emulator; several running need naming. A
/// physical serial is refused: unplug those, don't kill them.
pub fn stop_emulator(serial: Option<&str>) -> Result<String, String> {
    // A physical serial is refused before adb is even looked up: unplug
    // those, don't kill them.
    if let Some(serial) = serial.map(str::trim).filter(|s| !s.is_empty())
        && !serial.starts_with("emulator-")
    {
        return Err(format!(
            "{serial} is not an emulator. Only emulators stop this way."
        ));
    }
    let config = load();
    let adb = sdk_dir(&config).join("platform-tools").join(exe("adb"));
    if !adb.is_file() {
        return Err("No adb: install platform-tools in App Settings first.".to_string());
    }
    let serial = match serial.map(str::trim).filter(|s| !s.is_empty()) {
        Some(serial) => serial.to_string(),
        None => {
            let running: Vec<String> = devices_with_adb(&adb)?
                .into_iter()
                .filter(|device| device.emulator)
                .map(|device| device.serial)
                .collect();
            match running.len() {
                0 => return Err("No emulator is running.".to_string()),
                1 => running.into_iter().next().unwrap_or_default(),
                _ => {
                    return Err(format!(
                        "Several emulators are running ({}). Name one's serial.",
                        running.join(", ")
                    ));
                }
            }
        }
    };
    let output = crate::process::background_command(&adb)
        .arg("-s")
        .arg(&serial)
        .arg("emu")
        .arg("kill")
        .adb_output(10)
        .map_err(|e| format!("Couldn't run {}: {e}", adb.display()))?;
    if !output.status.success() {
        return Err(format!(
            "Couldn't stop {serial}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(serial)
}

// ─── Embedded mirror ─────────────────────────────────────────────────────
// Android Studio's emulator tool window, minus the video codec: a headless
// boot (`-no-window`, see `start_emulator_with_options`) whose screen the
// editor polls as downscaled PNGs and whose touch the editor forwards
// through `adb shell input`. Polling `screencap` runs a few frames a
// second - fine for menus and turn-based games, while action games keep
// the external window. A later pass can swap the transport for scrcpy's
// H.264 stream; the editor already speaks frames plus fractional taps.

/// The widest frame the mirror answers, in pixels. A phone screenshot is
/// megabytes as PNG; a 360-wide one is tens of kilobytes and still sharp
/// in the editor panel.
pub const MIRROR_DEFAULT_WIDTH: u32 = 360;
/// Hard bounds on the asked width, so a typo can't ask for an 8K PNG.
pub const MIRROR_MIN_WIDTH: u32 = 144;
/// Hard bounds on the asked width, so a typo can't ask for an 8K PNG.
pub const MIRROR_MAX_WIDTH: u32 = 720;

/// One polled screen: a `data:image/png;base64` URL for the editor,
/// its pixel size, and the device's own pixel size for input mapping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct MirrorFrame {
    pub image: String,
    pub width: u32,
    pub height: u32,
    pub device_width: u32,
    pub device_height: u32,
}

/// Grabs `device`'s screen (or the only device when unset) as a downscaled
/// PNG data URL. Physical phones mirror too; anything adb sees works.
pub fn mirror_frame(device: Option<&str>, max_width: Option<u32>) -> Result<MirrorFrame, String> {
    let adb = adb_path();
    if !adb.is_file() {
        return Err("No adb: install platform-tools in App Settings first.".to_string());
    }
    let serial = resolve_mirror_serial(&adb, device)?;
    let shot = capture_screen(&adb, &serial)?;
    let width = max_width
        .unwrap_or(MIRROR_DEFAULT_WIDTH)
        .clamp(MIRROR_MIN_WIDTH, MIRROR_MAX_WIDTH)
        .min(shot.width())
        .max(1);
    let small = shot.thumbnail(width, u32::MAX);
    let mut png = Vec::new();
    small
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("Couldn't pack {serial}'s screenshot: {e}"))?;
    let (device_width, device_height) =
        device_size_with_adb(&adb, &serial).unwrap_or((small.width(), small.height()));
    use base64::Engine;
    Ok(MirrorFrame {
        image: format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&png)
        ),
        width: small.width(),
        height: small.height(),
        device_width,
        device_height,
    })
}

fn capture_screen(adb: &Path, serial: &str) -> Result<image::DynamicImage, String> {
    let output = crate::process::background_command(adb)
        .arg("-s")
        .arg(serial)
        .arg("exec-out")
        .arg("screencap")
        .arg("-p")
        .adb_output(20)
        .map_err(|e| format!("Couldn't run {}: {e}", adb.display()))?;
    if !output.status.success() {
        return Err(format!(
            "Couldn't grab {serial}'s screen: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    // `adb exec-out` is raw binary, but some hosts mangle LF into CRLF on
    // the way out, which corrupts the PNG. Decode untouched first: PNG
    // data holds lone CRs of its own (its signature starts with one), so
    // stripping them up front breaks every screenshot where no mangling
    // happened. Only normalize CRLF back when the raw bytes won't decode.
    decode_screenshot(&output.stdout)
        .map_err(|e| format!("Couldn't decode {serial}'s screenshot: {e}"))
}

/// Decodes an `adb exec-out screencap -p` capture. Raw bytes first, since
/// a PNG holds lone CRs of its own, falling back to CRLF normalization
/// for hosts that mangle binary stdout on the way out.
fn decode_screenshot(raw: &[u8]) -> Result<image::DynamicImage, image::ImageError> {
    match image::load_from_memory(raw) {
        Ok(shot) => Ok(shot),
        Err(first) => {
            let mut normalized = Vec::with_capacity(raw.len());
            let mut iter = raw.iter().peekable();
            while let Some(byte) = iter.next() {
                if *byte == b'\r' && iter.peek().is_some_and(|next| **next == b'\n') {
                    continue;
                }
                normalized.push(*byte);
            }
            if normalized.len() == raw.len() {
                return Err(first);
            }
            image::load_from_memory(&normalized)
        }
    }
}

/// Picks the serial a mirror command talks to: the named one, or the only
/// device when unset. Several devices need naming, like `stop_emulator`.
fn resolve_mirror_serial(adb: &Path, device: Option<&str>) -> Result<String, String> {
    if let Some(serial) = device.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(serial.to_string());
    }
    let devices = devices_with_adb(adb)?;
    match devices.len() {
        0 => Err("No devices: connect a phone or start an emulator first.".to_string()),
        1 => Ok(devices
            .into_iter()
            .next()
            .map(|d| d.serial)
            .unwrap_or_default()),
        _ => Err(format!(
            "Several devices are connected ({}). Name one's serial.",
            devices
                .into_iter()
                .map(|d| d.serial)
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The device's own pixel size through `adb shell wm size`, or why not.
pub fn device_size(device: Option<&str>) -> Result<(u32, u32), String> {
    let adb = adb_path();
    if !adb.is_file() {
        return Err("No adb: install platform-tools in App Settings first.".to_string());
    }
    let serial = resolve_mirror_serial(&adb, device)?;
    device_size_with_adb(&adb, &serial)
}

fn device_size_with_adb(adb: &Path, serial: &str) -> Result<(u32, u32), String> {
    let output = crate::process::background_command(adb)
        .arg("-s")
        .arg(serial)
        .arg("shell")
        .arg("wm")
        .arg("size")
        .adb_output(5)
        .map_err(|e| format!("Couldn't run {}: {e}", adb.display()))?;
    if !output.status.success() {
        return Err(format!(
            "Couldn't read {serial}'s screen size: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    parse_wm_size(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| {
        format!("Couldn't read {serial}'s screen size: unexpected `wm size` output.")
    })
}

/// Reads `Physical size: 1080x2400` (or `Override size:`) out of `wm size`.
fn parse_wm_size(text: &str) -> Option<(u32, u32)> {
    for line in text.lines() {
        let (_, dims) = line.split_once(':')?;
        let (w, h) = dims.trim().split_once('x')?;
        if let (Ok(w), Ok(h)) = (w.trim().parse(), h.trim().parse()) {
            return Some((w, h));
        }
    }
    None
}

/// Maps a fractional point (0..1 across the mirror image) onto device
/// pixels. The editor sends fractions; the device wants pixels.
fn mirror_point(x: f32, y: f32, device_width: u32, device_height: u32) -> (u32, u32) {
    (
        (x.clamp(0.0, 1.0) * device_width as f32).round() as u32,
        (y.clamp(0.0, 1.0) * device_height as f32).round() as u32,
    )
}

/// Taps `device` at the fractional point `x, y` (0..1 across the mirror
/// image). What a click on the embedded screen becomes.
pub fn mirror_tap(device: Option<&str>, x: f32, y: f32) -> Result<String, String> {
    let adb = adb_path();
    if !adb.is_file() {
        return Err("No adb: install platform-tools in App Settings first.".to_string());
    }
    let serial = resolve_mirror_serial(&adb, device)?;
    let (dw, dh) = device_size_with_adb(&adb, &serial)?;
    let (px, py) = mirror_point(x, y, dw, dh);
    let output = crate::process::background_command(&adb)
        .arg("-s")
        .arg(&serial)
        .arg("shell")
        .arg("input")
        .arg("tap")
        .arg(px.to_string())
        .arg(py.to_string())
        .adb_output(10)
        .map_err(|e| format!("Couldn't run {}: {e}", adb.display()))?;
    if !output.status.success() {
        return Err(format!(
            "Couldn't tap {serial}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(serial)
}

/// Swipes `device` from one fractional point to another over
/// `duration_ms`. What a drag across the embedded screen becomes.
pub fn mirror_swipe(
    device: Option<&str>,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    duration_ms: Option<u64>,
) -> Result<String, String> {
    let adb = adb_path();
    if !adb.is_file() {
        return Err("No adb: install platform-tools in App Settings first.".to_string());
    }
    let serial = resolve_mirror_serial(&adb, device)?;
    let (dw, dh) = device_size_with_adb(&adb, &serial)?;
    let (x1, y1) = mirror_point(x1, y1, dw, dh);
    let (x2, y2) = mirror_point(x2, y2, dw, dh);
    let output = crate::process::background_command(&adb)
        .arg("-s")
        .arg(&serial)
        .arg("shell")
        .arg("input")
        .arg("swipe")
        .arg(x1.to_string())
        .arg(y1.to_string())
        .arg(x2.to_string())
        .arg(y2.to_string())
        .arg(duration_ms.unwrap_or(300).to_string())
        .adb_output(duration_ms.unwrap_or(300) / 1000 + 10)
        .map_err(|e| format!("Couldn't run {}: {e}", adb.display()))?;
    if !output.status.success() {
        return Err(format!(
            "Couldn't swipe on {serial}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(serial)
}

/// The Android keycode behind a mirror key name: back, home, recents,
/// enter, delete, tab, power, or volume_up/volume_down/volume_mute.
pub fn mirror_keycode(code: &str) -> Result<&'static str, String> {
    Ok(match code.trim().to_lowercase().as_str() {
        "back" | "escape" => "KEYCODE_BACK",
        "home" => "KEYCODE_HOME",
        "recents" | "appswitch" => "KEYCODE_APP_SWITCH",
        "enter" => "KEYCODE_ENTER",
        "delete" => "KEYCODE_DEL",
        "tab" => "KEYCODE_TAB",
        "power" => "KEYCODE_POWER",
        "volume_up" => "KEYCODE_VOLUME_UP",
        "volume_down" => "KEYCODE_VOLUME_DOWN",
        "volume_mute" => "KEYCODE_VOLUME_MUTE",
        other => {
            return Err(format!(
                "\"{other}\" isn't a mirror key: back, home, recents, enter, delete, tab, power, volume_up, volume_down, volume_mute."
            ));
        }
    })
}

/// Presses a named key (see `mirror_keycode`) on `device`. The embedded
/// screen's hardware buttons.
pub fn mirror_key(device: Option<&str>, code: &str) -> Result<String, String> {
    let keycode = mirror_keycode(code)?;
    let adb = adb_path();
    if !adb.is_file() {
        return Err("No adb: install platform-tools in App Settings first.".to_string());
    }
    let serial = resolve_mirror_serial(&adb, device)?;
    let output = crate::process::background_command(&adb)
        .arg("-s")
        .arg(&serial)
        .arg("shell")
        .arg("input")
        .arg("keyevent")
        .arg(keycode)
        .adb_output(10)
        .map_err(|e| format!("Couldn't run {}: {e}", adb.display()))?;
    if !output.status.success() {
        return Err(format!(
            "Couldn't press {code} on {serial}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(serial)
}

// ─── SDK install flow ────────────────────────────────────────────────────
// The Settings button and `just android-sdk-install` run this same code.
// Pointing a row at an existing install reuses it: every step checks what
// is already there and only missing pieces download. Licenses are never
// accepted here; that is `accept_licenses` below, on the user's click.

/// Google Android SDK command-line tools 24.0, verified per host.
fn cmdline_tools(os: &str, arch: &str) -> (&'static str, &'static str) {
    match (os, arch) {
        ("macos", "aarch64") => (
            "https://dl.google.com/android/repository/commandlinetools-mac_arm64-17093898_latest.zip",
            "ad8b5eb52d4c3138caa7cc23533d6ac2fb2768276c4c2ccf903965e89a39bb9a",
        ),
        ("macos", _) => (
            "https://dl.google.com/android/repository/commandlinetools-mac_x86_64-17093898_latest.zip",
            "68fff08b9029a454da85def3ecba2063853e59ec68895734ab64bee222d83bda",
        ),
        ("windows", _) => (
            "https://dl.google.com/android/repository/commandlinetools-win-17093898_latest.zip",
            "38b020bc7228564ced7ca5657410569f2528e1a64d4987d9a3eb5ca19c2fdf4a",
        ),
        _ => (
            "https://dl.google.com/android/repository/commandlinetools-linux-17093898_latest.zip",
            "c71a5ad028f8cd0ed744b0876beb0007f93d082a7ba3e215685bb2b6420da9d3",
        ),
    }
}

pub fn cmdline_tools_url(os: &str) -> &'static str {
    cmdline_tools(os, std::env::consts::ARCH).0
}

pub fn host_cmdline_tools_url() -> &'static str {
    cmdline_tools_url(std::env::consts::OS)
}

/// `sdkmanager`, wherever the SDK row keeps it (`sdkmanager.bat` on
/// Windows, extensionless elsewhere).
pub fn sdkmanager_path(config: &AppConfig) -> Option<PathBuf> {
    let root = sdk_dir(config).join("cmdline-tools/latest/bin");
    script_tool(&root, "sdkmanager")
}

fn run_sdkmanager(
    manager: &Path,
    args: &[&str],
    stdin: std::process::Stdio,
) -> Result<std::process::Output, String> {
    tool_command(manager)
        .args(args)
        .stdin(stdin)
        .output()
        .map_err(|e| format!("Couldn't run {}: {e}", manager.display()))
}

/// Streams `url` to `dest`, returning the byte count. Retries a few times:
/// a 150 MB bootstrap plus storefront Wi-Fi means transient resets happen.
/// Desktop only: the install flow never runs in a browser page.
#[cfg(not(target_arch = "wasm32"))]
pub fn download(url: &str, dest: &Path) -> Result<u64, String> {
    let mut error = String::new();
    for attempt in 1..=3 {
        match download_once(url, dest) {
            Ok(bytes) => return Ok(bytes),
            Err(failure) => {
                error = failure;
                std::thread::sleep(std::time::Duration::from_secs(2 * attempt));
            }
        }
    }
    Err(error)
}

#[cfg(not(target_arch = "wasm32"))]
fn download_once(url: &str, dest: &Path) -> Result<u64, String> {
    let response = ureq::get(url)
        .call()
        .map_err(|e| format!("Couldn't download {url}: {e}"))?;
    if !(200..300).contains(&response.status().as_u16()) {
        return Err(format!(
            "Couldn't download {url}: HTTP {}",
            response.status()
        ));
    }
    let mut reader = response.into_body().into_reader();
    let mut file = std::fs::File::create(dest)
        .map_err(|e| format!("Couldn't write {}: {e}", dest.display()))?;
    std::io::copy(&mut reader, &mut file).map_err(|e| format!("Couldn't save {url}: {e}"))
}

/// Publish sdkmanager only after the rest of the SDK tools have unpacked.
#[cfg(not(target_arch = "wasm32"))]
pub fn unzip_cmdline_tools(zip_path: &Path, sdk: &Path) -> Result<(), String> {
    let file = std::fs::File::open(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let tools = sdk.join("cmdline-tools");
    std::fs::create_dir_all(&tools).map_err(|e| format!("{}: {e}", tools.display()))?;
    let work = tempfile::tempdir_in(&tools).map_err(|e| format!("{}: {e}", tools.display()))?;
    let staged = work.path().join("latest");
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|e| format!("{}: {e}", zip_path.display()))?;
        let invalid = || {
            format!(
                "Unexpected path in {}: download the SDK tools again",
                zip_path.display()
            )
        };
        let name = entry.enclosed_name().ok_or_else(invalid)?;
        let relative = name.strip_prefix("cmdline-tools").map_err(|_| invalid())?;
        if entry.is_symlink() || (relative.as_os_str().is_empty() && !entry.is_dir()) {
            return Err(invalid());
        }
        if relative.as_os_str().is_empty() {
            continue;
        }
        let dest = staged.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        } else {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            let mut out = std::fs::File::create_new(&dest)
                .map_err(|e| format!("Couldn't write {}: {e}", dest.display()))?;
            std::io::copy(&mut entry, &mut out)
                .map_err(|e| format!("Couldn't write {}: {e}", dest.display()))?;
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                out.set_permissions(std::fs::Permissions::from_mode(mode & 0o777))
                    .map_err(|e| format!("Couldn't set permissions on {}: {e}", dest.display()))?;
            }
        }
    }
    let bin = staged.join("bin");
    for tool in ["sdkmanager", "avdmanager"] {
        if script_tool(&bin, tool).is_none() {
            return Err(format!(
                "SDK archive lacks {tool}: download the SDK tools again"
            ));
        }
    }
    let latest = tools.join("latest");
    if script_tool(&latest.join("bin"), "sdkmanager").is_some() {
        return Ok(());
    }
    // Keep an incomplete user installation for recovery.
    let backup = sdk.join(format!(".previous-cmdline-tools-{}", uuid::Uuid::new_v4()));
    if latest.exists() {
        std::fs::rename(&latest, &backup).map_err(|e| format!("{}: {e}", latest.display()))?;
    }
    if let Err(error) = std::fs::rename(&staged, &latest) {
        if backup.exists() && !latest.exists() {
            std::fs::rename(&backup, &latest).map_err(|e| {
                format!(
                    "Couldn't restore SDK tools ({e}): move {} back to {}",
                    backup.display(),
                    latest.display()
                )
            })?;
        }
        return Err(format!(
            "Couldn't install SDK tools ({error}): check permissions in {}",
            tools.display()
        ));
    }
    Ok(())
}

/// Makes sure `sdkmanager` exists, downloading the bootstrap when the row
/// has none. Returns what it fetched, if anything. Desktop only.
#[cfg(not(target_arch = "wasm32"))]
fn ensure_cmdline_tools(config: &AppConfig) -> Result<Option<(String, u64)>, String> {
    if sdkmanager_path(config).is_some() {
        return Ok(None);
    }
    let sdk = sdk_dir(config);
    std::fs::create_dir_all(&sdk).map_err(|e| format!("{}: {e}", sdk.display()))?;
    let (url, checksum) = cmdline_tools(std::env::consts::OS, std::env::consts::ARCH);
    let dest =
        std::env::temp_dir().join(format!("blockloom-cmdtools-{}.zip", uuid::Uuid::new_v4()));
    let result = download(url, &dest).and_then(|bytes| {
        if play::digest(&dest)? != checksum {
            return Err(
                "SDK tools checksum mismatch: check the network and retry the download.".into(),
            );
        }
        unzip_cmdline_tools(&dest, &sdk)?;
        Ok((url.to_string(), bytes))
    });
    let _ = std::fs::remove_file(&dest);
    let fetched = result?;
    if sdkmanager_path(config).is_none() {
        return Err(
            "The download unpacked but holds no sdkmanager. Google may have moved the bootstrap."
                .to_string(),
        );
    }
    Ok(Some(fetched))
}

/// Both the old SDK manager and Android CLI list NDK revisions.
pub fn available_ndk_revisions_from(listing: &str) -> Vec<String> {
    let mut revisions: Vec<String> = listing
        .lines()
        .filter_map(|line| {
            let mut fields = line.split([' ', '\t', '|']).filter(|s| !s.is_empty());
            let path = fields.next()?;
            let rev = path
                .strip_prefix("ndk;")
                .or_else(|| path.strip_prefix("ndk/"))?;
            let mut parts = rev.split('.');
            if parts.next()? != NDK_MAJOR
                || !parts.all(|part| part.parse::<u32>().is_ok())
                || rev.split('.').count() != 3
                || fields.next().is_some_and(|v| v.contains('-'))
            {
                return None;
            }
            Some(rev.to_owned())
        })
        .collect();
    revisions.sort_by_cached_key(|rev| {
        rev.split('.')
            .filter_map(|v| v.parse::<u32>().ok())
            .collect::<Vec<_>>()
    });
    revisions.dedup();
    revisions
}

/// The newest installable NDK on the pinned major, as `sdkmanager` spells
/// the package (`ndk;<revision>`).
pub fn newest_ndk_package(manager: &Path) -> Result<String, String> {
    let output = run_sdkmanager(manager, &["--list"], std::process::Stdio::null())?;
    let listing = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if !output.status.success() {
        let tail = sdkmanager_error_tail(&listing);
        if tail.is_empty() {
            return Err(format!(
                "sdkmanager --list failed. {}",
                jdk_hint_for_sdkmanager_failure(&listing)
            ));
        }
        return Err(format!(
            "sdkmanager --list failed.\n{tail}\n{}",
            jdk_hint_for_sdkmanager_failure(&listing)
        ));
    }
    available_ndk_revisions_from(&listing)
        .pop()
        .map(|rev| format!("ndk;{rev}"))
        .ok_or_else(|| {
            let tail = sdkmanager_error_tail(&listing);
            if tail.is_empty() {
                format!(
                    "sdkmanager lists no NDK on major {NDK_MAJOR}. Check the network or proxy. {}",
                    jdk_hint_for_sdkmanager_failure(&listing)
                )
            } else {
                format!(
                    "sdkmanager lists no NDK on major {NDK_MAJOR}.\n{tail}\n{}",
                    jdk_hint_for_sdkmanager_failure(&listing)
                )
            }
        })
}

/// What to append when `sdkmanager` fails: it needs `java` on PATH, and
/// without it every call fails the same way. Names JDK 25 when the output
/// looks like a missing Java, else a generic network-or-JDK pointer.
fn jdk_hint_for_sdkmanager_failure(output: &str) -> String {
    let lower = output.to_lowercase();
    if lower.contains("java")
        || lower.contains("jdk")
        || lower.contains("not recognized")
        || lower.contains("not found")
        || output.trim().is_empty()
    {
        format!(
            "sdkmanager needs Java to run at all: install JDK {JDK_MAJOR} (the latest LTS) and put `java` on PATH first."
        )
    } else {
        "If Java works, check the network or proxy.".to_string()
    }
}

/// Whether an sdkmanager package name is already on disk under `sdk`.
/// Build-tools counts only with its assembler present: a stopped download
/// leaves an empty version dir that installs nothing.
#[cfg(not(target_arch = "wasm32"))]
fn package_present(sdk: &Path, package: &str) -> bool {
    if package == "platform-tools" {
        return sdk.join("platform-tools").join(exe("adb")).is_file();
    }
    if let Some(platform) = package.strip_prefix("platforms;") {
        // android.jar is the payload: a stopped download leaves the dir
        // behind with nothing usable in it.
        return sdk
            .join("platforms")
            .join(platform)
            .join("android.jar")
            .is_file();
    }
    if let Some(tools) = package.strip_prefix("build-tools;") {
        return sdk
            .join("build-tools")
            .join(tools)
            .join(exe("aapt2"))
            .is_file();
    }
    if package == "emulator" {
        return sdk.join("emulator").join(exe("emulator")).is_file();
    }
    if package.starts_with("system-images;") {
        return image_installed(sdk, package);
    }
    false
}

/// Whether a raw sdkmanager line is progress chatter rather than content:
/// the `[==== ] 25% ...` bars and the repository fetch status around them.
/// The dialog has no progress bar, so these lines only ever read as noise.
fn is_sdkmanager_progress(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.contains("Loading local repository") || trimmed.contains("Fetch remote repository") {
        return true;
    }
    // A bar line redraws with carriage returns: `[=====   ] 25% ...`.
    if trimmed.contains('[') && trimmed.contains(']') && trimmed.contains('%') {
        return true;
    }
    false
}

/// Strips one ANSI escape out of a line. sdkmanager colors its progress on
/// some hosts; the dialog shows plain text.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                chars.next();
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Collapses raw sdkmanager output into what the Settings dialog can show:
/// progress bars go, ANSI colors go, and the manifest warnings that repeat
/// once per package fold into one counted line. Keeps first-seen order for
/// everything else, so a real error (`Failed to find package ...`) stays
/// where sdkmanager put it.
pub fn sanitize_sdkmanager_output(output: &str) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut io_manifest = 0usize;
    let mut waiting = 0usize;
    // Bars redraw with carriage returns, so split on those too.
    for raw in output.replace('\r', "\n").split('\n') {
        let line = strip_ansi(raw).trim().to_string();
        if line.is_empty() || is_sdkmanager_progress(&line) {
            continue;
        }
        if line.contains("IO exception while downloading manifest") {
            io_manifest += 1;
            continue;
        }
        if line.contains("Still waiting for package manifests") {
            waiting += 1;
            continue;
        }
        if kept.last().is_some_and(|last| last == &line) {
            continue;
        }
        kept.push(line);
    }
    let mut head: Vec<String> = Vec::new();
    if io_manifest > 0 {
        head.push(format!(
            "Warning: the package list could not be fetched (IO exception while downloading manifest{}). Check the network or proxy.",
            if io_manifest > 1 {
                format!(", repeated {io_manifest}x")
            } else {
                String::new()
            }
        ));
    }
    if waiting > 0 {
        head.push(format!(
            "Warning: still waiting for package manifests to be fetched remotely{}.",
            if waiting > 1 {
                format!(" (repeated {waiting}x)")
            } else {
                String::new()
            }
        ));
    }
    head.extend(kept);
    head.join("\n")
}

/// The tail of a sanitized sdkmanager log for error messages. Without this
/// the dialog shows the whole log above the actual failure.
fn sdkmanager_error_tail(raw: &str) -> String {
    let cleaned = sanitize_sdkmanager_output(raw);
    if cleaned.is_empty() {
        return String::new();
    }
    const TAIL: usize = 20;
    let lines: Vec<&str> = cleaned.lines().collect();
    if lines.len() > TAIL {
        lines[lines.len() - TAIL..].join("\n")
    } else {
        cleaned
    }
}

/// What happened when the install flow ran. Licenses are never accepted
/// here; `still_missing` says what is left, including that step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct InstallReport {
    pub sdk_path: PathBuf,
    pub downloaded_cmdline_tools: bool,
    pub bytes_downloaded: u64,
    pub installed: Vec<String>,
    pub already_present: Vec<String>,
    pub still_missing: Vec<String>,
}

/// Keep the extra system image out of a normal SDK install.
#[cfg(not(target_arch = "wasm32"))]
pub fn install_page_image() -> Result<String, String> {
    let config = load();
    let sdk = sdk_dir(&config);
    let image = host_image(PAGE_IMAGE);
    if image_installed(&sdk, &image) {
        return Ok("The 16 KB image is already installed.".into());
    }
    license::require(&config)?;
    let manager =
        sdkmanager_path(&config).ok_or("Missing sdkmanager: install the Android SDK first.")?;
    let output = license::install(&manager, &sdk, &["--install", &image], &config)?;
    if !output.status.success() || !image_installed(&sdk, &image) {
        let tail = sdkmanager_error_tail(&String::from_utf8_lossy(&output.stderr));
        return Err(format!(
            "Couldn't install the 16 KB image: update Android SDK command-line tools and retry.\n{tail}"
        ));
    }
    Ok("Installed Android 16 with 16 KB pages. Create a device in the Devices panel.".into())
}

/// Downloads the bootstrap when needed and installs the pinned platform,
/// build-tools, platform-tools, NDK, emulator and one x86_64 system image.
/// Offline or proxy failure reports what is missing and keeps any existing
/// SDK usable. Desktop only.
#[cfg(not(target_arch = "wasm32"))]
pub fn install_sdk() -> Result<InstallReport, String> {
    let config = load();
    license::require(&config)?;
    let fetched = ensure_cmdline_tools(&config)?;
    let manager = sdkmanager_path(&config)
        .ok_or_else(|| "No sdkmanager even after the bootstrap. See above.".to_string())?;
    // sdkmanager itself runs on Java: without it every `--list` and
    // `--install` below fails the same opaque way, so stop here with the
    // JDK fix instead of a misleading NDK-or-network error.
    let jdk = jdk_status();
    if !jdk.ok {
        return Err(format!("sdkmanager needs Java first: {}", jdk.detail));
    }

    let mut installed = Vec::new();
    let mut already_present = Vec::new();
    let sdk = sdk_dir(&config);
    let wanted: Vec<String> = vec![
        "platform-tools".to_string(),
        format!("platforms;{PLATFORM}"),
        format!("build-tools;{BUILD_TOOLS}"),
        "emulator".to_string(),
        host_image(EMULATOR_IMAGE),
    ];
    let ndk_present = ndk_dir(&config).join("source.properties").is_file();
    let ndk_package = if ndk_present {
        None
    } else {
        Some(newest_ndk_package(&manager)?)
    };
    for package in &wanted {
        if package_present(&sdk, package) {
            already_present.push(package.clone());
        }
    }
    let missing: Vec<&str> = wanted
        .iter()
        .filter(|package| !package_present(&sdk, package))
        .map(String::as_str)
        .collect();
    // sdkmanager exits 0 even when the licenses make it install nothing,
    // so every package is re-probed below rather than trusted.
    if !missing.is_empty() {
        let mut install_args = vec!["--install"];
        install_args.extend(missing.iter().copied());
        let output = license::install(&manager, &sdk, &install_args, &config)?;
        let tail = sdkmanager_error_tail(&String::from_utf8_lossy(&output.stderr));
        let refused: Vec<&str> = missing
            .iter()
            .copied()
            .filter(|package| !package_present(&sdk, package))
            .collect();
        if !refused.is_empty() {
            return Err(if tail.is_empty() {
                format!(
                    "sdkmanager couldn't install {}. Check the network or proxy and try again.",
                    refused.join(", ")
                )
            } else {
                format!(
                    "sdkmanager couldn't install {}.\n{tail}",
                    refused.join(", ")
                )
            });
        }
        installed.extend(missing.iter().map(|package| package.to_string()));
    }
    if let Some(package) = ndk_package {
        let output = license::install(&manager, &sdk, &["--install", &package], &config)?;
        if !output.status.success() || !ndk_dir(&config).join("source.properties").is_file() {
            let tail = sdkmanager_error_tail(&String::from_utf8_lossy(&output.stderr));
            return Err(if tail.is_empty() {
                format!(
                    "sdkmanager couldn't install {package}. Check the network or proxy and try again."
                )
            } else {
                format!("sdkmanager couldn't install {package}.\n{tail}")
            });
        }
        installed.push(package);
    } else {
        already_present.push(format!("ndk (at {})", ndk_dir(&config).display()));
    }

    let mut still_missing = Vec::new();
    let after = status_for(&load());
    for (label, ok) in [
        ("JDK", after.jdk.ok),
        ("SDK packages", after.sdk.ok),
        ("NDK", after.ndk.ok),
        ("Emulator", after.emulator.available),
    ] {
        if !ok {
            still_missing.push(format!("{label} still probes red; see android-status."));
        }
    }
    Ok(InstallReport {
        sdk_path: sdk_dir(&config),
        downloaded_cmdline_tools: fetched.is_some(),
        bytes_downloaded: fetched.map(|(_, bytes)| bytes).unwrap_or(0),
        installed,
        already_present,
        still_missing,
    })
}

/// The license step: the texts to read, and whether they were accepted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct LicenseReport {
    pub text: String,
    pub accepted: bool,
}

/// Record only the user's explicit choice about the stable Android SDK terms.
#[cfg(not(target_arch = "wasm32"))]
pub fn accept_licenses(accept: bool) -> Result<LicenseReport, String> {
    let mut config = load();
    let text = license::review(&config)?;
    if accept {
        config.licenses_accepted = true;
        save(&config)?;
    }
    Ok(LicenseReport {
        accepted: config.licenses_accepted,
        text: if accept {
            "Android SDK license accepted.".into()
        } else {
            text
        },
    })
}

// ─── APK assembly ────────────────────────────────────────────────────────
// No Gradle: the APK is assembled straight from the SDK build-tools the
// install flow just laid down (aapt2, zipalign, apksigner) plus the host
// JDK's keytool. That keeps an Android build hermetic - no 130 MB Gradle
// distribution, no Maven round trips at build time - and every step below
// is a local binary with testable arguments. The manifest template lives
// checked in beside this module (`android-template/`); the activity is the
// framework's own NativeActivity, so v1 compiles no Java and links no dex.

/// The `.so` stem Bevy's winit backend loads through NativeActivity's
/// `android.app.lib_name`: the runtime crate's own name, without `lib`.
/// This has to match `blockloom-runtime`'s crate name; the assembly test
/// below pins the spelling.
pub const LIB_NAME: &str = "blockloom_runtime";
/// Play can map the library directly from an ABI split, without a file on disk.
pub const LOGIC_MARKER: &str = ".blockloom/native-logic";
pub const RELEASE_MARKER: &str = ".blockloom/release";

/// The checked-in manifest, with `__TOKENS__` for the per-build rows.
const MANIFEST_TEMPLATE: &str = include_str!("android-template/AndroidManifest.xml");

/// Launcher PNG edge lengths per density folder, the standard set.
pub const LAUNCHER_DENSITIES: &[(&str, u32)] = &[
    ("mipmap-mdpi", 48),
    ("mipmap-hdpi", 72),
    ("mipmap-xhdpi", 96),
    ("mipmap-xxhdpi", 144),
    ("mipmap-xxxhdpi", 192),
];

/// The Horizon APK and the Android XR Play bundle have different requirements.
const HEADSET_TARGET_SDK: u32 = 34;

/// What a headset's system asks of a VR game. The OpenXR rows are the ones
/// Khronos's loader brings along; hands and the real room are used when the
/// headset has them and never needed.
const QUEST_NEEDS: &str = r#"
    <uses-feature android:name="android.hardware.vr.headtracking" android:required="true" android:version="1" />
    <uses-feature android:name="oculus.software.handtracking" android:required="false" />
    <uses-feature android:name="com.oculus.feature.PASSTHROUGH" android:required="false" />
    <uses-permission android:name="horizonos.permission.HAND_TRACKING" />
    <uses-permission android:name="com.oculus.permission.HAND_TRACKING" />
"#;

const OPENXR_NEEDS: &str = r#"
    <uses-permission android:name="org.khronos.openxr.permission.OPENXR" />
    <uses-permission android:name="org.khronos.openxr.permission.OPENXR_SYSTEM" />
    <queries>
        <provider android:authorities="org.khronos.openxr.runtime_broker;org.khronos.openxr.system_runtime_broker" />
        <intent>
            <action android:name="org.khronos.openxr.OpenXRRuntimeService" />
        </intent>
        <intent>
            <action android:name="org.khronos.openxr.OpenXRApiLayerService" />
        </intent>
    </queries>
"#;

/// Quests left out of this run the game as if they were an older one.
const HEADSET_DEVICES: &str = r#"        <meta-data
            android:name="com.oculus.supportedDevices"
            android:value="quest2|questpro|quest3|quest3s" />
"#;

const HEADSET_ACTIVITY: &str = r#"
            android:resizeableActivity="false""#;

const QUEST_CATEGORY: &str = r#"                <category android:name="com.oculus.intent.category.VR" />
"#;
const OPENXR_CATEGORY: &str = r#"                <category android:name="org.khronos.openxr.intent.category.IMMERSIVE_HMD" />
"#;

/// The immersive player uses tracked controllers. No access to room scans or hand joints.
const ANDROID_XR_NEEDS: &str = r#"
    <uses-feature android:name="android.software.xr.api.openxr" android:required="true" />
    <uses-feature android:name="android.hardware.xr.input.controller" android:required="true" />
    <uses-feature android:name="android.hardware.touchscreen" android:required="false" />
"#;
const ANDROID_XR_APP: &str = r#"        <uses-native-library android:name="libopenxr.google.so" android:required="false" />
        <property android:name="android.window.PROPERTY_XR_ACTIVITY_START_MODE"
            android:value="XR_ACTIVITY_START_MODE_FULL_SPACE_UNMANAGED" />
        <property android:name="android.window.PROPERTY_XR_BOUNDARY_TYPE_RECOMMENDED"
            android:value="XR_BOUNDARY_TYPE_LARGE" />
"#;

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Fills the manifest template: ids, versions, the label and the `.so`
/// stem. The label is XML-escaped; the id and versions are validated
/// before they get here, so they substitute raw.
pub fn render_manifest(settings: &AndroidSettings, project_name: &str) -> Result<String, String> {
    game_manifest(settings, project_name, false)
}

pub fn game_manifest(
    settings: &AndroidSettings,
    project_name: &str,
    multiplayer: bool,
) -> Result<String, String> {
    export_manifest(settings, project_name, multiplayer, false)
}

pub(crate) fn export_manifest(
    settings: &AndroidSettings,
    project_name: &str,
    multiplayer: bool,
    play: bool,
) -> Result<String, String> {
    let id = settings.application_id_for(project_name)?;
    let permission = if multiplayer {
        r#"<uses-permission android:name="android.permission.INTERNET" />"#
    } else {
        ""
    };
    let quest = settings.headset && !play;
    let target = if quest {
        HEADSET_TARGET_SDK
    } else {
        TARGET_SDK
    };
    let theme = if settings.headset {
        "Theme.Black.NoTitleBar.Fullscreen"
    } else {
        "Theme.NoTitleBar.Fullscreen"
    };
    let (mut headset_needs, devices, categories) = if quest {
        (
            format!("{QUEST_NEEDS}{OPENXR_NEEDS}"),
            HEADSET_DEVICES,
            format!("{QUEST_CATEGORY}{OPENXR_CATEGORY}"),
        )
    } else if settings.headset {
        play::check_headset(settings)?;
        (
            format!("{ANDROID_XR_NEEDS}{OPENXR_NEEDS}"),
            ANDROID_XR_APP,
            OPENXR_CATEGORY.to_owned(),
        )
    } else {
        (String::new(), "", String::new())
    };
    if quest && settings.room_surfaces {
        headset_needs.push_str(
            r#"    <uses-permission android:name="com.oculus.permission.USE_SCENE" />
    <uses-permission android:name="com.oculus.permission.USE_ANCHOR_API" />
"#,
        );
    }
    let manifest = MANIFEST_TEMPLATE
        .replace("__MIN_SDK__", &MIN_SDK.to_string())
        .replace("__TARGET_SDK__", &target.to_string())
        .replace("__NETWORK__", permission)
        .replace(
            "__ORIENTATION__",
            if settings.headset {
                "landscape"
            } else {
                settings.orientation.manifest()
            },
        )
        .replace(
            "__BACKUP__",
            if settings.allow_backup {
                "true"
            } else {
                "false"
            },
        )
        .replace("__THEME__", theme)
        .replace("__HEADSET_NEEDS__", &headset_needs)
        .replace("__HEADSET_DEVICES__", devices)
        .replace(
            "__HEADSET_ACTIVITY__",
            if settings.headset {
                HEADSET_ACTIVITY
            } else {
                ""
            },
        )
        .replace("__HEADSET_CATEGORIES__", &categories)
        .replace("__APPLICATION_ID__", &id)
        .replace(
            "__VERSION_CODE__",
            &settings.version_code_or_default().to_string(),
        )
        .replace(
            "__VERSION_NAME__",
            &xml_escape(&settings.version_name_or_default()),
        )
        .replace("__APP_LABEL__", &xml_escape(project_name))
        .replace("__LIB_NAME__", LIB_NAME);
    for token in [
        "__APPLICATION_ID__",
        "__VERSION_CODE__",
        "__VERSION_NAME__",
        "__APP_LABEL__",
        "__LIB_NAME__",
        "__HEADSET",
    ] {
        if manifest.contains(token) {
            return Err(format!("The manifest template left {token} behind."));
        }
    }
    Ok(manifest)
}

/// One density folder's launcher PNG, from the project icon (or
/// Blockloom's own when the project names none) through the same square
/// fit the desktop icons use.
pub fn launcher_icons(
    project_dir: &Path,
    icon_setting: &str,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let icons = crate::distribution::Icons::load(project_dir, icon_setting)?;
    let source = image::load_from_memory(&icons.png)
        .map_err(|error| format!("the game icon could not be read: {error}"))?;
    let mut folders = Vec::new();
    for (folder, size) in LAUNCHER_DENSITIES {
        let rgba = crate::distribution::square_for_launcher(&source, *size);
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(rgba)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .map_err(|error| format!("couldn't encode the launcher icon: {error}"))?;
        folders.push((folder.to_string(), bytes.into_inner()));
    }
    Ok(folders)
}

// ─── Build-tools paths ─────────────────────────────────────────────────
// Resolved off the SDK row, never PATH: the install flow owns these files.

/// The pinned build-tools dir, e.g. `<sdk>/build-tools/36.0.0`.
pub fn build_tools_dir(config: &AppConfig) -> PathBuf {
    sdk_dir(config).join("build-tools").join(BUILD_TOOLS)
}

fn build_tool(config: &AppConfig, name: &str) -> Result<PathBuf, String> {
    let dir = build_tools_dir(config);
    if let Some(path) = script_tool(&dir, name).or_else(|| {
        let native = dir.join(exe(name));
        native.is_file().then_some(native)
    }) {
        return Ok(path);
    }
    Err(format!(
        "{} isn't installed. Run android-install-sdk to repair build-tools {BUILD_TOOLS}.",
        dir.join(exe(name)).display()
    ))
}

/// `android.jar` for the pinned platform, which aapt2 links against.
pub fn android_jar(config: &AppConfig) -> Result<PathBuf, String> {
    let path = sdk_dir(config)
        .join("platforms")
        .join(PLATFORM)
        .join("android.jar");
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!(
            "{} isn't installed. Run android-install-sdk first.",
            path.display()
        ))
    }
}

/// Every local binary the assembly runs, resolved up front so a missing
/// one stops the build before any staging happens.
pub struct ApkTools {
    pub aapt2: PathBuf,
    pub zipalign: PathBuf,
    pub apksigner: PathBuf,
    pub android_jar: PathBuf,
    /// The NDK's `llvm-strip`. Without one the libraries ship whole.
    pub strip: Option<PathBuf>,
}

pub fn apk_tools() -> Result<ApkTools, String> {
    apk_tools_for(&load())
}

pub fn apk_tools_for(config: &AppConfig) -> Result<ApkTools, String> {
    Ok(ApkTools {
        aapt2: build_tool(config, "aapt2")?,
        zipalign: build_tool(config, "zipalign")?,
        apksigner: build_tool(config, "apksigner")?,
        android_jar: android_jar(config)?,
        strip: ndk_clang(&ndk_dir(config), host_tag())
            .map(|clang| clang.with_file_name(exe("llvm-strip")))
            .filter(|strip| strip.is_file()),
    })
}

/// `keytool` rides the JDK, so it is a PATH lookup like `java` itself.
pub fn keytool() -> Result<PathBuf, String> {
    let name = exe("keytool");
    let path = PathBuf::from(&name);
    // A bare name runs through PATH; only accept it when it exists there.
    if crate::process::background_command(&path)
        .arg("-help")
        .output()
        .is_ok()
    {
        return Ok(path);
    }
    Err(format!(
        "No `{name}` on PATH. Install JDK {JDK_MAJOR} first (see android-status)."
    ))
}

// ─── Release signing ─────────────────────────────────────────────────
// A release key is a real identity: its keystore path plus alias live in
// Project settings, but passwords never touch the project file or the app
// config. Each build asks for them; headless builds read the env instead
// (`BLOCKLOOM_ANDROID_STORE_PASS`, and `BLOCKLOOM_ANDROID_KEY_PASS` when
// the key has its own), and an opted-in build keeps them in the OS keyring
// (`android_keyring`, macOS Keychain or Linux Secret Service) for the next
// one. The debug keystore below stays the default for the dev loop, clearly
// marked as such.

/// Env var holding the keystore password for headless release builds.
pub const STORE_PASS_ENV: &str = "BLOCKLOOM_ANDROID_STORE_PASS";
/// Env var holding the key password, when it differs from the store's.
pub const KEY_PASS_ENV: &str = "BLOCKLOOM_ANDROID_KEY_PASS";

/// What the keyring holds for the open project's release key: whether this
/// machine has a scriptable store at all, and which of the two passwords it
/// keeps. The Build dialog reads this to say when typing is optional.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct KeyringStatus {
    pub available: bool,
    pub store_saved: bool,
    pub key_saved: bool,
}

/// Reads one password from each source in turn: the explicit arg, the env,
/// then the OS keyring. Empty strings never count, from anywhere.
fn password_from(arg: Option<&str>, env: &str, account: Option<&str>) -> Option<String> {
    arg.filter(|pass| !pass.is_empty())
        .map(str::to_string)
        .or_else(|| std::env::var(env).ok().filter(|pass| !pass.is_empty()))
        .or_else(|| {
            account.and_then(|account| {
                keyring::Keyring::probe()
                    .and_then(|ring| ring.read(account).ok().flatten())
                    .filter(|pass| !pass.is_empty())
            })
        })
}

/// Whether an OS credential store is available on this platform.
pub fn keyring_available() -> bool {
    keyring::Keyring::probe().is_some()
}

/// What the keyring holds for `settings`: an empty release row reports
/// nothing saved, since there is no key to save for.
pub fn keyring_status_for(settings: &AndroidSettings) -> KeyringStatus {
    let Some(ring) = keyring::Keyring::probe() else {
        return KeyringStatus {
            available: false,
            store_saved: false,
            key_saved: false,
        };
    };
    let (store_account, key_account) = match keyring_accounts(settings) {
        Some(accounts) => accounts,
        None => {
            return KeyringStatus {
                available: true,
                store_saved: false,
                key_saved: false,
            };
        }
    };
    KeyringStatus {
        available: true,
        store_saved: ring.has(&store_account).unwrap_or(false),
        key_saved: ring.has(&key_account).unwrap_or(false),
    }
}

/// The keyring accounts for a release row, or None when the row names no
/// usable key (empty keystore or alias).
fn keyring_accounts(settings: &AndroidSettings) -> Option<(String, String)> {
    let keystore = settings.keystore.trim();
    let alias = settings.key_alias.trim();
    if keystore.is_empty() || alias.is_empty() {
        return None;
    }
    Some((
        keyring::account_for(keystore, alias, keyring::Purpose::Store),
        keyring::account_for(keystore, alias, keyring::Purpose::Key),
    ))
}

/// Keeps the build's passwords in the OS keyring under the release row's
/// accounts, for the next build to read back. Takes the same explicit args
/// the build took and resolves them the same way (args, then env, then what
/// the keyring already holds), so remembered passwords are always the
/// effective ones. Only call with the user's opt-in (the remember checkbox)
/// and, ideally, passwords that just signed something: a typo saved here
/// asks to be typed again nowhere.
pub fn remember_signing(
    settings: &AndroidSettings,
    store_pass: Option<&str>,
    key_pass: Option<&str>,
) -> Result<(), String> {
    let ring = keyring::Keyring::probe()
        .ok_or_else(|| "This machine has no scriptable keyring to remember with.".to_string())?;
    let (store_account, key_account) = keyring_accounts(settings)
        .ok_or_else(|| "Set a release key file plus alias first.".to_string())?;
    let store = password_from(store_pass, STORE_PASS_ENV, Some(&store_account))
        .filter(|pass| !pass.is_empty())
        .ok_or_else(|| "There is no keystore password to remember.".to_string())?;
    ring.write(&store_account, &store)?;
    // One entry is enough when the key shares the store's password.
    let key =
        password_from(key_pass, KEY_PASS_ENV, Some(&key_account)).unwrap_or_else(|| store.clone());
    if key != store {
        ring.write(&key_account, &key)?;
    } else {
        ring.delete(&key_account)?;
    }
    Ok(())
}

/// Forgets whatever the keyring keeps for the release row. Answers whether
/// anything was there to forget.
pub fn forget_signing(settings: &AndroidSettings) -> Result<bool, String> {
    let ring = keyring::Keyring::probe()
        .ok_or_else(|| "This machine has no scriptable keyring to forget with.".to_string())?;
    let (store_account, key_account) = keyring_accounts(settings)
        .ok_or_else(|| "Set a release key file plus alias first.".to_string())?;
    Ok(ring.delete(&store_account)? | ring.delete(&key_account)?)
}

/// What an APK signs with: the dev-loop debug key, or the project's own
/// release key with its passwords resolved for this build only.
pub struct Signing {
    pub keystore: PathBuf,
    pub alias: Option<String>,
    pub store_pass: String,
    pub key_pass: String,
    pub release: bool,
}

impl std::fmt::Debug for Signing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Passwords never reach logs: only which key and which mode.
        f.debug_struct("Signing")
            .field("keystore", &self.keystore)
            .field("alias", &self.alias)
            .field("release", &self.release)
            .finish()
    }
}

impl Signing {
    pub fn label(&self) -> &'static str {
        if self.release { "release" } else { "debug" }
    }
}

/// Picks the key for `settings`: the debug keystore when no release key is
/// set, else the project's keystore plus alias with passwords from the
/// explicit args, the env, then the OS keyring. Refuses a release row that
/// names nothing usable, with the fix attached.
pub fn resolve_signing(
    settings: &AndroidSettings,
    store_pass: Option<&str>,
    key_pass: Option<&str>,
) -> Result<Signing, String> {
    if settings.keystore.trim().is_empty() {
        let keystore = ensure_debug_keystore()?;
        return Ok(Signing {
            keystore,
            alias: Some("blockloom-debug".to_string()),
            store_pass: DEBUG_KEYSTORE_PASSWORD.to_string(),
            key_pass: DEBUG_KEYSTORE_PASSWORD.to_string(),
            release: false,
        });
    }
    let keystore = PathBuf::from(settings.keystore.trim());
    if !keystore.is_file() {
        return Err(format!(
            "The release keystore {} isn't there. Pick the key file again in Project settings, or clear it to sign debug.",
            keystore.display()
        ));
    }
    let alias = settings.key_alias.trim();
    if alias.is_empty() || alias.starts_with('-') || alias.chars().any(char::is_control) {
        return Err(
            "The release keystore names no alias. Add the key's alias in Project settings."
                .to_string(),
        );
    }
    let accounts = keyring_accounts(settings);
    let store_pass = password_from(
        store_pass,
        STORE_PASS_ENV,
        accounts.as_ref().map(|(store, _)| store.as_str()),
    )
    .ok_or_else(|| {
        format!(
            "The release key needs its keystore password: type it in the Build dialog, save it in the system keyring, or set {STORE_PASS_ENV} headless."
        )
    })?;
    let key_pass = password_from(
        key_pass,
        KEY_PASS_ENV,
        accounts.as_ref().map(|(_, key)| key.as_str()),
    )
    .unwrap_or_else(|| store_pass.clone());
    Ok(Signing {
        keystore,
        alias: Some(alias.to_string()),
        store_pass,
        key_pass,
        release: true,
    })
}

/// Makes a release key: a new RSA keypair under `alias` in the keystore at
/// `path`, creating the file when it names nothing yet. Answers the aliases
/// the file holds afterwards. Passwords come from the args, the env, then
/// the OS keyring; keytool wants at least 6 characters for each.
#[cfg(not(target_arch = "wasm32"))]
pub fn create_keystore(
    path: &Path,
    alias: &str,
    store_pass: Option<&str>,
    key_pass: Option<&str>,
) -> Result<Vec<String>, String> {
    let alias = alias.trim();
    if alias.is_empty() || alias.starts_with('-') || alias.chars().any(char::is_control) {
        return Err("Invalid key alias: enter a name such as upload.".to_string());
    }
    let path_text = path.to_string_lossy();
    let store_account = keyring::account_for(&path_text, alias, keyring::Purpose::Store);
    let key_account = keyring::account_for(&path_text, alias, keyring::Purpose::Key);
    let store_pass = password_from(store_pass, STORE_PASS_ENV, Some(&store_account)).ok_or_else(|| {
        format!("A new key needs a keystore password: type one in, or set {STORE_PASS_ENV} headless.")
    })?;
    if store_pass.chars().count() < 6 {
        return Err("The keystore password needs at least 6 characters.".to_string());
    }
    let key_pass = password_from(key_pass, KEY_PASS_ENV, Some(&key_account))
        .unwrap_or_else(|| store_pass.clone());
    if key_pass.chars().count() < 6 {
        return Err("The key password needs at least 6 characters.".to_string());
    }
    if path.is_symlink() {
        return Err("Linked keystore: choose a regular file in a private folder".into());
    }
    let new_key_file = !path
        .try_exists()
        .map_err(|e| format!("Cannot inspect the keystore ({e}): check permissions"))?;
    if path.is_file()
        && keystore_aliases(path, &store_pass)?
            .iter()
            .any(|name| name.eq_ignore_ascii_case(alias))
    {
        return Err(format!(
            "{} already holds a key named \"{alias}\". Pick another alias.",
            path.display()
        ));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // A new key stays private while keytool runs and cannot replace a concurrent creation.
    let scratch = if new_key_file {
        let mut temporary = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temporary.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let dir = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Some(
            temporary
                .prefix(".blockloom-key-")
                .tempdir_in(dir)
                .map_err(|e| {
                    format!("Cannot prepare the upload key ({e}): choose a writable private folder")
                })?,
        )
    } else {
        None
    };
    let generated = scratch.as_ref().map(|dir| dir.path().join("new.jks"));
    let destination = generated.as_deref().unwrap_or(path);
    let output = crate::process::background_command(keytool()?)
        .arg("-genkeypair")
        .arg("-keystore")
        .arg(destination)
        .arg("-alias")
        .arg(alias)
        .arg("-keyalg")
        .arg("RSA")
        .arg("-keysize")
        .arg("2048")
        .arg("-validity")
        .arg("10950")
        .args(["-storepass:env", STORE_PASS_ENV])
        .env(STORE_PASS_ENV, &store_pass)
        .args(["-keypass:env", KEY_PASS_ENV])
        .env(KEY_PASS_ENV, &key_pass)
        .args(["-storetype", "JKS"])
        .arg("-dname")
        .arg(format!("CN={alias}"))
        .output()
        .map_err(|e| format!("Couldn't run keytool: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "keytool couldn't create the key: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let aliases = keystore_aliases(destination, &store_pass)?;
    if let Some(file) = generated {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).map_err(
                |e| {
                    format!("Cannot protect the new upload key ({e}): restrict access to its owner")
                },
            )?;
        }
        tempfile::TempPath::try_from_path(file)
            .map_err(|e| format!("Cannot open the new upload key ({e}): check folder permissions"))?
            .persist_noclobber(path)
            .map_err(|e| {
                format!(
                    "Cannot save the new upload key ({e}): choose a new file in a private folder"
                )
            })?;
    }
    Ok(aliases)
}

/// The key aliases a keystore file holds, for the create step's duplicate
/// check. Needs the store password; a wrong one reads as keytool failing.
pub fn keystore_aliases(path: &Path, store_pass: &str) -> Result<Vec<String>, String> {
    let output = crate::process::background_command(keytool()?)
        .arg("-list")
        .arg("-keystore")
        .arg(path)
        .args(["-storepass:env", STORE_PASS_ENV])
        .env(STORE_PASS_ENV, store_pass)
        .output()
        .map_err(|e| format!("Couldn't run keytool: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "keytool couldn't list {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    // One `alias, date, PrivateKeyEntry,` line per key, plus a header.
    let mut aliases = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let first = line.split(',').next().unwrap_or("").trim();
        if first.is_empty()
            || first.contains(' ')
            || first.eq_ignore_ascii_case("keystore")
            || first.eq_ignore_ascii_case("keystore type:")
        {
            continue;
        }
        aliases.push(first.to_string());
    }
    Ok(aliases)
}

// ─── Debug keystore ────────────────────────────────────────────────────
// One keystore for every dev install, clearly debug-only. Release signing
// above takes a keystore plus alias in Project settings and asks for
// passwords on each build; the debug key is what an empty release row
// falls back to.

/// The debug password Android tooling has used forever. Public knowledge,
/// which is exactly why nothing release ever signs with it.
pub const DEBUG_KEYSTORE_PASSWORD: &str = "android";

/// `blockloom-debug.keystore` in the data dir, beside `android.json`.
pub fn debug_keystore_path() -> PathBuf {
    crate::project::data_dir().join("blockloom-debug.keystore")
}

pub fn ensure_debug_keystore_at(keystore: &Path) -> Result<(), String> {
    if keystore.is_file() {
        return Ok(());
    }
    if let Some(dir) = keystore.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let status = crate::process::background_command(keytool()?)
        .arg("-genkeypair")
        .arg("-keystore")
        .arg(keystore)
        .arg("-alias")
        .arg("blockloom-debug")
        .arg("-keyalg")
        .arg("RSA")
        .arg("-keysize")
        .arg("2048")
        .arg("-validity")
        .arg("10950")
        .arg("-storepass")
        .arg(DEBUG_KEYSTORE_PASSWORD)
        .arg("-keypass")
        .arg(DEBUG_KEYSTORE_PASSWORD)
        .arg("-dname")
        .arg("CN=Blockloom Debug, OU=Blockloom, O=Blockloom, C=US")
        .output()
        .map_err(|e| format!("Couldn't run keytool: {e}"))?;
    if !status.status.success() {
        return Err(format!(
            "keytool couldn't create the debug keystore: {}",
            String::from_utf8_lossy(&status.stderr).trim()
        ));
    }
    Ok(())
}

pub fn ensure_debug_keystore() -> Result<PathBuf, String> {
    let path = debug_keystore_path();
    ensure_debug_keystore_at(&path)?;
    Ok(path)
}

// ─── Assembly ──────────────────────────────────────────────────────────

/// What goes into the APK: the rendered manifest, one PNG per density
/// folder, the staged game files (pack plus assets, atlas, bakes) and one
/// `.so` per ABI - the runtime plus every script and the native logic.
pub struct ApkContents {
    pub manifest: String,
    pub icons: Vec<(String, Vec<u8>)>,
    /// The game folder as `build.rs` staged it, mounted at `assets/`.
    pub assets_dir: PathBuf,
    /// (`arm64-v8a`, path to `libblockloom_runtime.so`) and friends.
    pub native_libs: Vec<(String, PathBuf)>,
}

/// A finished APK: where it landed and what it carries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct ApkReport {
    pub apk: PathBuf,
    pub size: u64,
    pub application_id: String,
    pub version_name: String,
    pub version_code: u32,
    pub abis: Vec<String>,
    /// `debug` for the dev-loop key, `release` for the project's own key.
    pub signed: String,
}

fn run_tool(tool: &Path, args: &[String]) -> Result<String, String> {
    run_command(tool, tool_command(tool).args(args))
}

fn run_command(tool: &Path, command: &mut Command) -> Result<String, String> {
    tool_result(tool, crate::build_control::output(command))
}

fn tool_result(
    tool: &Path,
    result: std::io::Result<std::process::Output>,
) -> Result<String, String> {
    let output = result.map_err(|e| format!("Couldn't run {}: {e}", tool.display()))?;
    if !output.status.success() {
        return Err(format!(
            "{} failed: {} {}",
            tool.display(),
            String::from_utf8_lossy(&output.stderr).trim(),
            String::from_utf8_lossy(&output.stdout).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub fn aapt2_compile_args(res: &Path, out: &Path) -> Vec<String> {
    [
        "compile",
        "--dir",
        &res.to_string_lossy(),
        "-o",
        &out.to_string_lossy(),
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect()
}

pub fn aapt2_link_args(
    tools: &ApkTools,
    manifest: &Path,
    compiled_res: &Path,
    out: &Path,
) -> Vec<String> {
    [
        "link",
        "-o",
        &out.to_string_lossy(),
        "-I",
        &tools.android_jar.to_string_lossy(),
        "--manifest",
        &manifest.to_string_lossy(),
        &compiled_res.to_string_lossy(),
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect()
}

/// Copies of the libraries without their function names, which take up half
/// of the runtime. The cross-build's own copy keeps them, for making sense
/// of a crash log.
fn strip_native_libs(
    strip: &Path,
    work: &Path,
    libs: &[(String, PathBuf)],
) -> Result<Vec<(String, PathBuf)>, String> {
    libs.iter()
        .map(|(abi, so)| {
            let name = so
                .file_name()
                .ok_or_else(|| format!("{} has no file name", so.display()))?;
            let dir = work.join("lib").join(abi);
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let out = dir.join(name);
            run_tool(
                strip,
                &[
                    "--strip-unneeded".to_string(),
                    "-o".to_string(),
                    out.to_string_lossy().into_owned(),
                    so.to_string_lossy().into_owned(),
                ],
            )?;
            Ok((abi.clone(), out))
        })
        .collect()
}

/// Packs every `.so` under `lib/<abi>/`, compressed. The file name
/// is kept as is: Android loads `lib<name>.so` for `android.app.lib_name`
/// `<name>`, so stripping the prefix would leave an unloadable entry. The
/// manifest sets `extractNativeLibs`, so the installer unpacks them itself
/// and no page-alignment dance is needed before zipalign.
pub fn inject_native_libs(apk: &Path, libs: &[(String, PathBuf)]) -> Result<(), String> {
    inject_files(apk, libs, &[])
}

struct GameFile {
    name: String,
    path: PathBuf,
    bytes: u64,
}

pub(crate) fn check_asset_path(path: &Path) -> Result<(), String> {
    if path
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("adi-registration.properties"))
    {
        return Err(
            "Registration snippet in game assets: move it to a private folder before building"
                .into(),
        );
    }
    if path.extension().is_some_and(|ext| {
        ["jks", "keystore", "jceks", "p12", "pfx", "bks"]
            .iter()
            .any(|suffix| ext.eq_ignore_ascii_case(suffix))
    }) {
        return Err(format!(
            "Possible signing key {}: move keystores outside game assets",
            path.display()
        ));
    }
    Ok(())
}

// aapt2 -A silently skips .blockloom, including the sprite atlas.
fn game_files(root: &Path) -> Result<Vec<GameFile>, String> {
    let mut paths = Vec::new();
    crate::distribution::collect_files(root, &mut paths)?;
    let mut files = Vec::new();
    for path in paths {
        check_asset_path(&path)?;
        let name = path
            .strip_prefix(root)
            .map_err(|e| e.to_string())?
            .to_str()
            .ok_or("Invalid Android asset name: use UTF-8 filenames")?
            .replace('\\', "/");
        if name
            .split('/')
            .any(|part| part.starts_with('.') && part != ".blockloom")
        {
            continue;
        }
        let bytes = path
            .metadata()
            .map_err(|e| format!("{}: {e}", path.display()))?
            .len();
        files.push(GameFile {
            name: format!("assets/{name}"),
            path,
            bytes,
        });
    }
    Ok(files)
}

fn inject_files(apk: &Path, libs: &[(String, PathBuf)], assets: &[GameFile]) -> Result<(), String> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(apk)
        .map_err(|e| format!("{}: {e}", apk.display()))?;
    let mut archive =
        zip::ZipWriter::new_append(file).map_err(|e| format!("{}: {e}", apk.display()))?;
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for asset in assets {
        crate::build_control::check()?;
        archive
            .start_file(&asset.name, zip::write::SimpleFileOptions::default())
            .map_err(|e| e.to_string())?;
        let mut file = std::fs::File::open(&asset.path).map_err(|e| e.to_string())?;
        std::io::copy(&mut file, &mut archive).map_err(|e| e.to_string())?;
    }
    for (abi, so) in libs {
        let file_name = so
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("{} has no file name", so.display()))?;
        let name = format!("lib/{abi}/{file_name}");
        archive
            .start_file(&name, options)
            .map_err(|e| format!("{apk}: {e}", apk = apk.display()))?;
        let mut source = std::fs::File::open(so).map_err(|e| format!("{}: {e}", so.display()))?;
        std::io::copy(&mut source, &mut archive).map_err(|e| format!("{}: {e}", so.display()))?;
    }
    archive
        .finish()
        .map_err(|e| format!("{}: {e}", apk.display()))?;
    Ok(())
}

pub fn zipalign_args(from: &Path, to: &Path) -> Vec<String> {
    [
        "-f",
        "-P",
        "16",
        "4",
        &from.to_string_lossy(),
        &to.to_string_lossy(),
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect()
}

pub fn apksigner_args(signing: &Signing, from: &Path, to: &Path) -> Vec<String> {
    let mut args = vec![
        "sign".to_string(),
        // An .idsig makes adb select IncFS, which can SIGBUS in the 16 KB emulator's linker.
        "--v4-signing-enabled".to_string(),
        "false".to_string(),
        "--ks".to_string(),
        signing.keystore.to_string_lossy().into_owned(),
        "--ks-pass".to_string(),
        format!("env:{STORE_PASS_ENV}"),
    ];
    if let Some(alias) = &signing.alias {
        args.push("--ks-key-alias".to_string());
        args.push(alias.clone());
    }
    // A key with its own password signs under `--key-pass`; one sharing
    // the store's needs no extra flag.
    if signing.key_pass != signing.store_pass {
        args.push("--key-pass".to_string());
        args.push(format!("env:{KEY_PASS_ENV}"));
    }
    args.push("--out".to_string());
    args.push(to.to_string_lossy().into_owned());
    args.push(from.to_string_lossy().into_owned());
    args
}

fn link_resources(
    contents: &ApkContents,
    work: &Path,
    tools: &ApkTools,
    proto: bool,
) -> Result<PathBuf, String> {
    if contents.native_libs.is_empty() {
        return Err("Nothing to run: the build produced no runtime library.".to_string());
    }
    std::fs::create_dir_all(work).map_err(|e| format!("{}: {e}", work.display()))?;
    let manifest = work.join("AndroidManifest.xml");
    std::fs::write(&manifest, &contents.manifest)
        .map_err(|e| format!("{}: {e}", manifest.display()))?;
    let res = work.join("res");
    icons::write(&res, &contents.icons)?;

    let compiled_res = work.join("compiled_res.zip");
    crate::build_control::step("Compiling Android resources")?;
    run_tool(&tools.aapt2, &aapt2_compile_args(&res, &compiled_res))?;
    crate::build_control::step("Packaging Android resources")?;
    let out = work.join(if proto {
        "resources.zip"
    } else {
        "unaligned.apk"
    });
    let mut args = aapt2_link_args(tools, &manifest, &compiled_res, &out);
    if proto {
        args.push("--proto-format".into());
    }
    run_tool(&tools.aapt2, &args)?;
    Ok(out)
}

fn align_and_sign(
    unaligned: &Path,
    work: &Path,
    tools: &ApkTools,
    signing: &Signing,
    dest: &Path,
) -> Result<(), String> {
    let aligned = work.join("aligned.apk");
    crate::build_control::step("Aligning APK")?;
    run_tool(&tools.zipalign, &zipalign_args(unaligned, &aligned))?;
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    crate::build_control::step("Signing APK")?;
    run_command(
        &tools.apksigner,
        tool_command(&tools.apksigner)
            .args(apksigner_args(signing, &aligned, dest))
            .env(STORE_PASS_ENV, &signing.store_pass)
            .env(KEY_PASS_ENV, &signing.key_pass),
    )
    .map(|_| ())
}

pub(crate) fn verify_apk(tools: &ApkTools, apk: &Path) -> Result<String, String> {
    run_tool(
        &tools.zipalign,
        &[
            "-c".into(),
            "-P".into(),
            "16".into(),
            "4".into(),
            apk.display().to_string(),
        ],
    )?;
    run_tool(
        &tools.apksigner,
        &[
            "verify".into(),
            "--print-certs".into(),
            "--min-sdk-version".into(),
            MIN_SDK.to_string(),
            apk.display().to_string(),
        ],
    )
}

/// Stream the finished files from the private staging directory.
pub(super) fn archive(root: &Path, dest: &Path) -> Result<(), String> {
    use std::io::{Read, Write};
    let mut files = Vec::new();
    crate::distribution::collect_files(root, &mut files)?;
    let mut zip = zip::ZipWriter::new(std::fs::File::create(dest).map_err(|e| e.to_string())?);
    let mut chunk = vec![0; 256 * 1024];
    for path in files {
        let entry = path
            .strip_prefix(root.parent().unwrap())
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        let mut file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        let large = file.metadata().map_err(|e| e.to_string())?.len() >= u64::from(u32::MAX);
        let mut options = zip::write::SimpleFileOptions::default().large_file(large);
        if path.extension().is_some_and(|ext| ext != "apk") {
            options = options.compression_method(zip::CompressionMethod::Stored);
        }
        zip.start_file(&entry, options).map_err(|e| e.to_string())?;
        loop {
            crate::build_control::check()?;
            let count = file.read(&mut chunk).map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            zip.write_all(&chunk[..count]).map_err(|e| e.to_string())?;
        }
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// Links, packs, aligns and signs: `work` is scratch space beside the
/// build, `dest` the finished APK. The unsigned middle steps are left in
/// `work` for the caller; only `dest` ships.
pub fn assemble_apk(
    contents: &ApkContents,
    work: &Path,
    tools: &ApkTools,
    signing: &Signing,
    dest: &Path,
) -> Result<ApkReport, String> {
    let unaligned = link_resources(contents, work, tools, false)?;
    crate::build_control::step("Adding native libraries to APK")?;
    let stripped;
    let libs = match &tools.strip {
        Some(strip) => {
            stripped = strip_native_libs(strip, work, &contents.native_libs)?;
            &stripped
        }
        None => &contents.native_libs,
    };
    inject_files(&unaligned, libs, &game_files(&contents.assets_dir)?)?;
    align_and_sign(&unaligned, work, tools, signing, dest)?;
    let mut abis: Vec<String> = contents
        .native_libs
        .iter()
        .map(|(abi, _)| abi.clone())
        .collect();
    abis.sort();
    abis.dedup();
    Ok(ApkReport {
        size: std::fs::metadata(dest).map(|meta| meta.len()).unwrap_or(0),
        apk: dest.to_path_buf(),
        application_id: String::new(),
        version_name: String::new(),
        version_code: 0,
        abis,
        signed: signing.label().to_string(),
    })
}

// ─── The runtime `.so` ─────────────────────────────────────────────────
// Release editors use the verified player cache. A source checkout can
// cross-compile or supply its own library.

/// Khronos's OpenXR loader, which finds the headset's own runtime. Every
/// standalone headset takes this one, and an app brings it along. Apache 2.0
/// or MIT.
#[cfg(not(target_arch = "wasm32"))]
const OPENXR_LOADER_URL: &str = "https://repo1.maven.org/maven2/org/khronos/openxr/openxr_loader_for_android/1.1.65/openxr_loader_for_android-1.1.65.aar";
#[cfg(not(target_arch = "wasm32"))]
const OPENXR_LOADER_SHA256: &str =
    "a298c326085b09181c85235fb04d37510939bd30938ed4322c093c09780e8643";
const OPENXR_LOADER: &str = "libopenxr_loader.so";

#[cfg(not(target_arch = "wasm32"))]
fn expected_loader(abi: &str) -> Result<&'static str, String> {
    match abi {
        "arm64-v8a" => Ok("49a3cb45735a23e596711ba3127e407cd34a0ce2ed09dbd4f1d1839006b96d0f"),
        "x86_64" => Ok("62d96544382094b31bb37660a1756aab6907a686d045970c64456b6a128dc7ae"),
        _ => Err(format!(
            "No OpenXR loader for {abi}: select Android ARM64 or x86_64"
        )),
    }
}

/// The loader for `triple`, downloaded once and kept beside the SDK's own
/// downloads.
#[cfg(not(target_arch = "wasm32"))]
pub fn openxr_loader(triple: &str) -> Result<PathBuf, String> {
    let abi = abi(triple).ok_or_else(|| format!("{triple} isn't an Android target"))?;
    let home = crate::project::data_dir()
        .join("openxr")
        .join(&OPENXR_LOADER_SHA256[..12]);
    let library = home.join(abi).join(OPENXR_LOADER);
    if library.is_file() && play::digest(&library)? == expected_loader(abi)? {
        return Ok(library);
    }
    crate::build_control::step("Downloading the OpenXR loader")?;
    std::fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
    let package = home.join(format!("loader-{}.aar.part", uuid::Uuid::new_v4()));
    let bytes = download(OPENXR_LOADER_URL, &package)
        .and_then(|_| std::fs::read(&package).map_err(|e| format!("{}: {e}", package.display())));
    let _ = std::fs::remove_file(&package);
    unpack_openxr_loader(&bytes?, abi, &library)?;
    Ok(library)
}

#[cfg(target_arch = "wasm32")]
pub fn openxr_loader(_triple: &str) -> Result<PathBuf, String> {
    Err("Building for a headset needs the desktop editor.".to_string())
}

/// Takes one ABI's loader out of the package, if it is the package we mean.
#[cfg(not(target_arch = "wasm32"))]
fn unpack_openxr_loader(package: &[u8], abi: &str, to: &Path) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let found = format!("{:x}", Sha256::digest(package));
    if found != OPENXR_LOADER_SHA256 {
        return Err(format!(
            "The OpenXR loader download isn't the file Blockloom expects (its SHA-256 is {found}). Check the network or proxy, then build again."
        ));
    }
    let broken = |e: zip::result::ZipError| format!("The OpenXR loader package is broken: {e}");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(package)).map_err(broken)?;
    let name = format!("prefab/modules/openxr_loader/libs/android.{abi}/{OPENXR_LOADER}");
    let mut library = archive.by_name(&name).map_err(broken)?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut library, &mut bytes).map_err(|e| e.to_string())?;
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    if format!("{:x}", Sha256::digest(&bytes)) != expected_loader(abi)? {
        return Err("Invalid OpenXR library: check the pinned loader and ABI".into());
    }
    crate::files::write_atomic(to, bytes)
}

/// Hand the build a prebuilt runtime library instead of compiling one.
/// Per-triple wins over the bare name when both are set.
pub fn runtime_so_override(triple: &str) -> Option<PathBuf> {
    let per_triple = format!(
        "BLOCKLOOM_ANDROID_RUNTIME_SO_{}",
        triple.to_uppercase().replace('-', "_")
    );
    for var in [per_triple, "BLOCKLOOM_ANDROID_RUNTIME_SO".to_string()] {
        if let Some(path) = std::env::var_os(&var) {
            let path = PathBuf::from(path);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// Finds source beside the working directory, executable, or original build.
pub fn workspace_root() -> Option<PathBuf> {
    workspace_root_from(
        [
            std::env::var_os("BLOCKLOOM_ENGINE_SOURCE").map(PathBuf::from),
            std::env::current_dir().ok(),
            crate::process::editor_directory(),
            Some(PathBuf::from(env!("CARGO_MANIFEST_DIR"))),
        ]
        .into_iter()
        .flatten(),
    )
}

fn workspace_root_from(paths: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    for path in paths {
        for dir in path.ancestors() {
            if dir.join("Cargo.toml").is_file()
                && dir.join("blockloom-runtime/Cargo.toml").is_file()
            {
                return Some(dir.to_path_buf());
            }
        }
    }
    None
}

/// Linker plus C toolchain for `triple`, from the installed NDK: rustc
/// links scripts and logic directly (no cargo), and cargo needs the same
/// rows to cross-build the runtime. Merges into the child env, never the
/// process's own.
pub fn ndk_cargo_env(config: &AppConfig, triple: &str) -> Option<Vec<(String, String)>> {
    let (_, clang) = cargo_linker_env(config, triple)?;
    let prebuilt = clang.parent()?;
    let lower = triple.replace('-', "_");
    let upper = triple.to_uppercase().replace('-', "_");
    let mut env = vec![(
        format!("CARGO_TARGET_{upper}_LINKER"),
        clang.to_string_lossy().into_owned(),
    )];
    env.push((
        "ANDROID_NDK_HOME".into(),
        ndk_dir(config).to_string_lossy().into_owned(),
    ));
    env.push((
        format!("CARGO_TARGET_{upper}_RUSTFLAGS"),
        NATIVE_LINK_ARGS[0].into(),
    ));
    // Match android.toolchain.cmake on each configure. Changing compilers resets CMake's cache.
    for (tool, name) in [("CC", "clang"), ("CXX", "clang++"), ("AR", "llvm-ar")] {
        let path = prebuilt.join(exe(name));
        env.push((
            format!("{tool}_{lower}"),
            path.to_string_lossy().into_owned(),
        ));
    }
    for key in ["CFLAGS", "CXXFLAGS"] {
        let key = format!("{key}_{lower}");
        let flags = std::env::var(&key).unwrap_or_default();
        let flags = format!("{flags} --target={triple}{MIN_SDK}");
        env.push((key, flags.trim_start().to_owned()));
    }
    Some(env)
}

/// Just the linker rustc's `-C linker=` wants for `triple`, if the NDK
/// has one. Scripts and native logic compile through direct rustc calls,
/// so they take this path rather than the cargo env above.
pub fn ndk_linker_for(triple: &str) -> Option<PathBuf> {
    ndk_linker_for_config(&load(), triple)
}

pub fn ndk_linker_for_config(config: &AppConfig, triple: &str) -> Option<PathBuf> {
    cargo_linker_env(config, triple).map(|(_, path)| path)
}

/// The NDK patch revision from its `source.properties`, or unknown when
/// unreadable. Part of the runtime stamp so an NDK update rebuilds.
pub fn ndk_revision(config: &AppConfig) -> String {
    let text =
        std::fs::read_to_string(ndk_dir(config).join("source.properties")).unwrap_or_default();
    text.lines()
        .find_map(|line| line.strip_prefix("Pkg.Revision = "))
        .unwrap_or("unknown")
        .trim()
        .to_string()
}

/// The stamp beside the built `.so` recording what built it. Cargo owns the
/// target dir, but a sidecar file there survives its rebuilds.
fn runtime_stamp_path(so: &Path) -> PathBuf {
    let name = so
        .file_name()
        .map(|name| format!("{}.stamp", name.to_string_lossy()))
        .unwrap_or_else(|| "libblockloom_runtime.so.stamp".to_string());
    match so.parent() {
        Some(dir) => dir.join(&name),
        None => PathBuf::from(name),
    }
}

/// What a fresh `.so` for `triple` must record: toolchain, target, linker
/// and NDK. Change any of it and the cache misses.
fn runtime_stamp_wanted(
    config: &AppConfig,
    triple: &str,
    linker: &Path,
    features: &str,
) -> Result<String, String> {
    let toolchain = script::toolchain_version()?;
    Ok(format!(
        "runtime {PLAYER_ABI:?}\n{}\ntriple {triple}\nlinker {}\nndk {}\nfeatures no-default {features} lib release {NATIVE_LINK_ARGS:?}\n",
        toolchain,
        linker.display(),
        ndk_revision(config),
    ))
}

/// The workspace crates a runtime `.so` is built from. App and editor changes
/// never reach it, so they must not bust its cache.
fn runtime_crate_dirs(root: &Path) -> [PathBuf; 12] {
    [
        root.join("blockloom-plugin-api"),
        root.join("blockloom-corridor"),
        root.join("blockloom-worldgen"),
        root.join("blockloom-script-host"),
        root.join("blockloom-plugin-gpu"),
        root.join("blockloom-schema-derive"),
        root.join("blockloom-net"),
        root.join("blockloom-plugin-host"),
        root.join("blockloom-ui"),
        root.join("blockloom-runtime"),
        root.join("blockloom-core"),
        root.join("blockloom-protocol"),
    ]
}

/// Recheck the local engine sources for both stock and plugin Android players.
pub fn runtime_sources_current(root: &Path, so: &Path) -> bool {
    std::fs::metadata(so)
        .and_then(|meta| meta.modified())
        .is_ok_and(|mtime| !runtime_sources_newer_than(mtime, root))
}

/// Whether any workspace source is newer than the built `.so`. Walks only
/// the crates the runtime links, plus the manifests that pin its deps. A
/// walk failure rebuilds: slow but correct beats stale.
fn runtime_sources_newer_than(so_mtime: std::time::SystemTime, root: &Path) -> bool {
    fn newer_than(path: &Path, stamp: std::time::SystemTime) -> bool {
        std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .is_ok_and(|mtime| mtime > stamp)
    }
    for file in [
        root.join("Cargo.toml"),
        root.join("Cargo.lock"),
        root.join("rust-toolchain.toml"),
        root.join("scripts/prepare-patched-deps.sh"),
    ] {
        if file.is_file() && newer_than(&file, so_mtime) {
            return true;
        }
    }
    let mut stack: Vec<PathBuf> = runtime_crate_dirs(root).into_iter().collect();
    // The vendored OpenXR bridge and engine plugins also ship in standalone players.
    for directory in [
        "patches",
        ".patched-deps",
        "third-party/bevy_oxr",
        "blockloom-engine",
        "blockloom-plugin-sdk",
    ] {
        let directory = root.join(directory);
        if directory.is_dir() {
            stack.push(directory);
        }
    }
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return true;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if name == "target" || name.starts_with('.') {
                    continue;
                }
                stack.push(path);
            } else if path.is_file() && newer_than(&path, so_mtime) {
                return true;
            }
        }
    }
    false
}

/// Compiles `blockloom-runtime` for `triple` (release, SDR-only feature
/// set: no Solari, no KTX2/Basis - PNG/JPEG like web) and answers where
/// `libblockloom_runtime.so` landed. Reuses the last build when the
/// toolchain, the NDK and the workspace sources are all unchanged, so a
/// second launch costs no cargo run at all. First run needs the network
/// for the target's crates, like the SDK install did.
pub fn build_runtime_so(
    config: &AppConfig,
    triple: &str,
    multiplayer: bool,
) -> Result<PathBuf, String> {
    let features = if multiplayer {
        "plugins,xr,multiplayer"
    } else {
        "plugins,xr"
    };
    crate::build_control::step("Preparing Android runtime")?;
    let root = workspace_root().ok_or_else(|| {
        "The Blockloom source tree wasn't found near the working directory, executable or original build location, so the runtime can't be cross-built. Set BLOCKLOOM_ANDROID_RUNTIME_SO to a prebuilt libblockloom_runtime.so instead.".to_string()
    })?;
    let Some(env) = ndk_cargo_env(config, triple) else {
        return Err(format!(
            "No NDK linker for {triple}. Run android-install-sdk first."
        ));
    };
    let (_, linker) = cargo_linker_env(config, triple)
        .ok_or_else(|| format!("No NDK linker for {triple}. Run android-install-sdk first."))?;
    let prepared = crate::build_control::output(
        crate::process::background_command(bash_program())
            .arg(root.join("scripts/prepare-patched-deps.sh"))
            .current_dir(&root),
    )
    .map_err(|e| {
        format!(
            "Couldn't prepare patched dependencies (Bash is required; on Windows install Git for Windows): {e}"
        )
    })?;
    if !prepared.status.success() {
        return Err(format!(
            "Couldn't prepare patched dependencies:\n{}\n{}",
            String::from_utf8_lossy(&prepared.stdout),
            String::from_utf8_lossy(&prepared.stderr),
        ));
    }
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let so = target_dir
        .join(triple)
        .join("release")
        .join("libblockloom_runtime.so");
    // Fast path: the stamp names the toolchain and NDK, the mtime walk
    // covers the sources. Hit means cargo would report fresh anyway.
    if so.is_file() {
        let stamp = runtime_stamp_path(&so);
        let wanted = runtime_stamp_wanted(config, triple, &linker, features);
        let previous = std::fs::read_to_string(&stamp).unwrap_or_default();
        let fresh =
            wanted.is_ok_and(|wanted| previous == wanted) && runtime_sources_current(&root, &so);
        if fresh {
            return Ok(so);
        }
    }
    let _ = std::fs::remove_file(runtime_stamp_path(&so));
    crate::build_control::step("Compiling Android runtime")?;
    let mut command = crate::process::background_command("cargo");
    command
        .arg("rustc")
        .arg("--locked")
        .arg("--release")
        .arg("--target")
        .arg(triple)
        .arg("-p")
        .arg("blockloom-runtime")
        .arg("--lib")
        .arg("--no-default-features")
        // Portable plugin modules run in wasmi, which needs no native code.
        .arg("--features")
        .arg(features)
        .args(["--", "-Cstrip=none"])
        .args(NATIVE_LINK_ARGS)
        .current_dir(&root);
    for (key, value) in &env {
        command.env(key, value);
    }
    let output = crate::build_control::output(&mut command)
        .map_err(|e| format!("Couldn't run cargo: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo couldn't cross-build the runtime for {triple}:\n{}",
            trim_cargo_output(&String::from_utf8_lossy(&output.stderr))
        ));
    }
    if so.is_file() {
        if let Ok(wanted) = runtime_stamp_wanted(config, triple, &linker, features) {
            let stamp = runtime_stamp_path(&so);
            let _ = std::fs::write(&stamp, wanted);
        }
        Ok(so)
    } else {
        Err(format!(
            "cargo reported success but {} never landed.",
            so.display()
        ))
    }
}

/// Keeps the failure out of a cargo stderr: progress lines (`Compiling`,
/// `Finished`, downloads) never explain a failure, so they go, and what is
/// left is capped to the tail where the error and its summary sit. Without
/// this the Build dialog shows hundreds of red progress lines.
fn trim_cargo_output(stderr: &str) -> String {
    let kept: Vec<&str> = stderr
        .lines()
        .filter(|line| {
            let progress = line.trim_start();
            ![
                "Compiling ",
                "Finished ",
                "Running ",
                "Downloading ",
                "Downloaded ",
                "Locking ",
                "Updating ",
                "Adding ",
                "Removing ",
                "Checking ",
                "Fresh ",
                "Dirty ",
            ]
            .iter()
            .any(|prefix| progress.starts_with(prefix))
        })
        .collect();
    const TAIL: usize = 40;
    let tail = if kept.len() > TAIL {
        &kept[kept.len() - TAIL..]
    } else {
        &kept[..]
    };
    let trimmed = tail.join("\n").trim().to_string();
    if trimmed.is_empty() {
        "cargo failed with no output.".to_string()
    } else {
        trimmed
    }
}

/// A prebuilt `.so` when the env names one, else a fresh cross-build.
pub fn runtime_so_for(triple: &str, multiplayer: bool) -> Result<PathBuf, String> {
    if let Some(so) = runtime_so_override(triple) {
        return Ok(so);
    }
    build_runtime_so(&load(), triple, multiplayer)
}

// ─── Install ───────────────────────────────────────────────────────────

/// What an `adb install` plus launch did: the started component and the
/// device it went to (empty when adb picked the only one).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct ApkInstall {
    pub component: String,
    pub device: String,
    #[serde(default)]
    pub started: String,
}

/// `adb install` plus `am start` on `device` (or the only device when
/// unset). Answers the launched component.
pub fn install_apk(
    apk: &Path,
    application_id: &str,
    device: Option<&str>,
) -> Result<ApkInstall, String> {
    let config = load();
    let adb = sdk_dir(&config).join("platform-tools").join(exe("adb"));
    if !adb.is_file() {
        return Err("No adb: install platform-tools in App Settings first.".to_string());
    }
    install_apk_with_adb(&adb, apk, application_id, device)
}

fn install_apk_with_adb(
    adb: &Path,
    apk: &Path,
    application_id: &str,
    device: Option<&str>,
) -> Result<ApkInstall, String> {
    crate::build_control::step("Installing APK on device")?;
    let mut install = crate::process::background_command(adb);
    if let Some(serial) = device {
        install.arg("-s").arg(serial);
    }
    let output = install
        .arg("install")
        .arg("-r")
        // Also cover APKs built elsewhere with a v4 sidecar.
        .arg("--no-incremental")
        .arg(apk)
        .adb_output(900)
        .map_err(|e| format!("Couldn't run {}: {e}", adb.display()))?;
    if !output.status.success() {
        return Err(format!(
            "adb install failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    launch_with_adb(adb, application_id, device)
}

fn launch_with_adb(
    adb: &Path,
    application_id: &str,
    device: Option<&str>,
) -> Result<ApkInstall, String> {
    validate_application_id(application_id)?;
    crate::build_control::step("Launching game on device")?;
    let started = device_log::before_launch(adb, device);
    let component = format!("{application_id}/android.app.NativeActivity");
    let mut start = crate::process::background_command(adb);
    if let Some(serial) = device {
        start.arg("-s").arg(serial);
    }
    let output = start
        .arg("shell")
        .arg("am")
        .arg("start")
        .arg("-W")
        .arg("-n")
        .arg(&component)
        .adb_output(90)
        .map_err(|e| format!("Couldn't run {}: {e}", adb.display()))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success()
        || [&stdout, &stderr].iter().any(|text| {
            text.lines()
                .any(|line| line.starts_with("Error:") || line.starts_with("Error type "))
        })
    {
        return Err(format!(
            "The APK installed but wouldn't start ({} {}): check the selected device and its log",
            stderr.trim(),
            stdout.trim()
        ));
    }
    Ok(ApkInstall {
        component,
        started,
        device: device.unwrap_or_default().to_string(),
    })
}

/// What one `adb logcat` dump kept: the matching lines plus whether any
/// reads as a native crash, which is what a smoke test fails on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct Logcat {
    pub lines: Vec<String>,
    pub panics: Vec<String>,
}

/// Manual one-shot dump for diagnosing a failed launch.
pub fn logcat(device: Option<&str>, needle: &str) -> Result<Logcat, String> {
    logcat_with_adb(&adb_path(), device, needle)
}

/// Read only new lines in this editor session without clearing the device log.
pub fn logcat_tail(device: Option<&str>, needle: &str) -> Result<Logcat, String> {
    device_log::tail(&adb_binary()?, device, needle)
}

fn adb_path() -> PathBuf {
    sdk_dir(&load()).join("platform-tools").join(exe("adb"))
}

/// The SDK's adb, or why there is none.
pub fn adb_binary() -> Result<PathBuf, String> {
    let adb = adb_path();
    if adb.is_file() {
        Ok(adb)
    } else {
        Err("No adb: install platform-tools in App Settings first.".to_string())
    }
}

/// The gRPC port `serial`'s emulator was started with, when this editor
/// started it. An emulator started anywhere else has none the editor knows.
pub fn emulator_grpc_port(serial: &str) -> Option<u16> {
    let avd = avd_name_with_adb(&adb_binary().ok()?, serial)?;
    std::fs::read_to_string(tuning::grpc_path(&project::data_dir(), &avd))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn logcat_with_adb(adb: &Path, device: Option<&str>, needle: &str) -> Result<Logcat, String> {
    if !adb.is_file() {
        return Err("No adb: install platform-tools in App Settings first.".to_string());
    }
    let mut dump = crate::process::background_command(adb);
    if let Some(serial) = device {
        dump.arg("-s").arg(serial);
    }
    let output = dump
        .arg("logcat")
        .arg("-d")
        .adb_output(20)
        .map_err(|e| format!("Couldn't run {}: {e}", adb.display()))?;
    if !output.status.success() {
        return Err(format!(
            "adb logcat failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let needle = needle.to_lowercase();
    let mut lines = Vec::new();
    let mut panics = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        collect_log_line(logcat_message(line), &needle, &mut lines, &mut panics);
    }
    Ok(Logcat { lines, panics })
}

fn collect_log_line(line: &str, needle: &str, lines: &mut Vec<String>, panics: &mut Vec<String>) {
    let lower = line.to_lowercase();
    if line
        .split_once(':')
        .is_some_and(|(tag, _)| tag.trim() == "RustPanic")
        || [
            "panicked",
            "blockloom: panic:",
            "fatal exception",
            "fatal:",
            "fatal signal",
            "abort message",
        ]
        .iter()
        .any(|s| lower.contains(s))
    {
        panics.push(line.to_owned());
    }
    if !needle.is_empty() && lower.contains(needle) {
        lines.push(line.to_owned());
    }
}

/// Strips the `adb logcat` threadtime prefix (`09-28 22:12:31.290 19629
/// 19629 D `), leaving `tag: message`. Anything not shaped like a stamp
/// passes through untouched, so other formats never lose text.
fn logcat_message(line: &str) -> &str {
    let mut rest = line;
    for _ in 0..5 {
        rest = match rest.find(char::is_whitespace) {
            Some(index) => rest[index..].trim_start(),
            None => return line,
        };
    }
    if rest.is_empty() {
        return line;
    }
    let head = &line[..line.len() - rest.len()];
    let mut fields = head.split_whitespace();
    let stamped = match (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) {
        (Some(date), Some(time), Some(pid), Some(tid), Some(prio)) => {
            date.len() == 5
                && date.as_bytes()[2] == b'-'
                && time.contains(':')
                && pid.bytes().all(|b| b.is_ascii_digit())
                && tid.bytes().all(|b| b.is_ascii_digit())
                && prio.len() == 1
        }
        _ => false,
    };
    if stamped { rest } else { line }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_ids_sanitize_and_validate() {
        assert_eq!(
            sanitize_application_id("Pond Game"),
            "com.blockloom.game.pond_game"
        );
        assert_eq!(
            sanitize_application_id("Slime 3000!"),
            "com.blockloom.game.slime_3000_"
        );
        assert_eq!(sanitize_application_id("!!!"), "com.blockloom.game.g");
        assert!(validate_application_id("com.blockloom.game.pond_game").is_ok());
        assert!(validate_application_id("single").is_err());
        assert!(validate_application_id("com.9lives.game").is_err());
        assert!(validate_application_id("com.block loom.game").is_err());
    }

    #[test]
    fn config_round_trips_through_a_file() {
        let path =
            std::env::temp_dir().join(format!("blockloom-android-{}.json", std::process::id()));
        let config = AppConfig {
            sdk_path: Some(PathBuf::from("/opt/android-sdk")),
            ndk_path: None,
            licenses_accepted: true,
        };
        save_to(&config, &path).unwrap();
        assert_eq!(load_from(&path), config);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn android_triples_know_themselves_and_their_abis() {
        assert!(is_android(ARM64_TRIPLE));
        assert!(is_android(EMULATOR_TRIPLE));
        assert!(!is_android("x86_64-unknown-linux-gnu"));
        assert_eq!(abi(ARM64_TRIPLE), Some("arm64-v8a"));
        assert_eq!(abi(EMULATOR_TRIPLE), Some("x86_64"));
        assert_eq!(abi("wasm32-unknown-unknown"), None);
    }

    #[test]
    #[cfg(unix)]
    fn each_android_triple_links_through_its_own_wrapper() {
        let root = temp_root("linkers");
        let bin = root
            .join("toolchains/llvm/prebuilt")
            .join(host_tag())
            .join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        stub_tool(
            &bin,
            &format!("{ARM64_TRIPLE}{MIN_SDK}-clang"),
            "#!/bin/sh\n",
        );
        stub_tool(
            &bin,
            &format!("{EMULATOR_TRIPLE}{MIN_SDK}-clang"),
            "#!/bin/sh\n",
        );
        let config = AppConfig {
            ndk_path: Some(root.clone()),
            ..AppConfig::default()
        };
        // Each triple takes its own wrapper: an arm64 wrapper cannot link
        // x86_64 objects, which is what broke the emulator row's build.
        let (_, arm64) = cargo_linker_env(&config, ARM64_TRIPLE).unwrap();
        assert!(arm64.to_string_lossy().contains(ARM64_TRIPLE), "{arm64:?}");
        let (_, emulator) = cargo_linker_env(&config, EMULATOR_TRIPLE).unwrap();
        assert!(
            emulator.to_string_lossy().contains(EMULATOR_TRIPLE),
            "{emulator:?}"
        );
        // An incomplete NDK must not silently pick the other ABI.
        std::fs::remove_file(bin.join(format!("{EMULATOR_TRIPLE}{MIN_SDK}-clang"))).unwrap();
        assert!(cargo_linker_env(&config, EMULATOR_TRIPLE).is_none());
        let row = ToolStatus {
            ok: true,
            detail: String::new(),
        };
        let (ready, note) = readiness(&config, EMULATOR_TRIPLE, &row, &row, &row, &row);
        assert!(!ready && note.contains(EMULATOR_TRIPLE), "{note}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn linker_env_spelling_matches_cargo() {
        let config = AppConfig {
            sdk_path: Some(PathBuf::from("/nonexistent-sdk")),
            ..AppConfig::default()
        };
        // No NDK there, so nothing to merge; the shape is checked below.
        assert!(cargo_linker_env(&config, ARM64_TRIPLE).is_none());
        let var = format!(
            "CARGO_TARGET_{}_LINKER",
            ARM64_TRIPLE.to_uppercase().replace('-', "_")
        );
        assert_eq!(var, "CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER");
    }

    #[test]
    fn empty_config_is_never_ready() {
        let ready = status_for(&AppConfig::default());
        assert!(!ready.ready_arm64);
        assert!(!ready.ready_emulator);
        assert!(!ready.note_arm64.is_empty());
    }

    #[test]
    fn android_settings_default_to_name_and_one() {
        let settings = AndroidSettings::default();
        assert_eq!(
            settings.application_id_for("Pond Game").unwrap(),
            "com.blockloom.game.pond_game"
        );
        assert_eq!(settings.version_code_or_default(), 1);
        assert_eq!(settings.version_name_or_default(), "1.0.0");

        let explicit = AndroidSettings {
            application_id: "com.example.pond".to_string(),
            version_code: 7,
            version_name: "2.1".to_string(),
            ..AndroidSettings::default()
        };
        assert_eq!(
            explicit.application_id_for("Pond Game").unwrap(),
            "com.example.pond"
        );
        assert_eq!(explicit.version_code_or_default(), 7);
        assert_eq!(explicit.version_name_or_default(), "2.1");

        let bad = AndroidSettings {
            application_id: "not an id".to_string(),
            ..AndroidSettings::default()
        };
        assert!(bad.application_id_for("Pond Game").is_err());
        let zero = AndroidSettings {
            version_code: 0,
            version_name: "  ".to_string(),
            ..AndroidSettings::default()
        };
        assert_eq!(zero.version_code_or_default(), 1);
        assert_eq!(zero.version_name_or_default(), "1.0.0");
    }

    #[test]
    fn the_manifest_names_the_app_and_pins_the_sdks() {
        let settings = AndroidSettings {
            application_id: String::new(),
            version_code: 3,
            version_name: "1.2.3".to_string(),
            ..AndroidSettings::default()
        };
        let manifest = render_manifest(&settings, "Pond & Pebbles").unwrap();
        assert!(
            manifest.contains("package=\"com.blockloom.game.pond___pebbles\""),
            "{manifest}"
        );
        assert!(manifest.contains("android:versionCode=\"3\""), "{manifest}");
        assert!(
            manifest.contains("android:versionName=\"1.2.3\""),
            "{manifest}"
        );
        assert!(
            manifest.contains("android:label=\"Pond &amp; Pebbles\""),
            "{manifest}"
        );
        assert!(
            manifest.contains("android:minSdkVersion=\"29\""),
            "{manifest}"
        );
        assert!(
            manifest.contains("android:targetSdkVersion=\"36\""),
            "{manifest}"
        );
        assert!(
            manifest.contains("android.app.NativeActivity"),
            "{manifest}"
        );
        assert!(manifest.contains("android:exported=\"true\""), "{manifest}");
        // No classes.dex ships in v1, so the manifest must say the APK has
        // no dex code of its own: without this the installer rejects it as
        // codeless (INSTALL_FAILED_INVALID_APK, "code is missing").
        assert!(manifest.contains("android:hasCode=\"false\""), "{manifest}");
        assert!(manifest.contains("android:enableOnBackInvokedCallback=\"false\""));
        assert!(
            manifest.contains(&format!("android:value=\"{LIB_NAME}\"")),
            "{manifest}"
        );
        assert!(!manifest.contains("INTERNET"), "{manifest}");
        assert!(!manifest.contains("uses-permission"), "{manifest}");
        let online = game_manifest(&settings, "Game", true).unwrap();
        assert_eq!(online.matches("uses-permission").count(), 1);
        assert!(online.contains("android.permission.INTERNET"));
        for token in ["__APPLICATION_ID__", "__APP_LABEL__", "__LIB_NAME__"] {
            assert!(!manifest.contains(token), "{manifest}");
        }
    }

    #[test]
    fn a_loader_that_isnt_khronoss_is_refused() {
        let dir = temp_root("loader");
        let to = dir.join("arm64-v8a/libopenxr_loader.so");
        let error = unpack_openxr_loader(b"not it", "arm64-v8a", &to).unwrap_err();
        assert!(error.contains("SHA-256"), "{error}");
        assert!(!to.exists());
    }

    #[test]
    #[ignore = "downloads the loader from Maven Central"]
    fn khronoss_loader_unpacks_for_a_headset() {
        let bytes = {
            let part = temp_root("loader-download").join("loader.aar");
            std::fs::create_dir_all(part.parent().unwrap()).unwrap();
            download(OPENXR_LOADER_URL, &part).unwrap();
            std::fs::read(part).unwrap()
        };
        for triple in [ARM64_TRIPLE, EMULATOR_TRIPLE] {
            let to = temp_root("loader-out").join(triple).join(OPENXR_LOADER);
            unpack_openxr_loader(&bytes, abi(triple).unwrap(), &to).unwrap();
            assert_eq!(&std::fs::read(to).unwrap()[..4], b"\x7fELF");
        }
    }

    #[test]
    fn room_permissions_need_an_explicit_headset_opt_in() {
        for headset in [true, false] {
            for room_surfaces in [true, false] {
                let settings = AndroidSettings {
                    headset,
                    room_surfaces,
                    ..Default::default()
                };
                let manifest = render_manifest(&settings, "Pond").unwrap();
                for permission in ["USE_SCENE", "USE_ANCHOR_API"] {
                    assert_eq!(manifest.contains(permission), headset && room_surfaces);
                }
                assert!(!manifest.contains("android.permission.CAMERA"));
            }
        }
    }

    #[test]
    fn xr_bundles_require_the_google_runtime_and_never_inherit_quest_permissions() {
        let mut settings = AndroidSettings {
            headset: true,
            orientation: Orientation::Portrait,
            ..Default::default()
        };
        for multiplayer in [false, true] {
            let xml = export_manifest(&settings, "Pond", multiplayer, true).unwrap();
            for required in [
                "android.software.xr.api.openxr",
                "android.hardware.xr.input.controller",
                "libopenxr.google.so",
                "XR_ACTIVITY_START_MODE_FULL_SPACE_UNMANAGED",
                "XR_BOUNDARY_TYPE_LARGE",
                "org.khronos.openxr.intent.category.IMMERSIVE_HMD",
                "org.khronos.openxr.permission.OPENXR_SYSTEM",
                "android:screenOrientation=\"landscape\"",
                "android:targetSdkVersion=\"36\"",
            ] {
                assert!(xml.contains(required), "{required}");
            }
            for unwanted in [
                "__",
                "oculus",
                "horizonos",
                "HAND_TRACKING",
                "USE_SCENE",
                "userPortrait",
            ] {
                assert!(!xml.contains(unwanted), "{unwanted}");
            }
            assert_eq!(xml.contains("android.permission.INTERNET"), multiplayer);
            let phone =
                export_manifest(&AndroidSettings::default(), "Pond", multiplayer, true).unwrap();
            assert!(!phone.contains("openxr"));
        }
        settings.room_surfaces = true;
        assert!(export_manifest(&settings, "Pond", false, true).is_err());
    }

    #[test]
    fn a_headsets_manifest_opens_in_vr() {
        let settings = AndroidSettings {
            headset: true,
            ..AndroidSettings::default()
        };
        let manifest = render_manifest(&settings, "Pond").unwrap();
        for row in [
            "com.oculus.intent.category.VR",
            "org.khronos.openxr.intent.category.IMMERSIVE_HMD",
            "com.oculus.supportedDevices",
            "horizonos.permission.HAND_TRACKING",
            "com.oculus.permission.HAND_TRACKING",
            "org.khronos.openxr.system_runtime_broker",
            "android:targetSdkVersion=\"34\"",
            "android:screenOrientation=\"landscape\"",
        ] {
            assert!(manifest.contains(row), "{row} in {manifest}");
        }
        assert!(!manifest.contains("__"), "{manifest}");
        assert_eq!(manifest.matches("android:screenOrientation=").count(), 1);
        assert!(!manifest.contains("android.permission.INTERNET"));
        let network = game_manifest(&settings, "Pond", true).unwrap();
        assert!(network.contains("android.permission.INTERNET"));
        assert!(!network.contains("USE_SCENE"));
        let phone = render_manifest(&AndroidSettings::default(), "Pond").unwrap();
        assert!(
            !phone.contains("oculus") && !phone.contains("horizonos") && !phone.contains("openxr")
        );
    }

    #[test]
    fn a_bad_application_id_stops_the_manifest() {
        let settings = AndroidSettings {
            application_id: "no good".to_string(),
            ..AndroidSettings::default()
        };
        assert!(render_manifest(&settings, "Pond").is_err());
    }

    #[test]
    fn old_games_rotate_normally_and_display_preferences_reach_the_manifest() {
        let mut settings: AndroidSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings, AndroidSettings::default());
        assert!(!settings.keep_screen_on);
        assert!(settings.allow_backup);
        let xml = render_manifest(&settings, "Game").unwrap();
        assert!(xml.contains(r#"android:screenOrientation="unspecified""#));
        assert!(xml.contains(r#"android:configChanges="allKnown""#));
        assert!(xml.contains(r#"android:allowBackup="true""#));
        settings.keep_screen_on = true;
        settings.allow_backup = false;
        for (orientation, name) in [
            (Orientation::Landscape, "userLandscape"),
            (Orientation::Portrait, "userPortrait"),
        ] {
            settings.orientation = orientation;
            let xml = render_manifest(&settings, "Game").unwrap();
            assert!(xml.contains(&format!(r#"android:screenOrientation="{name}""#)));
            assert!(xml.contains(r#"android:allowBackup="false""#));
            assert!(!xml.contains("WAKE_LOCK"));
        }
    }

    #[test]
    fn android_network_access_is_opt_in() {
        let settings = AndroidSettings::default();
        for multiplayer in [false, true] {
            let manifest = game_manifest(&settings, "Pond Game", multiplayer).unwrap();
            assert_eq!(
                manifest.contains("android.permission.INTERNET"),
                multiplayer
            );
            assert_eq!(
                manifest.matches("<uses-permission").count(),
                usize::from(multiplayer)
            );
            assert!(manifest.contains("android:targetSdkVersion=\"36\""));
            assert!(!manifest.contains("__NETWORK__"));
        }
    }

    #[test]
    fn launcher_icons_cover_every_density() {
        let root = temp_root("icons");
        let icons = launcher_icons(&root, "").unwrap();
        assert_eq!(icons.len(), LAUNCHER_DENSITIES.len());
        for ((folder, size), (got_folder, png)) in LAUNCHER_DENSITIES.iter().zip(&icons) {
            assert_eq!(got_folder, folder);
            let image = image::load_from_memory(png).unwrap();
            assert_eq!(image.width(), *size, "{folder}");
            assert_eq!(image.height(), *size, "{folder}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn build_tools_count_only_with_their_assembler() {
        let root = temp_root("tools-present");
        let sdk = root.join("sdk");
        // A stopped download leaves the version dir behind with nothing in it.
        std::fs::create_dir_all(sdk.join("build-tools").join(BUILD_TOOLS)).unwrap();
        assert!(!package_present(&sdk, "build-tools;36.0.0"));
        std::fs::write(
            sdk.join("build-tools").join(BUILD_TOOLS).join(exe("aapt2")),
            b"fake",
        )
        .unwrap();
        assert!(package_present(&sdk, "build-tools;36.0.0"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tool_paths_resolve_off_the_sdk_row() {
        let root = temp_root("tool-paths");
        let sdk = root.join("sdk");
        let bin = sdk.join("build-tools").join(BUILD_TOOLS);
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(sdk.join("platforms").join(PLATFORM)).unwrap();
        let config = AppConfig {
            sdk_path: Some(sdk.clone()),
            ndk_path: None,
            licenses_accepted: false,
        };
        assert!(apk_tools_for(&config).is_err());
        for tool in ["aapt2", "zipalign", "apksigner"] {
            std::fs::write(bin.join(exe(tool)), b"fake").unwrap();
        }
        // android.jar still missing.
        assert!(apk_tools_for(&config).is_err());
        std::fs::write(
            sdk.join("platforms").join(PLATFORM).join("android.jar"),
            b"fake",
        )
        .unwrap();
        let tools = apk_tools_for(&config).unwrap();
        assert_eq!(tools.aapt2, bin.join(exe("aapt2")));
        assert_eq!(tools.android_jar, android_jar(&config).unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tool_args_spell_the_manual_assembly() {
        let root = temp_root("tool-args");
        let tools = ApkTools {
            aapt2: PathBuf::from("/sdk/aapt2"),
            zipalign: PathBuf::from("/sdk/zipalign"),
            apksigner: PathBuf::from("/sdk/apksigner"),
            android_jar: PathBuf::from("/sdk/android.jar"),
            strip: None,
        };
        let res = root.join("res");
        let compiled = root.join("compiled.zip");
        assert_eq!(
            aapt2_compile_args(&res, &compiled),
            vec![
                "compile",
                "--dir",
                &res.to_string_lossy(),
                "-o",
                &compiled.to_string_lossy()
            ]
        );
        let link = aapt2_link_args(
            &tools,
            &root.join("AndroidManifest.xml"),
            &compiled,
            &root.join("unaligned.apk"),
        );
        assert_eq!(link[0], "link");
        assert!(!link.contains(&"-A".to_string()));
        assert!(link.contains(&"/sdk/android.jar".to_string()));
        let align = zipalign_args(&root.join("in.apk"), &root.join("out.apk"));
        assert_eq!(align[0..4], ["-f", "-P", "16", "4"]);
        let signing = Signing {
            keystore: root.join("debug.keystore"),
            alias: Some("blockloom-debug".to_string()),
            store_pass: DEBUG_KEYSTORE_PASSWORD.to_string(),
            key_pass: DEBUG_KEYSTORE_PASSWORD.to_string(),
            release: false,
        };
        let sign = apksigner_args(&signing, &root.join("in.apk"), &root.join("out.apk"));
        assert_eq!(sign[0], "sign");
        assert!(
            sign.windows(2)
                .any(|args| args == ["--v4-signing-enabled", "false"])
        );
        assert!(sign.contains(&format!("env:{STORE_PASS_ENV}")), "{sign:?}");
        assert!(sign.contains(&"blockloom-debug".to_string()), "{sign:?}");
        // A key with its own password signs under an extra flag.
        let separate = Signing {
            key_pass: "key-secret".to_string(),
            release: true,
            ..signing
        };
        let separate = apksigner_args(&separate, &root.join("in.apk"), &root.join("out.apk"));
        assert!(separate.contains(&"--key-pass".to_string()), "{separate:?}");
        assert!(
            separate.contains(&format!("env:{KEY_PASS_ENV}"))
                && !separate.join(" ").contains("key-secret"),
            "{separate:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn native_libs_land_compressed_under_lib() {
        let root = temp_root("inject");
        let apk = root.join("base.apk");
        {
            let file = std::fs::File::create(&apk).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            writer
                .start_file(
                    "AndroidManifest.xml",
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
            use std::io::Write;
            writer.write_all(b"<manifest/>").unwrap();
            writer.finish().unwrap();
        }
        let runtime = root.join("libblockloom_runtime.so");
        std::fs::write(&runtime, vec![0x7fu8; 100]).unwrap();
        let script = root.join("libplayer.so");
        std::fs::write(&script, b"script").unwrap();
        inject_native_libs(
            &apk,
            &[
                ("arm64-v8a".to_string(), runtime),
                ("arm64-v8a".to_string(), script),
            ],
        )
        .unwrap();
        let file = std::fs::File::open(&apk).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        // File names kept whole: NativeActivity loads `lib<name>.so` for
        // `android.app.lib_name` `<name>`, so the prefix has to survive.
        for name in [
            "lib/arm64-v8a/libblockloom_runtime.so",
            "lib/arm64-v8a/libplayer.so",
        ] {
            let entry = archive.by_name(name).unwrap();
            assert_eq!(
                entry.compression(),
                zip::CompressionMethod::Deflated,
                "{name}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn the_install_goes_through_adb_then_am_start() {
        let root = temp_root("install");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = root.join("calls.log");
        let adb = stub_tool(
            &bin,
            "adb",
            &format!(
                "#!/bin/sh\nlog=\"{}\"\nfor a in \"$@\"; do printf '%s ' \"$a\" >> \"$log\"; done\nprintf '\\n' >> \"$log\"\n",
                log.display()
            ),
        );
        let apk = root.join("pond.apk");
        std::fs::write(&apk, b"fake-apk").unwrap();
        let installed =
            install_apk_with_adb(&adb, &apk, "com.blockloom.game.pond", Some("emulator-5554"))
                .unwrap();
        assert_eq!(
            installed.component,
            "com.blockloom.game.pond/android.app.NativeActivity"
        );
        assert_eq!(installed.device, "emulator-5554");
        let calls = std::fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = calls.lines().collect();
        assert!(
            lines[0].contains("-s emulator-5554 install -r --no-incremental"),
            "{calls}"
        );
        assert!(lines[0].contains("pond.apk"), "{calls}");
        assert!(
            lines[2].contains(
                "shell am start -W -n com.blockloom.game.pond/android.app.NativeActivity"
            ),
            "{calls}"
        );
        assert_eq!(lines.len(), 3, "{calls}");
        assert!(lines[1].contains("shell date +%s.%N"), "{calls}");
        let broken = stub_tool(
            &bin,
            "adb-broken",
            "#!/bin/sh\nprintf 'Error type 3\\nError: Activity class does not exist\\n' >&2\n",
        );
        let error = launch_with_adb(&broken, "com.blockloom.game.pond", None).unwrap_err();
        assert!(error.contains("Activity class does not exist"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn an_unresponsive_adb_probe_has_a_deadline_and_a_recovery_message() {
        let mut command = crate::process::background_command("sh");
        let started = std::time::Instant::now();
        let error = command.args(["-c", "sleep 20"]).adb_output(1).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(error.to_string().contains("restart the emulator"));
        assert!(started.elapsed().as_secs() < 6);
    }

    #[test]
    #[cfg(unix)]
    fn logcat_keeps_markers_and_calls_out_panics() {
        let root = temp_root("logcat");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let adb = stub_tool(
            &bin,
            "adb",
            "#!/bin/sh\necho '01-01 00:00:01.000  123  123 I blockloom: run started'\necho '01-01 00:00:02.000  123  123 I blockloom: actors {\"a\":[1,2]}'\necho '01-01 00:00:03.000  123  123 E AndroidRuntime: FATAL EXCEPTION: main'\necho '01-01 00:00:04.000  123  123 I SomeTag: unrelated line'\necho '01-01 00:00:05.000  123  123 D nativeloader: Load /data/app/com.blockloom.game.pond/lib.so ok'\necho '01-01 00:00:06.000  123  123 F DEBUG   : Fatal signal 11 (SIGSEGV), code 1 (SEGV_MAPERR)'\necho '01-01 00:00:07.000  123  123 F DEBUG   : Abort message: panicked at logic'\n",
        );
        // The stub ignores its argv and prints a fixed dump: what matters is
        // the filtering, not the adb invocation (covered by the install test).
        // The needle needs its colon: the package path alone must not match.
        let dumped = logcat_with_adb(&adb, None, "blockloom:").unwrap();
        assert_eq!(
            dumped.lines,
            vec![
                "blockloom: run started".to_string(),
                "blockloom: actors {\"a\":[1,2]}".to_string(),
            ],
            "{dumped:?}"
        );
        assert_eq!(dumped.panics.len(), 3, "{dumped:?}");
        assert!(dumped.panics[0].contains("FATAL EXCEPTION"), "{dumped:?}");
        // A native crash is debuggerd lines, not exceptions: without these
        // the tail, the smoke test and the Devices log all miss it.
        assert!(dumped.panics[1].contains("Fatal signal"), "{dumped:?}");
        assert!(dumped.panics[2].contains("Abort message"), "{dumped:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn logcat_strips_only_threadtime_stamps() {
        assert_eq!(
            logcat_message("09-28 22:12:31.290 19629 19629 D nativeloader: ok"),
            "nativeloader: ok"
        );
        assert_eq!(
            logcat_message("blockloom: run started"),
            "blockloom: run started"
        );
        assert_eq!(logcat_message(""), "");
        assert_eq!(logcat_message("   "), "   ");
    }

    #[test]
    #[cfg(unix)]
    fn avd_names_list_one_per_line() {
        let root = temp_root("avds");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let emulator = stub_tool(
            &bin,
            "emulator",
            "#!/bin/sh\necho 'blockloom'\necho ''\necho '  pond  '\n",
        );
        assert_eq!(
            list_avds_with(&emulator).unwrap(),
            vec!["blockloom".to_string(), "pond".to_string()]
        );
        // A missing binary names the install flow, not a crash.
        let missing = bin.join("no-emulator");
        assert!(list_avds_with(&missing).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn deployment_prefers_the_native_abi_and_checks_api_level() {
        let mut device: Device =
            serde_json::from_str(r#"{"serial":"emulator-1","state":"device","emulator":true}"#)
                .unwrap();
        device.read_properties("arm64-v8a,x86_64\r\n36\r\n16384\r\n");
        assert_eq!(device.build_target(), Ok(ARM64_TRIPLE));
        assert_eq!(device.build_detail(), "Android arm64, API 36, 16 KB pages");
        device.read_properties("x86_64,arm64-v8a\n35\n4096");
        assert_eq!(device.build_target(), Ok(EMULATOR_TRIPLE));
        device.read_properties("armeabi-v7a\n30\n4096");
        assert!(device.build_target().is_err());
        device.read_properties("arm64-v8a\n28\n4096");
        assert!(device.build_target().is_err());
    }

    #[test]
    fn fresh_avds_are_sized_like_phones() {
        let root = temp_root("avd-size");
        let config = root
            .join(".android")
            .join("avd")
            .join("blockloom.avd")
            .join("config.ini");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, "hw.lcd.width=320\nhw.cpu.arch=x86_64\n").unwrap();
        let avds = root.join(".android/avd");
        size_avd(&avds, "blockloom");
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(text.contains("hw.lcd.width=1080"), "{text}");
        assert!(text.contains("hw.lcd.height=2400"), "{text}");
        assert!(text.contains("hw.lcd.density=420"), "{text}");
        assert!(text.contains("hw.cpu.arch=x86_64"), "{text}");
        // A missing AVD is not an error: there is nothing to size.
        size_avd(&avds, "nobody-here");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn creating_an_avd_refuses_taken_and_bad_names() {
        let root = temp_root("avd-create");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = root.join("calls.log");
        let emulator = stub_tool(&bin, "emulator", "#!/bin/sh\necho 'blockloom'\n");
        let manager = stub_tool(
            &bin,
            "avdmanager",
            &format!(
                "#!/bin/sh\nlog=\"{}\"\nfor a in \"$@\"; do printf '%s ' \"$a\" >> \"$log\"; done\nprintf '\\n' >> \"$log\"\nread answer\nprintf 'answer=%s\\n' \"$answer\" >> \"$log\"\n",
                log.display()
            ),
        );
        // Taken names point at Start; bad names at the naming rule.
        for invalid in ["blockloom", "pond game", ".", "..", "-force", "folder/avd"] {
            assert!(
                create_avd_with(&emulator, &manager, EMULATOR_IMAGE, true, Some(invalid)).is_err()
            );
        }
        assert!(create_avd_with(&emulator, &manager, EMULATOR_IMAGE, false, Some("pond")).is_err());
        let error = create_avd_with(&emulator, &manager, PAGE_IMAGE, false, None).unwrap_err();
        assert!(error.contains("16 KB"));
        assert!(!log.exists());
        // The stub logs the exact request but leaves the AVD list unchanged.
        assert!(create_avd_with(&emulator, &manager, PAGE_IMAGE, true, None).is_err());
        let args = std::fs::read_to_string(&log).unwrap();
        assert!(args.contains(&format!("-n blockloom-16k -k {}", host_image(PAGE_IMAGE))));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn emulator_boots_take_the_avd_without_the_boot_animation() {
        assert_eq!(
            emulator_spawn_args("blockloom"),
            vec![
                "-avd".to_string(),
                "blockloom".to_string(),
                "-no-boot-anim".to_string()
            ]
        );
    }

    #[test]
    fn embedded_boots_hide_the_host_window() {
        assert_eq!(
            emulator_spawn_args_with("blockloom", true),
            vec![
                "-avd".to_string(),
                "blockloom".to_string(),
                "-no-window".to_string(),
                "-no-boot-anim".to_string()
            ]
        );
        assert_eq!(
            emulator_spawn_args_with("blockloom", false),
            emulator_spawn_args("blockloom")
        );
    }

    #[test]
    fn wm_size_reads_physical_and_override_lines() {
        assert_eq!(
            parse_wm_size("Physical size: 1080x2400\n"),
            Some((1080, 2400))
        );
        assert_eq!(
            parse_wm_size("Physical size: 1080x2400\nOverride size: 720x1600\n"),
            Some((1080, 2400))
        );
        assert_eq!(parse_wm_size("nope\n"), None);
    }

    #[test]
    fn mirror_points_clamp_to_the_screen() {
        assert_eq!(mirror_point(0.5, 0.5, 1080, 2400), (540, 1200));
        assert_eq!(mirror_point(-1.0, 2.0, 1080, 2400), (0, 2400));
        assert_eq!(mirror_point(1.0, 1.0, 1080, 2400), (1080, 2400));
    }

    #[test]
    fn mirror_keys_refuse_unknown_names() {
        assert!(mirror_key(Some("emulator-5554"), "eject").is_err());
    }

    #[test]
    fn screenshots_decode_raw_and_crlf_mangled() {
        use image::GenericImageView;
        // A real encoder's bytes, CRs and all: blanket CR-stripping breaks
        // the PNG signature, which is what every mirror showed.
        let shot = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([9, 13, 10, 255]),
        ));
        let mut raw = Vec::new();
        shot.write_to(&mut std::io::Cursor::new(&mut raw), image::ImageFormat::Png)
            .unwrap();
        assert!(raw.contains(&b'\r'));
        assert_eq!(decode_screenshot(&raw).unwrap().dimensions(), (2, 2));
        // A host that mangles LF into CRLF: raw fails, normalized decodes.
        let mut mangled = Vec::with_capacity(raw.len());
        for byte in &raw {
            if *byte == b'\n' {
                mangled.push(b'\r');
            }
            mangled.push(*byte);
        }
        assert!(image::load_from_memory(&mangled).is_err());
        assert_eq!(decode_screenshot(&mangled).unwrap().dimensions(), (2, 2));
        assert!(decode_screenshot(b"not a screenshot").is_err());
    }

    #[test]
    fn cargo_failures_keep_the_error_not_the_progress() {
        let stderr = "   Compiling cfg-if v1.0.5\n   Compiling log v0.4.34\nerror: linker `x86_64-linux-android29-clang` not found\n  |\n  = note: No such file\nerror: could not compile `blockloom-runtime` due to 1 previous error\n";
        let trimmed = trim_cargo_output(stderr);
        assert!(!trimmed.contains("Compiling"), "{trimmed}");
        assert!(trimmed.contains("linker"), "{trimmed}");
        assert!(trimmed.contains("could not compile"), "{trimmed}");
        // A wall of progress with no error still answers something.
        let progress = (0..100)
            .map(|n| format!("   Compiling crate{n} v0.1.0"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!trim_cargo_output(&progress).contains("Compiling"));
        // Long errors cap to the tail where the summary sits.
        let long = (0..100)
            .map(|n| format!("error: problem {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let tail = trim_cargo_output(&long);
        assert!(tail.lines().count() <= 40, "{}", tail.lines().count());
        assert!(tail.contains("problem 99"), "{tail}");
    }

    #[test]
    fn sdkmanager_logs_lose_progress_and_fold_warnings() {
        let raw = "Warning: IO exception while downloading manifest\r\nWarning: IO exception while downloading manifest\nWarning: Still waiting for package manifests to be fetched remotely.\nLoading local repository...\n[=========             ] 25% Loading local repository...\n[=========             ] 25% Fetch remote repository...\n\x1b[32m[=========             ] 26% Fetch remote repository...\x1b[0m\nWarning: Failed to find package 'system-images;android-35;google_apis;x86_64'\n";
        let cleaned = sanitize_sdkmanager_output(raw);
        assert!(!cleaned.contains('%'), "{cleaned}");
        assert!(!cleaned.contains("Loading local repository"), "{cleaned}");
        assert!(!cleaned.contains("\x1b"), "{cleaned}");
        assert!(cleaned.contains("could not be fetched"), "{cleaned}");
        assert!(cleaned.contains("repeated 2x"), "{cleaned}");
        assert!(
            cleaned
                .contains("Failed to find package 'system-images;android-35;google_apis;x86_64'"),
            "{cleaned}"
        );
        // The error tail keeps the failure, not the progress.
        let tail = sdkmanager_error_tail(raw);
        assert!(tail.contains("Failed to find package"), "{tail}");
        assert!(!tail.contains('%'), "{tail}");
        // Pure progress with no error still answers something short.
        let progress = (0..50)
            .map(|n| format!("[=========] {}% Fetch remote repository...", n))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(sanitize_sdkmanager_output(&progress).is_empty());
        assert!(sdkmanager_error_tail(&progress).is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn boot_state_reads_sys_boot_completed() {
        let root = temp_root("boot");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        // A sibling test forking while a stub is being written can make its
        // first exec fail with ETXTBSY, so give the expected answer a few tries.
        let settles = |adb: &Path, want: bool| {
            (0..50).any(|_| {
                let got = booted_with_adb(adb, "emulator-5554");
                if got != want {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                got == want
            })
        };
        let booted = stub_tool(&bin, "adb-on", "#!/bin/sh\necho '1'\n");
        assert!(settles(&booted, true));
        let booting = stub_tool(&bin, "adb-off", "#!/bin/sh\necho '0'\n");
        assert!(settles(&booting, false));
        // `emu avd name` answers the name above the trailing OK.
        let named = stub_tool(&bin, "adb-name", "#!/bin/sh\necho 'blockloom'\necho 'OK'\n");
        let name = (0..50).find_map(|_| {
            let name = avd_name_with_adb(&named, "emulator-5554");
            if name.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            name
        });
        assert_eq!(name.as_deref(), Some("blockloom"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn stopping_a_physical_serial_is_refused_before_adb() {
        // The guard runs before any adb lookup, so no adb binary is needed.
        let error = stop_emulator(Some("ABCDEF1234")).unwrap_err();
        assert!(error.contains("not an emulator"), "{error}");
    }

    #[test]
    fn emulator_and_image_probe_off_directory_shape() {
        let root = temp_root("emu-present");
        assert!(!package_present(&root, "emulator"));
        assert!(!package_present(&root, EMULATOR_IMAGE));
        std::fs::create_dir_all(root.join("emulator")).unwrap();
        std::fs::write(root.join("emulator").join(exe("emulator")), b"fake").unwrap();
        let mut image = root.join("system-images");
        for part in ["android-35", "google_apis", "x86_64"] {
            image.push(part);
        }
        std::fs::create_dir_all(&image).unwrap();
        // Skeletons probe absent until the payload files land: an
        // interrupted download leaves the dirs behind with nothing in them.
        assert!(package_present(&root, "emulator"));
        assert!(!package_present(&root, EMULATOR_IMAGE));
        std::fs::write(image.join("package.xml"), b"fake").unwrap();
        std::fs::write(image.join("system.img"), b"fake").unwrap();
        assert!(package_present(&root, EMULATOR_IMAGE));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn emulator_status_names_what_is_missing() {
        let root = temp_root("emu-status");
        let config = AppConfig {
            sdk_path: Some(root.clone()),
            ndk_path: None,
            licenses_accepted: false,
        };
        // Neither binary nor image: the install flow is the fix.
        let status = emulator_status_for(&config);
        assert!(!status.available);
        assert!(status.avds.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn tail_never_clears_the_device_buffer() {
        let root = temp_root("logcat-tail");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = root.join("calls.log");
        let adb = stub_tool(
            &bin,
            "adb",
            &format!(
                "#!/bin/sh\nlog=\"{}\"\nfor a in \"$@\"; do printf '%s ' \"$a\" >> \"$log\"; done\nprintf '\\n' >> \"$log\"\necho '1790000000.000123  123  123 I blockloom: run started'\n",
                log.display()
            ),
        );
        let dumped = device_log::tail(&adb, None, "blockloom").unwrap();
        assert!(
            device_log::tail(&adb, None, "blockloom")
                .unwrap()
                .lines
                .is_empty()
        );
        assert!(dumped.lines[0].contains("run started"), "{dumped:?}");
        let calls = std::fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = calls.lines().collect();
        assert_eq!(lines.len(), 2, "{calls}");
        assert!(lines[0].contains("logcat -d"), "{calls}");
        assert!(lines[1].contains("-T 1790000000.000123"), "{calls}");
        assert!(!calls.contains("logcat -c"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_runtime_override_wins_over_a_build() {
        let root = temp_root("override");
        let fake = root.join("libblockloom_runtime.so");
        std::fs::write(&fake, b"fake-so").unwrap();
        // SAFETY: no other test reads this var, so no thread observes it.
        unsafe {
            std::env::set_var("BLOCKLOOM_ANDROID_RUNTIME_SO", &fake);
        }
        assert_eq!(runtime_so_override(ARM64_TRIPLE), Some(fake.clone()));
        unsafe {
            std::env::remove_var("BLOCKLOOM_ANDROID_RUNTIME_SO");
        }
        assert_eq!(runtime_so_override(ARM64_TRIPLE), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_ndk_env_names_linker_and_c_toolchain() {
        let root = temp_root("ndk-env");
        let ndk = root.join("ndk").join("27.0.0");
        let bin = ndk
            .join("toolchains/llvm/prebuilt")
            .join(host_tag())
            .join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for name in [
            format!("{ARM64_TRIPLE}{MIN_SDK}-clang"),
            "clang".to_string(),
            "clang++".to_string(),
            "llvm-ar".to_string(),
        ] {
            std::fs::write(bin.join(exe(&name)), b"fake").unwrap();
        }
        std::fs::write(ndk.join("source.properties"), b"Pkg.Revision = 27.0.0\n").unwrap();
        let config = AppConfig {
            sdk_path: None,
            ndk_path: Some(ndk),
            licenses_accepted: false,
        };
        let env = ndk_cargo_env(&config, ARM64_TRIPLE).unwrap();
        let linker = format!(
            "CARGO_TARGET_{}_LINKER",
            ARM64_TRIPLE.to_uppercase().replace('-', "_")
        );
        let env = env
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>();
        assert!(env[&linker].contains(&format!("{ARM64_TRIPLE}{MIN_SDK}-clang")));
        for (tool, name) in [("CC", "clang"), ("CXX", "clang++"), ("AR", "llvm-ar")] {
            assert_eq!(
                Path::new(&env[&format!("{tool}_aarch64_linux_android")]),
                bin.join(exe(name))
            );
        }
        for key in ["CFLAGS", "CXXFLAGS"] {
            assert!(
                env[&format!("{key}_aarch64_linux_android")]
                    .ends_with(&format!("--target={ARM64_TRIPLE}{MIN_SDK}"))
            );
        }
        assert!(ndk_linker_for_config(&config, ARM64_TRIPLE).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn workspace_lookup_works_outside_the_source_tree() {
        let root = temp_root("workspace-lookup");
        let source = root.join("source");
        std::fs::create_dir_all(source.join("blockloom-runtime")).unwrap();
        std::fs::write(source.join("Cargo.toml"), "").unwrap();
        std::fs::write(source.join("blockloom-runtime/Cargo.toml"), "").unwrap();
        assert_eq!(
            workspace_root_from([root.join("elsewhere"), source.join("target/debug")]),
            Some(source.clone())
        );
        assert_eq!(
            workspace_root_from([root.join("elsewhere"), source.join("blockloom-core")]),
            Some(source)
        );
        assert_eq!(workspace_root_from([root.join("elsewhere")]), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn avd_management_validates_names_and_invokes_the_sdk() {
        let root = temp_root("avd-manage");
        std::fs::create_dir_all(&root).unwrap();
        let emulator = stub_tool(&root, "emulator", "#!/bin/sh\necho old\necho taken\n");
        let manager = stub_tool(
            &root,
            "manager",
            "#!/bin/sh\necho \"$@\" > \"$(dirname \"$0\")/args\"\n",
        );
        assert!(manage_avd_with(&emulator, &manager, "missing", None).is_err());
        for name in ["", "bad name", "taken"] {
            assert!(manage_avd_with(&emulator, &manager, "old", Some(name)).is_err());
        }
        assert_eq!(
            manage_avd_with(&emulator, &manager, "old", Some("new")).unwrap(),
            "new"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("args")).unwrap().trim(),
            "move avd -n old -r new"
        );
        manage_avd_with(&emulator, &manager, "old", None).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("args")).unwrap().trim(),
            "delete avd -n old"
        );
        let failing = stub_tool(&root, "failing", "#!/bin/sh\necho locked >&2\nexit 1\n");
        assert!(
            manage_avd_with(&emulator, &failing, "old", None)
                .unwrap_err()
                .contains("locked")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_workspace_root_holds_the_runtime_crate() {
        let root = workspace_root().expect("cargo test runs inside the workspace");
        assert!(root.join("blockloom-runtime/Cargo.toml").is_file());
    }

    #[test]
    fn keytool_makes_a_debug_keystore() {
        if keytool().is_err() {
            eprintln!("SKIP: no keytool on PATH, so no debug keystore test");
            return;
        }
        let root = temp_root("keystore");
        let store = root.join("debug.keystore");
        ensure_debug_keystore_at(&store).unwrap();
        assert!(store.is_file());
        // Second run reuses it rather than remaking it.
        ensure_debug_keystore_at(&store).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn release_rows_refuse_what_they_cannot_sign_with() {
        // Passwords come from the caller, never the project: clear the env
        // so this test reads its own args, not the machine's.
        // SAFETY: no other test reads these vars, so no thread observes it.
        unsafe {
            std::env::remove_var(STORE_PASS_ENV);
            std::env::remove_var(KEY_PASS_ENV);
        }
        if keytool().is_err() {
            eprintln!("SKIP: no keytool on PATH, so no signing test");
            return;
        }
        // Empty rows fall back to debug without needing passwords.
        let debug = resolve_signing(&AndroidSettings::default(), None, None).unwrap();
        assert!(!debug.release);
        assert_eq!(debug.label(), "debug");
        // A keystore that isn't there names the fix.
        let missing = AndroidSettings {
            keystore: "/no-such-dir/release.keystore".to_string(),
            key_alias: "upload".to_string(),
            ..AndroidSettings::default()
        };
        assert!(resolve_signing(&missing, Some("secret1"), None).is_err());
        // A keystore with no alias names the fix.
        let root = temp_root("signing-rows");
        let store = root.join("release.keystore");
        std::fs::write(&store, b"fake").unwrap();
        let no_alias = AndroidSettings {
            keystore: store.to_string_lossy().into_owned(),
            key_alias: String::new(),
            ..AndroidSettings::default()
        };
        let error = resolve_signing(&no_alias, Some("secret1"), None).unwrap_err();
        assert!(error.contains("alias"), "{error}");
        // A release row with no password says where one comes from.
        let no_pass = AndroidSettings {
            keystore: store.to_string_lossy().into_owned(),
            key_alias: "upload".to_string(),
            ..AndroidSettings::default()
        };
        let error = resolve_signing(&no_pass, None, None).unwrap_err();
        assert!(error.contains(STORE_PASS_ENV), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn keytool_makes_a_release_key_and_lists_it() {
        if keytool().is_err() {
            eprintln!("SKIP: no keytool on PATH, so no release key test");
            return;
        }
        // SAFETY: no other test reads these vars, so no thread observes it.
        unsafe {
            std::env::remove_var(STORE_PASS_ENV);
            std::env::remove_var(KEY_PASS_ENV);
        }
        let root = temp_root("release-key");
        let store = root.join("release.keystore");
        let aliases = create_keystore(&store, "upload", Some("secret1"), None).unwrap();
        assert_eq!(aliases, vec!["upload".to_string()]);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(store.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
        // The same alias twice is refused rather than overwritten.
        let again = create_keystore(&store, "upload", Some("secret1"), None).unwrap_err();
        assert!(again.contains("already holds"), "{again}");
        // A second alias lands beside the first.
        let aliases =
            create_keystore(&store, "upload2", Some("secret1"), Some("key2key2")).unwrap();
        assert_eq!(aliases.len(), 2, "{aliases:?}");
        // And the release row now resolves, with the key defaulting to the
        // store password when it has none of its own.
        let settings = AndroidSettings {
            keystore: store.to_string_lossy().into_owned(),
            key_alias: "upload".to_string(),
            ..AndroidSettings::default()
        };
        let signing = resolve_signing(&settings, Some("secret1"), None).unwrap();
        assert!(signing.release);
        assert_eq!(signing.label(), "release");
        assert_eq!(signing.key_pass, "secret1");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn the_keyring_remembers_forgets_and_feeds_the_next_build() {
        // SAFETY: no other test reads these vars, so no thread observes it.
        unsafe {
            std::env::remove_var(STORE_PASS_ENV);
            std::env::remove_var(KEY_PASS_ENV);
        }
        let root = temp_root("keyring");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        // A fake `secret-tool` over a text file, argv-shaped like the real
        // one (see `android_keyring`): store appends, lookup prints, clear
        // drops. Point the probe at it through the env override.
        let db = root.join("entries.txt");
        let tool = stub_tool(
            &bin,
            "secret-tool",
            &format!(
                "#!/bin/sh\ndb=\"{}\"\ncmd=\"$1\"; shift\nacc=\"\"\nprev=\"\"\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"account\" ]; then acc=\"$a\"; fi\n  prev=\"$a\"\ndone\ncase \"$cmd\" in\n--help) exit 0;;\nstore) IFS= read -r secret; touch \"$db\"; grep -v \"^$acc \" \"$db\" 2>/dev/null > \"$db.tmp\" || true; mv \"$db.tmp\" \"$db\"; echo \"$acc $secret\" >> \"$db\";;\nlookup) touch \"$db\"; grep \"^$acc \" \"$db\" 2>/dev/null | tail -1 | cut -d' ' -f2-;;\nclear) touch \"$db\"; grep -v \"^$acc \" \"$db\" 2>/dev/null > \"$db.tmp\" || true; mv \"$db.tmp\" \"$db\";;\n*) exit 1;;\nesac\n",
                db.display()
            ),
        );
        // SAFETY: same vars discipline as above; accounts are pid-scoped.
        unsafe {
            std::env::set_var("BLOCKLOOM_ANDROID_SECRET_TOOL", &tool);
        }
        let store = root.join("release.keystore");
        std::fs::write(&store, b"fake").unwrap();
        let settings = AndroidSettings {
            keystore: store.to_string_lossy().into_owned(),
            key_alias: "upload".to_string(),
            ..AndroidSettings::default()
        };
        assert!(keyring_available());
        let empty = keyring_status_for(&settings);
        assert!(empty.available && !empty.store_saved && !empty.key_saved);
        // Nothing typed, nothing in env or keyring: the build refuses.
        assert!(resolve_signing(&settings, None, None).is_err());
        // Remember with a key of its own: both entries land.
        remember_signing(&settings, Some("secret1"), Some("key2key2")).unwrap();
        let saved = keyring_status_for(&settings);
        assert!(saved.store_saved && saved.key_saved, "{saved:?}");
        // The next build resolves with empty fields, straight from the ring.
        let signing = resolve_signing(&settings, None, None).unwrap();
        assert_eq!(signing.store_pass, "secret1");
        assert_eq!(signing.key_pass, "key2key2");
        // A meaningful leading or trailing space must survive both reads.
        remember_signing(&settings, Some(" spaced "), Some("spaced")).unwrap();
        let signing = resolve_signing(&settings, None, None).unwrap();
        assert_eq!(signing.store_pass, " spaced ");
        assert_eq!(signing.key_pass, "spaced");
        remember_signing(&settings, Some(" shared "), Some(" shared ")).unwrap();
        assert!(!keyring_status_for(&settings).key_saved);
        assert_eq!(
            resolve_signing(&settings, None, None).unwrap().key_pass,
            " shared "
        );
        // Forgetting clears both, and the build refuses again.
        assert!(forget_signing(&settings).unwrap());
        assert!(!forget_signing(&settings).unwrap());
        let cleared = keyring_status_for(&settings);
        assert!(!cleared.store_saved && !cleared.key_saved);
        assert!(resolve_signing(&settings, None, None).is_err());
        unsafe {
            std::env::remove_var("BLOCKLOOM_ANDROID_SECRET_TOOL");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A fake `aapt2 link` writes an empty zip (end-of-central-directory
    /// only) to its `-o`, so the real zip-append below has valid input.
    #[cfg(unix)]
    fn stub_tool(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    #[cfg(unix)]
    fn the_assembly_runs_tools_in_order() {
        let root = temp_root("assemble");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = root.join("calls.log");
        let logged = format!(
            "log=\"{}\"\nfor a in \"$@\"; do printf '%s ' \"$a\" >> \"$log\"; done\nprintf '\\n' >> \"$log\"\n",
            log.display()
        );
        // aapt2: `compile` touches its `-o`, `link` writes an empty zip
        // there (end-of-central-directory only), so the real zip-append
        // below has valid input.
        let aapt2 = stub_tool(
            &bin,
            "aapt2",
            &format!(
                "#!/bin/sh\n{logged}out=\"\"\nprev=\"\"\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=\"$a\"; fi\n  prev=\"$a\"\ndone\nif [ \"$1\" = \"link\" ]; then\n  printf '\\120\\113\\005\\006\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000\\000' > \"$out\"\nelse\n  touch \"$out\"\nfi\n"
            ),
        );
        // zipalign `-f -P 16 4 in out`: copies its input to its output.
        let zipalign = stub_tool(
            &bin,
            "zipalign",
            &format!("#!/bin/sh\n{logged}cp \"$5\" \"$6\"\n"),
        );
        // apksigner: copies its last arg to its `--out`.
        let apksigner = stub_tool(
            &bin,
            "apksigner",
            &format!(
                "#!/bin/sh\n{logged}out=\"\"\nprev=\"\"\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"--out\" ]; then out=\"$a\"; fi\n  prev=\"$a\"\ndone\nlast=\"\"\nfor a in \"$@\"; do last=\"$a\"; done\ncp \"$last\" \"$out\"\n"
            ),
        );
        // llvm-strip `--strip-unneeded -o out in`.
        let strip = stub_tool(&bin, "llvm-strip", "#!/bin/sh\nprintf thin > \"$3\"\n");
        let tools = ApkTools {
            aapt2,
            zipalign,
            apksigner,
            android_jar: root.join("android.jar"),
            strip: Some(strip),
        };
        std::fs::write(&tools.android_jar, b"fake").unwrap();

        let assets = root.join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::write(assets.join("game.pack"), b"{}").unwrap();
        std::fs::create_dir_all(assets.join(".blockloom")).unwrap();
        std::fs::write(assets.join(".blockloom/atlas.png"), b"atlas").unwrap();
        let runtime = root.join("libblockloom_runtime.so");
        std::fs::write(&runtime, b"fake-so").unwrap();
        let contents = ApkContents {
            manifest: render_manifest(&AndroidSettings::default(), "Pond").unwrap(),
            icons: launcher_icons(&root, "").unwrap(),
            assets_dir: assets,
            native_libs: vec![("arm64-v8a".to_string(), runtime)],
        };
        let keystore = root.join("debug.keystore");
        std::fs::write(&keystore, b"fake").unwrap();
        let signing = Signing {
            keystore,
            alias: Some("blockloom-debug".to_string()),
            store_pass: DEBUG_KEYSTORE_PASSWORD.to_string(),
            key_pass: DEBUG_KEYSTORE_PASSWORD.to_string(),
            release: false,
        };
        let dest = root.join("pond.apk");
        let report = assemble_apk(&contents, &root.join("work"), &tools, &signing, &dest).unwrap();
        assert!(dest.is_file());
        assert_eq!(report.abis, vec!["arm64-v8a".to_string()]);
        assert_eq!(report.signed, "debug");
        let calls = std::fs::read_to_string(&log).unwrap();
        let compile = calls.find("compile").unwrap();
        let link = calls.find("link").unwrap();
        let align = calls.find(" 4 ").unwrap();
        let sign = calls.find("sign").unwrap();
        assert!(compile < link && link < align && align < sign, "{calls}");
        assert!(calls.contains(&format!("env:{STORE_PASS_ENV}")), "{calls}");
        assert!(!calls.contains("pass:android"));
        // The stubbed link wrote an empty zip; the real injection added the .so.
        let file = std::fs::File::open(&dest).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        assert!(archive.by_name("assets/.blockloom/atlas.png").is_ok());
        let mut packed = String::new();
        std::io::Read::read_to_string(
            &mut archive
                .by_name("lib/arm64-v8a/libblockloom_runtime.so")
                .unwrap(),
            &mut packed,
        )
        .unwrap();
        assert_eq!(packed, "thin");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cmdline_tools_urls_name_the_host() {
        for (os, infix) in [("linux", "linux"), ("macos", "mac"), ("windows", "win")] {
            let url = cmdline_tools_url(os);
            assert!(url.contains(infix), "{url}");
            assert!(url.ends_with("_latest.zip"), "{url}");
        }
    }

    #[test]
    fn ndk_revision_picking_reads_sdkmanager_listings() {
        let listing = "\
Installed packages:\n  \
ndk;26.1.10909125 | 26.1.10909125\n\
Available Packages:\n  \
ndk;27.0.12077973 | 27.0.12077973 | Android NDK\n  \
ndk;27.2.12479018 | 27.2.12479018 | Android NDK\n  \
cmake;3.22.1 | 3.22.1 | CMake\n";
        assert_eq!(
            available_ndk_revisions_from(listing),
            vec!["27.0.12077973".to_string(), "27.2.12479018".to_string()]
        );
        assert!(available_ndk_revisions_from("nothing here\n").is_empty());
        let cli = " ndk/27.9.1  27.9.1  NDK\n ndk/27.10.2  27.10.2  NDK\n ndk/27.11.0 27.11.0-rc.1\n ndk/27.x.bad\n";
        assert_eq!(available_ndk_revisions_from(cli), ["27.9.1", "27.10.2"]);
    }

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("blockloom-android-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_cmdline_tools_zip_unpacks_into_latest() {
        let root = temp_root("unzip");
        let zip_path = root.join("tools.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            for name in [
                "cmdline-tools/bin/sdkmanager",
                "cmdline-tools/bin/avdmanager",
                "cmdline-tools/lib/common.jar",
            ] {
                writer.start_file(name, options).unwrap();
                use std::io::Write;
                writer.write_all(b"fake").unwrap();
            }
            writer.finish().unwrap();
        }
        let sdk = root.join("sdk");
        let partial = sdk.join("cmdline-tools/latest");
        std::fs::create_dir_all(&partial).unwrap();
        std::fs::write(partial.join("unfinished"), "keep").unwrap();
        unzip_cmdline_tools(&zip_path, &sdk).unwrap();
        assert!(sdk.join("cmdline-tools/latest/bin/sdkmanager").is_file());
        assert!(sdk.join("cmdline-tools/latest/lib/common.jar").is_file());
        assert!(std::fs::read_dir(&sdk).unwrap().any(|entry| {
            let dir = entry.unwrap().path();
            dir != sdk.join("cmdline-tools") && dir.join("unfinished").is_file()
        }));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_failed_sdk_bootstrap_never_publishes_a_partial_install() {
        let root = tempfile::tempdir().unwrap();
        let zip_path = root.path().join("tools.zip");
        let sdk = root.path().join("sdk");
        let tools = sdk.join("cmdline-tools");
        for last in ["unexpected/avdmanager", "cmdline-tools/lib/common.jar"] {
            let mut archive = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            for name in ["cmdline-tools/bin/sdkmanager", last] {
                archive
                    .start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
            }
            drop(archive.finish().unwrap());
            let error = unzip_cmdline_tools(&zip_path, &sdk).unwrap_err();
            assert!(error.contains(if last.starts_with("unexpected") {
                "Unexpected path"
            } else {
                "lacks avdmanager"
            }));
            assert_eq!(std::fs::read_dir(&tools).unwrap().count(), 0);
        }
    }

    #[test]
    fn package_presence_reads_the_sdk_tree() {
        let root = temp_root("packages");
        let sdk = root.join("sdk");
        assert!(!package_present(&sdk, "platform-tools"));
        std::fs::create_dir_all(sdk.join("platform-tools")).unwrap();
        assert!(!package_present(&sdk, "platform-tools"));
        std::fs::write(sdk.join("platform-tools").join(exe("adb")), b"fake").unwrap();
        assert!(package_present(&sdk, "platform-tools"));
        assert!(!package_present(&sdk, &format!("platforms;{PLATFORM}")));
        std::fs::create_dir_all(sdk.join("platforms").join(PLATFORM)).unwrap();
        // The bare dir still counts nothing: only android.jar does, since
        // a stopped download leaves the skeleton behind.
        assert!(!package_present(&sdk, &format!("platforms;{PLATFORM}")));
        std::fs::write(
            sdk.join("platforms").join(PLATFORM).join("android.jar"),
            b"fake",
        )
        .unwrap();
        assert!(package_present(&sdk, &format!("platforms;{PLATFORM}")));
        // A system-image skeleton with no payload counts nothing either.
        let image = sdk
            .join("system-images")
            .join("android-35")
            .join("google_apis")
            .join("x86_64");
        std::fs::create_dir_all(&image).unwrap();
        assert!(!package_present(&sdk, EMULATOR_IMAGE));
        std::fs::write(image.join("package.xml"), b"fake").unwrap();
        assert!(!package_present(&sdk, EMULATOR_IMAGE));
        std::fs::write(image.join("system.img"), b"fake").unwrap();
        assert!(package_present(&sdk, EMULATOR_IMAGE));
        assert!(!package_present(&sdk, "no-such-package"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sdk_and_ndk_probes_read_a_fabricated_tree() {
        let root = temp_root("tree");
        let sdk = root.join("sdk");
        std::fs::create_dir_all(sdk.join("platforms").join(PLATFORM)).unwrap();
        std::fs::create_dir_all(sdk.join("build-tools").join(BUILD_TOOLS)).unwrap();
        std::fs::create_dir_all(sdk.join("platform-tools")).unwrap();
        std::fs::write(sdk.join("platform-tools").join(exe("adb")), b"fake").unwrap();
        // cmdline-tools missing on purpose: the sdk row lists it first.
        let config = AppConfig {
            sdk_path: Some(sdk.clone()),
            ndk_path: None,
            licenses_accepted: false,
        };
        let row = sdk_status(&config);
        assert!(!row.ok, "{row:?}");
        assert!(row.detail.contains("cmdline-tools"), "{row:?}");

        std::fs::create_dir_all(sdk.join("cmdline-tools/latest/bin")).unwrap();
        std::fs::write(
            sdk.join("cmdline-tools/latest/bin").join(exe("sdkmanager")),
            b"fake",
        )
        .unwrap();
        // An empty build-tools dir still fails the row: only the assembler
        // counts, since a stopped download leaves the dir behind.
        let row = sdk_status(&config);
        assert!(!row.ok, "{row:?}");
        assert!(row.detail.contains("aapt2"), "{row:?}");
        for tool in ["aapt2", "zipalign", "apksigner"] {
            std::fs::write(
                sdk.join("build-tools").join(BUILD_TOOLS).join(exe(tool)),
                b"fake",
            )
            .unwrap();
        }
        let row = sdk_status(&config);
        assert!(row.ok, "{row:?}");

        let ndk = sdk.join("ndk").join("27.2.12479018");
        std::fs::create_dir_all(&ndk).unwrap();
        std::fs::write(
            ndk.join("source.properties"),
            b"Pkg.Revision = 27.2.12479018\n",
        )
        .unwrap();
        // No prebuilt clang on this fake NDK, so the row names the linker.
        let row = ndk_status(&config);
        assert!(!row.ok, "{row:?}");
        assert!(row.detail.contains("clang"), "{row:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_ndk_revision_comes_from_its_properties() {
        let root = temp_root("ndk-rev");
        let config = AppConfig {
            sdk_path: Some(root.join("sdk")),
            ndk_path: Some(root.join("ndk")),
            ..AppConfig::default()
        };
        assert_eq!(ndk_revision(&config), "unknown");
        std::fs::create_dir_all(config.ndk_path.as_ref().unwrap()).unwrap();
        std::fs::write(
            config.ndk_path.as_ref().unwrap().join("source.properties"),
            b"Pkg.Revision = 27.1.12297006\n",
        )
        .unwrap();
        assert_eq!(ndk_revision(&config), "27.1.12297006");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn windows_script_spellings_resolve_like_unix_ones() {
        // Google ships sdkmanager/avdmanager/apksigner as `.bat` and the NDK
        // clang wrappers as `.cmd` on Windows. The probes must find those,
        // which is what the Windows "holds no sdkmanager" bootstrap failure
        // was about.
        let root = temp_root("win-tools");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("sdkmanager.bat"), b"fake").unwrap();
        assert_eq!(
            script_tool(&bin, "sdkmanager").unwrap(),
            bin.join("sdkmanager.bat")
        );
        assert!(
            sdkmanager_path(&AppConfig {
                sdk_path: Some(root.clone()),
                ..AppConfig::default()
            })
            .is_none()
        );
        let sdk = root.join("sdk");
        std::fs::create_dir_all(sdk.join("cmdline-tools/latest/bin")).unwrap();
        std::fs::write(sdk.join("cmdline-tools/latest/bin/sdkmanager.bat"), b"fake").unwrap();
        assert!(
            sdkmanager_path(&AppConfig {
                sdk_path: Some(sdk.clone()),
                ..AppConfig::default()
            })
            .is_some()
        );
        std::fs::write(bin.join("apksigner.bat"), b"fake").unwrap();
        let config = AppConfig {
            sdk_path: Some(root.clone()),
            ..AppConfig::default()
        };
        std::fs::create_dir_all(root.join("build-tools").join(BUILD_TOOLS)).unwrap();
        std::fs::write(
            root.join("build-tools")
                .join(BUILD_TOOLS)
                .join("apksigner.bat"),
            b"fake",
        )
        .unwrap();
        assert!(build_tool(&config, "apksigner").is_ok());
        let ndk_bin = root.join("ndk/toolchains/llvm/prebuilt/windows-x86_64/bin");
        std::fs::create_dir_all(&ndk_bin).unwrap();
        std::fs::write(
            ndk_bin.join(format!("{ARM64_TRIPLE}{MIN_SDK}-clang.cmd")),
            b"fake",
        )
        .unwrap();
        assert!(ndk_wrapper(&ndk_bin, &format!("{ARM64_TRIPLE}{MIN_SDK}-clang")).is_some());
        // `.bat`/`.cmd` tools run through `cmd /C` on Windows.
        let command = tool_command(&bin.join("sdkmanager.bat"));
        let _ = command;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_runtime_stamp_sits_beside_its_so() {
        let so = PathBuf::from("/tmp/target/aarch64-linux-android/release/libblockloom_runtime.so");
        assert_eq!(
            runtime_stamp_path(&so),
            PathBuf::from(
                "/tmp/target/aarch64-linux-android/release/libblockloom_runtime.so.stamp"
            )
        );
    }

    #[test]
    fn touched_sources_beat_an_old_so() {
        let root = temp_root("runtime-fresh");
        for crate_dir in runtime_crate_dirs(&root) {
            std::fs::create_dir_all(crate_dir.join("src")).unwrap();
            std::fs::write(crate_dir.join("src/lib.rs"), b"// lib").unwrap();
        }
        std::fs::write(root.join("Cargo.toml"), b"[workspace]").unwrap();
        let so = root.join("libblockloom_runtime.so");
        std::fs::write(&so, b"fake-so").unwrap();
        // Give the filesystem a beat so mtimes order deterministically.
        std::thread::sleep(std::time::Duration::from_millis(10));
        let mtime = std::fs::metadata(&so).unwrap().modified().unwrap();
        assert!(!runtime_sources_newer_than(mtime, &root));
        std::thread::sleep(std::time::Duration::from_millis(10));
        std::fs::write(
            root.join("blockloom-core").join("src/lib.rs"),
            b"// changed",
        )
        .unwrap();
        assert!(runtime_sources_newer_than(mtime, &root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn touched_patch_inputs_beat_an_old_so() {
        for (index, input) in [
            "patches/dependencies.txt",
            "patches/wgpu-hal/mali-workarounds.patch",
            "third-party/bevy_oxr/bevy_mod_openxr/src/openxr/layer_builder.rs",
            "blockloom-plugin-sdk/src/lib.rs",
            "scripts/prepare-patched-deps.sh",
        ]
        .into_iter()
        .enumerate()
        {
            let root = temp_root(&format!("runtime-patch-input-{index}"));
            for dir in runtime_crate_dirs(&root) {
                std::fs::create_dir_all(dir.join("src")).unwrap();
                std::fs::write(dir.join("src/lib.rs"), b"// lib").unwrap();
            }
            let input = root.join(input);
            std::fs::create_dir_all(input.parent().unwrap()).unwrap();
            std::fs::write(&input, b"original").unwrap();
            let so = root.join("libblockloom_runtime.so");
            std::fs::write(&so, b"fake-so").unwrap();
            let mtime = std::fs::metadata(&so).unwrap().modified().unwrap();
            assert!(!runtime_sources_newer_than(mtime, &root));
            std::thread::sleep(std::time::Duration::from_millis(10));
            std::fs::write(input, b"changed").unwrap();
            assert!(runtime_sources_newer_than(mtime, &root));
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn touched_patched_sources_beat_an_old_so() {
        let root = temp_root("runtime-patched-fresh");
        for dir in runtime_crate_dirs(&root)
            .into_iter()
            .chain([root.join(".patched-deps/wgpu-hal")])
        {
            std::fs::create_dir_all(dir.join("src")).unwrap();
            std::fs::write(dir.join("src/lib.rs"), b"// lib").unwrap();
        }
        let so = root.join("libblockloom_runtime.so");
        std::fs::write(&so, b"fake-so").unwrap();
        let mtime = std::fs::metadata(&so).unwrap().modified().unwrap();
        assert!(!runtime_sources_newer_than(mtime, &root));
        std::thread::sleep(std::time::Duration::from_millis(10));
        std::fs::write(
            root.join(".patched-deps/wgpu-hal/src/lib.rs"),
            b"// changed",
        )
        .unwrap();
        assert!(runtime_sources_newer_than(mtime, &root));
        let _ = std::fs::remove_dir_all(&root);
    }
}
