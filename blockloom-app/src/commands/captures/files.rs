//! A capture's raw files: brought in as copies beside its document, where no
//! build looks, and read back only when they are still what they were.

use blockloom_capture::calibrate::calibrate;
use blockloom_capture::camera::{Lens, LensKind, Orient, Pose};
use blockloom_capture::read::{self, Cloud, stem};
use blockloom_capture::spec::{Capture, DepthKind, DepthSource, Level, Scan, Shot, Source, Splats};
use blockloom_capture::view::{Depth, Photo, View, each, round, spots};
use blockloom_capture::work::Ready;
use blockloom_capture::{splat, stereo};
use blockloom_core::{captured, private};
use glam::{DVec2, DVec3};
use image::ImageDecoder;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The biggest raw file that is taken in.
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_EDGE: u32 = 8192;

pub(super) fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The folder a capture's document and files are in, under the project.
pub(super) fn folder(path: &str) -> Result<&str, String> {
    let inside = path
        .strip_prefix(captured::DIR)
        .is_some_and(|rest| rest.starts_with('/'));
    if !inside || !path.ends_with(&format!(".{}", captured::EXTENSION)) || path.contains("..") {
        return Err(format!(
            "A capture is a .{} under {}: pick one from the list",
            captured::EXTENSION,
            captured::DIR
        ));
    }
    Ok(path.rsplit_once('/').map_or("", |(folder, _)| folder))
}

pub(super) fn open(dir: &Path, path: &str) -> Result<Capture, String> {
    folder(path)?;
    Capture::parse(&private::text(dir, path).map_err(|e| format!("{path}: {e}"))?)
}

pub(super) fn save(dir: &Path, path: &str, capture: &Capture) -> Result<(), String> {
    folder(path)?;
    let file = dir.join(path);
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    blockloom_core::files::write_atomic(&file, &capture.write())
}

/// Every capture of a project, by path.
pub(super) fn all(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let folders = std::fs::read_dir(dir.join(captured::DIR));
    for folder in folders.into_iter().flatten().flatten() {
        let files = std::fs::read_dir(folder.path());
        for file in files.into_iter().flatten().flatten() {
            let (folder, name) = (folder.file_name(), file.file_name());
            let (folder, name) = (folder.to_string_lossy(), name.to_string_lossy());
            if name.ends_with(&format!(".{}", captured::EXTENSION)) {
                out.push(format!("{}/{folder}/{name}", captured::DIR));
            }
        }
    }
    out.sort();
    out
}

fn picture(name: &str, bytes: &[u8]) -> Result<(image::DynamicImage, Orient), String> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("{name}: {e}"))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    reader.limits(limits);
    let bad = |e: image::ImageError| {
        format!("{name} can't be read as a picture of up to {MAX_EDGE} pixels a side: {e}")
    };
    let mut decoder = reader.into_decoder().map_err(bad)?;
    let way = decoder.orientation().map_or(1, |o| o.to_exif());
    let picture = image::DynamicImage::from_decoder(decoder).map_err(bad)?;
    Ok((picture, Orient::try_from(way).unwrap_or_default()))
}

/// The lens a photo says it was taken with, by its length on 35 mm film.
fn said_lens(bytes: &[u8]) -> Option<f64> {
    let at = bytes.windows(6).position(|w| w == b"Exif\0\0")? + 6;
    let tiff = &bytes[at..];
    let big = tiff.starts_with(b"MM");
    let two = |at: usize| -> Option<u16> {
        let b: [u8; 2] = tiff.get(at..at + 2)?.try_into().ok()?;
        Some(if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    };
    let four = |at: usize| -> Option<usize> {
        let b: [u8; 4] = tiff.get(at..at + 4)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        } as usize)
    };
    let find = |table: usize, tag: u16| -> Option<usize> {
        (0..two(table)? as usize)
            .map(|n| table + 2 + n * 12)
            .find(|at| two(*at) == Some(tag))
    };
    let more = four(find(four(4)?, 0x8769)? + 8)?;
    let film = two(find(more, 0xA405)? + 8)?;
    (film > 0).then(|| f64::from(film))
}

/// How a photo's depth, or a depth map of its own, is written.
struct RawDepth {
    size: [u32; 2],
    steps: Vec<f32>,
}

