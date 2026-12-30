//! What a creator keeps beside a project's assets, under `references/`. Only
//! an editor's own question reads it: no build or import carries the folder,
//! and nothing a game runs can ask for a file in it.

use crate::project::REFERENCES_DIR;
use std::path::{Component, Path};

const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_EDGE: u32 = 4096;

/// A file under `references/` in the project at `root`.
pub fn read(root: &Path, path: &str) -> Result<Vec<u8>, String> {
    let plain = Path::new(path)
        .components()
        .all(|c| matches!(c, Component::Normal(_)));
    if !plain || !Path::new(path).starts_with(REFERENCES_DIR) {
        return Err(format!(
            "keep it under {REFERENCES_DIR} in the project folder, so no exported game carries it"
        ));
    }
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let file = root
        .join(path)
        .canonicalize()
        .map_err(|_| "there is no such file".to_string())?;
    if !file.starts_with(root.join(REFERENCES_DIR)) || !file.is_file() {
        return Err("that is not a file in this project".into());
    }
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX_BYTES {
        return Err("it is over 64 MiB".into());
    }
    std::fs::read(&file).map_err(|e| e.to_string())
}

pub fn text(root: &Path, path: &str) -> Result<String, String> {
    String::from_utf8(read(root, path)?).map_err(|_| "it is not text".to_string())
}

/// A picture under `references/`.
pub fn picture(root: &Path, path: &str) -> Result<image::RgbaImage, String> {
    let data = read(root, path)?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&data))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    reader.limits(limits);
    let picture = reader.decode().map_err(|e| {
        format!("it can't be read as a picture of up to {MAX_EDGE} pixels a side ({e})")
    })?;
    Ok(picture.into_rgba8())
}
