use blockstitch_gpui::canvas::{CanvasEvent, Document, TrashEdit};
use blockstitch_view::{comments::NoteEdit, menus::Sent, palette_drag::PaletteEdit};
use blockstitch_view::{drag::Edit, value_drag::ValueEdit};
use serde_json::json;

pub fn command(event: &CanvasEvent, doc: &Document) -> Option<crate::backend::Command> {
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
        CanvasEvent::Palette(PaletteEdit::InsertInstruction {
            strand_id,
            path,
            instruction,
            target_y,
            ..
        }) => (
            "add_instruction",
            json!({"strandId":strand_id,"path":path,"instruction":instruction,
                "targetY":target_y.map(|y| y.round() as i32)}),
        ),
        CanvasEvent::Palette(PaletteEdit::AddStrand {
            x, y, instruction, ..
        }) => (
            "add_strand",
            json!({"x":x.round() as i32,"y":y.round() as i32,
                "instruction":instruction}),
        ),
        CanvasEvent::Palette(PaletteEdit::PutValue { location, value }) => {
            ("put_value", json!({"location":location,"value":value}))
        }
        CanvasEvent::Palette(PaletteEdit::CreateFloatingValue {
            x,
            y,
            value,
            origin_block_id,
        }) => (
            "create_floating_value",
            json!({"x":x.round() as i32,"y":y.round() as i32,
                "value":value,"originBlockId":origin_block_id}),
        ),
        CanvasEvent::Trash(TrashEdit::RemoveStrand { strand_id }) => {
            ("remove_strand", json!({"strandId":strand_id}))
        }
        CanvasEvent::Trash(TrashEdit::RemoveInstructions {
            strand_id,
            path,
            count,
        }) => (
            "remove_instruction",
            json!({"strandId":strand_id,"path":path,"count":count}),
        ),
        CanvasEvent::Trash(TrashEdit::TakeValue { location }) => {
            ("take_value", json!({"location":location}))
        }
        CanvasEvent::Trash(TrashEdit::RemoveFloatingValue { floating_id }) => {
            ("remove_floating_value", json!({"floatingId":floating_id}))
        }
        CanvasEvent::Menu(Sent::BlockMenuAction {
            action,
            strand,
            path,
            ..
        }) => {
            let (cmd, count) = match action.as_str() {
                "copy" => ("copy_instructions", Some(1)),
                "copy_all" => ("copy_instructions", None),
                "cut" => {
                    let stack = doc.strands.iter().find(|s| s["id"] == *strand)?;
                    let whole = path.len() == 1 && stack["instructions"].as_array()?.len() == 1;
                    (
                        if whole {
                            "cut_strand"
                        } else {
                            "cut_instruction"
                        },
                        Some(1),
                    )
                }
                _ => return None,
            };
            (cmd, json!({"strandId":strand,"path":path,"count":count}))
        }
        CanvasEvent::Menu(Sent::CanvasMenuAction { action, x, y }) if action == "paste" => {
            ("paste_fragment", json!({"x":x,"y":y}))
        }
        CanvasEvent::Menu(Sent::InstructionDuplicated { strand, path, .. }) => (
            "duplicate_instruction",
            json!({"strandId":strand,"path":path}),
        ),
        CanvasEvent::Menu(Sent::InstructionRemoved { strand, path }) => {
            // Keep any nested body beside the original stack, as in EditorPage.qml.
            let stack = doc.strands.iter().find(|s| s["id"] == *strand)?;
            let offset =
                |axis: &str| (stack[axis].as_f64().unwrap_or_default() + 40.).round() as i32;
            (
                "delete_instruction",
                json!({"strandId":strand,"path":path,"x":offset("x"),"y":offset("y")}),
            )
        }
        CanvasEvent::Menu(Sent::FloatingValueRemoved { floating }) => {
            ("remove_floating_value", json!({"floatingId":floating}))
        }
        CanvasEvent::Menu(Sent::CanvasNoteRequested { x, y }) => {
            ("create_comment", json!({"x":x,"y":y,"text":""}))
        }
        CanvasEvent::Menu(Sent::CommentForInstructionRequested { instruction }) => {
            let id = instruction["id"].as_str()?;
            if let Some(note) = doc
                .comments
                .iter()
                .find(|note| note.attached_to.as_deref() == Some(id))
            {
                (
                    "set_comment_collapsed",
                    json!({"commentId":note.id,"collapsed":false}),
                )
            } else {
                (
                    "create_comment",
                    json!({"x":220,"y":0,"text":"","attachedTo":id}),
                )
            }
        }
        CanvasEvent::Menu(Sent::CommentRemoved { comment }) => {
            ("remove_comment", json!({"commentId":comment}))
        }
        CanvasEvent::Note(NoteEdit::CommentMoved { comment, x, y }) => (
            "move_comment",
            json!({"commentId":comment,"x":x.round() as i32,"y":y.round() as i32}),
        ),
        CanvasEvent::Note(NoteEdit::CommentEdited { comment, text }) => (
            "edit_comment_text",
            json!({"commentId":comment,"text":text}),
        ),
        CanvasEvent::Note(NoteEdit::CommentCollapseChanged { comment, collapsed }) => (
            "set_comment_collapsed",
            json!({"commentId":comment,"collapsed":collapsed}),
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attached_note_reopens_without_creating_a_duplicate() {
        let mut doc = Document::default();
        let event = CanvasEvent::Menu(Sent::CommentForInstructionRequested {
            instruction: json!({"id":"step"}),
        });
        let (cmd, args) = command(&event, &doc).unwrap();
        assert_eq!(cmd, "create_comment");
        assert_eq!(args["attachedTo"], "step");
        doc.comments.push(
            serde_json::from_value(
                json!({"id":"note","attached_to":"step","x":220,"y":0,"collapsed":true}),
            )
            .unwrap(),
        );
        assert_eq!(
            command(&event, &doc),
            Some((
                "set_comment_collapsed",
                json!({"commentId":"note","collapsed":false})
            ))
        );
    }

    #[test]
    fn delete_places_the_body_relative_to_its_own_strand() {
        let doc = Document {
            strands: vec![
                json!({"id":"other","x":0,"y":0}),
                json!({"id":"stack","x":-12,"y":30}),
            ],
            ..Default::default()
        };
        let event = CanvasEvent::Menu(Sent::InstructionRemoved {
            strand: "stack".into(),
            path: vec![],
        });
        assert_eq!(
            command(&event, &doc),
            Some((
                "delete_instruction",
                json!({"strandId":"stack","path":[],"x":28,"y":70})
            ))
        );
    }
}
