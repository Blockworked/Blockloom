//! Controls shared by the desktop frame and browser workspace.
use blockstitch_gpui::{controls::Kit, paint_list, scene::Item};
use gpui::{AnyElement, App, canvas, prelude::*, px};
#[cfg(not(target_arch = "wasm32"))]
use gpui::{Div, Stateful, div};
use std::rc::Rc;

pub fn kit(cx: &App, dark: bool) -> Rc<Kit> {
    let mut kit = Kit::new(cx, dark, None, vec![]);
    kit.styled_choices = true;
    // Use the same extra Lucide paths as the Qt host.
    let source = include_str!("../../blockloom-qt/qml/Start.qml");
    let paths = source
        .split_once("paths: (")
        .unwrap()
        .1
        .split_once("})")
        .unwrap()
        .0;
    let icons: std::collections::HashMap<String, String> =
        serde_json::from_str(&format!("{paths}}}")).expect("Blockloom icons");
    kit.icons.add(icons);
    #[cfg(not(target_arch = "wasm32"))]
    kit.icons.add([
        ("pentagon".into(), r#"<path d="M10.83 2.38a2 2 0 0 1 2.34 0l8 5.74a2 2 0 0 1 .73 2.25l-3.04 9.26a2 2 0 0 1-1.9 1.37H7.04a2 2 0 0 1-1.9-1.37L2.1 10.37a2 2 0 0 1 .73-2.25z"/>"#.into()),
        ("skip-back".into(), r#"<path d="M19 20 9 12l10-8z"/><path d="M5 19V5"/>"#.into()),
        ("spline".into(), r#"<circle cx="19" cy="5" r="2"/><circle cx="5" cy="19" r="2"/><path d="M5 17A12 12 0 0 1 17 5"/>"#.into()),
    ]);
    Rc::new(kit)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn button(kit: &Kit, label: &'static str, primary: bool) -> Stateful<Div> {
    action_button(kit, label, label, primary, true)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn action_button(
    kit: &Kit,
    id: impl Into<gpui::SharedString>,
    label: &'static str,
    primary: bool,
    enabled: bool,
) -> Stateful<Div> {
    let hover = if primary {
        kit.c("text").opacity(0.88)
    } else {
        kit.c("hover")
    };
    let focus = kit.c("textDim");
    div()
        .id(id.into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .flex_none()
        .h(px(34.))
        .px_3()
        .text_size(px(13.))
        .rounded(px(6.))
        .border_1()
        .border_color(kit.c(if primary { "text" } else { "border" }))
        .bg(kit.c(if primary { "text" } else { "panelRaised" }))
        .when(primary, |b| {
            b.text_color(kit.c("panel"))
                .font_weight(gpui::FontWeight::SEMIBOLD)
        })
        .when(enabled, |b| {
            b.cursor_pointer()
                .hover(move |s| s.bg(hover))
                .focus_visible(move |s| s.border_color(focus))
                .tab_index(0)
        })
        .when(!enabled, |b| {
            b.opacity(0.4).cursor(gpui::CursorStyle::Arrow)
        })
        .child(label)
}

/// A Lucide icon at `size` in the token or color `tone`.
pub fn icon(kit: &Kit, name: &str, size: f32, tone: &str) -> AnyElement {
    let color = if tone.starts_with('#') {
        tone.to_owned()
    } else {
        kit.painter().c(tone)
    };
    let item = Item::Icon {
        x: 0.0,
        y: 0.0,
        w: f64::from(size),
        h: f64::from(size),
        name: name.into(),
        body: kit.icons.body(name).into(),
        color,
        stroke_width: 2.0,
        filled: false,
        opacity: 1.0,
        rotation: 0.0,
    };
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            paint_list(std::slice::from_ref(&item), bounds.origin, window, cx)
        },
    )
    .size(px(size))
    .flex_none()
    .into_any_element()
}
