//! Offline dry-loop comparisons. Deliberately outside the live voice allocator.

use crate::sound_fx::{FxDecoder, FxSource};
use bevy::audio::{AudioSource, ChannelCount, Decodable, SampleRate, Source, SpatialListener};
use blockloom_core::sound::{MAX_VOICES_PER_SOUND, clamp_pitch, distance_gain};
use blockloom_core::{soundscape::SoundZoneSpec, volume::VolumePose};
use rodio::source::Spatial;
use std::hint::black_box;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const RATE: usize = 48_000;
const QUANTUM: usize = 256;

// Uncorrelated frame markers at equal level. Unequal lengths expose restarts.
fn markers(mut seed: u32, frames: usize) -> FxSource {
    let mut bytes = Vec::new();
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE as u32,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(Cursor::new(&mut bytes), spec).unwrap();
    for _ in 0..frames {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        writer.write_sample((seed as i16) / 16).unwrap();
    }
    writer.finalize().unwrap();
    FxSource {
        source: AudioSource {
            bytes: bytes.into(),
        },
        fx: Arc::default(),
        looped: true,
    }
}

type Decoder = <FxSource as Decodable>::Decoder;

// A and the shared hum start immediately. The second reservation can be pending.
struct Crossing {
    a: Decoder,
    b: Option<Decoder>,
    hum: Decoder,
    silent: Vec<Decoder>,
    blend: f32,
    level: f32,
    waiting: usize,
}

impl Crossing {
    fn new(clips: &[FxSource; 3], resident: bool) -> Self {
        Self {
            a: clips[0].decoder(),
            b: Some(clips[1].decoder()),
            hum: clips[2].decoder(),
            silent: (0..if resident { 10 } else { 0 })
                .map(|i| clips[i % 2].decoder())
                .collect(),
            blend: 0.0,
            level: 1.0,
            waiting: 0,
        }
    }

    fn render(&mut self, intent: f32, out: &mut [f32]) {
        let step = 1.0 / (RATE / 20) as f32;
        let approach = |now: f32, goal: f32| now + (goal - now).clamp(-step, step);
        for sample in out {
            let a = self.a.next().unwrap();
            let b = self.b.as_mut().and_then(Iterator::next);
            if b.is_none() && intent > 0.0 {
                self.waiting += 1;
            } else {
                self.waiting = 0;
            }
            self.blend = approach(self.blend, if b.is_some() { intent } else { 0.0 });
            self.level = approach(
                self.level,
                if self.waiting > RATE * 2 / 5 {
                    0.0
                } else {
                    1.0
                },
            );
            let (gb, ga) = (self.blend * std::f32::consts::FRAC_PI_2).sin_cos();
            let rooms = self.level * (ga * a + gb * b.unwrap_or_default());
            *sample = rooms + self.hum.next().unwrap();
            for bed in &mut self.silent {
                *sample += 0.0 * bed.next().unwrap();
            }
        }
    }
}

fn room_clips() -> [FxSource; 3] {
    [
        markers(1, 26_331),
        markers(59, 33_257),
        markers(137, 55_901),
    ]
}

#[test]
fn doorway_matches_resident_decoders_through_hover_reversal_and_stalls() {
    let clips = room_clips();
    let mut pair = Crossing::new(&clips, false);
    let mut resident = Crossing::new(&clips, true);
    let strip = SoundZoneSpec {
        half_extents: [1.0, 2.0, 0.3],
        blend_distance: 0.0,
        ..Default::default()
    };
    let intent = |x: f32, z: f32| {
        (strip.coverage(&VolumePose::default(), [x, 0.0, z], false) > 0.0)
            .then(|| (x + 0.5).clamp(0.0, 1.0))
    };
    assert!(intent(0.0, 0.4).is_none());
    let mut candidate = [0.0; 480];
    let mut reference = [0.0; 480];
    let mut frame = 0;
    let mut compare = |x: f32| {
        let p = intent(x, 0.0).unwrap();
        pair.render(p, &mut candidate);
        resident.render(p, &mut reference);
        assert_eq!(reference, candidate, "at frame {frame}");
        assert!(candidate.iter().all(|s| s.abs() < 1.0));
        frame += candidate.len();
    };
    for tick in 0..300 {
        compare(if tick % 2 == 0 { 0.03 } else { -0.03 });
    }
    for direction in [1.0, -1.0].into_iter().cycle().take(20) {
        for step in 0..=20 {
            compare(direction * (step as f32 * 0.05 - 0.5));
        }
        // Hold the target for a 120 ms game-thread stall.
        for _ in 0..12 {
            compare(direction * 0.5);
        }
    }
    assert_eq!(pair.blend, 0.0);
    // Independent dry source oracle at the returned endpoint.
    let at = |clip: &FxSource| {
        let samples: Vec<_> = clip.source.decoder().collect();
        samples[frame % samples.len()]
    };
    pair.render(0.0, &mut candidate);
    assert_eq!(candidate[0], at(&clips[0]) + at(&clips[2]));
}

