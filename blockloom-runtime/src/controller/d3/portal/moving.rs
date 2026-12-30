//! Rapier casts in the two inertial rooms against the same candidate path.
use super::*;

const TOLERANCE: f32 = 0.0001;
const AMBIGUOUS: &str =
    "Conflicting moving portal contacts: clear the lip or increase the fixed rate";

#[derive(Default)]
pub(crate) struct Movement {
    pub delta: Vec3,
    pub grounded: bool,
    pub hits: Vec<CharacterCollision>,
    pub times: Vec<f32>,
    pub velocities: Vec<[f32; 3]>,
}

/// Until ownership changes use the live image. Then continue inertially
/// with the lift and point velocity frozen at that same proposed crossing.
#[derive(Clone, Copy)]
struct Projection<'a> {
    transit: Transit<'a>,
    event: Option<(f32, Frame3, Vec3)>,
}

impl Projection<'_> {
    fn at(self, time: f32) -> (Frame3, Vec3) {
        if let Some((when, map, velocity)) = self.event
            && time >= when
        {
            return (map, velocity * ((time - when) * self.transit.dt));
        }
        (self.transit.at(time).map, Vec3::ZERO)
    }

    /// Receiving colliders in the query index were unfolded at the start.
    fn projected(self, point: Vec3, time: f32) -> Vec3 {
        if time == 0. {
            return point;
        }
        let (map, offset) = self.at(time);
        map_point(self.transit.map.inverse(), map_point(map, point) + offset)
    }

    fn correction(self, delta: Vec3, time: f32) -> Vec3 {
        rotate(self.at(time).0.inverse(), rotate(self.transit.map, delta))
    }

    fn apply(self, c: &mut CharacterCollision, time: f32, start: Vec3) -> Vec3 {
        let (map, offset) = self.at(time);
        let source =
            |point, shift| map_point(map.inverse(), map_point(self.transit.map, point) - shift);
        c.character_pos.translation = source(c.character_pos.translation, offset);
        c.translation_applied = c.character_pos.translation - start;
        c.hit.witness1 = source(c.hit.witness1, Vec3::ZERO);
        c.hit.normal1 = self.correction(c.hit.normal1, time).normalize();
        if let Some((when, _, velocity)) = self.event
            && time >= when
        {
            return -rotate(map.inverse(), velocity);
        }
        let sample = self.transit.sample(time).unwrap();
        Vec3::from_array(
            sample
                .drift(self.transit.side.other())
                .at(c.hit.witness1.to_array().into())
                .to_array(),
        )
    }
}

impl<'a> Transit<'a> {
    fn projection(
        self,
        start: Pose,
        delta: Vec3,
        centre: Vec3,
        capsule: &Capsule,
    ) -> Projection<'a> {
        let (_, motion) = self.motion.unwrap();
        let from = start.translation - centre;
        let outcome = sweep::crossing_moving(
            self.lip,
            motion,
            self.side,
            self.doors.elapsed,
            self.dt,
            Pose::from_translation(from),
            Pose::from_translation(from + delta),
            capsule,
            Pose::from_parts(centre, start.rotation),
            Vec3::ZERO,
        );
        let event = match outcome {
            sweep::Outcome::Cross(f) => {
                let sample = self.sample(f).unwrap();
                let map = sample.door.map(self.side);
                let pivot = map_point(map, from + f * delta);
                let velocity = sample.drift(self.side).at(pivot.to_array().into());
                Some((f, map, Vec3::from_array(velocity.to_array())))
            }
            _ => None,
        };
        Projection {
            transit: self,
            event,
        }
    }
}

struct Cast<'a> {
    index: &'a Unfolded,
    controller: &'a KinematicCharacterController,
    queries: &'a QueryPipeline<'a>,
    pose: Pose,
    shape: &'a Capsule,
    centre: Vec3,
    delta: Vec3,
}

