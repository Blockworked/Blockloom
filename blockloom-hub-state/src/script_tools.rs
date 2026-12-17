//! Optional script-language toolchains. Blockloom builds Rust scripts with
//! the toolchain it ships; every other language needs its own compiler,
//! which the Hub downloads on request into `script-tools/` in its folder,
//! shared by every installation. The versions are the ones CI builds guest
//! scripts with (`.github/workflows/ci.yml`, the `guests` job), and the
//! folders are the ones `blockloom_core::script::lang::TOOL_BIN_DIRS` puts
//! on a build's PATH.

use crate::fetch::{self, Checksum, Extract, MAX_ARCHIVE, read_remote};
use crate::oplock::OperationLock;
use crate::toolchain::install_java;
use crate::{Error, Hub, Result, read_json, write_json};
use blockloom_core::hub::SCRIPT_TOOLS_DIR;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

/// One language the Hub can add, and the toolchain parts it needs.
pub struct ScriptLanguage {
    pub id: &'static str,
    pub label: &'static str,
    pub parts: &'static [Part],
    /// Roughly how much it downloads, in MiB, for parts not yet installed.
    pub approx_mib: u64,
}

/// A folder of `script-tools/`, installed once and shared by every
/// language that needs it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    WasiSdk,
    WasmTools,
    WitBindgen,
    TinyGo,
    Go,
    Node,
    Python,
    Dotnet,
    Java,
    Gradle,
}

/// The languages, in the order the Hub lists them.
pub const LANGUAGES: &[ScriptLanguage] = &[
    ScriptLanguage {
        id: "c",
        label: "C (wasi-sdk 25)",
        parts: &[Part::WasiSdk],
        approx_mib: 110,
    },
    ScriptLanguage {
        id: "python",
        label: "Python (CPython 3.13, componentize-py 0.26)",
        parts: &[Part::Python],
        approx_mib: 50,
    },
    ScriptLanguage {
        id: "javascript",
        label: "JavaScript and TypeScript (Node.js 22)",
        parts: &[Part::Node],
        approx_mib: 30,
    },
    ScriptLanguage {
        id: "go",
        label: "Go (Go 1.27, TinyGo 0.45, wasm-tools)",
        parts: &[Part::Go, Part::TinyGo, Part::WasmTools],
        approx_mib: 260,
    },
    ScriptLanguage {
        id: "csharp",
        label: "C# (.NET 10 SDK, wit-bindgen, wasi-sdk 25)",
        parts: &[Part::Dotnet, Part::WitBindgen, Part::WasiSdk],
        approx_mib: 340,
    },
    ScriptLanguage {
        id: "kotlin",
        label: "Kotlin (Java 21, Gradle 8.14, wasm-tools)",
        parts: &[Part::Java, Part::Gradle, Part::WasmTools],
        approx_mib: 330,
    },
];

const WASI_SDK: &str = "25";
const WASM_TOOLS: &str = "1.264.0";
const WIT_BINDGEN: &str = "0.40.0";
const TINYGO: &str = "0.45.0";
const GO: &str = "1.27.5";
const NODE: &str = "22.24.0";
const PYTHON_BUILD: &str = "20250317";
const PYTHON: &str = "3.13.2";
const COMPONENTIZE_PY: &str = "0.26.0";
/// The .NET channel: the newest SDK in it, as CI's `10.0.x`.
const DOTNET: &str = "10.0";
const JAVA: &str = "21";
const GRADLE: &str = "8.14.3";

/// The file in each part's folder that says it is whole, and which version.
const MARKER: &str = ".blockloom-script-tool.json";

/// The machines the Hub has toolchains for. The guest kit's build scripts
/// run under bash, so Windows isn't one yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Host {
    LinuxX64,
    LinuxArm64,
    MacX64,
    MacArm64,
}

impl Host {
    pub const ALL: [Host; 4] = [
        Host::LinuxX64,
        Host::LinuxArm64,
        Host::MacX64,
        Host::MacArm64,
    ];

    /// This machine, when the Hub has toolchains for it.
    pub fn current() -> Option<Host> {
        let arm = cfg!(target_arch = "aarch64");
        let x64 = cfg!(target_arch = "x86_64");
        if cfg!(target_os = "linux") {
            return if x64 {
                Some(Host::LinuxX64)
            } else {
                arm.then_some(Host::LinuxArm64)
            };
        }
        if cfg!(target_os = "macos") {
            return if x64 {
                Some(Host::MacX64)
            } else {
                arm.then_some(Host::MacArm64)
            };
        }
        None
    }

