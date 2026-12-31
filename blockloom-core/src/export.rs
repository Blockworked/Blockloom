//! Building a game for a desktop this machine doesn't run.
//!
//! An export platform is a folder a Blockloom release publishes for each
//! desktop: its player, Rust's standard library for it and small stand-ins
//! for its system libraries to link with. With one here, the bundled rustc
//! and its own linker build scripts and blocks for that desktop, with no
//! compiler, SDK or machine of that kind. Blockloom Hub downloads them, and
//! `scripts/export-platform.py` makes them.
//!
//! Windows libraries are linked for Rust's `gnullvm` targets, whose runtime
//! files Rust publishes itself, since Microsoft's can't be passed on. A
//! script and its player only meet across a C interface, which is the same
//! for both kinds.

use crate::codegen::LOGIC_ABI_VERSION;
use crate::pack::CROSS_PACK_VERSION;
use crate::script::abi::ABI_VERSION;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The folder under the Hub's root that holds them, a folder per version.
pub const PLATFORMS_DIR: &str = "export-platforms";
/// What says a folder is a whole export platform, and for which editor.
pub const MANIFEST_FILE: &str = "export.json";
/// Names a folder of export platforms to use ahead of the Hub's.
pub const PLATFORMS_ENV: &str = "BLOCKLOOM_EXPORT_PLATFORMS";
/// The compiled engine in a platform, a folder per kind of computer that
/// links it, since it holds compiler plugins that run there.
pub const ENGINE_DIR: &str = "engine";
const FORMAT: u32 = 1;

/// A desktop each Blockloom release publishes an export platform for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Published {
    pub triple: &'static str,
    /// The Rust target scripts and blocks are compiled for.
    pub rust_target: &'static str,
    /// Roughly how much it downloads, in MiB.
    pub approx_mib: u64,
    /// The same for its engine, which engine plugins link with. A Mac's needs
    /// Apple's SDK to link, which only a Mac may use, so it has none.
    pub engine_mib: Option<u64>,
}

pub const PUBLISHED: &[Published] = &[
    Published {
        triple: "x86_64-pc-windows-msvc",
        rust_target: "x86_64-pc-windows-gnullvm",
        approx_mib: 90,
        engine_mib: Some(730),
    },
    Published {
        triple: "x86_64-unknown-linux-gnu",
        rust_target: "x86_64-unknown-linux-gnu",
        approx_mib: 105,
        engine_mib: Some(670),
    },
    Published {
        triple: "aarch64-apple-darwin",
        rust_target: "aarch64-apple-darwin",
        approx_mib: 90,
        engine_mib: None,
    },
];

pub fn published(triple: &str) -> Option<&'static Published> {
    PUBLISHED.iter().find(|platform| platform.triple == triple)
}

/// What an export platform was made for. A player only runs games from the
/// same Blockloom, and a standard library only links with its own rustc.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub version: String,
    pub target: String,
    pub rust_target: String,
    /// `rustc --version` of the toolchain its standard library is from.
    pub rustc: String,
    pub pack: u32,
    pub script_abi: u32,
    pub logic_abi: u32,
}

impl Manifest {
    /// The manifest of a platform for this build of Blockloom.
    pub fn current(triple: &str, rustc: &str) -> Result<Self, String> {
        let platform = published(triple).ok_or_else(|| {
            let known: Vec<_> = PUBLISHED.iter().map(|p| p.triple).collect();
            format!(
                "{triple} is not an export platform: use one of {}",
                known.join(", ")
            )
        })?;
        Ok(Self {
            format: FORMAT,
            version: env!("CARGO_PKG_VERSION").into(),
            target: platform.triple.into(),
            rust_target: platform.rust_target.into(),
            rustc: rustc.into(),
            pack: CROSS_PACK_VERSION,
            script_abi: ABI_VERSION,
            logic_abi: LOGIC_ABI_VERSION,
        })
    }

    /// Whether its player runs the games this editor builds.
    fn check(&self, triple: &str) -> Result<(), String> {
        let ours = Self::current(triple, &self.rustc)?;
        if *self == ours {
            return Ok(());
        }
        Err(format!(
            "The files for this platform are from another Blockloom ({}): remove it and add it again under Export platforms in Blockloom Hub",
            self.version
        ))
    }
}

