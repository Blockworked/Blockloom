//! Things that glow on a round body that turns: a cooling crater, a fissure, a
//! field of fires. Each one is an event at a place on the body, drawn in
//! strokes on its surface, that starts once (or again) and cools by a curve.
//! What is drawn, what lights a wall and what a save keeps all follow from one
//! clock in seconds and one history of what started when, so they can never
//! disagree.
//!
//! [`BodyFrame`] is all this needs to know of a body: who it is, where, how
//! big, which way round and at what time. Whatever moves the body says so; the
//! built-in turning ([`LuminousBody::period`]) is only the simplest such
//! thing.
//!
//! [`arriving`] is the light of one event at one place: its patches are added
//! up, each with its own direction, distance and horizon, so a region half
//! behind the limb still lights by the sliver left. [`far_share`] is the same
//! sum for a far observer of a round spot, which Research study 554 checked by
//! hand. Nothing here knows a camera or a screen.

mod history;
mod region;
mod sense;

pub use history::{History, Start};
pub use region::{Near, Patch, Region, place, simplify, whereabouts};
pub use sense::{Ask, LuminousSense, SensedBody, SensedGlow, answer, hidden_by};

use blockloom_schema_derive::Schema;
use glam::{DQuat, DVec3};
use serde::{Deserialize, Serialize};

/// Events one body can carry: what its surface is drawn with at once.
pub const EVENTS: usize = 8;
/// Strokes in an event, and points in a stroke.
pub const STROKES: usize = 64;
pub const POINTS: usize = 256;

/// A round body with things that glow on it. With none it only stands in the
/// way of other bodies' light.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct LuminousBody {
    /// Seconds one turn takes, about the body's own up axis. Below 0 it turns
    /// the other way. 0 leaves the turning to whatever else moves the actor.
    #[schema(label = "Turn takes", unit = "s", group = "Turning")]
    pub period: f32,
    /// How far it has turned when the clock reads 0.
    #[schema(label = "Turned at the start", unit = "°", group = "Turning")]
    pub phase: f32,
    /// Keep the clock and what has started in the save, so the next run goes
    /// on from there.
    #[schema(label = "Remember between runs")]
    pub saves: bool,
    /// What glows on it, edited in the Glows panel.
    #[schema(skip)]
    pub events: Vec<GlowEvent>,
}

impl Default for LuminousBody {
    fn default() -> Self {
        Self {
            period: 180.0,
            phase: 0.0,
            saves: true,
            events: Vec::new(),
        }
    }
}

/// A line laid on a body's surface.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stroke {
    /// Latitude north and longitude east, in degrees. One point is a round
    /// spot.
    pub points: Vec<[f32; 2]>,
    /// From the middle of the line to its edge, in degrees.
    pub width: f32,
    /// How much narrower its ends are, 0 to 1.
    #[serde(skip_serializing_if = "is_zero")]
    pub taper: f32,
    /// Takes away from the strokes before it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub erase: bool,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

/// What is left on the surface, hot or cold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    /// A bowl with a rim, a peak and streaks thrown out.
    #[default]
    Crater,
    /// A trench along the strokes.
    Crack,
    /// Only the color.
    Burn,
    None,
}

/// The mark an event leaves. It is drawn, not solid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub kind: MarkKind,
    /// How deep it looks, 0 to 1.
    pub depth: f32,
    /// What the ground inside is stained with, and how much, 0 to 1.
    pub tint: String,
    pub stain: f32,
}

impl Default for Mark {
    fn default() -> Self {
        Self {
            kind: MarkKind::Crater,
            depth: 0.5,
            tint: "#3A322E".into(),
            stain: 0.0,
        }
    }
}

/// Something that glows on a body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlowEvent {
    /// Never changes, so the history keeps hold of it.
    pub id: String,
    pub name: String,
    pub strokes: Vec<Stroke>,
    /// How uneven its edge is, 0 to 1.
    pub ragged: f32,
    /// How much dimmer the edge is than the middle: 0 glows evenly.
    pub falloff: f32,
    pub color: String,
    /// How bright it is at its hottest, in candela a square metre.
    pub nits: f32,
    /// When it starts, on the clock. Below 0 it started before the game.
    pub at: f32,
    /// It starts only when a block says so.
    pub on_cue: bool,
    /// Seconds from its start to its hottest.
    pub rise: f32,
    /// Seconds until it gives off half as much. 0 never cools.
    pub half_life: f32,
    /// Seconds after its hottest and the share given off by then, in order.
    /// With any, they say how it cools instead of the half-life.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cooling: Vec<[f32; 2]>,
    pub mark: Mark,
    /// Not true to nature: times the light it casts on places. 1 is what the
    /// glow you see really gives.
    pub light_boost: f32,
}

