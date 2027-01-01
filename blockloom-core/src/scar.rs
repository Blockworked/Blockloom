//! A hot impact scar on a turning body: one event, told once. The body is a
//! sphere; the scar is a round cap fixed to it. What the scar gives off, where
//! the body has turned to and how far it has cooled all follow from one clock
//! in seconds, so what is drawn, what lights a wall and what a save keeps can
//! never disagree.
//!
//! [`arriving`] is the light of it at one place: the cap is added up in small
//! pieces, each with its own direction, distance and horizon, so a scar half
//! behind the limb still lights by the crescent left. [`far_share`] is the
//! same sum for a far observer, which Research study 554 checked by hand.
//! Nothing here knows a camera or a screen.

use crate::sky::direction;
use blockloom_schema_derive::Schema;
use glam::DVec3;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A hot scar on a round body that turns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct ImpactScar {
    /// Seconds one turn takes, about the body's own up axis. 0 stands still,
    /// below 0 turns the other way.
    #[schema(label = "Turn takes", unit = "s", group = "Turning")]
    pub period: f32,
    /// How far it has turned when the clock reads 0.
    #[schema(label = "Turned at the start", unit = "°", group = "Turning")]
    pub phase: f32,
    /// How far north of the body's middle the scar lies.
    #[schema(unit = "°", min = -90, max = 90, group = "Impact")]
    pub latitude: f32,
    /// How far east, the way the body turns. 0 faces the body's own front.
    #[schema(unit = "°", min = -180, max = 180, group = "Impact")]
    pub longitude: f32,
    /// From the scar's middle to its edge, measured at the body's middle.
    #[schema(label = "Reach", unit = "°", min = 0.5, max = 60, group = "Impact")]
    pub extent: f32,
    /// When it hits, on the clock. Below 0 it hit before the game began.
    #[schema(label = "Hits at", unit = "s", group = "Impact")]
    pub impact_at: f32,
    /// How bright the fresh scar is, in candela a square metre.
    #[schema(label = "Brightness", unit = "nits", min = 0, group = "Glow")]
    pub radiance: f32,
    #[schema(group = "Glow")]
    pub color: String,
    /// Seconds until it gives off half as much. 0 never cools.
    #[schema(label = "Half as bright after", unit = "s", min = 0, group = "Glow")]
    pub half_life: f32,
    /// How much dimmer the edge is than the middle: 0 glows evenly.
    #[schema(label = "Dimmer edge", min = 0, max = 1, slider, group = "Glow")]
    pub falloff: f32,
    /// How deep the crater looks once there is light on it. It is drawn, not
    /// solid.
    #[schema(label = "Crater depth", min = 0, max = 1, slider, group = "Crater")]
    pub relief: f32,
    /// Not true to nature: times the light it casts on places. 1 is what the
    /// glow you see really gives.
    #[schema(
        label = "Artistic light boost",
        min = 0,
        max = 1000,
        group = "Glow",
        advanced
    )]
    pub light_boost: f32,
    /// Keep the clock in the save, so the next run goes on from there.
    #[schema(label = "Remember between runs")]
    pub saves: bool,
}

impl Default for ImpactScar {
    fn default() -> Self {
        Self {
            period: 180.0,
            phase: 0.0,
            latitude: 0.0,
            longitude: 0.0,
            extent: 12.0,
            impact_at: 0.0,
            radiance: 200_000.0,
            color: "#FF7A2E".into(),
            half_life: 180.0,
            falloff: 0.0,
            relief: 0.5,
            light_boost: 1.0,
            saves: true,
        }
    }
}

/// A place that impact scars light.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct ScarSite {
    /// How far around the actor scars light things. Their light is worked out
    /// for the middle.
    #[schema(unit = "m", min = 1, max = 500)]
    pub radius: f32,
    /// Walls, roofs and people stand in the light's way.
    pub shadows: bool,
}

impl Default for ScarSite {
    fn default() -> Self {
        Self {
            radius: 40.0,
            shadows: true,
        }
    }
}

