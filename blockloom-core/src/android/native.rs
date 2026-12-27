//! Verify native imports before producing an APK or any Play split.
use super::{ARM64_TRIPLE, AppConfig, EMULATOR_TRIPLE, MIN_SDK, exe, host_tag, ndk_dir, run_tool};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const PLAYER: &str = "libblockloom_runtime.so";
const CPP: &str = "libc++_shared.so";

#[derive(Default)]
struct Libraries {
    system: BTreeMap<String, String>,
    shipped: BTreeSet<(String, String)>,
}

impl Libraries {
    fn register(&mut self, abi: &str, name: &str) -> Result<(), String> {
        if self.system.contains_key(name)
            || name == CPP
            || !self.shipped.insert((abi.to_owned(), name.to_owned()))
        {
            return Err(format!(
                "Conflicting {abi} library {name}: rename the script or plugin and rebuild"
            ));
        }
        Ok(())
    }

    fn dependencies(&self, abi: &str, text: &str) -> Result<bool, String> {
        let mut cpp = false;
        for row in text.lines().filter(|line| line.contains("(NEEDED)")) {
            let name = row
                .split_once('[')
                .and_then(|(_, s)| s.split_once(']'))
                .map(|(name, _)| name)
                .ok_or("Unreadable native imports: check the Android NDK installation")?;
            if name == CPP {
                cpp = true;
            } else if let Some(api) = self.system.get(name) {
                if !matches!(api.parse::<u32>(), Ok(min) if min <= MIN_SDK) {
                    return Err(format!(
                        "{name} requires API {api}: rebuild against Android API {MIN_SDK}"
                    ));
                }
            } else if !self.shipped.contains(&(abi.to_owned(), name.to_owned())) {
                return Err(format!(
                    "Missing {abi} dependency {name}: link it statically or supply a self-contained player"
                ));
            }
        }
        Ok(cpp)
    }
}

fn check_versions(text: &str, abi: &str) -> Result<(), String> {
    let missing = || {
        format!(
            "Missing {abi} player versions: install the Android players for this editor or rebuild the runtime"
        )
    };
    let row = text
        .split_once("Hex dump of section '.blockloom.abi':")
        .and_then(|(_, dump)| dump.trim_start().lines().next())
        .ok_or_else(missing)?;
    let mut words = row.split_whitespace().skip(1);
    let names = [
        "script ABI",
        "compiled blocks ABI",
        "game pack format",
        "plugin ABI",
    ];
    for (name, expected) in names.into_iter().zip(super::PLAYER_ABI) {
        // llvm-readelf prints bytes in file order. Both Android targets are little-endian.
        let word = words.next().filter(|w| w.len() == 8).ok_or_else(missing)?;
        let actual = u32::from_str_radix(word, 16)
            .map_err(|_| missing())?
            .swap_bytes();
        if actual != expected {
            return Err(format!(
                "The {abi} player uses {name} {actual}, expected {expected}: install matching Android players or rebuild the runtime"
            ));
        }
    }
    Ok(())
}

fn check_player(text: &str, abi: &str, multiplayer: bool, headset: bool) -> Result<(), String> {
    let exports = |name| {
        text.lines().any(|line| {
            !line.split_whitespace().any(|field| field == "UND")
                && line.split_whitespace().last() == Some(name)
        })
    };
    if !exports("ANativeActivity_onCreate") {
        return Err(
            "NativeActivity entry point missing: rebuild the Android player with the Android NDK"
                .into(),
        );
    }
    if multiplayer && !exports("BLOCKLOOM_ANDROID_MULTIPLAYER") {
        return Err(format!(
            "The {abi} player lacks multiplayer: install the matching players or rebuild with the multiplayer feature"
        ));
    }
    if headset && !exports("BLOCKLOOM_ANDROID_OPENXR") {
        return Err(format!(
            "The {abi} player lacks OpenXR: install the matching players or rebuild with the xr feature"
        ));
    }
    check_versions(text, abi)
}

pub(crate) fn prepare(
    files: &mut Vec<(String, PathBuf)>,
    config: &AppConfig,
    multiplayer: bool,
    headset: bool,
) -> Result<(), String> {
    let ndk = ndk_dir(config);
    let prebuilt = ndk.join("toolchains/llvm/prebuilt").join(host_tag());
    let reader = prebuilt.join("bin").join(exe("llvm-readelf"));
    let metadata = std::fs::read(ndk.join("meta/system_libs.json"))
        .map_err(|e| format!("Missing NDK system library list ({e}): reinstall the Android NDK"))?;
    let mut libraries = Libraries {
        system: serde_json::from_slice(&metadata)
            .map_err(|_| "Invalid system library list: check the Android NDK version")?,
        ..Default::default()
    };
    let mut abis = BTreeSet::new();
    for (abi, path) in files.iter() {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("Invalid library name: rebuild the native libraries")?;
        if abis.insert(abi.clone()) && name != PLAYER {
            return Err(format!(
                "Missing {abi} player: supply {PLAYER} for this target"
            ));
        }
        libraries.register(abi, name)?;
    }
    let mut needed = BTreeSet::new();
    for (abi, path) in files.iter() {
        let player = path.file_name().is_some_and(|name| name == PLAYER);
        let mut args = vec!["-hlWd".into(), "--dyn-syms".into()];
        if player {
            args.push("--hex-dump=.blockloom.abi".into());
        }
        args.push(path.display().to_string());
        let text = run_tool(&reader, &args)?;
        inspect_headers(&text, abi).map_err(|e| format!("{}: {e}", path.display()))?;
        if player {
            check_player(&text, abi, multiplayer, headset)?;
        }
        if libraries
            .dependencies(abi, &text)
            .map_err(|e| format!("{}: {e}", path.display()))?
        {
            needed.insert(abi.clone());
        }
    }
    for abi in needed {
        let triple = match abi.as_str() {
            "arm64-v8a" => ARM64_TRIPLE,
            "x86_64" => EMULATOR_TRIPLE,
            _ => {
                return Err(format!(
                    "Unknown ABI {abi}: supply an Android arm64 or x64 library"
                ));
            }
        };
        let cpp = prebuilt.join("sysroot/usr/lib").join(triple).join(CPP);
        if !cpp.is_file() {
            return Err(format!(
                "Missing {}: reinstall the Android NDK",
                cpp.display()
            ));
        }
        files.push((abi, cpp));
    }
    Ok(())
}

