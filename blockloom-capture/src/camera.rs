//! How a picture sees the world: its lens, where it was taken from, and which
//! way up it was stored.
//!
//! One convention holds everywhere in this crate. A camera looks along its
//! own +Z with X to the right and Y down. The middle of the first pixel is
//! (0.5, 0.5). The world is right-handed, Y up, in metres. Whatever a file
//! says otherwise is turned into this once, as it is brought in.

use glam::{DMat3, DQuat, DVec2, DVec3};
use serde::{Deserialize, Serialize};

/// What a lens's own picture is like.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LensKind {
    /// An ordinary camera. Depth is measured along the way it looks.
    #[default]
    Flat,
    /// All the way round, as a scanner on a stand sees. Depth is the
    /// straight distance.
    Round,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lens {
    pub id: String,
    #[serde(default)]
    pub kind: LensKind,
    /// Pixels of the upright picture.
    pub size: [u32; 2],
    /// In pixels, across and down. A round lens has none.
    #[serde(default)]
    pub focal: [f64; 2],
    #[serde(default)]
    pub centre: [f64; 2],
    /// How it bends straight lines: k1, k2, p1, p2, k3.
    #[serde(default, skip_serializing_if = "straight")]
    pub bend: [f64; 5],
}

fn straight(bend: &[f64; 5]) -> bool {
    *bend == [0.0; 5]
}

impl Lens {
    pub fn flat(id: &str, size: [u32; 2], focal: f64) -> Self {
        Self {
            id: id.into(),
            kind: LensKind::Flat,
            size,
            focal: [focal; 2],
            centre: size.map(|v| f64::from(v) / 2.0),
            bend: [0.0; 5],
        }
    }

    pub fn round(id: &str, size: [u32; 2]) -> Self {
        Self {
            id: id.into(),
            kind: LensKind::Round,
            size,
            focal: [0.0; 2],
            centre: [0.0; 2],
            bend: [0.0; 5],
        }
    }

    pub fn check(&self) -> Result<(), String> {
        let [w, h] = self.size;
        if w == 0 || h == 0 || w > 16_384 || h > 16_384 {
            return Err(format!("Lens \"{}\" has no usable picture size", self.id));
        }
        if self.kind == LensKind::Round {
            return Ok(());
        }
        let size = self.size.map(f64::from);
        let long = size[0].max(size[1]);
        let fine = |v: f64| v.is_finite() && v > long * 0.05 && v < long * 50.0;
        if !self.focal.iter().all(|f| fine(*f)) {
            return Err(format!(
                "Lens \"{}\" has a focal length of {:.0} by {:.0} pixels for a {w} by {h} picture: give it in pixels",
                self.id, self.focal[0], self.focal[1]
            ));
        }
        let ratio = self.focal[0] / self.focal[1];
        if !(0.5..=2.0).contains(&ratio) {
            return Err(format!(
                "Lens \"{}\" stretches pictures {ratio:.1} times: check its two focal lengths",
                self.id
            ));
        }
        let inside = (0..2).all(|a| (0.0..=size[a]).contains(&self.centre[a]));
        if !inside {
            return Err(format!(
                "Lens \"{}\" has its middle outside the picture: give it in pixels from the top left",
                self.id
            ));
        }
        if !self.bend.iter().all(|k| k.is_finite() && k.abs() < 10.0) {
            return Err(format!("Lens \"{}\" bends lines too far to undo", self.id));
        }
        // Every corner has to come back to where it was.
        for corner in [[0.0, 0.0], [size[0], 0.0], [0.0, size[1]], size] {
            let px = DVec2::from(corner);
            let back = self.ray(px).and_then(|r| self.see(r));
            if !back.is_some_and(|b| b.distance(px) < 0.5) {
                return Err(format!(
                    "Lens \"{}\" folds its picture over at the edges: check how it bends lines",
                    self.id
                ));
            }
        }
        Ok(())
    }

    fn bent(&self, p: DVec2) -> DVec2 {
        let [k1, k2, p1, p2, k3] = self.bend;
        let (r2, xy) = (p.length_squared(), p.x * p.y);
        let round = 1.0 + r2 * (k1 + r2 * (k2 + r2 * k3));
        DVec2::new(
            p.x * round + 2.0 * p1 * xy + p2 * (r2 + 2.0 * p.x * p.x),
            p.y * round + p1 * (r2 + 2.0 * p.y * p.y) + 2.0 * p2 * xy,
        )
    }

