//! Numbers that know which way they grow, and the noise land is made of.
//!
//! A [`Dual`] is a height with its slope in space. Worked through a whole
//! recipe it gives the exact slope at a point without asking any other, so
//! two tiles that share a corner light it the same.

use glam::DVec3;
use std::ops::{Add, Mul, Neg, Sub};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Dual {
    pub v: f64,
    /// Growth a metre along each axis.
    pub d: DVec3,
}

impl Dual {
    pub const fn flat(v: f64) -> Self {
        Self { v, d: DVec3::ZERO }
    }

    /// A function of this, from its value and its growth there.
    fn of(self, v: f64, slope: f64) -> Self {
        Self {
            v,
            d: self.d * slope,
        }
    }

    pub fn max(self, other: Self) -> Self {
        if self.v >= other.v { self } else { other }
    }

    pub fn min(self, other: Self) -> Self {
        if self.v <= other.v { self } else { other }
    }

    pub fn abs(self) -> Self {
        if self.v < 0.0 { -self } else { self }
    }

    /// 0 under `from`, 1 over `to` (the other way round if they are), smooth
    /// between.
    pub fn smooth(self, from: f64, to: f64) -> Self {
        let span = to - from;
        let t = ((self.v - from) / span).clamp(0.0, 1.0);
        let slope = if t > 0.0 && t < 1.0 {
            6.0 * t * (1.0 - t) / span
        } else {
            0.0
        };
        self.of(t * t * (3.0 - 2.0 * t), slope)
    }

    pub fn square(self) -> Self {
        self * self
    }

    pub fn mix(self, to: Self, share: Self) -> Self {
        self + (to - self) * share
    }
}

impl Add for Dual {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self {
            v: self.v + o.v,
            d: self.d + o.d,
        }
    }
}
impl Sub for Dual {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self {
            v: self.v - o.v,
            d: self.d - o.d,
        }
    }
}
impl Mul for Dual {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self {
            v: self.v * o.v,
            d: self.d * o.v + o.d * self.v,
        }
    }
}
impl Mul<f64> for Dual {
    type Output = Self;
    fn mul(self, k: f64) -> Self {
        Self {
            v: self.v * k,
            d: self.d * k,
        }
    }
}
impl Add<f64> for Dual {
    type Output = Self;
    fn add(self, k: f64) -> Self {
        Self {
            v: self.v + k,
            ..self
        }
    }
}
impl Neg for Dual {
    type Output = Self;
    fn neg(self) -> Self {
        self * -1.0
    }
}

/// Stirs one number thoroughly (the finish of MurmurHash3).
pub fn stir(mut h: u64) -> u64 {
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^ (h >> 33)
}

pub fn hash(seed: u64, cell: [i64; 3]) -> u64 {
    let mut h = seed ^ 0x9e37_79b9_7f4a_7c15;
    for c in cell {
        h = stir(h ^ (c as u64)).wrapping_add(0x9e37_79b9_7f4a_7c15);
    }
    stir(h)
}

/// A hash as a number from 0 up to 1.
pub fn share(h: u64) -> f64 {
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// Towards the middles of a cube's edges, as in Perlin's own noise.
fn lean(h: u64) -> DVec3 {
    const S: f64 = 1.0;
    const LEANS: [[f64; 3]; 12] = [
        [S, S, 0.0],
        [-S, S, 0.0],
        [S, -S, 0.0],
        [-S, -S, 0.0],
        [S, 0.0, S],
        [-S, 0.0, S],
        [S, 0.0, -S],
        [-S, 0.0, -S],
        [0.0, S, S],
        [0.0, -S, S],
        [0.0, S, -S],
        [0.0, -S, -S],
    ];
    DVec3::from_array(LEANS[((h >> 32) % 12) as usize])
}

/// Smooth noise about -1 to 1, one bump to a unit, with its slope.
pub fn gradient(seed: u64, p: DVec3) -> Dual {
    let cell = p.floor();
    let f = p - cell;
    let c = [cell.x as i64, cell.y as i64, cell.z as i64];
    let fade = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let rise = f * f * (f * (f - 2.0) + 1.0) * 30.0;
    let (mut v, mut d) = (0.0, DVec3::ZERO);
    for k in 0..8i64 {
        let o = [k & 1, (k >> 1) & 1, k >> 2];
        let off = DVec3::new(o[0] as f64, o[1] as f64, o[2] as f64);
        let g = lean(hash(seed, [c[0] + o[0], c[1] + o[1], c[2] + o[2]]));
        let n = g.dot(f - off);
        // Its share of the corner on each axis, and how that share grows.
        let w = off * fade + (DVec3::ONE - off) * (DVec3::ONE - fade);
        let s = (off * 2.0 - DVec3::ONE) * rise;
        let all = w.x * w.y * w.z;
        v += n * all;
        d += g * all + DVec3::new(s.x * w.y * w.z, w.x * s.y * w.z, w.x * w.y * s.z) * n;
    }
    Dual { v, d }
}

/// Layers of noise, each finer and fainter than the last.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layers {
    /// Width of the biggest bumps, metres.
    pub size: f64,
    pub count: u32,
    /// How strong each layer is next to the one before.
    pub fade: f64,
    pub seed: u64,
}

