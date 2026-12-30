//! Sound ranges for density nodes over a box of cells, so open sky above a
//! column can be proven without generating the pages between it and the sky.
//!
//! Every node is over-approximated: a range may be loose but never misses a
//! value the node can take. A box may run to infinity on y.

use super::positions::Core;
use super::{Cache, Cell, Cells, D, Fbm, Graph, Id, M, Near, Plan, curve};
use std::sync::Arc;

/// The values a node can take, low to high.
type Span = (f64, f64);
/// A box of points, one span an axis.
type Region = [Span; 3];

/// Room for rounding where a node divides.
const SLACK: f64 = 1e-6;
/// Pages a proof may skip at once before it shortens its reach.
const FIRST_STEP: i64 = 32;

/// The widest box, in cells, a cell node looks for points around.
const MAX_PROOF: f64 = 4096.0;

const ALL: Span = (f64::NEG_INFINITY, f64::INFINITY);

fn tidy(s: Span) -> Span {
    if s.0.is_nan() || s.1.is_nan() || s.0 > s.1 {
        ALL
    } else {
        s
    }
}

/// A sum rounded outward: an end moves one step when rounding moved it, so
/// exact ends such as a step node's zero stay exact.
fn sum(a: f64, b: f64, up: bool) -> f64 {
    let s = a + b;
    if !s.is_finite() {
        return s;
    }
    let bb = s - a;
    let err = (a - (s - bb)) + (b - bb);
    match (err == 0.0, up) {
        (true, _) => s,
        (false, true) => s.next_up(),
        (false, false) => s.next_down(),
    }
}

fn add(a: Span, b: Span) -> Span {
    tidy((sum(a.0, b.0, false), sum(a.1, b.1, true)))
}

fn neg(a: Span) -> Span {
    (-a.1, -a.0)
}

fn mul(a: Span, b: Span) -> Span {
    // Zero times anything is zero here: the end stands for a value the node
    // really takes, and that value times a finite one stays finite.
    let m = |x: f64, y: f64| if x == 0.0 || y == 0.0 { 0.0 } else { x * y };
    let p = [m(a.0, b.0), m(a.0, b.1), m(a.1, b.0), m(a.1, b.1)];
    let exact = |x: f64, y: f64, p: f64| !p.is_finite() || p == 0.0 || x.mul_add(y, -p) == 0.0;
    let pairs = [(a.0, b.0), (a.0, b.1), (a.1, b.0), (a.1, b.1)];
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for ((x, y), p) in pairs.into_iter().zip(p) {
        let sure = exact(x, y, p);
        lo = lo.min(if sure { p } else { p.next_down() });
        hi = hi.max(if sure { p } else { p.next_up() });
    }
    tidy((lo, hi))
}

/// One step wider at each end that is not 0, for steps that round on
/// their own.
fn widen(s: Span) -> Span {
    let lo = if s.0 == 0.0 { 0.0 } else { s.0.next_down() };
    let hi = if s.1 == 0.0 { 0.0 } else { s.1.next_up() };
    (lo, hi)
}

fn union(a: Span, b: Span) -> Span {
    (a.0.min(b.0), a.1.max(b.1))
}

impl Fbm {
    /// The largest value this noise can reach either side of zero.
    fn bound(&self) -> f64 {
        let (mut amp, mut total, mut norm) = (1.0f64, 0.0, 0.0);
        for _ in 0..self.octaves {
            total += amp.abs();
            norm += amp;
            amp *= self.persistence;
        }
        let b = (total / norm.max(1e-9)) * (1.0 + SLACK);
        if b.is_nan() { f64::INFINITY } else { b }
    }
}

/// Ranges for one proof. Every node has one path, so none are kept.
struct Spans<'a> {
    g: &'a Graph,
    /// The point `anchor` nodes measure from, as evaluation keeps it.
    anchor: Option<[f64; 3]>,
    /// Set for one column: where it is, and its values that don't read y.
    column: Option<([f64; 3], &'a mut Cache)>,
    /// Over a box, the last range of each node that doesn't read y, by the
    /// x and z it was read over and the anchor it was measured from.
    level: Vec<Option<(Level, Span)>>,
    /// The points cell nodes found over a box, by node and x and z.
    cores: Vec<(Id, [Span; 2], Arc<[Core]>)>,
}

