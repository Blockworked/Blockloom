//! Places a creator built by hand, held on their own ground whatever land
//! grows around them: the terrain of every biome eases to the height the
//! building stands on, and no prop grows inside. It is written into the
//! graph as ordinary nodes a person can read, move or take out.

use super::want::{Rule, Scope, Want};
use crate::graph_source;
use crate::graphgen::parameters;
use blockloom_plugin_sdk::serde_json::{Value, json};

/// A road, track or river bed drawn by hand, held the same way: the land
/// comes to it along its whole length.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    /// Where its surface runs, in order.
    pub points: Vec<[i32; 3]>,
    pub width: i32,
    pub ease: i32,
    /// What its top is made of. The land's own ground when there is none.
    pub block: Option<String>,
}

impl Way {
    pub fn want(&self) -> Want {
        Want {
            rule: Rule::Way {
                points: self.points.clone(),
                width: self.width,
            },
            must: true,
            scope: Scope::Every,
        }
    }

    fn node(&self, returns: &str) -> String {
        format!(
            "{{\"type\": \"corridor\", \"points\": {}, \"width\": {}, \"fade\": {}, \"returns\": \"{returns}\"}}",
            json!(self.points),
            self.width,
            self.ease
        )
    }
}

/// The name the ground's hold goes by among a graph's exports.
pub const EXPORT: &str = "kept_places";

/// One hand-built box of cells, lowest corner first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kept {
    pub from: [i32; 3],
    pub to: [i32; 3],
    /// Blocks over which the land around eases back to its own shape.
    pub ease: i32,
}

impl Kept {
    /// What has to be true of the finished land for it to stand.
    pub fn want(&self) -> Want {
        Want {
            rule: Rule::Seat {
                from: self.from,
                to: self.to,
            },
            must: true,
            scope: Scope::Every,
        }
    }

    /// 1 over the box, falling to 0 `ease` blocks away from it.
    fn hold(&self) -> String {
        let side = |axis: &str, at: i32, sign: i32| {
            format!(
                "{{\"type\": \"sum\", \"inputs\": [{}, {{\"type\": \"multiply\", \"inputs\": [{sign}, {{\"type\": \"{axis}\"}}]}}]}}",
                -sign * at
            )
        };
        format!(
            "{{\"type\": \"clamp\", \"min\": 0, \"max\": 1, \"input\": {{\"type\": \"normalize\", \"from_min\": {}, \"from_max\": 0, \"to_min\": 0, \"to_max\": 1,\n      \"input\": {{\"type\": \"max\", \"inputs\": [{},\n        {},\n        {},\n        {}]}}}}}}",
            self.ease.max(1),
            side("x", self.from[0], -1),
            side("x", self.to[0], 1),
            side("z", self.from[2], -1),
            side("z", self.to[2], 1),
        )
    }
}

/// Every biome's place in the file, overlays included.
fn biomes(doc: &Value) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut domain = |v: &Value, at: &str| {
        for (key, shapes) in [("biomes", true), ("overlays", false)] {
            for n in 0..v[key].as_array().map_or(0, Vec::len) {
                out.push((format!("{at}/{key}/{n}"), shapes));
            }
        }
    };
    match doc["domains"].as_array() {
        Some(list) => {
            for (n, d) in list.iter().enumerate() {
                domain(d, &format!("/domains/{n}"));
            }
        }
        None => domain(doc, ""),
    }
    out
}

fn import(name: &str) -> String {
    format!("{{\"type\": \"import\", \"name\": \"{name}\"}}")
}

