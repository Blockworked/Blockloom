//! Controller and camera fields come from the same per-dimension registry as Qt.
use super::super::Command;
use blockloom_core::{registry, scene::Mode};
use blockstitch_view::property_form::PropertyForm;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::sidebar::inspector) enum Kind {
    Controller,
    Motor,
    Camera,
    PlayerCamera,
}

impl Kind {
    pub(in crate::sidebar::inspector) const ALL: [Self; 4] = [
        Self::Controller,
        Self::Motor,
        Self::Camera,
        Self::PlayerCamera,
    ];

    pub(in crate::sidebar::inspector) fn tag(self) -> &'static str {
        match self {
            Self::Controller => "CharacterController",
            Self::Motor => "CharacterMotor",
            Self::Camera => "Camera",
            Self::PlayerCamera => "PlayerCamera",
        }
    }

    pub(in crate::sidebar::inspector) fn label(self) -> &'static str {
        match self {
            Self::Controller => "Controller",
            Self::Motor => "Motor",
            Self::Camera => "Camera",
            Self::PlayerCamera => "Player camera",
        }
    }

    pub(in crate::sidebar::inspector) fn key(self) -> &'static str {
        match self {
            Self::Controller => "controller",
            Self::Motor => "motor",
            Self::Camera => "camera",
            Self::PlayerCamera => "player_camera",
        }
    }

    pub(in crate::sidebar::inspector) fn add(self, actor: &str, three_d: bool) -> Command {
        let mode = if three_d { Mode::ThreeD } else { Mode::TwoD };
        let mut component = json!(registry::default_component(self.tag(), mode).unwrap());
        match self {
            Self::Controller | Self::Motor => self.save(actor, &component[self.key()]),
            Self::Camera | Self::PlayerCamera => {
                if self == Self::Camera && !three_d {
                    component["camera"]["view"] = "Follow".into();
                    component["camera"]["offset"] = json!([0, 0, 0]);
                }
                (
                    "add_actor_component",
                    json!({"actorId":actor,"component":component}),
                )
            }
        }
    }

    pub(in crate::sidebar::inspector) fn save(self, actor: &str, spec: &Value) -> Command {
        match self {
            Self::Controller => (
                "set_character_controller",
                json!({"actorId":actor,"controller":spec}),
            ),
            Self::Motor => ("set_character_motor", json!({"actorId":actor,"motor":spec})),
            Self::Camera | Self::PlayerCamera => (
                "set_actor_component",
                json!({
                    "actorId":actor,"name":self.tag(),"component":{"component":self.tag(), (self.key()):spec}
                }),
            ),
        }
    }

    pub(in crate::sidebar::inspector) fn remove(self, actor: &str) -> Command {
        match self {
            Self::Controller => ("remove_character_controller", json!({"actorId":actor})),
            Self::Motor => ("remove_character_motor", json!({"actorId":actor})),
            Self::Camera | Self::PlayerCamera => (
                "remove_actor_component",
                json!({"actorId":actor,"name":self.tag()}),
            ),
        }
    }

    fn schema(self, three_d: bool) -> &'static [Value] {
        type Fields = HashMap<Kind, Vec<Value>>;
        static CACHE: [OnceLock<Fields>; 2] = [OnceLock::new(), OnceLock::new()];
        let fields = CACHE[usize::from(three_d)].get_or_init(|| {
            let mode = if three_d { Mode::ThreeD } else { Mode::TwoD };
            registry::component_types(mode)
                .into_iter()
                .filter_map(|c| {
                    let kind = Self::ALL.into_iter().find(|k| k.tag() == c.name)?;
                    let spec = c.fields.iter().find(|f| f.name == kind.key())?;
                    Some((kind, json!(spec)["fields"].as_array()?.clone()))
                })
                .collect()
        });
        fields[&self].as_slice()
    }

    pub(in crate::sidebar::inspector) fn form(self, spec: &Value, three_d: bool) -> PropertyForm {
        let mut fields = Vec::new();
        let mut values = spec.clone();
        for field in self.schema(three_d) {
            let key = field["name"].as_str().unwrap_or_default();
            let mut field = field.clone();
            match key {
                // Show one axis per line in the narrow inspector, writing just that
                // element so rounding a displayed sibling cannot change it.
                "center" | "offset" | "up" | "dead_zone" => {
                    let label = match key {
                        "center" => "Centre",
                        "offset" => "Eye",
                        "up" => "Up",
                        _ => "Dead zone",
                    };
                    for (i, axis) in
                        ["X", "Y", "Z"]
                            .iter()
                            .enumerate()
                            .take(if three_d { 3 } else { 2 })
                    {
                        let path = format!("/{key}/{i}");
                        values[&path] = spec[key][i].clone();
                        fields.push(json!({"name":path,"type":"number","ui":{"label":format!("{label} {axis}"),"advanced":key=="up"}}));
                    }
                    continue;
                }
                "layer" => {
                    field =
                        json!({"name":key,"type":"choice","options":(1..=32).collect::<Vec<_>>()})
                }
                "layer_overrides" if spec[key].is_null() => {
                    values[key] = json!({"include":0,"exclude":0,"priority":0});
                }
                "view" if !three_d => continue,
                "view" => {
                    field = json!({"name":key,"type":"choice","options":["Follow","FirstPerson","ThirdPerson"]})
                }
                "distance" if !three_d || spec["view"] != "ThirdPerson" => continue,
                "distance" => field["min"] = json!(0.01),
                "pitch" if !three_d || spec["view"] == "Follow" => continue,
                "fov" if !three_d => continue,
                "fov" => {
                    field["ui"]["label"] = "FOV (°)".into();
                    field["min"] = 1.into();
                    field["max"] = 179.into();
                }
                "detect_collisions" => field["ui"]["label"] = "Collisions".into(),
                "overlap_recovery" => field["ui"]["label"] = "Push out".into(),
                "min_move_distance" => field["ui"]["label"] = "Min. move".into(),
                "air_acceleration" => field["ui"]["label"] = "Air accel.".into(),
                "normalize_input" => field["ui"]["label"] = "Normalize".into(),
                "terminal_fall_speed" => field["ui"]["label"] = "Max fall".into(),
                "eye_follows_stance" => field["ui"]["label"] = "Crouch eye".into(),
                "look_ahead_smoothing" => field["ui"]["label"] = "Lead ease".into(),
                _ => {}
            }
            fields.push(field);
        }
        let mut form = PropertyForm::new(fields, values);
        form.label_width = 93.;
        form
    }
}
