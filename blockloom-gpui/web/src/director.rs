use blockloom_core::director::{Director, WeatherPreset};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn director_presets() -> String {
    let moments =
        ["Dawn", "Noon", "Dusk", "Midnight"].map(|name| (name, Director::keyframe_preset(name)));
    serde_json::to_string(&(moments, WeatherPreset::builtins())).unwrap_or_default()
}
