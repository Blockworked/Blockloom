//! Active packages contribute schemas, never executable UI.
use super::{Config, Kind, Operator, Registry, SectionSpec, result_name};
use blockloom_core::value::PLUGIN_READ;
use blockstitch_core::editor::{CANVAS_ARG_KEYS, REPORTER_BRANCH_PREFIX};
use blockstitch_gpui::canvas::{CanvasEvent, Document};
use blockstitch_view::{
    drag::Branch,
    lookup::Lookup,
    palette::Category,
    rows::{Piece, PieceIndex, Resolver, Row, Shape},
    value_drag::Location,
};
use serde_json::{Value, json};
use std::{collections::HashMap, rc::Rc};

pub struct Plugins {
    pub inputs: super::Inputs,
    source: Value,
    registry: Rc<Registry>,
    palette: Config,
    reporters: HashMap<String, Reporter>,
}

// Blockstitch displays the arguments in label order. The runtime starts with
// two text selectors and expects the remaining arguments in schema order.
struct Reporter {
    selectors: [Value; 2],
    order: Vec<usize>,
}

fn default_arg(slot: &Value, hat: bool) -> Value {
    let default = &slot["default"];
    if hat {
        return match default {
            Value::Null => "".into(),
            Value::String(_) => default.clone(),
            _ => default.to_string().into(),
        };
    }
    match slot["type"].as_str() {
        Some("bool") => json!({"kind":"Bool"}),
        Some("number" | "int") => {
            let n = if default.is_number() {
                default.clone()
            } else if slot["min"].is_number() {
                slot["min"].clone()
            } else {
                0.into()
            };
            json!({"kind":"Number","value":n})
        }
        Some("choice") => {
            json!({"kind":"Text","value":default.as_str().or_else(|| slot["options"][0].as_str()).unwrap_or_default()})
        }
        _ => json!({"kind":"Text","value":default.as_str().unwrap_or_default()}),
    }
}

fn choices(slot: &Value) -> Option<Vec<blockstitch_view::rows::Choice>> {
    if slot["type"] != "choice" {
        return None;
    }
    let values = slot["options"].as_array()?;
    (!values.is_empty()).then(|| {
        values
            .iter()
            .filter_map(Value::as_str)
            .map(|s| blockstitch_view::rows::Choice {
                value: s.into(),
                label: s.into(),
            })
            .collect()
    })
}

fn row(hat: bool) -> Row {
    Row {
        shape: hat.then_some(Shape::Header),
        icon: Some("plug-zap".into()),
        ..Default::default()
    }
}

impl Default for Plugins {
    fn default() -> Self {
        Self::new(&Value::Null)
    }
}

impl Plugins {
    fn new(source: &Value) -> Self {
        let inputs = super::Inputs::default();
        let mut plugins = Self {
            source: source.clone(),
            registry: crate::actor::registry_for(inputs.clone()),
            inputs,
            palette: Config::default(),
            reporters: HashMap::new(),
        };
        let mut rows = HashMap::new();
        for entry in source.as_array().into_iter().flatten() {
            plugins.register(entry, &mut rows);
        }
        let registry = Rc::make_mut(&mut plugins.registry);
        registry.rows.insert("WhenPlugin".into(), row(true));
        registry.rows.insert("PluginBlock".into(), row(false));
        let original = registry.resolver.take();
        registry.resolver = Some(Resolver(Rc::new(move |ty, ins| {
            let hat = match ty {
                "WhenPlugin" => true,
                "PluginBlock" => false,
                _ => return original.as_ref().and_then(|resolve| (resolve.0)(ty, ins)),
            };
            let id = format!("{}/{}", ins["plugin"].as_str()?, ins["block"].as_str()?);
            let reason = match rows.get(&id) {
                Some((schema, n))
                    if schema.shape.is_some() == hat
                        && ins["args"].as_array().map_or(0, Vec::len) == *n =>
                {
                    return Some(schema.clone());
                }
                Some(_) => "schema changed",
                None => "not installed",
            };
            let mut fallback = row(hat);
            fallback.head.push(Piece::Label {
                text: format!("{id} ({reason})"),
            });
            Some(fallback)
        })));
        plugins
    }

