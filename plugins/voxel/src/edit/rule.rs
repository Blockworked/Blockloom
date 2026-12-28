//! Match a live terrain state and settle the project's costs and outputs in one stroke.
use super::{Cell, Failure, Value, World, plan::Op};
use blockloom_plugin_sdk::serde_json;
use serde::{Deserialize, Deserializer};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    version: u8,
    when: Filter,
    action: Action,
    #[serde(default, deserialize_with = "name")]
    material: String,
    #[serde(default)]
    inputs: Vec<Slot>,
    #[serde(default)]
    outputs: Vec<Slot>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Filter {
    #[serde(default, rename = "type", deserialize_with = "name")]
    block: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    state: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Place,
    Remove,
    Chip,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Slot {
    cell: Cell,
    material: String,
}

fn name<'de, D: Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    let s = String::deserialize(input)?;
    if s.trim().is_empty() {
        return Err(serde::de::Error::custom("empty block name"));
    }
    Ok(s)
}

fn material(world: &World, name: &str) -> Result<Value, Failure> {
    world
        .registry
        .state_id(name)
        .map(Value::from)
        .map_err(|why| {
            Failure::invalid(format!(
                "Invalid rule material ({why}): give a registered block name and state"
            ))
        })
}

impl Filter {
    fn check(&self, world: &World, at: Cell) -> Result<(), Failure> {
        if self.block.is_empty() && self.tags.is_empty() {
            return Err(Failure::invalid(
                "Missing surface filter: supply when.type or when.tags",
            ));
        }
        let matches = world.registry.get(world.grid.get(at)).is_some_and(|def| {
            (self.block.is_empty() || def.type_name.eq_ignore_ascii_case(&self.block))
                && self
                    .tags
                    .iter()
                    .all(|t| def.tags.contains(&t.to_lowercase()))
                && self
                    .state
                    .iter()
                    .all(|(k, v)| def.state.iter().any(|(key, value)| key == k && value == v))
        });
        if !matches {
            return Err(Failure::at(
                "rejected",
                at,
                "Surface does not match the rule: check the block type, tags and state",
            ));
        }
        Ok(())
    }
}

pub(super) fn commands(
    world: &World,
    at: Cell,
    hit: &Value,
    value: &Value,
) -> Result<Vec<Op>, Failure> {
    if !hit["assembly"].is_null() || hit["kind"] != "solid" || !hit["part"].is_null() {
        return Err(Failure::at(
            "rejected",
            at,
            "Rule needs solid terrain: pick a block outside an assembly",
        ));
    }
    let text;
    let input = if let Some(s) = value.as_str() {
        s
    } else {
        text = value.to_string();
        &text
    };
    if input.len() > 8192 {
        return Err(Failure::invalid(
            "Rule too large: keep it within 8192 bytes",
        ));
    }
    let rule: Rule = serde_json::from_str(input).map_err(|e| {
        Failure::invalid(format!(
            "Invalid surface rule ({e}): supply a version 1 rule"
        ))
    })?;
    if rule.version != 1 || rule.inputs.len() + rule.outputs.len() > 16 {
        return Err(Failure::invalid(
            "Unsupported surface rule: use version 1 with up to 16 input and output cells combined",
        ));
    }
    rule.when.check(world, at)?;
    let mut used = BTreeSet::from([at]);
    if matches!(rule.action, Action::Place) == rule.material.is_empty() {
        return Err(Failure::invalid(
            "Invalid rule material: specify a block only for place",
        ));
    }
    let first = match rule.action {
        Action::Place => {
            let cell = super::request::placement(hit, at)?;
            used.insert(cell);
            Op::Place {
                cell,
                material: material(world, &rule.material)?,
            }
        }
        Action::Remove => Op::Consume {
            cell: at,
            material: hit["material"].clone(),
        },
        Action::Chip => Op::Chip {
            cell: at,
            region: super::request::chip(hit)?,
        },
    };
    let mut ops = vec![first];
    for (slots, cost) in [(rule.inputs, true), (rule.outputs, false)] {
        for Slot { cell, material } in slots {
            if !used.insert(cell) {
                return Err(Failure::at(
                    "rejected",
                    cell,
                    "Duplicate rule cell: keep the hit, placement, inputs and outputs separate",
                ));
            }
            let material = self::material(world, &material)?;
            ops.push(if cost {
                Op::Consume { cell, material }
            } else {
                Op::Place { cell, material }
            });
        }
    }
    Ok(ops)
}
