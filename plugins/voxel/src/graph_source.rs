//! A `.blockgen` source as the editor sees it: every object is a card with
//! its fields and the cards wired into it, named by the JSON pointer it
//! sits at, and every edit rewrites one value's own bytes, so the rest of
//! the file (order, spacing, unknown fields, how a seed is spelled) stays
//! as the creator wrote it.

use blockloom_plugin_sdk::serde_json::{self, Map, Value, json};
use std::collections::BTreeMap;

/// Where a value sits in the source, in bytes, and whether it is a scalar
/// an edit may replace.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    start: usize,
    end: usize,
    scalar: bool,
}

/// The parsed document and the span of every value in it, by pointer.
pub struct Source {
    pub value: Value,
    spans: BTreeMap<String, Span>,
}

/// `~` and `/` escaped as a JSON pointer token (RFC 6901).
fn token(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// The top, named the way a creator reads it.
fn place(pointer: &str) -> String {
    if pointer.is_empty() {
        "the top level".into()
    } else {
        pointer.to_string()
    }
}

struct Scan<'a> {
    text: &'a str,
    at: usize,
    spans: BTreeMap<String, Span>,
}

impl Scan<'_> {
    fn blank(&mut self) {
        let bytes = self.text.as_bytes();
        while self.at < bytes.len() && matches!(bytes[self.at], b' ' | b'\t' | b'\n' | b'\r') {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    /// One string, decoded; `at` ends past its closing quote.
    fn string(&mut self) -> Result<String, String> {
        let start = self.at;
        let bytes = self.text.as_bytes();
        self.at += 1;
        while self.at < bytes.len() {
            match bytes[self.at] {
                b'\\' => self.at += 2,
                b'"' => {
                    self.at += 1;
                    return serde_json::from_str(&self.text[start..self.at])
                        .map_err(|e| e.to_string());
                }
                _ => self.at += 1,
            }
        }
        Err("a string never closes".into())
    }

    fn value(&mut self, pointer: String) -> Result<(), String> {
        self.blank();
        let start = self.at;
        let scalar = match self.peek().ok_or("the file ends early")? {
            b'{' => {
                self.at += 1;
                let mut seen = BTreeMap::new();
                self.blank();
                if self.peek() == Some(b'}') {
                    self.at += 1;
                } else {
                    loop {
                        self.blank();
                        if self.peek() != Some(b'"') {
                            return Err("a key is a string".into());
                        }
                        let key = self.string()?;
                        if seen.insert(key.clone(), ()).is_some() {
                            return Err(format!("{} names {key} twice: keep one", place(&pointer)));
                        }
                        self.blank();
                        if self.peek() != Some(b':') {
                            return Err("a key is followed by :".into());
                        }
                        self.at += 1;
                        self.value(format!("{pointer}/{}", token(&key)))?;
                        self.blank();
                        match self.peek() {
                            Some(b',') => self.at += 1,
                            Some(b'}') => {
                                self.at += 1;
                                break;
                            }
                            _ => return Err("members are separated by commas".into()),
                        }
                    }
                }
                false
            }
            b'[' => {
                self.at += 1;
                self.blank();
                if self.peek() == Some(b']') {
                    self.at += 1;
                } else {
                    let mut n = 0;
                    loop {
                        self.value(format!("{pointer}/{n}"))?;
                        n += 1;
                        self.blank();
                        match self.peek() {
                            Some(b',') => self.at += 1,
                            Some(b']') => {
                                self.at += 1;
                                break;
                            }
                            _ => return Err("items are separated by commas".into()),
                        }
                    }
                }
                false
            }
            b'"' => {
                self.string()?;
                true
            }
            _ => {
                let bytes = self.text.as_bytes();
                while self.at < bytes.len()
                    && !matches!(
                        bytes[self.at],
                        b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r'
                    )
                {
                    self.at += 1;
                }
                true
            }
        };
        let end = self.at;
        self.spans.insert(pointer, Span { start, end, scalar });
        Ok(())
    }
}

/// Parse `text`, refusing what JSON readers disagree on (a key given twice).
pub fn read(text: &str) -> Result<Source, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| format!("not a worldgen graph ({e})"))?;
    let mut scan = Scan {
        text,
        at: 0,
        spans: BTreeMap::new(),
    };
    scan.value(String::new())
        .map_err(|e| format!("not a worldgen graph ({e})"))?;
    Ok(Source {
        value,
        spans: scan.spans,
    })
}

