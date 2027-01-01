//! What a prop and the things around it look like from the side, as outlines:
//! enough to draw it move without the game.

use super::geometry::{MeshShape, Solid2, Solid3};
use super::ownership::actor_worlds;
use super::plan::{ColliderPlan, PhysicsPlan, PlannedShape};
use super::spec::Axis;
use super::{BodyType, PhysicsSettings};
use crate::project::Actor;
use crate::scene::{Mode, Visual};
use glam::{Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

type Outline = Vec<[f32; 2]>;

/// Right and up as they are drawn, in the scene's units. The side is the one
/// it swings or goes across.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Side {
    /// The prop where it stands in its scene.
    pub prop: Vec<Outline>,
    /// What stays where it is.
    pub around: Vec<Outline>,
    /// What it turns about. Turned further counts up against the clock.
    pub pivot: Option<[f32; 2]>,
    /// Which way out is, for something that goes along a line.
    pub way: [f32; 2],
    /// Where the prop's own spot is.
    pub at: [f32; 2],
}

/// How a prop is watched.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Watched {
    /// How high it is.
    Height,
    /// About its hinge.
    Turn,
    /// Along a line. All zeros is the way its joint lets it go.
    Along([f32; 3]),
}

/// The far corners of a few spots.
fn hull(mut all: Vec<Vec2>) -> Outline {
    all.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    all.dedup_by(|a, b| a.distance(*b) < 1e-5);
    if all.len() < 3 {
        return all.iter().map(Vec2::to_array).collect();
    }
    let half = |points: &mut dyn Iterator<Item = &Vec2>| {
        let mut out: Vec<Vec2> = vec![];
        for p in points {
            while let [.., a, b] = out[..]
                && (b - a).perp_dot(*p - b) <= 0.0
            {
                out.pop();
            }
            out.push(*p);
        }
        out.pop();
        out
    };
    let mut out = half(&mut all.iter());
    out.extend(half(&mut all.iter().rev()));
    out.iter().map(Vec2::to_array).collect()
}

/// Spots all over the outside of a shape, in its own frame.
fn spots(shape: &PlannedShape) -> Vec<Vec3> {
    let round = |middle: Vec3, r: f32| {
        (0..12).flat_map(move |a| {
            (0..=6).map(move |b| {
                let (sa, ca) = (a as f32 * std::f32::consts::TAU / 12.0).sin_cos();
                let (sb, cb) = (b as f32 * std::f32::consts::PI / 6.0).sin_cos();
                middle + r * Vec3::new(ca * sb, sa * sb, cb)
            })
        })
    };
    let ring = |middle: Vec2, r: f32| {
        (0..24).map(move |a| {
            (middle + r * Vec2::from_angle(a as f32 * std::f32::consts::TAU / 24.0)).extend(0.0)
        })
    };
    let flat = |points: &[[f32; 2]]| points.iter().map(|p| Vec2::from(*p).extend(0.0)).collect();
    match shape {
        PlannedShape::Three(Solid3::Cuboid { half }) => (0..8)
            .map(|n| {
                let sign = |bit: u8| if n & bit == 0 { -1.0 } else { 1.0 };
                Vec3::from(*half) * Vec3::new(sign(1), sign(2), sign(4))
            })
            .collect(),
        PlannedShape::Three(Solid3::Ball { radius }) => round(Vec3::ZERO, *radius).collect(),
        PlannedShape::Three(Solid3::Capsule {
            axis,
            half_segment,
            radius,
        }) => {
            let way = match axis {
                Axis::X => Vec3::X,
                Axis::Y => Vec3::Y,
                Axis::Z => Vec3::Z,
            } * *half_segment;
            round(way, *radius).chain(round(-way, *radius)).collect()
        }
        PlannedShape::Two(Solid2::Cuboid { half: [x, y] }) => {
            flat(&[[-x, -y], [*x, -y], [*x, *y], [-x, *y]])
        }
        PlannedShape::Two(Solid2::Ball { radius }) => ring(Vec2::ZERO, *radius).collect(),
        PlannedShape::Two(Solid2::Capsule {
            vertical,
            half_segment,
            radius,
        }) => {
            let way = if *vertical { Vec2::Y } else { Vec2::X } * *half_segment;
            ring(way, *radius).chain(ring(-way, *radius)).collect()
        }
        PlannedShape::Two(Solid2::Convex { points } | Solid2::Polyline { points, .. }) => {
            flat(points)
        }
        PlannedShape::Two(Solid2::Segment { a, b }) => flat(&[*a, *b]),
        PlannedShape::Mesh(mesh) => {
            let all: Vec<&[[f32; 3]]> = match mesh {
                MeshShape::Hull { points, .. } => vec![&points.0],
                MeshShape::Compound { hulls, .. } => hulls.iter().map(|h| &h.0[..]).collect(),
                MeshShape::Triangles { vertices, .. } => vec![&vertices.0],
            };
            all.into_iter().flatten().map(|p| Vec3::from(*p)).collect()
        }
    }
}

