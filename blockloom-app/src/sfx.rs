//! Versioned, integer-only one-shots. Preview and bake use the same PCM bytes.
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const VARIANTS: u8 = 4;
const RATE: u32 = 48_000;
const PEAK: i64 = 22_000;
const ONE: i64 = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    Pickup,
    Landing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub preset: Preset,
    pub seed: u32,
    /// Duration in milliseconds, independent of pitch.
    pub duration_ms: u16,
    /// Frequency scale as a percentage.
    pub pitch: u16,
}

impl Recipe {
    pub fn new(preset: Preset) -> Self {
        Self {
            preset,
            seed: 1,
            duration_ms: match preset {
                Preset::Pickup => 250,
                Preset::Landing => 400,
            },
            pitch: 100,
        }
    }

    pub fn validate(self) -> Result<(), &'static str> {
        if !(80..=1000).contains(&self.duration_ms) {
            return Err("Invalid duration: use 80 to 1000 ms");
        }
        if !(50..=200).contains(&self.pitch) {
            return Err("Invalid pitch: use 50 to 200 percent");
        }
        Ok(())
    }

    /// One-based variant number. Rendering one never advances another's seed.
    pub fn wav(self, variant: u8) -> Result<Vec<u8>, &'static str> {
        self.validate()?;
        if !(1..=VARIANTS).contains(&variant) {
            return Err("Invalid variant: choose 1 through 4");
        }
        let frames = u32::from(self.duration_ms) * (RATE / 1000);
        let mut voice = Voice::new(self, variant);
        let mut signal = Vec::with_capacity(frames as usize);
        for frame in 0..frames {
            let time = i64::from(frame) * ONE / i64::from(frames - 1);
            let attack = ramp(i64::from(frame), 72);
            let envelope = mul(attack, mul(ONE - time, ONE - time));
            signal.push(mul(voice.next(time), envelope));
        }
        let peak = signal.iter().map(|s| s.abs()).max().unwrap_or(1).max(1);
        let mut bytes = header(frames);
        for sample in signal {
            let rounded = (sample.abs() * PEAK + peak / 2) / peak;
            bytes.extend(((sample.signum() * rounded) as i16).to_le_bytes());
        }
        Ok(bytes)
    }
}

/// Multiply Q16 values with the same rounding on every host.
fn mul(a: i64, b: i64) -> i64 {
    (a * b) / ONE
}

fn ramp(at: i64, end: i64) -> i64 {
    let x = at.min(end) * ONE / end;
    mul(mul(x, x), 3 * ONE - 2 * x)
}

#[derive(Default)]
struct Oscillator(u32);

impl Oscillator {
    fn next(&mut self, centihertz: i64) -> i64 {
        let phase = self.0;
        self.0 = phase.wrapping_add(((centihertz << 32) / (100 * i64::from(RATE))) as u32);
        // Fold the phase into a quarter cycle and evaluate sin(pi*x/2) in Q16.
        let x = i64::from((phase >> 14) & 0xffff);
        let x = if phase & (1 << 30) != 0 { ONE - x } else { x };
        let xx = mul(x, x);
        let high = 5223 - mul(xx, 307 - mul(xx, 11));
        let sine = mul(x, 102944 - mul(xx, 42334 - mul(xx, high)));
        if phase & (1 << 31) == 0 { sine } else { -sine }
    }
}

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> i64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        i64::from(self.0 >> 15) - ONE
    }
}

struct Voice {
    recipe: Recipe,
    base: i64,
    overtone: i64,
    body: Oscillator,
    ring: Oscillator,
    noise: Noise,
    cutoff: i64,
    low: [i64; 4],
    rumble: i64,
}

impl Voice {
    fn new(recipe: Recipe, variant: u8) -> Self {
        let mut noise = Noise(recipe.seed ^ u32::from(variant).wrapping_mul(0x9e37_79b9));
        let index = i64::from(variant - 1);
        let jitter = noise.next().abs();
        let (base, overtone) = match recipe.preset {
            Preset::Pickup => (810 + 54 * index + jitter % 54, 208 + noise.next() % 14),
            Preset::Landing => (52 + 7 * index + jitter % 7, 245 + noise.next() % 30),
        };
        Self {
            recipe,
            base: base * i64::from(recipe.pitch),
            overtone,
            body: Oscillator::default(),
            ring: Oscillator::default(),
            cutoff: 26_000 + noise.next() % 5_000,
            noise,
            low: [0; 4],
            rumble: 0,
        }
    }

