//! Bake decoded tray pixels with the same height and lighting math as desktop.
use blockloom_core::normalmap;
use image::{DynamicImage, RgbaImage};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct NormalMap {
    pixels: Vec<u8>,
    thumb: RgbaImage,
}

#[wasm_bindgen(js_name = bakeNormalMap)]
pub fn bake_normal_map(
    width: u32,
    height: u32,
    mut pixels: Vec<u8>,
    strength: f32,
) -> Result<NormalMap, JsValue> {
    if !(0.0..=normalmap::MAX_STRENGTH).contains(&strength) {
        return Err("Choose a strength between 0 and 32.".into());
    }
    let error = "Choose a height image from Assets.";
    if !(1..=8192).contains(&width)
        || !(1..=8192).contains(&height)
        || width * height > 16 * 1024 * 1024
        || pixels.len() != (width * height * 4) as usize
    {
        return Err(error.into());
    }
    // Keep only one band of desktop Sobel scratch data. Each band reads
    // the untouched row above and below so the joins have no seams.
    let stride = width as usize * 4;
    let rows = height as usize;
    let band = (256 * 1024 / stride).max(1);
    let mut previous = Vec::with_capacity(stride);
    for start in (0..rows).step_by(band) {
        let end = (start + band).min(rows);
        let top = previous.len();
        let mut input = previous;
        input.extend_from_slice(&pixels[start * stride..(end + 1).min(rows) * stride]);
        previous = pixels[(end - 1) * stride..end * stride].to_vec();
        let source =
            RgbaImage::from_raw(width, (input.len() / stride) as u32, input).ok_or(error)?;
        let heights = normalmap::Heights::from_image(&DynamicImage::ImageRgba8(source));
        let baked = normalmap::bake(&heights, strength);
        pixels[start * stride..end * stride]
            .copy_from_slice(&baked[top..top + (end - start) * stride]);
    }
    let normals =
        DynamicImage::ImageRgba8(RgbaImage::from_raw(width, height, pixels).ok_or(error)?);
    let thumb = normals.thumbnail(160, 160).into_rgba8();
    Ok(NormalMap {
        pixels: normals.into_bytes(),
        thumb,
    })
}

#[wasm_bindgen]
impl NormalMap {
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.thumb.width()
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.thumb.height()
    }

    pub fn pixels(&self) -> Vec<u8> {
        self.pixels.clone()
    }

    #[wasm_bindgen(js_name = previewNormalMap)]
    pub fn preview_normal_map(&self, u: f32, v: f32) -> Vec<u8> {
        normalmap::preview(&self.thumb, normalmap::light_toward(u, v, 0.6), 0.15)
    }
}
