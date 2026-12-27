//! Joint measurements describe one completed physics step. Recheck both ends
//! and the support revision before exposing contact to block scripts.

use super::{AssemblyJoint, Authority, name};
use crate::World;
use blockloom_plugin_sdk::{Value, json};

fn current(world: &World, id: u64, endpoint: &Value, tick: u64) -> bool {
    world.assemblies.get(&id).is_some_and(|body| {
        endpoint["body"] == name(id)
            && endpoint["incarnation"] == body.incarnation
            && endpoint["shape_revision"] == body.shape_revision
            && (body.authority != Authority::Dynamic || body.solver_tick == tick)
    })
}

pub(super) fn agrees(world: &World, joint: &AssemblyJoint, state: &Value) -> bool {
    let Some(tick) = state["tick"].as_u64() else {
        return false;
    };
    tick != 0
        && state["a"]["socket"] == joint.socket_a
        && state["b"]["socket"] == joint.socket_b
        && current(world, joint.a, &state["a"], tick)
        && current(world, joint.b, &state["b"], tick)
}

fn support(world: &World, contact: &Value, tick: u64) -> Option<String> {
    let name = contact["body"].as_str()?;
    let incarnation = contact["incarnation"].as_u64()?;
    let revision = contact["shape_revision"].as_u64()?;
    let generation = contact["collider_generation"].as_u64()?;
    if let Some(id) = name.strip_prefix("assembly/") {
        if !current(world, id.parse().ok()?, contact, tick) {
            return None;
        }
    } else {
        let mut parts = name.strip_prefix("chunk/")?.split('/');
        let mut next = || parts.next()?.parse::<i32>().ok();
        let tile = [next()?, next()?, next()?];
        if world.tile_shape_revs.get(name) != Some(&revision)
            || !world.coverage.accepts_contact(tile, incarnation, revision)
        {
            return None;
        }
    }
    Some(format!("{name}:{incarnation}:{revision}:{generation}"))
}

pub(crate) fn read(world: &World, joint_name: &str, end: &str) -> Value {
    let reading = world
        .joints
        .values()
        .find(|j| j.name == joint_name)
        .and_then(|joint| {
            world
                .joint_status
                .get(&joint.id)
                .filter(|s| joint.enabled && s["enabled"] == true && agrees(world, joint, s))
        });
    let state = reading.unwrap_or(&Value::Null);
    let tick = state["tick"].as_u64().unwrap_or(0);
    let contact = &state[end]["support"];
    let key = support(world, contact, tick);
    let hit = if key.is_some() { contact } else { &Value::Null };
    let val = |v: &Value| v.as_f64().unwrap_or(0.);
    json!({"value":{
        "ready":reading.is_some(), "tick":tick,
        "position":val(&state["position"]),"speed":val(&state["speed"]),
        "force":val(&state["force"]), "torque":val(&state["torque"]),
        "support":key.unwrap_or_default(), "body":hit["body"].as_str().unwrap_or(""),
        "impulse":val(&hit["impulse"]),
        "x":val(&hit["point"][0]),"y":val(&hit["point"][1]),"z":val(&hit["point"][2]),
        "local_x":val(&hit["local"][0]),"local_y":val(&hit["local"][1]),"local_z":val(&hit["local"][2]),
        "nx":val(&hit["normal"][0]),"ny":val(&hit["normal"][1]),"nz":val(&hit["normal"][2]),
    }})
}
