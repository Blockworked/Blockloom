//! In-memory host for desktop canvas commands. Only a successful save advances history.
#[path = "panels.rs"]
mod panels;
#[path = "plugins.rs"]
pub(crate) mod plugins;
#[path = "prefabs.rs"]
mod prefabs;
#[path = "scenes.rs"]
mod scenes;
use blockloom_core::{
    blocks::{BlockPiece, InstructionKind, match_call_kind, normalize_block_color},
    project::Project,
    scene::Mode,
    wire::{from_wire, to_wire},
};
use blockstitch_core::editor::{EditCommand, InstrPath, ValueDestination};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;

pub(crate) const DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
pub type Command = (&'static str, Value);
use wasm_bindgen::prelude::*;

#[wasm_bindgen(raw_module = "./browser.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = readDraft)]
    fn read_draft() -> Result<Option<String>, JsValue>;
    #[wasm_bindgen(catch, js_name = writeDraft)]
    fn write_draft(saved: &str, action: &str, history_limit: usize) -> Result<(), JsValue>;
}
const STORAGE_ERROR: &str =
    "Cannot save this edit: enable site storage or free space and try again";

#[derive(Clone, Serialize, Deserialize)]
struct Draft {
    project: Project,
    selected_actor: String,
}

// The static development host has no starter API.
#[wasm_bindgen]
pub fn browser_starter(three_d: bool) -> Result<String, JsValue> {
    serde_json::to_string(&Project::starter(
        "Untitled",
        if three_d { Mode::ThreeD } else { Mode::TwoD },
    ))
    .map_err(|e| JsValue::from_str(&e.to_string()))
}

// Studio imports the same editable assets the desktop template writes to disk.
#[wasm_bindgen]
pub fn art_starter() -> Result<String, JsValue> {
    let project = blockloom_core::physics::sample::lily_pad::build("Lily Pad Launch", Mode::TwoD)?;
    serde_json::to_string(&project).map_err(|e| JsValue::from_str(&e.to_string()))
}

#[wasm_bindgen]
pub fn art_starter_file(path: &str) -> Result<Vec<u8>, JsValue> {
    blockloom_core::physics::sample::lily_pad::FILES
        .into_iter()
        .find_map(|(name, bytes)| (name == path).then(|| bytes.to_vec()))
        .ok_or_else(|| JsValue::from_str("Missing sample file: reload Studio and try again."))
}

// The shortcut inserts ordinary editable blocks, just like a drag from the palette.
fn movement_blocks(player: u8, three_d: bool) -> Vec<blockloom_core::blocks::Instruction> {
    use blockloom_core::{
        blocks::{Instruction, InstructionKind as K},
        scene::Axis,
        value::{Op, Value},
    };
    let (forward, step): (Axis, f64) = if three_d {
        (Axis::Z, -0.06)
    } else {
        (Axis::Y, 4.)
    };
    let body = [
        ("left arrow", Axis::X, -step.abs()),
        ("right arrow", Axis::X, step.abs()),
        ("up arrow", forward, step),
        ("down arrow", forward, -step),
    ]
    .into_iter()
    .map(|(key, axis, by)| {
        Instruction::new(K::If {
            condition: Value::op(
                Op::from_name("PlayerKeyDown"),
                vec![Value::number(f64::from(player)), Value::text(key)],
            ),
            body: vec![Instruction::new(K::ChangePosition {
                axis,
                by: Value::number(by),
            })]
            .into(),
        })
    })
    .collect();
    vec![
        Instruction::new(K::WhenStarted),
        Instruction::new(K::Forever { body }),
    ]
}

impl Draft {
    fn starter() -> Self {
        let project = Project::starter("Untitled", Mode::TwoD);
        Self {
            selected_actor: project.actors[0].id.clone(),
            project,
        }
    }

