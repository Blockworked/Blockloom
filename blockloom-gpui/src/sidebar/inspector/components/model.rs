//! Keep the registry's shape and visibility rules. Give fixed arrays named axes.
use blockloom_core::{components::ActorComponent, registry, scene::Mode};
use blockstitch_view::property_form::{PropertyForm, shown};
use serde_json::{Value, json};

pub(super) const GROUPS: &[(&str, &[(&str, &str)])] = &[
    (
        "Level",
        &[
            ("Room", "Room"),
            ("Parallax", "Parallax"),
            ("EncounterZone", "Encounter zone"),
            ("Persist", "Persist across scenes"),
        ],
    ),
    (
        "Characters",
        &[
            ("Pathfinder", "Pathfinder"),
            ("Crossing", "Crossing"),
            ("MovingDeck", "Moving deck"),
            ("DeckStop", "Deck stop"),
            ("JobSpot", "Job spot"),
            ("Passage", "Narrow passage"),
        ],
    ),
    (
        "Lighting and sound",
        &[
            ("Light2d", "2D light"),
            ("Light", "Light"),
            ("Volume", "Environment volume"),
            ("Probe", "Light probe"),
            ("SoundZone", "Sound zone"),
        ],
    ),
    (
        "Motion and effects",
        &[
            ("Water", "Water"),
            ("Buoyancy", "Buoyancy"),
            ("Grabbable", "Grabbable in VR"),
            ("VrPlayer", "VR player"),
            ("VrSticks", "VR stick movement"),
            ("VrWorn", "Worn in VR"),
            ("Moisture", "Moisture"),
            ("Conveyor", "Conveyor belt"),
            ("Hazard", "Hurt volume"),
            ("Emitter", "Particle emitter"),
            ("Trail", "Trail"),
            ("Fracture", "Fracture"),
        ],
    ),
];

pub(super) fn available(tag: &str, three: bool) -> bool {
    match tag {
        "Light2d" | "Parallax" | "Conveyor" | "Hazard" => !three,
        "Light" | "Probe" | "Fracture" | "Grabbable" | "VrPlayer" | "VrSticks" | "VrWorn"
        | "Pathfinder" | "Crossing" | "MovingDeck" | "DeckStop" => three,
        _ => GROUPS.iter().flat_map(|g| g.1).any(|entry| entry.0 == tag),
    }
}

pub(in super::super) struct Spec {
    pub key: String,
    pub(super) multi: bool,
    pub(super) fields: Vec<Value>,
    pub(super) axes: Vec<String>,
}

impl Spec {
    pub fn new(tag: &str, three: bool) -> Self {
        let mode = if three { Mode::ThreeD } else { Mode::TwoD };
        let ty = registry::component_type(tag, mode).unwrap();
        if ty.fields.is_empty() {
            return Self {
                key: String::new(),
                multi: false,
                fields: vec![],
                axes: vec![],
            };
        }
        if ty.fields.len() > 1 {
            let mut fields: Vec<Value> = ty.fields.iter().map(|f| json!(f)).collect();
            let mut axes = vec![];
            adapt(&mut fields, &ty.default, "", &mut axes);
            for field in &mut fields {
                field["ui"]["advanced"] = false.into();
            }
            return Self {
                key: String::new(),
                multi: true,
                fields,
                axes,
            };
        }
        let wrapper = &ty.fields[0];
        let field = json!(wrapper);
        let mut fields = field["fields"].as_array().cloned().unwrap_or_default();
        let key = wrapper.name.clone();
        let mut axes = vec![];
        adapt(&mut fields, &ty.default[&key], "", &mut axes);
        fields.retain(|f| !(tag == "Room" && !three && f["name"] == "depth"));
        for field in &mut fields {
            label_field(field, tag, three);
        }
        Self {
            key,
            multi: false,
            fields,
            axes,
        }
    }

    /// A form about a struct that isn't a component, held under `key`.
    pub fn of<T: registry::Schema + serde::Serialize + Default>(key: &str) -> Self {
        let (fields, default) = registry::struct_type::<T>();
        let mut fields: Vec<Value> = fields.iter().map(|f| json!(f)).collect();
        let mut axes = vec![];
        adapt(&mut fields, &default, "", &mut axes);
        Self {
            key: key.into(),
            multi: false,
            fields,
            axes,
        }
    }

