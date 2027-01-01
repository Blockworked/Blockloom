//! Clips: bringing one in, taking it apart into pictures, and following a
//! mark through them (`blockloom_motion::film`).
//!
//! What was filmed stays under `footage/` in its example's folder. That has a
//! `.gitignore` of its own which leaves out everything in it, no build looks
//! there, and a project ZIP leaves all of `references/` out.

use super::files;
use blockloom_motion::film::{Film, Gray, Reel};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// The folder in an example's folder.
pub(super) const FOOTAGE: &str = "footage";
/// The most pictures of a clip that are used, and how wide they are at most.
const MOST: usize = 1800;
const WIDE: u32 = 1280;
const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const PICTURES: [&str; 6] = ["png", "jpg", "jpeg", "bmp", "webp", "tga"];

/// Where a clip's pictures are, under its example's folder.
pub(super) fn folder(film: &Film) -> String {
    format!("{FOOTAGE}/{}", film.sha256.get(..16).unwrap_or_default())
}

pub(super) fn picture(film: &Film, n: u32) -> String {
    format!("{}/{:05}.jpg", folder(film), n + 1)
}

fn ending(file: &Path) -> String {
    let own = file.extension().map(|e| e.to_string_lossy().to_lowercase());
    own.unwrap_or_default()
}

/// Brings in a clip: a video file, a moving GIF, or a folder of pictures (or
/// any one of them) in order.
pub(super) fn bring(home: &Path, file: &Path) -> Result<Film, String> {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or("Pick a clip, or a folder of pictures")?;
    let bad = |e: String| format!("{name}: {e}");
    let meta = std::fs::metadata(file).map_err(|e| bad(e.to_string()))?;
    if meta.is_file() && meta.len() > MAX_BYTES {
        return Err(bad(
            "that is over 2 GiB: cut out the part that counts".into()
        ));
    }
    let footage = home.join(FOOTAGE);
    std::fs::create_dir_all(&footage).map_err(|e| bad(e.to_string()))?;
    // Git leaves out everything in here, and this file as well.
    blockloom_core::files::write_atomic(&footage.join(".gitignore"), "*\n")?;
    // It is taken apart beside where it goes, so nobody finds half of one.
    let work = tempfile::Builder::new()
        .prefix(".bringing-")
        .tempdir_in(&footage)
        .map_err(|e| bad(e.to_string()))?;
    let mut film = if meta.is_dir() || PICTURES.contains(&ending(file).as_str()) {
        still(file, work.path())
    } else if ending(file) == "gif" {
        moving(file, work.path())
    } else {
        video(file, work.path())
    }
    .map_err(bad)?;
    if film.pictures < 5 {
        return Err(bad(format!(
            "it has {} pictures, which is too few to follow anything",
            film.pictures
        )));
    }
    film.name = name;
    film.to = film.pictures - 1;
    film.held = true;
    let to = home.join(folder(&film));
    if !to.exists() {
        std::fs::rename(work.keep(), &to).map_err(|e| e.to_string())?;
    }
    Ok(film)
}

/// Deletes the pictures of clips no example names any more.
pub(super) fn tidy(home: &Path, used: &[&Film]) {
    let all = std::fs::read_dir(home.join(FOOTAGE));
    for entry in all.into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // Its name is a hash, or one of a clip that was never brought in.
        let own = name.len() == 16 && name.chars().all(|c| c.is_ascii_hexdigit());
        let used = used.iter().any(|f| f.sha256.starts_with(&name));
        if (own && !used || name.starts_with(".bringing-"))
            && let Err(e) = std::fs::remove_dir_all(entry.path())
        {
            tracing::warn!("Couldn't tidy {}: {e}", entry.path().display());
        }
    }
}