impl Default for GlowEvent {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "Impact".into(),
            strokes: vec![Stroke {
                points: vec![[0.0, 0.0]],
                width: 12.0,
                ..Default::default()
            }],
            ragged: 0.0,
            falloff: 0.0,
            color: "#FF7A2E".into(),
            nits: 200_000.0,
            at: 0.0,
            on_cue: false,
            rise: 0.0,
            half_life: 180.0,
            cooling: Vec::new(),
            mark: Mark::default(),
            light_boost: 1.0,
        }
    }
}

/// A place that luminous bodies light.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct GlowSite {
    /// How far around the actor they light things. Their light is worked out
    /// for the middle.
    #[schema(unit = "m", min = 1, max = 500)]
    pub radius: f32,
    /// Walls, roofs and people stand in the light's way.
    pub shadows: bool,
}

impl Default for GlowSite {
    fn default() -> Self {
        Self {
            radius: 40.0,
            shadows: true,
        }
    }
}

impl GlowSite {
    pub fn normalize(&mut self) {
        self.radius = finite(self.radius, 40.0).clamp(1.0, 500.0);
    }
}

fn finite(v: f32, or: f32) -> f32 {
    if v.is_finite() { v } else { or }
}

/// Below this share of its hottest an event gives off nothing.
const COLD: f64 = 1e-5;

impl Stroke {
    fn normalize(&mut self) {
        self.points.retain(|p| p.iter().all(|v| v.is_finite()));
        self.points.truncate(POINTS);
        for [lat, lon] in &mut self.points {
            *lat = lat.clamp(-90.0, 90.0);
            if !(-180.0..=180.0).contains(lon) {
                *lon = (*lon + 180.0).rem_euclid(360.0) - 180.0;
            }
        }
        self.width = finite(self.width, 2.0).clamp(0.2, 60.0);
        self.taper = finite(self.taper, 0.0).clamp(0.0, 1.0);
    }
}

impl GlowEvent {
    pub fn normalize(&mut self) {
        let d = Self::default();
        self.strokes.iter_mut().for_each(Stroke::normalize);
        self.strokes.retain(|stroke| !stroke.points.is_empty());
        self.strokes.truncate(STROKES);
        self.ragged = finite(self.ragged, 0.0).clamp(0.0, 1.0);
        self.falloff = finite(self.falloff, 0.0).clamp(0.0, 1.0);
        self.nits = finite(self.nits, d.nits).clamp(0.0, 1.0e9);
        self.at = finite(self.at, 0.0).clamp(-1.0e7, 1.0e7);
        self.rise = finite(self.rise, 0.0).clamp(0.0, 1.0e7);
        self.half_life = finite(self.half_life, d.half_life).clamp(0.0, 1.0e7);
        self.cooling.retain(|p| p.iter().all(|v| v.is_finite()));
        for [after, share] in &mut self.cooling {
            *after = after.clamp(0.0, 1.0e7);
            *share = share.clamp(0.0, 1.0);
        }
        self.cooling.sort_by(|a, b| a[0].total_cmp(&b[0]));
        self.cooling.truncate(32);
        self.mark.depth = finite(self.mark.depth, 0.5).clamp(0.0, 1.0);
        self.mark.stain = finite(self.mark.stain, 0.0).clamp(0.0, 1.0);
        self.light_boost = finite(self.light_boost, 1.0).clamp(0.0, 1000.0);
    }

    /// The share of its hottest given off `age` seconds after it starts.
    pub fn curve(&self, age: f64) -> f64 {
        if age < 0.0 {
            return 0.0;
        }
        let rise = f64::from(self.rise);
        if age < rise {
            return age / rise;
        }
        let age = age - rise;
        let share = if let Some(first) = self.cooling.first() {
            let next = self.cooling.iter().position(|p| f64::from(p[0]) > age);
            // It is at its hottest when the curve begins.
            let (from, to) = match next {
                Some(0) => ([0.0, 1.0], *first),
                Some(i) => (self.cooling[i - 1], self.cooling[i]),
                None => {
                    let last = self.cooling[self.cooling.len() - 1];
                    (last, last)
                }
            };
            let [a, b] = [from, to].map(|p| p.map(f64::from));
            let t = ((age - a[0]) / (b[0] - a[0]).max(1e-9)).clamp(0.0, 1.0);
            a[1] + (b[1] - a[1]) * t
        } else if self.half_life > 0.0 {
            (-age / f64::from(self.half_life)).exp2()
        } else {
            1.0
        };
        if share < COLD { 0.0 } else { share }
    }

