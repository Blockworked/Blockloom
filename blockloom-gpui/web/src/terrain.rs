//! Browser drafts carry native Height16, Rgba8 and Mask8 grids inline. No
//! path in an uploaded terrain is ever resolved against a filesystem.
use blockloom_core::terrain::{
    Shape, TerrainLayer, TerrainSpec,
    sculpt::{BrushTarget, Editable, Stroke, settle_level},
    store::{Grid, GridKind, INLINE_SIDE as SIDE},
};
use wasm_bindgen::prelude::*;

const PREFIX: &str = "grid1:";
const ERROR: &str = "Invalid terrain: reopen a web terrain project";

fn grid(source: &str, kind: GridKind) -> Option<Grid> {
    if source.is_empty() {
        return Some(Grid::new(kind, SIDE));
    }
    Grid::from_inline(source).filter(|grid| grid.kind == kind)
}

fn encode(grid: &Grid) -> String {
    const HEX: &[u8] = b"0123456789abcdef";
    if grid.bytes.iter().all(|v| *v == 0) {
        return String::new();
    }
    let mut result = String::with_capacity(PREFIX.len() + 2 * grid.bytes.len());
    result.push_str(PREFIX);
    for &v in &grid.bytes {
        result.push(HEX[(v >> 4) as usize] as char);
        result.push(HEX[(v & 15) as usize] as char);
    }
    result
}

#[wasm_bindgen]
pub fn web_terrain(width: f32, depth: f32) -> Result<String, JsValue> {
    let mut terrain = TerrainSpec {
        size: [width, depth],
        height: 8.,
        resolution: SIDE,
        layers: [
            ("Grass", "#689954"),
            ("Soil", "#996C49"),
            ("Rock", "#8C9098"),
            ("Sand", "#DDC28B"),
        ]
        .into_iter()
        .map(|(name, color)| TerrainLayer {
            name: name.into(),
            color: color.into(),
            ..Default::default()
        })
        .collect(),
        ..Default::default()
    };
    terrain.normalize();
    serde_json::to_string(&terrain).map_err(|_| ERROR.into())
}

// Keep the working heightfield at full precision until the stroke ends.
#[wasm_bindgen]
pub struct TerrainBrush {
    data: Editable,
    stroke: Stroke,
    shape: Shape,
}

#[wasm_bindgen]
impl TerrainBrush {
    #[wasm_bindgen(constructor)]
    pub fn new(source: &str, brush: &str) -> Result<TerrainBrush, JsValue> {
        let spec: TerrainSpec = serde_json::from_str(source).map_err(|_| ERROR)?;
        let brush: blockloom_core::terrain::sculpt::Brush =
            serde_json::from_str(brush).map_err(|_| ERROR)?;
        if spec.resolution != SIDE
            || !matches!(
                brush.target,
                BrushTarget::Heights | BrushTarget::Holes | BrushTarget::Layer { layer: 0..=3 }
            )
        {
            return Err(ERROR.into());
        }
        let data = Editable {
            heights: grid(&spec.heights, GridKind::Height16)
                .and_then(|g| g.to_heights())
                .ok_or(ERROR)?,
            splat: Some(grid(&spec.splat, GridKind::Rgba8).ok_or(ERROR)?),
            holes: Some(grid(&spec.holes, GridKind::Mask8).ok_or(ERROR)?),
            grass: vec![],
            scatter: vec![],
            masks: vec![],
        };
        Ok(Self {
            data,
            stroke: Stroke {
                brush,
                stamps: vec![],
            },
            shape: spec.shape(),
        })
    }

    pub fn stamp(&mut self, points: &[f32]) -> Result<String, JsValue> {
        if points.len() > 128
            || !points.len().is_multiple_of(2)
            || !points.iter().all(|v| v.is_finite())
        {
            return Err(ERROR.into());
        }
        self.stroke.stamps.clear();
        self.stroke
            .stamps
            .extend_from_slice(points.as_chunks::<2>().0);
        settle_level(&mut self.stroke, &self.data.heights, &self.shape);
        self.data.apply(&self.shape, &self.stroke);
        Ok(match self.stroke.brush.target {
            BrushTarget::Heights => encode(&Grid::from_heights(&self.data.heights)),
            BrushTarget::Layer { .. } => encode(self.data.splat.as_ref().ok_or(ERROR)?),
            BrushTarget::Holes => encode(self.data.holes.as_ref().ok_or(ERROR)?),
            _ => return Err(ERROR.into()),
        })
    }
}
