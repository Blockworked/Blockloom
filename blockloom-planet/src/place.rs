//! Where something is, in a system far bigger than one float can count in
//! millimetres.
//!
//! A [`Place`] is a whole number of sectors and the rest in metres. Two
//! places are subtracted sector by sector before anything is rounded, so how
//! far they are from the middle of the system doesn't matter. Anything that
//! can't be represented is refused; nothing wraps.

use glam::{DQuat, DVec3, Vec3};
use serde::{Deserialize, Serialize};

/// Metres to a sector: a power of two, so whole sectors stay exact.
pub const SECTOR: f64 = 1024.0;

/// A place in a system's own axes.
///
/// `rest` is kept in `[0, SECTOR)`, so one place has one spelling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    sector: [i64; 3],
    rest: DVec3,
}

/// Sectors go to JSON as text. A reader that keeps numbers as doubles would
/// quietly move a far one.
#[derive(Serialize, Deserialize)]
struct Written {
    sector: [String; 3],
    rest: [f64; 3],
}

impl Serialize for Place {
    fn serialize<S: serde::Serializer>(&self, out: S) -> Result<S::Ok, S::Error> {
        Written {
            sector: self.sector.map(|s| s.to_string()),
            rest: self.rest.to_array(),
        }
        .serialize(out)
    }
}

impl<'de> Deserialize<'de> for Place {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let written = Written::deserialize(from)?;
        let mut sector = [0; 3];
        for (out, text) in sector.iter_mut().zip(&written.sector) {
            *out = text.parse().map_err(D::Error::custom)?;
        }
        let rest = DVec3::from_array(written.rest);
        if !inside(rest) {
            return Err(D::Error::custom(
                "the rest of a place has to be under one sector",
            ));
        }
        Ok(Self { sector, rest })
    }
}

fn inside(rest: DVec3) -> bool {
    rest.to_array().iter().all(|v| (0.0..SECTOR).contains(v))
}

impl Default for Place {
    fn default() -> Self {
        Self::ZERO
    }
}

impl Place {
    pub const ZERO: Self = Self {
        sector: [0; 3],
        rest: DVec3::ZERO,
    };

    /// A place from sectors and metres past them, which may be negative or
    /// more than a sector.
    pub fn new(sector: [i64; 3], metres: DVec3) -> Option<Self> {
        let mut at = Self {
            sector,
            rest: DVec3::ZERO,
        };
        for axis in 0..3 {
            let (whole, rest) = split(metres[axis])?;
            at.sector[axis] = sector[axis].checked_add(whole)?;
            at.rest[axis] = rest;
        }
        Some(at)
    }

    pub fn from_metres(metres: DVec3) -> Option<Self> {
        Self::new([0; 3], metres)
    }

    pub fn sector(&self) -> [i64; 3] {
        self.sector
    }

    pub fn rest(&self) -> DVec3 {
        self.rest
    }

    /// This place moved by `metres`.
    pub fn offset(&self, metres: DVec3) -> Option<Self> {
        let mut at = *self;
        for axis in 0..3 {
            // Whole sectors apart first: a long way plus a short rest would
            // round the rest.
            let (whole, part) = split(metres[axis])?;
            let (carry, rest) = split(at.rest[axis] + part)?;
            at.sector[axis] = at.sector[axis].checked_add(whole)?.checked_add(carry)?;
            at.rest[axis] = rest;
        }
        Some(at)
    }

    /// The way from `from` to here in metres, when it is at most `reach` on
    /// every axis.
    pub fn from(&self, from: &Self, reach: f64) -> Option<DVec3> {
        let mut way = DVec3::ZERO;
        for axis in 0..3 {
            let sectors = i128::from(self.sector[axis]) - i128::from(from.sector[axis]);
            // Exact up to 2^53 sectors, and `reach` is checked below anyway.
            if sectors.unsigned_abs() > 1 << 53 {
                return None;
            }
            let metres = sectors as f64 * SECTOR + (self.rest[axis] - from.rest[axis]);
            if !(metres.abs() <= reach) {
                return None;
            }
            way[axis] = metres;
        }
        Some(way)
    }

    /// Everything from the middle of the system at once, rounded. For a
    /// label, never for a difference.
    pub fn rounded(&self) -> DVec3 {
        DVec3::from_array(std::array::from_fn(|axis| {
            self.sector[axis] as f64 * SECTOR + self.rest[axis]
        }))
    }
}

/// Whole sectors and the rest of them, rounding down on both sides of zero.
fn split(metres: f64) -> Option<(i64, f64)> {
    if !metres.is_finite() {
        return None;
    }
    let mut whole = (metres / SECTOR).floor();
    let mut rest = metres - whole * SECTOR;
    // A hair under zero can round up to a full sector.
    if rest >= SECTOR {
        whole += 1.0;
        rest = 0.0;
    }
    if rest < 0.0 {
        rest = 0.0;
    }
    // i64::MAX as a double is one past the end.
    (whole >= i64::MIN as f64 && whole < i64::MAX as f64).then_some((whole as i64, rest))
}

