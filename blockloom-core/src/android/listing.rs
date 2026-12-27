//! Local Google Play phone listing. Keep editable artwork outside the rebuilt release.
use super::{adb_binary, capture_screen, validate_application_id};
use image::{ColorType, ImageFormat};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

const SHOTS: &str = "images/phoneScreenshots";
const TEXTS: [(&str, usize); 3] = [
    ("title.txt", 30),
    ("short_description.txt", 80),
    ("full_description.txt", 4000),
];
const MIB: u64 = 1024 * 1024;

pub struct Listing {
    pub folder: PathBuf,
    bundle: PathBuf,
    app: String,
    icon: PathBuf,
    title: String,
}

fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = fs::File::create_new(path)?;
    if let Err(error) = file.write_all(bytes) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

impl Listing {
    pub fn for_bundle(bundle: &Path) -> Result<Self, String> {
        if !bundle.is_file() || bundle.extension().is_none_or(|e| e != "aab") {
            return Err(
                "Missing Play bundle: choose the AAB in the exported release folder".into(),
            );
        }
        let bundle = bundle.canonicalize().map_err(|e| e.to_string())?;
        let report = fs::read(bundle.with_file_name("play-release.json")).map_err(|e| {
            format!("Missing release report ({e}): choose the original game export")
        })?;
        let doc: serde_json::Value = serde_json::from_slice(&report).map_err(|e| e.to_string())?;
        if doc["androidXr"] == true {
            return Err("This is a headset build: prepare its XR listing in Play Console".into());
        }
        let app = doc["applicationId"].as_str().unwrap_or_default();
        validate_application_id(app)?;
        let output = bundle
            .parent()
            .and_then(Path::parent)
            .ok_or("No output folder: keep the AAB in the exported release folder")?;
        Ok(Self {
            folder: output.join(format!("{app} (Play listing)")),
            bundle: bundle.clone(),
            app: app.to_string(),
            icon: bundle.with_file_name("play-icon.png"),
            title: bundle
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        })
    }

    /// Never replace a developer's edits, even after a new release.
    pub fn prepare(&self) -> Result<PathBuf, String> {
        fs::create_dir_all(self.folder.join(SHOTS)).map_err(|e| e.to_string())?;
        for (file, _) in TEXTS {
            let path = self.folder.join(file);
            if !path.exists() {
                let text = if file == "title.txt" {
                    self.title.as_str()
                } else {
                    ""
                };
                write_new(&path, text.as_bytes()).map_err(|e| e.to_string())?;
            }
        }
        let target = self.folder.join("images/icon.png");
        if !target.exists() && self.icon.is_file() {
            let png = fs::read(&self.icon).map_err(|e| e.to_string())?;
            write_new(&target, &png).map_err(|e| e.to_string())?;
        }
        Ok(self.folder.clone())
    }

    pub fn capture(&self, serial: &str) -> Result<PathBuf, String> {
        let adb = adb_binary()?;
        let serial = serial.trim();
        if serial.is_empty() {
            return Err("No device selected: choose an authorized device running the game".into());
        }
        if super::play::bundle_id(&self.bundle)? != self.app {
            return Err("Listing package mismatch: use the release report from this bundle".into());
        }
        let focused = || {
            let output = crate::process::background_command(&adb)
                .args(["-s", serial, "shell", "dumpsys", "window"])
                .output()
                .map_err(|e| e.to_string())?;
            if !output.status.success()
                || !in_front(&String::from_utf8_lossy(&output.stdout), &self.app)
            {
                return Err(format!(
                    "Game out of focus: open {} on {serial} and close other windows",
                    self.app
                ));
            }
            Ok(())
        };
        focused()?;
        let screen = capture_screen(&adb, serial)?;
        focused()?;
        self.save(screen)
    }