impl ScarSite {
    pub fn normalize(&mut self) {
        self.radius = finite(self.radius, 40.0).clamp(1.0, 500.0);
    }
}

fn finite(v: f32, or: f32) -> f32 {
    if v.is_finite() { v } else { or }
}

/// Below this share of its first heat a scar gives off nothing.
const COLD: f64 = 1e-5;

impl ImpactScar {
    pub fn normalize(&mut self) {
        let d = Self::default();
        self.period = finite(self.period, d.period).clamp(-1.0e7, 1.0e7);
        if self.period.abs() < 0.1 {
            self.period = 0.0;
        }
        self.phase = finite(self.phase, 0.0).rem_euclid(360.0);
        self.latitude = finite(self.latitude, 0.0).clamp(-90.0, 90.0);
        self.longitude = finite(self.longitude, 0.0);
        if !(-180.0..=180.0).contains(&self.longitude) {
            self.longitude = (self.longitude + 180.0).rem_euclid(360.0) - 180.0;
        }
        self.extent = finite(self.extent, d.extent).clamp(0.5, 60.0);
        self.impact_at = finite(self.impact_at, 0.0).clamp(-1.0e7, 1.0e7);
        self.radiance = finite(self.radiance, d.radiance).clamp(0.0, 1.0e9);
        self.half_life = finite(self.half_life, d.half_life).clamp(0.0, 1.0e7);
        self.falloff = finite(self.falloff, 0.0).clamp(0.0, 1.0);
        self.relief = finite(self.relief, d.relief).clamp(0.0, 1.0);
        self.light_boost = finite(self.light_boost, 1.0).clamp(0.0, 1000.0);
    }

    /// Whether it has hit by `clock`.
    pub fn formed(&self, clock: f64) -> bool {
        clock >= f64::from(self.impact_at)
    }

    /// The share of its first brightness left at `clock`: 0 before it hits, 1
    /// as it does, and half of that each half-life on.
    pub fn heat(&self, clock: f64) -> f64 {
        if !self.formed(clock) {
            return 0.0;
        }
        if self.half_life <= 0.0 {
            return 1.0;
        }
        let heat = (-(clock - f64::from(self.impact_at)) / f64::from(self.half_life)).exp2();
        if heat < COLD { 0.0 } else { heat }
    }

    /// Degrees the body has turned about its up axis at `clock`.
    pub fn turned(&self, clock: f64) -> f64 {
        let turns = if self.period == 0.0 {
            0.0
        } else {
            clock / f64::from(self.period)
        };
        (f64::from(self.phase) + turns.fract() * 360.0).rem_euclid(360.0)
    }

    /// Towards the scar's middle from the body's, in the body's own frame.
    pub fn local(&self) -> [f32; 3] {
        // East is the way it turns: towards -X at the front (-Z).
        direction(-self.longitude, self.latitude).to_array()
    }

    pub fn cap(&self) -> Cap {
        Cap {
            extent: f64::from(self.extent).to_radians(),
            falloff: f64::from(self.falloff),
        }
    }
}

/// How the glow spreads over the scar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cap {
    /// Radians from middle to edge.
    pub extent: f64,
    pub falloff: f64,
}

impl Cap {
    /// The glow `angle` radians from the middle, 1 at the middle. The shader
    /// draws the same curve.
    pub fn glow(&self, angle: f64) -> f64 {
        let x = angle / self.extent;
        if x > 1.0 {
            0.0
        } else {
            1.0 - self.falloff * x * x
        }
    }
}

/// Rings the scar is added up in, and pieces round each.
const RINGS: usize = 32;
const PIECES: usize = 64;