#[test]
#[ignore = "30 minutes of PCM, run with --release --ignored"]
fn doorway_repeated_walks() {
    let clips = room_clips();
    let mut pair = Crossing::new(&clips, false);
    let mut all = Crossing::new(&clips, true);
    let mut candidate = [0.0; RATE / 100];
    let mut reference = candidate;
    let mut x = -1.0_f32;
    let mut turn = 0;
    for tick in 0..30 * 60 * 100 {
        let speed = [0.5, 1.0, 3.0][turn % 3];
        let direction = if turn % 2 == 0 { 1.0 } else { -1.0 };
        x = (x + direction * speed / 100.0).clamp(-1.0, 1.0);
        if x == direction {
            turn += 1;
        }
        let p = (x + 0.5).clamp(0.0, 1.0);
        pair.render(p, &mut candidate);
        all.render(p, &mut reference);
        assert_eq!(reference, candidate, "tick {tick}");
        assert!(candidate.iter().all(|s| s.abs() < 1.0));
    }
    assert!(turn >= 60);
    println!("{turn} passes, {} frames", RATE * 30 * 60);
}

#[test]
fn crossing_holds_until_a_real_sample_or_falls_back_to_the_shared_bed() {
    let clips = room_clips();
    let mut stalled = Crossing::new(&clips, false);
    stalled.b = None;
    let mut out = vec![0.0; RATE / 5];
    stalled.render(1.0, &mut out);
    assert_eq!((stalled.level, stalled.blend), (1.0, 0.0));
    stalled.b = Some(clips[1].decoder());
    stalled.render(1.0, &mut out);
    assert_eq!((stalled.level, stalled.blend), (1.0, 1.0));

    let mut missing = Crossing::new(&clips, false);
    missing.b = None;
    missing.render(1.0, &mut vec![0.0; RATE / 2]);
    missing.render(1.0, &mut out);
    let hum: Vec<_> = clips[2].decoder().skip(RATE / 2).take(out.len()).collect();
    assert_eq!(out, hum);
}

#[test]
fn steady_middle_power_needs_one_shared_hum() {
    let clips = room_clips();
    let power = |clips: &[FxSource; 3], target| {
        let mut cross = Crossing::new(clips, false);
        let mut buf = [0.0; RATE / 10];
        cross.render(target, &mut buf);
        cross.render(target, &mut buf);
        let mut hum = clips[2].decoder().skip(buf.len());
        buf.iter()
            .map(|s| (s - hum.next().unwrap()).powi(2))
            .sum::<f32>()
    };
    let change = |clips| 10.0 * (power(clips, 0.5) / power(clips, 0.0)).log10();
    assert!(change(&clips).abs() < 1.0);
    let doubled = [clips[0].clone(), clips[0].clone(), clips[2].clone()];
    assert!((change(&doubled) - 3.0103).abs() < 0.001);
}

// 26 fractional bits retain all f32 pitches in the runtime's 0.125 to 4 range.
const ONE: u64 = 1 << 26;

#[derive(Clone)]
struct Indexed {
    pcm: Arc<[f32]>,
    cursor: u64,
    step: Arc<AtomicU32>,
}

impl Indexed {
    fn new() -> Self {
        let pcm = markers(11, RATE * 2).source.decoder().collect();
        Self {
            pcm,
            cursor: 0,
            step: Arc::new(AtomicU32::new(ONE as u32)),
        }
    }

