//! Guest playback in host ticks. Only the reliable stream owns the roster.

use bevy::prelude::*;
use blockloom_net::game::{PoseBatch, Snapshot};
use std::collections::{HashMap, VecDeque};

const DELAY: f64 = 3.;
const AHEAD: f64 = 6.;
const HISTORY: usize = 12;

#[derive(Clone, Copy)]
struct Sample {
    tick: u64,
    pose: Transform,
    linear: Vec3,
    angular: Vec3,
}

pub(super) fn transform(p: &[f32; 16]) -> Transform {
    let rotation = Quat::from_xyzw(p[3], p[4], p[5], p[6]);
    Transform {
        translation: Vec3::new(p[0], p[1], p[2]),
        rotation: if rotation.length_squared().is_normal() {
            rotation.normalize()
        } else {
            Quat::IDENTITY
        },
        scale: Vec3::new(p[7], p[8], p[9]),
    }
}

impl Sample {
    fn between(self, next: Self, tick: f64, dt: f32) -> Transform {
        let span = (next.tick - self.tick) as f32;
        let t = (tick - self.tick as f64) as f32 / span;
        let a = self.pose;
        let b = next.pose;
        if a == b && self.linear == Vec3::ZERO && next.linear == Vec3::ZERO {
            return a;
        }
        // Cubic Hermite tangents are displacements over the whole interval.
        let tangent = (self.linear * (1. - t) - next.linear * t) * (dt * span);
        Transform {
            translation: a.translation
                + (b.translation - a.translation) * (t * t * (3. - 2. * t))
                + tangent * (t * (1. - t)),
            rotation: a.rotation.slerp(b.rotation, t),
            scale: a.scale.lerp(b.scale, t),
        }
    }

    fn ahead(self, tick: f64, dt: f32) -> Transform {
        let seconds = (tick - self.tick as f64).min(AHEAD) as f32 * dt;
        Transform {
            translation: self.pose.translation + self.linear * seconds,
            rotation: Quat::from_scaled_axis(self.angular * seconds) * self.pose.rotation,
            ..self.pose
        }
    }
}

#[derive(Default)]
struct Track {
    samples: VecDeque<Sample>,
    reset_tick: u64,
    snapped: bool,
}

impl Track {
    fn push(&mut self, tick: u64, reset_tick: u64, p: &[f32; 16], snap: f32) {
        let pose = transform(p);
        if let Some(last) = self.samples.back() {
            if tick <= last.tick {
                return;
            }
            if self.reset_tick != reset_tick
                || tick - last.tick > HISTORY as u64
                || pose.translation.distance(last.pose.translation) > snap
            {
                self.samples.clear();
            }
        }
        self.snapped |= self.samples.is_empty();
        self.reset_tick = reset_tick;
        if self.samples.len() == HISTORY {
            self.samples.pop_front();
        }
        self.samples.push_back(Sample {
            tick,
            pose,
            linear: Vec3::new(p[10], p[11], p[12]),
            angular: Vec3::new(p[13], p[14], p[15]),
        });
    }

    fn at(&self, tick: f64, dt: f32) -> Option<Transform> {
        let mut right = self.samples.iter().rev();
        let mut b = *right.next()?;
        if tick >= b.tick as f64 {
            return Some(b.ahead(tick, dt));
        }
        for &a in right {
            if tick >= a.tick as f64 {
                return Some(a.between(b, tick, dt));
            }
            b = a;
        }
        Some(b.pose)
    }
}

#[derive(Default)]
pub(super) struct Motion {
    epoch: Option<u64>,
    tracks: HashMap<String, Track>,
    newest: u64,
    pub(super) draw: f64,
    snap: f32,
}

impl Motion {
    pub(super) fn advance(&mut self, state: &Snapshot, changed: bool, batches: &[PoseBatch]) {
        let reset = self.epoch != Some(state.epoch);
        if reset {
            self.tracks.clear();
            self.epoch = Some(state.epoch);
            self.newest = state.tick;
            use blockloom_core::scene::Mode;
            self.snap = crate::lan::snap_distance(if state.dimension == 0 {
                Mode::TwoD
            } else {
                Mode::ThreeD
            });
        }
        for track in self.tracks.values_mut() {
            track.snapped = false;
        }
        let before = self.newest;
        if reset || changed {
            self.tracks.retain(|id, _| state.actors.contains_key(id));
            for actor in state.actors.values() {
                self.tracks.entry(actor.id.clone()).or_default().push(
                    state.tick,
                    actor.reset_tick,
                    &actor.pose,
                    self.snap,
                );
            }
            self.newest = self.newest.max(state.tick);
        }
        for batch in batches {
            if batch.epoch != state.epoch || batch.tick <= state.tick {
                continue;
            }
            for sample in &batch.actors {
                if let Some(track) = self.tracks.get_mut(&sample.id) {
                    track.push(batch.tick, sample.reset_tick, &sample.pose, self.snap);
                    self.newest = self.newest.max(batch.tick);
                }
            }
        }

        // Run through missing packets. Ease clock drift out when samples resume.
        let target = self.newest as f64 - DELAY;
        if reset || target > self.draw + AHEAD {
            self.draw = target;
        } else {
            self.draw += 1.;
            if self.newest > before {
                self.draw += ((target - self.draw) * 0.05).clamp(-0.1, 0.1);
            }
            self.draw = self.draw.min(self.newest as f64 + AHEAD);
        }
    }

