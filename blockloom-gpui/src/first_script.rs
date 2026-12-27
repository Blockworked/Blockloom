//! First steps on the Code canvas, shared with Studio.
use crate::frame;
use blockstitch_gpui::{canvas::Document, controls::Kit, editor::StitchEditor};
use blockstitch_view::{layout::Kind, rows::Registry};
use gpui::{prelude::*, *};
use serde_json::{Value, json};

fn blank(doc: &Document) -> bool {
    doc.strands.is_empty()
        && doc.comments.is_empty()
        && doc.floating.is_empty()
        && !doc.list_editors.iter().any(|l| l.editor_visible)
        && !doc.dict_editors.iter().any(|d| d.editor_visible)
}

fn example(at: (i32, i32)) -> Value {
    json!({"x":at.0,"y":at.1,"instructions":[
        {"id":blockstitch_core::graph::new_id(), "type":"WhenStarted"},
        {"id":blockstitch_core::graph::new_id(), "type":"Say", "text":{"kind":"Text", "value":"Hello!"}}
    ]})
}

// An action on its own is valid project data but cannot start on Play.
// Only offer to connect it when there is one obvious target.
pub(crate) fn loose_stack<'a>(doc: &'a Document, registry: &Registry) -> Option<&'a str> {
    let [stack] = doc.strands.as_slice() else {
        return None;
    };
    let first = stack["instructions"][0]["type"].as_str()?;
    if registry.is_header(first) || first.starts_with("When") || first == "BlockHeader" {
        return None;
    }
    stack["id"].as_str()
}

pub(crate) fn start_on_play(id: &str) -> Value {
    json!({
        "strandId": id,
        "path": [{"index":0}],
        "instruction": {"id":blockstitch_core::graph::new_id(), "type":"WhenStarted"}
    })
}

pub(crate) fn hint(
    editor: &StitchEditor,
    kit: &Kit,
    palette: f32,
    dismissed: bool,
    cx: &Context<crate::Editor>,
) -> Option<Div> {
    let canvas = editor.canvas.clone();
    let view = canvas.read(cx);
    let (width, height) = view.view_size();
    if view.insertion_point().is_none() || width < 180. || height < 200. {
        return None;
    }
    let hover = kit.c("hover");
    let focus = kit.c("accent");
    let demo = canvas.clone();
    let button = div()
        .id("add-start-block")
        .role(Role::Button)
        .tab_index(0)
        .cursor_pointer()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .px_2()
        .h(px(32.))
        .rounded(px(5.))
        .border_1();
    if !blank(view.document()) {
        let stack = loose_stack(view.document(), &view.registry())?.to_string();
        let (x, y, w, h) =
            view.node_rect(|kind| matches!(kind, Kind::Strand { id } if id == &stack))?;
        if x + w <= 0. || x >= width || y + h <= 0. || y >= height {
            return None;
        }
        let prompt = div()
            .absolute()
            .left(px(palette))
            .right_0()
            .flex()
            .justify_center()
            .text_size(px(13.));
        let prompt = if y + h < height - 82. {
            prompt.bottom(px(14.))
        } else if y > 82. {
            prompt.top(px(14.))
        } else {
            return None;
        };
        return Some(
            prompt.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .bg(kit.c("panel"))
                    .rounded(px(6.))
                    .child("Needs an event to run")
                    .child(
                        button
                            .aria_label("Add start block")
                            .border_color(kit.c("border"))
                            .bg(kit.c("panelRaised"))
                            .hover(move |s| s.bg(hover))
                            .focus_visible(move |s| s.border_color(focus))
                            .child(frame::icon(kit, "plus", 15., "accent"))
                            .child("Add start block")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let view = canvas.read(cx);
                                if view.insertion_point().is_some()
                                    && loose_stack(view.document(), &view.registry())
                                        == Some(stack.as_str())
                                {
                                    this.request("add_instruction", start_on_play(&stack), cx);
                                }
                            })),
                    ),
            ),
        );
    }
    if dismissed {
        return None;
    }
    let full = width >= 228. && height >= 300.;
    let panel_width = (width as f32 - 20.).min(248.);
    let panel_height = if full { 178. } else { 132. };
    let accent_hover = kit.c("accentHover");
    let contrast = kit.c("text");
    let button = button
        .aria_label("Add When Run start block")
        .w_full()
        .font_weight(FontWeight::SEMIBOLD)
        .bg(focus)
        .border_color(focus)
        .text_color(white())
        .hover(move |s| s.bg(accent_hover))
        .focus_visible(move |s| s.border_color(contrast))
        .child(frame::icon(kit, "play", 15., "#ffffff"))
        .child("Add When Run")
        .on_click(move |_, _, cx| {
            canvas.update(cx, |canvas, cx| {
                if blank(canvas.document()) && canvas.palette_ghost().is_none() {
                    let spec = json!({"instruction":{"type":"WhenStarted"}});
                    canvas.palette_activate(&spec, &blockstitch_core::graph::new_id(), cx);
                }
            });
        });
    let sample = div()
        .id("add-example-script")
        .role(Role::Button)
        .aria_label("Add an example that says Hello when you press Play")
        .tab_index(0)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .gap(px(6.))
        .w_full()
        .h(px(32.))
        .rounded(px(5.))
        .bg(kit.c("panelRaised"))
        .border_1()
        .border_color(kit.c("border"))
        .hover(move |s| s.bg(hover))
        .focus_visible(move |s| s.border_color(focus))
        .child(frame::icon(kit, "message-square", 14., "textDim"))
        .child(if full {
            "Try a sample script"
        } else {
            "Try a sample"
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            let canvas = demo.read(cx);
            if blank(canvas.document())
                && let Some(at) = canvas.insertion_point()
            {
                this.request("paste_instructions", example(at), cx);
            }
        }));
    let dismiss = div()
        .id("hide-script-help")
        .role(Role::Button)
        .aria_label("Hide start panel for this actor")
        .tab_index(0)
        .cursor_pointer()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(px(4.))
        .hover(move |s| s.bg(hover))
        .focus_visible(move |s| s.bg(hover))
        .child(frame::icon(kit, "x", 14., "textDim"))
        .on_click(cx.listener(|this, _, _, cx| {
            this.start_panel_hidden = true;
            cx.notify();
        }));
    let help = if palette > 0. {
        "Snap actions below When Run, then press Play."
    } else {
        "Open Blocks to add actions below When Run. Press Play to try them."
    };
    #[cfg(target_arch = "wasm32")]
    let help = if crate::is_studio() {
        help
    } else {
        "Snap actions below When Run. Open Game view to try them."
    };
    // Only the panel itself occupies the canvas. The grid around it stays
    // available for panning and drops, including on small split views.
    Some(
        div()
            .absolute()
            .left(px((palette + (width as f32 - panel_width) / 2.).round()))
            .top(px(((height as f32 - panel_height) / 2.).round()))
            .w(px(panel_width))
            .p(px(if full { 14. } else { 10. }))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(8.))
            .bg(kit.c("panel"))
            .border_1()
            .border_color(kit.c("border"))
            .shadow_md()
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .child(if full {
                                "Start with an event"
                            } else {
                                "Start here"
                            }),
                    )
                    .child(dismiss),
            )
            .when(full, |panel| {
                panel.child(
                    div()
                        .line_height(px(18.))
                        .text_color(kit.c("textDim"))
                        .child(help),
                )
            })
            .child(button)
            .child(sample),
    )
}

