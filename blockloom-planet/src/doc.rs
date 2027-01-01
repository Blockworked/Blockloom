//! What an author writes down about a planet: a `.blockplanet` file.

use crate::motion::Motion;
use serde::{Deserialize, Serialize};

/// The format this build writes. A newer one is refused, never half read.
pub const FORMAT: u32 = 1;

/// One planet, the same one wherever it is used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Planet {
    pub format: u32,
    /// Names the body for good. Renaming the planet or its file keeps it, and
    /// a copy gets another.
    pub body: String,
    pub name: String,
    /// How many ids were given out. None is ever given twice.
    pub made: u64,
    /// Metres from the middle to where heights are counted from.
    pub radius: f64,
    pub seed: u32,
    /// The side of the smallest ground cell, about, in metres.
    pub cell: f64,
    pub land: Land,
    pub looks: Looks,
    /// A planet without one says so: what a file leaves out is as a new
    /// planet has it. The same goes for air and clouds.
    pub sea: Option<Sea>,
    pub air: Option<Air>,
    pub clouds: Option<Clouds>,
    pub gravity: Gravity,
    pub motion: Motion,
    /// Places put there by hand, over what the seed grew. Later ones win.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<Feature>,
    /// Brush strokes, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<Stroke>,
    /// Blocks of ground that can be dug into.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sites: Vec<Site>,
}

impl Default for Planet {
    fn default() -> Self {
        Self {
            format: FORMAT,
            body: String::new(),
            name: "Planet".into(),
            made: 0,
            radius: 2000.0,
            seed: 1,
            cell: 1.0,
            land: Land::default(),
            looks: Looks::default(),
            sea: Some(Sea::default()),
            air: Some(Air::default()),
            clouds: Some(Clouds::default()),
            gravity: Gravity::default(),
            motion: Motion::default(),
            features: Vec::new(),
            strokes: Vec::new(),
            sites: Vec::new(),
        }
    }
}

/// What the seed grows. Sizes and heights in metres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Land {
    /// Share of the ball that lies under height 0, water or not.
    pub low: f64,
    pub continent_size: f64,
    pub continent_height: f64,
    pub basin_depth: f64,
    /// How often a shore is a cliff, 0 to 1.
    pub cliffs: f64,
    pub cliff_height: f64,
    /// Share of the land with mountains on it.
    pub mountains: f64,
    pub mountain_size: f64,
    pub mountain_height: f64,
    pub hill_size: f64,
    pub hill_height: f64,
    /// Small bumps everywhere.
    pub rough_size: f64,
    pub rough_height: f64,
    /// How full of craters it is, 0 to 1.
    pub craters: f64,
    pub crater_size: f64,
    pub crater_depth: f64,
}

impl Default for Land {
    fn default() -> Self {
        Self {
            low: 0.55,
            continent_size: 1900.0,
            continent_height: 70.0,
            basin_depth: 110.0,
            cliffs: 0.5,
            cliff_height: 22.0,
            mountains: 0.4,
            mountain_size: 620.0,
            mountain_height: 260.0,
            hill_size: 190.0,
            hill_height: 16.0,
            rough_size: 13.0,
            rough_height: 0.5,
            craters: 0.0,
            crater_size: 260.0,
            crater_depth: 40.0,
        }
    }
}

/// Ground colors, linear red, green and blue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Looks {
    pub shore: [f32; 3],
    pub low: [f32; 3],
    /// Where it is wet enough for more to grow.
    pub lush: [f32; 3],
    pub dry: [f32; 3],
    pub rock: [f32; 3],
    pub snow: [f32; 3],
    pub bed: [f32; 3],
    /// Height at the equator over which snow lies, metres.
    pub snow_height: f64,
    /// Latitude past which snow reaches down to height 0, degrees. 90 for
    /// none.
    pub snow_latitude: f64,
    /// How wide the strip of shore is, in metres of height.
    pub shore_height: f64,
}

