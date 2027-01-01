//! Needles: things on a free pivot that keep their direction.
//!
//! A needle's turn changes for one reason only: whoever carries it went
//! somewhere. Each step adds what going straight over that step adds, so
//! where a round trip leaves it is the trip's own doing. Nothing knows what a
//! loop is, and nothing looks at where one ends.

use super::NeedleSpec;
use super::ground::Ground;
use super::kernel::wrap;
use serde::{Deserialize, Serialize};

/// One needle, as it is and as a save keeps it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Needle {
    /// Who carries it, or nobody.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub holder: String,
    pub position: [f32; 3],
    /// Radians about up, against north as it is where the needle is.
    pub yaw: f64,
    /// Radians it turned since it was last picked up, whole turns and all.
    #[serde(default)]
    pub turned: f64,
    /// Metres it was carried since then.
    #[serde(default)]
    pub carried: f64,
}

/// What blocks can read of a needle.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct View {
    pub holder: String,
    pub position: [f32; 3],
    /// Degrees, 0 to 360, counterclockwise from above.
    pub bearing: f64,
    pub turned: f64,
    pub carried: f64,
}

/// Where a walker is and how a curved save puts it back.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Walker {
    pub position: [f32; 3],
    pub yaw: f32,
}

/// The places of one scene in a save.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Saved {
    /// The ground it was saved on. Places on another one mean nothing.
    pub geometry: super::Geometry,
    #[serde(default)]
    pub walkers: std::collections::BTreeMap<String, Walker>,
    #[serde(default)]
    pub needles: std::collections::BTreeMap<String, Needle>,
}

impl Needle {
    pub fn view(&self) -> View {
        View {
            holder: self.holder.clone(),
            position: self.position,
            bearing: self.yaw.to_degrees().rem_euclid(360.0),
            turned: self.turned.to_degrees(),
            carried: self.carried,
        }
    }

    /// Goes along with its carrier from one spot to the next.
    pub fn follow(&mut self, ground: &Ground, to: [f32; 3], over: f64) {
        let turned = ground.turned(self.position, to);
        self.yaw = wrap(self.yaw + turned);
        self.turned += turned;
        self.carried += over;
        self.position = to;
    }

    /// Picks it up. It is brought straight to the carrier, which turns it as
    /// any other way would.
    pub fn take(&mut self, ground: &Ground, by: &str, feet: [f32; 3], spec: &NeedleSpec) {
        let to = [feet[0], feet[1] + spec.height, feet[2]];
        self.follow(ground, to, 0.0);
        self.holder = by.to_string();
        self.turned = 0.0;
        self.carried = 0.0;
    }
}

/// Whether someone standing at `feet` can reach a needle, and how far it is.
pub fn in_reach(
    ground: &Ground,
    feet: [f32; 3],
    needle: &Needle,
    spec: &NeedleSpec,
) -> Option<f64> {
    if !needle.holder.is_empty() {
        return None;
    }
    let over = ground.way(feet, needle.position)?.1;
    let up = (needle.position[1] - feet[1]).abs();
    (over <= f64::from(spec.reach) && up <= 2.5).then_some(over)
}

/// Lays a carried needle down where its carrier stands. Answers the height
/// its actor comes to rest at and the top whoever laid it stands on, or why
/// it can't lie there.
pub fn lay(
    ground: &Ground,
    item: &str,
    name: impl Fn(&str) -> String,
) -> Result<(f32, f32), String> {
    let &[i] = ground.of(item) else {
        return Err("It has no collider, or more than one: give it a single Box".into());
    };
    let solid = ground.solids()[i];
    let rest = ground
        .lay(item)
        .ok_or("There is nothing under it here: lay it over some ground")?;
    let who = |i: usize| name(&ground.things()[i].actor);
    if let Some(stuck) = rest.clash {
        return Err(format!("It won't fit: {} is in the way", who(stuck)));
    }
    if !rest.steady {
        return Err(format!(
            "It would tip off {}: stand where its middle has something under it",
            rest.on.first().map_or(String::new(), |i| who(*i))
        ));
    }
    let (at, _) = ground.spot(item).unwrap_or_default();
    let down = solid.low - rest.low;
    Ok(((f64::from(at[1]) - down) as f32, (solid.high - down) as f32))
}
