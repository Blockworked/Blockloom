//! Exterior flight in the initial room until Rapier accepts a transfer.
mod moving;
use super::*;

const CHORD_ERROR: f32 = 0.0001;
const BLOCKED: &str =
    "Obstructed gravity turn: clear the capsule path on both sides of the opening";

pub(in crate::controller::d3) fn up(doors: &Doorways3, at: Vec3, gravity: Vec3) -> Option<Vec3> {
    if gravity.length_squared() < 1e-12 {
        return None;
    }
    let (door, side) = doors.continuous(at)?;
    let rotated = rotate(door.map(side), gravity);
    let turning = doors.motion().is_some_and(|(_, motion)| {
        let a = Vec3::from_array(motion.angular(side).to_array());
        let b = Vec3::from_array(motion.angular(side.other()).to_array());
        a.cross(gravity).length() + b.cross(rotated).length() > 1e-4
    });
    (turning || gravity.distance(rotated) > 1e-4).then(|| (-gravity).normalize())
}

// A translating platform and its image both follow straight lines on
// a constant-speed leg. A reversal or angular motion needs a curve.
fn straight(doors: &Doorways3, dt: f32) -> bool {
    doors.motion().is_none_or(|(_, motion)| {
        let leg = motion.segment(doors.elapsed);
        motion.angular_velocity == [0.; 3]
            && motion.to_angular_velocity == [0.; 3]
            && leg.acceleration == 0.
            && leg.duration >= f64::from(dt)
    })
}

#[derive(Clone, Copy)]
pub(in crate::controller::d3) struct Path {
    start: Vec3,
    velocity: Vec3,
    acceleration: Vec3,
    crossing: Option<Turn>,
    deck: Option<ColliderHandle>,
    dt: f32,
}

#[derive(Clone, Copy)]
struct Turn {
    time: f32,
    riding: bool,
    map: Frame3,
    exit: Opening3,
    release: Vec3,
    drift: Vec3,
    gravity: Vec3,
}

/// Outward root of d + v t + a t² / 2. A tangent does not change ownership.
fn arrival(depth: f32, speed: f32, acceleration: f32, dt: f32) -> Option<f32> {
    if depth > PLANE_EPSILON {
        return None;
    }
    let d = f64::from(depth.min(0.));
    let v = f64::from(speed);
    let a = f64::from(acceleration);
    let discriminant = v * v - 2. * d * a;
    if discriminant <= 0. {
        return None;
    }
    let root = discriminant.sqrt();
    let time = if v >= 0. {
        -2. * d / (v + root)
    } else if a > 0. {
        (root - v) / a
    } else {
        return None;
    };
    (time <= f64::from(dt)).then_some(time as f32)
}

