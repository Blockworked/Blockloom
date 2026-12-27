//! Split art and audio into install-time modules read by the native asset manager.
use super::*;

const PACK_BYTES: u64 = 1_400_000_000;
const AUTO_BYTES: u64 = 350_000_000;

#[derive(Serialize)]
pub(super) struct Summary {
    pub name: String,
    pub files: usize,
    pub bytes: u64,
}

#[derive(Default)]
pub(super) struct Modules {
    pub base: Vec<GameFile>,
    packs: Vec<Pack>,
}

#[derive(Default)]
struct Pack {
    files: Vec<GameFile>,
    bytes: u64,
}

fn media(asset: &GameFile) -> bool {
    let ext = asset
        .path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "gif"
            | "avif"
            | "bmp"
            | "tga"
            | "ktx2"
            | "dds"
            | "hdr"
            | "exr"
            | "svg"
            | "ttf"
            | "otf"
            | "wav"
            | "ogg"
            | "opus"
            | "flac"
            | "mp3"
            | "mp4"
            | "webm"
            | "glb"
            | "gltf"
            | "obj"
            | "fbx"
            | "vox"
    )
}

impl Modules {
    pub fn new(files: Vec<GameFile>, enabled: bool) -> Result<Self, String> {
        let mut modules = Self::default();
        let split = enabled || files.iter().map(|f| f.bytes).sum::<u64>() >= AUTO_BYTES;
        for file in files {
            if !split || !media(&file) {
                modules.base.push(file);
                continue;
            }
            if file.bytes > PACK_BYTES {
                return Err(format!(
                    "{} is too large for an install-time asset pack: compress it or split it into smaller files",
                    file.name
                ));
            }
            if modules
                .packs
                .last()
                .is_none_or(|p| p.bytes + file.bytes > PACK_BYTES)
            {
                if modules.packs.len() == 100 {
                    return Err(
                        "More than 100 Play asset packs: reduce or compress the game's media"
                            .into(),
                    );
                }
                modules.packs.push(Pack::default());
            }
            let pack = modules.packs.last_mut().unwrap();
            pack.bytes += file.bytes;
            pack.files.push(file);
        }
        Ok(modules)
    }

    pub fn has_packs(&self) -> bool {
        !self.packs.is_empty()
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.base
            .iter()
            .chain(self.packs.iter().flat_map(|p| &p.files))
            .map(|asset| asset.name.as_str())
    }

    pub fn write(&self, work: &Path, tools: &ApkTools, app: &str) -> Result<Vec<Summary>, String> {
        self.packs
            .iter()
            .enumerate()
            .map(|(index, pack)| {
                step("Building install-time Play asset pack")?;
                let name = format!("media{}", index + 1);
                let path = work.join(format!("{name}.zip"));
                write_manifest(&path, work, tools, app, &name)?;
                inject_files(&path, &[], &pack.files)?;
                Ok(Summary {
                    name,
                    files: pack.files.len(),
                    bytes: pack.bytes,
                })
            })
            .collect()
    }
}

fn write_manifest(
    path: &Path,
    work: &Path,
    tools: &ApkTools,
    app: &str,
    name: &str,
) -> Result<(), String> {
    let dir = work.join(name);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let manifest = dir.join("AndroidManifest.xml");
    let compiled = dir.join("manifest.zip");
    validate_application_id(app)?;
    fs::write(&manifest,format!(r#"<manifest xmlns:dist="http://schemas.android.com/apk/distribution" package="{app}" split="{name}">
    <dist:module dist:type="asset-pack">
        <dist:delivery><dist:install-time/></dist:delivery>
        <dist:fusing dist:include="true"/>
    </dist:module>
</manifest>"#)).map_err(|e|e.to_string())?;
    run_tool(
        &tools.aapt2,
        &[
            "link".into(),
            "--proto-format".into(),
            "-o".into(),
            compiled.display().to_string(),
            "-I".into(),
            tools.android_jar.display().to_string(),
            "--manifest".into(),
            manifest.display().to_string(),
        ],
    )?;
    let mut proto = zip::ZipArchive::new(fs::File::open(compiled).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let mut output = zip::ZipWriter::new(fs::File::create(path).map_err(|e| e.to_string())?);
    let xml = proto
        .by_name("AndroidManifest.xml")
        .map_err(|e| e.to_string())?;
    output
        .raw_copy_file_rename(xml, "manifest/AndroidManifest.xml")
        .map_err(|e| e.to_string())?;
    output.finish().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn file(name: &str, bytes: u64) -> GameFile {
        GameFile {
            name: name.into(),
            path: name.into(),
            bytes,
        }
    }

    #[test]
    fn only_media_moves_and_paths_are_preserved() {
        let mut files = vec![
            file("assets/game.pack", 512),
            file("assets/plugins/player.wasm", 4096),
            file("assets/.blockloom/release", 1),
        ];
        files.push(file("assets/art/a.PNG", PACK_BYTES - 30));
        files.push(file("assets/audio/b.ogg", 31));
        let modules = Modules::new(files, false).unwrap();
        assert_eq!(modules.base.len(), 3);
        assert_eq!(modules.packs.len(), 2);
        assert_eq!(modules.packs[0].files[0].name, "assets/art/a.PNG");
        assert_eq!(modules.names().count(), 5);
        assert!(Modules::new(vec![file("music.wav", PACK_BYTES + 1)], true).is_err());
    }

    #[test]
    fn rejects_a_game_that_exceeds_the_play_pack_limit() {
        let files = |n| (0..n).map(|_| file("audio.ogg", PACK_BYTES)).collect();
        assert_eq!(Modules::new(files(100), true).unwrap().packs.len(), 100);
        assert!(Modules::new(files(101), true).is_err());
    }

    #[test]
    fn small_games_can_test_the_same_install_time_delivery() {
        for enabled in [false, true] {
            let modules = Modules::new(vec![file("art.glb", 100)], enabled).unwrap();
            assert_eq!(modules.packs.len(), usize::from(enabled));
            assert_eq!(modules.base.len(), usize::from(!enabled));
        }
    }
}
