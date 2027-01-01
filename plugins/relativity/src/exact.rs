//! Whole-number fractions. Everything that decides an order, an arrival or an
//! answer is worked out with these, so two things are equal only when they
//! really are. A result too big to hold is an error and never a guess.

use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ratio {
    /// Lowest terms, with `den` above zero.
    num: i128,
    den: i128,
}

/// A number ran past what a fraction here can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooFine;

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        // Small numbers are the usual ones, and cheap to divide in wasm.
        if let (Ok(x), Ok(y)) = (u64::try_from(a.abs()), u64::try_from(b.abs())) {
            let (mut x, mut y) = (x, y);
            while y != 0 {
                (x, y) = (y, x % y);
            }
            return i128::from(x).max(1);
        }
        (a, b) = (b, a % b);
    }
    a.abs().max(1)
}

impl Ratio {
    pub const ZERO: Ratio = Ratio { num: 0, den: 1 };
    pub const ONE: Ratio = Ratio { num: 1, den: 1 };

    pub fn new(num: i128, den: i128) -> Result<Ratio, TooFine> {
        // `i128::MIN` has no positive twin, so it is out of range too.
        if den == 0 || num == i128::MIN || den == i128::MIN {
            return Err(TooFine);
        }
        let g = gcd(num, den) * den.signum();
        if g == 1 {
            return Ok(Ratio { num, den });
        }
        Ok(Ratio {
            num: num / g,
            den: den / g,
        })
    }

    pub const fn whole(n: i64) -> Ratio {
        Ratio {
            num: n as i128,
            den: 1,
        }
    }

    /// A typed number, rounded to the nearest hundredth. Anything that isn't
    /// finite or is past `limit` is refused.
    pub fn typed(n: f64, limit: f64) -> Option<Ratio> {
        if !n.is_finite() || n.abs() > limit {
            return None;
        }
        Ratio::new((n * 100.0).round() as i128, 100).ok()
    }

    pub fn millionths(n: i64) -> Ratio {
        Ratio::new(n as i128, 1_000_000).unwrap_or(Ratio::ZERO)
    }

    pub fn num(self) -> i128 {
        self.num
    }

    pub fn den(self) -> i128 {
        self.den
    }

    pub fn plus(self, other: Ratio) -> Result<Ratio, TooFine> {
        let g = gcd(self.den, other.den);
        let (left, right) = (other.den / g, self.den / g);
        let num = (self.num.checked_mul(left))
            .zip(other.num.checked_mul(right))
            .and_then(|(a, b)| a.checked_add(b))
            .ok_or(TooFine)?;
        Ratio::new(num, self.den.checked_mul(left).ok_or(TooFine)?)
    }

    pub fn negated(self) -> Ratio {
        Ratio {
            num: -self.num,
            den: self.den,
        }
    }

    pub fn minus(self, other: Ratio) -> Result<Ratio, TooFine> {
        self.plus(other.negated())
    }

    pub fn times(self, other: Ratio) -> Result<Ratio, TooFine> {
        // Cross-cancel first so the products stay small.
        let (a, b) = (gcd(self.num, other.den), gcd(other.num, self.den));
        let num = (self.num / a).checked_mul(other.num / b).ok_or(TooFine)?;
        let den = (self.den / b).checked_mul(other.den / a).ok_or(TooFine)?;
        Ratio::new(num, den)
    }

    pub fn over(self, other: Ratio) -> Result<Ratio, TooFine> {
        self.times(Ratio::new(other.den, other.num)?)
    }

    pub fn abs(self) -> Ratio {
        Ratio {
            num: self.num.abs(),
            den: self.den,
        }
    }

    pub fn sign(self) -> i32 {
        self.num.signum() as i32
    }

    /// For drawing and for words on a screen, never for deciding anything.
    pub fn approx(self) -> f64 {
        self.num as f64 / self.den as f64
    }
}

impl std::fmt::Display for Ratio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.den == 1 {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

impl PartialOrd for Ratio {
    fn partial_cmp(&self, other: &Ratio) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Ratio {
    /// Compares whole parts, then the turned-over remainders, so nothing is
    /// multiplied and nothing can run over.
    fn cmp(&self, other: &Ratio) -> Ordering {
        let (mut a, mut b) = ((self.num, self.den), (other.num, other.den));
        loop {
            let (qa, qb) = (a.0.div_euclid(a.1), b.0.div_euclid(b.1));
            if qa != qb {
                return qa.cmp(&qb);
            }
            let (ra, rb) = (a.0.rem_euclid(a.1), b.0.rem_euclid(b.1));
            match (ra, rb) {
                (0, 0) => return Ordering::Equal,
                (0, _) => return Ordering::Less,
                (_, 0) => return Ordering::Greater,
                // 1/x turns the order round, so the sides swap.
                _ => (a, b) = ((b.1, rb), (a.1, ra)),
            }
        }
    }
}

/// The whole square root of `n`, rounded down.
fn root(n: i128) -> i128 {
    if n < 2 {
        return n.max(0);
    }
    let mut x = (n as f64).sqrt() as i128;
    while x.checked_mul(x).is_none_or(|sq| sq > n) {
        x -= 1;
    }
    while (x + 1).checked_mul(x + 1).is_some_and(|sq| sq <= n) {
        x += 1;
    }
    x
}

/// Two fractions a number is sure to lie between, and equal when it is known
/// exactly. What a clock reads after a journey is one of these, since most
/// square roots have no exact fraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub lo: Ratio,
    pub hi: Ratio,
}

impl Span {
    pub const ZERO: Span = Span {
        lo: Ratio::ZERO,
        hi: Ratio::ZERO,
    };