/// `text` with the scalar at `pointer` set to `value`. Only that value's
/// bytes change; setting what is already there returns `text` unchanged.
pub fn set(text: &str, pointer: &str, value: &Value) -> Result<String, String> {
    if value.is_object() || value.is_array() {
        return Err("set one number, word or switch at a time".into());
    }
    let source = read(text)?;
    let span = source
        .spans
        .get(pointer)
        .filter(|s| s.scalar)
        .ok_or_else(|| {
            format!(
                "{} is not a value in this graph: pick a number, word or switch",
                place(pointer)
            )
        })?;
    if source.value.pointer(pointer) == Some(value) {
        return Ok(text.to_string());
    }
    let spelled = serde_json::to_string(value).map_err(|e| e.to_string())?;
    Ok(format!(
        "{}{spelled}{}",
        &text[..span.start],
        &text[span.end..]
    ))
}

const DENSITY: &[&str] = &[
    "constant",
    "x",
    "y",
    "z",
    "base_height",
    "noise2d",
    "noise3d",
    "cell2d",
    "sum",
    "multiply",
    "min",
    "max",
    "abs",
    "pow",
    "clamp",
    "normalize",
    "curve",
    "select",
    "less",
    "greater",
    "mix",
    "scale",
    "offset",
    "y_override",
    "warp",
    "import",
];
const MATERIAL: &[&str] = &[
    "constant",
    "queue",
    "solidity",
    "depth",
    "range",
    "horizontal",
    "weighted",
];
const PROP: &[&str] = &["cuboid", "sphere", "tree", "column", "weighted"];
const POSITIONS: &[&str] = &["grid", "triangular", "list"];

/// Keys whose value is a density: a number there is a constant card.
const DENSITY_PORTS: &[&str] = &[
    "inputs",
    "input",
    "terrain",
    "biome_map",
    "density",
    "where",
    "temperature",
    "moisture",
];

/// Whether `key` on a `fam` card holds a density. A biome's temperature
/// and moisture are climate ranges, not densities.
fn density_port(fam: &str, key: &str) -> bool {
    DENSITY_PORTS.contains(&key) && !(fam == "biome" && matches!(key, "temperature" | "moisture"))
}

/// What a card at `key` under a `parent` card is: density, material, prop,
/// positions, or a part of the graph's layout (biome, rule, layer, range).
fn family(parent: &str, key: &str, kind: Option<&str>) -> &'static str {
    let typed = |list: &[&str]| kind.is_some_and(|k| list.contains(&k));
    match key {
        "biomes" => return "biome",
        "props" => return "rule",
        "layers" => return "layer",
        "ranges" => return "range",
        "caves" => return "cave",
        "climate" if parent == "graph" => return "climate",
        "constants" => return "group",
        "prop" => return "prop",
        "positions" => return "positions",
        "materials" | "solid" | "empty" | "queue" | "material" => return "material",
        k if DENSITY_PORTS.contains(&k) => return "density",
        "entries" if parent == "material" || parent == "prop" => {
            return if parent == "material" {
                "material"
            } else {
                "prop"
            };
        }
        _ => {}
    }
    if parent == "exports" || typed(DENSITY) && !typed(MATERIAL) && !typed(PROP) {
        "density"
    } else if typed(MATERIAL) && !typed(PROP) {
        "material"
    } else if typed(PROP) {
        "prop"
    } else if typed(POSITIONS) {
        "positions"
    } else {
        "group"
    }
}

/// Holds a card's own values, not cards: scalars and lists of scalars.
fn plain(v: &Value) -> bool {
    match v {
        Value::Object(_) => false,
        Value::Array(items) => items.iter().all(plain),
        _ => true,
    }
}

struct Outline<'a> {
    exports: Option<&'a Map<String, Value>>,
    nodes: Vec<Value>,
}