    fn edit(&mut self, (name, args): Command) -> Result<(), String> {
        match name {
            "multiplayer" => {
                let enabled = from_wire::<bool>(args["enabled"].clone())?;
                let players = from_wire::<Option<u8>>(args["players"].clone())?.unwrap_or(2);
                if !(2..=8).contains(&players) {
                    return Err("Invalid room size: choose 2 to 8 players".into());
                }
                self.project.multiplayer = Default::default();
                if enabled {
                    self.project.multiplayer.enabled = true;
                    self.project.multiplayer.max_guests = usize::from(players - 1);
                }
                if let Some(player) = from_wire::<Option<u8>>(args["controls"].clone())? {
                    if !enabled || !(1..=players).contains(&player) {
                        return Err("Invalid controls: choose a player in this room".into());
                    }
                    let three_d = self.project.world.mode.is_3d();
                    let graph = &mut self
                        .project
                        .actor_mut(&self.selected_actor)
                        .ok_or("Actor missing: select an actor")?
                        .graph;
                    let (x, y) = if graph.strands.is_empty() {
                        (32, 32)
                    } else {
                        graph.next_strand_position()
                    };
                    graph.add_strand(x, y, movement_blocks(player, three_d));
                }
                return Ok(());
            }
            "manage_scene" => return self.change_scene(from_wire(args)?),
            "scene_edit" => {
                *self = from_wire(args)?;
                return Ok(());
            }
            "edit_interface" => {
                if args["source"] != to_wire(&self.project.world.interface)? {
                    return Err("Interface changed: reopen the designer".into());
                }
                // The scene saves a tree: the edit applies to the flat
                // document it lowers to, then maps back onto the tree.
                let interface = &mut self.project.world.interface;
                let mut document = interface.lower()?;
                document.apply_edit(&from_wire(args["edit"].clone())?)?;
                *interface = blockloom_core::ui_tree::UiScreen::from_edit(interface, &document);
                return Ok(());
            }
            "select_actor" | "add_actor" | "remove_actor" | "duplicate_actor" | "rename_actor"
            | "move_actor" | "add_component" | "set_property" => {
                return panels::edit(&mut self.project, &mut self.selected_actor, (name, args));
            }
            _ => {}
        }
        let graph = &mut self
            .project
            .actor_mut(&self.selected_actor)
            .ok_or("Actor missing: reload the page")?
            .graph;
        if blockloom_core::branches::targeted(name, &args) {
            blockloom_core::branches::edit(graph, name, &args)?;
            return Ok(());
        }
        let text = |key: &str| {
            args[key]
                .as_str()
                .ok_or_else(|| format!("Missing {key}: retry the edit"))
        };
        let xy = || -> Result<(i32, i32), String> {
            Ok((from_wire(args["x"].clone())?, from_wire(args["y"].clone())?))
        };
        let strand = || text("strandId");
        let path = || from_wire::<InstrPath>(args["path"].clone());
        let instruction = || from_wire(args["instruction"].clone());
        let location = || from_wire(args["location"].clone());
        let comment = || text("commentId");
        let changed = match name {
            "create_block" | "edit_block" => {
                let pieces: Vec<BlockPiece> = from_wire(args["pieces"].clone())?;
                let shape = from_wire(args["shape"].clone())?;
                let color =
                    normalize_block_color(text("color")?).ok_or("Choose a valid block color")?;
                let id = if name == "create_block" {
                    let (x, y) = graph.next_strand_position();
                    graph.create_block(pieces, shape, color, x, y, |id| {
                        InstructionKind::BlockHeader {
                            block_id: id.to_owned(),
                        }
                    })
                } else {
                    let id = text("blockId")?;
                    let branched = pieces
                        .iter()
                        .any(|p| matches!(p, BlockPiece::Branch { .. }));
                    match_call_kind(graph, id, branched);
                    graph.update_block(id, pieces, shape, &color)?;
                    id.to_owned()
                };
                graph.set_block_details(
                    &id,
                    text("identifier")?,
                    text("description")?,
                    text("icon")?,
                )?;
                true
            }
            "delete_block" => {
                graph.remove_block(text("blockId")?);
                true
            }
            "create_variable" | "create_list" | "create_dict" => {
                let key = text("name")?;
                match (name, text("scope")? == "global") {
                    ("create_variable", _) if key.starts_with('~') => {
                        return Err("Choose a variable name without a leading ~".into());
                    }
                    ("create_variable", true) => self.project.create_global(key)?,
                    ("create_variable", false) => graph.create_variable(key)?,
                    ("create_list", true) => self.project.create_global_list(key)?,
                    ("create_list", false) => graph.create_list(key)?,
                    (_, true) => self.project.create_global_dict(key)?,
                    (_, false) => graph.create_dict(key)?,
                };
                true
            }
            "rename_variable" => {
                let (old, new) = (text("oldName")?, text("newName")?);
                if new.starts_with('~') {
                    return Err("Choose a variable name without a leading ~".into());
                }
                if graph.variables.iter().any(|v| v.name == old) {
                    graph.rename_variable(old, new)?;
                } else {
                    self.project.rename_global(old, new)?;
                }
                true
            }
            "delete_variable" => {
                let key = text("name")?;
                if graph.variables.iter().any(|v| v.name == key) {
                    graph.remove_variable(key);
                } else {
                    self.project.remove_global(key);
                }
                true
            }
            "set_list_editor_state" | "set_dict_editor_state" => {
                let key = text("name")?;
                let visible = from_wire(args["visible"].clone())?;
                let (x, y) = xy()?;
                if name == "set_list_editor_state" {
                    if graph.lists.iter().any(|v| v.name == key) {
                        graph.set_list_editor_state(key, visible, x, y)?;
                    } else {
                        let list = self
                            .project
                            .global_lists
                            .iter_mut()
                            .find(|v| v.name == key)
                            .ok_or("List missing: select another list")?;
                        list.editor_visible = visible;
                        list.editor_x = x.max(0);
                        list.editor_y = y.max(0);
                    }
                } else if graph.dicts.iter().any(|v| v.name == key) {
                    graph.set_dict_editor_state(key, visible, x, y)?;
                } else {
                    let dict = self
                        .project
                        .global_dicts
                        .iter_mut()
                        .find(|v| v.name == key)
                        .ok_or("Dictionary missing: select another dictionary")?;
                    dict.editor_visible = visible;
                    dict.editor_x = x.max(0);
                    dict.editor_y = y.max(0);
                }
                true
            }
            "paste_instructions" => {
                let (x, y) = xy()?;
                let steps: Vec<blockloom_core::blocks::Instruction> =
                    from_wire(args["instructions"].clone())?;
                graph.add_strand(x, y, steps);
                true
            }
            "add_strand" => {
                let (x, y) = xy()?;
                graph.add_strand(x, y, vec![instruction()?]);
                true
            }
            "move_strand" => {
                let (x, y) = xy()?;
                graph.move_strand(strand()?, x, y)
            }
            "remove_strand" => graph.remove_strand(strand()?),
            "split_strand" | "delete_instruction" => {
                let (x, y) = xy()?;
                if name == "split_strand" {
                    graph.split_strand(strand()?, &path()?, x, y)?;
                } else {
                    graph.delete_instruction(strand()?, &path()?, x, y)?;
                }
                true
            }
            "merge_tail" | "merge_strand" | "add_instruction" => {
                let target = if name == "add_instruction" {
                    strand()?
                } else {
                    text("targetId")?
                };
                let at = if name == "merge_tail" {
                    from_wire(args["targetPath"].clone())?
                } else {
                    path()?
                };
                match name {
                    "merge_tail" => {
                        graph.merge_tail(strand()?, &path()?, target, &at)?;
                    }
                    "merge_strand" => {
                        graph.merge_strand(text("draggedId")?, target, &at)?;
                    }
                    _ => {
                        graph.insert_instruction(target, &at, instruction()?)?;
                    }
                }
                if at.len() == 1
                    && at[0].index == 0
                    && let Some(y) = from_wire::<Option<i32>>(args["targetY"].clone())?
                    && let Some(stack) = graph.strand_mut(target)
                {
                    stack.y = y;
                }
                true
            }
            "edit_instruction" => graph.replace_instruction(strand()?, &path()?, instruction()?),
            "put_value" => graph.put_value(&location()?, from_wire(args["value"].clone())?),
            "take_value" => graph.take_value(&location()?).is_some(),
            "create_floating_value" => {
                let (x, y) = xy()?;
                graph.add_floating_value(
                    x,
                    y,
                    from_wire(args["value"].clone())?,
                    from_wire(args["originBlockId"].clone())?,
                );
                true
            }
            "move_floating_value" => {
                let (x, y) = xy()?;
                graph.move_floating_value(text("floatingId")?, x, y)
            }
            "remove_floating_value" => graph.remove_floating_value(text("floatingId")?),
            "create_comment" => {
                let (x, y) = xy()?;
                graph.add_comment(
                    x,
                    y,
                    text("text")?.into(),
                    from_wire(args["attachedTo"].clone())?,
                );
                true
            }
            "move_comment" => {
                let (x, y) = xy()?;
                graph.move_comment(comment()?, x, y)
            }
            "edit_comment_text" => graph.set_comment_text(comment()?, text("text")?.into()),
            "set_comment_collapsed" => {
                graph.set_comment_collapsed(comment()?, from_wire(args["collapsed"].clone())?)
            }
            "remove_comment" => graph.remove_comment(comment()?),
            _ => {
                let edit = match name {
                    "duplicate_instruction" => EditCommand::DuplicateInstruction {
                        strand_id: strand()?.into(),
                        path: path()?,
                    },
                    "remove_instruction" => EditCommand::RemoveInstructions {
                        strand_id: strand()?.into(),
                        path: path()?,
                        count: from_wire(args["count"].clone())?,
                    },
                    "edit_value_field" => EditCommand::EditFieldText {
                        location: location()?,
                        text: text("text")?.into(),
                    },
                    "move_value" => {
                        let (x, y) = xy()?;
                        let to = match from_wire(args["to"].clone())? {
                            Some(slot) => ValueDestination::Slot(slot),
                            None => ValueDestination::Canvas {
                                x,
                                y,
                                origin_block_id: from_wire(args["originBlockId"].clone())?,
                            },
                        };
                        EditCommand::MoveValue {
                            from: from_wire(args["from"].clone())?,
                            to,
                        }
                    }
                    _ => return Err("Unavailable in this preview: try another block edit".into()),
                };
                graph.apply_edit(edit, &Default::default())?;
                true
            }
        };
        changed
            .then_some(())
            .ok_or("Block missing: select it again".into())
    }

