//! Something that flies itself: falls with the river, and burns to do more.

use super::river::Space;
use super::vector::V3;
use serde::{Deserialize, Serialize};

/// Where it is, how it moves and what its clock counts, at one `T`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Body {
    pub t: f64,
    pub x: V3,
    /// Momentum for each unit of mass, as someone floating by measures it.
    pub p: V3,
    /// What its own clock has counted.
    pub own: f64,
    /// What its clock missed by being deep, next to a still one far away. The
    /// two parts add up to the whole difference once it is back at the depth
    /// it left from.
    pub lost_to_depth: f64,
    /// What it missed by moving.
    pub lost_to_speed: f64,
}

type Rates = [f64; 9];

impl Body {
    pub fn at_rest(space: &Space, x: V3, t: f64) -> Option<Body> {
        Some(Body {
            t,
            x,
            p: space.momentum(x, V3::ZERO)?,
            own: 0.0,
            lost_to_depth: 0.0,
            lost_to_speed: 0.0,
        })
    }

    pub fn velocity(&self, space: &Space) -> V3 {
        space.velocity(self.x, self.p)
    }

    /// Its speed past someone holding still right there.
    pub fn speed(&self, space: &Space) -> f64 {
        let own = space.stretch(self.p);
        // What the one holding still would call its stretch is its energy
        // over what their own clock makes of a second.
        let deep = space.still_rate(space.radius(self.x));
        if deep <= 0.0 {
            return space.c;
        }
        let stretch = (space.energy(self.x, self.p) / deep).max(1.0);
        debug_assert!(own >= 1.0);
        space.c * ((stretch - 1.0) * (stretch + 1.0)).sqrt() / stretch
    }

    fn rates(space: &Space, x: V3, p: V3, burn: V3) -> Rates {
        let stretch = space.stretch(p);
        // A burn along the way keeps its strength on the water. One across
        // it is weaker by the stretch.
        let force = match p.unit() {
            Some(along) => {
                let ahead = along * burn.dot(along);
                ahead + (burn - ahead) * (1.0 / stretch)
            }
            None => burn,
        };
        let dx = space.river(x) * stretch + p;
        let dp = (space.tide(x, p) + force) * stretch;
        // For someone far away who holds still, it goes by this fast.
        let still = space.still_rate(space.radius(x)).max(1e-3);
        let far = space.energy(x, p) / (still * still);
        let [x0, x1, x2] = dx.0;
        let [p0, p1, p2] = dp.0;
        [
            stretch,
            x0,
            x1,
            x2,
            p0,
            p1,
            p2,
            far * (1.0 - still),
            far * still - 1.0,
        ]
    }

    /// Lets its own clock count `own` more, burning at `burn` all the while
    /// (an acceleration as its crew feels it). Stops early at the horizon.
    /// Answers how much its clock did count.
    pub fn fly(&mut self, space: &Space, own: f64, burn: V3) -> f64 {
        let mut left = own;
        let mut step = own;
        let edge = space.hole.map_or(0.0, |h| h.size);
        for _ in 0..MOST_STEPS {
            if left <= 0.0 || space.radius(self.x) <= edge {
                break;
            }
            step = step.min(left).min(self.room(space));
            let (next, miss) = self.tried(space, step, burn);
            // Within reason for the size of the numbers it carries.
            if miss > 1.0 && step > own * 1e-9 {
                step *= (0.9 * miss.powf(-0.2)).clamp(0.1, 0.9);
                continue;
            }
            if space.radius(next.x) < edge {
                self.touch(space, step, burn, edge);
                left = 0.0f64.max(own - (self.own - (next.own - step)));
                return own - left;
            }
            *self = next;
            left -= step;
            step *= (0.9 * miss.max(1e-6).powf(-0.2)).clamp(0.5, 4.0);
        }
        own - left.max(0.0)
    }

    /// Falls on until the shared time `t`, or to the horizon.
    pub fn fall_to(&mut self, space: &Space, t: f64) {
        let mut own = (t - self.t) / space.stretch(self.p);
        let mut next = *self;
        for _ in 0..8 {
            if own <= 0.0 {
                return;
            }
            next = *self;
            if next.fly(space, own, V3::ZERO) < own {
                // It ended first, unless this guess went past `t`.
                if next.t <= t {
                    break;
                }
            } else if (next.t - t).abs() < 1e-11 * t.abs().max(1.0) {
                break;
            }
            own -= (next.t - t) / space.stretch(next.p);
        }
        *self = next;
    }

