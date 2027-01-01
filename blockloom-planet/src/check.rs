//! Whether a planet can be what its file says, in words that help.

use crate::doc::{Planet, Pull};
use crate::ground::Ground;
use crate::volume::Volume;
use std::collections::BTreeSet;

/// Radii this build can draw and stand on, metres.
pub const RADII: [f64; 2] = [60.0, 65_536.0];
pub const CELLS: [f64; 2] = [0.25, 16.0];
/// Most of each that one planet holds.
pub const MOST_FEATURES: usize = 512;
pub const MOST_STROKES: usize = 4096;
pub const MOST_SITES: usize = 32;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Trouble {
    /// The field, as in the file: `land.mountainHeight`.
    pub at: String,
    pub say: String,
    /// It can't be used like this. The rest only looks or plays oddly.
    pub stops: bool,
}

/// Looks a planet over. Cheap: nothing is grown unless the numbers hold.
pub fn check(planet: &Planet) -> Vec<Trouble> {
    let mut all = Vec::new();
    let mut say = |at: &str, say: String, stops| {
        all.push(Trouble {
            at: at.into(),
            say,
            stops,
        });
    };
    if planet.body.trim().is_empty() {
        say(
            "body",
            "This planet has no body id: open and save it in Studio to give it one".into(),
            true,
        );
    }
    let mut range = |at: &str, v: f64, [low, high]: [f64; 2], unit: &str| {
        if !(low..=high).contains(&v) {
            say(at, format!("Use {low} to {high}{unit}, not {v}"), true);
        }
    };
    range("radius", planet.radius, RADII, " metres");
    range("cell", planet.cell, CELLS, " metres");
    let land = &planet.land;
    let r = planet.radius;
    for (at, v) in [
        ("land.low", land.low),
        ("land.cliffs", land.cliffs),
        ("land.mountains", land.mountains),
        ("land.craters", land.craters),
    ] {
        range(at, v, [0.0, 1.0], "");
    }
    for (at, v) in [
        ("land.continentSize", land.continent_size),
        ("land.mountainSize", land.mountain_size),
        ("land.hillSize", land.hill_size),
        ("land.roughSize", land.rough_size),
        ("land.craterSize", land.crater_size),
    ] {
        range(at, v, [1.0, 1e6], " metres");
    }
    // Over a third of the radius the ball is no ball any more.
    let tall = [0.0, (r / 3.0).floor()];
    for (at, v) in [
        ("land.continentHeight", land.continent_height),
        ("land.basinDepth", land.basin_depth),
        ("land.cliffHeight", land.cliff_height),
        ("land.mountainHeight", land.mountain_height),
        ("land.hillHeight", land.hill_height),
        ("land.roughHeight", land.rough_height),
        ("land.craterDepth", land.crater_depth),
    ] {
        range(at, v, tall, " metres");
    }
    let g = &planet.gravity;
    range(
        "gravity.surface",
        g.surface,
        [0.0, 1000.0],
        " metres a second squared",
    );
    range("gravity.reach", g.reach, [0.0, 1e9], " metres");
    range("gravity.edge", g.edge, [0.0, 1e9], " metres");
    if let Some(sea) = &planet.sea {
        range("sea.height", sea.height, [-r / 3.0, r / 3.0], " metres");
        range("sea.clear", sea.clear, [0.01, 1e4], " metres");
        range("sea.waveSize", sea.wave_size, [0.1, 1e4], " metres");
        range("sea.waveHeight", sea.wave_height, [0.0, 50.0], " metres");
    }
    if let Some(air) = &planet.air {
        range("air.height", air.height, [1.0, r * 2.0], " metres");
        range("air.thinning", air.thinning, [0.1, r * 2.0], " metres");
        range(
            "air.hazeThinning",
            air.haze_thinning,
            [0.1, r * 2.0],
            " metres",
        );
        range("air.thickness", air.thickness, [0.0, 0.99], "");
        range("air.haze", air.haze, [0.0, 0.99], "");
        range("air.glow", air.glow.into(), [0.0, 0.95], "");
    }
    if let Some(c) = &planet.clouds {
        range("clouds.low", c.low, [0.0, r * 2.0], " metres");
        range("clouds.cover", c.cover.into(), [0.0, 1.0], "");
        range("clouds.size", c.size, [1.0, 1e6], " metres");
        range(
            "clouds.high",
            c.high,
            [c.low + 1.0, r * 2.0 + 1.0],
            " metres",
        );
    }
    let m = &planet.motion;
    range("motion.day", m.day, [0.0, 1e12], " seconds");
    range("motion.year", m.year, [0.0, 1e15], " seconds");
    range("motion.distance", m.distance, [1.0, 1e18], " metres");
    range("motion.along", m.along, [0.0, 1.0], "");
    range("motion.slant", m.slant, [-180.0, 180.0], " degrees");
    for (at, n, most) in [
        ("features", planet.features.len(), MOST_FEATURES),
        ("strokes", planet.strokes.len(), MOST_STROKES),
        ("sites", planet.sites.len(), MOST_SITES),
    ] {
        if n > most {
            say(
                at,
                format!("A planet holds {most} {at}, this has {n}: remove some"),
                true,
            );
        }
    }
    let mut ids = BTreeSet::new();
    for (k, f) in planet.features.iter().enumerate() {
        let at = |field: &str| format!("features.{k}.{field}");
        if f.id.is_empty() || !ids.insert(f.id.clone()) {
            say(
                &at("id"),
                format!("{} needs an id of its own", f.name),
                true,
            );
        }
        let size = (0.5..=r * 1.2).contains(&f.size) && f.long >= 1.0 && f.long <= 40.0;
        if !size || !sound(f.at) || !(f.height.abs() <= r / 3.0) || !f.turn.is_finite() {
            say(
                &at("size"),
                format!("{} is too big, too small or off the ball", f.name),
                true,
            );
        }
    }
    let mut last = 0;
    for (k, s) in planet.strokes.iter().enumerate() {
        let way = s.along.iter().flatten().all(|v| v.is_finite())
            && (s.along.iter()).all(|p| p.iter().map(|v| v * v).sum::<f64>() > 1e-12)
            && !s.along.is_empty();
        if s.id <= last || !way || !(s.size > 0.0 && s.size <= r) || !(s.amount.abs() <= r / 3.0) {
            say(
                &format!("strokes.{k}"),
                "This brush stroke is broken: remove it".into(),
                true,
            );
        }
        last = s.id;
    }
    for (k, s) in planet.sites.iter().enumerate() {
        if s.id.is_empty() || !ids.insert(s.id.clone()) || !sound(s.at) {
            say(
                &format!("sites.{k}.id"),
                format!("{} needs an id of its own", s.name),
                true,
            );
        }
    }
    if all.iter().any(|t| t.stops) {
        return all;
    }
    let ground = Ground::new(planet.clone().into());
    let mut say = |at: &str, say: String, stops| {
        all.push(Trouble {
            at: at.into(),
            say,
            stops,
        });
    };
    if ground.lowest() < -r * 0.5 {
        say(
            "land.basinDepth",
            "The ground goes over halfway down to the middle: make it less deep".into(),
            true,
        );
    }
    for (k, s) in planet.sites.iter().enumerate() {
        if let Err(why) = Volume::new(&ground, s) {
            say(&format!("sites.{k}"), why, true);
        }
    }
    for (k, a) in ground.volumes.iter().enumerate() {
        for b in &ground.volumes[..k] {
            if a.overlaps(b) {
                say(
                    &format!("sites.{k}.at"),
                    format!("{} and {} lie over each other: move one", a.id, b.id),
                    true,
                );
            }
        }
    }
    let high = ground.tallest();
    if let Some(air) = &planet.air
        && air.height < high
    {
        say(
            "air.height",
            format!("Mountains stand out of the air, up to {high:.0} metres"),
            false,
        );
    }
    if g.pull != Pull::None && g.surface > 0.0 && g.reach < high {
        say(
            "gravity.reach",
            format!("Mountains reach out of gravity, up to {high:.0} metres"),
            false,
        );
    }
    let round_star = planet.motion.around.is_empty();
    if round_star && planet.motion.day == 0.0 && planet.motion.year > 0.0 {
        say(
            "motion.day",
            "It goes round its star but never turns: one side stays dark for a long time".into(),
            false,
        );
    }
    all
}