fn raw_depth(name: &str, bytes: &[u8]) -> Result<RawDepth, String> {
    if name.to_lowercase().ends_with(".pfm") {
        return pfm(name, bytes);
    }
    let (picture, _) = picture(name, bytes)?;
    let size = [picture.width(), picture.height()];
    let steps = match picture {
        image::DynamicImage::ImageLuma16(p) => p.into_raw().into_iter().map(f32::from).collect(),
        image::DynamicImage::ImageRgb32F(p) => p.pixels().map(|p| p.0[0]).collect(),
        image::DynamicImage::ImageRgba32F(p) => p.pixels().map(|p| p.0[0]).collect(),
        _ => {
            return Err(format!(
                "{name} has too few steps to be depth: save it as a 16-bit grey PNG, an EXR or a PFM"
            ));
        }
    };
    Ok(RawDepth { size, steps })
}

fn pfm(name: &str, bytes: &[u8]) -> Result<RawDepth, String> {
    let bad = || format!("{name} isn't a whole one-channel PFM: save it again");
    let mut words = Vec::new();
    let mut at = 0;
    while words.len() < 4 {
        let end = at
            + bytes[at..]
                .iter()
                .position(u8::is_ascii_whitespace)
                .ok_or_else(bad)?;
        if end > at {
            words.push(std::str::from_utf8(&bytes[at..end]).map_err(|_| bad())?);
        }
        at = end + 1;
        if at > 256 {
            return Err(bad());
        }
    }
    let [kind, w, h, order] = words[..] else {
        return Err(bad());
    };
    let size = [w, h].map(|v| v.parse::<u32>().unwrap_or(0));
    let big = order.parse::<f64>().map_err(|_| bad())? > 0.0;
    let count = size[0] as usize * size[1] as usize;
    if kind != "Pf" || size.iter().any(|v| *v == 0 || *v > MAX_EDGE) || bytes.len() - at < count * 4
    {
        return Err(bad());
    }
    let read = |b: &[u8]| {
        let b = [b[0], b[1], b[2], b[3]];
        if big {
            f32::from_be_bytes(b)
        } else {
            f32::from_le_bytes(b)
        }
    };
    let all: Vec<f32> = bytes[at..at + count * 4]
        .chunks_exact(4)
        .map(read)
        .collect();
    // Its rows go from the bottom up.
    let steps = all
        .chunks_exact(size[0] as usize)
        .rev()
        .flatten()
        .copied()
        .collect();
    Ok(RawDepth { size, steps })
}

/// What somebody brings in, beyond what the files say themselves.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Wish {
    /// In pixels of the photo.
    pub focal: Option<f64>,
    pub centre: Option<[f64; 2]>,
    /// Metres that one step of a depth map, scan or splat file is.
    pub step: Option<f64>,
    /// How far off depth or scan points usually are, a metre away.
    pub off: Option<f64>,
    pub far: Option<f64>,
    /// Depth is straight to the spot and not along the camera's way.
    pub range: bool,
    /// Where the scanner stood.
    pub stood: Option<[f64; 3]>,
    pub pose: Option<Pose>,
    pub pass: String,
    /// Keep them to check with.
    pub held: bool,
    /// `photo`, `depth`, `scan`, `splats` or `cameras`, where the name
    /// doesn't say.
    pub kind: String,
}

fn kind_of(name: &str, wish: &Wish) -> &'static str {
    let lower = name.to_lowercase();
    let ends = |all: &[&str]| all.iter().any(|e| lower.ends_with(e));
    match wish.kind.as_str() {
        "photo" => return "photo",
        "depth" => return "depth",
        "scan" => return "scan",
        "splats" => return "splats",
        "cameras" => return "cameras",
        _ => {}
    }
    if ends(&[".ply", ".obj"]) {
        "scan"
    } else if ends(&[".txt", ".json"]) {
        "cameras"
    } else if ends(&[".pfm", ".exr"]) || stem(&lower).ends_with("depth") {
        "depth"
    } else if ends(&[".png", ".jpg", ".jpeg", ".webp", ".tga", ".bmp"]) {
        "photo"
    } else {
        ""
    }
}

/// The word two files of one shot share.
fn shared(name: &str) -> String {
    let word = stem(name).to_lowercase();
    let word = word.strip_suffix("depth").unwrap_or(&word);
    word.trim_end_matches(['-', '_', '.', ' ']).to_string()
}