    /// The longest step worth trying: a tenth of the way to the middle.
    fn room(&self, space: &Space) -> f64 {
        let Some(h) = space.hole else {
            return f64::INFINITY;
        };
        let r = (self.x - h.at).length();
        0.1 * r / (space.c * space.stretch(self.p))
    }

    /// Ends right at the horizon, by halving the last step.
    fn touch(&mut self, space: &Space, step: f64, burn: V3, edge: f64) {
        let (mut low, mut high) = (0.0, step);
        for _ in 0..60 {
            let middle = (low + high) / 2.0;
            if space.radius(self.tried(space, middle, burn).0.x) < edge {
                high = middle;
            } else {
                low = middle;
            }
        }
        *self = self.tried(space, high, burn).0;
    }

    fn moved(&self, by: &Rates, step: f64) -> Body {
        Body {
            t: self.t + by[0] * step,
            x: self.x + V3([by[1], by[2], by[3]]) * step,
            p: self.p + V3([by[4], by[5], by[6]]) * step,
            own: self.own + step,
            lost_to_depth: self.lost_to_depth + by[7] * step,
            lost_to_speed: self.lost_to_speed + by[8] * step,
        }
    }

    /// One step of Dormand and Prince's pair, and how far it misses by: over
    /// 1 is too far.
    fn tried(&self, space: &Space, step: f64, burn: V3) -> (Body, f64) {
        let mut k: [Rates; 7] = [[0.0; 9]; 7];
        k[0] = Body::rates(space, self.x, self.p, burn);
        for i in 1..7 {
            let mut sum = [0.0; 9];
            for (weight, rates) in PAIR[i - 1].iter().zip(&k) {
                for (s, r) in sum.iter_mut().zip(rates) {
                    *s += weight * r;
                }
            }
            let at = self.moved(&sum, step);
            k[i] = Body::rates(space, at.x, at.p, burn);
        }
        let mut best = [0.0; 9];
        let mut off = [0.0; 9];
        for i in 0..7 {
            let fifth = if i < 6 { PAIR[5][i] } else { 0.0 };
            for n in 0..9 {
                best[n] += fifth * k[i][n];
                off[n] += (fifth - FOURTH[i]) * k[i][n];
            }
        }
        let next = self.moved(&best, step);
        let far = V3([off[1], off[2], off[3]]).length() * step;
        let hard = V3([off[4], off[5], off[6]]).length() * step;
        let reach = self.x.length().max(1.0) * FINE;
        let push = self.p.length().max(space.c) * FINE;
        let miss = (far / reach)
            .max(hard / push)
            .max((off[0] * step).abs() / FINE);
        (next, if next.x.is_finite() { miss } else { 1e9 })
    }
}

/// How near each step has to come, for the size of what it carries.
const FINE: f64 = 1e-10;
const MOST_STEPS: usize = 4000;

/// Dormand and Prince's weights. The last row is the fifth-order answer.
const PAIR: [[f64; 6]; 6] = [
    [1.0 / 5.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [3.0 / 40.0, 9.0 / 40.0, 0.0, 0.0, 0.0, 0.0],
    [44.0 / 45.0, -56.0 / 15.0, 32.0 / 9.0, 0.0, 0.0, 0.0],
    [
        19372.0 / 6561.0,
        -25360.0 / 2187.0,
        64448.0 / 6561.0,
        -212.0 / 729.0,
        0.0,
        0.0,
    ],
    [
        9017.0 / 3168.0,
        -355.0 / 33.0,
        46732.0 / 5247.0,
        49.0 / 176.0,
        -5103.0 / 18656.0,
        0.0,
    ],
    [
        35.0 / 384.0,
        0.0,
        500.0 / 1113.0,
        125.0 / 192.0,
        -2187.0 / 6784.0,
        11.0 / 84.0,
    ],
];
const FOURTH: [f64; 7] = [
    5179.0 / 57600.0,
    0.0,
    7571.0 / 16695.0,
    393.0 / 640.0,
    -92097.0 / 339200.0,
    187.0 / 2100.0,
    1.0 / 40.0,
];