    pub(super) fn portal(rooms: &[(&str, &str)]) -> Self {
        use blockloom_core::tilemap::{ContinuousPortal, PortalMotion, RoomDoorway3};
        let mut spec = Self::of::<RoomDoorway3>("link");
        for field in &mut spec.fields {
            let (label, axes) = match field["name"].as_str() {
                Some("to") => {
                    field["type"] = "choice".into();
                    field["options"] = json!(rooms.iter().map(|(id, _)| id).collect::<Vec<_>>());
                    field["ui"]["option_labels"] = Value::Object(
                        rooms
                            .iter()
                            .map(|&(id, name)| (id.into(), name.into()))
                            .collect(),
                    );
                    ("Room B", None)
                }
                Some("size") => ("Opening", Some(["Width", "Height"])),
                Some("face") => ("Face A", None),
                Some("to_face") => ("Face B", None),
                Some("offset") => ("Offset A", Some(["First", "Second"])),
                Some("to_offset") => ("Offset B", Some(["First", "Second"])),
                _ => continue,
            };
            field["ui"]["label"] = label.into();
            if let Some(labels) = axes
                && let Some(parts) = field["fields"].as_array_mut()
            {
                for (axis, label) in parts.iter_mut().zip(labels) {
                    axis["ui"]["label"] = label.into();
                    axis["ui"]["unit"] = "m".into();
                }
            }
        }
        let mut turns = vec![
            json!({"name":"rotation","type":"vec3","ui":{"label":"Turn A"}}),
            json!({"name":"to_rotation","type":"vec3","ui":{"label":"Turn B"}}),
        ];
        adapt(
            &mut turns,
            &json!(ContinuousPortal::default()),
            "/continuous",
            &mut spec.axes,
        );
        for turn in &mut turns {
            for axis in turn["fields"].as_array_mut().unwrap() {
                axis["ui"]["unit"] = "°".into();
            }
        }
        let mut motion = vec![
            json!({"name":"period","type":"number","ui":{"label":"Period","unit":"s"}}),
            json!({"name":"velocity","type":"vec3","ui":{"label":"Velocity A"}}),
            json!({"name":"angular_velocity","type":"vec3","ui":{"label":"Angular velocity A"}}),
            json!({"name":"to_velocity","type":"vec3","ui":{"label":"Velocity B"}}),
            json!({"name":"to_angular_velocity","type":"vec3","ui":{"label":"Angular velocity B"}}),
        ];
        adapt(
            &mut motion,
            &json!(PortalMotion::default()),
            "/continuous/motion",
            &mut spec.axes,
        );
        for field in &mut motion {
            let unit = match field["name"].as_str() {
                Some("velocity" | "to_velocity") => "m/s",
                Some("angular_velocity" | "to_angular_velocity") => "°/s",
                _ => continue,
            };
            for axis in field["fields"].as_array_mut().unwrap() {
                axis["ui"]["unit"] = unit.into();
            }
        }
        turns.push(json!({"name":"moving","type":"bool","ui":{"label":"Move openings"}}));
        turns.push(json!({"name":"motion","type":"struct","fields":motion,
            "ui":{"label":"Prescribed motion","visible_when":{"field":"moving","equals":true}}}));
        spec.fields.push(json!({"name":"continuous","type":"struct",
            "ui":{"label":"Orientation and motion"},"fields":turns}));
        spec
    }

    pub fn display(&self, component: &Value) -> Value {
        let mut body = if self.multi {
            let mut map = serde_json::Map::new();
            for field in &self.fields {
                if let Some(name) = field["name"].as_str() {
                    map.insert(name.to_string(), component[name].clone());
                }
            }
            Value::Object(map)
        } else {
            component[&self.key].clone()
        };
        for path in &self.axes {
            if let Some(value) = body.pointer_mut(path)
                && let Some(items) = value.as_array()
            {
                *value = Value::Object(
                    items
                        .iter()
                        .enumerate()
                        .map(|(i, v)| (i.to_string(), v.clone()))
                        .collect(),
                );
            }
        }
        body
    }

    pub fn form(&self, component: &Value) -> PropertyForm {
        let mut form = PropertyForm::new(self.fields.clone(), self.display(component));
        form.label_width = 105.;
        form
    }

