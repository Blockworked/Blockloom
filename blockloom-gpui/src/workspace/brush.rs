//! The runtime owns hit testing, previews and the one-stroke undo boundary.
//! Keep controls outside the native game surface so direct presentation cannot cover them.
use super::{Editor, Tool, tool};
use blockloom_core::terrain::sculpt::{Brush, BrushOp as Op, BrushTarget as Target};
use blockstitch_gpui::controls::ControlEvent;
use gpui::{prelude::*, *};
use serde_json::Value;

fn targets(state: &Value) -> Vec<(Target, String)> {
    let terrain = state["project"]["actors"]
        .as_array()
        .and_then(|actors| actors.iter().find(|a| a["id"] == state["selected_actor"]))
        .and_then(|a| a["components"].as_array())
        .and_then(|list| list.iter().find(|c| c["component"] == "Terrain"));
    let Some(component) = terrain else {
        return Vec::new();
    };
    let mut items = vec![
        (Target::Heights, "Heights".into()),
        (Target::Holes, "Holes".into()),
    ];
    for key in ["layers", "grass", "scatter", "masks"] {
        let terrain = &component["terrain"];
        let rows = match key {
            "masks" => &terrain["ecology"][key],
            _ => &terrain[key],
        };
        if let Some(rows) = rows.as_array() {
            for (index, row) in rows.iter().enumerate() {
                let Ok(layer) = u8::try_from(index) else {
                    break;
                };
                let (target, prefix) = match key {
                    "layers" => (Target::Layer { layer }, "Paint"),
                    "grass" => (Target::Grass { layer }, "Grass"),
                    "masks" => (Target::Mask { layer }, "Mask"),
                    _ => (Target::Scatter { layer }, "Scatter"),
                };
                let name = row["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| (index + 1).to_string());
                items.push((target, format!("{prefix} {name}")));
            }
        }
    }
    items
}

fn choose(brush: &mut Brush, target: Target) {
    brush.target = target;
    if brush.op.shapes_heights() != (target == Target::Heights) {
        brush.op = if target == Target::Heights {
            Op::Raise
        } else {
            Op::Paint
        };
    }
}

type Parameter = (&'static str, fn(&mut Brush) -> &mut f32);
const FIELDS: [Parameter; 5] = [
    ("Radius (m)", |b| &mut b.radius),
    ("Strength", |b| &mut b.strength),
    ("Falloff", |b| &mut b.falloff),
    ("Step (m)", |b| &mut b.step),
    ("Scale (m)", |b| &mut b.scale),
];

impl Editor {
    /// Whether clicks in the scene view ask about a terrain.
    pub(crate) fn probing(&self) -> bool {
        self.workspace.scene.tool == Tool::Probe
    }

    pub(crate) fn toggle_probe(&mut self, cx: &mut Context<Self>) {
        let on = self.probing();
        let scene = &mut self.workspace.scene;
        scene.tool = if on { Tool::Move } else { Tool::Probe };
        scene.camera &= on;
        self.apply_scene(cx);
        self.sync_ecology(cx);
        cx.notify();
    }

    /// Takes up the brush on one of a terrain's ecology masks.
    pub(crate) fn paint_mask(&mut self, layer: u8, cx: &mut Context<Self>) {
        let scene = &mut self.workspace.scene;
        (scene.tool, scene.camera) = (Tool::Brush, false);
        choose(&mut scene.brush, Target::Mask { layer });
        self.apply_scene(cx);
        self.sync_ecology(cx);
        cx.notify();
    }

    pub(super) fn brush_active(&self) -> bool {
        self.workspace.game_shown()
            && self.workspace.scene.tool == Tool::Brush
            && !self.workspace.scene.camera
            && self.state["running"] != true
            && self.state["project"]["world"]["mode"] == "ThreeD"
    }

    pub(super) fn sync_brush(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.scene.tool != Tool::Brush {
            return;
        }
        if self.state["project"]["world"]["mode"] != "ThreeD" {
            self.workspace.scene.tool = Tool::Move;
            self.apply_scene(cx);
            return;
        }
        if !self.brush_active() {
            return;
        }
        let b = &mut self.workspace.scene.brush;
        if b.target != Target::Heights && !targets(&self.state).iter().any(|(t, _)| *t == b.target)
        {
            choose(b, Target::Heights);
            self.apply_scene(cx);
        }
        if !self.workspace.scene.fields.is_empty() {
            return;
        }
        for (name, access) in FIELDS {
            let value = access(&mut self.workspace.scene.brush).to_string();
            let input = super::scene_field(&self.kit, name, value, 58., window, cx);
            cx.subscribe(&input, move |this, field, event: &ControlEvent, cx| {
                if !matches!(
                    event,
                    ControlEvent::Accepted | ControlEvent::EditingFinished
                ) {
                    return;
                }
                let scene = &mut this.workspace.scene;
                if !scene.fields.contains(&field) {
                    return;
                }
                let old = scene.brush;
                if let Some(v) = field
                    .read(cx)
                    .text()
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .filter(|v| v.is_finite())
                {
                    *access(&mut scene.brush) = v;
                    scene.brush.normalize();
                }
                let text = access(&mut scene.brush).to_string();
                field.update(cx, |f, cx| f.set_text(&text, cx));
                if old != scene.brush {
                    this.apply_scene(cx);
                }
            })
            .detach();
            self.workspace.scene.fields.push(input);
        }
    }

    pub(super) fn brush_bar(&self, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let scene = &self.workspace.scene;
        let b = scene.brush;
        let items = targets(&self.state);
        let mut bar = div()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .bg(kit.c("panel"))
            .px_2()
            .py_1()
            .gap_1()
            .text_size(px(12.))
            .border_b_1()
            .border_color(kit.c("borderSoft"));
        if items.is_empty() {
            return bar.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child("Select an actor with terrain.")
                    .when(self.state["selected_actor"].is_string(), |d| {
                        d.child(crate::frame::button(kit, "Add terrain", false).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.run_action("editor.terrain", window, cx)
                            }),
                        ))
                    }),
            );
        }
        let index = items
            .iter()
            .position(|(t, _)| *t == b.target)
            .unwrap_or_default();
        let cycle = |name, icon: &str, offset: usize| {
            let next = items[(index + offset) % items.len()].0;
            tool(kit, name, icon, false, false).on_click(cx.listener(move |this, _, _, cx| {
                choose(&mut this.workspace.scene.brush, next);
                this.apply_scene(cx);
                cx.notify();
            }))
        };
        let mut row = div().flex().flex_wrap().items_center().gap_1().child(
            div()
                .flex()
                .items_center()
                .rounded(px(5.))
                .bg(kit.c("panelRaised"))
                .child(cycle(
                    "Previous brush target",
                    "chevron-left",
                    items.len() - 1,
                ))
                .child(
                    div()
                        .w(px(107.))
                        .truncate()
                        .text_center()
                        .child(items[index].1.clone()),
                )
                .child(cycle("Next brush target", "chevron-right", 1)),
        );
        let ops: &[(Op, &str)] = if b.target == Target::Heights {
            &[
                (Op::Raise, "Raise"),
                (Op::Lower, "Lower"),
                (Op::Smooth, "Smooth"),
                (Op::Flatten, "Flatten"),
                (Op::Noise, "Noise"),
                (Op::Terrace, "Terrace"),
            ]
        } else {
            &[(Op::Paint, "Paint"), (Op::Erase, "Erase")]
        };
        for &(op, label) in ops {
            let hover = kit.c("hover");
            row = row.child(
                div()
                    .id(label)
                    .role(Role::Button)
                    .aria_label(label)
                    .px_2()
                    .py_1()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(op == b.op, |d| {
                        d.bg(kit.c("hover"))
                            .border_color(kit.c("textDim"))
                            .text_color(kit.c("text"))
                    })
                    .when(op != b.op, |d| d.hover(move |s| s.bg(hover)))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.workspace.scene.brush.op = op;
                        this.apply_scene(cx);
                        cx.notify();
                    })),
            );
        }
        bar = bar.child(row);
        let mut settings = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .text_color(kit.c("textDim"));
        for (i, field) in scene.fields.iter().enumerate() {
            if i == 3 && b.op != Op::Terrace || i == 4 && b.op != Op::Noise {
                continue;
            }
            settings = settings.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(FIELDS[i].0)
                    .child(field.clone()),
            );
        }
        bar.child(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::{Brush, Op, Target, choose, targets};
    use serde_json::json;
    #[test]
    fn targets_follow_the_selected_actor_and_never_paint_with_a_height_tool() {
        let mut state = json!({"selected_actor":"cliff","project":{"actors":[{"id":"cliff","components":[{"component":"Terrain","terrain":{"layers":[{"name":"Rock"}],"grass":[{}],"scatter":[{},{}]}}]}]}});
        let list = targets(&state);
        assert_eq!(list[2], (Target::Layer { layer: 0 }, "Paint Rock".into()));
        assert_eq!(list[3].0, Target::Grass { layer: 0 });
        let mut b = Brush::default();
        choose(&mut b, list[5].0);
        assert_eq!(b.target, Target::Scatter { layer: 1 });
        assert_eq!(b.op, Op::Paint);
        b.op = Op::Erase;
        choose(&mut b, Target::Holes);
        assert_eq!(b.op, Op::Erase);
        choose(&mut b, Target::Heights);
        assert_eq!(b.op, Op::Raise);
        state["project"]["actors"][0]["components"][0]["terrain"]["ecology"] =
            json!({"masks":[{"name":"Camp"}]});
        let mask = targets(&state).pop();
        assert_eq!(mask, Some((Target::Mask { layer: 0 }, "Mask Camp".into())));
        state["selected_actor"] = "other".into();
        assert!(targets(&state).is_empty());
    }
}
