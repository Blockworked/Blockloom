use super::{Panel, Spec, frame, rooms::style_label};
use blockloom_core::layout::{Room, SIZE, Traversal};
use gpui::{prelude::*, *};

pub(super) fn description(s: &Spec, r: &Room) -> String {
    let mut text = format!(
        "{} ({}, {}), {}",
        r.id,
        r.cell[0],
        r.cell[1],
        style_label(r.style)
    );
    for (yes, role) in [
        (r.id == s.start, "start"),
        (r.id == s.exit, "bell"),
        (s.pickups.contains(&r.id), "flower"),
        (s.protected.contains(&r.id), "protected"),
        (s.optional.contains(&r.id), "optional"),
        (r.pinned, "pinned"),
    ] {
        if yes {
            text.push_str(", ");
            text.push_str(role);
        }
    }
    text
}

fn place(x: f32, y: f32, width: f32, height: f32) -> Div {
    div()
        .absolute()
        .left(px(x - width * 0.5))
        .top(px(y - height * 0.5))
        .w(px(width))
        .h(px(height))
}

impl Panel {
    // Review the measured collision boxes. The draft diagram is a graph until it passes.
    pub(super) fn physical_map(
        &self,
        spec: &Spec,
        proof: &Traversal,
        route: &[String],
        width: f32,
    ) -> Div {
        let kit = &self.kit;
        let axis = |i: usize| {
            let cells = spec.rooms.iter().map(|r| r.cell[i] as f32);
            let low = cells.clone().reduce(f32::min).unwrap_or(0.);
            let high = cells.reduce(f32::max).unwrap_or(0.);
            ((low + high) * 0.5, high - low + 1.)
        };
        let (mx, cols) = axis(0);
        let (my, rows) = axis(1);
        let side = ((width - 24.) / cols).min(224. / rows).min(86.).max(1.);
        let height = side * rows + 20.;
        let center = |x: f32, y: f32| {
            (
                width * 0.5 + (x - mx) * side,
                height * 0.5 + (my - y) * side,
            )
        };
        let mut map = div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .rounded(px(6.))
            .border_1()
            .border_color(kit.c("borderSoft"))
            .bg(kit.c("canvas"))
            .overflow_hidden();
        for (i, room) in spec.rooms.iter().enumerate() {
            let (x, y) = center(room.cell[0] as f32, room.cell[1] as f32);
            let role = if spec.start == room.id {
                "play"
            } else if spec.exit == room.id {
                "bell"
            } else if spec.pickups.contains(&room.id) {
                "flower"
            } else if room.pinned {
                "pin"
            } else {
                ""
            };
            let visits: Vec<_> = route
                .iter()
                .enumerate()
                .filter(|(_, id)| **id == room.id)
                .map(|(i, _)| (i + 1).to_string())
                .collect();
            let steps = match visits.len() {
                0 => "Off route".into(),
                1 => format!("Step {}", visits[0]),
                _ => format!("Steps {}", visits.join(", ")),
            };
            let label = format!("{}, {steps}", description(spec, room));
            let marker = if visits.len() > 2 || steps.len() > 12 {
                format!("{} visits", visits.len())
            } else {
                steps
            };
            let wide = side >= 64.;
            let tile = place(x, y, side, side)
                .id(("layout-measured-room", i))
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .bg(kit.c(if visits.is_empty() {
                    "panelRaised"
                } else {
                    "selection"
                }))
                .text_size(px(12.))
                .line_height(px(15.))
                .overflow_hidden()
                .role(Role::Image)
                .aria_label(label)
                .when(side >= 29., |el| {
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when(wide && !role.is_empty(), |el| {
                                el.child(frame::icon(kit, role, 13., "text"))
                            })
                            .child(
                                div()
                                    .max_w(px(
                                        side - if wide && !role.is_empty() { 27. } else { 9. }
                                    ))
                                    .truncate()
                                    .child(room.id.clone()),
                            ),
                    )
                })
                .when(wide, |el| {
                    el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(kit.c("textDim"))
                            .child(style_label(room.style)),
                    )
                })
                .when(!visits.is_empty() && side >= 48., |el| {
                    let text = if wide { marker } else { visits.join(", ") };
                    el.child(
                        div()
                            .max_w(px(side - 9.))
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(11.))
                            .child(text),
                    )
                });
            map = map.child(tile);
        }
        for (key, bounds) in &proof.solids {
            let [x1, y1, x2, y2] = bounds.map(|v| v as f32 / SIZE);
            let (x, y) = center((x1 + x2) * 0.5, (y1 + y2) * 0.5);
            let gate = key.starts_with("gate/");
            let rect = place(x, y, ((x2 - x1) * side).max(1.), ((y2 - y1) * side).max(1.))
                .bg(kit.c(if gate { "warning" } else { "textDim" }));
            map = map.child(rect);
        }
        if side >= 48. {
            for (key, bounds) in &proof.solids {
                if !key.starts_with("gate/") {
                    continue;
                }
                let [x1, y1, x2, y2] = bounds.map(|v| v as f32 / SIZE);
                let (x, y) = center((x1 + x2) * 0.5, (y1 + y2) * 0.5);
                map = map.child(
                    place(x, y, 16., 16.)
                        .bg(kit.c("panelRaised"))
                        .child(frame::icon(kit, "lock", 16., "warning")),
                );
            }
        }
        map
    }

    pub(super) fn diagram(
        &self,
        spec: &Spec,
        width: f32,
        selection: Option<usize>,
        cx: &Context<Self>,
    ) -> Div {
        let kit = &self.kit;
        let axis = |i: usize, total: f32, max: f32| {
            let cells = spec.rooms.iter().map(|r| r.cell[i] as f32);
            let low = cells.clone().reduce(f32::min).unwrap_or(0.);
            let high = cells.reduce(f32::max).unwrap_or(0.);
            (
                (low + high) / 2.,
                ((total - 12.) / (high - low + 1.)).min(max),
                high - low + 1.,
            )
        };
        let (mx, dx, _) = axis(0, width, 112.);
        let (my, dy, rows) = axis(1, 224., 72.);
        let height = dy * rows + 12.;
        let center = |r: &Room| {
            (
                width / 2. + (r.cell[0] as f32 - mx) * dx,
                height / 2. + (my - r.cell[1] as f32) * dy,
            )
        };
        let mut map = div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .rounded(px(6.))
            .border_1()
            .border_color(kit.c("borderSoft"))
            .bg(kit.c("canvas"))
            .overflow_hidden();
        let may_skip = spec
            .intent
            .as_ref()
            .filter(|_| selection.is_some())
            .into_iter()
            .flat_map(|intent| &intent.shortcuts)
            .map(|edge| (edge, true));
        for (link, optional) in spec.links.iter().map(|edge| (edge, false)).chain(may_skip) {
            let room = |key: &str| spec.rooms.iter().find(|r| r.id == key).map(center);
            let (Some((x, y)), Some((x2, y2))) = (room(&link.a), room(&link.b)) else {
                continue;
            };
            let (a, b) = ((x + x2) / 2., (y + y2) / 2.);
            let w = (x - x2).abs();
            let h = (y - y2).abs();
            let tone = if link.gate { "warning" } else { "textDim" };
            if optional {
                for i in 0..3 {
                    let step = (i as f32 - 1.) / 10.;
                    let dash = place(
                        a + step * w,
                        b + step * h,
                        (w / 20.).max(2.),
                        (h / 20.).max(2.),
                    );
                    map = map.child(dash.bg(kit.c(tone)));
                }
            } else {
                map = map.child(place(a, b, w.max(2.), h.max(2.)).bg(kit.c(tone)));
            }
            if link.gate && dx.min(dy) > 48. {
                let a = if optional && w == 0. { a + 12. } else { a };
                let b = if optional && h == 0. { b - 12. } else { b };
                map = map.child(
                    place(a, b, 16., 16.)
                        .bg(kit.c("canvas"))
                        .child(frame::icon(kit, "lock", 16., tone)),
                );
            }
        }
        for (i, room) in spec.rooms.iter().enumerate() {
            let (x, y) = center(room);
            let (w, h) = (dx * 0.76, dy * 0.72);
            let on = selection == Some(i);
            let accent = kit.c("accent");
            let glyph = if spec.start == room.id {
                "play"
            } else if spec.exit == room.id {
                "bell"
            } else if spec.pickups.contains(&room.id) {
                "flower"
            } else if room.pinned {
                "pin"
            } else {
                ""
            };
            let label = description(spec, room);
            let tile = place(x, y, w, h)
                .id(("layout-cell", i))
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .text_size(px(12.))
                .overflow_hidden()
                .when(w.min(h) > 10., |b| b.rounded(px(5.)))
                .bg(kit.c(if on { "selection" } else { "panelRaised" }))
                .border_1()
                .border_color(kit.c(if on { "accent" } else { "border" }))
                .when(w > 24. && h > 36. && !glyph.is_empty(), |b| {
                    b.child(frame::icon(kit, glyph, 14., "text"))
                })
                .when(w > 15. && h > 16., |b| {
                    b.child(div().max_w(px(w - 4.)).truncate().child(if w > 50. {
                        room.id.clone()
                    } else {
                        (i + 1).to_string()
                    }))
                })
                .aria_label(label)
                .when(selection.is_some(), |b| {
                    b.role(Role::Button)
                        .aria_selected(on)
                        .tab_index(0)
                        .cursor_pointer()
                        .hover(move |b| b.border_color(accent))
                        .focus_visible(move |b| b.border_2().border_color(accent))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(rooms) = &mut this.rooms
                                && i < rooms.spec.rooms.len()
                            {
                                rooms.selection = i;
                                cx.notify();
                            }
                        }))
                })
                .when(selection.is_none(), |b| b.role(Role::Image));
            map = map.child(tile);
        }
        map
    }
}
