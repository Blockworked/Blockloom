//! The editor's map of a curved scene: what the pointer is on, and the lines
//! drawn over it.
//!
//! On the map every place is its true distance and direction from the
//! scene's middle, so moving, snapping and the grid work on it as they stand.
//! Only what is off the middle looks narrower or wider than it is, and the
//! pointer has to know that.

use bevy::prelude::*;
use blockloom_core::curved::ground::Ground;
use blockloom_core::curved::kernel::{Outline, Patch, Solid, Space};
use blockloom_core::curved::upright;
use blockloom_core::scene::Visual;

/// What an actor's look fills, whatever its collider is.
pub(crate) fn filled(ground: &Ground, visual: Option<&Visual>, at: &Transform) -> Solid {
    let half = visual
        .map_or(Vec3::splat(0.25), crate::world::half_extents3)
        .max(Vec3::splat(0.02))
        * at.scale.abs();
    let [x, z] = [half.x, half.z].map(f64::from);
    let y = f64::from(at.translation.y);
    Solid {
        place: ground.place(at.translation.to_array(), upright(at.rotation.to_array()).0),
        outline: if matches!(visual, Some(Visual::Plane { .. })) {
            Outline::Disc { radius: x.max(z) }
        } else {
            Outline::of_box(x, z)
        },
        low: y - f64::from(half.y),
        high: y + f64::from(half.y),
    }
}

/// How far along a ray over the map it meets a solid. The ray is straight on
/// the map, not on the ground, so it is followed in steps that are proven to
/// touch nothing.
pub(crate) fn hit(ground: &Ground, solid: &Solid, ray: Ray3d) -> Option<f32> {
    let space = ground.space();
    let reach = f64::from(ground.geometry.edge) + 50.0;
    // A metre on the map is at most this much ground.
    let most =
        (space.sn(f64::from(ground.geometry.edge)) / f64::from(ground.geometry.edge)).max(1.0);
    let mut gone = 0.0f64;
    for _ in 0..512 {
        let p = ray.origin.as_dvec3() + ray.direction.as_dvec3() * gone;
        // Clear over or under it: go to its height first.
        let rise = f64::from(ray.direction.y);
        let off = if p.y > solid.high {
            p.y - solid.high
        } else if p.y < solid.low {
            solid.low - p.y
        } else {
            0.0
        };
        let out = p.x.hypot(p.z);
        let over = if out < reach {
            solid.gap(space, space.point([p.x, p.z])).distance.max(0.0) / most
        } else {
            out - reach + 1.0
        };
        if off < 1e-3 && over < 1e-3 {
            return Some(gone as f32);
        }
        let toward = if p.y > solid.high { -rise } else { rise };
        if off > 0.0 && toward <= 0.0 {
            return None;
        }
        gone += over.hypot(off).max(1e-3);
        if gone > 4000.0 {
            return None;
        }
    }
    None
}

/// The edge of a solid as the map has it, at one height.
pub(crate) fn outline(ground: &Ground, solid: &Solid, y: f64) -> Vec<Vec3> {
    let space = ground.space();
    let lay = |patch: Patch, x: f64, z: f64| {
        let [x, z] = space.chart(patch.lay(space, &solid.place, [x, z]));
        Vec3::new(x as f32, y as f32, z as f32)
    };
    match solid.outline {
        Outline::Disc { radius } => (0..=64)
            .map(|i| {
                let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / 64.0).sin_cos();
                lay(Patch::Round, cos * radius, sin * radius)
            })
            .collect(),
        Outline::Strip { half, across } => {
            let corner = |u: f64, v: f64| {
                if across {
                    lay(Patch::Across, v * half[1], u * half[0])
                } else {
                    lay(Patch::Along, u * half[0], v * half[1])
                }
            };
            let corners = [
                (-1.0, -1.0),
                (1.0, -1.0),
                (1.0, 1.0),
                (-1.0, 1.0),
                (-1.0, -1.0),
            ];
            let parts = pieces(space, half[0] * 2.0);
            let mut line = Vec::new();
            for side in corners.windows(2) {
                for i in 0..parts {
                    let t = f64::from(i) / f64::from(parts);
                    let mix = |a: f64, b: f64| a + (b - a) * t;
                    line.push(corner(mix(side[0].0, side[1].0), mix(side[0].1, side[1].1)));
                }
            }
            line.push(corner(-1.0, -1.0));
            line
        }
    }
}

fn pieces(space: &Space, length: f64) -> u32 {
    if space.is_flat() {
        1
    } else {
        (length / (space.radius() * 0.08)).ceil().clamp(1.0, 64.0) as u32
    }
}

/// Everything drawn over a selected actor: its top and bottom edges, and for
/// a needle the straight way ahead of it to the edge of the ground.
pub(crate) fn marks(
    ground: &Ground,
    visual: Option<&Visual>,
    at: &Transform,
    needle: bool,
) -> Vec<Vec<Vec3>> {
    let solid = filled(ground, visual, at);
    let mut out = vec![
        outline(ground, &solid, solid.low),
        outline(ground, &solid, solid.high),
    ];
    if needle {
        let yaw = f64::from(upright(at.rotation.to_array()).0);
        let most = ground
            .space()
            .limit()
            .min(f64::from(ground.geometry.edge) * 2.0);
        let mut line = Vec::new();
        for i in 0..=96 {
            let far = most * f64::from(i) / 96.0;
            let (to, _) = ground.travel(
                at.translation.to_array(),
                [-yaw.sin() * far, -yaw.cos() * far],
            );
            if to[0].hypot(to[2]) > ground.geometry.edge {
                break;
            }
            line.push(to.into());
        }
        out.push(line);
    }
    out
}

/// Where the ground ends, on the map.
pub(crate) fn edge(ground: &Ground) -> Vec<Vec3> {
    (0..=128)
        .map(|i| {
            let (sin, cos) = (std::f32::consts::TAU * i as f32 / 128.0).sin_cos();
            Vec3::new(cos, 0.0, sin) * ground.geometry.edge
        })
        .collect()
}