type Level = ([Span; 2], Option<[f64; 3]>);

/// What a stretch of one column is proven to be.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Proof {
    /// No domain is solid. `bare` when no material fills the air either.
    Air { bare: bool },
    /// One domain owns every cell.
    Solid(usize),
    /// Every earlier domain is air throughout the stretch.
    SampleFrom(usize),
}

impl Spans<'_> {
    fn of(&mut self, id: Id, r: Region) -> Span {
        if let Some((at, cache)) = &mut self.column {
            if !self.g.depends_y[id] {
                let v = self.g.eval(id, *at, cache);
                return tidy((v, v));
            }
            return tidy(self.raw(id, r));
        }
        if self.g.depends_y[id] {
            return tidy(self.raw(id, r));
        }
        let level = ([r[0], r[2]], self.anchor);
        if let Some((_, s)) = self.level[id].filter(|(at, _)| *at == level) {
            return s;
        }
        let s = tidy(self.raw(id, r));
        self.level[id] = Some((level, s));
        s
    }

    /// `of` for a child read somewhere else: `to` moves the column's point
    /// just as evaluation does.
    fn moved(&mut self, id: Id, r: Region, to: impl Fn([f64; 3]) -> [f64; 3]) -> Span {
        let Some((at, _)) = &mut self.column else {
            return self.of(id, r);
        };
        let from = *at;
        *at = to(from);
        let s = self.of(id, r);
        if let Some((at, _)) = &mut self.column {
            *at = from;
        }
        s
    }

    /// Measures `anchor` nodes from `at` while reading a child.
    fn anchored(&mut self, id: Id, r: Region, at: [f64; 3]) -> Span {
        let outer = self.anchor.replace(at);
        let kept = self
            .column
            .as_mut()
            .map(|(_, cache)| cache.anchor.replace(at));
        let s = self.of(id, r);
        self.anchor = outer;
        if let (Some((_, cache)), Some(kept)) = (&mut self.column, kept) {
            cache.anchor = kept;
        }
        s
    }

    fn raw(&mut self, id: Id, r: Region) -> Span {
        let g = self.g;
        match &g.d[id] {
            D::Constant(v) => (*v, *v),
            D::X => r[0],
            D::Y => r[1],
            D::Z => r[2],
            D::BaseHeight(base, distance) => {
                if *distance {
                    add(r[1], (-base, -base))
                } else {
                    (*base, *base)
                }
            }
            D::Noise2(f) | D::Noise3(f) => {
                let b = f.bound();
                (-b, b)
            }
            D::Corridor(c) => c.span(r[0], r[2]),
            D::Cell2 { jitter, value, .. } => {
                if *value {
                    (-1.0, 1.0)
                } else {
                    // The nearest point is no farther than the cell's own.
                    (
                        0.0,
                        std::f64::consts::SQRT_2 * (0.5 + jitter.abs() / 2.0) + SLACK,
                    )
                }
            }
            D::Sum(inputs) => inputs
                .iter()
                .fold((0.0, 0.0), |s, i| add(s, self.of(*i, r))),
            D::Multiply(inputs) => inputs
                .iter()
                .fold((1.0, 1.0), |s, i| mul(s, self.of(*i, r))),
            D::Min(inputs) => inputs.iter().fold((f64::MAX, f64::MAX), |s, i| {
                let v = self.of(*i, r);
                (s.0.min(v.0), s.1.min(v.1))
            }),
            D::Max(inputs) => inputs.iter().fold((f64::MIN, f64::MIN), |s, i| {
                let v = self.of(*i, r);
                (s.0.max(v.0), s.1.max(v.1))
            }),
            D::Abs(i) => {
                let v = self.of(*i, r);
                if v.0 >= 0.0 {
                    v
                } else if v.1 <= 0.0 {
                    neg(v)
                } else {
                    (0.0, (-v.0).max(v.1))
                }
            }
            D::Pow(i, e) => {
                let v = self.of(*i, r);
                let f = |v: f64| v.signum() * v.abs().powf(*e);
                if *e > 0.0 {
                    // Rising everywhere, so the ends bound it.
                    widen((f(v.0), f(v.1)))
                } else if v.0 > 0.0 || v.1 < 0.0 {
                    // One side of zero: falling there, so the ends still do.
                    let (a, b) = (f(v.0), f(v.1));
                    widen((a.min(b), a.max(b)))
                } else if *e == 0.0 {
                    (-1.0, 1.0)
                } else {
                    ALL
                }
            }
            D::Clamp(i, lo, hi) => {
                let v = self.of(*i, r);
                (v.0.max(*lo).min(*hi), v.1.max(*lo).min(*hi))
            }
            D::Normalize(i, [a, b, to_a, to_b]) => {
                let v = self.of(*i, r);
                let k = (to_b - to_a) / (b - a);
                if !k.is_finite() {
                    return ALL;
                }
                let s = add(mul(add(v, (-a, -a)), (k, k)), (*to_a, *to_a));
                // Room for the order the real division rounds in.
                let e = SLACK * (1.0 + s.0.abs().max(s.1.abs()));
                (s.0 - e, s.1 + e)
            }
            D::Curve(i, points) => {
                let v = self.of(*i, r);
                // Straight between knots, so the extremes sit at the ends or
                // at a knot between them.
                let mut s = (curve(points, v.0), curve(points, v.0));
                s = union(s, (curve(points, v.1), curve(points, v.1)));
                for (x, y) in points {
                    if v.0 < *x && *x < v.1 {
                        s = union(s, (*y, *y));
                    }
                }
                // Interpolation can land a step past a knot.
                widen(s)
            }
            D::Select(cond, then, other) => {
                let c = self.of(*cond, r);
                if c.0 > 0.0 || c.1 < 0.0 {
                    self.of(*then, r)
                } else if c == (0.0, 0.0) {
                    self.of(*other, r)
                } else {
                    union(self.of(*then, r), self.of(*other, r))
                }
            }
            D::Less(a, b) => {
                let (a, b) = (self.of(*a, r), self.of(*b, r));
                if a.1 < b.0 {
                    (1.0, 1.0)
                } else if a.0 >= b.1 {
                    (0.0, 0.0)
                } else {
                    (0.0, 1.0)
                }
            }
            D::Greater(a, b) => {
                let (a, b) = (self.of(*a, r), self.of(*b, r));
                if a.0 > b.1 {
                    (1.0, 1.0)
                } else if a.1 <= b.0 {
                    (0.0, 0.0)
                } else {
                    (0.0, 1.0)
                }
            }
            D::Mix(a, b, t) => {
                let (a, b, t) = (self.of(*a, r), self.of(*b, r), self.of(*t, r));
                add(a, mul(add(b, neg(a)), t))
            }
            D::Scale(i, s) => {
                let r = [0, 1, 2].map(|a| mul(r[a], (s[a], s[a])));
                self.moved(*i, r, |[x, y, z]| [x * s[0], y * s[1], z * s[2]])
            }
            D::Offset(i, o) => {
                let r = [0, 1, 2].map(|a| add(r[a], (o[a], o[a])));
                self.moved(*i, r, |[x, y, z]| [x + o[0], y + o[1], z + o[2]])
            }
            D::YOverride(i, v) => self.of(*i, [r[0], (*v, *v), r[2]]),
            D::Warp(i, f, strength) => {
                let w = f.bound() * strength.abs();
                let wide = |s: Span| add(s, (-w, w));
                self.moved(*i, [wide(r[0]), r[1], wide(r[2])], |[x, y, z]| {
                    let dx = f.sample(x, None, z) * strength;
                    let dz = f.sample(x + 517.0, None, z - 211.0) * strength;
                    [x + dx, y, z + dz]
                })
            }
            D::WhiteNoise(_) => (-1.0, 1.0),
            D::Distance => {
                let (mut near, mut far) = (0.0, 0.0);
                for (lo, hi) in r {
                    near += lo.max(-hi).max(0.0).powi(2);
                    far += lo.abs().max(hi.abs()).powi(2);
                }
                widen((near.sqrt(), far.sqrt()))
            }
            D::Anchor(i, back) => {
                let a = self.anchor.unwrap_or_default();
                let sign = if *back { 1.0 } else { -1.0 };
                let r = [0, 1, 2].map(|k| add(r[k], (a[k] * sign, a[k] * sign)));
                self.moved(*i, r, |p| [0, 1, 2].map(|k| p[k] + a[k] * sign))
            }
            D::Cells(cells) => {
                if cells.flat
                    && let Cell::Density(inner) = cells.returns
                    && let Some((at, cache)) = &mut self.column
                {
                    let core = g.flat_core(id, cells, *at, cache);
                    return match core {
                        Some(core) => self.anchored(inner, r, core),
                        None => (cells.default, cells.default),
                    };
                }
                self.cells(id, cells, r)
            }
        }
    }

    /// A cell node over a box: what each point near enough could give, and
    /// the value outside them all.
    fn cells(&mut self, id: Id, cells: &Cells, r: Region) -> Span {
        let reach = cells.reach;
        let inner = match cells.returns {
            Cell::Value(_) => None,
            Cell::Density(i) => Some(i),
            _ => return union((0.0, reach), (cells.default, cells.default)),
        };
        let outside = (cells.default, cells.default);
        // Past this a box is no use as a proof.
        if [r[0], r[2]].iter().any(|(lo, hi)| {
            !(hi - lo <= MAX_PROOF && lo.abs().max(hi.abs()) < f64::from(i32::MAX / 2))
        }) {
            return ALL;
        }
        let edge = [r[0], r[2]].map(|(lo, hi)| {
            (
                (lo - reach).floor() as i32 - 1,
                (hi + reach).ceil() as i32 + 1,
            )
        });
        let g = self.g;
        let mut span = outside;
        let cores = match &self.column {
            Some((at, _)) => g.cores(id, cells, at[0], at[2]),
            None => {
                let over = [r[0], r[2]];
                let found = self
                    .cores
                    .iter()
                    .find(|(n, at, _)| *n == id && *at == over)
                    .map(|k| k.2.clone());
                found.unwrap_or_else(|| {
                    let made = g.cores_in(cells, edge.map(|e| e.0), edge.map(|e| e.1));
                    self.cores.push((id, over, made.clone()));
                    made
                })
            }
        };
        for core in cores.iter() {
            let gap = |a: usize| (r[a].0 - core.at[a]).max(core.at[a] - r[a].1).max(0.0);
            let up = if cells.flat { 0.0 } else { gap(1) };
            if gap(0).powi(2) + up * up + gap(2).powi(2) > reach * reach * (1.0 + SLACK) {
                continue;
            }
            let v = match inner {
                None => (core.value, core.value),
                Some(i) => self.anchored(i, r, core.at),
            };
            span = union(span, v);
        }
        span
    }

    /// Whether a material provider can give anything but air to a cell that
    /// is not solid, anywhere in the box.
    fn may_fill(&mut self, m: usize, r: Region) -> bool {
        match &self.g.m[m] {
            M::Constant(b) => *b != 0,
            M::Queue(list) => list.clone().into_iter().any(|m| self.may_fill(m, r)),
            M::Solidity(_, empty) => empty.is_some_and(|m| self.may_fill(m, r)),
            M::Depth { .. } => false,
            M::Range(d, ranges) => {
                let v = self.of(*d, r);
                ranges
                    .clone()
                    .into_iter()
                    .any(|(a, b, m)| v.1 >= a && v.0 < b && self.may_fill(m, r))
            }
            M::Horizontal(bottom, top, m) => {
                r[1].1 >= *bottom && r[1].0 < *top && self.may_fill(*m, r)
            }
            M::Weighted(_, entries) => entries
                .clone()
                .into_iter()
                .any(|(_, m)| self.may_fill(m, r)),
        }
    }
}

