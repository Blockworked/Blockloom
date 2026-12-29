//! Study 026's L-corner against raw Rapier: the shared audibility query
//! (`blockloom_core::audibility`) with rays from Rapier's query pipeline, the
//! way the runtime's query service casts them.

use blockloom_core::audibility::{Caster, Contact, Crossing, RAY_BUDGET, Route, hear};
use blockloom_core::soundscape::Occlusion;
use blockloom_physics_probes::*;
use rapier3d::prelude::*;
use std::time::Instant;

type V3 = blockloom_core::audibility::Point;

struct Rays<'a>(&'a PhysicsWorld);

impl Caster for Rays<'_> {
    fn cast(&mut self, from: V3, to: V3) -> Crossing {
        let origin = Vector::new(from.x, from.y, from.z);
        let span = Vector::new(to.x - from.x, to.y - from.y, to.z - from.z);
        let length = span.length();
        let q = self.0.query_pipeline();
        let mut hits: Vec<(f32, Vector, Vector)> = q
            .intersect_ray(Ray::new(origin, span / length), length, true)
            .map(|(_, _, hit)| {
                (
                    hit.time_of_impact,
                    origin + span / length * hit.time_of_impact,
                    hit.normal,
                )
            })
            // The runtime's skin: a hit at either end is that end's surface.
            .filter(|(d, _, _)| *d > 0.05 && *d < length - 0.05)
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        Crossing {
            walls: hits.len() as u32,
            first: hits.first().map(|(d, p, n)| Contact {
                point: V3::new(p.x, p.y, p.z),
                normal: V3::new(n.x, n.y, n.z),
                distance: *d,
            }),
        }
    }
}

/// Room A [0,4]x[0,4] beside room B [4,8]x[0,4], 3 m tall walls, a 1 m
/// doorway at z 3..4 in the shared wall; `door` is how much of it is shut.
fn corner(door: f32) -> PhysicsWorld {
    let mut w = world3();
    let mut wall = |min: [f32; 2], max: [f32; 2]| {
        let half = [(max[0] - min[0]) * 0.5, (max[1] - min[1]) * 0.5];
        w.colliders.insert(
            ColliderBuilder::cuboid(half[0], 1.5, half[1]).translation(Vector::new(
                min[0] + half[0],
                1.5,
                min[1] + half[1],
            )),
        );
    };
    wall([-0.1, -0.1], [8.1, 0.0]);
    wall([-0.1, 4.0], [8.1, 4.1]);
    wall([-0.1, 0.0], [0.0, 4.0]);
    wall([8.0, 0.0], [8.1, 4.0]);
    wall([3.95, 0.0], [4.05, 3.0]);
    if door > 0.0 {
        wall([3.95, 3.0], [4.05, 3.0 + door]);
    }
    sync(&mut w);
    w
}

fn on() -> Occlusion {
    Occlusion {
        enabled: true,
        ..Occlusion::default()
    }
}

#[test]
fn rapier_rays_hear_the_bell_through_the_open_door() {
    let (bell, ear) = (V3::new(1.0, 1.2, 1.0), V3::new(7.0, 1.2, 1.0));
    let shut_world = corner(1.0);
    let open_world = corner(0.0);
    let half_world = corner(0.5);
    let shut = hear(&mut Rays(&shut_world), bell, ear, true, &on());
    let open = hear(&mut Rays(&open_world), bell, ear, true, &on());
    let half = hear(&mut Rays(&half_world), bell, ear, true, &on());
    println!("shut {shut:?}\nhalf {half:?}\nopen {open:?}");
    assert_eq!(shut.route, Route::Through);
    assert_eq!(open.route, Route::Bent);
    assert_eq!(half.route, Route::Bent);
    let rise = 20.0 * (open.gain / shut.gain).log10();
    let turn = V3::from_array(open.direction)
        .angle_between(V3::from_array(shut.direction))
        .to_degrees();
    println!("open vs shut: +{rise:.1} dB, {turn:.1} degrees");
    assert!(rise >= 3.0 && turn >= 15.0);
    assert!(open.rays <= RAY_BUDGET);

    // Time per query over a spread of poses, Rapier doing the casting.
    let mut times = Vec::new();
    for world in [&shut_world, &half_world, &open_world] {
        for i in 0..200 {
            let t = i as f32 / 200.0;
            let source = V3::new(0.5 + 3.0 * t, 1.2, 0.5 + 3.0 * (1.0 - t));
            let listener = V3::new(4.5 + 3.0 * (1.0 - t), 1.2, 0.5 + 3.0 * t);
            let start = Instant::now();
            std::hint::black_box(hear(&mut Rays(world), source, listener, true, &on()));
            times.push(start.elapsed().as_secs_f64() * 1e3);
        }
    }
    times.sort_by(f64::total_cmp);
    println!(
        "query p50 {:.4} ms, p95 {:.4} ms over {} queries (build profile matters: try --release)",
        times[times.len() / 2],
        times[times.len() * 95 / 100],
        times.len()
    );
}

#[test]
fn bent_origin_stops_before_the_second_surface() {
    let mut world = world3();
    for (x, z, hx, hz) in [(2.02, 0.26, 0.02, 0.74), (2.24, -0.60, 0.08, 0.05)] {
        world
            .colliders
            .insert(ColliderBuilder::cuboid(hx, 1.5, hz).translation(Vector::new(x, 1.5, z)));
    }
    sync(&mut world);
    let mut rays = Rays(&world);
    let ear = V3::new(0., 1., 0.);
    let bell = V3::new(4., 1., 0.);
    for budget in [3, RAY_BUDGET] {
        let heard =
            blockloom_core::audibility::hear_within(&mut rays, bell, ear, true, &on(), budget);
        assert_eq!(heard.route, Route::Bent);
        let via = V3::from_array(heard.via.unwrap());
        assert_eq!(rays.cast(ear, via).walls, 0, "{heard:?}");
        assert_eq!(rays.cast(via, bell).walls, 0);
        assert!(via.distance(V3::new(2.151493, 1., -0.537873)) < 1e-4);
        assert!(heard.rays <= budget);
    }
}