    pub fn record(&self, component: &Value, mut next: Value) -> Value {
        for path in &self.axes {
            if let Some(value) = next.pointer_mut(path)
                && let Some(items) = value.as_object()
            {
                *value = Value::Array(
                    (0..items.len())
                        .map(|i| value[i.to_string()].clone())
                        .collect(),
                );
            }
        }
        let mut record = component.clone();
        if self.multi {
            if let Some(obj) = next.as_object() {
                for (k, v) in obj {
                    record[k] = v.clone();
                }
            }
        } else {
            record[&self.key] = next;
        }
        record
    }
}

fn label_field(field: &mut Value, tag: &str, three: bool) {
    let name = field["name"].as_str().unwrap_or_default().to_owned();
    let unit = if three { "m" } else { "px" };
    let (label, units) = match (tag, name.as_str()) {
        ("Room", "size") => {
            if let Some(axes) = field["fields"].as_array_mut() {
                for (part, label) in axes.iter_mut().zip(["Width", "Height"]) {
                    part["ui"]["label"] = label.into();
                    part["ui"]["unit"] = unit.into();
                }
            }
            return;
        }
        ("Room", "depth") => ("Depth", unit),
        ("Room", "camera") => ("Limit camera", ""),
        ("Room", "stream") => ("Stream tiles", ""),
        ("Room", "blend") => ("Camera blend", "s"),
        ("Passage", "across") => ("Opening width", unit),
        ("Passage", "through") => ("Kept clear", unit),
        ("Parallax", "scroll") => ("Scroll rate", ""),
        ("Parallax", "wrap") => ("Repeat every", ""),
        ("Conveyor", "speed") => ("Belt speed", "px/s"),
        ("Hazard", "knockback") => ("Push speed", "px/s"),
        ("Hazard", "lift") => ("Upward share", ""),
        ("Hazard", "invulnerability") => ("Safe time", "s"),
        ("Hazard", "message") => ("Hit signal", ""),
        ("Light" | "Light2d", "range") => ("Range", unit),
        ("Light" | "Light2d", "kind") => ("Light type", ""),
        ("Light" | "Light2d", "inner_angle") => ("Inner cone", "°"),
        ("Light" | "Light2d", "outer_angle") => ("Outer cone", "°"),
        ("Light", "ies") => ("Light profile", ""),
        ("Light", "cookie") => ("Light pattern", ""),
        ("Probe", "grid") => ("Grid cells", ""),
        ("Volume" | "SoundZone", "half_extents") => ("Half size", ""),
        ("Volume" | "SoundZone", "blend_distance") => ("Blend range", unit),
        ("Volume" | "SoundZone", "radius") => ("Radius", unit),
        ("SoundZone", "muffle") => ("Muffling", ""),
        ("Moisture", "start") => ("Start wetness", ""),
        ("Moisture", "sprout_at") => ("Sprout level", ""),
        ("Moisture", "sprout_after") => ("Time to sprout", "s"),
        ("Trail", "interval") => ("Point interval", "s"),
        ("Trail", "life") | ("Emitter" | "Fracture", "lifetime") => ("Lifetime", "s"),
        ("Emitter", "rate") => ("Particles", "/s"),
        ("Emitter", "max") => ("Particle limit", ""),
        ("Emitter", "duration") => ("Duration", "s"),
        ("Fracture", "cells") => ("Pieces", ""),
        ("Fracture", "sleep_seconds") => ("Sleep after", "s"),
        ("Fracture", "pool_cap") => ("Piece limit", ""),
        _ => return,
    };
    field["ui"]["label"] = label.into();
    if !units.is_empty() {
        field["ui"]["unit"] = units.into();
    }
}