impl Graph {
    /// What cells `from..to` of one column hold, when ranges can tell.
    pub(super) fn prove(
        &self,
        plan: &Plan,
        near: &Near,
        [x, z]: [f64; 2],
        [from, to]: [i32; 2],
        cache: &mut Cache,
        first: usize,
    ) -> Proof {
        let [lo, hi] = [from, to - 1].map(f64::from);
        let r: Region = [(x, x), (lo, hi), (z, z)];
        let mut spans = Spans {
            g: self,
            anchor: None,
            column: Some(([x, lo, z], cache)),
            level: Vec::new(),
            cores: Vec::new(),
        };
        for (d, (_, weights)) in plan.iter().enumerate().skip(first) {
            let (mut above, mut below) = (true, true);
            for (b, w) in weights {
                let s = spans.of(self.biomes[*b].terrain, r);
                above &= s.0 > 0.0 && *w > 0.0;
                below &= s.1 <= 0.0;
            }
            if above {
                return if near.caves.is_empty() && near.rivers.is_empty() {
                    Proof::Solid(d)
                } else {
                    Proof::SampleFrom(d)
                };
            }
            if !below {
                return Proof::SampleFrom(d);
            }
        }
        let last = plan.len() - 1;
        let mut fills = std::iter::once(plan[last].0)
            .chain(self.domains[last].overlays.iter().map(|o| o.biome));
        Proof::Air {
            bare: !fills.any(|b| spans.may_fill(self.biomes[b].material, r)),
        }
    }

