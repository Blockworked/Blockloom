// Closed contact, positive-volume overlap and unresolved proximity have distinct outcomes.
use crate::space::{LIMIT, Leaf, Pose, Result, Role, Shape, Solid, Space, Turn, rotation_product};
use glam::{DMat3, DMat4, DVec3, DVec4};
use std::fmt;

#[cfg(test)]
mod envelope_tests;
mod whole;

const GUARD: f64 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sweep {
    Clear,
    Touch,
    Interior,
    Unknown,
}

impl Sweep {
    pub fn blocks(self) -> bool {
        matches!(self, Self::Interior | Self::Unknown)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub moving: String,
    pub other: String,
    pub kind: Sweep,
}

impl fmt::Display for Hit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} / {}: {:?}", self.moving, self.other, self.kind)
    }
}

#[derive(Clone, Copy)]
struct Time(i64, i64);

impl Time {
    fn before(self, other: Self) -> bool {
        self.0 * other.1 < other.0 * self.1
    }
}

fn integral(p: DVec4) -> bool {
    p.abs().max_element() <= 8. * LIMIT && p.round() == p
}

fn cardinal(basis: DMat4) -> bool {
    basis
        .to_cols_array()
        .iter()
        .all(|v| *v == 0. || v.abs() == 1.)
}

// Exact for whole cm and signed permutation frames. Positive denominators,
// operands under 2 million. Grazing a closed slab never implies penetration.
fn slabs(gap: DVec4, delta: DVec4, extent: DVec4, n: usize) -> Sweep {
    let (mut enter, mut exit) = (Time(0, 1), Time(1, 1));
    let mut tangent = false;
    for i in 0..n {
        let (g, d, r) = (gap[i] as i64, delta[i] as i64, extent[i] as i64);
        if d == 0 {
            if g.abs() > r {
                return Sweep::Clear;
            }
            tangent |= g.abs() == r;
            continue;
        }
        let forward = g * d.signum();
        let lo = Time(forward - r, d.abs());
        let hi = Time(forward + r, d.abs());
        if enter.before(lo) {
            enter = lo;
        }
        if hi.before(exit) {
            exit = hi;
        }
        if exit.before(enter) {
            return Sweep::Clear;
        }
    }
    if tangent || !enter.before(exit) {
        Sweep::Touch
    } else {
        Sweep::Interior
    }
}

fn cross(a: DVec4, b: DVec4, c: DVec4) -> DVec4 {
    let mut n = DVec4::ZERO;
    for i in 0..4 {
        let minor = |v: DVec4| DVec3::new(v[(i + 1) % 4], v[(i + 2) % 4], v[(i + 3) % 4]);
        n[i] = DMat3::from_cols(minor(a), minor(b), minor(c)).determinant()
            * if i % 2 == 0 { 1. } else { -1. };
    }
    n
}

// Facet normals of the Minkowski difference include mixed triples.
// Any separating axis is also a lower bound for rotational subdivision.
fn axes(a: DMat4, b: DMat4, mut visit: impl FnMut(DVec4) -> bool) {
    for m in [a, b] {
        for v in m.to_cols_array_2d() {
            if visit(DVec4::from_array(v)) {
                return;
            }
        }
    }
    if cardinal(a) && cardinal(b) {
        return;
    }
    for (m, n) in [(a, b), (b, a)] {
        for i in 0..4 {
            for j in i + 1..4 {
                for k in 0..4 {
                    let normal = cross(m.col(i), m.col(j), n.col(k));
                    if normal.length_squared() > 1e-20 && visit(normal.normalize()) {
                        return;
                    }
                }
            }
        }
    }
}

impl Solid {
    pub fn support(self, axis: DVec4) -> f64 {
        match self.shape {
            Shape::Box { half } => (self.pose.basis.transpose() * axis).abs().dot(half),
            Shape::Ball { radius } => radius * axis.length(),
        }
    }

