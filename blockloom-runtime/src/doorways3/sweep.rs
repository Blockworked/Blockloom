//! Finite opening admission. Only authored colliders produce contact impulses.
use bevy::math::{DMat3, DQuat, DVec2, DVec3, Vec3};
use bevy_rapier3d::rapier::{
    geometry::Collider,
    math::Pose,
    parry::{
        query::{
            ContactManifold, DefaultQueryDispatcher, NonlinearRigidMotion,
            PersistentQueryDispatcher,
        },
        shape::Shape,
    },
};
use blockloom_core::{
    physics::{doorway::Side, doorway3::Opening3},
    tilemap::PortalMotion,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Outcome {
    Clear,
    /// Outward pivot crossing as a fraction of this segment.
    Cross(f32),
    /// Rim incursion or an overhang that prevents changing owners.
    Blocked(f32),
    /// Invalid input or no localized witness within the work budget.
    Unknown,
}

#[cfg(test)]
pub(crate) fn crossing(opening: Opening3, start: Pose, end: Pose, shape: &dyn Shape) -> Outcome {
    crossing_local(opening, start, end, shape, Pose::IDENTITY)
}

/// Linear pivot travel and the shortest rotation. The child orbits the pivot.
pub(crate) fn crossing_local(
    opening: Opening3,
    start: Pose,
    end: Pose,
    shape: &dyn Shape,
    local: Pose,
) -> Outcome {
    crossing_com(opening, start, end, shape, local, Vec3::ZERO)
}

/// Rapier translates the centre of mass. An offset actor pivot follows a circular arc.
pub(crate) fn crossing_com(
    opening: Opening3,
    start: Pose,
    end: Pose,
    shape: &dyn Shape,
    local: Pose,
    com: Vec3,
) -> Outcome {
    let Some(sweep) = Sweep::new(opening, start, end, shape, local, com) else {
        return Outcome::Unknown;
    };
    sweep.first_event(256)
}

/// The opening is already sampled at the start of this segment.
#[allow(clippy::too_many_arguments)]
pub(crate) fn crossing_moving(
    lip: Opening3,
    motion: PortalMotion,
    side: Side,
    time: f64,
    dt: f32,
    start: Pose,
    end: Pose,
    shape: &dyn Shape,
    local: Pose,
    com: Vec3,
) -> Outcome {
    crossing_arc(
        lip,
        motion,
        side,
        time,
        dt,
        start,
        end,
        shape,
        local,
        com,
        Vec3::ZERO,
    )
}

/// Linear chord plus half the world acceleration times dt squared.
/// The actor's intrinsic spin and the lip's motion remain independent.
#[allow(clippy::too_many_arguments)]
pub(crate) fn crossing_arc(
    lip: Opening3,
    motion: PortalMotion,
    side: Side,
    time: f64,
    dt: f32,
    start: Pose,
    end: Pose,
    shape: &dyn Shape,
    local: Pose,
    com: Vec3,
    bend: Vec3,
) -> Outcome {
    if !time.is_finite()
        || !bend.is_finite()
        || !dt.is_finite()
        || dt <= 0.
        || !motion.period.is_finite()
        || motion.period <= 0.
    {
        return Outcome::Unknown;
    }
    let Some(mut path) = Sweep::new(lip, start, end, shape, local, com) else {
        return Outcome::Unknown;
    };
    let Some(frame) = basis(lip) else {
        return Outcome::Unknown;
    };
    path.curve = frame * bend.as_dvec3();
    path.travel -= path.curve;
    let velocity = frame * DVec3::from_array(motion.linear(side).to_array().map(f64::from));
    // In the sampled frame a world turn of the opening acts inversely on the actor.
    let turn = -(frame * DVec3::from_array(motion.angular(side).to_array().map(f64::from)));
    if !velocity.is_finite() || !turn.is_finite() {
        return Outcome::Unknown;
    }
    if velocity == DVec3::ZERO && turn == DVec3::ZERO {
        return path.first_event(256);
    }

    // Split at acceleration changes. The actor's spin stays about its own translating COM.
    let dt = f64::from(dt);
    let mut elapsed = 0.;
    let mut from = path.from;
    let mut angle = 0.;
    for _ in 0..8 {
        let profile = motion.segment(time + elapsed);
        let span = profile.duration.min(dt - elapsed);
        if span <= 0. || elapsed + span <= elapsed {
            return Outcome::Unknown;
        }
        let fraction = span / dt;
        let actor = DQuat::from_scaled_axis(path.spin * (elapsed / dt));
        let linear = profile.rate * span;
        let quadratic = 0.5 * profile.acceleration * span * span;
        let piece = Sweep {
            from,
            travel: (path.travel + path.curve * (2. * elapsed / dt)) * fraction - velocity * linear,
            curve: path.curve * fraction.powi(2) - velocity * quadratic,
            spin: path.spin * fraction,
            pivot: actor * path.pivot,
            offset: actor * path.offset,
            hull: path.hull.rotate(actor),
            turn: LipTurn {
                axis: turn.normalize_or_zero(),
                angle,
                rate: turn.length() * linear,
                curve: turn.length() * quadratic,
            },
            ..path
        };
        let at = |t: f32| ((elapsed + span * f64::from(t)) / dt) as f32;
        match piece.first_event(256) {
            Outcome::Clear => {}
            Outcome::Cross(t) => return Outcome::Cross(at(t)),
            Outcome::Blocked(t) => return Outcome::Blocked(at(t)),
            Outcome::Unknown => return Outcome::Unknown,
        }
        elapsed += span;
        if elapsed >= dt {
            return Outcome::Clear;
        }
        from = piece.centre_at(1.);
        angle += piece.turn.rate + piece.turn.curve;
    }
    Outcome::Unknown
}

// Endpoints and extrema of v*t + c*cos(angle*t) + d*sin(angle*t) for a shortest turn.
pub(crate) fn orbit_extrema(angle: f64, c: f64, d: f64, v: f64) -> [f64; 4] {
    let mut cuts = [0., 1., 1., 1.];
    let amplitude = angle * c.hypot(d);
    if amplitude > v.abs() {
        let phase = (-c).atan2(d);
        let offset = (-v / amplitude).acos();
        for (slot, root) in cuts[1..3].iter_mut().zip([phase - offset, phase + offset]) {
            *slot = (root.rem_euclid(std::f64::consts::TAU) / angle).min(1.);
        }
        cuts[1..3].sort_unstable_by(f64::total_cmp);
    }
    cuts
}

// A translating mouth adds a quadratic term to the pivot's depth.
fn depth_extrema(angle: f64, c: f64, d: f64, v: f64, curve: f64) -> [f64; 5] {
    if curve == 0. {
        let [a, b, c, d] = orbit_extrema(angle, c, d, v);
        return [a, b, c, d, 1.];
    }
    if angle == 0. || (c == 0. && d == 0.) {
        return [0., (-v / (2. * curve)).clamp(0., 1.), 1., 1., 1.];
    }
    // Find monotone pieces of the derivative, then bracket each sign change.
    let rate = |t: f64| {
        let (sin, cos) = (angle * t).sin_cos();
        v + 2. * curve * t + angle * (d * cos - c * sin)
    };
    let mut cuts = [0., 1., 1., 1., 1.];
    let mut next = 1;
    let limits = orbit_extrema(angle, angle * d, -angle * c, 2. * curve);
    for pair in limits.windows(2) {
        let (mut lo, mut hi) = (pair[0], pair[1]);
        if lo == hi {
            continue;
        }
        let first = rate(lo);
        let last = rate(hi);
        if first == 0. && lo > 0. {
            cuts[next] = lo;
            next += 1;
        } else if first * last < 0. {
            for _ in 0..48 {
                let mid = (lo + hi) * 0.5;
                if rate(mid).is_sign_negative() == first.is_sign_negative() {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            cuts[next] = hi;
            next += 1;
        }
    }
    cuts
}

#[derive(Clone, Copy)]
enum Hull {
    Box([DVec3; 3]),
    Round { spine: DVec3, radius: f64 },
}

impl Hull {
    fn rotate(self, q: DQuat) -> Self {
        match self {
            Self::Box(edges) => Self::Box(edges.map(|v| q * v)),
            Self::Round { spine, radius } => Self::Round {
                spine: q * spine,
                radius,
            },
        }
    }

    // Only the spine rotates. The spherical radius stays fixed in every projection.
    fn extent(self, axis: DVec3) -> f64 {
        match self {
            Self::Box([a, b, c]) => a.dot(axis).abs() + b.dot(axis).abs() + c.dot(axis).abs(),
            Self::Round { spine, radius } => spine.dot(axis).abs() + radius,
        }
    }
}

// Use one orthonormal, lip-local frame for depth and edge distances.
fn basis(opening: Opening3) -> Option<DMat3> {
    let [x, y, z] = [opening.right, opening.up, opening.normal]
        .map(|v| DVec3::from_array(v.to_array().map(f64::from)));
    if ![x, y, z].iter().all(|a| a.is_normalized())
        || x.cross(y).distance(z) > 1e-5
        || x.dot(y).abs() > 1e-5
    {
        return None;
    }
    let normal = z.normalize();
    let right = y.cross(normal).normalize();
    Some(DMat3::from_cols(right, normal.cross(right), normal).transpose())
}

#[derive(Clone, Copy, Default)]
struct LipTurn {
    axis: DVec3,
    angle: f64,
    rate: f64,
    curve: f64,
}

impl LipTurn {
    fn at(self, t: f64) -> DQuat {
        if self.axis == DVec3::ZERO {
            DQuat::IDENTITY
        } else {
            DQuat::from_scaled_axis(self.axis * (self.angle + t * (self.rate + self.curve * t)))
        }
    }

    fn velocity(self, t: f64) -> DVec3 {
        self.axis * (self.rate + 2. * self.curve * t)
    }

    fn speed(self) -> f64 {
        self.rate.abs().max((self.rate + 2. * self.curve).abs())
    }
}

struct Sweep {
    half: DVec2,
    from: DVec3,
    travel: DVec3,
    curve: DVec3,
    spin: DVec3,
    turn: LipTurn,
    pivot: DVec3,
    offset: DVec3,
    hull: Hull,
    supported: bool,
    orbit: f64,
    tolerance: f64,
}

#[derive(PartialEq)]
enum Test {
    Outside,
    Possible,
    Inside,
}

impl Sweep {
    fn new(
        opening: Opening3,
        start: Pose,
        end: Pose,
        shape: &dyn Shape,
        local: Pose,
        com: Vec3,
    ) -> Option<Self> {
        let centre = DVec3::from_array(opening.centre.to_array().map(f64::from));
        let half = DVec2::from_array(opening.half.to_array().map(f64::from));
        if !centre.is_finite()
            || !com.is_finite()
            || !half.is_finite()
            || half.min_element() <= 0.
            || ![start, end, local]
                .iter()
                .all(|p| p.translation.is_finite() && p.rotation.is_normalized())
        {
            return None;
        }
        let basis = basis(opening)?;
        let into = DQuat::from_mat3(&basis).normalize();
        let initial = into * start.rotation.as_dquat().normalize();
        let last = into * end.rotation.as_dquat().normalize();
        let pivot = -(initial * com.as_dvec3());
        let from = basis * (start.translation.as_dvec3() - centre) - pivot;
        let travel = basis * (end.translation.as_dvec3() - start.translation.as_dvec3())
            + (last * com.as_dvec3() + pivot);
        let delta = last * initial.conjugate();
        let spin = if delta.w < 0. { -delta } else { delta }.to_scaled_axis();
        let rotation = initial * local.rotation.as_dquat().normalize();
        let mut offset = initial * local.translation.as_dvec3() + pivot;
        let mut supported = true;
        let (hull, radius) = if shape.as_ball().is_none() && shape.as_capsule().is_none() {
            let h = if let Some(cuboid) = shape.as_cuboid() {
                cuboid.half_extents.as_dvec3()
            } else {
                // An unsupported shape's local box can only certify a miss.
                supported = false;
                let bounds = shape.compute_local_aabb();
                let lo = bounds.mins.as_dvec3();
                let hi = bounds.maxs.as_dvec3();
                if !lo.is_finite() || !hi.is_finite() || !lo.cmple(hi).all() {
                    return None;
                }
                offset += rotation * ((hi + lo) * 0.5);
                let scale = hi.abs().max(lo.abs()).max_element().max(1.);
                (hi - lo) * 0.5 + DVec3::splat(4. * f64::from(f32::EPSILON) * scale)
            };
            if !h.is_finite() || h.min_element() <= 0. {
                return None;
            }
            (
                Hull::Box([DVec3::X * h.x, DVec3::Y * h.y, DVec3::Z * h.z]),
                h.length(),
            )
        } else {
            let (spine, radius) = if let Some(cap) = shape.as_capsule() {
                let a = cap.segment.a.as_dvec3();
                let b = cap.segment.b.as_dvec3();
                offset += rotation * ((a + b) * 0.5);
                ((b - a) * 0.5, f64::from(cap.radius))
            } else {
                (DVec3::ZERO, f64::from(shape.as_ball()?.radius))
            };
            if !spine.is_finite() || !radius.is_finite() || radius <= 0. {
                return None;
            }
            (Hull::Round { spine, radius }, spine.length())
        };
        let orbit = offset.length() + radius;
        // Allow flush sliding on the supporting floor within f32 pose precision.
        let tolerance = 4.
            * f64::from(f32::EPSILON)
            * half.max_element().max(orbit).max(pivot.length()).max(1.);
        Some(Self {
            half,
            from,
            travel,
            curve: DVec3::ZERO,
            spin,
            turn: LipTurn::default(),
            pivot,
            offset,
            hull: hull.rotate(rotation),
            supported,
            orbit,
            tolerance,
        })
    }

    fn centre_at(&self, t: f64) -> DVec3 {
        self.from + (self.travel + self.curve * t) * t
    }

    fn at(&self, t: f64) -> (DVec3, Hull) {
        let frame = self.turn.at(t);
        let q = DQuat::from_scaled_axis(self.spin * t);
        (
            frame * (self.centre_at(t) + q * self.offset),
            self.hull.rotate(frame * q),
        )
    }

    fn translation_bound(&self) -> f64 {
        self.travel
            .length()
            .max((self.travel + 2. * self.curve).length())
    }

    fn speed_bound(&self) -> f64 {
        self.translation_bound() + self.spin.length() * self.orbit
    }

    fn pivot_at(&self, t: f64) -> DVec3 {
        self.turn.at(t) * (self.centre_at(t) + DQuat::from_scaled_axis(self.spin * t) * self.pivot)
    }

    fn pivot_crossing(&self, pad: f64) -> Option<f64> {
        let inside = |t| {
            let p = self.pivot_at(t);
            p.x.abs() <= self.half.x && p.y.abs() <= self.half.y
        };
        let alpha = self.spin.length();
        if self.curve.z == 0. && (alpha == 0. || self.pivot == DVec3::ZERO) {
            let start = self.from.z + self.pivot.z;
            let limit = self.tolerance.min(self.travel.z * pad);
            if self.travel.z <= 0. || start > limit || start + self.travel.z < -limit {
                return None;
            }
            let t = (-start / self.travel.z).clamp(0., 1.);
            return inside(t).then_some(t);
        }
        let axis = self.spin.normalize_or_zero();
        let c = self.pivot.z - axis.z * axis.dot(self.pivot);
        let d = axis.cross(self.pivot).z;
        let cuts = depth_extrema(alpha, c, d, self.travel.z, self.curve.z);

        let noise = 64.
            * f64::EPSILON
            * (self.from.z.abs() + self.travel.z.abs() + self.curve.z.abs() + self.pivot.length());
        cuts.windows(2)
            .find_map(|p| self.increasing_piece(p[0], p[1], pad, noise))
    }

    fn increasing_piece(&self, mut lo: f64, mut hi: f64, pad: f64, noise: f64) -> Option<f64> {
        let low = self.pivot_at(lo).z;
        let high = self.pivot_at(hi).z;
        if high <= low {
            return None;
        }
        // A retry can round short at an endpoint. A tangent must stay on its side.
        let probe = pad.min(hi - lo);
        let before = low < -noise
            || (lo == 0.
                && (low <= noise || (low <= self.tolerance && self.pivot_at(-pad).z < -noise)))
            || (lo > 0. && low.abs() <= noise && self.pivot_at(lo - probe).z < -noise);
        let after = high > noise
            || (hi == 1. && high >= -self.tolerance && self.pivot_at(1. + pad).z > noise)
            || (hi < 1. && high.abs() <= noise && self.pivot_at(hi + probe).z > noise);
        if !before || !after {
            return None;
        }
        for _ in 0..48 {
            let mid = (lo + hi) * 0.5;
            if self.pivot_at(mid).z < 0. {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let p = self.pivot_at(hi);
        (p.x.abs() <= self.half.x && p.y.abs() <= self.half.y).then_some(hi)
    }

    // Differentiate the rotating plane and actor orbit separately in the initial frame.
    fn depth_motion(&self, t: f64) -> (f64, f64, f64) {
        let arm = DQuat::from_scaled_axis(self.spin * t) * self.pivot;
        let x = self.centre_at(t) + arm;
        let dx = self.travel + 2. * t * self.curve + self.spin.cross(arm);
        let ddx = 2. * self.curve + self.spin.cross(self.spin.cross(arm));
        let n = self.turn.at(t).conjugate() * DVec3::Z;
        let w = self.turn.velocity(t);
        let acceleration = 2. * self.turn.curve * self.turn.axis;
        (
            n.dot(x),
            n.dot(dx + w.cross(x)),
            n.dot(ddx + 2. * w.cross(dx) + acceleration.cross(x) + w.cross(w.cross(x))),
        )
    }

    // Bound the third derivative of pivot depth over the whole smooth segment.
    fn depth_jerk_bound(&self) -> f64 {
        let axis = self.spin.normalize_or_zero();
        let fixed = if self.spin == DVec3::ZERO {
            self.pivot
        } else {
            axis * axis.dot(self.pivot)
        };
        let radial = |v| self.turn.axis.cross(v).length();
        let p = radial(self.from + fixed) + radial(self.travel) + radial(self.curve);
        let v = radial(self.travel) + 2. * radial(self.curve);
        let w = self.turn.speed();
        let a = 2. * self.turn.curve.abs();
        let origin = radial(DVec3::Z)
            * ((w * w + 3. * a) * w * p + 3. * (w * w + a) * v + 6. * w * radial(self.curve));
        // The relative spin is the rotating frame's rate plus the rotated actor rate.
        let rate = |t| (self.turn.velocity(t) + self.spin).length();
        let speed = rate(0.).max(rate(1.));
        let mix = radial(self.spin);
        let spin = speed * speed * speed + 3. * speed * (a + w * mix) + (a + w * w) * mix;
        origin + spin * (self.pivot - fixed).length()
    }

    fn turning_crossing(&self, pad: f64, budget: usize) -> Result<Option<f64>, ()> {
        let jerk = self.depth_jerk_bound();
        let noise = 128.
            * f64::EPSILON
            * (1. + self.from.length() + self.translation_bound() + self.pivot.length());
        let mut later = [0.; 48];
        let mut count = 0;
        let (mut lo, mut hi) = (0., 1.);
        for _ in 0..budget {
            let h = 0.5 * (hi - lo);
            let mid = lo + h;
            let (z, v, a) = self.depth_motion(mid);
            let range = h * (v.abs() + h * (0.5 * a.abs() + h * jerk / 6.));
            let slope = h * (a.abs() + 0.5 * h * jerk);
            // A sign change may hide between equal endpoint signs. Exclude whole intervals.
            if v + slope > 0. && z.abs() <= range + self.tolerance && z.abs() + range > noise {
                let (mut start, mut end) = (lo, hi);
                if v < slope {
                    if a.abs() < h * jerk {
                        if count == later.len() || mid == lo || mid == hi {
                            return Err(());
                        }
                        later[count] = hi;
                        count += 1;
                        hi = mid;
                        continue;
                    }
                    // The derivative is monotone. Keep just the outward part.
                    let mut left = lo;
                    let mut right = hi;
                    for _ in 0..48 {
                        let m = 0.5 * (left + right);
                        if (self.depth_motion(m).1 < 0.) == (a > 0.) {
                            left = m;
                        } else {
                            right = m;
                        }
                    }
                    if a > 0. {
                        start = left;
                    } else {
                        end = right;
                    }
                }
                if let Some(t) = self.increasing_piece(start, end, pad, noise) {
                    return Ok(Some(t));
                }
            }
            if count == 0 {
                return Ok(None);
            }
            count -= 1;
            lo = hi;
            hi = later[count];
        }
        Err(())
    }

    fn first_event(&self, budget: usize) -> Outcome {
        let radius = self.orbit.max(self.pivot.length());
        let translation = self.translation_bound();
        if self.turn.axis != DVec3::ZERO {
            // Rotation preserves distance to the mouth centre, including on a return stroke.
            let skin = match self.hull {
                Hull::Round { radius, .. } => radius,
                Hull::Box(_) => 0.,
            };
            if self.from.length()
                > self.half.length() + translation + radius + skin + self.tolerance
            {
                return Outcome::Clear;
            }
            if !self.supported {
                // Even a compound can stay entirely clear while the plane turns.
                let q = DQuat::from_scaled_axis(self.turn.axis * self.turn.angle);
                let gap = |offset: DVec3, radius: f64, shape: Option<Hull>| {
                    let p = q * (self.from + offset);
                    let travel = translation
                        + self.spin.length() * radius
                        + self.turn.speed() * (self.from.length() + translation + radius);
                    [
                        (DVec3::X, self.half.x),
                        (DVec3::Y, self.half.y),
                        (DVec3::Z, 0.),
                    ]
                    .into_iter()
                    .any(|(axis, half)| {
                        p.dot(axis).abs()
                            > half
                                + travel
                                + self.tolerance
                                + shape.map_or(0., |h| h.extent(q.inverse() * axis))
                    })
                };
                return if gap(self.offset, self.orbit, Some(self.hull))
                    && gap(self.pivot, self.pivot.length(), None)
                {
                    Outcome::Clear
                } else {
                    Outcome::Unknown
                };
            }
        } else if !self.supported {
            // Both the envelope and the distinct actor pivot must miss the finite lip.
            let mut misses = false;
            let mut pivot_misses = false;
            for (axis, half) in [
                (DVec3::X, self.half.x),
                (DVec3::Y, self.half.y),
                (DVec3::Z, 0.),
            ] {
                let s = self.slab(axis, self.tolerance);
                misses |= s.c.abs() > half + s.h + s.growth + s.v.abs();
                let turn = self.pivot.length() * self.spin.cross(axis).length()
                    + self.curve.dot(axis).abs();
                pivot_misses |= (self.from + self.pivot).dot(axis).abs()
                    > half + turn + s.v.abs() + self.tolerance;
            }
            return if misses && pivot_misses {
                Outcome::Clear
            } else {
                Outcome::Unknown
            };
        }
        let speed = translation
            + self.spin.length() * radius
            + self.turn.speed() * (self.from.length() + translation + radius);
        // Reserve half of 0.5 mm for converting the fraction back to Rapier's f32.
        if speed * f64::from(f32::EPSILON) > 0.00025 || self.tolerance > 0.00025 {
            return Outcome::Unknown;
        }
        if self.interval(0., 0.) == Test::Inside {
            return Outcome::Blocked(0.);
        }
        let max_width = (0.00025 / speed).min(1e-6);
        // A step shortened to the pivot may end one f32 rounding error short.
        let pad = (0.00025 / speed).min(2e-5);
        let crossing = if self.turn.axis.cross(DVec3::Z) == DVec3::ZERO {
            self.pivot_crossing(pad)
        } else {
            let Ok(crossing) = self.turning_crossing(pad, budget) else {
                return Outcome::Unknown;
            };
            crossing
        };
        let mut hi = crossing.unwrap_or(1.);
        let mut witness = (self.interval(hi, 0.) == Test::Inside).then_some(hi);
        // All times before lo have been excluded. A sampled overlap alone is not a TOI.
        let mut later = [0.; 48];
        let mut count = 0;
        let mut lo = 0.;
        for _ in 2..budget {
            if let Some(t) = witness
                && t - lo <= max_width
            {
                return Outcome::Blocked(t as f32);
            }
            let mid = (lo + hi) * 0.5;
            match self.interval(mid, (hi - lo) * 0.5) {
                Test::Outside => {
                    lo = hi;
                    if count == 0 {
                        if witness.is_some() {
                            return Outcome::Unknown;
                        }
                        return crossing.map_or(Outcome::Clear, |t| self.transfer(t));
                    }
                    count -= 1;
                    hi = later[count];
                }
                Test::Inside => {
                    witness = Some(mid);
                    count = 0;
                    hi = mid;
                }
                Test::Possible => {
                    if count == later.len() || mid == lo || mid == hi {
                        break;
                    }
                    later[count] = hi;
                    count += 1;
                    hi = mid;
                }
            }
        }
        Outcome::Unknown
    }

    fn transfer(&self, t: f64) -> Outcome {
        // Outside the projected lip, a change of owner would move uncut material.
        let (c, hull) = self.at(t);
        if c.x.abs() + hull.extent(DVec3::X) > self.half.x + self.tolerance
            || c.y.abs() + hull.extent(DVec3::Y) > self.half.y + self.tolerance
        {
            Outcome::Blocked(t as f32)
        } else {
            Outcome::Cross(t as f32)
        }
    }

    fn interval(&self, mid: f64, dt: f64) -> Test {
        let (centre, hull) = self.at(mid);
        let frame = self.turn.at(mid);
        let origin = frame * self.centre_at(mid);
        let linear = frame * (self.travel + self.curve * (2. * mid));
        let curve = frame * self.curve;
        let w = self.turn.velocity(mid);
        let velocity = linear + w.cross(origin);
        let spin = w + frame * self.spin;
        let shape_velocity = velocity + spin.cross(centre - origin);
        // Bound the quadratic remainder of the relative centre and the change in spin.
        let radial = |v| self.turn.axis.cross(v).length();
        let rate = w.length() + dt * self.turn.curve.abs();
        let bend = (self.turn.curve.abs() + 0.5 * rate * rate) * radial(origin)
            + rate * (radial(linear) + dt * radial(curve));
        let fastest = rate + dt * self.turn.curve.abs();
        let mixing = fastest * radial(self.spin);
        let mut result = Test::Outside;
        let (x, y) = (DVec3::X, DVec3::Y);
        for (side, along, width, length) in [
            (x, y, self.half.x, self.half.y),
            (y, x, self.half.y, self.half.x),
        ] {
            for sign in [-1., 1.] {
                let d = centre - side * (width * sign);
                let mut overlap = true;
                // A fixed separating direction bounds the whole interval, even during a turn.
                let mut separates = |axis: DVec3| {
                    let Some(n) = axis.try_normalize() else {
                        return false;
                    };
                    let centre = d.dot(n);
                    let edge = length * along.dot(n).abs();
                    let gap = centre.abs() - hull.extent(n) - edge;
                    if gap < -self.tolerance {
                        return false;
                    }
                    overlap = false;
                    let acceleration = 2. * self.turn.curve.abs() * radial(n) + mixing;
                    let drift = curve.dot(n).abs() + radial(n) * bend;
                    let turn = n.cross(spin);
                    let reach = dt
                        * (velocity.dot(n).abs()
                            + dt * (drift + 0.5 * self.orbit * acceleration)
                            + self.orbit * turn.length());
                    if gap + self.tolerance >= reach {
                        return true;
                    }
                    // At tangency the extreme corner can stop while other corners keep moving.
                    // Bound every linearized vertex at both ends plus its rotation remainder.
                    let angular =
                        (fastest + self.spin.length()) * (turn.length() + dt * acceleration);
                    let error = dt * dt * (drift + 0.5 * self.orbit * (acceleration + angular));
                    [-dt, dt].into_iter().all(|t| {
                        let at = centre + t * shape_velocity.dot(n);
                        at * centre.signum() - hull.extent(n + t * turn) - edge + self.tolerance
                            >= error
                    })
                };
                if separates(side) || separates(DVec3::Z) || separates(along) {
                    continue;
                }
                let clear = match hull {
                    // Box face normals and the cross products of box and rim edges.
                    Hull::Box(edges) => edges
                        .into_iter()
                        .any(|v| separates(v) || separates(along.cross(v))),
                    Hull::Round { spine, .. } => separates(nearest(d, spine, along, length)),
                };
                if !clear {
                    if overlap {
                        return Test::Inside;
                    }
                    result = Test::Possible;
                }
            }
        }
        result
    }
}

// The closest point on a capsule spine faces the edge interior or one of its ends.
fn nearest(d: DVec3, spine: DVec3, along: DVec3, length: f64) -> DVec3 {
    let residual = |p: DVec3| p - along * p.dot(along).clamp(-length, length);
    if spine == DVec3::ZERO {
        return residual(d);
    }
    let project = |a: DVec3, v: DVec3| {
        let k = v.length_squared();
        let t = if k > 0. {
            (-a.dot(v) / k).clamp(-1., 1.)
        } else {
            0.
        };
        residual(d + spine * t)
    };
    let perpendicular = |v: DVec3| v - along * along.dot(v);
    let mut best = project(perpendicular(d), perpendicular(spine));
    for sign in [-1., 1.] {
        let candidate = project(d + along * (length * sign), spine);
        if candidate.length_squared() < best.length_squared() {
            best = candidate;
        }
    }
    best
}

// A moving slab contains all points p with |n.p - (c + t v)| <= h + t growth.
#[derive(Clone, Copy)]
struct Slab {
    n: DVec3,
    c: f64,
    v: f64,
    h: f64,
    growth: f64,
}

impl Sweep {
    fn slab(&self, n: DVec3, skin: f64) -> Slab {
        Slab {
            n,
            c: n.dot(self.from + self.offset),
            v: n.dot(self.travel),
            h: self.hull.extent(n) + skin,
            growth: self.orbit * self.spin.cross(n).length() + self.curve.dot(n).abs(),
        }
    }

    fn slabs(&self, skin: f64) -> [Slab; 3] {
        let axes = match self.hull {
            Hull::Box(edges) => edges.map(DVec3::normalize),
            Hull::Round { .. } => [DVec3::X, DVec3::Y, DVec3::Z],
        };
        axes.map(|n| self.slab(n, skin))
    }

    fn motion(lip: Opening3, path: &NonlinearRigidMotion, collider: &Collider) -> Option<Self> {
        let m = basis(lip)?;
        let mut sweep = Self::new(
            lip,
            path.start,
            path.start,
            collider.shape(),
            Pose::IDENTITY,
            path.local_center,
        )?;
        sweep.travel = m * path.linvel.as_dvec3();
        sweep.spin = m * path.angvel.as_dvec3();
        (sweep.travel.is_finite() && sweep.spin.is_finite()).then_some(sweep)
    }
}

struct Window {
    lo: f64,
    hi: f64,
}

impl Window {
    fn clip(&mut self, [a, b, c, d]: [Slab; 4]) -> bool {
        // The signed minors give a linear dependence. Cancel the common point p.
        let ab = a.n.cross(b.n);
        let cd = c.n.cross(d.n);
        let weights = [b.n.dot(cd), -a.n.dot(cd), d.n.dot(ab), -c.n.dot(ab)];
        let (mut pos, mut vel, mut span, mut growth) = (0., 0., 0., 0.);
        let mut scale = 1.;
        for (s, w) in [a, b, c, d].into_iter().zip(weights) {
            pos += w * s.c;
            vel += w * s.v;
            span += w.abs() * s.h;
            growth += w.abs() * s.growth;
            scale += s.c.abs() + s.v.abs() + s.h + s.growth;
        }
        // Inflate the interval for cancellation in nearly dependent normals.
        let guard = 128. * f64::EPSILON * scale;
        self.constrain(pos, vel, span + guard, growth)
    }

    fn constrain(&mut self, pos: f64, vel: f64, span: f64, growth: f64) -> bool {
        for sign in [-1., 1.] {
            let gap = sign * pos - span;
            let rate = growth - sign * vel;
            if rate > 0. {
                self.lo = self.lo.max(gap / rate);
            } else if rate < 0. {
                self.hi = self.hi.min(gap / rate);
            } else if gap > 0. {
                return false;
            }
        }
        self.lo <= self.hi
    }

    // A common translation preserves Parry's manifold, including rounded tips.
    fn translated(
        lip: Opening3,
        left: &NonlinearRigidMotion,
        ca: &Collider,
        right: &NonlinearRigidMotion,
        cb: &Collider,
    ) -> Option<Self> {
        let mut face = ContactManifold::<(), ()>::new();
        DefaultQueryDispatcher
            .contact_manifold_convex_convex(
                &left.start.inv_mul(&right.start),
                ca.shape(),
                cb.shape(),
                None,
                None,
                ca.contact_skin() + cb.contact_skin() + super::timeline::CONTACT_TOLERANCE,
                &mut face,
            )
            .ok()?;
        if face.points.is_empty() {
            return None;
        }
        let basis = basis(lip)?;
        let origin = DVec3::from_array(lip.centre.to_array().map(f64::from));
        let half = DVec2::from_array(lip.half.to_array().map(f64::from));
        let travel = (basis * left.linvel.as_dvec3()).truncate();
        let local = left.start.translation.as_dvec3() - origin;
        let rotation = left.start.rotation.as_dquat().normalize();
        let normal = (rotation * face.local_n1.as_dvec3()).try_normalize()?;
        let points: Vec<_> = face
            .points
            .iter()
            .map(|p| {
                let mid =
                    local + rotation * p.local_p1.as_dvec3() + normal * (0.5 * f64::from(p.dist));
                (basis * mid).truncate()
            })
            .collect();
        let mut window = Self { lo: 0., hi: 1. };
        // Project the convex hull against the lip axes and every possible edge normal.
        let mut overlaps = |n: DVec2| {
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            for p in &points {
                let x = n.dot(*p);
                min = min.min(x);
                max = max.max(x);
            }
            window.constrain(
                (min + max) * 0.5,
                n.dot(travel),
                (max - min) * 0.5 + n.abs().dot(half),
                0.,
            )
        };
        if !overlaps(DVec2::X) || !overlaps(DVec2::Y) {
            return None;
        }
        for (i, &p) in points.iter().enumerate() {
            for &q in &points[..i] {
                if !overlaps((p - q).perp()) {
                    return None;
                }
            }
        }
        Some(window)
    }
}

/// First possible common volume inside the lip. Only a clipped manifold can make a row.
pub(super) fn prism_entry(
    opening: Opening3,
    left: &NonlinearRigidMotion,
    ca: &Collider,
    right: &NonlinearRigidMotion,
    cb: &Collider,
) -> Result<Option<f32>, &'static str> {
    const ERROR: &str = "Unsupported portal contact: use finite box, sphere or capsule motion";
    let a = Sweep::motion(opening, left, ca).ok_or(ERROR)?;
    let b = Sweep::motion(opening, right, cb).ok_or(ERROR)?;
    let mut skin = 0.5 * f64::from(ca.contact_skin() + cb.contact_skin());
    let tol = f64::from(super::timeline::CONTACT_TOLERANCE);
    let supported = a.supported && b.supported;
    if !supported {
        skin += tol + a.tolerance + b.tolerance;
    }
    let travel = a.speed_bound().max(b.speed_bound());
    if !skin.is_finite() || !travel.is_finite() {
        return Err(ERROR);
    }
    if supported && travel <= tol {
        return Ok(None);
    }
    for shape in [&a, &b] {
        let mut contained = true;
        for (axis, width) in [(DVec3::X, a.half.x), (DVec3::Y, a.half.y)] {
            let s = shape.slab(axis, skin);
            if s.c.abs() - s.v.abs() - s.h - s.growth > width {
                return Ok(None);
            }
            contained &= s.c.abs() + s.v.abs() + s.h + s.growth < width;
        }
        if supported && contained {
            return Ok(None);
        }
    }
    let [a0, a1, a2] = a.slabs(skin);
    let [b0, b1, b2] = b.slabs(skin);
    let rim = |n, h| Slab {
        n,
        h,
        c: 0.,
        v: 0.,
        growth: 0.,
    };
    let slabs = [
        a0,
        a1,
        a2,
        b0,
        b1,
        b2,
        rim(DVec3::X, a.half.x),
        rim(DVec3::Y, a.half.y),
    ];
    let mut window = Window { lo: 0., hi: 1. };
    // In 3D every empty slab intersection has a witness of at most four slabs.
    for (i, &a) in slabs.iter().enumerate() {
        for (j, &b) in slabs.iter().enumerate().skip(i + 1) {
            for (k, &c) in slabs.iter().enumerate().skip(j + 1) {
                for &d in &slabs[k + 1..] {
                    if !window.clip([a, b, c, d]) {
                        return Ok(None);
                    }
                }
            }
        }
    }
    if !supported {
        return Err(ERROR);
    }
    if a.travel == b.travel
        && a.spin.length() * a.orbit == 0.
        && b.spin.length() * b.orbit == 0.
        && let Some(cut) = Window::translated(opening, left, ca, right, cb)
    {
        window = cut;
    }
    let Window { lo, hi } = window;
    if lo <= 0. || (1. - lo) * travel <= tol {
        return Ok(None);
    }
    // Round just inside the bracket so f32 writeback can form the first clipped face.
    let pad = (0.1 * tol / travel).min(1e-5).min((hi - lo) * 0.5);
    Ok(Some((lo + pad) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::Quat;
    use bevy_rapier3d::rapier::geometry::ColliderBuilder;
    use bevy_rapier3d::rapier::parry::shape::{Ball, Capsule, Cuboid, Cylinder};
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

    fn opening() -> Opening3 {
        Opening3 {
            centre: [0.; 3].into(),
            right: [1., 0., 0.].into(),
            up: [0., 1., 0.].into(),
            normal: [0., 0., 1.].into(),
            half: [1.; 2].into(),
        }
    }

    fn at(x: f32, y: f32, z: f32) -> Pose {
        Pose::from_translation(Vec3::new(x, y, z))
    }

    fn blocked(result: Outcome, expected: f32) {
        let Outcome::Blocked(t) = result else {
            panic!("{result:?}")
        };
        assert!((t - expected).abs() < 1e-5, "{t} vs {expected}");
    }

    fn shuttle(velocity: Vec3) -> PortalMotion {
        PortalMotion {
            period: 4.,
            velocity: velocity.to_array(),
            to_velocity: (-velocity).to_array(),
            ..Default::default()
        }
    }

    fn turning(degrees: Vec3) -> PortalMotion {
        PortalMotion {
            angular_velocity: degrees.to_array(),
            to_angular_velocity: (-degrees).to_array(),
            ..shuttle(Vec3::ZERO)
        }
    }

    #[test]
    fn a_gravity_arc_can_pass_the_turning_mouth_and_return_between_equal_endpoints() {
        let flight = |depth: f32, bend: f32| {
            let pose = at(0., 0., depth);
            crossing_arc(
                opening(),
                turning(38. * Vec3::Z),
                Side::A,
                0.35,
                1.,
                pose,
                pose,
                &Ball::new(0.01),
                Pose::IDENTITY,
                Vec3::ZERO,
                Vec3::Z * bend,
            )
        };
        // z(t) = -3/16 + t - t². The swing changes acceleration at t=0.15.
        assert_eq!(flight(-0.1875, 0.), Outcome::Clear);
        let Outcome::Cross(t) = flight(-0.1875, -1.) else {
            panic!("missing outward leg")
        };
        assert!((t - 0.25).abs() < 1e-6, "{t}");
        assert_eq!(flight(-0.25, -1.), Outcome::Clear);
    }

    #[test]
    fn opposite_offsets_and_mouth_turns_reverse_which_pivot_crosses() {
        let motion = turning(90. * Vec3::Y);
        for (side, sign) in [(Side::A, 1.), (Side::B, -1.)] {
            let run = |x| {
                let pose = at(x, 0., -0.25);
                let com = Vec3::new(-0.2 * sign, 0., 0.08);
                crossing_moving(
                    opening(),
                    motion,
                    side,
                    0.,
                    0.5,
                    pose,
                    pose,
                    &Ball::new(0.125),
                    Pose::from_translation(com),
                    com,
                )
            };
            let Outcome::Cross(t) = run(sign * 0.5) else {
                panic!()
            };
            assert!((t - 0.5_f32.atan() / FRAC_PI_4).abs() < 1e-6, "{t}");
            assert_eq!(run(-sign * 0.5), Outcome::Clear);
        }
    }

    #[test]
    fn turning_plane_can_cross_and_return_between_two_inside_poses() {
        let motion = turning(180. * Vec3::Y);
        for (start, distance, expected) in [(0.75, 0.046875, 0.25), (0.375, 0.3125, 0.75)] {
            let angle = std::f32::consts::PI * distance;
            let pose = at(0.25, 0., -0.25 * angle.tan());
            let outcome = crossing_moving(
                opening(),
                motion,
                Side::A,
                start,
                0.5,
                pose,
                pose,
                &Ball::new(0.1),
                Pose::IDENTITY,
                Vec3::ZERO,
            );
            let Outcome::Cross(t) = outcome else {
                panic!("{outcome:?}")
            };
            assert!((t - expected).abs() < 1e-6, "{t} vs {expected}");
        }
    }

    #[test]
    fn turning_rim_can_hit_a_ball_between_clear_ends_but_sliding_is_allowed() {
        let motion = turning(180. * Vec3::Z);
        let run = |distance: f32| {
            let x = distance / 2_f32.sqrt();
            let pose = at(x, x, 0.);
            crossing_moving(
                opening(),
                motion,
                Side::A,
                0.,
                0.5,
                pose,
                pose,
                &Ball::new(0.1),
                Pose::IDENTITY,
                Vec3::ZERO,
            )
        };
        blocked(run(1.), 0.5 - 0.9_f32.acos() / FRAC_PI_2);
        assert_eq!(run(0.9), Outcome::Clear);
        let co_rotating = crossing_moving(
            opening(),
            motion,
            Side::A,
            0.,
            0.5,
            Pose::IDENTITY,
            Pose::from_rotation(Quat::from_rotation_z(FRAC_PI_2)),
            &Cuboid::new(Vec3::new(1., 0.2, 0.1)),
            Pose::IDENTITY,
            Vec3::ZERO,
        );
        assert_eq!(co_rotating, Outcome::Clear);
    }

    #[test]
    fn oblique_plane_tangent_keeps_the_same_owner() {
        // The depth peaks at exactly zero where cos(angle) = 1/3.
        let pose = at(0.25, -0.25, -0.125);
        let outcome = crossing_moving(
            opening(),
            turning(Vec3::new(0., 120., 120.)),
            Side::A,
            0.,
            0.5,
            pose,
            pose,
            &Ball::new(0.1),
            Pose::IDENTITY,
            Vec3::ZERO,
        );
        assert_eq!(outcome, Outcome::Clear);
    }

    #[test]
    fn isolated_tangency_of_a_corner_or_capsule_tip_is_clear() {
        let run = |shape: &dyn Shape, local| {
            crossing_moving(
                opening(),
                turning(180. * Vec3::Z),
                Side::A,
                0.,
                0.5,
                Pose::IDENTITY,
                Pose::IDENTITY,
                shape,
                local,
                Vec3::ZERO,
            )
        };
        let corner = Cuboid::new(Vec3::new(0.8, 0.6, 0.1));
        assert_eq!(run(&corner, Pose::IDENTITY), Outcome::Clear);
        let tilt = Pose::from_rotation(Quat::from_rotation_z(FRAC_PI_4));
        assert_eq!(run(&Capsule::new_x(0.9, 0.1), tilt), Outcome::Clear);
        let longer = Cuboid::new(Vec3::new(0.81, 0.6, 0.1));
        let first = 0.6_f32.atan2(0.81) - (1. / 0.6_f32.hypot(0.81)).acos();
        blocked(run(&longer, Pose::IDENTITY), first / FRAC_PI_2);
    }

    #[test]
    fn spinning_actor_and_turning_plane_use_independent_axes() {
        let expected = 0.43;
        let com = Vec3::new(0.18, 0.1, -0.05);
        let travel = 0.8 * Vec3::Z;
        let drift = Vec3::new(-0.2, 0.15, 0.1);
        let motion = PortalMotion {
            velocity: drift.to_array(),
            ..turning(80. * Vec3::Y)
        };
        let actor = |t| Quat::from_rotation_x(0.65 * t) * Quat::from_rotation_z(-0.23);
        let plane = Quat::from_rotation_y(40_f32.to_radians() * expected);
        let pivot = plane * Vec3::new(0.23, -0.15, 0.) + drift * (0.5 * expected);
        let centre = pivot + actor(expected) * com;
        let pose =
            |t| Pose::from_parts(centre + travel * (t - expected) - actor(t) * com, actor(t));
        let outcome = crossing_moving(
            opening(),
            motion,
            Side::A,
            0.,
            0.5,
            pose(0.),
            pose(1.),
            &Cuboid::new(Vec3::splat(0.08)),
            Pose::from_translation(com),
            com,
        );
        let Outcome::Cross(t) = outcome else {
            panic!("{outcome:?}")
        };
        assert!((t - expected).abs() < 1e-6, "{t}");
    }

    #[test]
    fn tilted_lip_overtakes_a_stationary_actor_on_either_leg() {
        let q = Quat::from_rotation_z(0.43) * Quat::from_rotation_y(-0.37);
        let at = Vec3::new(3., -1., 2.);
        let lip = Opening3 {
            centre: at.to_array().into(),
            right: (q * Vec3::X).to_array().into(),
            up: (q * Vec3::Y).to_array().into(),
            normal: (q * Vec3::Z).to_array().into(),
            ..opening()
        };
        let velocity = q * (-2. * Vec3::Z);
        let start = Pose::from_parts(at + velocity * 0.125, q);
        let run = |side, time, end| {
            crossing_moving(
                lip,
                shuttle(velocity),
                side,
                time,
                0.25,
                start,
                end,
                &Ball::new(0.1),
                Pose::IDENTITY,
                Vec3::ZERO,
            )
        };
        for (side, time) in [(Side::A, 0.125), (Side::B, 2.125)] {
            let Outcome::Cross(t) = run(side, time, start) else {
                panic!()
            };
            assert!((t - 0.5).abs() < 1e-6, "{t}");
            assert_eq!(run(side.other(), time, start), Outcome::Clear);
            let together = Pose::from_parts(start.translation + velocity * 0.25, q);
            assert_eq!(run(side, time, together), Outcome::Clear);
        }
    }

    #[test]
    fn reversing_lip_can_cross_and_return_even_within_the_chord_tolerance() {
        let run = |time, dt, z| {
            let pose = at(0., 0., z);
            crossing_moving(
                opening(),
                shuttle(Vec3::NEG_Z),
                Side::A,
                time,
                dt,
                pose,
                pose,
                &Ball::new(0.1),
                Pose::IDENTITY,
                Vec3::ZERO,
            )
        };
        // Same initial and final depth. Relative advance is dt² t (1 - t).
        for dt in [0.5_f32, 1. / 128.] {
            let start = 1. - f64::from(dt) * 0.5;
            let peak = dt * dt * 0.25;
            assert_eq!(run(start, dt, -peak * 0.75), Outcome::Cross(0.25));
            assert_eq!(run(start, dt, -peak), Outcome::Clear);
            assert_eq!(run(start, 0.5 * dt, -peak), Outcome::Clear);
        }
        // Straight motion gives way to braking at 0.5 seconds.
        assert_eq!(run(0.375, 0.5, -0.3125), Outcome::Cross(0.75));
    }

    #[test]
    fn translating_jamb_can_hit_and_retreat_against_a_still_capsule() {
        let pose = at(0.828125, 0., 0.);
        let outcome = crossing_moving(
            opening(),
            shuttle(Vec3::NEG_X),
            Side::A,
            0.75,
            0.5,
            pose,
            pose,
            &Capsule::new_y(0.2, 0.125),
            Pose::IDENTITY,
            Vec3::ZERO,
        );
        blocked(outcome, 0.25);
    }

    #[test]
    fn accelerating_lip_and_spinning_offset_pivot_share_one_witness_time() {
        let com = -0.25 * Vec3::Z;
        let centre = -(0.25 * (FRAC_PI_4 * 0.5).cos() + 0.046875) * Vec3::Z;
        let pose = |angle| {
            let q = Quat::from_rotation_y(angle);
            Pose::from_parts(centre - q * com, q)
        };
        let outcome = crossing_moving(
            opening(),
            shuttle(Vec3::NEG_Z),
            Side::A,
            0.75,
            0.5,
            pose(-FRAC_PI_4),
            pose(FRAC_PI_4),
            &Cuboid::new(Vec3::splat(0.15)),
            Pose::from_translation(com),
            com,
        );
        let Outcome::Cross(t) = outcome else {
            panic!("{outcome:?}")
        };
        assert!((t - 0.25).abs() < 1e-6, "{t}");
    }

    #[test]
    fn a_turn_during_braking_can_have_three_depth_extrema() {
        let pi = std::f64::consts::PI;
        let [_, a, b, c, _] = depth_extrema(pi, 0., 1., -4., 4.);
        assert!(a < 0.25 && (b - 0.5).abs() < 1e-12 && c > 0.75);
        for t in [a, b, c] {
            let slope = 8. * (t - 0.5) + pi * (pi * t).cos();
            assert!(slope.abs() < 1e-12, "{t} gives {slope}");
        }
    }

    #[test]
    fn fast_ball_and_corner_use_the_first_finite_edge() {
        let ball = Ball::new(0.15);
        for (x, y, z, expected) in [(0.95, 0., 10., 0.49292894), (0.9, 0.93, 5., 0.4867335)] {
            blocked(
                crossing(opening(), at(x, y, -z), at(x, y, z), &ball),
                expected,
            );
        }
        // The ball fits at the pivot but grazed the jamb before it got there.
        blocked(
            crossing(
                opening(),
                at(6.5, 0., -1.),
                at(-5.5, 0., 1.),
                &Ball::new(0.1),
            ),
            0.45477825,
        );
        // A distant trajectory and a close pass by a corner both miss all four edges.
        for x in [10., 1.12] {
            assert_eq!(
                crossing(opening(), at(x, x, -1.), at(x, x, 1.), &ball),
                Outcome::Clear
            );
        }
    }

    #[test]
    fn proper_rotation_and_local_child_turn_preserve_the_witness_time() {
        let q = Quat::from_rotation_y(0.73) * Quat::from_rotation_x(-0.42);
        let origin = Vec3::new(-2., 8., 5.);
        let mouth = Opening3 {
            centre: origin.to_array().into(),
            right: (q * Vec3::X).to_array().into(),
            up: (q * Vec3::Y).to_array().into(),
            normal: (q * Vec3::Z).to_array().into(),
            ..opening()
        };
        let pose = |z| Pose::from_parts(origin + q * Vec3::new(0.45, 0., z), q);
        let shape = Cuboid::new(Vec3::new(0.7, 0.1, 0.1));
        let check = |angle| {
            crossing_local(
                mouth,
                pose(-2.),
                pose(2.),
                &shape,
                Pose::from_rotation(Quat::from_rotation_z(angle)),
            )
        };
        blocked(check(FRAC_PI_4), 0.475);
        let Outcome::Cross(t) = check(FRAC_PI_2) else {
            panic!()
        };
        assert!((t - 0.5).abs() < 1e-6);
        assert_eq!(
            crossing(mouth, pose(2.), pose(-2.), &Ball::new(0.1)),
            Outcome::Clear
        );
    }

    #[test]
    fn spinning_box_and_capsule_can_hit_between_clear_endpoints() {
        let begin = Pose::from_rotation(Quat::from_rotation_z(-FRAC_PI_4));
        let end = Pose::from_rotation(Quat::from_rotation_z(FRAC_PI_4));
        let obb = Cuboid::new(Vec3::new(1.1, 0.05, 0.1));
        let first = 0.05_f32.atan2(1.1) + (1. / 1.1_f32.hypot(0.05)).acos();
        blocked(
            crossing(opening(), begin, end, &obb),
            0.5 - first / FRAC_PI_2,
        );
        let capsule = Capsule::new_x(1., 0.1);
        blocked(
            crossing(opening(), begin, end, &capsule),
            0.5 - 0.9_f32.acos() / FRAC_PI_2,
        );
        let child = at(1., 0., 0.);
        blocked(
            crossing_local(opening(), begin, end, &Ball::new(0.1), child),
            0.5 - 0.9_f32.acos() / FRAC_PI_2,
        );
    }

    #[test]
    fn flush_sliding_is_allowed_but_overhanging_material_cannot_switch() {
        let capsule = Capsule::new_y(0.5, 0.25);
        let local = at(0., -0.25, 0.);
        let travel =
            |from, to| crossing_local(opening(), at(0., 0., from), at(0., 0., to), &capsule, local);
        assert_eq!(travel(-1., 1.), Outcome::Cross(0.5));
        assert_eq!(travel(0., -1.), Outcome::Clear);
        assert_eq!(travel(0., 0.), Outcome::Clear);
        assert_eq!(travel(0., 1.), Outcome::Cross(0.));
        let obb = Cuboid::new(Vec3::splat(0.2));
        blocked(
            crossing_local(
                opening(),
                at(0., 0., -0.1),
                at(0., 0., 0.1),
                &obb,
                at(0.95, 0., 0.8),
            ),
            0.5,
        );
    }

    #[test]
    fn endpoint_roundoff_does_not_turn_parallel_drift_into_transit() {
        let ball = Ball::new(0.1);
        let run = |a, b| crossing(opening(), at(-0.1, 0., a), at(0.1, 0., b), &ball);
        assert_eq!(run(-0.1, -1e-7), Outcome::Cross(1.));
        assert_eq!(run(1e-7, 0.1), Outcome::Cross(0.));
        assert_eq!(run(-1e-7, -5e-8), Outcome::Clear);
        assert_eq!(run(0., 0.), Outcome::Clear);
        assert_eq!(run(-1e-5, 1e-5), Outcome::Cross(0.5));
    }

    #[test]
    fn translating_pair_first_enters_the_prism_after_full_shape_overlap() {
        let lip = Opening3 {
            half: [0.7; 2].into(),
            ..opening()
        };
        let c = ColliderBuilder::cuboid(0.3, 0.2, 0.3).build();
        let pair = |velocity| {
            let path =
                |z| NonlinearRigidMotion::new(at(-2., 0., z), Vec3::ZERO, velocity, Vec3::ZERO);
            prism_entry(lip, &path(-0.2), &c, &path(0.2), &c).unwrap()
        };
        let t = pair(3. * Vec3::X).unwrap();
        assert!((t - 1. / 3.).abs() < 1e-5, "{t}");
        // Each tangent interval overlaps at a different time.
        assert!(pair(Vec3::new(1.5, 3., 0.)).is_none());
        assert!(pair(Vec3::NEG_X).is_none());
    }

    #[test]
    fn tangent_spheres_enter_at_the_manifold_point_after_their_boxes() {
        let c = ColliderBuilder::ball(0.2).build();
        let path =
            |z| NonlinearRigidMotion::new(at(-2., 0., z), Vec3::ZERO, 3. * Vec3::X, Vec3::ZERO);
        let t = prism_entry(opening(), &path(-0.2), &c, &path(0.2), &c)
            .unwrap()
            .unwrap();
        assert!((t - 1. / 3.).abs() < 1e-5, "{t}");
    }

    #[test]
    fn contact_offset_stays_lip_local_before_world_rounding() {
        let a = ColliderBuilder::ball(0.375).build();
        let b = ColliderBuilder::ball(0.25).build();
        for origin in [0., 65536.] {
            let lip = Opening3 {
                centre: [origin, 0., 0.].into(),
                ..opening()
            };
            let path = |x, z| {
                NonlinearRigidMotion::new(
                    at(origin + x, 0., z),
                    Vec3::ZERO,
                    3. * Vec3::X,
                    Vec3::ZERO,
                )
            };
            let t = prism_entry(lip, &path(-2., -0.25), &a, &path(-1.625, 0.25), &b)
                .unwrap()
                .unwrap();
            // The contact is 0.375 * 0.6 metres ahead of the first centre.
            assert!((t - 0.775 / 3.).abs() < 1e-5, "{t}");
        }
    }

    #[test]
    fn tilted_faces_exclude_an_early_corner_despite_overlapping_aabbs() {
        let c = ColliderBuilder::cuboid(0.4, 0.4, 0.3).build();
        let path = |z| {
            NonlinearRigidMotion::new(
                Pose::from_parts(Vec3::new(1.5, 1.5, z), Quat::from_rotation_z(FRAC_PI_4)),
                Vec3::ZERO,
                Vec3::new(-1., -1., 0.),
                Vec3::ZERO,
            )
        };
        let t = prism_entry(opening(), &path(-0.2), &c, &path(0.2), &c)
            .unwrap()
            .unwrap();
        let expected = 0.5 - 0.4 / 2_f32.sqrt();
        assert!((t - expected).abs() < 1e-5, "{t} vs {expected}");
    }

    #[test]
    fn prism_cut_bounds_an_orbiting_offset_even_without_linear_motion() {
        let c = ColliderBuilder::ball(0.2).build();
        let path =
            |z| NonlinearRigidMotion::new(at(-2., 0., z), Vec3::X, Vec3::ZERO, Vec3::Z * FRAC_PI_2);
        let t = prism_entry(opening(), &path(-0.1), &c, &path(0.1), &c)
            .unwrap()
            .unwrap();
        assert!(t > 0. && t < 0.2_f32.acos() / FRAC_PI_2);
    }

    #[test]
    fn offset_com_pivot_crosses_before_its_chord() {
        let com = 0.3 * Vec3::X;
        let start = at(-0.3, 0., -0.15);
        let end = Pose::from_parts(Vec3::new(0., 0., 0.15), Quat::from_rotation_y(FRAC_PI_2));
        let local = Pose::from_translation(com);
        let shape = Ball::new(0.25);
        let Outcome::Cross(t) = crossing_com(opening(), start, end, &shape, local, com) else {
            panic!()
        };
        assert!((t - 1. / 3.).abs() < 1e-6);
        assert_eq!(
            crossing_local(opening(), start, end, &shape, local),
            Outcome::Cross(0.5)
        );
    }

    #[test]
    fn pivot_can_pass_the_plane_and_return_between_two_inside_poses() {
        let com = -0.4 * Vec3::Z;
        let pose = |angle| {
            let q = Quat::from_rotation_y(angle);
            Pose::from_parts(-0.32 * Vec3::Z - q * com, q)
        };
        let (start, end) = (pose(-FRAC_PI_4), pose(FRAC_PI_4));
        assert!(start.translation.z < 0. && end.translation.z < 0.);
        let outcome = crossing_com(
            opening(),
            start,
            end,
            &Ball::new(0.35),
            Pose::from_translation(com),
            com,
        );
        let Outcome::Cross(t) = outcome else {
            panic!("{outcome:?}")
        };
        let expected = 0.5 - 0.8_f32.acos() / FRAC_PI_2;
        assert!((t - expected).abs() < 1e-6, "{t} vs {expected}");
    }

    #[test]
    fn pivot_tangent_at_the_end_of_a_turn_keeps_its_owner() {
        let com = -0.25 * Vec3::Z;
        let q = Quat::from_rotation_y(-FRAC_PI_4);
        let start = Pose::from_parts(com - q * com, q);
        assert_eq!(
            crossing_com(
                opening(),
                start,
                Pose::IDENTITY,
                &Ball::new(0.3),
                Pose::from_translation(com),
                com,
            ),
            Outcome::Clear
        );
    }

    #[test]
    fn tilted_pivot_time_matches_parry_motion() {
        let q = Quat::from_rotation_y(0.4) * Quat::from_rotation_x(-0.7);
        let com = Vec3::new(-0.17, 0.05, -0.12);
        let start = Pose::from_parts(Vec3::new(1.5, 0.7, -0.2), q);
        let path = NonlinearRigidMotion::new(
            start,
            com,
            q * Vec3::new(0.1, 0.2, 2.1),
            Vec3::new(0.2, 0.8, -0.5).normalize() * 1.8,
        );
        let expected = 0.39;
        let mouth = Opening3 {
            centre: path
                .position_at_time(expected)
                .translation
                .to_array()
                .into(),
            right: (q * Vec3::X).to_array().into(),
            up: (q * Vec3::Y).to_array().into(),
            normal: (q * Vec3::Z).to_array().into(),
            ..opening()
        };
        let outcome = crossing_com(
            mouth,
            start,
            path.position_at_time(1.),
            &Capsule::new_y(0.1, 0.08),
            Pose::from_parts(com, q),
            com,
        );
        let Outcome::Cross(t) = outcome else {
            panic!("{outcome:?}")
        };
        assert!((t - expected).abs() < 1e-6, "{t} vs {expected}");
    }

    #[test]
    fn unknown_is_neither_clear_nor_a_late_hit() {
        let from = at(1., 0., -1.);
        let to = at(1., 0., 0.);
        let ball = Ball::new(0.1);
        let sweep = Sweep::new(opening(), from, to, &ball, Pose::IDENTITY, Vec3::ZERO).unwrap();
        assert_eq!(sweep.first_event(2), Outcome::Unknown);
        blocked(sweep.first_event(256), 0.9);
        assert_eq!(
            crossing(opening(), from, to, &Cylinder::new(0.1, 0.1)),
            Outcome::Unknown
        );
        assert_eq!(
            crossing(opening(), at(f32::NAN, 0., 0.), to, &ball),
            Outcome::Unknown
        );
    }

    #[test]
    fn unsupported_envelopes_only_certify_disjoint_sweeps() {
        let shape = Cylinder::new(0.2, 0.2);
        let travel = |x, offset| {
            crossing_local(
                opening(),
                at(x, 0., -1.),
                at(x, 0., 1.),
                &shape,
                at(offset, 0., 0.),
            )
        };
        assert_eq!(travel(3., 0.), Outcome::Clear);
        assert_eq!(travel(3., -3.), Outcome::Unknown);
        assert_eq!(travel(0., 3.), Outcome::Unknown);
        assert_eq!(travel(0., 0.), Outcome::Unknown);

        let turn = |z, offset, rate| {
            let pose = at(0., 0., z);
            crossing_moving(
                opening(),
                turning(Vec3::X * rate),
                Side::A,
                0.,
                1. / 60.,
                pose,
                pose,
                &shape,
                at(0., 0., offset),
                Vec3::ZERO,
            )
        };
        assert_eq!(turn(-0.22, 0., 10.), Outcome::Clear);
        assert_eq!(turn(-0.22, 0.02, 10.), Outcome::Unknown);
        assert_eq!(turn(-0.22, 0., 170.), Outcome::Unknown);
        assert_eq!(turn(0., -0.3, 10.), Outcome::Unknown);

        let a = ColliderBuilder::cylinder(0.2, 0.2).build();
        let b = ColliderBuilder::ball(0.2).build();
        let entry = |x, depth: f32| {
            let path = |z| NonlinearRigidMotion::new(at(x, 0., z), Vec3::ZERO, Vec3::Y, Vec3::ZERO);
            prism_entry(opening(), &path(-depth), &a, &path(depth), &b)
        };
        assert_eq!(entry(3., 0.1), Ok(None));
        assert_eq!(entry(0., 3.), Ok(None));
        assert!(entry(0., 0.1).is_err());
    }
}
