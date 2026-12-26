//! Local input. Only a quantized reading and a held bit leave the callback.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};

pub const WINDOWS_PER_SECOND: u32 = 50;
pub const CALIBRATE: u8 = u8::MAX;
const DEFAULT_THRESHOLD: u8 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub level: u8,
    pub threshold: u8,
    pub held: bool,
    pub calibrating: bool,
    pub noisy: bool,
}

/// Every activation owns a fresh port. A late callback can only touch its old one.
#[derive(Default)]
pub struct Port {
    closed: AtomicBool,
    foreground: AtomicBool,
    request: AtomicU8,
    latest: AtomicU64,
}

impl Port {
    pub fn close(&self) {
        self.closed.store(true, Relaxed);
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Relaxed)
    }

    pub fn keep_alive(&self) {
        self.foreground.store(true, Relaxed);
    }

    pub fn check_foreground(&self) -> bool {
        self.foreground.swap(false, Relaxed)
    }

    pub fn adjust(&self, request: u8) {
        self.request.store(request, Relaxed);
    }

    pub fn read(&self) -> Option<(u32, Reading)> {
        let latest = self.latest.load(Relaxed);
        (latest != 0 && !self.closed()).then_some((
            (latest >> 32) as u32,
            Reading {
                level: latest as u8,
                threshold: (latest >> 8) as u8,
                held: latest & (1 << 16) != 0,
                calibrating: latest & (1 << 17) != 0,
                noisy: latest & (1 << 18) != 0,
            },
        ))
    }
}

pub struct Meter {
    rate: u32,
    channels: usize,
    phase: u32,
    energy: f64,
    frames: u32,
    serial: u32,
    threshold: u8,
    held: bool,
    streak: u8,
    calibration: u32,
    ambient: f32,
    noisy: bool,
}

impl Meter {
    pub fn new(rate: u32, channels: u16) -> Option<Self> {
        if !(8_000..=192_000).contains(&rate) || !(1..=8).contains(&channels) {
            return None;
        }
        Some(Self {
            rate,
            channels: channels as usize,
            phase: 0,
            energy: 0.0,
            frames: 0,
            serial: 0,
            threshold: DEFAULT_THRESHOLD,
            held: false,
            streak: 0,
            calibration: 0,
            ambient: 0.0,
            noisy: false,
        })
    }

    /// Even a stalled device gets at most a quarter second of work per call.
    pub fn feed<T: Copy>(&mut self, input: &[T], port: &Port, convert: impl Fn(T) -> f32) {
        if port.closed() {
            return;
        }
        if !input.len().is_multiple_of(self.channels)
            || input.len() / self.channels > self.rate as usize / 4
        {
            port.close();
            return;
        }
        for frame in input.chunks_exact(self.channels) {
            let mut sum = 0.0;
            for sample in frame {
                let sample = convert(*sample);
                if !sample.is_finite() {
                    port.close();
                    return;
                }
                sum += sample.clamp(-1.0, 1.0);
            }
            let mono = f64::from(sum) / self.channels as f64;
            self.energy += mono * mono;
            self.frames += 1;
            self.phase += WINDOWS_PER_SECOND;
            if self.phase >= self.rate {
                if port.closed() {
                    return;
                }
                self.phase -= self.rate;
                self.publish((self.energy / f64::from(self.frames)).sqrt() as f32, port);
                self.energy = 0.0;
                self.frames = 0;
            }
        }
    }

    fn publish(&mut self, rms: f32, port: &Port) {
        let request = port.request.swap(0, Relaxed);
        if request != 0 {
            self.held = false;
            self.streak = 0;
            self.noisy = false;
            self.ambient = 0.0;
            if request == CALIBRATE {
                self.calibration = WINDOWS_PER_SECOND;
            } else {
                self.calibration = 0;
                self.threshold = request.clamp(2, 80);
            }
        }
        if self.calibration > 0 {
            self.ambient = self.ambient.max(rms);
            self.calibration -= 1;
            if self.calibration == 0 {
                self.noisy = self.ambient > 0.4;
                if !self.noisy {
                    self.threshold = ((self.ambient * 200.0).ceil() as u8).max(2);
                }
            }
        } else if !self.noisy {
            let threshold = f32::from(self.threshold) / 100.0;
            let crossing = if self.held {
                rms < threshold * 0.63
            } else {
                rms > threshold
            };
            self.streak = if crossing { self.streak + 1 } else { 0 };
            let count = if self.held { 5 } else { 2 };
            if self.streak == count {
                self.held = !self.held;
                self.streak = 0;
            }
        }

        // Publish one whole window. Slow readers never drain old measurements.
        self.serial = self.serial.wrapping_add(1);
        let packed = ((rms * 100.0).round() as u64)
            | (u64::from(self.threshold) << 8)
            | (u64::from(self.held) << 16)
            | (u64::from(self.calibration > 0) << 17)
            | (u64::from(self.noisy) << 18)
            | (u64::from(self.serial) << 32);
        port.latest.store(packed, Relaxed);
    }
}
