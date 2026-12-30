//! A `.blockgen` source as the editor sees it: every object is a card with
//! its fields and the cards wired into it, named by the JSON pointer it
//! sits at, and every edit rewrites one value's own bytes, so the rest of
//! the file (order, spacing, unknown fields, how a seed is spelled) stays
//! as the creator wrote it.

use crate::graphgen::parameters;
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

/// A parameter name: letters, digits and `_`, starting with a letter.
fn parameter_name(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `text` with the number at `pointer` turned into a reference to a new
/// parameter `name` whose value is that number, spelled as written. Only
/// the number's bytes and the new entry change, and the graph generates the
/// same cells, so its generator id stays the same.
pub fn expose(text: &str, pointer: &str, name: &str) -> Result<String, String> {
    if !parameter_name(name) {
        return Err(format!(
            "\"{name}\" can't name a parameter: use letters, digits and _, starting with a letter"
        ));
    }
    let source = read(text)?;
    if pointer == "/parameters" || pointer.starts_with("/parameters/") {
        return Err("that is already a parameter's own value".into());
    }
    let span = source
        .spans
        .get(pointer)
        .filter(|s| s.scalar && source.value.pointer(pointer).is_some_and(Value::is_number))
        .ok_or_else(|| {
            format!(
                "{} is not a number in this graph: pick one to expose",
                place(pointer)
            )
        })?;
    let number = &text[span.start..span.end];
    let entry = format!("{}: {{\"value\": {number}}}", Value::from(name));
    let table = source.value.get("parameters");
    if table.is_some_and(|t| t.get(name).is_some()) {
        return Err(format!(
            "a parameter called {name} already exists: pick another name"
        ));
    }
    // Where the entry goes, and what goes there.
    let (at, insert) = match (table, source.spans.get("/parameters")) {
        (Some(Value::Object(members)), Some(table)) => match members
            .keys()
            .map(|k| source.spans[&format!("/parameters/{}", token(k))].end)
            .max()
        {
            // After the member written last, whatever order keys sort in.
            Some(end) => (end, format!(", {entry}")),
            None => (table.start + 1, entry),
        },
        (None, _) => {
            let root = source.spans[""];
            if !source.value.is_object() {
                return Err("a worldgen graph is an object".into());
            }
            let open = root.start + 1;
            let rest = &text[open..root.end - 1];
            let empty = rest.trim().is_empty();
            let comma = if empty { "" } else { "," };
            // Match the indent of the first member when it sits on its own line.
            let line = rest
                .strip_prefix('\n')
                .or_else(|| rest.strip_prefix("\r\n"))
                .filter(|_| !empty);
            match line {
                Some(after) => {
                    let indent: String = after
                        .chars()
                        .take_while(|c| *c == ' ' || *c == '\t')
                        .collect();
                    let newline = if rest.starts_with("\r\n") {
                        "\r\n"
                    } else {
                        "\n"
                    };
                    (
                        open,
                        format!("{newline}{indent}\"parameters\": {{{entry}}}{comma}"),
                    )
                }
                None => (
                    open,
                    format!(
                        "\"parameters\": {{{entry}}}{comma}{}",
                        if empty { "" } else { " " }
                    ),
                ),
            }
        }
        _ => return Err("parameters is an object of named numbers".into()),
    };
    let reference = format!("{{\"parameter\": {}}}", Value::from(name));
    // Splice the later edit first so the earlier offsets hold.
    let mut out = text.to_string();
    let mut edits = [(span.start, span.end, reference), (at, at, insert)];
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    for (start, end, with) in edits {
        out.replace_range(start..end, &with);
    }
    read(&out)?;
    Ok(out)
}

/// The line break and blanks an entry whose value starts at `at` begins its
/// line with, or `None` when others share the line before it.
fn indent_of(text: &str, at: usize) -> Option<&str> {
    let line = text[..at].rfind('\n')?;
    let head = text[line..at].trim_start();
    // A list's item starts its line itself, an object's after its key.
    let alone = head.is_empty()
        || head
            .trim_end()
            .strip_suffix(':')
            .is_some_and(|key| serde_json::from_str::<String>(key.trim_end()).is_ok());
    alone.then(|| &text[line..at - head.len()])
}

/// `text` with `entry` added to the end of the list or object at `pointer`,
/// laid out like its neighbours. Nothing already there moves.
fn append(text: &str, pointer: &str, entry: &str) -> Result<String, String> {
    let source = read(text)?;
    let span = *source
        .spans
        .get(pointer)
        .ok_or_else(|| format!("{} is not in this graph", place(pointer)))?;
    let children: Vec<(usize, usize)> = source
        .spans
        .iter()
        .filter(|(p, _)| {
            p.strip_prefix(pointer)
                .and_then(|rest| rest.strip_prefix('/'))
                .is_some_and(|rest| !rest.contains('/'))
        })
        .map(|(_, s)| (s.start, s.end))
        .collect();
    let (at, insert) = match children.iter().max() {
        Some(&(start, end)) => match indent_of(text, start) {
            Some(indent) => (end, format!(",{indent}{entry}")),
            None => (end, format!(", {entry}")),
        },
        None => (span.start + 1, entry.to_string()),
    };
    let out = format!("{}{insert}{}", &text[..at], &text[at..]);
    read(&out)?;
    Ok(out)
}

/// `text` with `item`, written as JSON, added to the end of the list at
/// `pointer`.
pub fn append_item(text: &str, pointer: &str, item: &str) -> Result<String, String> {
    if !read(text)?
        .value
        .pointer(pointer)
        .is_some_and(Value::is_array)
    {
        return Err(format!("{} is not a list in this graph", place(pointer)));
    }
    append(text, pointer, item)
}

/// `text` with a new member `key`, its value written as JSON, on the object
/// at `pointer`. A key that is already there is refused.
pub fn append_member(text: &str, pointer: &str, key: &str, value: &str) -> Result<String, String> {
    match read(text)?.value.pointer(pointer) {
        Some(Value::Object(map)) if !map.contains_key(key) => {}
        Some(Value::Object(_)) => {
            return Err(format!("{} already has {key}", place(pointer)));
        }
        _ => return Err(format!("{} is not an object in this graph", place(pointer))),
    }
    append(text, pointer, &format!("{}: {value}", Value::from(key)))
}

/// `text` with `before` and `after` put around the value at `pointer`,
/// whose own bytes stay as they are.
pub fn wrap(text: &str, pointer: &str, before: &str, after: &str) -> Result<String, String> {
    let source = read(text)?;
    let span = source
        .spans
        .get(pointer)
        .ok_or_else(|| format!("{} is not in this graph", place(pointer)))?;
    let out = format!(
        "{}{before}{}{after}{}",
        &text[..span.start],
        &text[span.start..span.end],
        &text[span.end..]
    );
    read(&out)?;
    Ok(out)
}

const PROP: &[&str] = &["cuboid", "sphere", "tree", "column", "weighted", "prefab"];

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
    (DENSITY_PORTS.contains(&key) && !(fam == "biome" && matches!(key, "temperature" | "moisture")))
        || (fam == "river" && key == "height")
}

