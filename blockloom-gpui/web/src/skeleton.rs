//! Keep attachment names local to the tray. No file or URL is opened by a rig.
use blockloom_core::{
    animation::BlendSpace,
    project::Project,
    rig2d::{LocalPose, Rig},
};
use serde_json::{Value, json};
use std::{collections::HashMap, rc::Rc};
use wasm_bindgen::prelude::*;

pub(super) type Pose = Vec<[f32; 13]>;
pub(super) type Rigs = HashMap<String, Rc<Skeleton>>;
const INVALID: &str = "Unsupported skeleton: use a Spine or DragonBones region rig with up to 128 bones, 64 slots and 16 animations";

#[wasm_bindgen]
pub struct Skeleton {
    rig: Rig,
    images: Vec<String>,
}

fn image(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

// Reject mesh and deform data before the desktop parser allocates vertex buffers.
fn bounded(value: &Value, depth: usize) -> bool {
    depth <= 24
        && match value {
            Value::Object(map) => {
                map.len() <= 256
                    && map
                        .iter()
                        .all(|(k, v)| k.len() <= 128 && k != "vertices" && bounded(v, depth + 1))
            }
            Value::Array(a) => a.len() <= 2048 && a.iter().all(|v| bounded(v, depth + 1)),
            Value::Number(n) => n.as_f64().is_some_and(|n| n.abs() <= 1e6),
            Value::String(s) => s.len() <= 256,
            _ => true,
        }
}

impl Skeleton {
    fn parse(text: &str) -> Result<Self, JsValue> {
        if text.len() > 262144 {
            return Err(INVALID.into());
        }
        let raw: Value = serde_json::from_str(text).map_err(|_| INVALID)?;
        let (bones, slots) = match raw.get("armature") {
            Some(list) => (&list[0]["bone"], &list[0]["slot"]),
            None => (&raw["bones"], &raw["slots"]),
        };
        if !bounded(&raw, 0)
            || !bones.as_array().is_some_and(|a| a.len() <= 128)
            || !slots.as_array().is_some_and(|a| a.len() <= 64)
        {
            return Err(INVALID.into());
        }
        let rig = Rig::parse(text, "").map_err(|_| INVALID)?;
        let mut images: Vec<_> = rig
            .skins
            .iter()
            .flat_map(|s| s.attachments.iter())
            .map(|(_, a)| image(&a.image).to_owned())
            .collect();
        if images.len() > 256
            || rig.skins.len() > 16
            || rig.ik.len() > 32
            || rig.animations.len() > 16
            || rig.animations.iter().any(|a| {
                a.events.len() > 128 || a.duration > 60. || (a.duration > 0. && a.duration < 0.0001)
            })
        {
            return Err(INVALID.into());
        }
        images.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        images.dedup();
        if images.is_empty() || images.len() > 63 {
            return Err(INVALID.into());
        }
        Ok(Self { rig, images })
    }

    fn draw(&self, pose: &LocalPose, skin: &str) -> Pose {
        self.rig
            .solve(pose, skin, &[])
            .draws
            .into_iter()
            .filter_map(|draw| {
                let i = self.images.iter().position(|s| s == image(&draw.image))?;
                let t = draw.transform;
                let [r, g, b, a] = draw.color;
                let part = [
                    i as f32,
                    t.tx,
                    t.ty,
                    t.a,
                    t.b,
                    t.c,
                    t.d,
                    draw.size[0],
                    draw.size[1],
                    r,
                    g,
                    b,
                    a,
                ];
                part.iter()
                    .all(|n| n.is_finite() && n.abs() <= 1e6)
                    .then_some(part)
            })
            .collect()
    }

    pub(super) fn mix(&self, skin: &str, samples: &[(&str, f32, f32)], pin: bool) -> Pose {
        let mut result: Option<LocalPose> = None;
        let mut sum = 0.;
        for &(name, t, w) in samples {
            if w <= 0. {
                continue;
            }
            let next = self.rig.sample(self.rig.animation(name), t, pin);
            sum += w;
            result = Some(match result {
                Some(pose) => pose.blend(&next, w / sum),
                None => next,
            });
        }
        self.draw(&result.unwrap_or_else(|| self.rig.setup_pose()), skin)
    }

    pub(super) fn animation(&self, name: &str) -> Option<&blockloom_core::rig2d::RigAnimation> {
        self.rig.animation(name)
    }
}

#[wasm_bindgen]
impl Skeleton {
    #[wasm_bindgen(constructor)]
    pub fn new(text: &str) -> Result<Skeleton, JsValue> {
        Self::parse(text)
    }

    pub fn info(&self) -> String {
        let clips: Vec<_> = self
            .rig
            .animations
            .iter()
            .map(|a| json!({"name":a.name,"seconds":a.duration.max(0.016)}))
            .collect();
        let skins: Vec<_> = self.rig.skins.iter().map(|s| &s.name).collect();
        json!({"clips":clips,"images":self.images,"skins":skins,"setup":self.draw(&self.rig.setup_pose(),"")}).to_string()
    }

    pub fn pose(&self, skin: &str, samples: &str, pin: bool) -> Result<String, JsValue> {
        let samples: Vec<(String, f32, f32)> =
            serde_json::from_str(samples).map_err(|_| INVALID)?;
        if samples.len() > 16 {
            return Err(INVALID.into());
        }
        let borrowed: Vec<_> = samples
            .iter()
            .map(|(name, t, w)| (name.as_str(), *t, *w))
            .collect();
        Ok(json!(self.mix(skin, &borrowed, pin)).to_string())
    }
}

#[wasm_bindgen]
pub fn blend_weights(json: &str, x: f32, y: f32) -> Result<String, JsValue> {
    let space: BlendSpace = serde_json::from_str(json).map_err(|_| INVALID)?;
    if space.points.len() > 16 {
        return Err(INVALID.into());
    }
    Ok(json!(space.weights(x, y)).to_string())
}

pub(super) fn load(project: &Project) -> Result<Rigs, JsValue> {
    let entries = project
        .plugin_resources
        .iter()
        .find(|r| r.plugin == "com.blockworked.loom" && r.type_id == "Library");
    let mut rigs = Rigs::new();
    for actor in project.scenes.iter().flat_map(|s| &s.actors) {
        let Some(spec) = actor.components.animation() else {
            continue;
        };
        if spec.rig.is_empty() || rigs.contains_key(&spec.rig) {
            continue;
        }
        let data = &entries.ok_or(INVALID)?.payload[&spec.rig]["rig"];
        rigs.insert(
            spec.rig.clone(),
            Rc::new(Skeleton::parse(&data.to_string())?),
        );
    }
    Ok(rigs)
}
