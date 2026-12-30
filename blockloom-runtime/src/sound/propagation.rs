//! Private, early arrivals of one admitted dry game cue. The stereo result
//! goes to an ordinary AudioSink at unity speed, with no second spatial pan.

use bevy::{
    audio::{AudioSource, ChannelCount, Decodable, Sample, SampleRate, Source},
    prelude::{Asset, TypePath},
};
use std::{
    f32::consts::{PI, TAU},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst},
    },
    time::Duration,
};

pub(super) const PLAYERS: usize = 8;
const PATHS: usize = 1 + blockloom_core::acoustics::MAX_REFLECTIONS;
const MAX_DELAY: f32 =
    blockloom_core::sound::max_audible_distance(true) / blockloom_core::acoustics::SOUND_SPEED;
const FALLBACK: usize = PATHS;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Path {
    /// Stable ordered route identity. Zero means no path.
    pub key: u64,
    pub delay_seconds: f32,
    /// Projection onto the listener's right axis.
    pub pan: f32,
    /// Low, middle, high pressure gains, including distance.
    pub gain: [f32; 3],
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Plan {
    pub epoch: u64,
    pub paths: [Path; PATHS],
    pub cutoff_hz: f32,
    pub fallback: Path,
    pub fallback_cutoff_hz: f32,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            epoch: 0,
            paths: Default::default(),
            cutoff_hz: 20_000.0,
            fallback: Path::default(),
            fallback_cutoff_hz: 20_000.0,
        }
    }
}

impl Path {
    fn valid(&self) -> bool {
        self.key == 0
            || ((0.0..=MAX_DELAY).contains(&self.delay_seconds)
                && (-1.0..=1.0).contains(&self.pan)
                && self.gain.iter().all(|g| (0.0..=2.0).contains(g)))
    }
}

impl Plan {
    fn valid(&self) -> bool {
        (400.0..=22_000.0).contains(&self.cutoff_hz)
            && (400.0..=22_000.0).contains(&self.fallback_cutoff_hz)
            && self.fallback.valid()
            && self.fallback.delay_seconds == 0.0
            && self.paths.iter().enumerate().all(|(i, p)| {
                p.valid() && (p.key == 0 || self.paths[..i].iter().all(|q| p.key != q.key))
            })
    }
}

// Released only by the producer. Even a stopped decoder can still be in
// the mixer, so keep its slot charged and its last Arc off the callback.
type Pool = [Option<Arc<Clip>>; PLAYERS];
static POOL: Mutex<Pool> = Mutex::new([const { None }; PLAYERS]);

#[derive(Asset, TypePath, Clone)]
pub(crate) struct Cue(Arc<Clip>);

struct Clip {
    mono: Box<[f32]>,
    rate: SampleRate,
    looped: bool,
    corners: [f32; 2],
    split: [f32; 2],
    ramp: u32,
    latest_end: u64,
    finished: AtomicBool,
    serial: AtomicU64,
    banks: [[Published; PATHS + 1]; 2],
}

impl Cue {
    pub(crate) fn prepare(
        source: &AudioSource,
        looped: bool,
        initial: Plan,
    ) -> Option<(Self, Control)> {
        Self::reserve(&mut *POOL.lock().ok()?, source, looped, initial)
    }

