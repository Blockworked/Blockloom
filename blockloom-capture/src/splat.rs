//! Splats: soft coloured blobs that look like a place when there are enough
//! of them. They hold how it looked and nothing about what is solid, so they
//! are only shown beside a result in the editor, and only once shots that
//! were kept out say they look right. No piece is made from them, and no
//! game gets them.

use crate::camera::{Lens, LensKind, Pose};
use crate::draw::plain;
use crate::read::Cloud;
use crate::view::{Photo, View, each};
use glam::{DVec2, Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};

pub const MAX_SPLATS: usize = 2_000_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Splat {
    pub at: Vec3,
    /// Half as long as it reaches along its own three ways.
    pub size: Vec3,
    pub turn: Quat,
    pub rgb: [f32; 3],
    /// From 0 to 1, how much it hides.
    pub solid: f32,
}

/// The usual file of splats: a PLY whose points carry sizes and turns.
/// Colours that change with where one stands are read at their middle.
pub fn splats(cloud: &Cloud) -> Result<Vec<Splat>, String> {
    let column = |name: &str| {
        cloud.more.get(name).ok_or_else(|| {
            format!("This file has no \"{name}\", so it holds no splats: bring it in as a scan")
        })
    };
    let three = |names: [&str; 3]| -> Result<[&Vec<f32>; 3], String> {
        Ok([column(names[0])?, column(names[1])?, column(names[2])?])
    };
    let sizes = three(["scale_0", "scale_1", "scale_2"])?;
    let colors = three(["f_dc_0", "f_dc_1", "f_dc_2"])?;
    let turns = [
        column("rot_0")?,
        column("rot_1")?,
        column("rot_2")?,
        column("rot_3")?,
    ];
    let solid = column("opacity")?;
    if cloud.points.len() > MAX_SPLATS {
        return Err(format!(
            "That is {} splats and the preview takes {MAX_SPLATS}: thin them out",
            cloud.points.len()
        ));
    }
    let mut out = Vec::with_capacity(cloud.points.len());
    for (n, p) in cloud.points.iter().enumerate() {
        let splat = Splat {
            at: Vec3::from(*p),
            size: Vec3::from(sizes.map(|c| c[n].exp())),
            turn: Quat::from_xyzw(turns[1][n], turns[2][n], turns[3][n], turns[0][n]),
            rgb: colors.map(|c| ((0.5 + 0.282_094_8 * c[n]) * 255.0).clamp(0.0, 255.0)),
            solid: 1.0 / (1.0 + (-solid[n]).exp()),
        };
        let sound = splat.at.is_finite() && splat.size.is_finite() && splat.turn.length() > 1e-6;
        if sound && splat.solid.is_finite() {
            out.push(Splat {
                turn: splat.turn.normalize(),
                ..splat
            });
        }
    }
    if out.is_empty() {
        return Err("None of its splats can be read: save the file again".into());
    }
    Ok(out)
}

