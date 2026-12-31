//! Draws triangles into a picture without a graphics card: to see what hides
//! what, to hold a result against a photo nobody used, and for the previews
//! the editor shows.

use crate::camera::{Lens, Pose};
use crate::view::each;
use glam::{DVec2, Vec3};

/// Nearer than this and a camera is inside something.
const NEAR: f32 = 0.02;

pub const NOTHING: u32 = u32::MAX;

/// What each pixel of a picture landed on.
#[derive(Debug, Clone, Default)]
pub struct Canvas {
    pub size: [u32; 2],
    /// Along the way the camera looks, 0 where there is nothing.
    pub deep: Vec<f32>,
    /// Which triangle, counted through every mesh drawn, or [`NOTHING`].
    pub which: Vec<u32>,
    /// How much of its second and third corner.
    pub part: Vec<[f32; 2]>,
}

/// The lens without its bend: what `draw` works with.
pub fn plain(lens: &Lens) -> Lens {
    Lens {
        bend: [0.0; 5],
        ..lens.clone()
    }
}

/// Draws triangles as a camera would see them. Its lens has to be flat, and
/// its bend isn't drawn.
pub fn draw(lens: &Lens, pose: &Pose, triangles: &[[Vec3; 3]], both_sides: bool) -> Canvas {
    let [w, h] = lens.size;
    let count = (w * h) as usize;
    let (fx, fy) = (lens.focal[0] as f32, lens.focal[1] as f32);
    let (cx, cy) = (lens.centre[0] as f32, lens.centre[1] as f32);
    let (at, back) = (pose.at, pose.turn.conjugate());
    let seen: Vec<Vec<(u32, [Vec3; 3])>> = {
        let parts: Vec<(usize, &[[Vec3; 3]])> = triangles.chunks(8192).enumerate().collect();
        each(parts, |(n, part)| {
            let mut out = Vec::new();
            for (k, corners) in part.iter().enumerate() {
                let local = corners.map(|p| (back * (p.as_dvec3() - at)).as_vec3());
                if local.iter().all(|p| p.z < NEAR) {
                    continue;
                }
                let way = (local[1] - local[0]).cross(local[2] - local[0]);
                if !both_sides && way.dot(local[0]) >= 0.0 {
                    continue;
                }
                out.push(((n * 8192 + k) as u32, local));
            }
            out
        })
    };
    let bands: Vec<u32> = (0..h).step_by(24).collect();
    let rows = each(bands, |top| {
        let low = (top + 24).min(h);
        let size = ((low - top) * w) as usize;
        // 1 over depth, which is straight across a picture.
        let mut near = vec![0.0f32; size];
        let mut which = vec![NOTHING; size];
        let mut part = vec![[0.0f32; 2]; size];
        for (id, corners) in seen.iter().flatten() {
            // Cut off what is behind the camera, up to four corners.
            let mut poly: [(Vec3, [f32; 2]); 4] = [(Vec3::ZERO, [0.0; 2]); 4];
            let mut sides = 0;
            const PARTS: [[f32; 2]; 3] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
            for k in 0..3 {
                let (a, b) = (corners[k], corners[(k + 1) % 3]);
                let (u, v) = (PARTS[k], PARTS[(k + 1) % 3]);
                if a.z >= NEAR {
                    poly[sides] = (a, u);
                    sides += 1;
                }
                if (a.z >= NEAR) != (b.z >= NEAR) {
                    let t = (NEAR - a.z) / (b.z - a.z);
                    let mix = [u[0] + (v[0] - u[0]) * t, u[1] + (v[1] - u[1]) * t];
                    poly[sides] = (a + (b - a) * t, mix);
                    sides += 1;
                }
            }
            for k in 2..sides {
                let three = [poly[0], poly[k - 1], poly[k]];
                let flat = three.map(|(p, _)| {
                    let z = 1.0 / p.z;
                    Vec3::new(p.x * z * fx + cx, p.y * z * fy + cy, z)
                });
                let [a, b, c] = flat;
                let area = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
                if area.abs() < 1e-9 {
                    continue;
                }
                let lo_y = a.y.min(b.y).min(c.y).max(top as f32).floor() as i64;
                let hi_y = a.y.max(b.y).max(c.y).min(low as f32).ceil() as i64;
                let lo_x = a.x.min(b.x).min(c.x).max(0.0).floor() as i64;
                let hi_x = a.x.max(b.x).max(c.x).min(w as f32).ceil() as i64;
                for y in lo_y.max(i64::from(top))..hi_y.min(i64::from(low)) {
                    let py = y as f32 + 0.5;
                    for x in lo_x..hi_x {
                        let px = x as f32 + 0.5;
                        let i = ((b.x - px) * (c.y - py) - (c.x - px) * (b.y - py)) / area;
                        let j = ((c.x - px) * (a.y - py) - (a.x - px) * (c.y - py)) / area;
                        let l = 1.0 - i - j;
                        if i < 0.0 || j < 0.0 || l < 0.0 {
                            continue;
                        }
                        let z = a.z * i + b.z * j + c.z * l;
                        let n = ((y as u32 - top) * w + x as u32) as usize;
                        if z <= near[n] {
                            continue;
                        }
                        near[n] = z;
                        which[n] = *id;
                        let of = |axis: usize| {
                            (three[0].1[axis] * a.z * i
                                + three[1].1[axis] * b.z * j
                                + three[2].1[axis] * c.z * l)
                                / z
                        };
                        part[n] = [of(0), of(1)];
                    }
                }
            }
        }
        for v in &mut near {
            if *v > 0.0 {
                *v = 1.0 / *v;
            }
        }
        (near, which, part)
    });
    let mut out = Canvas {
        size: [w, h],
        deep: Vec::with_capacity(count),
        which: Vec::with_capacity(count),
        part: Vec::with_capacity(count),
    };
    for (deep, which, part) in rows {
        out.deep.extend(deep);
        out.which.extend(which);
        out.part.extend(part);
    }
    out
}

