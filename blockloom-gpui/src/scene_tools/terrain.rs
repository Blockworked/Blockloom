use super::model::{Kind::*, Page, field};
use blockloom_core::terrain::{GrassLayer, ScatterLayer};
use serde_json::{Value, json};

// Give each collection one extra, opt-in slot. The original rows stay in
// place until Apply so the draft indices never point at a different layer.
pub(super) fn prepare(source: &mut Value) {
    for (key, mut next) in [
        ("grass", json!(GrassLayer::default())),
        ("scatter", json!(ScatterLayer::default())),
    ] {
        let mut rows = vec![];
        let mut seed = 0u32;
        for layer in source["terrain"][key].as_array().into_iter().flatten() {
            seed = seed.max(layer["seed"].as_u64().unwrap_or_default() as u32);
            let mut layer = layer.clone();
            if key == "scatter" && layer["length"].is_null() {
                layer["length"] = json!(0.0);
            }
            rows.push(json!({"include":true, "layer":layer}));
        }
        next["seed"] = seed.wrapping_add(1).into();
        if key == "scatter" {
            next["length"] = json!(0.0);
        }
        rows.push(json!({"include":false, "layer":next}));
        source["_vegetation"][key] = Value::Array(rows);
    }
}

pub(super) fn finish(data: &mut Value) {
    let Some(mut groups) = data.as_object_mut().and_then(|o| o.remove("_vegetation")) else {
        return;
    };
    for key in ["grass", "scatter"] {
        if let Value::Array(rows) = groups[key].take() {
            let layers = rows
                .into_iter()
                .filter(|r| r["include"] == true)
                .map(|mut r| r["layer"].take())
                .map(|mut layer| {
                    // Terrain saves a length only for what lies down.
                    if layer["length"].as_f64() == Some(0.0) {
                        layer.as_object_mut().map(|l| l.remove("length"));
                    }
                    layer
                })
                .collect::<Vec<_>>();
            if !layers.is_empty() || data["terrain"][key].is_array() {
                data["terrain"][key] = Value::Array(layers);
            }
        }
    }
}

pub(super) fn pages(source: &Value) -> Vec<Page> {
    let ground_hint =
        "Ground extends from the actor in X and Z. Higher resolutions use more memory.";
    let mut pages = vec![
        Page::new(
            "Ground",
            vec![
                field("Width (m)", "/terrain/size/0", Number(1., 100000.)),
                field("Depth (m)", "/terrain/size/1", Number(1., 100000.)),
                field("Height (m)", "/terrain/height", Number(0., 20000.)),
                field(
                    "Resolution",
                    "/terrain/resolution",
                    Choice(&["129", "257", "513", "1025", "2049", "4097"]),
                ),
                field("Pixel error", "/terrain/pixel_error", Number(0.25, 64.)),
                field("Collision", "/terrain/collision", Toggle),
            ],
        )
        .hint(ground_hint),
    ];
    for (i, layer) in source["terrain"]["layers"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let item =
            |label, key: &str, kind| field(label, &format!("/terrain/layers/{i}/{key}"), kind);
        let name = layer["name"].as_str().unwrap_or("Layer");
        pages.push(Page::new(
            format!("{}. {name}", i + 1),
            vec![
                item("Layer name", "name", Text),
                item("Tint", "color", Color),
                item("Roughness", "roughness", Number(0., 1.)),
                item("Repeats per metre", "texel_density", Number(0.001, 1024.)),
                item("Albedo map", "albedo_texture", Path),
                item("Normal map", "normal_texture", Path),
                item("Roughness map", "roughness_texture", Path),
                item("Automatic paint", "rules/enabled", Toggle),
                item("Min slope (°)", "rules/slope/0", Number(0., 90.)),
                item("Max slope (°)", "rules/slope/1", Number(0., 90.)),
                item(
                    "Min height (m)",
                    "rules/height/0",
                    Number(-100000., 100000.),
                ),
                item(
                    "Max height (m)",
                    "rules/height/1",
                    Number(-100000., 100000.),
                ),
                item("Curvature", "rules/curvature", Number(-1., 1.)),
                item("Softness", "rules/softness", Number(0., 1.)),
            ],
        ));
    }
    vegetation_pages(source, &mut pages);
    pages.extend(super::material::detail_pages("/terrain/texturing", true));
    pages
}

