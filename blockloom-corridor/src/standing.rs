//! A corridor where it stands in the world: turned, moved and evenly scaled.
//! Distances here are metres of the world.

use crate::profile::Flow;
use crate::track::{Ends, Near, Pose, Track};
use glam::{DQuat, DVec3};

#[derive(Debug, Clone, Copy)]
pub struct Standing<'a> {
    pub track: &'a Track,
    pub place: DVec3,
    pub turn: DQuat,
    pub scale: f64,
}

/// Which line along a corridor to follow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Along<'a> {
    /// The path itself, moved this far to the right.
    Right(f64),
    /// A lane by name.
    Lane(&'a str),
}

impl<'a> Standing<'a> {
    /// `turn` is a rotation as `[x, y, z, w]`.
    pub fn new(track: &'a Track, place: [f64; 3], turn: [f64; 4], scale: f64) -> Self {
        Self {
            track,
            place: DVec3::from_array(place),
            turn: DQuat::from_array(turn).normalize(),
            scale: scale.abs().max(1e-6),
        }
    }

    pub fn length(&self) -> f64 {
        self.track.length() * self.scale
    }

    pub fn out(&self, p: DVec3) -> DVec3 {
        self.place + self.turn * (p * self.scale)
    }

    fn inward(&self, p: DVec3) -> DVec3 {
        self.turn.inverse() * (p - self.place) / self.scale
    }

    fn stood(&self, pose: Pose) -> Pose {
        Pose {
            along: pose.along * self.scale,
            place: self.out(pose.place),
            forward: self.turn * pose.forward,
            right: self.turn * pose.right,
            up: self.turn * pose.up,
            width: pose.width,
        }
    }

    pub fn at(&self, along: f64, ends: Ends) -> Option<Pose> {
        Some(self.stood(self.track.at(along / self.scale, ends)?))
    }

    /// As [`Standing::at`], on a line beside the path. On a lane that runs
    /// back, metres count from its own start and `forward` is its way.
    /// `None` for a lane there is none of.
    pub fn on(&self, line: Along, along: f64, up: f64) -> Option<Pose> {
        let (right, above, back) = match line {
            Along::Right(right) => (right / self.scale, 0.0, false),
            Along::Lane(name) => {
                let lane = self.track.lane(name)?;
                let [x, y] = lane.offset.map(f64::from);
                (x, y, lane.flow == Flow::Back)
            }
        };
        let along = along / self.scale;
        let along = if back {
            self.track.length() - along
        } else {
            along
        };
        let mut pose = self.track.at(along, Ends::Usual)?;
        let wide = match line {
            Along::Lane(_) => pose.width,
            Along::Right(_) => 1.0,
        };
        pose.place = pose.beside(right * wide, above + up / self.scale);
        if back {
            pose.forward = -pose.forward;
            pose.right = -pose.right;
        }
        Some(self.stood(pose))
    }

    pub fn nearest(&self, p: DVec3) -> Near {
        let near = self.track.nearest(self.inward(p));
        Near {
            along: near.along * self.scale,
            right: near.right * self.scale,
            above: near.above * self.scale,
            distance: near.distance * self.scale,
        }
    }

    /// See [`Track::hit`].
    pub fn hit(&self, from: DVec3, look: DVec3) -> Option<(f64, f64)> {
        let (far, along) = self
            .track
            .hit(self.inward(from), self.turn.inverse() * look)?;
        Some((far * self.scale, along * self.scale))
    }
}
