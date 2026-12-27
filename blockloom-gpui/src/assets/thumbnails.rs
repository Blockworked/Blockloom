//! Decode one visible source at a time. A new listing invalidates even same-second edits.
use super::Assets;
use blockloom_core::assets::{AssetEntry, AssetKind, MAX_PREVIEW_BYTES, normalize};
use gpui::{App, Context, RenderImage, Task};
use image::{DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader};
use std::{
    collections::VecDeque,
    fs::File,
    hash::{DefaultHasher, Hasher},
    io::{Cursor, Read},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

const EDGE: u32 = 256;
const CAPACITY: usize = 48; // At most 12 MiB of retained BGRA pixels.
const TOO_LARGE: &str = "Image too large to preview. Use an image up to 8 MB and 16 megapixels.";
const UNAVAILABLE: &str = "Cannot read this image. Check the project file and refresh.";
const UNSUPPORTED: &str = "Preview unavailable. Check the image format or use PNG or JPEG.";

pub(crate) struct Preview {
    pub pixels: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    fingerprint: u64,
}

type Decoded = Result<Preview, &'static str>;

fn fingerprint(bytes: &[u8]) -> u64 {
    let mut hash = DefaultHasher::new();
    hash.write(bytes);
    hash.finish()
}

pub(crate) fn source(root: &Path, relative: &str) -> Result<Vec<u8>, &'static str> {
    let (file, size) = open_media(root, relative).map_err(|_| UNAVAILABLE)?;
    if size > MAX_PREVIEW_BYTES {
        return Err(TOO_LARGE);
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(MAX_PREVIEW_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    if bytes.len() as u64 > MAX_PREVIEW_BYTES {
        return Err(TOO_LARGE);
    }
    Ok(bytes)
}

pub(super) fn open_media(root: &Path, relative: &str) -> Result<(File, u64), &'static str> {
    if root.as_os_str().is_empty() || normalize(relative).as_deref() != Some(relative) {
        return Err(UNAVAILABLE);
    }
    let root = root.canonicalize().map_err(|_| UNAVAILABLE)?;
    let mut path = root.clone();
    // Never follow project links to media outside the project.
    for component in relative.split('/') {
        path.push(component);
        if path
            .symlink_metadata()
            .map_err(|_| UNAVAILABLE)?
            .is_symlink()
        {
            return Err(UNAVAILABLE);
        }
    }
    let path = path.canonicalize().map_err(|_| UNAVAILABLE)?;
    if !path.starts_with(&root) {
        return Err(UNAVAILABLE);
    }
    let metadata = path.metadata().map_err(|_| UNAVAILABLE)?;
    if !metadata.is_file() {
        return Err(UNAVAILABLE);
    }
    let file = File::open(path).map_err(|_| UNAVAILABLE)?;
    Ok((file, metadata.len()))
}

fn verify_source(root: &Path, path: &str, expected: Option<u64>) -> Result<(), &'static str> {
    if Some(fingerprint(&source(root, path)?)) != expected {
        return Err("This image has changed. Refresh the assets before importing.");
    }
    Ok(())
}

pub(crate) fn read_image(root: &Path, relative: &str) -> Decoded {
    decode(&source(root, relative)?)
}

pub(crate) fn read_model(root: &Path, relative: &str) -> Decoded {
    let bytes = source(root, relative)?;
    let pixels = super::model_builder::thumbnail(&bytes).ok_or(UNSUPPORTED)?;
    Ok(Preview {
        pixels,
        width: 128,
        height: 128,
        fingerprint: fingerprint(&bytes),
    })
}

pub(crate) fn decode_source(bytes: &[u8]) -> Result<DynamicImage, &'static str> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| UNSUPPORTED)?;
    if !matches!(
        reader.format(),
        Some(
            ImageFormat::Png
                | ImageFormat::Jpeg
                | ImageFormat::Gif
                | ImageFormat::Bmp
                | ImageFormat::WebP
        )
    ) {
        return Err(UNSUPPORTED);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(image_error)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > 16 * 1024 * 1024
        || decoder.total_bytes() > 64 * 1024 * 1024
    {
        return Err(TOO_LARGE);
    }
    DynamicImage::from_decoder(decoder).map_err(image_error)
}

