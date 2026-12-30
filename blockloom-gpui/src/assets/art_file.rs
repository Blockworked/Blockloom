//! Keep editable source in the asset so copying, renaming and sharing preserve it.
use super::{drawing, model_builder, thumbnails};
use blockloom_core::assets::{is_valid_name, normalize, parent_of, unused_name};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_FILE: u64 = 96 * 1024 * 1024;
const MAX_SOURCE: usize = 12 * 1024 * 1024;
const CORRUPT: &str = "Damaged drawing source: restore a previous copy or import a flattened PNG.";
const CHUNK: &[u8] = b"blAr";

pub(super) struct Loaded {
    pub name: String,
    pub source: Option<Value>,
    pub background: Option<image::RgbaImage>,
    pub target: Target,
}

#[derive(Clone)]
pub(super) struct Target {
    pub root: PathBuf,
    pub folder: String,
    pub model: bool,
    original: Option<(String, [u8; 32])>,
}

fn read(root: &Path, path: &str) -> Result<Vec<u8>, String> {
    let (file, len) = thumbnails::open_media(root, path)?;
    let mut bytes = Vec::new();
    if len <= MAX_FILE {
        file.take(MAX_FILE + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
    }
    if len > MAX_FILE || bytes.len() as u64 > MAX_FILE {
        return Err("Asset too large: open an image or model under 96 MiB.".into());
    }
    Ok(bytes)
}

impl Target {
    pub fn new(root: PathBuf, folder: String, model: bool) -> Self {
        Self {
            root,
            folder,
            model,
            original: None,
        }
    }

    pub fn load(mut self, path: Option<String>) -> Result<Loaded, String> {
        let mut name = if self.model { "Model" } else { "Drawing" }.to_string();
        let mut source = None;
        let mut background = None;
        if let Some(path) = path {
            self.folder = parent_of(&path);
            name = Path::new(&path)
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or("Choose an asset with a name.")?
                .into();
            let bytes = read(&self.root, &path)?;
            if self.model {
                source = Some(model_builder::source(&bytes).ok_or("This file has no editable parts: open a model made in Blockloom or choose New model.")?);
            } else if let Some(doc) = drawing_source(&bytes)? {
                drawing::validate(&doc)?;
                source = Some(doc);
            } else {
                background = Some(thumbnails::decode_source(&bytes)?.into_rgba8());
                name.push_str(" drawing");
            }
            if source.is_some() {
                self.original = Some((path, Sha256::digest(bytes).into()));
            }
        }
        Ok(Loaded {
            name,
            source,
            background,
            target: self,
        })
    }

    pub fn original_path(&self) -> Option<&str> {
        self.original.as_ref().map(|(path, _)| path.as_str())
    }

    pub fn save(&self, name: &str, source: &Value, mut bytes: Vec<u8>) -> Result<String, String> {
        let extension = if self.model { ".glb" } else { ".png" };
        let name = name.trim();
        let stem = if name.to_ascii_lowercase().ends_with(extension) {
            &name[..name.len() - extension.len()]
        } else {
            name
        };
        if !is_valid_name(stem)
            || stem.len() > 224
            || normalize(&self.folder).as_ref() != Some(&self.folder)
        {
            return Err(
                "Invalid asset name: enter a short filename without slashes or a leading dot."
                    .into(),
            );
        }
        if !self.model {
            embed(&mut bytes, source)?;
        }
        if bytes.len() as u64 > MAX_FILE {
            return Err("Asset too large: reduce the image size or number of parts.".into());
        }
        let filename = format!("{stem}{extension}");
        let root = self.root.canonicalize().map_err(|e| e.to_string())?;
        let dir = root.join(&self.folder);
        if dir.canonicalize().ok().as_ref() != Some(&dir) || !dir.is_dir() {
            return Err(
                "Folder moved or linked: reopen Assets and select a project folder.".into(),
            );
        }
        let mut temp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
        temp.write_all(&bytes)
            .and_then(|_| temp.as_file().sync_all())
            .map_err(|e| format!("Cannot save asset: check free space ({e})."))?;
        if let Some((path, digest)) = &self.original
            && Path::new(path).file_stem().and_then(|s| s.to_str()) == Some(stem)
        {
            if <[u8; 32]>::from(Sha256::digest(read(&root, path)?)) != *digest {
                return Err(
                    "This asset changed on disk: save under another name or reopen it.".into(),
                );
            }
            temp.persist(root.join(path))
                .map_err(|e| format!("Cannot update asset: check write access ({e})."))?;
            return Ok(path.clone());
        }
        let file = unused_name(&root, &self.folder, &filename);
        temp.persist_noclobber(dir.join(&file)).map_err(|e| {
            format!("Cannot create asset: choose another name or check write access ({e}).")
        })?;
        Ok(if self.folder.is_empty() {
            file
        } else {
            format!("{}/{file}", self.folder)
        })
    }
}

// A private ancillary PNG chunk before IEND is ignored by ordinary decoders.
fn embed(bytes: &mut Vec<u8>, source: &Value) -> Result<(), String> {
    let json = serde_json::to_vec(source).map_err(|e| e.to_string())?;
    if json.len() > MAX_SOURCE {
        return Err("Drawing source too large: use a smaller background or fewer strokes.".into());
    }
    if !bytes.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82") {
        return Err(CORRUPT.into());
    }
    let end = bytes.split_off(bytes.len() - 12);
    bytes.extend((json.len() as u32).to_be_bytes());
    let start = bytes.len();
    bytes.extend(CHUNK);
    bytes.extend(json);
    bytes.extend(crc32fast::hash(&bytes[start..]).to_be_bytes());
    bytes.extend(end);
    Ok(())
}

