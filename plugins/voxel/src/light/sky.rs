//! Direct sky is a suffix of each column. Light exits it across horizontal edges.
use super::{LightField, MAX};
use std::collections::VecDeque;

pub(super) struct Columns {
    bottom: Vec<i32>,
    width: i32,
}

impl Columns {
    pub fn new([w, h, d]: [i32; 3]) -> Self {
        Self {
            bottom: vec![h; (w * d) as usize],
            width: w,
        }
    }

    pub fn set(&mut self, x: i32, z: i32, bottom: i32) {
        self.bottom[(z * self.width + x) as usize] = bottom;
    }

    pub fn seed(&self, field: &mut LightField, solid: &[bool], queue: &mut VecDeque<usize>) {
        let [width, height, depth] = field.dims;
        let mut edge = |a: usize, b: usize| {
            let (lo, hi) = (self.bottom[a], self.bottom[b]);
            if lo == hi {
                return;
            }
            let (column, range) = if lo < hi { (b, lo..hi) } else { (a, hi..lo) };
            let base =
                (column / width as usize) * (width * height) as usize + column % width as usize;
            for y in range {
                let i = base + (y * width) as usize;
                if !solid[i] && field.sky[i] == 0 {
                    field.sky[i] = MAX - 1;
                    queue.push_back(i);
                }
            }
        };
        for z in 0..depth {
            for x in 0..width {
                let here = (z * width + x) as usize;
                if x + 1 < width {
                    edge(here, here + 1);
                }
                if z + 1 < depth {
                    edge(here, here + width as usize);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_two_cell_cube_and_above_roof_combination_matches_all_direct_seeds() {
        for occupied in 0..256 {
            let solid: Vec<_> = (0..8).map(|i| occupied & (1 << i) != 0).collect();
            for roof in 0..16 {
                let mut field = LightField {
                    lo: [0; 3],
                    dims: [2; 3],
                    sky: vec![0; 8],
                    block: vec![0; 8],
                };
                let mut columns = Columns::new(field.dims);
                let mut direct = VecDeque::new();
                for z in 0..2 {
                    for x in 0..2 {
                        if roof & (1 << (z * 2 + x)) != 0 {
                            continue;
                        }
                        for y in (0..2).rev() {
                            let i = field.index([x, y, z]);
                            if solid[i] {
                                break;
                            }
                            columns.set(x, z, y);
                            field.sky[i] = MAX;
                            direct.push_back(i);
                        }
                    }
                }
                let mut reference = LightField {
                    sky: field.sky.clone(),
                    block: vec![0; 8],
                    lo: [0; 3],
                    dims: field.dims,
                };
                reference.spread(&solid, direct, true);
                let mut seeds = VecDeque::new();
                columns.seed(&mut field, &solid, &mut seeds);
                field.spread(&solid, seeds, true);
                assert_eq!(field.sky, reference.sky, "mask {occupied}, roof {roof}");
            }
        }
    }
}