/// A far observer's signal from a scar whose middle stands `angle` radians off
/// the line to them, as a share of the same scar face on. The round of each
/// ring is solved exactly.
pub fn far_share(cap: Cap, angle: f64, rings: usize) -> f64 {
    let edge = cap.extent.cos();
    let sum = |angle: f64| {
        let (sin, cos) = angle.sin_cos();
        let mut sum = 0.0;
        for i in 0..rings {
            let u = edge + (1.0 - edge) * (i as f64 + 0.5) / rings as f64;
            let a = sin.abs() * (1.0 - u * u).sqrt();
            let b = cos * u;
            let ring = if b >= a {
                std::f64::consts::TAU * b
            } else if b > -a {
                let half = (-b / a).acos();
                2.0 * (a * half.sin() + b * half)
            } else {
                0.0
            };
            sum += ring * cap.glow(u.acos());
        }
        sum
    };
    sum(angle) / sum(0.0)
}

/// A round body, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ball {
    pub center: DVec3,
    pub radius: f64,
}

impl Ball {
    /// Whether the ball stands between `from` and `to`.
    fn blocks(&self, from: DVec3, to: DVec3) -> bool {
        let way = to - from;
        let t = ((self.center - from).dot(way) / way.length_squared()).clamp(0.0, 1.0);
        (from + way * t - self.center).length_squared() < self.radius * self.radius
    }

    /// Whether any of `other` could be hidden behind this from `eye`.
    fn overlaps(&self, other: &Ball, eye: DVec3) -> bool {
        let (a, b) = (self.center - eye, other.center - eye);
        let (near, far) = (a.length(), b.length());
        if near - self.radius > far || near <= self.radius {
            return near <= self.radius;
        }
        let apart = (a.dot(b) / (near * far)).clamp(-1.0, 1.0).acos();
        apart < (self.radius / near).asin() + (other.radius / far).min(1.0).asin()
    }
}

/// The light a scar of one nit sends to a place.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Arriving {
    /// Lux on a plate turned to face it.
    pub lux: f64,
    /// Towards where the light comes from, unit length, or zero without any.
    pub towards: DVec3,
    /// How far off that is.
    pub distance: f64,
}

/// Nearer than this many radii from the body's middle, its light is not
/// worked out: the ground there would have to light itself.
pub const NEAREST: f64 = 1.05;

/// What a scar facing `towards` (unit length, in the world) on `ball` sends to
/// `eye`, past the other `bodies`. Every piece has its own direction, distance
/// and horizon.
pub fn arriving(ball: Ball, cap: Cap, towards: DVec3, eye: DVec3, bodies: &[Ball]) -> Arriving {
    let to_eye = eye - ball.center;
    let distance = to_eye.length();
    // It comes from single precision, a hair off unit length.
    let towards = towards.normalize_or(DVec3::Z);
    if ball.radius <= 0.0 || distance < ball.radius * NEAREST {
        return Arriving::default();
    }
    let out = to_eye / distance;
    // Past the horizon even the near edge can't be seen.
    let off = towards.dot(out).clamp(-1.0, 1.0).acos();
    if off - cap.extent >= (ball.radius / distance).acos() {
        return Arriving::default();
    }
    let blockers: Vec<Ball> = (bodies.iter().copied())
        .filter(|b| b.overlaps(&ball, eye))
        .collect();
    // Rings are laid out from the side nearest the eye, so the sum moves
    // smoothly as the body turns.
    let side = out - towards * out.dot(towards);
    let side = if side.length() > 1e-6 {
        side.normalize()
    } else {
        // Face on any side will do, and what is left here is only rounding.
        towards.any_orthonormal_vector()
    };
    let other = towards.cross(side);
    let edge = cap.extent.cos();
    let area =
        ball.radius * ball.radius * (1.0 - edge) * std::f64::consts::TAU / (RINGS * PIECES) as f64;
    let (mut light, mut middle, mut weight) = (DVec3::ZERO, DVec3::ZERO, 0.0);
    for i in 0..RINGS {
        let u = edge + (1.0 - edge) * (i as f64 + 0.5) / RINGS as f64;
        let across = (1.0 - u * u).sqrt();
        let glow = cap.glow(u.acos());
        for k in 0..PIECES {
            let round = (k as f64 + 0.5) / PIECES as f64 * std::f64::consts::TAU;
            let (sin, cos) = round.sin_cos();
            let normal = towards * u + (side * cos + other * sin) * across;
            let at = ball.center + normal * ball.radius;
            let ray = eye - at;
            let facing = normal.dot(ray);
            if facing <= 0.0 || blockers.iter().any(|b| b.blocks(eye, at)) {
                continue;
            }
            let d2 = ray.length_squared();
            // Radiance times the piece's solid angle seen from the eye.
            let part = glow * facing * area / (d2 * d2.sqrt());
            light -= ray / d2.sqrt() * part;
            middle += at * part;
            weight += part;
        }
    }
    let lux = light.length();
    if lux <= 0.0 {
        return Arriving::default();
    }
    Arriving {
        lux,
        towards: light / lux,
        distance: (middle / weight - eye).length(),
    }
}

