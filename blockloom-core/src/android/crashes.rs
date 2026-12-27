//! Resolve game frames from a local Android tombstone with the exported symbol tables.
use super::{exe, host_tag, load, ndk_dir, play, run_tool};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    bundle_sha256: String,
    native_debug_symbols_sha256: Option<String>,
    native_build_ids: BTreeMap<String, String>,
    native_debug_symbols: Vec<String>,
}

struct Frame<'a> {
    number: u16,
    pc: u64,
    library: &'a str,
    id: Option<&'a str>,
}

fn frame(line: &str) -> Option<Frame<'_>> {
    let (_, rest) = line.split_once('#')?;
    let mut fields = rest.split_ascii_whitespace();
    let number = fields.next()?.parse().ok()?;
    if fields.next()? != "pc" {
        return None;
    }
    let pc = u64::from_str_radix(fields.next()?.trim_start_matches("0x"), 16).ok()?;
    let library = fields.next()?.rsplit(['/', '!']).next()?;
    if !library.starts_with("lib")
        || !library.ends_with(".so")
        || !library
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
    {
        return None;
    }
    let id = rest
        .split_once("(BuildId:")
        .and_then(|(_, tail)| tail.split_once(')'))
        .map(|(id, _)| id.trim())
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit()));
    Some(Frame {
        number,
        pc,
        library,
        id,
    })
}

impl Release {
    // Match the frame to its exact object, including the architecture.
    fn entry(&self, frame: &Frame<'_>) -> Option<&str> {
        let id = frame.id?;
        self.native_debug_symbols.iter().find_map(|key| {
            let (abi, name) = key.split_once('/')?;
            (matches!(abi, "arm64-v8a" | "x86_64")
                && name == frame.library
                && self.native_build_ids.get(key)?.eq_ignore_ascii_case(id))
            .then_some(key.as_str())
        })
    }
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let limit = 16 * 1024 * 1024;
    let file = fs::File::open(path).map_err(|e| {
        format!(
            "Cannot open {} ({e}): select the original file",
            path.display()
        )
    })?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(
            "File exceeds 16 MB: select a single crash and its original release report".into(),
        );
    }
    Ok(bytes)
}

/// Keep the raw log private. Only matched frames appear in the result.
pub fn symbolize(bundle: &Path, log: &Path) -> Result<String, String> {
    let release: Release =
        serde_json::from_slice(&read(&bundle.with_file_name("play-release.json"))?)
            .map_err(|_| "Invalid Play report: use the original exported release folder")?;
    let archive = bundle.with_file_name("native-debug-symbols.zip");
    let sha = release
        .native_debug_symbols_sha256
        .as_deref()
        .ok_or("Missing crash symbols: build without stripping the player before export")?;
    if play::digest(&archive)? != sha || play::digest(bundle)? != release.bundle_sha256 {
        return Err(
            "Release checksum mismatch: select the AAB, report and symbols from the same build"
                .into(),
        );
    }
    let data = read(log)?;
    let mut groups = BTreeMap::<&str, Vec<(usize, u16, u64)>>::new();
    let mut resolved = BTreeMap::new();
    let mut count = 0;
    let mut skipped = 0;
    for (line, row) in String::from_utf8_lossy(&data).lines().enumerate() {
        let Some(f) = frame(row) else { continue };
        if let Some(entry) = release.entry(&f) {
            count += 1;
            if count > 256 {
                return Err(
                    "Too many game frames: select one stack trace with up to 256 frames".into(),
                );
            }
            groups
                .entry(entry)
                .or_default()
                .push((line, f.number, f.pc));
        } else if release
            .native_build_ids
            .keys()
            .any(|key| key.rsplit('/').next() == Some(f.library))
        {
            skipped += 1;
        }
    }
    if groups.is_empty() {
        return Err("No matching native frames: choose a text crash log with BuildId entries for this exact release".into());
    }
    let bin = ndk_dir(&load())
        .join("toolchains/llvm/prebuilt")
        .join(host_tag())
        .join("bin");
    let symbolizer = bin.join(exe("llvm-symbolizer"));
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let object = dir.path().join("game.sym");
    let mut zip = zip::ZipArchive::new(fs::File::open(archive).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    for (entry, frames) in groups {
        let mut file = zip
            .by_name(entry)
            .map_err(|e| format!("Missing {entry} ({e}): restore the original symbols ZIP"))?;
        if file.size() > 1_600_000_000 {
            return Err(
                "Oversized native symbols: use the symbol tables from the Play export".into(),
            );
        }
        let size = std::io::copy(
            &mut file,
            &mut fs::File::create(&object).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        if size != file.size() {
            return Err("Truncated native symbols: restore the original archive".into());
        }
        let mut args = vec![
            format!("--obj={}", object.display()),
            "--no-inlines".into(),
            "--demangle".into(),
            "--output-style=GNU".into(),
            "-f".into(),
        ];
        args.extend(frames.iter().map(|(_, _, pc)| format!("0x{pc:x}")));
        let output = run_tool(&symbolizer, &args)?;
        let lines = output.lines().collect::<Vec<_>>();
        if lines.len() != frames.len() * 2 {
            return Err("Unexpected symbolizer output: check the Android NDK installation".into());
        }
        for ((line, number, pc), pair) in frames.into_iter().zip(lines.as_chunks::<2>().0) {
            let function = if pair[0] == "??" {
                "Unknown function"
            } else {
                pair[0]
            };
            resolved.insert(line, format!("#{number:02}  {entry}  0x{pc:x}\n{function}"));
        }
    }
    let mut text = resolved.into_values().collect::<Vec<_>>().join("\n\n");
    if skipped > 0 {
        text.push_str(&format!(
            "\n\nSkipped {skipped} frames without matching symbols. Check the build IDs."
        ));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tombstones_match_exact_binary_ids_and_keep_only_library_names() {
        let library = "arm64-v8a/libgame.so".to_string();
        let release = Release {
            bundle_sha256: String::new(),
            native_debug_symbols_sha256: None,
            native_build_ids: BTreeMap::from([(library.clone(), "5dc9".into())]),
            native_debug_symbols: vec![library.clone()],
        };
        for path in [
            "/data/app/secret/lib/arm64/libgame.so",
            "base.apk!lib/arm64-v8a/libgame.so",
            "split_config.arm64_v8a.apk!libgame.so",
        ] {
            let line =
                format!("12-01 F DEBUG :  #03 pc 000f42 {path} (offset 0x12) (BuildId: 5DC9)");
            let parsed = frame(&line).unwrap();
            assert_eq!((parsed.number, parsed.pc), (3, 0xf42));
            assert_eq!(release.entry(&parsed), Some(library.as_str()));
        }
        for line in [
            "#02 pc 0x10 libgame.so",
            "#03 pc abcd libgame.so (BuildId: 1234)",
            "#03 pc abcd libother.so (BuildId: 5DC9)",
        ] {
            assert!(release.entry(&frame(line).unwrap()).is_none());
        }
        for line in [
            "backtrace:",
            "#02 pc --help libgame.so",
            "#01 pc 10 private.txt",
            "#01 pc 100 libbad\\name.so",
        ] {
            assert!(frame(line).is_none());
        }
    }
}
