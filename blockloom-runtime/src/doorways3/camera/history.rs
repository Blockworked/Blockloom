//! Sample accepted camera and body changes at the same fraction of the fixed tick.
use super::*;
use crate::server::transform_wire;
use blockloom_core::physics::Interpolation;

/// Seconds accepted by the solver at the two pose endpoints.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PortalInterval {
    pub(crate) start: f64,
    pub(crate) end: f64,
}

impl Doorways3 {
    pub(crate) fn presentation_interval(&self, paused: bool) -> Option<PortalInterval> {
        self.pair()?.motion?;
        Some(PortalInterval {
            start: if paused {
                self.elapsed
            } else {
                self.previous_elapsed
            },
            end: self.elapsed,
        })
    }
}

impl PortalInterval {
    pub(crate) fn hold(self) -> Self {
        Self {
            start: self.end,
            ..self
        }
    }

    pub(crate) fn follows(self, prior: Option<Self>) -> bool {
        prior.is_some_and(|p| p.end == self.start) && self.start < self.end
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
struct Sample(f32, #[serde(with = "transform_wire")] Transform);

/// The drawing world's subset of an accepted crossing. It never changes physics.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct CrossingPose {
    tick: u64,
    pub(crate) ordinal: usize,
    revision: u64,
    from_b: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    paused: bool,
    fraction: f32,
    map: Frame3,
    #[serde(with = "transform_wire")]
    start: Transform,
    #[serde(with = "transform_wire")]
    before: Transform,
    #[serde(with = "transform_wire")]
    after: Transform,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    samples: Vec<Sample>,
}

impl CrossingPose {
    pub(crate) fn new(
        start: Transform,
        event: &CrossingReceipt,
        samples: &[(f32, Transform)],
        paused: bool,
    ) -> Self {
        Self {
            tick: event.tick,
            ordinal: event.ordinal,
            revision: event.revision,
            from_b: event.side == Side::B,
            paused,
            fraction: event.fraction,
            map: event.map,
            start,
            before: event.before,
            after: event.after,
            samples: samples
                .iter()
                .take(timeline::MAX_INTERVALS)
                .map(|&(t, pose)| Sample(t, pose))
                .collect(),
        }
    }

    fn sample(&self, end: Transform, alpha: f32) -> Transform {
        let (mut left, mut right) = if alpha < self.fraction {
            (Sample(0., self.start), Sample(self.fraction, self.before))
        } else if self.fraction < 1. {
            (Sample(self.fraction, self.after), Sample(1., end))
        } else {
            return self.after;
        };
        // Bracket the display time within one room, keeping accepted bends and stops.
        let i = self.samples.partition_point(|sample| sample.0 <= alpha);
        if i > 0 && self.samples[i - 1].0 > left.0 {
            left = self.samples[i - 1];
        }
        if let Some(&next) = self.samples.get(i)
            && next.0 < right.0
        {
            right = next;
        }
        if alpha <= left.0 {
            return left.1;
        }
        if alpha >= right.0 {
            return right.1;
        }
        let t = (alpha - left.0) / (right.0 - left.0);
        crate::world::blend_pose(Interpolation::Interpolate, &left.1, &right.1, t)
    }
}

struct Event {
    pose: CrossingPose,
    shown: bool,
    snap: bool,
}

#[derive(Default)]
pub(crate) struct History {
    interval: Option<PortalInterval>,
    pub(super) display_time: f64,
    current: EntityHashMap<Event>,
    pending: EntityHashMap<Frame3>,
    turns: EntityHashMap<Frame3>,
}

// Compose in traversal order if several ticks elapsed without a redraw.
fn append(turns: &mut EntityHashMap<Frame3>, entity: Entity, next: Frame3) {
    turns
        .entry(entity)
        .and_modify(|map| {
            *map = Frame3 {
                translation: next.point(map.translation),
                rotation: next.rotation * map.rotation,
            };
        })
        .or_insert(next);
}

impl History {
    pub(crate) fn held(&self) -> bool {
        self.interval.is_some_and(|i| i.start >= i.end)
    }

    // All poses and both apertures must share the same instant on moving links.
    pub(crate) fn sample_clock(&mut self, alpha: f32, frozen: bool) -> Option<Interpolation> {
        self.display_time = 0.;
        let interval = self.interval.as_mut()?;
        if frozen || !(0.0..=1.0).contains(&alpha) {
            *interval = interval.hold();
        }
        if interval.start >= interval.end {
            self.display_time = interval.end;
            return Some(Interpolation::None);
        }
        self.display_time = interval.start + (interval.end - interval.start) * f64::from(alpha);
        Some(Interpolation::Interpolate)
    }

    fn advance(&mut self) {
        for (entity, event) in self.current.drain() {
            if !event.shown {
                append(&mut self.pending, entity, event.pose.map);
            }
        }
    }

    fn record(&mut self, entity: Entity, pose: CrossingPose, snap: bool) {
        let snap = snap || pose.paused;
        if snap {
            append(&mut self.pending, entity, pose.map);
        }
        self.current.insert(
            entity,
            Event {
                pose,
                shown: snap,
                snap,
            },
        );
    }

    pub(crate) fn begin_frame(&mut self) -> bool {
        self.turns.clear();
        std::mem::swap(&mut self.turns, &mut self.pending);
        !self.current.is_empty()
    }

    pub(crate) fn sample(
        &mut self,
        entity: Entity,
        mode: Interpolation,
        end: Transform,
        alpha: f32,
    ) -> Option<Transform> {
        let event = self.current.get_mut(&entity)?;
        // Extrapolation cannot predict a further change of chart.
        event.snap |= mode != Interpolation::Interpolate;
        if !event.shown && (event.snap || alpha >= event.pose.fraction) {
            append(&mut self.turns, entity, event.pose.map);
            event.shown = true;
        }
        Some(if event.snap {
            end
        } else {
            event.pose.sample(end, alpha)
        })
    }

    pub(crate) fn pending_turn(&self, entity: Entity) -> Option<Frame3> {
        self.current
            .get(&entity)
            .filter(|event| !event.shown)
            .map(|event| event.pose.map)
    }

    pub(super) fn turn(&self, entity: Entity) -> Option<Frame3> {
        self.turns.get(&entity).copied()
    }
}

pub(super) fn capture(
    mut views: ResMut<RoomViews>,
    engine: NonSend<Engine>,
    doors: Option<Res<Doorways3>>,
    following: Option<ResMut<crate::server::Following>>,
    previous: Query<&PrevPose>,
) {
    let history = &mut views.history;
    if !engine.running || engine.rebuild {
        *history = default();
        return;
    }
    history.advance();
    history.interval = if engine.authority {
        doors
            .as_deref()
            .and_then(|d| d.presentation_interval(engine.paused))
    } else {
        following.as_deref().and_then(|f| f.portal_interval)
    };
    if engine.authority {
        if let Some(doors) = doors {
            for (&entity, receipt) in &doors.receipts {
                if let Ok(start) = previous.get(entity) {
                    let samples = doors.samples.get(&entity).map_or(&[][..], Vec::as_slice);
                    history.record(
                        entity,
                        CrossingPose::new(start.0, receipt, samples, engine.paused),
                        false,
                    );
                }
            }
        }
    } else if let Some(mut following) = following
        && !following.crossings.is_empty()
    {
        let snap = following.crossing_batch;
        for (actor, crossing) in following.crossings.drain(..) {
            if let Some(&entity) = engine.entities.get(&actor) {
                history.record(entity, crossing, snap);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passage() -> CrossingPose {
        let map = super::super::tests::oblique().door.map(Side::A);
        let before = Transform::from_xyz(5., 0., 0.);
        CrossingPose {
            tick: 43,
            ordinal: 0,
            revision: 3,
            from_b: false,
            paused: false,
            fraction: 0.25,
            map,
            start: Transform::from_xyz(4., 0., 0.),
            before,
            after: mapped(before, map),
            samples: vec![],
        }
    }

    #[test]
    fn translating_pair_uses_only_consecutive_accepted_times_and_never_rewinds_a_pause() {
        let mut pair = super::super::tests::oblique();
        let mut doors = Doorways3 {
            previous_elapsed: 1.375,
            elapsed: 1.5,
            ..default()
        };
        doors.rooms.links = vec![pair];
        assert!(doors.presentation_interval(false).is_none());
        pair.motion = Some(PortalMotion {
            velocity: [0.2, 0.3, 0.4],
            ..default()
        });
        doors.rooms.links = vec![pair];
        let interval = doors.presentation_interval(false).unwrap();
        let held = interval.hold();
        assert_eq!(doors.presentation_interval(true), Some(held));
        assert!(!interval.follows(None));
        assert!(!interval.follows(Some(held)));
        assert!(!held.follows(Some(interval)));
        assert!(interval.follows(Some(PortalInterval {
            start: 1.25,
            end: 1.375
        })));
        let mut history = History::default();
        assert_eq!(history.sample_clock(0.25, false), None);
        history.interval = Some(interval);
        assert_eq!(
            history.sample_clock(0.25, false),
            Some(Interpolation::Interpolate)
        );
        assert_eq!(history.display_time, 1.40625);
        assert!(!history.held());
        assert_eq!(history.sample_clock(0.5, true), Some(Interpolation::None));
        assert_eq!(history.display_time, 1.5);
        assert_eq!(history.sample_clock(0.75, false), Some(Interpolation::None));
        assert_eq!(history.display_time, 1.5);
        assert!(history.held());
        history.interval = None;
        assert!(!history.held());
        assert_eq!(history.sample_clock(0.75, false), None);
        assert_eq!(history.display_time, 0.);
    }

    #[test]
    fn a_camera_turn_is_due_on_the_first_target_sample_even_if_redraws_skip_the_tick() {
        let entity = Entity::PLACEHOLDER;
        let mut history = History::default();
        let event = passage();
        let end = mapped(Transform::from_xyz(8., 0., 0.), event.map);
        history.record(entity, event.clone(), false);
        for alpha in [0., 0.125, 0.249, 0.25, 0.4, 0.75, 1.] {
            history.begin_frame();
            let seen = history
                .sample(entity, Interpolation::Interpolate, end, alpha)
                .unwrap();
            let in_a = Transform::from_xyz(4. + 4. * alpha, 0., 0.);
            let expected = if alpha < 0.25 {
                in_a
            } else {
                mapped(in_a, event.map)
            };
            assert!(seen.translation.abs_diff_eq(expected.translation, 0.00001));
            assert!(seen.rotation.abs_diff_eq(expected.rotation, 0.00001));
            assert_eq!(history.turn(entity), (alpha == 0.25).then_some(event.map));
            assert_eq!(
                history.pending_turn(entity),
                (alpha < 0.25).then_some(event.map)
            );
        }
        history.advance();
        history.record(entity, event.clone(), false);
        history.advance();
        assert!(!history.begin_frame());
        assert_eq!(history.turn(entity), Some(event.map));
        history.begin_frame();
        assert!(history.turn(entity).is_none());
    }

    #[test]
    fn accepted_bends_and_stops_on_both_sides_survive_the_server_wire() {
        let mut pose = passage();
        let turn = Transform::from_xyz(4.1, 0.7, 0.).with_rotation(Quat::from_rotation_z(0.8));
        let stop = mapped(Transform::from_xyz(5.7, -0.3, 0.), pose.map);
        pose.samples = vec![Sample(0.125, turn), Sample(0.5, stop), Sample(0.875, stop)];
        let tick = crate::server::ServerTick {
            crossings: vec![("rider".into(), pose)],
            ..default()
        };
        let bytes = serde_json::to_vec(&tick).unwrap();
        let received: crate::server::ServerTick = serde_json::from_slice(&bytes).unwrap();
        let seen = &received.crossings[0].1;
        assert_eq!(seen.sample(stop, 0.125), turn);
        assert_eq!(seen.sample(stop, 0.25), seen.after);
        let pre = seen.sample(stop, 0.1875);
        assert!(
            pre.translation
                .abs_diff_eq(Vec3::new(4.55, 0.35, 0.), 0.00001)
        );
        assert!(
            pre.rotation
                .abs_diff_eq(Quat::from_rotation_z(0.4), 0.00001)
        );
        let post = seen.sample(stop, 0.375);
        assert!(
            post.translation
                .abs_diff_eq(seen.after.translation.lerp(stop.translation, 0.5), 0.00001)
        );
        for alpha in [0.5, 0.62, 0.875, 0.99] {
            assert_eq!(seen.sample(stop, alpha), stop);
        }
    }

    #[test]
    fn a_return_before_the_next_redraw_keeps_each_camera_turn_exactly_once() {
        let entity = Entity::PLACEHOLDER;
        let mut history = History::default();
        let out = passage();
        let back = CrossingPose {
            tick: out.tick + 1,
            from_b: true,
            map: out.map.inverse(),
            start: out.after,
            before: out.after,
            after: out.before,
            ..out.clone()
        };
        history.record(entity, out.clone(), true);
        history.record(entity, back, true);
        history.begin_frame();
        let pose = history
            .sample(entity, Interpolation::Interpolate, out.start, 0.)
            .unwrap();
        assert_eq!(pose, out.start);
        let combined = history.turn(entity).unwrap();
        let point = Vec3::new(4., 0.13, 0.59);
        assert!(map_point(combined, point).abs_diff_eq(point, 0.00001));
        assert!(rotate(combined, Vec3::Y).abs_diff_eq(Vec3::Y, 0.00001));
        history.advance();
        history.begin_frame();
        assert!(history.turn(entity).is_none());
    }

    #[test]
    fn unsmoothed_and_late_samples_hold_the_accepted_pose_without_extrapolating() {
        let entity = Entity::PLACEHOLDER;
        for (mode, batch) in [
            (Interpolation::Interpolate, true),
            (Interpolation::None, false),
            (Interpolation::Extrapolate, false),
        ] {
            let mut history = History::default();
            let event = passage();
            history.record(entity, event.clone(), batch);
            history.begin_frame();
            assert_eq!(
                history.sample(entity, mode, event.after, 0.01),
                Some(event.after)
            );
            assert_eq!(history.turn(entity), Some(event.map));
            history.begin_frame();
            assert_eq!(
                history.sample(entity, Interpolation::Interpolate, event.after, 0.02),
                Some(event.after)
            );
            assert!(history.turn(entity).is_none());
        }
        let mut event = passage();
        event.fraction = 0.;
        assert_eq!(event.sample(event.after, 0.), event.after);
        event.fraction = 1.;
        assert_eq!(event.sample(event.after, 1.), event.after);
    }
}
