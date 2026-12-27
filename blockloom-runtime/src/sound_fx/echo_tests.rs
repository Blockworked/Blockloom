use super::*;

fn wav(channels: u16, rate: u32, samples: &[f32]) -> AudioSource {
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

fn response() -> Arc<RawIr> {
    let mut taps = vec![0.0; 400];
    taps[0] = 1.0;
    taps[399] = 0.5;
    let impulse = RawIr::from_wav(&wav(1, 44_100, &taps).bytes).unwrap();
    Arc::new(impulse)
}

fn room(fx: &VoiceFx) {
    fx.set_impulse(Some(&response()));
    fx.set_reverb(1.0, 0.5, 1.0, 0.5, 0.2);
}

fn switch(fx: Arc<VoiceFx>, padding: usize) -> FxSource {
    let mut samples = vec![0.0; 882 + padding];
    samples[881] = 0.75;
    FxSource {
        source: wav(1, 44_100, &samples),
        fx,
        looped: false,
    }
}

#[test]
fn legacy_eof_cuts_short_room_echo_unless_padded() {
    let fx = Arc::new(VoiceFx::default());
    room(&fx);
    let short = switch(fx.clone(), 0).decoder();
    assert_eq!(short.total_duration(), Some(Duration::from_millis(20)));
    let short: Vec<_> = short.collect();
    assert_eq!(short.len(), 882);
    assert_eq!(short[881], 0.75);
    let padded: Vec<_> = switch(fx, 1423).decoder().buffered().collect();
    assert_eq!(padded.len(), 2305);
    assert_eq!(short, padded[..882]);
    assert!((padded[1905] - 0.75).abs() < 0.001);
    assert!((padded[2304] - 0.375).abs() < 0.001);
}

fn recorded(budget: &TailBudget) -> Arc<VoiceFx> {
    let fx = Arc::new(VoiceFx::new(Some(budget)));
    room(&fx);
    fx
}

#[test]
fn streaming_stops_at_the_response_and_limits_metadata_before_the_samples() {
    use std::io::Read;

    let mut header = wav(1, 8_000, &[0.25, -0.5]).bytes.to_vec();
    let offset = header
        .windows(4)
        .position(|chunk| chunk == b"data")
        .unwrap()
        + 4;
    let length = 64 * 1024 * 1024u32;
    header[offset..offset + 4].copy_from_slice(&length.to_le_bytes());
    header[4..8].copy_from_slice(&(length + offset as u32 - 4).to_le_bytes());
    let mut stream = header
        .as_slice()
        .chain(std::io::repeat(0))
        .take(2 * MAX_IR_BYTES);
    let ir = RawIr::from_reader(&mut stream).unwrap();
    assert_eq!(ir.channels[0].len(), 16_000);
    assert_eq!(&ir.channels[0][..2], &[0.25, -0.5]);
    assert!(2 * MAX_IR_BYTES - stream.limit() < 80 * 1024);

    let mut metadata = b"RIFF\0\0\0\0WAVEJUNK".to_vec();
    metadata.extend(length.to_le_bytes());
    let mut stream = metadata
        .as_slice()
        .chain(std::io::repeat(0))
        .take(2 * MAX_IR_BYTES);
    assert!(RawIr::from_reader(&mut stream).is_err());
    assert_eq!(stream.limit(), MAX_IR_BYTES);
}

#[test]
fn the_room_matches_padding_through_buffering_and_the_rodio_player() {
    let budget = TailBudget::default();
    let fx = recorded(&budget);
    let legacy = Arc::new(VoiceFx::default());
    room(&legacy);
    let padded: Vec<_> = switch(legacy, 1423).decoder().collect();
    let source = switch(fx.clone(), 0);
    let decoder = source.decoder();
    assert_eq!(decoder.convolvers.len(), 1);
    assert!(decoder.chans.is_empty());
    assert_eq!(decoder.total_duration(), None);
    assert_eq!(decoder.size_hint().1, None);
    assert_eq!(decoder.buffered().collect::<Vec<_>>(), padded);

    let (player, mut output) = rodio::Player::new();
    player.append(source.decoder());
    assert_eq!(output.by_ref().take(882).collect::<Vec<_>>(), padded[..882]);
    assert!(!player.empty());
    assert_eq!(output.next(), Some(padded[882]));
    assert!(fx.draining());
    assert_eq!(
        output.by_ref().take(1422).collect::<Vec<_>>(),
        padded[883..]
    );
    assert!(!fx.draining());
    assert_eq!(output.next(), Some(0.0));
    assert!(player.empty());
    assert_eq!(budget.0.load(Ordering::Relaxed), 0);
}

#[test]
fn mono_and_stereo_drains_match_direct_convolution_across_fft_boundaries() {
    let budget = TailBudget::default();
    for channels in [1, 2] {
        for frames in [1, 882, PART - 1, PART, PART + 1, 2 * PART] {
            for len in [1, 400, PART - 1, PART, PART + 1, 2 * PART + 5] {
                let mut input = vec![0.0; frames * channels];
                let mut taps = vec![vec![0.0; len]; channels];
                let mut expected = vec![0.0; (frames + PART + len - 1) * channels];
                for (ch, taps) in taps.iter_mut().enumerate() {
                    // Distinct input and impulse signs expose channel cross-talk.
                    let gain = if ch == 0 { 0.5 } else { -0.25 };
                    taps[0] = gain;
                    taps[len - 1] += 0.125;
                    for at in [0, frames / 2, frames - 1] {
                        let index = at * channels + ch;
                        input[index] += gain;
                        expected[index] += gain;
                        expected[index + PART * channels] += gain * gain;
                        expected[index + (PART + len - 1) * channels] += gain * 0.125;
                    }
                }
                let fx = Arc::new(VoiceFx::new(Some(&budget)));
                fx.set_impulse(Some(&Arc::new(RawIr::new(48_000, taps))));
                fx.set_reverb(1.0, 0.5, 1.0, 0.5, 0.2);
                // The inner buffer reports a zero span as soon as its input ends.
                let inner = wav(channels as u16, 48_000, &input).decoder().buffered();
                let out: Vec<_> = FxDecoder::new(inner, fx).buffered().collect();
                assert_eq!(out.len(), expected.len());
                for (i, (sample, want)) in out.iter().zip(expected).enumerate() {
                    assert!(
                        (sample - want).abs() < 0.001,
                        "{channels} channels, {frames} frames, {len} taps at {i}: {sample}, expected {want}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_resampled_mono_room_finishes_in_stereo_frames_and_then_stays_exhausted() {
    let fx = Arc::new(VoiceFx::new(Some(&TailBudget::default())));
    fx.set_impulse(Some(&Arc::new(RawIr::new(
        8_000,
        vec![vec![1.0, 0.0, -0.5]],
    ))));
    fx.set_reverb(1.0, 0.5, 1.0, 0.5, 0.2);
    let inner = wav(2, 16_000, &[1.0, -1.0]).decoder().buffered();
    let mut decoder = FxDecoder::new(inner, fx);
    assert_eq!(decoder.by_ref().take(2).collect::<Vec<_>>(), [1.0, -1.0]);
    assert!(!decoder.is_exhausted());
    assert_eq!(decoder.channels().get(), 2);
    assert_eq!(decoder.sample_rate().get(), 16_000);
    assert_eq!(decoder.next(), Some(0.0));
    assert_eq!(decoder.size_hint(), (0, Some((PART + 5) * 2 - 1)));
    assert!(!decoder.is_exhausted());
    let wet: Vec<_> = decoder.by_ref().skip(2 * (PART - 1) - 1).collect();
    assert_eq!(wet.len(), 12);
    for (frame, tap) in wet
        .as_chunks::<2>()
        .0
        .iter()
        .zip([1.0, 0.5, 0.0, -0.25, -0.5, -0.25])
    {
        assert!((frame[0] - tap).abs() < 0.001);
        assert!((frame[1] + tap).abs() < 0.001);
    }
    assert_eq!(decoder.next(), None);
    assert_eq!(decoder.size_hint(), (0, Some(0)));
    assert!(decoder.is_exhausted());
}

#[test]
fn silence_is_only_fed_to_an_established_open_fixed_pitch_room() {
    let budget = TailBudget::default();
    let dry = Arc::new(VoiceFx::new(Some(&budget)));
    assert_eq!(switch(dry.clone(), 0).decoder().count(), 882);
    dry.set_reverb(1.0, 0.5, 1.0, 0.5, 0.2);
    assert_eq!(switch(dry, 0).decoder().count(), 882);
    let filtered = recorded(&budget);
    filtered.set_cutoff(500.0);
    assert_eq!(switch(filtered, 0).decoder().count(), 882);
    let shifted = recorded(&budget);
    shifted.set_pitch(0.125);
    shifted.set_pitch(1.0);
    assert_eq!(switch(shifted, 0).decoder().count(), 882);
    let late = recorded(&budget);
    let mut decoder = switch(late.clone(), 0).decoder();
    assert_eq!(decoder.by_ref().take(882).count(), 882);
    room(&late);
    assert_eq!(decoder.next(), None);
    assert_eq!(decoder.ir_seen, 1);
    assert_eq!(decoder.size_hint(), (0, Some(0)));
}

#[test]
fn opt_in_preserves_loop_restart_and_empty_inputs_end() {
    let budget = TailBudget::default();
    let fx = recorded(&budget);
    let mut src = switch(fx.clone(), 0);
    src.looped = true;
    let mut decoder = src.decoder();
    assert_eq!(decoder.nth(881), Some(0.75));
    assert_eq!(decoder.nth(881), Some(0.75));
    assert!(!fx.draining());
    for looped in [true, false] {
        src.source = wav(1, 44_100, &[]);
        src.looped = looped;
        let mut empty = src.decoder();
        assert!(empty.convolvers.is_empty());
        assert_eq!(empty.next(), None);
        assert!(empty.is_exhausted());
        assert_eq!(empty.next(), None);
    }
}

#[test]
fn a_pitch_or_room_change_ends_the_echo_on_a_whole_frame() {
    let budget = TailBudget::default();
    for change in 0..4 {
        let fx = recorded(&budget);
        let mut decoder = FxDecoder::new(wav(2, 44_100, &[1.0, -1.0]).decoder(), fx.clone());
        assert_eq!(decoder.nth(2), Some(0.0));
        assert!(fx.draining());
        match change {
            0 => fx.set_pitch(0.125),
            1 => fx.set_impulse(None),
            2 => fx.set_cutoff(700.0),
            _ => fx.set_reverb(0.0, 0.5, 1.0, 0.5, 0.2),
        }
        assert_eq!(decoder.next(), Some(0.0));
        assert_eq!(decoder.next(), None);
        assert!(!fx.draining());
        assert_eq!(budget.0.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn tail_slots_are_bounded_and_released_on_stop_or_drop() {
    let budget = TailBudget::default();
    let mut held = Vec::new();
    for _ in 0..TAIL_SLOTS {
        let mut decoder = switch(recorded(&budget), 0).decoder();
        assert_eq!(decoder.nth(882), Some(0.0));
        held.push(decoder);
    }
    assert_eq!(switch(recorded(&budget), 0).decoder().count(), 882);
    assert_eq!(budget.0.load(Ordering::Relaxed), TAIL_SLOTS);
    held.pop();
    let (player, mut output) = rodio::Player::new();
    let fx = recorded(&budget);
    player.append(switch(fx.clone(), 0).decoder());
    assert_eq!(output.nth(882), Some(0.0));
    assert!(fx.draining());
    player.stop();
    // Rodio observes Stop every 5 ms, before the delayed tap.
    assert!(output.by_ref().take(256).all(|sample| sample.abs() < 0.001));
    assert!(player.empty());
    assert!(!fx.draining());
    drop(held);
    assert_eq!(budget.0.load(Ordering::Relaxed), 0);
}

#[test]
fn response_transforms_are_shared_by_rate_and_channel_only_while_in_use() {
    let raw = response();
    let mono = partition(&raw, 0, 44_100.0);
    assert!(Arc::ptr_eq(&mono, &partition(&raw, 1, 44_100.0)));
    let other = partition(&raw, 0, 48_000.0);
    assert_eq!(other.frames, 435);
    assert!(!Arc::ptr_eq(&mono, &other));
    let weak = Arc::downgrade(&other);
    drop(other);
    assert!(weak.upgrade().is_none());

    let stereo = RawIr::new(44_100, vec![vec![1.0], vec![-1.0]]);
    let left = partition(&stereo, 0, 44_100.0);
    let right = partition(&stereo, 1, 44_100.0);
    assert!(!Arc::ptr_eq(&left, &right));
    let _busy = stereo.prepared[0].lock().unwrap();
    let alternate = partition(&stereo, 0, 44_100.0);
    assert!(!Arc::ptr_eq(&left, &alternate));
    assert_eq!(alternate.parts, left.parts);
}

#[test]
fn a_rate_change_bypasses_drain_instead_of_reusing_an_old_room_format() {
    let (queue, output) = rodio::queue::queue(false);
    queue.append(wav(1, 44_100, &[0.5; 64]).decoder());
    queue.append(wav(1, 48_000, &[0.25; 64]).decoder());
    let decoder = FxDecoder::new(output, recorded(&TailBudget::default()));
    assert_eq!(decoder.count(), 128);
}

#[test]
fn the_longest_room_reaches_the_last_tap_and_drops_everything_after_two_seconds() {
    let mut taps = vec![0.0; 16_001];
    taps[15_999] = 0.5;
    taps[16_000] = 1.0;
    let ir = RawIr::from_wav(&wav(1, 8_000, &taps).bytes).unwrap();
    let fx = recorded(&TailBudget::default());
    fx.set_impulse(Some(&Arc::new(ir)));
    let mut decoder = FxDecoder::new(wav(1, 8_000, &[1.0]).decoder(), fx);
    assert_eq!(decoder.next(), Some(1.0));
    let output: Vec<_> = decoder.collect();
    assert_eq!(output.len(), PART + 16_000 - 1);
    assert!((output[output.len() - 1] - 0.5).abs() < 0.001);
    assert!(output[..output.len() - 1].iter().all(|x| x.abs() < 0.001));
}

#[test]
fn high_rate_rooms_and_large_histories_charge_more_than_one_slot() {
    let budget = TailBudget::default();
    let decoder = || {
        let fx = recorded(&budget);
        FxDecoder::new(wav(1, 96_000, &[0.25]).decoder(), fx)
    };
    let mut first = decoder();
    let mut second = decoder();
    assert_eq!(first.nth(1), Some(0.0));
    assert_eq!(second.nth(1), Some(0.0));
    assert_eq!(budget.0.load(Ordering::Relaxed), TAIL_SLOTS);
    assert_eq!(decoder().count(), 1);
    drop((first, second));

    let fx = recorded(&budget);
    fx.set_impulse(Some(&Arc::new(RawIr::new(
        48_000,
        vec![vec![0.002; 96_000]],
    ))));
    let source = wav(2, 48_000, &vec![0.001; 2 * 32 * PART]);
    let mut wide = FxDecoder::new(source.decoder(), fx);
    assert!(wide.nth(2 * 32 * PART).is_some());
    assert_eq!(budget.0.load(Ordering::Relaxed), 2);
    drop(wide);
    assert_eq!(budget.0.load(Ordering::Relaxed), 0);
}

#[test]
#[ignore = "offline mixer timing, run optimized with --nocapture"]
fn recorded_room_cost() {
    use std::time::Instant;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Mode {
        Dry,
        Cut,
        Padded,
        Finish,
    }

    const BATCH: usize = 256;
    for spacing in [0, BATCH] {
        for voices in [1usize, 8, 32, 128] {
            for mode in [Mode::Dry, Mode::Cut, Mode::Padded, Mode::Finish] {
                let mut costs = [Vec::new(), Vec::new(), Vec::new()];
                let count = ((voices - 1) * spacing + 2305).next_multiple_of(BATCH);
                let gain = 1.0 / voices as f32;
                // An independent, always-on reference must survive every burst.
                let mut expected = vec![0.125; count];
                let mut slots = Vec::new();
                for i in 0..voices {
                    let at = i * spacing;
                    expected[at + 881] += gain * 0.75;
                    slots.retain(|&end| end > at + 882);
                    if mode == Mode::Padded || (mode == Mode::Finish && slots.len() < TAIL_SLOTS) {
                        expected[at + 1905] += gain * 0.75;
                        expected[at + 2304] += gain * 0.375;
                        slots.push(at + 2305);
                    }
                }

                for _ in 0..30 {
                    let budget = TailBudget::default();
                    let shared = response();
                    let channels = ChannelCount::new(1).unwrap();
                    let rate = SampleRate::new(44_100).unwrap();
                    let (mixer, mut output) = rodio::mixer::mixer(channels, rate);
                    mixer.add(rodio::buffer::SamplesBuffer::new(
                        channels,
                        rate,
                        vec![0.125; count],
                    ));
                    let mut actual = vec![0.0; count];
                    let mut next = 0;
                    for (batch, chunk) in actual.as_chunks_mut::<BATCH>().0.iter_mut().enumerate() {
                        let starting = next < voices && batch * BATCH == next * spacing;
                        let mut setup = Duration::ZERO;
                        while next < voices && batch * BATCH == next * spacing {
                            let fx =
                                Arc::new(VoiceFx::new((mode == Mode::Finish).then_some(&budget)));
                            if mode != Mode::Dry {
                                fx.set_impulse(Some(&shared));
                                fx.set_reverb(1.0, 0.5, 1.0, 0.5, 0.2);
                            }
                            let pad = if mode == Mode::Padded { 1423 } else { 0 };
                            let source = switch(fx, pad);
                            let start = Instant::now();
                            let decoder = source.decoder();
                            setup += start.elapsed();
                            mixer.add(decoder.amplify(gain));
                            next += 1;
                        }
                        if starting {
                            costs[2].push(setup.as_micros());
                        }
                        let start = Instant::now();
                        for sample in chunk {
                            *sample = output.next().unwrap();
                        }
                        costs[usize::from(starting)].push(start.elapsed().as_micros());
                        assert!(budget.0.load(Ordering::Relaxed) <= TAIL_SLOTS);
                    }
                    assert!(output.next().is_none());
                    assert_eq!(budget.0.load(Ordering::Relaxed), 0);
                    assert!(
                        actual
                            .iter()
                            .zip(&expected)
                            .all(|(x, y)| (x - y).abs() < 0.001)
                    );
                }
                for (kind, mut times) in ["steady", "start", "setup"].into_iter().zip(costs) {
                    times.sort_unstable();
                    let p = |pct: usize| times[(times.len() * pct).div_ceil(100) - 1];
                    println!(
                        "{voices} voices, spacing {spacing}, {mode:?} {kind}, {} batches, p95 {} us, p99 {} us",
                        times.len(),
                        p(95),
                        p(99)
                    );
                }
            }
        }
    }
}
