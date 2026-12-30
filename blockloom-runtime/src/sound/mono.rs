//! Dry cue checks on the game's real decoder and Rodio's two playback routes.
use crate::sound_fx::FxSource;
use bevy::audio::{
    AudioSink, AudioSinkPlayback, AudioSource, Decodable, SpatialAudioSink, SpatialListener, Volume,
};
use bevy::math::Vec3;
use blockloom_core::sound::distance_gain;
use rodio::{
    Player, SpatialPlayer,
    mixer::{Mixer, MixerSource, mixer},
};
use std::{f32::consts::TAU, io::Cursor, num::NonZero};

const RATE: usize = 48_000;
const WINDOW: usize = RATE / 50;

fn wav<const N: usize>(frames: usize, samples: impl Fn(usize) -> [f32; N]) -> FxSource {
    wav_at(RATE as u32, frames, samples)
}

fn wav_at<const N: usize>(
    rate: u32,
    frames: usize,
    samples: impl Fn(usize) -> [f32; N],
) -> FxSource {
    let mut bytes = Vec::new();
    let spec = hound::WavSpec {
        channels: N as u16,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::new(Cursor::new(&mut bytes), spec).unwrap();
    for sample in (0..frames).flat_map(samples) {
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
    FxSource {
        source: AudioSource {
            bytes: bytes.into(),
        },
        fx: Default::default(),
        looped: false,
    }
}

fn stereo() -> (Mixer, MixerSource) {
    mixer(NonZero::new(2).unwrap(), NonZero::new(RATE as u32).unwrap())
}

fn global(mix: &Mixer, clip: &FxSource) -> Player {
    let player = Player::connect_new(mix);
    player.append(clip.decoder());
    player
}

fn spatial(mix: &Mixer, clip: &FxSource, x: f32) -> SpatialAudioSink {
    let ears = SpatialListener::new(0.2);
    let player = SpatialPlayer::connect_new(
        mix,
        [x, 0., 0.],
        ears.left_ear_offset.to_array(),
        ears.right_ear_offset.to_array(),
    );
    player.append(clip.decoder());
    SpatialAudioSink::new(player)
}

fn read(out: &mut MixerSource, count: usize) -> Vec<[f32; 2]> {
    (0..count)
        .map(|_| [out.next().unwrap(), out.next().unwrap()])
        .collect()
}

// Compare the stereo average with the stronger channel. Ignore quiet windows.
fn fold_db(samples: &[[f32; 2]]) -> Option<f64> {
    let mut energy = [0.0f64; 3];
    for &[l, r] in samples {
        let (l, r) = (f64::from(l), f64::from(r));
        energy[0] += l * l;
        energy[1] += r * r;
        energy[2] += ((l + r) * 0.5).powi(2);
    }
    let reference = energy[0].max(energy[1]);
    (reference >= 0.01f64.powi(2) * samples.len() as f64 && reference > 0.0)
        .then(|| 10.0 * (energy[2] / reference).log10())
}

// Apply the Bevy start controls before append, which can pull resampler input.
fn launch(
    mix: &Mixer,
    clip: &FxSource,
    local: bool,
    gain: f32,
    speed: f32,
    paused: bool,
) -> Box<dyn AudioSinkPlayback> {
    if local {
        let ears = SpatialListener::default();
        let player = SpatialPlayer::connect_new(
            mix,
            [1., 0., 0.],
            ears.left_ear_offset.to_array(),
            ears.right_ear_offset.to_array(),
        );
        player.set_volume(gain);
        player.set_speed(speed);
        if paused {
            player.pause();
        }
        player.append(clip.decoder());
        Box::new(SpatialAudioSink::new(player))
    } else {
        let player = Player::connect_new(mix);
        player.set_volume(gain);
        player.set_speed(speed);
        if paused {
            player.pause();
        }
        player.append(clip.decoder());
        Box::new(AudioSink::new(player))
    }
}

#[test]
fn the_first_frame_uses_the_clip_format_pan_and_speed() {
    for (rate, speed, count) in [
        (48_000, 1., 960),
        (44_100, 1., 240),
        (96_000, 1., 512),
        (48_000, 2., 512),
    ] {
        let ramp = |frame: f32| 0.25 + frame / 4096.;
        let clip = wav_at(rate, 1200, |i| [ramp(i as f32), -0.25 * ramp(i as f32)]);
        // With 4 units between the ears and x = 1, distances are 3 and 1.
        for (local, gains) in [
            (false, [1., -0.25]),
            (true, [0.75 * 0.625 / 9., 0.75 * 0.875]),
        ] {
            let (mix, mut out) = stereo();
            let _sink = launch(&mix, &clip, local, 0.5, speed, false);
            for (i, frame) in read(&mut out, count).into_iter().enumerate() {
                let source = ramp(i as f32 * rate as f32 * speed / RATE as f32);
                for (s, gain) in frame.into_iter().zip(gains) {
                    assert!(
                        (s - source * gain * 0.5).abs() < 1e-6,
                        "rate={rate} speed={speed} local={local} frame={i}"
                    );
                }
            }
        }
    }
}

#[test]
fn initial_silence_survives_resampler_prefetch_on_both_routes() {
    let clip = wav_at(44_100, RATE, |_| [0.5, 0.25]);
    for local in [false, true] {
        for paused in [false, true] {
            let (mix, mut out) = stereo();
            let mut sink = launch(&mix, &clip, local, if paused { 1. } else { 0. }, 1., paused);
            assert!(read(&mut out, WINDOW).iter().all(|f| *f == [0.; 2]));
            if paused {
                sink.play();
            } else {
                sink.set_volume(Volume::Linear(1.));
            }
            let resumed = read(&mut out, WINDOW);
            assert!(
                resumed[WINDOW / 2..]
                    .iter()
                    .all(|[l, r]| *l > 0. && *r > 0.)
            );
        }
    }
}

#[test]
fn changing_pitch_advances_a_running_wav_without_a_restart() {
    let mut clip = wav(RATE, |i| [i as f32 / 65_536., i as f32 / 131_072.]);
    clip.looped = true;
    for local in [false, true] {
        let (mix, mut out) = stereo();
        let sink = launch(&mix, &clip, local, 1., 1., false);
        let gain = if local { 1.5 * 0.875 } else { 0.5 };
        let mut previous = 0.;
        for speed in [1., 2., 0.5, 1.25, 0.125, 4., 1.] {
            sink.set_speed(speed);
            // At 0.125x the player's control period can span 40 ms.
            let frames = read(&mut out, 4 * WINDOW);
            for [_, r] in &frames {
                let index = r * 65_536. / gain;
                let step = index - previous;
                assert!(
                    (0.0..=4.01).contains(&step),
                    "position jump {step} at {index}"
                );
                previous = index;
            }
            let travel = previous - frames[3 * WINDOW][1] * 65_536. / gain;
            assert!(
                (travel - (WINDOW - 1) as f32 * speed).abs() < 0.01,
                "speed={speed} local={local} travel={travel}"
            );
        }
    }
}

#[test]
fn constant_rate_checks_preserve_fractional_resampling_phase() {
    let clip = wav_at(44_100, RATE, |i| [i as f32 / 65_536.; 2]);
    let (mix, mut out) = stereo();
    let _player = global(&mix, &clip);
    let frames = read(&mut out, RATE / 2);
    // Measure beyond Rodio's initial queue span, across many rate checks.
    let start = frames[WINDOW][0] * 65_536.;
    for (i, [l, r]) in frames[WINDOW..].iter().enumerate() {
        let expected = start + i as f32 * 44_100. / RATE as f32;
        assert_eq!(l, r);
        assert!((l * 65_536. - expected).abs() < 0.01, "frame {i}");
    }
}

#[test]
fn opposite_polarity_loses_only_the_marked_twenty_milliseconds() {
    let cue = 13 * WINDOW..14 * WINDOW;
    let sample = |i| {
        let (gain, hz) = if cue.contains(&i) {
            (0.35, 1200.)
        } else {
            (0.28, 300.)
        };
        gain * (TAU * hz * i as f32 / RATE as f32).cos()
    };
    let clip = wav(RATE, |i| {
        let s = sample(i);
        [s, if cue.contains(&i) { -s } else { s }]
    });
    let (mix, mut out) = stereo();
    let _global = global(&mix, &clip);
    let dry = read(&mut out, RATE);
    let loss = fold_db(&dry).unwrap();
    assert!((loss + 0.1363).abs() < 0.001, "{loss} dB");
    assert_eq!(fold_db(&dry[cue.clone()]), Some(f64::NEG_INFINITY));
    assert_eq!(
        dry.chunks_exact(WINDOW)
            .filter(|w| fold_db(w).is_some_and(|db| db <= -12.))
            .count(),
        1
    );
    let (mix, mut out) = stereo();
    let _positional = spatial(&mix, &clip, 0.);
    let panned = read(&mut out, RATE);
    for (i, &[l, r]) in panned.iter().enumerate() {
        let expected = if cue.contains(&i) {
            0.
        } else {
            sample(i) * 1.5
        };
        assert!(
            (l - expected).abs() < 1e-6 && (r - expected).abs() < 1e-6,
            "frame {i}"
        );
    }
    assert_eq!(fold_db(&panned[cue.clone()]), None);
    let safe = wav(RATE, |i| [sample(i)]);
    let (mix, mut out) = stereo();
    let _safe = spatial(&mix, &safe, 0.);
    let fixed = read(&mut out, RATE);
    assert_eq!(fold_db(&fixed[cue]), Some(0.));
}

#[test]
fn pan_favours_the_visible_side_from_the_first_frame_at_both_world_scales() {
    let ears = SpatialListener::default();
    let clip = wav(2 * WINDOW, |_| [0.25]);
    for (scale, source) in [
        (1. / 500., Vec3::X * 250.),
        (1., Vec3::new(4., 0., -2.)),
        (1., Vec3::new(4., 0., -19.)),
    ] {
        for side in [-1., 1.] {
            let (mix, mut out) = stereo();
            let player = SpatialPlayer::connect_new(
                &mix,
                (source.with_x(source.x * side) * scale).to_array(),
                (ears.left_ear_offset * scale).to_array(),
                (ears.right_ear_offset * scale).to_array(),
            );
            player.append(clip.decoder());
            for [l, r] in read(&mut out, WINDOW) {
                assert!(
                    (r - l) * side > 0.,
                    "source {source}, side {side}, L={l} R={r}"
                );
            }
        }
    }
}

#[test]
fn coincident_ears_keep_the_mix_finite_at_large_world_coordinates() {
    let clip = wav(2 * WINDOW, |_| [0.25]);
    let ear = [1e9, 0., 0.];
    for (source, expected) in [(ear, 0.1875), ([f32::MAX; 3], 0.), ([f32::NAN; 3], 0.)] {
        let (mix, mut out) = stereo();
        let player = SpatialPlayer::connect_new(&mix, source, ear, ear);
        player.append(clip.decoder());
        for frame in read(&mut out, WINDOW) {
            assert_eq!(frame, [expected; 2]);
        }
    }
}

#[test]
fn spatial_sums_before_pan_and_keeps_distance_and_mute() {
    for (x, gains) in [
        (0.0f32, [0.75, 0.75]),
        (0.5, [0.5, 1.]),
        (-0.5, [1., 0.5]),
        (2., [0.5 / (2.1 * 2.1), 1. / (1.9 * 1.9)]),
    ] {
        let (mix, mut out) = stereo();
        let clip = wav(WINDOW * 10, |i| match i / (WINDOW * 2) {
            0 => [0.4, 0.4],
            1 => [0.4, -0.4],
            2 => [0.4, 0.],
            3 => [0., 0.4],
            _ => [0., 0.],
        });
        let mut sink = spatial(&mix, &clip, x);
        let level = distance_gain(x.abs(), true);
        sink.set_volume(Volume::Linear(level));
        for input in [0.8, 0., 0.4, 0.4] {
            let frames = read(&mut out, WINDOW * 2);
            for (s, g) in frames[WINDOW].iter().zip(gains) {
                assert!((s - input * level * g).abs() < 1e-6, "x={x}, {s}");
            }
        }
        let (mix, mut out) = stereo();
        let mut motor = wav(WINDOW * 2, |_| [0.4]);
        motor.looped = true;
        let mut sink = spatial(&mix, &motor, x);
        sink.set_volume(Volume::Linear(level));
        let near = read(&mut out, 2 * WINDOW)[WINDOW];
        sink.set_emitter_position(Vec3::new(-x, 0., 0.));
        sink.set_volume(Volume::Linear(level * 0.2));
        let blocked = read(&mut out, 2 * WINDOW)[WINDOW];
        for ear in 0..2 {
            assert!((near[ear] - 0.4 * level * gains[ear]).abs() < 1e-6);
            assert!((blocked[ear] - near[1 - ear] * 0.2).abs() < 1e-6);
        }
        sink.mute();
        assert_eq!(read(&mut out, 2 * WINDOW)[WINDOW], [0.; 2]);
    }
}

#[test]
fn one_sided_clips_survive_alone_but_can_cancel_in_the_combined_fold() {
    let left = wav(WINDOW * 2, |_| [0.4, 0.]);
    let right = wav(WINDOW * 2, |_| [0., -0.4]);
    for clip in [&left, &right] {
        let (mix, mut out) = stereo();
        let _player = global(&mix, clip);
        let solo = read(&mut out, 2 * WINDOW);
        assert!((fold_db(&solo[WINDOW..]).unwrap() + 6.0206).abs() < 0.001);
    }
    let (mix, mut out) = stereo();
    let _players = [global(&mix, &left), global(&mix, &right)];
    let together = read(&mut out, 2 * WINDOW);
    assert_eq!(fold_db(&together[WINDOW..]), Some(f64::NEG_INFINITY));
    // A centered background can hide the missing cue from a whole-mix check.
    let (mix, mut out) = stereo();
    let _players = [
        global(&mix, &left),
        global(&mix, &right),
        global(&mix, &wav(WINDOW * 2, |_| [0.5, 0.5])),
    ];
    let masked = read(&mut out, 2 * WINDOW);
    assert!(fold_db(&masked[WINDOW..]).unwrap() > -12.);
    for &[l, r] in &masked[WINDOW..] {
        assert!(((l + r) * 0.5 - 0.5).abs() < 1e-6);
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
#[test]
fn pilot_direct_matches_rodio_spatial_dry_in_both_ears() {
    use super::propagation::{Cue, Plan};
    let clip = wav(256, |i| [0.5 - (i as f32 / 512.)]);
    for point in [
        Vec3::X,
        Vec3::NEG_X * 2.,
        Vec3::new(-0.8, 0.1, 1.9),
        Vec3::NEG_Z * 15.,
    ] {
        let (mix, mut direct) = stereo();
        let ears = SpatialListener::default();
        let player = SpatialPlayer::connect_new(
            &mix,
            point.to_array(),
            ears.left_ear_offset.to_array(),
            ears.right_ear_offset.to_array(),
        );
        let gain = distance_gain(point.length(), true);
        player.set_volume(gain);
        player.append(clip.decoder());
        let mut plan = Plan::default();
        plan.paths[0] = super::physical::dry(1, point, Vec3::X, gain);
        let (cue, _control) = Cue::prepare(&clip.source, false, plan).unwrap();
        let (mix, mut tested) = stereo();
        let pilot = Player::connect_new(&mix);
        pilot.append(cue.decoder());
        for (legacy, actual) in read(&mut direct, 256)
            .into_iter()
            .zip(read(&mut tested, 256))
        {
            assert!(
                (legacy[0] - actual[0]).abs() < 1e-6 && (legacy[1] - actual[1]).abs() < 1e-6,
                "{point:?}: {legacy:?} vs {actual:?}"
            );
        }
    }
}
