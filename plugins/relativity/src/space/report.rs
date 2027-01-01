//! What a scene's space comes to, in lines a creator can plan with.

use super::light::path;
use super::process::Kind;
use super::setup::{Moves, Setup};

pub fn lines(setup: &Setup) -> Vec<String> {
    let space = &setup.space;
    let mut out = Vec::new();
    match space.hole {
        Some(h) => out.push(format!(
            "A still hole with its horizon {} from the middle, signals at {} units a second. Nothing circles it freely closer than {}, and light itself circles at {}.",
            h.size,
            space.c,
            3.0 * h.size,
            1.5 * h.size
        )),
        None => out.push(format!(
            "Flat space, signals at {} units a second.",
            space.c
        )),
    }
    if let Some(ship) = &setup.ship {
        out.push(format!(
            "{} gives up to {} units a second squared: near light speed in about {:.1} s of its own.",
            ship.name,
            ship.thrust,
            1.5 * space.c / ship.thrust.max(1e-9)
        ));
        if let Some(h) = space.hole {
            // The lowest it can hold, between the horizon and far out.
            let (mut low, mut high) = (h.size * (1.0 + 1e-9), setup.edge);
            for _ in 0..80 {
                let middle = (low + high) / 2.0;
                if space.hover(middle) > ship.thrust {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            out.push(format!(
                "It can hold still down to {high:.2} from the middle, {:.3} times the hole's size. A clock there counts {:.2} s while one far away counts 10.",
                high / h.size,
                10.0 * space.still_rate(high)
            ));
        }
    }
    for place in &setup.places {
        let how = match place.moves {
            Moves::Falls(_) => "falls from the start".to_string(),
            Moves::Set(course) => {
                format!("counts {:.3} s in 10 of the map's", 10.0 * course.rate)
            }
        };
        let far = (setup.ship.as_ref())
            .and_then(|s| path(space, place.at, s.at))
            .map_or(String::new(), |way| {
                format!(" Its light takes {:.2} s to the ship's start.", way.takes)
            });
        out.push(format!("{} {how}.{far}", place.name));
    }
    for process in &setup.processes {
        let whose = setup.who(process.on);
        let long: f64 = process.stages.iter().map(|s| s.seconds).sum();
        out.push(match process.kind {
            Kind::Grows => format!(
                "{} is done after {long} s of {whose}'s clock.",
                process.name
            ),
            Kind::Repeats => format!(
                "{} goes round every {long} s of {whose}'s clock.",
                process.name
            ),
            Kind::Drains => format!(
                "{} lasts {} s of {whose}'s clock from full.",
                process.name, process.seconds
            ),
            Kind::Makes => format!(
                "{} makes one every {} s of {whose}'s clock, up to {}.",
                process.name, process.seconds, process.most
            ),
        });
    }
    out
}
