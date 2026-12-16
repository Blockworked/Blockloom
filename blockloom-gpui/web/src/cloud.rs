//! Paint the same wrapping 512-pixel coverage tile as the desktop editor.
use blockloom_core::cloud_layers::{Brush, COVERAGE_SIZE, extend_paint};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn paint_cloud(
    pixels: &mut [u8],
    brush: &str,
    from_x: f32,
    from_y: f32,
    x: f32,
    y: f32,
) -> Result<(), JsValue> {
    let invalid = "Invalid cloud stroke: choose a brush and paint inside the tile";
    let brush: Brush = serde_json::from_str(brush).map_err(|_| invalid)?;
    let valid = |x: f32| (0.0..=1.0).contains(&x);
    if pixels.len() != (COVERAGE_SIZE * COVERAGE_SIZE) as usize || !valid(x) || !valid(y) {
        return Err(invalid.into());
    }
    let from = (valid(from_x) && valid(from_y)).then_some([from_x, from_y]);
    extend_paint(pixels, COVERAGE_SIZE, &brush, from, &[[x, y]]);
    Ok(())
}
