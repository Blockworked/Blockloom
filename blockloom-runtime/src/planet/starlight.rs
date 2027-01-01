//! What a star system's own star is to the picture: where it stands over
//! each planet, how much light gets there, and what is before it. Worked out
//! from the same moment as where everybody is (`Planets::system`).

use super::air::{BALLS, BEFORE, Ball, BodyData};
use super::{Live, Planets};
use bevy::prelude::*;
use blockloom_core::celestial::kernel::light::flux;
use blockloom_core::celestial::kernel::star::{self, Shine};
use blockloom_core::celestial::sense::shine;
use blockloom_core::planet::kernel::place::Frame;
use std::f64::consts::PI;

/// Watts a square metre that look like what the scene's own sun is set to:
/// what Earth gets.
const FULL: f64 = 1361.0;
/// Kelvin of a star that leaves the scene's sun color as it is.
const PLAIN: f64 = 5772.0;

/// The star as one body, or one place, has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Lamp {
    pub way: Vec3,
    far: f64,
    wide: f64,
    /// Its light against the scene's sun, before anything stands in it.
    pub gain: Vec3,
    /// How much of it other bodies leave, at a place.
    pub share: f32,
    /// What may stand before it, from the body's middle.
    before: Vec<Vec4>,
}

impl Lamp {
    fn dark() -> Self {
        Self {
            way: Vec3::Y,
            far: 0.0,
            wide: 0.0,
            gain: Vec3::ZERO,
            share: 0.0,
            before: Vec::new(),
        }
    }

    pub(super) fn onto(&self, data: &mut BodyData, color: Vec3) {
        data.sun = self.way.extend(data.sun.w);
        data.light = (color * self.gain).extend(data.light.w);
        data.star = Vec4::new(
            self.far as f32,
            self.wide as f32,
            self.before.len() as f32,
            self.gain.max_element(),
        );
        for (to, from) in data.before.iter_mut().zip(&self.before) {
            *to = *from;
        }
    }
}

/// How a star's light looks against the scene's sun, so far off.
fn gain(shine: &Shine, far: f64, brightness: f32) -> Vec3 {
    let hue = Vec3::from(star::color(shine.heat)) / Vec3::from(star::color(PLAIN));
    let hue = hue / hue.max_element();
    hue * (flux(shine.power, far) / FULL) as f32 * brightness
}

impl Planets {
    /// The star over one of the scene's planets. None without a star system.
    pub(super) fn lamp_of(&self, body: &str, frame: &Frame, brightness: f32) -> Option<Lamp> {
        let now = self.system.as_ref()?;
        let found = || {
            let me = &now.bodies[now.index(body)?];
            let (star, shine, _) = now.brightest(&me.sample.at)?;
            let way = self.seen_body(&star.about.id)?.at - frame.at;
            let far = way.length();
            let dir = way / far;
            // Whoever's shadow could touch this body or its air, the one
            // that hides most first.
            let mut before: Vec<(f64, Vec4)> = (now.bodies.iter())
                .filter(|b| b.about.id != me.about.id && b.about.id != star.about.id)
                .filter_map(|b| {
                    let there = self.seen_body(&b.about.id)?.at - frame.at;
                    let along = there.dot(dir);
                    let off = (there - dir * along).length();
                    let spread = shine.radius * along / far;
                    let reach = me.about.radius * 1.3 + b.about.radius + spread;
                    let near = along > 0.0 && along < far && off < reach;
                    near.then(|| {
                        let size = b.about.radius / along;
                        (size, there.as_vec3().extend(b.about.radius as f32))
                    })
                })
                .collect();
            before.sort_by(|a, b| b.0.total_cmp(&a.0));
            before.truncate(BEFORE);
            Some(Lamp {
                way: dir.as_vec3(),
                far,
                wide: shine.radius,
                gain: gain(&shine, far, brightness),
                share: 1.0,
                before: before.into_iter().map(|(_, b)| b).collect(),
            })
        };
        Some(found().unwrap_or_else(Lamp::dark))
    }

    /// The star over a place of the scene, and what is left of it there. The
    /// ground's own body counts for nothing in that: how high the star
    /// stands says it already.
    pub(crate) fn lamp_at(&self, eye: Vec3, live: &Live, brightness: f32) -> Option<Lamp> {
        let now = self.system.as_ref()?;
        let found = || {
            let sample = &now.bodies[now.index(&live.body)?].sample;
            let eye = eye.as_dvec3();
            let here = (sample.at).offset(sample.turn * live.frame.local(eye))?;
            let (star, shine, _) = now.brightest(&here)?;
            let way = self.seen_body(&star.about.id)?.at - eye;
            let [left, all] = now.light(&here, None, Some(&live.body))?;
            Some(Lamp {
                way: way.normalize_or(bevy::math::DVec3::Y).as_vec3(),
                far: way.length(),
                wide: shine.radius,
                gain: gain(&shine, way.length(), brightness),
                share: if all > 0.0 { (left / all) as f32 } else { 0.0 },
                before: Vec::new(),
            })
        };
        Some(found().unwrap_or_else(Lamp::dark))
    }

    /// From the scene's axes to the system's, which the stars behind
    /// everything hold still in.
    pub(super) fn stars_turn(&self) -> Vec4 {
        let found = || {
            let (now, home) = (self.system.as_ref()?, self.home()?);
            let sample = &now.bodies[now.index(&home.body)?].sample;
            Some((sample.turn * home.frame.turn.inverse()).as_quat())
        };
        Vec4::from(found().unwrap_or(Quat::IDENTITY))
    }

    /// Everybody of the system who has no ground in this scene, the largest
    /// in its sky first.
    pub(super) fn balls(&self, color: Vec3, brightness: f32) -> Vec<Ball> {
        let (Some(now), Some(home)) = (&self.system, self.home()) else {
            return Vec::new();
        };
        let mut balls: Vec<(f64, Ball)> = (now.bodies.iter())
            .filter(|b| !self.all.iter().any(|p| p.body == b.about.id))
            .filter_map(|b| {
                let at = self.seen_body(&b.about.id)?.at;
                let shine = shine(&b.about);
                let radius = shine.map_or(b.about.radius, |s| s.radius);
                let glow = shine.filter(|s| s.power > 0.0).map_or(Vec4::ZERO, |s| {
                    // A star's face is as bright from anywhere.
                    let face = color * gain(&s, s.radius, brightness) / PI as f32;
                    face.extend(1.0)
                });
                let falls = (now.brightest(&b.sample.at))
                    .filter(|(star, ..)| star.about.id != b.about.id)
                    .map_or(Vec3::ZERO, |(_, s, way)| gain(&s, way.length(), brightness));
                let ball = Ball {
                    at: at.as_vec3().extend(radius as f32),
                    glow,
                    light: (color * falls).extend(0.0),
                    color: Vec3::from(b.about.color).extend(1.0),
                };
                // A star is never the one left out.
                let first = if glow.w > 0.5 { f64::MAX } else { 0.0 };
                let size = radius / at.distance(home.frame.at).max(1.0);
                Some((size.max(first), ball))
            })
            .collect();
        balls.sort_by(|a, b| b.0.total_cmp(&a.0));
        balls.truncate(BALLS);
        balls.into_iter().map(|(_, b)| b).collect()
    }
}