    pub fn sync(&mut self, blocks: &Value) -> bool {
        if self.source == *blocks {
            return false;
        }
        *self = Self::new(blocks);
        true
    }

    pub fn registry(&self) -> Rc<Registry> {
        self.registry.clone()
    }

    pub fn project_config(
        &self,
        registry: &Registry,
        doc: &Document,
        three_d: bool,
        checkpoint: bool,
    ) -> Config {
        const COMMAND: &str = "Verb:checkpoint_command";
        const DECISION: &str = "Verb:checkpoint_decision";
        const REPLY: &str = "Verb:checkpoint_reply";
        const KEY: &str = "WhenKeyPressed";
        let mut config = self.config(registry, doc, three_d);
        if !checkpoint {
            let ordinary = |name: &String| !name.starts_with("Verb:checkpoint_");
            config.instruction_types.retain(ordinary);
            config.sections.retain_mut(|s| {
                let empty = s.items.is_empty();
                s.items.retain(ordinary);
                empty || !s.items.is_empty()
            });
            config.prefabs.remove(COMMAND);
            config.prefabs.remove(DECISION);
            config.prefabs.remove(REPLY);
            return config;
        }
        // Put both parts of a binding together in the initially open Events section.
        let items: &[&str] = if self.inputs.checkpoint_scene() {
            &[KEY, "SetVisible", "SetColor", "Say", REPLY, COMMAND]
        } else {
            &[KEY, COMMAND, DECISION]
        };
        let keys: Vec<String> = items.iter().map(|name| (*name).into()).collect();
        config.prefabs.retain(|name, _| keys.contains(name));
        config.prefabs.insert(KEY.into(), json!({"key":"r"}));
        Config {
            wrap_entries: true,
            accordion_category: "events".into(),
            prefabs: config.prefabs,
            instruction_types: keys.clone(),
            sections: vec![SectionSpec {
                category: "events".into(),
                title: "Checkpoint controls".into(),
                items: keys,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    pub fn config(&self, registry: &Registry, doc: &Document, three_d: bool) -> Config {
        let mut config = super::config(registry, doc, three_d);
        self.inputs.prefill(&mut config);
        let extra = &self.palette;
        if !extra.sections.is_empty() {
            config.app_categories.push(Category {
                id: "plugins".into(),
                name: "Plugins".into(),
                icon: "plug-zap".into(),
                after: None,
            });
            config.sections.extend_from_slice(&extra.sections);
            config
                .instruction_types
                .extend_from_slice(&extra.instruction_types);
            config.prefabs.extend(extra.prefabs.clone());
            config
                .extra_operators
                .extend_from_slice(&extra.extra_operators);
            super::guide::conditions(registry, &config);
        }
        config
    }

    fn register(&mut self, entry: &Value, rows: &mut HashMap<String, (Row, usize)>) -> Option<()> {
        let plugin = entry["plugin"].as_str()?;
        let schema = &entry["block"];
        let block = schema["type_id"].as_str()?;
        let category = schema["category"].as_str()?;
        let prefix = match schema["kind"].as_str()? {
            "hat" => "PluginHat",
            "statement" => "Plugin",
            "reporter" => PLUGIN_READ,
            _ => return None,
        };
        let id = format!("{plugin}/{block}");
        let key = format!("{prefix}:{id}");
        let slots = schema["slots"].as_array().map_or(&[][..], Vec::as_slice);
        let mut words = Vec::new();
        let mut order = Vec::new();
        let mut rest = schema["label"].as_str()?;
        while let Some((before, tail)) = rest.split_once('{') {
            words.push(before.trim().to_owned());
            let (name, after) = tail.split_once('}')?;
            order.push(slots.iter().position(|s| s["name"] == name)?);
            rest = after;
        }
        words.push(rest.trim().to_owned());
        if !(0..slots.len()).all(|i| order.contains(&i)) {
            return None;
        }

        let registry = Rc::make_mut(&mut self.registry);
        if let Some(help) = schema["description"].as_str().filter(|s| !s.is_empty()) {
            registry.help.insert(key.clone(), help.into());
        }
        if prefix == PLUGIN_READ {
            // An argument can only be edited once. Give repeated placeholders
            // one editable slot each, keeping all inputs in schema order.
            if order.len() != slots.len() {
                words = vec![block.replace('_', " ")];
                order = (0..slots.len()).collect();
            }
            let result = match schema["returns"]["type"].as_str() {
                Some("bool") => Kind::Bool,
                Some("number" | "int") => Kind::Number,
                _ => Kind::Text,
            };
            registry.operators.insert(
                key.clone(),
                Operator {
                    prefix: words.remove(0),
                    suffix: words.pop().unwrap_or_default(),
                    infix: words,
                    result,
                    enum_arg: order.iter().enumerate().find_map(|(index, &i)| {
                        Some(blockstitch_view::rows::EnumArg {
                            index,
                            options: choices(&slots[i])?,
                            source: None,
                        })
                    }),
                    pick_arg: None,
                    pick_op: None,
                },
            );
            let args: Vec<_> = order
                .iter()
                .map(|&i| default_arg(&slots[i], false))
                .collect();
            self.palette
                .extra_operators
                .push(json!([key, result_name(result), args.len(), args]));
            self.reporters.insert(
                key.clone(),
                Reporter {
                    selectors: [
                        json!({"kind":"Text","value":plugin}),
                        json!({"kind":"Text","value":block}),
                    ],
                    order,
                },
            );
        } else {
            let hat = prefix == "PluginHat";
            let mut draft = row(hat);
            for (at, text) in words.into_iter().enumerate() {
                if !text.is_empty() {
                    draft.head.push(Piece::Label {
                        text: if hat { text.to_uppercase() } else { text },
                    });
                }
                let Some(&i) = order.get(at) else { break };
                draft.head.push(if hat {
                    Piece::Text {
                        key: "args".into(),
                        index: Some(PieceIndex::List(i)),
                        placeholder: slots[i]["name"].as_str().map(String::from),
                        min_width: None,
                        max_width: None,
                    }
                } else {
                    let mut piece = crate::actor::slot(
                        &format!("PluginArg:{i}"),
                        "args",
                        slots[i]["type"] == "bool",
                        Some(i),
                    );
                    if let Piece::Value { options, .. } = &mut piece
                        && let Some(values) = choices(&slots[i])
                    {
                        *options = Some(blockstitch_view::rows::Options::List(values));
                    }
                    piece
                });
            }
            let args: Vec<_> = slots.iter().map(|s| default_arg(s, hat)).collect();
            let mut prefab = json!({"plugin":plugin,"block":block,"args":args});
            if hat {
                prefab["event"] = schema["event"].as_str()?.into();
            }
            rows.insert(id, (draft.clone(), slots.len()));
            registry.rows.insert(key.clone(), draft);
            self.palette.instruction_types.push(key.clone());
            self.palette.prefabs.insert(key.clone(), prefab);
        }
        let sections = &mut self.palette.sections;
        if let Some(section) = sections.iter_mut().find(|s| s.title == category) {
            section.items.push(key);
        } else {
            sections.push(SectionSpec {
                category: "plugins".into(),
                title: category.into(),
                items: vec![key],
                ..Default::default()
            });
        }
        Some(())
    }

    pub fn prepare(&self, doc: &mut Document) {
        if self.reporters.is_empty() {
            return;
        }
        for strand in &mut doc.strands {
            self.project(strand);
        }
        for floating in &mut doc.floating {
            self.project(&mut floating.value);
        }
    }

    fn project(&self, value: &mut Value) {
        visit_children(value, |child| self.project(child));
        if value["kind"] != "Op" || value["op"] != PLUGIN_READ {
            return;
        }
        let Some(args) = value["args"].as_array() else {
            return;
        };
        let [plugin, block, slots @ ..] = args.as_slice() else {
            return;
        };
        let (Some(plugin), Some(block)) = (plugin["value"].as_str(), block["value"].as_str())
        else {
            return;
        };
        let key = format!("{PLUGIN_READ}:{plugin}/{block}");
        let Some(reporter) = self.reporters.get(&key) else {
            return;
        };
        if slots.len() != reporter.order.len() || args[..2] != reporter.selectors {
            return;
        }
        let args = value["args"].as_array_mut().unwrap();
        *args = reporter.order.iter().map(|i| args[i + 2].take()).collect();
        value["op"] = key.into();
    }

    fn restore(&self, value: &mut Value) {
        visit_children(value, |child| self.restore(child));
        if value["kind"] != "Op" {
            return;
        }
        let Some(reporter) = value["op"].as_str().and_then(|key| self.reporters.get(key)) else {
            return;
        };
        let Some(args) = value["args"].as_array_mut() else {
            return;
        };
        if args.len() != reporter.order.len() {
            return;
        }
        let mut wire = Vec::from(reporter.selectors.clone());
        wire.resize(args.len() + 2, Value::Null);
        for (&i, arg) in reporter.order.iter().zip(args.drain(..)) {
            wire[i + 2] = arg;
        }
        *args = wire;
        value["op"] = PLUGIN_READ.into();
    }

    // An edit can cross several nested reporters, including both ends of a drag.
    fn wire_path(&self, at: &mut Value, saved: &Lookup) -> Option<()> {
        let Ok(location) = serde_json::from_value::<Location>(at.clone()) else {
            return Some(());
        };
        for depth in 0..location.path().len() {
            let mut outer = location.clone();
            let (Location::Field { path, .. } | Location::Floating { path, .. }) = &mut outer;
            path.truncate(depth);
            let op = &saved.value(&outer)?["op"];
            if let Some(reporter) = op.as_str().and_then(|key| self.reporters.get(key)) {
                at["path"][depth] = (reporter.order.get(location.path()[depth])? + 2).into();
            }
        }
        match at.get_mut("strand_id") {
            Some(strand) => self.wire_strand(strand, saved),
            None => Some(()),
        }
    }

    // A branch's strand id holds the location of its reporter.
    fn wire_strand(&self, id: &mut Value, saved: &Lookup) -> Option<()> {
        if let Some(Branch { location, slot }) = id.as_str().and_then(Branch::parse) {
            let mut location = serde_json::to_value(location).ok()?;
            self.wire_path(&mut location, saved)?;
            let branch = json!({"location":location,"slot":slot});
            *id = format!("{REPORTER_BRANCH_PREFIX}{branch}").into();
        }
        Some(())
    }

    pub fn command(&self, event: &CanvasEvent, doc: &Document) -> Option<crate::backend::Command> {
        let (cmd, mut args) = crate::edits::command(event, doc)?;
        if let Some(ins) = args.get_mut("instruction") {
            match ins["type"].as_str() {
                Some(ty) if ty.starts_with("Plugin:") => ins["type"] = "PluginBlock".into(),
                Some(ty) if ty.starts_with("PluginHat:") => ins["type"] = "WhenPlugin".into(),
                _ => {}
            }
        }
        if !self.reporters.is_empty() {
            let saved = Lookup::new(&self.registry, &doc.strands, &doc.floating);
            for key in CANVAS_ARG_KEYS.locations {
                if let Some(at) = args.get_mut(key).filter(|at| !at.is_null()) {
                    self.wire_path(at, &saved)?;
                }
            }
            for key in CANVAS_ARG_KEYS.ids {
                if let Some(id) = args.get_mut(key) {
                    self.wire_strand(id, &saved)?;
                }
            }
            for key in ["instruction", "value"] {
                if let Some(value) = args.get_mut(key) {
                    self.restore(value);
                }
            }
        }
        Some((cmd, args))
    }
}

fn visit_children(value: &mut Value, visit: impl FnMut(&mut Value)) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(visit),
        Value::Object(fields) => fields.values_mut().for_each(visit),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::{blocks::Instruction, wire};
    use blockstitch_view::{
        comments::Floating,
        palette::Palette,
        palette_drag::Entry,
        snap::Step,
        value_drag::{InstructionAt, ValueEdit},
    };

    fn tally() -> Value {
        let schema: Value = serde_json::from_str(include_str!(
            "../../../plugins/examples/tally/package/schemas/tally.json"
        ))
        .unwrap();
        schema["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|block| json!({"plugin":"com.example.tally","block":block}))
            .collect()
    }

    #[test]
    fn checkpoint_palette_drops_make_a_playable_binding() {
        use blockloom_core::{blocks::Strand, checkpoint_room};
        let plugins = Plugins::default();
        let registry = plugins.registry();
        let doc = Document::default();
        let ordinary = plugins.project_config(&registry, &doc, false, false);
        for verb in [
            "Verb:checkpoint_command",
            "Verb:checkpoint_decision",
            "Verb:checkpoint_reply",
        ] {
            assert!(!ordinary.prefabs.contains_key(verb));
            assert!(!ordinary.instruction_types.iter().any(|name| name == verb));
            assert!(
                !ordinary
                    .sections
                    .iter()
                    .any(|section| section.items.iter().any(|name| name == verb))
            );
        }
        let config = plugins.project_config(&registry, &doc, false, true);
        let palette = Palette {
            registry: &registry,
            config: &config,
        };
        assert_eq!(
            palette.all_instruction_types(),
            [
                "WhenKeyPressed",
                "Verb:checkpoint_command",
                "Verb:checkpoint_decision"
            ]
        );
        for verb in ["Verb:checkpoint_command", "Verb:checkpoint_decision"] {
            let binding: Vec<Instruction> = ["WhenKeyPressed", verb]
                .into_iter()
                .map(|name| {
                    let ins = crate::edits::instruction_args(&palette.prefab(name));
                    wire::from_wire::<Instruction>(ins).unwrap()
                })
                .collect();
            let mut room = checkpoint_room::create("Test", Default::default()).unwrap();
            room.actors[0].push_strand(Strand::with_instructions(24, 550, binding));
            let rules = checkpoint_room::bindings(&room).unwrap();
            if verb == "Verb:checkpoint_command" {
                assert_eq!(rules["r"].command(), Some("save"));
            } else {
                assert!(matches!(
                    &rules["r"],
                    checkpoint_room::Binding::Decision { .. }
                ));
            }
        }
    }

    #[test]
    fn checkpoint_scene_exposes_only_playable_shape_and_history_blocks() {
        use blockloom_core::{
            blocks::Strand,
            checkpoint_room::{self, Scenario, Spec},
            project::{Actor, Project},
            scene::Mode,
        };
        let plugins = Plugins::default();
        plugins
            .inputs
            .sync(&json!({"checkpoint":{"scenario":"Scene"}}), "first");
        let registry = plugins.registry();
        let config = plugins.project_config(&registry, &Document::default(), false, true);
        let palette = Palette {
            registry: &registry,
            config: &config,
        };
        let items = palette.all_instruction_types();
        assert_eq!(
            items,
            [
                "WhenKeyPressed",
                "SetVisible",
                "SetColor",
                "Say",
                "Verb:checkpoint_reply",
                "Verb:checkpoint_command"
            ]
        );
        for name in &items[1..] {
            let mut p = Project::starter("Garden", Mode::TwoD);
            p.checkpoint = Some(Spec {
                scenario: Scenario::Scene,
                ..Default::default()
            });
            let mut actor = Actor::blank("Flower", Mode::TwoD);
            let blocks: Vec<Instruction> = ["WhenKeyPressed", name]
                .into_iter()
                .map(|ty| {
                    wire::from_wire::<Instruction>(crate::edits::instruction_args(
                        &palette.prefab(ty),
                    ))
                    .unwrap()
                })
                .collect();
            actor.push_strand(Strand::with_instructions(20, 20, blocks));
            p.actors = vec![actor];
            assert!(checkpoint_room::bindings(&p).unwrap().contains_key("r"));
        }
    }

    #[test]
    fn tally_palette_drops_match_the_runtime_and_refresh_on_package_changes() {
        let mut plugins = Plugins::default();
        let mut blocks = tally();
        assert!(plugins.sync(&blocks));
        let registry = plugins.registry();
        assert!(!plugins.sync(&blocks));
        assert!(Rc::ptr_eq(&registry, &plugins.registry()));
        let doc = Document::default();
        let config = plugins.config(&registry, &doc, false);
        let palette = Palette {
            registry: &registry,
            config: &config,
        };
        let sections = palette.resolved_sections();
        let section = sections
            .iter()
            .find(|s| s.category == "plugins" && s.title == "Tally")
            .unwrap();
        assert_eq!(section.items.len(), 3);
        for item in &section.items {
            if item.name == "PluginRead:com.example.tally/count" {
                let mut value = palette.operator_value(item.spec.as_ref().unwrap());
                assert_eq!(value["args"][0]["value"], "score");
                value["args"][0]["value"] = "coins".into();
                let entry = Entry::Value {
                    value: value.clone(),
                    origin: None,
                };
                let (cmd, args) = plugins
                    .command(&CanvasEvent::Palette(entry.add_at(10., 20., &[])), &doc)
                    .unwrap();
                assert_eq!(cmd, "create_floating_value");
                let mut stored = args["value"].clone();
                assert_eq!(stored["op"], PLUGIN_READ);
                assert_eq!(stored["args"][0]["value"], "com.example.tally");
                assert_eq!(stored["args"][1]["value"], "count");
                assert_eq!(stored["args"][2]["value"], "coins");
                serde_json::from_value::<blockloom_core::value::Value>(stored.clone()).unwrap();
                plugins.project(&mut stored);
                assert_eq!(stored, value);
            } else {
                let mut ins = palette.prefab(&item.name);
                let hat = registry.is_header(&item.name);
                if hat {
                    assert_eq!(ins["event"], "changed");
                    assert_eq!(ins["args"][0], "");
                    ins["args"][0] = "coins".into();
                } else {
                    assert_eq!(ins["args"][0]["value"], 1);
                    ins["args"][0]["value"] = 5.into();
                }
                let entry = Entry::of(&json!({"instruction":ins}), "new").unwrap();
                let (cmd, args) = plugins
                    .command(&CanvasEvent::Palette(entry.add_at(1., 2., &[])), &doc)
                    .unwrap();
                assert_eq!(cmd, "add_strand");
                let stored = &args["instruction"];
                let ty = if hat { "WhenPlugin" } else { "PluginBlock" };
                assert_eq!(stored["type"], ty);
                assert_eq!(stored["args"], ins["args"]);
                assert_eq!(
                    registry.row(&item.name).unwrap().head,
                    registry.resolve(ty, stored).unwrap().head
                );
                assert_eq!(registry.is_header(ty), hat);
                wire::from_wire::<Instruction>(stored.clone()).unwrap();
            }
        }
        blocks[0]["block"]["slots"][0]["default"] = 7.into();
        assert!(plugins.sync(&blocks));
        assert_eq!(
            plugins.palette.prefabs["Plugin:com.example.tally/add"]["args"][0]["value"],
            7
        );
        assert!(plugins.sync(&json!([])));
        assert!(plugins.palette.sections.is_empty());
        let missing = plugins
            .registry
            .resolve(
                "WhenPlugin",
                &json!({"plugin":"com.example.tally","block":"changed"}),
            )
            .unwrap();
        assert_eq!(missing.shape, Some(Shape::Header));
        assert!(matches!(&missing.head[0], Piece::Label{text} if text.contains("not installed")));
    }

    #[test]
    fn nested_reporters_restore_selector_arguments_and_remap_both_drag_paths() {
        let mut blocks = tally();
        blocks.as_array_mut().unwrap().push(json!({"plugin":"example","block":{
            "kind":"reporter","type_id":"compare","label":"is {b} above {a}?","category":"Tally",
            "slots":[{"name":"a","type":"int","min":3},{"name":"b","type":"int"}],
            "returns":{"type":"bool"}
        }}));
        let plugins = Plugins::new(&blocks);
        let key = "PluginRead:example/compare";
        assert_eq!(plugins.registry.operator(key).unwrap().result, Kind::Bool);
        let nested = json!({"kind":"Op","op":"PluginRead","args":[
            {"kind":"Text","value":"com.example.tally"},{"kind":"Text","value":"count"},{"kind":"Text","value":"score"}
        ]});
        let outer = json!({"kind":"Op","op":"PluginRead","args":[
            {"kind":"Text","value":"example"},{"kind":"Text","value":"compare"},{"kind":"Number","value":3},nested
        ]});
        let ins = json!({"type":"PluginBlock","plugin":"com.example.tally","block":"add","args":[outer,{"kind":"Text","value":"score"}]});
        let mut doc = Document::default();
        doc.strands.push(json!({"id":"s","instructions":[ins]}));
        doc.floating.push(Floating {
            id: "f".into(),
            x: 1.,
            y: 1.,
            value: outer.clone(),
            origin_block_id: None,
        });
        plugins.prepare(&mut doc);
        let projected = &doc.strands[0]["instructions"][0];
        assert_eq!(projected["args"][0]["op"], key);
        assert_eq!(projected["args"][0]["args"][0]["args"][0]["value"], "score");
        let step = Step {
            index: 0,
            slot: None,
        };
        let edit = CanvasEvent::InstructionEdited(InstructionAt {
            strand: "s".into(),
            path: vec![step.clone()],
            instruction: projected.clone(),
        });
        assert_eq!(plugins.command(&edit, &doc).unwrap().1["instruction"], ins);
        let from = Location::Field {
            strand_id: "s".into(),
            index: vec![step],
            field_id: "PluginArg:0".into(),
            path: vec![0, 0],
        };
        let to = Location::Floating {
            floating_id: "f".into(),
            path: vec![1],
        };
        let event = CanvasEvent::Value(ValueEdit::ValueMoveRequested {
            from,
            to: Some(to),
            x: 0.,
            y: 0.,
            origin: String::new(),
        });
        let (cmd, args) = plugins.command(&event, &doc).unwrap();
        assert_eq!(cmd, "move_value");
        assert_eq!(args["from"]["path"], json!([3, 2]));
        assert_eq!(args["to"]["path"], json!([2]));
    }

    // A plugin reporter's arguments shift on the way to the runtime, in the
    // branch ids an edit names as well as in its own location.
    #[test]
    fn edits_inside_a_reporter_branch_reach_plugin_reporters() {
        let plugins = Plugins::new(&tally());
        let count = |arg: Value| {
            json!({"kind":"Op","op":"PluginRead","args":[
                {"kind":"Text","value":"com.example.tally"},{"kind":"Text","value":"count"},arg
            ]})
        };
        let inner = json!({"id":"add","type":"PluginBlock","plugin":"com.example.tally","block":"add",
            "args":[count(json!({"kind":"Text","value":"score"})),{"kind":"Text","value":"score"}]});
        let call = json!({"kind":"Call","block_id":"custom","args":[],"branches":[[inner]]});
        let mut doc = Document::default();
        doc.floating.push(Floating {
            id: "f".into(),
            x: 1.,
            y: 1.,
            value: count(call),
            origin_block_id: None,
        });
        plugins.prepare(&mut doc);
        let branch = |path: Value| {
            let location = json!({"kind":"Floating","floating_id":"f","path":path});
            format!(
                "{REPORTER_BRANCH_PREFIX}{}",
                json!({"location":location,"slot":0})
            )
        };
        let step = Step {
            index: 0,
            slot: None,
        };
        let from = Location::Field {
            strand_id: branch(json!([0])),
            index: vec![step.clone()],
            field_id: "PluginArg:0".into(),
            path: vec![0],
        };
        let event = CanvasEvent::Value(ValueEdit::ValueMoveRequested {
            from,
            to: None,
            x: 0.,
            y: 0.,
            origin: String::new(),
        });
        let (cmd, args) = plugins.command(&event, &doc).unwrap();
        assert_eq!(cmd, "move_value");
        assert_eq!(args["from"]["path"], json!([2]));
        assert_eq!(args["from"]["strand_id"], branch(json!([2])));

        let event = CanvasEvent::InstructionEdited(InstructionAt {
            strand: branch(json!([0])),
            path: vec![step],
            instruction: json!({"id":"wait","type":"Wait"}),
        });
        let (_, args) = plugins.command(&event, &doc).unwrap();
        assert_eq!(args["strandId"], branch(json!([2])));
    }
}