/// A body's axes inside another's, double precision.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub at: DVec3,
    pub turn: DQuat,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            at: DVec3::ZERO,
            turn: DQuat::IDENTITY,
        }
    }
}

impl Frame {
    pub fn point(&self, local: DVec3) -> DVec3 {
        self.turn * local + self.at
    }

    pub fn local(&self, point: DVec3) -> DVec3 {
        self.turn.inverse() * (point - self.at)
    }
}

/// How finely single precision counts `metres` from its origin.
pub fn grain(metres: f64) -> f64 {
    let a = (metres.abs() as f32).max(f32::MIN_POSITIVE);
    f64::from(a.next_up() - a)
}

/// How far from the origin single precision still tells `error` metres
/// apart after rounding.
pub fn reach_of(error: f64) -> f64 {
    // Half a grain is the worst rounding. Grains double at powers of two.
    let mut reach = 1.0f64;
    while grain(reach * 2.0 * (1.0 - 1e-7)) * 0.5 <= error && reach < 1e18 {
        reach *= 2.0;
    }
    reach
}

/// A point near `origin`, as the single precision vector that is drawn or
/// stood on.
pub fn near(point: DVec3, origin: DVec3) -> Vec3 {
    (point - origin).as_vec3()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_place_has_one_spelling_on_both_sides_of_zero() {
        let a = Place::from_metres(DVec3::new(-0.25, 1024.0, -1024.0)).unwrap();
        assert_eq!(a.sector(), [-1, 1, -1]);
        assert_eq!(a.rest(), DVec3::new(1023.75, 0.0, 0.0));
        let b = Place::new([0, 0, 0], DVec3::new(1023.75 - 1024.0, 1024.0, -1024.0)).unwrap();
        assert_eq!(a, b);
        // So close under zero that it rounds up to the next sector.
        let c = Place::from_metres(DVec3::splat(-1e-300)).unwrap();
        assert!(inside(c.rest()));
        assert_eq!(c.from(&Place::ZERO, 1.0), Some(DVec3::ZERO));
    }

    #[test]
    fn a_millimetre_survives_any_distance_from_the_middle() {
        for power in 3..=18 {
            let far = 10f64.powi(power);
            let sectors = (far / SECTOR).floor() as i64;
            for side in [-1, 1] {
                let here = Place::new([side * sectors; 3], DVec3::new(0.3, 511.7, 1023.9)).unwrap();
                let step = DVec3::new(0.001, -999.999, 0.0005);
                let there = here.offset(step).unwrap();
                let way = there.from(&here, 1e4).unwrap();
                assert!((way - step).length() < 1e-9, "{far}: {way}");
            }
        }
    }

    #[test]
    fn nothing_wraps_and_nothing_strange_gets_in() {
        let edge = Place::new([i64::MAX; 3], DVec3::ZERO).unwrap();
        assert_eq!(edge.offset(DVec3::splat(SECTOR)), None);
        let low = Place::new([i64::MIN; 3], DVec3::ZERO).unwrap();
        assert_eq!(low.offset(DVec3::splat(-1.0)), None);
        // The two ends of the system are not next to each other.
        assert_eq!(edge.from(&low, f64::MAX), None);
        assert_eq!(Place::from_metres(DVec3::new(f64::NAN, 0.0, 0.0)), None);
        assert_eq!(
            Place::from_metres(DVec3::new(f64::INFINITY, 0.0, 0.0)),
            None
        );
        assert_eq!(Place::from_metres(DVec3::splat(1e300)), None);
        let a = Place::from_metres(DVec3::splat(5000.0)).unwrap();
        assert_eq!(a.from(&Place::ZERO, 4999.0), None);
    }

    #[test]
    fn a_written_place_reads_back_to_the_bit() {
        let a = Place::new(
            [i64::MAX - 3, -9_007_199_254_740_993, 7],
            DVec3::new(0.1, 0.2, 1e-9),
        )
        .unwrap();
        let text = serde_json::to_string(&a).unwrap();
        assert!(text.contains("\"-9007199254740993\""));
        assert_eq!(serde_json::from_str::<Place>(&text).unwrap(), a);
        let bad = r#"{"sector":["0","0","0"],"rest":[1024.0,0.0,0.0]}"#;
        assert!(serde_json::from_str::<Place>(bad).is_err());
    }

    #[test]
    fn reach_says_where_half_a_millimetre_ends() {
        assert_eq!(reach_of(0.0005), 16384.0);
        assert!(grain(16383.9) * 0.5 <= 0.0005);
        assert!(grain(16385.0) * 0.5 > 0.0005);
    }
}
