//! Systems to start from, and how to make one for planets that are there.

use crate::doc::{Body, Climate, G, Orbit, Post, Spin, Star, Start, System};

/// Kilograms that pull this hard at a radius.
pub fn mass_for(surface: f64, radius: f64) -> f64 {
    surface * radius * radius / G
}

/// How hard a body pulls at its surface.
pub fn surface(mass: f64, radius: f64) -> f64 {
    G * mass / (radius * radius)
}

/// Watts a star needs for this much light at a distance.
pub fn power_for(light: f64, far: f64) -> f64 {
    light * 4.0 * std::f64::consts::PI * far * far
}

/// What a planet of the project brings along.
#[derive(Debug, Clone, PartialEq)]
pub struct Ground {
    pub body: String,
    pub name: String,
    pub radius: f64,
    pub surface: f64,
    pub day: f64,
    pub lean: f64,
}

/// A star with these planets round it: the first on an orbit of its own, the
/// others as its moons, further out one after another. Small on purpose, so
/// that a flight between them takes minutes.
pub fn around(grounds: &[Ground]) -> System {
    let mut system = System::default();
    let star_far = 340_000.0;
    let star = Body {
        id: system.new_id("star"),
        name: "Sun".into(),
        mass: 6.0e19,
        radius: 5_200.0,
        color: [1.0, 0.9, 0.7],
        star: Some(Star {
            power: power_for(1361.0, star_far),
            heat: 5800.0,
            life: None,
        }),
        ..Body::default()
    };
    let star_id = star.id.clone();
    system.bodies.push(star);
    let mut far = 0.0;
    for (k, ground) in grounds.iter().enumerate() {
        let first = &grounds[0];
        let orbit = if k == 0 {
            Orbit {
                around: star_id.clone(),
                size: star_far,
                ..Orbit::default()
            }
        } else {
            far = if k == 1 {
                (first.radius + ground.radius) * 4.2
            } else {
                far * 1.9
            };
            Orbit {
                around: first.body.clone(),
                size: far,
                tilt: 2.0 * k as f64,
                along: 0.17 * k as f64,
                ..Orbit::default()
            }
        };
        system.bodies.push(Body {
            id: ground.body.clone(),
            name: ground.name.clone(),
            mass: mass_for(ground.surface, ground.radius),
            radius: ground.radius,
            start: Start::Orbit(orbit),
            spin: Spin {
                day: ground.day,
                lean: ground.lean,
                ..Spin::default()
            },
            climate: (k == 0).then(Climate::default),
            ..Body::default()
        });
    }
    if let Some(first) = grounds.first() {
        let id = system.new_id("post");
        system.posts.push(Post {
            id,
            name: "Noon side".into(),
            body: first.body.clone(),
            at: [0.0, 0.0],
        });
    }
    system
}
