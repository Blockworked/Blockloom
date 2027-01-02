//! What stops a system from running, and what is only odd, each with the
//! body and the field it is about.

use crate::doc::{Body, G, Solver, Start, System, Touch};
use crate::orbit;

/// Most bodies one system holds.
/// One careful step of this many takes 3 ms, and no step is cut in two.
pub const MOST_BODIES: usize = 128;
pub const MOST_POSTS: usize = 64;
/// The fastest a system goes, in seconds of it to one of play.
pub const FASTEST: u32 = 100_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    /// The body or post it is about, or empty.
    pub about: String,
    pub field: &'static str,
    pub say: String,
    /// It can't run like this.
    pub stops: bool,
}

/// The first thing that keeps a system from running.
pub fn stops(system: &System) -> Option<String> {
    check(system).into_iter().find(|t| t.stops).map(|t| t.say)
}

pub fn check(system: &System) -> Vec<Trouble> {
    let mut all = Vec::new();
    let mut say = |about: &str, field, stops, say: String| {
        all.push(Trouble {
            about: about.into(),
            field,
            say,
            stops,
        });
    };
    if system.format != crate::doc::FORMAT {
        say(
            "",
            "format",
            true,
            "This star system is of another format: open it with the Blockloom that saved it"
                .into(),
        );
    }
    if system.bodies.is_empty() {
        say(
            "",
            "bodies",
            true,
            "The star system is empty: add a star or turn it off".into(),
        );
    }
    if system.bodies.len() > MOST_BODIES {
        say(
            "",
            "bodies",
            true,
            format!(
                "{} bodies are too many: keep to {MOST_BODIES}",
                system.bodies.len()
            ),
        );
    }
    if system.posts.len() > MOST_POSTS {
        say(
            "",
            "posts",
            true,
            format!(
                "{} light posts are too many: keep to {MOST_POSTS}",
                system.posts.len()
            ),
        );
    }
    if !(0.05..=86_400.0).contains(&system.beat) {
        say(
            "",
            "beat",
            true,
            "The beat has to be from 0.05 to 86,400 seconds: change it under The whole system"
                .into(),
        );
    }
    if system.speed > FASTEST {
        say(
            "",
            "speed",
            true,
            format!(
                "A speed of {} is too fast: use {FASTEST} or less",
                system.speed
            ),
        );
    }
    if !(0.0..=1000.0).contains(&system.brightness) {
        say(
            "",
            "brightness",
            true,
            "The brightness has to be from 0 to 1000: change it under The whole system".into(),
        );
    }
    if let Solver::Even { seconds } = system.solver {
        if !(1e-3..=1e7).contains(&seconds) {
            say(
                "",
                "solver",
                true,
                "An even step has to be from 0.001 to 10,000,000 seconds: change it under The whole system"
                    .into(),
            );
        }
        if system.bodies.iter().any(|b| b.tide.is_some()) {
            say(
                "",
                "solver",
                true,
                "Tides need careful steps: change the steps under The whole system, or take the tides away"
                    .into(),
            );
        }
    }
    let mut sound = true;
    for (k, body) in system.bodies.iter().enumerate() {
        let found = one(system, k, body);
        sound &= !found.iter().any(|t| t.stops);
        all.extend(found);
    }
    let mut seen = Vec::new();
    for post in &system.posts {
        let mut say = |field, say: String| {
            all.push(Trouble {
                about: post.id.clone(),
                field,
                say,
                stops: true,
            });
        };
        if post.id.is_empty() || seen.contains(&&post.id) {
            say(
                "id",
                format!(
                    "Two light posts have the id of {}: remove one of them",
                    post.name
                ),
            );
        }
        seen.push(&post.id);
        if system.body(&post.body).is_none() {
            say(
                "body",
                format!("{} stands on no body: pick one for it", post.name),
            );
        }
        if !(post.at[0].abs() <= 90.0 && post.at[1].abs() <= 360.0) {
            say(
                "at",
                format!(
                    "{} is nowhere on a ball: use a latitude from -90 to 90",
                    post.name
                ),
            );
        }
    }
    for region in &system.regions {
        if system.post(&region.post).is_none() {
            all.push(Trouble {
                about: region.region.clone(),
                field: "post",
                say: format!(
                    "The region {} has no light post: pick one for it",
                    region.region
                ),
                stops: true,
            });
        }
    }
    if sound && !system.bodies.is_empty() {
        whole(system, &mut all);
    }
    all
}

