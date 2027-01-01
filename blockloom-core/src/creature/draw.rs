//! A creature as flat shapes, for a panel to paint without a world: every
//! part seen from the same side, the furthest first.

use super::plan::Plan;
use super::recipe::{Recipe, Solid};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

/// One part's outline, in metres across and up from the first part's middle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outline {
    /// Its place in the plan.
    pub at: usize,
    pub points: Vec<[f32; 2]>,
    pub color: String,
    /// It isn't there yet.
    #[serde(default)]
    pub missing: bool,
}

/// Every part of the plan as seen from `turn` degrees round and a little
/// above. Those that aren't in `has` are marked as missing.
pub fn outlines(recipe: &Recipe, plan: &Plan, has: Option<&[usize]>, turn: f32) -> Vec<Outline> {
    let eye = Quat::from_rotation_x(0.3) * Quat::from_rotation_y(turn.to_radians());
    let poses = plan.poses();
    let mut out: Vec<(f32, Outline)> = plan
        .parts
        .iter()
        .enumerate()
        .map(|(at, part)| {
            let spec = &recipe.parts[part.part];
            let (half, middle) = (part.half(), part.middle());
            let seen = |p: Vec3| eye * poses[at].point(middle + p);
            let mut points: Vec<[f32; 2]> = Vec::new();
            let mut ring = |center: Vec3, r: f32| {
                let center = seen(center);
                for n in 0..14 {
                    let (y, x) = (n as f32 / 14.0 * std::f32::consts::TAU).sin_cos();
                    points.push([center.x + x * r, center.y + y * r]);
                }
            };
            match spec.solid {
                Solid::Ball { .. } => ring(Vec3::ZERO, half.x),
                Solid::Capsule { .. } => {
                    let end = Vec3::Y * (half.y - half.x).max(0.0);
                    ring(end, half.x);
                    ring(-end, half.x);
                }
                Solid::Box { .. } => {
                    for corner in 0..8 {
                        let side = |bit: i32| if corner >> bit & 1 == 1 { 1.0 } else { -1.0 };
                        let p = seen(half * Vec3::new(side(0), side(1), side(2)));
                        points.push([p.x, p.y]);
                    }
                }
            }
            let outline = Outline {
                at,
                points: around(points),
                color: spec.color.clone(),
                missing: has.is_some_and(|has| !has.contains(&at)),
            };
            (seen(Vec3::ZERO).z, outline)
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.at.cmp(&b.1.at)));
    out.into_iter().map(|(_, o)| o).collect()
}

/// The line around some points, once round.
fn around(mut points: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let turns = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut hull: Vec<[f32; 2]> = Vec::new();
    for pass in 0..2 {
        let from = hull.len();
        let mut add = |p: [f32; 2]| {
            while hull.len() >= from + 2
                && turns(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
            {
                hull.pop();
            }
            hull.push(p);
        };
        if pass == 0 {
            points.iter().copied().for_each(&mut add);
        } else {
            points.iter().rev().copied().for_each(&mut add);
        }
        hull.pop();
    }
    hull
}