    /// `linux-amd64`, as Go and TinyGo name their builds.
    fn go_name(self) -> &'static str {
        match self {
            Host::LinuxX64 => "linux-amd64",
            Host::LinuxArm64 => "linux-arm64",
            Host::MacX64 => "darwin-amd64",
            Host::MacArm64 => "darwin-arm64",
        }
    }

    /// `linux-x64`, as .NET names its runtimes.
    fn dotnet_rid(self) -> &'static str {
        match self {
            Host::LinuxX64 => "linux-x64",
            Host::LinuxArm64 => "linux-arm64",
            Host::MacX64 => "osx-x64",
            Host::MacArm64 => "osx-arm64",
        }
    }
}

/// Where to get one download, and how to know it is the right file.
#[derive(Clone, Debug, PartialEq)]
pub struct Artifact {
    pub url: String,
    pub sha256: &'static str,
    pub size: Option<u64>,
}

/// A download whose checksum is fixed here, at the file CI uses.
fn pinned(url: String, sha256: &'static str, size: Option<u64>) -> Artifact {
    Artifact { url, sha256, size }
}

impl Part {
    pub const ALL: [Part; 10] = [
        Part::WasiSdk,
        Part::WasmTools,
        Part::WitBindgen,
        Part::TinyGo,
        Part::Go,
        Part::Node,
        Part::Python,
        Part::Dotnet,
        Part::Java,
        Part::Gradle,
    ];

