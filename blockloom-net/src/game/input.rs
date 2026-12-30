//! Per-connection, per-scene input for the stock LAN host.

use super::{ActionInput, INPUT_JITTER, INPUT_WINDOW, InputSample};
use std::collections::BTreeMap;

/// Empty host steps before held controls, view and headset expire.
const HOLD_STEPS: u8 = 30;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputContinuity {
    /// Normal input sampling, including short gaps.
    Live,
    /// Awaiting a new baseline after a prolonged gap.
    Expired,
    /// Controls held at the new baseline must return to neutral.
    Rearming,
}

#[derive(Default)]
pub(super) struct SeatInput {
    pending: BTreeMap<u64, InputSample>,
    pub(super) applied: u64,
    pub(super) current: InputSample,
    empty_steps: u8,
    blocked: Vec<String>,
}

impl SeatInput {
    pub(super) fn continuity(&self) -> InputContinuity {
        if self.empty_steps == HOLD_STEPS {
            InputContinuity::Expired
        } else if !self.blocked.is_empty() {
            InputContinuity::Rearming
        } else {
            InputContinuity::Live
        }
    }

    /// Frames arrive newest first. The first copy of each tick wins.
    pub(super) fn receive(&mut self, ticks: Vec<(u64, InputSample)>) {
        let Some(&(newest, _)) = ticks.first() else {
            return;
        };
        if self.continuity() == InputContinuity::Expired {
            // A sender may have crossed the entire window. Take one current
            // level, never replay old edges from the recovery frame.
            let last = self
                .pending
                .last_key_value()
                .map_or(self.applied, |(&t, _)| t);
            if newest > last {
                self.pending.clear();
                self.pending.extend(ticks.into_iter().take(1));
            }
            return;
        }
        // Before the seat's first step ignore all history before admission.
        let base = if self.applied == 0 {
            self.pending.first_key_value().map_or(newest, |(&t, _)| t) - 1
        } else {
            self.applied
        };
        for (tick, sample) in ticks {
            if tick > base && tick <= base + INPUT_WINDOW {
                self.pending.entry(tick).or_insert(sample);
            }
        }
    }

