//! What a run measures along: the corridors in the world and the ways
//! between them. Movement and navigation read this through the block verbs,
//! scripts read the same ones, and Rust code can call it straight.

use super::kernel::network::{Leg, Line, Network};
use super::kernel::{Along, Near, Pose, Standing};
use super::{Join, Track};
use crate::sense::{self, Sensors};
use glam::{DQuat, DVec3, EulerRot};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Every corridor in the world, by the actor carrying it.
#[derive(Debug, Clone, Default)]
pub struct CorridorSense {
    pub tracks: BTreeMap<String, Arc<Track>>,
    pub network: Network,
}

impl CorridorSense {
    /// From each corridor with its track, its joins and its actor's scale.
    pub fn new(all: impl IntoIterator<Item = (String, Arc<Track>, Vec<Join>, f64)>) -> Self {
        let mut out = Self::default();
        let mut lines = BTreeMap::new();
        for (id, track, joins, scale) in all {
            lines.insert(id.clone(), Line::of(&track, &joins, scale));
            out.tracks.insert(id, track);
        }
        out.network = Network::new(lines);
        out
    }
}

/// Where an actor holds its corridor.
fn stand<'a>(sensors: &Sensors, track: &'a Track, id: &str) -> Option<Standing<'a>> {
    let actor = sensors.actors.get(id)?;
    let [x, y, z] = actor.rotation.map(|d| f64::from(d).to_radians());
    Some(Standing {
        track,
        place: DVec3::from(actor.position.map(f64::from)),
        turn: DQuat::from_euler(EulerRot::XYZ, x, y, z),
        scale: f64::from(actor.scale.abs()).max(1e-6),
    })
}

/// A corridor where its actor is placed, before any run.
pub fn stood<'a>(track: &'a Track, at: &crate::scene::Placement) -> Standing<'a> {
    let [x, y, z] = at.rotation.map(|d| f64::from(d).to_radians());
    Standing::new(
        track,
        at.position.map(f64::from),
        DQuat::from_euler(EulerRot::XYZ, x, y, z).to_array(),
        f64::from(at.scale),
    )
}

fn with<R>(
    corridor: &str,
    f: impl FnOnce(&Sensors, Standing) -> Result<R, String>,
) -> Result<R, String> {
    sense::read(|s| {
        let name = || {
            s.actors
                .get(corridor)
                .map_or(corridor, |a| a.name.as_str())
                .to_owned()
        };
        let Some(track) = s.corridors.tracks.get(corridor) else {
            return Err(
                if s.actors
                    .get(corridor)
                    .is_some_and(|a| a.attached.contains("Corridor"))
                {
                    format!("{} isn't baked: open it and fix what stops it", name())
                } else {
                    format!("{} has no Corridor: name an actor that has one", name())
                },
            );
        };
        let standing =
            stand(s, track, corridor).ok_or_else(|| format!("{} isn't in the world", name()))?;
        f(s, standing)
    })
}

/// `line` as a block says it: metres to the right, or a lane.
fn line(text: &str) -> Along<'_> {
    let text = text.trim();
    match text.parse::<f64>() {
        _ if text.is_empty() => Along::Right(0.0),
        Ok(right) if right.is_finite() => Along::Right(right),
        _ => Along::Lane(text),
    }
}

pub fn length(corridor: &str) -> Result<f64, String> {
    with(corridor, |_, on| Ok(on.length()))
}

/// The place `metres` along a corridor, on a line beside it.
pub fn at(corridor: &str, beside: &str, metres: f64, up: f64) -> Result<Pose, String> {
    with(corridor, |_, on| {
        on.on(line(beside), metres, up).ok_or_else(|| {
            if !metres.is_finite() {
                return "How far along a corridor has to be a number".into();
            }
            let lanes: Vec<&str> = on.track.lanes().iter().map(|l| l.name.as_str()).collect();
            format!(
                "There is no lane called \"{}\" here: use {}",
                beside.trim(),
                match lanes.is_empty() {
                    true => "metres to the right".to_owned(),
                    false => format!("{}, or metres to the right", lanes.join(", ")),
                }
            )
        })
    })
}

/// Where an actor is beside a corridor.
pub fn near(corridor: &str, actor: &str) -> Result<Near, String> {
    with(corridor, |s, on| {
        let actor = s
            .actors
            .get(actor)
            .ok_or_else(|| format!("{actor} isn't in the world"))?;
        Ok(on.nearest(DVec3::from(actor.position.map(f64::from))))
    })
}

/// The corridor nearest to a place, and where along it.
pub fn nearest(place: [f32; 3]) -> Option<(String, Near)> {
    let place = DVec3::from(place.map(f64::from));
    sense::read(|s| {
        s.corridors
            .tracks
            .iter()
            .filter_map(|(id, track)| Some((id, stand(s, track, id)?.nearest(place))))
            .min_by(|a, b| a.1.distance.total_cmp(&b.1.distance))
            .map(|(id, near)| (id.clone(), near))
    })
}

/// The shortest way over joined corridors from near one actor to near
/// another. `None` when no join leads there.
pub fn route(from: &str, to: &str) -> Result<Option<Vec<Leg>>, String> {
    let end = |actor: &str| {
        let place = sense::read(|s| s.actors.get(actor).map(|a| a.position))
            .ok_or_else(|| format!("{actor} isn't in the world"))?;
        nearest(place).ok_or_else(|| "There are no corridors here: add one".to_owned())
    };
    let ((a, start), (b, goal)) = (end(from)?, end(to)?);
    Ok(sense::read(|s| {
        s.corridors
            .network
            .route((&a, start.along), (&b, goal.along))
    }))
}

/// How far a leg goes. One round through a closed corridor's join goes the
/// other way about.
pub fn long(leg: &Leg) -> f64 {
    let straight = (leg.to - leg.from).abs();
    if !leg.round {
        return straight;
    }
    sense::read(|s| {
        s.corridors
            .network
            .line(&leg.corridor)
            .map_or(straight, |line| line.length - straight)
    })
}
