//! Cloud weather and painted cloud layers for Loom. Loom draws the weather
//! as one procedural layer at its base and draws layers as authored, so the
//! export keeps both and turns their image paths into Library images.

use super::{Images, color, within};
use serde_json::Value;
use std::path::Path;

/// The desktop's clamp ranges (`blockloom_core::clouds::Clouds`), which
/// Loom's `weatherCloudRanges` checks too.
const WEATHER: &[(&str, f64, f64)] = &[
    ("coverage", 0., 1.),
    ("density", 0., 10.),
    ("cloud_type", 0., 1.),
    ("bottom", -10000., 100000.),
    ("top", -9990., 200000.),
    ("tiling_km", 0.1, 1000.),
    ("toe", 0., 0.95),
    ("shoulder", 0.01, 1.),
    ("detail_scale", 1., 64.),
    ("erosion", 0., 1.),
    ("detail_speed", 0., 20.),
    ("anvil", 0., 1.),
    ("billow", 0.01, 0.5),
    ("feather", 0.01, 0.5),
    ("forward", 0., 0.95),
    ("backward", -0.95, 0.),
    ("back_blend", 0., 1.),
    ("powder", 0., 2.),
    ("lightbleed", 0., 1.),
    ("ambient", 0., 10.),
    ("bottom_occlusion", 0., 1.),
    ("shadow_strength", 0., 1.),
    ("shadow_range", 100., 100000.),
    ("threshold", 0.001, 0.2),
];

/// Loom's `cloudFields` (public/cloud-data.js): number ranges, pairs and tints.
const LAYER: &[(&str, f64, f64, Kind)] = &[
    ("coverage", 0., 1., Kind::Number),
    ("opacity", 0., 1., Kind::Number),
    ("contrast", 1., 16., Kind::Number),
    ("altitude", -10000., 100000., Kind::Number),
    ("tiling_km", 0.1, 1000., Kind::Number),
    ("parallax", 0., 10000., Kind::Number),
    ("seed", 0., 4294967295., Kind::Whole),
    ("scale", 1., 64., Kind::Whole),
    ("octaves", 1., 8., Kind::Whole),
    ("horizon_fade", 0., 90., Kind::Pair),
    ("tint", 0., 0., Kind::Tint),
    ("sun_tint", 0., 0., Kind::Tint),
    ("edge_tint", 0., 0., Kind::Tint),
    ("day_tint", 0., 0., Kind::Tint),
    ("sunset_tint", 0., 0., Kind::Tint),
    ("night_tint", 0., 0., Kind::Tint),
    ("aerial", 0., 1., Kind::Number),
    ("shadow", 0., 1., Kind::Number),
    ("scroll", -10000., 10000., Kind::Pair),
    ("wind", 0., 100., Kind::Number),
    ("spin", -360., 360., Kind::Number),
    ("pivot", -1e7, 1e7, Kind::Pair),
    ("flow_strength", 0., 100000., Kind::Number),
    ("flow_period", 0.1, 100000., Kind::Number),
];

#[derive(Clone, Copy)]
enum Kind {
    Number,
    Whole,
    Pair,
    Tint,
}

/// Checks the world's cloud weather against the desktop's ranges.
pub(super) fn weather(clouds: &Value) -> Result<(), String> {
    let invalid = |what: &str| Err(format!("Invalid clouds {what}: save the project again"));
    for (key, min, max) in WEATHER {
        if !within(&clouds[key], *min, *max) {
            return invalid(key);
        }
    }
    if clouds["top"].as_f64() < clouds["bottom"].as_f64().map(|b| b + 10.) {
        return invalid("top");
    }
    if clouds["shoulder"].as_f64() < clouds["toe"].as_f64().map(|t| t + 0.01) {
        return invalid("shoulder");
    }
    let shear = clouds["shear"].as_array();
    if shear.is_none_or(|s| s.len() != 2 || !s.iter().all(|v| within(v, -10000., 10000.))) {
        return invalid("shear");
    }
    if !["Low", "Medium", "High", "Ultra"].contains(&clouds["quality"].as_str().unwrap_or_default())
    {
        return invalid("quality");
    }
    for key in ["enabled", "shadows", "sun_shadows", "moon_shadows"] {
        if !clouds[key].is_boolean() {
            return invalid(key);
        }
    }
    for key in ["shape_volume", "detail_volume"] {
        if clouds[key] != "" {
            return Err(format!(
                "Loom draws clouds without custom noise volumes yet: clear clouds {key}"
            ));
        }
    }
    Ok(())
}

/// Checks each cloud layer and swaps its coverage and flow images for
/// Library ids. Loom draws up to four.
pub(super) fn layers(
    layers: &mut Value,
    root: Option<&Path>,
    images: &mut Images,
) -> Result<(), String> {
    let list = layers.as_array_mut().ok_or("Invalid cloud layers")?;
    if list.len() > 4 {
        return Err("Use up to 4 cloud layers for Loom".into());
    }
    for layer in list {
        let name = layer["name"].as_str().unwrap_or_default().to_owned();
        let invalid =
            |what: &str| format!("Invalid cloud layer {name} {what}: save the project again");
        if name.encode_utf16().count() > 64 || !layer["enabled"].is_boolean() {
            return Err(invalid("name"));
        }
        if !layer["revision"].is_u64() || !within(&layer["revision"], 0., 4294967295.) {
            return Err(invalid("revision"));
        }
        for (key, min, max, kind) in LAYER {
            let value = &layer[key];
            let ok = match kind {
                Kind::Number => within(value, *min, *max),
                Kind::Whole => value.is_u64() && within(value, *min, *max),
                Kind::Pair => value
                    .as_array()
                    .is_some_and(|p| p.len() == 2 && p.iter().all(|v| within(v, *min, *max))),
                Kind::Tint => color(value.as_str().unwrap_or_default()),
            };
            if !ok {
                return Err(invalid(key));
            }
        }
        if layer["horizon_fade"][1].as_f64() > layer["horizon_fade"][0].as_f64() {
            return Err(invalid("horizon_fade"));
        }
        for key in ["coverage_texture", "flow_map"] {
            let path = layer[key].as_str().ok_or_else(|| invalid(key))?.to_owned();
            if !path.is_empty() {
                layer[key] = images.embed(&path, root)?.id.into();
            }
        }
    }
    Ok(())
}
