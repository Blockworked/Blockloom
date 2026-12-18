//! Use desktop override paths and rebuilds against the web project's embedded actors.
use blockloom_core::{
    components::ActorComponent,
    prefab,
    project::{Actor, Project},
};
use serde_json::Value;
use std::collections::HashMap;
use wasm_bindgen::prelude::*;

const MISSING: &str = "Missing prefab: restore the asset or unpack this actor";
use super::DOCUMENT_BYTES as LIMIT;

// Component ids identify a particular instance, even when its properties match.
fn align_ids(source: &mut Actor, instance: &Actor, create: bool) {
    let parts = &instance.components;
    let mut colliders = parts.colliders();
    let mut constraints = parts.constraints();
    for part in source.components.iter_mut() {
        macro_rules! identity {
            ($part:expr, $own:expr) => {
                if let Some(own) = $own {
                    $part.id.clone_from(&own.id);
                } else if create {
                    $part.id = Default::default();
                }
            };
        }
        match part {
            ActorComponent::Rigidbody { rigidbody } => identity!(rigidbody, parts.rigidbody()),
            ActorComponent::Collider { collider } => identity!(collider, colliders.next()),
            ActorComponent::Constraint { constraint } => identity!(constraint, constraints.next()),
            ActorComponent::CharacterController { controller } => {
                identity!(controller, parts.character_controller())
            }
            ActorComponent::CharacterMotor { motor } => identity!(motor, parts.character_motor()),
            _ => {}
        }
    }
}

fn decode(value: &Value) -> Result<Actor, String> {
    let actor: Actor = serde_json::from_value(value.clone()).map_err(|_| MISSING)?;
    if prefab::link(&actor).is_some() {
        return Err("Nested prefab: use an unpacked actor".into());
    }
    Ok(actor)
}

pub(super) fn sync(project: &mut Project) -> Result<(), String> {
    let library = project
        .plugin_resources
        .iter()
        .find(|r| r.plugin == "com.blockworked.loom" && r.type_id == "Library");
    let mut sources = HashMap::new();
    for scene in &mut project.scenes {
        let mode = if scene.world.mode.is_3d() {
            "ThreeD"
        } else {
            "TwoD"
        };
        for actor in &mut scene.actors {
            let Some(link) = prefab::link(actor) else {
                continue;
            };
            let path = &link.source.path;
            let record = library.ok_or(MISSING)?;
            let item = &record.payload[path];
            if item["mode"] != mode {
                return Err("Prefab dimension mismatch: choose a prefab for this scene".into());
            }
            let source = match sources.entry(path.clone()) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => e.insert(decode(&item["prefab"])?),
            };
            align_ids(source, actor, false);
            let paths = prefab::differences(actor, source);
            if let Some(link) = prefab::link_mut(actor) {
                link.overrides = paths;
            }
        }
    }
    Ok(())
}

// A linked material and its override record must come from the same actor.
fn rebuild(actor: &mut Actor, source: &mut Actor) -> Result<(), String> {
    if let Some(link) = prefab::link_mut(actor)
        && link.overrides.iter().any(|p| p.starts_with("Material."))
    {
        link.overrides
            .extend(["Material.material".into(), "Material.source".into()]);
        link.overrides.sort();
        link.overrides.dedup();
    }
    align_ids(source, actor, true);
    *actor = prefab::rebuild(actor, source)?;
    Ok(())
}

#[wasm_bindgen]
pub fn edit_prefab(
    json: &str,
    actor_id: &str,
    action: &str,
    property: &str,
) -> Result<String, JsValue> {
    let mut project: Project = serde_json::from_str(json).map_err(|e| e.to_string())?;
    sync(&mut project)?;
    let mut source = project.actor(actor_id).ok_or(MISSING)?.clone();
    let path = prefab::link(&source).ok_or(MISSING)?.source.path.clone();
    let library = project
        .plugin_resources
        .iter_mut()
        .find(|r| r.plugin == "com.blockworked.loom" && r.type_id == "Library")
        .ok_or(MISSING)?;
    let item = &mut library.payload[&path]["prefab"];
    let mut old = decode(item)?;
    match action {
        "apply" => {
            source.components.remove("Prefab");
            source.components.set_placement(old.placement());
            source.name = old.name;
            source.id = old.id;
            // Keep f32 defaults in the same decimal form as a serialized actor.
            let body = serde_json::to_vec(&source).map_err(|e| e.to_string())?;
            *item = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
            let mut bytes = 0;
            for actor in project.scenes.iter_mut().flat_map(|s| &mut s.actors) {
                if actor.id == actor_id
                    || !prefab::link(actor).is_some_and(|l| l.source.path == path)
                {
                    continue;
                }
                rebuild(actor, &mut source)?;
                bytes += serde_json::to_vec(actor).map_err(|e| e.to_string())?.len();
                if bytes > LIMIT {
                    return Err(
                        "Scene data exceeds 8 MiB without media. Reduce the number of copies."
                            .into(),
                    );
                }
            }
        }
        "revert" => {
            let actor = project.actor_mut(actor_id).ok_or(MISSING)?;
            let link = prefab::link_mut(actor).ok_or(MISSING)?;
            if property.is_empty() {
                link.overrides.clear();
            } else if let Some(i) = link.overrides.iter().position(|p| p == property) {
                link.overrides.remove(i);
                if property.starts_with("Material.") {
                    link.overrides.retain(|p| !p.starts_with("Material."));
                }
            } else {
                return Err("Override changed: select it again".into());
            }
            rebuild(actor, &mut old)?;
        }
        _ => return Err("Select Apply or Revert".into()),
    }
    sync(&mut project)?;
    let saved = serde_json::to_string(&project).map_err(|e| e.to_string())?;
    if saved.len() > LIMIT {
        return Err("Scene data exceeds 8 MiB without media. Simplify the project.".into());
    }
    Ok(saved)
}