/// Looks at a prop from the side it is watched from. None without the prop.
pub fn side(
    actors: &[Actor],
    mode: Mode,
    settings: &PhysicsSettings,
    actor: &str,
    watched: Watched,
) -> Option<Side> {
    let plan = PhysicsPlan::build(actors, mode, settings);
    let worlds = actor_worlds(actors);
    let stood = |id: &str| {
        let (_, turned, at) = worlds.get(id)?.to_scale_rotation_translation();
        Some((turned, at))
    };
    let (turned, at) = stood(actor)?;
    let joint = plan.constraints.iter().find(|c| c.actor == actor);
    let axis = joint.map(|j| turned * Quat::from_array(j.frames.rotation_a) * Vec3::X);
    let (mut right, mut up, mut way) = (Vec3::X, Vec3::Y, Vec3::Y);
    match watched {
        Watched::Turn if mode == Mode::ThreeD => {
            // Seen from where the axis comes out toward whoever looks.
            let axis = axis?;
            let over = Vec3::Y.reject_from(axis);
            up = over.try_normalize().unwrap_or(Vec3::NEG_Z);
            right = up.cross(axis).normalize_or(Vec3::X);
        }
        Watched::Along(along) => {
            let given = Vec3::from(along).try_normalize();
            way = given.or(axis).unwrap_or(Vec3::X).normalize_or(Vec3::X);
            if mode == Mode::ThreeD {
                right = (way - Vec3::Y * way.y).normalize_or(Vec3::X);
            }
        }
        _ => {}
    }
    let flat = |p: Vec3| Vec2::new(p.dot(right), p.dot(up));
    let outline = |c: &ColliderPlan| {
        let (by, from) = stood(c.body_actor.as_deref().unwrap_or(&c.actor))?;
        let (own, spot) = (Quat::from_array(c.rotation), Vec3::from(c.position));
        let all = spots(&c.shape);
        let all = all.iter().map(|p| flat(from + by * (spot + own * *p)));
        Some(hull(all.collect()))
    };
    let solid = |c: &&ColliderPlan| c.enabled && !c.trigger;
    let of = |c: &&ColliderPlan| c.body_actor.as_deref() == Some(actor);
    let all = || plan.colliders.iter().filter(solid);
    let mut prop: Vec<Outline> = all().filter(of).filter_map(outline).collect();
    if prop.is_empty() {
        // Nothing of it is solid, or only a mesh nobody looked at yet.
        let own = actors.iter().find(|a| a.id == actor)?;
        let scale = own.components.placement().scale.abs() / 2.0;
        let half = match own.components.visual() {
            Some(Visual::Cuboid { size, .. }) => size.map(|v| v * scale),
            _ => [scale; 3],
        };
        let all = spots(&PlannedShape::Three(Solid3::Cuboid { half }));
        prop.push(hull(all.iter().map(|p| flat(at + turned * *p)).collect()));
    }
    let moves = |c: &ColliderPlan| {
        let own = c.body_actor.as_deref().unwrap_or_default();
        let mut all = plan.bodies.iter().filter(|b| b.actor == own);
        all.any(|b| b.spec.body_type == BodyType::Dynamic)
    };
    Some(Side {
        prop,
        around: all()
            .filter(|c| !of(c) && !moves(c))
            .filter_map(outline)
            .collect(),
        pivot: (watched == Watched::Turn)
            .then(|| joint.map(|j| flat(at + turned * Vec3::from(j.frames.position_a))))
            .flatten()
            .map(Into::into),
        way: flat(way).into(),
        at: flat(at).into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_corners_of_an_outline_are_kept() {
        let all = [
            [0., 0.],
            [1., 0.],
            [1., 1.],
            [0., 1.],
            [0.5, 0.5],
            [0.5, 0.],
        ];
        let out = hull(all.map(Vec2::from).to_vec());
        assert_eq!(out, [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]);
    }

    #[test]
    fn a_ball_is_round_from_any_side() {
        let all = spots(&PlannedShape::Three(Solid3::Ball { radius: 2.0 }));
        assert!(all.iter().all(|p| (p.length() - 2.0).abs() < 1e-5));
        let out = hull(all.iter().map(|p| Vec2::new(p.x, p.z)).collect());
        assert!(out.len() >= 10, "{out:?}");
    }
}