    fn pitch(&self, rate: f32) {
        self.step
            .store((clamp_pitch(rate) * ONE as f32) as u32, Ordering::Relaxed);
    }

    fn advance(&mut self, frames: usize) {
        self.cursor += frames as u64 * u64::from(self.step.load(Ordering::Relaxed));
        let span = self.pcm.len() as u64 * ONE;
        if self.cursor >= span {
            self.cursor %= span;
        }
    }
}

impl Iterator for Indexed {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        let i = (self.cursor / ONE) as usize;
        let a = self.pcm[i];
        let b = self.pcm.get(i + 1).copied().unwrap_or(self.pcm[0]);
        let t = (self.cursor % ONE) as f32 / ONE as f32;
        self.advance(1);
        Some(a + t * (b - a))
    }
}

impl Source for Indexed {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(1).unwrap()
    }
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE as u32).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[test]
fn indexed_promotion_matches_an_uninterrupted_loop_after_pitch_changes_and_wrap() {
    let steps = [
        (12_000, 1.0, 12_000.0),
        (24_000, 1.0, 36_000.0),
        (24_000, 2.0, 84_000.0),
        (24_000, 2.0, 36_000.0),
        (53_333, 1.125, 95_999.625),
        (1, 0.5, 0.125),
    ];
    let start = Indexed::new();
    for (end, &(_, _, expected)) in steps.iter().enumerate() {
        let mut clock = start.clone();
        let mut live = FxDecoder::new(start.clone(), Arc::default());
        for &(frames, rate, _) in &steps[..=end] {
            clock.pitch(rate);
            clock.advance(frames);
            live.by_ref().take(frames).for_each(drop);
        }
        assert_eq!(clock.cursor, (expected * ONE as f64) as u64);
        let mut promoted = FxDecoder::new(clock, Arc::default());
        for _ in 0..QUANTUM {
            assert_eq!(promoted.next(), live.next());
        }
    }
}

#[test]
fn indexed_entry_matches_live_wav_through_the_spatial_player() {
    let clip = markers(11, RATE * 2);
    let mut index = Indexed::new();
    let ears = SpatialListener::default();
    let player = || {
        let (mix, output) = rodio::mixer::mixer(ChannelCount::new(2).unwrap(), index.sample_rate());
        let player = rodio::SpatialPlayer::connect_new(
            &mix,
            [-2.0, 0.0, 0.0],
            ears.left_ear_offset.to_array(),
            ears.right_ear_offset.to_array(),
        );
        (player, output)
    };
    let (resident, mut control) = player();
    resident.append(clip.decoder());
    let (new, mut output) = player();
    let offset = 84_000;
    control.by_ref().take(offset * 2).for_each(drop);
    index.advance(offset);
    new.append(FxDecoder::new(index, Arc::default()));
    // Include one full turn of the short loop and the next render buffer.
    for sample in 0..(RATE * 2 + QUANTUM) * 2 {
        let expected = control.next().unwrap();
        assert_eq!(output.next().unwrap(), expected, "sample {sample}");
    }
    new.stop();
    output.by_ref().take(QUANTUM * 4).for_each(drop);
    assert!(new.empty());
    assert!(!resident.empty());
}

// Before frame 84000 the left and right gains are 32:1. Mirrored players
// then cancel the pan differences only when both read the same PCM frame.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires scripts/check-audio-output.py --phase"]
fn isolated_phase_output() {
    assert_eq!(
        std::env::var("BLOCKLOOM_TEST_SINK").as_deref(),
        Ok("blockloom-test-output"),
        "Private sink missing: run scripts/check-audio-output.py --phase"
    );
    let mut index = Indexed::new();
    let (mix, out) = rodio::mixer::mixer(ChannelCount::new(2).unwrap(), index.sample_rate());
    let ears = SpatialListener::default();
    let pan = |x| {
        rodio::SpatialPlayer::connect_new(
            &mix,
            [x, 0.0, 0.0],
            ears.left_ear_offset.to_array(),
            ears.right_ear_offset.to_array(),
        )
    };
    let resident = pan(-2.0);
    let promoted = pan(2.0);
    resident.append(markers(11, RATE * 2).decoder());
    index.advance(84_000);
    promoted.append(FxDecoder::new(index, Arc::default()).delay(Duration::from_millis(1750)));
    let sink = rodio::DeviceSinkBuilder::open_default_sink().unwrap();
    assert_eq!(sink.config().channel_count().get(), 2);
    assert_eq!(sink.config().sample_rate().get(), RATE as u32);
    sink.mixer().add(out.take_duration(Duration::from_secs(4)));
    std::thread::sleep(Duration::from_millis(4500));
}

