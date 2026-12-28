//! Controls shared by the desktop frame and browser workspace.
use blockstitch_gpui::{controls::Kit, paint_list, scene::Item};
use gpui::{AnyElement, App, canvas, prelude::*, px};
#[cfg(not(target_arch = "wasm32"))]
use gpui::{Div, Stateful, div};
use gpui_icons::LucideIcon;
use std::rc::Rc;

// Blockstitch supplies the SVG wrapper and theme attributes.
fn icon_body(icon: LucideIcon) -> &'static str {
    std::str::from_utf8(icon.svg_bytes())
        .ok()
        .and_then(|svg| svg.split_once('>'))
        .and_then(|(_, body)| body.trim().strip_suffix("</svg>"))
        .expect("Lucide SVG body")
        .trim()
}

fn lucide_icons() -> impl Iterator<Item = (String, String)> {
    let canonical = LucideIcon::ALL
        .iter()
        .map(|&icon| (icon.canonical_name(), icon));
    let aliases = ["person-standing", "triangle-alert", "waves"]
        .map(|name| (name, LucideIcon::from_name(name).expect("Lucide alias")));
    canonical
        .chain(aliases)
        .map(|(name, icon)| (name.to_owned(), icon_body(icon).to_owned()))
}

pub fn kit(cx: &App, dark: bool) -> Rc<Kit> {
    let mut kit = Kit::new(cx, dark, None, vec![]);
    kit.styled_choices = true;
    kit.icons.add(lucide_icons());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blockstitch_receives_icon_bodies_and_legacy_names() {
        let icons: std::collections::HashMap<_, _> = lucide_icons().collect();
        assert!(
            icons
                .values()
                .all(|body| !body.is_empty() && !body.contains("<svg"))
        );
        for (name, target) in [
            ("person-standing", "person-arms-spread"),
            ("triangle-alert", "triangle-exclamation-point"),
            ("waves", "waves-horizontal"),
        ] {
            assert_eq!(icons[name], icons[target]);
        }
        assert_ne!(icons["pentagon"], icons["spline"]);
    }
}
