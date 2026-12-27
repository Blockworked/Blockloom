//! What language a script asset is written in, and how Play builds it.
//!
//! Rust is compiled by [`super::compile_for`] into a native library (plus a
//! wasm module for the sandbox). Every other language is a WebAssembly guest:
//! its own toolchain turns the source into one `.wasm` beside the Rust
//! builds, which the runtime loads as a component or a core module. The
//! toolchains are not Blockloom's, so each one says how to install itself
//! rather than failing with whatever the shell printed.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Where a guest build's `.wasm` lands, under the project's build folder.
pub const GUEST_DIR: &str = "guest";

/// A script asset's language, by file extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    /// `.rs`, compiled to a native library (and a wasm module).
    Rust,
    /// `.c`, one clang run into a core wasm module.
    C,
    /// `.py`, a component through componentize-py.
    Python,
    /// `.ts`, compiled to JavaScript and then a component through componentize-js.
    TypeScript,
    /// `.js`/`.mjs`, a component through componentize-js.
    JavaScript,
    /// `.go`, TinyGo plus wasm-tools.
    Go,
    /// `.cs`, .NET on wasi-wasm.
    CSharp,
    /// `.kt`, Kotlin/Wasm WASI.
    Kotlin,
    /// `.wasm`, already built by somebody else's toolchain.
    Prebuilt,
}

impl Language {
    /// The language of a script path, or `None` for an extension no language
    /// claims.
    pub fn of(relative: &str) -> Option<Self> {
        let lower = relative.to_ascii_lowercase();
        let (_, extension) = lower.rsplit_once('.')?;
        Some(match extension {
            "rs" => Self::Rust,
            "c" => Self::C,
            "py" => Self::Python,
            "ts" => Self::TypeScript,
            "js" | "mjs" => Self::JavaScript,
            "go" => Self::Go,
            "cs" => Self::CSharp,
            "kt" => Self::Kotlin,
            "wasm" => Self::Prebuilt,
            _ => return None,
        })
    }

