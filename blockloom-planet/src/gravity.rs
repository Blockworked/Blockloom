//! Which way things fall, and how sure that is.
//!
//! No pull and no answer are kept apart: where there is none a body floats
//! on, where nobody knows it is held.

use crate::doc::{Gravity, Pull};
use glam::DVec3;

/// One planet's pull, where the planet stands right now.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub body: String,
    pub middle: DVec3,
    pub radius: f64,
    pub law: Gravity,
    /// False while the planet's own place can't be told.
    pub known: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fall {
    /// Pulled by this much, metres a second squared.
    Pulled(DVec3),
    /// Nothing pulls here, and this is why.
    Free(Free),
    /// A planet that may pull here has no place to pull from.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Free {
    Beyond,
    Middle,
    Balanced,
}

impl Fall {
    pub fn up(&self) -> Option<DVec3> {
        match self {
            Self::Pulled(g) => Some(-*g / g.length()),
            _ => None,
        }
    }

    pub fn pull(&self) -> Option<DVec3> {
        match self {
            Self::Pulled(g) => Some(*g),
            Self::Free(_) => Some(DVec3::ZERO),
            Self::Unknown => None,
        }
    }

    pub fn word(&self) -> &'static str {
        match self {
            Self::Pulled(_) => "pulled",
            Self::Free(Free::Beyond) => "out of reach",
            Self::Free(Free::Middle) => "at the middle",
            Self::Free(Free::Balanced) => "balanced",
            Self::Unknown => "unknown",
        }
    }
}

/// Under this nothing falls, metres a second squared.
const NOTHING: f64 = 1e-6;

impl Source {
    /// This planet's own pull at `point`.
    pub fn pull(&self, point: DVec3) -> Option<DVec3> {
        let way = self.middle - point;
        let far = way.length();
        let height = far - self.radius;
        if self.law.pull == Pull::None || height >= self.law.reach {
            return None;
        }
        if far < 1e-6 {
            return Some(DVec3::ZERO);
        }
        let mut g = self.law.surface;
        if self.law.pull == Pull::Falling && height > 0.0 {
            g *= (self.radius / far) * (self.radius / far);
        }
        // Less and less of it lies further in.
        g *= (far / (self.radius * 0.5)).min(1.0);
        let left = self.law.reach - height;
        if left < self.law.edge {
            let t = left / self.law.edge;
            g *= t * t * (3.0 - 2.0 * t);
        }
        Some(way * (g / far))
    }
}

/// What every planet together does at `point`.
pub fn fall(sources: &[Source], point: DVec3) -> Fall {
    let mut sum = DVec3::ZERO;
    let (mut any, mut most) = (false, 0f64);
    for source in sources.iter().filter(|s| s.law.pull != Pull::None) {
        if !source.known {
            return Fall::Unknown;
        }
        if let Some(pull) = source.pull(point) {
            any = true;
            most = most.max(pull.length());
            sum += pull;
        }
    }
    if !point.is_finite() {
        return Fall::Unknown;
    }
    match sum.length() > NOTHING {
        true => Fall::Pulled(sum),
        false if !any => Fall::Free(Free::Beyond),
        false if most > NOTHING => Fall::Free(Free::Balanced),
        false => Fall::Free(Free::Middle),
    }
}

/// The shortest turn that takes `from` to `to`, both of length one. None
/// when they are opposite, where every way round is as short.
pub fn lean(from: DVec3, to: DVec3) -> Option<glam::DQuat> {
    let dot = from.dot(to);
    if dot < -1.0 + 1e-9 {
        return None;
    }
    let c = from.cross(to);
    Some(glam::DQuat::from_xyzw(c.x, c.y, c.z, 1.0 + dot).normalize())
}

