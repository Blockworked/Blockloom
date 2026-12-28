#[cfg(not(target_arch = "wasm32"))]
mod assets;
#[cfg(not(target_arch = "wasm32"))]
mod plugins;
#[cfg(not(target_arch = "wasm32"))]
pub use plugins::Plugins;

mod goals;
pub(crate) mod guide;
mod inputs;
use blockloom_core::{verbs, vocabulary::BLOCKS};
use blockstitch_gpui::canvas::Document;
use blockstitch_view::{
    palette::{Config, SectionSpec},
    rows::{Kind, Operator, Registry, Row},
};
pub(crate) use inputs::Inputs;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::LazyLock};

#[derive(serde::Deserialize)]
struct Catalog {
    rows: HashMap<String, Row>,
    #[serde(rename = "flatRows")]
    flat: HashMap<String, Row>,
    reporters: HashMap<String, Operator>,
    #[serde(flatten)]
    palette: Config,
}

pub(crate) fn layer_names(project: &Value) -> Vec<String> {
    project["physics"]["layers"]["names"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .map(|n| n.as_str().unwrap_or_default().trim().to_owned())
        .collect()
}

pub(crate) fn layer_label(names: &[String], layer: u8) -> String {
    match names
        .get(usize::from(layer - 1))
        .filter(|name| !name.is_empty())
    {
        Some(name) => format!("{layer} {name}"),
        None => format!("Layer {layer}"),
    }
}

pub(crate) fn register(registry: &mut Registry, inputs: &Inputs) {
    registry.register_rows(CATALOG.rows.clone());
    registry.quick_add = true;
    registry.suggestions = Some(inputs.provider());
    registry.arguments = Some(inputs.arguments());
    registry.key_menus = ["WhenKeyPressed", "KeyDown", "PlayerKeyDown"]
        .map(String::from)
        .into();
    guide::register(registry, &CATALOG.palette.sections);
    goals::register(registry);
}

// The action describes the visible button. A search preset or an edited
// draft may already show the mixer even if the catalog default hides it.
pub(crate) fn mix_request(action: &str) -> Option<(&str, bool)> {
    let (kind, state) = action.strip_prefix("mix-")?.split_once('-')?;
    if !matches!(kind, "PlaySound" | "PlaySoundAt") {
        return None;
    }
    match state {
        "show" => Some((kind, true)),
        "hide" => Some((kind, false)),
        _ => None,
    }
}

// The palette and placed blocks resolve the same context-sensitive pieces.
pub(crate) fn resolve(ty: &str, ins: &Value, inputs: &Inputs) -> Option<Row> {
    let three_d = inputs.three_d();
    let flat = (!three_d).then(|| CATALOG.flat.get(ty)).flatten();
    if flat.is_none() && !matches!(ty, "PlaySound" | "PlaySoundAt" | "MotorAct" | "JointAct") {
        return None;
    }
    let mut row = flat.or_else(|| CATALOG.rows.get(ty))?.clone();
    match ty {
        "PlaySound" | "PlaySoundAt" => {
            use blockstitch_view::rows::Piece;
            let expanded = inputs.expanded(ins["id"].as_str()?, ins);
            let end = row
                .head
                .iter()
                .position(|p| matches!(p, Piece::Label{text} if text == "at"))
                .unwrap_or(row.head.len());
            let options = row.head.drain(2..end).collect::<Vec<_>>();
            row.head.push(Piece::Button {
                action: Some(format!(
                    "mix-{ty}-{}",
                    if expanded { "hide" } else { "show" }
                )),
                text: Some("Mix".into()),
                icon: Some(if expanded { "minus" } else { "plus" }.into()),
                image: None,
                screen: None,
            });
            if expanded {
                row.head.extend(options);
            }
        }
        "MotorAct" if !matches!(ins["action"].as_str(), None | Some("Intent" | "Push")) => {
            row.head.truncate(2)
        }
        "JointAct"
            if matches!(
                ins["action"].as_str(),
                Some("MotorOff" | "Enable" | "Disable" | "Break")
            ) =>
        {
            row.head.truncate(3)
        }
        _ if flat.is_none() => return None,
        _ => {}
    }
    Some(row)
}

pub fn reporter(name: &str) -> Option<Operator> {
    CATALOG.reporters.get(name).cloned()
}

static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!("palette.json"))
        .expect("Invalid palette: check blockloom-gpui/src/palette.json")
});