/// Copies files into a capture and answers what each became.
pub(super) fn bring(
    dir: &Path,
    path: &str,
    capture: &mut Capture,
    files: &[PathBuf],
    wish: &Wish,
) -> Result<Vec<String>, String> {
    let home = dir.join(folder(path)?);
    let mut read = Vec::new();
    for file in files {
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or("Pick files, not folders")?;
        let meta = std::fs::metadata(file).map_err(|e| format!("{name}: {e}"))?;
        if !meta.is_file() || meta.len() > MAX_BYTES {
            return Err(format!("{name} is not a file of up to 64 MiB: split it up"));
        }
        let kind = kind_of(&name, wish);
        if kind.is_empty() {
            return Err(format!(
                "{name} is no photo, depth map, scan or camera list: say which kind it is"
            ));
        }
        let bytes = std::fs::read(file).map_err(|e| format!("{name}: {e}"))?;
        read.push((kind, name, bytes));
    }
    // Photos first, so that depth and cameras find theirs.
    let order = ["photo", "depth", "scan", "splats", "cameras"];
    read.sort_by_key(|(kind, ..)| order.iter().position(|o| o == kind));
    let mut told = Vec::new();
    let mut copies: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut keep =
        |capture: &Capture, kind: &str, name: &str, bytes: &[u8]| -> Result<Source, String> {
            let sha256 = hash(bytes);
            if let Some(same) = capture.sources().find(|s| s.sha256 == sha256) {
                return Err(format!(
                    "{name} is already here as {}: leave it out",
                    same.file
                ));
            }
            let clean: String = name
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || "._- ".contains(c) {
                        c
                    } else {
                        '-'
                    }
                })
                .collect();
            let taken =
                |file: &str| capture.sources().any(|s| s.file == file) || home.join(file).exists();
            let file = (1..)
                .map(|n| match n {
                    1 => format!("{kind}/{clean}"),
                    n => format!("{kind}/{n}-{clean}"),
                })
                .find(|file| !taken(file))
                .unwrap_or_default();
            copies.push((home.join(&file), bytes.to_vec()));
            Ok(Source { file, sha256 })
        };
    let lists: Vec<(String, String)> = read
        .iter()
        .filter(|(kind, ..)| *kind == "cameras")
        .map(|(_, name, bytes)| (name.clone(), String::from_utf8_lossy(bytes).into_owned()))
        .collect();
    for (kind, name, bytes) in &read {
        match *kind {
            "photo" => {
                let (picture, orient) = picture(name, bytes)?;
                let size = orient.size([picture.width(), picture.height()]);
                let lens = match lens_for(capture, size, wish, bytes) {
                    Some(lens) => lens,
                    // A list of cameras may still say.
                    None if !lists.is_empty() => String::new(),
                    None => {
                        return Err(format!(
                            "{name} doesn't say how strong its lens is: give its focal length in pixels, or bring the cameras.txt or transforms.json of the tool that placed the photos"
                        ));
                    }
                };
                let source = keep(capture, "photos", name, bytes)?;
                let word = shared(name);
                let waiting = capture.shots.iter_mut().find(|s| {
                    s.photo.is_none()
                        && s.depth
                            .as_ref()
                            .is_some_and(|d| shared(&d.source.file) == word)
                });
                if let Some(shot) = waiting {
                    (shot.photo, shot.orient) = (Some(source), orient);
                    told.push(format!("{name}: the photo of {}", shot.id));
                    continue;
                }
                let id = capture.fresh(&word);
                capture.shots.push(Shot {
                    id: id.clone(),
                    lens,
                    photo: Some(source),
                    orient,
                    pose: wish.pose,
                    pass: wish.pass.clone(),
                    held: wish.held,
                    ..Shot::default()
                });
                told.push(format!("{name}: shot {id}"));
            }
            "depth" => {
                let raw = raw_depth(name, bytes)?;
                let source = keep(capture, "depth", name, bytes)?;
                let word = shared(name);
                let found = capture.shots.iter().position(|s| {
                    s.depth.is_none() && s.photo.as_ref().is_some_and(|p| shared(&p.file) == word)
                });
                let float = !name.to_lowercase().ends_with(".png");
                let mut depth = DepthSource {
                    source,
                    step: wish.step.unwrap_or(if float { 1.0 } else { 0.001 }),
                    kind: if wish.range {
                        DepthKind::Range
                    } else {
                        DepthKind::Ahead
                    },
                    off: wish.off.unwrap_or(0.004),
                    far: wish.far.unwrap_or(0.0),
                    lens: None,
                };
                let n = match found {
                    Some(n) => {
                        // Another shape than the photo is another lens.
                        let own = capture.lens(&capture.shots[n].lens).map(|l| l.size);
                        let alike = own.is_none_or(|[w, h]| {
                            (f64::from(raw.size[0]) * f64::from(h)
                                / (f64::from(raw.size[1]) * f64::from(w))
                                - 1.0)
                                .abs()
                                < 0.02
                        });
                        if !alike {
                            depth.lens = Some(lens_for(capture, raw.size, wish, &[]).ok_or_else(|| {
                                format!("{name} is of another shape than its photo: give its own focal length in pixels")
                            })?);
                        }
                        n
                    }
                    None => {
                        let lens = lens_for(capture, raw.size, wish, &[]).ok_or_else(|| {
                            format!(
                                "{name} goes with no photo here: give its focal length in pixels"
                            )
                        })?;
                        let id = capture.fresh(&word);
                        capture.shots.push(Shot {
                            id,
                            lens,
                            pose: wish.pose,
                            pass: wish.pass.clone(),
                            held: wish.held,
                            ..Shot::default()
                        });
                        capture.shots.len() - 1
                    }
                };
                capture.shots[n].depth = Some(depth);
                told.push(format!("{name}: depth of {}", capture.shots[n].id));
            }
            "scan" | "splats" => {
                let cloud = read::cloud(name, bytes)?;
                let step = wish.step.unwrap_or(1.0);
                if *kind == "splats" {
                    splat::splats(&cloud)?;
                    let source = keep(capture, "splats", name, bytes)?;
                    capture.splats = Some(Splats { source, step });
                    told.push(format!(
                        "{name}: {} splats, to look at only",
                        cloud.points.len()
                    ));
                    continue;
                }
                let source = keep(capture, "scans", name, bytes)?;
                let id = capture.fresh(&stem(name));
                capture.scans.push(Scan {
                    id: id.clone(),
                    source,
                    step,
                    pose: wish.pose.unwrap_or_default(),
                    stood: wish.stood.map(DVec3::from),
                    off: wish.off.unwrap_or(0.004),
                    pass: wish.pass.clone(),
                    held: wish.held,
                });
                told.push(format!("{name}: scan {id}, {} points", cloud.points.len()));
            }
            _ => {}
        }
    }
    if !lists.is_empty() {
        told.push(place(capture, &lists)?);
    }
    if let Some(shot) = capture.shots.iter().find(|s| s.lens.is_empty()) {
        return Err(format!(
            "The camera list doesn't name shot {}: leave it out, or give its focal length in pixels",
            shot.id
        ));
    }
    capture.check()?;
    for (file, bytes) in copies {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        std::fs::write(&file, bytes).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(told)
}