fn decode(bytes: &[u8]) -> Decoded {
    let source = decode_source(bytes)?;
    let (width, height) = (source.width(), source.height());
    let mut rgba = if width.max(height) > EDGE {
        source.thumbnail(EDGE, EDGE).into_rgba8()
    } else {
        source.into_rgba8()
    };
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Preview {
        pixels: Arc::new(RenderImage::new(vec![Frame::new(rgba)])),
        width,
        height,
        fingerprint: fingerprint(bytes),
    })
}

fn image_error(error: image::ImageError) -> &'static str {
    match error {
        image::ImageError::Limits(_) => TOO_LARGE,
        _ => UNSUPPORTED,
    }
}

#[derive(Default)]
pub(super) struct Thumbnails {
    root: PathBuf,
    listing: u64,
    loading: bool,
    // Failed decodes count too, so broken files don't retry on every paint.
    rows: VecDeque<(usize, Decoded)>,
}

impl Thumbnails {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            ..Default::default()
        }
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    pub fn reset(&mut self, cx: &mut App) {
        self.listing += 1;
        for (_, preview) in self.rows.drain(..) {
            if let Ok(image) = preview {
                cx.drop_image(image.pixels, None);
            }
        }
    }

    pub fn get(&self, index: usize) -> Option<&Decoded> {
        self.rows.iter().find(|(i, _)| *i == index).map(|(_, p)| p)
    }

    // Recheck in the background before the pipeline reads a cached selection.
    pub fn verify(
        &self,
        index: Option<usize>,
        path: String,
        cx: &Context<Assets>,
    ) -> Task<Result<(), &'static str>> {
        let expected = index
            .and_then(|i| self.get(i)?.as_ref().ok())
            .map(|p| p.fingerprint);
        let root = self.root.clone();
        cx.background_executor()
            .spawn(async move { verify_source(&root, &path, expected) })
    }

    fn next(
        &self,
        entries: &[AssetEntry],
        selected: Option<usize>,
        visible: Range<usize>,
    ) -> Option<usize> {
        if self.loading {
            return None;
        }
        selected.into_iter().chain(visible).find(|&i| {
            entries.get(i).is_some_and(|e| {
                e.kind == AssetKind::Image
                    || (e.kind == AssetKind::Model
                        && e.path.to_ascii_lowercase().ends_with(".glb")
                        && e.size <= MAX_PREVIEW_BYTES)
            }) && self.get(i).is_none()
        })
    }

    fn finish(
        &mut self,
        listing: u64,
        index: usize,
        image: Decoded,
        selected: Option<usize>,
    ) -> Option<Arc<RenderImage>> {
        self.loading = false;
        if self.listing != listing {
            return None;
        }
        self.rows.push_back((index, image));
        if self.rows.len() <= CAPACITY {
            return None;
        }
        // Keep the inspector stable while the user scrolls through other images.
        let evict = usize::from(Some(self.rows[0].0) == selected);
        self.rows
            .remove(evict)?
            .1
            .ok()
            .map(|preview| preview.pixels)
    }

    pub fn load_visible(
        &mut self,
        entries: &[AssetEntry],
        selected: Option<usize>,
        visible: Range<usize>,
        cx: &mut Context<Assets>,
    ) {
        let Some(index) = self.next(entries, selected, visible) else {
            return;
        };
        self.loading = true;
        let listing = self.listing;
        let root = self.root.clone();
        let path = entries[index].path.clone();
        let model = entries[index].kind == AssetKind::Model;
        let job = cx.background_executor().spawn(async move {
            if model {
                read_model(&root, &path)
            } else {
                read_image(&root, &path)
            }
        });
        // The next paint chooses another *currently* visible row, never a backlog.
        cx.spawn(async move |view, cx| {
            let image = job.await;
            let _ = view.update(cx, |view, cx| {
                if let Some(evicted) =
                    view.thumbnails
                        .finish(listing, index, image, view.selected_image)
                {
                    cx.drop_image(evicted, None);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut data = Cursor::new(Vec::new());
        RgbaImage::from_pixel(width, height, Rgba([180, 90, 27, 215]))
            .write_to(&mut data, ImageFormat::Png)
            .unwrap();
        data.into_inner()
    }

    #[test]
    fn thumbnails_preserve_aspect_and_small_image_bgra() {
        let preview = decode(&png(512, 256)).unwrap();
        assert_eq!((preview.width, preview.height), (512, 256));
        assert_eq!(preview.pixels.as_bytes(0).unwrap().len(), 256 * 128 * 4);
        let dot = decode(&png(1, 1)).unwrap();
        assert_eq!(dot.pixels.as_bytes(0).unwrap(), &[27, 90, 180, 215]);
    }

    #[test]
    fn rejects_broken_and_oversized_sources() {
        assert_eq!(decode(b"not a picture").err(), Some(UNSUPPORTED));
        assert_eq!(decode(&png(8193, 1)).err(), Some(TOO_LARGE));
        let dir = tempfile::tempdir().unwrap();
        File::create(dir.path().join("large.png"))
            .unwrap()
            .set_len(MAX_PREVIEW_BYTES + 1)
            .unwrap();
        assert_eq!(read_image(dir.path(), "large.png").err(), Some(TOO_LARGE));
    }

    #[test]
    fn accepts_only_project_files_without_escapes() {
        let base = tempfile::tempdir().unwrap();
        let project = base.path().join("game");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(base.path().join("external.png"), png(1, 1)).unwrap();
        std::fs::write(project.join("local.png"), png(2, 1)).unwrap();
        assert_eq!(read_image(&project, "local.png").unwrap().width, 2);
        for path in [
            "../external.png",
            "/local.png",
            "C:/local.png",
            "./local.png",
            "",
        ] {
            assert!(read_image(&project, path).is_err());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.path(), project.join("link")).unwrap();
            assert!(read_image(&project, "link/external.png").is_err());
        }
    }

    #[test]
    fn replacing_preview_before_an_import_requires_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("image.png");
        std::fs::write(&path, png(2, 2)).unwrap();
        let expected = Some(read_image(dir.path(), "image.png").unwrap().fingerprint);
        assert!(verify_source(dir.path(), "image.png", expected).is_ok());
        let size = path.metadata().unwrap().len();
        std::fs::write(&path, vec![0; size as usize]).unwrap();
        assert!(verify_source(dir.path(), "image.png", expected).is_err());
    }

    #[test]
    fn visible_queue_prefers_selection_and_skips_failed_and_offscreen_rows() {
        let row = AssetEntry {
            name: "file".into(),
            path: "file".into(),
            kind: AssetKind::Image,
            size: 1,
            modified: 0,
            protected: false,
            id: None,
            uses: 0,
        };
        let mut entries = vec![row; 1000];
        entries[10].kind = AssetKind::Folder;
        let mut thumbs = Thumbnails::default();
        assert_eq!(thumbs.next(&entries, Some(245), 10..13), Some(245));
        thumbs.finish(0, 245, Err(UNSUPPORTED), None);
        assert_eq!(thumbs.next(&entries, Some(245), 10..13), Some(11));
        thumbs.loading = true;
        assert_eq!(thumbs.next(&entries, None, 21..25), None);
        thumbs.finish(0, 11, Err(UNSUPPORTED), None);
        assert_eq!(thumbs.next(&entries, None, 21..25), Some(21));
    }

    #[test]
    fn refresh_rejects_old_row_and_capacity_evicts_image_for_atlas_release() {
        let mut thumbs = Thumbnails {
            listing: 2,
            loading: true,
            ..Default::default()
        };
        thumbs.finish(1, 0, decode(&png(1, 1)), None);
        assert!(thumbs.get(0).is_none() && !thumbs.loading);
        let image = decode(&png(2, 1)).unwrap();
        let id = image.pixels.id;
        thumbs.finish(2, 0, Ok(image), None);
        for i in 1..CAPACITY {
            thumbs.finish(2, i, Err(UNAVAILABLE), None);
        }
        thumbs.finish(2, CAPACITY, Err(TOO_LARGE), Some(0));
        assert!(thumbs.get(0).is_some() && thumbs.get(1).is_none());
        let evicted = thumbs
            .finish(2, CAPACITY + 1, Err(TOO_LARGE), None)
            .unwrap();
        assert_eq!(evicted.id, id);
        assert_eq!(thumbs.rows.len(), CAPACITY);
        assert!(thumbs.get(0).is_none());
    }
}
