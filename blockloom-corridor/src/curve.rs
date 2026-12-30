//! One cubic Bezier piece and the bounds that hold for all of it.

use glam::DVec3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cubic(pub [DVec3; 4]);

impl Cubic {
    /// The two halves either side of `t`, by De Casteljau: together they are
    /// the same curve.
    pub fn split(&self, t: f64) -> (Cubic, Cubic) {
        let [a, b, c, d] = self.0;
        let mix = |p: DVec3, q: DVec3| p * (1.0 - t) + q * t;
        let (e, f, g) = (mix(a, b), mix(b, c), mix(c, d));
        let (h, i) = (mix(e, f), mix(f, g));
        let j = mix(h, i);
        (Cubic([a, e, h, j]), Cubic([j, i, g, d]))
    }

    pub fn at(&self, t: f64) -> DVec3 {
        self.split(t).0.0[3]
    }

    /// The derivative's own control points.
    pub fn hodograph(&self) -> [DVec3; 3] {
        let [a, b, c, d] = self.0;
        [(b - a) * 3.0, (c - b) * 3.0, (d - c) * 3.0]
    }

    pub fn derivative(&self, t: f64) -> DVec3 {
        let [a, b, c] = self.hodograph();
        let s = 1.0 - t;
        a * (s * s) + b * (2.0 * s * t) + c * (t * t)
    }

    pub fn chord(&self) -> DVec3 {
        self.0[3] - self.0[0]
    }

    /// The length is at least the chord and at most the control polygon.
    pub fn length_bounds(&self) -> (f64, f64) {
        let [a, b, c, d] = self.0;
        (
            self.chord().length(),
            (b - a).length() + (c - b).length() + (d - c).length(),
        )
    }

    /// No point of the curve is farther than this from the chord.
    pub fn sag(&self) -> f64 {
        let [a, b, c, d] = self.0;
        to_segment(b, a, d).max(to_segment(c, a, d))
    }

    /// How far the curve's progress along its chord strays from even, as a
    /// share of the chord. A width that changes evenly in `t` is off by no
    /// more than this share of the change.
    pub fn skew(&self) -> f64 {
        let chord = self.chord();
        let long = chord.length_squared();
        if long <= 0.0 {
            return 1.0;
        }
        let along = |p: DVec3| (p - self.0[0]).dot(chord) / long;
        (along(self.0[1]) - 1.0 / 3.0)
            .abs()
            .max((along(self.0[2]) - 2.0 / 3.0).abs())
    }
}

/// How far `p` is from the segment `a` to `b`.
pub fn to_segment(p: DVec3, a: DVec3, b: DVec3) -> f64 {
    let d = b - a;
    let long = d.length_squared();
    let t = if long > 0.0 {
        ((p - a).dot(d) / long).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p - (a + d * t)).length()
}
