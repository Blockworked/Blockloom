use blockloom_core::{
    animation::{AnimationClip, AnimationSpec, AnimationState, LoopMode},
    assets::{self, AssetKind},
    material::Tilemap,
    scene::Visual,
    sprite2d::SpriteSpec,
};
use serde_json::{Value, json};

fn shape(old: &Value, shape: &str) -> Result<Value, String> {
    let color = old["color"]
        .as_str()
        .or(old["tint"].as_str())
        .unwrap_or("#4C97FF");
    Ok(match shape {
        "Rect" => json!({"shape":shape,"color":color,"size":[60,60]}),
        "Circle" => json!({"shape":shape,"color":color,"radius":30}),
        "Image" => json!({"shape":shape,"path":"","size":[80,80]}),
        "Cuboid" => json!({"shape":shape,"color":color,"size":[1,1,1]}),
        "Sphere" => json!({"shape":shape,"color":color,"radius":0.5}),
        "Capsule" => json!({"shape":shape,"color":color,"radius":0.4,"height":1}),
        "Plane" => json!({"shape":shape,"color":color,"size":[20,20]}),
        "Model" => json!({"shape":shape,"path":"","tint":color,"scale":[1,1,1],"animation":""}),
        "Tilemap" => json!({"shape":shape,"tilemap":Tilemap::default()}),
        _ => return Err("Unknown shape: choose an item from Shape".into()),
    })
}

fn path(text: &str, kind: AssetKind) -> Result<&str, String> {
    let text = text.trim();
    if text.is_empty()
        || (assets::normalize(text).as_deref() == Some(text) && assets::kind_of(text) == kind)
    {
        Ok(text)
    } else {
        Err(format!("Invalid path: choose a project {kind:?} file"))
    }
}

