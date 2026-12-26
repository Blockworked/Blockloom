#[cfg(not(target_arch = "wasm32"))]
mod plugins;
#[cfg(not(target_arch = "wasm32"))]
pub use plugins::Plugins;

use blockloom_core::{verbs, vocabulary::BLOCKS};
use blockstitch_gpui::canvas::Document;
use blockstitch_view::{
    palette::{Config, SectionSpec},
    rows::{Kind, Operator, Registry},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::LazyLock};

#[derive(serde::Deserialize)]
struct Catalog {
    reporters: HashMap<String, Operator>,
    #[serde(flatten)]
    palette: Config,
}

pub fn reporter(name: &str) -> Option<Operator> {
    CATALOG.reporters.get(name).cloned()
}

static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!("palette.json"))
        .expect("Invalid palette: run node export-palette.mjs")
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
        config
            .operator_prefabs
            .insert(descriptor.kind.clone(), json!(descriptor.fresh_value()));
    }
    config.accordion_category = "motion".into();
    config.variables = doc.variables.clone();
    config.lists = doc.list_editors.iter().map(|item| json!(item)).collect();
    config.dicts = doc.dict_editors.iter().map(|item| json!(item)).collect();
    config.dicts_enabled = true;
    config.block_definitions = doc.definitions.clone();
    for section in &config.sections {
        for name in &section.items {
            let three_d_only = BLOCKS.iter().any(|b| b.r#type == name && b.three_d);
            if (three_d_only && !three_d) || registry.row(name).is_none() {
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
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::{blocks::Instruction, wire};
    use blockstitch_gpui::canvas::CanvasEvent;
    use blockstitch_view::{palette::Palette, palette_drag::Entry};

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
            full.extra_operators.len(),
            CATALOG.reporters.len() + verbs::VERBS.iter().filter(|s| s.is_reporter()).count()
        );
        for spec in BLOCKS.iter().filter(|b| b.three_d) {
            assert!(!flat.instruction_types.iter().any(|n| n == spec.r#type));
        }
        assert!(flat.instruction_types.len() > 100);
        assert!(full.instruction_types.len() > flat.instruction_types.len());
        assert_eq!(flat.prefabs["Move"]["steps"]["value"], 10);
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
