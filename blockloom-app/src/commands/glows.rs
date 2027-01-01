//! What glows on luminous bodies, in the editor: every edit is one undo step of
//! the ordinary document, wherever it came from: the Glows panel, a drag in
//! the scene view, the shell or an assistant.

use super::{auto_save, emit, lock, push_undo, sync_runtime};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use blockloom_core::components::ActorComponent;
use blockloom_core::luminous::{EVENTS, GlowEvent, GlowKind, LuminousBody, STROKES, Stroke, place};
use blockloom_core::project::Actor;
use blockloom_core::scene::Visual;
use glam::{Quat, Vec3};
use serde_json::{Value, json};

const NO_PROJECT: &str = "No project is open: open or create one on the Dashboard";
const NO_ACTOR: &str = "There is no such actor in this scene";
const NO_BODY: &str =
    "That actor is no luminous body: add-glow makes one of an actor with a Sphere look";
const NO_GLOW: &str = "Nothing of that id or name glows there";

/// One undoable edit of a body. `change` works on a copy, so one that is
/// refused leaves nothing behind.
fn edit<T>(
    s: &mut AppState,
    id: &str,
    change: impl FnOnce(&mut Actor) -> Result<T, String>,
) -> Result<T, String> {
    if s.running {
        return Err("Stop the game first: what glows is changed while it stands still".into());
    }
    let project = s.project().ok_or(NO_PROJECT)?;
    let mut actor = project.actor(id).ok_or(NO_ACTOR)?.clone();
    let out = change(&mut actor)?;
    if let Some(body) = actor.components.luminous_mut() {
        body.normalize();
    }
    push_undo(s);
    if let Some(slot) = s.project_mut().and_then(|p| p.actor_mut(id)) {
        *slot = actor;
    }
    auto_save(s);
    sync_runtime(s);
    Ok(out)
}

fn event_of<'a>(actor: &'a mut Actor, glow: &str) -> Result<&'a mut GlowEvent, String> {
    let body = actor.components.luminous_mut().ok_or(NO_BODY)?;
    let id = body.event(glow).ok_or(NO_GLOW)?.id.clone();
    (body.events.iter_mut().find(|e| e.id == id)).ok_or_else(|| NO_GLOW.into())
}

fn room(body: &LuminousBody) -> Result<(), String> {
    if body.events.len() >= EVENTS {
        return Err(format!(
            "A body carries {EVENTS} glows at most: remove one, or give this one more strokes"
        ));
    }
    Ok(())
}

/// A name nothing else on the body has.
fn named(body: &LuminousBody, wanted: &str) -> String {
    let free = |name: &str| {
        body.events
            .iter()
            .all(|e| !e.name.eq_ignore_ascii_case(name))
    };
    let wanted = wanted.trim();
    if free(wanted) {
        return wanted.to_string();
    }
    (2..)
        .map(|n| format!("{wanted} {n}"))
        .find(|name| free(name))
        .unwrap_or_default()
}

/// `add-glow`: a glow of a kind, on a sphere that becomes a luminous body with
/// its first one.
pub(crate) fn add(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    kind: GlowKind,
    at: Option<[f32; 2]>,
    name: Option<String>,
) -> Result<Value, String> {
    let mut s = lock(state)?;
    let glow = edit(&mut s, &id, |actor| {
        if !matches!(actor.visual(), Some(Visual::Sphere { .. })) {
            return Err("Only a round body glows here: give the actor a Sphere look".into());
        }
        if actor.components.luminous().is_none() {
            actor.components.insert(ActorComponent::LuminousBody {
                body: Box::default(),
            });
        }
        let body = actor.components.luminous_mut().ok_or(NO_BODY)?;
        room(body)?;
        let mut event = kind.about(at.unwrap_or_default());
        event.id = body.new_id();
        event.name = named(body, name.as_deref().unwrap_or(&event.name));
        let glow = event.id.clone();
        body.events.push(event);
        Ok(glow)
    })?;
    emit(app, &mut s);
    Ok(json!({"glow": glow}))
}

/// `edit-glow`: changes the fields that are given and leaves the rest.
pub(crate) fn change(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    glow: String,
    change: Value,
) -> Result<(), String> {
    let Some(fields) = change.as_object() else {
        return Err("Say what to change as an object, such as {\"nits\": 50000}".into());
    };
    let mut s = lock(state)?;
    edit(&mut s, &id, |actor| {
        let event = event_of(actor, &glow)?;
        let mut whole = serde_json::to_value(&*event).map_err(|e| e.to_string())?;
        let known = serde_json::to_value(GlowEvent {
            cooling: vec![[0.0; 2]],
            ..GlowEvent::default()
        })
        .map_err(|e| e.to_string())?;
        for (key, value) in fields {
            if key == "id" {
                return Err("A glow keeps its id, which saves know it by".into());
            }
            let Some(usual) = known.get(key) else {
                let keys: Vec<_> = known
                    .as_object()
                    .into_iter()
                    .flat_map(|k| k.keys())
                    .collect();
                return Err(format!("A glow has no \"{key}\": it has {keys:?}"));
            };
            // A mark's fields change one by one too.
            if let (Some(into), Some(from)) = (usual.as_object(), value.as_object()) {
                for (key, value) in from {
                    if !into.contains_key(key) {
                        let keys: Vec<_> = into.keys().collect();
                        return Err(format!("A mark has no \"{key}\": it has {keys:?}"));
                    }
                    whole["mark"][key] = value.clone();
                }
            } else {
                whole[key] = value.clone();
            }
        }
        *event = serde_json::from_value(whole).map_err(|e| format!("That doesn't fit: {e}"))?;
        Ok(())
    })?;
    emit(app, &mut s);
    Ok(())
}

