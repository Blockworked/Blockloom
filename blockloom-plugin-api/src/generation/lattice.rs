//! Deterministic worldgen samples shared by terrain and baked authoring.

pub fn hash(seed: u32, x: i32, y: i32, z: i32) -> u32 {
    let mut h = seed
        ^ (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ (z as u32).wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

pub fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / 16_777_216.0
}

pub fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}
pub fn blend(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
/// Value noise from -1 to 1, one lattice cell per `scale` blocks.
#[inline]
pub fn field(seed: u32, x: f32, z: f32, scale: f32) -> f32 {
    // Rotate the lattice so long crests do not follow the grid.
    let u = (x * 0.8 + z * 0.6) / scale + 31.27;
    let v = (z * 0.8 - x * 0.6) / scale - 17.86;
    let a = u.floor() as i32;
    let b = v.floor() as i32;
    let at = |a, b| unit(hash(seed, a, 0, b)) * 2. - 1.;
    let f = smooth(u - a as f32);
    blend(
        blend(at(a, b), at(a + 1, b), f),
        blend(at(a, b + 1), at(a + 1, b + 1), f),
        smooth(v - b as f32),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worldgen_samples_keep_the_same_bits() {
        for (seed, x, z, scale, bits) in [
            (1, 0., 0., 1., 0x3f2e_ea28),
            (0, -3., -4., 3., 0xbf16_6e6e),
            (26, -31., 7., 9., 0x3f3a_f3e4),
            (u32::MAX, 10000., -17000., 32., 0x3ee7_8db4),
        ] {
            assert_eq!(field(seed, x, z, scale).to_bits(), bits);
        }
    }
}
