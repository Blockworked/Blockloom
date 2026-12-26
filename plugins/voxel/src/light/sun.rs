//! Rays from cell centers share an ordered grid traversal for a single sun direction.
use super::{Block, Grid, LightField, LightRules};
use std::collections::BTreeMap;

#[cfg(test)]
#[derive(Default)]
pub(crate) struct Trial {
    pub reference: bool,
    pub candidates: usize,
    pub bytes: usize,
    pub rays: usize,
    pub reads: usize,
    pub builds: usize,
}

/// How far a sun ray looks for tinting blocks, in cells.
pub const SUN_REACH: f32 = 64.0;

/// Presentation tint blends filtered sunlight with the cell's other light.
/// Light levels and gameplay never read it.
#[derive(Debug)]
pub struct SunTint {
    lo: [i32; 3],
    dims: [i32; 3],
    index: Vec<u8>,
    /// Color multipliers by index; 0 is white.
    pub tints: Vec<[f32; 3]>,
}

impl SunTint {
    /// Tints for a region and a one-cell halo, where its faces sample.
    /// `sun` points from the sun toward the ground.
    #[allow(clippy::too_many_arguments)]
    pub fn compute(
        grid: &Grid,
        rules: &LightRules,
        filters: &BTreeMap<Block, [f32; 3]>,
        field: &LightField,
        daylight: f32,
        sun: [f32; 3],
        base: [i32; 3],
        extent: [i32; 3],
        #[cfg(test)] trial: &mut Trial,
    ) -> Self {
        let lo = base.map(|b| b - 1);
        let dims = extent.map(|e| e + 2);
        let mut tint = SunTint {
            lo,
            dims,
            index: vec![0; (dims[0] * dims[1] * dims[2]) as usize],
            tints: vec![[1.0; 3]],
        };
        let len = sun.iter().map(|c| c * c).sum::<f32>().sqrt();
        if filters.is_empty() || daylight <= 0.0 || !len.is_finite() || len <= 1e-6 || sun[1] >= 0.0
        {
            return tint;
        }
        let toward = sun.map(|c| -c / len);
        let mut path = Vec::new();
        #[cfg(test)]
        {
            trial.candidates += tint.index.len();
        }
        let mut known: BTreeMap<[u8; 3], u8> = BTreeMap::new();
        for z in 0..dims[2] {
            for y in 0..dims[1] {
                for x in 0..dims[0] {
                    let cell = [lo[0] + x, lo[1] + y, lo[2] + z];
                    if !rules.is_clear(grid.get(cell)) {
                        continue;
                    }
                    // Only cells beside a block show on a face.
                    let beside = [
                        [1, 0, 0],
                        [-1, 0, 0],
                        [0, 1, 0],
                        [0, -1, 0],
                        [0, 0, 1],
                        [0, 0, -1],
                    ]
                    .iter()
                    .any(|d| {
                        !rules.is_clear(grid.get([cell[0] + d[0], cell[1] + d[1], cell[2] + d[2]]))
                    });
                    if !beside {
                        continue;
                    }
                    let (sky, block) = field.parts(cell, daylight);
                    if sky <= 0.0 {
                        continue;
                    }
                    let filter = trace(
                        grid,
                        rules,
                        filters,
                        cell,
                        toward,
                        &mut path,
                        #[cfg(test)]
                        trial,
                    );
                    let Some(filter) = filter else {
                        continue;
                    };
                    let w = sky / (sky + f32::from(block));
                    let m = filter.map(|f| 1.0 - w + w * f);
                    let key = m.map(|c| (c.clamp(0.0, 1.0) * 31.0).round() as u8);
                    if key == [31; 3] {
                        continue;
                    }
                    // Past 255 tints the rest draw untinted.
                    let at = match known.get(&key) {
                        Some(&at) => at,
                        None if tint.tints.len() < 256 => {
                            let at = tint.tints.len() as u8;
                            tint.tints.push(key.map(|k| f32::from(k) / 31.0));
                            known.insert(key, at);
                            at
                        }
                        None => continue,
                    };
                    let i = ((z * dims[1] + y) * dims[0] + x) as usize;
                    tint.index[i] = at;
                }
            }
        }
        tint
    }

    /// The tint index of the cell a face looks into; 0 outside.
    pub fn at(&self, cell: [i32; 3]) -> u8 {
        let at = [0, 1, 2].map(|a| cell[a] - self.lo[a]);
        if (0..3).any(|a| at[a] < 0 || at[a] >= self.dims[a]) {
            return 0;
        }
        self.index[((at[2] * self.dims[1] + at[1]) * self.dims[0] + at[0]) as usize]
    }
}

fn offsets(dir: [f32; 3], path: &mut Vec<[i32; 3]>) {
    let step = dir.map(|d| if d > 0.0 { 1 } else { -1 });
    let delta = dir.map(|d| {
        if d == 0.0 {
            f32::INFINITY
        } else {
            1. / d.abs()
        }
    });
    let mut next = delta.map(|d| d * 0.5);
    let mut at = [0; 3];
    // A unit ray visits at most sqrt(3) * reach plus three crossings.
    path.reserve((SUN_REACH * 3f32.sqrt()).ceil() as usize + 3);
    loop {
        let a = (0..3).min_by(|&i, &j| next[i].total_cmp(&next[j])).unwrap();
        if next[a] > SUN_REACH {
            break;
        }
        at[a] += step[a];
        next[a] += delta[a];
        path.push(at);
    }
}

fn trace(
    grid: &Grid,
    rules: &LightRules,
    filters: &BTreeMap<Block, [f32; 3]>,
    cell: [i32; 3],
    toward: [f32; 3],
    path: &mut Vec<[i32; 3]>,
    #[cfg(test)] trial: &mut Trial,
) -> Option<[f32; 3]> {
    #[cfg(test)]
    {
        trial.rays += 1;
        if trial.reference {
            return tests::march(grid, rules, filters, cell, toward, |_| trial.reads += 1);
        }
    }
    if path.is_empty() {
        offsets(toward, path);
        #[cfg(test)]
        {
            trial.builds += 1;
            trial.bytes = trial
                .bytes
                .max(path.capacity() * std::mem::size_of::<[i32; 3]>());
        }
    }
    let mut product = None::<[f32; 3]>;
    for offset in path.iter() {
        #[cfg(test)]
        {
            trial.reads += 1;
        }
        let id = grid.get([0, 1, 2].map(|a| cell[a] + offset[a]));
        if let Some(filter) = filters.get(&id) {
            let p = product.unwrap_or([1.; 3]);
            product = Some([0, 1, 2].map(|c| p[c] * filter[c]));
        } else if !rules.is_clear(id) {
            break;
        }
    }
    product
}

#[cfg(test)]
mod tests;