    /// What its shape alone is made of: the same for two events that differ
    /// only in time, color or strength.
    pub fn same_shape(&self, other: &Self) -> bool {
        self.strokes == other.strokes
            && self.ragged == other.ragged
            && self.falloff == other.falloff
    }
}

/// What a new glow starts out as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlowKind {
    /// A round crater, hot at once and cooling.
    Impact,
    /// A winding crack that opens slowly and stays warm.
    Fissure,
    /// A few spots run together, to paint on.
    Patch,
}

impl GlowKind {
    /// A glow of this kind about a place on the body.
    pub fn about(self, at: [f32; 2]) -> GlowEvent {
        let around = |points: &[[f32; 2]]| -> Vec<[f32; 2]> {
            let middle = place(at);
            // Kept its size towards the poles, where longitudes run together.
            let east = DVec3::Y.cross(middle);
            let east = if east.length() > 1e-3 {
                east.normalize()
            } else {
                DVec3::X
            };
            let north = middle.cross(east);
            (points.iter())
                .map(|[n, e]| {
                    let [n, e] = [n, e].map(|v| f64::from(*v).to_radians());
                    whereabouts(middle + (north * n + east * e))
                })
                .collect()
        };
        let stroke = |points: &[[f32; 2]], width: f32, taper: f32| Stroke {
            points: around(points),
            width,
            taper,
            erase: false,
        };
        match self {
            Self::Impact => GlowEvent {
                strokes: vec![stroke(&[[0.0, 0.0]], 12.0, 0.0)],
                falloff: 0.3,
                ragged: 0.1,
                ..GlowEvent::default()
            },
            Self::Fissure => GlowEvent {
                name: "Fissure".into(),
                strokes: vec![stroke(
                    &[
                        [-14.0, -16.0],
                        [-5.0, -9.0],
                        [-3.0, 0.0],
                        [7.0, 6.0],
                        [10.0, 17.0],
                    ],
                    1.8,
                    0.7,
                )],
                ragged: 0.5,
                falloff: 0.5,
                color: "#FF5A1E".into(),
                rise: 20.0,
                half_life: 600.0,
                mark: Mark {
                    kind: MarkKind::Crack,
                    depth: 0.8,
                    tint: "#1B1512".into(),
                    stain: 0.7,
                },
                ..GlowEvent::default()
            },
            Self::Patch => GlowEvent {
                name: "Patch".into(),
                strokes: vec![
                    stroke(&[[0.0, 0.0]], 6.0, 0.0),
                    stroke(&[[3.0, 6.0]], 4.0, 0.0),
                    stroke(&[[-4.0, -5.0]], 4.5, 0.0),
                ],
                ragged: 0.6,
                falloff: 0.6,
                nits: 60_000.0,
                mark: Mark {
                    kind: MarkKind::Burn,
                    depth: 0.0,
                    stain: 0.8,
                    ..Mark::default()
                },
                ..GlowEvent::default()
            },
        }
    }
}

impl LuminousBody {
    pub fn normalize(&mut self) {
        self.period = finite(self.period, 180.0).clamp(-1.0e7, 1.0e7);
        if self.period.abs() < 0.1 {
            self.period = 0.0;
        }
        self.phase = finite(self.phase, 0.0).rem_euclid(360.0);
        self.events.truncate(EVENTS);
        let mut taken: Vec<String> = Vec::new();
        for event in &mut self.events {
            event.normalize();
            if event.id.is_empty() || taken.contains(&event.id) {
                event.id = free_id(&taken);
            }
            taken.push(event.id.clone());
        }
    }

    /// An id no event here has.
    pub fn new_id(&self) -> String {
        let taken: Vec<String> = self.events.iter().map(|e| e.id.clone()).collect();
        free_id(&taken)
    }

    /// The event called `name`, by id first.
    pub fn event(&self, name: &str) -> Option<&GlowEvent> {
        (self.events.iter().find(|e| e.id == name))
            .or_else(|| self.events.iter().find(|e| e.name == name))
    }

    /// Degrees the body has turned about its up axis at `clock`, or nothing if
    /// something else turns it.
    pub fn turned(&self, clock: f64) -> Option<f64> {
        if self.period == 0.0 {
            return None;
        }
        let turns = clock / f64::from(self.period);
        Some((f64::from(self.phase) + turns.fract() * 360.0).rem_euclid(360.0))
    }
}