    /// Every language a script can be written in, Rust first.
    pub fn every() -> &'static [Self] {
        &[
            Self::Rust,
            Self::C,
            Self::Python,
            Self::TypeScript,
            Self::JavaScript,
            Self::Go,
            Self::CSharp,
            Self::Kotlin,
        ]
    }

    /// The language called `name`: its own name, or its extension.
    pub fn named(name: &str) -> Option<Self> {
        let wanted = name.trim().trim_start_matches('.').to_ascii_lowercase();
        if wanted.is_empty() {
            return None;
        }
        Self::of(&format!("x.{wanted}")).or_else(|| {
            Self::every()
                .iter()
                .copied()
                .chain([Self::Prebuilt])
                .find(|language| language.name().to_ascii_lowercase() == wanted)
        })
    }

    /// What it is called in a message or a menu.
    pub fn name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::C => "C",
            Self::Python => "Python",
            Self::TypeScript => "TypeScript",
            Self::JavaScript => "JavaScript",
            Self::Go => "Go",
            Self::CSharp => "C#",
            Self::Kotlin => "Kotlin",
            Self::Prebuilt => "WebAssembly",
        }
    }

    /// The extension a new script of this language gets.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Rust => "rs",
            Self::C => "c",
            Self::Python => "py",
            Self::TypeScript => "ts",
            Self::JavaScript => "mjs",
            Self::Go => "go",
            Self::CSharp => "cs",
            Self::Kotlin => "kt",
            Self::Prebuilt => "wasm",
        }
    }

    /// Whether Play compiles this language itself (Rust) rather than through
    /// a guest toolchain.
    pub fn is_rust(self) -> bool {
        self == Self::Rust
    }

    /// Whether a path in this language is already built.
    pub fn is_prebuilt(self) -> bool {
        self == Self::Prebuilt
    }

    /// Whether every script in this language carries a whole interpreter in
    /// its module, which makes a web page many megabytes bigger per script:
    /// Python's CPython (about 17 MB) and JavaScript's and TypeScript's
    /// SpiderMonkey (about 11 MB). C# with its trimmed Mono comes to under
    /// 3 MB, Go and Kotlin to 2 MB or less, C and Rust smaller still.
    pub fn carries_runtime(self) -> bool {
        matches!(self, Self::Python | Self::JavaScript | Self::TypeScript)
    }

    /// The template a new script of this language starts from, as the guest
    /// kit names it.
    pub fn template(self) -> String {
        format!("minimal.{}", self.extension())
    }

    /// The template file's name in the guest kit.
    fn template_file(self) -> String {
        format!("templates/{}", self.template())
    }

    /// The programs its toolchain needs, in the order they run.
    pub fn programs(self) -> &'static [&'static str] {
        match self {
            Self::Rust | Self::Prebuilt => &[],
            Self::C => &["clang"],
            Self::Python => &["componentize-py"],
            Self::TypeScript => &["npx"],
            Self::JavaScript => &["npx"],
            Self::Go => &["go", "tinygo", "wasm-tools"],
            Self::CSharp => &["dotnet", "wit-bindgen"],
            Self::Kotlin => &["gradle", "wasm-tools"],
        }
    }

    /// How to get the toolchain, shown when a program is missing. Blockloom
    /// Hub downloads every one but Rust's (which ships with Blockloom) on
    /// Linux and macOS, at the versions CI builds with.
    pub fn install_hint(self) -> &'static str {
        match self {
            Self::Rust => "a Rust toolchain ships with Blockloom",
            Self::Prebuilt => "nothing to install: the file is already built",
            Self::C => {
                "add C in Blockloom Hub's Script languages, or install clang (the LLVM toolchain) on PATH"
            }
            Self::Python => {
                "add Python in Blockloom Hub's Script languages, or pip install componentize-py"
            }
            Self::TypeScript | Self::JavaScript => {
                "add JavaScript and TypeScript in Blockloom Hub's Script languages, or install Node.js (componentize-js is fetched by npx on first use)"
            }
            Self::Go => {
                "add Go in Blockloom Hub's Script languages, or install Go, TinyGo and wasm-tools (cargo install wasm-tools)"
            }
            Self::CSharp => {
                "add C# in Blockloom Hub's Script languages, or install the .NET 10 SDK with `dotnet workload install wasi-experimental`, wit-bindgen 0.40 and wasi-sdk 25 (WASI_SDK_PATH, default /opt/wasi-sdk)"
            }
            Self::Kotlin => {
                "add Kotlin in Blockloom Hub's Script languages, or install Gradle on JDK 17 or newer and wasm-tools (cargo install wasm-tools)"
            }
        }
    }

    /// The first program of its toolchain this machine hasn't got, if any.
    pub fn missing_program(self) -> Option<&'static str> {
        self.programs()
            .iter()
            .copied()
            .find(|program| !on_path(program))
    }

    /// Whether this machine can build this language right now, or why not.
    pub fn available(self) -> Result<(), String> {
        let missing = self.missing_program().or_else(|| {
            // C# links through wasi-sdk's own clang, which isn't on PATH.
            (self == Self::CSharp && !wasi_sdk().join("bin/clang").is_file()).then_some("wasi-sdk")
        });
        match missing {
            None => Ok(()),
            Some(program) => Err(format!(
                "{} scripts need {program}, which isn't on this machine: {}",
                self.name(),
                self.install_hint()
            )),
        }
    }
}

/// Names the folder of script toolchains to use in place of the Hub's.
pub const TOOLS_ENV: &str = "BLOCKLOOM_SCRIPT_TOOLS";

/// The folders under [`tools_root`] that hold a toolchain's programs, in
/// the order a build searches them. Blockloom Hub installs each toolchain
/// into the folder named before its first slash.
pub const TOOL_BIN_DIRS: &[&str] = &[
    "wasi-sdk/bin",
    "wasm-tools",
    "wit-bindgen",
    "tinygo/bin",
    "go/bin",
    "node/bin",
    "python/bin",
    "dotnet",
    "java/bin",
    "gradle/bin",
];

/// Where the script toolchains Blockloom Hub downloads live: the folder
/// [`TOOLS_ENV`] names, else `script-tools/` in the Hub's own folder,
/// shared by every installation.
pub fn tools_root() -> PathBuf {
    match std::env::var_os(TOOLS_ENV) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => crate::hub::hub_root().join(crate::hub::SCRIPT_TOOLS_DIR),
    }
}

