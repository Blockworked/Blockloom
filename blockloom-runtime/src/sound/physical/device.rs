//! Manual output qualification. The probe opens playback only, never a capture stream.
use super::*;
use bevy::audio::{ChannelCount, Decodable, SampleRate};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
struct Period {
    frames: AtomicUsize,
    ns: AtomicU64,
    interval: AtomicU64,
    peak: AtomicU64,
}

fn pulse(rate: u32) -> AudioSource {
    let mut bytes = vec![];
    let mut wav = hound::WavWriter::new(
        std::io::Cursor::new(&mut bytes),
        hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    let mut seed = 479u32;
    for i in 0..rate / 2 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let t = i as f32 / rate as f32;
        let envelope = (1. - (-2000. * t).exp()) * (-60. * t).exp();
        let x = (seed as i32 as f32 / i32::MAX as f32) * envelope;
        wav.write_sample((x * 4000.) as i16).unwrap();
    }
    wav.finalize().unwrap();
    AudioSource {
        bytes: bytes.into(),
    }
}

fn run(mixed: bool, voices: usize, source_rate: Option<u32>) {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .expect("Connect an output device");
    let config = device.default_output_config().unwrap();
    let rate = config.sample_rate();
    assert_eq!(config.channels(), 2, "Select a stereo output device");
    assert_eq!(
        config.sample_format(),
        cpal::SampleFormat::F32,
        "Select an f32 output device"
    );
    let source_rate = source_rate.unwrap_or(rate);
    println!(
        "{} {config:?} mixed={mixed}, voices={voices}, source={source_rate} Hz",
        device.id().unwrap()
    );
    let file = pulse(source_rate);
    let mut plan = Plan {
        epoch: 1,
        cutoff_hz: 4800.,
        paths: std::array::from_fn(|i| Path {
            key: 1 + i as u64,
            delay_seconds: 0.008 + i as f32 * 0.024,
            pan: i as f32 * 0.48 - 0.96,
            gain: [0.25, 0.15, 0.06],
        }),
        ..default()
    };
    let (mix, mut output) = rodio::mixer::mixer(
        ChannelCount::new(2).unwrap(),
        SampleRate::new(rate).unwrap(),
    );
    let mut players = vec![];
    let mut decoders = vec![];
    let mut controls = vec![];
    for _ in 0..voices {
        let (cue, control) = Cue::prepare(&file, true, plan).unwrap();
        if mixed {
            let player = rodio::Player::connect_new(&mix);
            player.append(cue.decoder());
            players.push(player);
        } else {
            decoders.push(cue.decoder());
        }
        controls.push(control);
    }
    let periods = Arc::new((0..8192).map(|_| Period::default()).collect::<Vec<_>>());
    let observed = periods.clone();
    let errors = Arc::new(AtomicUsize::new(0));
    let faults = errors.clone();
    let mut count = 0;
    let mut last = Instant::now();
    let stream = device
        .build_output_stream(
            &config.config(),
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                let start = Instant::now();
                let mut peak = 0f32;
                for sample in out.iter_mut() {
                    let raw = if mixed {
                        output.next().unwrap_or_default()
                    } else {
                        decoders
                            .iter_mut()
                            .map(|d| d.next().unwrap_or_default())
                            .sum()
                    };
                    *sample = (raw * (0.16 / voices as f32)).clamp(-0.025, 0.025);
                    peak = peak.max(sample.abs());
                }
                if let Some(p) = observed.get(count) {
                    p.frames.store(out.len() / 2, Relaxed);
                    p.interval
                        .store(start.duration_since(last).as_nanos() as u64, Relaxed);
                    p.peak.store(peak.to_bits() as u64, Relaxed);
                    p.ns.store(start.elapsed().as_nanos() as u64, Relaxed);
                    count += 1;
                }
                last = start;
            },
            move |_| {
                faults.fetch_add(1, Relaxed);
            },
            None,
        )
        .unwrap();
    stream.play().unwrap();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(6) {
        let phase = (start.elapsed().as_secs_f32() * 3.).sin();
        plan.paths[2].pan = phase;
        plan.paths[4].delay_seconds = 0.104 + 0.015 * phase;
        for c in &mut controls {
            c.publish(plan);
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    drop(stream);
    drop(players);
    let mut cost = vec![];
    let mut fractions = vec![];
    let mut gaps = 0;
    let mut prev = 0.;
    let mut sizes = std::collections::BTreeSet::new();
    let mut peak = 0f32;
    for p in periods.iter().take_while(|p| p.ns.load(Relaxed) > 0) {
        let frames = p.frames.load(Relaxed);
        let ns = p.ns.load(Relaxed);
        let budget = frames as f64 * 1e9 / rate as f64;
        sizes.insert(frames);
        peak = peak.max(f32::from_bits(p.peak.load(Relaxed) as u32));
        cost.push(ns);
        fractions.push(ns as f64 / budget);
        if prev > 0. && p.interval.load(Relaxed) as f64 > prev * 1.5 {
            gaps += 1;
        }
        prev = budget;
    }
    cost.sort_unstable();
    fractions.sort_by(f64::total_cmp);
    let n = cost.len();
    assert!(n >= 100 && n < periods.len() && peak > 0.);
    let misses = fractions.iter().filter(|&&p| p >= 1.).count();
    println!(
        "callbacks={n}, frames={sizes:?}, peak={peak:.6}, ns p50={} p95={} p99={} max={}, p99/period={:.4}, overruns={misses}, spacing>1.5x={gaps}, errors={}",
        cost[n / 2],
        cost[n * 95 / 100],
        cost[n * 99 / 100],
        cost[n - 1],
        fractions[n * 99 / 100],
        errors.load(Relaxed)
    );
    assert_eq!(errors.load(Relaxed), 0);
    assert_eq!(misses, 0);
    assert!(fractions[n * 99 / 100] < if mixed { 0.50 } else { 0.25 });
}

#[test]
#[ignore = "plays quiet broadband pulses on the default stereo device"]
fn callback_periods() {
    run(false, PLAYERS, None);
    run(true, PLAYERS, None);
    run(true, PLAYERS, Some(96_000));
}
