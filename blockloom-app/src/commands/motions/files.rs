//! An example's files: its document, what was seen in each trial, kept by
//! what is in it and never changed, and the last match.

use blockloom_core::motions::{DIR, EXTENSION};
use blockloom_core::private;
use blockloom_motion::example::{
    FORMAT, Follows, Made, Motion, Source, TRACK, Touches, Track, Unit,
};
use blockloom_motion::film::Seen;
use sha2::{Digest, Sha256};
use std::path::Path;

/// What a match is saved as, beside its example.
const MATCH: &str = "blockmatch";
/// What following a mark through a clip came to is saved as.
const SEEN: &str = "blockseen";
const MAX_BYTES: u64 = 8 * 1024 * 1024;

pub(super) fn hash(bytes: &[u8]) -> String {
    let all = Sha256::digest(bytes);
    all.iter().map(|b| format!("{b:02x}")).collect()
}

/// The same of a file that may be too large to hold.
pub(super) fn hash_file(file: &Path) -> Result<String, String> {
    let mut sum = Sha256::new();
    let mut file = std::fs::File::open(file).map_err(|e| e.to_string())?;
    std::io::copy(&mut file, &mut sum).map_err(|e| e.to_string())?;
    let all = sum.finalize();
    Ok(all.iter().map(|b| format!("{b:02x}")).collect())
}

/// The folder an example is in, under the project.
pub(super) fn folder(path: &str) -> Result<&str, String> {
    let inside = path
        .strip_prefix(DIR)
        .is_some_and(|rest| rest.starts_with('/') && rest.matches('/').count() == 2);
    if !inside || !path.ends_with(&format!(".{EXTENSION}")) || path.contains("..") {
        return Err(format!(
            "An example is a .{EXTENSION} under {DIR}: pick one from the list"
        ));
    }
    Ok(path.rsplit_once('/').map_or("", |(folder, _)| folder))
}

pub(super) fn open(dir: &Path, path: &str) -> Result<Motion, String> {
    folder(path)?;
    Motion::parse(&private::text(dir, path).map_err(|e| format!("{path}: {e}"))?)
}

fn write(dir: &Path, path: &str, text: String) -> Result<(), String> {
    let file = dir.join(path);
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    blockloom_core::files::write_atomic(&file, text)
}

pub(super) fn save(dir: &Path, path: &str, motion: &Motion) -> Result<(), String> {
    folder(path)?;
    write(dir, path, motion.write())
}

/// Keeps what was seen under a name that says what is in it.
pub(super) fn keep(dir: &Path, path: &str, track: &Track) -> Result<Source, String> {
    track.check()?;
    let text = track.write();
    let sha256 = hash(text.as_bytes());
    let file = format!("{}.{TRACK}", &sha256[..16]);
    write(dir, &format!("{}/{file}", folder(path)?), text)?;
    Ok(Source { file, sha256 })
}

/// What was seen, if it is still what it was.
pub(super) fn track(dir: &Path, path: &str, source: &Source) -> Result<Track, String> {
    if source.file.contains(['/', '\\']) {
        return Err("That isn't a track of this example: add it again".into());
    }
    let text = private::text(dir, &format!("{}/{}", folder(path)?, source.file))
        .map_err(|e| format!("What was seen in it can't be read, {e}: add it again"))?;
    if hash(text.as_bytes()) != source.sha256 {
        return Err("Its file was changed since it was added: add it again as a new trial".into());
    }
    Track::parse(&text)
}

/// Keeps where a mark was followed to, the same way.
pub(super) fn keep_seen(dir: &Path, path: &str, seen: &Seen) -> Result<Source, String> {
    let text = serde_json::to_string(seen).map_err(|e| e.to_string())?;
    let sha256 = hash(text.as_bytes());
    let file = format!("{}.{SEEN}", &sha256[..16]);
    write(dir, &format!("{}/{file}", folder(path)?), text)?;
    Ok(Source { file, sha256 })
}

pub(super) fn seen(dir: &Path, path: &str, source: &Source) -> Option<Seen> {
    if source.file.contains(['/', '\\']) {
        return None;
    }
    let text = private::text(dir, &format!("{}/{}", folder(path).ok()?, source.file)).ok()?;
    serde_json::from_str(&text).ok()
}

fn match_file(path: &str) -> String {
    format!("{}{MATCH}", path.strip_suffix(EXTENSION).unwrap_or(path))
}

pub(super) fn save_match(dir: &Path, path: &str, text: String) -> Result<(), String> {
    folder(path)?;
    write(dir, &match_file(path), text)
}

pub(super) fn read_match(dir: &Path, path: &str) -> Option<String> {
    private::text(dir, &match_file(path)).ok()
}