    fn reserve(
        pool: &mut Pool,
        source: &AudioSource,
        looped: bool,
        initial: Plan,
    ) -> Option<(Self, Control)> {
        for slot in &mut *pool {
            if slot
                .as_ref()
                .is_some_and(|clip| Arc::strong_count(clip) == 1)
            {
                *slot = None;
            }
        }
        let slot = pool.iter_mut().find(|s| s.is_none())?;
        if !initial.valid() || source.bytes.len() > 2 * 1024 * 1024 {
            return None;
        }
        let mut wav = hound::WavReader::new(source.bytes.as_ref()).ok()?;
        let spec = wav.spec();
        if spec.channels != 1
            || !(8_000..=96_000).contains(&spec.sample_rate)
            || !(1..=5 * spec.sample_rate).contains(&wav.len())
            || !matches!(spec.bits_per_sample, 8 | 16 | 24 | 32)
        {
            return None;
        }
        let mut mono = Vec::with_capacity(wav.len() as usize);
        match spec.sample_format {
            hound::SampleFormat::Float => {
                for sample in wav.samples::<f32>() {
                    let x = sample.ok()?;
                    if !x.is_finite() {
                        return None;
                    }
                    mono.push(x.clamp(-1.0, 1.0));
                }
            }
            hound::SampleFormat::Int => {
                let scale = 2.0_f32.powi(1 - i32::from(spec.bits_per_sample));
                for sample in wav.samples::<i32>() {
                    mono.push(sample.ok()? as f32 * scale);
                }
            }
        }
        let rate = spec.sample_rate as f32;
        let corners = [860.0, 6_850.0_f32.min(0.425 * rate)].map(|f| (PI * f / rate).tan());
        let clip = Arc::new(Clip {
            latest_end: mono.len() as u64
                + (MAX_DELAY * rate).ceil() as u64
                + u64::from(spec.sample_rate / 100),
            mono: mono.into_boxed_slice(),
            rate: SampleRate::new(spec.sample_rate)?,
            looped,
            corners,
            split: corners.map(|a| a / (1.0 + a)),
            ramp: spec.sample_rate / 500,
            finished: AtomicBool::new(false),
            serial: AtomicU64::new(1),
            banks: Default::default(),
        });
        let mut control = Control {
            clip: clip.clone(),
            epoch: initial.epoch,
            bindings: Default::default(),
        };
        control.publish(initial);
        *slot = Some(clip.clone());
        Some((Self(clip), control))
    }
}

/// One writer. Each path gets a new serial on re-entry, even if the
/// callback misses the intervening plan where it was absent.
pub(crate) struct Control {
    clip: Arc<Clip>,
    epoch: u64,
    bindings: [(u64, u64); PATHS],
}

impl std::fmt::Debug for Control {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Control")
            .field("epoch", &self.epoch)
            .finish_non_exhaustive()
    }
}

impl Control {
    pub(crate) fn publish(&mut self, plan: Plan) {
        let previous = self.clip.serial.load(SeqCst);
        if previous == 0 {
            return;
        }
        if previous >= u64::MAX / 8 - 1 {
            self.revoke();
            return;
        }
        let plan = if plan.valid() { plan } else { Plan::default() };
        let serial = previous + 1;
        let bank = &self.clip.banks[serial as usize & 1];
        self.bindings = std::array::from_fn(|i| {
            let path = plan.paths[i];
            let id = if path.key == 0 {
                0
            } else {
                self.bindings
                    .iter()
                    .find(|(key, _)| self.epoch == plan.epoch && *key == path.key)
                    .map_or(serial * 8 + i as u64, |&(_, id)| id)
            };
            bank[i].write(self.clip.tap(path, id, plan.cutoff_hz));
            (path.key, id)
        });
        let fallback = self.clip.tap(
            plan.fallback,
            u64::from(plan.fallback.key != 0),
            plan.fallback_cutoff_hz,
        );
        bank[FALLBACK].write(fallback);
        self.epoch = plan.epoch;
        self.clip.serial.store(serial, SeqCst);
    }

    pub(crate) fn input_finished(&self) -> bool {
        self.clip.finished.load(SeqCst)
    }