    /// Its folder in `script-tools/`.
    pub fn folder(self) -> &'static str {
        match self {
            Part::WasiSdk => "wasi-sdk",
            Part::WasmTools => "wasm-tools",
            Part::WitBindgen => "wit-bindgen",
            Part::TinyGo => "tinygo",
            Part::Go => "go",
            Part::Node => "node",
            Part::Python => "python",
            Part::Dotnet => "dotnet",
            Part::Java => "java",
            Part::Gradle => "gradle",
        }
    }

    /// The version its marker has to name for it to count as installed.
    pub fn version(self) -> String {
        match self {
            Part::WasiSdk => WASI_SDK.to_string(),
            Part::WasmTools => WASM_TOOLS.to_string(),
            Part::WitBindgen => WIT_BINDGEN.to_string(),
            Part::TinyGo => TINYGO.to_string(),
            Part::Go => GO.to_string(),
            Part::Node => NODE.to_string(),
            Part::Python => format!("{PYTHON}+componentize-py-{COMPONENTIZE_PY}"),
            Part::Dotnet => DOTNET.to_string(),
            Part::Java => JAVA.to_string(),
            Part::Gradle => GRADLE.to_string(),
        }
    }

    /// The archive whose checksum is pinned here, for the parts that have
    /// one. Go, Gradle and .NET publish their checksums beside each
    /// download instead, read at install time; Java comes from Adoptium's
    /// catalog as the Android tools do.
    pub fn pinned_archive(self, host: Host) -> Option<Artifact> {
        use Host::*;
        Some(match self {
            Part::WasiSdk => {
                let (name, sha, size) = match host {
                    LinuxX64 => (
                        "x86_64-linux",
                        "52640dde13599bf127a95499e61d6d640256119456d1af8897ab6725bcf3d89c",
                        114450290,
                    ),
                    LinuxArm64 => (
                        "arm64-linux",
                        "47fccad8b2498f2239e05e1115c3ffc652bf37e7de2f88fb64b2d663c976ce2d",
                        115160800,
                    ),
                    MacX64 => (
                        "x86_64-macos",
                        "55e3ff3fee1a15678a16eeccba0129276c9f6be481bc9c283e7f9f65bf055c11",
                        105882293,
                    ),
                    MacArm64 => (
                        "arm64-macos",
                        "e1e529ea226b1db0b430327809deae9246b580fa3cae32d31c82dfe770233587",
                        104133504,
                    ),
                };
                pinned(
                    format!(
                        "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-{WASI_SDK}/wasi-sdk-{WASI_SDK}.0-{name}.tar.gz"
                    ),
                    sha,
                    Some(size),
                )
            }
            Part::WasmTools => {
                let (sha, size) = match host {
                    LinuxX64 => (
                        "cd8f0476b2cf39b5ea938b1617cfd26b288323049ba623db111b49da718fd4a1",
                        6095953,
                    ),
                    LinuxArm64 => (
                        "1646cc35fb7c740c466595608588ee82e98b09f46b3976c6c79340c942df5bda",
                        6159610,
                    ),
                    MacX64 => (
                        "e020bcf6662325d98a3d95ada4650e8195aad2e466458b08d967b75ca02e8192",
                        5773261,
                    ),
                    MacArm64 => (
                        "d62e818727b3ee2d7c90835ab8cf6f0c5aea3eb14e02ea883dc8332b8ee6a3f1",
                        5325808,
                    ),
                };
                pinned(
                    format!(
                        "https://github.com/bytecodealliance/wasm-tools/releases/download/v{WASM_TOOLS}/wasm-tools-{WASM_TOOLS}-{}.tar.gz",
                        rust_style(host)
                    ),
                    sha,
                    Some(size),
                )
            }
            Part::WitBindgen => {
                let (sha, size) = match host {
                    LinuxX64 => (
                        "e8d2ebb3384f4bd63f66c4e04f03a98bd2d14cc699aa23886be81eaa9f17dbb4",
                        3567658,
                    ),
                    LinuxArm64 => (
                        "6a0501e027a9fd0cf3ab420c935a2d5ed5108e95cc438d3ad858842c15a8667e",
                        3372854,
                    ),
                    MacX64 => (
                        "9a88353120edf2835c3deacccc200c40b9e40789bfed9c453aa8d508745a4a2f",
                        3359935,
                    ),
                    MacArm64 => (
                        "1a2c841d485fe3ae41b914a9f18dfd5d8dfe8eeb249aa2480ac03e27bf9bf295",
                        3199606,
                    ),
                };
                pinned(
                    format!(
                        "https://github.com/bytecodealliance/wit-bindgen/releases/download/v{WIT_BINDGEN}/wit-bindgen-{WIT_BINDGEN}-{}.tar.gz",
                        rust_style(host)
                    ),
                    sha,
                    Some(size),
                )
            }
            Part::TinyGo => {
                let (sha, size) = match host {
                    LinuxX64 => (
                        "a8557e525b8b125b02ca52b6ece5ec3bd9bda8e6d9a04321a3b3a9c5c82bc8a8",
                        188892242,
                    ),
                    LinuxArm64 => (
                        "20884c786bd891a6dc7f195d9fd71ddf2a9554039a039d9d5b986667cfb81576",
                        183539176,
                    ),
                    MacX64 => (
                        "75b73c69374a6a71b2e21dedd5d244bb3a8c2fd680c3df2fa5c2576319501979",
                        168147981,
                    ),
                    MacArm64 => (
                        "3feb25a3f5c0a9f95351724bd587611ff80fba29a6e26100d777ff8fe5c513a7",
                        165364457,
                    ),
                };
                pinned(
                    format!(
                        "https://github.com/tinygo-org/tinygo/releases/download/v{TINYGO}/tinygo{TINYGO}.{}.tar.gz",
                        host.go_name()
                    ),
                    sha,
                    Some(size),
                )
            }
            Part::Node => {
                let (name, sha) = match host {
                    LinuxX64 => (
                        "linux-x64",
                        "041b90ba23e6cdf953295aa9eb437e4eba1e161eb492d52b63c1860ae428a463",
                    ),
                    LinuxArm64 => (
                        "linux-arm64",
                        "c43161714546e5d65752727747aa2cec49248b03429bc26d406a8c1b097cee85",
                    ),
                    MacX64 => (
                        "darwin-x64",
                        "c31d8e8e0312aa534472f9bbc08745cc00df11ec32038a29a52c34a486478741",
                    ),
                    MacArm64 => (
                        "darwin-arm64",
                        "3c50870c74752340f1413be9b5005f1b1d71dbbe8e1a890a9425568614a75b5b",
                    ),
                };
                pinned(
                    format!("https://nodejs.org/dist/v{NODE}/node-v{NODE}-{name}.tar.gz"),
                    sha,
                    None,
                )
            }
            Part::Python => {
                let (triple, sha) = match host {
                    LinuxX64 => (
                        "x86_64-unknown-linux-gnu",
                        "db011f0cd29cab2291584958f4e2eb001b0e6051848d89b38a2dc23c5c54e512",
                    ),
                    LinuxArm64 => (
                        "aarch64-unknown-linux-gnu",
                        "9c67260446fee6ea706dad577a0b32936c63f449c25d66e4383d5846b2ab2e36",
                    ),
                    MacX64 => (
                        "x86_64-apple-darwin",
                        "ee4526e84b5ce5b11141c50060b385320f2773616249a741f90c96d460ce8e8f",
                    ),
                    MacArm64 => (
                        "aarch64-apple-darwin",
                        "faa44274a331eb39786362818b21b3a4e74514e8805000b20b0e55c590cecb94",
                    ),
                };
                pinned(
                    format!(
                        "https://github.com/astral-sh/python-build-standalone/releases/download/{PYTHON_BUILD}/cpython-{PYTHON}+{PYTHON_BUILD}-{triple}-install_only.tar.gz"
                    ),
                    sha,
                    None,
                )
            }
            Part::Go | Part::Dotnet | Part::Java | Part::Gradle => return None,
        })
    }
}