/// What the player program is called on `triple`.
pub fn player_name(triple: &str) -> &'static str {
    if triple.contains("windows") {
        "blockloom-runtime.exe"
    } else {
        "blockloom-runtime"
    }
}

/// One export platform on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Platform {
    pub root: PathBuf,
    pub manifest: Manifest,
}

impl Platform {
    /// Reads the platform in `root`, or `None` when nothing is there.
    pub fn read(root: &Path, triple: &str) -> Option<Result<Self, String>> {
        let path = root.join(MANIFEST_FILE);
        let text = std::fs::read_to_string(&path).ok()?;
        Some(
            serde_json::from_str::<Manifest>(&text)
                .map_err(|e| {
                    format!(
                        "{} can't be read ({e}): add the platform again",
                        path.display()
                    )
                })
                .and_then(|manifest| {
                    manifest.check(triple)?;
                    Ok(Self {
                        root: root.to_path_buf(),
                        manifest,
                    })
                }),
        )
    }

    /// The player a game for this platform ships.
    pub fn player(&self) -> PathBuf {
        self.root
            .join("player")
            .join(player_name(&self.manifest.target))
    }

    /// Rust's own layout, with only this platform's standard library in it.
    pub fn sysroot(&self) -> PathBuf {
        self.root.join("sysroot")
    }

    /// The platform's Rust libraries, with the files to link beside them.
    fn libraries(&self) -> PathBuf {
        self.sysroot()
            .join("lib/rustlib")
            .join(&self.manifest.rust_target)
            .join("lib")
    }

    /// Whether `rustc` (its `--version`) can compile for this platform.
    pub fn accepts(&self, rustc: &str) -> Result<(), String> {
        if self.manifest.rustc == rustc {
            return Ok(());
        }
        Err(format!(
            "The files for this platform need {}, but scripts build here with {rustc}: use the Rust toolchain Blockloom ships",
            self.manifest.rustc
        ))
    }

    /// Makes `command`, a rustc run, build for this platform with the
    /// linker rustc ships.
    pub fn apply(&self, command: &mut Command) {
        command
            .arg("--target")
            .arg(&self.manifest.rust_target)
            .arg("--sysroot")
            .arg(self.sysroot())
            .args(self.link_args());
    }

    /// The rustc flags that link for this platform.
    pub fn link_args(&self) -> Vec<String> {
        let target = self.manifest.rust_target.as_str();
        // rustc looks this up in its own tools, on every host.
        let mut args = vec!["-Clinker=rust-lld".to_string()];
        if target.ends_with("apple-darwin") {
            args.push("-Clinker-flavor=ld64.lld".into());
        } else {
            args.push("-Clinker-flavor=ld.lld".into());
            // On macOS this would break the signature the linker made.
            args.push("-Cstrip=symbols".into());
        }
        if target.contains("windows") {
            args.push("-Clink-self-contained=yes".into());
            args.push("-Ctarget-feature=+crt-static".into());
        }
        args.push(format!(
            "-Lnative={}",
            self.libraries().join("self-contained").display()
        ));
        args
    }

    /// The engine to link this project's engine plugins with on this
    /// computer, when it was added.
    pub fn engine(&self) -> Option<PathBuf> {
        let folder = engine_folder(&self.root, crate::build::host()?.triple);
        folder.is_dir().then_some(folder)
    }

    /// Changes whenever a library built with this platform has to be rebuilt.
    pub fn stamp(&self) -> String {
        format!(
            "export {} {} {}\n",
            self.manifest.version, self.manifest.rust_target, self.manifest.rustc
        )
    }

    /// Errors when a file every build needs is missing.
    pub fn check_files(&self) -> Result<(), String> {
        for path in [self.player(), self.libraries().join("self-contained")] {
            if !path.exists() {
                return Err(format!(
                    "The files for this platform are incomplete ({} is missing): remove it and add it again under Export platforms in Blockloom Hub",
                    path.display()
                ));
            }
        }
        Ok(())
    }
}

/// The compiled engine a `host` computer links engine plugins with, in the
/// platform at `root`.
pub fn engine_folder(root: &Path, host: &str) -> PathBuf {
    root.join(ENGINE_DIR).join(host)
}

/// The export platform in `folder`, whichever desktop it is for.
pub fn open(folder: &Path) -> Result<Platform, String> {
    let missing = || format!("{} is not an export platform", folder.display());
    let text = std::fs::read_to_string(folder.join(MANIFEST_FILE)).map_err(|_| missing())?;
    let manifest: Manifest = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Platform::read(folder, &manifest.target).ok_or_else(missing)?
}