/// The Hub's toolchain folders this machine has, searched before PATH.
fn hub_bin_dirs(root: &Path) -> Vec<PathBuf> {
    TOOL_BIN_DIRS
        .iter()
        .map(|dir| root.join(dir))
        .filter(|dir| dir.is_dir())
        .collect()
}

/// A command for one of a toolchain's programs. It finds the Hub's copy
/// first and sees the variables the kit's build scripts read
/// (`WASI_SDK_PATH`, `JAVA_HOME`, `DOTNET_ROOT`) when the machine doesn't
/// set them itself.
pub fn tool_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    command_in(&tools_root(), program)
}

fn command_in(root: &Path, program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = crate::process::background_command(program);
    let hub = hub_bin_dirs(root);
    if hub.is_empty() {
        return command;
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Ok(joined) = std::env::join_paths(hub.into_iter().chain(std::env::split_paths(&path))) {
        command.env("PATH", joined);
    }
    for (variable, folder) in [
        ("WASI_SDK_PATH", "wasi-sdk"),
        ("JAVA_HOME", "java"),
        ("DOTNET_ROOT", "dotnet"),
    ] {
        let dir = root.join(folder);
        if std::env::var_os(variable).is_none() && dir.is_dir() {
            command.env(variable, dir);
        }
    }
    command
}

/// Where the C# build looks for wasi-sdk, as `csharp/build.sh` does, with
/// the Hub's copy ahead of the default.
fn wasi_sdk() -> PathBuf {
    if let Some(dir) = std::env::var_os("WASI_SDK_PATH") {
        return PathBuf::from(dir);
    }
    let hub = tools_root().join("wasi-sdk");
    if hub.is_dir() {
        return hub;
    }
    PathBuf::from("/opt/wasi-sdk")
}

fn on_path(program: &str) -> bool {
    on_path_in(&tools_root(), program)
}

fn on_path_in(root: &Path, program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    hub_bin_dirs(root)
        .into_iter()
        .chain(std::env::split_paths(&path))
        .any(|dir| {
            let candidate = dir.join(program);
            candidate.is_file() || candidate.with_extension("exe").is_file()
        })
}

/// The guest kit: the per-language build scripts, bindings and templates of
/// `blockloom-script-guest`. `BLOCKLOOM_SCRIPT_GUEST` names it, else it is
/// `script-guest/` beside the editor in an install, else the repo's own
/// folder in a development build.
pub fn guest_kit() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("BLOCKLOOM_SCRIPT_GUEST").map(PathBuf::from)
        && dir.is_dir()
    {
        return Some(dir);
    }
    if let Some(parent) = crate::process::editor_directory() {
        let beside = parent
            .ancestors()
            .take(2)
            .map(|dir| dir.join("script-guest"))
            .find(|dir| dir.is_dir());
        if beside.is_some() {
            return beside;
        }
    }
    let repo = crate::android::workspace_root()?.join("blockloom-script-guest");
    repo.is_dir().then_some(repo)
}

/// The source a new script in `language` starts from: the guest kit's own
/// template, with the actor's name in its first line.
pub fn starter(language: Language, actor: &str) -> Result<String, String> {
    let kit = guest_kit().ok_or_else(|| {
        format!(
            "a {} script starts from Blockloom's script guest kit, which isn't beside the editor: set BLOCKLOOM_SCRIPT_GUEST",
            language.name()
        )
    })?;
    let path = kit.join(language.template_file());
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(text.replacen("Minimal", &format!("{actor}'s minimal"), 1))
}

/// What a new game system in a guest language starts as: the kit's
/// `templates/system.<ext>`, which logs once, broadcasts "beat" every ten
/// seconds and acts on no actor, since a system has none.
pub fn system_starter(language: Language, id: &str) -> Result<String, String> {
    let kit = guest_kit().ok_or_else(|| {
        format!(
            "a {} system starts from Blockloom's script guest kit, which isn't beside the editor: set BLOCKLOOM_SCRIPT_GUEST",
            language.name()
        )
    })?;
    let path = kit.join(format!("templates/system.{}", language.extension()));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let name: String = id
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | '\\' | '\'' | '`' | '*' | '/'))
        .collect();
    Ok(text.replace("SYSTEM_NAME", name.trim()))
}

