//! How far away things are, worked out from photos alone: a spot that looks
//! the same from where three cameras stood is there. Plain walls look the
//! same everywhere, so there it says nothing. And how big it all is, it only
//! knows from where the cameras are said to have stood.

use crate::camera::{Lens, LensKind};
use crate::spec::Region;
use crate::view::{Depth, View, each};
use glam::{DVec2, DVec3, Vec2, Vec3};
use std::sync::Arc;

/// Photos are worked with about this wide.
const WIDE: u32 = 240;
/// How many others each photo is held against.
const OTHERS: usize = 4;
/// Half of a patch, in pixels.
const PATCH: usize = 3;
const DEPTHS: usize = 112;

struct Grey {
    lens: Lens,
    size: [usize; 2],
    light: Vec<f32>,
}

impl Grey {
    fn of(view: &View) -> Option<Self> {
        let mut photo = view.photo.as_deref()?.clone();
        while photo.size[0] >= WIDE * 2 {
            photo = photo.halved();
        }
        let light = photo
            .rgb
            .iter()
            .map(|p| 0.3 * f32::from(p[0]) + 0.59 * f32::from(p[1]) + 0.11 * f32::from(p[2]))
            .collect();
        Some(Self {
            lens: view.lens.sized(photo.size),
            size: photo.size.map(|v| v as usize),
            light,
        })
    }

    fn near(&self, px: Vec2) -> Option<f32> {
        let (x, y) = (px.x - 0.5, px.y - 0.5);
        if !(x >= 0.0 && y >= 0.0) {
            return None;
        }
        let (i, j) = (x as usize, y as usize);
        if i + 1 >= self.size[0] || j + 1 >= self.size[1] {
            return None;
        }
        let (u, v) = (x.fract(), y.fract());
        let at = |i: usize, j: usize| self.light[j * self.size[0] + i];
        let top = at(i, j) * (1.0 - u) + at(i + 1, j) * u;
        let low = at(i, j + 1) * (1.0 - u) + at(i + 1, j + 1) * u;
        Some(top * (1.0 - v) + low * v)
    }
}

/// Sums over a patch round every pixel, in one go along and one down.
fn blur(values: &[f32], [w, h]: [usize; 2], out: &mut Vec<f32>, row: &mut Vec<f32>) {
    row.clear();
    row.resize(w * h, 0.0);
    out.clear();
    out.resize(w * h, 0.0);
    for y in 0..h {
        let line = &values[y * w..(y + 1) * w];
        let mut sum: f32 = line[..PATCH.min(w)].iter().sum();
        for x in 0..w {
            if x + PATCH < w {
                sum += line[x + PATCH];
            }
            if x > PATCH {
                sum -= line[x - PATCH - 1];
            }
            row[y * w + x] = sum;
        }
    }
    let mut sums = vec![0.0f32; w];
    for y in 0..PATCH.min(h) {
        for x in 0..w {
            sums[x] += row[y * w + x];
        }
    }
    for y in 0..h {
        for x in 0..w {
            if y + PATCH < h {
                sums[x] += row[(y + PATCH) * w + x];
            }
            if y > PATCH {
                sums[x] -= row[(y - PATCH - 1) * w + x];
            }
            out[y * w + x] = sums[x];
        }
    }
}