fn drawing_source(bytes: &[u8]) -> Result<Option<Value>, String> {
    let Some(mut tail) = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n") else {
        return Ok(None);
    };
    while tail.len() >= 12 {
        let len = u32::from_be_bytes(tail[..4].try_into().unwrap()) as usize;
        if len > tail.len() - 12 {
            return Err(CORRUPT.into());
        }
        if &tail[4..8] == CHUNK {
            if len > MAX_SOURCE
                || tail[8 + len..12 + len] != crc32fast::hash(&tail[4..8 + len]).to_be_bytes()
            {
                return Err(CORRUPT.into());
            }
            return serde_json::from_slice(&tail[8..8 + len])
                .map(Some)
                .map_err(|_| CORRUPT.into());
        }
        if &tail[4..8] == b"IEND" {
            return Ok(None);
        }
        tail = &tail[len + 12..];
    }
    Err(CORRUPT.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat};
    use serde_json::json;
    use std::io::Cursor;

    fn png() -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        DynamicImage::new_rgba8(6, 4)
            .write_to(&mut buf, ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    }

    #[test]
    fn drawing_round_trip_keeps_pixels_and_rejects_corrupt_sources() {
        let mut bytes = png();
        assert!(drawing_source(&bytes).unwrap().is_none());
        let doc = json!({"version":1,"width":6,"height":4,"shapes":[]});
        embed(&mut bytes, &doc).unwrap();
        assert_eq!(drawing_source(&bytes).unwrap(), Some(doc));
        assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 6);
        let i = bytes.len() - 18;
        bytes[i] ^= 1;
        assert!(drawing_source(&bytes).is_err());
        assert!(drawing_source(&bytes[..i]).is_err());
    }

    #[test]
    fn sample_art_reopens_with_editable_shapes_and_parts() {
        let root = tempfile::tempdir().unwrap();
        for (path, bytes) in blockloom_core::physics::sample::files("lily-pad-launch") {
            let file = root.path().join(&path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, bytes).unwrap();
            let model = path.ends_with(".glb");
            let loaded = Target::new(root.path().into(), String::new(), model)
                .load(Some(path.clone().into()))
                .unwrap();
            let source = loaded.source.unwrap();
            let field = if model { "parts" } else { "shapes" };
            assert!(source[field].as_array().unwrap().len() > 1);
            assert_eq!(loaded.target.original_path(), Some(path.as_str()));
        }
    }

    #[test]
    fn art_files_preserve_imports_and_detect_external_edits() {
        let root = tempfile::tempdir().unwrap();
        let target = Target::new(root.path().into(), String::new(), false);
        let doc = json!({"version":1,"width":6,"height":4,"shapes":[]});
        let original = root.path().join("Ball.png");
        std::fs::write(&original, png()).unwrap();
        let import = target.clone().load(Some("Ball.png".into())).unwrap();
        assert!(import.background.is_some());
        assert!(target.save("../ball", &doc, png()).is_err());
        let next = import.target.save("Ball", &doc, png()).unwrap();
        assert_eq!(next, "Ball 2.png");
        assert_eq!(std::fs::read(original).unwrap(), png());
        let reopened = target.load(Some(next.clone())).unwrap();
        assert_eq!(reopened.source, Some(doc.clone()));
        assert_eq!(
            reopened.target.save(&reopened.name, &doc, png()).unwrap(),
            next
        );
        std::fs::write(root.path().join(&next), b"replaced").unwrap();
        assert!(reopened.target.save(&reopened.name, &doc, png()).is_err());
        assert_eq!(std::fs::read(root.path().join(&next)).unwrap(), b"replaced");
        assert_eq!(
            reopened.target.save("Ball copy", &doc, png()).unwrap(),
            "Ball copy.png"
        );
    }
}