pub fn name_source(ty: &str) -> Option<&'static str> {
    CATALOG
        .palette
        .prefabs
        .get(ty)?
        .get("name")?
        .as_str()?
        .strip_prefix('@')
}

pub fn verb_name(spec: &verbs::VerbSpec) -> String {
    if spec.is_reporter() {
        format!("VerbRead:{}", spec.name)
    } else {
        format!("Verb:{}", spec.name)
    }
}

fn verb_default(arg: &verbs::VerbArg) -> Value {
    match arg.ty {
        verbs::ArgType::Bool => json!({"kind":"Bool"}),
        verbs::ArgType::Number => {
            json!({"kind":"Number","value":arg.default.parse::<f64>().expect("Invalid verb number")})
        }
        _ => json!({"kind":"Text","value":arg.default}),
    }
}

fn result_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Bool => "bool",
        Kind::Text => "text",
        Kind::Number => "number",
        Kind::Any => "any",
    }
}

// Each verb has its own palette entry and editable draft. Drops use the shared wire type.
fn add_verbs(config: &mut Config, registry: &Registry) {
    for spec in verbs::VERBS {
        // The browser host manages invites. LAN sockets are native only.
        #[cfg(target_arch = "wasm32")]
        if matches!(
            spec.name,
            "host_lan"
                | "close_lan"
                | "join_lan"
                | "lan_game_count"
                | "lan_game_name"
                | "hosting_lan"
        ) {
            continue;
        }
        let name = verb_name(spec);
        let result = if spec.is_reporter() {
            let Some(operator) = registry.operator(&name) else {
                continue;
            };
            Some(result_name(operator.result))
        } else if registry.row(&name).is_some() {
            None
        } else {
            continue;
        };
        let at = config
            .sections
            .iter()
            .position(|s| s.category == spec.category && s.title == spec.section)
            .unwrap_or_else(|| {
                let at = config
                    .sections
                    .iter()
                    .rposition(|s| s.category == spec.category)
                    .map_or(config.sections.len(), |i| i + 1);
                config.sections.insert(
                    at,
                    SectionSpec {
                        category: spec.category.into(),
                        title: spec.section.into(),
                        ..Default::default()
                    },
                );
                at
            });
        config.sections[at].items.push(name.clone());
        let args: Vec<_> = spec.args.iter().map(verb_default).collect();
        if let Some(result) = result {
            config
                .extra_operators
                .push(json!([name, result, args.len(), args]));
        } else {
            config.instruction_types.push(name.clone());
            config
                .prefabs
                .insert(name, json!({"verb":spec.name,"args":args}));
        }
    }
}