fn adapt(fields: &mut [Value], defaults: &Value, path: &str, axes: &mut Vec<String>) {
    for field in fields {
        super::super::label_choices(field);
        let name = field["name"].as_str().unwrap_or_default().to_owned();
        let value = &defaults[&name];
        let path = format!("{path}/{name}");
        match field["type"].as_str() {
            Some("struct") => {
                field["ui"]["advanced"] = true.into();
                if let Some(children) = field["fields"].as_array_mut() {
                    adapt(children, value, &path, axes);
                }
            }
            Some("text")
                if value
                    .as_str()
                    .is_some_and(|s| s.starts_with('#') && matches!(s.len(), 7 | 9)) =>
            {
                field["type"] = "color".into();
            }
            Some("list" | "vec3")
                if value.as_array().is_some_and(|a| (2..=4).contains(&a.len()))
                    && (field["type"] == "vec3"
                        || field["max_len"].as_u64()
                            == Some(value.as_array().unwrap().len() as u64)) =>
            {
                let mut parts = Vec::new();
                for (i, v) in value.as_array().unwrap().iter().enumerate() {
                    let mut part = if field["type"] == "vec3" {
                        json!({"type":"number"})
                    } else {
                        field["item"].clone()
                    };
                    part["name"] = i.to_string().into();
                    part["default"] = v.clone();
                    part["ui"]["label"] = ["X", "Y", "Z", "W"][i].into();
                    parts.push(part);
                }
                axes.push(path);
                field["type"] = "struct".into();
                field["fields"] = parts.into();
                field["ui"]["advanced"] = false.into();
            }
            _ => {}
        }
    }
}

// A late blur must not overwrite a newer sibling field or recreate a removed component.
pub(super) fn merge(current: &mut Value, before: &Value, after: &Value) -> Result<(), String> {
    if before == after
        || (before.is_number() && after.is_number() && shown(Some(before)) == shown(Some(after)))
    {
        return Ok(());
    }
    if let (Some(base), Some(next)) = (before.as_object(), after.as_object())
        && base.keys().eq(next.keys())
        && current.is_object()
    {
        for (key, value) in next {
            if value != &base[key] {
                merge(&mut current[key], &base[key], value)?;
            }
        }
    } else if let (Some(base), Some(next), Some(live)) =
        (before.as_array(), after.as_array(), current.as_array_mut())
        && base.len() == next.len()
        && live.len() == base.len()
    {
        for ((a, b), c) in base.iter().zip(next).zip(live) {
            merge(c, a, b)?;
        }
    } else if current == before || current == after {
        *current = after.clone();
    } else {
        return Err("Component changed: reopen its settings and try again".into());
    }
    Ok(())
}

pub(super) fn checked(record: Value) -> Result<ActorComponent, String> {
    let mut component: ActorComponent = serde_json::from_value(record)
        .map_err(|e| format!("Invalid component: check the edited field ({e})"))?;
    use ActorComponent::*;
    match &mut component {
        Room { room } => room.normalize(),
        Parallax { parallax } => parallax.normalize(),
        Light2d { light2d } => light2d.normalize(),
        Conveyor { conveyor } => conveyor.normalize(),
        Hazard { hazard } => hazard.normalize(),
        Water { water } => water.normalize(),
        Buoyancy { buoyancy } => buoyancy.normalize(),
        JobSpot { job_spot } => job_spot.normalize(),
        Passage { passage } => passage.normalize(),
        Pathfinder { pathfinder } => pathfinder.normalize(),
        Crossing { crossing } => crossing.normalize(),
        MovingDeck { moving_deck } => moving_deck.normalize(),
        DeckStop { deck_stop } => deck_stop.normalize(),
        Grabbable { grabbable } => grabbable.normalize(),
        VrPlayer { vr_player } => vr_player.normalize(),
        VrSticks { vr_sticks } => vr_sticks.normalize(),
        VrWorn { vr_worn } => vr_worn.normalize(),
        Moisture { moisture } => moisture.normalize(),
        SoundZone { zone } => zone.normalize(),
        EncounterZone { bounds, zone, .. } => {
            bounds.normalize();
            zone.normalize();
        }
        Emitter { emitter } => emitter.normalize(),
        Trail { trail } => trail.normalize(),
        Volume { volume } => {
            volume.weight = volume.weight.clamp(0., 1.);
            volume.radius = volume.radius.max(0.01);
            volume.blend_distance = volume.blend_distance.max(0.);
            for half in &mut volume.half_extents {
                *half = half.max(0.01);
            }
            volume.fog.normalize();
            volume.wind.normalize();
        }
        Camera { camera } => {
            camera.fov = camera.fov.clamp(1., 179.);
            camera.distance = camera.distance.max(0.);
        }
        Probe { probe } => {
            probe.falloff = probe.falloff.clamp(0., 1.);
            probe.resolution = probe.face_resolution();
            probe.grid = probe.bricks();
            probe.intensity = probe.intensity.max(0.);
        }
        _ => {}
    }
    Ok(component)
}