pub(super) fn drop_match(dir: &Path, path: &str) -> Result<(), String> {
    folder(path)?;
    match std::fs::remove_file(dir.join(match_file(path))) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// Deletes tracks no example names any more. Only as a project opens, when
/// there is no undo that could want one back.
pub(super) fn tidy(dir: &Path) {
    for path in blockloom_core::motions::all(dir) {
        let (Ok(motion), Ok(folder)) = (open(dir, &path), folder(&path)) else {
            continue;
        };
        let films: Vec<_> = motion.clips.iter().map(|c| &c.film).collect();
        super::clip::tidy(&dir.join(folder), &films);
        let files = std::fs::read_dir(dir.join(folder));
        for file in files.into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            let tracks = motion.trials.iter().map(|t| &t.track.file);
            let seen = motion
                .clips
                .iter()
                .filter_map(|c| Some(&c.seen.as_ref()?.file));
            let used = tracks.chain(seen).any(|own| *own == name);
            let kind = [TRACK, SEEN]
                .into_iter()
                .find(|kind| name.ends_with(&format!(".{kind}")));
            let Some(kind) = kind.filter(|_| !used) else {
                continue;
            };
            // Its name says what is in it. Any other file is somebody's own.
            let own = std::fs::read(file.path()).map(|bytes| hash(&bytes));
            if own.is_ok_and(|h| name == format!("{}.{kind}", &h[..16]))
                && let Err(e) = std::fs::remove_file(file.path())
            {
                tracing::warn!("Couldn't tidy {}: {e}", file.path().display());
            }
        }
    }
}

/// What somebody says of a file they bring in, where it doesn't say itself.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Wish {
    /// Instants a second.
    pub rate: Option<f64>,
    /// Steps a second of the game it was seen in.
    pub steps: Option<f64>,
    pub unit: Unit,
    pub fuzz: Option<f64>,
    /// It was cut off by a limit.
    pub capped: Option<bool>,
}

/// Reads a file somebody made elsewhere: a track, or a table with a line an
/// instant. Nothing that neither says is made up.
pub(super) fn bring(file: &Path, follows: Follows, wish: &Wish) -> Result<(String, Track), String> {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or("Pick a file, not a folder")?;
    let meta = std::fs::metadata(file).map_err(|e| format!("{name}: {e}"))?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(format!(
            "{name} isn't a file of up to 8 MiB: use a shorter stretch"
        ));
    }
    let text = std::fs::read_to_string(file).map_err(|_| format!("{name} isn't text"))?;
    let bad = |e: String| format!("{name}: {e}");
    let mut track = if name.to_lowercase().ends_with(&format!(".{TRACK}")) {
        Track::parse(&text).map_err(bad)?
    } else {
        table(&text, follows, wish.rate).map_err(bad)?
    };
    if track.follows != follows {
        return Err(bad(
            "it says something else than height, turn or way out, whichever this example is about"
                .into(),
        ));
    }
    // What the file says of itself stands.
    track.rate = track.rate.or(wish.rate);
    track.steps = track.steps.or(wish.steps);
    if track.unit == Unit::Unsaid {
        track.unit = wish.unit;
    }
    if track.fuzz == 0.0 {
        track.fuzz = wish.fuzz.unwrap_or(0.0);
    }
    track.capped |= wish.capped.unwrap_or(false);
    track.made = Made::Brought { file: name.clone() };
    track.check().map_err(bad)?;
    Ok((name, track))
}

fn unit(word: &str) -> Result<Unit, String> {
    Ok(match word.to_lowercase().as_str() {
        "m" | "metre" | "metres" | "meter" | "meters" => Unit::Metre,
        "cm" | "centimetre" | "centimetres" | "centimeter" | "centimeters" => Unit::Centimetre,
        "px" | "pixel" | "pixels" => Unit::Pixel,
        "deg" | "degree" | "degrees" => Unit::Degree,
        "rad" | "radian" | "radians" => Unit::Radian,
        other => {
            return Err(format!(
                "there is no unit \"{other}\": metres, centimetres, pixels, degrees or radians"
            ));
        }
    })
}

/// From a time or a frame to an instant of the track.
type Instants = Box<dyn Fn(f64) -> Result<u32, String>>;