pub fn config(registry: &Registry, doc: &Document, three_d: bool) -> Config {
    let mut config = CATALOG.palette.clone();
    if three_d {
        // One metre is easy to see in the starter scene. Turn around
        // the vertical axis so a turn followed by a move changes heading.
        config.prefabs.get_mut("Move").unwrap()["steps"]["value"] = 1.into();
        config.prefabs.get_mut("ChangePosition").unwrap()["by"]["value"] = 1.into();
        for kind in ["Turn", "SetRotation", "TweenRotation"] {
            config.prefabs.get_mut(kind).unwrap()["axis"] = "Y".into();
        }
    } else {
        // The flat starter runs in pixels. Its motor and controller use
        // 240 px/s and a 16 px capsule radius.
        for (kind, field, value) in [
            ("SetGravity", "y", -981),
            ("SetController", "value", 16),
            ("SetMotor", "value", 240),
            ("NavigateTo", "speed", 160),
            ("CastBall", "radius", 16),
            ("OverlapBall", "radius", 32),
            ("FindClosest", "range", 200),
        ] {
            if let Some(fields) = config.prefabs.get_mut(kind) {
                fields[field]["value"] = json!(value);
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    for section in &mut config.sections {
        section
            .items
            .retain(|name| !matches!(name.as_str(), "SetScoreIntensity" | "MuffleUnderwater"));
    }
    #[cfg(target_arch = "wasm32")]
    if let Some(index) = config.sections.iter().position(|s| s.title == "Players") {
        let mut players = config.sections.remove(index);
        players.title = "Multiplayer".into();
        let after_input = config
            .sections
            .iter()
            .position(|s| s.category == "events" && s.title == "Input")
            .map_or(index, |i| i + 1);
        config.sections.insert(after_input, players);
    }
    for descriptor in blockloom_core::value::host_operator_descriptors() {
        let Some(op) = CATALOG.reporters.get(&descriptor.kind) else {
            continue;
        };
        let result = result_name(op.result);
        config
            .extra_operators
            .push(json!([descriptor.kind, result, descriptor.arity]));
        let mut draft = json!(descriptor.fresh_value());
        if !three_d && matches!(descriptor.kind.as_str(), "MyRotation" | "AngularVelocity") {
            let axis = op.enum_arg.as_ref().unwrap().index;
            draft["args"][axis]["value"] = json!("Z");
        }
        config
            .operator_prefabs
            .insert(descriptor.kind.clone(), draft);
    }
    config.accordion_category = "events".into();
    config.wrap_entries = true;
    config.search_presets = std::borrow::Cow::Borrowed(goals::presets(three_d));
    config.entry_actions = ["PlaySound", "PlaySoundAt"]
        .into_iter()
        .flat_map(|ty| [format!("mix-{ty}-show"), format!("mix-{ty}-hide")])
        .collect();
    for (action, keywords) in [
        (
            "makeVariable",
            "create add new variable score counter points lives health save number",
        ),
        ("makeList", "create add new list inventory items array"),
        ("makeDict", "create add new dictionary map key value pairs"),
        (
            "makeBlock",
            "create add new custom block function reusable action",
        ),
    ] {
        config.search_actions.insert(action.into(), keywords.into());
    }
    config.variables = doc.variables.clone();
    config.lists = doc.list_editors.iter().map(|item| json!(item)).collect();
    config.dicts = doc.dict_editors.iter().map(|item| json!(item)).collect();
    config.dicts_enabled = true;
    config.block_definitions = doc.definitions.clone();
    for section in &config.sections {
        for name in &section.items {
            let three_d_only = BLOCKS.iter().any(|b| b.r#type == name && b.three_d);
            if (three_d_only && !three_d)
                || (registry.row(name).is_none() && !registry.is_wrap(name))
            {
                continue;
            }
            let prefab = config
                .prefabs
                .entry(name.clone())
                .or_insert_with(|| json!({}));
            let first = match name_source(name) {
                Some("variables") => doc.variables.first(),
                Some("lists") => doc.lists.first(),
                Some("dicts") => doc.dict_editors.first().map(|d| &d.name),
                _ => {
                    config.instruction_types.push(name.clone());
                    continue;
                }
            };
            if let Some(first) = first {
                prefab["name"] = json!(first);
                config.instruction_types.push(name.clone());
            }
        }
    }
    add_verbs(&mut config, registry);
    guide::conditions(registry, &config);
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::{blocks::Instruction, wire};
    use blockstitch_gpui::canvas::CanvasEvent;
    use blockstitch_view::{palette::Palette, palette_drag::Entry, rows::Piece};

    #[test]
    fn variable_blocks_use_the_same_controls_and_icons_as_blockwork() {
        use blockstitch_view::rows::Options;
        let registry = crate::actor::registry();
        for (ty, icon, verb, relation) in [
            ("SetVariable", "equal", "set", "to"),
            ("ChangeVariable", "trending-up", "change", "by"),
        ] {
            assert_eq!(registry.icon_for(ty), icon);
            assert!(matches!(registry.row(ty).unwrap().head.as_slice(), [
                Piece::Label {text},
                Piece::Dropdown {key, options: Options::Named(source),..},
                Piece::Label {text:to},
                Piece::Value {field, key:value,..}
            ] if text == verb && key == "name" && source == "variables"
                && to == relation && field == &format!("{ty}Value") && value == "value"));
        }
    }

    #[test]
    fn palette_entries_decode_as_blockloom_instructions() {
        let registry = crate::actor::registry();
        let doc = Document::default();
        let flat = config(&registry, &doc, false);
        let mut populated = doc.clone();
        populated.variables.push("score".into());
        populated.lists.push("inventory".into());
        populated
            .dict_editors
            .push(serde_json::from_value(json!({"name":"prices"})).unwrap());
        let full = config(&registry, &populated, true);
        assert_eq!(full.prefabs["SetVariable"]["name"], "score");
        assert_eq!(full.prefabs["AddToList"]["name"], "inventory");
        assert_eq!(full.prefabs["SetDictValue"]["name"], "prices");
        assert_eq!(
            full.operator_prefabs["KeyDown"]["args"][0]["value"],
            "space"
        );
        assert_eq!(registry.operator("KeyDown").unwrap().result, Kind::Bool);
        assert_eq!(
            flat.operator_prefabs["AngularVelocity"]["args"][1]["value"],
            "Z"
        );
        assert_eq!(flat.operator_prefabs["MyRotation"]["args"][0]["value"], "Z");
        assert_eq!(full.operator_prefabs["MyRotation"]["args"][0]["value"], "X");
        assert_eq!(
            full.extra_operators.len(),
            CATALOG.reporters.len() + verbs::VERBS.iter().filter(|s| s.is_reporter()).count()
        );
        for spec in BLOCKS.iter().filter(|b| b.three_d) {
            assert!(!flat.instruction_types.iter().any(|n| n == spec.r#type));
        }
        assert!(flat.instruction_types.len() > 100);
        assert!(full.instruction_types.len() > flat.instruction_types.len());
        for kind in ["Turn", "SetRotation", "TweenRotation"] {
            assert!(flat.instruction_types.iter().any(|key| key == kind));
            assert_eq!(flat.prefabs[kind]["axis"], "Z", "{kind}");
            assert_eq!(full.prefabs[kind]["axis"], "Y", "{kind}");
            let row = registry.resolve(kind, &flat.prefabs[kind]).unwrap();
            assert!(
                !row.head
                    .iter()
                    .any(|piece| matches!(piece, Piece::Dropdown{key,..} if key=="axis"))
            );
        }
        assert_eq!(flat.prefabs["Move"]["steps"]["value"], 10);
        assert_eq!(full.prefabs["Move"]["steps"]["value"], 1);
        assert_eq!(flat.prefabs["SetGravity"]["y"]["value"], -981);
        assert_eq!(full.prefabs["SetGravity"]["y"]["value"], -9.81);
        for ty in [
            "SetController",
            "SetMotor",
            "NavigateTo",
            "CastBall",
            "OverlapBall",
            "FindClosest",
        ] {
            for (key, value) in flat.prefabs[ty].as_object().unwrap() {
                assert!(full.prefabs[ty].get(key).is_some(), "{ty}.{key}");
                if value.is_object() {
                    assert_eq!(value["kind"], "Number", "{ty}.{key}");
                }
            }
        }
        assert!(
            !flat
                .instruction_types
                .iter()
                .any(|name| name == "SetVariable")
        );
        let palette = Palette {
            config: &full,
            registry: &registry,
        };
        for name in &full.instruction_types {
            let entry = Entry::of(&json!({"instruction":palette.prefab(name)}), "fresh").unwrap();
            let event = CanvasEvent::Palette(entry.add_at(0., 0., &populated.variables));
            let (_, args) = crate::edits::command(&event, &populated).unwrap();
            wire::from_wire::<Instruction>(args["instruction"].clone())
                .unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }

    #[test]
    fn the_shared_palette_keeps_vr_events_and_headset_controls() {
        use blockstitch_view::rows::Options;
        let registry = crate::actor::registry();
        let doc = Document::default();
        let full = config(&registry, &doc, true);
        assert!(registry.is_header("WhenGrabbed"));
        assert_eq!(full.prefabs["WhenGrabbed"]["phase"], "Grabbed");
        assert!(
            full.instruction_types
                .iter()
                .any(|name| name == "WhenGrabbed")
        );
        assert!(registry.help.contains_key("WhenGrabbed"));
        for setting in ["VrEdges", "VrMode", "VrRefreshHz"] {
            assert!(
                registry.row("SetRenderSetting").unwrap().head.iter().any(
                    |p| matches!(p, Piece::Dropdown { key, options: Options::List(items), .. }
                    if key == "setting" && items.iter().any(|item| item.value == setting))
                ),
                "{setting}"
            );
        }
    }

    #[test]
    fn data_actions_and_effect_controls_are_reachable() {
        use blockstitch_view::rows::{Options, Piece};
        let registry = crate::actor::registry();
        let config = config(&registry, &Document::default(), false);
        let palette = Palette {
            config: &config,
            registry: &registry,
        };
        let sections = palette.resolved_sections();
        for action in ["makeVariable", "makeList", "makeDict"] {
            assert!(sections.iter().any(|s| s.action == action));
        }
        for (ty, source) in [
            ("SaveVariable", "variables"),
            ("LoadJsonIntoList", "lists"),
            ("SetDictValue", "dicts"),
        ] {
            assert!(registry.row(ty).unwrap().head.iter().any(
                |p| matches!(p,Piece::Dropdown{options:Options::Named(names),..} if names == source)
            ));
        }
        for ty in [
            "WhenQualityDrops",
            "WhenParticles",
            "SetRenderSetting",
            "BurstParticles",
            "SetEmitterDial",
            "SetTrailEnabled",
            "SetEmitterPlaying",
            "Fracture",
            "Splash",
            "PuffSmoke",
        ] {
            assert!(config.instruction_types.iter().any(|n| n == ty), "{ty}");
            assert_eq!(registry.is_header(ty), ty.starts_with("When"));
            let mut ins = wire::from_wire::<Instruction>(palette.prefab(ty)).unwrap();
            for piece in &registry.row(ty).unwrap().head {
                if let Piece::Value { field, .. } = piece {
                    assert!(
                        blockloom_core::fields::value_slot_mut(
                            &mut ins.kind,
                            field.parse().unwrap()
                        )
                        .is_some(),
                        "{ty} {field}"
                    );
                }
            }
        }
    }

    #[test]
    fn verb_drops_keep_edited_slots_and_use_the_runtime_wire_types() {
        let registry = crate::actor::registry();
        let doc = Document::default();
        let config = config(&registry, &doc, false);
        let palette = Palette {
            config: &config,
            registry: &registry,
        };
        let sections = palette.resolved_sections();
        for spec in verbs::VERBS {
            let name = verb_name(spec);
            let section = sections
                .iter()
                .find(|s| s.title == spec.section && s.category == spec.category)
                .unwrap();
            let item = section.items.iter().find(|i| i.name == name).unwrap();
            if spec.is_reporter() {
                let mut value = palette.operator_value(item.spec.as_ref().unwrap());
                if spec.name == "screen_open" {
                    assert_eq!(registry.operator(&name).unwrap().result, Kind::Bool);
                    value["args"][0]["value"] = "inventory".into();
                }
                let entry = Entry::Value {
                    value: value.clone(),
                    origin: None,
                };
                let event = CanvasEvent::Palette(entry.add_at(4., 5., &[]));
                let (cmd, args) = crate::edits::command(&event, &doc).unwrap();
                assert_eq!(cmd, "create_floating_value");
                let real = &args["value"];
                assert_eq!(real["op"], "Verb");
                assert_eq!(real["args"][0]["value"], spec.name);
                let stored = &registry.tagged_operators[verbs::OPERATOR][spec.name];
                let draft = registry.operator(&name).unwrap();
                assert_eq!(stored.result, draft.result);
                assert_eq!(stored.prefix, draft.prefix);
                assert_eq!(stored.infix, draft.infix);
                assert_eq!(stored.suffix, draft.suffix);
                assert_eq!(
                    &real["args"].as_array().unwrap()[1..],
                    value["args"].as_array().unwrap()
                );
                serde_json::from_value::<blockloom_core::value::Value>(real.clone()).unwrap();
            } else {
                let row = registry.row(&name).unwrap();
                let ins = palette.prefab(&name);
                assert_eq!(ins["verb"], spec.name);
                assert_eq!(ins["args"].as_array().unwrap().len(), spec.args.len());
                assert_eq!(row.head, registry.resolve("Verb", &ins).unwrap().head);
            }
        }
    }
}

#[cfg(test)]
mod audit {
    use super::*;
    use blockloom_core::{blocks::Instruction, fields::value_slot_mut, wire};
    use blockstitch_view::{
        palette::Palette,
        rows::{Input, Options, Piece},
    };
    use std::collections::HashSet;

    fn populated() -> Document {
        let mut doc = Document::default();
        doc.variables.push("score".into());
        doc.lists.push("items".into());
        doc.list_editors
            .push(serde_json::from_value(json!({"name":"items"})).unwrap());
        doc.dict_editors
            .push(serde_json::from_value(json!({"name":"cost"})).unwrap());
        doc
    }

    #[test]
    fn every_condition_choice_works_inside_an_if_and_follows_the_project() {
        let registry = crate::actor::registry();
        for (doc, three_d) in [(populated(), true), (Document::default(), false)] {
            let config = config(&registry, &doc, three_d);
            let palette = Palette {
                registry: &registry,
                config: &config,
            };
            let choices = registry.conditions.entries();
            let available = palette
                .resolved_sections()
                .into_iter()
                .flat_map(|s| s.items)
                .filter_map(|i| i.spec)
                .filter(|(name, result, _)| {
                    result == "bool"
                        && (three_d || !name.starts_with("List") && !name.starts_with("Dict"))
                })
                .count();
            assert_eq!(choices.len(), available);
            assert_eq!(choices[0].1["op"], "KeyDown");
            assert!(
                choices.iter().any(|(_, value)| value["op"] == "Verb"
                    && value["args"][0]["value"] == "screen_open")
            );
            assert_eq!(
                choices
                    .iter()
                    .any(|(_, value)| value["op"] == "ListContains"),
                three_d
            );
            let mut labels = std::collections::HashSet::new();
            for (label, value) in choices.iter() {
                assert!(labels.insert(label), "Duplicate {label}");
                assert!(!label.contains(':'), "Missing condition label {label}");
                let mut ins = palette.prefab("If");
                assert!(ins["condition"]["kind"] == "Bool");
                ins["condition"] = value.clone();
                ins["condition"]["saved"] = json!({"kind":"Bool"});
                let ins =
                    wire::from_wire::<Instruction>(ins).unwrap_or_else(|e| panic!("{label}: {e}"));
                let saved = wire::to_wire(&ins).unwrap();
                assert_eq!(saved["condition"]["op"], value["op"], "{label}");
            }
        }
    }

    #[test]
    fn every_catalog_field_has_a_real_destination() {
        let mut errors = vec![];
        for three in [true, false] {
            let inputs = Inputs::default();
            inputs.sync(
                &json!({"world":{"mode":if three {"ThreeD"} else {"TwoD"}}}),
                "",
            );
            let registry = crate::actor::registry_for(inputs);
            let config = config(&registry, &populated(), three);
            let palette = Palette {
                registry: &registry,
                config: &config,
            };
            let sections = palette.resolved_sections();
            let items: HashSet<_> = sections
                .iter()
                .flat_map(|s| s.items.iter().map(|i| i.name.as_str()))
                .collect();
            if !three {
                for b in BLOCKS.iter().filter(|b| b.three_d) {
                    if items.contains(b.r#type) {
                        errors.push(format!("{} is 3D-only", b.r#type));
                    }
                }
            }
            for item in CATALOG
                .palette
                .sections
                .iter()
                .flat_map(|s| &s.items)
                .filter(|k| !k.starts_with('@'))
            {
                assert!(registry.help.contains_key(item), "{item}");
                if three && !items.contains(item.as_str()) {
                    errors.push(format!("{item} is missing"));
                }
            }
            for ty in &config.instruction_types {
                let raw = palette.prefab(ty);
                let mut saved = raw.clone();
                if ty.starts_with("Verb:") {
                    saved["type"] = "Verb".into();
                }
                let mut ins =
                    wire::from_wire::<Instruction>(saved).unwrap_or_else(|e| panic!("{ty}: {e}"));
                if registry.row(ty).is_none() {
                    assert!(registry.is_wrap(ty), "{ty}");
                    let field = match ty.as_str() {
                        "If" | "IfElse" | "While" => "Condition",
                        "Repeat" => "RepeatCount",
                        "Forever" => continue,
                        _ => panic!("Unknown built-in {ty}"),
                    };
                    assert!(
                        value_slot_mut(&mut ins.kind, field.parse().unwrap()).is_some(),
                        "{ty}"
                    );
                    continue;
                }
                let row = if ty.starts_with("PlaySound") {
                    registry.row(ty).unwrap().clone()
                } else {
                    registry
                        .resolve(ty, &raw)
                        .unwrap_or_else(|| registry.row(ty).unwrap().clone())
                };
                for piece in &row.head {
                    match piece {
                        Piece::Value {
                            field, key, index, ..
                        } => {
                            let Ok(id) = field.parse() else {
                                errors.push(format!("{ty} unknown {field}"));
                                continue;
                            };
                            if value_slot_mut(&mut ins.kind, id).is_none() {
                                errors.push(format!("{ty} cannot edit {field}"));
                            }
                            if raw.get(key).is_none()
                                || index.as_ref().is_some_and(|i| i.get(&raw[key]).is_none())
                            {
                                errors.push(format!("{ty} missing {key}"));
                            }
                        }
                        Piece::Dropdown { key, options, .. } => {
                            if raw.get(key).is_none() {
                                errors.push(format!("{ty} missing dropdown {key}"));
                            }
                            if let Options::List(choices) = options {
                                for c in choices {
                                    let mut edited = raw.clone();
                                    edited[key] = json!(c.value);
                                    let args = crate::edits::instruction_args(&edited);
                                    if let Err(e) = wire::from_wire::<Instruction>(args) {
                                        errors.push(format!("{ty} {key} {}: {e}", c.value));
                                    }
                                }
                            }
                        }
                        Piece::Text { key, .. } if !raw[key].is_string() => {
                            errors.push(format!("{ty} missing text {key}"))
                        }
                        _ => {}
                    }
                }
            }
        }
        assert!(errors.is_empty(), "{}", errors.join("\n"));
    }

    #[test]
    fn all_reporter_inputs_match_the_engine_defaults() {
        let registry = crate::actor::registry();
        let config = config(&registry, &populated(), true);
        let mut errors = vec![];
        for spec in blockloom_core::value::host_operator_descriptors() {
            let name = &spec.kind;
            // Plugin and verb selectors have a separate prefab per schema.
            if matches!(name.as_str(), "PluginRead" | "Verb") {
                continue;
            }
            let Some(op) = registry.operator(name) else {
                errors.push(format!("Missing {name}"));
                continue;
            };
            let Some(value) = config.operator_prefabs.get(name) else {
                errors.push(format!("Missing draft for {name}"));
                continue;
            };
            let args = value["args"].as_array().expect("Reporter inputs");
            if args.len() != spec.arity as usize {
                errors.push(format!(
                    "{name} has {} inputs, expected {}",
                    args.len(),
                    spec.arity
                ));
            }
            if op.infix.len() > 1 && op.infix.len() + 1 != args.len() {
                errors.push(format!(
                    "{name} has {} labels between {} inputs",
                    op.infix.len(),
                    args.len()
                ));
            }
            if let Some(en) = &op.enum_arg {
                let arg = &args[en.index];
                if arg["kind"] != "Text" || !en.options.iter().any(|c| arg["value"] == c.value) {
                    errors.push(format!(
                        "{name} choice {} does not include {}",
                        en.index, arg
                    ));
                }
            }
        }
        assert!(errors.is_empty(), "{}", errors.join("\n"));
    }

    #[test]
    fn search_by_goal_and_project_names_follow_selection() {
        let inputs = Inputs::default();
        let registry = crate::actor::registry_for(inputs.clone());
        let config = config(&registry, &populated(), false);
        let palette = Palette {
            registry: &registry,
            config: &config,
        };
        for (query, want) in [
            ("jump", "MotorAct"),
            ("delay", "Wait"),
            ("teleport", "GoTo"),
            ("green flag", "WhenStarted"),
            ("keyboard", "KeyDown"),
            ("score", "ChangeVariable"),
        ] {
            let search = palette.search(query);
            assert!(
                palette
                    .resolved_sections()
                    .iter()
                    .flat_map(|s| &s.items)
                    .any(|item| item.name == want && search.item_matches(item)),
                "{query}: {want}"
            );
        }
        for (query, want) in [
            ("jump", "MotorAct"),
            ("walk", "Move"),
            ("hello", "Say"),
            ("when run", "WhenStarted"),
            ("if then", "If"),
            ("delay", "Wait"),
            ("push", "ApplyImpulse"),
            ("change colour", "SetColor"),
            ("change scene", "SwitchScene"),
            ("move right", "ChangePosition"),
            ("dice", "Random"),
            ("controller button", "GamepadButtonDown"),
            ("play audio", "PlaySound"),
        ] {
            let results = palette.results(&palette.search(query));
            let first = results
                .iter()
                .flat_map(|section| &section.items)
                .next()
                .unwrap();
            assert_eq!(first.name, want, "{query}");
        }
        assert_eq!(palette.prefab("MotorAct")["action"], "Jump");
        let blank = super::config(&registry, &Document::default(), false);
        let fresh = Palette {
            registry: &registry,
            config: &blank,
        };
        assert_eq!(
            fresh.matching_actions(&fresh.search("score"))[0].0,
            "makeVariable"
        );
        assert_eq!(
            fresh.results(&fresh.search("move"))[0].items[0].name,
            "Move"
        );
        let mut project = json!({"actors":[{"id":"p","name":"Hero","components":[{"component":"Custom","name":"Health","fields":[{"name":"max"}]}],"strands":[{"instructions":[{"type":"Broadcast","name":"win"}]}]}],"scenes":[{"name":"Forest"}],"world":{"interface":{"nodes":[{"name":"menu","children":[{"name":"exit"}]}]}}});
        let f = &registry.suggestions.as_ref().unwrap().0;
        assert!(inputs.sync(&project, "p"));
        assert!(!inputs.sync(&project, "p"));
        assert_eq!(
            f(&json!({"type":"WhenMessage"}), Input::Text("name"))[0].value,
            "win"
        );
        assert_eq!(
            f(
                &json!({"type":"SetComponentField","component":"Health"}),
                Input::Text("field")
            )[0]
            .value,
            "max"
        );
        assert_eq!(f(&json!({}), Input::Slot("SceneName"))[0].value, "Forest");
        assert_eq!(
            f(&json!({"op":"UiShown"}), Input::Argument(0))[0].value,
            "exit"
        );
        project["actors"][0]["name"] = "New name".into();
        assert!(inputs.sync(&project, "p"));
        assert_eq!(
            f(&json!({"op":"ActorPosition"}), Input::Argument(0))[0].value,
            "New name"
        );
    }
}