fn vegetation_pages(source: &Value, pages: &mut Vec<Page>) {
    let layers = source["terrain"]["layers"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut legend = "Paint layer indices (-1 everywhere)".to_string();
    for (i, layer) in layers.iter().enumerate() {
        legend.push_str(&format!(
            ", {i} {}",
            layer["name"].as_str().unwrap_or("Layer")
        ));
    }
    let paint_layer = Integer(-1, layers.len() as i32 - 1);
    for (key, label) in [("grass", "Grass"), ("scatter", "Scatter")] {
        let Some(rows) = source["_vegetation"][key].as_array() else {
            continue;
        };
        for (i, row) in rows.iter().enumerate() {
            let base = format!("/_vegetation/{key}/{i}");
            let item = |label, key: &str, kind| field(label, &format!("{base}/layer/{key}"), kind);
            let name = row["layer"]["name"].as_str().unwrap_or("Layer");
            let (title, action, note) = if i + 1 == rows.len() {
                (
                    format!("Add {}", key),
                    "Add this layer",
                    format!("Turn on Add this layer to save it. {legend}"),
                )
            } else {
                (
                    format!("{label} {}. {name}", i + 1),
                    "Keep this layer",
                    format!("Turn off Keep this layer to remove it. {legend}"),
                )
            };
            let mut fields = vec![
                field(action, &format!("{base}/include"), Toggle),
                item("Name", "name", Text),
                item("Paint layer", "layer", paint_layer),
            ];
            if key == "grass" {
                fields.extend([
                    item("Blades per m²", "density", Number(0., 400.)),
                    item("Min height (m)", "height/0", Number(0.01, 10.)),
                    item("Max height (m)", "height/1", Number(0.01, 10.)),
                    item("Blade width (m)", "width", Number(0.001, 2.)),
                    item("Base color", "base_color", Color),
                    item("Tip color", "tip_color", Color),
                    item("Color variation", "variation", Number(0., 1.)),
                    item("Stiffness", "stiffness", Number(0., 1.)),
                    item("Wind", "wind", Number(0., 10.)),
                    item("Max slope (°)", "max_slope", Number(0., 90.)),
                    item("Fade start (m)", "fade_start", Number(0., 1000.)),
                    item("Cull distance (m)", "cull_distance", Number(1., 1000.)),
                ]);
            } else {
                fields.extend([
                    item("Shape", "shape", Choice(&["Tree", "Pine", "Bush", "Rock"])),
                    item("Color", "color", Color),
                    item("Model", "model", Path),
                    item("Distant model", "model_lod1", Path),
                    item("Billboard image", "billboard", Path),
                    item("Objects per 100 m²", "density", Number(0., 100.)),
                    item("Spacing (m)", "spacing", Number(0.1, 1000.)),
                    item("Clumping", "clumping", Number(0., 1.)),
                    item("Clump size (m)", "clump_size", Number(0.5, 10000.)),
                    item("Min slope (°)", "slope/0", Number(0., 90.)),
                    item("Max slope (°)", "slope/1", Number(0., 90.)),
                    item("Min altitude (m)", "altitude/0", Number(-100000., 100000.)),
                    item("Max altitude (m)", "altitude/1", Number(-100000., 100000.)),
                    item("Min scale", "scale/0", Number(0.01, 100.)),
                    item("Max scale", "scale/1", Number(0.01, 100.)),
                    item("Tint variation", "tint", Number(0., 1.)),
                    item("Ground alignment", "align", Number(0., 1.)),
                    item("Sink depth (m)", "sink", Number(0., 100.)),
                    item("Avoid actors", "avoid_actors", Toggle),
                    item("Collision", "collide", Toggle),
                    item("Collider radius (m)", "radius", Number(0.01, 100.)),
                    item("Lying length (m)", "length", Number(0., 100.)),
                    item("Distant model (m)", "lod1_distance", Number(0.5, 100000.)),
                    item("Billboard (m)", "billboard_distance", Number(0.5, 100000.)),
                    item("Cull distance (m)", "cull_distance", Number(1., 100000.)),
                ]);
            }
            fields.push(item("Random seed", "seed", Integer(0, i32::MAX)));
            pages.push(Page::new(title, fields).hint(note));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::Sheet;
    use blockloom_core::terrain::{GrassLayer, ScatterLayer, ScatterShape, TerrainSpec};
    use serde_json::json;

    fn sheet(terrain: &TerrainSpec) -> Sheet {
        let component = json!({"component":"Terrain","terrain":terrain});
        let state = json!({"selected_actor":"a","project":{"world":{"mode":"ThreeD"},"actors":[
            {"id":"a","components":[component]}
        ]}});
        Sheet::new("editor.terrain", &state).unwrap()
    }

    fn edit(sheet: &mut Sheet, path: &str, text: &str) {
        let path = format!("/_vegetation/{path}");
        for (i, page) in sheet.pages.iter().enumerate() {
            if let Some(j) = page.fields.iter().position(|p| p.path == path) {
                sheet.drafts[i][j] = text.into();
                return;
            }
        }
        panic!("missing property {path}")
    }

    fn apply(form: &Sheet) -> TerrainSpec {
        let data = form.data().unwrap();
        assert!(data.get("_vegetation").is_none());
        serde_json::from_value(data["terrain"].clone()).unwrap()
    }

    #[test]
    fn empty_terrain_requires_opt_in_and_uses_runtime_vegetation_defaults() {
        let terrain = TerrainSpec::default();
        let mut form = sheet(&terrain);
        assert_eq!(form.data().unwrap(), form.source);
        edit(&mut form, "grass/0/include", "true");
        edit(&mut form, "scatter/0/include", "true");
        let populated = apply(&form);
        assert_eq!(populated.grass, [GrassLayer::default()]);
        assert_eq!(populated.scatter, [ScatterLayer::default()]);
        let mut reopen = sheet(&populated);
        assert_eq!(reopen.data().unwrap(), reopen.source);
        edit(&mut reopen, "grass/0/include", "false");
        edit(&mut reopen, "scatter/0/include", "false");
        assert_eq!(apply(&reopen), terrain);
    }

    #[test]
    fn vegetation_edits_preserve_painted_maps_and_unaffected_rows() {
        let mut terrain = TerrainSpec {
            grass: vec![
                GrassLayer::default(),
                GrassLayer {
                    density_map: "meadow".into(),
                    seed: 4,
                    ..Default::default()
                },
            ],
            scatter: vec![ScatterLayer {
                density_map: "grove".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        terrain.layers.push(Default::default());
        let mut form = sheet(&terrain);
        edit(&mut form, "grass/0/include", "false");
        edit(&mut form, "grass/2/include", "true");
        edit(&mut form, "scatter/1/include", "true");
        for (path, text) in [
            ("name", "Reeds"),
            ("layer", "1"),
            ("density", "50"),
            ("height/0", "0.5"),
            ("height/1", "2"),
            ("width", "0.125"),
            ("base_color", "#123456"),
            ("tip_color", "#234567"),
            ("variation", "0.25"),
            ("stiffness", "0.75"),
            ("wind", "2"),
            ("max_slope", "5"),
            ("fade_start", "50"),
            ("cull_distance", "100"),
            ("seed", "7"),
        ] {
            edit(&mut form, &format!("grass/1/layer/{path}"), text);
        }
        for (path, text) in [
            ("name", "Shrubs"),
            ("layer", "0"),
            ("shape", "Bush"),
            ("color", "#337744"),
            ("model", "assets/plant.glb"),
            ("model_lod1", "assets/low.glb"),
            ("billboard", "assets/leaf.png"),
            ("density", "5"),
            ("spacing", "2"),
            ("clumping", "0.5"),
            ("clump_size", "10"),
            ("slope/0", "1"),
            ("slope/1", "20"),
            ("altitude/0", "-4"),
            ("altitude/1", "200"),
            ("scale/0", "0.5"),
            ("scale/1", "2"),
            ("tint", "0.25"),
            ("align", "0.75"),
            ("sink", "0.25"),
            ("avoid_actors", "false"),
            ("collide", "false"),
            ("radius", "0.5"),
            ("length", "3"),
            ("lod1_distance", "50"),
            ("billboard_distance", "125"),
            ("cull_distance", "250"),
            ("seed", "12"),
        ] {
            edit(&mut form, &format!("scatter/0/layer/{path}"), text);
        }
        let mut edited = apply(&form);
        edited.normalize();
        assert_eq!(
            edited.grass[0],
            GrassLayer {
                name: "Reeds".into(),
                layer: 1,
                density: 50.,
                height: [0.5, 2.],
                width: 0.125,
                base_color: "#123456".into(),
                tip_color: "#234567".into(),
                variation: 0.25,
                stiffness: 0.75,
                wind: 2.,
                max_slope: 5.,
                fade_start: 50.,
                cull_distance: 100.,
                density_map: "meadow".into(),
                seed: 7,
                rules: vec![]
            }
        );
        assert_eq!(
            edited.scatter[0],
            ScatterLayer {
                name: "Shrubs".into(),
                layer: 0,
                shape: ScatterShape::Bush,
                color: "#337744".into(),
                model: "assets/plant.glb".into(),
                model_lod1: "assets/low.glb".into(),
                billboard: "assets/leaf.png".into(),
                density: 5.,
                spacing: 2.,
                clumping: 0.5,
                clump_size: 10.,
                slope: [1., 20.],
                altitude: [-4., 200.],
                scale: [0.5, 2.],
                tint: 0.25,
                align: 0.75,
                sink: 0.25,
                avoid_actors: false,
                collide: false,
                radius: 0.5,
                length: 3.,
                lod1_distance: 50.,
                billboard_distance: 125.,
                cull_distance: 250.,
                density_map: "grove".into(),
                placed: String::new(),
                seed: 12,
                rules: vec![]
            }
        );
        assert_eq!(
            edited.grass[1],
            GrassLayer {
                seed: 5,
                ..Default::default()
            }
        );
        assert_eq!(
            edited.scatter[1],
            ScatterLayer {
                seed: 2,
                ..Default::default()
            }
        );
    }

    #[test]
    fn invalid_layer_references_ranges_and_asset_paths_are_rejected() {
        for (path, bad) in [
            ("grass/0/layer/layer", "1"),
            ("grass/0/layer/density", "401"),
            ("grass/0/layer/width", "0"),
            ("grass/0/layer/base_color", "yellow"),
            ("scatter/0/layer/model", "../external.glb"),
            ("scatter/0/layer/shape", "Bog"),
            ("scatter/0/layer/slope/1", "91"),
            ("scatter/0/layer/seed", "-1"),
        ] {
            let mut form = sheet(&TerrainSpec::default());
            edit(&mut form, "grass/0/include", "true");
            edit(&mut form, "scatter/0/include", "true");
            edit(&mut form, path, bad);
            assert!(form.data().is_err(), "{path} accepted {bad}");
        }
    }
}