const FINER: f64 = 2.03;

impl Layers {
    /// Width of layer `k`.
    pub fn width(&self, k: u32) -> f64 {
        self.size / FINER.powi(k as i32)
    }

    /// Share of layer `k`, all of them adding up to one.
    pub fn part(&self, k: u32) -> f64 {
        let all: f64 = (0..self.count).map(|k| self.fade.powi(k as i32)).sum();
        self.fade.powi(k as i32) / all
    }

    /// The noise at `p` metres from the planet's middle, about -1 to 1. The
    /// slope leaves out what is finer than `grain` can show.
    pub fn at(&self, p: DVec3, grain: f64) -> Dual {
        self.fold(p, grain, |n| n)
    }

    /// The same noise folded at zero: sharp crests at 1, from 0.
    pub fn crests(&self, p: DVec3, grain: f64) -> Dual {
        self.fold(p, grain, |n| {
            // Rounded at the very crest, so its slope is never two things.
            let soft = Dual {
                v: (n.v * n.v + 0.0016).sqrt(),
                d: n.d * (n.v / (n.v * n.v + 0.0016).sqrt()),
            };
            (Dual::flat(1.0) - soft).square()
        })
    }

    fn fold(&self, p: DVec3, grain: f64, shape: impl Fn(Dual) -> Dual) -> Dual {
        let mut sum = Dual::default();
        let mut all = 0.0;
        let (mut part, mut width) = (1.0, self.size);
        for k in 0..self.count {
            // Each layer somewhere else in the noise, so no two line up at
            // the middle of the planet.
            let away = f64::from(k) * 17.31 + 3.7;
            let n = gradient(
                self.seed.wrapping_add(u64::from(k) * 7919),
                p / width + away,
            );
            let mut n = shape(Dual {
                v: n.v,
                d: n.d / width,
            });
            n.d *= seen(width, grain);
            sum = sum + n * part;
            all += part;
            part *= self.fade;
            width /= FINER;
        }
        sum * (1.0 / all)
    }
}

/// How much of something `width` across a grid of `grain` still shows.
pub fn seen(width: f64, grain: f64) -> f64 {
    ((width / grain.max(1e-9) - 2.0) / 2.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slopes_agree(f: impl Fn(DVec3) -> Dual, scale: f64) {
        for k in 0..400 {
            let t = f64::from(k);
            let p = DVec3::new((t * 1.37).sin(), (t * 0.77).cos(), (t * 2.9).sin()) * 41.0 * scale;
            let at = f(p);
            let e = 1e-5 * scale;
            for axis in 0..3 {
                let mut step = DVec3::ZERO;
                step[axis] = e;
                let slope = (f(p + step).v - f(p - step).v) / (2.0 * e);
                assert!(
                    (slope - at.d[axis]).abs() * scale < 1e-4,
                    "{k} {axis}: {slope} {}",
                    at.d[axis]
                );
            }
        }
    }

    #[test]
    fn slopes_are_the_real_ones() {
        slopes_agree(|p| gradient(5, p), 1.0);
        let layers = Layers {
            size: 90.0,
            count: 5,
            fade: 0.5,
            seed: 3,
        };
        slopes_agree(|p| layers.at(p, 0.0), 30.0);
        slopes_agree(|p| layers.crests(p, 0.0), 30.0);
        slopes_agree(
            |p| {
                let a = layers.at(p, 0.0);
                a.smooth(-0.3, 0.4).mix(a.square(), a.smooth(0.5, -0.5))
            },
            30.0,
        );
    }

    #[test]
    fn noise_stays_in_bounds_and_has_no_bias() {
        let (mut low, mut high, mut sum) = (0f64, 0f64, 0.0);
        for k in 0..40_000 {
            let t = f64::from(k);
            let n = gradient(9, DVec3::new(t * 0.137, t * 0.071, t * 0.0531)).v;
            low = low.min(n);
            high = high.max(n);
            sum += n;
        }
        assert!(
            low > -1.2 && high < 1.2 && low < -0.6 && high > 0.6,
            "{low} {high}"
        );
        assert!((sum / 40_000.0).abs() < 0.02);
    }

    #[test]
    fn a_coarse_grid_hides_fine_slopes_and_never_moves_the_ground() {
        let layers = Layers {
            size: 100.0,
            count: 6,
            fade: 0.5,
            seed: 1,
        };
        let p = DVec3::new(12.0, 450.0, -3.0);
        assert_eq!(layers.at(p, 0.0).v, layers.at(p, 50.0).v);
        assert!(layers.at(p, 50.0).d.length() < layers.at(p, 0.0).d.length());
    }
}