struct Machine {
    serial: u64,
    x: f32,
    onset: u64,
}

struct Slot {
    owner: u64,
    source: Spatial<FxDecoder<Indexed>>,
    gain: f32,
    target: f32,
}

struct Factory {
    clock: Indexed,
    machines: Vec<Machine>,
    next: u64,
    slots: Vec<Slot>,
    desired: Vec<u64>,
    resident: bool,
}

impl Factory {
    fn new(clock: Indexed, count: usize, spacing: f32, resident: bool) -> Self {
        let mut f = Self {
            clock,
            machines: Vec::new(),
            next: 0,
            slots: Vec::new(),
            desired: Vec::new(),
            resident,
        };
        for i in 0..count {
            f.add(i as f32 * spacing).unwrap();
        }
        f
    }

    fn add(&mut self, x: f32) -> Option<u64> {
        if self.machines.len() >= 256 {
            return None;
        }
        let serial = self.next;
        self.next += 1;
        self.machines.push(Machine {
            serial,
            x,
            onset: self.clock.cursor,
        });
        Some(serial)
    }

    fn stop(&mut self, owner: u64) {
        self.machines.retain(|m| m.serial != owner);
        self.slots.retain(|s| s.owner != owner);
        self.desired.retain(|&id| id != owner);
    }

    fn rank(&self, x: f32, margin: u32) -> Vec<u64> {
        if self.resident {
            return self.machines.iter().map(|m| m.serial).collect();
        }
        let mut ranks = Vec::new();
        for machine in &self.machines {
            let gain = distance_gain((machine.x - x).abs(), true);
            if gain > 0.0 {
                let held = self.desired.contains(&machine.serial);
                let score = (gain * 1000.0).round() as u32 + if held { margin } else { 0 };
                ranks.push((std::cmp::Reverse(score), machine.serial));
            }
        }
        ranks.sort_unstable();
        ranks.into_iter().take(4).map(|(_, id)| id).collect()
    }

    fn promote(&mut self, id: u64) -> bool {
        if !self.desired.contains(&id)
            || !self.resident && self.slots.len() >= 5
            || self.slots.iter().any(|s| s.owner == id)
        {
            return false;
        }
        let Some(owner) = self.machines.iter().find(|m| m.serial == id) else {
            return false;
        };
        let mut start = self.clock.clone();
        let span = start.pcm.len() as u64 * ONE;
        start.cursor = (start.cursor + span - owner.onset) % span;
        let ears = SpatialListener::default();
        self.slots.push(Slot {
            owner: id,
            source: Spatial::new(
                FxDecoder::new(start, Arc::default()),
                [owner.x, 0.0, 0.0],
                ears.left_ear_offset.to_array(),
                ears.right_ear_offset.to_array(),
            ),
            gain: 0.0,
            target: 0.0,
        });
        true
    }

    fn plan(&mut self, x: f32) {
        let wanted = self.rank(x, 60);
        if self.resident {
            self.desired = wanted;
        } else {
            // A teleport can put the whole old set out of range at once.
            self.slots.retain(|slot| {
                let m = self
                    .machines
                    .iter()
                    .find(|m| m.serial == slot.owner)
                    .unwrap();
                wanted.contains(&slot.owner)
                    || slot.gain > 0.0 && distance_gain((m.x - x).abs(), true) > 0.0
            });
            // Only one slot can overlap for a render buffer.
            let mut retiring = false;
            self.desired.clear();
            for slot in &self.slots {
                if !retiring && !wanted.contains(&slot.owner) {
                    retiring = true;
                } else {
                    self.desired.push(slot.owner);
                }
            }
            for id in wanted {
                if self.desired.len() < 4 && !self.desired.contains(&id) {
                    self.desired.push(id);
                }
            }
        }
        for i in 0..self.desired.len() {
            self.promote(self.desired[i]);
        }
        let ears = SpatialListener::default();
        for slot in &mut self.slots {
            slot.target = 0.0;
            if self.desired.contains(&slot.owner) {
                let m = self
                    .machines
                    .iter()
                    .find(|m| m.serial == slot.owner)
                    .unwrap();
                slot.target = distance_gain((m.x - x).abs(), true);
                slot.source.set_positions(
                    [m.x - x, 0.0, 0.0],
                    ears.left_ear_offset.to_array(),
                    ears.right_ear_offset.to_array(),
                );
            }
        }
    }

