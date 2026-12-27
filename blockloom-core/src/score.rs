//! Authoring and preparation for one beat-aligned, two-stem score.
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::io::{BufReader, Read};
use std::path::Path;

/// Two decoded f32 stems together can use at most 32 MiB.
const MAX_SAMPLES: u32 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Score {
    /// WAV that plays throughout the loop.
    #[schema(asset = "audio")]
    pub base: String,
    /// Synchronized WAV that fades in as intensity increases.
    #[schema(asset = "audio")]
    pub layer: String,
    /// Constant tempo in quarter notes per minute.
    #[schema(min = 20, max = 400)]
    pub bpm: u16,
    /// Quarter notes per bar. The loop must contain whole bars.
    #[schema(min = 1, max = 32)]
    pub beats_per_bar: u8,
    /// First source frame to play, counted from zero.
    #[schema(min = 0)]
    pub loop_start: u32,
    /// Exclusive end frame. Zero uses the whole remaining file.
    #[schema(min = 0)]
    pub loop_end: u32,
    /// Duration of a layer change starting on a beat.
    #[schema(min = 0, max = 10000, unit = "ms")]
    pub fade_ms: u16,
    /// Initial layer gain, from silent to full.
    #[schema(min = 0, max = 1, slider)]
    pub intensity: f32,
}

impl Default for Score {
    fn default() -> Self {
        Self {
            base: String::new(),
            layer: String::new(),
            bpm: 120,
            beats_per_bar: 4,
            loop_start: 0,
            loop_end: 0,
            fade_ms: 40,
            intensity: 0.0,
        }
    }
}

/// Immutable samples and beat positions shared by the player and its decoder.
#[derive(Debug)]
#[non_exhaustive]
pub struct PreparedScore {
    pub sample_rate: u32,
    pub channels: u16,
    pub fade_frames: u32,
    pub frames: u32,
    beats: Vec<u32>,
    first: usize,
    base: Vec<f32>,
    layer: Vec<f32>,
}

impl PreparedScore {
    /// Both stems share the same interleaved sample index and fixed headroom.
    pub fn sample(&self, index: usize, intensity: f32) -> f32 {
        let i = self.first + index;
        0.5 * (self.base[i] + intensity * self.layer[i])
    }

    /// Frames to the next eligible beat and whether the nearest was too close.
    pub fn schedule(&self, frame: u32) -> (u32, bool) {
        let i = self.beats.partition_point(|&beat| beat < frame);
        let nearest = self.beats[i] - frame;
        // Leave five milliseconds for a new request. The shortest beat is 150 ms.
        if nearest >= self.sample_rate.div_ceil(200) {
            return (nearest, false);
        }
        let next = self
            .beats
            .get(i + 1)
            .copied()
            .unwrap_or(self.frames + self.beats[1]);
        (next - frame, true)
    }
}

impl Score {
    pub fn normalize(&mut self) {
        for path in [&mut self.base, &mut self.layer] {
            *path = path.trim().replace('\\', "/");
        }
        self.intensity = Self::level(self.intensity);
    }

    pub fn level(value: f32) -> f32 {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Cheap checks for the inspector. Play and Build also check both files.
    pub fn validate(&self) -> Result<(), String> {
        for path in [&self.base, &self.layer] {
            if !crate::assets::is_audio_asset(path)
                || !path
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("wav"))
            {
                return Err("Invalid score stem: choose a WAV file under assets/".to_owned());
            }
        }
        if self.loop_end > 0 && self.loop_end <= self.loop_start {
            return Err("Invalid score loop: choose an end frame after the start or zero to play to the end".into());
        }
        if !(20..=400).contains(&self.bpm)
            || !(1..=32).contains(&self.beats_per_bar)
            || self.fade_ms > 10_000
        {
            return Err("Invalid score timing: use 20 to 400 BPM, 1 to 32 beats per bar and a fade of 0 to 10000 ms".into());
        }
        Ok(())
    }