    fn save(&self, screen: image::DynamicImage) -> Result<PathBuf, String> {
        phone_size(screen.width(), screen.height())?;
        let mut png = Cursor::new(Vec::new());
        screen
            .to_rgb8()
            .write_to(&mut png, ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        if png.position() > 8 * MIB {
            return Err("Screenshot exceeds 8 MB: try a lower device resolution".into());
        }
        let dir = self.prepare()?.join(SHOTS);
        let shots = pictures(&dir);
        if shots.len() >= 8 {
            return Err(
                "Phone listing full: move a screenshot out of phoneScreenshots first".into(),
            );
        }
        if shots
            .iter()
            .any(|path| fs::read(path).is_ok_and(|p| p == *png.get_ref()))
        {
            return Err("Duplicate screenshot: choose a different moment in the game".into());
        }
        for index in 1..=8 {
            let path = dir.join(format!("{index:02}.png"));
            match write_new(&path, png.get_ref()) {
                Ok(()) => return Ok(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("No free screenshot name: move an image out of phoneScreenshots".into())
    }
}

fn in_front(windows: &str, app: &str) -> bool {
    let prefix = format!("{app}/");
    windows
        .lines()
        .filter_map(|line| line.trim().strip_prefix("mCurrentFocus="))
        .any(|focused| {
            focused
                .split_ascii_whitespace()
                .any(|part| part.starts_with(&prefix))
        })
}

fn pictures(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension().is_some_and(|e| {
                    ["png", "jpg", "jpeg"]
                        .iter()
                        .any(|s| e.eq_ignore_ascii_case(s))
                })
        })
        .collect();
    files.sort();
    files
}

fn phone_size(w: u32, h: u32) -> Result<(), String> {
    if w.min(h) < 320 || w.max(h) > 3840 || w.max(h) * 10 > w.min(h) * 23 {
        return Err(format!(
            "Unsupported phone image {w}x{h}: use 320 to 3840 px on each side and a ratio no wider than 2.3 to 1"
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Kind {
    Icon,
    Feature,
    Phone,
}

fn picture(path: &Path, kind: Kind) -> Result<(u32, u32, [u8; 32]), String> {
    let icon = matches!(kind, Kind::Icon);
    let size = fs::metadata(path)
        .map_err(|_| "Missing artwork: add this image")?
        .len();
    let limit = if icon { 1 } else { 8 };
    if size > limit * MIB {
        return Err(format!("Artwork too large: use at most {limit} MB"));
    }
    let data = fs::read(path).map_err(|e| e.to_string())?;
    let format = image::guess_format(&data).map_err(|_| "Unknown image: export a PNG or JPEG")?;
    if !matches!(format, ImageFormat::Png | ImageFormat::Jpeg) {
        return Err("Unsupported image: export a PNG or JPEG".into());
    }
    let (w, h) = image::ImageReader::with_format(Cursor::new(&data), format)
        .into_dimensions()
        .map_err(|e| e.to_string())?;
    match kind {
        Kind::Icon if format != ImageFormat::Png || (w, h) != (512, 512) => {
            return Err("Invalid icon: export a 512 by 512 PNG with alpha".into());
        }
        Kind::Feature if (w, h) != (1024, 500) => {
            return Err("Invalid feature graphic: export a 1024 by 500 image".into());
        }
        Kind::Phone => phone_size(w, h)?,
        _ => {}
    }
    let image = image::load_from_memory_with_format(&data, format).map_err(|e| e.to_string())?;
    if icon && image.color() != ColorType::Rgba8 {
        return Err("Invalid icon: export a 32-bit PNG with alpha".into());
    }
    if !icon && format == ImageFormat::Png && image.color() != ColorType::Rgb8 {
        return Err("Invalid image: use a 24-bit PNG without alpha or a JPEG".into());
    }
    Ok((w, h, Sha256::digest(image.as_bytes()).into()))
}

/// Validate one locale's text and phone graphics before entering Play Console.
pub fn check(folder: &Path) -> Result<String, String> {
    let mut problems = Vec::new();
    for (file, maximum) in TEXTS {
        let text = fs::read_to_string(folder.join(file)).unwrap_or_default();
        let text = text.trim();
        if text.is_empty()
            || text.chars().count() > maximum
            || (maximum != 4000 && text.lines().count() != 1)
        {
            problems.push(format!(
                "{file}: enter 1 to {maximum} characters{}",
                if maximum == 4000 { "" } else { " on one line" }
            ));
        }
    }
    let images = folder.join("images");
    let feature = pictures(&images)
        .into_iter()
        .find(|p| p.file_stem().is_some_and(|s| s == "featureGraphic"))
        .unwrap_or_else(|| images.join("featureGraphic.png"));
    let shots = pictures(&folder.join(SHOTS));
    if !(2..=8).contains(&shots.len()) {
        problems.push(format!("{SHOTS}: supply 2 to 8 phone screenshots"));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut wide = 0;
    let mut tall = 0;
    for (path, kind) in [
        (images.join("icon.png"), Kind::Icon),
        (feature, Kind::Feature),
    ]
    .into_iter()
    .chain(shots.iter().cloned().map(|p| (p, Kind::Phone)))
    {
        match picture(&path, kind) {
            Ok((w, h, pixels)) if matches!(kind, Kind::Phone) => {
                if !seen.insert((w, h, pixels)) {
                    problems.push(format!(
                        "{}: choose a different gameplay screenshot",
                        path.strip_prefix(folder).unwrap_or(&path).display()
                    ));
                }
                if w.min(h) < 1080 {
                    continue;
                }
                wide += usize::from(w * 9 == h * 16);
                tall += usize::from(w * 16 == h * 9);
            }
            Ok(_) => {}
            Err(error) => problems.push(format!(
                "{}: {error}",
                path.strip_prefix(folder).unwrap_or(&path).display()
            )),
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    let mut result = format!(
        "Checked listing text, artwork and {} phone screenshots. Review all content before upload.",
        shots.len()
    );
    if wide.max(tall) < 3 {
        result.push_str(" For game recommendations, include three 1920 by 1080 or larger 16:9 images in the same orientation.");
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_requires_the_exact_focused_package() {
        let text = "  mCurrentFocus=Window{15b7 u0 org.pond.game/android.app.NativeActivity}";
        assert!(in_front(text, "org.pond.game"));
        assert!(!in_front(text, "org.pond"));
        assert!(!in_front("mCurrentFocus=null", "org.pond.game"));
        assert!(!in_front(
            &text.replace("mCurrentFocus", "mLastFocus"),
            "org.pond.game"
        ));
        assert!(phone_size(1080, 2400).is_ok());
        assert!(phone_size(720, 1800).is_err());
        assert!(phone_size(256, 320).is_err());
        assert!(phone_size(4096, 3072).is_err());
    }

    #[test]
    fn phone_listing_is_reusable_and_checks_alpha_text_and_screenshots() {
        let root = std::env::temp_dir().join(format!("listing {}", uuid::Uuid::new_v4()));
        let dir = root.join("Pond (Google Play 3)");
        fs::create_dir_all(&dir).unwrap();
        let bundle = dir.join("Pond.aab");
        fs::write(&bundle, []).unwrap();
        let report = dir.join("play-release.json");
        fs::write(&report, r#"{"applicationId":"../elsewhere"}"#).unwrap();
        assert!(Listing::for_bundle(&bundle).is_err());
        fs::write(&report, r#"{"applicationId":"org.pond.game"}"#).unwrap();
        image::RgbaImage::new(512, 512)
            .save(dir.join("play-icon.png"))
            .unwrap();
        let listing = Listing::for_bundle(&bundle).unwrap();
        let folder = listing.prepare().unwrap();
        assert!(check(&folder).unwrap_err().contains("featureGraphic"));
        for (file, _) in TEXTS {
            fs::write(folder.join(file), "Pond in the rain").unwrap();
        }
        let screen = || image::DynamicImage::new_rgba8(360, 640);
        let first = listing.save(screen()).unwrap();
        assert_eq!(image::open(&first).unwrap().color(), ColorType::Rgb8);
        assert!(listing.save(screen()).is_err());
        assert!(check(&folder).unwrap_err().contains("2 to 8"));
        listing
            .save(image::DynamicImage::new_rgba8(640, 360))
            .unwrap();
        let feature = folder.join("images/featureGraphic.png");
        image::RgbaImage::new(1024, 500).save(&feature).unwrap();
        assert!(check(&folder).unwrap_err().contains("24-bit"));
        image::RgbImage::new(1024, 500).save(&feature).unwrap();
        let folder = listing.prepare().unwrap();
        assert_eq!(
            fs::read_to_string(folder.join("title.txt")).unwrap(),
            "Pond in the rain"
        );
        assert!(check(&folder).is_ok());
        let duplicate = folder.join(SHOTS).join("manual.png");
        fs::copy(&first, &duplicate).unwrap();
        assert!(check(&folder).unwrap_err().contains("different gameplay"));
        fs::remove_file(duplicate).unwrap();
        fs::write(folder.join("title.txt"), "a".repeat(31)).unwrap();
        assert!(check(&folder).unwrap_err().contains("title.txt"));
        fs::remove_dir_all(root).unwrap();
    }
}