/// What a card at `key` under a `parent` card is: density, material, prop,
/// positions, or a part of the graph's layout (biome, rule, layer, range).
fn family(parent: &str, key: &str, kind: Option<&str>) -> &'static str {
    let typed = |list: &[&str]| kind.is_some_and(|k| list.contains(&k));
    let cataloged = |fam| kind.is_some_and(|k| crate::graph_catalog::find(fam, k).is_some());
    match key {
        "biomes" => return "biome",
        "props" => return "rule",
        "layers" => return "layer",
        "ranges" => return "range",
        "caves" => return "cave",
        "domains" => return "domain",
        "overlays" => return "overlay",
        "structures" => return "structure",
        "rivers" => return "river",
        "pieces" if parent == "structure" => return "piece",
        "climate" if parent == "graph" || parent == "domain" => return "climate",
        "constants" => return "group",
        "prop" => return "prop",
        "positions" | "around" | "cluster" => return "positions",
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
    if parent == "exports" {
        if cataloged("positions") && !cataloged("density") {
            "positions"
        } else {
            "density"
        }
    } else if cataloged("density") && !cataloged("material") && !typed(PROP) {
        "density"
    } else if cataloged("material") && !typed(PROP) {
        "material"
    } else if typed(PROP) {
        "prop"
    } else if cataloged("positions") {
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
    parameters: Option<&'a Map<String, Value>>,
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
                Value::Object(_) if parameters::reference(member).is_some() => {
                    inputs.push(self.parameter(key, member));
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
                            Value::Object(_) if parameters::reference(item).is_some() => {
                                inputs.push(self.parameter(&port, item));
                            }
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

    /// The input a parameter reference makes: wired from the parameter's card,
    /// or naming the parameter that is missing.
    fn parameter(&self, port: &str, member: &Value) -> Value {
        let name = parameters::reference(member).unwrap_or("");
        match self.parameters.filter(|p| p.contains_key(name)) {
            Some(_) => json!({"port": port, "from": format!("/parameters/{}", token(name))}),
            None => json!({"port": port, "missing": name}),
        }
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
    let table = root.get("parameters").and_then(Value::as_object);
    let mut out = Outline {
        exports,
        parameters: table,
        nodes: Vec::new(),
    };
    // Each parameter is a card of its own, labeled with its name.
    let mut listed = Vec::new();
    for (name, spec) in table.into_iter().flatten() {
        let at = format!("/parameters/{}", token(name));
        if let Value::Object(o) = spec {
            out.card(&at, Some(name), "parameter", o);
        }
        listed.push(json!({
            "name": name,
            "path": format!("{at}/value"),
            "value": spec["value"],
            "min": spec["min"],
            "max": spec["max"],
            "unit": spec["unit"].as_str().unwrap_or(""),
            "help": spec["help"].as_str().unwrap_or(""),
        }));
    }
    for (name, tree) in exports.into_iter().flatten() {
        let at = format!("/exports/{}", token(name));
        match tree {
            Value::Object(o) => {
                let kind = o.get("type").and_then(Value::as_str);
                // An offset is in both families: only one moves positions.
                let fam = if o.contains_key("positions") && kind == Some("offset") {
                    "positions"
                } else {
                    family("exports", name, kind)
                };
                out.card(&at, Some(name), fam, o)
            }
            Value::Number(_) => out.literal(&at),
            _ => {}
        }
    }
    let mut top = root.clone();
    top.remove("exports");
    top.remove("parameters");
    out.card("", None, "graph", &top);
    // Literal cards carry their number for display.
    for node in &mut out.nodes {
        if node["literal"] == json!(true) {
            let path = node["id"].as_str().unwrap_or("").to_string();
            node["fields"][0]["value"] =
                source.value.pointer(&path).cloned().unwrap_or(Value::Null);
        }
    }
    json!({"nodes": out.nodes, "parameters": listed})
}

#[cfg(test)]
mod growing {
    use super::*;

    #[test]
    fn new_entries_leave_every_old_byte_where_it_was() {
        let text = "{\n  \"a\": [\n    {\"x\": 1},\n    {\"x\": 2.0} ],\n  \"b\": [1, 2], \"c\": [],\n  \"d\": {}\n}\n";
        assert_eq!(
            append_item(text, "/a", "{\"x\": 3}").unwrap(),
            text.replace("2.0}", "2.0},\n    {\"x\": 3}")
        );
        assert_eq!(
            append_item(text, "/b", "3").unwrap(),
            text.replace("[1, 2]", "[1, 2, 3]")
        );
        assert_eq!(
            append_item(text, "/c", "9").unwrap(),
            text.replace("[]", "[9]")
        );
        assert_eq!(
            append_member(text, "/d", "k", "true").unwrap(),
            text.replace("{}", "{\"k\": true}")
        );
        assert_eq!(
            append_member(text, "", "e", "5").unwrap(),
            text.replace("{}", "{},\n  \"e\": 5")
        );
        assert_eq!(
            append_member(text, "/a/0", "y", "[4]").unwrap(),
            text.replace("\"x\": 1", "\"x\": 1, \"y\": [4]")
        );
        assert_eq!(
            wrap(text, "/a/1/x", "{\"parameter\": ", "}").unwrap(),
            text.replace("2.0", "{\"parameter\": 2.0}")
        );
        assert!(
            append_member(text, "/a/0", "x", "1")
                .unwrap_err()
                .contains("already has x")
        );
        assert!(
            append_item(text, "/d", "1")
                .unwrap_err()
                .contains("not a list")
        );
        assert!(append_item(text, "/b", "}").is_err());
        assert!(wrap(text, "/nowhere", "", "").is_err());
    }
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
    fn domains_outline_as_cards_holding_their_own_climate_and_biomes() {
        let text = r#"{"version": 2, "domains": [{"name": "island", "priority": 1,
            "climate": {"temperature": {"type": "x"}, "moisture": 0},
            "biomes": [{"name": "frost", "terrain": 1, "materials": "stone"}]}]}"#;
        let o = outline(&read(text).unwrap());
        assert_eq!(node(&o, "/domains/0")["family"], "domain");
        assert_eq!(node(&o, "/domains/0/climate")["family"], "climate");
        assert_eq!(
            node(&o, "/domains/0/climate/temperature")["family"],
            "density"
        );
        assert_eq!(node(&o, "/domains/0/biomes/0")["family"], "biome");
        let text = r#"{"version": 2, "climate": {"temperature": 0, "moisture": 0},
            "surface": {"type": "x"},
            "overlays": [{"name": "snow", "altitude": [72, null], "materials": "snow"}],
            "biomes": [{"name": "a", "terrain": 1, "materials": "stone"}]}"#;
        let o = outline(&read(text).unwrap());
        assert_eq!(node(&o, "/overlays/0")["family"], "overlay");
        assert_eq!(node(&o, "/surface")["family"], "density");
        let text = r#"{"version": 2, "climate": {"temperature": 0, "moisture": 0},
            "biomes": [{"name": "a", "terrain": 1, "materials": "stone"}],
            "structures": [{"name": "tower", "spacing": 64, "y": [0, 0],
              "pieces": [{"type": "box", "from": [0, 0, 0], "to": [1, 1, 1], "material": "stone"}]}]}"#;
        let o = outline(&read(text).unwrap());
        assert_eq!(node(&o, "/structures/0")["family"], "structure");
        assert_eq!(node(&o, "/structures/0/pieces/0")["family"], "piece");
        let text = r#"{"version": 2, "climate": {"temperature": 0, "moisture": 0},
            "biomes": [{"name": "a", "terrain": 1, "materials": "stone"}],
            "rivers": [{"height": {"type": "x"}, "sea": 0}]}"#;
        let o = outline(&read(text).unwrap());
        assert_eq!(node(&o, "/rivers/0")["family"], "river");
        assert_eq!(node(&o, "/rivers/0/height")["family"], "density");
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

    #[test]
    fn exposing_a_number_adds_a_parameter_and_keeps_the_rest() {
        let text = "{\n  \"exports\": {\"h\": {\"type\": \"noise2d\", \"scale\": 40.0}},\n  \"biomes\": []\n}";
        let out = expose(text, "/exports/h/scale", "width").unwrap();
        assert_eq!(
            out,
            "{\n  \"parameters\": {\"width\": {\"value\": 40.0}},\n  \"exports\": {\"h\": {\"type\": \"noise2d\", \"scale\": {\"parameter\": \"width\"}}},\n  \"biomes\": []\n}"
        );
        // A second goes after the first, and the outline wires both.
        let text = r#"{"parameters": {"a": {"value": 1}}, "c": {"type": "sum", "inputs": [2, 3]}}"#;
        let two = expose(text, "/c/inputs/1", "b").unwrap();
        assert_eq!(
            two,
            r#"{"parameters": {"a": {"value": 1}, "b": {"value": 3}}, "c": {"type": "sum", "inputs": [2, {"parameter": "b"}]}}"#
        );
        let o = outline(&read(&two).unwrap());
        assert_eq!(node(&o, "/parameters/b")["label"], "b");
        assert_eq!(node(&o, "/parameters/b")["family"], "parameter");
        assert_eq!(
            node(&o, "/c")["inputs"][1],
            json!({"port": "inputs.1", "from": "/parameters/b"})
        );
        assert_eq!(o["parameters"][1]["path"], "/parameters/b/value");
        // The root card doesn't list the parameters as its own values.
        assert!(
            node(&o, "")["inputs"]
                .as_array()
                .unwrap()
                .iter()
                .all(|i| i["port"] != "parameters")
        );
        // The entry goes after the member written last, not the last by name.
        assert_eq!(
            expose(
                r#"{"parameters": {"z": {"value": 1}, "a": {"value": 2}}, "v": 5}"#,
                "/v",
                "m"
            )
            .unwrap(),
            r#"{"parameters": {"z": {"value": 1}, "a": {"value": 2}, "m": {"value": 5}}, "v": {"parameter": "m"}}"#
        );
        // An empty table takes the entry too.
        assert_eq!(
            expose(r#"{"parameters": {}, "v": 5}"#, "/v", "v").unwrap(),
            r#"{"parameters": {"v": {"value": 5}}, "v": {"parameter": "v"}}"#
        );
        // A reference to a missing parameter is named on its card.
        let o =
            outline(&read(r#"{"c": {"type": "abs", "input": {"parameter": "gone"}}}"#).unwrap());
        assert_eq!(
            node(&o, "/c")["inputs"][0],
            json!({"port": "input", "missing": "gone"})
        );
        // Refusals: a parameter's own value, a word, a name in use, a bad name.
        assert!(expose(&two, "/parameters/a/value", "z").is_err());
        assert!(expose(&two, "/c/type", "z").is_err());
        assert!(expose(&two, "/c/inputs/0", "a").is_err());
        assert!(expose(&two, "/c/inputs/0", "_x").is_err());
    }
}
