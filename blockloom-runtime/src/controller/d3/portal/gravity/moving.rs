//! Flight against moving windows. Each leg is ballistic in its owner's room.
use super::*;

const BUDGET: u32 = 96;

#[derive(Clone, Copy, Default)]
struct Bounds {
    gravity: Vec3,
    extra: f32,
    poles: f32,
    speed: f32,
}

struct Flight<'a, 'w> {
    transit: Transit<'w>,
    index: &'a Unfolded,
    queries: &'a QueryPipeline<'w>,
    controller: &'a KinematicCharacterController,
    shape: Capsule,
    skin: f32,
    path: Path,
}

#[derive(Clone, Copy)]
struct Leg {
    begin: f32,
    end: f32,
    turn: Option<Turn>,
    local: Pose,
    acceleration: Vec3,
}

impl Flight<'_, '_> {
    // Before the pivot the controller is in the sending room. Afterwards the
    // clock adds the frozen event drift to all remaining kinematic targets.
    fn pivot(&self, leg: Leg, t: f32) -> Vec3 {
        let x = self.path.start + self.path.offset(t);
        match leg.turn {
            None => x,
            Some(event) => map_point(event.map, x) + event.drift * (t - event.time),
        }
    }

    fn sample(&self, time: f32) -> DoorSample3 {
        self.transit.sample(time / self.path.dt).unwrap()
    }

    fn room(&self, leg: Leg) -> Side {
        let side = self.transit.side;
        if leg.turn.is_none() {
            side
        } else {
            side.other()
        }
    }

    fn aperture(&self, leg: Leg, from: f32, until: f32, padding: f32, arc: bool) -> sweep::Outcome {
        let side = self.room(leg);
        let lip = self.sample(from).door.openings[side as usize];
        let mut rim = self.shape;
        rim.radius += self.skin + padding;
        let dt = until - from;
        let bend = if arc {
            leg.acceleration * (0.5 * dt * dt)
        } else {
            Vec3::ZERO
        };
        sweep::crossing_arc(
            lip,
            self.transit.motion.unwrap().1,
            side,
            self.transit.doors.elapsed + f64::from(from),
            dt,
            Pose::from_translation(self.pivot(leg, from)),
            Pose::from_translation(self.pivot(leg, until)),
            &rim,
            leg.local,
            Vec3::ZERO,
            bend,
        )
    }

    // Project the relative displacement about the lip. Multiplying two world
    // transforms can turn an exactly tangent support into a small inward motion.
    fn pose(&self, leg: Leg, t: f32, remote: bool) -> Pose {
        use bevy::math::DQuat;
        let mut pose = Pose::from_translation(self.pivot(leg, t)) * leg.local;
        let mut point = pose.translation.as_dvec3();
        let mut rotation = pose.rotation.as_dquat();
        if leg.turn.is_some() != remote {
            let (_, motion) = self.transit.motion.unwrap();
            let start = self.transit.doors.elapsed;
            let ds = motion.segment(start + f64::from(t)).displacement
                - motion.segment(start).displacement;
            let side = self.room(leg);
            let other = side.other();
            let initial = self.sample(0.).door;
            let centre =
                Vec3::from_array(initial.openings[side as usize].centre.to_array()).as_dvec3();
            let into = initial.map(other);
            let rate = |s| Vec3::from_array(motion.angular(s).to_array());
            let speed = |s| Vec3::from_array(motion.linear(s).to_array());
            let lift = DQuat::from_scaled_axis(rotate(into, rate(other)).as_dvec3() * ds)
                * DQuat::from_scaled_axis(-rate(side).as_dvec3() * ds);
            point = centre
                + rotate(into, speed(other)).as_dvec3() * ds
                + lift * (point - centre - speed(side).as_dvec3() * ds);
            rotation = lift * rotation;
        }
        // Unfold the receiving leg into the index which was built at tick start.
        if leg.turn.is_some() {
            let unfold = as_pose(self.transit.map.inverse());
            let q = unfold.rotation.as_dquat().normalize();
            point = q * point + unfold.translation.as_dvec3();
            rotation = q * rotation;
        }
        pose.translation = point.as_vec3();
        pose.rotation = rotation.as_quat();
        pose
    }