    fn canvas(&self) -> Result<crate::actor::ActorCanvas, String> {
        // Only the selected graph and shared collections feed the canvas.
        // Move wire values directly into the snapshot, avoiding a second JSON copy.
        let actor = self
            .project
            .actor(&self.selected_actor)
            .ok_or("Actor missing: reload the page")?;
        let mut snapshot = json!({"selected_actor":self.selected_actor,"project":{}});
        let project = &mut snapshot["project"];
        project["actors"] = Value::Array(vec![to_wire(actor)?]);
        project["globals"] = to_wire(&self.project.globals)?;
        project["global_lists"] = to_wire(&self.project.global_lists)?;
        project["global_dicts"] = to_wire(&self.project.global_dicts)?;
        crate::actor::selected_actor(&snapshot)
            .map_err(|e| e.to_string())?
            .ok_or("No actor selected: restore a valid draft".into())
    }
}

// The first account snapshot can have different JSON formatting from Rust's.
struct Checkpoint {
    draft: Draft,
    original: Option<String>,
}

pub struct Session {
    draft: Draft,
    saved: String,
    undo: VecDeque<Checkpoint>,
    staged: Option<(Value, Draft)>,
    redo: Vec<Draft>,
}

impl Session {
    pub fn open() -> Result<Self, String> {
        let (draft, saved) = match read_draft().map_err(|_| STORAGE_ERROR)? {
            Some(saved) => {
                let draft: Draft = serde_json::from_str(&saved)
                    .map_err(|_| "Unreadable draft: back up site data before clearing it")?;
                (draft, saved)
            }
            None => {
                let draft = Draft::starter();
                let saved = serde_json::to_string(&draft).map_err(|e| e.to_string())?;
                write_draft(&saved, "init", 0).map_err(|_| STORAGE_ERROR)?;
                (draft, saved)
            }
        };
        Ok(Self {
            draft,
            saved,
            undo: Default::default(),
            staged: None,
            redo: vec![],
        })
    }

