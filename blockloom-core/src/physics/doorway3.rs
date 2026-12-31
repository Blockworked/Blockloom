//! Rectangular openings on axis-aligned room faces. The map preserves handedness.
mod motion;
mod separation;
mod transport;
pub use motion::{DoorSample3, FrameMotion3, ShuttleSegment};
pub use transport::{FrameLoad3, FrameStep3};

use super::doorway::{PLANE_EPSILON, Side};
use crate::tilemap::{RoomBounds, RoomDoorway3, RoomFace};
use glam::{Mat3, Vec2, Vec3};

/// Base interval budget per fixed tick, excluding verified cloth crossings.
pub const MAX_EVENT_STEPS: usize = 48;

/// A proper rigid map. Legacy faces use exact signed axis permutations.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Frame3 {
    pub rotation: Mat3,
    pub translation: Vec3,
}

impl Frame3 {
    pub fn point(self, p: Vec3) -> Vec3 {
        self.rotation * p + self.translation
    }

    pub fn inverse(self) -> Self {
        let rotation = self.rotation.transpose();
        Self {
            rotation,
            translation: rotation * -self.translation,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opening3 {
    pub centre: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub normal: Vec3,
    pub half: Vec2,
}

impl Opening3 {
    fn face(room: RoomBounds, face: RoomFace) -> Self {
        let min = Vec3::from(room.min);
        let max = Vec3::from(room.max);
        let radius = (max - min) * 0.5;
        let normal = match face {
            RoomFace::Right => Vec3::X,
            RoomFace::Left => Vec3::NEG_X,
            RoomFace::Top => Vec3::Y,
            RoomFace::Bottom => Vec3::NEG_Y,
            RoomFace::Front => Vec3::Z,
            RoomFace::Back => Vec3::NEG_Z,
        };
        let up = if normal.y == 0. { Vec3::Y } else { Vec3::NEG_Z };
        let right = up.cross(normal);
        Self {
            centre: (min + max) * 0.5 + normal * radius,
            right,
            up,
            normal,
            half: Vec2::new(radius.dot(right.abs()), radius.dot(up.abs())),
        }
    }

    fn fit(&mut self, half: Vec2, offset: [f32; 2]) {
        let room = self.half - half;
        let offset = Vec2::from(offset).clamp(-room, room);
        self.centre += self.right.abs() * offset.x + self.up.abs() * offset.y;
        self.half = half;
    }

    pub fn depth(self, p: Vec3) -> f32 {
        (p - self.centre).dot(self.normal)
    }

    pub fn overlaps(self, p: Vec3, radius: Vec3) -> bool {
        let delta = p - self.centre;
        let gap = |axis: Vec3| delta.dot(axis).abs() - radius.dot(axis.abs());
        gap(self.right) <= self.half.x + PLANE_EPSILON
            && gap(self.up) <= self.half.y + PLANE_EPSILON
    }

    pub fn keep_anchor(self, proxy: bool, anchor: Vec3) -> bool {
        if !self.overlaps(anchor, Vec3::ZERO) {
            return !proxy;
        }
        if proxy {
            self.depth(anchor) >= -PLANE_EPSILON
        } else {
            self.depth(anchor) <= PLANE_EPSILON
        }
    }

    pub fn exit_distance(self, origin: Vec3, dir: Vec3, length: f32) -> Option<f32> {
        let speed = dir.dot(self.normal);
        let depth = self.depth(origin);
        if speed <= 0. || depth > PLANE_EPSILON {
            return None;
        }
        let t = (-depth / speed).max(0.);
        (t <= length && self.overlaps(origin + t * dir, Vec3::ZERO)).then_some(t)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Doorway3 {
    pub openings: [Opening3; 2],
}

impl Doorway3 {
    pub fn new(a: RoomBounds, b: RoomBounds, link: &RoomDoorway3) -> Option<Self> {
        let mut a = Opening3::face(a, link.face);
        let mut b = Opening3::face(b, link.to_face);
        let size = Vec2::from(link.size);
        if !size.is_finite()
            || !a.centre.is_finite()
            || !b.centre.is_finite()
            || !link
                .offset
                .iter()
                .chain(&link.to_offset)
                .all(|v| v.is_finite())
        {
            return None;
        }
        let half = (size * 0.5).min(a.half).min(b.half);
        if half.min_element() <= 0. {
            return None;
        }
        a.fit(half, link.offset);
        b.fit(half, link.to_offset);
        if let Some(spec) = link.continuous {
            if spec.version != 1 || spec.motion.is_some_and(|m| m.validate().is_err()) {
                return None;
            }
            for (opening, angles) in [(&mut a, spec.rotation), (&mut b, spec.to_rotation)] {
                let [x, y, z] = angles.map(f32::to_radians);
                let turn = glam::Quat::from_euler(glam::EulerRot::XYZ, x, y, z).normalize();
                if !turn.is_finite() {
                    return None;
                }
                opening.right = turn * opening.right;
                opening.up = turn * opening.up;
                opening.normal = turn * opening.normal;
            }
        }
        Some(Self { openings: [a, b] })
    }

    pub fn map(self, side: Side) -> Frame3 {
        let from = self.openings[side as usize];
        let to = self.openings[side.other() as usize];
        let rotation = Mat3::from_cols(-to.right, to.up, -to.normal)
            * Mat3::from_cols(from.right, from.up, from.normal).transpose();
        Frame3 {
            rotation,
            translation: to.centre - rotation * from.centre,
        }
    }

    pub fn is_plain(self) -> bool {
        let [a, b] = self.openings;
        a.centre == b.centre && a.normal == -b.normal && a.up == b.up && a.right == -b.right
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RoomFace::*;

    fn room(x: f32) -> RoomBounds {
        RoomBounds {
            min: [x - 4., -3., -2.],
            max: [x + 4., 3., 2.],
        }
    }

    #[test]
    fn all_face_pairs_are_proper_rotations_and_round_trip() {
        let faces = [Right, Left, Top, Bottom, Front, Back];
        for face in faces {
            for to_face in faces {
                let link = RoomDoorway3 {
                    face,
                    to_face,
                    offset: [0.5, 0.25],
                    to_offset: [-0.25, 0.5],
                    ..Default::default()
                };
                let door = Doorway3::new(room(-10000.), room(10000.), &link).unwrap();
                let [a, b] = door.openings;
                let map = door.map(Side::A);
                assert_eq!(map.rotation.determinant(), 1.);
                assert_eq!(map.rotation * a.normal, -b.normal);
                assert_eq!(map.rotation * a.up, b.up);
                assert_eq!(map.point(a.centre + a.normal), b.centre - b.normal);
                assert_eq!(map.inverse(), door.map(Side::B));
            }
        }
    }

    #[test]
    fn fit_both_faces_before_sliding_and_clip_only_within_the_rectangle() {
        let link = RoomDoorway3 {
            face: Front,
            to_face: Bottom,
            size: [2., 10.],
            offset: [20., -20.],
            ..Default::default()
        };
        let door = Doorway3::new(room(0.), room(20.), &link).unwrap();
        let [a, b] = door.openings;
        assert_eq!(a.half, Vec2::new(1., 2.));
        assert_eq!(a.half, b.half);
        assert_eq!(a.centre, Vec3::new(3., -1., 2.));
        let origin = a.centre - Vec3::Z;
        assert_eq!(a.exit_distance(origin, Vec3::Z, 2.), Some(1.));
        assert_eq!(a.exit_distance(origin, Vec3::NEG_Z, 2.), None);
        for miss in [Vec3::X * 1.1, Vec3::Y * 2.1] {
            assert_eq!(a.exit_distance(origin + miss, Vec3::Z, 2.), None);
            assert!(a.keep_anchor(false, a.centre + miss + Vec3::Z));
            assert!(!a.keep_anchor(true, a.centre + miss + Vec3::Z));
        }
        assert!(!a.keep_anchor(false, a.centre + Vec3::Z));
        assert!(a.keep_anchor(true, a.centre + Vec3::Z));
        assert!(!a.keep_anchor(true, origin));
    }

    #[test]
    fn continuous_pair_is_proper_and_preserves_legacy_wire_shape() {
        let mut link = RoomDoorway3::default();
        let legacy = serde_json::to_value(&link).unwrap();
        assert!(legacy.get("continuous").is_none());
        assert_eq!(
            serde_json::from_value::<RoomDoorway3>(legacy).unwrap(),
            link
        );
        link.continuous = Some(crate::tilemap::ContinuousPortal {
            to_rotation: [37., 0., 0.],
            ..Default::default()
        });
        let twisted = Doorway3::new(room(-4.), room(4.), &link).unwrap();
        assert!(!twisted.is_plain());
        let lip = twisted.openings[1];
        assert!(lip.overlaps(lip.centre + lip.up * 1.4, Vec3::ZERO));
        assert!(!lip.overlaps(lip.centre + lip.right * 1.4, Vec3::ZERO));
        link.continuous.as_mut().unwrap().rotation = [15., -43., 28.];
        let door = Doorway3::new(room(-4.), room(12.), &link).unwrap();
        let m = door.map(Side::A);
        assert!((m.rotation.determinant() - 1.).abs() < 1e-6);
        let p = Vec3::new(0.8, -1.2, 0.6);
        assert!(door.map(Side::B).point(m.point(p)).distance(p) < 3e-6);
        link.continuous.as_mut().unwrap().version = 2;
        assert!(Doorway3::new(room(-4.), room(12.), &link).is_none());
    }
}