    fn render(&mut self, out: &mut [[f32; 2]], paused: bool) {
        out.fill([0.0; 2]);
        if paused {
            return;
        }
        for slot in &mut self.slots {
            let step = (slot.target - slot.gain) / out.len() as f32;
            for frame in &mut *out {
                slot.gain += step;
                for ear in frame {
                    *ear += slot.gain * slot.source.next().unwrap();
                }
            }
            slot.gain = slot.target;
        }
        self.clock.advance(out.len());
    }
}

#[test]
fn four_slots_tame_boundary_chatter_but_cannot_cover_a_dense_cluster() {
    let pcm = Indexed::new();
    let mut factory = Factory::new(pcm.clone(), 24, 4.0, false);
    let mut unguarded: Vec<u64> = Vec::new();
    let mut switches = [0, 0];
    for tick in 0..120 {
        let x = if tick % 2 == 0 { 7.9 } else { 8.1 };
        let plain = factory.rank(x, 0);
        let held = factory.rank(x, 60);
        if tick > 0 {
            switches[0] += plain.iter().filter(|id| !unguarded.contains(id)).count();
            switches[1] += held
                .iter()
                .filter(|id| !factory.desired.contains(id))
                .count();
        }
        unguarded = plain;
        factory.desired = held;
    }
    assert_eq!(switches, [119, 0]);

    let mut limited = Factory::new(pcm.clone(), 24, 0.0, false);
    let mut resident = Factory::new(pcm, 24, 0.0, true);
    let power = |factory: &mut Factory| {
        let mut out = [[0.0; 2]; QUANTUM];
        factory.plan(0.0);
        factory.render(&mut out, false);
        out.iter().flatten().map(|s| s.powi(2)).sum::<f32>()
    };
    let loss_db = 10.0 * (power(&mut limited) / power(&mut resident)).log10();
    assert!((loss_db + 15.563).abs() < 0.01);
    assert_eq!(limited.desired, [0, 1, 2, 3]);
}

#[test]
fn corridor_returns_to_the_west_and_never_revives_a_retired_owner() {
    let mut f = Factory::new(Indexed::new(), 24, 4.0, false);
    let mut out = [[0.0; 2]; 480];
    let mut fifo_silent = 0;
    for i in 0..200 {
        let x = i.min(200 - i) as f32 * 0.92;
        if f.machines
            .iter()
            .rev()
            .take(MAX_VOICES_PER_SOUND)
            .all(|m| distance_gain((m.x - x).abs(), true) == 0.0)
        {
            fifo_silent += 1;
        }
        f.plan(x);
        assert!(f.slots.len() <= 5);
        assert!(f.slots.iter().filter(|s| s.target == 0.0).count() <= 1);
        f.render(&mut out, false);
        assert!(out.iter().flatten().any(|s| *s != 0.0));
    }
    assert_eq!(fifo_silent, 41);
    f.render(&mut out[..17], false);
    assert!(f.slots.iter().any(|s| s.owner == 0));
    let before = f.clock.cursor;
    f.render(&mut out, true);
    assert_eq!(before, f.clock.cursor);
    assert!(out.iter().flatten().all(|s| *s == 0.0));

    f.stop(0);
    let replacement = f.add(0.0).unwrap();
    f.plan(0.0);
    assert!(!f.promote(0));
    assert!(f.slots.iter().any(|s| s.owner == replacement));
    f.plan(-100.0);
    f.render(&mut out, false);
    f.plan(-100.0);
    assert!(f.slots.is_empty());
    assert!(!f.promote(replacement));
    for _ in f.machines.len()..256 {
        f.add(0.0).unwrap();
    }
    assert_eq!(f.add(0.0), None);
}