    pub fn exact(n: Ratio) -> Span {
        Span { lo: n, hi: n }
    }

    pub fn is_exact(self) -> bool {
        self.lo == self.hi
    }

    /// The square root of `n`, which is at least zero.
    pub fn root_of(n: Ratio) -> Result<Span, TooFine> {
        if n.sign() < 0 {
            return Err(TooFine);
        }
        let (top, bottom) = (root(n.num), root(n.den));
        if top * top == n.num && bottom * bottom == n.den {
            return Ok(Span::exact(Ratio::new(top, bottom)?));
        }
        // sqrt(a/b) = sqrt(a*b*s*s) / (b*s), with the finest s that fits.
        let inner = n.num.checked_mul(n.den).ok_or(TooFine)?;
        for s in [1_000_000_000i128, 1_000_000, 10_000] {
            let Some(under) = inner.checked_mul(s * s) else {
                continue;
            };
            let Some(den) = n.den.checked_mul(s) else {
                continue;
            };
            let r = root(under);
            return Ok(Span {
                lo: Ratio::new(r, den)?,
                hi: Ratio::new(r + 1, den)?,
            });
        }
        Err(TooFine)
    }

    pub fn plus(self, other: Span) -> Result<Span, TooFine> {
        Ok(Span {
            lo: self.lo.plus(other.lo)?,
            hi: self.hi.plus(other.hi)?,
        })
    }

    /// Times a number that isn't below zero.
    pub fn scale(self, by: Ratio) -> Result<Span, TooFine> {
        Ok(Span {
            lo: self.lo.times(by)?,
            hi: self.hi.times(by)?,
        })
    }

    /// Which is the larger, or `None` while that can't be told.
    pub fn compare(self, other: Span) -> Option<Ordering> {
        if self.is_exact() && other.is_exact() {
            return Some(self.lo.cmp(&other.lo));
        }
        if self.lo > other.hi {
            Some(Ordering::Greater)
        } else if self.hi < other.lo {
            Some(Ordering::Less)
        } else {
            None
        }
    }

    pub fn approx(self) -> f64 {
        (self.lo.approx() + self.hi.approx()) / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(n: i128, d: i128) -> Ratio {
        Ratio::new(n, d).unwrap()
    }

    #[test]
    fn fractions_are_kept_in_lowest_terms() {
        assert_eq!(r(6, -4), r(-3, 2));
        assert_eq!(r(1, 3).plus(r(1, 6)).unwrap(), r(1, 2));
        assert_eq!(r(2, 3).times(r(9, 4)).unwrap(), r(3, 2));
        assert_eq!(r(1, 2).over(r(-1, 4)).unwrap(), r(-2, 1));
        assert!(r(1, 2).over(Ratio::ZERO).is_err());
        assert!(Ratio::new(1, 0).is_err());
    }

    #[test]
    fn order_holds_where_cross_products_would_run_over() {
        let big = i128::MAX / 3;
        assert!(r(big, big - 1) > r(big + 1, big));
        assert!(r(-big, big - 1) < r(-(big + 1), big));
        let mut all: Vec<Ratio> = (-9..=9)
            .flat_map(|n| (1..=7).map(move |d| r(n, d)))
            .collect();
        all.sort();
        for pair in all.windows(2) {
            assert!(pair[0].num * pair[1].den <= pair[1].num * pair[0].den);
        }
    }

    #[test]
    fn a_sum_too_big_to_hold_is_refused() {
        let a = r(1, i128::MAX / 5);
        let b = r(1, i128::MAX / 7);
        assert_eq!(a.plus(b), Err(TooFine));
        assert_eq!(r(i128::MAX / 2, 1).times(r(3, 1)), Err(TooFine));
    }

    #[test]
    fn a_typed_number_has_to_be_one() {
        assert_eq!(Ratio::typed(0.1, 10.0), Some(r(1, 10)));
        assert_eq!(Ratio::typed(-2.254, 10.0), Some(r(-225, 100)));
        for bad in [f64::NAN, f64::INFINITY, -f64::INFINITY, 11.0, -1e300] {
            assert_eq!(Ratio::typed(bad, 10.0), None);
        }
    }

    #[test]
    fn roots_are_exact_or_held_between_two_fractions() {
        assert_eq!(Span::root_of(r(16, 25)).unwrap(), Span::exact(r(4, 5)));
        let three = Span::root_of(r(3, 1)).unwrap();
        assert!(!three.is_exact());
        assert!(three.lo.times(three.lo).unwrap() < r(3, 1));
        assert!(three.hi.times(three.hi).unwrap() > r(3, 1));
        assert!((three.approx() - 3f64.sqrt()).abs() < 1e-9);
        // Too close to call stays open.
        assert_eq!(three.compare(three), None);
        assert_eq!(three.compare(Span::exact(r(2, 1))), Some(Ordering::Less));
    }
}
