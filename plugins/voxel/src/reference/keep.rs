//! Places a creator built by hand, held on their own ground whatever land
//! grows around them: the terrain of every biome eases to the height the
//! building stands on, and no prop grows inside. It is written into the
//! graph as ordinary nodes a person can read, move or take out.

use super::want::{Rule, Scope, Want};
use crate::graph_source;
use crate::graphgen::parameters;
use blockloom_plugin_sdk::serde_json::Value;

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

/// `text` with the ground held under every one of `kept`.
pub fn write(text: &str, kept: &[Kept]) -> Result<String, String> {
    if kept.is_empty() {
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
    let holds: Vec<String> = kept.iter().map(Kept::hold).collect();
    // How firmly the nearest place holds, and the height that goes with it.
    let firm = match holds.as_slice() {
        [one] => one.clone(),
        many => format!(
            "{{\"type\": \"max\", \"inputs\": [\n      {}]}}",
            many.join(",\n      ")
        ),
    };
    // Heights are told apart by who holds hardest, last place first.
    let mut level = format!("{}", f64::from(kept[0].from[1]) - 0.5);
    for (k, hold) in kept.iter().zip(&holds).skip(1) {
        let others: Vec<&String> = holds.iter().take_while(|h| *h != hold).collect();
        let rest = match others.as_slice() {
            [one] => (*one).clone(),
            many => format!(
                "{{\"type\": \"max\", \"inputs\": [{}]}}",
                many.iter()
                    .map(|h| h.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        level = format!(
            "{{\"type\": \"select\", \"inputs\": [{{\"type\": \"greater\", \"inputs\": [{hold}, {rest}]}}, {}, {level}]}}",
            f64::from(k.from[1]) - 0.5
        );
    }
    let ease = kept
        .iter()
        .map(|k| f64::from(k.ease.max(1)))
        .fold(f64::MAX, f64::min);
    let mut text = text.to_string();
    let import = |name: &str| format!("{{\"type\": \"import\", \"name\": \"{name}\"}}");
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
    if doc["exports"].is_object() {
        text = graph_source::append_member(&text, "/exports", EXPORT, &firm)?;
        text = graph_source::append_member(&text, "/exports", "kept_height", &level)?;
    } else {
        text = graph_source::append_member(
            &text,
            "",
            "exports",
            &format!("{{\n    \"{EXPORT}\": {firm},\n    \"kept_height\": {level}\n  }}"),
        )?;
    }
    Ok(text)
}