fn free_id(taken: &[String]) -> String {
    (1..)
        .map(|n| format!("glow{n}"))
        .find(|id| !taken.contains(id))
        .unwrap_or_default()
}

/// A body at one moment: all that the light of its events is worked out from.
/// Named as the planets' own samples are (study 470): an orbit, a solver or a
/// ship can fill one in, in the scene's axes. Longitude 0 is the body's -Z
/// here, which is where an actor faces, and theirs is +Z: half a turn apart.
#[derive(Debug, Clone, PartialEq)]
pub struct BodyFrame {
    /// Which body, the same for as long as its events are to be remembered.
    pub body: String,
    /// Its middle, in metres, in the scene.
    pub at: DVec3,
    /// In metres.
    pub radius: f64,
    /// From the body's axes to the scene's.
    pub turn: DQuat,
    /// The clock its events go by: whole steps over their rate.
    pub seconds: f64,
}

impl BodyFrame {
    /// Of plain numbers: metres, and a quaternion as x, y, z, w.
    pub fn new(body: &str, at: [f64; 3], radius: f64, turn: [f64; 4], seconds: f64) -> Self {
        Self {
            body: body.to_string(),
            at: at.into(),
            radius,
            turn: DQuat::from_array(turn),
            seconds,
        }
    }

    pub fn ball(&self) -> Ball {
        Ball {
            center: self.at,
            radius: self.radius,
        }
    }
}

/// An event's shape, worked out once and kept until it is edited.
#[derive(Debug, Clone)]
pub struct Shape {
    pub region: Region,
    pub patches: Vec<Patch>,
}

impl Shape {
    pub fn of(event: &GlowEvent) -> Self {
        let region = Region::of(event);
        Self {
            patches: region.patches(),
            region,
        }
    }
}

/// A far observer's signal from a round spot `extent` radians to its edge,
/// whose middle stands `angle` off the line to them, as a share of the same
/// spot face on. The round of each ring is solved exactly.
pub fn far_share(extent: f64, falloff: f64, angle: f64, rings: usize) -> f64 {
    let edge = extent.cos();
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
            let x = u.acos() / extent;
            sum += ring * (1.0 - falloff * x * x);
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

/// The light an event of one nit sends to a place.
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

/// What an event of `shape` on `body` sends to `eye`, past the other `bodies`.
pub fn arriving(body: &BodyFrame, shape: &Shape, eye: DVec3, bodies: &[Ball]) -> Arriving {
    let ball = body.ball();
    let inward = body.turn.normalize().inverse();
    let blockers: Vec<Ball> = (bodies.iter())
        .filter(|b| b.overlaps(&ball, eye))
        // Everything else happens in the body's own frame.
        .map(|b| Ball {
            center: inward * (b.center - ball.center),
            radius: b.radius,
        })
        .collect();
    let light = sum(shape, ball.radius, inward * (eye - ball.center), &blockers);
    Arriving {
        towards: inward.inverse() * light.towards,
        ..light
    }
}

/// What the same event would send there if its middle faced `eye` with nothing
/// in the way: what "how much of it shows" is a share of.
pub fn face_on(body: &BodyFrame, shape: &Shape, eye: DVec3) -> f64 {
    let distance = (eye - body.at).length();
    sum(shape, body.radius, shape.region.middle * distance, &[]).lux
}

/// The patches added up for an eye in the body's own frame.
fn sum(shape: &Shape, radius: f64, eye: DVec3, blockers: &[Ball]) -> Arriving {
    let distance = eye.length();
    if radius <= 0.0 || distance < radius * NEAREST {
        return Arriving::default();
    }
    // Past the horizon even the near edge can't be seen.
    let off = shape.region.middle.dot(eye / distance);
    if off.clamp(-1.0, 1.0).acos() - shape.region.reach >= (radius / distance).acos() {
        return Arriving::default();
    }
    let (mut light, mut middle, mut weight) = (DVec3::ZERO, DVec3::ZERO, 0.0);
    for patch in &shape.patches {
        let at = patch.normal * radius;
        let ray = eye - at;
        let facing = patch.normal.dot(ray);
        if facing <= 0.0 || blockers.iter().any(|b| b.blocks(eye, at)) {
            continue;
        }
        let d2 = ray.length_squared();
        // Radiance times the patch's solid angle seen from the eye.
        let part = patch.weight * facing * radius * radius / (d2 * d2.sqrt());
        light -= ray / d2.sqrt() * part;
        middle += at * part;
        weight += part;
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

#[cfg(test)]
mod tests;