impl Canvas {
    /// How deep the picture is at a spot of it, 0 for nothing there.
    pub fn at(&self, px: DVec2) -> f32 {
        let [w, h] = self.size;
        if px.x < 0.0 || px.y < 0.0 || px.x >= f64::from(w) || px.y >= f64::from(h) {
            return 0.0;
        }
        self.deep[(px.y as u32 * w + px.x as u32) as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec3;

    #[test]
    fn a_floor_under_the_camera_is_as_deep_as_it_is() {
        // Two big triangles that reach behind the camera.
        let floor = [
            [[-50.0, 0.0, -50.0], [-50.0, 0.0, 50.0], [50.0, 0.0, 50.0]].map(Vec3::from),
            [[-50.0, 0.0, -50.0], [50.0, 0.0, 50.0], [50.0, 0.0, -50.0]].map(Vec3::from),
        ];
        let lens = Lens::flat("l", [80, 60], 50.0);
        let pose = Pose::looking(DVec3::new(0.3, 1.5, 0.2), DVec3::new(2.0, 0.5, 1.0));
        let canvas = draw(&lens, &pose, &floor, false);
        let mut hits = 0;
        for y in 0..60u32 {
            for x in 0..80u32 {
                let px = DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
                let way = pose.turn * lens.ray(px).unwrap();
                let deep = canvas.at(px);
                let truth = if way.y < 0.0 { -1.5 / way.y } else { 0.0 };
                if truth > 0.0 && truth < 40.0 {
                    assert!(
                        (f64::from(deep) - truth).abs() < truth * 1e-3,
                        "{x} {y}: {deep} {truth}"
                    );
                    // The corner shares give the spot back.
                    let n = (y * 80 + x) as usize;
                    let [a, b, c] = floor[canvas.which[n] as usize];
                    let [u, v] = canvas.part[n];
                    let p = a + (b - a) * u + (c - a) * v;
                    let spot = pose.at + way * truth;
                    assert!(p.as_dvec3().distance(spot) < 0.02);
                    hits += 1;
                } else if truth == 0.0 {
                    assert_eq!(deep, 0.0);
                }
            }
        }
        assert!(hits > 2000);
        // From below it isn't there, unless both sides are asked for.
        let under = Pose::looking(DVec3::new(0.0, -1.0, 0.0), DVec3::new(1.0, 0.0, 0.0));
        assert!(
            draw(&lens, &under, &floor, false)
                .deep
                .iter()
                .all(|d| *d == 0.0)
        );
        assert!(
            draw(&lens, &under, &floor, true)
                .deep
                .iter()
                .any(|d| *d > 0.0)
        );
    }
}
