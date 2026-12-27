//! Custom block drafts and the information shown by the canvas Details menu.
use crate::backend::Command;
use blockloom_core::{
    blocks::{BlockDef, BlockPiece, MAX_BRANCHES},
    verbs,
    vocabulary::BLOCKS,
};
use blockstitch_view::{
    definition::{Config, Definition, Sent},
    menus,
    palette::{definition_label, humanize},
};
use serde_json::Value;

pub fn definition(existing: Option<&Value>) -> Definition {
    let config = Config {
        details_note: "A public identifier and a description, kept with the block in the project."
            .into(),
        ..Default::default()
    };
    // The shared editor generates piece IDs from a per-draft seed.
    #[cfg(not(target_arch = "wasm32"))]
    use std::time;
    #[cfg(target_arch = "wasm32")]
    use web_time as time;
    let seed = time::SystemTime::now()
        .duration_since(time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let mut model = Definition::new(config, seed);
    if let Some(def) = existing {
        model.load(def);
    }
    model.begin_edit(0);
    model
}

pub fn command(sent: &Sent) -> Result<Option<Command>, String> {
    let (cmd, args) = match sent {
        Sent::Create(draft) => ("create_block", draft.clone()),
        Sent::Edit(id, draft) => {
            let mut args = draft.clone();
            args["blockId"] = id.clone().into();
            ("edit_block", args)
        }
        Sent::Cancel => return Ok(None),
    };
    // Keep the draft open on validation errors, including the VM's smaller branch limit.
    let pieces: Vec<BlockPiece> = serde::Deserialize::deserialize(&args["pieces"])
        .map_err(|e| format!("Invalid block inputs: {e}"))?;
    if pieces
        .iter()
        .filter(|p| matches!(p, BlockPiece::Branch { .. }))
        .count()
        > MAX_BRANCHES
    {
        return Err(format!("Too many branches: keep at most {MAX_BRANCHES}"));
    }
    BlockDef::validate_pieces(&pieces)?;
    Ok(Some((cmd, args)))
}

pub struct Details {
    pub name: String,
    pub identifier: String,
    pub description: String,
}

pub enum Request {
    Edit(Option<Value>),
    Details(Details, Option<Value>),
}

pub fn request(event: &menus::Sent, definitions: &[Value]) -> Option<Request> {
    let find = |id: &str| definitions.iter().find(|d| d["id"] == id).cloned();
    match event {
        menus::Sent::DetailsRequested { ty } => {
            let def = find(ty);
            Some(Request::Details(details(ty, def.as_ref()), def))
        }
        menus::Sent::BlockMenuAction {
            action,
            instruction,
            ..
        } if action == "edit_block" => Some(Request::Edit(
            instruction["block_id"].as_str().and_then(find),
        )),
        _ => None,
    }
}

pub fn details(ty: &str, def: Option<&Value>) -> Details {
    if let Some(def) = def {
        return Details {
            name: definition_label(def),
            identifier: def["identifier"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(ty)
                .into(),
            description: def["description"].as_str().unwrap_or_default().into(),
        };
    }
    if let Some(verb) = ty
        .strip_prefix("Verb:")
        .or_else(|| ty.strip_prefix("VerbRead:"))
        .and_then(verbs::find)
    {
        return Details {
            name: verb.label.into(),
            identifier: ty.into(),
            description: verb.purpose.into(),
        };
    }
    Details {
        name: humanize(ty),
        identifier: ty.into(),
        description: crate::palette::guide::help(ty)
            .or_else(|| BLOCKS.iter().find(|b| b.r#type == ty).map(|b| b.purpose))
            .unwrap_or_default()
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_and_overflow_do_not_send_a_command() {
        assert!(command(&Sent::Cancel).unwrap().is_none());
        let mut draft = definition(None);
        for _ in 0..MAX_BRANCHES {
            draft.add_piece("Branch", "Any");
        }
        assert!(draft.submit());
        assert!(command(&draft.sent.pop().unwrap()).unwrap().is_some());
        draft.add_piece("Branch", "Any");
        assert!(draft.submit());
        assert!(
            command(&draft.sent.pop().unwrap())
                .unwrap_err()
                .contains(&MAX_BRANCHES.to_string())
        );
    }

    #[test]
    fn header_and_reporter_menus_resolve_the_same_actor_definition() {
        use menus::{Action, Target, sent};
        use serde_json::json;
        let definitions = [json!({"id":"check","identifier":"CHECK_SCORE","shape":"ReturnsBool"})];
        let header = Target::Block {
            strand: "header".into(),
            path: vec![],
            instruction: json!({"type":"BlockHeader","block_id":"check"}),
        };
        let edit = sent(&header, &Action::EditBlock).unwrap();
        assert!(
            matches!(request(&edit, &definitions), Some(Request::Edit(Some(d))) if d == definitions[0])
        );
        assert!(matches!(request(&edit, &[]), Some(Request::Edit(None))));
        let report = blockstitch_view::palette::custom_value(&definitions[0]);
        let inspect = sent(&Target::Value(report), &Action::Details).unwrap();
        let Some(Request::Details(details, Some(def))) = request(&inspect, &definitions) else {
            panic!("Expected an editable reporter");
        };
        assert_eq!(def, definitions[0]);
        assert_eq!(details.identifier, "CHECK_SCORE");
        assert!(request(&sent(&header, &Action::CopyAll).unwrap(), &definitions).is_none());
    }

    #[test]
    fn details_use_the_vocabulary_and_fall_back_to_the_private_id() {
        let movement = details("Move", None);
        assert_eq!(movement.identifier, "Move");
        assert!(movement.description.contains("forward"));
        let mut draft = definition(None);
        draft.type_piece("cooldown");
        draft.add_piece("Input", "Any");
        draft.type_piece("seconds");
        assert!(draft.submit());
        let custom = details("my-block", Some(&draft.draft()));
        assert_eq!(custom.name, "cooldown (seconds)");
        assert_eq!(custom.identifier, "my-block");
    }
}
