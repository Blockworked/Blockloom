//! Mesh only occupied intervals. Each tile closes its outer sides so two
//! different sampling strides can meet without leaving holes underneath.
use super::*;
use worldgen::sky::{self, Column, Run};

impl Source {
    pub(super) fn sky_mesh(
        &self,
        x: i32,
        z: i32,
        level: i32,
        sides: Sides,
        edits: &Edits,
        parts: &mut Vec<Piece>,
    ) {
        let changed = edits.iter().any(|(p, _)| p[1] >= 512);
        if !changed && !sky::intersects(self.seed, x, z, WIDTH) {
            return;
        }
        let stride = if changed { 1 } else { level.clamp(1, 8) };
        let n = WIDTH / stride;
        let pitch = (n + 2) as usize;
        let mut grid = Vec::with_capacity(pitch * pitch);
        for dz in -1..=n {
            for dx in -1..=n {
                grid.push(if (0..n).contains(&dx) && (0..n).contains(&dz) {
                    sky::column(self.seed, x + dx * stride, z + dz * stride)
                } else {
                    Column::default()
                });
            }
        }
        for &([px, y, pz], id) in edits {
            if (512..self.size[1]).contains(&y)
                && (x..x + WIDTH).contains(&px)
                && (z..z + WIDTH).contains(&pz)
            {
                grid[(pz - z + 1) as usize * pitch + (px - x + 1) as usize].edit(y, id);
            }
        }
        let mut layers = BTreeMap::<i32, Surface>::new();
        for dz in 0..n {
            for dx in 0..n {
                let idx = (dz + 1) as usize * pitch + (dx + 1) as usize;
                let col = &grid[idx];
                let side = [
                    (0, idx - 1),
                    (1, idx + 1),
                    (4, idx - pitch),
                    (5, idx + pitch),
                ];
                for &Run { lo, hi, id } in &col.0 {
                    let leaf = id == 6;
                    let wet = (28..=32).contains(&id);
                    let visible = |other| other == 0 || other == 6 && (!leaf || level == 0);
                    let style = if leaf {
                        match sky::name(self.seed, x + dx * stride, z + dz * stride) {
                            "Sun garden" => 33,
                            "Rime shelf" => 37,
                            "Hanging forest" => 36,
                            _ => 38,
                        }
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
                        for r in &grid[j].0 {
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
            mesh.finish(base, None, 3, false, parts);
        }
    }
}