/// `text` with the ground held under every one of `kept` and along every
/// one of `ways`.
pub fn write(text: &str, kept: &[Kept], ways: &[Way]) -> Result<String, String> {
    if kept.is_empty() && ways.is_empty() {
        return Ok(text.to_string());
    }
    let doc = graph_source::read(text)?.value;
    if doc["exports"].get(EXPORT).is_some() {
        return Err(format!(
            "this graph already holds places under exports/{EXPORT}: change them there"
        ));
    }
    if doc["domains"].as_array().is_some_and(|d| d.len() > 1) {
        return Err(
            "keeping a place works on graphs with one surface: this one stacks several domains"
                .into(),
        );
    }
    let mut exports: Vec<(String, String)> = Vec::new();
    // A way gives ground to a building it leads to, so the buildings come
    // last and win where both hold fully.
    let (mut holds, mut levels) = (Vec::new(), Vec::new());
    for (n, way) in ways.iter().enumerate() {
        let name = format!("kept_way_{}", n + 1);
        exports.push((name.clone(), way.node("weight")));
        holds.push(import(&name));
        levels.push(format!(
            "{{\"type\": \"sum\", \"inputs\": [{}, -0.5]}}",
            way.node("height")
        ));
    }
    for place in kept {
        holds.push(place.hold());
        levels.push(format!("{}", f64::from(place.from[1]) - 0.5));
    }
    // How firmly the nearest place holds, and the height that goes with it.
    let firm = match holds.as_slice() {
        [one] => one.clone(),
        many => format!(
            "{{\"type\": \"max\", \"inputs\": [\n      {}]}}",
            many.join(",\n      ")
        ),
    };
    // Heights are told apart by who holds hardest, last place first.
    let mut level = levels[0].clone();
    for n in 1..holds.len() {
        let rest = match &holds[..n] {
            [one] => one.clone(),
            many => format!("{{\"type\": \"max\", \"inputs\": [{}]}}", many.join(", ")),
        };
        // As firm is enough for the later one.
        level = format!(
            "{{\"type\": \"select\", \"inputs\": [{{\"type\": \"less\", \"inputs\": [{}, {rest}]}}, {level}, {}]}}",
            holds[n], levels[n]
        );
    }
    let ease = kept
        .iter()
        .map(|k| k.ease)
        .chain(ways.iter().map(|w| w.ease))
        .map(|e| f64::from(e.max(1)))
        .fold(f64::MAX, f64::min);
    let mut text = text.to_string();
    for (at, shapes) in biomes(&doc) {
        if shapes {
            text = graph_source::wrap(
                &text,
                &format!("{at}/terrain"),
                "{\"type\": \"mix\", \"inputs\": [",
                &format!(
                    ", {{\"type\": \"sum\", \"inputs\": [{}, {{\"type\": \"multiply\", \"inputs\": [-1, {{\"type\": \"y\"}}]}}]}}, {}]}}",
                    import("kept_height"),
                    import(EXPORT)
                ),
            )?;
        }
        for (n, way) in ways.iter().enumerate() {
            let Some(block) = &way.block else { continue };
            // Only the top cell, and only where there is rock to lay it on.
            text = graph_source::wrap(
                &text,
                &format!("{at}/materials"),
                &format!(
                    "{{\"type\": \"queue\", \"queue\": [{{\"type\": \"solidity\", \"solid\": {{\"type\": \"range\", \"density\": {}, \"ranges\": [{{\"from\": 0.999, \"material\": {{\"type\": \"depth\", \"layers\": [{{\"thickness\": 1, \"material\": {}}}]}}}}]}}}},\n      ",
                    import(&format!("kept_way_{}", n + 1)),
                    Value::from(block.as_str())
                ),
                "]}",
            )?;
        }
        // A crown may lean over from a few blocks away.
        let free = format!(
            "{{\"type\": \"less\", \"inputs\": [{}, {}]}}",
            import(EXPORT),
            (1.0 - 5.0 / ease).max(0.01)
        );
        let props = doc
            .pointer(&format!("{at}/props"))
            .and_then(Value::as_array);
        for (n, rule) in props.into_iter().flatten().enumerate() {
            let rule_at = format!("{at}/props/{n}");
            text = match rule.get("where").filter(|w| !w.is_null()) {
                // Both must be over zero.
                Some(w) if w.is_number() || w.is_object() || parameters::reference(w).is_some() => {
                    graph_source::wrap(
                        &text,
                        &format!("{rule_at}/where"),
                        "{\"type\": \"min\", \"inputs\": [",
                        &format!(", {free}]}}"),
                    )?
                }
                _ => graph_source::append_member(&text, &rule_at, "where", &free)?,
            };
        }
    }
    // A structure is wider than a prop, so its middle stays off the ease too.
    let placed = doc["structures"].as_array().into_iter().flatten();
    for (n, plan) in placed.enumerate() {
        if plan["positions"].is_object() {
            text = graph_source::wrap(
                &text,
                &format!("/structures/{n}/positions"),
                "{\"type\": \"field\", \"positions\": ",
                &format!(", \"density\": {}, \"max\": 0.001}}", import(EXPORT)),
            )?;
        }
    }
    exports.push((EXPORT.into(), firm));
    exports.push(("kept_height".into(), level));
    if doc["exports"].is_object() {
        for (name, tree) in &exports {
            text = graph_source::append_member(&text, "/exports", name, tree)?;
        }
    } else {
        let list: Vec<String> = exports
            .iter()
            .map(|(name, tree)| format!("\"{name}\": {tree}"))
            .collect();
        text = graph_source::append_member(
            &text,
            "",
            "exports",
            &format!("{{\n    {}\n  }}", list.join(",\n    ")),
        )?;
    }
    Ok(text)
}