    pub(crate) fn revoke(&mut self) {
        self.clip.serial.store(0, SeqCst);
        self.clip.finished.store(true, SeqCst);
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.revoke();
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Tap {
    id: u64,
    delay: u32,
    // Low pole, high pole, dry, left, right, muffle.
    params: [f32; 6],
}

impl Clip {
    fn tap(&self, path: Path, id: u64, cutoff: f32) -> Tap {
        if id == 0 {
            return Tap::default();
        }
        let [l, m, h] = path.gain;
        let [a, b] = self.corners;
        // Spectral factor of the three power weights a²b², (a²+b²)w², w⁴
        // over (a²+w²)(b²+w²). Two bilinear lowpasses plus dry realize it.
        let (low, high) = if l == m && m == h {
            (0.0, 0.0)
        } else {
            let middle = (m * m * (a * a + b * b) + 2.0 * l * h * a * b).sqrt();
            (
                (l * b + h * a - middle) / (b - a),
                (middle - l * a - h * b) / (b - a),
            )
        };
        let rate = self.rate.get() as f32;
        let filter = if cutoff >= crate::sound_fx::OPEN_CUTOFF {
            1.0
        } else {
            1.0 - (-TAU * cutoff / rate).exp()
        };
        let left = ((1.0 - path.pan) * 0.5).sqrt();
        let right = ((1.0 + path.pan) * 0.5).sqrt();
        Tap {
            id,
            delay: (path.delay_seconds * rate).ceil() as u32,
            params: [low, high, h, left, right, filter],
        }
    }

    fn sample(&self, frame: u64, since: u64, delay: u32) -> f32 {
        let Some(at) = frame.checked_sub(u64::from(delay)).filter(|&i| i >= since) else {
            return 0.0;
        };
        if self.looped {
            self.mono[(at % self.mono.len() as u64) as usize]
        } else {
            self.mono.get(at as usize).copied().unwrap_or(0.0)
        }
    }
}

// A writer can lap the reader. Keep every word atomic and in the same
// sequential order as the serial checks on both sides of the read.
#[derive(Default)]
struct Published {
    id: AtomicU64,
    delay: AtomicU32,
    params: [AtomicU32; 6],
}

impl Published {
    fn write(&self, tap: Tap) {
        self.id.store(tap.id, SeqCst);
        self.delay.store(tap.delay, SeqCst);
        for (dst, value) in self.params.iter().zip(tap.params) {
            dst.store(value.to_bits(), SeqCst);
        }
    }

    fn read(&self) -> Tap {
        Tap {
            id: self.id.load(SeqCst),
            delay: self.delay.load(SeqCst),
            params: self
                .params
                .each_ref()
                .map(|p| f32::from_bits(p.load(SeqCst))),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Track {
    since: u64,
    current: Tap,
    target: Tap,
    newest: Tap,
    progress: u32,
    low: f32,
    high: f32,
    muffle: f32,
}

impl Track {
    fn adopt(previous: &[Self; PATHS], tap: Tap, frame: u64) -> Self {
        if tap.id == 0 {
            return Self::default();
        }
        if let Some(old) = previous.iter().find(|t| t.current.id == tap.id) {
            let mut live = *old;
            live.newest = tap;
            if live.progress == 0 {
                live.target = tap;
            }
            return live;
        }
        Self {
            since: frame,
            current: tap,
            target: tap,
            newest: tap,
            ..Self::default()
        }
    }

    fn tail(&self, clip: &Clip) -> u64 {
        [self.current, self.target, self.newest]
            .into_iter()
            .map(|tap| {
                let [low, high, _, _, _, cutoff] = tap.params;
                let filtered = tap.id != 0 && (low != 0.0 || high != 0.0 || cutoff < 1.0);
                u64::from(tap.delay + if filtered { clip.rate.get() / 100 } else { 0 })
            })
            .max()
            .unwrap_or(0)
    }

    fn render(&mut self, clip: &Clip, frame: u64) -> [f32; 2] {
        let mut x = clip.sample(frame, self.since, self.current.delay);
        let mut params = self.current.params;
        // Two fixed offsets, a complementary 2 ms blend, no pitch multiplier.
        if self.current != self.target {
            self.progress += 1;
            let w = self.progress as f32 / clip.ramp as f32;
            let next = clip.sample(frame, self.since, self.target.delay);
            x += w * (next - x);
            for (a, b) in params.iter_mut().zip(self.target.params) {
                *a += w * (b - *a);
            }
            if self.progress == clip.ramp {
                self.current = self.target;
                self.target = self.newest;
                self.progress = 0;
            }
        }
        let pole = |state: &mut f32, coefficient: f32| {
            let v = (x - *state) * coefficient;
            let y = *state + v;
            *state = flush(y + v);
            y
        };
        let [a, b, dry, left, right, cutoff] = params;
        let y = x * dry
            + a * pole(&mut self.low, clip.split[0])
            + b * pole(&mut self.high, clip.split[1]);
        self.muffle = if cutoff == 1.0 {
            y
        } else {
            flush(self.muffle + cutoff * (y - self.muffle))
        };
        [self.muffle * left, self.muffle * right]
    }
}

// Avoid subnormal recurrences through long stretches of silence.
fn flush(x: f32) -> f32 {
    if x.abs() < 1e-25 { 0.0 } else { x }
}

pub(crate) struct Decoder {
    clip: Arc<Clip>,
    serial: u64,
    tracks: [Track; PATHS],
    fallback: Tap,
    expires: u64,
    frame: u64,
    end: u64,
    right: Option<f32>,
    ended: bool,
}

impl Decodable for Cue {
    type Decoder = Decoder;

    fn decoder(&self) -> Self::Decoder {
        Decoder {
            clip: self.0.clone(),
            serial: 0,
            tracks: Default::default(),
            fallback: Tap::default(),
            expires: 0,
            frame: 0,
            end: 0,
            right: None,
            ended: false,
        }
    }
}

impl Decoder {
    fn adopt(&mut self, taps: [Tap; PATHS]) {
        self.tracks = taps.map(|tap| Track::adopt(&self.tracks, tap, self.frame));
        let tail = self
            .tracks
            .iter()
            .map(|track| track.tail(&self.clip))
            .max()
            .unwrap_or(0);
        self.end = self.clip.mono.len() as u64 + tail;
    }

    fn frame(&mut self) -> Option<[f32; 2]> {
        let serial = self.clip.serial.load(SeqCst);
        if serial == 0 || (!self.clip.looped && self.frame >= self.clip.latest_end) {
            return None;
        }
        if serial != self.serial {
            let bank = &self.clip.banks[serial as usize & 1];
            let taps = std::array::from_fn(|i| bank[i].read());
            let fallback = bank[FALLBACK].read();
            if self.clip.serial.load(SeqCst) != serial {
                // Silence a contested frame. Never spin or admit a torn plan.
                return Some([0.0; 2]);
            }
            self.adopt(taps);
            self.serial = serial;
            self.fallback = fallback;
            self.expires = self.frame + u64::from(self.clip.rate.get() / 4);
        }
        if self.frame >= self.expires {
            let mut fallback = [Tap::default(); PATHS];
            fallback[0] = self.fallback;
            self.adopt(fallback);
            self.expires = u64::MAX;
        }
        if !self.clip.looped && self.frame >= self.end {
            return None;
        }
        let mut out = [0.0; 2];
        for track in &mut self.tracks {
            if track.current.id != 0 {
                let [left, right] = track.render(&self.clip, self.frame);
                out[0] += left;
                out[1] += right;
            }
        }
        Some(out)
    }
}

impl Iterator for Decoder {
    type Item = Sample;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(right) = self.right.take() {
            return Some(if self.clip.serial.load(SeqCst) == 0 {
                0.0
            } else {
                right
            });
        }
        if self.ended {
            return None;
        }
        let Some([left, right]) = self.frame() else {
            self.ended = true;
            return None;
        };
        self.frame += 1;
        if !self.clip.looped && self.frame == self.clip.mono.len() as u64 {
            self.clip.finished.store(true, SeqCst);
        }
        self.right = Some(right);
        Some(left)
    }
}

impl Source for Decoder {
    fn current_span_len(&self) -> Option<usize> {
        self.ended.then_some(0)
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::new(2).unwrap()
    }

    fn sample_rate(&self) -> SampleRate {
        self.clip.rate
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, channels: u16, samples: &[f32]) -> AudioSource {
        let mut bytes = Vec::new();
        let spec = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut writer = hound::WavWriter::new(std::io::Cursor::new(&mut bytes), spec).unwrap();
        for &sample in samples {
            writer.write_sample(sample).unwrap();
        }
        writer.finalize().unwrap();
        AudioSource {
            bytes: bytes.into(),
        }
    }

    fn render(rate: u32, samples: &[f32], looped: bool, plan: Plan) -> (Decoder, Control) {
        let (cue, control) =
            Cue::reserve(&mut Pool::default(), &wav(rate, 1, samples), looped, plan).unwrap();
        (cue.decoder(), control)
    }

    fn path(key: u64, delay_seconds: f32, pan: f32, level: f32) -> Path {
        Path {
            key,
            delay_seconds,
            pan,
            gain: [level; 3],
        }
    }

    fn plan(path: Path) -> Plan {
        let mut plan = Plan::default();
        plan.paths[0] = path;
        plan
    }

    fn frame(decoder: &mut Decoder) -> [f32; 2] {
        [decoder.next().unwrap(), decoder.next().unwrap()]
    }

    #[test]
    fn five_arrivals_share_a_clock_and_only_the_input_counts_as_playing() {
        let plan = Plan {
            paths: [
                path(1, 0.00123, -1.0, 1.0),
                path(2, 0.0456, 1.0, 0.75),
                path(3, 0.072, 0.0, 0.5),
                path(4, 0.072, 0.25, 0.25),
                path(5, MAX_DELAY, -0.5, 0.125),
            ],
            ..Plan::default()
        };
        let samples = [0.5, -0.125, 0.25];
        for rate in [8_000, 44_100, 48_000, 96_000] {
            let (mut decoder, control) = render(rate, &samples, false, plan);
            assert_eq!(decoder.channels().get(), 2);
            assert_eq!(decoder.sample_rate().get(), rate);
            let mut reference = Vec::<[f32; 2]>::new();
            for arrival in plan.paths {
                let start = (arrival.delay_seconds * rate as f32).ceil() as usize;
                reference.resize(start + samples.len(), [0.0; 2]);
                for (pair, &x) in reference[start..].iter_mut().zip(&samples) {
                    for (ear, side) in pair.iter_mut().zip([-1.0, 1.0]) {
                        *ear += x * arrival.gain[0] * (0.5 + 0.5 * arrival.pan * side).sqrt();
                    }
                }
            }
            for (index, expected) in reference.into_iter().enumerate() {
                assert_eq!(control.input_finished(), index >= samples.len());
                assert_eq!(frame(&mut decoder), expected, "rate {rate}, frame {index}");
            }
            assert_eq!(decoder.next(), None);
            assert_eq!(decoder.current_span_len(), Some(0));
        }
    }

    #[test]
    fn rodio_rate_conversion_keeps_the_two_arrivals_on_the_output_clock() {
        for rate in [44_100, 48_000, 96_000] {
            let mut bytes = Vec::new();
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: rate,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut wav = hound::WavWriter::new(std::io::Cursor::new(&mut bytes), spec).unwrap();
            wav.write_sample(16_384i16).unwrap();
            for _ in 0..31 {
                wav.write_sample(0i16).unwrap();
            }
            wav.finalize().unwrap();
            let mut p = plan(path(1, 0.010, -1.0, 1.0));
            p.paths[1] = path(2, 0.030, 1.0, 0.5);
            let source = AudioSource {
                bytes: bytes.into(),
            };
            let (cue, _control) = Cue::reserve(&mut Pool::default(), &source, false, p).unwrap();
            let (mix, mut output) = rodio::mixer::mixer(
                ChannelCount::new(2).unwrap(),
                SampleRate::new(48_000).unwrap(),
            );
            let player = rodio::Player::connect_new(&mix);
            player.set_volume(0.5);
            player.append(cue.decoder());

            // Rodio can interpolate an impulse across output frames. Compare the same
            // mixer with the arrivals placed by hand on the input clock.
            let stereo = ChannelCount::new(2).unwrap();
            let (reference_mix, mut expected) =
                rodio::mixer::mixer(stereo, SampleRate::new(48_000).unwrap());
            let reference = rodio::Player::connect_new(&reference_mix);
            reference.set_volume(0.5);
            let mut pcm = vec![0.0; 2 * ((rate * 3 / 100) as usize + 32)];
            pcm[2 * (rate / 100) as usize] = 0.5;
            pcm[2 * (rate * 3 / 100) as usize + 1] = 0.25;
            reference.append(rodio::buffer::SamplesBuffer::new(
                stereo,
                SampleRate::new(rate).unwrap(),
                pcm,
            ));
            let mut peaks = [(0, 0.0); 2];
            for i in 0..2000 {
                for peak in &mut peaks {
                    let sample = output.next().unwrap();
                    assert_eq!(sample, expected.next().unwrap(), "rate {rate}, frame {i}");
                    if sample > peak.1 {
                        *peak = (i, sample);
                    }
                }
            }
            let [(left, direct), (right, reflected)] = peaks;
            assert_eq!((left, right), (480, 1440), "rate {rate}");
            assert!(direct > 0.0);
            assert_eq!(reflected, direct * 0.5);
            assert!(player.empty());
        }
    }

    #[test]
    fn material_response_matches_passive_energy_and_flat_gains_reconstruct() {
        for rate in [8_000, 44_100, 48_000, 96_000] {
            let fs = rate as f64;
            let warp = |hz: f64| (std::f64::consts::PI * hz / fs).tan().powi(2);
            let a = warp(860.0);
            let b = warp(6_850.0_f64.min(0.425 * fs));
            for (band, f) in [400.0, 2_500.0, 15_000.0].into_iter().enumerate() {
                if f >= fs * 0.5 {
                    continue;
                }
                let x: Vec<_> = (0..rate / 10)
                    .map(|i| (0.125 * (std::f64::consts::TAU * f * f64::from(i) / fs).cos()) as f32)
                    .collect();
                let mut isolated = [0.0; 3];
                isolated[band] = 1.0;
                for gain in [isolated, [0.8, 0.25, 0.1], [0.1, 0.25, 0.8], [1.0; 3]] {
                    let mut arrival = path(1, 0.0, 1.0, 1.0);
                    arrival.gain = gain;
                    let (mut decoder, _control) = render(rate, &x, false, plan(arrival));
                    let (mut input, mut output) = (0.0, 0.0);
                    for (i, &sample) in x.iter().enumerate() {
                        let [left, right] = frame(&mut decoder);
                        assert_eq!(left, 0.0);
                        if gain == [1.0; 3] {
                            assert_eq!(right, sample);
                        }
                        if i >= x.len() / 2 {
                            input += f64::from(sample).powi(2);
                            output += f64::from(right).powi(2);
                        }
                    }
                    let [l, m, h] = gain.map(|g| f64::from(g).powi(2));
                    let w = warp(f);
                    let expected = (l * a * b + m * w * (a + b) + h * w * w) / ((a + w) * (b + w));
                    let measured = output / input;
                    assert!((measured - expected).abs() < 1e-5, "{rate}, {f}, {gain:?}");
                    if gain == isolated {
                        assert!((10.0 * measured.log10()).abs() < 1.0);
                    }
                    assert!(decoder.count() <= rate as usize / 100 * 2);
                }
            }
        }
    }

    #[test]
    fn order_is_not_identity_and_arrivals_use_listener_pan_at_receive() {
        let mut p = plan(path(7, 0.050, -1.0, 1.0));
        let (mut decoder, mut control) = render(48_000, &[0.5], false, p);
        assert_eq!(frame(&mut decoder), [0.0; 2]);
        p.paths.swap(0, 3);
        p.paths[3].pan = 1.0;
        control.publish(p);
        for _ in 1..2400 {
            assert_eq!(frame(&mut decoder), [0.0; 2]);
        }
        assert_eq!(frame(&mut decoder), [0.0, 0.5]);
        assert_eq!(decoder.next(), None);
    }

    #[test]
    fn removed_or_replaced_paths_cannot_claim_an_old_pulse() {
        let start = plan(path(7, 0.01, 1.0, 1.0));
        for change in 0..4 {
            let (mut decoder, mut control) = render(48_000, &[0.25], false, start);
            assert_eq!(frame(&mut decoder), [0.0; 2]);
            let mut next = start;
            match change {
                0 => next.epoch += 1,
                1 => next.paths[0].key += 1,
                2 => control.publish(Plan::default()),
                _ => next.paths[0].delay_seconds = f32::NAN,
            }
            control.publish(next);
            assert!(decoder.all(|s| s == 0.0));
        }

        let mut p = plan(path(1, 0.0, 1.0, 1.0));
        p.paths[0].gain = [1.0, 0.0, 0.0];
        p.cutoff_hz = 400.0;
        let (mut decoder, mut control) = render(48_000, &[0.5, 0.0], false, p);
        assert!(frame(&mut decoder)[1] > 0.0);
        p.epoch += 1;
        control.publish(p);
        assert!(decoder.all(|s| s == 0.0));
    }

    #[test]
    fn repeated_updates_keep_one_cursor_and_stalled_producers_lose_all_delays() {
        let mut p = plan(path(1, 0.01, 1.0, 1.0));
        p.fallback = path(2, 0.0, -1.0, 0.25);
        let (mut decoder, mut control) = render(8_000, &[1.0], true, p);
        for i in 0..6_000 {
            if i == 1400 || i == 3200 {
                control.publish(p);
            }
            let expected = match i {
                0..80 => [0.0; 2],
                80..5200 => [0.0, 1.0],
                _ => [0.25, 0.0],
            };
            assert_eq!(frame(&mut decoder), expected, "frame {i}");
        }
        assert!(!control.input_finished());
        control.publish(p);
        for _ in 0..80 {
            assert_eq!(frame(&mut decoder), [0.0; 2]);
        }
        assert_eq!(frame(&mut decoder), [0.0, 1.0]);
    }

    #[test]
    fn continuous_pan_and_delay_updates_crossfade_without_boosting_correlated_inputs() {
        let mut p = plan(path(1, 0.0, -1.0, 1.0));
        let (mut decoder, mut control) = render(48_000, &[0.25], true, p);
        for _ in 0..200 {
            assert_eq!(frame(&mut decoder), [0.25, 0.0]);
        }
        p.paths[0].pan = 1.0;
        p.paths[0].delay_seconds = 0.003;
        control.publish(p);
        let mut previous = 0.0;
        for _ in 0..96 {
            let [l, r] = frame(&mut decoder);
            assert!(((l + r) - 0.25).abs() < 1e-6);
            assert!(r > previous && r - previous < 0.003);
            previous = r;
        }
        assert_eq!(frame(&mut decoder), [0.0, 0.25]);
    }

    #[test]
    fn stop_between_channels_cuts_pending_samples_and_leaves_other_occurrences_intact() {
        let p = plan(path(2, 0.0, 1.0, 1.0));
        let (mut a, mut ca) = render(48_000, &[0.5], true, p);
        let (mut b, cb) = render(48_000, &[0.125], true, p);
        assert_eq!(a.next(), Some(0.0));
        ca.revoke();
        ca.publish(p);
        assert!(ca.input_finished());
        assert_eq!(a.next(), Some(0.0));
        assert_eq!(a.next(), None);
        assert_eq!(frame(&mut b), [0.0, 0.125]);
        drop(cb);
        assert_eq!(b.next(), None);
    }

    #[test]
    fn invalid_inputs_decline_and_retired_players_hold_slots_until_release() {
        let mut pool = Pool::default();
        let p = plan(path(2, 0.0, -1.0, 1.0));
        for bad in [
            wav(48_000, 2, &[0.0, 0.0]),
            wav(8_000, 1, &[0.0; 40_001]),
            wav(4_000, 1, &[0.0]),
            wav(48_000, 1, &[f32::NAN]),
            wav(48_000, 1, &[]),
        ] {
            assert!(Cue::reserve(&mut pool, &bad, false, p).is_none());
        }
        let good = wav(48_000, 1, &[0.5]);
        let mut duplicate = p;
        duplicate.paths[1] = duplicate.paths[0];
        assert!(Cue::reserve(&mut pool, &good, false, duplicate).is_none());
        let mut retired = Vec::new();
        for _ in 0..pool.len() {
            let (cue, control) = Cue::reserve(&mut pool, &good, false, p).unwrap();
            retired.push(cue.decoder());
            drop(control);
        }
        assert!(Cue::reserve(&mut pool, &good, false, p).is_none());
        retired.pop();
        assert!(Cue::reserve(&mut pool, &good, false, p).is_some());
    }

    #[test]
    fn racing_publications_cannot_mix_two_incompatible_plans() {
        let a = plan(path(7, 0.0, -1.0, 1.0));
        let b = plan(path(9, 0.0, 1.0, 0.5));
        let (mut decoder, mut control) = render(96_000, &[0.5], true, a);
        std::thread::scope(|s| {
            s.spawn(|| {
                for i in 0..10_000 {
                    control.publish(if i % 2 == 0 { b } else { a });
                }
            });
            for _ in 0..20_000 {
                let pair = frame(&mut decoder);
                assert!([[0.5, 0.0], [0.0, 0.25], [0.0, 0.0]].contains(&pair));
            }
        });
    }
}
