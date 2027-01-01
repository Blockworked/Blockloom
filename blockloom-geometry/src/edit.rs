//! Changes an author makes to a dense model without leaving the Studio.
//!
//! A stroke moves every place inside a ball by something worked out from the
//! place alone. Two corners at one spot therefore stay at one spot, and what
//! collides can be moved by the same rule. The source file is never written.

use glam::DVec3;
use serde::{Deserialize, Serialize};

/// One stroke, in the model's own units.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub at: [f64; 3],
    pub radius: f64,
    /// Where the middle of the ball moves to, from where it is.
    pub push: [f64; 3],
}

impl Stroke {
    pub fn check(&self) -> Result<(), String> {
        let fine = |v: f64| v.is_finite() && v.abs() < 1e9;
        if !self.at.iter().chain(&self.push).all(|v| fine(*v))
            || !(fine(self.radius) && self.radius > 0.0)
        {
            return Err("A stroke needs a place, a radius above zero and a push".into());
        }
        // Past this the surface would fold over itself.
        if DVec3::from(self.push).length() > self.radius * 0.5 {
            return Err("A stroke can push half its radius at most: use a bigger radius".into());
        }
        Ok(())
    }

    /// The furthest coordinate it can reach.
    pub fn reach(&self) -> f64 {
        DVec3::from(self.at).abs().max_element() + self.radius + DVec3::from(self.push).length()
    }

    pub fn touches(&self, low: DVec3, high: DVec3) -> bool {
        let at = DVec3::from(self.at);
        (at - at.clamp(low, high)).length() < self.radius
    }

    /// Where `p` goes. Smooth, and still at the edge of the ball.
    pub fn moved(&self, p: DVec3) -> DVec3 {
        let gap = (p - DVec3::from(self.at)).length_squared() / (self.radius * self.radius);
        if gap >= 1.0 {
            return p;
        }
        let share = (1.0 - gap) * (1.0 - gap);
        p + DVec3::from(self.push) * share
    }

    /// How a normal at `p` turns when the surface moves. The stroke is
    /// `p + push * f(p)`, whose slope is `I + push * grad f`.
    pub fn turned(&self, p: DVec3, normal: DVec3) -> DVec3 {
        let (at, push) = (DVec3::from(self.at), DVec3::from(self.push));
        let square = self.radius * self.radius;
        let gap = (p - at).length_squared() / square;
        if gap >= 1.0 {
            return normal;
        }
        let slope = (p - at) * (-4.0 * (1.0 - gap) / square);
        // The inverse transpose of a rank one change.
        let scale = 1.0 + push.dot(slope);
        (normal - slope * (push.dot(normal) / scale)).normalize_or(normal)
    }
}

/// Makes `strokes` in order on one corner.
pub fn apply(strokes: &[Stroke], mut p: DVec3, mut normal: DVec3) -> (DVec3, DVec3) {
    for stroke in strokes {
        normal = stroke.turned(p, normal);
        p = stroke.moved(p);
    }
    (p, normal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stroke_moves_the_middle_and_leaves_the_edge() {
        let stroke = Stroke {
            at: [1.0, 2.0, 3.0],
            radius: 2.0,
            push: [0.0, 0.8, 0.0],
        };
        stroke.check().unwrap();
        assert_eq!(
            stroke.moved(DVec3::new(1.0, 2.0, 3.0)),
            DVec3::new(1.0, 2.8, 3.0)
        );
        let edge = DVec3::new(3.0, 2.0, 3.0);
        assert_eq!(stroke.moved(edge), edge);
        assert!(
            Stroke {
                push: [0.0, 1.1, 0.0],
                ..stroke
            }
            .check()
            .is_err()
        );
    }

    #[test]
    fn a_normal_turns_as_the_surface_under_it_does() {
        let stroke = Stroke {
            at: [0.0; 3],
            radius: 1.0,
            push: [0.1, 0.4, -0.05],
        };
        for (x, z) in [(0.2, 0.1), (-0.5, 0.3), (0.0, 0.7), (0.9, 0.0)] {
            let p = |x: f64, z: f64| stroke.moved(DVec3::new(x, 0.05, z));
            let e = 1e-6;
            let (dx, dz) = (p(x + e, z) - p(x - e, z), p(x, z + e) - p(x, z - e));
            let real = dz.cross(dx).normalize();
            let told = stroke.turned(DVec3::new(x, 0.05, z), DVec3::Y);
            assert!((real - told).length() < 1e-5, "{real} {told}");
        }
    }
}