/// `x86_64-linux`, as the Bytecode Alliance names its builds.
fn rust_style(host: Host) -> &'static str {
    match host {
        Host::LinuxX64 => "x86_64-linux",
        Host::LinuxArm64 => "aarch64-linux",
        Host::MacX64 => "x86_64-macos",
        Host::MacArm64 => "aarch64-macos",
    }
}

/// The componentize-py wheel for `host`, pinned to the file PyPI serves.
fn componentize_py_wheel(host: Host) -> (String, Artifact) {
    let (tag, path, sha, size) = match host {
        Host::LinuxX64 => (
            "manylinux_2_28_x86_64",
            "e8/b3/1564b761382354c1fad20b6d54340538e72d0bb39a863dfaaa4cbff964e3",
            "2716383b602e7300a12f778707d84a2802e48c002f9e6350c12dfb48a7713523",
            26582545,
        ),
        Host::LinuxArm64 => (
            "manylinux_2_28_aarch64",
            "ce/8d/d6b62e21c7d278ee77dac27cc4cc8e7eaf8e2e70d391e8c190c1f70045bb",
            "17e7cf34a3b8f0e557879f29b972f46e2d8a2106c44ff2f8ddb6a11798612c2a",
            26684333,
        ),
        Host::MacX64 => (
            "macosx_10_12_x86_64",
            "21/9e/0e5a4dca1b6a0c069796e93524ab1bbfe99f5a8621b66d8834620caae7ca",
            "6465b9155d879dde3e90411e7350d0c0c7b83175aa16a143056463c45b619b7b",
            25248708,
        ),
        Host::MacArm64 => (
            "macosx_11_0_arm64",
            "af/a2/5b060a8e6f2a66ce47dc7206cb1b2fde0e1ac1e53937ba048c306686b754",
            "d9d886c6c54328bf0d75ac9bcaa0f03fd99e14e709f30e56ccec61192524df50",
            24257290,
        ),
    };
    let file = format!("componentize_py-{COMPONENTIZE_PY}-cp39-abi3-{tag}.whl");
    let url = format!("https://files.pythonhosted.org/packages/{path}/{file}");
    (file, pinned(url, sha, Some(size)))
}

/// The first word of a published checksum file, which must be one hex
/// digest of `kind`.
fn published_checksum(url: &str, kind: Checksum) -> Result<String> {
    let text = String::from_utf8(read_remote(url, 4096)?)
        .map_err(|_| Error::new(format!("{url} is not a checksum file")))?;
    let digest = text.split_whitespace().next().unwrap_or("").to_lowercase();
    if digest.len() != kind.length() || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::new(format!("{url} is not a checksum file")));
    }
    Ok(digest)
}