fn sound([lat, lon]: [f64; 2]) -> bool {
    (-90.0..=90.0).contains(&lat) && (-360.0..=360.0).contains(&lon)
}

/// The first thing that keeps it from being used.
pub fn stops(planet: &Planet) -> Option<String> {
    (check(planet).into_iter().find(|t| t.stops)).map(|t| format!("{}: {}", t.at, t.say))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Feature, Site};

    fn good() -> Planet {
        Planet {
            body: "b".into(),
            ..Planet::default()
        }
    }

    #[test]
    fn a_new_planet_is_fine() {
        assert_eq!(check(&good()), []);
    }

    #[test]
    fn what_is_wrong_is_named_and_said() {
        type Break = fn(&mut Planet);
        let cases: [(&str, Break); 9] = [
            ("radius", |p| p.radius = 1.0),
            ("radius", |p| p.radius = f64::NAN),
            ("body", |p| p.body.clear()),
            ("land.mountainHeight", |p| p.land.mountain_height = 5000.0),
            ("gravity.surface", |p| p.gravity.surface = -3.0),
            ("clouds.high", |p| p.clouds.as_mut().unwrap().high = 0.0),
            ("features.0.id", |p| p.features.push(Feature::default())),
            ("sites.0", |p| {
                p.sites.push(Site {
                    id: "s".into(),
                    at: [0.0, 45.0],
                    ..Site::default()
                });
            }),
            ("sites.1.at", |p| {
                for id in ["s", "t"] {
                    p.sites.push(Site {
                        id: id.into(),
                        at: [12.0, 20.0],
                        down: 40.0,
                        up: 40.0,
                        ..Site::default()
                    });
                }
            }),
        ];
        for (at, spoil) in cases {
            let mut planet = good();
            planet.land.mountain_height = 0.0;
            planet.land.cliff_height = 0.0;
            spoil(&mut planet);
            let all = check(&planet);
            assert!(all.iter().any(|t| t.at == at && t.stops), "{at}: {all:?}");
            assert!(stops(&planet).is_some());
        }
    }
}
