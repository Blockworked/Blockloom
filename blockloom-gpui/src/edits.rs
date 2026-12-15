use blockstitch_gpui::canvas::CanvasEvent;
use blockstitch_view::{drag::Edit, value_drag::ValueEdit};
use serde_json::json;

pub fn command(event: &CanvasEvent) -> Option<crate::backend::Command> {
    Some(match event {
        CanvasEvent::Edit(Edit::StrandMoved { strand, x, y }) => (
            "move_strand",
            json!({"strandId":strand,"x":x.round() as i32,"y":y.round() as i32}),
        ),
        CanvasEvent::Edit(Edit::InstructionSplit { strand, path, x, y }) => (
            "split_strand",
            json!({"strandId":strand,"path":path,"x":x.round() as i32,"y":y.round() as i32}),
        ),
        CanvasEvent::Edit(Edit::StrandsMerged {
            strand,
            target,
            path,
            target_y,
        }) => (
            "merge_strand",
            json!({"draggedId":strand,"targetId":target,"path":path,"targetY":target_y.map(|y| y.round() as i32)}),
        ),
        CanvasEvent::Edit(Edit::TailMerged {
            strand,
            path,
            target,
            target_path,
            target_y,
        }) => (
            "merge_tail",
            json!({"strandId":strand,"path":path,"targetId":target,"targetPath":target_path,"targetY":target_y.map(|y| y.round() as i32)}),
        ),
        CanvasEvent::InstructionEdited(edit) => (
            "edit_instruction",
            json!({"strandId": edit.strand, "path":edit.path, "instruction":edit.instruction}),
        ),
        CanvasEvent::Value(ValueEdit::ValueEdited { location, text }) => {
            ("edit_value_field", json!({"location":location,"text":text}))
        }
        CanvasEvent::Value(ValueEdit::ValueReplaced { location, value }) => {
            ("put_value", json!({"location":location,"value":value}))
        }
        CanvasEvent::Value(ValueEdit::ValueMoveRequested {
            from,
            to,
            x,
            y,
            origin,
        }) => (
            "move_value",
            json!({"from":from,"to":to,"x":x.round() as i32,"y":y.round() as i32,"originBlockId":origin}),
        ),
        CanvasEvent::Value(ValueEdit::FloatingValueMoved { floating, x, y }) => (
            "move_floating_value",
            json!({"floatingId":floating,"x":x.round() as i32,"y":y.round() as i32}),
        ),
        _ => return None,
    })
}
