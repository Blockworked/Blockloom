//! A stretch of observed land, wherever it came from: a finished world, a
//! height picture, a coloured map or a graph under test. Every column holds
//! what was seen there and `None` where nothing was, so a gap in an example
//! is never mistaken for flat ground or for an empty wood.

use std::collections::BTreeMap;

/// The most columns one example may hold on a side.
pub const MAX_SIDE: usize = 512;

/// One column as somebody looking down at it sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    /// The top of the ground, in steps of the graph: a block, or a metre.
    pub height: Option<f64>,
    /// What covers it: an index into the names, water included.
    pub cover: Option<u16>,
    /// The top of the water over it, where it is wet.
    pub water: Option<f64>,
}

/// Things that stand on the ground, told apart by the block at their foot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mark {
    /// Its foot, in world cells: x, the cell over the ground, z.
    pub at: Vec<[i32; 3]>,
    /// How many blocks its trunk or column stands high, least and most.
    pub tall: (i32, i32),
    /// The block that crowns it and how far that reaches, for a tree.
    pub crown: Option<(String, i32)>,
    /// How big its model is made, least and most, and the room it takes.
    /// None for one made of blocks.
    pub model: Option<Model>,
}

/// A thing that is a model of its own rather than blocks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Model {
    pub scale: (f64, f64),
    pub radius: f64,
}

impl Mark {
    /// Counts one more model of this size.
    pub fn sized(&mut self, scale: f64, radius: f64) {
        let m = self.model.get_or_insert(Model {
            scale: (scale, scale),
            radius,
        });
        m.scale = (m.scale.0.min(scale), m.scale.1.max(scale));
        m.radius = m.radius.max(radius);
    }
}

/// An observed stretch of land.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Land {
    /// The first column, in world cells.
    pub origin: [i32; 2],
    /// Samples along x and z.
    pub size: [usize; 2],
    /// World cells from one sample to the next.
    pub scale: i32,
    /// Whether heights count from the world's own zero. A height picture
    /// often knows only how land rises and falls.
    pub level: bool,
    /// What the covers are called.
    pub names: Vec<String>,
    /// Rows of x, z by z.
    pub spots: Vec<Spot>,
    /// What stands on it, by the block at its foot. `None` when the example
    /// can't say, which is not the same as nothing standing there.
    pub marks: Option<BTreeMap<String, Mark>>,
}

/// The cover every wet column has, whatever lies under the water.
pub const WATER: &str = "water";

impl Land {
    pub fn at(&self, x: usize, z: usize) -> Spot {
        self.spots[z * self.size[0] + x]
    }

    pub fn cover(&self, name: &str) -> Option<u16> {
        self.names.iter().position(|n| n == name).map(|n| n as u16)
    }

    /// World cells one past the last sample.
    pub fn end(&self) -> [i32; 2] {
        [0, 1].map(|a| self.origin[a] + self.size[a] as i32 * self.scale)
    }

    /// The part of this land in samples `from..to`, marks included.
    pub fn part(&self, from: [usize; 2], to: [usize; 2]) -> Land {
        let size = [to[0] - from[0], to[1] - from[1]];
        let origin = [0, 1].map(|a| self.origin[a] + from[a] as i32 * self.scale);
        let mut spots = Vec::with_capacity(size[0] * size[1]);
        for z in from[1]..to[1] {
            spots.extend_from_slice(&self.spots[z * self.size[0] + from[0]..][..size[0]]);
        }
        let mut part = Land {
            origin,
            size,
            spots,
            marks: None,
            ..self.clone()
        };
        let end = part.end();
        part.marks = self.marks.as_ref().map(|marks| {
            marks
                .iter()
                .map(|(name, m)| {
                    let mut m = m.clone();
                    m.at.retain(|p| {
                        (origin[0]..end[0]).contains(&p[0]) && (origin[1]..end[1]).contains(&p[2])
                    });
                    (name.clone(), m)
                })
                .collect()
        });
        part
    }

    /// Two parts that share no column: one to fit and one to check with, cut
    /// across the longer side. `None` when the land is too small to say
    /// anything in both halves.
    pub fn hold_back(&self) -> Option<(Land, Land)> {
        let long = usize::from(self.size[1] > self.size[0]);
        let n = self.size[long];
        if n < 96 || self.size[1 - long] < 24 {
            return None;
        }
        let keep = n - n / 3;
        let mut to = self.size;
        to[long] = keep;
        let mut from = [0, 0];
        from[long] = keep;
        Some((self.part([0, 0], to), self.part(from, self.size)))
    }
}