    fn bounds(&self, leg: Leg, remote: bool) -> Bounds {
        let mut bounds = Bounds {
            gravity: leg.acceleration,
            ..default()
        };
        if remote != leg.turn.is_some() {
            let span = leg.end - leg.begin;
            let (_, m) = self.transit.motion.unwrap();
            let side = self.room(leg);
            let other = side.other();
            let leg_start = self.transit.doors.elapsed + f64::from(leg.begin);
            let profile = m.segment(leg_start);
            let rate = if profile.duration >= span as f64 {
                profile.acceleration.abs() as f32
            } else {
                8. / m.period
            };
            let at = self.sample(leg.begin).door;
            let map = at.map(side);
            let a = Vec3::from_array(m.angular(side).to_array());
            let b = Vec3::from_array(m.angular(other).to_array());
            // The relative spin rotates with the far mouth and has constant magnitude.
            let omega = (b - rotate(map, a)).length();
            let source = Vec3::from_array(m.linear(side).to_array());
            let target = Vec3::from_array(m.linear(other).to_array());
            let start = self.pivot(leg, leg.begin);
            let end = self.pivot(leg, leg.end);
            let g = leg.acceleration.length();
            let vel = start.distance(end) / span + g * span * 0.5 + source.length();
            let lip = at.openings[side as usize];
            let radius =
                (start + leg.local.translation).distance(lip.centre.to_array().into()) + vel * span;
            let turn = omega * (omega + rate + b.length());
            bounds.gravity = rotate(map, leg.acceleration);
            bounds.extra = rate * (target - rotate(map, source)).length()
                + (g + rate * source.length()) * omega * span
                + 2. * omega * vel
                + turn * radius;
            bounds.poles = turn * self.shape.half_height();
            bounds.speed = omega * self.shape.half_height();
        }
        if remote {
            bounds.gravity = rotate(self.transit.map.inverse(), bounds.gravity);
        }
        bounds
    }

    // Bound the centre against its endpoint chord and both poles against the
    // midpoint orientation. The lip rate is continuous through shuttle reversals.
    fn partition(&self, leg: Leg, bounds: Bounds) -> Result<(u32, f32), String> {
        let span = leg.end - leg.begin;
        let bound = bounds.gravity.length() + bounds.extra;
        let speed = bounds.speed;
        for count in 1..=BUDGET {
            let dt = span / count as f32;
            let pad = bound * dt * dt / 8. + speed * dt * 0.5;
            if pad <= CHORD_ERROR {
                return Ok((count, pad));
            }
        }
        Err(
            "Moving gravity cast exceeded its budget: raise the fixed rate or slow the opening"
                .into(),
        )
    }

