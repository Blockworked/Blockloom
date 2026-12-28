//! Where water ends, answered once: the mesher draws a fluid's surface at
//! this height, a ray asked for water stops there, and a box reports how
//! much of it sits below it. Levels set the height: a source fills
//! `(spread + 1) / (spread + 2)` of its cell, each flowing level one step
//! less, and a cell with the same fluid above it fills all of it.

use crate::grid::{Block, Grid, Mask};
use crate::subcell::N;
use std::collections::BTreeMap;

/// Each fluid state's type, level and that type's last level.
#[derive(Debug, Default, Clone)]
pub struct Levels {
    of: BTreeMap<Block, (Block, u8, u8)>,
}

/// The fluid in one cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Water {
    /// The fluid's type, shared by all its levels.
    pub family: Block,
    pub level: u8,
    /// How high it stands in its cell, 0 to 1.
    pub height: f32,
}

impl Levels {
    pub fn new(registry: &crate::registry::Registry) -> Levels {
        let of = registry
            .defs()
            .filter_map(|def| {
                let fluid = def.fluid.as_ref()?;
                let level = def
                    .state
                    .iter()
                    .find(|(p, _)| p == "level")
                    .and_then(|(_, v)| v.parse::<u8>().ok())?;
                let family = registry.type_of(def.id).map_or(def.id, |t| t.base);
                Some((def.id, (family, level, fluid.spread)))
            })
            .collect();
        Levels { of }
    }

    pub fn is_empty(&self) -> bool {
        self.of.is_empty()
    }

    /// A fluid state's type: the block its pools are kept as.
    pub fn family(&self, block: Block) -> Option<Block> {
        self.of.get(&block).map(|&(family, _, _)| family)
    }

    /// Whether a block is one of the fluids' states.
    pub(crate) fn source(&self, block: Block) -> bool {
        self.of.get(&block).is_some_and(|&(_, level, _)| level == 0)
    }

    pub fn is_fluid(&self, block: Block) -> bool {
        self.of.contains_key(&block)
    }

    /// The fluid in `cell`, if any.
    pub fn at(&self, grid: &Grid, cell: [i32; 3]) -> Option<Water> {
        let &(family, level, last) = self.of.get(&grid.get(cell))?;
        let above = [cell[0], cell[1] + 1, cell[2]];
        let filled = self
            .of
            .get(&grid.get(above))
            .is_some_and(|&(f, _, _)| f == family);
        let height = if filled {
            1.0
        } else {
            f32::from(last.saturating_sub(level) + 1) / f32::from(last + 2)
        };
        Some(Water {
            family,
            level,
            height,
        })
    }

    /// The water at a point in cell units, if the point is under its
    /// surface: a fluid cell's, or the water held in a carved cell's pocket,
    /// whose surface is the top of the water in that column.
    pub fn under(&self, grid: &Grid, point: [f32; 3]) -> Option<Water> {
        let cell = point.map(|p| p.floor() as i32);
        if let Some(pool) = grid.contents(cell).and_then(|c| c.water) {
            let n = N as f32;
            let [x, y, z] =
                [0, 1, 2].map(|a| (((point[a] - cell[a] as f32) * n) as usize).min(N - 1));
            if !pool.wet.get(x, y, z) {
                return None;
            }
            let top = (y..N).take_while(|&up| pool.wet.get(x, up, z)).last()?;
            return Some(Water {
                family: pool.family,
                level: 0,
                height: (top + 1) as f32 / n,
            });
        }
        self.at(grid, cell)
            .filter(|water| point[1] - cell[1] as f32 <= water.height)
    }

    /// How much of the box from `lo` to `hi` (cell units) is under water,
    /// 0 to 1, and the highest surface it reaches. Boxes over 4096 cells
    /// are refused.
    pub fn submerged(
        &self,
        grid: &Grid,
        lo: [f32; 3],
        hi: [f32; 3],
    ) -> Result<(f32, Option<f32>), String> {
        if (0..3).any(|a| !(lo[a].is_finite() && hi[a].is_finite()) || hi[a] <= lo[a]) {
            return Err("the box needs a positive size".into());
        }
        let first = lo.map(|v| v.floor() as i32);
        let last = hi.map(|v| (v.ceil() as i32).saturating_sub(1));
        let cells = (0..3).fold(1i64, |n, a| {
            n.saturating_mul(i64::from(last[a]) - i64::from(first[a]) + 1)
        });
        if cells > 4096 {
            return Err("the box covers more than 4096 cells".into());
        }
        let mut wet = 0.0f32;
        let mut surface: Option<f32> = None;
        for z in first[2]..=last[2] {
            for y in first[1]..=last[1] {
                for x in first[0]..=last[0] {
                    let cell = [x, y, z];
                    if let Some(pool) = grid.contents(cell).and_then(|c| c.water) {
                        let (held, top) = pocket_overlap(pool.wet, cell, lo, hi);
                        if held > 0.0 {
                            wet += held;
                            surface = Some(surface.map_or(top, |s| s.max(top)));
                        }
                        continue;
                    }
                    let Some(water) = self.at(grid, cell) else {
                        continue;
                    };
                    let top = [x as f32 + 1.0, y as f32 + water.height, z as f32 + 1.0];
                    let span = |a: usize| (hi[a].min(top[a]) - lo[a].max(cell[a] as f32)).max(0.0);
                    let volume = span(0) * span(1) * span(2);
                    if volume > 0.0 {
                        wet += volume;
                        surface = Some(surface.map_or(top[1], |s| s.max(top[1])));
                    }
                }
            }
        }
        let whole = (0..3).map(|a| hi[a] - lo[a]).product::<f32>();
        Ok(((wet / whole).clamp(0.0, 1.0), surface))
    }
}