/// Which other photos see the same from another spot, best first.
fn others(views: &[&View], n: usize, mid: f64) -> Vec<usize> {
    let own = views[n];
    let mut out: Vec<(f64, usize)> = views
        .iter()
        .enumerate()
        // One kept out is measured against the others, and never helps them.
        .filter(|(o, other)| *o != n && !other.held)
        .filter_map(|(o, other)| {
            let apart = own.pose.at.distance(other.pose.at);
            let turn = own.pose.ahead().dot(other.pose.ahead()).clamp(-1.0, 1.0);
            let turn = libm::acos(turn).to_degrees();
            let angle = libm::atan2(apart, mid).to_degrees();
            // Too near says nothing about depth, too far looks different.
            let good = (3.0..32.0).contains(&angle) && turn < 50.0;
            good.then(|| ((angle - 11.0).abs() + turn * 0.6, o))
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().take(OTHERS).map(|(_, o)| o).collect()
}

/// Depth maps for the views that have a photo and none of their own. Returns
/// how many got one.
pub fn deepen(
    views: &mut [View],
    region: Option<Region>,
    tell: &(dyn Fn(&str, f32) + Sync),
) -> Result<usize, String> {
    let picked: Vec<usize> = (0..views.len())
        .filter(|n| {
            let v = &views[*n];
            v.photo.is_some() && v.lens.kind == LensKind::Flat
        })
        .collect();
    // One that came with a depth map helps the others, and keeps its own.
    if picked.iter().all(|n| views[*n].depth.is_some()) {
        return Ok(0);
    }
    if picked.iter().filter(|n| !views[**n].held).count() < 3 {
        return Err("Working depth out from photos takes three or more of the same place from different spots".into());
    }
    let region = region.ok_or(
        "Say which part to work on first: without a box round it, photos can't tell how far to look",
    )?;
    let (lo, hi) = (DVec3::from(region.lo), DVec3::from(region.hi));
    let own: Vec<&View> = picked.iter().map(|n| &views[*n]).collect();
    let greys: Vec<Grey> = own.iter().filter_map(|v| Grey::of(v)).collect();
    let done = std::sync::atomic::AtomicUsize::new(0);
    let rough = each((0..own.len()).collect(), |n| {
        let out = match own[n].depth.is_some() {
            true => (measured(own[n], &greys[n]), vec![]),
            false => sweep(&own, &greys, n, lo, hi),
        };
        let count = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        tell(
            "Working depth out from the photos",
            count as f32 / own.len() as f32,
        );
        out
    });
    // A depth holds when another photo's own says the same.
    let firm = each((0..own.len()).collect(), |n| {
        let (deep, near) = &rough[n];
        if near.is_empty() {
            return vec![];
        }
        let grey = &greys[n];
        let [w, h] = grey.size;
        let mut out = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let z = f64::from(deep[y * w + x]);
                if z <= 0.0 {
                    continue;
                }
                let px = DVec2::new(x as f64 + 0.5, y as f64 + 0.5);
                let Some(ray) = grey.lens.ray(px) else {
                    continue;
                };
                let spot = own[n].pose.out(ray * z);
                let agree = near.iter().filter(|o| {
                    let local = own[**o].pose.within(spot);
                    let Some(at) = greys[**o].lens.see(local) else {
                        return false;
                    };
                    let [w, h] = greys[**o].size;
                    if at.x < 0.0 || at.y < 0.0 || at.x >= w as f64 || at.y >= h as f64 {
                        return false;
                    }
                    let said = f64::from(rough[**o].0[at.y as usize * w + at.x as usize]);
                    let want = greys[**o].lens.deep(local);
                    said > 0.0 && (said - want).abs() < want * 0.02
                });
                if agree.count() >= 2 {
                    out[y * w + x] = z as f32;
                }
            }
        }
        lonely(&mut out, [w, h]);
        out
    });
    let mut made = Vec::new();
    for (k, metres) in firm.into_iter().enumerate() {
        if own[k].depth.is_some() {
            continue;
        }
        let metres = match metres.is_empty() {
            true => vec![0.0; greys[k].light.len()],
            false => metres,
        };
        let grey = &greys[k];
        let near = &rough[k].1;
        let apart = near
            .iter()
            .map(|o| own[k].pose.at.distance(own[*o].pose.at))
            .fold(0.0, f64::max);
        let any = metres.iter().any(|v| *v > 0.0);
        let mut lens = grey.lens.clone();
        lens.id = "depth".into();
        // Most of a pixel off, over the widest step between two of them.
        let off = 0.7 / (grey.lens.focal[0] * apart.max(0.05));
        made.push((
            picked[k],
            any,
            lens,
            off,
            Depth {
                size: grey.size.map(|v| v as u32),
                metres,
            },
        ));
    }
    let mut count = 0;
    for (n, any, lens, off, depth) in made {
        if any {
            let view = &mut views[n];
            view.deep = lens;
            view.off = off;
            view.depth = Some(Arc::new(depth));
            count += 1;
        }
    }
    Ok(count)
}

/// A view's own depth map, at the pixels its photo is worked with.
fn measured(view: &View, grey: &Grey) -> Vec<f32> {
    let [w, h] = grey.size;
    let Some(depth) = &view.depth else {
        return vec![0.0; w * h];
    };
    (0..w * h)
        .map(|k| {
            let px = DVec2::new((k % w) as f64 + 0.5, (k / w) as f64 + 0.5);
            let bent = grey.lens.ray(px).and_then(|r| view.deep.see(r));
            let seen = bent.and_then(|p| depth.around(p));
            seen.map_or(0.0, |(z, jump)| if jump < z * 0.1 { z } else { 0.0 })
        })
        .collect()
}

