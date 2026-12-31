use super::model::{Kind::*, Page, field};
use blockloom_core::material::GraphEffect;
use serde_json::{Value, json};

pub(super) fn prepare(source: &mut Value) {
    let mut rows = source["material"]["finishes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for row in &mut rows {
        row["keep"] = json!(true);
    }
    let mut new = json!(blockloom_core::finish::Finish::default());
    new["keep"] = json!(false);
    rows.push(new);
    source["_finishes"] = Value::Array(rows);
    let shader = &source["material"]["shader"];
    let enabled = shader.is_object();
    let effect = if enabled {
        shader.clone()
    } else {
        json!(GraphEffect::default())
    };
    source["_effect"] = json!({"enabled":enabled, "settings":effect});
}

pub(super) fn finish(data: &mut Value) {
    if let Some(Value::Array(mut rows)) = data.as_object_mut().and_then(|o| o.remove("_finishes")) {
        rows.retain_mut(|r| r.as_object_mut().and_then(|o| o.remove("keep")) == Some(json!(true)));
        if rows.is_empty() {
            if let Some(m) = data["material"].as_object_mut() {
                m.remove("finishes");
            }
        } else {
            data["material"]["finishes"] = Value::Array(rows);
        }
    }
    if let Some(effect) = data.as_object_mut().and_then(|o| o.remove("_effect")) {
        if effect["enabled"] == true {
            data["material"]["shader"] = effect["settings"].clone();
        } else if data["material"]["shader"].is_object() {
            data["material"]["shader"] = Value::Null;
        }
    }
}

pub(super) fn pages(source: &Value) -> Vec<Page> {
    let linked = !source["source"].is_null();
    let mut pages = vec![
        Page::new(
            "Surface",
            vec![
                field("Metallic", "/material/metallic", Number(0., 1.)),
                field("Roughness", "/material/roughness", Number(0., 1.)),
                field("Emissive", "/material/emissive", Color),
                field(
                    "Glow strength",
                    "/material/emissive_energy",
                    Number(0., f32::MAX),
                ),
                field("Draw both faces", "/material/double_sided", Toggle),
            ],
        )
        .hint(if linked {
            "Changes override the linked material on this actor."
        } else {
            "Metallic, roughness and glow affect surfaces under 3D lighting."
        }),
        Page::new(
            "Textures",
            vec![
                field("Albedo", "/material/albedo_texture", Path),
                field("Normal", "/material/normal_texture", Path),
                field("Roughness", "/material/roughness_texture", Path),
                field(
                    "Sampling",
                    "/material/sampler",
                    Choice(&["Repeat", "Mirror", "Clamp"]),
                ),
                field("Anisotropy", "/material/anisotropy", Integer(0, 16)),
            ],
        )
        .hint("Use paths relative to the project. Clear a texture path to remove the map."),
        Page::new(
            "Mapping",
            vec![
                field("Tile X", "/material/tiling/0", Number(0.001, 1024.)),
                field("Tile Y", "/material/tiling/1", Number(0.001, 1024.)),
                field("Offset X", "/material/offset/0", Number(f32::MIN, f32::MAX)),
                field("Offset Y", "/material/offset/1", Number(f32::MIN, f32::MAX)),
                field("Rotation", "/material/rotation", Number(f32::MIN, f32::MAX)),
                field("Box projection", "/material/box_projection", Toggle),
                field(
                    "Repeats per metre",
                    "/material/texel_density",
                    Number(0.001, 1024.),
                ),
            ],
        ),
    ];
    for (i, row) in source["_finishes"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let item = |label, key: &str, kind| field(label, &format!("/_finishes/{i}/{key}"), kind);
        let title = if row["keep"] == true {
            format!("Finish {}", i + 1)
        } else {
            "New finish".into()
        };
        pages.insert(i+1,Page::new(title,vec![
            item("Keep finish","keep",Toggle),
            item("glTF material name","slot",Text),
            item("Strength","strength",Number(0.,1.)),
            item("Light influence","lighting",Number(0.,1.)),
            item("Directional sheen","grain",Number(0.,1.)),
            item("Local XY angle (°)","angle",Number(0.,180.)),
            item("Middle stop","midpoint",Number(0.05,0.95)),
            item("Face","low",Color),
            item("Transition","middle",Color),
            item("Edge","high",Color),
        ]).hint("Keep to save. Blank targets the surface or all slots. Use a unique glTF name for one slot. Desktop opaque 3D PBR only. Light influence blends decorative view color (0) into per-light color (1). Apply and move the camera or light in Game to preview."));
    }
    let effect_hint = "Enable the effect to use these settings. A WESL file replaces the built-in motion. Clear the path to use Motion again.";
    pages.push(
        Page::new(
            "Shader",
            vec![
                field("Use custom effect", "/_effect/enabled", Toggle),
                field(
                    "Motion",
                    "/_effect/settings/mode",
                    Choice(&["Solid", "Wave", "Plasma", "Pulse", "Dissolve"]),
                ),
                field(
                    "Speed (Hz)",
                    "/_effect/settings/speed",
                    Number(0., f32::MAX),
                ),
                field("Strength", "/_effect/settings/strength", Number(0., 1.)),
                field("Secondary color", "/_effect/settings/color", Color),
                field("WESL file", "/_effect/settings/source", Path),
            ],
        )
        .hint(effect_hint),
    );
    pages.push(Page::new(super::graph::TITLE, vec![]));
    let hint = "Lighter pixels rise above darker ones. Bake saves a new PNG beside the source image, even if you cancel the material edits.";
    pages.push(
        Page::new(
            super::normals::TITLE,
            vec![
                field("Height image", "/_tool/height_image", Path),
                field(
                    "Strength",
                    "/_tool/bump",
                    Number(0., blockloom_core::normalmap::MAX_STRENGTH),
                ),
            ],
        )
        .hint(hint),
    );
    pages.extend(detail_pages("/material/detail", false));
    pages
}