/// The newest .NET SDK of [`DOTNET`] for `host`, from Microsoft's release
/// metadata, with the SHA-512 Microsoft publishes for it.
fn dotnet_sdk(host: Host) -> Result<(String, String, String)> {
    let url = format!(
        "https://builds.dotnet.microsoft.com/dotnet/release-metadata/{DOTNET}/releases.json"
    );
    let data: Value = serde_json::from_slice(&read_remote(&url, 16 * 1024 * 1024)?)?;
    let latest = data["latest-sdk"]
        .as_str()
        .filter(|v| v.starts_with(&format!("{DOTNET}.")))
        .ok_or_else(|| Error::new(format!("The .NET {DOTNET} release list names no SDK")))?;
    let wanted = format!("dotnet-sdk-{}.tar.gz", host.dotnet_rid());
    let sdks = data["releases"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|release| {
            std::iter::once(&release["sdk"]).chain(release["sdks"].as_array().into_iter().flatten())
        });
    for sdk in sdks {
        if sdk["version"].as_str() != Some(latest) {
            continue;
        }
        let file = sdk["files"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|f| f["name"].as_str() == Some(wanted.as_str()));
        let Some(file) = file else { continue };
        let link = file["url"].as_str().unwrap_or("");
        let from_microsoft = url::Url::parse(link).is_ok_and(|u| {
            u.scheme() == "https"
                && u.host_str().is_some_and(|h| {
                    h == "builds.dotnet.microsoft.com"
                        || h == "dotnetcli.azureedge.net"
                        || h == "download.visualstudio.microsoft.com"
                })
        });
        if !from_microsoft {
            return Err(Error::new(".NET SDK must come from Microsoft"));
        }
        let hash = file["hash"].as_str().unwrap_or("").to_lowercase();
        return Ok((latest.to_string(), link.to_string(), hash));
    }
    Err(Error::new(format!(
        "Microsoft lists no .NET SDK {latest} download for {}",
        host.dotnet_rid()
    )))
}

/// Whether `folder` holds a whole part of `version`.
fn holds(folder: &Path, version: &str) -> bool {
    read_json(&folder.join(MARKER)).is_ok_and(|marker| marker["version"] == version)
}

/// Downloads `artifact` into `temporary` and unpacks it, answering the
/// folder that holds the tool: the archive's one top folder, or the whole
/// unpacked tree when it has several.
fn unpack(
    url: &str,
    checksum: &str,
    size: Option<u64>,
    kind: Checksum,
    temporary: &Path,
    name: &str,
) -> Result<PathBuf> {
    let path = fetch::secure_url(url)?.path().to_string();
    let format = if path.ends_with(".zip") {
        "zip"
    } else if path.ends_with(".tar.xz") {
        "tar.xz"
    } else {
        "tar.gz"
    };
    let archive = temporary.join(format!("{name}.{format}"));
    fetch::download(url, &archive, checksum, size, MAX_ARCHIVE, kind)?;
    let output = temporary.join(name);
    fetch::extract(&archive, &output, format, Extract::tool())?;
    let _ = std::fs::remove_file(&archive);
    let entries: Vec<PathBuf> = std::fs::read_dir(&output)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n != "__MACOSX"))
        .collect();
    match entries.as_slice() {
        [only] if only.is_dir() => Ok(only.clone()),
        _ => Ok(output),
    }
}

/// Downloads one part into `root`, unless it is already there. The part is
/// unpacked beside `root`, moved into place, finished there (pip and
/// `dotnet workload` write absolute paths) and marked last, so a folder
/// without its marker is never taken for a whole one.
fn install_part(part: Part, root: &Path, host: Host, cache: &Path) -> Result<()> {
    let version = part.version();
    let destination = root.join(part.folder());
    if holds(&destination, &version) {
        return Ok(());
    }
    std::fs::create_dir_all(root)?;
    let temporary = tempfile::Builder::new()
        .prefix(".download-")
        .tempdir_in(root)?;
    eprintln!("Downloading {} {version}...", part.folder());
    let staged = match part {
        Part::Go => {
            let url = format!("https://dl.google.com/go/go{GO}.{}.tar.gz", host.go_name());
            let sha = published_checksum(&format!("{url}.sha256"), Checksum::Sha256)?;
            unpack(&url, &sha, None, Checksum::Sha256, temporary.path(), "go")?
        }
        Part::Gradle => {
            let url = format!("https://services.gradle.org/distributions/gradle-{GRADLE}-bin.zip");
            let sha = published_checksum(&format!("{url}.sha256"), Checksum::Sha256)?;
            unpack(
                &url,
                &sha,
                None,
                Checksum::Sha256,
                temporary.path(),
                "gradle",
            )?
        }
        Part::Dotnet => {
            let (sdk, url, sha) = dotnet_sdk(host)?;
            eprintln!("Downloading the .NET SDK {sdk}...");
            unpack(
                &url,
                &sha,
                None,
                Checksum::Sha512,
                temporary.path(),
                "dotnet",
            )?
        }
        Part::Java => {
            let folder = temporary.path().join("java");
            install_java(JAVA, &folder, temporary.path(), Some(cache))?;
            folder
        }
        _ => {
            let artifact = part
                .pinned_archive(host)
                .ok_or_else(|| Error::new(format!("No pinned {} download", part.folder())))?;
            unpack(
                &artifact.url,
                artifact.sha256,
                artifact.size,
                Checksum::Sha256,
                temporary.path(),
                part.folder(),
            )?
        }
    };
    if destination.exists() {
        std::fs::remove_dir_all(&destination)?;
    }
    std::fs::rename(&staged, &destination)?;
    if let Err(error) = finish(part, &destination, host, temporary.path()) {
        let _ = std::fs::remove_dir_all(&destination);
        return Err(error);
    }
    write_json(
        &destination.join(MARKER),
        &json!({"version": version, "host": format!("{host:?}")}),
    )
}