impl Path {
    pub(in crate::controller::d3) fn plan(
        doors: &Doorways3,
        start: Vec3,
        request: &StepRequest,
        up: Vec3,
        local: Pose,
    ) -> Result<Option<Self>, String> {
        let Some(flight) = request.flight else {
            return Ok(None);
        };
        if request.pending != [0.; 3] {
            return Ok(None);
        }
        let dt = request.dt;
        let gravity = Vec3::from(flight.gravity);
        let release = Vec3::from(flight.velocity);
        let supported = flight.support_normal.is_some();
        let mut path = Self {
            start,
            velocity: if supported {
                Vec3::from(request.displacement) / dt
            } else {
                release
            },
            acceleration: if supported { Vec3::ZERO } else { gravity },
            crossing: None,
            deck: None,
            dt,
        };
        let Some((door, side)) = doors.continuous(start) else {
            return Ok((!supported).then_some(path));
        };
        let lip = door.openings[side as usize];
        let normal = Vec3::from_array(lip.normal.to_array());
        let at = if let Some((_, motion)) = doors.motion() {
            let shape = Capsule::new_y(
                request.spec.half_segment(),
                request.spec.radius + request.spec.skin_width,
            );
            match sweep::crossing_arc(
                lip,
                motion,
                side,
                doors.elapsed,
                dt,
                Pose::from_translation(start),
                Pose::from_translation(start + path.offset(dt)),
                &shape,
                local,
                Vec3::ZERO,
                path.acceleration * (0.5 * dt * dt),
            ) {
                sweep::Outcome::Cross(f) => Some(dt * f),
                sweep::Outcome::Clear => None,
                sweep::Outcome::Blocked(_) => return Err(BLOCKED.into()),
                sweep::Outcome::Unknown => {
                    return Err(
                        "Unresolved gravity turn: raise the fixed rate or widen the opening".into(),
                    );
                }
            }
        } else {
            arrival(
                lip.depth(start.to_array().into()),
                normal.dot(path.velocity),
                normal.dot(path.acceleration),
                dt,
            )
            .filter(|&time| lip.overlaps((start + path.offset(time)).to_array().into(), default()))
        };
        if let Some(time) = at {
            let sample = doors
                .motion()
                .map(|(rest, motion)| rest.sample(Some(motion), doors.elapsed + f64::from(time)));
            let door = sample.map_or(door, |at| at.door);
            let map = door.map(side);
            let point = map_point(map, start + path.offset(time));
            let drift = sample.map_or(Vec3::ZERO, |at| {
                Vec3::from_array(at.drift(side).at(point.to_array().into()).to_array())
            });
            let mut riding = false;
            if let Some(floor) = flight.support_normal {
                // Check the transformed floor against world up, independently of capsule tilt.
                let cosine = rotate(map, Vec3::from(floor)).dot(up);
                riding = cosine > 1e-4
                    && cosine >= request.spec.slope_limit.to_radians().cos()
                    && straight(doors, dt);
                if (!riding && cosine > 1e-4)
                    || path.velocity.distance(release) > 0.001
                    || request.lift.is_some()
                {
                    return Err(
                        "Unsupported gravity turn on a deck: jump clear before crossing".into(),
                    );
                }
            }
            path.crossing = Some(Turn {
                riding,
                time,
                map,
                exit: door.openings[side.other() as usize],
                release: if riding {
                    path.velocity
                } else {
                    release + path.acceleration * time
                },
                drift,
                gravity: if riding {
                    Vec3::ZERO
                } else {
                    rotate(map.inverse(), gravity)
                },
            });
        }
        // A translated support can already be through the opening. Verify
        // the full carry even on the ticks either side of the rider crossing.
        let carry = path.velocity != Vec3::ZERO
            && straight(doors, dt)
            && request.lift.is_none()
            && path.velocity.distance(release) <= 0.001;
        Ok((!supported || path.crossing.is_some() || carry).then_some(path))
    }

    fn offset(self, time: f32) -> Vec3 {
        if let Some(turn) = self.crossing
            && time > turn.time
        {
            let rest = time - turn.time;
            return self.offset(turn.time) + (turn.release + turn.gravity * (0.5 * rest)) * rest;
        }
        (self.velocity + self.acceleration * (0.5 * time)) * time
    }

    pub(in crate::controller::d3) fn displacement(self) -> Vec3 {
        self.offset(self.dt)
    }

    /// Two contacts on the same plane of a translating convex deck certify
    /// the ride until departure, or through the end of the step on a ramp.
    pub(in crate::controller::d3) fn requires_transfer(self) -> bool {
        self.crossing.is_some()
    }

