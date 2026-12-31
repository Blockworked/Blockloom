use super::Tab;
use blockstitch_view::property_form::PropertyForm;
use serde_json::{Value, json};

struct Fields<'a> {
    source: &'a Value,
    schema: Vec<Value>,
    values: Value,
}

impl Fields<'_> {
    fn field(&mut self, path: &str, label: &str, kind: &str) -> &mut Value {
        self.values[path] = self.source.pointer(path).cloned().unwrap_or_default();
        self.schema
            .push(json!({"name":path,"type":kind,"ui":{"label":label}}));
        self.schema.last_mut().unwrap()
    }

    fn choice(&mut self, path: &str, label: &str, options: Value) {
        self.field(path, label, "choice")["options"] = options;
    }

    fn look(&mut self, three: bool) {
        let shapes = if three {
            json!(["Cuboid", "Sphere", "Capsule", "Plane", "Model", "Tilemap"])
        } else {
            json!(["Rect", "Circle", "Image", "Tilemap"])
        };
        let shape = self.field("/shape", "Shape", "choice");
        shape["options"] = shapes;
        shape["ui"]["option_labels"] =
            json!({"Rect":"Rectangle","Cuboid":"Box","Tilemap":"Tile map"});
        let look = self.source;
        let model = look["shape"] == "Model";
        if look["path"].is_string() {
            self.field("/path", if model { "Model" } else { "Image" }, "string");
        }
        for (key, label) in [
            ("/color", "Color"),
            ("/tint", "Tint"),
            ("/animation", "Animation"),
        ] {
            if look.pointer(key).is_some() {
                self.field(
                    key,
                    label,
                    if key == "/animation" {
                        "string"
                    } else {
                        "color"
                    },
                );
            }
        }
        for (key, label) in [
            ("/radius", "Radius"),
            ("/height", "Height"),
            ("/size/0", "Width"),
            (
                "/size/1",
                if look["shape"] == "Plane" {
                    "Depth"
                } else {
                    "Height"
                },
            ),
            ("/size/2", "Depth"),
            ("/scale/0", "Scale X"),
            ("/scale/1", "Scale Y"),
            ("/scale/2", "Scale Z"),
        ] {
            if look.pointer(key).is_some() {
                let field = self.field(key, label, "number");
                if !model {
                    field["ui"]["unit"] = if three { "m" } else { "px" }.into();
                    field["min"] = json!(0.001);
                }
            }
        }
    }

    fn sprite(&mut self) {
        self.field("/flip_x", "Flip X", "bool");
        self.field("/flip_y", "Flip Y", "bool");
        let order = self.field("/order", "Order", "int");
        order["min"] = json!(-40);
        order["max"] = json!(40);
        self.field("/y_sort", "Y-sort", "bool");
        self.field("/casts_shadow", "Cast shadow", "bool");
        self.field("/glow", "Glow", "number")["min"] = json!(0);
        self.field("/outline_width", "Outline px", "number")["min"] = json!(0);
        self.field("/outline_color", "Outline color", "color");
        self.field("/palette", "Palette", "string");
        self.field("/palette_index", "Palette row", "int")["min"] = json!(0);
        self.field("/slice", "9-slice", "bool");
        self.values["/slice"] = json!(self.source["slice"].is_object());
        if self.source["slice"].is_object() {
            for (i, label) in ["Left", "Right", "Top", "Bottom"].into_iter().enumerate() {
                self.field(&format!("/slice/border/{i}"), label, "number")["min"] = json!(0);
            }
            self.choice("/slice/center", "Center", json!(["Stretch", "Tile"]));
            self.choice("/slice/sides", "Sides", json!(["Stretch", "Tile"]));
            self.field("/slice/max_corner_scale", "Corner scale", "number")["min"] = json!(0.001);
        }
        self.field("/stack", "Stack", "bool");
        self.values["/stack"] = json!(self.source["stack"].is_object());
        if self.source["stack"].is_object() {
            self.field("/stack/image", "Slices", "string");
            self.field("/stack/layers", "Layers", "int")["min"] = json!(1);
            self.field("/stack/offset/0", "Step X", "number");
            self.field("/stack/offset/1", "Step Y", "number");
        }
    }

    fn animation(&mut self, tab: Tab, index: usize, three: bool) {
        let spec = self.source;
        let names = |kind: &str| {
            spec[kind]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| v["name"].clone())
                .collect::<Vec<_>>()
        };
        let optional =
            |kind: &str| Value::Array(std::iter::once(json!("")).chain(names(kind)).collect());
        let state = tab == Tab::States;
        let kind = if state { "states" } else { "clips" };
        if state {
            self.choice("/initial", "Starts in", optional("states"));
            self.field("/crossfade", "Crossfade s", "number")["min"] = json!(0);
        } else if !three {
            self.field("/rig", "Rig", "string");
            if spec["rig"].as_str().is_some_and(|s| !s.is_empty()) {
                self.field("/skin", "Skin", "string");
                self.field("/slot_tints", "Slot tints", "string");
                let tints = spec["slot_tints"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|t| {
                        format!(
                            "{}={}",
                            t["slot"].as_str().unwrap_or_default(),
                            t["color"].as_str().unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                self.values["/slot_tints"] = json!(tints);
            }
        }
        let item = &spec[kind][index];
        if item.is_null() {
            return;
        }
        self.choice(
            "select",
            if state { "State" } else { "Clip" },
            json!(names(kind)),
        );
        self.values["select"] = item["name"].clone();
        let key = |field: &str| format!("/{kind}/{index}/{field}");
        self.field(&key("name"), "Name", "string");
        if state {
            self.choice(&key("clip"), "Clip", optional("clips"));
            self.field(&key("speed"), "Speed", "number")["min"] = json!(0);
            self.choice(&key("next"), "Next state", optional("states"));
            self.field(&key("root_motion"), "Root motion", "bool");
            self.field(&key("transitions"), "Transitions", "string");
            let rules: Vec<blockloom_core::animation::Transition> =
                serde_json::from_value(item["transitions"].clone()).unwrap_or_default();
            self.values[key("transitions")] = json!(super::transitions::format(&rules));
            if let Some(cues) = item["blend"]["gait_sounds"].as_array() {
                for (i, cue) in cues.iter().enumerate() {
                    let Some(id) = cue["id"].as_str() else {
                        continue;
                    };
                    let sound = format!("gait/{index}/sound/{id}");
                    let phase = format!("gait/{index}/phase/{id}");
                    self.field(&sound, &format!("Step {}", i + 1), "string");
                    self.field(&phase, &format!("Phase {}", i + 1), "number");
                    self.values[sound] = cue["sound"].clone();
                    self.values[phase] = cue["phase"].clone();
                }
            }
            return;
        }
        self.field(&key("fps"), "FPS", "number")["min"] = json!(0.1);
        self.choice(
            &key("loop_mode"),
            "Playback",
            json!(["Once", "Loop", "PingPong"]),
        );
        if three || spec["rig"].as_str().is_some_and(|s| !s.is_empty()) {
            self.field(&key("rig_animation"), "Track", "string");
        }
        if three {
            self.field(&key("seconds"), "Seconds", "number")["min"] = json!(0);
        } else {
            let sheet = &item["sheet"];
            self.field(&key("sheet"), "Sheet", "string");
            self.values[key("sheet")] = json!(sheet["image"].as_str().unwrap_or_default());
            if sheet.is_object() {
                for (path, label, min) in [
                    ("sheet/columns", "Columns", 1),
                    ("sheet/rows", "Rows", 1),
                    ("sheet/first", "First cell", 0),
                    ("sheet/count", "Count", 1),
                ] {
                    self.field(&key(path), label, "int")["min"] = json!(min);
                }
            } else {
                self.field(&key("frames"), "Frames", "string");
                self.values[key("frames")] = json!(
                    item["frames"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            self.field(&key("durations"), "Seconds", "string");
            self.values[key("durations")] = json!(
                item["durations"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_f64)
                    .map(|n| (n as f32).to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        self.field(&key("markers"), "Markers", "string");
        self.values[key("markers")] = json!(
            item["markers"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| format!("{}:{}", m["frame"], m["name"].as_str().unwrap_or_default()))
                .collect::<Vec<_>>()
                .join(", ")
        );
        self.field(&key("motion/0"), "Motion X", "number");
        self.field(&key("motion/1"), "Motion Y", "number");
    }
}

/// The Body tab: each part picked from the model's bones, or typed when the
/// file can't be read here.
pub(super) fn body(source: &Value, bones: &[String]) -> PropertyForm {
    let mut fields = Fields {
        source,
        schema: vec![],
        values: json!({}),
    };
    if !source.is_null() {
        let key = |field: &str| format!("body/{field}");
        for (field, label) in super::body::PARTS {
            let now = super::body::value(source, field);
            if bones.is_empty() {
                fields.field(&key(field), label, "string");
            } else {
                // A bone the model lost still shows, so it can be changed.
                let known = |bone: &String| now.as_str().is_some_and(|n| bone == n);
                let lost = (now != "" && !bones.iter().any(known)).then(|| now.clone());
                let options = std::iter::once(json!(""))
                    .chain(lost)
                    .chain(bones.iter().map(|bone| json!(bone)));
                fields.choice(&key(field), label, options.collect());
            }
            fields.values[key(field)] = now;
        }
        fields.field(&key("feet"), "Feet", "string");
        fields.values[key("feet")] = super::body::value(source, "feet");
        for (field, label, unit, max) in super::body::NUMBERS {
            let row = fields.field(&key(field), label, "number");
            row["min"] = json!(0);
            row["max"] = json!(max);
            if !unit.is_empty() {
                row["ui"]["unit"] = json!(unit);
            }
            fields.values[key(field)] = super::body::value(source, field);
        }
        let plants = json!(["Follow", "PhaseGated", "Locked"]);
        fields.choice(&key("plant"), "Feet hold", plants);
        fields.values[key("plant")] = super::body::value(source, "plant");
    }
    let mut form = PropertyForm::new(fields.schema, fields.values);
    form.label_width = 86.;
    form
}

pub(super) fn checkpoint_shape(source: &Value) -> PropertyForm {
    let mut form = build(Tab::Look, source, 0, false);
    for field in &mut form.fields {
        if field["name"] == "/shape" {
            field["options"] = json!(["Rect", "Circle"]);
        }
    }
    form
}

pub(super) fn build(tab: Tab, source: &Value, index: usize, three: bool) -> PropertyForm {
    let mut fields = Fields {
        source,
        schema: vec![],
        values: json!({}),
    };
    if !source.is_null() {
        match tab {
            Tab::Look => fields.look(three),
            Tab::Sprite => fields.sprite(),
            Tab::Clips | Tab::States => fields.animation(tab, index, three),
            Tab::Body => return body(source, &[]),
        }
    }
    let mut form = PropertyForm::new(fields.schema, fields.values);
    form.label_width = 86.;
    form
}
