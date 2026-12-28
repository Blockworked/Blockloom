//! Where a bone goes through one clip of a binary glTF, in model space, and
//! when a foot is planted. Read straight from the file so a rig's stance can
//! be measured without a renderer.

use crate::skeleton::Skeleton;
use glam::Vec3;

/// A bone's model-space position, sampled evenly over one clip.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipTrace {
    /// Seconds.
    pub duration: f32,
    /// `samples[i]` is at phase `i / (len - 1)`; the last equals the loop end.
    pub samples: Vec<Vec3>,
}

impl ClipTrace {
    /// The position at `phase`, wrapped into one cycle and interpolated.
    pub fn at(&self, phase: f32) -> Vec3 {
        let n = self.samples.len();
        if n < 2 {
            return self.samples.first().copied().unwrap_or(Vec3::ZERO);
        }
        let at = phase.rem_euclid(1.0) * (n - 1) as f32;
        let i = (at.floor() as usize).min(n - 2);
        self.samples[i].lerp(self.samples[i + 1], at - i as f32)
    }
}

/// A run of phase where a foot is down. Wraps when `start > end`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StanceBand {
    pub start: f32,
    pub end: f32,
}

impl StanceBand {
    pub const ALWAYS: StanceBand = StanceBand {
        start: 0.0,
        end: 1.0,
    };

    pub fn contains(&self, phase: f32) -> bool {
        let p = phase.rem_euclid(1.0);
        if self.length() >= 1.0 {
            true
        } else if self.start <= self.end {
            p >= self.start && p <= self.end
        } else {
            p >= self.start || p <= self.end
        }
    }

    /// Fraction of the cycle it covers.
    pub fn length(&self) -> f32 {
        if self.end - self.start >= 1.0 {
            1.0
        } else {
            (self.end - self.start).rem_euclid(1.0)
        }
    }
}

/// The longest stretch of the cycle where the bone is within `tolerance`
/// of its lowest point along `up`. The whole cycle when it never rises.
pub fn find_stance(trace: &ClipTrace, up: Vec3, tolerance: f32) -> Option<StanceBand> {
    // The last sample repeats the first, so the cycle has `n` distinct ones.
    let n = trace.samples.len().checked_sub(1).filter(|&n| n >= 2)?;
    let height: Vec<f32> = trace.samples[..n].iter().map(|p| p.dot(up)).collect();
    let low = height.iter().copied().fold(f32::INFINITY, f32::min);
    let down: Vec<bool> = height.iter().map(|&h| h <= low + tolerance).collect();
    if down.iter().all(|&d| d) {
        return Some(StanceBand::ALWAYS);
    }
    // Start the scan just after a lifted sample so a wrapping run stays whole.
    let lifted = down.iter().position(|&d| !d)?;
    let (mut best, mut run_start, mut run) = ((0, 0), 0, 0);
    for k in 1..=n {
        let i = (lifted + k) % n;
        if down[i] {
            if run == 0 {
                run_start = i;
            }
            run += 1;
            if run > best.1 {
                best = (run_start, run);
            }
        } else {
            run = 0;
        }
    }
    if best.1 == 0 {
        return None;
    }
    let start = best.0 as f32 / n as f32;
    let end = ((best.0 + best.1 - 1) % n) as f32 / n as f32;
    Some(StanceBand { start, end })
}

/// How fast the planted bone travels across the ground during `band`, in
/// model units a second at 1x playback: the body speed at which this clip
/// would not slide.
pub fn stance_speed(trace: &ClipTrace, band: StanceBand, up: Vec3) -> f32 {
    let length = band.length();
    if length <= 0.0 || length >= 1.0 || trace.duration <= 0.0 {
        return 0.0;
    }
    let flat = |p: Vec3| p - up * p.dot(up);
    let travel = flat(trace.at(band.start + length)) - flat(trace.at(band.start));
    travel.length() / (length * trace.duration)
}

/// The horizontal direction the planted bone moves during `band`. Bodies
/// walk the opposite way.
pub fn stance_direction(trace: &ClipTrace, band: StanceBand, up: Vec3) -> Vec3 {
    let flat = |p: Vec3| p - up * p.dot(up);
    (flat(trace.at(band.start + band.length())) - flat(trace.at(band.start))).normalize_or_zero()
}

/// Samples `bone`'s model-space position through `clip` of a binary glTF,
/// at `samples + 1` even steps.
pub fn trace_bone(glb: &[u8], clip: &str, bone: &str, samples: usize) -> Result<ClipTrace, String> {
    let model = Skeleton::read(glb)?;
    let index = model
        .bones
        .iter()
        .position(|b| b.name == bone)
        .ok_or_else(|| format!("the model has no bone called \"{bone}\": check the bone name"))?;
    let clip =
        model.clips.iter().find(|c| c.name == clip).ok_or_else(|| {
            format!("the model has no clip called \"{clip}\": check the clip name")
        })?;
    if let Some(broken) = &clip.broken {
        return Err(broken.clone());
    }
    let steps = samples.max(1);
    let samples = (0..=steps)
        .map(|k| {
            let time = clip.seconds * k as f32 / steps as f32;
            model
                .world(index, |_| vec![(clip, time, 1.0)])
                .w_axis
                .truncate()
        })
        .collect();
    Ok(ClipTrace {
        duration: clip.seconds,
        samples,
    })
}