fn split(text: &str) -> impl Iterator<Item = &str> {
    text.split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn color(raw: &str) -> Result<Value, String> {
    let digits = raw.strip_prefix('#').unwrap_or(raw);
    if matches!(digits.len(), 3 | 4 | 6 | 8) && digits.bytes().all(|c| c.is_ascii_hexdigit()) {
        Ok(json!(format!("#{digits}")))
    } else {
        Err("Invalid color: enter a hex color such as #4C97FF".into())
    }
}

fn animation_change(
    spec: &mut AnimationSpec,
    key: &str,
    index: usize,
    name: &str,
) -> Result<(), String> {
    let clip = key.ends_with("clip");
    let taken = |name: &str| {
        if clip {
            spec.clips.iter().any(|c| c.name.eq_ignore_ascii_case(name))
        } else {
            spec.states
                .iter()
                .any(|s| s.name.eq_ignore_ascii_case(name))
        }
    };
    if key.starts_with("add_") {
        let base = if clip { "walk" } else { "idle" };
        let mut new = base.to_string();
        let mut counter = 2;
        while taken(&new) {
            new = format!("{base} {counter}");
            counter += 1;
        }
        if clip {
            let mut c = AnimationClip::new(new);
            c.loop_mode = LoopMode::Loop;
            spec.clips.push(c);
        } else {
            spec.states.push(AnimationState {
                name: new,
                clip: spec
                    .clips
                    .first()
                    .map(|c| c.name.clone())
                    .unwrap_or_default(),
                speed: 1.,
                next: String::new(),
                transitions: vec![],
                root_motion: false,
                blend: None,
            });
        }
        return Ok(());
    }
    let old = if clip {
        spec.clips.get(index).map(|c| &c.name)
    } else {
        spec.states.get(index).map(|s| &s.name)
    }
    .ok_or("Entry removed: choose another animation")?
    .clone();
    let remove = key.starts_with("delete_");
    if !remove && (name.is_empty() || (!old.eq_ignore_ascii_case(name) && taken(name))) {
        return Err("Name missing or taken: enter a unique name".into());
    }
    // State machines reference names, including blend spaces and transitions.
    let replace = |s: &mut String| {
        if s.eq_ignore_ascii_case(&old) {
            *s = name.into();
        }
    };
    if clip {
        if remove {
            spec.clips.remove(index);
        } else {
            spec.clips[index].name = name.into();
        }
        for state in &mut spec.states {
            replace(&mut state.clip);
            if let Some(space) = &mut state.blend {
                space.points.retain_mut(|p| {
                    replace(&mut p.clip);
                    !p.clip.is_empty()
                });
            }
        }
    } else {
        if remove {
            spec.states.remove(index);
        } else {
            spec.states[index].name = name.into();
        }
        replace(&mut spec.initial);
        for state in &mut spec.states {
            replace(&mut state.next);
            state.transitions.retain_mut(|t| {
                replace(&mut t.to);
                !t.to.is_empty()
            });
        }
    }
    Ok(())
}

pub(super) fn patch(name: &str, before: &Value, key: &str, value: &Value) -> Result<Value, String> {
    let text = value.as_str().unwrap_or_default().trim();
    if name == "Animation"
        && let Some(field) = key.strip_prefix("gait/")
    {
        return super::gait::patch(before, field, value);
    }
    if name == "Animation"
        && let Some(field) = key.strip_prefix("body/")
    {
        return super::body::patch(before, field, value);
    }
    let mut next = before.clone();
    if name == "Animation"
        && matches!(
            key,
            "add_clip" | "add_state" | "delete_clip" | "delete_state"
        )
    {
        let mut spec: AnimationSpec = serde_json::from_value(next).map_err(|e| e.to_string())?;
        animation_change(
            &mut spec,
            key,
            value.as_u64().unwrap_or_default() as usize,
            "",
        )?;
        return Ok(json!(spec));
    }
    if name == "Animation"
        && let Some(path) = key.strip_suffix("/name")
        && let Some((section, i)) = path.rsplit_once('/')
        && matches!(section, "/clips" | "/states")
    {
        let mut spec: AnimationSpec = serde_json::from_value(next).map_err(|e| e.to_string())?;
        animation_change(
            &mut spec,
            if section == "/clips" {
                "rename_clip"
            } else {
                "rename_state"
            },
            i.parse()
                .map_err(|_| "Invalid index: choose a clip or state")?,
            text,
        )?;
        return Ok(json!(spec));
    }
    if name == "Look" && key == "/shape" {
        return shape(before, text);
    }
    let slot = next
        .pointer_mut(key)
        .ok_or("Field removed: select this actor again")?;
    if value.as_f64().is_some_and(|n| !(n as f32).is_finite()) {
        return Err("Number out of range: enter a smaller number".into());
    }
    *slot = match key {
        "/path" if before["shape"] == "Model" => json!(path(text, AssetKind::Model)?),
        "/path" | "/palette" | "/stack/image" => json!(path(text, AssetKind::Image)?),
        "/rig" => json!(path(text, AssetKind::Text)?),
        "/slot_tints" => {
            let mut tints = vec![];
            for t in split(text) {
                let (slot, tint) = t
                    .split_once('=')
                    .filter(|(s, _)| !s.trim().is_empty())
                    .ok_or("Invalid tint: use cape=#FF0000")?;
                tints.push(json!({"slot":slot.trim(),"color":color(tint.trim())?}));
            }
            json!(tints)
        }
        _ if key.ends_with("/transitions") => json!(super::transitions::parse(text)?),
        "/color" | "/tint" | "/outline_color" => color(text)?,
        "/slice" if *value == true => {
            json!({"border":[8,8,8,8],"center":"Stretch","sides":"Stretch","max_corner_scale":1})
        }
        "/stack" if *value == true => json!({"image":"","layers":8,"offset":[0,1]}),
        "/slice" | "/stack" => Value::Null,
        _ if key.ends_with("/frames") => json!(
            split(text)
                .map(|p| path(p, AssetKind::Image))
                .collect::<Result<Vec<_>, _>>()?
        ),
        _ if key.ends_with("/sheet") => {
            if text.is_empty() {
                Value::Null
            } else {
                let mut sheet = if slot.is_object() {
                    slot.clone()
                } else {
                    json!({"columns":4,"rows":1,"first":0,"count":4})
                };
                sheet["image"] = json!(path(text, AssetKind::Image)?);
                sheet
            }
        }
        _ if key.ends_with("/markers") => {
            let mut markers = vec![];
            for item in split(text) {
                let (index, name) = item
                    .split_once(':')
                    .filter(|(_, s)| !s.trim().is_empty())
                    .ok_or("Invalid marker: use 2:step, 5:step")?;
                markers.push(json!({"frame":index.trim().parse::<usize>().map_err(|_|"Invalid marker: use a frame number")?,"name":name.trim()}));
            }
            json!(markers)
        }
        _ if key.ends_with("/durations") => {
            let mut durations = vec![];
            for item in split(text) {
                durations.push(
                    item.parse::<f32>()
                        .ok()
                        .filter(|n| n.is_finite() && *n >= 0.)
                        .ok_or("Invalid duration: enter seconds separated by commas")?,
                );
            }
            json!(durations)
        }
        _ if value.is_string() => json!(text),
        _ => value.clone(),
    };
    let invalid = |e: serde_json::Error| format!("Invalid field: {e}");
    Ok(match name {
        "Animation" => {
            let mut spec: AnimationSpec = serde_json::from_value(next).map_err(invalid)?;
            spec.normalize();
            json!(spec)
        }
        "Sprite" => {
            let mut spec: SpriteSpec = serde_json::from_value(next).map_err(invalid)?;
            spec.normalize();
            json!(spec)
        }
        "Look" => json!(serde_json::from_value::<Visual>(next).map_err(invalid)?),
        _ => return Err("Unknown component: select the actor again".into()),
    })
}
