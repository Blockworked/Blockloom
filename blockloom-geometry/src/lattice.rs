//! The grid a pack's numbers sit on.
//!
//! Positions are whole multiples of one step, a power of two picked for the
//! whole pack. Every position fits the 24 bits an `f32` holds exactly, so
//! decoding never rounds: a shared edge is the same edge on both sides
//! whichever page it came from. A grid per page could not promise that.

use glam::{DVec3, Vec3};
use serde::{Deserialize, Serialize};

/// Codes stay under this, one bit short of what an `f32` holds.
const LIMIT: f64 = (1 << 22) as f64;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lattice {
    /// Positions are multiples of two to this.
    pub step: i32,
    /// Texture coordinates are multiples of two to this.
    pub uv_step: i32,
}

/// Two to the `e`, exactly.
pub fn two_to(e: i32) -> f64 {
    f64::from_bits(((e + 1023) as u64) << 52)
}

/// The smallest `e` with `value <= limit * 2^e`, without a logarithm so that
/// every machine picks the same one.
fn step_for(value: f64, limit: f64, least: i32) -> i32 {
    let mut e = least;
    while value > limit * two_to(e) && e < 64 {
        e += 1;
    }
    e
}

impl Lattice {
    /// The finest grid that holds coordinates up to `reach` and texture
    /// coordinates up to `uv_reach`.
    pub fn fitting(reach: f64, uv_reach: f64) -> Self {
        Self {
            step: step_for(reach, LIMIT, -40),
            uv_step: step_for(uv_reach, LIMIT, -20),
        }
    }

    pub fn is_valid(&self) -> bool {
        (-60..=60).contains(&self.step) && (-60..=60).contains(&self.uv_step)
    }

    pub fn size(&self) -> f64 {
        two_to(self.step)
    }

    /// The most a position moves when it is put on the grid.
    pub fn rounding(&self) -> f64 {
        self.size() * 0.5 * 3f64.sqrt()
    }

    pub fn code(&self, p: DVec3) -> [i32; 3] {
        (p / self.size()).to_array().map(|v| v.round() as i32)
    }

    pub fn point(&self, code: [i32; 3]) -> Vec3 {
        let step = self.size() as f32;
        Vec3::from(code.map(|v| v as f32 * step))
    }

    pub fn uv_code(&self, uv: [f32; 2]) -> [i32; 2] {
        uv.map(|v| (v as f64 / two_to(self.uv_step)).round() as i32)
    }

    pub fn uv(&self, code: [i32; 2]) -> [f32; 2] {
        let step = two_to(self.uv_step) as f32;
        code.map(|v| v as f32 * step)
    }
}

const ONE: f64 = 32767.0;

/// A direction as a point on an octahedron, 16 bits a side.
pub fn pack_way(way: DVec3) -> [i16; 2] {
    let sum = way.x.abs() + way.y.abs() + way.z.abs();
    if !(sum > 0.0 && sum.is_finite()) {
        return [0, 0];
    }
    let (mut x, mut y) = (way.x / sum, way.y / sum);
    if way.z < 0.0 {
        let sign = |v: f64| if v < 0.0 { -1.0 } else { 1.0 };
        (x, y) = ((1.0 - y.abs()) * sign(x), (1.0 - x.abs()) * sign(y));
    }
    [(x * ONE).round() as i16, (y * ONE).round() as i16]
}

pub fn unpack_way(code: [i16; 2]) -> Vec3 {
    let x = code[0] as f32 / ONE as f32;
    let y = code[1] as f32 / ONE as f32;
    let z = 1.0 - x.abs() - y.abs();
    let fold = (-z).max(0.0);
    let bend = |v: f32| if v >= 0.0 { v - fold } else { v + fold };
    Vec3::new(bend(x), bend(y), z).normalize_or(Vec3::Z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_position_decodes_to_the_exact_grid_point() {
        for reach in [0.003, 1.0, 97.0, 12_000.0] {
            let lattice = Lattice::fitting(reach, 1.0);
            for i in 0..2000 {
                let p = DVec3::new(
                    reach * ((i * 7919 % 2003) as f64 / 1001.5 - 1.0),
                    reach * ((i * 104_729 % 1999) as f64 / 999.5 - 1.0),
                    reach * ((i * 31 % 211) as f64 / 105.5 - 1.0),
                );
                let code = lattice.code(p);
                let back = lattice.point(code);
                let exact = DVec3::from(code.map(|v| v as f64)) * lattice.size();
                assert_eq!(back.as_dvec3(), exact, "no rounding on the way out");
                assert!((exact - p).length() <= lattice.rounding() * 1.000_001);
            }
            assert!(reach / lattice.size() > LIMIT / 4.0, "the grid is fine");
        }
    }

    #[test]
    fn a_grid_each_page_would_open_cracks_that_one_grid_does_not() {
        // The same edge seen from two pages with their own origins and scales.
        let shared = 3.3f32;
        let local = |low: f32, high: f32| {
            let size = (high - low) / 65535.0;
            low + ((shared - low) / size).round() * size
        };
        assert_ne!(
            local(0.0, 7.0).to_bits(),
            local(2.9, 31.0).to_bits(),
            "two local grids disagree"
        );
        let lattice = Lattice::fitting(31.0, 1.0);
        let once = lattice.point(lattice.code(DVec3::splat(shared as f64)));
        let again = lattice.point(lattice.code(once.as_dvec3()));
        assert_eq!(
            once.to_array().map(f32::to_bits),
            again.to_array().map(f32::to_bits)
        );
    }

    #[test]
    fn a_direction_survives_packing() {
        let mut worst = 0.0f32;
        for i in 0..5000 {
            let t = i as f64;
            let way =
                DVec3::new((t * 0.37).sin(), (t * 0.73).cos(), (t * 0.11).sin() - 0.2).normalize();
            worst = worst.max(unpack_way(pack_way(way)).angle_between(way.as_vec3()));
        }
        assert!(worst < 0.001, "{worst}");
        assert_eq!(unpack_way(pack_way(DVec3::NEG_Z)), Vec3::NEG_Z);
    }
}
