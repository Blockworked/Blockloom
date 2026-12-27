use super::*;
use crate::{actor, palette};
use blockloom_app::{AppHandle, Backend};
use blockstitch_view::{
    collections::{Entry, item_from_text},
    palette::Palette,
    snap::Step,
    value_drag::{InstructionAt, Location},
};

fn at(index: usize) -> Vec<Step> {
    vec![Step { index, slot: None }]
}

struct Project {
    backend: Backend,
    actor: Value,
    path: std::path::PathBuf,
}

impl Project {
    fn run(&self, cmd: &str, args: Value) -> Value {
        self.backend
            .dispatch(cmd, args)
            .unwrap_or_else(|e| panic!("{cmd}: {e}"))
    }

    fn doc(&self) -> Document {
        actor::selected_actor(&self.run("get_state", json!({})))
            .unwrap()
            .unwrap()
            .document
    }

    fn apply(&self, event: CanvasEvent) -> Value {
        let (cmd, args) = command(&event, &self.doc()).unwrap();
        self.run(cmd, args)
    }

    fn reopen(&self) -> Document {
        self.run("close_project", json!({}));
        self.run("open_project", json!({"path":self.path}));
        self.run("select_actor", json!({"actorId":self.actor}));
        self.doc()
    }
}

fn isolated(test: impl FnOnce(&Project)) {
    // The backend reads the data directory from the environment. Isolate it from other tests.
    const CHILD: &str = "BLOCKLOOM_CANVAS_COMMAND_TEST";
    let Some(dir) = std::env::var_os(CHILD) else {
        let root = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, root.path())
            .env("BLOCKLOOM_DATA_DIR", root.path())
            .env("HOME", root.path())
            .status()
            .unwrap();
        assert!(
            status.success() && blockloom_core::project::is_project_dir(&root.path().join("Edits"))
        );
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let backend = Backend::start(AppHandle::new(|_| {}));
    backend
        .dispatch("create_project", json!({"name":"Edits","location":dir}))
        .unwrap();
    let actor = backend
        .dispatch("add_actor", json!({"name":"Ball","shape":"Circle"}))
        .unwrap();
    backend
        .dispatch("select_actor", json!({"actorId":actor}))
        .unwrap();
    let project = Project {
        backend,
        actor,
        path: dir.join("Edits"),
    };
    test(&project);
    project.backend.shutdown();
}

#[test]
fn local_list_and_global_dict_keep_their_items_and_positions() {
    isolated(|project| {
        project.run("create_list", json!({"name":"inventory"}));
        project.run("create_dict", json!({"name":"prices","scope":"global"}));
        project.apply(CanvasEvent::Collection(CollectionEdit::ListItemsEdited {
            name: "inventory".into(),
            items: vec![item_from_text("12"), item_from_text("apple")],
        }));
        project.apply(CanvasEvent::Collection(CollectionEdit::DictEntriesEdited {
            name: "prices".into(),
            entries: vec![Entry {
                key: "apple".into(),
                value: item_from_text("3.5"),
            }],
        }));
        project.apply(CanvasEvent::Collection(
            CollectionEdit::DictEditorStateChanged {
                name: "prices".into(),
                visible: false,
                x: 90.2,
                y: 85.7,
            },
        ));
        project.apply(CanvasEvent::Collection(
            CollectionEdit::ListEditorStateChanged {
                name: "inventory".into(),
                visible: false,
                x: 17.2,
                y: 20.7,
            },
        ));
        for (noun, name) in [("list", "inventory"), ("dict", "prices")] {
            let (cmd, args) = palette_command(
                &PaletteEvent::CollectionShown {
                    noun: noun.into(),
                    name: name.into(),
                    visible: true,
                },
                &project.doc(),
            )
            .unwrap();
            project.run(cmd, args);
        }

        let reopened = project.reopen();
        let list = &reopened.list_editors[0];
        assert!(list.editor_visible);
        assert_eq!((list.editor_x, list.editor_y), (Some(17.), Some(21.)));
        assert_eq!(list.items, [item_from_text("12"), item_from_text("apple")]);
        let dict = &reopened.dict_editors[0];
        assert!(dict.editor_visible);
        assert_eq!((dict.editor_x, dict.editor_y), (Some(90.), Some(86.)));
        assert_eq!(dict.entries[0].key, "apple");
        assert_eq!(dict.entries[0].value, item_from_text("3.5"));
    });
}

