//! Planets to begin from. Each is only a set of numbers that an author goes
//! on changing; none of them is anything a planet made from nothing can't
//! be.

use crate::doc::{Air, Clouds, Gravity, Land, Looks, Planet, Sea};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Starter {
    /// Seas, green land and snowy mountains.
    #[default]
    Temperate,
    /// Nearly all water, with islands.
    Ocean,
    /// Sand, cliffs and a thick warm air.
    Desert,
    /// Frozen from pole to pole.
    Ice,
    /// Craters, no air and little pull.
    Moon,
}

impl Starter {
    pub const ALL: [Self; 5] = [
        Self::Temperate,
        Self::Ocean,
        Self::Desert,
        Self::Ice,
        Self::Moon,
    ];

    /// A planet of this kind. What it grows is as big for its radius on a
    /// small one as on a large one, up to what somebody on foot still
    /// takes for hills and mountains.
    pub fn planet(self, name: &str, radius: f64, seed: u32) -> Planet {
        let size = (radius / 2000.0).clamp(0.08, 12.0);
        // Mountains don't grow as fast as the ball does.
        let tall = size.powf(if size > 1.0 { 0.55 } else { 0.8 });
        let base = Planet {
            name: name.into(),
            radius,
            seed,
            cell: if radius > 20_000.0 { 2.0 } else { 1.0 },
            ..Planet::default()
        };
        let d = Land::default();
        let land = Land {
            continent_size: d.continent_size * size,
            continent_height: d.continent_height * tall,
            basin_depth: d.basin_depth * tall,
            cliff_height: d.cliff_height * tall,
            mountain_size: d.mountain_size * size.powf(0.7),
            mountain_height: d.mountain_height * tall,
            hill_size: d.hill_size * size.powf(0.4),
            hill_height: d.hill_height * tall.min(1.6),
            crater_size: d.crater_size * size.powf(0.8),
            crater_depth: d.crater_depth * tall,
            ..d
        };
        let d = Air::default();
        let air = Air {
            height: d.height * tall,
            thinning: d.thinning * tall,
            haze_thinning: d.haze_thinning * tall,
            ..d
        };
        let d = Clouds::default();
        let clouds = Clouds {
            low: d.low * tall,
            high: d.high * tall,
            size: d.size * size.powf(0.6),
            seed,
            ..d
        };
        let gravity = Gravity {
            reach: 900.0 * tall,
            edge: 200.0 * tall,
            ..Gravity::default()
        };
        let snow = Looks::default().snow_height * tall;
        let looks = Looks {
            snow_height: snow,
            ..Looks::default()
        };
        let base = Planet {
            land,
            air: Some(air.clone()),
            clouds: Some(clouds.clone()),
            gravity,
            looks,
            ..base
        };
        match self {
            Self::Temperate => base,
            Self::Ocean => Planet {
                land: Land {
                    low: 0.86,
                    cliffs: 0.3,
                    ..base.land.clone()
                },
                sea: Some(Sea {
                    shallow: [0.03, 0.34, 0.33],
                    deep: [0.002, 0.04, 0.10],
                    clear: 8.0,
                    wave_height: 0.6,
                    ..Sea::default()
                }),
                clouds: Some(Clouds {
                    cover: 0.55,
                    ..clouds
                }),
                ..base
            },
            Self::Desert => Planet {
                land: Land {
                    low: 0.35,
                    cliffs: 0.85,
                    mountains: 0.3,
                    hill_height: base.land.hill_height * 1.4,
                    ..base.land.clone()
                },
                looks: Looks {
                    shore: [0.55, 0.36, 0.17],
                    low: [0.48, 0.29, 0.13],
                    lush: [0.36, 0.24, 0.12],
                    dry: [0.60, 0.40, 0.20],
                    rock: [0.30, 0.155, 0.085],
                    bed: [0.40, 0.25, 0.13],
                    snow_latitude: 90.0,
                    snow_height: snow * 3.0,
                    ..Looks::default()
                },
                sea: None,
                air: Some(Air {
                    color: [0.9, 0.62, 0.42],
                    haze: 0.14,
                    thickness: 0.22,
                    ..air
                }),
                clouds: Some(Clouds {
                    cover: 0.16,
                    density: 0.5,
                    color: [1.0, 0.93, 0.84],
                    ..clouds
                }),
                ..base
            },
            Self::Ice => Planet {
                land: Land {
                    low: 0.5,
                    hill_height: base.land.hill_height * 0.7,
                    ..base.land.clone()
                },
                looks: Looks {
                    shore: [0.55, 0.62, 0.70],
                    low: [0.66, 0.73, 0.82],
                    lush: [0.58, 0.67, 0.77],
                    dry: [0.50, 0.55, 0.60],
                    rock: [0.20, 0.22, 0.26],
                    bed: [0.20, 0.27, 0.33],
                    snow_latitude: 20.0,
                    snow_height: snow * 0.3,
                    ..Looks::default()
                },
                sea: Some(Sea {
                    shallow: [0.08, 0.30, 0.38],
                    deep: [0.01, 0.06, 0.12],
                    wave_height: 0.2,
                    ..Sea::default()
                }),
                air: Some(Air {
                    thickness: 0.2,
                    ..air
                }),
                ..base
            },
            Self::Moon => Planet {
                land: Land {
                    low: 0.4,
                    cliffs: 0.2,
                    mountains: 0.15,
                    mountain_height: base.land.mountain_height * 0.5,
                    hill_height: base.land.hill_height * 0.6,
                    craters: 0.85,
                    ..base.land.clone()
                },
                looks: Looks {
                    shore: [0.22, 0.21, 0.20],
                    low: [0.19, 0.185, 0.18],
                    lush: [0.15, 0.148, 0.145],
                    dry: [0.26, 0.25, 0.24],
                    rock: [0.11, 0.108, 0.105],
                    bed: [0.13, 0.128, 0.125],
                    snow_latitude: 90.0,
                    snow_height: 1e6,
                    ..Looks::default()
                },
                sea: None,
                air: None,
                clouds: None,
                gravity: Gravity {
                    surface: 1.8,
                    ..base.gravity.clone()
                },
                ..base
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_starter_can_be_played_at_every_size() {
        for starter in Starter::ALL {
            for radius in [120.0, 620.0, 2000.0, 9000.0, 60_000.0] {
                let mut planet = starter.planet("New", radius, 3);
                planet.body = "body-a".into();
                let all = crate::check::check(&planet);
                assert!(all.is_empty(), "{starter:?} at {radius}: {all:?}");
            }
        }
    }
}
