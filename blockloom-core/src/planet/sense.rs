//! What blocks can ask about the planets of a running scene. The world
//! publishes one of these after a step, and an answer is worked out from it
//! only when a block asks.

use super::kernel::Ground;
use super::kernel::gravity::{Fall, Source, fall};
use super::kernel::place::Frame;
use super::kernel::sphere::lat_lon;
use std::sync::Arc;

/// One planet that is stood on.
#[derive(Debug, Clone)]
pub struct Near {
    pub ground: Arc<Ground>,
    pub frame: Frame,
    pub source: Source,
}

#[derive(Debug, Clone, Default)]
pub struct PlanetSense {
    pub here: Vec<Near>,
    /// Whether a planet says which way is down.
    pub rules: bool,
    /// False while somebody should say where they are and doesn't.
    pub known: bool,
    /// Towards the sun, in the scene.
    pub sun: [f64; 3],
}

type Point = [f32; 3];

impl PlanetSense {
    fn nearest(&self, at: Point) -> Option<(&Near, [f64; 3], f64)> {
        let at = at.map(f64::from);
        (self.here.iter())
            .map(|p| {
                let local = p.frame.local(at.into());
                let far = local.length();
                let over = if far > 1e-6 {
                    far - p.ground.radius() - p.ground.height(local / far)
                } else {
                    -p.ground.radius()
                };
                (p, local.to_array(), over)
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
    }

    pub fn height(&self, at: Point) -> f64 {
        self.nearest(at).map_or(0.0, |(_, _, over)| over)
    }

    pub fn lat_lon(&self, at: Point) -> [f64; 2] {
        self.nearest(at).map_or([0.0; 2], |(_, [x, y, z], _)| {
            let far = (x * x + y * y + z * z).sqrt().max(1e-9);
            lat_lon([x / far, y / far, z / far].into())
        })
    }

    pub fn sun_over(&self, at: Point) -> f64 {
        let Some((near, ..)) = self.nearest(at) else {
            return 0.0;
        };
        let middle = near.frame.at.to_array();
        let up: [f64; 3] = std::array::from_fn(|k| f64::from(at[k]) - middle[k]);
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let size = (dot(up, up) * dot(self.sun, self.sun)).sqrt().max(1e-9);
        (dot(up, self.sun) / size)
            .clamp(-1.0, 1.0)
            .asin()
            .to_degrees()
    }

    fn fall(&self, at: Point) -> Fall {
        if self.rules && !self.known {
            return Fall::Unknown;
        }
        let sources: Vec<Source> = self.here.iter().map(|p| p.source.clone()).collect();
        fall(&sources, at.map(f64::from).into())
    }

    pub fn pull(&self, at: Point) -> f64 {
        match self.fall(at) {
            Fall::Pulled(g) if self.rules => g.length(),
            _ => 0.0,
        }
    }

    pub fn known(&self, at: Point) -> bool {
        !matches!(self.fall(at), Fall::Unknown)
    }
}