/// The lens of a picture this size: one that is here, or one somebody or the
/// photo itself tells of.
fn lens_for(capture: &mut Capture, size: [u32; 2], wish: &Wish, bytes: &[u8]) -> Option<String> {
    let wide = f64::from(size[0].max(size[1]));
    let told = wish.focal.or_else(|| Some(said_lens(bytes)? / 36.0 * wide));
    let same = |l: &&Lens| {
        l.kind == LensKind::Flat
            && l.size == size
            && told.is_none_or(|f| (l.focal[0] - f).abs() < f * 1e-6)
    };
    if let Some(lens) = capture.lenses.iter().find(same) {
        return Some(lens.id.clone());
    }
    let mut lens = Lens::flat(&capture.fresh("lens"), size, told?);
    if let Some(centre) = wish.centre {
        lens.centre = centre;
    }
    let id = lens.id.clone();
    capture.lenses.push(lens);
    Some(id)
}

/// Puts photos where another tool says they were taken from.
fn place(capture: &mut Capture, lists: &[(String, String)]) -> Result<String, String> {
    let named = |part: &str| lists.iter().find(|(n, _)| n.to_lowercase().contains(part));
    let told = if let Some((_, text)) = lists
        .iter()
        .find(|(n, _)| n.to_lowercase().ends_with(".json"))
    {
        read::transforms(text)?
    } else {
        let (Some((_, cameras)), Some((_, images))) = (named("cameras"), named("images")) else {
            return Err(
                "COLMAP's list is two files: bring cameras.txt and images.txt together".into(),
            );
        };
        read::colmap(cameras, images)?
    };
    let mut ids = std::collections::BTreeMap::new();
    for lens in &told.lenses {
        let id = capture.fresh(&format!("lens-{}", lens.id));
        ids.insert(lens.id.clone(), id.clone());
        capture.lenses.push(Lens { id, ..lens.clone() });
    }
    let mut placed = 0;
    for (from, photo, _) in &told.shots {
        let word = stem(photo).to_lowercase();
        let own = capture.shots.iter_mut().find(|s| {
            s.photo
                .as_ref()
                .is_some_and(|p| stem(&p.file).to_lowercase() == word)
        });
        if let Some(shot) = own {
            shot.lens = ids.get(&from.lens).cloned().unwrap_or_default();
            shot.pose = from.pose;
            placed += 1;
        }
    }
    let used: std::collections::BTreeSet<String> =
        capture.shots.iter().map(|s| s.lens.clone()).collect();
    capture
        .lenses
        .retain(|l| used.contains(&l.id) || !ids.values().any(|id| *id == l.id));
    if placed == 0 {
        return Err(
            "The camera list names none of the photos here: bring the photos it is of".into(),
        );
    }
    if let Some(up) = told.up {
        capture.level = Level::Given { up };
    }
    Ok(format!(
        "{placed} of {} photos have their place",
        capture.shots.len()
    ))
}

