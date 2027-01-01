//! What blocks ask about luminous bodies.

use super::{Arriving, Ball, BodyFrame, Shape, arriving, face_on};
use crate::physics::query::{self, QueryFilter, QueryRequest, TriggerPolicy};
use glam::DVec3;
use std::sync::Arc;

/// One event as the last step left it.
#[derive(Debug, Clone)]
pub struct SensedGlow {
    pub id: String,
    pub name: String,
    pub nits: f64,
    /// The share of its hottest given off now.
    pub heat: f64,
    pub shape: Arc<Shape>,
}

/// One body as the last step left it.
#[derive(Debug, Clone)]
pub struct SensedBody {
    pub frame: BodyFrame,
    pub glows: Vec<SensedGlow>,
}

/// The luminous bodies and the clock they all go by, for blocks to read.
#[derive(Debug, Clone, Default)]
pub struct LuminousSense {
    /// Whether the world has told yet. Before its first tick every answer is 0.
    pub told: bool,
    /// Seconds.
    pub clock: f64,
    pub bodies: Vec<SensedBody>,
}

impl LuminousSense {
    fn others(&self, body: &SensedBody) -> Vec<Ball> {
        (self.bodies.iter())
            .filter(|b| b.frame.body != body.frame.body)
            .map(|b| b.frame.ball())
            .collect()
    }
}

/// A question a block asks about a glow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Percent of its hottest it gives off. The place doesn't matter.
    Heat,
    /// Percent of the face-on light that gets to a place, hot or cold.
    Shows,
    /// Lux at a place now, under the open sky there.
    Lux,
    /// Lux at a place now, 0 behind a wall or under a roof.
    LuxInside,
}

fn sensed() -> Option<Arc<LuminousSense>> {
    let sense = crate::sense::read(|s| s.luminous.clone());
    sense.told.then_some(sense)
}

fn find<'a>(sense: &'a LuminousSense, body: &str) -> Result<&'a SensedBody, String> {
    (sense.bodies.iter().find(|b| b.frame.body == body))
        .ok_or_else(|| format!("\"{body}\" is no luminous body: pick a sphere that is one"))
}

/// The glows called `event` on a body, or all of them for no name.
fn named<'a>(body: &'a SensedBody, event: &str) -> Result<Vec<&'a SensedGlow>, String> {
    let event = event.trim();
    if event.is_empty() {
        return Ok(body.glows.iter().collect());
    }
    let called = |g: &&SensedGlow| g.id == event || g.name.eq_ignore_ascii_case(event);
    let found: Vec<_> = body.glows.iter().filter(called).collect();
    if found.is_empty() {
        let names: Vec<_> = body.glows.iter().map(|g| g.name.as_str()).collect();
        return Err(format!(
            "nothing called \"{event}\" glows there: it has {}",
            if names.is_empty() {
                "nothing that glows".into()
            } else {
                names.join(", ")
            }
        ));
    }
    Ok(found)
}

fn eye_of(at: &str) -> Result<DVec3, String> {
    crate::sense::read(|s| s.find(at).map(|a| a.position))
        .map(|eye| DVec3::from(eye.map(f64::from)))
        .ok_or_else(|| format!("no actor \"{at}\": pick one in the scene"))
}

/// Answers `ask` for what is called `event` on `body`, at the actor `at`. More
/// than one glow adds up, and for heat the hottest counts.
pub fn answer(ask: Ask, body: &str, event: &str, at: &str) -> Result<f64, String> {
    let Some(sense) = sensed() else {
        return Ok(0.0);
    };
    let body = find(&sense, body)?;
    let glows = named(body, event)?;
    if ask == Ask::Heat {
        return Ok(glows.iter().map(|g| g.heat).fold(0.0, f64::max) * 100.0);
    }
    let eye = eye_of(at)?;
    let others = sense.others(body);
    let (mut sum, mut full) = (0.0, 0.0);
    for glow in glows {
        let light = arriving(&body.frame, &glow.shape, eye, &others);
        if ask == Ask::Shows {
            sum += light.lux;
            full += face_on(&body.frame, &glow.shape, eye);
        } else if light.lux > 0.0
            && glow.heat > 0.0
            && (ask == Ask::Lux || !roofed(&sense, at, eye, &light))
        {
            sum += light.lux * glow.nits * glow.heat;
        }
    }
    Ok(match ask {
        Ask::Shows if full > 0.0 => sum / full * 100.0,
        Ask::Shows => 0.0,
        _ => sum,
    })
}

/// Whether something solid stands between an actor and the light.
fn roofed(sense: &LuminousSense, at: &str, eye: DVec3, light: &Arriving) -> bool {
    let ray = QueryRequest::Ray {
        from: eye.as_vec3().to_array(),
        to: (eye + light.towards * light.distance).as_vec3().to_array(),
        all: false,
    };
    let filter = QueryFilter {
        // Not as the actor: glass it can walk through still lets light by, but
        // a wall on a layer it ignores does not.
        exclude_actors: (sense.bodies.iter().map(|b| b.frame.body.clone()))
            .chain([at.to_string()])
            .collect(),
        triggers: TriggerPolicy::Ignore,
        ..Default::default()
    };
    query::available() && !query::dispatch(&ray, &filter, 1).hits.is_empty()
}

/// What keeps the light of `event` from the actor `at`: "nothing" when all or
/// some of it gets there.
pub fn hidden_by(body: &str, event: &str, at: &str) -> Result<&'static str, String> {
    let Some(sense) = sensed() else {
        return Ok("not glowing");
    };
    let body = find(&sense, body)?;
    let glows = named(body, event)?;
    let eye = eye_of(at)?;
    let others = sense.others(body);
    // The one that gets farthest says it.
    let mut why = (0, "not glowing");
    for glow in glows.iter().filter(|g| g.heat > 0.0) {
        let open = arriving(&body.frame, &glow.shape, eye, &[]);
        let light = arriving(&body.frame, &glow.shape, eye, &others);
        let found = if open.lux <= 0.0 {
            (1, "its own body")
        } else if light.lux <= 0.0 {
            (2, "another body")
        } else if roofed(&sense, at, eye, &light) {
            (3, "a wall")
        } else {
            (4, "nothing")
        };
        why = why.max(found);
    }
    Ok(why.1)
}