impl Cast<'_> {
    fn partition(&self, projection: Projection) -> Result<Vec<(f32, f32, f32)>, String> {
        let t = projection.transit;
        let (_, motion) = t.motion.unwrap();
        let profile = motion.segment(t.doors.elapsed);
        let rate_change = if profile.duration >= f64::from(t.dt) {
            profile.acceleration.abs() as f32
        } else {
            8. / motion.period
        };
        let other = t.side.other();
        let a = motion.linear(t.side).length();
        let b = motion.linear(other).length();
        let wa = Vec3::from_array(motion.angular(t.side).to_array());
        let wb = Vec3::from_array(motion.angular(other).to_array());
        let w = wa.length() + wb.length();
        let radius = self
            .pose
            .translation
            .distance(Vec3::from_array(t.lip.centre.to_array()))
            + self.delta.length()
            + a * t.dt;
        // Bound the second derivative of cB + R(t)(x - cA) on a straight leg.
        let acceleration = rate_change * (a + b + w * radius)
            + w * w * radius
            + 2. * w * (a + self.delta.length() / t.dt);
        let axis = self.pose.rotation * Vec3::Y;
        let pole_speed = self.shape.half_height()
            * (wa.cross(axis).length() + wb.cross(rotate(t.map, axis)).length());
        let until = projection.event.map_or(1., |e| e.0);
        for count in 1..=24 {
            let span = t.dt * until / count as f32;
            // The midpoint axis bounds either pole. The centre deviates from
            // its chord by at most |acceleration| * span squared / 8.
            let padding = 0.5 * pole_speed * span + acceleration * span * span / 8.;
            if padding > 0.0005 {
                continue;
            }
            let mut pieces = Vec::new();
            if until > 0. {
                for i in 0..count {
                    let at = |j| until * (j as f32 / count as f32);
                    pieces.push((at(i), at(i + 1), padding));
                }
            }
            if until < 1. {
                pieces.push((until, 1., 0.));
            }
            return Ok(pieces);
        }
        Err("Moving portal cast exceeded its budget: increase the fixed rate".into())
    }

    fn run(&self, projection: Projection, remote: bool) -> Result<Movement, String> {
        let t = projection.transit;
        let cuts = if remote {
            self.partition(projection)?
        } else {
            vec![(0., 1., 0.)]
        };
        let mut result = Movement::default();
        let start = self.pose.translation;
        let image = |point, time| {
            if remote {
                projection.projected(point, time)
            } else {
                point
            }
        };
        for (begin, end, padding) in cuts {
            let from = start + result.delta;
            let delta = self.delta * (end - begin);
            let at = image(from, begin);
            let wanted = image(from + delta, end) - at;
            let mut pose = Pose::from_parts(at, self.pose.rotation);
            let mut capsule = *self.shape;
            capsule.radius += padding;
            if remote {
                let frame = as_pose(t.map.inverse()).rotation
                    * as_pose(projection.at((begin + end) * 0.5).0).rotation;
                pose.rotation = (frame * pose.rotation).normalize();
            }
            let mut hidden = Vec::new();
            let mut hits = Vec::new();
            let moved = loop {
                let admits = |id, _: &bevy_rapier3d::rapier::geometry::Collider| {
                    self.index.sources[&id].remote == remote && !hidden.contains(&id)
                };
                let mut queries = *self.queries;
                queries.filter = queries.filter.predicate(&admits);
                hits.clear();
                let mut clock = begin;
                let step = self.controller.move_shape(
                    t.dt * (end - begin),
                    &queries,
                    &capsule,
                    &pose,
                    wanted,
                    |mut c| {
                        let travel = c.hit.time_of_impact;
                        let distance = travel + c.translation_remaining.length();
                        if distance > 0. {
                            clock += (end - clock) * (travel / distance);
                        }
                        // Visibility belongs to the instantaneous lip, even after
                        // the outgoing leg has left the moving frame.
                        let sampled = t.at(clock);
                        let spatial = |point| {
                            if remote {
                                map_point(sampled.map.inverse(), map_point(t.map, point))
                            } else {
                                point
                            }
                        };
                        let point = spatial(c.hit.witness1);
                        let pivot = spatial(c.character_pos.translation) - self.centre;
                        let visible = self.index.visible_at(sampled.lip, c.handle, point, pivot);
                        let velocity = if remote {
                            projection.apply(&mut c, clock, start)
                        } else {
                            Vec3::ZERO
                        };
                        hits.push((clock, c, velocity, visible));
                    },
                );
                let Some((_, bad, _, _)) = hits.iter().find(|(_, _, _, ok)| !*ok) else {
                    break step;
                };
                if hidden.len() == 4
                    || hits
                        .iter()
                        .any(|(_, h, _, ok)| h.handle == bad.handle && *ok)
                {
                    return Err(AMBIGUOUS.into());
                }
                hidden.push(bad.handle);
            };
            for (time, hit, velocity, _) in hits {
                // Subdivision of a sustained contact cannot create more hit events.
                if result.hits.last().is_some_and(|h| {
                    h.handle == hit.handle && h.hit.normal1.dot(hit.hit.normal1) > 0.99999
                }) {
                    continue;
                }
                result.times.push(time);
                result.hits.push(hit);
                if remote {
                    result.velocities.push(velocity.to_array());
                }
            }
            let correction = moved.translation - wanted;
            result.delta += delta;
            if correction.length_squared() > 1e-10 {
                result.delta += if remote {
                    projection.correction(correction, end)
                } else {
                    correction
                };
            }
            result.grounded = moved.grounded;
        }
        Ok(result)
    }
}

impl Unfolded {
    pub(crate) fn has_receiving_shapes(&self) -> bool {
        self.sources.values().any(|s| s.remote)
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::controller::d3) fn moving_cast(
        &self,
        t: Transit<'_>,
        controller: &KinematicCharacterController,
        queries: &QueryPipeline,
        pose: Pose,
        shape: &Capsule,
        centre: Vec3,
        delta: Vec3,
    ) -> Result<Movement, String> {
        let cast = Cast {
            index: self,
            controller,
            queries,
            pose,
            shape,
            centre,
            delta,
        };
        let projection = t.projection(pose, delta, centre, shape);
        let local = cast.run(projection, false)?;
        let remote = cast.run(projection, true)?;
        let grounded = local.grounded || remote.grounded;
        let local_blocked = local.delta.distance(delta) > TOLERANCE;
        let remote_blocked = remote.delta.distance(delta) > TOLERANCE;
        if local_blocked && remote_blocked && local.delta.distance(remote.delta) > TOLERANCE {
            return Err(AMBIGUOUS.into());
        }
        let use_remote = remote_blocked || (!local_blocked && local.hits.is_empty());
        let mut result = if use_remote { remote } else { local };
        if local_blocked != remote_blocked {
            // A slide chosen in one chart must also clear the other.
            let check = Cast {
                delta: result.delta,
                ..cast
            };
            let projection = t.projection(pose, result.delta, centre, shape);
            let other = check.run(projection, !use_remote)?;
            if other.delta.distance(result.delta) > TOLERANCE {
                return Err(AMBIGUOUS.into());
            }
        }
        result.grounded = grounded;
        Ok(result)
    }
}