fn one(system: &System, k: usize, body: &Body) -> Vec<Trouble> {
    let mut all = Vec::new();
    let name = if body.name.is_empty() {
        "A body"
    } else {
        &body.name
    };
    let mut say = |field, stops, say: String| {
        all.push(Trouble {
            about: body.id.clone(),
            field,
            say,
            stops,
        });
    };
    if body.id.is_empty() || system.bodies[..k].iter().any(|b| b.id == body.id) {
        say(
            "id",
            true,
            format!("Two bodies have the id of {name}: remove one of them"),
        );
    }
    if !(body.mass > 0.0 && body.mass <= 1e40) {
        say(
            "mass",
            true,
            format!("{name} needs a mass over 0: give it one"),
        );
    }
    if !(body.radius > 0.0 && body.radius <= 1e15) {
        say(
            "radius",
            true,
            format!("{name} needs a radius over 0: give it one"),
        );
    }
    let spin = &body.spin;
    if !(spin.inertia > 0.0 && spin.inertia <= 2.0 / 3.0) {
        say(
            "inertia",
            true,
            format!(
                "{name} spreads its mass by {}: use over 0 and up to 0.667",
                spin.inertia
            ),
        );
    }
    if ![spin.day, spin.lean, spin.towards, spin.start]
        .iter()
        .all(|v| v.is_finite())
        || spin.day != 0.0 && spin.day.abs() < 1.0
    {
        say(
            "day",
            true,
            format!("{name} turns too fast: use a day of a second or more, or 0"),
        );
    } else if spin.day != 0.0 && body.mass > 0.0 {
        let pace = std::f64::consts::TAU / spin.day;
        let r = body.radius;
        if pace * pace * r * r * r > G * body.mass {
            say(
                "day",
                false,
                format!(
                    "{name} turns so fast that its ground would fly off: make its day longer or its mass larger"
                ),
            );
        }
    }
    if let Some(tide) = body.tide
        && !((0.0..=1.5).contains(&tide.gives) && (0.0..=1e6).contains(&tide.late))
    {
        say(
            "tide",
            true,
            format!(
                "The tide of {name} is out of range: give from 0 to 1.5 and up to 1,000,000 seconds late"
            ),
        );
    }
    match &body.start {
        Start::Placed { at, velocity } => {
            if !at
                .iter()
                .chain(velocity)
                .all(|v| v.is_finite() && v.abs() < 1e18)
            {
                say(
                    "start",
                    true,
                    format!("{name} starts nowhere: give it a place and a speed in numbers"),
                );
            }
            if velocity.iter().any(|v| v.abs() > 3e7) {
                say(
                    "start",
                    false,
                    format!(
                        "{name} goes at over a tenth of the speed of light: this gravity isn't right for that"
                    ),
                );
            }
        }
        Start::Orbit(orbit) => {
            if system.body(&orbit.around).is_none() {
                say(
                    "around",
                    true,
                    format!("What {name} goes round isn't in the system: pick another"),
                );
            }
            if !(orbit.size > 0.0 && orbit.size < 1e18) {
                say(
                    "size",
                    true,
                    format!("The orbit of {name} needs a size over 0: give it one"),
                );
            }
            if !(0.0..1.0).contains(&orbit.stretch) {
                say(
                    "stretch",
                    true,
                    format!(
                        "The orbit of {name} is open: use a stretch from 0 to under 1, or a place and a speed"
                    ),
                );
            }
            if ![orbit.tilt, orbit.node, orbit.nearest, orbit.along]
                .iter()
                .all(|v| v.is_finite())
            {
                say(
                    "tilt",
                    true,
                    format!("The orbit of {name} has angles that are no numbers: set them again"),
                );
            }
        }
    }
    if let Some(star) = &body.star {
        if !(star.power >= 0.0 && star.power <= 1e45 && star.heat > 0.0 && star.heat < 1e7) {
            say(
                "power",
                true,
                format!(
                    "{name} needs a power of 0 watts or more and a heat over 0 kelvin: change them"
                ),
            );
        }
        if let Some(life) = &star.life {
            let mut before = f64::NEG_INFINITY;
            let mut fine = !life.phases.is_empty() && life.age.is_finite();
            for (p, phase) in life.phases.iter().enumerate() {
                fine &= !phase.rows.is_empty();
                for (r, row) in phase.rows.iter().enumerate() {
                    // A phase begins where the one before it ends.
                    let joins = p > 0 && r == 0 && row.age == before;
                    fine &= joins || row.age > before && (r > 0 || p == 0);
                    fine &= row.power >= 0.0 && row.power <= 1e45 && row.radius > 0.0;
                    fine &= row.heat > 0.0 && row.age.is_finite();
                    before = row.age;
                }
            }
            if !fine {
                say(
                    "life",
                    true,
                    format!(
                        "The life of {name} has a gap or goes back: each row has to be older than the last, and each phase has to begin at the age where the one before it ends"
                    ),
                );
            } else if (life.phases[0].rows[0].age) > life.age || !life.stays && before <= life.age {
                say(
                    "life",
                    true,
                    format!("{name} starts at an age its life has no rows for: change its age"),
                );
            }
        }
    }
    if let Some(c) = &body.climate {
        let fine = (1..=64).contains(&c.bands)
            && c.holds > 0.0
            && (0.0..=1.0).contains(&c.reflects)
            && (0.0..=1.0).contains(&c.ice_reflects)
            && c.thaws >= c.freezes
            && c.sends_more >= 0.0
            && c.passes >= 0.0
            && [
                c.start,
                c.holds,
                c.sends,
                c.sends_more,
                c.passes,
                c.freezes,
                c.thaws,
            ]
            .iter()
            .all(|v| v.is_finite() && v.abs() < 1e15);
        if !fine {
            say(
                "climate",
                true,
                format!(
                    "The climate of {name} is out of range: use 1 to 64 bands, shares from 0 to 1, a store over 0 and thawing no colder than freezing"
                ),
            );
        }
        // Ground that soaks up more as it freezes would thaw at once, and
        // freeze again, for ever.
        if fine && c.ice_reflects < c.reflects && c.thaws - c.freezes < 0.1 {
            say(
                "climate",
                true,
                format!(
                    "Ice darker than the ground on {name} would come and go without end: have it thaw at least 0.1 degrees warmer than it freezes"
                ),
            );
        }
    }
    all
}