/// Writes a picture down, no wider than it has to be.
fn keep(image: image::DynamicImage, to: &Path, n: usize) -> Result<[u32; 2], String> {
    let image = if image.width() > WIDE {
        image.resize(WIDE, u32::MAX, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let image = image.to_rgb8();
    let file = std::fs::File::create(to.join(format!("{:05}.jpg", n + 1)));
    let mut file = std::io::BufWriter::new(file.map_err(|e| e.to_string())?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 95)
        .encode_image(&image)
        .map_err(|e| e.to_string())?;
    Ok([image.width(), image.height()])
}

/// Numbers in names count as numbers: 2 comes before 10.
fn order(name: &str) -> Vec<(String, u64)> {
    let mut out = vec![(String::new(), 0u64)];
    let mut digits = false;
    for c in name.chars() {
        let digit = c.to_digit(10).map(u64::from);
        if digit.is_none() && digits {
            out.push((String::new(), 0));
        }
        digits = digit.is_some();
        if let Some(last) = out.last_mut() {
            match digit {
                Some(d) => last.1 = last.1.saturating_mul(10).saturating_add(d),
                None => last.0.push(c),
            }
        }
    }
    out
}

/// A folder of pictures. Nothing in them says how fast they went by.
fn still(file: &Path, to: &Path) -> Result<Film, String> {
    let (folder, kind) = if file.is_dir() {
        (file, None)
    } else {
        (
            file.parent().ok_or("it is in no folder")?,
            Some(ending(file)),
        )
    };
    let all = std::fs::read_dir(folder).map_err(|e| e.to_string())?;
    let mut all: Vec<PathBuf> = all
        .flatten()
        .map(|e| e.path())
        .filter(|p| match &kind {
            Some(kind) => ending(p) == *kind,
            None => PICTURES.contains(&ending(p).as_str()),
        })
        .collect();
    all.sort_by_key(|p| {
        p.file_name()
            .map(|n| order(&n.to_string_lossy().to_lowercase()))
    });
    if all.len() > MOST {
        return Err(format!(
            "there are over {MOST} pictures: use a shorter stretch"
        ));
    }
    let (mut size, mut sums) = (None, String::new());
    for (n, one) in all.iter().enumerate() {
        let bytes = std::fs::read(one).map_err(|e| e.to_string())?;
        sums += &files::hash(&bytes);
        let image = image::load_from_memory(&bytes)
            .map_err(|e| format!("{} isn't a picture: {e}", one.display()))?;
        let own = keep(image, to, n)?;
        if *size.get_or_insert(own) != own {
            return Err("its pictures aren't all of one size".into());
        }
    }
    Ok(Film {
        sha256: files::hash(sums.as_bytes()),
        size: size.unwrap_or_default(),
        pictures: all.len() as u32,
        ..Film::default()
    })
}

fn moving(file: &Path, to: &Path) -> Result<Film, String> {
    use image::AnimationDecoder;
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    let reader = std::io::Cursor::new(&bytes);
    let gif = image::codecs::gif::GifDecoder::new(reader).map_err(|e| e.to_string())?;
    let (mut size, mut times) = ([0; 2], vec![0.0]);
    for (n, frame) in gif.into_frames().enumerate() {
        if n >= MOST {
            return Err(format!(
                "it has over {MOST} pictures: use a shorter stretch"
            ));
        }
        let frame = frame.map_err(|e| e.to_string())?;
        let (a, b) = frame.delay().numer_denom_ms();
        let last = times[times.len() - 1];
        times.push(last + f64::from(a) / f64::from(b.max(1)) / 1000.0);
        size = keep(frame.into_buffer().into(), to, n)?;
    }
    times.pop();
    Ok(timed(files::hash(&bytes), size, &times))
}

/// Says how fast pictures went by, from when each was taken.
fn timed(sha256: String, size: [u32; 2], times: &[f64]) -> Film {
    let count = times.len();
    let whole = times.last().zip(times.first()).map_or(0.0, |(b, a)| b - a);
    let beat = whole / count.saturating_sub(1).max(1) as f64;
    let first = times.first().copied().unwrap_or_default();
    let even = times
        .iter()
        .enumerate()
        .all(|(n, t)| (t - first - n as f64 * beat).abs() < 0.2 * beat);
    Film {
        sha256,
        size,
        pictures: count as u32,
        rate: if beat > 0.0 {
            (1e4 / beat).round() / 1e4
        } else {
            0.0
        },
        times: if even {
            vec![]
        } else {
            times.iter().map(|t| t - first).collect()
        },
        ..Film::default()
    }
}

const NO_FFMPEG: &str = "a video is taken apart by ffmpeg, which isn't on this computer: install it, or bring the clip in as a GIF or a folder of pictures";

/// A program of ffmpeg's: the one `BLOCKLOOM_FFMPEG` has in its folder, or
/// the one on the path.
fn ffmpeg(name: &str) -> std::process::Command {
    let program = match std::env::var_os("BLOCKLOOM_FFMPEG") {
        Some(folder) => Path::new(&folder).join(name),
        None => name.into(),
    };
    let mut command = blockloom_core::process::background_command(&program);
    // It reads the one file and goes nowhere a file may point it to.
    command.stdin(Stdio::null()).args([
        "-hide_banner",
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
    ]);
    command
}

fn video(file: &Path, to: &Path) -> Result<Film, String> {
    let file = file.canonicalize().map_err(|e| e.to_string())?;
    let run = |mut command: std::process::Command| {
        let done = command.output().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => NO_FFMPEG.to_string(),
            _ => e.to_string(),
        })?;
        if done.status.success() {
            return Ok(done.stdout);
        }
        let words = String::from_utf8_lossy(&done.stderr);
        let last = words.trim().lines().last().unwrap_or("no reason given");
        Err(format!("ffmpeg can't read it ({last}): save it as an MP4"))
    };
    let mut ask = ffmpeg("ffprobe");
    ask.args([
        "-select_streams",
        "v:0",
        "-show_entries",
        "frame=best_effort_timestamp_time",
        "-read_intervals",
    ])
    .arg(format!("%+#{}", MOST + 1))
    .args(["-of", "json"])
    .arg(&file);
    let told: Value = serde_json::from_slice(&run(ask)?).map_err(|e| e.to_string())?;
    let times: Vec<f64> = told["frames"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["best_effort_timestamp_time"].as_str()?.parse().ok())
        .collect();
    if times.len() > MOST {
        return Err(format!(
            "it has over {MOST} pictures: cut out the part that counts"
        ));
    }
    let mut take = ffmpeg("ffmpeg");
    take.arg("-i")
        .arg(&file)
        .args(["-map", "0:v:0", "-fps_mode", "passthrough", "-vf"])
        .arg(format!("scale='min({WIDE},iw)':-2"))
        .args(["-q:v", "2", "-frames:v"])
        .arg(MOST.to_string())
        .arg(to.join("%05d.jpg"));
    run(take)?;
    let count = (1..).take_while(|n| to.join(format!("{n:05}.jpg")).is_file());
    let count = count.count();
    if count == 0 {
        return Err("there are no pictures in it".into());
    }
    let size = image::image_dimensions(to.join("00001.jpg")).map_err(|e| e.to_string())?;
    let times = &times[..times.len().min(count)];
    let sum = files::hash_file(&file)?;
    let mut film = timed(sum, [size.0, size.1], times);
    film.pictures = count as u32;
    if times.len() < count {
        film.times = vec![];
    }
    Ok(film)
}