    pub(super) fn reset_tick(&self, actor: &str) -> Option<u64> {
        self.tracks.get(actor).map(|track| track.reset_tick)
    }

    pub(super) fn snapped(&self, actor: &str) -> bool {
        self.tracks.get(actor).is_some_and(|t| t.snapped)
    }

    pub(super) fn pose(&self, actor: &str, dt: f32) -> Option<Transform> {
        self.tracks.get(actor)?.at(self.draw, dt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_net::game::ActorState;

    fn pose(x: f32, speed: f32) -> [f32; 16] {
        let mut p = [0.; 16];
        p[0] = x;
        p[6..10].fill(1.);
        p[10] = speed;
        p
    }

    #[test]
    fn tangents_span_missing_ticks_and_extrapolation_stops_at_six() {
        let mut track = Track::default();
        let dt = 1. / 30.;
        track.push(10, 0, &pose(0., 0.), 200.);
        let mut end = pose(16., 240.);
        end[15] = 1.;
        end[7] = 3.;
        end[3..7].copy_from_slice(&Quat::from_rotation_z(1.).to_array());
        track.push(14, 0, &end, 200.);
        let middle = track.at(12., dt).unwrap();
        assert!((middle.translation.x - 4.).abs() < 1e-5);
        assert!(
            middle
                .rotation
                .abs_diff_eq(Quat::from_rotation_z(0.5), 1e-5)
        );
        assert_eq!(middle.scale.x, 2.);
        let late = track.at(20., dt).unwrap();
        assert!((late.translation.x - 64.).abs() < 1e-5);
        assert!(late.rotation.abs_diff_eq(Quat::from_rotation_z(1.2), 1e-5));
        assert_eq!(track.at(200., dt), Some(late));
    }

    #[test]
    fn playback_ignores_old_packets_and_resets_on_teleport_removal_and_epoch() {
        let mut motion = Motion::default();
        let mut state = Snapshot {
            epoch: 1,
            tick: 10,
            ..Default::default()
        };
        let actor = ActorState {
            id: "a".into(),
            template: "a".into(),
            pose: pose(10., 60.),
            reset_tick: 0,
            visible: true,
            appearance: vec![],
        };
        state.actors.insert(actor.id.clone(), actor.clone());
        let batch = |epoch, tick, x| PoseBatch {
            epoch,
            tick,
            actors: vec![blockloom_net::game::PoseSample {
                id: "a".into(),
                reset_tick: 0,
                pose: pose(x, 60.),
            }],
        };
        motion.advance(
            &state,
            true,
            &[batch(1, 14, 14.), batch(1, 12, 900.), batch(2, 80, 0.)],
        );
        let x = |m: &Motion| m.pose("a", 1. / 60.).unwrap().translation.x;
        assert_eq!(x(&motion), 11.);
        for _ in 0..20 {
            motion.advance(&state, false, &[]);
        }
        assert_eq!(x(&motion), 20.);
        motion.advance(&state, false, &[batch(1, 21, 900.)]);
        assert_eq!(x(&motion), 900.);
        state.actors.clear();
        motion.advance(&state, true, &[batch(1, 22, 901.)]);
        assert!(motion.pose("a", 1. / 60.).is_none());
        state.actors.insert(actor.id.clone(), actor);
        motion.advance(&state, true, &[batch(1, 40, 500.)]);
        state.epoch = 2;
        motion.advance(&state, true, &[batch(1, 41, 501.)]);
        assert_eq!(x(&motion), 10.);
        let mut reset = batch(2, 13, 15.);
        reset.actors[0].reset_tick = 12;
        motion.advance(&state, false, &[reset, batch(2, 11, 11.)]);
        assert_eq!(x(&motion), 15.);
        assert!(motion.snapped("a"));
        state.tick = 13;
        state.actors.get_mut("a").unwrap().reset_tick = 12;
        motion.advance(&state, true, &[]);
        assert!(!motion.snapped("a"));
    }
}