/// What the same scar would send there if it faced `eye` with nothing in the
/// way: what "how much of it shows" is a share of.
pub fn face_on(ball: Ball, cap: Cap, eye: DVec3) -> f64 {
    match (eye - ball.center).try_normalize() {
        Some(out) => arriving(ball, cap, out, eye, &[]).lux,
        None => 0.0,
    }
}

/// One scarred body as the last step left it.
#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    pub id: String,
    pub ball: Ball,
    /// Towards the scar's middle, in the world.
    pub towards: DVec3,
    pub scar: ImpactScar,
}

/// The scars in the world and the clock they all go by, for blocks to read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScarSense {
    /// Whether the world has told yet. Before its first tick every answer is 0.
    pub told: bool,
    /// Seconds.
    pub clock: f64,
    pub bodies: Vec<Body>,
}

impl ScarSense {
    /// What the scar on `body` sends to `eye` now, per nit of it fresh and
    /// before any artistic boost, past every other body.
    pub fn arriving(&self, body: &Body, eye: DVec3) -> Arriving {
        let others: Vec<Ball> = (self.bodies.iter())
            .filter(|b| b.id != body.id)
            .map(|b| b.ball)
            .collect();
        arriving(body.ball, body.scar.cap(), body.towards, eye, &others)
    }
}

/// A question a block asks about one scar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Percent of the face-on light that gets to a place, hot or cold.
    Shows,
    /// Lux at a place now.
    Lux,
}

/// Answers `ask` for the scar on `body` at the actor `at`, both by id.
pub fn answer(ask: Ask, body: &str, at: &str) -> Result<f64, String> {
    let sense: Arc<ScarSense> = crate::sense::read(|s| s.scars.clone());
    if !sense.told {
        return Ok(0.0);
    }
    let found = find(&sense, body)?;
    let eye = crate::sense::read(|s| s.find(at).map(|a| a.position))
        .ok_or_else(|| format!("no actor \"{at}\": pick one in the scene"))?;
    let eye = DVec3::from(eye.map(f64::from));
    let light = sense.arriving(found, eye);
    Ok(match ask {
        Ask::Shows => {
            let full = face_on(found.ball, found.scar.cap(), eye);
            if full > 0.0 {
                light.lux / full * 100.0
            } else {
                0.0
            }
        }
        Ask::Lux => light.lux * f64::from(found.scar.radiance) * found.scar.heat(sense.clock),
    })
}

/// How hot the scar on `body` is, in percent of fresh.
pub fn heat_of(body: &str) -> Result<f64, String> {
    let sense: Arc<ScarSense> = crate::sense::read(|s| s.scars.clone());
    if !sense.told {
        return Ok(0.0);
    }
    Ok(find(&sense, body)?.scar.heat(sense.clock) * 100.0)
}

fn find<'a>(sense: &'a ScarSense, body: &str) -> Result<&'a Body, String> {
    (sense.bodies.iter().find(|b| b.id == body))
        .ok_or_else(|| format!("\"{body}\" has no impact scar: pick a sphere with one"))
}

#[cfg(test)]
mod tests;