#[test]
fn reentry_preserves_both_spatial_channels_and_the_piecewise_clock() {
    let pcm = Indexed::new();
    let mut pool = Factory::new(pcm.clone(), 1, 4.0, false);
    let mut resident = Factory::new(pcm, 1, 4.0, true);
    let mut a = [[0.0; 2]; 480];
    let mut b = a;
    for tick in 0..125 {
        if tick == 75 {
            pool.clock.pitch(2.0);
        }
        let x = if tick < 25 { -2.0 } else { 80.0 };
        pool.plan(x);
        resident.plan(x);
        pool.render(&mut a, false);
        resident.render(&mut b, false);
        if tick < 25 {
            assert_eq!(a, b);
        }
    }
    assert!(pool.slots.is_empty());
    assert_eq!(pool.clock.cursor, 84_000 * ONE);
    pool.plan(2.0);
    resident.plan(2.0);
    pool.render(&mut a, false);
    resident.render(&mut b, false);
    assert_eq!(a, b);
    assert!(a[0][0].abs() > a[0][1].abs());
}

fn report(case: &str, mut timings: Vec<Duration>) {
    timings.sort_unstable();
    let pct = |p: usize| timings[timings.len() * p / 100].as_nanos();
    let budget = Duration::from_secs_f64(QUANTUM as f64 / RATE as f64);
    let late = timings.iter().filter(|&&d| d > budget).count();
    println!(
        "{case} for {} buffers, p50/p95/p99 = {}/{}/{} ns, {late} over budget",
        timings.len(),
        pct(50),
        pct(95),
        pct(99)
    );
}

#[test]
#[ignore = "offline timing comparison, run with --release --ignored --nocapture"]
fn offline_render_cost() {
    let pcm = Indexed::new();
    for (n, metres) in [(2, 4.0), (24, 92.0), (96, 92.0), (96, 380.0)] {
        let mut plan = Vec::new();
        let mut renders = [Vec::new(), Vec::new()];
        let mut energy = 0.0;
        let mut error = 0.0;
        for trial in 0..=20 {
            let mut players =
                [false, true].map(|resident| Factory::new(pcm.clone(), n, 4.0, resident));
            let mut buffers = [[[0.0; 2]; QUANTUM]; 2];
            for tick in 0..200 {
                let x = tick.min(200 - tick) as f32 * metres / 100.0;
                for lane in [trial % 2, 1 - trial % 2] {
                    let start = Instant::now();
                    players[lane].plan(x);
                    let planned = start.elapsed();
                    let start = Instant::now();
                    players[lane].render(black_box(&mut buffers[lane]), false);
                    let rendered = start.elapsed();
                    if trial != 0 {
                        renders[lane].push(rendered);
                        if lane == 0 {
                            plan.push(planned);
                        }
                    }
                }
                let [some, all] = &buffers;
                for (a, b) in some.iter().flatten().zip(all.iter().flatten()) {
                    energy += f64::from(*b).powi(2);
                    error += f64::from(a - b).powi(2);
                }
            }
        }
        let [bounded, resident] = renders;
        report(&format!("{n} machines, {metres} m plan"), plan);
        report(&format!("{n} bounded"), bounded);
        report(&format!("{n} resident"), resident);
        println!(
            "{n} error relative to resident = {:.2} dB",
            10.0 * (error / energy).log10()
        );
    }
    let clips = room_clips();
    let mut renders = [Vec::new(), Vec::new()];
    for trial in 0..=20 {
        let mut beds = [false, true].map(|resident| Crossing::new(&clips, resident));
        let mut buffers = [[0.0; QUANTUM]; 2];
        for tick in 0..200 {
            let p = tick.min(200 - tick) as f32 * 0.01;
            for lane in [trial % 2, 1 - trial % 2] {
                let start = Instant::now();
                beds[lane].render(p, black_box(&mut buffers[lane]));
                let rendered = start.elapsed();
                if trial != 0 {
                    renders[lane].push(rendered);
                }
            }
            assert_eq!(buffers[0], buffers[1]);
        }
    }
    let [pair, all] = renders;
    report("2 beds + hum", pair);
    report("12 beds + hum", all);
}