    fn clear(&self, leg: Leg, remote: bool) -> Result<bool, String> {
        if !self.index.sources.values().any(|s| s.remote == remote) {
            return Ok(true);
        }
        let bounds = self.bounds(leg, remote);
        let (n, pad) = self.partition(leg, bounds)?;
        let mut shape = self.shape;
        shape.radius += pad;
        let mut kcc = *self.controller;
        if remote {
            kcc.up = rotate(self.transit.map.inverse(), kcc.up);
        }
        let mut a = leg.begin;
        let mut p = self.pose(leg, a, remote);
        for i in 1..=n {
            let b = if i == n {
                leg.end
            } else {
                leg.begin + (leg.end - leg.begin) * (i as f32 / n as f32)
            };
            let q = self.pose(leg, b, remote);
            let at = Pose::from_parts(
                p.translation,
                self.pose(leg, 0.5 * (a + b), remote).rotation,
            );
            let desired = q.translation - p.translation;
            let admits = |h, raw: &bevy_rapier3d::rapier::geometry::Collider| {
                if self.index.sources[&h].remote != remote
                    || self.path.deck == Some(original(Some(self.index), h))
                {
                    return false;
                }
                if raw.shape().as_support_map().is_none() {
                    return true;
                }
                // No extra radius is needed along a supporting plane we move away from.
                let Ok(Some(hit)) = contact(
                    raw.position(),
                    raw.shape(),
                    &p,
                    &self.shape,
                    self.skin + 0.002,
                ) else {
                    return true;
                };
                let n = hit.normal1;
                let extent = |q: Quat| n.dot(q * Vec3::Y).abs() * self.shape.half_height();
                let delta = desired.dot(n) + extent(p.rotation) - extent(q.rotation);
                let sag = (bounds.gravity.dot(n) + bounds.extra + bounds.poles).max(0.);
                let gap = hit.dist + delta.min(0.) - sag * (b - a).powi(2) / 8.;
                !gap.is_finite() || gap < (hit.dist.min(self.skin) - 1e-6).max(0.)
            };
            let mut queries = *self.queries;
            queries.filter = queries.filter.predicate(&admits);
            let mut hit = false;
            let sweep = kcc.move_shape(b - a, &queries, &shape, &at, desired, |_| hit = true);
            if hit
                || sweep.translation.distance(desired) > 1.5e-5
                || (sweep.grounded && desired.dot(kcc.up) <= 0. && self.path.crossing.is_none())
            {
                return Ok(false);
            }
            p = q;
            a = b;
        }
        Ok(true)
    }

    fn validate(&self, leg: Leg, moved: &mut StepOutcome) -> Result<bool, String> {
        if leg.end <= leg.begin {
            return Ok(true);
        }
        if leg.turn.is_some()
            && self.aperture(leg, leg.begin, leg.end, 0., true) != sweep::Outcome::Clear
        {
            return Ok(false);
        }
        let (n, pad) = self.partition(leg, self.bounds(leg, leg.turn.is_some()))?;
        let mut seen = false;
        let mut clock = leg.begin;
        for i in 1..=n {
            let t = if i == n {
                leg.end
            } else {
                leg.begin + (leg.end - leg.begin) * (i as f32 / n as f32)
            };
            match self.aperture(leg, clock, t, pad, false) {
                sweep::Outcome::Clear => {}
                sweep::Outcome::Cross(f)
                    if i == n
                        && leg.turn.is_none()
                        && self.path.crossing.is_some()
                        && (t - clock) * (1. - f) <= 1e-6 =>
                {
                    seen = true
                }
                _ => return Ok(false),
            }
            moved.waypoints.push((
                t / self.path.dt,
                (self.path.start + self.path.offset(t)).to_array(),
            ));
            clock = t;
        }
        if leg.turn.is_none() && self.path.crossing.is_some() && !seen && leg.end > 1e-6 {
            return Ok(false);
        }
        Ok(self.clear(leg, false)? && self.clear(leg, true)?)
    }
}

impl Path {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn moving_cast(
        self,
        t: Transit<'_>,
        index: &Unfolded,
        controller: &KinematicCharacterController,
        queries: &QueryPipeline,
        capsule: &Capsule,
        local: Pose,
        skin: f32,
    ) -> Result<Option<StepOutcome>, String> {
        let flight = Flight {
            transit: t,
            index,
            controller,
            queries,
            shape: *capsule,
            skin,
            path: self,
        };
        let mut moved = StepOutcome::default();
        let first = Leg {
            begin: 0.,
            end: self.crossing.map_or(self.dt, |turn| turn.time),
            turn: None,
            local,
            acceleration: self.acceleration,
        };
        if !flight.validate(first, &mut moved)? {
            if self.crossing.is_none() {
                return Ok(None);
            }
            return Err(BLOCKED.into());
        }
        if let Some(turn) = self.crossing {
            let rotation = as_pose(turn.map).rotation;
            let second = Leg {
                begin: turn.time,
                end: self.dt,
                turn: self.crossing,
                local: Pose::from_parts(rotation * local.translation, rotation * local.rotation),
                acceleration: rotate(turn.map, turn.gravity),
            };
            if !flight.validate(second, &mut moved)? {
                return Err(BLOCKED.into());
            }
        }
        Ok(Some(self.complete(moved)))
    }
}