    pub(in crate::controller::d3) fn supported(
        &mut self,
        view: &View3,
        pose: Pose,
        capsule: &Capsule,
        normal: Vec3,
        skin: f32,
    ) -> bool {
        let (Some(anchor), Some(doors)) = (view.support, &view.world.doors) else {
            return false;
        };
        let Some((door, side)) = doors.continuous(self.start) else {
            return false;
        };
        let riding = self.crossing.is_none_or(|turn| turn.riding);
        let Ok(context) = view.world.context.single() else {
            return false;
        };
        let Some(raw) = context.colliders.colliders.get(anchor.handle) else {
            return false;
        };
        if raw.shape().as_support_map().is_none() || (riding && raw.parent().is_none()) {
            return false;
        }
        let mut deck = *raw.position();
        let mut travel = Vec3::ZERO;
        if let Some(parent) = raw.parent() {
            let set = context.rigidbody_set;
            let Some(body) = set.bodies.get(parent) else {
                return false;
            };
            if body.is_dynamic() || (riding && !body.is_kinematic()) {
                return false;
            }
            if body.is_kinematic() {
                let Some(target) = set
                    .rigid_body_entity(parent)
                    .and_then(|entity| view.world.poses.get(entity).ok())
                else {
                    return false;
                };
                let spin = target.rotation * body.rotation().inverse();
                if spin.xyz().length_squared() > 1e-10 {
                    return false;
                }
                travel = target.translation - body.translation();
            }
        }
        if anchor.side != side {
            let map = door.map(anchor.side);
            let mut delta = Vec3::ZERO;
            if let Some((rest, motion)) = doors.motion() {
                if !straight(doors, self.dt) {
                    return false;
                }
                let sample = rest.sample(Some(motion), doors.elapsed);
                delta = Vec3::from_array(sample.drift(anchor.side).linear.to_array()) * self.dt;
            }
            deck = as_pose(map) * deck;
            travel = rotate(map, travel) + delta;
        }
        let until = self
            .crossing
            .filter(|turn| !turn.riding)
            .map_or(self.dt, |turn| turn.time);
        let confirmed = [0., until].into_iter().all(|t| {
            let mut surface = deck;
            surface.translation += travel * (t / self.dt);
            let mut at = pose;
            at.translation += self.offset(t);
            matches!(contact(&surface, raw.shape(), &at, capsule, skin + 0.002),
                Ok(Some(hit)) if hit.dist >= 0. && hit.normal1.dot(normal) >= 0.9999)
        });
        if confirmed && riding {
            self.deck = Some(anchor.handle);
        }
        confirmed
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::controller::d3) fn cast(
        self,
        transit: Option<Transit<'_>>,
        index: Option<&Unfolded>,
        controller: &KinematicCharacterController,
        queries: &QueryPipeline,
        capsule: &Capsule,
        centre: Vec3,
        tilt: Quat,
        skin: f32,
    ) -> Result<Option<StepOutcome>, String> {
        let mut moved = StepOutcome::default();
        let mut seen = false;
        let start = self.start;
        let split = self.crossing.map_or(self.dt, |turn| turn.time);
        if self.deck.is_some() && transit.is_none() && self.crossing.is_none() {
            return Ok(None);
        }
        if self.crossing.is_some() && transit.is_none() {
            return Err(BLOCKED.into());
        }
        if let Some((t, index)) = transit.zip(index)
            && t.motion.is_some()
        {
            return self.moving_cast(
                t,
                index,
                controller,
                queries,
                capsule,
                Pose::from_parts(centre, tilt),
                skin,
            );
        }
        // Rapier receives the event bend and the same chords used for casts.
        let legs = [(0., split, None), (split, self.dt, self.crossing)];
        for (begin, end, turn) in legs {
            if end <= begin {
                continue;
            }
            let g = turn.map_or(self.acceleration, |turn| turn.gravity);
            let segments = ((end - begin) * (g.length() / (8. * CHORD_ERROR)).sqrt())
                .ceil()
                .max(1.);
            if segments > 12. {
                return Err("Gravity path exceeded its budget: increase the fixed rate".into());
            }
            let mut kcc = *controller;
            if let Some(turn) = turn {
                kcc.up = rotate(turn.map.inverse(), kcc.up);
            }
            let mut shape = *capsule;
            shape.radius += g.length() * ((end - begin) / segments).powi(2) / 8.;
            let mut rim = shape;
            rim.radius += skin;
            let mut clock = begin;
            for i in 1..=segments as u32 {
                let next = if i == segments as u32 {
                    end
                } else {
                    begin + (end - begin) * i as f32 / segments
                };
                let from = start + self.offset(clock);
                let to = start + self.offset(next);
                if let Some(t) = transit {
                    let (lip, a, b, local) = match turn {
                        None => (t.lip, from, to, Pose::from_parts(centre, tilt)),
                        Some(Turn { map, exit, .. }) => (
                            exit,
                            map_point(map, from),
                            map_point(map, to),
                            Pose::from_parts(rotate(map, centre), as_pose(map).rotation * tilt),
                        ),
                    };
                    let test = sweep::crossing_local(
                        lip,
                        Pose::from_translation(a),
                        Pose::from_translation(b),
                        &rim,
                        local,
                    );
                    match test {
                        sweep::Outcome::Clear => {}
                        sweep::Outcome::Cross(f)
                            if turn.is_none()
                                && self.crossing.is_some()
                                && (clock + (next - clock) * f - split).abs() <= 1e-6 =>
                        {
                            seen = true
                        }
                        _ if self.crossing.is_none() => return Ok(None),
                        _ => return Err(BLOCKED.into()),
                    }
                }
                let desired = to - from;
                let pose = Pose::from_parts(from + centre, tilt);
                let mut visible = *queries;
                // Chord padding can touch a deck even when the entire arc
                // stays on the free side of its separating plane.
                let needed = |id, raw: &bevy_rapier3d::rapier::geometry::Collider| {
                    if self.deck == Some(original(index, id)) {
                        return false;
                    }
                    if raw.shape().as_support_map().is_none() {
                        return true;
                    }
                    let Ok(Some(witness)) =
                        contact(raw.position(), raw.shape(), &pose, capsule, skin + 0.002)
                    else {
                        return true;
                    };
                    let n = witness.normal1;
                    let sag = g.dot(n).max(0.) * (next - clock).powi(2) / 8.;
                    let clearance = witness.dist + desired.dot(n).min(0.) - sag;
                    // A planted capsule can already be inside the skin.
                    // Keep its measured gap on a tangent or departing leg.
                    let required = witness.dist.min(skin) - 1e-6;
                    !clearance.is_finite() || clearance < required.max(0.)
                };
                if transit.is_some() {
                    // The unfolded query has already applied the actor's filter.
                    visible.filter = visible.filter.predicate(&needed);
                }
                let mut hit = false;
                let actual = kcc.move_shape(next - clock, &visible, &shape, &pose, desired, |_| {
                    hit = true
                });
                let blocked = hit || actual.translation.distance(desired) > 1.5e-5;
                // Rapier can still predict ground after a jump has cleared its
                // support. A full upward sweep with no hit is free flight.
                let landing = actual.grounded && desired.dot(kcc.up) <= 0.;
                if blocked || (landing && self.crossing.is_none()) {
                    if self.crossing.is_none() {
                        return Ok(None);
                    }
                    return Err(BLOCKED.into());
                }
                moved.waypoints.push((next / self.dt, to.to_array()));
                clock = next;
            }
        }
        if self.crossing.is_some() && !seen && split > 1e-6 {
            return Err("Unconfirmed gravity turn: move the capsule clear of the rim".into());
        }
        Ok(Some(self.complete(moved)))
    }

    fn complete(self, mut moved: StepOutcome) -> StepOutcome {
        moved.effective = self.displacement().to_array();
        moved.grounded = self.deck.is_some();
        moved.flight_turn = self
            .crossing
            .map(|turn| (turn.time / self.dt, turn.release.to_array()));
        moved.flight_velocity = Some(
            match self.crossing {
                Some(turn) => turn.release + turn.gravity * (self.dt - turn.time),
                None => self.velocity + self.acceleration * self.dt,
            }
            .to_array(),
        );
        moved
    }
}