    pub(super) fn step(&mut self) -> Vec<InputSample> {
        if self.pending.is_empty() {
            if self.applied != 0 && self.empty_steps < HOLD_STEPS {
                self.empty_steps += 1;
                if self.empty_steps == HOLD_STEPS {
                    self.current = InputSample::default();
                    self.blocked.clear();
                }
            }
            return Vec::new();
        }
        let mut out = Vec::new();
        while let Some((tick, mut sample)) = self.pending.pop_first() {
            if self.continuity() == InputContinuity::Expired {
                self.blocked.extend(
                    sample
                        .actions
                        .iter()
                        .filter(|(_, a)| a.held)
                        .map(|(name, _)| name.clone()),
                );
            }
            self.empty_steps = 0;
            // Runtime action lookup ignores ASCII case. An absent action is up.
            self.blocked.retain(|blocked| {
                let mut down = false;
                for (name, action) in &mut sample.actions {
                    if action.held && blocked.eq_ignore_ascii_case(name) {
                        *action = ActionInput::default();
                        down = true;
                    }
                }
                down
            });
            if sample.headset.is_empty() {
                sample.headset = std::mem::take(&mut self.current.headset);
            }
            self.applied = tick;
            self.current = sample.clone();
            out.push(sample);
            if out.len() == 2 || self.pending.len() <= INPUT_JITTER {
                break;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{INPUT_HISTORY, Reader, input_body, read_input};

    fn actions(jump: bool, use_item: bool) -> InputSample {
        InputSample {
            actions: [("Jump", jump), ("Use", use_item)]
                .into_iter()
                .map(|(name, held)| {
                    (
                        name.into(),
                        ActionInput {
                            held,
                            ..Default::default()
                        },
                    )
                })
                .collect(),
            ..Default::default()
        }
    }

    fn frame(tick: u64, input: impl Fn(u64) -> InputSample) -> Vec<(u64, InputSample)> {
        let first = tick.saturating_sub(INPUT_HISTORY as u64 - 1).max(1);
        let history: Vec<_> = (first..=tick).map(|t| (t, input(t))).collect();
        let body = input_body(3, tick, &history).unwrap();
        read_input(&mut Reader(&body[1..]), 3).unwrap()
    }

    #[test]
    fn first_admission_does_not_ack_input_before_a_step() {
        let mut seat = SeatInput::default();
        seat.receive(frame(30, |_| actions(true, false)));
        seat.receive(frame(31, |_| actions(false, true)));
        assert_eq!(seat.applied, 0);
        assert_eq!(seat.step(), [actions(true, false)]);
        assert_eq!(seat.applied, 30);
        assert_eq!(seat.step(), [actions(false, true)]);
        assert_eq!(seat.applied, 31);
    }

    #[test]
    fn the_live_window_stays_bounded_and_first_copies_win() {
        let mut seat = SeatInput::default();
        seat.receive(frame(1, |_| InputSample::default()));
        seat.step();
        for t in (2..=145).rev() {
            seat.receive(frame(t, |_| actions(false, true)));
            seat.receive(frame(t, |_| actions(true, false)));
        }
        assert_eq!(seat.pending.len() as u64, INPUT_WINDOW);
        assert_eq!(
            seat.pending.last_key_value().unwrap().0,
            &(1 + INPUT_WINDOW)
        );
        while !seat.pending.is_empty() {
            let before = seat.applied;
            let expected = if seat.pending.len() > INPUT_JITTER + 1 {
                2
            } else {
                1
            };
            assert_eq!(seat.step(), vec![actions(false, true); expected]);
            assert_eq!(seat.applied - before, expected as u64);
        }
    }

    #[test]
    fn catch_up_keeps_both_samples_despite_equal_final_levels_and_ack() {
        let mut a = SeatInput::default();
        let mut b = SeatInput::default();
        let tape = |t| actions(t == 2, t >= 3);
        for seat in [&mut a, &mut b] {
            seat.receive(frame(1, tape));
            seat.step();
        }
        a.receive(frame(7, tape));
        b.receive(
            frame(7, tape)
                .into_iter()
                .filter(|(t, _)| *t >= 3)
                .collect(),
        );
        assert_eq!(a.step(), [tape(2), tape(3)]);
        assert_eq!(b.step(), [tape(3)]);
        assert_eq!(a.current, b.current);
        assert_eq!((a.applied, b.applied), (3, 3));
    }

    #[test]
    fn repeated_and_out_of_window_packets_cannot_extend_a_hold() {
        let mut seat = SeatInput::default();
        let down = |_| actions(true, false);
        seat.receive(frame(1, down));
        seat.step();
        for n in 1..=HOLD_STEPS {
            seat.receive(frame(1, down));
            seat.receive(frame(129, down));
            assert!(seat.step().is_empty());
            assert_eq!(seat.applied, 1);
            if n < HOLD_STEPS {
                assert_eq!(seat.current, down(1));
            }
        }
        assert_eq!(seat.current, InputSample::default());
        assert_eq!(seat.continuity(), InputContinuity::Expired);
        seat.receive(frame(1, down));
        assert!(seat.step().is_empty());
        seat.receive(frame(129, down));
        seat.receive(frame(131, down));
        seat.receive(frame(131, |_| InputSample::default()));
        seat.receive(frame(130, |_| InputSample::default()));
        assert_eq!(seat.step(), [actions(false, false)]);
        assert_eq!(seat.applied, 131);
        assert_eq!(seat.continuity(), InputContinuity::Rearming);
        seat.receive(frame(132, |_| {
            let mut held = actions(true, true);
            let jump = held.actions.remove("Jump").unwrap();
            held.actions.insert("JUMP".into(), jump);
            held
        }));
        let got = seat.step();
        assert_eq!(got[0].actions["JUMP"], ActionInput::default());
        assert!(got[0].actions["Use"].held);
        seat.receive(frame(133, |_| actions(false, true)));
        assert_eq!(seat.step(), [actions(false, true)]);
        assert_eq!(seat.continuity(), InputContinuity::Live);
    }

    #[test]
    fn all_history_window_boundaries_progress_after_silence() {
        for newest in 115..=135 {
            let window_misses_every_sample = frame(newest, |_| InputSample::default())
                .iter()
                .all(|(tick, _)| *tick > 1 + INPUT_WINDOW);
            assert_eq!(window_misses_every_sample, newest >= 129);
            let mut seat = SeatInput::default();
            seat.receive(frame(1, |_| InputSample::default()));
            seat.step();
            for _ in 2..newest {
                assert!(seat.step().is_empty());
            }
            for t in newest..newest + 500 {
                seat.receive(frame(t, |n| actions(n < newest || n == newest + 1, false)));
                assert_eq!(seat.step(), [actions(t == newest + 1, false)]);
                assert_eq!(seat.applied, t);
            }
        }
    }

    #[test]
    fn redundant_history_still_has_a_finite_tap_window() {
        let mut missed = 0;
        for loss in 0..1024 {
            let mut seat = SeatInput::default();
            let mut seen = 0;
            for t in 1..=21 {
                if !(3..=12).contains(&t) || loss & (1 << (t - 3)) == 0 {
                    seat.receive(frame(t, |n| actions(n == 3, false)));
                }
                seen += seat
                    .step()
                    .iter()
                    .filter(|s| s.actions["Jump"].held)
                    .count();
            }
            assert!(seen <= 1);
            missed += usize::from(seen == 0);
        }
        assert_eq!(missed, 4);
    }
}
