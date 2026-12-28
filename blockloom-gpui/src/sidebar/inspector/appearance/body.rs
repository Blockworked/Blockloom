//! A model's body parts, named once: the bones its looks, holds, planted feet
//! and layers go by. Picked from the model's own bones where its file is here.
use blockloom_core::{animation::AnimationSpec, skeleton::Skeleton};
use serde_json::{Value, json};
use std::{path::PathBuf, rc::Rc, time::SystemTime};

/// Each part that is one bone: its field and its label.
pub(super) const PARTS: [(&str, &str); 6] = [
    ("head", "Head"),
    ("left_eye", "Left eye"),
    ("right_eye", "Right eye"),
    ("left_hand", "Left hand"),
    ("right_hand", "Right hand"),
    ("hips", "Hips"),
];

/// Numbers: field, label, unit and largest value.
pub(super) const NUMBERS: [(&str, &str, &str, f64); 4] = [
    ("look_limit", "Head turns", "°", 180.),
    ("eye_limit", "Eyes turn", "°", 90.),
    ("head_share", "Head share", "", 1.),
    ("foot_height", "Ankle height", "m", 1.),
];

/// The bones of the model file shown last, read again when it changes.
#[derive(Default)]
pub(super) struct Bones {
    file: Option<(PathBuf, Option<SystemTime>)>,
    model: Option<Rc<Skeleton>>,
}

impl Bones {
    pub(super) fn of(&mut self, folder: &str, look: &Value) -> Option<Rc<Skeleton>> {
        let path = look["path"].as_str().filter(|_| look["shape"] == "Model")?;
        let file = blockloom_core::assets::resolve(folder.as_ref(), path)?;
        let stamp = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        let file = Some((file, stamp));
        if self.file != file {
            let model = file.as_ref().map(|(path, _)| Skeleton::bones_in(path));
            self.model = model.and_then(Result::ok).map(Rc::new);
            self.file = file;
        }
        self.model.clone()
    }
}

/// The named parts as the inspector's rows hold them.
pub(super) fn value(animation: &Value, field: &str) -> Value {
    let ik = &animation["ik"];
    if field == "feet" {
        let feet = ik["feet"].as_array().into_iter().flatten();
        let feet: Vec<_> = feet.filter_map(Value::as_str).collect();
        return json!(feet.join(", "));
    }
    let known = json!(blockloom_core::animation::ModelIk::default());
    match (&ik[field], &known[field]) {
        (Value::Null, Value::Null) => match field {
            "eye_limit" => json!(blockloom_core::animation::ModelIk::default().eye_limit),
            "head_share" => json!(blockloom_core::animation::ModelIk::default().head_share),
            _ => json!(""),
        },
        (Value::Null, usual) => usual.clone(),
        (set, _) => set.clone(),
    }
}

pub(super) fn patch(before: &Value, field: &str, value: &Value) -> Result<Value, String> {
    let mut spec: AnimationSpec =
        serde_json::from_value(before.clone()).map_err(|e| e.to_string())?;
    let mut ik = json!(spec.ik.take().unwrap_or_default());
    let text = value.as_str().unwrap_or_default();
    ik[field] = if field == "feet" {
        json!(text.split(',').map(str::trim).collect::<Vec<_>>())
    } else if PARTS.iter().any(|(part, _)| *part == field) || field == "plant" {
        json!(text.trim())
    } else {
        let max = NUMBERS
            .iter()
            .find(|(number, ..)| *number == field)
            .ok_or("Unknown body part: select the actor again")?
            .3;
        let number = value.as_f64().filter(|n| (0. ..=max).contains(n));
        json!(number.ok_or_else(|| format!("Number out of range: enter 0 to {max}"))?)
    };
    let ik: blockloom_core::animation::ModelIk =
        serde_json::from_value(ik).map_err(|e| format!("Invalid field: {e}"))?;
    spec.ik = Some(ik);
    spec.normalize();
    // Nothing named and nothing changed is no body at all.
    if spec.ik == Some(Default::default()) {
        spec.ik = None;
    }
    Ok(json!(spec))
}

/// What the model can't do with the names it has.
pub(super) fn problems(model: Option<&Skeleton>, animation: &Value) -> Vec<String> {
    let ik = serde_json::from_value(animation["ik"].clone()).ok();
    match (model, ik) {
        (Some(model), Some(ik)) => model.check(&ik),
        _ => vec![],
    }
}