#[test]
fn add_a_start_event_to_an_action_then_undo_and_redo() {
    isolated(|project| {
        let id = project.run("add_strand", json!({
            "x":27,"y":45, "instruction":{"id":"say","type":"Say","text":{"kind":"Text","value":"Go!"}}
        }));
        let find = |doc: Document| doc.strands.into_iter().find(|s| s["id"] == id).unwrap();
        let original = find(project.doc());
        project.run(
            "add_instruction",
            crate::first_script::start_on_play(id.as_str().unwrap()),
        );
        let started = find(project.doc());
        assert_eq!(started["instructions"][0]["type"], "WhenStarted");
        assert_eq!(started["instructions"][1], original["instructions"][0]);
        project.run("undo", json!({}));
        assert_eq!(find(project.doc()), original);
        project.run("redo", json!({}));
        assert_eq!(find(project.reopen()), started);
    });
}

#[test]
fn boolean_switch_and_nested_verbs_survive_reopen() {
    isolated(|project| {
        let registry = actor::registry();
        let config = palette::config(&registry, &project.doc(), false);
        let palette = Palette {
            config: &config,
            registry: &registry,
        };
        let mut visibility = palette.prefab("SetVisible");
        visibility["visible"] = "false".into();
        let stack = project.apply(CanvasEvent::Palette(PaletteEdit::AddStrand {
            instruction: visibility,
            x: -12.5,
            y: 4.6,
            variable_to_create: None,
        }));
        let stack_id = stack.as_str().unwrap();
        let read_stack = || {
            project
                .doc()
                .strands
                .into_iter()
                .find(|s| s["id"] == stack)
                .unwrap()
        };
        assert_eq!(read_stack()["instructions"][0]["visible"], false);
        let mut toggle = InstructionAt {
            strand: stack_id.into(),
            path: at(0),
            instruction: read_stack()["instructions"][0].clone(),
        };
        toggle.set_text("visible", None, "true".into());
        project.apply(CanvasEvent::InstructionEdited(toggle));
        project.run("undo", json!({}));
        assert_eq!(read_stack()["instructions"][0]["visible"], false);
        project.run("redo", json!({}));
        let mut verb = palette.prefab("Verb:expect");
        verb["args"][1]["value"] = "closed".into();
        project.apply(CanvasEvent::Palette(PaletteEdit::InsertInstruction {
            strand_id: stack_id.into(),
            path: at(1),
            instruction: verb,
            target_y: None,
            variable_to_create: None,
        }));
        let reporter = palette.operator_value(&("VerbRead:screen_open".into(), "bool".into(), 1));
        project.apply(CanvasEvent::Palette(PaletteEdit::PutValue {
            location: Location::Field {
                strand_id: stack_id.into(),
                index: at(1),
                field_id: "PluginArg:0".into(),
                path: vec![],
            },
            value: reporter,
        }));

        let reopened = project.reopen();
        let stack = reopened.strands.iter().find(|s| s["id"] == stack).unwrap();
        assert_eq!(stack["x"], -12);
        assert_eq!(stack["instructions"][0]["visible"], true);
        let expect = &stack["instructions"][1];
        assert_eq!(expect["type"], "Verb");
        assert_eq!(expect["verb"], "expect");
        assert_eq!(expect["args"][1]["value"], "closed");
        assert_eq!(expect["args"][0]["op"], "Verb");
        assert_eq!(expect["args"][0]["args"][0]["value"], "screen_open");
        assert_eq!(expect["args"][0]["args"][1]["value"], "pause");
    });
}