/// A clip's pictures, read as they are asked for.
pub(super) struct Pictures<'a> {
    pub home: &'a Path,
    pub film: &'a Film,
}

impl Reel for Pictures<'_> {
    fn picture(&mut self, n: u32) -> Result<Gray, String> {
        let file = self.home.join(picture(self.film, n));
        let image = image::open(&file).map_err(|_| {
            "The pictures of this clip aren't on this computer: bring it in again to go on with it"
                .to_string()
        })?;
        let image = image.to_luma8();
        Ok(Gray {
            wide: image.width() as usize,
            high: image.height() as usize,
            shades: image.into_raw(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_come_in_order_and_say_no_rate_of_their_own() {
        let from = tempfile::tempdir().unwrap();
        for n in [1, 2, 10, 9, 3, 4] {
            let image = image::RgbImage::from_pixel(64, 48, image::Rgb([n * 20, 0, 0]));
            image.save(from.path().join(format!("a{n}.png"))).unwrap();
        }
        let home = tempfile::tempdir().unwrap();
        let film = bring(home.path(), from.path()).unwrap();
        assert_eq!((film.pictures, film.rate, film.size), (6, 0.0, [64, 48]));
        assert!(film.beat().is_none());
        let last = Pictures {
            home: home.path(),
            film: &film,
        }
        .picture(5)
        .unwrap();
        assert!(
            last.shades[0] > 55,
            "the tenth is the last: {}",
            last.shades[0]
        );
        let ignore = home.path().join(FOOTAGE).join(".gitignore");
        assert_eq!(std::fs::read_to_string(ignore).unwrap(), "*\n");
    }

    #[test]
    fn times_that_arent_even_are_kept() {
        let even = timed(String::new(), [1, 1], &[0.1, 0.1334, 0.1667, 0.2]);
        assert!((even.rate - 30.0).abs() < 0.1 && even.times.is_empty());
        let uneven = timed(String::new(), [1, 1], &[0.0, 0.03, 0.1, 0.12]);
        assert_eq!(uneven.times, [0.0, 0.03, 0.1, 0.12]);
    }
}
