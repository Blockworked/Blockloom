//! Where a body is, for other systems: what `body sample of` answers.
//!
//! Fields that the planets' boundary also has (`docs/architecture/
//! planet-bodies.md`, contract 1) are named, measured and written as there, so
//! a sample that is known reads as one of its `Sample`s. Nothing here needs
//! that code.

use super::setup::{SHIP, Setup, Who};
use super::vector::V3;
use super::voyage::State;
use blockloom_plugin_sdk::{Value, json};

/// The boundary's contract these fields keep to.
const CONTRACT: u32 = 1;
const PLUGIN: &str = "com.blockworked.relativity";
/// Metres to a sector.
const SECTOR: f64 = 1024.0;

/// Steps of the game, which go on by themselves and start over with the trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// Goes up whenever the trip on show isn't the last one going on.
    pub generation: u64,
    /// Steps a second.
    pub rate: u32,
}

/// Whole sectors as text, so no reader rounds them, and the rest in metres.
fn place(at: V3) -> Value {
    let mut sector = at.0.map(|v| (v / SECTOR).floor());
    let mut rest = [0.0; 3];
    for axis in 0..3 {
        rest[axis] = at.0[axis] - sector[axis] * SECTOR;
        if rest[axis] >= SECTOR {
            // A hair below a whole one rounds up to it.
            (sector[axis], rest[axis]) = (sector[axis] + 1.0, 0.0);
        }
    }
    json!({"sector": sector.map(|s| (s as i64).to_string()), "rest": rest})
}

pub fn sample(setup: &Setup, state: &State, clock: Clock, who: Who) -> Value {
    let space = &setup.space;
    let actor = match who {
        SHIP => setup.ship.as_ref().map_or("", |s| s.actor.as_str()),
        place => setup.places[place - 1].actor.as_str(),
    };
    // Seconds of the map's time that pass in one of the game's.
    let pace = match (state.over, state.ship) {
        (Some(_), _) => 0.0,
        (None, Some(ship)) => state.pace * space.stretch(ship.p),
        (None, None) => state.pace,
    };
    let hole = space.hole.is_some();
    let mut out = json!({
        "contract": CONTRACT,
        // Never a planet's id, and never an actor's alone.
        "body": format!("{PLUGIN}/{actor}"),
        "actor": actor,
        "epoch": {"step": state.step, "rate": clock.rate},
        "generation": clock.generation,
        "frame": {
            "id": format!("{PLUGIN}/map"),
            // Where its middle is in the scene. The axes are the scene's.
            "origin": setup.middle.0,
            "slices": if hole { "rain time round a still hole" } else { "inertial" },
        },
        "map": {"time": state.t, "pace": pace},
        "gravity_owner": if hole { PLUGIN } else { "none" },
        "trouble": "",
    });
    let gone = state.end_of(who).is_some();
    let Some(spot) = state.spot(setup, who).filter(|_| !gone) else {
        // Not known is not at the middle, and not at rest: say neither.
        out["trouble"] = json!(if gone {
            "it is past the horizon, where this space ends"
        } else {
            "it has no place here"
        });
        return out;
    };
    out["at"] = place(spot.x - setup.middle);
    out["velocity"] = json!((spot.v * pace).0);
    // Nothing here is turned by its motion. Which way a ship looks is a look.
    out["turn"] = json!([0.0, 0.0, 0.0, 1.0]);
    out["spin"] = json!([0.0, 0.0, 0.0]);
    out["own_time"] = json!(spot.own);
    if let Some(over) = state.over {
        out["trouble"] = json!(format!("the trip ended at the {}", over.word()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::space::vector::v3;

    #[test]
    fn a_place_has_one_spelling_and_loses_nothing() {
        let at = place(v3(-1.0, 1024.0, 5000.25));
        assert_eq!(at["sector"], json!(["-1", "1", "4"]));
        assert_eq!(at["rest"], json!([1023.0, 0.0, 904.25]));
        let hair = place(v3(-1e-20, 0.0, -0.0));
        assert_eq!(hair["sector"], json!(["0", "0", "0"]));
        assert_eq!(hair["rest"][0], json!(0.0));
    }
}