impl Default for Looks {
    fn default() -> Self {
        Self {
            shore: [0.52, 0.42, 0.26],
            low: [0.10, 0.19, 0.045],
            lush: [0.035, 0.105, 0.03],
            dry: [0.27, 0.22, 0.10],
            rock: [0.17, 0.15, 0.135],
            snow: [0.82, 0.86, 0.92],
            bed: [0.24, 0.23, 0.17],
            snow_height: 210.0,
            snow_latitude: 68.0,
            shore_height: 3.0,
        }
    }
}

/// A sea at one height all the way round.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Sea {
    pub height: f64,
    pub shallow: [f32; 3],
    pub deep: [f32; 3],
    /// Metres of water that hide most of the bed.
    pub clear: f64,
    /// Metres from crest to trough of the biggest waves, drawn only.
    pub wave_height: f64,
    pub wave_size: f64,
    pub foam: f32,
}

impl Default for Sea {
    fn default() -> Self {
        Self {
            height: 0.0,
            shallow: [0.03, 0.22, 0.23],
            deep: [0.004, 0.028, 0.065],
            clear: 5.0,
            wave_height: 0.35,
            wave_size: 14.0,
            foam: 0.7,
        }
    }
}

/// The air round a planet, as light sees it. It thins with height and ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Air {
    /// Where it ends, metres over height 0.
    pub height: f64,
    /// Height over which it gets about a third as thick.
    pub thinning: f64,
    /// Share of blue light it takes from a ray straight down from space.
    pub thickness: f64,
    /// What it scatters most, as red, green and blue against each other.
    pub color: [f32; 3],
    pub haze: f64,
    /// Height over which the haze thins.
    pub haze_thinning: f64,
    /// How much of the haze's light goes on forward, 0 to under 1.
    pub glow: f32,
    /// Light that has bounced more than once, as a share of the first bounce.
    pub fill: f32,
}

impl Default for Air {
    fn default() -> Self {
        Self {
            height: 600.0,
            thinning: 110.0,
            thickness: 0.28,
            color: [0.175, 0.41, 1.0],
            haze: 0.05,
            haze_thinning: 40.0,
            glow: 0.76,
            fill: 0.5,
        }
    }
}

/// One layer of clouds, a shell round the planet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Clouds {
    pub low: f64,
    pub high: f64,
    /// Share of the sky they cover.
    pub cover: f32,
    pub size: f64,
    /// How thick: 1 hides the sun.
    pub density: f32,
    pub color: [f32; 3],
    /// How fast they go round the planet's axis against the ground, degrees a
    /// second.
    pub drift: f64,
    pub seed: u32,
}

impl Default for Clouds {
    fn default() -> Self {
        Self {
            low: 300.0,
            high: 390.0,
            cover: 0.45,
            size: 420.0,
            density: 0.8,
            color: [1.0, 1.0, 1.0],
            drift: 0.02,
            seed: 1,
        }
    }
}

/// How the planet pulls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Gravity {
    pub pull: Pull,
    /// At height 0, metres a second squared.
    pub surface: f64,
    /// How high it reaches, metres. Over that there is none, which is not
    /// the same as nobody knowing.
    pub reach: f64,
    /// The last metres of the reach, over which it dies away.
    pub edge: f64,
}

/// How the pull changes with height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Pull {
    /// The scene's own gravity stays as it is.
    None,
    /// The same at every height, which is easiest to play with.
    #[default]
    Even,
    /// Less with the square of the distance from the middle.
    Falling,
}

impl Default for Gravity {
    fn default() -> Self {
        Self {
            pull: Pull::Even,
            surface: 9.81,
            reach: 900.0,
            edge: 200.0,
        }
    }
}

/// A landmark put there by hand.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Feature {
    /// Stays with it whatever else changes.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// Latitude and longitude, degrees.
    pub at: [f64; 2],
    /// Metres from its middle to where it ends.
    pub size: f64,
    /// What it adds, or the height it makes level, metres.
    pub height: f64,
    /// Degrees clockwise from north, for what is longer than wide.
    pub turn: f64,
    /// How long against how wide, for a ridge.
    pub long: f64,
}