    pub fn canvas(&self) -> Result<crate::actor::ActorCanvas, String> {
        self.draft.canvas()
    }
    pub fn project(&self) -> &Project {
        &self.draft.project
    }
    pub fn selection(&self) -> &str {
        &self.draft.selected_actor
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn discard_agent(&mut self) {
        self.staged = None;
    }

    pub fn stage_agent(&mut self, proposal: Value) -> Result<String, String> {
        self.discard_agent();
        if read_draft().map_err(|_| STORAGE_ERROR)?.as_ref() != Some(&self.saved) {
            return Err("Draft changed: reload before reviewing this proposal".into());
        }
        let mut next = Draft {
            project: blockloom_core::agent::stage(&self.draft.project, &proposal)?,
            selected_actor: self.draft.selected_actor.clone(),
        };
        let preview = serde_json::to_string(&next).map_err(|e| e.to_string())?;
        prefabs::sync(&mut next.project)?;
        if serde_json::to_string(&next).map_err(|e| e.to_string())? != preview {
            return Err("Prefab changes detected: update your prefabs before reviewing".into());
        }
        next.canvas()?;
        self.staged = Some((proposal, next));
        Ok(preview)
    }

    /// Takes a teammate's merged edits. Shared undo lives in the co-editing
    /// session, so local history ends here.
    pub fn adopt(
        &mut self,
        change: &blockloom_core::change::Change,
    ) -> Result<crate::actor::ActorCanvas, String> {
        let mut next = self.draft.clone();
        change.apply(&mut next.project, true);
        if next.project.actor(&next.selected_actor).is_none() {
            next.selected_actor = next
                .project
                .actors
                .first()
                .ok_or("Shared project has no actors: ask the host to add one")?
                .id
                .clone();
        }
        let canvas = next.canvas()?;
        if read_draft().map_err(|_| STORAGE_ERROR)?.as_ref() != Some(&self.saved) {
            return Err("Draft changed in another tab: reload to continue".into());
        }
        let saved = serde_json::to_string(&next).map_err(|e| e.to_string())?;
        if saved != self.saved {
            write_draft(&saved, "coedit", 0).map_err(|_| STORAGE_ERROR)?;
            self.saved = saved;
            self.draft = next;
        }
        self.forget_history();
        Ok(canvas)
    }

    pub fn forget_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.staged = None;
    }