/// Where the Hub keeps the export platforms of one Blockloom version.
pub fn hub_folder(hub_root: &Path, version: &str) -> PathBuf {
    hub_root.join(PLATFORMS_DIR).join(version)
}

/// The export platform for `triple` this editor uses: in the folder
/// [`PLATFORMS_ENV`] names, beside the editor, or where the Hub put it.
/// `None` when there is none, an error when there is one it can't use.
pub fn find(triple: &str) -> Option<Result<Platform, String>> {
    if let Some(folder) = std::env::var_os(PLATFORMS_ENV).filter(|v| !v.is_empty()) {
        return Platform::read(&PathBuf::from(folder).join(triple), triple);
    }
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(PLATFORMS_DIR)));
    let hub = hub_folder(&crate::hub::hub_root(), env!("CARGO_PKG_VERSION"));
    beside
        .into_iter()
        .chain([hub])
        .find_map(|folder| Platform::read(&folder.join(triple), triple))
}

/// The platform to compile for `target` with, when it is another desktop
/// with one here. `None` leaves rustc's own setup for the target to it.
pub fn for_compiling(target: Option<&str>) -> Result<Option<Platform>, String> {
    let Some(platform) = target
        .filter(|triple| published(triple).is_some())
        .and_then(find)
        .transpose()?
    else {
        return Ok(None);
    };
    platform.check_files()?;
    platform.accepts(&crate::script::toolchain_version()?)?;
    Ok(Some(platform))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS: &str = "x86_64-pc-windows-msvc";

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            let name = format!("blockloom-export-{}", uuid::Uuid::new_v4());
            Self(std::env::temp_dir().join(name))
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn platform(root: &Path, triple: &str) -> Manifest {
        let manifest = Manifest::current(triple, "rustc 1.0.0").unwrap();
        std::fs::create_dir_all(root).unwrap();
        let text = serde_json::to_string(&manifest).unwrap();
        std::fs::write(root.join(MANIFEST_FILE), text).unwrap();
        manifest
    }

    #[test]
    fn a_platform_is_only_used_by_the_blockloom_it_was_made_for() {
        let temp = Temp::new();
        assert!(Platform::read(&temp.0, WINDOWS).is_none());
        assert!(open(&temp.0).unwrap_err().contains("not an export"));
        let mut manifest = platform(&temp.0, WINDOWS);
        let found = open(&temp.0).unwrap();
        assert_eq!(found.manifest, manifest);
        assert!(found.accepts("rustc 1.0.0").is_ok());
        assert!(found.accepts("rustc 1.0.1").unwrap_err().contains("ships"));
        // Named as another desktop's, or left from an older Blockloom.
        let other = Platform::read(&temp.0, "aarch64-apple-darwin").unwrap();
        assert!(other.is_err());
        manifest.version = "0.0.0-old".into();
        let text = serde_json::to_string(&manifest).unwrap();
        std::fs::write(temp.0.join(MANIFEST_FILE), text).unwrap();
        let error = Platform::read(&temp.0, WINDOWS).unwrap().unwrap_err();
        assert!(error.contains("0.0.0-old") && error.contains("add it again"));
    }

    #[test]
    fn each_desktop_links_with_the_linker_rust_ships() {
        let temp = Temp::new();
        for published in PUBLISHED {
            let root = temp.0.join(published.triple);
            platform(&root, published.triple);
            let platform = open(&root).unwrap();
            assert!(platform.check_files().unwrap_err().contains("missing"));
            std::fs::create_dir_all(platform.libraries().join("self-contained")).unwrap();
            std::fs::create_dir_all(root.join("player")).unwrap();
            std::fs::write(platform.player(), "").unwrap();
            platform.check_files().unwrap();
            let mut command = Command::new("rustc");
            platform.apply(&mut command);
            let args: Vec<_> = command.get_args().map(|a| a.to_string_lossy()).collect();
            assert_eq!(args[..2], ["--target", published.rust_target]);
            assert!(args.contains(&"-Clinker=rust-lld".into()));
            // Stripping would break the signature Apple silicon asks for.
            let mac = published.triple.ends_with("darwin");
            assert_eq!(args.contains(&"-Cstrip=symbols".into()), !mac);
            assert!(crate::build::target(published.triple).is_some());
        }
    }
}