impl Default for Feature {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "Peak".into(),
            kind: Kind::Peak,
            at: [0.0, 0.0],
            size: 200.0,
            height: 100.0,
            turn: 0.0,
            long: 3.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Kind {
    /// A rugged mountain.
    #[default]
    Peak,
    /// A long mountain or a headland.
    Ridge,
    /// A steep pillar with a flat top.
    Stack,
    /// Ground made level at its height.
    Plain,
    /// Ground pushed down, for a bay or a lake.
    Basin,
    /// At least this high, sloping down to nothing at its edge.
    Island,
    /// A bowl with a rim.
    Crater,
}

/// One dab or line of the ground brush.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Stroke {
    /// Goes up by one with each stroke and is never used again.
    pub id: u64,
    pub act: Act,
    /// Metres from the middle of the dab to its edge.
    pub size: f64,
    /// Metres for raising, a height for levelling, a share for the rest.
    pub amount: f64,
    /// Directions from the planet's middle it went over.
    pub along: Vec<[f64; 3]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Act {
    Raise,
    Level,
    /// Towards the ground without its hills and bumps.
    Soften,
    /// Bare ground of one of the looks.
    PaintShore,
    PaintLow,
    PaintRock,
    PaintSnow,
}

/// A block of ground that can be dug into: caves, arches, tunnels.
///
/// It is as wide as it says, upright at its middle, and made of cells of the
/// ground's own grid, so its rim meets the land around it exactly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Site {
    pub id: String,
    pub name: String,
    pub at: [f64; 2],
    /// Cells along each side.
    pub cells: u32,
    /// Metres it goes down and up from the ground at its middle.
    pub down: f64,
    pub up: f64,
    /// What was dug and filled, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub digs: Vec<Dig>,
}

impl Default for Site {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "Dig site".into(),
            at: [0.0, 0.0],
            cells: 48,
            down: 20.0,
            up: 24.0,
            digs: Vec::new(),
        }
    }
}

/// A ball of ground taken out or put in, or a line of them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Dig {
    /// Goes up by one with each dig in a site and is never used again.
    pub id: u64,
    /// Ground put in, when not taken out.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fill: bool,
    /// Both ends, metres east, up and north of the site's middle on the
    /// ground.
    pub from: [f64; 3],
    pub to: [f64; 3],
    pub size: f64,
}

fn is_false(v: &bool) -> bool {
    !v
}

impl Planet {
    /// Reads a file, telling a newer format from a broken file.
    pub fn read(text: &str) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Head {
            #[serde(default)]
            format: Option<u32>,
        }
        let head: Head =
            serde_json::from_str(text).map_err(|e| format!("This is no planet file: {e}"))?;
        match head.format {
            Some(FORMAT) => {}
            Some(newer) if newer > FORMAT => {
                return Err(format!(
                    "This planet was saved by a newer Blockloom (format {newer}): open it with that version"
                ));
            }
            _ => {
                return Err("This planet file has no format number: restore it from a copy".into());
            }
        }
        serde_json::from_str(text).map_err(|e| format!("This planet file can't be read: {e}"))
    }

    pub fn write(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("a planet is plain data");
        text.push('\n');
        text
    }

    /// A number that changes with anything that shapes the ground.
    pub fn ground_digest(&self) -> u64 {
        let parts = serde_json::json!([
            crate::LAND_VERSION,
            self.body,
            self.radius,
            self.seed,
            self.cell,
            self.land,
            self.looks,
            self.sea.as_ref().map(|s| s.height),
            self.features,
            self.strokes,
            self.sites,
        ]);
        text_digest(&parts.to_string())
    }
}

/// FNV-1a, stirred.
pub fn text_digest(text: &str) -> u64 {
    let h = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    crate::noise::stir(h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_planet_does_without_stays_away_in_a_file() {
        let bare = Planet {
            sea: None,
            air: None,
            clouds: None,
            ..Planet::default()
        };
        assert_eq!(Planet::read(&bare.write()).unwrap(), bare);
        let whole = Planet::default();
        assert!(whole.sea.is_some() && whole.air.is_some() && whole.clouds.is_some());
        assert_eq!(Planet::read(&whole.write()).unwrap(), whole);
    }
}