/// The steps a part needs in its final folder after unpacking.
fn finish(part: Part, folder: &Path, host: Host, temporary: &Path) -> Result<()> {
    match part {
        Part::Node => relink_node(folder),
        Part::Python => {
            let python = folder.join("bin/python3");
            let has_pip = Command::new(&python)
                .args(["-m", "pip", "--version"])
                .output()
                .is_ok_and(|o| o.status.success());
            if !has_pip {
                run(Command::new(&python).args(["-m", "ensurepip", "--default-pip"]))?;
            }
            let (file, wheel) = componentize_py_wheel(host);
            let path = temporary.join(&file);
            fetch::download(
                &wheel.url,
                &path,
                wheel.sha256,
                wheel.size,
                MAX_ARCHIVE,
                Checksum::Sha256,
            )?;
            run(Command::new(&python)
                .args([
                    "-m",
                    "pip",
                    "install",
                    "--no-deps",
                    "--no-index",
                    "--disable-pip-version-check",
                    "--no-warn-script-location",
                ])
                .arg(&path))
        }
        Part::Dotnet => {
            let home = folder.join(".home");
            std::fs::create_dir_all(&home)?;
            run(Command::new(folder.join("dotnet"))
                .args(["workload", "install", "wasi-experimental"])
                .env("DOTNET_ROOT", folder)
                .env("DOTNET_CLI_HOME", &home)
                .env("DOTNET_NOLOGO", "1"))
        }
        _ => Ok(()),
    }
}

/// Node's `npm`, `npx` and `corepack` are links into `lib/node_modules`,
/// and run from there; the unpacker copies a link's target in its place,
/// which breaks their relative imports, so they are linked again.
fn relink_node(folder: &Path) -> Result<()> {
    for (name, target) in [
        ("npm", "../lib/node_modules/npm/bin/npm-cli.js"),
        ("npx", "../lib/node_modules/npm/bin/npx-cli.js"),
        ("corepack", "../lib/node_modules/corepack/dist/corepack.js"),
    ] {
        let link = folder.join("bin").join(name);
        if !folder.join("bin").join(target).is_file() {
            continue;
        }
        let _ = std::fs::remove_file(&link);
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, &link)?;
    }
    Ok(())
}

fn run(command: &mut Command) -> Result<()> {
    let output = command.output()?;
    if output.status.success() {
        return Ok(());
    }
    let mut said = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if said.is_empty() {
        said = String::from_utf8_lossy(&output.stdout).trim().to_string();
    }
    Err(Error::new(format!(
        "{:?} failed: {said}",
        command.get_program()
    )))
}

fn language(id: &str) -> Result<&'static ScriptLanguage> {
    LANGUAGES
        .iter()
        .find(|l| l.id == id)
        .ok_or_else(|| Error::new(format!("Unknown script language: {id}")))
}

impl Hub {
    /// The shared folder script toolchains go into.
    pub fn script_tools_dir(&self) -> PathBuf {
        self.root.join(SCRIPT_TOOLS_DIR)
    }

    /// The script languages the Hub can add, and which are installed.
    pub fn script_languages(&self) -> Result<Value> {
        let root = self.script_tools_dir();
        let rows: Vec<Value> = LANGUAGES
            .iter()
            .map(|l| {
                let installed = l
                    .parts
                    .iter()
                    .all(|p| holds(&root.join(p.folder()), &p.version()));
                json!({"id": l.id, "label": l.label, "approx_mib": l.approx_mib,
                       "installed": installed,
                       "parts": l.parts.iter().map(|p| p.folder()).collect::<Vec<_>>()})
            })
            .collect();
        Ok(
            json!({"languages": rows, "supported": Host::current().is_some(),
                  "folder": root.to_string_lossy()}),
        )
    }