    /// Whether the bend still opens outward this far from the middle.
    fn opens(&self, r2: f64) -> bool {
        let [k1, k2, _, _, k3] = self.bend;
        1.0 + r2 * (3.0 * k1 + r2 * (5.0 * k2 + r2 * 7.0 * k3)) > 0.05
    }

    /// Where a spot in front of the camera falls in the picture, whether or
    /// not the picture reaches that far.
    pub fn see(&self, p: DVec3) -> Option<DVec2> {
        let [w, h] = self.size.map(f64::from);
        if self.kind == LensKind::Round {
            let flat = libm::hypot(p.x, p.z);
            if flat < 1e-9 && p.y.abs() < 1e-9 {
                return None;
            }
            let round = libm::atan2(p.x, p.z) / std::f64::consts::TAU + 0.5;
            let down = libm::atan2(p.y, flat) / std::f64::consts::PI + 0.5;
            return Some(DVec2::new(round * w, down * h));
        }
        if p.z <= 1e-6 {
            return None;
        }
        let mut at = DVec2::new(p.x / p.z, p.y / p.z);
        if !straight(&self.bend) {
            if !self.opens(at.length_squared()) {
                return None;
            }
            at = self.bent(at);
        }
        Some(DVec2::new(
            at.x * self.focal[0] + self.centre[0],
            at.y * self.focal[1] + self.centre[1],
        ))
    }

    /// The way a pixel looks, long enough to be one deep.
    pub fn ray(&self, px: DVec2) -> Option<DVec3> {
        let [w, h] = self.size.map(f64::from);
        if self.kind == LensKind::Round {
            let round = (px.x / w - 0.5) * std::f64::consts::TAU;
            let down = (px.y / h - 0.5) * std::f64::consts::PI;
            let flat = libm::cos(down);
            return Some(DVec3::new(
                libm::sin(round) * flat,
                libm::sin(down),
                libm::cos(round) * flat,
            ));
        }
        let want = DVec2::new(
            (px.x - self.centre[0]) / self.focal[0],
            (px.y - self.centre[1]) / self.focal[1],
        );
        let mut at = want;
        if !straight(&self.bend) {
            let mut off = f64::INFINITY;
            for _ in 0..60 {
                let miss = self.bent(at) - want;
                off = miss.length();
                if off < 1e-10 {
                    break;
                }
                at -= miss * 0.9;
                if !at.is_finite() {
                    return None;
                }
            }
            if off > 1e-6 || !self.opens(at.length_squared()) {
                return None;
            }
        }
        Some(at.extend(1.0))
    }

    /// How deep a spot in the camera's own space is, as its depth maps say.
    pub fn deep(&self, p: DVec3) -> f64 {
        match self.kind {
            LensKind::Flat => p.z,
            LensKind::Round => p.length(),
        }
    }

    pub fn holds(&self, px: DVec2) -> bool {
        px.x >= 0.0
            && px.y >= 0.0
            && px.x < f64::from(self.size[0])
            && px.y < f64::from(self.size[1])
    }

    /// The same lens over a picture of another size.
    pub fn sized(&self, size: [u32; 2]) -> Self {
        let by = [0, 1].map(|a| f64::from(size[a]) / f64::from(self.size[a]));
        Self {
            size,
            focal: [self.focal[0] * by[0], self.focal[1] * by[1]],
            centre: [self.centre[0] * by[0], self.centre[1] * by[1]],
            ..self.clone()
        }
    }

    /// The lens of the upright picture, given the one of the stored pixels.
    pub fn upright(&self, stored: Orient) -> Self {
        if self.kind == LensKind::Round {
            return self.clone();
        }
        let mut out = self.clone();
        let size = self.size;
        out.size = stored.size(size);
        let centre = stored.spot(size, DVec2::from(self.centre));
        out.centre = [centre.x, centre.y];
        if stored.swaps() {
            out.focal.swap(0, 1);
        }
        // The tangential part turns with the picture. The round part stays.
        let [k1, k2, p1, p2, k3] = self.bend;
        let turned = stored.way(DVec2::new(p2, p1));
        out.bend = [k1, k2, turned.y, turned.x, k3];
        out
    }
}