    /// Whether generation leaves every cell of columns `x0..=x1` by
    /// `z0..=z1`, from `y0` up to `y1`, as air: no domain is solid there, no
    /// prop can reach it, and no material fills the air.
    pub fn proven_air(&self, lo: [i32; 2], hi: [i32; 2], y0: f64, y1: f64) -> bool {
        self.over(lo, hi, [y0, y1]).air(y0, y1)
    }

    /// Proofs over one box of columns, for heights inside `within`.
    pub(super) fn over(&self, lo: [i32; 2], hi: [i32; 2], within: [f64; 2]) -> Over<'_> {
        let [y0, y1] = within.map(|y| y.clamp(-1e12, 1e12) as i64);
        let reach = self
            .biomes
            .iter()
            .flat_map(|b| &b.props)
            .map(|p| p.extent)
            .max();
        Over {
            spans: Spans {
                g: self,
                anchor: None,
                column: None,
                level: vec![None; self.d.len()],
                cores: Vec::new(),
            },
            box_: [0, 1].map(|a| (f64::from(lo[a]), f64::from(hi[a]))),
            structures: self.structure_spans(
                [i64::from(lo[0]), y0, i64::from(lo[1])],
                [i64::from(hi[0]), y1, i64::from(hi[1])],
            ),
            props: reach.map(|e| (f64::from(e), self.props_span())),
        }
    }

    /// The first height from `from` to `to` where generation might put a
    /// block into any of these columns, or `to + 1` when none can.
    pub fn air_until(&self, lo: [i32; 2], hi: [i32; 2], from: i64, to: i64) -> i64 {
        if from > to {
            return from;
        }
        let mut over = self.over(lo, hi, [from as f64, to as f64]);
        let mut air = |a: i64, b: i64| over.air(a as f64, b as f64);
        if air(from, to) {
            return to + 1;
        }
        // Grow the proven stretch while it holds, then narrow the gap.
        let (mut good, mut step) = (from, FIRST_STEP);
        while good + step - 1 < to && air(good, good + step - 1) {
            good += step;
            step *= 2;
        }
        while step > 1 {
            step /= 2;
            if good + step - 1 < to && air(good, good + step - 1) {
                good += step;
            }
        }
        good
    }
}