/// What a camera sees of them. The second is how much of each pixel they
/// cover, from 0 to 1.
pub fn paint(splats: &[Splat], lens: &Lens, pose: &Pose) -> (Vec<[f32; 3]>, Vec<f32>) {
    struct Blob {
        deep: f32,
        at: [f32; 2],
        /// The inverse of how it is spread over the picture.
        tight: [f32; 3],
        reach: [f32; 2],
        rgb: [f32; 3],
        solid: f32,
    }
    let [w, h] = lens.size;
    let back = Mat3::from_quat(pose.turn.conjugate().as_quat());
    let (fx, fy) = (lens.focal[0] as f32, lens.focal[1] as f32);
    let parts: Vec<&[Splat]> = splats.chunks(16384).collect();
    let mut blobs: Vec<Blob> = each(parts, |part| {
        let mut out = Vec::new();
        for s in part {
            let p = pose.within(s.at.as_dvec3()).as_vec3();
            if p.z < 0.05 {
                continue;
            }
            let own = back * Mat3::from_quat(s.turn) * Mat3::from_diagonal(s.size);
            let wide = own * own.transpose();
            let (jx, jy) = (
                Vec3::new(fx / p.z, 0.0, -fx * p.x / (p.z * p.z)),
                Vec3::new(0.0, fy / p.z, -fy * p.y / (p.z * p.z)),
            );
            // A pixel is no point either.
            let a = jx.dot(wide * jx) + 0.3;
            let b = jx.dot(wide * jy);
            let c = jy.dot(wide * jy) + 0.3;
            let whole = a * c - b * b;
            let at = [
                fx * p.x / p.z + lens.centre[0] as f32,
                fy * p.y / p.z + lens.centre[1] as f32,
            ];
            let reach = [3.0 * a.sqrt(), 3.0 * c.sqrt()];
            let out_of_it = at[0] + reach[0] < 0.0
                || at[1] + reach[1] < 0.0
                || at[0] - reach[0] > w as f32
                || at[1] - reach[1] > h as f32;
            if whole <= 1e-9 || !whole.is_finite() || out_of_it || reach[0] > 4.0 * w as f32 {
                continue;
            }
            out.push(Blob {
                deep: p.z,
                at,
                tight: [c / whole, -b / whole, a / whole],
                reach,
                rgb: s.rgb,
                solid: s.solid,
            });
        }
        out
    })
    .into_iter()
    .flatten()
    .collect();
    blobs.sort_by(|a, b| a.deep.total_cmp(&b.deep));
    let bands: Vec<u32> = (0..h).step_by(16).collect();
    let rows = each(bands, |top| {
        let low = (top + 16).min(h);
        let mut rgb = vec![[0.0f32; 3]; ((low - top) * w) as usize];
        let mut left = vec![1.0f32; rgb.len()];
        for blob in &blobs {
            let from = ((blob.at[1] - blob.reach[1]).floor().max(top as f32)) as u32;
            let to = (blob.at[1] + blob.reach[1]).ceil().clamp(0.0, low as f32) as u32;
            for y in from..to {
                let dy = y as f32 + 0.5 - blob.at[1];
                let start = (blob.at[0] - blob.reach[0]).floor().max(0.0) as u32;
                let end = (blob.at[0] + blob.reach[0]).ceil().clamp(0.0, w as f32) as u32;
                for x in start..end {
                    let n = ((y - top) * w + x) as usize;
                    if left[n] < 0.004 {
                        continue;
                    }
                    let dx = x as f32 + 0.5 - blob.at[0];
                    let [a, b, c] = blob.tight;
                    let far = a * dx * dx + 2.0 * b * dx * dy + c * dy * dy;
                    if far > 9.0 {
                        continue;
                    }
                    let much = blob.solid * (-0.5 * far).exp() * left[n];
                    for k in 0..3 {
                        rgb[n][k] += blob.rgb[k] * much;
                    }
                    left[n] -= much;
                }
            }
        }
        (rgb, left)
    });
    let (mut rgb, mut cover) = (Vec::new(), Vec::new());
    for (part, left) in rows {
        rgb.extend(part);
        cover.extend(left.into_iter().map(|l| 1.0 - l));
    }
    (rgb, cover)
}

/// How splats hold up against shots that were kept out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Judged {
    pub shots: u32,
    /// Share of those photos they cover.
    pub cover: f32,
    /// How close the colours are in decibels, and how close one plain colour
    /// would be.
    pub color: f32,
    pub blank: f32,
}

impl Judged {
    /// Whether they may be shown as how the place looks, or why not.
    pub fn good(&self) -> Result<(), String> {
        if self.shots < 2 {
            return Err("Keep two shots or more to check with, so that splats can be held against photos they weren't made from".into());
        }
        if self.cover < 0.8 || self.color < self.blank + 5.0 {
            return Err(format!(
                "These splats don't look like the photos that were kept out: they cover {:.0} percent and are {:.0} decibels close, where one plain colour is {:.0}",
                self.cover * 100.0,
                self.color,
                self.blank
            ));
        }
        Ok(())
    }
}