/// Which way up a picture's pixels are stored: the eight ways photos say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct Orient(u8);

impl Default for Orient {
    fn default() -> Self {
        Self(1)
    }
}

impl TryFrom<u8> for Orient {
    type Error = String;
    fn try_from(v: u8) -> Result<Self, String> {
        match v {
            1..=8 => Ok(Self(v)),
            _ => Err(format!("{v} is no way up a photo can be stored: 1 to 8")),
        }
    }
}

impl From<Orient> for u8 {
    fn from(v: Orient) -> u8 {
        v.0
    }
}

impl Orient {
    pub fn plain(self) -> bool {
        self.0 == 1
    }

    fn swaps(self) -> bool {
        self.0 >= 5
    }

    /// The size of the upright picture, from that of the stored one.
    pub fn size(self, [w, h]: [u32; 2]) -> [u32; 2] {
        if self.swaps() { [h, w] } else { [w, h] }
    }

    /// Where a spot of the stored picture is in the upright one.
    pub fn spot(self, size: [u32; 2], p: DVec2) -> DVec2 {
        let [w, h] = size.map(f64::from);
        let (x, y) = (p.x, p.y);
        let (x, y) = match self.0 {
            2 => (w - x, y),
            3 => (w - x, h - y),
            4 => (x, h - y),
            5 => (y, x),
            6 => (h - y, x),
            7 => (h - y, w - x),
            8 => (y, w - x),
            _ => (x, y),
        };
        DVec2::new(x, y)
    }

    fn way(self, v: DVec2) -> DVec2 {
        self.spot([0, 0], v)
    }

    /// Puts stored pixels upright.
    pub fn upright<T: Copy + Default>(self, size: [u32; 2], pixels: &[T]) -> Vec<T> {
        if self.plain() {
            return pixels.to_vec();
        }
        let [w, h] = size;
        let to = self.size(size);
        let mut out = vec![T::default(); pixels.len()];
        for y in 0..h {
            for x in 0..w {
                let middle = DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
                let at = self.spot(size, middle);
                let (i, j) = (at.x as usize, at.y as usize);
                out[j * to[0] as usize + i] = pixels[(y * w + x) as usize];
            }
        }
        out
    }
}

/// Where a camera stood and how it was turned: from its own space to the world.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    pub at: DVec3,
    pub turn: DQuat,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            at: DVec3::ZERO,
            turn: DQuat::IDENTITY,
        }
    }
}

impl Pose {
    /// Standing at `at`, looking at `to`, upright.
    pub fn looking(at: DVec3, to: DVec3) -> Self {
        let ahead = (to - at).normalize_or(DVec3::Z);
        let up = if ahead.y.abs() > 0.999 {
            DVec3::Z
        } else {
            DVec3::Y
        };
        let right = ahead.cross(up).normalize();
        let down = ahead.cross(right);
        Self {
            at,
            turn: DQuat::from_mat3(&DMat3::from_cols(right, down, ahead)).normalize(),
        }
    }

    pub fn out(&self, p: DVec3) -> DVec3 {
        self.at + self.turn * p
    }

    pub fn within(&self, p: DVec3) -> DVec3 {
        self.turn.conjugate() * (p - self.at)
    }

    pub fn ahead(&self) -> DVec3 {
        self.turn * DVec3::Z
    }

    pub fn check(&self) -> Result<(), String> {
        if !self.at.is_finite() || self.at.length() > 1e6 {
            return Err("it stands nowhere: check its position".into());
        }
        if !self.turn.is_finite() || (self.turn.length() - 1.0).abs() > 1e-3 {
            return Err("its turn is no rotation: check its quaternion".into());
        }
        Ok(())
    }
}

/// A move, a turn and a size: from how a capture was measured to the world.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub scale: f64,
    pub turn: DQuat,
    pub at: DVec3,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            scale: 1.0,
            turn: DQuat::IDENTITY,
            at: DVec3::ZERO,
        }
    }
}

impl Frame {
    pub fn point(&self, p: DVec3) -> DVec3 {
        self.at + self.turn * (p * self.scale)
    }

    pub fn pose(&self, pose: &Pose) -> Pose {
        Pose {
            at: self.point(pose.at),
            turn: (self.turn * pose.turn).normalize(),
        }
    }
}