    fn next(&mut self, time: i64) -> i64 {
        // Band-limit the leading edge, then keep low grit clear of the body.
        let mut grit = self.noise.next();
        for low in &mut self.low {
            *low += mul(self.cutoff, grit - *low);
            grit = *low;
        }
        self.rumble += (grit - self.rumble) / 35;
        grit -= self.rumble;
        let decay = ONE - time;
        match self.recipe.preset {
            Preset::Pickup => {
                let sweep = ramp(time, ONE / 4);
                let hz = self.base / 2 + mul(self.base / 2, sweep);
                let ring = self.ring.next(hz * self.overtone / 100);
                let snap = ONE - ramp(time, ONE / 10);
                self.body.next(hz) + mul(ring, decay) / 3 + mul(grit, snap) / 2
            }
            Preset::Landing => {
                let impact = ONE - ramp(time, ONE / 5);
                let hz = self.base + mul(self.base * 2, impact);
                let ring = self.ring.next(hz * self.overtone / 100);
                let crunch = mul(grit, 2 * impact + decay);
                mul(self.body.next(hz), decay) + mul(ring, impact) / 2 + crunch
            }
        }
    }
}

fn header(frames: u32) -> Vec<u8> {
    let bytes = frames * 2;
    let mut out = Vec::with_capacity(44 + bytes as usize);
    out.extend(b"RIFF");
    out.extend((bytes + 36).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend(bytes.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::Source;
    use sha2::{Digest, Sha256};
    use std::io::Cursor;

    #[test]
    fn two_presets_are_repeatable_independent_pcm_files() {
        let mut hashes = std::collections::HashSet::new();
        let mut bytes = 0;
        let mut digest = Sha256::new();
        for preset in [Preset::Pickup, Preset::Landing] {
            let recipe = Recipe::new(preset);
            let reverse: Vec<_> = (1..=VARIANTS)
                .rev()
                .map(|id| recipe.wav(id).unwrap())
                .collect();
            for id in 1..=VARIANTS {
                let wav = recipe.wav(id).unwrap();
                assert_eq!(wav, reverse[usize::from(VARIANTS - id)]);
                assert!(hashes.insert(Sha256::digest(&wav)));
                digest.update(&wav);
                bytes += wav.len();
                let decoder = rodio::Decoder::new(Cursor::new(wav)).unwrap();
                assert_eq!(decoder.channels().get(), 1);
                assert_eq!(decoder.sample_rate().get(), RATE);
                let pcm = decoder.collect::<Vec<_>>();
                assert_eq!(pcm.len(), usize::from(recipe.duration_ms) * 48);
                assert_eq!(pcm[0], 0.);
                assert_eq!(*pcm.last().unwrap(), 0.);
                assert!(pcm.iter().all(|v| v.abs() < 0.68));
                assert!(pcm[..240].iter().any(|v| v.abs() > 0.1));
            }
        }
        assert_eq!(bytes, 249_952);
        assert_eq!(
            format!("{:x}", digest.finalize()),
            "de31359a6a92f4aa5188d110b724e88108949cf01a2b2075b66d7832974180ab"
        );
    }

    #[test]
    fn default_effects_keep_energy_below_looms_nyquist_frequency() {
        // A second difference weights power by 16*sin^4(pi*f/rate), above 3 at 11.025 kHz.
        let high_bound = |pcm: &[f64]| {
            let total = pcm.iter().map(|v| v * v).sum::<f64>();
            let high = pcm
                .windows(3)
                .map(|s| (s[0] - 2. * s[1] + s[2]).powi(2))
                .sum::<f64>();
            high / (3. * total)
        };
        let mut bright = Oscillator::default();
        let control: Vec<_> = (0..12_000).map(|_| bright.next(1_600_000) as f64).collect();
        assert!(high_bound(&control) > 1.);
        for preset in [Preset::Pickup, Preset::Landing] {
            for id in 1..=VARIANTS {
                let wav = Recipe::new(preset).wav(id).unwrap();
                let pcm: Vec<_> = wav[44..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| f64::from(i16::from_le_bytes(*b)))
                    .collect();
                assert!(
                    high_bound(&pcm) < 0.01,
                    "{preset:?} {id}: {}",
                    high_bound(&pcm)
                );
            }
        }
    }

    #[test]
    fn bounded_edits_change_sound_without_pitch_changing_duration() {
        for preset in [Preset::Pickup, Preset::Landing] {
            let mut recipe = Recipe::new(preset);
            let wav = recipe.wav(1).unwrap();
            for seed in [0, u32::MAX] {
                recipe.seed = seed;
                assert_ne!(recipe.wav(1).unwrap(), wav);
                for pitch in [50, 200] {
                    recipe.pitch = pitch;
                    let changed = recipe.wav(1).unwrap();
                    assert_eq!(changed.len(), wav.len());
                    assert_ne!(changed, wav);
                }
            }
            for duration_ms in [80, 1000] {
                recipe.duration_ms = duration_ms;
                assert_eq!(
                    recipe.wav(4).unwrap().len(),
                    44 + usize::from(duration_ms) * 96
                );
            }
            assert!(recipe.wav(0).is_err());
            assert!(recipe.wav(5).is_err());
            for pitch in [49, 201] {
                assert!(Recipe { pitch, ..recipe }.wav(1).is_err());
            }
            for duration_ms in [79, 1001] {
                assert!(
                    Recipe {
                        duration_ms,
                        ..recipe
                    }
                    .wav(1)
                    .is_err()
                );
            }
        }
    }
}
