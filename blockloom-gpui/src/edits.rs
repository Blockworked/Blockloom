pub mod blocks;

use blockloom_core::{verbs, vocabulary::BLOCKS};
use blockstitch_core::editor::REPORTER_BRANCH_PREFIX;
use blockstitch_gpui::{
    canvas::{CanvasEvent, Document, TrashEdit},
    palette::PaletteEvent,
};
use blockstitch_view::{collections::CollectionEdit, layout::js_round};
use blockstitch_view::{comments::NoteEdit, menus::Sent, palette_drag::PaletteEdit};
use blockstitch_view::{drag::Edit, value_drag::ValueEdit};
use serde_json::{Value, json};

fn pixel(n: f64) -> i32 {
    js_round(n) as i32
}

// Blockstitch writes all dropdown choices as text, including boolean switches.
pub(crate) fn instruction_args(ins: &Value) -> Value {
    let mut ins = ins.clone();
    if ins["type"]
        .as_str()
        .is_some_and(|ty| ty.starts_with("Verb:"))
    {
        ins["type"] = verbs::INSTRUCTION.into();
    }
    let bools: &[&str] = match ins["type"].as_str().unwrap_or_default() {
        "SetTrailEnabled" => &["enabled"],
        "SetEmitterPlaying" => &["playing"],
        ty => BLOCKS
            .iter()
            .find(|spec| spec.r#type == ty)
            .map_or(&[], |spec| spec.bools),
    };
    for &key in bools {
        if let Some(value) = ins[key].as_str().and_then(|s| s.parse::<bool>().ok()) {
            ins[key] = value.into();
        }
    }
    ins
}

pub(crate) fn palette_value(value: &Value) -> Value {
    let mut value = value.clone();
    if let Some(name) = value["op"]
        .as_str()
        .and_then(|op| op.strip_prefix("VerbRead:"))
    {
        let selector = json!({"kind":"Text","value":name});
        value["op"] = verbs::OPERATOR.into();
        if let Some(args) = value["args"].as_array_mut() {
            args.insert(0, selector);
        }
    }
    value
}

// The palette checkbox only changes visibility. Keep the card's last position.
pub fn palette_command(event: &PaletteEvent, doc: &Document) -> Option<crate::backend::Command> {
    let PaletteEvent::CollectionShown {
        noun,
        name,
        visible,
    } = event
    else {
        return None;
    };
    let (cmd, x, y) = match noun.as_str() {
        "list" => {
            let card = doc.list_editors.iter().find(|c| c.name == *name)?;
            ("set_list_editor_state", card.editor_x, card.editor_y)
        }
        "dict" => {
            let card = doc.dict_editors.iter().find(|c| c.name == *name)?;
            ("set_dict_editor_state", card.editor_x, card.editor_y)
        }
        _ => return None,
    };
    Some((
        cmd,
        json!({"name":name,"visible":visible,"x":pixel(x.unwrap_or(36.)),"y":pixel(y.unwrap_or(36.))}),
    ))
}

pub fn command(event: &CanvasEvent, doc: &Document) -> Option<crate::backend::Command> {
    Some(match event {
        CanvasEvent::Edit(Edit::StrandMoved { strand, x, y }) => (
            "move_strand",
            json!({"strandId":strand,"x":pixel(*x),"y":pixel(*y)}),
        ),
        CanvasEvent::Edit(Edit::InstructionSplit { strand, path, x, y }) => (
            "split_strand",
            json!({"strandId":strand,"path":path,"x":pixel(*x),"y":pixel(*y)}),
        ),
        CanvasEvent::Edit(Edit::StrandsMerged {
            strand,
            target,
            path,
            target_y,
        }) => (
            "merge_strand",
            json!({"draggedId":strand,"targetId":target,"path":path,"targetY":target_y.map(pixel)}),
        ),
        CanvasEvent::Edit(Edit::TailMerged {
            strand,
            path,
            target,
            target_path,
            target_y,
        }) => (
            "merge_tail",
            json!({"strandId":strand,"path":path,"targetId":target,"targetPath":target_path,"targetY":target_y.map(pixel)}),
        ),
        CanvasEvent::InstructionEdited(edit) => (
            "edit_instruction",
            json!({"strandId": edit.strand, "path":edit.path, "instruction":instruction_args(&edit.instruction)}),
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
            json!({"from":from,"to":to,"x":pixel(*x),"y":pixel(*y),"originBlockId":(!origin.is_empty()).then_some(origin)}),
        ),
        CanvasEvent::Value(ValueEdit::FloatingValueMoved { floating, x, y }) => (
            "move_floating_value",
            json!({"floatingId":floating,"x":pixel(*x),"y":pixel(*y)}),
        ),
        CanvasEvent::Palette(PaletteEdit::InsertInstruction {
            strand_id,
            path,
            instruction,
            target_y,
            ..
        }) => (
            "add_instruction",
            json!({"strandId":strand_id,"path":path,"instruction":instruction_args(instruction),
                "targetY":target_y.map(pixel)}),
        ),
        CanvasEvent::Palette(PaletteEdit::AddStrand {
            x, y, instruction, ..
        }) => (
            "add_strand",
            json!({"x":pixel(*x),"y":pixel(*y),
                "instruction":instruction_args(instruction)}),
        ),
        CanvasEvent::Palette(PaletteEdit::PutValue { location, value }) => (
            "put_value",
            json!({"location":location,"value":palette_value(value)}),
        ),
        CanvasEvent::Palette(PaletteEdit::CreateFloatingValue {
            x,
            y,
            value,
            origin_block_id,
        }) => (
            "create_floating_value",
            json!({"x":pixel(*x),"y":pixel(*y),
                "value":palette_value(value),"originBlockId":origin_block_id.as_deref().filter(|id| !id.is_empty())}),
        ),
        CanvasEvent::Collection(CollectionEdit::ListItemsEdited { name, items }) => {
            ("set_list_items", json!({"name":name,"items":items}))
        }
        CanvasEvent::Collection(CollectionEdit::DictEntriesEdited { name, entries }) => {
            ("set_dict_entries", json!({"name":name,"entries":entries}))
        }
        CanvasEvent::Collection(CollectionEdit::ListEditorStateChanged {
            name,
            visible,
            x,
            y,
        }) => (
            "set_list_editor_state",
            json!({"name":name,"visible":visible,"x":pixel(*x),"y":pixel(*y)}),
        ),
        CanvasEvent::Collection(CollectionEdit::DictEditorStateChanged {
            name,
            visible,
            x,
            y,
        }) => (
            "set_dict_editor_state",
            json!({"name":name,"visible":visible,"x":pixel(*x),"y":pixel(*y)}),
        ),
        CanvasEvent::RunBranchRequested { strand, path, name } => {
            let mut next = path.clone();
            next.last_mut()?.index += 1;
            (
                "add_instruction",
                json!({"strandId":strand,"path":next,"instruction":{
                    "type":"RunBranch","name":name,"id":blockstitch_core::graph::new_id()
                }}),
            )
        }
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
                    let whole = if strand.starts_with(REPORTER_BRANCH_PREFIX) {
                        false
                    } else {
                        let stack = doc.strands.iter().find(|s| s["id"] == *strand)?;
                        path.len() == 1 && stack["instructions"].as_array()?.len() == 1
                    };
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
            // Reporter branches have no canvas strand to split a tail from.
            if strand.starts_with(REPORTER_BRANCH_PREFIX) {
                return Some((
                    "remove_instruction",
                    json!({"strandId":strand,"path":path,"count":1}),
                ));
            }
            let stack = doc.strands.iter().find(|s| s["id"] == *strand)?;
            let offset = |axis: &str| pixel(stack[axis].as_f64().unwrap_or_default() + 40.);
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
            json!({"commentId":comment,"x":pixel(*x),"y":pixel(*y)}),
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
    fn only_switches_are_converted_to_booleans() {
        let message = json!({"type":"Broadcast","name":"false"});
        assert_eq!(instruction_args(&message), message);
        for (ty, key) in [
            ("PlaySound", "loop"),
            ("SetEmitterPlaying", "playing"),
            ("SetTrailEnabled", "enabled"),
        ] {
            let mut ins = json!({"type":ty});
            ins[key] = "false".into();
            assert_eq!(instruction_args(&ins)[key], false);
        }
    }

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

#[cfg(test)]
mod persisted;