/// The names of those that go round each other, when `from` is one of them.
fn ring(system: &System, from: &Body) -> Option<Vec<String>> {
    let (mut names, mut at) = (Vec::new(), from);
    for _ in &system.bodies {
        names.push(at.name.clone());
        let Start::Orbit(o) = &at.start else {
            return None;
        };
        at = system.body(&o.around)?;
        if at.id == from.id {
            return Some(names);
        }
    }
    None
}

/// Things that only show once everything is laid out.
fn whole(system: &System, all: &mut Vec<Trouble>) {
    let mut say = |about: &str, field, stops, say: String| {
        all.push(Trouble {
            about: about.into(),
            field,
            say,
            stops,
        });
    };
    for body in &system.bodies {
        let mut at = body;
        for _ in 0..=orbit::DEEPEST {
            let Start::Orbit(o) = &at.start else { break };
            let Some(next) = system.body(&o.around) else {
                return;
            };
            at = next;
        }
        if matches!(at.start, Start::Orbit(_)) {
            let why = match ring(system, at) {
                Some(ring) => format!(
                    "{} go round each other in a ring: have one of them go round something else",
                    ring.join(", ")
                ),
                None => format!(
                    "{} is a moon of a moon more than {} deep: have it go round something further in",
                    body.name,
                    orbit::DEEPEST
                ),
            };
            say(&body.id, "around", true, why);
            return;
        }
    }
    let front = match orbit::begin(system) {
        Ok(front) => front,
        Err(why) => return say("", "start", true, format!("{why}: move it closer")),
    };
    // With hundreds of bodies a look at every pair is for the run itself.
    if system.bodies.len() <= 64 {
        for a in 0..system.bodies.len() {
            for b in a + 1..system.bodies.len() {
                let (one, other) = (&system.bodies[a], &system.bodies[b]);
                let Some(way) = front.places[a].from(&front.places[b], f64::MAX) else {
                    continue;
                };
                if way.length() <= one.radius + other.radius {
                    say(
                        &other.id,
                        "start",
                        true,
                        format!(
                            "{} starts inside {}: move one of them",
                            other.name, one.name
                        ),
                    );
                }
            }
        }
    }
    for body in &system.bodies {
        let Start::Orbit(o) = &body.start else {
            continue;
        };
        let Some(middle) = system.body(&o.around) else {
            continue;
        };
        if o.size * (1.0 - o.stretch) <= body.radius + middle.radius {
            let then = match system.touch {
                Touch::Hold => "the system stops there",
                Touch::Merge => "one goes into the other",
            };
            say(
                &body.id,
                "size",
                false,
                format!(
                    "{} comes so near {} that they touch, and {then}: make its orbit larger or less stretched",
                    body.name, middle.name
                ),
            );
        }
        // Past about half of this a third body pulls it away sooner or later.
        if let Start::Orbit(outer) = &middle.start
            && let Some(far) = system.body(&outer.around)
        {
            let reach =
                outer.size * (1.0 - outer.stretch) * libm::cbrt(middle.mass / (3.0 * far.mass));
            if o.size * (1.0 + o.stretch) > reach * 0.5 {
                say(
                    &body.id,
                    "size",
                    false,
                    format!(
                        "{} goes so far from {} that {} may pull it away: make its orbit smaller than {:.0} m",
                        body.name,
                        middle.name,
                        far.name,
                        reach * 0.5
                    ),
                );
            }
        }
    }
    if !system.bodies.iter().any(|b| b.star.is_some()) {
        say(
            "",
            "star",
            false,
            "Nothing shines in this star system: make one of its bodies a star".into(),
        );
    }
}