/// `remove-glow`.
pub(crate) fn remove(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    glow: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    edit(&mut s, &id, |actor| {
        let gone = event_of(actor, &glow)?.id.clone();
        let body = actor.components.luminous_mut().ok_or(NO_BODY)?;
        body.events.retain(|e| e.id != gone);
        Ok(())
    })?;
    emit(app, &mut s);
    Ok(())
}

/// `copy-glow`: another like it, which is then its own.
pub(crate) fn copy(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    glow: String,
) -> Result<Value, String> {
    let mut s = lock(state)?;
    let made = edit(&mut s, &id, |actor| {
        let mut event = event_of(actor, &glow)?.clone();
        let body = actor.components.luminous_mut().ok_or(NO_BODY)?;
        room(body)?;
        event.id = body.new_id();
        event.name = named(body, &event.name);
        let made = event.id.clone();
        body.events.push(event);
        Ok(made)
    })?;
    emit(app, &mut s);
    Ok(json!({"glow": made}))
}

/// `paint-glow`: one more stroke, as a drag in the scene view lays it.
pub(crate) fn paint(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    glow: String,
    stroke: Stroke,
) -> Result<(), String> {
    if stroke.points.is_empty() {
        return Err("A stroke needs a point: [[latitude, longitude], ...] in degrees".into());
    }
    let mut s = lock(state)?;
    edit(&mut s, &id, |actor| {
        let event = event_of(actor, &glow)?;
        if event.strokes.len() >= STROKES {
            return Err(format!("A glow holds {STROKES} strokes at most"));
        }
        event.strokes.push(stroke);
        Ok(())
    })?;
    emit(app, &mut s);
    Ok(())
}

/// A drag with the Glow tool ended.
pub(crate) fn shape_from_view(
    s: &mut AppState,
    id: &str,
    glow: &str,
    was: &[Stroke],
    strokes: Vec<Stroke>,
) -> Result<(), String> {
    if s.running {
        return Ok(());
    }
    edit(s, id, |actor| {
        let event = event_of(actor, glow)?;
        if event.strokes != was {
            return Err("The glow changed while it was being shaped: draw that again".into());
        }
        event.strokes = strokes;
        Ok(())
    })
}

/// `look-at-glow`: stands the scene view where somebody would see the body
/// from: out in space over a glow, or just before a place, through a lens long
/// enough to make something of it.
pub(crate) fn look(
    state: &SharedState,
    id: String,
    glow: Option<String>,
    from: Option<String>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let project = s.project().ok_or(NO_PROJECT)?;
    let actor = project.actor(&id).ok_or(NO_ACTOR)?;
    let body = actor.components.luminous().ok_or(NO_BODY)?;
    let Some(Visual::Sphere { radius, .. }) = actor.visual() else {
        return Err(NO_BODY.into());
    };
    let at = actor.components.placement();
    let radius = radius * Vec3::from(at.scale3()).abs().max_element();
    let center = Vec3::from(at.position);
    let (eye, fov) = match from.filter(|f| !f.is_empty()) {
        Some(from) => {
            let place = (project.actors.iter())
                .find(|a| a.id == from || a.name == from)
                .ok_or("There is no such place in this scene")?;
            let middle = Vec3::from(place.components.placement().position);
            // A little out from its middle, which may be indoors, and up.
            let out = (center - middle).with_y(0.0).normalize_or_zero();
            let reach = place
                .components
                .glow_site()
                .map_or(0.0, |s| s.radius * 0.25);
            let eye = middle + out * reach + Vec3::Y;
            let wide = 2.0 * (radius / (center - eye).length().max(radius * 1.01)).asin();
            (eye, Some((wide.to_degrees() * 2.5).clamp(4.0, 75.0)))
        }
        None => {
            let event = (glow.as_deref().and_then(|g| body.event(g))).or(body.events.first());
            let middle = event.map(|e| blockloom_core::luminous::Region::of(e).middle);
            let middle = middle.unwrap_or_else(|| place([0.0, 0.0])).as_vec3();
            let turn = s.scene_view.glow.clock.unwrap_or(0.0);
            let turn = body.turned(turn).unwrap_or(0.0).to_radians() as f32;
            let [x, y, z] = at.rotation.map(f32::to_radians);
            let rest = Quat::from_euler(glam::EulerRot::XYZ, x, y, z);
            let out = rest * Quat::from_rotation_y(turn) * middle;
            (center + out * radius * 3.6, None)
        }
    };
    let message = blockloom_protocol::EditorMessage::SceneLook {
        from: eye.to_array(),
        at: center.to_array(),
        fov,
    };
    if let Some(runtime) = s.runtime.as_mut()
        && !runtime.send(&message)
    {
        s.runtime = None;
    }
    Ok(())
}
