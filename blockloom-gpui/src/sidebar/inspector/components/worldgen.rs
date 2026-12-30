//! What a World generator grew last, over its form, and growing it again.

use super::super::{Inspector, Kit};
use super::action;
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

/// One line on what stands in the scene.
pub(super) fn status(spec: &Value) -> String {
    let grown = &spec["grown"];
    if spec["graph"].as_str().unwrap_or_default().is_empty() {
        return "Pick a graph to grow, or make one in the World generation panel.".into();
    }
    if grown.is_null() {
        return "Not grown yet.".into();
    }
    let seed = |v: &Value| v["seed"].as_i64().unwrap_or(0);
    let made = grown["made"].as_array().into_iter().flatten();
    // The ground's own meshes aren't things on it.
    let ground = |m: &&Value| m["key"].as_str().is_some_and(|k| k.starts_with("ground/"));
    let made: Vec<&Value> = made.filter(|m| !ground(m)).collect();
    let yours = made.iter().filter(|m| m["yours"] == true).count();
    let mut line = format!("Grown from seed {}", seed(grown));
    match made.len() - yours {
        0 => {}
        1 => line.push_str(", with one thing built on it"),
        n => line.push_str(&format!(", with {n} things built on it")),
    }
    if yours > 0 {
        line.push_str(&format!("; {yours} more stay as you changed them"));
    }
    line.push('.');
    if seed(grown) != seed(spec) {
        line.push_str(&format!(" Seed {} waits to be grown.", seed(spec)));
    }
    line
}

/// A seed nobody has to think of, short enough to read out.
fn fresh() -> u32 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let nanos = now.map_or(0, |d| d.as_nanos() as u64);
    (nanos.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as u32
}

pub(super) fn panel(kit: &Kit, actor: &str, spec: &Value, cx: &Context<Inspector>) -> Div {
    let ready = !spec["graph"].as_str().unwrap_or_default().is_empty();
    let grow = |id, label, icon, seed: fn() -> Option<u32>| {
        let actor = actor.to_owned();
        let command = move || ("grow_world", json!({"actorId": actor, "seed": seed()}));
        action(kit, id, label, icon, command, cx)
    };
    let actions = div().flex().flex_wrap().gap_1();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .pb_1()
        .text_size(px(11.))
        .child(div().text_color(kit.c("textDim")).child(status(spec)))
        .when(ready, |panel| {
            panel.child(
                actions
                    .child(grow("worldgen-grow", "Grow", "refresh-cw", || None))
                    .child(grow("worldgen-seed", "New seed", "shuffle", || {
                        Some(fresh())
                    })),
            )
        })
}