/// Where a guest language's build writes its module.
pub fn guest_wasm_path(project_dir: &Path, relative: &str) -> PathBuf {
    project_dir
        .join(super::BUILD_DIR)
        .join(GUEST_DIR)
        .join(format!("{}.wasm", super::crate_name_of(relative)))
}

/// Builds one guest-language script into its `.wasm`, reusing the last build
/// while the source, the ABI and the toolchain are the same.
pub fn build_guest(project_dir: &Path, relative: &str) -> Result<PathBuf, String> {
    let language = Language::of(relative)
        .ok_or_else(|| format!("\"{relative}\" has no language Blockloom can build"))?;
    if language.is_rust() || language.is_prebuilt() {
        return Err(format!("{} scripts aren't built this way", language.name()));
    }
    language.available()?;
    let source_path = project_dir.join(relative);
    let source =
        std::fs::read(&source_path).map_err(|e| format!("{}: {e}", source_path.display()))?;
    let out = guest_wasm_path(project_dir, relative);
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let stamp = out.with_extension("stamp");
    let kit = guest_kit();
    let wanted = guest_stamp(language, &source, kit.as_deref());
    if out.is_file() && std::fs::read_to_string(&stamp).is_ok_and(|held| held == wanted) {
        return Ok(out);
    }
    let _ = std::fs::remove_file(&stamp);
    let kit = kit.ok_or_else(|| {
        format!(
            "{} scripts need Blockloom's script guest kit, which isn't beside the editor: set BLOCKLOOM_SCRIPT_GUEST",
            language.name()
        )
    })?;
    run_guest_build(language, &kit, &source_path, &out)?;
    if !out.is_file() {
        return Err(format!(
            "the {} toolchain reported success but wrote no {}",
            language.name(),
            out.display()
        ));
    }
    std::fs::write(&stamp, wanted).map_err(|e| format!("{}: {e}", stamp.display()))?;
    Ok(out)
}

/// What a guest build has to match to be reused.
fn guest_stamp(language: Language, source: &[u8], kit: Option<&Path>) -> String {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hash);
    // Mono embeds the managed bindings in each guest, including its startup code.
    if language == Language::CSharp {
        kit.and_then(|dir| std::fs::read(dir.join("csharp/Blockloom.cs")).ok())
            .hash(&mut hash);
    }
    format!(
        "abi {}\nlanguage {}\nsource {} bytes {:016x}\n",
        super::abi::ABI_VERSION,
        language.name(),
        source.len(),
        hash.finish()
    )
}

/// Runs the language's own toolchain. C is one clang run, since it needs no
/// component tooling; the rest go through the kit's build script, which is
/// the same one the guest's own tests use.
fn run_guest_build(
    language: Language,
    kit: &Path,
    source: &Path,
    out: &Path,
) -> Result<(), String> {
    let mut command = match language {
        Language::C => {
            let mut clang = tool_command("clang");
            clang
                .arg("--target=wasm32")
                .arg("-O2")
                .arg("-nostdlib")
                .arg("-Wl,--no-entry")
                .arg("-Wl,--export-memory")
                .arg("-I")
                .arg(kit.join("c"))
                .arg("-o")
                .arg(out)
                .arg(source);
            clang
        }
        _ => {
            let script = kit.join(script_folder(language)).join("build.sh");
            if !script.is_file() {
                return Err(format!(
                    "the script guest kit has no {} build script at {}",
                    language.name(),
                    script.display()
                ));
            }
            let mut shell = tool_command("bash");
            shell.arg(&script).arg(source).arg(out);
            shell
        }
    };
    // npx fills one shared cache, which two first builds at once would break.
    static NPX: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _npx = matches!(language, Language::TypeScript | Language::JavaScript)
        .then(|| NPX.lock().unwrap_or_else(|p| p.into_inner()));
    let output = crate::build_control::output(&mut command)
        .map_err(|e| format!("couldn't start the {} toolchain: {e}", language.name()))?;
    if output.status.success() {
        return Ok(());
    }
    let mut said = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if said.is_empty() {
        said = String::from_utf8_lossy(&output.stdout).trim().to_string();
    }
    Err(said)
}

