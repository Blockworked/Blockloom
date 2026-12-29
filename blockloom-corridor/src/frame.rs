//! Which way is right and up at each ring.

use crate::path::Upright;
use glam::DVec3;

/// How near to straight up a level corridor may go: the sine of 5 degrees.
const STEEP: f64 = 0.087;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub forward: DVec3,
    pub right: DVec3,
    pub up: DVec3,
}

impl Frame {
    /// Right along `right` as nearly as `forward` allows.
    fn facing(forward: DVec3, right: DVec3) -> Option<Frame> {
        let right = right - forward * right.dot(forward);
        let long = right.length();
        if long.is_nan() || long < 1e-9 {
            return None;
        }
        let right = right / long;
        Some(Frame {
            forward,
            right,
            up: right.cross(forward),
        })
    }

    /// Leaned to its right by `degrees`.
    pub fn banked(self, degrees: f64) -> Frame {
        if degrees == 0.0 {
            return self;
        }
        let angle = degrees.to_radians();
        let (sin, cos) = (libm::sin(angle), libm::cos(angle));
        Frame {
            forward: self.forward,
            right: self.right * cos - self.up * sin,
            up: self.up * cos + self.right * sin,
        }
    }

    /// Between two frames, for a place between two rings.
    pub fn between(a: &Frame, b: &Frame, t: f64) -> Frame {
        let mix = |p: DVec3, q: DVec3| p * (1.0 - t) + q * t;
        let forward = mix(a.forward, b.forward);
        let forward = forward / forward.length().max(1e-12);
        Frame::facing(forward, mix(a.right, b.right)).unwrap_or(*a)
    }
}

/// A frame that is level from side to side, or none where the way is too
/// near straight up to say.
pub fn level(forward: DVec3) -> Option<Frame> {
    let right = forward.cross(DVec3::Y);
    (right.length() >= STEEP).then(|| Frame::facing(forward, right))?
}

/// The first frame of a carried path. An `up` that runs along the path gives
/// way to a fixed second choice.
fn first(forward: DVec3, up: DVec3) -> Option<Frame> {
    let up = up / up.length().max(1e-12);
    [up, DVec3::Y, DVec3::NEG_Z, DVec3::X]
        .into_iter()
        .map(|up| forward.cross(up))
        .find(|right| right.length() > STEEP)
        .and_then(|right| Frame::facing(forward, right))
}

fn reflect(v: DVec3, across: DVec3) -> DVec3 {
    v - across * (2.0 * v.dot(across) / across.length_squared())
}

/// Carries `frame` from one ring to the next with the least twist: the double
/// reflection of Wang, Juttler, Zheng and Liu (2008).
fn carry(frame: &Frame, step: DVec3, forward: DVec3) -> Option<Frame> {
    if step.length_squared() < 1e-20 {
        return None;
    }
    let right = reflect(frame.right, step);
    let was = reflect(frame.forward, step);
    let turn = forward - was;
    // No turn left over: the first reflection already landed on it.
    let right = if turn.length_squared() < 1e-24 {
        right
    } else {
        reflect(right, turn)
    };
    Frame::facing(forward, right)
}

/// A frame for every ring, before any bank. `Err` is the ring that has none.
pub fn frames(
    places: &[DVec3],
    forwards: &[DVec3],
    upright: Upright,
    up: DVec3,
    closed: bool,
    along: &[f64],
) -> Result<Vec<Frame>, usize> {
    if upright == Upright::Level {
        return forwards
            .iter()
            .enumerate()
            .map(|(i, f)| level(*f).ok_or(i))
            .collect();
    }
    let mut out: Vec<Frame> = Vec::with_capacity(places.len());
    out.push(first(forwards[0], up).ok_or(0usize)?);
    for i in 1..places.len() {
        let next = carry(&out[i - 1], places[i] - places[i - 1], forwards[i]).ok_or(i)?;
        out.push(next);
    }
    if closed {
        // Whatever turn is left over at the join is spread along the way.
        let (a, b) = (out[0], out[out.len() - 1]);
        let left = libm::atan2(b.up.dot(a.right), b.right.dot(a.right));
        let total = along[along.len() - 1];
        for (frame, s) in out.iter_mut().zip(along) {
            *frame = frame.banked((-left * s / total).to_degrees());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A helix has a carried frame that can be written down, and halving the
    /// step has to cut the error about sixteen times.
    #[test]
    fn a_carried_frame_follows_a_helix_to_the_fourth_order() {
        let pitch = 0.4f64;
        let d = pitch.hypot(1.0);
        let place = |t: f64| DVec3::new(t.cos(), t.sin(), pitch * t);
        let way = |t: f64| DVec3::new(-t.sin() / d, t.cos() / d, pitch / d);
        let inward = |t: f64| DVec3::new(-t.cos(), -t.sin(), 0.0);
        let exact = |t: f64| {
            let angle = -pitch * t / d;
            inward(t) * angle.cos() + way(t).cross(inward(t)) * angle.sin()
        };
        let error = |n: usize| {
            let at = |i: usize| 6.0 * i as f64 / n as f64;
            let mut frame = Frame::facing(way(0.0), inward(0.0)).unwrap();
            let mut worst = 0.0f64;
            for i in 1..=n {
                let step = place(at(i)) - place(at(i - 1));
                frame = carry(&frame, step, way(at(i))).unwrap();
                assert!(frame.right.dot(frame.forward).abs() < 1e-12);
                worst = worst.max((frame.right - exact(at(i))).length());
            }
            worst
        };
        let errors = [16, 32, 64, 128].map(error);
        assert!(errors[0] < 1e-5, "{errors:?}");
        for pair in errors.windows(2) {
            assert!(pair[0] / pair[1] > 12.0, "{errors:?}");
        }
    }

    #[test]
    fn going_over_the_top_never_flips_a_carried_frame() {
        let places: Vec<DVec3> = (0..=64)
            .map(|i| {
                let a = i as f64 / 64.0 * std::f64::consts::PI;
                DVec3::new(0.0, a.sin(), a.cos())
            })
            .collect();
        let forwards: Vec<DVec3> = (0..=64)
            .map(|i| {
                let a = i as f64 / 64.0 * std::f64::consts::PI;
                DVec3::new(0.0, a.cos(), -a.sin())
            })
            .collect();
        let along: Vec<f64> = (0..=64).map(f64::from).collect();
        let up = DVec3::Y;
        let made = frames(&places, &forwards, Upright::Carried, up, false, &along).unwrap();
        // It starts straight up, where the given up can't be used.
        assert!(made.iter().all(|f| f.right.dot(made[0].right) > 0.999_999));
        assert_eq!(
            frames(&places, &forwards, Upright::Level, up, false, &along),
            Err(0)
        );
    }
}