    /// Used by build preflight and the native player's background loader.
    pub fn load(&self, dir: &Path) -> Result<PreparedScore, String> {
        self.validate()?;
        let read = |path: &str| {
            let stem = crate::assets::audio_file(dir, path)?.ok_or_else(|| {
                format!("Missing score stem {path}: import it or choose another WAV")
            })?;
            let file = std::fs::File::open(stem).map_err(|_| {
                format!("Cannot open score stem {path}: grant read access or choose another WAV")
            })?;
            // Bound metadata scans as well as the declared sample count.
            let input = BufReader::new(file.take(20 * 1024 * 1024));
            read_stem(input).map_err(|reason| format!("{path}: {reason}"))
        };
        self.prepare(read(&self.base)?, read(&self.layer)?)
    }

    fn prepare(&self, base: Stem, layer: Stem) -> Result<PreparedScore, String> {
        if base.rate != layer.rate
            || base.channels != layer.channels
            || base.samples.len() != layer.samples.len()
        {
            return Err("Mismatched score stems: export both with the same sample rate, channels and frame count".into());
        }
        let total = base.samples.len() as u32 / u32::from(base.channels);
        let end = if self.loop_end == 0 {
            total
        } else {
            self.loop_end
        };
        if end > total || self.loop_start >= end {
            return Err(
                "Invalid score loop: choose a start before the end within both WAV files".into(),
            );
        }
        let frames = end - self.loop_start;
        // Round absolute beat positions, never an accumulated frames-per-beat.
        let minute = u64::from(base.rate) * 60;
        let bpm = u64::from(self.bpm);
        let beat_at = |beat: u64| ((beat * minute + bpm / 2) / bpm) as u32;
        let count = (u64::from(frames) * bpm + minute / 2) / minute;
        if count == 0
            || !count.is_multiple_of(u64::from(self.beats_per_bar))
            || beat_at(count) != frames
        {
            return Err(format!(
                "The score loop spans {frames} frames: trim both stems to whole bars at {} BPM (one bar is {} frames)",
                self.bpm,
                beat_at(u64::from(self.beats_per_bar))
            ));
        }
        Ok(PreparedScore {
            sample_rate: base.rate,
            channels: base.channels,
            fade_frames: (base.rate * u32::from(self.fade_ms) + 500) / 1000,
            frames,
            beats: (0..=count).map(beat_at).collect(),
            first: self.loop_start as usize * usize::from(base.channels),
            base: base.samples,
            layer: layer.samples,
        })
    }
}

struct Stem {
    rate: u32,
    channels: u16,
    samples: Vec<f32>,
}