/// Every depth in turn for every pixel of one photo: how well the others
/// match it there.
fn sweep(
    views: &[&View],
    greys: &[Grey],
    n: usize,
    lo: DVec3,
    hi: DVec3,
) -> (Vec<f32>, Vec<usize>) {
    let (view, grey) = (views[n], &greys[n]);
    let [w, h] = grey.size;
    let count = w * h;
    let middle = view
        .pose
        .at
        .distance((lo + hi) / 2.0)
        .max((hi - lo).length() * 0.15);
    let near = others(views, n, middle);
    if near.len() < 2 {
        return (vec![0.0; count], near);
    }
    let ahead = view.pose.ahead();
    let mut far = 0.0f64;
    let mut close = f64::INFINITY;
    for c in 0..8 {
        let p = DVec3::new(
            if c & 1 == 0 { lo.x } else { hi.x },
            if c & 2 == 0 { lo.y } else { hi.y },
            if c & 4 == 0 { lo.z } else { hi.z },
        );
        far = far.max((p - view.pose.at).dot(ahead));
        close = close.min((p - view.pose.at).dot(ahead));
    }
    let close = close.max(far / 40.0).max(0.15);
    if far <= close {
        return (vec![0.0; count], near);
    }
    let ways: Vec<Option<DVec3>> = (0..count)
        .map(|k| {
            let px = DVec2::new((k % w) as f64 + 0.5, (k / w) as f64 + 0.5);
            grey.lens.ray(px).map(|r| view.pose.turn * r)
        })
        .collect();
    let (mut row, mut sum, mut square) = (Vec::new(), Vec::new(), Vec::new());
    blur(&grey.light, [w, h], &mut sum, &mut row);
    let squares: Vec<f32> = grey.light.iter().map(|v| v * v).collect();
    blur(&squares, [w, h], &mut square, &mut row);
    let patch = ((2 * PATCH + 1) * (2 * PATCH + 1)) as f32;
    let vary: Vec<f32> = (0..count)
        .map(|k| square[k] - sum[k] * sum[k] / patch)
        .collect();

    // Squarely ahead, and level: ground is hardly ever square to a camera.
    let level = {
        let span = hi.y - lo.y;
        (0..DEPTHS).map(move |k| lo.y + span * (k as f64 + 0.5) / DEPTHS as f64)
    };
    let square_on = (0..DEPTHS).map(|k| {
        let t = k as f64 / (DEPTHS - 1) as f64;
        1.0 / ((1.0 - t) / close + t / far)
    });
    let planes = square_on
        .map(|z| (z, false))
        .chain(level.map(|y| (y, true)));
    let mut best = vec![(-1.0f32, 0.0f32, 0u16); count];
    let mut second = vec![(-1.0f32, 0.0f32); count];
    // Along a ray, where a straight lens sees a spot goes by one division, so
    // the turning is done once and not for every depth.
    let turned: Vec<(Vec<Vec3>, Vec3)> = near
        .iter()
        .map(|o| {
            let to = &views[*o].pose;
            let back = to.turn.inverse();
            let ways = ways
                .iter()
                .map(|w| (back * w.unwrap_or_default()).as_vec3());
            (ways.collect(), to.within(view.pose.at).as_vec3())
        })
        .collect();
    let mut last: Vec<Vec<f32>> = Vec::new();
    let mut deeps: Vec<Vec<f32>> = Vec::new();
    let (mut other, mut mixed) = (vec![0.0f32; count], vec![0.0f32; count]);
    let (mut a, mut b, mut c) = (Vec::new(), Vec::new(), Vec::new());
    for (n, (at, flat)) in planes.enumerate() {
        let deep: Vec<f32> = ways
            .iter()
            .map(|way| {
                let Some(way) = way else { return 0.0 };
                if !flat {
                    return at as f32;
                }
                let z = (at - view.pose.at.y) / way.y;
                if z > close && z < far { z as f32 } else { 0.0 }
            })
            .collect();
        let mut top = vec![[-1.0f32; 2]; count];
        for (o, (turned, from)) in near.iter().zip(&turned) {
            let look = &greys[*o];
            let straight = look.lens.bend == [0.0; 5];
            let [focal, centre] =
                [look.lens.focal, look.lens.centre].map(|v| DVec2::from(v).as_vec2());
            for k in 0..count {
                let spot = *from + turned[k] * deep[k];
                let seen = if deep[k] <= 0.0 {
                    None
                } else if !straight {
                    look.lens.see(spot.as_dvec3()).map(|p| p.as_vec2())
                } else if spot.z > 1e-4 {
                    Some(spot.truncate() / spot.z * focal + centre)
                } else {
                    None
                };
                let value = seen.and_then(|px| look.near(px));
                // Far from anything a photo holds, so the patch doesn't match.
                other[k] = value.unwrap_or(-4000.0);
            }
            blur(&other, [w, h], &mut a, &mut row);
            for k in 0..count {
                mixed[k] = other[k] * other[k];
            }
            blur(&mixed, [w, h], &mut b, &mut row);
            for k in 0..count {
                mixed[k] = other[k] * grey.light[k];
            }
            blur(&mixed, [w, h], &mut c, &mut row);
            for k in 0..count {
                let own = b[k] - a[k] * a[k] / patch;
                let both = c[k] - a[k] * sum[k] / patch;
                if own < patch * 2.0 || vary[k] < patch * 2.0 || a[k] < 0.0 {
                    continue;
                }
                let score = both / (own * vary[k]).sqrt();
                let t = &mut top[k];
                if score > t[0] {
                    *t = [score, t[0]];
                } else if score > t[1] {
                    t[1] = score;
                }
            }
        }
        // Two that see it have to agree. The rest may have something in the way.
        let mut said = vec![-1.0f32; count];
        for k in 0..count {
            let score = (top[k][0] + top[k][1]) / 2.0;
            said[k] = score;
            if score <= second[k].0 {
                continue;
            }
            let z = deep[k];
            if score > best[k].0 {
                if (best[k].1 - z).abs() > z * 0.06 {
                    second[k] = (best[k].0, best[k].1);
                }
                best[k] = (score, z, n as u16);
            } else if (best[k].1 - z).abs() > z * 0.06 {
                second[k] = (score, z);
            }
        }
        last.push(said);
        deeps.push(deep);
    }
    let out = (0..count)
        .map(|k| {
            let (score, z, n) = best[k];
            if score < 0.6 || second[k].0 > score - 0.015 {
                return 0.0;
            }
            // Between two planes, where the match would be best.
            let n = usize::from(n);
            let (start, end) = if n < DEPTHS {
                (0, DEPTHS)
            } else {
                (DEPTHS, 2 * DEPTHS)
            };
            if n == start || n + 1 >= end || n + 1 >= last.len() {
                return z;
            }
            let (p, q) = (last[n - 1][k], last[n + 1][k]);
            let (dp, dq) = (deeps[n - 1][k], deeps[n + 1][k]);
            let bend = p - 2.0 * score + q;
            if bend >= -1e-6 || dp <= 0.0 || dq <= 0.0 || p < 0.0 || q < 0.0 {
                return z;
            }
            let t = (0.5 * (p - q) / bend).clamp(-0.5, 0.5);
            if t < 0.0 {
                z + (dp - z) * -t
            } else {
                z + (dq - z) * t
            }
        })
        .collect();
    (out, near)
}