/// How much of the box from `lo` to `hi` lies in a pocket's wet subcells,
/// and the top of the highest one it touches.
fn pocket_overlap(wet: Mask, cell: [i32; 3], lo: [f32; 3], hi: [f32; 3]) -> (f32, f32) {
    let n = N as f32;
    let (mut held, mut top) = (0.0f32, f32::MIN);
    for z in 0..N {
        for y in 0..N {
            for x in 0..N {
                if !wet.get(x, y, z) {
                    continue;
                }
                let s = [x, y, z];
                let span = |a: usize| {
                    let from = cell[a] as f32 + s[a] as f32 / n;
                    (hi[a].min(from + 1.0 / n) - lo[a].max(from)).max(0.0)
                };
                let volume = span(0) * span(1) * span(2);
                if volume > 0.0 {
                    held += volume;
                    top = top.max(cell[1] as f32 + (y + 1) as f32 / n);
                }
            }
        }
    }
    (held, top)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn registry() -> crate::registry::Registry {
        crate::registry::Registry::parse(&[
            r##"{"name":"water","id":20,"layer":"translucent","color":"#3366cc","fluid":{}}"##
                .to_string(),
        ])
        .unwrap()
    }

    #[test]
    fn heights_follow_the_level_and_fill_under_more_water() {
        let reg = registry();
        let levels = Levels::new(&reg);
        let mut grid = Grid::new([8, 8, 8]);
        let source = reg.id_of("water[level=0]").unwrap();
        let third = reg.id_of("water[level=3]").unwrap();
        grid.set([1, 1, 1], source);
        grid.set([2, 1, 1], third);
        let at = |grid: &Grid, cell| levels.at(grid, cell).unwrap().height;
        assert!((at(&grid, [1, 1, 1]) - 8.0 / 9.0).abs() < 1e-6);
        assert!((at(&grid, [2, 1, 1]) - 5.0 / 9.0).abs() < 1e-6);
        grid.set([1, 2, 1], third);
        assert_eq!(at(&grid, [1, 1, 1]), 1.0);
        assert!(levels.at(&grid, [3, 1, 1]).is_none());
        assert!(levels.under(&grid, [2.5, 1.5, 1.5]).is_some());
        assert!(levels.under(&grid, [2.5, 1.6, 1.5]).is_none());
    }

    #[test]
    fn a_box_reports_how_deep_it_sits() {
        let reg = registry();
        let levels = Levels::new(&reg);
        let mut grid = Grid::new([8, 8, 8]);
        let third = reg.id_of("water[level=3]").unwrap();
        grid.set([2, 1, 2], third);
        // A box from the floor up two cells, its foot in the water.
        let (fraction, surface) = levels
            .submerged(&grid, [2.25, 1.0, 2.25], [2.75, 3.0, 2.75])
            .unwrap();
        assert!((fraction - (5.0 / 9.0) / 2.0).abs() < 1e-5, "{fraction}");
        assert!((surface.unwrap() - (1.0 + 5.0 / 9.0)).abs() < 1e-5);
        // Above the surface it is dry.
        let (fraction, surface) = levels
            .submerged(&grid, [2.25, 1.6, 2.25], [2.75, 3.0, 2.75])
            .unwrap();
        assert_eq!(fraction, 0.0);
        assert!(surface.is_none());
        assert!(
            levels
                .submerged(&grid, [0.0; 3], [20.0, 20.0, 20.0])
                .is_err()
        );
    }

    #[test]
    fn water_uses_signed_bounds_and_excludes_the_far_box_edge() {
        let reg = registry();
        let levels = Levels::new(&reg);
        let mut grid = Grid::with_bounds([-32; 3], [32; 3]);
        grid.set_passable(std::sync::Arc::new(
            reg.defs().filter(|d| !d.collide).map(|d| d.id).collect(),
        ));
        grid.set([-4, -5, -6], reg.id_of("water[level=0]").unwrap());
        let hit = crate::ray::water(&grid, &levels, [-3.5, -2., -5.5], [0., -1., 0.], 8.).unwrap();
        assert_eq!((hit.cell, hit.normal), ([-4, -5, -6], [0, 1, 0]));
        assert!(levels.submerged(&grid, [-16.; 3], [0.; 3]).unwrap().0 > 0.);
        assert!(levels.submerged(&grid, [-17.; 3], [0.; 3]).is_err());
    }

    #[test]
    fn a_water_ray_meets_the_side_below_the_surface_and_stops_at_solids() {
        let reg = registry();
        let levels = Levels::new(&reg);
        let mut grid = Grid::new([8, 8, 8]);
        let third = reg.id_of("water[level=3]").unwrap();
        grid.set_passable(std::sync::Arc::new(
            reg.defs().filter(|d| !d.collide).map(|d| d.id).collect(),
        ));
        grid.set([3, 1, 3], third);
        // Level with the water, from the east: in through its side.
        let hit =
            crate::ray::water(&grid, &levels, [6.5, 1.3, 3.5], [-1.0, 0.0, 0.0], 8.0).unwrap();
        assert_eq!((hit.cell, hit.normal), ([3, 1, 3], [1, 0, 0]));
        assert!((hit.distance - 2.5).abs() < 1e-4);
        // A wall in front hides it.
        grid.set([5, 1, 3], 1);
        assert!(
            crate::ray::water(&grid, &levels, [6.5, 1.3, 3.5], [-1.0, 0.0, 0.0], 8.0).is_none()
        );
        // Starting in the water answers at once.
        let inside =
            crate::ray::water(&grid, &levels, [3.5, 1.2, 3.5], [0.0, 1.0, 0.0], 8.0).unwrap();
        assert_eq!((inside.cell, inside.normal), ([3, 1, 3], [0, 0, 0]));
    }
}