fn read_stem(input: impl Read) -> Result<Stem, &'static str> {
    let invalid = "Unreadable score stem: export uncompressed PCM or 32-bit float WAV";
    let mut wav = hound::WavReader::new(input).map_err(|_| invalid)?;
    let spec = wav.spec();
    if !(1..=2).contains(&spec.channels) || !(8_000..=192_000).contains(&spec.sample_rate) {
        return Err("Unsupported score format: use mono or stereo WAV at 8000 to 192000 Hz");
    }
    if wav.len() > MAX_SAMPLES {
        return Err(
            "Score stem too large: shorten each WAV to at most 4194304 samples including both channels",
        );
    }
    let mut samples = Vec::with_capacity(wav.len() as usize);
    match spec.sample_format {
        hound::SampleFormat::Int if matches!(spec.bits_per_sample, 8 | 16 | 24 | 32) => {
            let scale = (1u32 << (spec.bits_per_sample - 1)) as f32;
            for sample in wav.samples::<i32>() {
                samples.push(sample.map_err(|_| invalid)? as f32 / scale);
            }
        }
        hound::SampleFormat::Float if spec.bits_per_sample == 32 => {
            for sample in wav.samples::<f32>() {
                let x = sample.map_err(|_| invalid)?;
                if !(-1.0..=1.0).contains(&x) {
                    return Err(
                        "Invalid floating-point stem: normalize its samples to the range -1 to 1",
                    );
                }
                samples.push(x);
            }
        }
        _ => return Err(invalid),
    }
    Ok(Stem {
        rate: spec.sample_rate,
        channels: spec.channels,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stem(rate: u32, channels: u16, frames: usize) -> Stem {
        Stem {
            rate,
            channels,
            samples: vec![0.0; frames * channels as usize],
        }
    }

    #[test]
    fn score_paths_stay_in_project_assets_and_bad_timings_are_actionable() {
        let mut score: Score =
            serde_json::from_str(r#"{"base":" assets\\base.WAV ","layer":"assets/layer.wav"}"#)
                .unwrap();
        score.normalize();
        assert_eq!(score.bpm, 120);
        assert_eq!(score.fade_ms, 40);
        assert_eq!(score.base, "assets/base.WAV");
        score.validate().unwrap();
        for path in [
            "",
            "/assets/x.wav",
            "assets/../x.wav",
            "assets//x.wav",
            "assets/x.ogg",
        ] {
            assert!(
                Score {
                    base: path.into(),
                    ..score.clone()
                }
                .validate()
                .is_err()
            );
        }
        score.bpm = 0;
        assert!(score.validate().unwrap_err().contains("BPM"));
        score.bpm = 120;
        score.loop_start = 1;
        score.loop_end = 1;
        assert!(score.validate().is_err());
        assert_eq!(Score::level(f32::NAN), 0.);
    }

    #[test]
    fn score_rejects_truncated_nonfinite_or_oversized_waves() {
        let mut data = std::io::Cursor::new(Vec::new());
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut writer = hound::WavWriter::new(&mut data, spec).unwrap();
        writer.write_sample(f32::NAN).unwrap();
        writer.finalize().unwrap();
        let mut bytes = data.into_inner();
        assert!(read_stem(&bytes[..]).is_err());
        let n = bytes.len();
        bytes[n - 4..].copy_from_slice(&0.5f32.to_le_bytes());
        assert_eq!(read_stem(&bytes[..]).unwrap().samples, [0.5]);
        assert!(read_stem(&bytes[..n - 1]).is_err());
        bytes[n - 8..n - 4].copy_from_slice(&((MAX_SAMPLES + 1) * 4).to_le_bytes());
        assert!(matches!(read_stem(&bytes[..]), Err(e) if e.contains("too large")));
    }

    #[test]
    fn mismatched_or_fractional_bar_stems_do_not_arm() {
        let score = Score::default();
        for b in [
            stem(44_100, 1, 96_000),
            stem(48_000, 2, 48_000),
            stem(48_000, 1, 96_001),
        ] {
            assert!(score.prepare(stem(48_000, 1, 96_000), b).is_err());
        }
        for n in [0, 24_000, 95_999, 96_001] {
            assert!(
                score
                    .prepare(stem(48_000, 1, n), stem(48_000, 1, n))
                    .is_err()
            );
        }
    }

    #[test]
    fn the_beat_grid_rounds_positions_not_periods() {
        let score = Score {
            bpm: 127,
            ..Score::default()
        };
        let at = |b: u32| (f64::from(b) * 2_646_000.0 / 127.0).round() as u32;
        let wav = || stem(44_100, 1, at(16) as usize);
        let ready = score.prepare(wav(), wav()).unwrap();
        for b in 1..=16 {
            assert_eq!(ready.schedule(at(b) - 221), (221, false));
            let next = if b < 16 { at(b + 1) - at(b) } else { at(1) };
            assert_eq!(ready.schedule(at(b) - 220), (220 + next, true));
        }
    }

    #[test]
    fn stereo_loop_points_use_frames_and_keep_headroom() {
        let score = Score {
            loop_start: 7,
            loop_end: 96_007,
            ..Score::default()
        };
        let mut a = stem(48_000, 2, 96_008);
        let mut b = stem(48_000, 2, 96_008);
        a.samples[14] = 1.0;
        b.samples[14] = 1.0;
        b.samples[15] = -1.0;
        let ready = score.prepare(a, b).unwrap();
        assert_eq!(ready.frames, 96_000);
        assert_eq!(ready.fade_frames, 1_920);
        assert_eq!(ready.sample(0, 1.), 1.);
        assert_eq!(ready.sample(1, 1.), -0.5);
        assert_eq!(ready.schedule(95_900), (24_100, true));
    }
}
