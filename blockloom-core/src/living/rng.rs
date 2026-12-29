//! Keyed dice. A draw is a pure function of the world's seed, the rule, where
//! and when it ran and its place in that run, so nothing about load order,
//! cameras or save timing can move one. Integers only: every machine agrees.

/// Goes up if any function here answers differently, so an old save says so.
pub const VERSION: u32 = 1;

const GOLDEN: u64 = 0x9e37_79b9_7f4a_7c15;

/// SplitMix64's finalizer.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A stream of draws for one firing.
#[derive(Debug, Clone, Copy)]
pub struct Dice {
    key: u64,
    drawn: u64,
}

impl Dice {
    pub fn new(seed: u64, parts: &[u64]) -> Self {
        let key = parts
            .iter()
            .fold(mix(seed.wrapping_add(GOLDEN)), |key, part| {
                mix(key ^ part.wrapping_mul(GOLDEN).wrapping_add(GOLDEN))
            });
        Self { key, drawn: 0 }
    }

    pub fn draw(&mut self) -> u64 {
        self.drawn += 1;
        mix(self.key.wrapping_add(self.drawn.wrapping_mul(GOLDEN)))
    }

    /// 0 to `sides - 1`. The bias is under one part in 2^32 for any `sides`
    /// an i64 count of things reaches in practice.
    pub fn below(&mut self, sides: u64) -> u64 {
        ((u128::from(self.draw()) * u128::from(sides.max(1))) >> 64) as u64
    }

    /// True `n` times in `d`.
    pub fn chance(&mut self, n: i64, d: i64) -> bool {
        if n <= 0 || d <= 0 {
            return false;
        }
        n >= d || self.below(d as u64) < n as u64
    }

    /// How many of `trials` separate tries come up, each `n` in `d`. The odds
    /// are held to 2^-32; the draw itself is exact, 64 tries at a time.
    pub fn successes(&mut self, trials: u64, n: i64, d: i64) -> u64 {
        if n <= 0 || d <= 0 || trials == 0 {
            return 0;
        }
        if n >= d {
            return trials;
        }
        let odds = ((((n as u128) << 32) + d as u128 / 2) / d as u128) as u64;
        if odds >> 32 != 0 {
            return trials;
        }
        let mut left = trials;
        let mut hits = 0;
        while left > 0 {
            let lanes = left.min(64);
            // Each lane compares its own random binary fraction with the odds,
            // lowest bit first.
            let mut won = 0u64;
            for bit in odds.trailing_zeros()..32 {
                let random = self.draw();
                won = if odds >> bit & 1 == 1 {
                    won | random
                } else {
                    won & random
                };
            }
            if lanes < 64 {
                won &= (1 << lanes) - 1;
            }
            hits += u64::from(won.count_ones());
            left -= lanes;
        }
        hits
    }

    /// A unit exponential wait in 1/2^32ths: what a changing hazard uses up.
    pub fn exponential(&mut self) -> u64 {
        minus_ln(self.draw() | 1)
    }
}

/// -ln(u / 2^64) in 1/2^32ths, by squaring: no floating point.
fn minus_ln(u: u64) -> u64 {
    let zeros = u.leading_zeros();
    // u / 2^64 = m / 2^63 * 2^-(zeros + 1), with m / 2^63 in [1, 2).
    let mut m = u << zeros;
    let mut log2: u64 = 0;
    for _ in 0..32 {
        let square = u128::from(m) * u128::from(m);
        log2 <<= 1;
        if square >> 127 == 1 {
            log2 |= 1;
            m = (square >> 64) as u64;
        } else {
            m = (square >> 63) as u64;
        }
    }
    let minus_log2 = (u64::from(zeros + 1) << 32) - log2;
    // ln 2 in 1/2^32ths.
    ((u128::from(minus_log2) * 2_977_044_472) >> 32) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_are_pinned_and_keyed() {
        let mut a = Dice::new(7, &[1, 2, 3]);
        let mut b = Dice::new(7, &[1, 2, 3]);
        let first: Vec<u64> = (0..4).map(|_| a.draw()).collect();
        assert_eq!(first, (0..4).map(|_| b.draw()).collect::<Vec<_>>());
        for other in [
            Dice::new(8, &[1, 2, 3]),
            Dice::new(7, &[2, 1, 3]),
            Dice::new(7, &[1, 2, 4]),
        ] {
            assert_ne!(first[0], { other }.draw());
        }
        // Moves only with VERSION.
        assert_eq!(first[0], PINNED);
    }
    const PINNED: u64 = 15899886489831104304;

    #[test]
    fn successes_match_one_try_at_a_time_in_distribution() {
        // Mean and variance of Binomial(100, 3/10) over many keys.
        let runs = 20_000;
        let (mut sum, mut squares) = (0u64, 0u64);
        for run in 0..runs {
            let hits = Dice::new(1, &[run]).successes(100, 3, 10);
            assert!(hits <= 100);
            sum += hits;
            squares += hits * hits;
        }
        let mean = sum as f64 / runs as f64;
        let variance = squares as f64 / runs as f64 - mean * mean;
        assert!((mean - 30.0).abs() < 0.15, "{mean}");
        assert!((variance - 21.0).abs() < 1.0, "{variance}");
        assert_eq!(Dice::new(1, &[1]).successes(500, 1, 1), 500);
        assert_eq!(Dice::new(1, &[1]).successes(500, 0, 1), 0);
    }

    #[test]
    fn the_log_matches_floating_point() {
        for u in [1u64, 2, 3, 1 << 31, u64::MAX / 3, 1 << 63, u64::MAX] {
            let real = -((u as f64) / 2f64.powi(64)).ln();
            let ours = minus_ln(u) as f64 / 2f64.powi(32);
            assert!((real - ours).abs() < 1e-7, "{u}: {real} {ours}");
        }
        let runs = 50_000u64;
        let mean = (0..runs)
            .map(|run| Dice::new(3, &[run]).exponential() as f64 / 2f64.powi(32))
            .sum::<f64>()
            / runs as f64;
        assert!((mean - 1.0).abs() < 0.02, "{mean}");
    }
}