// Terrain and ordinary surfaces use the same mask stack. Only terrain has baked cavities.
pub(super) fn detail_pages(base: &str, terrain: bool) -> Vec<Page> {
    let detail = |name, key: &str, kind| field(name, &format!("{base}/{key}"), kind);
    let surface_hint = "Macro variation breaks up repeated patterns. Leave the macro texture blank for procedural noise. The detail normal adds texture up close.";
    let mut pages = vec![
        Page::new(
            "Surface detail",
            vec![
                detail("Break up tiling", "stochastic", Toggle),
                detail("Tile contrast", "stochastic_contrast", Number(0., 1.)),
                detail("Macro texture", "macro_texture", Path),
                detail("Macro size (m)", "macro_size", Number(0.01, 100_000.)),
                detail("Macro strength", "macro_strength", Number(0., 1.)),
                detail("Detail normal", "detail_texture", Path),
                detail("Detail size (m)", "detail_size", Number(0.001, 1000.)),
                detail("Detail strength", "detail_strength", Number(0., 2.)),
                detail("Fade distance (m)", "detail_distance", Number(0.1, 10000.)),
            ],
        )
        .hint(surface_hint),
    ];
    for (key, title, start, min, max) in [
        ("slope", "Slope mask", "Start (degrees)", 0., 90.),
        ("height", "Height mask", "Start (m)", -100_000., 100_000.),
        ("cavity", "Cavity mask", "Start", 0., 1.),
    ] {
        if key == "cavity" && !terrain {
            continue;
        }
        let mask = |name, suffix: &str, kind| detail(name, &format!("masks/{key}/{suffix}"), kind);
        let mask_hint = "The mask fades in above the start value. Invert it to affect the surface below that value.";
        pages.push(
            Page::new(
                title,
                vec![
                    mask("Enable mask", "enabled", Toggle),
                    mask(start, "start", Number(min, max)),
                    mask("Blend width", "blend", Number(0., f32::MAX)),
                    mask("Invert mask", "invert", Toggle),
                    mask("Tint", "color", Color),
                    mask("Strength", "strength", Number(0., 1.)),
                    mask("Roughness", "roughness", Number(0., 1.)),
                ],
            )
            .hint(mask_hint),
        );
    }
    pages.push(
        Page::new(
            "Snow",
            vec![
                detail("Collect snow", "masks/snow/enabled", Toggle),
                detail("Amount", "masks/snow/amount", Number(0., 4.)),
                detail("Max slope (°)", "masks/snow/max_slope", Number(0., 90.)),
                detail(
                    "Min height (m)",
                    "masks/snow/min_height",
                    Number(-100_000., 100_000.),
                ),
                detail("Blend width", "masks/snow/blend", Number(0., f32::MAX)),
                detail("Snow color", "masks/snow/color", Color),
                detail("Roughness", "masks/snow/roughness", Number(0., 1.)),
            ],
        )
        .hint(
            "Snow cover in the world determines how much snow accumulates on flat, high surfaces.",
        ),
    );
    let wet_hint = "The world’s wetness controls the strength of this mask. More puddling fills hollows first.";
    pages.push(
        Page::new(
            "Wetness",
            vec![
                detail("Respond to rain", "masks/wetness/enabled", Toggle),
                detail("Amount", "masks/wetness/amount", Number(0., 4.)),
                detail("Darkening", "masks/wetness/darken", Number(0., 1.)),
                detail("Wet roughness", "masks/wetness/roughness", Number(0., 1.)),
                detail("Puddles", "masks/wetness/puddles", Number(0., 1.)),
            ],
        )
        .hint(wet_hint),
    );
    pages
}