/// Repeated proofs over one box of columns, which share what no height
/// changes.
pub(super) struct Over<'a> {
    spans: Spans<'a>,
    /// The columns, on x and z.
    box_: [Span; 2],
    /// Heights structures could fill.
    structures: Vec<(i64, i64)>,
    /// How far props reach across, and below and above an anchor.
    props: Option<(f64, (i64, i64))>,
}

impl Over<'_> {
    /// `proven_air` from `y0` up to `y1`.
    pub fn air(&mut self, y0: f64, y1: f64) -> bool {
        // Structures write wherever their plans stand.
        let met = |(lo, hi): &(i64, i64)| *lo as f64 <= y1 && y0 <= *hi as f64;
        if self.structures.iter().any(met) {
            return false;
        }
        let g = self.spans.g;
        let column: Region = [self.box_[0], (y0, y1), self.box_[1]];
        // A prop writes from `lo` to `hi` above an anchor one over its floor,
        // so floors from `y0 - hi - 1` to `y1 - lo - 1` can reach the box.
        let solid = match self.props {
            Some((e, (lo, hi))) => [
                (column[0].0 - e, column[0].1 + e),
                (y0 - hi as f64 - 1.0, y1 - lo as f64),
                (column[2].0 - e, column[2].1 + e),
            ],
            None => column,
        };
        let spans = &mut self.spans;
        let open = g.domains.iter().all(|d| {
            d.biomes
                .clone()
                .all(|b| spans.of(g.biomes[b].terrain, solid).1 <= 0.0)
        });
        // Air takes the lowest domain's materials, such as a sea under its
        // level, from its own biomes or its overlays.
        let Some(lowest) = g.domains.last() else {
            return open;
        };
        let mut air = lowest
            .biomes
            .clone()
            .chain(lowest.overlays.iter().map(|o| o.biome));
        open && air.all(|b| !spans.may_fill(g.biomes[b].material, column))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Cache, hash, parse, tests::blocks, unit};
    use super::*;

    /// One terrain that runs through every kind of density node.
    const MIXED: &str = r#"{
      "constants": {"base": 40},
      "exports": {"dots": {"type": "jitter", "magnitude": [6, 30, 6], "positions": {"type": "grid", "spacing": 37, "jitter": 0.4}}},
      "biome_map": 0, "transition": 0,
      "biomes": [{"name": "all", "materials": "stone",
        "terrain": {"type": "max", "inputs": [
          {"type": "base_height", "name": "base"},
          {"type": "base_height", "name": "base", "distance": false},
          {"type": "warp", "scale": 30, "strength": 12, "seed": "w", "input":
            {"type": "sum", "inputs": [
              {"type": "noise2d", "scale": 50, "octaves": 4, "seed": "a"},
              {"type": "multiply", "inputs": [{"type": "noise3d", "scale": 20, "octaves": 2, "persistence": -0.7, "seed": "b"}, {"type": "y"}]},
              {"type": "cell2d", "scale": 16, "jitter": 0.8, "seed": "c"},
              {"type": "cell2d", "scale": 24, "returns": "value", "seed": "d"}]}},
          {"type": "min", "inputs": [
            {"type": "pow", "exponent": 3, "input": {"type": "normalize", "from_min": -50, "from_max": 90, "to_min": 2, "to_max": -3, "input": {"type": "y"}}},
            {"type": "pow", "exponent": -0.5, "input": {"type": "offset", "offset": [0, 200, 0], "input": {"type": "y"}}},
            {"type": "clamp", "min": -2, "max": 0.5, "input": {"type": "abs", "input": {"type": "x"}}}]},
          {"type": "select", "inputs": [
            {"type": "less", "inputs": [{"type": "z"}, 10]},
            {"type": "mix", "inputs": [{"type": "x"}, {"type": "z"}, {"type": "noise2d", "scale": 9, "seed": "t"}]},
            {"type": "greater", "inputs": [{"type": "y"}, {"type": "x"}]}]},
          {"type": "curve", "points": [[-30, 4], [0, -2], [25, 6], [60, -9]],
            "input": {"type": "scale", "scale": [0.5, -2, 1], "input": {"type": "sum", "inputs": [{"type": "y"}, {"type": "z"}]}}},
          {"type": "white_noise", "seed": "s"},
          {"type": "anchor", "input": {"type": "distance"}},
          {"type": "positions_cell", "positions": {"type": "import", "name": "dots"}, "max_distance": 40, "returns": "distance2_sub"},
          {"type": "positions_cell", "positions": {"type": "import", "name": "dots"}, "max_distance": 30, "returns": "cell_value", "density": {"type": "x"}},
          {"type": "positions_cell", "positions": {"type": "import", "name": "dots"}, "max_distance": 25, "flat": true, "returns": "density",
            "density": {"type": "sum", "inputs": [{"type": "anchor", "input": {"type": "y"}}, {"type": "anchor", "input": {"type": "distance"}},
              {"type": "positions_cell", "positions": {"type": "grid", "spacing": 50}, "returns": "density", "density": {"type": "anchor", "input": {"type": "z"}}}]}},
          {"type": "y_override", "value": 7, "input": {"type": "multiply", "inputs": [{"type": "y"}, {"type": "x"}]}}]}}]
    }"#;

    #[test]
    fn ranges_hold_every_value_their_nodes_take() {
        let g = parse(MIXED, 3, &blocks).unwrap();
        for n in 0..200u32 {
            let r = |k: i32, span: f64| (unit(hash(n, k, 0, 0)) - 0.5) * 2.0 * span;
            let size = |k: i32| unit(hash(n, k, 1, 0)) * 60.0;
            let lo = [r(0, 1500.0), r(1, 300.0), r(2, 1500.0)];
            let hi = [0, 1, 2].map(|a| lo[a] + size(a as i32));
            let region: Region = [0, 1, 2].map(|a| (lo[a], hi[a]));
            let mut spans = Spans {
                g: &g,
                anchor: None,
                column: None,
                level: vec![None; g.d.len()],
                cores: Vec::new(),
            };
            let ranges: Vec<Span> = (0..g.d.len()).map(|id| spans.of(id, region)).collect();
            for s in 0..60 {
                let t = |a: usize| unit(hash(n, s, a as i32, 2));
                let p = [0, 1, 2].map(|a| lo[a] + (hi[a] - lo[a]) * t(a));
                // Whole cells too, the points generation really asks.
                let p = if s % 2 == 0 { p.map(f64::round) } else { p };
                let p = [0, 1, 2].map(|a| p[a].clamp(lo[a], hi[a]));
                for (id, (a, b)) in ranges.iter().enumerate() {
                    let v = g.eval(id, p, &mut Cache::new(g.d.len()));
                    assert!(
                        *a <= v && v <= *b,
                        "node {id} {:?} gave {v} at {p:?}, outside {a}..{b}",
                        g.d[id]
                    );
                }
            }
        }
    }

    /// Land from 26 to 59 with a sea under it, posts on the land, and an
    /// island from 96 to 103 over x and z 0 to 20 with trees on it.
    const ISLAND: &str = r#"{
      "version": 2,
      "domains": [
        {"name": "ground", "priority": 0, "transition": 0,
         "climate": {"temperature": 0, "moisture": 0},
         "biomes": [{"name": "meadow",
           "terrain": {"type": "multiply", "inputs": [
             {"type": "less", "inputs": [{"type": "y"}, 60]},
             {"type": "greater", "inputs": [{"type": "y"}, 25]}]},
           "materials": {"type": "solidity", "solid": "stone",
             "empty": {"type": "horizontal", "bottom": -1000, "top": 30, "material": "water"}},
           "props": [{"positions": {"type": "grid", "spacing": 7}, "chance": 1,
                      "prop": {"type": "column", "material": "wood", "height": 3}}]}]},
        {"name": "island", "priority": 1, "transition": 0,
         "climate": {"temperature": 0, "moisture": 0},
         "biomes": [{"name": "rock",
           "terrain": {"type": "multiply", "inputs": [
             {"type": "greater", "inputs": [{"type": "y"}, 95]},
             {"type": "less", "inputs": [{"type": "y"}, 104]},
             {"type": "greater", "inputs": [{"type": "x"}, -1]},
             {"type": "less", "inputs": [{"type": "x"}, 21]},
             {"type": "greater", "inputs": [{"type": "z"}, -1]},
             {"type": "less", "inputs": [{"type": "z"}, 21]}]},
           "materials": "stone",
           "props": [{"positions": {"type": "grid", "spacing": 5}, "chance": 1,
                      "prop": {"type": "tree", "trunk": "wood", "leaves": "leaves", "height": [4, 5], "radius": 2}}]}]}
      ]
    }"#;

    #[test]
    fn a_partial_proof_preserves_domain_priority_when_split() {
        let g = parse(
            r#"{"version":2,"domains":[
                {"name":"empty","priority":2,"climate":{"temperature":0,"moisture":0},
                 "biomes":[{"name":"void","terrain":-1,"materials":"stone"}]},
                {"name":"top","priority":1,"climate":{"temperature":0,"moisture":0},
                 "biomes":[{"name":"hill","terrain":{"type":"y"},"materials":"stone"}]},
                {"name":"base","priority":0,"climate":{"temperature":0,"moisture":0},
                 "biomes":[{"name":"floor","terrain":1,"materials":"stone"}]}
            ]}"#,
            3,
            &blocks,
        )
        .unwrap();
        let (plan, near) = (g.plan(0, 0), g.near(0, 0));
        let mut cache = Cache::new(g.d.len());
        let proof = g.prove(&plan, &near, [0.0; 2], [-16, 17], &mut cache, 0);
        assert!(matches!(proof, Proof::SampleFrom(1)));
        for (range, owner) in [([-16, 1], 2), ([1, 17], 1)] {
            let part = g.prove(&plan, &near, [0.0; 2], range, &mut cache, 1);
            assert!(matches!(part, Proof::Solid(d) if d == owner));
            for y in range[0]..range[1] {
                let p = [0., f64::from(y), 0.];
                assert_eq!(g.owner_from(&plan, &near, p, &mut cache, 1).0, Some(owner));
            }
        }
    }

    #[test]
    fn what_a_column_is_proven_to_hold_is_what_its_cells_hold() {
        let rocks = super::super::runs::tests::rocks();
        let (mut air, mut solid, mut unsure) = (0, 0, 0);
        for (g, around, middle) in [
            (parse(MIXED, 3, &blocks).unwrap(), 400, 0),
            (parse(ISLAND, 3, &blocks).unwrap(), 30, 60),
            (rocks, 500, 700),
        ] {
            for n in 0..400u32 {
                let r = |k: i32, span: i32| (hash(n, k, 5, 0) % (span as u32 * 2)) as i32 - span;
                let [x, z] = [r(0, around), r(1, around)];
                let (plan, near) = (g.plan(x, z), g.near(x, z));
                let mut cache = Cache::new(g.d.len());
                let from = middle + r(2, 80);
                let to = from + 1 + (hash(n, 9, 9, 9) % 24) as i32;
                let proof = g.prove(
                    &plan,
                    &near,
                    [x, z].map(f64::from),
                    [from, to],
                    &mut cache,
                    0,
                );
                for y in from..to {
                    let p = [x, y, z].map(f64::from);
                    // The proof's cache must also answer like a fresh one.
                    let kept = g.owner(&plan, &near, p, &mut cache).0;
                    let owner = g.owner(&plan, &near, p, &mut Cache::new(g.d.len())).0;
                    assert_eq!(kept, owner);
                    match proof {
                        Proof::Air { .. } => assert_eq!(owner, None, "{x} {y} {z}"),
                        Proof::Solid(d) => assert_eq!(owner, Some(d), "{x} {y} {z}"),
                        Proof::SampleFrom(first) => {
                            let found = g.owner_from(&plan, &near, p, &mut cache, first);
                            assert_eq!(found, g.owner(&plan, &near, p, &mut Cache::new(g.d.len())));
                        }
                    }
                }
                match proof {
                    Proof::Air { .. } => air += 1,
                    Proof::Solid(_) => solid += 1,
                    Proof::SampleFrom(_) => unsure += 1,
                }
            }
        }
        assert!(
            air > 100 && solid > 100 && unsure > 10,
            "{air} {solid} {unsure}"
        );
    }

    #[test]
    fn open_air_is_proven_past_the_land_its_props_and_an_island() {
        let g = parse(ISLAND, 1, &blocks).unwrap();
        let col = |x: i32, z: i32| ([x, z], [x, z]);
        let top = 100_000;
        // Away from the island the land ends at 59 and a tree could stand
        // as tall as 6 over a floor, so the sky is proven open from 67.
        let (a, b) = col(200, 200);
        assert_eq!(g.air_until(a, b, 67, top), top + 1);
        assert_eq!(g.air_until(a, b, 66, top), 66);
        // Under the island the proof stops where the island can start, and
        // starts again above the tallest tree it could grow.
        let (a, b) = col(10, 10);
        assert_eq!(g.air_until(a, b, 70, top), 96);
        assert_eq!(g.air_until(a, b, 110, top), 110);
        assert_eq!(g.air_until(a, b, 111, top), top + 1);
        // A tree on the island's edge reaches two columns past it.
        let page = g.page(1, [0, 3, 0]).unwrap();
        assert!((104..=111).any(|y| page.get([22, y, 10]) == Some(6)));
        assert_eq!(g.air_until([22, 10], [22, 10], 70, top), 96);
        assert_eq!(g.air_until([23, 10], [23, 10], 70, top), top + 1);
        // The sea fills air under its level, so that is not open; far
        // below it nothing generates at all.
        assert!(!g.proven_air([200, 200], [200, 200], -900.0, -800.0));
        assert!(g.proven_air([200, 200], [200, 200], -5000.0, -2000.0));
        // Every cell the proof clears really is air, pages included.
        for (x, z) in [(200, 200), (10, 10), (22, 10), (23, 10)] {
            let from = g.air_until([x, z], [x, z], 67, 200);
            let mut pages = std::collections::BTreeMap::new();
            for y in 67..from.min(200) as i32 {
                let at = [x, y, z].map(|c| c.div_euclid(32));
                let page = pages.entry(at).or_insert_with(|| g.page(1, at).unwrap());
                assert_eq!(page.get([x, y, z]), Some(0), "{x} {y} {z}");
            }
        }
    }
}
