//! Puts a new family into a living world: whatever it needs that isn't
//! there yet (its kind, what it eats, a region, and rules to live by) comes
//! with it. All of that is ordinary, and nothing that is there is changed.

use super::recipe::{CreatureSpec, Family, Founders, is_name};
use super::starters::{Starter, Stuff};
use crate::living::id::Id;
use crate::living::spec::{Datum, KindSpec, LivingSpec, RegionSpec, ResourceSpec, RuleSpec};
use serde_json::json;

/// What minds of the starters tell their region when they get to their food.
const FEED: &str = "feed";

/// An id out of a name somebody typed.
pub fn id_of(name: &str) -> String {
    let mut id = String::new();
    for c in name.trim().chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            id.push(c);
        } else if !id.is_empty() && !id.ends_with('_') {
            id.push('_');
        }
    }
    id.truncate(28);
    id.trim_end_matches('_').to_string()
}

/// `wish`, or it with the first number that makes it free.
fn free(wish: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(wish) {
        return wish.to_string();
    }
    (2..)
        .map(|n| format!("{wish}_{n}"))
        .find(|id| !taken(id))
        .expect("some number is free")
}

/// An id for a new family of this name.
pub fn family_id(spec: &LivingSpec, name: &str) -> Result<String, String> {
    let wish = id_of(name);
    if !is_name(&wish) {
        return Err("Give it a name with letters or digits in it".into());
    }
    let families = spec.creatures.as_ref().map_or(&[][..], |c| &c.families);
    Ok(free(&wish, |id| {
        families.iter().any(|f| f.id == id) || spec.kinds.iter().any(|k| same(&k.id, id))
    }))
}

