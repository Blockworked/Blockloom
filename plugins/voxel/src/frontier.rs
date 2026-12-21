//! Outside the surveyed valley, sample the continental shelf and drainage directly.
//! Keep sub-block detail even when a coordinate no longer fits in a float.
use super::{LAKE, blend, hash, ramp, unit};
fn noise(seed: u32, x: f64, z: f64, scale: f64) -> f32 {
    let (u, v) = (x / scale, z / scale);
    let (i, j) = (u.floor() as i32, v.floor() as i32);
    let a = ramp(0., 1., (u - i as f64) as f32);
    let b = ramp(0., 1., (v - j as f64) as f32);
    let row = |k| blend(unit(hash(seed, i, 0, k)), unit(hash(seed, i + 1, 0, k)), a);
    2. * blend(row(j), row(j + 1), b) - 1.
}

pub(super) fn sample(seed: u32, x: i32, z: i32) -> (i32, i32) {
    let (x, z) = (x as f64, z as f64);
    let n = |k, d| noise(seed ^ k, x, z, d);
    let u = x + f64::from(143. * n(30, 426.) + 39. * n(34, 130.) + 6. * n(52, 35.));
    let v = z + f64::from(135. * n(28, 377.) + 32. * n(271, 110.) + 5. * n(15, 27.));
    let f = |k, d| noise(seed ^ k, u * 0.8 + v * 0.6, v * 0.8 - u * 0.6, d);
    let land = 0.29 + f(128, 2300.) * 0.68 + f(272, 726.) * 0.32 + f(63, 221.) * 0.11;
    let hills = ramp(0.03, 0.82, f(605, 1300.) + 0.32 * f(73, 488.) + 0.12) * ramp(0., 0.42, land);
    let spine = 1. - f(89, 505.).abs();
    let spur = 1. - f(482, 194.).abs();
    let peak =
        44. + spine * spine * (105. + 145. * spur) + 66. * spur + 42. * (1. - f(106, 78.).abs());
    let fine = n(19, 9.) + 0.5 * n(9, 4.);
    let plain = 46. + land * 13. + n(862, 150.) * 9. + n(52, 49.) * 4. + n(91, 22.) * 1.7 + fine;
    let high = plain.max(42.) + hills * (26. + 18. * n(20, 93.) + hills * peak);
    // Warped drainage divides meet at shared triple points. Uplift narrows the headwaters.
    let (a, b) = (u / 761., v / 761.);
    let mut first = 10.;
    let mut second = 10.;
    for j in (b.floor() as i32 - 1)..=(b.floor() as i32 + 1) {
        for i in (a.floor() as i32 - 1)..=(a.floor() as i32 + 1) {
            let dx = (a - i as f64) as f32 - 0.15 - 0.7 * unit(hash(seed, i, 14, j));
            let dz = (b - j as f64) as f32 - 0.15 - 0.7 * unit(hash(seed, i, 15, j));
            let dist = dx * dx + dz * dz;
            if dist < first {
                second = first;
                first = dist;
            } else if dist < second {
                second = dist;
            }
        }
    }
    let channel =
        (second.sqrt() - first.sqrt()) * 380. - (10. + 5. * n(99, 173.) - hills * 7.).max(3.);
    let bank = (land * 134. + 3. * n(10, 44.) + fine).min(channel);
    let beach = 39.4 + fine * 0.2 + bank.min(0.) * 0.65 + bank.max(0.) * 0.32;
    let h = blend(
        beach.min(high),
        high,
        ramp(0., 62. + (high - 52.).max(0.) * 0.83, bank),
    );
    (h.round().clamp(8., 506.) as i32, LAKE)
}
