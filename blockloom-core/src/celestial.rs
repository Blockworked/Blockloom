//! A star system in a project: which bodies move by their own gravity, what
//! the rest of the project has to hold for that, and what each of its worlds
//! takes from it. What a system is and how it goes is `blockloom-celestial`.

pub mod sense;
pub mod view;

use crate::planet::Planet;
use crate::project::Project;

pub use blockloom_celestial as kernel;
pub use blockloom_celestial::System;
pub use blockloom_celestial::save::Kept;

/// Most bodies a game for several players sends round each tick.
pub const MOST_TOGETHER: usize = 32;
/// Who sends the living world what the light of each beat came to.
pub const SENDER: &str = "star-system";

/// The project's system, when it moves the planets.
pub fn of(project: &Project) -> Option<&System> {
    project.celestial.as_ref().filter(|s| s.on)
}

pub fn used(project: &Project) -> bool {
    of(project).is_some()
}

/// The bodies somebody can stand on, which nothing may swallow.
pub fn grounded(project: &Project) -> Vec<String> {
    let Some(system) = &project.celestial else {
        return Vec::new();
    };
    (project.planets.iter())
        .filter(|p| system.body(&p.body).is_some())
        .map(|p| p.body.clone())
        .collect()
}

/// The system as it runs: a body with ground is as large as its planet.
pub fn resolved(project: &Project) -> Option<System> {
    let mut system = of(project)?.clone();
    for body in &mut system.bodies {
        if let Some(planet) = crate::planet::find(project, &body.id) {
            body.radius = planet.radius;
        }
    }
    Some(system)
}

/// What a planet brings into a system that is made for it.
pub fn ground_of(planet: &Planet) -> kernel::starter::Ground {
    kernel::starter::Ground {
        body: planet.body.clone(),
        name: planet.name.clone(),
        radius: planet.radius,
        surface: if planet.gravity.surface > 0.0 {
            planet.gravity.surface
        } else {
            9.81
        },
        day: if planet.motion.day > 0.0 {
            planet.motion.day
        } else {
            1200.0
        },
        lean: planet.motion.lean,
    }
}

/// Puts a new planet into the project's system, if it has one, on an orbit
/// round whatever its Motion goes round, or else the star.
pub fn take_in(project: &mut Project, planet: &Planet) {
    let Some(system) = &mut project.celestial else {
        return;
    };
    let star = system.bodies.iter().find(|b| b.star.is_some());
    let around = (system.body(&planet.motion.around))
        .or(star)
        .or(system.bodies.first());
    let Some((around, star)) = around.map(|b| (b.id.clone(), b.star.is_some())) else {
        return;
    };
    let ground = ground_of(planet);
    let size = if star {
        // Past everybody that goes round the star already.
        let far = (system.bodies.iter()).filter_map(|b| match &b.start {
            kernel::doc::Start::Orbit(o) if o.around == around => Some(o.size),
            _ => None,
        });
        far.fold(200_000.0, f64::max) * 1.7
    } else {
        planet.motion.distance
    };
    system.bodies.push(kernel::doc::Body {
        id: ground.body,
        name: ground.name,
        mass: kernel::starter::mass_for(ground.surface, ground.radius),
        radius: ground.radius,
        start: kernel::doc::Start::Orbit(kernel::doc::Orbit {
            around,
            size,
            along: planet.motion.along,
            tilt: planet.motion.slant,
            ..Default::default()
        }),
        spin: kernel::doc::Spin {
            day: ground.day,
            lean: ground.lean,
            ..Default::default()
        },
        ..Default::default()
    });
}

/// How hard a body of this mass pulls where it is stood on. It reaches as
/// far as anything goes.
pub fn law(mass: f64, radius: f64) -> crate::planet::kernel::doc::Gravity {
    crate::planet::kernel::doc::Gravity {
        pull: crate::planet::kernel::doc::Pull::Falling,
        surface: kernel::starter::surface(mass, radius),
        reach: 1e15,
        edge: 1.0,
    }
}

/// One thing wrong with a system in its project.
pub type Trouble = kernel::check::Trouble;

/// Everything there is to say about the project's system, on or off.
pub fn check(project: &Project) -> Vec<Trouble> {
    let Some(system) = &project.celestial else {
        return Vec::new();
    };
    let sized = resolved(project).unwrap_or_else(|| system.clone());
    let mut all = kernel::check::check(&sized);
    let mut say = |about: &str, field, stops, say: String| {
        all.push(Trouble {
            about: about.into(),
            field,
            say,
            stops,
        });
    };
    if project.checkpoint.is_some() {
        say(
            "",
            "on",
            true,
            "Checkpoint rooms can't hold a star system: turn one of them off".into(),
        );
    }
    for scene in &project.scenes {
        let here: Vec<_> = crate::planet::in_scene(scene).collect();
        for (actor, spec) in &here {
            if system.body(&spec.body).is_none() {
                say(
                    &spec.body,
                    "bodies",
                    true,
                    format!(
                        "{} in {} isn't in the star system: add its planet there",
                        actor.name, scene.name
                    ),
                );
            }
        }
        let stands = |s| here.iter().filter(|(_, p)| p.stands == s).count();
        if stands(crate::planet::Stands::Here) > 1 {
            say(
                "",
                "bodies",
                true,
                format!(
                    "{} stands on two planets, and each goes its own way now: set all but one of them to Sky",
                    scene.name
                ),
            );
        }
    }
    if project.multiplayer.enabled && system.bodies.len() > MOST_TOGETHER {
        say(
            "",
            "bodies",
            true,
            format!(
                "A game for several players sends up to {MOST_TOGETHER} bodies round: take some out"
            ),
        );
    }
    let living = &project.living;
    if system.calendar && !system.regions.is_empty() && living.enabled {
        // Time that doesn't fit would be lost, and lost time isn't the same
        // after a restart.
        let (beat, tick) = (
            (system.beat * 1000.0).round() as i64,
            i64::from(living.clock.tick_millis),
        );
        let rest = tick > 0 && beat % tick != 0;
        if rest || beat / tick.max(1) > living.limits.behind {
            say(
                "",
                "beat",
                true,
                format!(
                    "The living world goes on {} seconds at a time: make a beat a whole number of those, and no more than {}",
                    tick as f64 / 1000.0,
                    living.limits.behind
                ),
            );
        }
    }
    for region in &system.regions {
        let fields = [&region.light, &region.warmth, &region.shade];
        if !living.enabled {
            say(
                &region.region,
                "region",
                true,
                "The living world is off: turn it on, or take its regions out of the star system"
                    .into(),
            );
            break;
        }
        if !living.regions.iter().any(|r| r.id == region.region) {
            say(
                &region.region,
                "region",
                true,
                format!(
                    "The living world has no region {}: pick another",
                    region.region
                ),
            );
        }
        for field in fields.into_iter().filter(|f| !f.is_empty()) {
            let fits = field.starts_with(|c: char| c.is_ascii_alphabetic())
                && field
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if !fits {
                say(
                    &region.region,
                    "region",
                    true,
                    format!("{field} can't be a field: use letters and numbers"),
                );
            }
        }
    }
    all
}

/// What keeps a project with a star system from being played or built.
pub fn validate(project: &Project) -> Result<(), String> {
    if !used(project) {
        return Ok(());
    }
    match check(project).into_iter().find(|t| t.stops) {
        Some(trouble) => Err(format!("Star system: {}", trouble.say)),
        None => Ok(()),
    }
}