fn same(a: &str, b: &str) -> bool {
    match (Id::parse(a), Id::parse(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Adds a family made from a starter and answers its id. It starts in `region`,
/// or in the first there is.
pub fn settle(
    spec: &mut LivingSpec,
    starter: Starter,
    name: &str,
    stuff: &Stuff,
    region: Option<&str>,
) -> Result<String, String> {
    let id = family_id(spec, name)?;
    if let Some(region) = region
        && !spec.regions.iter().any(|r| same(&r.id, region))
    {
        return Err(format!(
            "There is no region \"{region}\": pick one that is there, or leave it out"
        ));
    }
    for resource in [&stuff.food, &stuff.hard] {
        Id::parse(resource)?;
        if !spec.resources.iter().any(|r| same(&r.id, resource)) {
            spec.resources.push(ResourceSpec {
                id: resource.clone(),
                ..Default::default()
            });
        }
    }
    spec.kinds.push(KindSpec {
        id: id.clone(),
        name: if id_of(name) == name {
            String::new()
        } else {
            name.trim().to_string()
        },
        ..Default::default()
    });
    if spec.regions.is_empty() {
        spec.regions.push(RegionSpec {
            id: "glade".into(),
            radius: 30.0,
            spread: 5.0,
            ..Default::default()
        });
    }
    let home = region.unwrap_or(&spec.regions[0].id).to_string();
    for region in &mut spec.regions {
        let light = "light".to_string();
        region.fields.entry(light).or_insert(Datum::Number(60));
    }
    if let Some(home) = spec.regions.iter_mut().find(|r| same(&r.id, &home)) {
        for (resource, much, room) in [(&stuff.food, 300, 600), (&stuff.hard, 30, 60)] {
            home.stock.entry(resource.clone()).or_insert(much);
            home.room.entry(resource.clone()).or_insert(room);
        }
    }
    let mut family = starter.family(&id, &id, stuff);
    let parents = family.recipe.breeding.parents;
    for rule in rules(spec, &id, stuff, &home, parents) {
        spec.rules.push(rule);
    }
    family.name = name.trim().to_string();
    family.most = 6;
    family.starts = vec![Founders {
        id: "first".into(),
        region: home,
        count: 1 + parents,
        stock: [(stuff.food.clone(), 60), (stuff.hard.clone(), 6)].into(),
        grown: 8,
        varied: true,
    }];
    let creatures = spec
        .creatures
        .get_or_insert_with(|| Box::new(CreatureSpec::default()));
    creatures.families.push(family);
    spec.enabled = true;
    Ok(id)
}

/// Rules a starter's family lives by: it eats, pays for its size, grows, mends,
/// has young and gets old, and a new one turns up when too few are left. The
/// ones about a place come only once.
fn rules(spec: &LivingSpec, id: &str, stuff: &Stuff, home: &str, parents: u32) -> Vec<RuleSpec> {
    let (food, hard) = (&stuff.food, &stuff.hard);
    let own = |what: &str| format!("{id}_{what}");
    let list = json!([
        {"id": "sunlight", "name": "Sunlight", "trigger": {"on": "every", "ticks": 8}, "quiet": true,
         "steps": [{"do": "make", "resource": food, "amount": "6 + field.light / 3"}]},
        {"id": "weathering", "name": "Weathering", "trigger": {"on": "every", "ticks": 40}, "quiet": true,
         "steps": [{"do": "make", "resource": hard, "amount": "6"}]},
        {"id": "rot", "name": "What fell off is taken up", "trigger": {"on": "every", "ticks": 60, "offset": 30},
         "steps": [{"do": "salvage", "heaps": "2"}]},
        {"id": "meal", "name": "A meal", "trigger": {"on": "signal", "signal": FEED}, "phase": "use",
         "steps": [{"do": "move", "resource": food, "amount": "18", "to": "them", "up_to": true}]},
        {"id": own("graze"), "name": "Grazing", "trigger": {"on": "every", "ticks": 20}, "each": id, "phase": "use",
         "steps": [{"do": "move", "resource": food, "amount": "3", "to": "them", "up_to": true}]},
        {"id": own("dig"), "name": "Digging", "trigger": {"on": "every", "ticks": 48}, "each": id, "phase": "use",
         "steps": [{"do": "move", "resource": hard, "amount": "1", "to": "them", "up_to": true}]},
        {"id": own("keep"), "name": "Keeping itself up", "trigger": {"on": "every", "ticks": 40}, "each": id, "phase": "finish",
         "if": format!("stock.{food}@them >= 1 + field.grown@them / 34"),
         "steps": [{"do": "use", "resource": food, "amount": "1 + field.grown@them / 34", "from": "them"},
                   {"do": "set", "field": "age", "of": "them", "value": "field.age@them + 1"}],
         "else": [{"do": "retire", "why": "hunger"}]},
        {"id": own("grow"), "name": "Growing", "trigger": {"on": "every", "ticks": 10}, "each": id, "phase": "finish",
         "if": "field.grown@them < 100", "steps": [{"do": "grow"}]},
        {"id": own("mend"), "name": "Mending", "trigger": {"on": "every", "ticks": 24}, "each": id, "phase": "finish",
         "if": "field.lost@them > 0", "steps": [{"do": "mend", "health": "2"}]},
        {"id": own("breed"), "name": "Having young", "trigger": {"on": "every", "ticks": 36}, "each": id, "phase": "finish",
         "if": format!("stock.{food}@them >= 40"), "steps": [{"do": "breed"}]},
        {"id": own("age"), "name": "Old age", "trigger": {"on": "every", "ticks": 40, "offset": 20}, "each": id, "phase": "interrupt",
         "if": "field.age@them > 20 and chance(1, 5)", "steps": [{"do": "retire", "why": "old age"}]},
        {"id": own("newcomers"), "name": "Newcomers", "trigger": {"on": "every", "ticks": 200, "offset": 100}, "regions": [home],
         "if": format!("count.{id} < {parents}"), "steps": [{"do": "hatch", "family": id}]},
    ]);
    let list: Vec<RuleSpec> = serde_json::from_value(list).expect("the rules are written right");
    list.into_iter()
        .filter(|rule| !spec.rules.iter().any(|r| same(&r.id, &rule.id)))
        .collect()
}

/// Gives a family that was made from another a life of its own: its own
/// kind, and a copy of every rule that was only for the other's.
pub fn branch(spec: &mut LivingSpec, from: &Family, id: &str, name: &str) -> Result<(), String> {
    let (old, kind) = (from.id.as_str(), from.kind.as_str());
    let of = format!("{old}_");
    let turned = |value: &serde_json::Value| -> serde_json::Value {
        fn turn(value: &mut serde_json::Value, old: [&str; 2], id: &str) {
            match value {
                serde_json::Value::String(text) if old.contains(&text.as_str()) => {
                    *text = id.to_string();
                }
                serde_json::Value::String(text) => {
                    // `count.crawler` in a formula, and not `count.crawlers`.
                    for old in old {
                        *text = swap(text, &format!("count.{old}"), &format!("count.{id}"));
                    }
                }
                serde_json::Value::Array(all) => all.iter_mut().for_each(|v| turn(v, old, id)),
                serde_json::Value::Object(all) => all.values_mut().for_each(|v| turn(v, old, id)),
                _ => {}
            }
        }
        let mut value = value.clone();
        turn(&mut value, [old, kind], id);
        value
    };
    let mut rules = Vec::new();
    for rule in &spec.rules {
        if rule.each != kind && !rule.id.starts_with(&of) {
            continue;
        }
        let end = rule.id.strip_prefix(&of).unwrap_or(&rule.id);
        let wish = format!("{id}_{end}");
        let value = serde_json::to_value(rule).map_err(|e| e.to_string())?;
        let mut rule: RuleSpec =
            serde_json::from_value(turned(&value)).map_err(|e| e.to_string())?;
        rule.id = free(&wish, |id| spec.rules.iter().any(|r| same(&r.id, id)));
        rules.push(rule);
    }
    spec.rules.extend(rules);
    spec.kinds.push(KindSpec {
        id: id.to_string(),
        name: name.trim().to_string(),
        ..Default::default()
    });
    let creatures = spec.creatures.get_or_insert_with(Default::default);
    creatures.families.push(Family {
        id: id.to_string(),
        name: name.trim().to_string(),
        kind: id.to_string(),
        ..from.clone()
    });
    Ok(())
}

/// Puts one word of a formula in place of another, whole words only.
fn swap(text: &str, old: &str, new: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find(old) {
        let (before, after) = (&rest[..at], &rest[at + old.len()..]);
        let ends = !after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
        out.push_str(before);
        out.push_str(if ends { new } else { old });
        rest = after;
    }
    out + rest
}
