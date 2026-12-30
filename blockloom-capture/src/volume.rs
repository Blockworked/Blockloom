//! Depth from many shots, put together cell by cell: how far each corner is
//! from the nearest thing seen, and nothing at all where nobody looked.

use crate::view::{View, each};
use glam::{DVec3, Vec3};

/// The most corners a volume has.
pub const MAX_CORNERS: usize = 80_000_000;

/// How many cells around a surface its depth is mixed over.
pub const BAND: f32 = 3.0;

#[derive(Debug, Clone, Default)]
pub struct Volume {
    pub lo: DVec3,
    pub cell: f64,
    /// Corners along each side.
    pub size: [usize; 3],
    /// How far each corner is in front of what was seen, in bands from -1 to
    /// 1. In front is empty.
    pub far: Vec<f32>,
    /// How much that rests on. 0 is nobody saw it.
    pub weight: Vec<f32>,
}

impl Volume {
    /// Room for a box, a whole number of cells.
    pub fn new(lo: DVec3, hi: DVec3, cell: f64) -> Result<Self, String> {
        let size = [0, 1, 2].map(|a| ((hi[a] - lo[a]) / cell).ceil().max(1.0) as usize + 1);
        let corners = size.iter().try_fold(1usize, |n, s| n.checked_mul(*s));
        if corners.is_none_or(|n| n > MAX_CORNERS) {
            let [x, y, z] = [0, 1, 2].map(|a| hi[a] - lo[a]);
            return Err(format!(
                "{x:.0} by {y:.0} by {z:.0} m in cells of {:.0} mm is too much at once: work on less of it, or with less detail",
                cell * 1000.0
            ));
        }
        let corners = corners.unwrap_or(0);
        Ok(Self {
            lo,
            cell,
            size,
            far: vec![0.0; corners],
            weight: vec![0.0; corners],
        })
    }

    pub fn at(&self, [i, j, k]: [usize; 3]) -> usize {
        (k * self.size[1] + j) * self.size[0] + i
    }

    pub fn spot(&self, [i, j, k]: [usize; 3]) -> DVec3 {
        self.lo + DVec3::new(i as f64, j as f64, k as f64) * self.cell
    }

    pub fn band(&self) -> f64 {
        f64::from(BAND) * self.cell
    }

    /// Takes in what every shot's depth map says, all at once.
    pub fn see(&mut self, views: &[&View]) {
        let band = self.band();
        let (size, lo, cell) = (self.size, self.lo, self.cell);
        let layer = size[0] * size[1];
        let far = self.far.chunks_mut(layer);
        let layers: Vec<_> = far.zip(self.weight.chunks_mut(layer)).enumerate().collect();
        each(layers, |(k, (far, weight))| {
            for view in views {
                let Some(depth) = &view.depth else { continue };
                let step = view.step();
                for j in 0..size[1] {
                    for i in 0..size[0] {
                        let p = lo + DVec3::new(i as f64, j as f64, k as f64) * cell;
                        let p = view.pose.within(p);
                        let Some(px) = view.deep.see(p) else { continue };
                        let Some((seen, jump)) = depth.around(px) else {
                            continue;
                        };
                        let (deep, seen) = (view.deep.deep(p), f64::from(seen));
                        // An edge between near and far belongs to neither.
                        if f64::from(jump) > band + 4.0 * seen * step {
                            continue;
                        }
                        let gap = seen - deep;
                        if gap < -band {
                            continue;
                        }
                        // Near ones know far better than ones far off.
                        let doubt = view.doubt(seen) / cell;
                        if doubt > 2.5 {
                            continue;
                        }
                        let sure = 1.0 / (doubt * doubt + 0.01);
                        // Empty air says little about where a wall is.
                        let sure = if gap > band { sure * 0.25 } else { sure } as f32;
                        let n = j * size[0] + i;
                        let gap = (gap / band).min(1.0) as f32;
                        far[n] = (far[n] * weight[n] + gap * sure) / (weight[n] + sure);
                        weight[n] += sure;
                    }
                }
            }
        });
    }

    /// Takes in loose points that know which way they face.
    pub fn touch(&mut self, spots: &[([f32; 3], [f32; 3])], off: f64) {
        let (band, reach) = (self.band() as f32, BAND.ceil() as i64);
        let (lo, cell) = (self.lo.as_vec3(), self.cell as f32);
        let doubt = off / self.cell;
        let sure = (1.0 / (doubt * doubt + 0.01)) as f32;
        for (p, n) in spots {
            let (p, n) = (Vec3::from(*p), Vec3::from(*n));
            let base = ((p - lo) / cell).round();
            for dk in -reach..=reach {
                for dj in -reach..=reach {
                    for di in -reach..=reach {
                        let at = [base.x as i64 + di, base.y as i64 + dj, base.z as i64 + dk];
                        if !(0..3).all(|a| at[a] >= 0 && (at[a] as usize) < self.size[a]) {
                            continue;
                        }
                        let at = at.map(|v| v as usize);
                        let to = self.spot(at).as_vec3() - p;
                        let gap = to.dot(n);
                        let aside = (to - n * gap).length();
                        if gap.abs() > band || aside > cell * 1.6 {
                            continue;
                        }
                        let w = sure * (1.0 - aside / (cell * 1.7));
                        let n = self.at(at);
                        self.far[n] =
                            (self.far[n] * self.weight[n] + gap / band * w) / (self.weight[n] + w);
                        self.weight[n] += w;
                    }
                }
            }
        }
    }
}

/// The box that holds most of what was seen, with a little air around it.
/// The farthest few in a hundred are as likely to be wrong as right.
pub fn bounds(views: &[&View], loose: &[([f32; 3], [f32; 3])]) -> Option<(DVec3, DVec3)> {
    let mut axes: [Vec<f32>; 3] = Default::default();
    let mut take = |p: DVec3| {
        for a in 0..3 {
            axes[a].push(p[a] as f32);
        }
    };
    for view in views {
        let Some(depth) = &view.depth else { continue };
        let [w, h] = depth.size;
        for y in (0..h).step_by(5) {
            for x in (0..w).step_by(5) {
                if let Some(p) = view.spot(x, y) {
                    take(p);
                }
            }
        }
        take(view.pose.at);
    }
    for (p, _) in loose.iter().step_by((loose.len() / 100_000).max(1)) {
        take(Vec3::from(*p).as_dvec3());
    }
    if axes[0].len() < 10 {
        return None;
    }
    let mut lo = DVec3::ZERO;
    let mut hi = DVec3::ZERO;
    for a in 0..3 {
        axes[a].sort_by(f32::total_cmp);
        let last = axes[a].len() - 1;
        let cut = last / 200;
        lo[a] = f64::from(axes[a][cut]);
        hi[a] = f64::from(axes[a][last - cut]);
    }
    let air = 0.15 + (hi - lo).max_element() * 0.01;
    Some((lo - air, hi + air))
}
