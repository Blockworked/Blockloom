//! What an eye on this ground sees.
//!
//! A line of sight is a straight line over the ground that climbs evenly. Put
//! every point where its bearing and its distance from the eye say, and each
//! of those lines is straight on paper too. An ordinary perspective picture
//! of that paper is then the true view, with everything in front of what it
//! hides.

use crate::space::{Place, Point, Space};

/// How a flat drawing lies on the ground about its own place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Patch {
    /// By bearing and distance from its middle, for round things and models.
    Round,
    /// By distance along its x line and off it, for boxes.
    Along,
    /// The same along its z line.
    Across,
}

impl Patch {
    /// Where `(x, z)` of a drawing about `place` comes to lie.
    pub fn lay(self, space: &Space, place: &Place, local: [f64; 2]) -> Point {
        match self {
            Self::Round => space.out(place, local),
            Self::Along => space.beside(place, local[0], -local[1]),
            Self::Across => {
                let line = Place {
                    at: place.at,
                    yaw: place.yaw + std::f64::consts::FRAC_PI_2,
                };
                space.beside(&line, -local[1], -local[0])
            }
        }
    }

    /// The heading at a laid point of the drawing's own x axis.
    pub fn facing(self, space: &Space, place: &Place, local: [f64; 2]) -> f64 {
        let at = self.lay(space, place, local);
        let bent = match self {
            Self::Round => {
                // Its axes are carried straight out from the middle.
                return place.yaw + space.turn(place.at, at);
            }
            Self::Along => space.beside(place, local[0], 0.0),
            Self::Across => {
                let line = Place {
                    at: place.at,
                    yaw: place.yaw + std::f64::consts::FRAC_PI_2,
                };
                space.beside(&line, -local[1], 0.0)
            }
        };
        // Along the line first, then square off it.
        place.yaw + space.turn(place.at, bent) + space.turn(bent, at)
    }
}

/// How long the edges of a drawing may be before its straight pieces show:
/// under a pixel at 1080 lines.
pub fn split_for(space: &Space) -> f64 {
    if space.is_flat() {
        f64::INFINITY
    } else {
        space.radius() * 0.08
    }
}

/// The paper one eye sees: every point by its bearing and distance from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    space: Space,
    eye: Point,
    /// The eye's two axes and its own point, ready to be measured against.
    axes: [[f64; 3]; 2],
    near: [f64; 3],
    chart: [f64; 2],
    /// Sees things the long way round a sphere.
    behind: bool,
}

/// A point on the paper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seen {
    pub x: f64,
    pub z: f64,
    pub distance: f64,
}

impl View {
    pub fn new(space: &Space, eye: Point) -> Self {
        let [a, b] = space.frame(eye);
        let k = space.curvature();
        Self {
            space: *space,
            eye,
            axes: [a.0, b.0],
            near: [k * eye.0[0], k * eye.0[1], eye.0[2]],
            chart: space.chart(eye),
            behind: false,
        }
    }

    /// The same eye seeing everything from behind, past the far side of a
    /// sphere.
    pub fn from_behind(self) -> Self {
        Self {
            behind: true,
            ..self
        }
    }

    pub fn eye(&self) -> Point {
        self.eye
    }

    /// Where a point is on the paper. The eye stays where its own chart has
    /// it, so nothing that follows the eye has to know.
    pub fn place(&self, q: Point) -> Seen {
        let dot = |v: &[f64; 3]| v[0] * q.0[0] + v[1] * q.0[1] + v[2] * q.0[2];
        let (a, b) = (dot(&self.axes[0]), dot(&self.axes[1]));
        let sn = (a * a + b * b).sqrt();
        let mut distance = self.space.arc(sn, dot(&self.near));
        let mut scale = if sn > 1e-9 {
            distance / sn
        } else if distance > 1.0 {
            0.0
        } else {
            1.0
        };
        if self.behind {
            distance = 2.0 * self.space.half_turn() - distance;
            scale = if sn > 1e-9 { -distance / sn } else { 0.0 };
        }
        Seen {
            x: self.chart[0] + a * scale,
            z: self.chart[1] - b * scale,
            distance,
        }
    }

    /// A heading at `q` as it points on the paper: carried back along the line
    /// of sight, so what faces the eye still does.
    pub fn heading(&self, q: Point, heading: f64) -> f64 {
        let turned = self.space.turn(self.eye, q);
        if self.behind {
            // Once round the sphere by the other way.
            let log = self.space.log(self.eye, q);
            let back = 2.0 * self.space.half_turn() - log.distance;
            let unit = [
                -log.along[0] / log.distance.max(1e-12) * back,
                -log.along[1] / log.distance.max(1e-12) * back,
            ];
            return heading - self.space.travel(self.eye, unit).1;
        }
        heading - turned
    }

    /// The point under a spot of the paper.
    pub fn under(&self, x: f64, z: f64) -> Point {
        self.space
            .travel(self.eye, [x - self.chart[0], -(z - self.chart[1])])
            .0
    }

    /// Something as it stands on the paper: where, and how far it is turned.
    pub fn stand(&self, place: &Place) -> (Seen, f64) {
        (self.place(place.at), self.heading(place.at, place.yaw))
    }
}