#[test]
fn branch_chip_delete_undo_and_cut_paste_survive_reopen() {
    isolated(|project| {
        let registry = actor::registry();
        let config = palette::config(&registry, &project.doc(), false);
        let palette = Palette {
            config: &config,
            registry: &registry,
        };
        let def = project.run(
            "create_block",
            json!({
                "pieces":[
                    {"kind":"Label","id":"label","text":"check"},
                    {"kind":"Branch","id":"then","name":"then"}
                ],
                "shape":"ReturnsValue","color":"#4C97FF"
            }),
        );
        let header = project
            .doc()
            .strands
            .into_iter()
            .find(|s| s["instructions"][0]["block_id"] == def)
            .unwrap();
        project.apply(CanvasEvent::RunBranchRequested {
            strand: header["id"].as_str().unwrap().into(),
            path: at(0),
            name: "then".into(),
        });
        let report = blockstitch_view::palette::custom_value(&project.doc().definitions[0]);
        let floating = project.apply(CanvasEvent::Palette(PaletteEdit::CreateFloatingValue {
            value: report,
            x: 11.,
            y: 22.,
            origin_block_id: Some(String::new()),
        }));
        let branch = format!(
            "{REPORTER_BRANCH_PREFIX}{}",
            json!({"location":{"kind":"Floating","floating_id":floating,"path":[]},"slot":0})
        );
        project.apply(CanvasEvent::Palette(PaletteEdit::InsertInstruction {
            strand_id: branch.clone(),
            path: at(0),
            instruction: palette.prefab("SetTrailEnabled"),
            target_y: None,
            variable_to_create: None,
        }));
        project.apply(CanvasEvent::Menu(Sent::InstructionRemoved {
            strand: branch.clone(),
            path: at(0),
        }));
        assert!(
            project.doc().floating[0].value["branches"][0]
                .as_array()
                .unwrap()
                .is_empty()
        );
        project.run("undo", json!({}));
        let cut = CanvasEvent::Menu(Sent::BlockMenuAction {
            action: "cut".into(),
            strand: branch,
            path: at(0),
            instruction: palette.prefab("SetTrailEnabled"),
        });
        let (cmd, args) = command(&cut, &project.doc()).unwrap();
        let mut clipboard = None;
        crate::backend::dispatch(&project.backend, &mut clipboard, cmd, args).unwrap();
        crate::backend::dispatch(
            &project.backend,
            &mut clipboard,
            "paste_fragment",
            json!({"x":88,"y":99}),
        )
        .unwrap();

        let reopened = project.reopen();
        let header = reopened
            .strands
            .iter()
            .find(|s| s["id"] == header["id"])
            .unwrap();
        assert_eq!(header["instructions"][1]["type"], "RunBranch");
        assert_eq!(header["instructions"][1]["name"], "then");
        assert!(reopened.floating[0].origin_block_id.is_none());
        assert!(
            reopened.floating[0].value["branches"][0]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(
            reopened
                .strands
                .iter()
                .any(|s| s["x"] == 88 && s["instructions"][0]["type"] == "SetTrailEnabled")
        );
    });
}

#[test]
fn definition_edits_preserve_calls_branches_and_notes() {
    isolated(|project| {
        let submit = |mut draft: blockstitch_view::definition::Definition| {
            assert!(draft.submit(), "{}", draft.validation_error);
            let (cmd, args) = blocks::command(&draft.sent.pop().unwrap())
                .unwrap()
                .unwrap();
            project.run(cmd, args)
        };
        let mut draft = blocks::definition(None);
        draft.type_piece("check");
        draft.add_piece("Input", "Any");
        draft.type_piece("score");
        draft.add_piece("Branch", "Any");
        draft.type_piece("passed");
        draft.icon = "trophy".into();
        draft.identifier = "CHECK_SCORE".into();
        let id = submit(draft);
        let doc = project.doc();
        let def = &doc.definitions[0];
        let header = doc
            .strands
            .iter()
            .find(|s| s["instructions"][0]["block_id"] == id)
            .unwrap();
        project.apply(CanvasEvent::RunBranchRequested {
            strand: header["id"].as_str().unwrap().into(),
            path: at(0),
            name: "passed".into(),
        });
        let mut call = blockstitch_view::palette::custom_instruction(def);
        call["args"][0] = json!({"kind":"Number","value":17});
        call["branches"][0] = json!([{"type":"SetVisible","visible":true,"id":"visible"}]);
        project.apply(CanvasEvent::Palette(PaletteEdit::AddStrand {
            instruction: call.clone(),
            x: 60.,
            y: 120.,
            variable_to_create: None,
        }));
        project.apply(CanvasEvent::Menu(Sent::CommentForInstructionRequested {
            instruction: call.clone(),
        }));

        let mut edit = blocks::definition(Some(def));
        edit.type_piece("compare");
        edit.begin_edit(1);
        edit.type_piece("points");
        edit.begin_edit(2);
        edit.type_piece("won");
        edit.description = "Runs the branch on success.".into();
        submit(edit);
        project.run("undo", json!({}));
        assert_eq!(project.doc().definitions, doc.definitions);
        project.run("redo", json!({}));

        let reopened = project.reopen();
        assert_eq!(reopened.definitions.len(), 1);
        let saved = &reopened.definitions[0];
        assert_eq!(saved["id"], id);
        assert_eq!(saved["icon"], "trophy");
        let details = blocks::details(id.as_str().unwrap(), Some(saved));
        assert_eq!(details.name, "compare (points)");
        assert_eq!(details.identifier, "CHECK_SCORE");
        assert_eq!(details.description, "Runs the branch on success.");
        let header = reopened
            .strands
            .iter()
            .find(|s| s["id"] == header["id"])
            .unwrap();
        assert_eq!(header["instructions"][1]["name"], "won");
        let placed = reopened
            .strands
            .iter()
            .find(|s| s["instructions"][0]["id"] == call["id"])
            .unwrap();
        assert_eq!(placed["instructions"][0]["args"][0]["value"], 17.);
        assert_eq!(placed["instructions"][0]["branches"][0][0]["id"], "visible");
        assert!(
            reopened
                .comments
                .iter()
                .any(|note| note.attached_to.as_deref() == call["id"].as_str())
        );
    });
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn plugin_hat_statement_and_nested_reporter_keep_their_wire_ids_after_reopen() {
    isolated(|project| {
        // Only the schema is needed to edit a script. Never load a plugin module.
        let schema: Value = serde_json::from_str(include_str!(
            "../../../plugins/examples/tally/package/schemas/tally.json"
        ))
        .unwrap();
        let mut plugins = palette::Plugins::default();
        let blocks = schema["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|block| json!({"plugin":"com.example.tally","block":block}))
            .collect::<Value>();
        plugins.sync(&blocks);
        let registry = plugins.registry();
        let config = plugins.config(&registry, &project.doc(), false);
        let palette = Palette {
            config: &config,
            registry: &registry,
        };
        let apply = |event| {
            let mut doc = project.doc();
            plugins.prepare(&mut doc);
            let (cmd, args) = plugins.command(&event, &doc).unwrap();
            project.run(cmd, args)
        };
        let mut hat = palette.prefab("PluginHat:com.example.tally/changed");
        hat["args"][0] = "points".into();
        let stack = apply(CanvasEvent::Palette(PaletteEdit::AddStrand {
            instruction: hat,
            x: 20.,
            y: 15.,
            variable_to_create: None,
        }));
        let strand = stack.as_str().unwrap();
        apply(CanvasEvent::Palette(PaletteEdit::InsertInstruction {
            strand_id: strand.into(),
            path: at(1),
            instruction: palette.prefab("Plugin:com.example.tally/add"),
            target_y: None,
            variable_to_create: None,
        }));
        let slot = |path| Location::Field {
            strand_id: strand.into(),
            index: at(1),
            field_id: "PluginArg:0".into(),
            path,
        };
        apply(CanvasEvent::Palette(PaletteEdit::PutValue {
            location: slot(vec![]),
            value: palette.operator_value(&(
                "PluginRead:com.example.tally/count".into(),
                "number".into(),
                1,
            )),
        }));
        apply(CanvasEvent::Value(ValueEdit::ValueEdited {
            location: slot(vec![0]),
            text: "coins".into(),
        }));
        let doc = project.reopen();
        let stack = doc.strands.iter().find(|s| s["id"] == stack).unwrap();
        let hat = &stack["instructions"][0];
        assert_eq!(hat["type"], "WhenPlugin");
        assert_eq!(hat["args"][0], "points");
        assert_eq!(hat["event"], "changed");
        let statement = &stack["instructions"][1];
        assert_eq!(statement["type"], "PluginBlock");
        assert_eq!(statement["block"], "add");
        let read = &statement["args"][0];
        assert_eq!(read["op"], "PluginRead");
        assert_eq!(read["args"][0]["value"], "com.example.tally");
        assert_eq!(read["args"][1]["value"], "count");
        assert_eq!(read["args"][2]["value"], "coins");
    });
}
