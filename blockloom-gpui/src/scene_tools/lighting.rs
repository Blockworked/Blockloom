use super::model::{Kind::*, Page, field};
use blockloom_core::light2d::MAX_RAMP_KEYS;
use serde_json::{Value, json};

pub(super) fn prepare(source: &mut Value) {
    let current = source["ramp"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let rows = (0..MAX_RAMP_KEYS)
        .map(|i| {
            let key = current.get(i).cloned().unwrap_or_else(|| {
                // First four slots span the day. Later groups fill in between.
                json!({
                    "hour": (i * 6 + i / 4) % 24,
                    "color": source["ambient_color"],
                    "intensity": source["ambient"]
                })
            });
            json!({"enabled":i<current.len(),"key":key})
        })
        .collect::<Vec<_>>();
    source["_ramp"] = Value::Array(rows);
}

pub(super) fn finish(data: &mut Value) {
    if let Some(Value::Array(rows)) = data.as_object_mut().and_then(|o| o.remove("_ramp")) {
        let keys = rows
            .into_iter()
            .filter(|r| r["enabled"] == true)
            .map(|mut r| r["key"].take())
            .collect::<Vec<_>>();
        if !keys.is_empty() || data["ramp"].is_array() {
            data["ramp"] = Value::Array(keys);
        }
    }
}

pub(super) fn pages(source: &Value, three: bool) -> Vec<Page> {
    if !three {
        let ambient_hint = "Higher layers stay unlit. When the director follows a day cycle, its color ramp takes precedence.";
        let mut pages = vec![
            Page::new(
                "Ambient",
                vec![
                    field("Lighting enabled", "/enabled", Toggle),
                    field("Ambient color", "/ambient_color", Color),
                    field("Brightness", "/ambient", Number(0., 16.)),
                    field("Unlit above layer", "/unlit_above", Integer(-10000, 10000)),
                    field("Sunrise (hour)", "/sunrise", Number(0., 24.)),
                    field("Sunset (hour)", "/sunset", Number(0., 24.)),
                ],
            )
            .hint(ambient_hint),
            Page::new(
                "Bounce",
                vec![
                    field("Bounce strength", "/bounce", Number(0., 8.)),
                    field("Wall color", "/bounce_color", Color),
                    field("Cell size", "/bounce_cell", Number(2., 256.)),
                ],
            )
            .hint("Lights bounce once off walls and shadow casting shapes, so a lamp lights the room around a corner. 0 turns it off. Shapes bounce their own color, tiles and images the wall color. A smaller cell is sharper and slower."),
        ];
        for start in (0..MAX_RAMP_KEYS).step_by(4) {
            let mut fields = vec![];
            for (offset, label) in [
                "Use first key",
                "Use second key",
                "Use third key",
                "Use fourth key",
            ]
            .into_iter()
            .enumerate()
            {
                let i = start + offset;
                if i >= MAX_RAMP_KEYS {
                    break;
                }
                let key =
                    |label, path: &str, kind| field(label, &format!("/_ramp/{i}/{path}"), kind);
                fields.extend([
                    key(label, "enabled", Toggle),
                    key("Hour", "key/hour", Number(0., 24.)),
                    key("Color", "key/color", Color),
                    key("Intensity", "key/intensity", Number(0., 16.)),
                ]);
            }
            let day_hint = "Enable each key you need. During a day cycle, ambient light blends between enabled keys by hour, including across midnight. Disable all keys to use fixed ambient light.";
            pages.push(
                Page::new(
                    format!("Day keys {}-{}", start + 1, (start + 4).min(MAX_RAMP_KEYS)),
                    fields,
                )
                .hint(day_hint),
            );
        }
        return pages;
    }
    let note = if let Some(path) = source["asset"].as_str().filter(|s| !s.is_empty()) {
        format!(
            "Applying local changes detaches this scene from {path}. The lighting file stays unchanged."
        )
    } else {
        "Set the sun direction and how much light reaches shaded surfaces.".into()
    };
    vec![
        Page::new(
            "Sun and ambient",
            vec![
                field("Sun color", "/light_color", Color),
                field("Illuminance (lux)", "/illuminance", Number(0., 200000.)),
                field("Ambient color", "/ambient_color", Color),
                field("Brightness", "/ambient_brightness", Number(0., 1000.)),
                field("Ambient occlusion", "/ao_enabled", Toggle),
                field(
                    "Direction X",
                    "/light_direction/0",
                    Number(f32::MIN, f32::MAX),
                ),
                field(
                    "Direction Y",
                    "/light_direction/1",
                    Number(f32::MIN, f32::MAX),
                ),
                field(
                    "Direction Z",
                    "/light_direction/2",
                    Number(f32::MIN, f32::MAX),
                ),
                field("Sun cookie", "/sun_cookie", Path),
                field("Tile size (m)", "/sun_cookie_size", Number(0.01, 100000.)),
            ],
        )
        .hint(note),
        Page::new(
            "Shadows",
            vec![
                field(
                    "Map size",
                    "/shadow_map_size",
                    Choice(&["512", "1024", "2048", "4096", "8192"]),
                ),
                field(
                    "Filter",
                    "/shadows/filter",
                    Choice(&["Hardware", "Gaussian", "Temporal"]),
                ),
                field("Depth bias", "/shadow_bias", Number(0., 0.5)),
                field("Distance (m)", "/shadows/distance", Number(1., 10000.)),
                field("Cascades", "/shadows/cascades", Integer(1, 4)),
                field(
                    "First cascade (m)",
                    "/shadows/first_cascade",
                    Number(0.1, 10000.),
                ),
                field("Cascade blend", "/shadows/cascade_blend", Number(0., 0.5)),
                field("Fade", "/shadows/fade", Number(0., 0.5)),
                field("Normal bias", "/shadows/normal_bias", Number(0., 10.)),
                field("Sun size (°)", "/shadows/sun_size", Number(0., 10.)),
                field("Contact shadows", "/shadows/contact", Toggle),
                field(
                    "Ray length (m)",
                    "/shadows/contact_length",
                    Number(0.01, 10.),
                ),
                field(
                    "Thickness (m)",
                    "/shadows/contact_thickness",
                    Number(0.001, 2.),
                ),
            ],
        ),
        Page::new(
            "Ray tracing",
            vec![
                field("Ray tracing", "/ray_tracing/enabled", Toggle),
                field(
                    "Mode",
                    "/ray_tracing/mode",
                    Choice(&["Hybrid", "PathTraced"]),
                ),
                field("Bounces", "/ray_tracing/bounces", Integer(1, 8)),
                field("Samples", "/ray_tracing/samples", Integer(1, 32)),
                field(
                    "Denoiser",
                    "/ray_tracing/denoiser",
                    Choice(&["Auto", "Restir", "Filter", "None"]),
                ),
                field(
                    "Distance (m)",
                    "/ray_tracing/gi_distance",
                    Number(1., 10000.),
                ),
                field("Paths per pixel", "/ray_tracing/paths", Integer(1, 16)),
            ],
        )
        .hint("Ray tracing requires a compatible GPU and can reduce frame rate."),
    ]
}

#[cfg(test)]
mod tests {
    use super::super::model::Sheet;
    use blockloom_core::{
        light2d::{Lighting2d, MAX_RAMP_KEYS},
        scene::Lighting,
    };
    use serde_json::{Value, json};

    fn edit(sheet: &mut Sheet, path: &str, text: &str) {
        for (i, page) in sheet.pages.iter().enumerate() {
            if let Some(j) = page.fields.iter().position(|p| p.path == path) {
                sheet.drafts[i][j] = text.into();
                return;
            }
        }
        panic!("missing property {path}")
    }

    #[test]
    fn shadow_controls_change_independently_within_runtime_limits() {
        let state = json!({"project":{"world":{"mode":"ThreeD"}}});
        let mut sheet = Sheet::new("editor.lighting", &state).unwrap();
        for (key, text, bad) in [
            ("normal_bias", "0.5", "11"),
            ("sun_size", "2", "-1"),
            ("contact_length", "3", "0.001"),
            ("contact_thickness", "0.25", "2.1"),
        ] {
            let path = format!("/shadows/{key}");
            edit(&mut sheet, &path, bad);
            assert!(sheet.data().is_err(), "{path}");
            edit(&mut sheet, &path, text);
        }
        edit(&mut sheet, "/shadows/contact", "true");
        let l: Lighting = serde_json::from_value(sheet.data().unwrap()).unwrap();
        assert_eq!((l.shadows.normal_bias, l.shadows.sun_size), (0.5, 2.));
        assert!(l.shadows.contact);
        assert_eq!(
            (l.shadows.contact_length, l.shadows.contact_thickness),
            (3., 0.25)
        );
        assert_eq!(l.light_direction, Lighting::default().light_direction);
    }

    #[test]
    fn ambient_keys_can_be_added_edited_and_removed_with_no_form_data_on_disk() {
        let mut state =
            json!({"project":{"world":{"mode":"TwoD","lighting2d":Lighting2d::default()}}});
        let mut sheet = Sheet::new("editor.lighting", &state).unwrap();
        assert_eq!(
            sheet.data().unwrap(),
            state["project"]["world"]["lighting2d"]
        );
        let mut i = 0;
        for page in &sheet.pages {
            for property in &page.fields {
                if property.path.starts_with("/_ramp/") {
                    i += 1;
                }
            }
        }
        assert_eq!(i, MAX_RAMP_KEYS * 4);
        for (index, hour, color, brightness) in [
            (0, "6", "#FFFFFF", "1.25"),
            (MAX_RAMP_KEYS - 1, "18", "#112233", "0.75"),
        ] {
            let base = format!("/_ramp/{index}");
            edit(&mut sheet, &format!("{base}/enabled"), "true");
            edit(&mut sheet, &format!("{base}/key/hour"), hour);
            edit(&mut sheet, &format!("{base}/key/color"), color);
            edit(&mut sheet, &format!("{base}/key/intensity"), brightness);
        }
        let data = sheet.data().unwrap();
        assert!(data.get("_ramp").is_none());
        let mut l: Lighting2d = serde_json::from_value(data.clone()).unwrap();
        l.normalize();
        assert_eq!(l.ramp.len(), 2);
        assert_eq!((l.ramp[1].hour, l.ramp[1].intensity), (18., 0.75));
        assert_eq!(l.ramp[1].color, "#112233");
        assert_eq!(l.ambient_at(6., true), [1.25; 3]);
        state["project"]["world"]["lighting2d"] = data.clone();
        let mut sheet = Sheet::new("editor.lighting", &state).unwrap();
        assert_eq!(sheet.data().unwrap(), data);
        edit(&mut sheet, "/_ramp/1/key/hour", "25");
        assert!(sheet.data().is_err());
        edit(&mut sheet, "/_ramp/1/key/hour", "19");
        edit(&mut sheet, "/_ramp/0/enabled", "false");
        let changed = sheet.data().unwrap();
        assert_eq!(
            changed["ramp"],
            json!([{"hour":19.,"color":"#112233","intensity":0.75}])
        );
        edit(&mut sheet, "/_ramp/1/enabled", "false");
        assert_eq!(sheet.data().unwrap()["ramp"], Value::Array(vec![]));
    }
}