/// Drops pixels that hardly any beside them agree with.
fn lonely(deep: &mut [f32], [w, h]: [usize; 2]) {
    let old = deep.to_vec();
    for y in 0..h {
        for x in 0..w {
            let z = old[y * w + x];
            if z <= 0.0 {
                continue;
            }
            let mut like = 0;
            for j in y.saturating_sub(2)..(y + 3).min(h) {
                for i in x.saturating_sub(2)..(x + 3).min(w) {
                    like += usize::from((old[j * w + i] - z).abs() < z * 0.04);
                }
            }
            if like < 8 {
                deep[y * w + x] = 0.0;
            }
        }
    }
}

/// How far a set of depths is from another at the same pixels, as a share of
/// how deep they are. For checking against a depth map that was kept out.
pub fn astray(made: &View, truth: &View) -> Vec<f32> {
    let (Some(depth), Some(right)) = (&made.depth, &truth.depth) else {
        return vec![];
    };
    let mut out = Vec::new();
    for y in 0..depth.size[1] {
        for x in 0..depth.size[0] {
            let z = depth.at(x, y);
            let px = DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
            let spot = made.deep.ray(px).and_then(|r| truth.deep.see(r));
            if z > 0.0
                && let Some((want, jump)) = spot.and_then(|p| right.around(p))
                && jump < want * 0.1
            {
                out.push((z - want).abs() / want);
            }
        }
    }
    out.sort_by(f32::total_cmp);
    out
}

