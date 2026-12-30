//! The solid ground round a machine: what is in a mover's way, whether a
//! person can stand somewhere, and how far things are.
//!
//! It reads boxes, balls and capsules, all as the boxes round them. Terrain,
//! meshes and corridors it can't read, and says so instead of guessing: only
//! playing it can tell about those.

use super::check::{Bound, Trouble};
use super::spec::*;
use crate::physics::geometry::Solid3;
use crate::physics::plan::{PhysicsPlan, PlannedShape};
use crate::physics::spec::Axis;
use crate::physics::{PhysicsSettings, ownership::actor_worlds};
use crate::project::Actor;
use crate::scene::Mode;
use glam::{Mat3, Mat4, Quat, Vec3};
use std::collections::{HashMap, HashSet};

/// What a person takes up: as wide as the stock player, and as tall.
pub const PERSON: Vec3 = Vec3::new(0.35, 0.875, 0.35);

/// A box standing any way round.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    pub at: Vec3,
    pub turn: Quat,
    pub half: Vec3,
}

impl Block {
    pub fn new(at: Vec3, turn: Quat, half: Vec3) -> Self {
        Self { at, turn, half }
    }

    /// Someone whose feet are at `feet`, a hair above the floor.
    pub fn person(feet: Vec3) -> Self {
        Self::new(feet + Vec3::Y * (PERSON.y + 0.05), Quat::IDENTITY, PERSON)
    }

    fn reach(&self) -> f32 {
        self.half.length()
    }

    /// Whether the two share any space (separating axes).
    pub fn meets(&self, other: &Block) -> bool {
        let between = other.at - self.at;
        if between.length() > self.reach() + other.reach() {
            return false;
        }
        let (a, b) = (Mat3::from_quat(self.turn), Mat3::from_quat(other.turn));
        let apart = |axis: Vec3| {
            let long = axis.length();
            if long < 1e-5 {
                return false;
            }
            let axis = axis / long;
            let wide = |m: &Mat3, half: Vec3| {
                (m.x_axis.dot(axis) * half.x).abs()
                    + (m.y_axis.dot(axis) * half.y).abs()
                    + (m.z_axis.dot(axis) * half.z).abs()
            };
            between.dot(axis).abs() >= wide(&a, self.half) + wide(&b, other.half)
        };
        let (a_axes, b_axes) = (
            [a.x_axis, a.y_axis, a.z_axis],
            [b.x_axis, b.y_axis, b.z_axis],
        );
        !a_axes.iter().chain(&b_axes).any(|axis| apart(*axis))
            && !(a_axes.iter()).any(|x| b_axes.iter().any(|y| apart(x.cross(*y))))
    }

    /// How far down a ray it is met, if it is.
    fn hit(&self, from: Vec3, along: Vec3) -> Option<f32> {
        let back = self.turn.inverse();
        let (from, along) = (back * (from - self.at), back * along);
        let (mut near, mut far) = (0.0f32, f32::INFINITY);
        for axis in 0..3 {
            if along[axis].abs() < 1e-7 {
                if from[axis].abs() > self.half[axis] {
                    return None;
                }
                continue;
            }
            let one = (-self.half[axis] - from[axis]) / along[axis];
            let two = (self.half[axis] - from[axis]) / along[axis];
            near = near.max(one.min(two));
            far = far.min(one.max(two));
        }
        (near <= far).then_some(near)
    }
}

/// One solid thing and whose it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Solid {
    pub actor: String,
    /// The actor whose body carries it, or its own.
    pub body: String,
    pub name: String,
    pub block: Block,
}

/// Everything solid in a scene.
#[derive(Debug, Clone, Default)]
pub struct Ground {
    pub solids: Vec<Solid>,
    /// Actors with a shape that can't be read here.
    pub unread: Vec<String>,
    worlds: HashMap<String, Mat4>,
}

impl Ground {
    pub fn of(actors: &[Actor], settings: &PhysicsSettings) -> Self {
        let plan = PhysicsPlan::build(actors, Mode::ThreeD, settings);
        let worlds = actor_worlds(actors);
        let names: HashMap<&str, &str> = actors
            .iter()
            .map(|a| (a.id.as_str(), a.name.as_str()))
            .collect();
        let mut out = Self::default();
        for collider in &plan.colliders {
            if collider.trigger || !collider.enabled {
                continue;
            }
            let body = collider.body_actor.as_ref().unwrap_or(&collider.actor);
            let name = names
                .get(collider.actor.as_str())
                .copied()
                .unwrap_or("something");
            let half = match &collider.shape {
                PlannedShape::Three(Solid3::Cuboid { half }) => Vec3::from(*half),
                PlannedShape::Three(Solid3::Ball { radius }) => Vec3::splat(*radius),
                PlannedShape::Three(Solid3::Capsule {
                    axis,
                    half_segment,
                    radius,
                }) => {
                    let mut half = Vec3::splat(*radius);
                    let along = match axis {
                        Axis::X => 0,
                        Axis::Y => 1,
                        Axis::Z => 2,
                    };
                    half[along] += half_segment;
                    half
                }
                _ => {
                    out.unread.push(name.to_string());
                    continue;
                }
            };
            let Some(frame) = worlds.get(body) else {
                continue;
            };
            let (_, turn, at) = frame.to_scale_rotation_translation();
            out.solids.push(Solid {
                actor: collider.actor.clone(),
                body: body.clone(),
                name: name.to_string(),
                block: Block::new(
                    at + turn * Vec3::from(collider.position),
                    (turn * Quat::from_array(collider.rotation)).normalize(),
                    half,
                ),
            });
        }
        out.worlds = worlds;
        out
    }

