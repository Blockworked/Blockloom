//! A first step on an empty Code canvas, shared with Studio.
use crate::frame;
use blockstitch_gpui::{canvas::Document, controls::Kit, editor::StitchEditor};
use gpui::{prelude::*, *};
use serde_json::json;

fn blank(doc: &Document) -> bool {
    doc.strands.is_empty()
        && doc.comments.is_empty()
        && doc.floating.is_empty()
        && !doc.list_editors.iter().any(|l| l.editor_visible)
        && !doc.dict_editors.iter().any(|d| d.editor_visible)
}

pub(crate) fn hint(editor: &StitchEditor, kit: &Kit, palette: f32, cx: &App) -> Option<Div> {
    let canvas = editor.canvas.clone();
    let view = canvas.read(cx);
    let (width, height) = view.view_size();
    if !blank(view.document()) || view.palette_ghost().is_some() || width < 180. || height < 200. {
        return None;
    }
    let hover = kit.c("hover");
    let focus = kit.c("accent");
    let button = div()
        .id("add-start-block")
        .role(Role::Button)
        .aria_label("Add start block")
        .tab_index(0)
        .cursor_pointer()
        .flex()
        .items_center()
        .gap_1()
        .px_3()
        .h(px(32.))
        .rounded(px(6.))
        .border_1()
        .border_color(kit.c("border"))
        .bg(kit.c("panelRaised"))
        .hover(move |s| s.bg(hover))
        .focus_visible(move |s| s.border_color(focus))
        .child(frame::icon(kit, "plus", 15., "accent"))
        .child("Add start block")
        .on_click(move |_, _, cx| {
            canvas.update(cx, |canvas, cx| {
                if blank(canvas.document()) && canvas.palette_ghost().is_none() {
                    let spec = json!({"instruction":{"type":"WhenStarted"}});
                    canvas.palette_activate(&spec, &blockstitch_core::graph::new_id(), cx);
                }
            });
        });
    let help = if palette > 0. {
        "Drag an event here, then snap actions below it."
    } else {
        "Open Blocks to add events and actions."
    };
    Some(
        div()
            .absolute()
            .left(px(palette))
            .right_0()
            .top(px(
                (height as f32 * 0.30).min((height as f32 - 198.).max(8.))
            ))
            .flex()
            .flex_col()
            .items_center()
            .text_size(px(13.))
            .gap_2()
            .when(width >= 230. && height >= 285., |d| {
                d.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(15.))
                        .child("Start a script"),
                )
                .child(
                    div()
                        .max_w(px(208.))
                        .text_center()
                        .text_color(kit.c("textDim"))
                        .child(help),
                )
            })
            .child(button),
    )
}

#[cfg(test)]
mod tests {
    use super::blank;
    use blockstitch_gpui::canvas::Document;
    use blockstitch_view::collections::ListData;
    use serde_json::json;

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