impl Outline<'_> {
    /// Add the card for the object at `pointer` and everything under it.
    fn card(
        &mut self,
        pointer: &str,
        label: Option<&str>,
        fam: &'static str,
        v: &Map<String, Value>,
    ) {
        let kind = v.get("type").and_then(Value::as_str);
        let mut fields = Vec::new();
        let mut inputs = Vec::new();
        for (key, member) in v {
            if key == "type" {
                continue;
            }
            let at = format!("{pointer}/{}", token(key));
            let child_family = |kind| family(fam, key, kind);
            match member {
                Value::Number(_) if density_port(fam, key) => {
                    self.literal(&at);
                    inputs.push(json!({"port": key, "from": at}));
                }
                Value::Object(o) => {
                    let f = child_family(o.get("type").and_then(Value::as_str));
                    self.card(&at, None, f, o);
                    inputs.push(json!({"port": key, "from": at}));
                }
                Value::Array(items) if !plain(member) || density_port(fam, key) => {
                    for (n, item) in items.iter().enumerate() {
                        let at = format!("{at}/{n}");
                        let port = format!("{key}.{n}");
                        match item {
                            Value::Object(o) => {
                                let f = child_family(o.get("type").and_then(Value::as_str));
                                self.card(&at, None, f, o);
                                inputs.push(json!({"port": port, "from": at}));
                            }
                            Value::Number(_) if density_port(fam, key) => {
                                self.literal(&at);
                                inputs.push(json!({"port": port, "from": at}));
                            }
                            _ => fields.push(json!({"name": port, "path": at, "value": item})),
                        }
                    }
                }
                _ => fields.push(json!({"name": key, "path": at, "value": member})),
            }
        }
        // An import is wired to the export it copies, when there is one.
        if kind == Some("import") {
            let name = v.get("name").and_then(Value::as_str).unwrap_or("");
            match self.exports.filter(|e| e.contains_key(name)) {
                Some(_) => inputs
                    .push(json!({"port": "import", "from": format!("/exports/{}", token(name))})),
                None => inputs.push(json!({"port": "import", "missing": name})),
            }
        }
        let mut card = json!({
            "id": pointer,
            "type": kind.unwrap_or(fam),
            "family": fam,
            "fields": fields,
            "inputs": inputs,
        });
        if let Some(label) = label {
            card["label"] = json!(label);
        }
        self.nodes.push(card);
    }

    /// A bare number standing in for a density: a constant card whose one
    /// field is the number itself.
    fn literal(&mut self, pointer: &str) {
        self.nodes.push(json!({
            "id": pointer,
            "type": "constant",
            "family": "density",
            "literal": true,
            "fields": [{"name": "value", "path": pointer}],
            "inputs": [],
        }));
    }
}

