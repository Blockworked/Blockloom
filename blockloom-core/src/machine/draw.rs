//! A machine as lines in the scene: what is wired to what, where each mover
//! goes, and the ways between places.

use super::check::{PortType, bind, ports};
use super::spec::*;
use super::survey::{Block, Ground, home_of, posed};
use crate::physics::PhysicsSettings;
use crate::project::Actor;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What a line stands for, which is what it is colored by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ink {
    Signal,
    Shaft,
    Stock,
    /// A wire that is cut.
    Cut,
    /// Where a mover will stand.
    Stop,
    Place,
    Way,
    /// Something that isn't there yet.
    Ghost,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub ink: Ink,
}

#[derive(Default)]
struct Pen(Vec<Stroke>);

impl Pen {
    fn line(&mut self, a: Vec3, b: Vec3, ink: Ink) {
        if a.is_finite() && b.is_finite() {
            let (a, b) = (a.into(), b.into());
            self.0.push(Stroke { a, b, ink });
        }
    }

    /// A line with a head at `b`.
    fn arrow(&mut self, a: Vec3, b: Vec3, ink: Ink) {
        self.line(a, b, ink);
        let back = (a - b).normalize_or_zero() * 0.25;
        let side = back.cross(Vec3::Y).normalize_or(Vec3::X) * 0.1;
        self.line(b, b + back + side, ink);
        self.line(b, b + back - side, ink);
    }

    fn block(&mut self, block: &Block, ink: Ink) {
        let corner = |i: usize| {
            let sign = |bit: usize| if i & bit == 0 { -1.0 } else { 1.0 };
            block.at + block.turn * (block.half * Vec3::new(sign(1), sign(2), sign(4)))
        };
        for i in 0..8 {
            for bit in [1, 2, 4] {
                if i & bit == 0 {
                    self.line(corner(i), corner(i | bit), ink);
                }
            }
        }
    }

    fn ring(&mut self, at: Vec3, radius: f32, ink: Ink) {
        let point = |i: usize| {
            let angle = i as f32 / 16.0 * std::f32::consts::TAU;
            at + Vec3::new(angle.cos(), 0.0, angle.sin()) * radius
        };
        (0..16).for_each(|i| self.line(point(i), point(i + 1), ink));
    }
}

/// The lines of the machine on `root`. `ghosts` are actors that are only
/// proposed, drawn as outlines too.
pub fn strokes(
    actors: &[Actor],
    settings: &PhysicsSettings,
    root: &str,
    ghosts: &[String],
) -> Vec<Stroke> {
    let mut pen = Pen::default();
    let Some(actor) = actors.iter().find(|a| a.id == root) else {
        return pen.0;
    };
    let Some(spec) = actor.components.machine() else {
        return pen.0;
    };
    let ground = Ground::of(actors, settings);
    let by_id: HashMap<&str, &Actor> = actors.iter().map(|a| (a.id.as_str(), a)).collect();
    let (bound, _) = bind(spec, actor, actors);
    for solid in &ground.solids {
        if ghosts.contains(&solid.actor) {
            pen.block(&solid.block, Ink::Ghost);
        }
    }
    let stands = |id: &str| ground.stands(id).map(|(at, _)| at);
    let mut spots: HashMap<&str, Vec3> = HashMap::new();
    for (part, id) in spec.parts.iter().zip(&bound.parts) {
        if let Some(at) = id.as_deref().and_then(stands) {
            spots.insert(&part.id, at);
        }
    }
    // What is nowhere in the world hangs over the middle of what it is wired
    // to, and over the machine when that is nowhere either.
    let mut hanging: Vec<Vec3> = Vec::new();
    let mut left: Vec<&str> = (spec.parts.iter().map(|p| p.id.as_str()))
        .filter(|id| !spots.contains_key(id))
        .collect();
    while !left.is_empty() {
        let near = |id: &str| {
            let ends = spec.wires.iter().filter_map(|wire| {
                match (wire.from.part.as_str(), wire.to.part.as_str()) {
                    (from, to) if from == id => spots.get(to),
                    (from, to) if to == id => spots.get(from),
                    _ => None,
                }
            });
            let ends: Vec<Vec3> = ends.copied().collect();
            (!ends.is_empty()).then(|| ends.iter().sum::<Vec3>() / ends.len() as f32)
        };
        let next = left.iter().position(|id| near(id).is_some()).unwrap_or(0);
        let id = left.remove(next);
        let mut at = near(id).unwrap_or_else(|| stands(root).unwrap_or_default()) + Vec3::Y;
        while hanging.iter().any(|other| other.distance(at) < 0.4) {
            at.y += 0.45;
        }
        pen.ring(at, 0.12, Ink::Signal);
        hanging.push(at);
        spots.insert(id, at);
    }
    for (part, id) in spec.parts.iter().zip(&bound.parts) {
        let (Does::Mover(mover), Some(id)) = (&part.does, id) else {
            continue;
        };
        let (Some(actor), Some(stood)) = (by_id.get(id.as_str()), ground.stands(id)) else {
            continue;
        };
        let mut was = stood.0;
        for stop in &mover.stops {
            if (stop.at - home_of(mover)).abs() < 1e-3 {
                continue;
            }
            let Some((at, turn)) = posed(mover, actor, stop.at, stood) else {
                continue;
            };
            let by: Quat = turn * stood.1.inverse();
            for solid in ground.solids.iter().filter(|s| s.body == *id) {
                let block = Block::new(
                    at + by * (solid.block.at - stood.0),
                    by * solid.block.turn,
                    solid.block.half,
                );
                pen.block(&block, Ink::Stop);
            }
            pen.line(was, at, Ink::Stop);
            was = at;
        }
    }
    let kind = |end: &End| {
        let part = spec.part(&end.part)?;
        let port = ports(&part.does).into_iter().find(|p| p.name == end.port);
        port.map(|p| p.kind)
    };
    for wire in &spec.wires {
        let (Some(a), Some(b)) = (
            spots.get(wire.from.part.as_str()),
            spots.get(wire.to.part.as_str()),
        ) else {
            continue;
        };
        let ink = match (wire.cut, kind(&wire.from)) {
            (true, _) => Ink::Cut,
            (_, Some(PortType::Shaft)) => Ink::Shaft,
            (_, Some(PortType::Stock)) => Ink::Stock,
            _ => Ink::Signal,
        };
        pen.arrow(*a, *b, ink);
    }
    let mut places: HashMap<&str, Vec3> = HashMap::new();
    for (place, id) in spec.places.iter().zip(&bound.places) {
        if let Some(at) = id.as_deref().and_then(stands) {
            pen.ring(at + Vec3::Y * 0.05, 0.4, Ink::Place);
            places.insert(&place.id, at + Vec3::Y * 0.05);
        }
    }
    for way in &spec.ways {
        if let (Some(a), Some(b)) = (places.get(way.from.as_str()), places.get(way.to.as_str())) {
            pen.arrow(*a, *b, Ink::Way);
        }
    }
    pen.0
}