pub fn judge(splats: &[Splat], views: &[View]) -> Judged {
    let held = views
        .iter()
        .filter(|v| v.held && v.lens.kind == LensKind::Flat);
    let mut out = Judged::default();
    for view in held {
        let Some(photo) = &view.photo else { continue };
        let lens = plain(&view.lens.sized(view.lens.size.map(|v| (v / 2).max(1))));
        let (rgb, cover) = paint(splats, &lens, &view.pose);
        let truth = straight(photo, view, &lens);
        let count = truth.len().max(1) as f32;
        let mut middle = [0.0f32; 3];
        for t in &truth {
            for k in 0..3 {
                middle[k] += t[k] / count;
            }
        }
        // One shutter was open longer than another. That is no fault.
        let mut shown = [0.0f32; 3];
        for (n, c) in rgb.iter().enumerate() {
            for k in 0..3 {
                shown[k] += (c[k] + middle[k] * (1.0 - cover[n])) / count;
            }
        }
        let gain = [0, 1, 2].map(|k| (middle[k] / shown[k].max(1.0)).clamp(0.7, 1.4));
        let (mut off, mut plain_off) = (0.0f32, 0.0f32);
        for (n, t) in truth.iter().enumerate() {
            for k in 0..3 {
                off += ((rgb[n][k] + middle[k] * (1.0 - cover[n])) * gain[k] - t[k]).powi(2)
                    / (3.0 * count);
                plain_off += (middle[k] - t[k]).powi(2) / (3.0 * count);
            }
        }
        let bels = |off: f32| 10.0 * (255.0f32 * 255.0 / off.max(1e-3)).log10();
        out.shots += 1;
        out.cover += cover.iter().filter(|c| **c > 0.6).count() as f32 / count;
        out.color += bels(off);
        out.blank += bels(plain_off);
    }
    let many = out.shots.max(1) as f32;
    out.cover /= many;
    out.color /= many;
    out.blank /= many;
    out
}

fn straight(photo: &Photo, view: &View, lens: &Lens) -> Vec<[f32; 3]> {
    let [w, h] = lens.size;
    (0..w * h)
        .map(|n| {
            let px = DVec2::new(f64::from(n % w) + 0.5, f64::from(n / w) + 0.5);
            let bent = lens.ray(px).and_then(|r| view.lens.see(r));
            bent.map_or([0.0; 3], |b| photo.near(b))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    #[test]
    fn splats_show_once_photos_kept_out_say_they_look_right() {
        let place = fixture::workshop();
        let lens = Lens::flat("l", [160, 120], 110.0);
        let (_, ready) = fixture::ready(&place, fixture::workshop_poses(16), &lens, 6.0, 5);
        // One small blob for every pixel that has a depth.
        let mut made = Vec::new();
        for view in ready.views.iter().filter(|v| !v.held) {
            let (depth, photo) = (view.depth.as_ref().unwrap(), view.photo.as_ref().unwrap());
            for n in 0..lens.size[0] * lens.size[1] {
                let (x, y) = (n % lens.size[0], n / lens.size[0]);
                let ray = lens
                    .ray(DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5))
                    .unwrap();
                let Some((deep, jump)) = view.deep.see(ray).and_then(|p| depth.around(p)) else {
                    continue;
                };
                if jump < deep * 0.1 {
                    made.push(Splat {
                        at: view.pose.out(ray * f64::from(deep)).as_vec3(),
                        size: Vec3::splat(0.5 * deep / lens.focal[0] as f32),
                        turn: Quat::IDENTITY,
                        rgb: photo.at(x, y).map(f32::from),
                        solid: 0.7,
                    });
                }
            }
        }
        let said = judge(&made, &ready.views);
        println!("{} {said:?}", made.len());
        said.good().unwrap();
        // The same place in the wrong colours, and half a place.
        let grey: Vec<Splat> = made
            .iter()
            .map(|s| Splat {
                rgb: [255.0 - s.rgb[0]; 3],
                ..*s
            })
            .collect();
        assert!(
            judge(&grey, &ready.views)
                .good()
                .unwrap_err()
                .contains("don't look like")
        );
        assert!(
            judge(&made[..made.len() / 12], &ready.views)
                .good()
                .is_err()
        );
        assert!(
            judge(&made, &ready.views[..2])
                .good()
                .unwrap_err()
                .contains("Keep two shots")
        );
    }

    #[test]
    fn a_file_of_splats_is_told_from_a_scan() {
        let mut cloud = Cloud {
            points: vec![[1.0, 2.0, 3.0], [f32::NAN, 0.0, 0.0]],
            ..Cloud::default()
        };
        assert!(
            splats(&cloud)
                .unwrap_err()
                .contains("bring it in as a scan")
        );
        for name in [
            "scale_0", "scale_1", "scale_2", "f_dc_0", "f_dc_1", "f_dc_2", "rot_0", "rot_1",
            "rot_2", "rot_3", "opacity",
        ] {
            let v = if name == "rot_0" { 2.0 } else { 0.0 };
            cloud.more.insert(name.into(), vec![v; 2]);
        }
        let read = splats(&cloud).unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(
            (read[0].size, read[0].solid, read[0].turn),
            (Vec3::ONE, 0.5, Quat::IDENTITY)
        );
        assert!((read[0].rgb[0] - 127.5).abs() < 0.01);
    }
}
