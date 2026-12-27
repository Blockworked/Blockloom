//! Edit by cue ID so changing phase can reorder rows without redirecting a queued edit.
use blockloom_core::animation::{AnimationSpec, GaitSound, MAX_GAIT_SOUNDS};
use serde_json::{Value, json};

pub(super) fn can_add(state: &Value) -> bool {
    let blend = &state["blend"];
    blend["gait_sounds"].as_array().map_or(0, Vec::len) < MAX_GAIT_SOUNDS
        && blend["points"].as_array().is_some_and(|points| {
            points
                .iter()
                .any(|p| p["stride"].as_f64().is_some_and(|n| n > 0.))
        })
}

pub(super) fn patch(before: &Value, key: &str, value: &Value) -> Result<Value, String> {
    let missing = "Footstep removed: select the state again";
    let (index, field) = key.split_once('/').ok_or(missing)?;
    let index: usize = index.parse().map_err(|_| missing)?;
    let mut spec: AnimationSpec =
        serde_json::from_value(before.clone()).map_err(|e| e.to_string())?;
    let blend = spec
        .states
        .get_mut(index)
        .and_then(|s| s.blend.as_mut())
        .ok_or(missing)?;
    let file = || {
        value
            .as_str()
            .map(str::trim)
            .ok_or("Invalid footstep: choose a project audio file")
    };
    if field == "add" {
        if !can_add(&before["states"][index]) {
            return Err(format!(
                "Cannot add a footstep: use a strided blend with fewer than {MAX_GAIT_SOUNDS} steps"
            ));
        }
        let phase = blend.suggested_gait_phase();
        blend.gait_sounds.push(GaitSound {
            id: uuid::Uuid::new_v4().simple().to_string(),
            phase,
            sound: file()?.to_owned(),
        });
    } else {
        let cues = &mut blend.gait_sounds;
        let (key, id) = field.split_once('/').ok_or(missing)?;
        let i = cues.iter().position(|c| c.id == id).ok_or(missing)?;
        match key {
            "phase" => {
                cues[i].phase = value
                    .as_f64()
                    .map(|v| v as f32)
                    .filter(|n| (0.0..1.0).contains(n))
                    .ok_or("Invalid footstep phase: enter a fraction from 0 to below 1")?;
            }
            "sound" => {
                let path = file()?;
                if path.is_empty() {
                    cues.remove(i);
                } else {
                    cues[i].sound = path.to_owned();
                }
            }
            _ => return Err(missing.into()),
        }
    }
    if !blend.normalize_gait_sounds() {
        return Err("Invalid footstep: choose a project audio file".into());
    }
    Ok(json!(spec))
}

fn marker_sounds<'a>(body: &'a Value, marker: &'a str, out: &mut Vec<(&'a str, &'a str)>) {
    match body {
        Value::Array(items) => items.iter().for_each(|v| marker_sounds(v, marker, out)),
        Value::Object(item) => {
            if matches!(body["type"].as_str(), Some("PlaySound" | "PlaySoundAt"))
                && body["sound"]["kind"] == "Text"
                && let Some(file) = body["sound"]["value"].as_str()
            {
                out.push((marker, file.trim()));
            } else {
                item.values().for_each(|v| marker_sounds(v, marker, out));
            }
        }
        _ => {}
    }
}

fn uses_marker(animation: &Value, blend: &Value, marker: &str) -> bool {
    let Some(points) = blend["points"].as_array() else {
        return false;
    };
    let Some(clips) = animation["clips"].as_array() else {
        return false;
    };
    clips.iter().any(|clip| {
        let name = clip["name"].as_str().unwrap_or_default();
        points.iter().any(|p| {
            p["clip"]
                .as_str()
                .is_some_and(|c| c.eq_ignore_ascii_case(name))
        }) && clip["markers"].as_array().is_some_and(|markers| {
            markers.iter().any(|m| {
                marker.is_empty()
                    || m["name"]
                        .as_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case(marker))
            })
        })
    })
}

// Only warn on a matching literal sound in a marker strand on this actor.
pub(super) fn overlaps(state: &Value, animation: &Value) -> Vec<usize> {
    let Some(states) = animation["states"].as_array() else {
        return vec![];
    };
    let mut active = states
        .iter()
        .enumerate()
        .filter_map(|(index, state)| {
            let blend = &state["blend"];
            let cues = blend["gait_sounds"].as_array().filter(|v| !v.is_empty())?;
            Some((index, blend, cues))
        })
        .peekable();
    if active.peek().is_none() {
        return vec![];
    }
    let Some(actor) = state["project"]["actors"]
        .as_array()
        .and_then(|actors| actors.iter().find(|a| a["id"] == state["selected_actor"]))
    else {
        return vec![];
    };
    let mut bindings = Vec::new();
    for strand in actor["strands"].as_array().into_iter().flatten() {
        let body = &strand["instructions"];
        if body[0]["type"] == "WhenAnimationMarker" {
            let marker = body[0]["marker"].as_str().unwrap_or_default().trim();
            marker_sounds(body, marker, &mut bindings);
        }
    }
    active
        .filter_map(|(index, blend, cues)| {
            bindings
                .iter()
                .any(|&(marker, file)| {
                    cues.iter().any(|cue| cue["sound"] == file)
                        && uses_marker(animation, blend, marker)
                })
                .then_some(index)
        })
        .collect()
}