/// The shortest turn that takes one way to another.
pub fn arc(from: DVec3, to: DVec3) -> DQuat {
    let (from, to) = (from.normalize_or(DVec3::Y), to.normalize_or(DVec3::Y));
    let dot = from.dot(to);
    if dot < -0.999_999 {
        let side = from.any_orthonormal_vector();
        return DQuat::from_xyzw(side.x, side.y, side.z, 0.0);
    }
    let c = from.cross(to);
    DQuat::from_xyzw(c.x, c.y, c.z, 1.0 + dot).normalize()
}

/// A turn of `angle` radians about a unit way, the same on every machine.
pub fn about(axis: DVec3, angle: f64) -> DQuat {
    let (s, c) = (libm::sin(angle / 2.0), libm::cos(angle / 2.0));
    DQuat::from_xyzw(axis.x * s, axis.y * s, axis.z * s, c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bent() -> Lens {
        Lens {
            bend: [-0.21, 0.06, 0.0012, -0.0008, -0.004],
            centre: [323.5, 236.25],
            ..Lens::flat("a", [640, 480], 520.0)
        }
    }

    #[test]
    fn a_pixel_goes_out_and_comes_back() {
        for lens in [
            bent(),
            Lens::flat("b", [640, 480], 500.0),
            Lens::round("c", [720, 360]),
        ] {
            lens.check().unwrap();
            for (x, y) in [
                (0.5, 0.5),
                (639.5, 0.5),
                (12.0, 300.0),
                (320.0f64, 240.0f64),
            ] {
                let px = DVec2::new(x, y.min(f64::from(lens.size[1])));
                let deep = 3.7;
                let spot = lens.ray(px).unwrap() * deep;
                assert!((lens.deep(spot) - deep).abs() < 1e-9);
                assert!(lens.see(spot).unwrap().distance(px) < 1e-5, "{lens:?} {px}");
            }
        }
    }

    #[test]
    fn a_lens_that_folds_over_or_is_in_millimetres_is_refused() {
        let mut lens = bent();
        lens.bend[0] = -2.0;
        assert!(lens.check().unwrap_err().contains("folds"));
        let lens = Lens::flat("mm", [4000, 3000], 26.0);
        assert!(lens.check().unwrap_err().contains("in pixels"));
    }

    /// Each stored way up shows the same spot of the world at the same pixel
    /// once it is upright, through the lens turned with it.
    #[test]
    fn every_way_up_is_undone_once() {
        let (stored, size) = (bent(), [640, 480]);
        for v in 1..=8u8 {
            let way = Orient::try_from(v).unwrap();
            let lens = stored.upright(way);
            lens.check().unwrap();
            let px = DVec2::new(101.5, 77.5);
            let seen = stored.ray(px).unwrap();
            let turned = way.way(seen.truncate()).extend(1.0);
            let there = lens.see(turned).unwrap();
            assert!(there.distance(way.spot(size, px)) < 1e-6, "way {v}");
            let mut pixels = vec![0u8; 640 * 480];
            pixels[77 * 640 + 101] = 9;
            let up = way.upright(size, &pixels);
            let at = up.iter().position(|p| *p == 9).unwrap();
            let wide = lens.size[0] as usize;
            let middle = DVec2::new((at % wide) as f64 + 0.5, (at / wide) as f64 + 0.5);
            assert!(there.distance(middle) < 1e-6, "way {v}");
        }
        assert!(Orient::try_from(9).is_err());
    }

    #[test]
    fn looking_is_upright_and_frames_carry_poses() {
        let pose = Pose::looking(DVec3::new(1.0, 2.0, 3.0), DVec3::new(4.0, 1.0, -2.0));
        assert!((pose.turn * DVec3::Y).y < 0.0, "down is down");
        assert!((pose.turn * DVec3::X).y.abs() < 1e-12);
        let frame = Frame {
            scale: 2.5,
            turn: arc(DVec3::X, DVec3::Y),
            at: DVec3::new(1.0, 0.0, 0.0),
        };
        let p = DVec3::new(0.2, 0.3, 2.0);
        let there = frame.pose(&pose).out(p * frame.scale);
        assert!(there.distance(frame.point(pose.out(p))) < 1e-9);
    }
}