/// Which folder of the kit holds a language's build script.
fn script_folder(language: Language) -> &'static str {
    match language {
        Language::CSharp => "csharp",
        Language::Kotlin => "kotlin",
        Language::Python => "python",
        Language::TypeScript | Language::JavaScript => "js",
        Language::Go => "go",
        Language::C | Language::Rust | Language::Prebuilt => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_toolchain_the_hub_installed_is_found_ahead_of_path() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("blockloom-hub-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("tools");
        let bin = root.join("go/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join("blockloom-hub-only-tool");
        std::fs::write(&program, "#!/bin/sh\necho from the hub\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(on_path_in(&root, "blockloom-hub-only-tool"));
        assert!(!on_path_in(&root, "blockloom-tool-nobody-has"));
        let output = command_in(&root, "blockloom-hub-only-tool")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "from the hub\n");
        assert!(
            command_in(&base.join("none"), "blockloom-hub-only-tool")
                .output()
                .is_err()
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_language_answers_to_its_name_or_its_extension() {
        assert_eq!(Language::named("python"), Some(Language::Python));
        assert_eq!(Language::named("C#"), Some(Language::CSharp));
        assert_eq!(Language::named(".go"), Some(Language::Go));
        assert_eq!(Language::named("mjs"), Some(Language::JavaScript));
        assert_eq!(Language::named("fortran"), None);
        assert_eq!(Language::named(""), None);
    }

    #[test]
    fn a_scripts_language_is_its_extension() {
        assert_eq!(Language::of("assets/scripts/a.rs"), Some(Language::Rust));
        assert_eq!(Language::of("assets/scripts/a.PY"), Some(Language::Python));
        assert_eq!(
            Language::of("assets/scripts/a.mjs"),
            Some(Language::JavaScript)
        );
        assert_eq!(
            Language::of("assets/scripts/a.wasm"),
            Some(Language::Prebuilt)
        );
        assert_eq!(Language::of("assets/scripts/a.txt"), None);
        assert_eq!(Language::of("assets/scripts/noextension"), None);
    }

    #[test]
    fn every_language_names_itself_and_its_toolchain() {
        for language in Language::every() {
            assert!(!language.name().is_empty());
            assert!(!language.extension().is_empty());
            assert!(!language.install_hint().is_empty());
            assert!(Language::of(&format!("a.{}", language.extension())).is_some());
            if !language.is_rust() {
                assert!(!language.programs().is_empty(), "{}", language.name());
            }
        }
    }

    #[test]
    fn updating_managed_bindings_invalidates_cached_csharp_guests() {
        let kit = std::env::temp_dir().join(format!("blockloom-csharp-kit-{}", std::process::id()));
        let bindings = kit.join("csharp/Blockloom.cs");
        std::fs::create_dir_all(bindings.parent().unwrap()).unwrap();
        let stamp = || guest_stamp(Language::CSharp, b"same source", Some(&kit));
        std::fs::write(&bindings, "first").unwrap();
        let first = stamp();
        std::fs::write(&bindings, "second").unwrap();
        assert_ne!(first, stamp());
        std::fs::remove_dir_all(kit).unwrap();
    }

    #[test]
    fn a_missing_toolchain_says_how_to_get_it() {
        // Isolate both search paths without changing PATH for parallel rustc tests.
        const CHILD: &str = "BLOCKLOOM_TEST_NO_SCRIPT_TOOLS";
        if std::env::var_os(CHILD).is_none() {
            let exe = std::env::current_exe().unwrap();
            let empty = exe.join("no-tools");
            let status = Command::new(exe)
                .args(["a_missing_toolchain_says_how_to_get_it", "--nocapture"])
                .env(CHILD, "1")
                .env("PATH", &empty)
                .env(TOOLS_ENV, empty)
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        for language in Language::every() {
            if language.is_rust() {
                continue;
            }
            let error = language.available().expect_err(language.name());
            assert!(error.contains(language.name()));
            assert!(error.contains(language.install_hint()));
        }
    }
}
