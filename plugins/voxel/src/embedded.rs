//! Small, self-contained worlds for hosts that link the plugin directly.
use crate::{grid::Grid, mesher, palette::Palette, terrain};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub side: i32,
    pub preset: String,
    pub seed: i32,
    pub edits: Vec<[i32; 4]>,
}

pub use crate::mesher::Group;

impl Recipe {
    fn grid(&self) -> Result<Grid, String> {
        let n = self.side;
        if !matches!(n, 8 | 16 | 32)
            || !matches!(self.preset.as_str(), "island" | "flat" | "caves")
            || self.edits.len() > 512
        {
            return Err("Invalid voxel world: choose a supported size and preset".into());
        }
        let mut grid = Grid::new([n; 3]);
        terrain::generate(&mut grid, &self.preset, i64::from(self.seed))?;
        let palette = Palette::new(&[], &[])?;
        for &[x, y, z, material] in &self.edits {
            if ![x, y, z].into_iter().all(|c| (0..n).contains(&c))
                || !(0..=i32::from(palette.len())).contains(&material)
            {
                return Err("Invalid cell: choose a block inside this world".into());
            }
            grid.set([x, y, z], material as u16);
        }
        Ok(grid)
    }

    /// The cells used for collision, including any edits.
    pub fn occupied(&self) -> Result<Vec<[i32; 3]>, String> {
        let grid = self.grid()?;
        let mut cells = Vec::new();
        for z in 0..self.side {
            for y in 0..self.side {
                for x in 0..self.side {
                    if grid.get([x, y, z]) != 0 {
                        cells.push([x, y, z]);
                    }
                }
            }
        }
        Ok(cells)
    }

    /// Bake a cube of cells using the same generator, palette and greedy faces as the engine.
    pub fn bake(&self) -> Result<Vec<Group>, String> {
        let grid = self.grid()?;
        let palette = Palette::new(&[], &[])?;
        Ok(
            mesher::mesh_region(&grid, &palette, [0; 3], [self.side; 3], 1.)
                .into_values()
                .collect(),
        )
    }
}