    /// A straight point path, with its own time separate from W.
    pub fn segment(self, start: DVec4, delta: DVec4) -> Result<Sweep> {
        for p in [start, start + delta] {
            Pose {
                at: p,
                ..Pose::IDENTITY
            }
            .check()?;
        }
        self.pose.check()?;
        self.shape.check()?;
        let exact = [start, delta, self.pose.at].into_iter().all(integral);
        match self.shape {
            Shape::Box { half } => {
                let point = Solid {
                    pose: Pose {
                        at: start,
                        ..Pose::IDENTITY
                    },
                    shape: Shape::Box { half: DVec4::ZERO },
                };
                Ok(boxes(point, self, delta, DVec4::ZERO, half, 4, exact))
            }
            Shape::Ball { radius } => Ok(round(
                start - self.pose.at,
                delta,
                DVec4::ZERO,
                radius,
                exact,
            )),
        }
    }
}

fn boxes(a: Solid, b: Solid, delta: DVec4, ea: DVec4, eb: DVec4, n: usize, exact: bool) -> Sweep {
    let gap = b.pose.at - a.pose.at;
    let (u, v) = (a.pose.basis, b.pose.basis);
    if exact && cardinal(u) && cardinal(v) && [gap, delta, ea, eb].into_iter().all(integral) {
        return slabs(gap, delta, (u * ea).abs() + (v * eb).abs(), n);
    }
    if n == 3 {
        return Sweep::Unknown;
    }
    let (mut lo, mut hi) = ([0_f64; 2], [1_f64; 2]);
    axes(u, v, |axis| {
        let r = a.support(axis) + b.support(axis);
        let (g, d) = (gap.dot(axis), delta.dot(axis));
        for (i, width) in [r + GUARD, r - GUARD].into_iter().enumerate() {
            if d.abs() < 1e-12 {
                if g.abs() > width {
                    hi[i] = -1.;
                }
            } else {
                let start = (g * d.signum() - width) / d.abs();
                let end = (g * d.signum() + width) / d.abs();
                lo[i] = lo[i].max(start);
                hi[i] = hi[i].min(end);
            }
        }
        lo[0] > hi[0]
    });
    if lo[0] > hi[0] {
        Sweep::Clear
    } else if lo[1] < hi[1] {
        Sweep::Interior
    } else {
        Sweep::Unknown
    }
}