/// The same between two directions as controllers keep them. Worked out in
/// doubles, because a step on a big planet is a turn single precision calls
/// none.
pub fn lean_single(from: [f32; 3], to: [f32; 3]) -> Option<[f32; 4]> {
    let of = |v: [f32; 3]| DVec3::from_array(v.map(f64::from)).normalize();
    lean(of(from), of(to)).map(|turn| turn.as_quat().to_array())
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DQuat;

    fn source(x: f64, surface: f64) -> Source {
        Source {
            body: format!("b{x}"),
            middle: DVec3::new(x, 0.0, 0.0),
            radius: 1000.0,
            law: Gravity {
                surface,
                reach: 500.0,
                edge: 100.0,
                ..Gravity::default()
            },
            known: true,
        }
    }

    #[test]
    fn none_and_nobody_knows_are_two_answers() {
        let mut planet = source(0.0, 9.0);
        let all = |p: &Source, at| fall(std::slice::from_ref(p), at);
        let on = all(&planet, DVec3::new(0.0, -1000.0, 0.0));
        assert_eq!(on.up(), Some(DVec3::NEG_Y));
        assert_eq!(on.pull(), Some(DVec3::new(0.0, 9.0, 0.0)));
        assert_eq!(all(&planet, DVec3::Y * 1500.0), Fall::Free(Free::Beyond));
        assert_eq!(all(&planet, DVec3::ZERO), Fall::Free(Free::Middle));
        planet.known = false;
        assert_eq!(all(&planet, DVec3::Y * 1000.0), Fall::Unknown);
        assert_eq!(all(&planet, DVec3::Y * 1000.0).pull(), None);
        // One that never pulls may go missing.
        planet.law.pull = Pull::None;
        assert_eq!(all(&planet, DVec3::Y * 1000.0), Fall::Free(Free::Beyond));
    }

    #[test]
    fn two_planets_balance_halfway_and_hand_over_smoothly() {
        let pair = [0.0, 2400.0].map(|x| {
            let mut planet = source(x, 9.0);
            planet.law.pull = Pull::Falling;
            planet
        });
        let middle = fall(&pair, DVec3::new(1200.0, 0.0, 0.0));
        assert_eq!(middle, Fall::Free(Free::Balanced));
        let near = fall(&pair, DVec3::new(1100.0, 0.0, 0.0));
        assert!(near.up().unwrap().x > 0.99);
        let mut last = fall(&pair, DVec3::new(1000.0, 1.0, 0.0)).pull().unwrap();
        for k in 1..=4000 {
            let at = DVec3::new(1000.0 + 400.0 * f64::from(k) / 4000.0, 1.0, 0.0);
            let g = fall(&pair, at).pull().unwrap();
            assert!((g - last).length() < 0.05, "{k}");
            last = g;
        }
    }

    #[test]
    fn the_edge_of_the_reach_has_no_step() {
        let planet = source(0.0, 9.0);
        let at = |h: f64| {
            planet
                .pull(DVec3::Y * (1000.0 + h))
                .map_or(0.0, |g| g.length())
        };
        assert_eq!(at(399.0), 9.0);
        assert!(at(499.9) < 0.001);
        assert_eq!(at(500.0), 0.0);
    }

    #[test]
    fn carrying_a_heading_over_a_pole_never_flips_it() {
        let mut up = DVec3::new(0.02, 1.0, 0.0).normalize();
        let mut frame = DQuat::from_rotation_arc(DVec3::Y, up);
        let mut ahead = frame * DVec3::NEG_Z;
        for k in 1..=400 {
            let x = 0.02 - 0.0001 * f64::from(k);
            let next = DVec3::new(x, 1.0, 1e-7).normalize();
            frame = lean(up, next).unwrap() * frame;
            up = next;
            let now = frame * DVec3::NEG_Z;
            assert!(now.dot(ahead) > 0.999_999);
            assert!((frame * DVec3::Y - up).length() < 1e-12);
            ahead = now;
        }
        assert_eq!(lean(DVec3::Y, DVec3::NEG_Y), None);
    }

    #[test]
    fn a_walk_round_a_triangle_turns_you_as_the_ball_says() {
        // Three right angles enclose an eighth of the ball: a quarter turn.
        let corners = [DVec3::Y, DVec3::X, DVec3::Z, DVec3::Y];
        let mut frame = DQuat::IDENTITY;
        for leg in corners.windows(2) {
            let mut up = leg[0];
            for k in 1..=90 {
                let t = f64::from(k) / 90.0;
                let next = (leg[0] * (1.0 - t) + leg[1] * t).normalize();
                frame = lean(up, next).unwrap() * frame;
                up = next;
            }
        }
        assert!((frame * DVec3::Y - DVec3::Y).length() < 1e-9);
        let turned = (frame * DVec3::X).dot(DVec3::X);
        assert!(turned.abs() < 1e-9, "{turned}");
    }
}
