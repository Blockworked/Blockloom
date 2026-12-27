use super::{
    host::{Fixture, Gesture, Host},
    meter::{CALIBRATE, Meter, Port},
};
use std::{sync::Arc, time::Duration};

fn update(host: &mut Host, ms: u64, gesture: Gesture) {
    host.update(Duration::from_millis(ms), gesture, |_| {
        panic!("capture without player permission");
    });
}

fn allow(host: &mut Host, ms: u64) -> Arc<Port> {
    update(host, ms, Gesture::Request);
    let mut stream = None;
    host.update(Duration::from_millis(ms + 1), Gesture::Allow, |port| {
        stream = Some(port);
        true
    });
    stream.unwrap()
}

#[test]
fn only_an_explicit_unexpired_gesture_can_start_capture() {
    let mut host = Host::default();
    for gesture in [Gesture::None, Gesture::Stop, Gesture::Leave] {
        update(&mut host, 0, Gesture::Request);
        assert!(host.asking());
        update(&mut host, 10, gesture);
        update(&mut host, 10_000, Gesture::Allow);
        assert!(!host.active() && !host.asking() && host.reading.is_none());
        assert!(host.blow(true));
    }
    update(&mut host, 20_000, Gesture::Request);
    host.update(Duration::from_secs(21), Gesture::Allow, |_| false);
    assert!(host.unavailable && !host.active());
    assert!(host.blow(true) && !host.blow(false));
    update(&mut host, 21_001, Gesture::Allow);
    let port = allow(&mut host, 22_000);
    assert!(host.active() && host.reading.is_none());
    update(&mut host, 22_100, Gesture::Allow);
    update(&mut host, 27_001, Gesture::None);
    assert!(host.unavailable && !host.active() && port.closed());
}

#[test]
fn one_release_on_stop_focus_loss_failure_or_silence_timeout() {
    for cause in [Gesture::Stop, Gesture::Leave, Gesture::None, Gesture::Allow] {
        let mut host = Host::default();
        let old = allow(&mut host, 0);
        let mut fixture = Fixture::new(old.clone());
        fixture.tick(true);
        fixture.tick(true);
        update(&mut host, 41, Gesture::None);
        assert!(host.blow(false));
        if matches!(cause, Gesture::None) {
            old.close();
            assert!(!host.blow(false));
        }
        let start = if matches!(cause, Gesture::Allow) {
            341
        } else {
            42
        };
        let mut tape = Vec::new();
        for ms in start..(start + 9) {
            update(&mut host, ms, cause);
            fixture.tick(true);
            tape.push(host.blow(false));
            assert!(host.blow(true));
        }
        assert_eq!(tape, [false; 9]);
        assert!(old.closed() && !host.active() && host.reading.is_none());
        let fresh = allow(&mut host, 350);
        fixture.tick(true);
        update(&mut host, 400, Gesture::None);
        assert!(!host.blow(false) && host.reading.is_none());
        drop(host);
        assert!(fresh.closed());
    }
}

#[test]
fn window_edges_match_across_rates_channels_and_callback_splits() {
    for rate in [8_000u32, 22_050, 44_100, 48_000, 48_001, 96_000, 192_000] {
        for channels in [1, 2, 6] {
            let mut meter = Meter::new(rate, channels).unwrap();
            let port = Port::default();
            let mut offset = 0;
            for window in 1..=50 {
                let end = (window * rate).div_ceil(50);
                let loud = (2..=4).contains(&window);
                let mut samples = Vec::new();
                while offset < end {
                    let sine =
                        (std::f64::consts::TAU * 1_000.0 * offset as f64 / rate as f64).sin();
                    let sample = if loud { (sine * 16_384.0) as i16 } else { 0 };
                    samples.extend(std::iter::repeat_n(sample, channels as usize));
                    offset += 1;
                }
                for chunk in samples.chunks((window as usize * 17 + 1) * channels as usize) {
                    meter.feed(chunk, &port, |v| f32::from(v) / 32768.);
                }
                let (serial, reading) = port.read().unwrap();
                assert_eq!(serial, window);
                assert_eq!(reading.held, (3..9).contains(&window));
                assert!(if loud {
                    (34..=36).contains(&reading.level)
                } else {
                    reading.level == 0
                });
            }
        }
    }
}

