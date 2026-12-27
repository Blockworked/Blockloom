//! Sounds a block names, decoded into the mono 22.05 kHz clips Loom plays.
use super::{Images, Path, Value, json, private_text, read_asset};
use rodio::Source;
use std::{collections::HashMap, io::Cursor};

const RATE: u32 = 22_050;
/// Loom keeps a clip up to 10 seconds long.
const MAX_SAMPLES: usize = RATE as usize * 10;

/// Blocks that name a sound in their `sound` slot.
const NAMING: [&str; 7] = [
    "PlaySound",
    "PlaySoundAt",
    "StopSound",
    "StopEmitterSound",
    "RetuneEmitterSound",
    "SetSoundVolume",
    "SetSoundPitch",
];

/// Renames each sound a block names from its project path to its file
/// name, which is how Loom names a clip, and lists the ones a block plays.
/// Loom looks a clip up by that text, so a sound picked at run time can't
/// be embedded.
pub(super) fn rename(
    v: &mut Value,
    names: &mut HashMap<String, String>,
    played: &mut Vec<String>,
) -> Result<(), String> {
    match v {
        Value::Object(_) => {
            let kind = v["kind"]["type"].as_str().unwrap_or_default().to_owned();
            if NAMING.contains(&kind.as_str()) {
                let play = kind.starts_with("PlaySound");
                if let Some(path) = name(&mut v["kind"]["sound"], names)?
                    && play
                    && !played.contains(&path)
                {
                    played.push(path);
                }
            }
            if v["kind"] == "Op" && v["op"] == "SoundPlaying" {
                name(&mut v["args"][0], names)?;
            }
            v.as_object_mut()
                .unwrap()
                .values_mut()
                .try_for_each(|child| rename(child, names, played))
        }
        Value::Array(items) => items
            .iter_mut()
            .try_for_each(|child| rename(child, names, played)),
        _ => Ok(()),
    }
}

/// Swaps one slot's path for the clip's name and returns the path.
fn name(slot: &mut Value, names: &mut HashMap<String, String>) -> Result<Option<String>, String> {
    let (Some("Text"), Some(text)) = (slot["kind"].as_str(), slot["value"].as_str()) else {
        return Err(
            "Type the sound's file into each sound block: Loom embeds only the sounds blocks name"
                .into(),
        );
    };
    let path = blockloom_core::sound::normalize_sound(text);
    // Empty stops every voice.
    if path.is_empty() {
        return Ok(None);
    }
    slot["value"] = json!(clip_name(&path, names)?);
    Ok(Some(path))
}

/// Hearing must follow the same clip rename and collision checks as play blocks.
pub(super) fn hearing(
    cues: &[blockloom_core::hearing::HearingCue],
    names: &mut HashMap<String, String>,
) -> Result<Value, String> {
    blockloom_core::hearing::validate(cues, true)?;
    let mut cues = cues.to_vec();
    for cue in &mut cues {
        cue.normalize();
        if [&cue.player, &cue.message, &cue.caption]
            .into_iter()
            .chain(cue.listeners.iter())
            .any(|s| private_text(s))
        {
            return Err("Unsupported hearing text: remove paths, links and credentials".into());
        }
        cue.sound = clip_name(&cue.sound, names)?;
    }
    Ok(json!(cues))
}

fn clip_name(path: &str, names: &mut HashMap<String, String>) -> Result<String, String> {
    let file = path.rsplit('/').next().unwrap_or_default();
    let clip = file
        .rsplit_once('.')
        .map_or(file, |(stem, _)| stem)
        .to_owned();
    if clip.is_empty() || clip.len() > 64 || private_text(&clip) {
        return Err(format!(
            "Sound {path}: use a short file name without links or credentials"
        ));
    }
    match names.get(&clip) {
        Some(other) if other != path => {
            return Err(format!(
                "Rename {other} or {path}: Loom names each sound by its file name"
            ));
        }
        Some(_) => {}
        None => {
            names.insert(clip.clone(), path.to_owned());
        }
    }
    Ok(clip)
}

impl Images {
    /// Embeds a played sound under the clip name `rename` gave it.
    pub(super) fn embed_sound(&mut self, path: &str, root: Option<&Path>) -> Result<(), String> {
        let id = format!("audio-{:032x}", fnv(path));
        if self.items.contains_key(&id) {
            return Ok(());
        }
        if self.sounds >= 64 {
            return Err("Use up to 64 sounds".into());
        }
        let file = path.rsplit('/').next().unwrap_or_default();
        let clip = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        let bytes = read_asset(
            root.ok_or("Save the project before exporting its sounds")?,
            path,
            "sound",
        )?;
        let pcm = decode(bytes).map_err(|e| format!("Sound {path}: {e}"))?;
        let mut le = Vec::with_capacity(pcm.len() * 2);
        for sample in pcm {
            le.extend(sample.to_le_bytes());
        }
        let audio: Vec<String> = le.chunks(2048).map(hex).collect();
        let chars: usize = audio.iter().map(String::len).sum();
        // Loom keeps the samples beside the scene data, like image pixels.
        self.extra +=
            chars + audio.len() * 3 + 1 - json!(["media1", audio.len(), chars]).to_string().len();
        self.nodes += audio.len() + 4;
        self.sounds += 1;
        self.items.insert(id, json!({"name": clip, "audio": audio}));
        Ok(())
    }
}

pub(super) fn fnv(path: &str) -> u128 {
    path.bytes()
        .fold(0x6c62272e07bb014262b821756295c58d_u128, |h, b| {
            (h ^ u128::from(b)).wrapping_mul(0x1000000000000000000013b)
        })
}

pub(super) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[usize::from(b >> 4)] as char);
        out.push(DIGITS[usize::from(b & 15)] as char);
    }
    out
}

/// Mixes the file down to mono and resamples it to Loom's rate.
fn decode(bytes: Vec<u8>) -> Result<Vec<i16>, String> {
    let decoder = rodio::Decoder::new(Cursor::new(bytes)).map_err(|_| {
        "decode it as WAV, OGG Vorbis, FLAC or MP3, or convert it to one".to_string()
    })?;
    let channels = usize::from(decoder.channels().get());
    let rate = decoder.sample_rate().get();
    // Stop reading a little past the limit so a long track fails fast.
    let frames_wanted = (u64::from(rate) * 10 + u64::from(rate) / 10) as usize;
    let mut mono = Vec::new();
    let mut frame = 0.;
    let mut filled = 0;
    for sample in decoder.take(frames_wanted * channels + channels) {
        frame += sample;
        filled += 1;
        if filled == channels {
            mono.push(frame / channels as f32);
            frame = 0.;
            filled = 0;
        }
    }
    if mono.is_empty() {
        return Err("the file holds no audio".into());
    }
    let seconds = mono.len() as f64 / f64::from(rate);
    let length = (seconds * f64::from(RATE)).round() as usize;
    if length > MAX_SAMPLES || mono.len() >= frames_wanted {
        return Err(format!(
            "keep it within 10 seconds for Loom (it is {} seconds or longer)",
            seconds.floor()
        ));
    }
    let step = f64::from(rate) / f64::from(RATE);
    Ok((0..length.max(1))
        .map(|i| {
            let at = i as f64 * step;
            let first = at.floor() as usize;
            let next = (first + 1).min(mono.len() - 1);
            let t = (at - first as f64) as f32;
            let first = first.min(mono.len() - 1);
            let v = mono[first] * (1. - t) + mono[next] * t;
            (v.clamp(-1., 1.) * 32767.).round() as i16
        })
        .collect())
}
