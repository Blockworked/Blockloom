use blockloom_core::{
    material::Tilemap,
    tilemap::{AutotileSet, TileBrush},
};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

const ERROR: &str = "Invalid tilemap: check the sheet, map size and brush coordinates";

fn bounded(map: &Tilemap) -> bool {
    (1..=256).contains(&map.width)
        && (1..=256).contains(&map.height)
        && map.tiles.len() == (map.width * map.height) as usize
        && map.tiles.len() <= 4096
        && matches!(
            map.sheet_columns.checked_mul(map.sheet_rows),
            Some(1..=1024)
        )
        && map.tile_size.iter().all(|v| v.is_finite() && *v >= 1.)
        && map.passable.len() <= 1024
        && map.regions.len() <= 1024
        && map.animations.len() <= 1024
        && map.autotiles.len() <= 16
        && map.autotiles.iter().all(|set| set.rules.len() <= 47)
}

#[derive(Deserialize)]
struct Stroke {
    from: (i32, i32),
    to: (i32, i32),
    #[serde(flatten)]
    brush: TileBrush,
}

#[wasm_bindgen]
pub fn tile_strip(mode: &str, first: i32) -> Result<String, JsValue> {
    if !(0..1024).contains(&first) {
        return Err(ERROR.into());
    }
    let name = format!("{mode} {}", first + 1);
    let set = match mode {
        "Edge" => AutotileSet::edge_strip(&name, first),
        "Blob" => AutotileSet::blob_strip(&name, first),
        _ => return Err(ERROR.into()),
    };
    serde_json::to_string(&set).map_err(|_| ERROR.into())
}

#[wasm_bindgen]
pub fn apply_tile_brush(source: &str, stroke: &str) -> Result<String, JsValue> {
    if source.len() > 2 * 1024 * 1024 || stroke.len() > 8192 {
        return Err(ERROR.into());
    }
    let mut map: Tilemap = serde_json::from_str(source).map_err(|_| ERROR)?;
    let Stroke { from, to, brush } = serde_json::from_str(stroke).map_err(|_| ERROR)?;
    // Bound the stroke before native line/rectangle expansion, even off the grid.
    if !bounded(&map)
        || [from.0, from.1, to.0, to.1]
            .iter()
            .any(|v| !(-16..=271).contains(v))
        || brush
            .tiles
            .iter()
            .any(|&n| n < -1 || n >= (map.sheet_columns * map.sheet_rows) as i32)
    {
        return Err(ERROR.into());
    }
    map.normalize();
    map.apply_brush(&brush, from, to);
    serde_json::to_string(&map).map_err(|_| ERROR.into())
}