fn raw(dir: &Path, home: &str, source: &Source) -> Result<Vec<u8>, String> {
    let bytes = private::read(dir, &format!("{home}/{}", source.file))
        .map_err(|e| format!("{}: {e}", source.file))?;
    if !source.sha256.is_empty() && hash(&bytes) != source.sha256 {
        return Err(format!(
            "{} is not the file that was brought in: put that one back, or bring this one in as a new shot",
            source.file
        ));
    }
    Ok(bytes)
}

/// A shot's photo, the right way up.
pub(super) fn photo(dir: &Path, path: &str, shot: &Shot) -> Result<Photo, String> {
    let source = shot.photo.as_ref().ok_or("That shot has no photo")?;
    let (picture, _) = picture(&source.file, &raw(dir, folder(path)?, source)?)?;
    let stored = [picture.width(), picture.height()];
    let pixels: Vec<[u8; 3]> = picture.into_rgb8().pixels().map(|p| p.0).collect();
    Ok(Photo {
        size: shot.orient.size(stored),
        rgb: shot.orient.upright(stored, &pixels),
    })
}

/// Reads everything a capture may use and puts it in the world.
pub(super) fn load(
    dir: &Path,
    path: &str,
    capture: &Capture,
    tell: &(dyn Fn(&str, f32) + Sync),
) -> Result<Ready, String> {
    capture.check()?;
    capture.allowed()?;
    let home = folder(path)?;
    let calibration = calibrate(capture);
    for claim in [&calibration.size, &calibration.up] {
        if !claim.holds() {
            return Err(claim.why.clone());
        }
    }
    let scale = calibration.frame.scale;
    let passes: Vec<&str> = {
        let shots = capture.shots.iter().map(|s| s.pass.as_str());
        let mut all: Vec<&str> = shots
            .chain(capture.scans.iter().map(|s| s.pass.as_str()))
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    };
    let pass = |name: &str| passes.iter().position(|p| *p == name).unwrap_or(0).min(30) as u8;
    let shots: Vec<(&Shot, Pose)> = capture
        .shots
        .iter()
        .filter(|s| !s.off)
        .filter_map(|s| Some((s, *calibration.poses.get(&s.id)?)))
        .collect();
    tell("Reading the shots", 0.0);
    let views: Result<Vec<View>, String> = each(shots, |(shot, pose)| {
        let named = |why: String| format!("Shot {}: {why}", shot.id);
        let lens = capture
            .lens(&shot.lens)
            .ok_or_else(|| named("it has no lens".into()))?;
        let photo = shot
            .photo
            .as_ref()
            .map(|_| photo(dir, path, shot))
            .transpose()?;
        if photo.as_ref().is_some_and(|p| p.size != lens.size) {
            return Err(named(
                "its photo is of another size than its lens says".into(),
            ));
        }
        let mut deep = lens.clone();
        let mut depth = None;
        let mut off = 0.004;
        if let Some(source) = &shot.depth {
            let raw = raw_depth(&source.source.file, &raw(dir, home, &source.source)?)?;
            let own = source
                .lens
                .as_deref()
                .and_then(|id| capture.lens(id))
                .unwrap_or(lens);
            deep = own.sized(raw.size);
            // How far off grows with the square of how far, so lengths made
            // longer are off by less for each metre.
            off = source.off / scale;
            let mut metres = Vec::with_capacity(raw.steps.len());
            for (n, step) in raw.steps.iter().enumerate() {
                let mut z = f64::from(*step) * source.step;
                if source.kind == DepthKind::Range {
                    let px = [n as u32 % raw.size[0], n as u32 / raw.size[0]];
                    let ray = deep.ray(DVec2::new(f64::from(px[0]) + 0.5, f64::from(px[1]) + 0.5));
                    z = ray.map_or(0.0, |r| z / r.length());
                }
                let good = z.is_finite() && z > 0.0 && (source.far <= 0.0 || z <= source.far);
                metres.push(if good { (z * scale) as f32 } else { 0.0 });
            }
            depth = Some(Arc::new(Depth {
                size: raw.size,
                metres,
            }));
        }
        Ok(View {
            id: shot.id.clone(),
            pass: pass(&shot.pass),
            pose,
            lens: lens.clone(),
            photo: photo.map(Arc::new),
            deep,
            depth,
            off,
            held: shot.held,
        })
    })
    .into_iter()
    .collect();
    let mut views = views?;
    let mut loose = Vec::new();
    let mut loose_off = 0.0f64;
    for scan in capture.scans.iter().filter(|s| !s.held) {
        let named = |why: String| format!("Scan {}: {why}", scan.id);
        let mut cloud: Cloud = read::cloud(&scan.source.file, &raw(dir, home, &scan.source)?)?;
        let put = |p: DVec3| calibration.frame.point(scan.pose.out(p * scan.step));
        let off = scan.off * scale;
        if let Some(stood) = scan.stood {
            let points: Vec<DVec3> = cloud
                .points
                .iter()
                .map(|p| put(glam::Vec3::from(*p).as_dvec3()))
                .collect();
            views.push(round(&scan.id, pass(&scan.pass), &points, put(stood), off));
            continue;
        }
        let turn = (calibration.frame.turn * scan.pose.turn).as_quat();
        for p in &mut cloud.points {
            *p = put(glam::Vec3::from(*p).as_dvec3()).as_vec3().to_array();
        }
        for n in &mut cloud.normals {
            *n = (turn * glam::Vec3::from(*n)).to_array();
        }
        loose.extend(spots(&cloud, capture.cell as f32 / 2.0).map_err(named)?);
        loose_off = loose_off.max(off);
    }
    if capture.stereo {
        let region = capture.region.or_else(|| stereo::guess(&views));
        stereo::deepen(&mut views, region, tell)?;
    }
    Ok(Ready {
        calibration,
        views,
        loose,
        off: loose_off,
    })
}

/// A capture's splats, in the world.
pub(super) fn splats(
    dir: &Path,
    path: &str,
    capture: &Capture,
) -> Result<Vec<splat::Splat>, String> {
    let source = capture
        .splats
        .as_ref()
        .ok_or("This capture has no splats: bring in the PLY a splat trainer saved")?;
    let cloud = read::cloud(
        &source.source.file,
        &raw(dir, folder(path)?, &source.source)?,
    )?;
    let frame = calibrate(capture).frame;
    let turn = frame.turn.as_quat();
    Ok(splat::splats(&cloud)?
        .into_iter()
        .map(|s| splat::Splat {
            at: frame.point(s.at.as_dvec3() * source.step).as_vec3(),
            size: s.size * (source.step * frame.scale) as f32,
            turn: turn * s.turn,
            ..s
        })
        .collect())
}
