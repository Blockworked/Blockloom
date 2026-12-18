use super::super::model::{Kind, Setting};
use crate::{assets::thumbnails, backend::Command};
use blockloom_core::cloud_layers::{
    self, Brush, COVERAGE_SIZE, CloudLayer, MAX_LAYERS, PAINT_HISTORY,
};
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn read(project: &Value) -> Result<Vec<CloudLayer>, String> {
    let source = &project["world"]["cloud_layers"];
    if source.is_null() {
        return Ok(vec![]);
    }
    let layers: Vec<CloudLayer> = serde_json::from_value(source.clone())
        .map_err(|e| format!("Cannot open cloud layers. {e}"))?;
    if layers.len() > MAX_LAYERS {
        return Err("This scene has too many layers.".into());
    }
    Ok(layers)
}

pub(super) fn source_field(key: &str) -> bool {
    matches!(key, "coverage_texture" | "seed" | "scale" | "octaves")
}

pub(super) struct Stroke {
    pub brush: Brush,
    pub points: Vec<[f32; 2]>,
    before: Vec<u8>,
}

pub(super) struct Layer {
    original: CloudLayer,
    pub fields: Vec<Setting>,
    pub pixels: Option<Vec<u8>>,
    pub strokes: Vec<Stroke>,
}
impl Layer {
    pub fn new(layer: CloudLayer) -> Self {
        use Kind::*;
        let value = json!(layer);
        let unit = || Number(0., 1.);
        let mut fields = vec![];
        let mut add = |key: &str, label: &str, kind| {
            let value = if let Some((name, i)) = key.split_once('.') {
                &value[name][i.parse::<usize>().unwrap()]
            } else {
                &value[key]
            };
            fields.push(Setting::new(key, label, kind, value));
        };
        add("enabled", "Enabled", Toggle);
        add("name", "Name", Text);
        add("altitude", "Altitude (m)", Number(-10000., 100000.));
        add("opacity", "Opacity", unit());
        add("coverage", "Coverage", unit());
        add("contrast", "Contrast", Number(1., 16.));
        add("coverage_texture", "Coverage image", Text);
        add("seed", "Seed", Integer(0, u32::MAX.into()));
        add("scale", "Noise scale", Integer(1, 64));
        add("octaves", "Octaves", Integer(1, 8));
        add("tiling_km", "Tile size (km)", Number(0.1, 1000.));
        add("parallax", "Parallax (m)", Number(0., 10000.));
        for (key, label) in [
            ("tint", "Tint"),
            ("sun_tint", "Sun tint"),
            ("edge_tint", "Edge tint"),
            ("day_tint", "Day tint"),
            ("sunset_tint", "Sunset tint"),
            ("night_tint", "Night tint"),
        ] {
            add(key, label, Color);
        }
        add("horizon_fade.0", "Fade start (°)", Number(0., 90.));
        add("horizon_fade.1", "Fade end (°)", Number(0., 90.));
        add("aerial", "Haze", unit());
        add("shadow", "Shadow", unit());
        add("scroll.0", "Scroll X (m/s)", Number(-10000., 10000.));
        add("scroll.1", "Scroll Z (m/s)", Number(-10000., 10000.));
        add("wind", "Wind", Number(0., 100.));
        add("flow_map", "Flow map", Text);
        add("flow_strength", "Flow (m)", Number(0., 100000.));
        add("flow_period", "Flow period (s)", Number(0.1, 100000.));
        add("spin", "Spin (°/s)", Number(-360., 360.));
        add("pivot.0", "Pivot X", Number(-1e7, 1e7));
        add("pivot.1", "Pivot Z", Number(-1e7, 1e7));
        Self {
            original: layer,
            fields,
            pixels: None,
            strokes: vec![],
        }
    }
    pub fn data(&self) -> Result<CloudLayer, String> {
        let mut v = json!(self.original);
        for field in &self.fields {
            if field.draft == field.initial {
                continue;
            }
            let value = field.value()?;
            if let Some((k, i)) = field.key.split_once('.') {
                v[k][i.parse::<usize>().unwrap()] = value
            } else {
                v[&field.key] = value;
            }
        }
        let mut data: CloudLayer = serde_json::from_value(v).map_err(|e| e.to_string())?;
        if data.coverage_texture != self.original.coverage_texture {
            data.revision = 0;
        }
        if data.horizon_fade[1] > data.horizon_fade[0] {
            return Err("Fade end must be at or below fade start.".into());
        }
        Ok(data)
    }
    pub fn begin(&mut self, brush: Brush, at: [f32; 2]) {
        let Some(pixels) = &self.pixels else { return };
        self.strokes.push(Stroke {
            brush,
            points: vec![],
            before: pixels.clone(),
        });
        self.extend(at);
        let n = self.strokes.len();
        if n > PAINT_HISTORY as usize {
            self.strokes[n - 1 - PAINT_HISTORY as usize].before = Vec::new();
        }
    }
    pub fn extend(&mut self, at: [f32; 2]) {
        let Some(stroke) = self.strokes.last_mut() else {
            return;
        };
        let last = stroke.points.last().copied();
        if last == Some(at) {
            return;
        }
        if let Some(pixels) = &mut self.pixels {
            cloud_layers::extend_paint(pixels, COVERAGE_SIZE, &stroke.brush, last, &[at]);
            stroke.points.push(at);
        }
    }
    pub fn can_undo(&self) -> bool {
        self.strokes.last().is_some_and(|s| !s.before.is_empty())
    }
    pub fn undo(&mut self) {
        if self.can_undo() {
            self.pixels = self.strokes.pop().map(|s| s.before);
        }
    }
}

pub(super) fn load(root: &Path, layer: &CloudLayer) -> Result<Vec<u8>, String> {
    if layer.coverage_texture.is_empty() {
        return cloud_layers::load_coverage(None, layer);
    }
    let image = thumbnails::decode_source(&thumbnails::source(root, &layer.coverage_texture)?)?;
    Ok(cloud_layers::coverage_from_image(&image, COVERAGE_SIZE))
}

pub(super) fn commands(
    initial: &[CloudLayer],
    layers: &[Layer],
    project: &Value,
    root: &Path,
) -> Result<Vec<Command>, String> {
    let mut result = vec![];
    let mut next = vec![];
    for (i, layer) in layers.iter().enumerate() {
        let data = layer.data().map_err(|e| format!("Layer {}. {e}", i + 1))?;
        if !data.flow_map.is_empty() && data.flow_map != layer.original.flow_map {
            thumbnails::decode_source(&thumbnails::source(root, &data.flow_map)?)?;
        }
        if !data.coverage_texture.is_empty() {
            if let Some(first) = layer.strokes.first() {
                let source = load(root, &data)?;
                if !first.before.is_empty() && first.before != source {
                    return Err("The coverage image changed. Reopen project settings.".into());
                }
            } else if data.coverage_texture != layer.original.coverage_texture {
                load(root, &data)?;
            }
        }
        next.push(data);
    }
    if next != initial {
        result.push(("set_cloud_layers", json!({"layers":next})));
    }
    for (i, layer) in layers.iter().enumerate() {
        for stroke in &layer.strokes {
            result.push((
                "paint_cloud_layer",
                json!({"layer":i,"brush":stroke.brush,"points":stroke.points}),
            ));
        }
    }
    if !result.is_empty() && (project["world"]["mode"] != "ThreeD" || read(project)? != initial) {
        return Err("Cloud layers changed. Reopen project settings.".into());
    }
    Ok(result)
}