    /// Everything but what `skip` picks.
    pub fn without(&self, skip: impl Fn(&Solid) -> bool) -> Self {
        Self {
            solids: self.solids.iter().filter(|s| !skip(s)).cloned().collect(),
            unread: self.unread.clone(),
            worlds: self.worlds.clone(),
        }
    }

    /// Where an actor stands.
    pub fn stands(&self, actor: &str) -> Option<(Vec3, Quat)> {
        let (_, turn, at) = self.worlds.get(actor)?.to_scale_rotation_translation();
        Some((at, turn))
    }

    /// The first thing that shares space with `block`.
    pub fn in_way(&self, block: &Block) -> Option<&Solid> {
        self.solids.iter().find(|s| s.block.meets(block))
    }

    pub fn clear(&self, block: &Block) -> bool {
        self.in_way(block).is_none()
    }

    /// The first thing a ray meets, and how far off.
    pub fn ray(&self, from: Vec3, along: Vec3, far: f32) -> Option<(f32, &Solid)> {
        self.solids
            .iter()
            .filter_map(|s| Some((s.block.hit(from, along)?, s)))
            .filter(|(at, _)| *at <= far)
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// The top of the floor under `at`, no further down than `drop`.
    pub fn floor(&self, at: Vec3, drop: f32) -> Option<f32> {
        let (far, _) = self.ray(at + Vec3::Y * 0.3, Vec3::NEG_Y, drop + 0.3)?;
        // A ray that begins inside something met no floor.
        (far > 1e-4).then_some(at.y + 0.3 - far)
    }

    /// Where someone's feet are at `at`, or why nobody can stand there.
    pub fn standing(&self, at: Vec3) -> Result<Vec3, String> {
        let Some(floor) = self.floor(at, 3.0) else {
            return Err("there is no floor under it".into());
        };
        let feet = Vec3::new(at.x, floor, at.z);
        match self.in_way(&Block::person(feet)) {
            Some(solid) => Err(format!("{} takes up the room there", solid.name)),
            None => Ok(feet),
        }
    }
}

/// How a mover's actor stands when it is `at` along its drive, given how it
/// stands in the scene. `None` for a drive that isn't straight or round.
pub fn posed(mover: &Mover, actor: &Actor, at: f32, stood: (Vec3, Quat)) -> Option<(Vec3, Quat)> {
    let (place, turn) = stood;
    let home = home_of(mover);
    match &mover.drive {
        Drive::Slide { axis } => {
            let axis = Vec3::from(*axis).normalize_or_zero();
            Some((place + turn * axis * (at - home), turn))
        }
        Drive::Turn { axis } => {
            let axis = Vec3::from(*axis).normalize_or_zero();
            Some((
                place,
                turn * Quat::from_axis_angle(axis, (at - home).to_radians()),
            ))
        }
        Drive::Joint { constraint } => {
            use crate::physics::joints::ConstraintKind;
            let (_, spec) = (actor.components.constraints().enumerate())
                .find(|(i, c)| c.handle(*i).eq_ignore_ascii_case(constraint.trim()))?;
            let axis = Vec3::from(spec.axis).normalize_or_zero();
            match spec.kind {
                ConstraintKind::Slider => Some((place + turn * axis * at, turn)),
                ConstraintKind::Hinge => {
                    let anchor = Vec3::from(spec.anchor);
                    let turned = turn * Quat::from_axis_angle(axis, at.to_radians());
                    Some((place + turn * anchor - turned * anchor, turned))
                }
                _ => None,
            }
        }
        Drive::Rail { .. } => None,
    }
}

/// Where along its drive a mover stands as it is in the scene. A joint reads
/// 0 there by itself. The others stand at the stop they begin at.
pub fn home_of(mover: &Mover) -> f32 {
    if matches!(mover.drive, Drive::Joint { .. }) {
        return 0.0;
    }
    let first = mover.stops.iter().find(|s| s.id == mover.start);
    first.or(mover.stops.first()).map_or(0.0, |s| s.at)
}

/// Everything about a machine that its surroundings make impossible.
pub fn look(
    spec: &MachineSpec,
    bound: &Bound,
    actors: &[Actor],
    settings: &PhysicsSettings,
) -> Vec<Trouble> {
    let ground = Ground::of(actors, settings);
    let mut out = Vec::new();
    let by_id: HashMap<&str, &Actor> = actors.iter().map(|a| (a.id.as_str(), a)).collect();
    // Movers, cargo and people get out of the way. Scenery doesn't.
    let mut loose: HashSet<&str> = (spec.parts.iter().zip(&bound.parts))
        .filter(|(p, _)| matches!(p.does, Does::Mover(_)))
        .filter_map(|(_, actor)| actor.as_deref())
        .collect();
    let bodies = actors.iter().filter(|a| {
        let moves = a.components.rigidbody().map(|r| r.body_type);
        a.components.contains("CharacterMotor")
            || moves.is_some_and(|b| b != crate::physics::spec::BodyType::Static)
    });
    loose.extend(bodies.map(|a| a.id.as_str()));
    let scenery = ground.without(|s| loose.contains(s.body.as_str()));
    let mut unread = false;
    for (part, actor) in spec.parts.iter().zip(&bound.parts) {
        let (Does::Mover(mover), Some(id)) = (&part.does, actor) else {
            continue;
        };
        let (Some(actor), Some(stood)) = (by_id.get(id.as_str()), ground.stands(id)) else {
            continue;
        };
        unread = true;
        if let Some((stop, solid)) = first_hit(mover, actor, stood, &ground, &scenery, id) {
            out.push(Trouble::new(
                &part.id,
                format!(
                    "{} is in the way of {} on its way to {stop}: move one of them",
                    solid.name,
                    part.title()
                ),
            ));
        }
    }
    let stands = |actor: &Option<String>| ground.stands(actor.as_deref()?).map(|(at, _)| at);
    for (place, actor) in spec.places.iter().zip(&bound.places) {
        // One that goes along with a mover has its floor there.
        let Some(at) = stands(actor).filter(|_| place.on.is_empty()) else {
            continue;
        };
        if let Err(why) = scenery.standing(at) {
            let title = spec.title(&place.id);
            let trouble = if ground.unread.is_empty() {
                Trouble::new
            } else {
                Trouble::warn
            };
            out.push(trouble(
                &place.id,
                format!("Nobody can stand at {title}: {why}"),
            ));
        }
    }
    for (part, actor) in spec.parts.iter().zip(&bound.parts) {
        let (Does::Control(control), Some(at)) = (&part.does, stands(actor)) else {
            continue;
        };
        let from = (spec.places.iter().zip(&bound.places)).find(|(p, _)| p.id == control.place);
        if let Some(from) = from.and_then(|(_, actor)| stands(actor))
            && control.reach > 0.0
        {
            // Someone at a place moves about it a little.
            let far = Vec3::new(at.x - from.x, 0.0, at.z - from.z).length();
            if far > control.reach + 3.0 {
                out.push(Trouble::warn(
                    &part.id,
                    format!(
                        "{} is {far:.1} m from {}, and is worked from {:.1} m: move one nearer",
                        part.title(),
                        spec.title(&control.place),
                        control.reach
                    ),
                ));
            }
        }
    }
    if unread && !ground.unread.is_empty() {
        let mut names = ground.unread.clone();
        names.sort();
        names.dedup();
        names.truncate(4);
        out.push(Trouble::warn(
            "",
            format!(
                "Nothing here can read the shape of {}: play it to see what is in the way",
                names.join(", ")
            ),
        ));
    }
    out
}

/// The first thing a mover runs into on the way from where it begins to any
/// of its stops.
fn first_hit<'a>(
    mover: &'a Mover,
    actor: &Actor,
    stood: (Vec3, Quat),
    ground: &Ground,
    scenery: &'a Ground,
    id: &str,
) -> Option<(&'a str, &'a Solid)> {
    const SAMPLES: usize = 24;
    let own: Vec<Block> = (ground.solids.iter())
        .filter(|s| s.body == id)
        .map(|s| Block {
            // Things that only touch aren't in the way.
            half: (s.block.half - Vec3::splat(0.02)).max(Vec3::splat(0.005)),
            ..s.block
        })
        .collect();
    let touching: HashSet<&str> = own
        .iter()
        .flat_map(|b| scenery.solids.iter().filter(move |s| s.block.meets(b)))
        .map(|s| s.actor.as_str())
        .collect();
    let begin = home_of(mover);
    for stop in &mover.stops {
        for n in 1..=SAMPLES {
            let at = begin + (stop.at - begin) * n as f32 / SAMPLES as f32;
            let (place, turn) = posed(mover, actor, at, stood)?;
            let by = turn * stood.1.inverse();
            for block in &own {
                let moved = Block {
                    at: place + by * (block.at - stood.0),
                    turn: (by * block.turn).normalize(),
                    half: block.half,
                };
                let hit = (scenery.solids.iter())
                    .find(|s| !touching.contains(s.actor.as_str()) && s.block.meets(&moved));
                if let Some(solid) = hit {
                    return Some((&stop.id, solid));
                }
            }
        }
    }
    None
}
