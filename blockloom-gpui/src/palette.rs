use blockloom_core::vocabulary::BLOCKS;
use blockstitch_gpui::canvas::Document;
use blockstitch_view::{
    palette::Config,
    rows::{Kind, Operator, Registry},
};
use serde_json::json;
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

pub fn config(registry: &Registry, doc: &Document, three_d: bool) -> Config {
    let mut config = CATALOG.palette.clone();
    for descriptor in blockloom_core::value::host_operator_descriptors() {
        let Some(op) = CATALOG.reporters.get(&descriptor.kind) else {
            continue;
        };
        let result = match op.result {
            Kind::Bool => "bool",
            Kind::Text => "text",
            Kind::Number => "number",
            Kind::Any => "any",
        };
        config
            .extra_operators
            .push(json!([descriptor.kind, result, descriptor.arity]));
        config
            .operator_prefabs
            .insert(descriptor.kind.clone(), json!(descriptor.fresh_value()));
    }
    config.variables = doc.variables.clone();
    config.lists = doc.list_editors.iter().map(|item| json!(item)).collect();
    config.dicts = doc.dict_editors.iter().map(|item| json!(item)).collect();
    config.dicts_enabled = true;
    config.block_definitions = doc.definitions.clone();
    for section in &mut config.sections {
        // Creation dialogs are supplied by the host.
        section.action.clear();
        for name in &section.items {
            let Some(spec) = BLOCKS.iter().find(|b| b.r#type == name) else {
                continue;
            };
            if (spec.three_d && !three_d) || registry.row(name).is_none() {
                continue;
            }
            let prefab = config
                .prefabs
                .entry(name.clone())
                .or_insert_with(|| json!({}));
            let first = match prefab["name"].as_str() {
                Some("@variables") => doc.variables.first(),
                Some("@lists") => doc.lists.first(),
                Some("@dicts") => doc.dict_editors.first().map(|d| &d.name),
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
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::{blocks::Instruction, wire};
    use blockstitch_view::palette::Palette;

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
        assert_eq!(full.extra_operators.len(), CATALOG.reporters.len());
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
            wire::from_wire::<Instruction>(palette.prefab(name))
                .unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
}
