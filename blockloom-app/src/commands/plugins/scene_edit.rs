// A module may replace only its own singleton in the active scene.
use super::*;
use blockloom_core::{project::Actor, scene::Mode};

// Components can reject incompatible carriers without reading other plugins' data.
fn context(actor: &Actor, mode: Mode) -> Value {
    let components: Vec<_> = actor.components.iter().map(ActorComponent::name).collect();
    json!({"mode":mode,"placement":actor.placement(),"components":components})
}

#[derive(PartialEq)]
struct Source {
    project: String,
    scene: String,
    actor: String,
    hash: String,
    record: PluginRecord,
    context: Value,
}

fn source(s: &AppState, plugin: &str, name: &str) -> Result<Source, String> {
    if s.running || s.paused {
        return Err("Game is running: stop it before editing the scene".into());
    }
    let p = s.project().ok_or("No project: open a project first")?;
    let mut owners = p
        .actors
        .iter()
        .filter_map(|a| a.components.plugin_record(name).map(|r| (a, r)));
    let Some((actor, record)) = owners.next() else {
        return Err(format!(
            "Missing {name}: add it to one actor in the current scene"
        ));
    };
    if owners.next().is_some() {
        return Err(format!(
            "Multiple {name} owners: keep one in the current scene"
        ));
    }
    Ok(Source {
        project: p.id.clone(),
        scene: p.active_scene.clone(),
        actor: actor.id.clone(),
        hash: active(s)?.code_runtime(plugin)?.hash().into(),
        record: record.clone(),
        context: context(actor, p.active_scene().world.mode),
    })
}

pub(super) fn apply(
    state: &SharedState,
    app: &AppHandle,
    plugin: &str,
    component: &str,
    op: &str,
    mut args: Value,
    drag: Option<u64>,
) -> Result<Value, String> {
    let name = id::qualified(plugin, component);
    let before = {
        let s = lock(state)?;
        source(&s, plugin, &name)?
    };
    args["$source"] = json!({
        "actor": before.actor,
        "project": before.project,
        "scene": before.scene,
        "next_generation": uuid::Uuid::new_v4().simple().to_string(),
        "schema_version": before.record.schema_version,
        "payload": before.record.payload,
        "context": before.context,
    });
    let mut answer = with_module(state, app, plugin, |m| m.call_json(op, &args))?;
    if let Some(message) = answer["error"].as_str() {
        return Err(format!("{name}: {message}"));
    }
    let mut s = lock(state)?;
    if source(&s, plugin, &name)? != before {
        return Err("The scene changed: repeat the edit on the current selection".into());
    }
    if let Some(payload) = answer.as_object_mut().and_then(|o| o.remove("payload")) {
        if op == "edit.inspect" {
            return Err(
                "Read-only inspection: use a separate command to edit the component".into(),
            );
        }
        let record = make_record(active(&s)?, &name, Some(payload), false)?;
        if record != before.record {
            let session = drag.map(|id| EditSession::Comment {
                comment_id: format!(
                    "plugin-drag:{}:{}:{name}:{op}:{id}",
                    before.scene, before.actor
                ),
            });
            push_undo_for(&mut s, session);
            let actor = s
                .project_mut()
                .and_then(|p| p.actor_mut(&before.actor))
                .ok_or("Missing owner: reopen the scene")?;
            actor.components.insert(ActorComponent::Plugin { record });
            auto_save(&mut s);
            sync_runtime(&mut s);
            emit(app, &mut s);
        }
    }
    Ok(answer)
}

// A singleton's opaque data can also arrive through the inspector or disk.
pub(super) fn validate(active: &ActivePlugins, project: &Project) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for (_, plugin, command) in active.commands() {
        let CommandAction::EditSceneComponent { component, .. } = &command.action else {
            continue;
        };
        let name = id::qualified(plugin, component);
        if !seen.insert(name.clone()) {
            continue;
        }
        let mut module = None;
        for scene in &project.scenes {
            let mut owners = scene
                .actors
                .iter()
                .filter_map(|a| a.components.plugin_record(&name).map(|r| (a, r)));
            let Some((actor, record)) = owners.next() else {
                continue;
            };
            if owners.next().is_some() {
                return Err(format!(
                    "Multiple {name} owners in {}: keep one",
                    scene.name
                ));
            }
            if module.is_none() {
                module = Some(CodeModule::load(
                    &active.code_runtime(plugin)?,
                    env!("CARGO_PKG_VERSION"),
                )?);
            }
            let mut data = context(actor, scene.world.mode);
            data["type_id"] = json!(component);
            data["payload"] = record.payload.clone();
            data["schema_version"] = json!(record.schema_version);
            let answer = module
                .as_mut()
                .unwrap()
                .call_json("editor.validate", &data)?;
            if let Some(message) = answer["error"].as_str() {
                return Err(format!("{name} in {}: {message}", scene.name));
            }
            if answer["valid"] != true {
                return Err(format!(
                    "{name} in {}: repair its scene data before playing or exporting",
                    scene.name
                ));
            }
        }
    }
    Ok(())
}