#[test]
fn late_reader_gets_only_the_latest_feature_and_bad_buffers_fail_closed() {
    let mut meter = Meter::new(48_000, 2).unwrap();
    let port = Port::default();
    let mut samples = [0.0f32; 960 * 2 * 9];
    samples[..960 * 2 * 4].fill(0.5);
    meter.feed(&samples, &port, |v| v);
    let (serial, last) = port.read().unwrap();
    assert_eq!((serial, last.level, last.held), (9, 0, false));
    assert!(Meter::new(0, 1).is_none() && Meter::new(44_100, 0).is_none());
    for invalid in [&[0.0][..], &[f32::NAN, 1.0], &[0.0; 24_002]] {
        let port = Port::default();
        meter.feed(invalid, &port, |v| v);
        assert!(port.closed() && port.read().is_none());
    }
}

#[test]
fn calibrating_suppresses_hold_and_noisy_room_requires_manual_intervention() {
    let mut meter = Meter::new(8_000, 1).unwrap();
    let port = Port::default();
    let mut window = |value| {
        meter.feed(&[value; 160], &port, |v| v);
        port.read().unwrap().1
    };
    assert_eq!(window(-9.0).level, 100);
    assert!(window(0.25).held);
    for _ in 0..5 {
        assert!(window(0.08).held);
    }
    port.adjust(CALIBRATE);
    for _ in 0..49 {
        let reading = window(0.125);
        assert!(!reading.held && reading.calibrating);
    }
    assert_eq!(window(0.125).threshold, 25);
    assert!(!window(0.20).held && !window(0.20).held);
    port.adjust(CALIBRATE);
    for _ in 0..52 {
        assert!(!window(0.9).held);
    }
    assert!(window(0.9).noisy);
    port.adjust(40);
    assert!(!window(0.5).held && window(0.5).held);
}

#[test]
fn all_inputs_advance_the_same_gate_once_per_tick_then_close() {
    let mut mic = Host::default();
    let port = allow(&mut mic, 0);
    let mut stream = Fixture::new(port.clone());
    let mut button = Host::default();
    let mut toggle = Host::default();
    let mut both = Host::default();
    for tick in 1..=101 {
        stream.tick(true);
        update(&mut mic, tick * 20, Gesture::None);
        let action = tick >= 2;
        toggle.toggle = action;
        both.toggle = action;
        mic.tick(false);
        button.tick(action);
        toggle.tick(false);
        both.tick(action);
        assert_eq!(mic.turns, button.turns);
        assert_eq!(mic.turns, toggle.turns);
        assert_eq!(mic.turns, both.turns);
    }
    assert_eq!(mic.turns, 100);
    assert!(port.closed() && !mic.active() && !mic.blow(false));
}

#[test]
#[ignore = "Measure the synthetic control path in an optimized build"]
fn measure_control_path() {
    use std::{hint::black_box, time::Instant};
    let mut host = Host::default();
    let port = allow(&mut host, 0);
    let mut meter = Meter::new(48_000, 2).unwrap();
    let mut callback = Vec::new();
    let mut control = Vec::new();
    for window in 1..=10_000 {
        let samples = [if window % 20 < 10 { 0.5 } else { 0.0 }; 1920];
        let started = Instant::now();
        meter.feed(black_box(&samples), &port, |v| v);
        callback.push(started.elapsed());
        let started = Instant::now();
        update(&mut host, window * 20, Gesture::None);
        host.tick(false);
        black_box(host.turns);
        control.push(started.elapsed());
        host.turns = 0;
    }
    assert!(host.active());
    callback.sort_unstable();
    control.sort_unstable();
    eprintln!(
        "48 kHz stereo, 960 frames, 10,000 windows, p95 callback {:?}, p95 host {:?}",
        callback[9499], control[9499]
    );
}
