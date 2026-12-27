//! Adapt a full Backend snapshot to Blockstitch's canvas inputs.

use std::rc::Rc;

use anyhow::{Context, Result};
use blockloom_core::{verbs, vocabulary::BLOCKS};
use blockstitch_gpui::canvas::Document;
use blockstitch_view::collections::{DictData, ListData};
use blockstitch_view::comments::{Comment, Floating};
use blockstitch_view::rows::{
    Choice, Operator, Options, Piece, PieceIndex, Registry, Resolver, Row, Shape,
};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug)]
pub struct ActorCanvas {
    pub id: String,
    pub name: String,
    pub document: Document,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct CanvasFields {
    name: String,
    strands: Vec<Value>,
    comments: Vec<Comment>,
    floating_values: Vec<Floating>,
    block_defs: Vec<Value>,
    variables: Vec<Named>,
    lists: Vec<ListData>,
    dicts: Vec<DictData>,
}

#[derive(Deserialize)]
struct Globals {
    #[serde(default)]
    globals: Vec<Named>,
    #[serde(default)]
    global_lists: Vec<ListData>,
    #[serde(default)]
    global_dicts: Vec<DictData>,
}

// As in Blocks.qml, an actor's collection hides a shared one of the same name.
fn scoped<T>(mut own: Vec<T>, mut shared: Vec<T>, name: impl Fn(&T) -> &str) -> Vec<T> {
    shared.retain(|item| !own.iter().any(|local| name(local) == name(item)));
    own.extend(shared);
    own
}

/// The backend already resolves the active scene and selection. A null selection
/// can be intentional, even when the scene contains actors.
pub fn selected_actor(snapshot: &Value) -> Result<Option<ActorCanvas>> {
    let Some(id) = snapshot["selected_actor"]
        .as_str()
        .filter(|id| !id.is_empty())
    else {
        return Ok(None);
    };
    let project = &snapshot["project"];
    let actor = project["actors"]
        .as_array()
        .and_then(|actors| actors.iter().find(|actor| actor["id"] == id))
        .context("Selected actor is missing: select an actor in the active scene")?;
    let actor =
        CanvasFields::deserialize(actor).context("Invalid actor canvas: reload the project")?;
    let globals =
        Globals::deserialize(project).context("Invalid global collections: reload the project")?;
    let list_editors = scoped(actor.lists, globals.global_lists, |l| &l.name);
    let dict_editors = scoped(actor.dicts, globals.global_dicts, |d| &d.name);
    let variables = scoped(actor.variables, globals.globals, |v| &v.name);
    Ok(Some(ActorCanvas {
        id: id.to_owned(),
        name: actor.name,
        document: Document {
            strands: actor.strands,
            comments: actor.comments,
            floating: actor.floating_values,
            definitions: actor.block_defs,
            variables: variables.into_iter().map(|v| v.name).collect(),
            lists: list_editors.iter().map(|l| l.name.clone()).collect(),
            list_editors,
            dict_editors,
        },
    }))
}

fn words(ty: &str) -> String {
    let mut label = String::new();
    for (i, ch) in ty.chars().enumerate() {
        if i > 0 && ch.is_ascii_uppercase() {
            label.push(' ');
        }
        label.push(ch.to_ascii_lowercase());
    }
    label
}

fn label(text: String) -> Piece {
    Piece::Label { text }
}

pub(crate) fn slot(field: &str, key: &str, boolean: bool, index: Option<usize>) -> Piece {
    Piece::Value {
        field: field.into(),
        key: key.into(),
        index: index.map(PieceIndex::List),
        bool: boolean,
        unit: None,
        r#box: false,
        box_label: None,
        options: None,
        placeholder: None,
        key_capture: false,
        pick: None,
        pick_action: None,
        expression: None,
        monospace: false,
    }
}

fn verb_row(spec: &verbs::VerbSpec) -> Option<Row> {
    let mut row = Row {
        icon: Some(spec.icon.into()),
        ..Default::default()
    };
    let mut rest = spec.label;
    while let Some((prefix, tail)) = rest.split_once('{') {
        if !prefix.trim().is_empty() {
            row.head.push(label(prefix.trim().into()));
        }
        let (arg, suffix) = tail.split_once('}')?;
        let i = spec.args.iter().position(|a| a.name == arg)?;
        let boolean = matches!(spec.args[i].ty, verbs::ArgType::Bool);
        row.head
            .push(slot(&format!("PluginArg:{i}"), "args", boolean, Some(i)));
        rest = suffix;
    }
    if !rest.trim().is_empty() {
        row.head.push(label(rest.trim().into()));
    }
    Some(row)
}

fn verb_operator(spec: &verbs::VerbSpec, returns: verbs::Returns) -> Operator {
    use blockstitch_view::rows::Kind;
    let mut rest = spec.label;
    let mut words = Vec::new();
    while let Some((prefix, tail)) = rest.split_once('{') {
        words.push(prefix.trim().to_owned());
        rest = tail
            .split_once('}')
            .expect("Missing closing brace in verb label")
            .1;
    }
    words.push(rest.trim().into());
    Operator {
        prefix: words.remove(0),
        suffix: words.pop().unwrap_or_default(),
        infix: words,
        result: match returns {
            verbs::Returns::Bool => Kind::Bool,
            verbs::Returns::Number => Kind::Number,
            verbs::Returns::Text => Kind::Text,
            verbs::Returns::Any => Kind::Any,
        },
        enum_arg: None,
        pick_arg: None,
        pick_op: None,
    }
}

// Qt exposes these blocks even though the shell vocabulary omits them.
fn effect_rows(registry: &mut Registry) {
    let label = |text: &str| label(text.into());
    let input = |field, key| slot(field, key, false, None);
    let dropdown = |key: &str, values: &[&str]| Piece::Dropdown {
        key: key.into(),
        index: None,
        placeholder: None,
        options: Options::List(
            values
                .iter()
                .map(|&value| Choice {
                    value: value.into(),
                    label: match value {
                        "DlssMode" => "DLSS mode".into(),
                        "VrEdges" => "VR edges".into(),
                        "VrMode" => "VR graphics mode".into(),
                        "VrRefreshHz" => "VR refresh rate (Hz)".into(),
                        _ => words(value),
                    },
                })
                .collect(),
        ),
    };
    let mut register = |ty: &str, icon: &str, head| {
        registry.rows.insert(
            ty.into(),
            Row {
                icon: Some(icon.into()),
                shape: ty.starts_with("When").then_some(Shape::Header),
                head,
                ..Default::default()
            },
        );
    };
    register(
        "WhenQualityDrops",
        "gauge",
        vec![label("WHEN QUALITY DROPS")],
    );
    register(
        "WhenParticles",
        "sparkles",
        vec![
            label("WHEN MY PARTICLES"),
            dropdown("event", &["Spawn", "Die", "Collide"]),
        ],
    );
    register(
        "WhenGrabbed",
        "hand",
        vec![
            label("WHEN I'M"),
            dropdown("phase", &["Grabbed", "Released", "InReach", "OutOfReach"]),
            label("IN VR"),
        ],
    );
    register(
        "SetRenderSetting",
        "gauge",
        vec![
            label("set"),
            dropdown(
                "setting",
                &[
                    "Quality",
                    "ResolutionScale",
                    "Upscaler",
                    "DlssMode",
                    "VrEdges",
                    "VrMode",
                    "VrRefreshHz",
                ],
            ),
            label("to"),
            input("RenderSettingValue", "value"),
        ],
    );
    register(
        "BurstParticles",
        "sparkles",
        vec![
            label("burst"),
            input("ParticleCount", "count"),
            label("particles"),
        ],
    );
    register(
        "SetEmitterDial",
        "sliders-horizontal",
        vec![
            label("set emitter"),
            dropdown(
                "dial",
                &[
                    "Rate",
                    "Lifetime",
                    "Speed",
                    "Spread",
                    "Gravity",
                    "SizeStart",
                    "SizeEnd",
                    "Max",
                ],
            ),
            label("to"),
            input("EmitterValue", "value"),
        ],
    );
    register(
        "SetTrailEnabled",
        "wind",
        vec![
            label("trail enabled"),
            dropdown("enabled", &["true", "false"]),
        ],
    );
    register(
        "SetEmitterPlaying",
        "play",
        vec![
            label("particles playing"),
            dropdown("playing", &["true", "false"]),
        ],
    );
    register(
        "Fracture",
        "hammer",
        vec![label("fracture"), input("FractureTarget", "target")],
    );
    for (ty, icon, title, amount) in [
        ("Splash", "droplets", "splash at", "strength"),
        ("PuffSmoke", "cloud", "puff smoke at", "density"),
    ] {
        register(
            ty,
            icon,
            vec![
                label(title),
                label("x"),
                input("FxX", "x"),
                label("y"),
                input("FxY", "y"),
                label("z"),
                input("FxZ", "z"),
                label("radius"),
                input("FxRadius", "radius"),
                label(amount),
                input("FxStrength", "strength"),
            ],
        );
    }
}

/// Register once per host. Blockstitch resolves custom calls from Document.definitions.
pub fn registry() -> Rc<Registry> {
    let mut registry = Registry::default();
    blockloom_core::value::register_blockloom_operators();
    for descriptor in blockloom_core::value::host_operator_descriptors() {
        registry.operators.insert(
            descriptor.op,
            crate::palette::reporter(&descriptor.kind).unwrap_or_else(|| Operator {
                prefix: words(&descriptor.kind),
                infix: Vec::new(),
                suffix: String::new(),
                result: blockstitch_view::rows::Kind::Any,
                enum_arg: None,
                pick_arg: None,
                pick_op: None,
            }),
        );
    }
    effect_rows(&mut registry);
    for (event, verb) in [("WhenPlayerJoins", "JOINS"), ("WhenPlayerLeaves", "LEAVES")] {
        registry.rows.insert(
            event.into(),
            Row {
                shape: Some(Shape::Header),
                head: vec![
                    label("WHEN PLAYER".into()),
                    Piece::Text {
                        key: "player".into(),
                        index: None,
                        placeholder: Some("any".into()),
                        min_width: Some(36.0),
                        max_width: None,
                    },
                    label(verb.into()),
                ],
                ..Row::default()
            },
        );
    }
    for spec in BLOCKS {
        let ty = spec.r#type;
        if registry.row(ty).is_some()
            || matches!(
                ty,
                "BlockHeader" | "CallBlock" | "BranchCallBlock" | "RunBranch"
            )
        {
            continue;
        }
        let mut title = words(ty);
        let shape = if spec.header {
            title.make_ascii_uppercase();
            Some(Shape::Header)
        } else if matches!(ty, "StopAll" | "EscapeLoop" | "ContinueLoop") {
            Some(Shape::Cap)
        } else {
            None
        };
        let mut head = vec![label(title)];
        for dropdown in spec.dropdowns {
            head.push(Piece::Dropdown {
                key: dropdown.field.into(),
                index: None,
                options: Options::List(
                    dropdown
                        .options
                        .iter()
                        .map(|&option| Choice {
                            value: option.into(),
                            label: option.into(),
                        })
                        .collect(),
                ),
                placeholder: None,
            });
        }
        for &key in spec.strings {
            if key == "name"
                && let Some(source) = crate::palette::name_source(ty)
            {
                head.push(Piece::Dropdown {
                    key: key.into(),
                    index: None,
                    options: Options::Named(source.into()),
                    placeholder: None,
                });
                continue;
            }
            head.push(Piece::Text {
                key: key.into(),
                index: None,
                placeholder: Some(key.into()),
                min_width: None,
                max_width: None,
            });
        }
        for &key in spec.bools {
            head.push(label(key.into()));
            head.push(Piece::Dropdown {
                key: key.into(),
                index: None,
                options: Options::List(
                    ["true", "false"]
                        .map(|value| Choice {
                            value: value.into(),
                            label: value.into(),
                        })
                        .into(),
                ),
                placeholder: None,
            });
        }
        for value in spec.slots {
            if value.id.ends_with(":n") {
                continue;
            }
            head.push(label(value.field.replace('_', " ")));
            head.push(slot(value.id, value.field, value.value == "Bool", None));
        }
        registry.rows.insert(
            ty.into(),
            Row {
                shape,
                head,
                mouths: spec.bodies.iter().map(|b| b.field.into()).collect(),
                ..Row::default()
            },
        );
    }
    for spec in verbs::VERBS {
        let name = crate::palette::verb_name(spec);
        match spec.shape {
            verbs::Shape::Statement => {
                if let Some(row) = verb_row(spec) {
                    registry.rows.insert(name, row);
                }
            }
            verbs::Shape::Reporter { returns, .. } => {
                let layout = verb_operator(spec, returns);
                registry
                    .tagged_operators
                    .entry(verbs::OPERATOR.into())
                    .or_default()
                    .insert(spec.name.into(), layout.clone());
                registry.operators.insert(name, layout);
            }
        }
    }
    registry.resolver = Some(Resolver(Rc::new(|ty, ins| {
        if !matches!(ty, "Verb" | "PluginBlock") {
            return None;
        }
        let mut row = Row::default();
        let name = ins[if ty == "Verb" { "verb" } else { "block" }].as_str()?;
        if ty == "Verb"
            && let Some(spec) = verbs::find(name)
        {
            return verb_row(spec);
        }
        row.head.push(label(name.replace('_', " ")));
        for i in 0..ins["args"].as_array()?.len() {
            row.head
                .push(slot(&format!("PluginArg:{i}"), "args", false, Some(i)));
        }
        Some(row)
    })));
    Rc::new(registry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_app::{AppHandle, Backend};
    use blockstitch_view::layout::{Context as Layout, Kind, Node};
    use blockstitch_view::measure::TextMeasure;
    use serde_json::json;

    #[test]
    fn local_collections_shadow_shared_cards() {
        let list = |name: &str, visible| ListData {
            name: name.into(),
            editor_visible: visible,
            ..Default::default()
        };
        let visible = scoped(
            vec![list("items", true)],
            vec![list("items", false), list("scores", true)],
            |l| &l.name,
        );
        assert_eq!(visible, [list("items", true), list("scores", true)]);
    }

    struct Metrics;

    impl TextMeasure for Metrics {
        fn text(&self, text: &str, size: f64, weight: u16) -> (f64, f64) {
            (self.advance(text, size, weight), size)
        }
        fn advance(&self, text: &str, size: f64, _: u16) -> f64 {
            text.chars().count() as f64 * size * 0.5
        }
        fn input(&self, text: &str, size: f64, weight: u16) -> f64 {
            self.advance(text, size, weight)
        }
        fn edit(&self, text: &str, size: f64, weight: u16) -> (f64, f64) {
            (self.advance(text, size, weight), 1.0)
        }
        fn line_height(&self, size: f64, _: u16) -> f64 {
            size
        }
    }

    fn has_block(node: &Node, expected: &str) -> bool {
        matches!(&node.kind, Kind::Block { ty, .. } if ty == expected)
            || node.children.iter().any(|child| has_block(child, expected))
    }

    #[test]
    fn backend_selection_renders_nested_blocks_and_custom_definitions() {
        // Backend reads its data directory from the process environment.
        // Give this test its own process so parallel tests keep their libraries.
        const CHILD: &str = "BLOCKLOOM_ACTOR_TEST_DIR";
        let Some(data) = std::env::var_os(CHILD) else {
            let dir = std::env::temp_dir().join(format!(
                "blockloom-actor-{}",
                blockstitch_core::graph::new_id()
            ));
            std::fs::create_dir(&dir).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg(std::thread::current().name().unwrap())
                .env(CHILD, &dir)
                .env("BLOCKLOOM_DATA_DIR", &dir)
                .status()
                .unwrap();
            let ran = dir.join("projects").is_dir();
            std::fs::remove_dir_all(dir).unwrap();
            assert!(status.success() && ran);
            return;
        };
        let backend = Backend::start(AppHandle::new(|_| {}));
        let run = |command, args| backend.dispatch(command, args).unwrap();
        let selected = || selected_actor(&run("get_state", json!({}))).unwrap();
        assert!(selected().is_none());
        let projects = std::path::PathBuf::from(data).join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        run(
            "create_project",
            json!({"name":"Canvas","location":projects}),
        );
        let first = selected().unwrap().id;
        let id = run("add_actor", json!({"name":"Ball","shape":"Circle"}));
        run("select_actor", json!({"actorId":id}));
        run("create_variable", json!({"name":"score"}));
        let stack = run(
            "add_strand",
            json!({"x":12,"y":22,"instruction":{
                "type":"Repeat","count":{"kind":"Number","value":3},
                "body":[{"type":"Move","steps":{"kind":"Number","value":10}}]
            }}),
        );
        let definition = run(
            "create_block",
            json!({
                "pieces":[{"kind":"Label","id":"label","text":"double"}],
                "shape":"ReturnsValue","color":"#4C97FF"
            }),
        );
        let actor = selected().unwrap();
        assert_eq!(id, actor.id);
        assert_eq!(actor.name, "Ball");
        let doc = actor.document;
        assert_eq!(doc.variables, ["score"]);
        assert_eq!(doc.definitions[0]["id"], definition);
        let registry = registry();
        assert!(registry.is_header("WhenStarted"));
        assert_eq!(registry.operator("MouseX").unwrap().prefix, "mouse x");
        assert!(
            matches!(registry.row("Move").unwrap().head.last(), Some(Piece::Value {field, key, ..}) if field == "MoveSteps" && key == "steps")
        );
        let layout = Layout {
            registry: &registry,
            measure: &Metrics,
            variables: &doc.variables,
            lists: &doc.lists,
            dicts: &[],
            definitions: &doc.definitions,
            origin: Default::default(),
            look: None,
            trail: Default::default(),
        };
        let nodes: Vec<_> = doc
            .strands
            .iter()
            .map(|strand| {
                layout
                    .strand(
                        strand["id"].as_str().unwrap(),
                        strand["x"].as_f64().unwrap(),
                        strand["y"].as_f64().unwrap(),
                        strand["instructions"].as_array().unwrap(),
                    )
                    .unwrap()
            })
            .collect();
        assert!(
            nodes
                .iter()
                .any(|n| has_block(n, "Repeat") && has_block(n, "Move"))
        );
        assert!(nodes.iter().any(|n| has_block(n, "BlockHeader")));
        let mut clipboard = None;
        let mut send = |name, args| crate::backend::dispatch(&backend, &mut clipboard, name, args);
        let copy = json!({"strandId":stack,"path":[{"index":0}],"count":1});
        send("copy_instructions", copy).unwrap();
        run("select_actor", json!({"actorId":first}));
        send("paste_fragment", json!({"x":101,"y":202})).unwrap();
        let pasted = selected()
            .unwrap()
            .document
            .strands
            .into_iter()
            .find(|s| s["x"] == 101 && s["y"] == 202)
            .unwrap();
        assert_ne!(pasted["id"], stack);
        assert_eq!(pasted["instructions"][0]["body"][0]["type"], "Move");
        let cut = blockstitch_gpui::canvas::CanvasEvent::Menu(
            blockstitch_view::menus::Sent::BlockMenuAction {
                action: "cut".into(),
                strand: pasted["id"].as_str().unwrap().into(),
                path: vec![blockstitch_view::snap::Step {
                    index: 0,
                    slot: None,
                }],
                instruction: pasted["instructions"][0].clone(),
            },
        );
        let (cmd, args) = crate::edits::command(&cut, &selected().unwrap().document).unwrap();
        send(cmd, args).unwrap();
        assert!(
            selected()
                .unwrap()
                .document
                .strands
                .iter()
                .all(|s| s["id"] != pasted["id"])
        );
        send("paste_fragment", json!({"x":44,"y":55})).unwrap();
        assert!(selected().unwrap().document.definitions.is_empty());
    }
}