/// A table with a heading: `time` in seconds or `frame`, then `height`,
/// `turn` or `out`, and `landed` with a 1 where it did, a 0 where it didn't and
/// nothing where nobody looked. Lines that begin with # say what it is:
/// `# rate: 60`, `# steps: 60`, `# unit: metres`, `# fuzz: 0.001`, `# capped`.
fn table(text: &str, follows: Follows, rate: Option<f64>) -> Result<Track, String> {
    let mut out = Track {
        version: FORMAT,
        follows,
        ..Track::default()
    };
    let number = |word: &str| {
        let own = word.trim().parse::<f64>();
        own.map_err(|_| format!("\"{}\" isn't a number", word.trim()))
    };
    let mut lines = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        let Some(said) = line.strip_prefix('#') else {
            if !line.is_empty() {
                lines.push(line);
            }
            continue;
        };
        let (key, value) = said.split_once(':').unwrap_or((said, ""));
        match key.trim().to_lowercase().as_str() {
            "rate" => out.rate = Some(number(value)?),
            "steps" => out.steps = Some(number(value)?),
            "unit" => out.unit = unit(value.trim())?,
            "fuzz" => out.fuzz = number(value)?,
            "capped" => out.capped = true,
            "note" => out.note = value.trim().into(),
            _ => {}
        }
    }
    let mut lines = lines.into_iter();
    let heads = lines.next().ok_or("there is nothing in it")?;
    let mark = if heads.contains(';') {
        ';'
    } else if heads.contains('\t') {
        '\t'
    } else {
        ','
    };
    let heads: Vec<String> = heads
        .split(mark)
        .map(|h| h.trim().trim_matches('"').to_lowercase())
        .collect();
    let at = |names: &[&str]| heads.iter().position(|h| names.contains(&h.as_str()));
    let time = at(&["time", "t", "seconds"]);
    let frame = at(&["frame", "tick", "step", "instant"]);
    let value = match follows {
        Follows::Height => at(&["height", "y", "value"]),
        Follows::Turn => at(&["turn", "angle", "value"]),
        Follows::Slide | Follows::Spring => at(&["out", "distance", "x", "value"]),
    };
    let value = value.ok_or(match follows {
        Follows::Height => "it has no column called height",
        Follows::Turn => "it has no column called turn",
        Follows::Slide | Follows::Spring => "it has no column called out",
    })?;
    let when = frame
        .or(time)
        .ok_or("it has no column called time or frame")?;
    let landed = at(&["landed", "landing", "land", "hit"]);
    let mut rows = Vec::new();
    for line in lines {
        let cells: Vec<&str> = line.split(mark).collect();
        let cell = |n: usize| cells.get(n).map_or("", |c| c.trim());
        let seen = Some(cell(value)).filter(|c| !c.is_empty());
        rows.push((
            number(cell(when))?,
            seen.map(number).transpose()?,
            landed.map(|n| cell(n).to_string()),
        ));
    }
    if rows.len() < 2 {
        return Err("it has fewer than two lines of numbers".into());
    }
    let (first, instant): (f64, Instants) = (
        rows[0].0,
        if frame.is_some() {
            Box::new(|v: f64| Ok(v.round() as u32))
        } else {
            // Its own times say how far apart they are.
            let gap = rows
                .windows(2)
                .map(|w| w[1].0 - w[0].0)
                .fold(f64::MAX, f64::min);
            if gap.is_nan() || gap <= 1e-4 {
                return Err("its times don't go up".into());
            }
            let own = out.rate.or(rate).unwrap_or_else(|| {
                // Times are often cut to a few digits.
                let whole = (1.0 / gap).round();
                if (1.0 / gap - whole).abs() < 0.1 * whole.max(1.0) {
                    whole
                } else {
                    1.0 / gap
                }
            });
            out.rate = Some(own);
            Box::new(move |v: f64| {
                let at = v * own;
                if (at - at.round()).abs() > 0.25 {
                    return Err(format!(
                        "its times aren't evenly apart at {own} a second: say how many there are a second"
                    ));
                }
                Ok(at.round() as u32)
            })
        },
    );
    let (mut at, mut missed, mut deaf) = (vec![], vec![], None::<[u32; 2]>);
    for (when, seen, land) in &rows {
        let n = instant(when - first)?;
        out.last = n;
        if let Some(seen) = seen {
            out.samples.push((n, *seen));
        }
        match land.as_deref() {
            Some("" | "?") => deaf.get_or_insert([n, n])[1] = n,
            heard => {
                missed.extend(deaf.take());
                let no = ["0", "no", "false"];
                if heard.is_some_and(|w| !no.contains(&w.to_lowercase().as_str())) {
                    at.push(n);
                }
            }
        }
    }
    missed.extend(deaf);
    // A column with nothing in it is nobody listening at all.
    let heard = missed.iter().map(|m| m[1] - m[0] + 1).sum::<u32>() <= out.last;
    if landed.is_some() && heard {
        out.touches = Touches::Yes { at, missed };
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_says_what_it_says_and_no_more() {
        let text =
            "# unit: metres\ntime,height,landed\n0,2,0\n0.0167,1.99,0\n0.0333,,\n0.05,1.95,1\n";
        let track = table(text, Follows::Height, None).unwrap();
        assert_eq!((track.rate, track.last), (Some(60.0), 3));
        assert_eq!(track.samples, [(0, 2.0), (1, 1.99), (3, 1.95)]);
        assert_eq!(
            track.touches,
            Touches::Yes {
                at: vec![3],
                missed: vec![[2, 2]]
            }
        );
        // Frames alone say nothing of how fast they went by.
        let text = "frame;turn\n10;5\n11;4\n";
        let track = table(text, Follows::Turn, None).unwrap();
        assert_eq!((track.rate, track.unit), (None, Unit::Unsaid));
        assert_eq!(track.touches, Touches::No);
        assert_eq!(track.samples, [(0, 5.0), (1, 4.0)]);
        for (text, word) in [
            ("time,speed\n0,1\n1,2\n", "column called height"),
            ("time,height\n0,1\n0.1,2\n0.17,3\n", "evenly"),
            ("time,height\n0,1\n0.1,high\n", "isn't a number"),
            ("# unit: furlongs\ntime,height\n0,1\n", "no unit"),
        ] {
            let why = table(text, Follows::Height, None).unwrap_err();
            assert!(why.contains(word), "{why}");
        }
    }
}