    pub fn apply(&mut self, command: Command) -> Result<crate::actor::ActorCanvas, String> {
        let name = command.0;
        let staged = self.staged.take();
        let next = match name {
            "apply_agent" => {
                staged
                    .filter(|(proposal, _)| proposal == &command.1)
                    .ok_or("Proposal changed: review it again")?
                    .1
            }
            "undo" => self.undo.back().ok_or("Nothing to undo")?.draft.clone(),
            "redo" => self.redo.last().cloned().ok_or("Nothing to redo")?,
            _ => {
                let mut next = self.draft.clone();
                next.edit(command)?;
                prefabs::sync(&mut next.project)?;
                next
            }
        };
        let canvas = next.canvas()?;
        if read_draft().map_err(|_| STORAGE_ERROR)?.as_ref() != Some(&self.saved) {
            return Err("Draft changed in another tab: reload to continue".into());
        }
        let original = if name == "undo" {
            self.undo.back().and_then(|entry| entry.original.clone())
        } else {
            None
        };
        let saved = match original {
            Some(saved) => saved,
            None => serde_json::to_string(&next).map_err(|e| e.to_string())?,
        };
        if saved.len() > DOCUMENT_BYTES
            && serde_json::to_vec(&next.project)
                .map_err(|e| e.to_string())?
                .len()
                > DOCUMENT_BYTES
        {
            return Err(
                "Scene and script data exceeds 8 MiB without media. Simplify the project.".into(),
            );
        }
        if saved != self.saved {
            let limit = (80 * 1024 * 1024 / saved.len()).clamp(1, 40);
            write_draft(&saved, name, limit).map_err(|_| STORAGE_ERROR)?;
            let previous_bytes = std::mem::replace(&mut self.saved, saved);
            let previous = std::mem::replace(&mut self.draft, next);
            match name {
                "undo" => {
                    self.undo.pop_back();
                    self.redo.push(previous);
                }
                "select_actor" => {}
                _ => {
                    if name == "redo" {
                        self.redo.pop();
                    } else {
                        self.redo.clear();
                    }
                    let original = if matches!(name, "apply_agent" | "redo")
                        && serde_json::to_string(&previous).ok().as_ref() != Some(&previous_bytes)
                    {
                        Some(previous_bytes)
                    } else {
                        None
                    };
                    self.undo.push_back(Checkpoint {
                        draft: previous,
                        original,
                    });
                    // The host keeps immutable media outside the undo snapshots.
                    while self.undo.len() > limit {
                        self.undo.pop_front();
                    }
                }
            }
        }
        Ok(canvas)
    }
}