/// The middle of what a view saw, for whoever has to pick a part.
pub fn guess(views: &[View]) -> Option<Region> {
    // Where most lines of sight come near each other.
    let used: Vec<&View> = views.iter().filter(|v| !v.held).collect();
    if used.len() < 2 {
        return None;
    }
    let mut m = glam::DMat3::ZERO;
    let mut b = DVec3::ZERO;
    for v in &used {
        let d = v.pose.ahead();
        let part = glam::DMat3::IDENTITY - glam::DMat3::from_cols(d * d.x, d * d.y, d * d.z);
        m += part;
        b += part * v.pose.at;
    }
    if m.determinant().abs() < 1e-6 {
        return None;
    }
    let to = m.inverse() * b;
    let far = used
        .iter()
        .map(|v| v.pose.at.distance(to))
        .fold(0.0, f64::max);
    let half = Vec3::splat(far as f32).as_dvec3() * DVec3::new(1.1, 0.8, 1.1);
    Some(Region {
        lo: (to - half).to_array(),
        hi: (to + half).to_array(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    #[test]
    fn photos_alone_say_how_far_rough_rock_is_and_nothing_of_a_plain_wall() {
        let place = fixture::outcrop();
        let lens = Lens::flat("l", [240, 180], 165.0);
        // Half of the near round.
        let mut poses = fixture::outcrop_poses(80);
        poses.truncate(20);
        let truth: Vec<View> = each(poses.into_iter().enumerate().collect(), |(n, pose)| {
            place.view(&n.to_string(), pose, &lens, 2, 16.0)
        });
        let mut views = truth.clone();
        for v in &mut views {
            v.depth = None;
        }
        let region = Region {
            lo: [-7.5, -2.0, -7.5],
            hi: [7.5, 5.0, 7.5],
        };
        assert!(
            deepen(&mut views, None, &|_, _| {})
                .unwrap_err()
                .contains("box round it")
        );
        let start = std::time::Instant::now();
        let made = deepen(&mut views, Some(region), &|_, _| {}).unwrap();
        println!("{made} in {:?}", start.elapsed());
        let mut offs = Vec::new();
        let mut covered = Vec::new();
        for (v, t) in views.iter().zip(&truth) {
            let off = astray(v, t);
            covered.push(off.len() as f32 / (240.0 * 180.0));
            offs.extend(off);
        }
        offs.sort_by(f32::total_cmp);
        let at = |q: f32| offs[(offs.len() as f32 * q) as usize];
        println!("{:?} covers {covered:.2?}", [0.5, 0.9, 0.95, 0.99].map(at));
        assert!(
            at(0.5) < 0.015 && at(0.95) < 0.045,
            "{} {}",
            at(0.5),
            at(0.95)
        );
        assert!(covered.iter().all(|c| *c > 0.1));

        // Ground made of nothing but that.
        let mut capture = crate::spec::Capture {
            cell: 0.12,
            land: true,
            region: Some(region),
            ..Default::default()
        };
        capture.leave.basis = crate::spec::Basis::Synthetic;
        let ready = crate::work::Ready {
            calibration: crate::calibrate::calibrate(&capture),
            views,
            loose: vec![],
            off: 0.0,
        };
        let worked = crate::work::work(&capture, &ready, &|_, _| {}).unwrap();
        let land = worked.land.unwrap();
        let mut offs: Vec<f32> = (0..land.size[0] * land.size[1])
            .filter(|n| land.known[*n])
            .map(|n| {
                let p = land.spot(n % land.size[0], n / land.size[0]);
                (p.y - fixture::meadow(p.x.into(), p.z.into()) as f32).abs()
            })
            .collect();
        offs.sort_by(f32::total_cmp);
        let at = |q: f32| offs[(offs.len() as f32 * q) as usize];
        println!(
            "ground {:?} known {:.2}",
            [0.5, 0.9, 0.97].map(at),
            land.share()
        );
        assert!(at(0.5) < 0.03 && at(0.97) < 0.1 && land.share() > 0.35);

        // The same with nothing on the walls to go by.
        let mut blank = truth;
        for v in &mut blank {
            v.depth = None;
            let mut photo = (**v.photo.as_ref().unwrap()).clone();
            photo.rgb.fill([180, 180, 176]);
            v.photo = Some(Arc::new(photo));
        }
        assert_eq!(deepen(&mut blank, Some(region), &|_, _| {}), Ok(0));
    }
}
