//! What a worldgen graph puts above Highlands land. Only occupied intervals
//! are meshed. Each tile closes its outer sides so two different sampling
//! strides can meet without leaving holes underneath.
use super::*;
use crate::graphgen::runs::{Run, Runs};
use crate::palette::LEAVES;

/// Blocks across the squares a graph fills on its own.
const CELL: i32 = 32;

impl Source {
    pub(super) async fn sky_mesh(
        &self,
        x: i32,
        z: i32,
        level: i32,
        sides: Sides,
        edits: &Edits,
        parts: &mut Vec<Batch>,
    ) {
        let span = [worldgen::LAND, self.size[1] - 1];
        let changed = edits.iter().any(|(p, _)| p[1] >= span[0]);
        let empty = self.above.as_ref().is_none_or(|graph| {
            let [lo, hi] = span.map(f64::from);
            graph.proven_air([x, z], [x + WIDTH - 1, z + WIDTH - 1], lo, hi)
        });
        if empty && !changed {
            return;
        }
        let stride = if changed { 1 } else { level.clamp(1, 8) };
        let n = WIDTH / stride;
        let pitch = (n + 2) as usize;
        let mut grid = vec![Runs::default(); pitch * pitch];
        if let Some(graph) = self.above.as_ref().filter(|_| !empty) {
            let across = CELL / stride;
            for cell in 0..(n / across).pow(2) {
                pause().await;
                let [cx, cz] = [cell % (n / across), cell / (n / across)].map(|c| c * across);
                let from = [x + cx * stride, z + cz * stride];
                let made = graph.columns(self.seed, from, across, stride, span);
                for (i, runs) in made.into_iter().enumerate() {
                    let (row, col) = (
                        cz as usize + i / across as usize,
                        cx as usize + i % across as usize,
                    );
                    grid[(row + 1) * pitch + col + 1] = runs;
                }
            }
        }
        for &([px, y, pz], id) in edits {
            if (span[0]..=span[1]).contains(&y)
                && (x..x + WIDTH).contains(&px)
                && (z..z + WIDTH).contains(&pz)
            {
                grid[(pz - z + 1) as usize * pitch + (px - x + 1) as usize].edit(y, id);
            }
        }
        let mut layers = BTreeMap::<i32, Surface>::new();
        for dz in 0..n {
            pause().await;
            for dx in 0..n {
                let idx = (dz + 1) as usize * pitch + (dx + 1) as usize;
                let col = &grid[idx];
                let side = [
                    (0, idx - 1),
                    (1, idx + 1),
                    (4, idx - pitch),
                    (5, idx + pitch),
                ];
                for &Run { lo, hi, id } in &col.runs {
                    let leaf = id == LEAVES;
                    let wet = (28..=32).contains(&id);
                    let visible = |other| other == 0 || other == LEAVES && (!leaf || level == 0);
                    let style = if leaf && col.foliage != 0 {
                        col.foliage
                    } else {
                        id
                    };
                    let mut emit = |face, mut start: i32, end: i32, shade| {
                        while start <= end {
                            let base = start / 128 * 128;
                            let stop = end.min(base + 127);
                            layers.entry(base).or_default().face(
                                [dx * stride, start - base, dz * stride],
                                [(dx + 1) * stride, stop + 1 - base, (dz + 1) * stride],
                                face,
                                style,
                                shade,
                            );
                            start = stop + 1;
                        }
                    };
                    if visible(col.sample(hi + 1)) {
                        let ao = side
                            .iter()
                            .filter(|(_, j)| grid[*j].sample(hi + 1) != 0)
                            .count()
                            .min(2) as u32;
                        emit(3, hi, hi, if wet { (hi - lo).min(2) as u32 } else { ao });
                    }
                    if visible(col.sample(lo - 1)) {
                        emit(2, lo, lo, if wet { 3 } else { 2 });
                    }
                    for (face, j) in side {
                        if sides >> face & 1 == 0 {
                            continue;
                        }
                        let mut start = lo;
                        let shade = if lo + 8 < hi { 1 } else { 0 };
                        for r in &grid[j].runs {
                            if r.hi < start || visible(r.id) {
                                continue;
                            }
                            if r.lo > hi {
                                break;
                            }
                            emit(face, start, r.lo - 1, shade);
                            start = r.hi + 1;
                            if start > hi {
                                break;
                            }
                        }
                        emit(face, start, hi, shade);
                    }
                }
            }
        }
        for (base, mesh) in layers {
            pause().await;
            mesh.finish(base, None, 3, false, parts);
        }
    }
}
