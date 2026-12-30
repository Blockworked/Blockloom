//! The property blocks store registry paths. Use the Inspector's names in
//! the menu and derive legal literal values from that same field schema.
use super::{Choice, Names, Set, choice, colors, text};
use blockloom_core::components::ActorComponent;
use blockloom_plugin_api::schema::{FieldType, Schema};
use serde_json::{Value, json};
use std::sync::LazyLock;

fn component(tag: &str) -> &str {
    match tag {
        "Look" => "Appearance",
        "Render" => "Visibility and draw order",
        "Body" => "Physics body",
        "CharacterController" => "Character controller",
        "CharacterMotor" => "Character motor",
        "PlayerCamera" => "Player camera",
        "Light2d" => "2D light",
        "Volume" => "Environment volume",
        "SoundZone" => "Sound zone",
        "EncounterZone" => "Encounter zone",
        "Emitter" => "Particle emitter",
        "Hazard" => "Hurt volume",
        "JobSpot" => "Job spot",
        "Passage" => "Narrow passage",
        "MovingDeck" => "Moving deck",
        "DeckStop" => "Deck stop",
        "Place" => "Transform",
        _ => tag,
    }
}

pub(super) fn components(names: &Names, attach: bool) -> Vec<Choice> {
    let mut tags = names.groups.get("attached").cloned().unwrap_or_default();
    if attach {
        for tag in [
            "Look",
            "Render",
            "Body",
            "Joint",
            "Brain",
            "Camera",
            "Material",
            "Emitter",
            "Trail",
            "Animation",
        ] {
            tags.insert(tag.into());
        }
        tags.insert(if names.three_d { "Light" } else { "Sprite" }.into());
    }
    let mut items = tags
        .iter()
        .map(|tag| choice(tag, component(tag)))
        .collect::<Vec<_>>();
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items
}

fn field_label(path: &str) -> String {
    let Some((tag, rest)) = path.split_once('.') else {
        return path.into();
    };
    let field = match rest.split_once('.') {
        Some((key, field))
            if matches!(
                key,
                "visual" | "physics" | "controller" | "motor" | "placement"
            ) || key.replace('_', "").eq_ignore_ascii_case(tag) =>
        {
            field
        }
        _ => rest,
    };
    let label = match field {
        "lock_rotation" => "Keep upright".into(),
        "restitution" => "Bounce".into(),
        "fov" => "Field of view".into(),
        "coyote_time" => "Ledge grace".into(),
        _ => blockstitch_view::property_form::label_of(&json!({"name":field.replace('.', " / ")})),
    };
    format!("{} / {label}", component(tag))
}

pub(super) fn paths(fields: &Set, writing: bool) -> Vec<Choice> {
    fields
        .iter()
        .filter(|s| !writing || !s.starts_with("Place."))
        .map(|path| choice(path, &field_label(path)))
        .collect()
}

pub(super) fn prefill(names: &Names, config: &mut blockstitch_view::palette::Config) {
    let Some(fields) = names.properties.get(&names.selected) else {
        return;
    };
    let (path, value) = [
        ("Look.visual.color", "#4C97FF"),
        ("Render.visible", "true"),
        ("Body.physics.gravity_scale", "1"),
        ("Light.light.intensity", "800"),
    ]
    .into_iter()
    .find(|(path, _)| fields.contains(*path))
    .unwrap_or(("", ""));
    if let Some(fields) = config.prefabs.get_mut("Verb:set_property") {
        fields["args"][0]["value"] = path.into();
        fields["args"][2]["value"] = value.into();
    }
    if let Some(op) = config
        .extra_operators
        .iter_mut()
        .find(|op| op[0] == "VerbRead:property")
    {
        op[3][0]["value"] = path.into();
    }
}

pub(super) fn values(owner: &Value, names: &Names) -> Vec<Choice> {
    let key = text(&owner["args"][0]["value"]);
    let Some((tag, path)) = key.split_once('.') else {
        return vec![];
    };
    if key == "Body.physics.collision_layer" || key == "Body.physics.collision_mask" {
        return super::presets::layers(key.ends_with("mask"), &names.layers);
    }
    static ACTOR: LazyLock<FieldType> = LazyLock::new(ActorComponent::field_type);
    let root = json!({"component":tag});
    let parts = blockloom_core::registry::split_path(path);
    let mut ty = ACTOR.at_path(&parts, &root);
    if let Some(FieldType::Optional { inner }) = ty {
        ty = Some(inner);
    }
    match ty {
        Some(FieldType::Bool) => vec![choice("true", "On"), choice("false", "Off")],
        Some(FieldType::Color) => colors(),
        Some(FieldType::Choice { options, .. }) => options.iter().map(|v| choice(v, v)).collect(),
        _ if key.ends_with(".color") || key.ends_with(".tint") => colors(),
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::Inputs;
    use blockstitch_view::rows::Input;

    #[test]
    fn display_labels_keep_registry_keys_and_avoid_unwritable_transforms() {
        let inputs = Inputs::default();
        inputs.sync(
            &json!({"actors":[{"id":"player","name":"Hero","components":[
            {"component":"Place","placement":{"x":0}},
            {"component":"Look","visual":{"color":"#ffffff"}},
            {"component":"Render","visible":true}
        ]},{"id":"ground","name":"Ground"}]}),
            "player",
        );
        let mut config = blockstitch_view::palette::Config::default();
        config.prefabs.insert("Verb:set_property".into(),json!({
            "type":"Verb","verb":"set_property","args":[{"kind":"Text"},{"kind":"Text","value":"myself"},{"kind":"Text"}]
        }));
        config.extra_operators.push(
            json!(["VerbRead:property","any",2,[{"kind":"Text"},{"kind":"Text","value":"myself"}]]),
        );
        inputs.prefill(&mut config);
        let mut write = config.prefabs["Verb:set_property"].clone();
        assert_eq!(write["args"][0]["value"], "Look.visual.color");
        assert_eq!(
            config.extra_operators[0][3][0]["value"],
            "Look.visual.color"
        );
        let fields = inputs.choices(&write, Input::Slot("PluginArg:0"));
        assert!(fields.contains(&choice("Look.visual.color", "Appearance / Color")));
        assert!(!fields.iter().any(|row| row.value.starts_with("Place.")));
        assert_eq!(inputs.choices(&write, Input::Slot("PluginArg:2")), colors());
        write["args"][0]["value"] = "Render.visible".into();
        assert_eq!(
            inputs.choices(&write, Input::Slot("PluginArg:2")),
            vec![choice("true", "On"), choice("false", "Off")]
        );
        let parent = inputs.choices(&json!({"type":"SetParent"}), Input::Slot("ParentTarget"));
        assert_eq!(
            parent,
            vec![choice("", "detach from parent"), choice("Ground", "Ground")]
        );
        let attached = inputs.choices(&json!({"type":"DetachComponent"}), Input::Text("component"));
        assert!(attached.contains(&choice("Look", "Appearance")));
    }
}