pub(super) fn inspect_headers(text: &str, abi: &str) -> Result<(), String> {
    let machine = match abi {
        "arm64-v8a" => "AArch64",
        "x86_64" => "X86-64",
        _ => return Err(format!("Unsupported ABI {abi}: rebuild for arm64")),
    };
    let mut loads = 0;
    let mut arch = false;
    let mut shared = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("Machine:") {
            arch = line.contains(machine);
        }
        if line.starts_with("Type:") {
            shared = line.contains("DYN");
        }
        if line.split_whitespace().next() == Some("LOAD") {
            let align = line.split_whitespace().last().unwrap_or_default();
            let n = u64::from_str_radix(align.trim_start_matches("0x"), 16).unwrap_or(0);
            if n < 16384 || !n.is_power_of_two() {
                return Err(
                    "ELF segment lacks 16 KB alignment: rebuild with -Wl,-z,max-page-size=16384"
                        .into(),
                );
            }
            loads += 1;
        }
    }
    if !arch || !shared || loads == 0 {
        return Err(format!(
            "Wrong native library: supply a shared object for {abi}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_abi_needs_its_own_imports_and_cannot_replace_system_libraries() {
        let mut libs = Libraries::default();
        libs.system.insert("liblog.so".into(), "21".into());
        libs.system.insert("libicu.so".into(), "31".into());
        let arm = "arm64-v8a";
        let x64 = "x86_64";
        libs.register(arm, "libplugin.so").unwrap();
        assert!(libs.register(arm, "libplugin.so").is_err());
        assert!(libs.register(arm, CPP).is_err());
        assert!(libs.register(arm, "liblog.so").is_err());
        let imports =
            "(NEEDED) Shared library: [liblog.so]\n(NEEDED) Shared library: [libplugin.so]";
        assert!(!libs.dependencies(arm, imports).unwrap());
        assert!(
            libs.dependencies(arm, &format!("{imports}\n(NEEDED) [libc++_shared.so]"))
                .unwrap()
        );
        assert!(
            libs.dependencies(x64, imports)
                .unwrap_err()
                .contains("libplugin.so")
        );
        assert!(
            libs.dependencies(arm, "(NEEDED) [libicu.so]")
                .unwrap_err()
                .contains("API 31")
        );
    }

    #[test]
    fn imports_cannot_masquerade_as_player_capabilities() {
        let text = format!(
            " 5 ANativeActivity_onCreate\n UND BLOCKLOOM_ANDROID_MULTIPLAYER\n{}",
            dump(super::super::PLAYER_ABI)
        );
        assert!(check_player(&text, "arm64-v8a", false, false).is_ok());
        assert!(check_player(&text, "arm64-v8a", true, false).is_err());
        assert!(check_player(&text, "arm64-v8a", false, true).is_err());
        assert!(check_player(" UND ANativeActivity_onCreate", "arm64-v8a", false, false).is_err());
    }

    fn dump(words: [u32; 4]) -> String {
        let hex = words.map(|w| format!("{:08x}", w.swap_bytes())).join(" ");
        format!("Hex dump of section '.blockloom.abi':\n0x00000488 {hex} ................")
    }

    #[test]
    fn signing_refuses_older_players_even_when_the_package_version_matches() {
        let abi = "x86_64";
        assert!(check_versions("", abi).is_err());
        assert!(
            check_versions("Hex dump of section '.blockloom.abi':\n0x0 39000000", abi).is_err()
        );
        for index in 0..4 {
            let mut old = super::super::PLAYER_ABI;
            old[index] -= 1;
            let error = check_versions(&dump(old), abi).unwrap_err();
            assert!(error.contains("expected") && error.contains(abi), "{error}");
        }
    }

    #[test]
    fn check_every_load_segment_and_machine() {
        let text = "Machine: AArch64\nType: DYN\n LOAD 0x0 R E 0x4000\n LOAD 0x1 RW 0x10000";
        inspect_headers(text, "arm64-v8a").unwrap();
        for bad in [
            text.replace("0x10000", "0x1000"),
            text.replace("AArch64", "X86-64"),
            text.replace("LOAD", "NOTE"),
        ] {
            assert!(inspect_headers(&bad, "arm64-v8a").is_err());
        }
    }
}