// Squared distance from a segment to a box is quadratic between face
// crossings. Zero half extents give the ball vs ball case.
fn round(p: DVec4, d: DVec4, half: DVec4, radius: f64, exact: bool) -> Sweep {
    if exact && radius.fract() == 0. && [p, d, half].into_iter().all(integral) {
        return whole::rounded(p, d, half, radius);
    }
    let mut cuts = vec![0., 1.];
    for i in 0..4 {
        if d[i] != 0. {
            for side in [-half[i], half[i]] {
                let t = (side - p[i]) / d[i];
                if t > 0. && t < 1. {
                    cuts.push(t);
                }
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    let mut min = f64::INFINITY;
    for interval in cuts.windows(2) {
        let (lo, hi) = (interval[0], interval[1]);
        let q = p + d * ((lo + hi) * 0.5);
        let mut speed = d;
        let mut offset = p;
        for i in 0..4 {
            if q[i].abs() <= half[i] {
                speed[i] = 0.;
                offset[i] = 0.;
            } else {
                offset[i] -= half[i] * q[i].signum();
            }
        }
        let t = if speed.length_squared() > 0. {
            (-offset.dot(speed) / speed.length_squared()).clamp(lo, hi)
        } else {
            lo
        };
        min = min.min(((p + d * t).abs() - half).max(DVec4::ZERO).length());
    }
    if min > radius + GUARD {
        Sweep::Clear
    } else if min < radius - GUARD {
        Sweep::Interior
    } else {
        Sweep::Unknown
    }
}

pub fn sweep(a: Solid, da: DVec4, b: Solid, db: DVec4) -> Sweep {
    for (body, shift) in [(a, da), (b, db)] {
        if body.pose.check().is_err()
            || body.shape.check().is_err()
            || !shift.is_finite()
            || (body.pose.at + shift).abs().max_element() > LIMIT
        {
            return Sweep::Unknown;
        }
    }
    let d = da - db;
    let p = a.pose.at - b.pose.at;
    let exact = [a.pose.at, b.pose.at, da, db].into_iter().all(integral);
    match (a.shape, b.shape) {
        (Shape::Box { half: ea }, Shape::Box { half: eb }) => boxes(a, b, d, ea, eb, 4, exact),
        (Shape::Ball { radius: r }, Shape::Ball { radius: s }) => round(
            p,
            d,
            DVec4::ZERO,
            r + s,
            exact && r.fract() == 0. && s.fract() == 0.,
        ),
        (Shape::Ball { radius }, Shape::Box { half }) => {
            let m = b.pose.basis.transpose();
            round(m * p, m * d, half, radius, exact && cardinal(m))
        }
        _ => sweep(b, db, a, da),
    }
}

fn separation(a: Solid, b: Solid) -> f64 {
    let p = a.pose.at - b.pose.at;
    match (a.shape, b.shape) {
        (Shape::Box { .. }, Shape::Box { .. }) => {
            let mut best = f64::NEG_INFINITY;
            axes(a.pose.basis, b.pose.basis, |axis| {
                best = best.max(p.dot(axis).abs() - a.support(axis) - b.support(axis));
                false
            });
            best
        }
        (Shape::Ball { radius: r }, Shape::Ball { radius: s }) => p.length() - r - s,
        (Shape::Ball { radius }, Shape::Box { half }) => {
            ((b.pose.basis.transpose() * p).abs() - half)
                .max(DVec4::ZERO)
                .length()
                - radius
        }
        _ => separation(b, a),
    }
}

#[derive(Clone, Copy)]
pub struct Motion {
    pub shift: DVec4,
    pub turn: Option<Turn>,
    pub local: bool,
}

impl Motion {
    pub fn slide(shift: DVec4) -> Self {
        Self {
            shift,
            turn: None,
            local: false,
        }
    }

    pub fn pose(self, root: Pose, t: f64) -> Pose {
        let rotation = self.turn.map_or(DMat4::IDENTITY, |turn| turn.at(t));
        Pose {
            at: root.at + self.shift * t,
            basis: if rotation == DMat4::IDENTITY {
                root.basis
            } else if self.local {
                rotation_product(root.basis * rotation)
            } else {
                rotation_product(rotation * root.basis)
            },
        }
    }

    fn speed(self, leaf: Leaf<'_>) -> f64 {
        let reach = leaf.relative.at.length() + leaf.solid.shape.radius();
        // Allow for the admitted roundoff in each ancestor's basis.
        self.shift.length() + self.turn.map_or(0., Turn::radians) * reach * (1. + 1e-9)
    }

    fn sample(self, leaf: Leaf<'_>, t: f64) -> Solid {
        Solid {
            pose: self.pose(leaf.root.local, t).compose(leaf.relative),
            ..leaf.solid
        }
    }
}

// A rejection test only. Keep the fixed component of each child's offset.
// Its orbit and every corner fit inside a ball travelling with the root.
struct Envelope {
    min: DVec4,
    max: DVec4,
}

impl Envelope {
    fn new(leaf: Leaf<'_>, motion: Motion) -> Self {
        let (center, extent) = if let Some(turn) = motion.turn {
            let root = leaf.root.local;
            let offset = if motion.local {
                leaf.relative.at
            } else {
                root.basis * leaf.relative.at
            };
            let fixed = turn.fixed(offset);
            let center = if motion.local {
                root.point(fixed)
            } else {
                root.at + fixed
            };
            let radius = offset.distance(fixed) + leaf.solid.shape.radius();
            (center, DVec4::splat(radius))
        } else {
            let extent = DVec4::AXES.map(|axis| leaf.solid.support(axis));
            (leaf.solid.pose.at, DVec4::from_array(extent))
        };
        // Pad outward for composed basis error and polar correction at the chart limit.
        let extent = extent + DVec4::splat(0.001);
        let end = center + motion.shift;
        Self {
            min: center.min(end) - extent,
            max: center.max(end) + extent,
        }
    }

    fn disjoint(&self, other: &Self) -> bool {
        self.max.cmplt(other.min).any() || other.max.cmplt(self.min).any()
    }
}

// Midpoint gap must cover the entire interval's motion of both bodies.
// Ambiguity or work exhaustion never licenses the requested turn.
fn rotating(a: Leaf<'_>, ma: Motion, b: Leaf<'_>, mb: Motion, budget: &mut usize) -> Sweep {
    let speed = ma.speed(a) + mb.speed(b);
    let mut intervals = vec![(0.5, 0.5)];
    while let Some((t, h)) = intervals.pop() {
        if *budget == 0 {
            return Sweep::Unknown;
        }
        *budget -= 1;
        let gap = separation(ma.sample(a, t), mb.sample(b, t));
        if gap > h * speed + GUARD {
            continue;
        }
        if gap < -GUARD {
            return Sweep::Interior;
        }
        if h < 1e-5 {
            return Sweep::Unknown;
        }
        intervals.extend([(t + h * 0.5, h * 0.5), (t - h * 0.5, h * 0.5)]);
    }
    Sweep::Clear
}

pub(crate) fn comparison(a: Solid, b: Solid, relative: DVec4) -> Sweep {
    let (Shape::Box { half: ha }, Shape::Box { half: hb }) = (a.shape, b.shape) else {
        return Sweep::Unknown;
    };
    if [a, b]
        .iter()
        .any(|s| s.pose.at.w.abs() > s.support(DVec4::W))
    {
        return Sweep::Clear;
    }
    boxes(a, b, relative, ha, hb, 3, true)
}

impl Space {
    pub fn check_comparison(&self) -> Result<()> {
        for leaf in self.leaves()? {
            let s = leaf.solid;
            if !matches!(s.shape, Shape::Box {half} if integral(half))
                || !cardinal(s.pose.basis)
                || !integral(s.pose.at)
                || (leaf.root.role == Role::Moving && s.pose.at.w != 0.)
            {
                return Err(
                    "3D comparison: use cardinal whole cm boxes and center movers on W=0".into(),
                );
            }
        }
        Ok(())
    }

    // All prescribed motions share one interval. A compound is keyed by
    // its root, but every distinct child is tested before accepting a move.
    pub fn attempt(
        &mut self,
        moves: &[(String, Motion)],
        flat: bool,
        commit: bool,
    ) -> Result<Option<Hit>> {
        if flat {
            self.check_comparison()?;
        }
        let leaves = self.leaves()?;
        let mut candidate = self.clone();
        let mut motions = std::collections::BTreeMap::new();
        for (id, m) in moves {
            let i = self.find(id)?;
            let node = &self.nodes[i];
            if !node.parent.is_empty()
                || node.role != Role::Moving
                || motions.insert(node.id.as_str(), *m).is_some()
            {
                return Err("Invalid motion: choose each moving root once".into());
            }
            if flat && (m.turn.is_some() || m.shift.w != 0. || !integral(m.shift)) {
                return Err("3D comparison: translate only in whole cm along XYZ".into());
            }
            let pose = m.pose(node.local, 1.);
            pose.check()?;
            candidate.nodes[i].local = pose;
        }
        candidate.leaves()?;
        let motion = |l: Leaf<'_>| motions.get(l.root.id.as_str()).copied();
        let stationary = Motion::slide(DVec4::ZERO);
        let envelopes = motions.values().any(|m| m.turn.is_some()).then(|| {
            leaves
                .iter()
                .map(|&l| Envelope::new(l, motion(l).unwrap_or(stationary)))
                .collect::<Vec<_>>()
        });
        let mut touch = None;
        let mut budget = 4096;
        for (i, &a) in leaves.iter().enumerate() {
            let Some(ma) = motion(a) else { continue };
            if ma.turn.is_some() {
                let root = a.root.local.at;
                let farthest = root.abs().max((root + ma.shift).abs()).max_element();
                if farthest + root.distance(a.solid.pose.at) > LIMIT {
                    return Err(
                        "Child may leave the chart: move the root closer to the origin".into(),
                    );
                }
            }
            for (j, &b) in leaves.iter().enumerate() {
                if a.root.id == b.root.id
                    || b.root.role == Role::Sensor
                    || (j < i && motion(b).is_some())
                {
                    continue;
                }
                let mb = motion(b).unwrap_or(stationary);
                let kind = if flat {
                    comparison(a.solid, b.solid, ma.shift - mb.shift)
                } else if ma.turn.is_some() || mb.turn.is_some() {
                    if envelopes.as_ref().is_some_and(|e| e[i].disjoint(&e[j])) {
                        continue;
                    }
                    rotating(a, ma, b, mb, &mut budget)
                } else {
                    sweep(a.solid, ma.shift, b.solid, mb.shift)
                };
                if kind == Sweep::Clear {
                    continue;
                }
                let hit = Hit {
                    moving: a.node.id.clone(),
                    other: b.node.id.clone(),
                    kind,
                };
                if kind.blocks() {
                    return Ok(Some(hit));
                }
                touch = Some(hit);
            }
        }
        if commit {
            *self = candidate;
        }
        Ok(touch)
    }
}