    /// Downloads every part a script language needs into the shared folder.
    pub fn add_script_language(&self, id: &str) -> Result<Value> {
        let language = language(id)?;
        let host = Host::current().ok_or_else(|| {
            Error::new(
                "Blockloom Hub downloads script toolchains on Linux and macOS only; on this machine install them yourself",
            )
        })?;
        let _lock = OperationLock::acquire(&self.root)?;
        let root = self.script_tools_dir();
        for part in language.parts {
            install_part(*part, &root, host, &self.tool_cache_dir())?;
        }
        self.script_languages()
    }

    /// Removes a script language's parts that no other installed language
    /// still needs.
    pub fn remove_script_language(&self, id: &str) -> Result<Value> {
        let language = language(id)?;
        let _lock = OperationLock::acquire(&self.root)?;
        let root = self.script_tools_dir();
        let kept: Vec<Part> = LANGUAGES
            .iter()
            .filter(|other| other.id != id)
            .filter(|other| {
                other
                    .parts
                    .iter()
                    .all(|p| holds(&root.join(p.folder()), &p.version()))
            })
            .flat_map(|other| other.parts.iter().copied())
            .collect();
        for part in language.parts {
            let folder = root.join(part.folder());
            if !kept.contains(part) && folder.exists() {
                std::fs::remove_dir_all(&folder)?;
            }
        }
        self.script_languages()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::Digest;

    fn tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(vec![]);
        for (name, data) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, name, *data).unwrap();
        }
        let tar = builder.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        gz.finish().unwrap()
    }

    fn sha(data: &[u8]) -> String {
        sha2::Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn serve(routes: Vec<(String, Vec<u8>)>) {
        fetch::fake_network(move |url, _| {
            let body = routes
                .iter()
                .find(|(u, _)| u == url)
                .map(|(_, b)| b.clone())
                .ok_or_else(|| format!("not found: {url}"))?;
            Ok(fetch::Remote {
                status: 200,
                content_range: None,
                body: Box::new(std::io::Cursor::new(body)),
            })
        });
    }

    #[test]
    fn every_part_has_a_download_for_every_host() {
        for host in Host::ALL {
            for part in Part::ALL {
                let Some(artifact) = part.pinned_archive(host) else {
                    assert!(matches!(
                        part,
                        Part::Go | Part::Dotnet | Part::Java | Part::Gradle
                    ));
                    continue;
                };
                let url = fetch::secure_url(&artifact.url).unwrap();
                assert!(
                    matches!(url.host_str(), Some("github.com" | "nodejs.org")),
                    "{}",
                    artifact.url
                );
                assert_eq!(artifact.sha256.len(), 64);
                let version = match part {
                    Part::Python => PYTHON.to_string(),
                    other => other.version(),
                };
                assert!(artifact.url.contains(&version), "{}", artifact.url);
            }
            let (file, wheel) = componentize_py_wheel(host);
            assert!(wheel.url.ends_with(&file));
            assert!(file.starts_with(&format!("componentize_py-{COMPONENTIZE_PY}-")));
        }
        assert_eq!(
            Part::TinyGo.pinned_archive(Host::MacArm64).unwrap().url,
            "https://github.com/tinygo-org/tinygo/releases/download/v0.45.0/tinygo0.45.0.darwin-arm64.tar.gz"
        );
        assert_eq!(
            Part::WasiSdk.pinned_archive(Host::LinuxArm64).unwrap().url,
            "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-25/wasi-sdk-25.0-arm64-linux.tar.gz"
        );
    }

    #[test]
    fn every_language_names_parts_the_editor_searches() {
        for language in LANGUAGES {
            assert!(!language.parts.is_empty());
            for part in language.parts {
                assert!(
                    blockloom_core::script::lang::TOOL_BIN_DIRS
                        .iter()
                        .any(|dir| dir.split('/').next() == Some(part.folder())),
                    "{}",
                    part.folder()
                );
            }
        }
    }

    #[test]
    fn a_part_is_installed_once_its_marker_names_its_version() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("wasm-tools");
        assert!(!holds(&folder, WASM_TOOLS));
        std::fs::create_dir_all(&folder).unwrap();
        assert!(!holds(&folder, WASM_TOOLS));
        write_json(&folder.join(MARKER), &json!({"version": "1.0.0"})).unwrap();
        assert!(!holds(&folder, WASM_TOOLS));
        write_json(&folder.join(MARKER), &json!({"version": WASM_TOOLS})).unwrap();
        assert!(holds(&folder, WASM_TOOLS));
    }

    #[test]
    fn a_checksum_file_must_hold_one_digest() {
        let good = "a".repeat(64);
        serve(vec![
            (
                "https://example.com/good.sha256".into(),
                format!("{good}  go.tar.gz\n").into_bytes(),
            ),
            ("https://example.com/bad.sha256".into(), b"<html>".to_vec()),
        ]);
        assert_eq!(
            published_checksum("https://example.com/good.sha256", Checksum::Sha256).unwrap(),
            good
        );
        assert!(published_checksum("https://example.com/bad.sha256", Checksum::Sha256).is_err());
    }

    #[test]
    fn the_newest_dotnet_sdk_comes_from_microsofts_release_list() {
        let hash = "b".repeat(128);
        let list = json!({
            "latest-sdk": "10.0.200",
            "releases": [
                {"sdk": {"version": "10.0.200", "files": [
                    {"name": "dotnet-sdk-linux-x64.tar.gz",
                     "url": "https://builds.dotnet.microsoft.com/dotnet/Sdk/10.0.200/dotnet-sdk-10.0.200-linux-x64.tar.gz",
                     "hash": hash},
                    {"name": "dotnet-sdk-osx-arm64.tar.gz",
                     "url": "https://example.com/dotnet.tar.gz", "hash": hash}
                ]}},
                {"sdk": {"version": "10.0.100", "files": []}}
            ]
        });
        serve(vec![(
            "https://builds.dotnet.microsoft.com/dotnet/release-metadata/10.0/releases.json".into(),
            serde_json::to_vec(&list).unwrap(),
        )]);
        let (version, url, sha) = dotnet_sdk(Host::LinuxX64).unwrap();
        assert_eq!(version, "10.0.200");
        assert!(url.ends_with("dotnet-sdk-10.0.200-linux-x64.tar.gz"));
        assert_eq!(sha, hash);
        let elsewhere = dotnet_sdk(Host::MacArm64).unwrap_err();
        assert!(elsewhere.to_string().contains("Microsoft"), "{elsewhere}");
        assert!(dotnet_sdk(Host::LinuxArm64).is_err());
    }

    #[test]
    fn a_part_unpacks_into_its_folder_and_is_marked_last() {
        let archive = tar_gz(&[
            ("gradle-8.14.3/bin/gradle", b"#!/bin/sh\necho gradle\n"),
            ("gradle-8.14.3/lib/a.jar", b"jar"),
        ]);
        let url = "https://example.com/gradle.tar.gz";
        serve(vec![(url.into(), archive.clone())]);
        let root = tempfile::tempdir().unwrap();
        let temporary = tempfile::tempdir().unwrap();
        let staged = unpack(
            url,
            &sha(&archive),
            Some(archive.len() as u64),
            Checksum::Sha256,
            temporary.path(),
            "gradle",
        )
        .unwrap();
        assert!(staged.join("bin/gradle").is_file());
        let destination = root.path().join("gradle");
        std::fs::rename(&staged, &destination).unwrap();
        assert!(destination.join("lib/a.jar").is_file());
    }

    #[test]
    fn the_hub_lists_languages_and_removes_only_unshared_parts() {
        let root = tempfile::tempdir().unwrap();
        let hub = Hub::new(
            Some(root.path().to_path_buf()),
            Some(root.path().join("p.json")),
        );
        let tools = hub.script_tools_dir();
        for part in [
            Part::Go,
            Part::TinyGo,
            Part::WasmTools,
            Part::Java,
            Part::Gradle,
        ] {
            let folder = tools.join(part.folder());
            std::fs::create_dir_all(&folder).unwrap();
            write_json(&folder.join(MARKER), &json!({"version": part.version()})).unwrap();
        }
        let listed = hub.script_languages().unwrap();
        let installed = |listed: &Value, id: &str| {
            listed["languages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|l| l["id"] == id)
                .unwrap()["installed"]
                .as_bool()
                .unwrap()
        };
        assert!(installed(&listed, "go"));
        assert!(installed(&listed, "kotlin"));
        assert!(!installed(&listed, "python"));
        let after = hub.remove_script_language("go").unwrap();
        assert!(!installed(&after, "go"));
        assert!(installed(&after, "kotlin"));
        assert!(!tools.join("go").exists());
        assert!(!tools.join("tinygo").exists());
        assert!(tools.join("wasm-tools").exists(), "Kotlin still needs it");
        assert!(hub.add_script_language("fortran").is_err());
    }
}