/// Every card of the graph, children before the cards they feed. The root
/// card is `""`; each export is a card of its own, labeled with its name,
/// that the imports of it are wired from.
pub fn outline(source: &Source) -> Value {
    let Some(root) = source.value.as_object() else {
        return json!({"nodes": []});
    };
    let exports = root.get("exports").and_then(Value::as_object);
    let mut out = Outline {
        exports,
        nodes: Vec::new(),
    };
    for (name, tree) in exports.into_iter().flatten() {
        let at = format!("/exports/{}", token(name));
        match tree {
            Value::Object(o) => out.card(&at, Some(name), "density", o),
            Value::Number(_) => out.literal(&at),
            _ => {}
        }
    }
    let mut top = root.clone();
    top.remove("exports");
    out.card("", None, "graph", &top);
    // Literal cards carry their number for display.
    for node in &mut out.nodes {
        if node["literal"] == json!(true) {
            let path = node["id"].as_str().unwrap_or("").to_string();
            node["fields"][0]["value"] =
                source.value.pointer(&path).cloned().unwrap_or(Value::Null);
        }
    }
    json!({"nodes": out.nodes})
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../samples/mini-survival/assets/worlds/survival.blockgen");

    fn node<'a>(o: &'a Value, id: &str) -> &'a Value {
        o["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap_or_else(|| panic!("no card {id}"))
    }

    #[test]
    fn setting_a_value_rewrites_only_its_bytes() {
        let text = "{\"constants\": {\"base\":  22 },\n  \"x_note\": \"kept\", \"seed\": 1.0}";
        // The same value leaves the file byte for byte.
        assert_eq!(set(text, "/constants/base", &json!(22)).unwrap(), text);
        let changed = set(text, "/constants/base", &json!(23)).unwrap();
        assert_eq!(
            changed,
            "{\"constants\": {\"base\":  23 },\n  \"x_note\": \"kept\", \"seed\": 1.0}"
        );
        // A seed spelled 1.0 keeps its spelling when something else changes.
        assert!(changed.contains("\"seed\": 1.0"));
        let word = set(text, "/x_note", &json!("a \"quoted\" word")).unwrap();
        assert_eq!(read(&word).unwrap().value["x_note"], "a \"quoted\" word");
    }

    #[test]
    fn set_refuses_containers_missing_values_and_doubled_keys() {
        let text = r#"{"constants": {"base": 22}, "biomes": [1, 2]}"#;
        assert!(
            set(text, "/constants", &json!(1))
                .unwrap_err()
                .contains("not a value")
        );
        assert!(
            set(text, "/nothing", &json!(1))
                .unwrap_err()
                .contains("not a value")
        );
        assert!(
            set(text, "/biomes/0", &json!([1]))
                .unwrap_err()
                .contains("one number")
        );
        assert_eq!(
            set(text, "/biomes/1", &json!(5)).unwrap(),
            r#"{"constants": {"base": 22}, "biomes": [1, 5]}"#
        );
        let twice = read(r#"{"a": {"b": 1, "b": 2}}"#).err().unwrap();
        assert!(twice.contains("/a names b twice"), "{twice}");
        // Pointer escapes: a key holding / or ~.
        let odd = r#"{"constants": {"a/b": 1, "c~d": 2}}"#;
        assert_eq!(
            set(odd, "/constants/a~1b", &json!(3)).unwrap(),
            r#"{"constants": {"a/b": 3, "c~d": 2}}"#
        );
        assert!(
            set(odd, "/constants/c~0d", &json!(4))
                .unwrap()
                .contains("\"c~d\": 4")
        );
    }

    #[test]
    fn the_sample_outlines_as_cards_wired_by_pointer() {
        let source = read(SAMPLE).unwrap();
        let o = outline(&source);
        // Every card id points at a value in the file.
        for n in o["nodes"].as_array().unwrap() {
            let id = n["id"].as_str().unwrap();
            assert!(source.value.pointer(id).is_some(), "{id}");
            for field in n["fields"].as_array().unwrap() {
                let path = field["path"].as_str().unwrap();
                assert_eq!(source.value.pointer(path), Some(&field["value"]), "{path}");
            }
            for input in n["inputs"].as_array().unwrap() {
                if let Some(from) = input["from"].as_str() {
                    // Children come before the cards they feed.
                    let order = |id: &str| {
                        o["nodes"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .position(|n| n["id"] == id)
                    };
                    assert!(order(from) < order(id), "{from} before {id}");
                }
            }
        }
        let root = node(&o, "");
        assert_eq!(root["family"], "graph");
        // Each import is wired from its export, which is a labeled card.
        let hills = node(&o, "/exports/hills");
        assert_eq!(hills["label"], "hills");
        assert_eq!(hills["family"], "density");
        let imports: Vec<_> = o["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["type"] == "import")
            .collect();
        assert_eq!(imports.len(), 4, "both biomes import hills and ground");
        for i in imports {
            let fields = i["fields"].as_array().unwrap();
            let name = fields.iter().find(|f| f["name"] == "name").unwrap()["value"]
                .as_str()
                .unwrap();
            assert_eq!(i["inputs"][0]["from"], format!("/exports/{name}"));
        }
        // Biomes, their terrain and materials are cards of the right family.
        let biome = node(&o, "/biomes/0");
        assert_eq!(biome["family"], "biome");
        assert_eq!(node(&o, "/biomes/0/terrain")["family"], "density");
        assert_eq!(node(&o, "/biomes/0/materials")["family"], "material");
    }

    #[test]
    fn bare_numbers_in_density_inputs_are_constant_cards() {
        let text = r#"{"biomes": [{"name": "a", "terrain": {"type": "sum", "inputs": [{"type": "y"}, -4]},
            "materials": "stone"}], "exports": {"k": 3}}"#;
        let o = outline(&read(text).unwrap());
        let four = node(&o, "/biomes/0/terrain/inputs/1");
        assert_eq!(four["type"], "constant");
        assert_eq!(four["literal"], true);
        assert_eq!(four["fields"][0]["value"], -4);
        assert_eq!(node(&o, "/exports/k")["fields"][0]["value"], 3);
        let sum = node(&o, "/biomes/0/terrain");
        let ports: Vec<_> = sum["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["port"].clone())
            .collect();
        assert_eq!(ports, [json!("inputs.0"), json!("inputs.1")]);
        // A block name is a field, not a card.
        let biome = node(&o, "/biomes/0");
        assert!(
            biome["fields"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["name"] == "materials" && f["value"] == "stone")
        );
        // An import of a missing export says which name it misses.
        let broken = r#"{"biomes": [{"name": "a", "terrain": {"type": "import", "name": "gone"}, "materials": "stone"}]}"#;
        let o = outline(&read(broken).unwrap());
        assert_eq!(
            node(&o, "/biomes/0/terrain")["inputs"][0]["missing"],
            "gone"
        );
    }
}
