//! What a corridor came to, over its form: how long it is, or why the last
//! edit isn't in use, and the few things done to it as a whole.

use super::super::{Inspector, Kit};
use crate::{backend::Command, frame};
use gpui::{prelude::*, *};
use serde_json::{Value, json};

/// One line on the bake in use, and whether it is trouble.
pub(super) fn status(corridor: &Value) -> (String, bool) {
    let stats = &corridor["baked"]["stats"];
    let baked = !corridor["baked"].is_null();
    let size = || {
        format!(
            "{:.1} m, {} triangles",
            stats["length"].as_f64().unwrap_or(0.0),
            stats["triangles"].as_u64().unwrap_or(0)
        )
    };
    if let Some(message) = corridor["refused"]["trouble"]["message"].as_str() {
        let kept = if baked {
            "The last good one is still in use. "
        } else {
            ""
        };
        return (format!("{kept}{message}"), true);
    }
    if !corridor["baked"]["source"].is_null() {
        return ("Your edits wait for a bake.".into(), false);
    }
    if baked {
        (size(), false)
    } else {
        ("Not baked yet.".into(), false)
    }
}

pub(super) fn panel(kit: &Kit, actor: &str, corridor: &Value, cx: &Context<Inspector>) -> Div {
    let (line, trouble) = status(corridor);
    let edited = trouble || !corridor["baked"]["source"].is_null();
    let action = |id: &'static str, label: &'static str, icon: &'static str, command: Command| {
        let hover = kit.c("hover");
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .tab_index(0)
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py(px(3.))
            .rounded(px(4.))
            .border_1()
            .border_color(kit.c("border"))
            .bg(kit.c("panelRaised"))
            .hover(move |s| s.bg(hover))
            .cursor_pointer()
            .child(frame::icon(kit, icon, 13., "textDim"))
            .child(label)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(command.clone())))
    };
    let mut actions = div()
        .flex()
        .flex_wrap()
        .gap_1()
        .child(action(
            "corridor-add-knot",
            "Add knot",
            "plus",
            ("add_knot", json!({"actorId": actor})),
        ))
        .child(action(
            "corridor-bake",
            "Bake now",
            "refresh-cw",
            ("bake_corridor", json!({"actorId": actor})),
        ));
    if edited && !corridor["baked"].is_null() {
        actions = actions.child(action(
            "corridor-discard",
            "Drop the edit",
            "undo-2",
            ("discard_corridor_edit", json!({"actorId": actor})),
        ));
    }
    let follows = corridor["follows"]["source"]["path"]
        .as_str()
        .filter(|p| !p.is_empty());
    let mut profiles = div().flex().flex_wrap().items_center().gap_1();
    if let Some(path) = follows {
        profiles = profiles
            .child(div().text_color(kit.c("textDim")).child(path.to_owned()))
            .child(action(
                "corridor-apply-profile",
                "Save to file",
                "save",
                ("apply_corridor_profile", json!({"actorId": actor})),
            ))
            .child(action(
                "corridor-unlink-profile",
                "Stop following",
                "link-off",
                ("unlink_corridor_profile", json!({"actorId": actor})),
            ));
    } else {
        for preset in ["Road", "Path", "Rails", "River", "Pipe"] {
            profiles = profiles.child(action(
                preset,
                preset,
                "route",
                (
                    "use_corridor_profile",
                    json!({"actorId": actor, "profile": preset}),
                ),
            ));
        }
        profiles = profiles.child(action(
            "corridor-save-profile",
            "Save as a file",
            "save",
            ("save_corridor_profile", json!({"actorId": actor})),
        ));
    }
    div()
        .flex()
        .flex_col()
        .gap_1()
        .pb_1()
        .text_size(px(11.))
        .child(
            div()
                .text_color(kit.c(if trouble { "danger" } else { "textDim" }))
                .child(line),
        )
        .child(actions)
        .child(profiles)
}