#[cfg(test)]
mod tests {
    use super::blank;
    use blockstitch_gpui::canvas::Document;
    use blockstitch_view::collections::ListData;
    use serde_json::json;

    #[test]
    fn only_a_single_stack_of_actions_needs_a_start_block() {
        let registry = crate::actor::registry();
        let mut doc = Document::default();
        assert_eq!(super::loose_stack(&doc, &registry), None);
        for name in ["WhenStarted", "WhenKeyPressed", "WhenPlugin", "BlockHeader"] {
            doc.strands = vec![json!({"id":"s","instructions":[{"type":name}]})];
            assert_eq!(super::loose_stack(&doc, &registry), None);
        }
        doc.strands[0]["instructions"][0]["type"] = "Move".into();
        assert_eq!(super::loose_stack(&doc, &registry), Some("s"));
        doc.strands
            .push(json!({"id":"z","instructions":[{"type":"Wait"}]}));
        assert_eq!(super::loose_stack(&doc, &registry), None);
    }

    #[test]
    fn example_is_one_valid_stack_with_fresh_ids() {
        let args = super::example((45, 72));
        let steps = blockloom_core::wire::from_wire::<Vec<blockloom_core::blocks::Instruction>>(
            args["instructions"].clone(),
        )
        .unwrap();
        assert_eq!(steps.len(), 2);
        assert_ne!(steps[0].id, steps[1].id);
        assert_ne!(
            args["instructions"][0]["id"],
            super::example((45, 72))["instructions"][0]["id"]
        );
        assert_eq!(args["x"], 45);
    }

    #[test]
    fn the_first_script_hint_leaves_visible_work_alone() {
        let mut doc = Document::default();
        assert!(blank(&doc));
        doc.strands.push(json!({"instructions":[]}));
        assert!(!blank(&doc));
        doc.strands.clear();
        doc.list_editors.push(ListData::default());
        assert!(blank(&doc));
        doc.list_editors[0].editor_visible = true;
        assert!(!blank(&doc));
    }
}