#[cfg(test)]
mod tests {
    use super::super::model::{Kind, Sheet};
    use super::{finish, prepare};
    use blockloom_core::{
        material::{SurfaceDetail, SurfaceMaterial},
        terrain::TerrainSpec,
    };
    use serde_json::json;

    fn blank(id: &str) -> Sheet {
        let state = json!({"selected_actor":"test", "project":{"world":{"mode":"ThreeD"}, "actors":[{"id":"test","components":[]}] }});
        Sheet::new(id, &state).unwrap()
    }

    #[test]
    fn adding_a_shader_preserves_material_and_disabling_removes_its_graph() {
        let mut sheet = blank("editor.material");
        let original = sheet.source.clone();
        let mut draft = original.clone();
        prepare(&mut draft);
        finish(&mut draft);
        assert_eq!(draft, original);
        let page = sheet.pages.iter().position(|p| p.name == "Shader").unwrap();
        let set = |sheet: &mut Sheet, value: &str| {
            sheet.drafts[page] = [
                value,
                "Wave",
                "1.5",
                "0.75",
                "#C0FFEE",
                "assets/effects/foam.wesl",
            ]
            .map(String::from)
            .into();
        };
        set(&mut sheet, "true");
        let mut edited = sheet.data().unwrap();
        let material: SurfaceMaterial = serde_json::from_value(edited["material"].clone()).unwrap();
        let effect = material.shader.unwrap();
        assert_eq!(effect.mode.name(), "Wave");
        assert_eq!((effect.speed, effect.strength), (1.5, 0.75));
        assert_eq!(effect.color, "#C0FFEE");
        assert_eq!(effect.source, "assets/effects/foam.wesl");
        assert!(edited.get("_effect").is_none());
        let enabled = edited.clone();
        prepare(&mut edited);
        finish(&mut edited);
        assert_eq!(edited, enabled);
        prepare(&mut edited);
        edited["_effect"]["enabled"] = false.into();
        finish(&mut edited);
        assert_eq!(edited, original);
        set(&mut sheet, "true");
        sheet.drafts[page][5] = "../outside.wesl".into();
        assert!(sheet.data().is_err());
    }

    #[test]
    fn texture_and_mask_fields_update_the_real_layer_values() {
        for (id, base) in [
            ("editor.material", "/material/detail"),
            ("editor.terrain", "/terrain/texturing"),
        ] {
            let mut sheet = blank(id);
            let mut expected = vec![];
            for (i, page) in sheet.pages.iter().enumerate() {
                for (j, prop) in page.fields.iter().enumerate() {
                    if !prop.path.starts_with(base) {
                        continue;
                    }
                    let (text, value) = match prop.kind {
                        Kind::Path => ("assets/stone.png", json!("assets/stone.png")),
                        Kind::Color => ("#ABCDEF", json!("#ABCDEF")),
                        Kind::Toggle => ("true", json!(true)),
                        Kind::Number(..) => ("0.25", json!(0.25)),
                        _ => panic!("unexpected detail property {}", prop.path),
                    };
                    sheet.drafts[i][j] = text.into();
                    expected.push((prop.path.clone(), value));
                }
            }
            assert_eq!(
                expected.len(),
                if id == "editor.material" { 35 } else { 42 }
            );
            let data = sheet.data().unwrap();
            for (path, value) in expected {
                assert_eq!(data.pointer(&path), Some(&value), "{path}");
            }
            let mut detail: SurfaceDetail =
                serde_json::from_value(data.pointer(base).unwrap().clone()).unwrap();
            detail.normalize();
            assert!(detail.stochastic && detail.masks.wetness.enabled && detail.masks.snow.enabled);
            assert_eq!(detail.masks.cavity.enabled, id == "editor.terrain");
            if id == "editor.terrain" {
                let _: TerrainSpec = serde_json::from_value(data["terrain"].clone()).unwrap();
            } else {
                let _: SurfaceMaterial = serde_json::from_value(data["material"].clone()).unwrap();
            }
        }
    }
}
