//! Sound ranges for density nodes over a box of cells, so open sky above a
//! column can be proven without generating the pages between it and the sky.
//!
//! Every node is over-approximated: a range may be loose but never misses a
//! value the node can take. A box may run to infinity on y.

use super::{D, Fbm, Graph, Id, M, curve};
use std::collections::HashMap;

/// The values a node can take, low to high.
type Span = (f64, f64);
/// A box of points, one span an axis.
type Region = [Span; 3];

/// Room for rounding where a node divides.
const SLACK: f64 = 1e-6;
/// Pages a proof may skip at once before it shortens its reach.
const FIRST_STEP: i64 = 32;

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

/// Ranges for one proof; boxes repeat through shared nodes.
struct Spans<'a> {
    g: &'a Graph,
    memo: HashMap<(Id, [u64; 6]), Span>,
}

impl Spans<'_> {
    fn of(&mut self, id: Id, r: Region) -> Span {
        let key = (
            id,
            [r[0].0, r[0].1, r[1].0, r[1].1, r[2].0, r[2].1].map(f64::to_bits),
        );
        if let Some(s) = self.memo.get(&key) {
            return *s;
        }
        let s = tidy(self.raw(id, r));
        self.memo.insert(key, s);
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
                self.of(*i, r)
            }
            D::Offset(i, o) => {
                let r = [0, 1, 2].map(|a| add(r[a], (o[a], o[a])));
                self.of(*i, r)
            }
            D::YOverride(i, v) => self.of(*i, [r[0], (*v, *v), r[2]]),
            D::Warp(i, f, strength) => {
                let w = f.bound() * strength.abs();
                let wide = |s: Span| add(s, (-w, w));
                self.of(*i, [wide(r[0]), r[1], wide(r[2])])
            }
        }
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
    /// Whether generation leaves every cell of columns `x0..=x1` by
    /// `z0..=z1`, from `y0` up to `y1`, as air: no domain is solid there, no
    /// prop can reach it, and no material fills the air.
    pub fn proven_air(&self, [x0, z0]: [i32; 2], [x1, z1]: [i32; 2], y0: f64, y1: f64) -> bool {
        // Structures write wherever their plans stand.
        let edge = |y: f64| y.clamp(-1e12, 1e12) as i64;
        let lo = [i64::from(x0), edge(y0), i64::from(z0)];
        let hi = [i64::from(x1), edge(y1), i64::from(z1)];
        if self.structures_may_reach(lo, hi) {
            return false;
        }
        let mut spans = Spans {
            g: self,
            memo: HashMap::new(),
        };
        let column: Region = [
            (f64::from(x0), f64::from(x1)),
            (y0, y1),
            (f64::from(z0), f64::from(z1)),
        ];
        // A prop writes from `lo` to `hi` above an anchor one over its floor,
        // so floors from `y0 - hi - 1` to `y1 - lo - 1` can reach the box.
        let reach = self
            .biomes
            .iter()
            .flat_map(|b| &b.props)
            .map(|p| p.extent)
            .max();
        let solid = match reach {
            Some(e) => {
                let (lo, hi) = self.props_span();
                let e = f64::from(e);
                [
                    (column[0].0 - e, column[0].1 + e),
                    (y0 - hi as f64 - 1.0, y1 - lo as f64),
                    (column[2].0 - e, column[2].1 + e),
                ]
            }
            None => column,
        };
        let open = self.domains.iter().all(|d| {
            d.biomes
                .clone()
                .all(|b| spans.of(self.biomes[b].terrain, solid).1 <= 0.0)
        });
        // Air takes the lowest domain's materials, such as a sea under its
        // level, from its own biomes or its overlays.
        let Some(lowest) = self.domains.last() else {
            return open;
        };
        let mut air = lowest
            .biomes
            .clone()
            .chain(lowest.overlays.iter().map(|o| o.biome));
        open && air.all(|b| !spans.may_fill(self.biomes[b].material, column))
    }

    /// The first height from `from` to `to` where generation might put a
    /// block into any of these columns, or `to + 1` when none can.
    pub fn air_until(&self, lo: [i32; 2], hi: [i32; 2], from: i64, to: i64) -> i64 {
        if from > to {
            return from;
        }
        let air = |a: i64, b: i64| self.proven_air(lo, hi, a as f64, b as f64);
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

#[cfg(test)]
mod tests {
    use super::super::{Cache, hash, parse, tests::blocks, unit};
    use super::*;

    /// One terrain that runs through every kind of density node.
    const MIXED: &str = r#"{
      "constants": {"base": 40},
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
                memo: HashMap::new(),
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
