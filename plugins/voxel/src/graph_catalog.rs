//! The typed catalog of worldgen nodes, and the checks an editor runs on a
//! draft with it: every problem named by code and JSON pointer with a fix.

use blockloom_plugin_sdk::serde_json::{Value, json};

use crate::graph_source;

/// What a param holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Number,
    Whole,
    Switch,
    /// A name or a number, hashed with the world seed.
    Seed,
    /// One of the listed words.
    Choice(&'static [&'static str]),
    /// One number for all axes, or `[x, y, z]`.
    Triple,
    /// `[[in, out], ...]`; bounds count the points.
    Points,
    /// `[[x, z], ...]` or `[[x, y, z], ...]` in whole cells.
    Places,
    /// A block name, or `air`.
    Block,
    /// The name of an entry in `constants`.
    Constant,
    /// The name of an entry in `exports`.
    Export,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Number => "number",
            Kind::Whole => "whole",
            Kind::Switch => "switch",
            Kind::Seed => "seed",
            Kind::Choice(_) => "choice",
            Kind::Triple => "triple",
            Kind::Points => "points",
            Kind::Places => "places",
            Kind::Block => "block",
            Kind::Constant => "constant",
            Kind::Export => "export",
        }
    }
}

pub struct Param {
    pub name: &'static str,
    pub kind: Kind,
    /// As JSON text; `None` when the node needs it.
    pub default: Option<&'static str>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// The minimum itself is out.
    pub open_min: bool,
    /// Out of bounds is refused; otherwise it is clamped.
    pub strict: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arity {
    One,
    Optional,
    Exactly(usize),
    /// One or more, in order.
    Ordered,
}

pub struct Port {
    pub name: &'static str,
    /// The family each item is: density, material, or a part.
    pub family: &'static str,
    pub arity: Arity,
}

pub struct Node {
    pub family: &'static str,
    pub id: &'static str,
    pub ports: &'static [Port],
    pub params: &'static [Param],
}

const fn p(name: &'static str, kind: Kind, default: Option<&'static str>) -> Param {
    Param {
        name,
        kind,
        default,
        min: None,
        max: None,
        open_min: false,
        strict: false,
    }
}

const fn bounded(
    name: &'static str,
    kind: Kind,
    default: Option<&'static str>,
    min: f64,
    max: Option<f64>,
    strict: bool,
) -> Param {
    Param {
        name,
        kind,
        default,
        min: Some(min),
        max,
        open_min: false,
        strict,
    }
}

const fn above(name: &'static str, default: &'static str, strict: bool) -> Param {
    Param {
        name,
        kind: Kind::Number,
        default: Some(default),
        min: Some(0.0),
        max: None,
        open_min: true,
        strict,
    }
}

const fn port(name: &'static str, family: &'static str, arity: Arity) -> Port {
    Port {
        name,
        family,
        arity,
    }
}

const D: &str = "density";
const M: &str = "material";
const PART: &str = "part";
const Q: &str = "positions";
const POINTS: Port = port("positions", Q, Arity::One);
const FIELD: Port = port("density", D, Arity::One);
const ONE: &[Port] = &[port("inputs", D, Arity::One)];
const MANY: &[Port] = &[port("inputs", D, Arity::Ordered)];
const SEED: Param = p("seed", Kind::Seed, Some("\"default\""));
const FBM: &[Param] = &[
    above("scale", "64", true),
    bounded("octaves", Kind::Number, Some("1"), 1.0, Some(8.0), true),
    p("persistence", Kind::Number, Some("0.5")),
    p("lacunarity", Kind::Number, Some("2")),
    SEED,
];

const LATTICE: &[Param] = &[
    bounded("spacing", Kind::Number, Some("16"), 1.0, Some(4096.0), true),
    bounded("jitter", Kind::Number, Some("0"), 0.0, Some(1.0), false),
    SEED,
];

const fn node(
    family: &'static str,
    id: &'static str,
    ports: &'static [Port],
    params: &'static [Param],
) -> Node {
    Node {
        family,
        id,
        ports,
        params,
    }
}

/// Every density node, material provider, positions provider and part, as
/// graphgen reads them.
pub const NODES: &[Node] = &[
    node(D, "constant", &[], &[p("value", Kind::Number, Some("0"))]),
    node(D, "x", &[], &[]),
    node(D, "y", &[], &[]),
    node(D, "z", &[], &[]),
    node(
        D,
        "base_height",
        &[],
        &[
            p("name", Kind::Constant, Some("\"base\"")),
            p("distance", Kind::Switch, Some("true")),
        ],
    ),
    node(D, "noise2d", &[], FBM),
    node(D, "noise3d", &[], FBM),
    node(
        D,
        "cell2d",
        &[],
        &[
            above("scale", "64", false),
            bounded("jitter", Kind::Number, Some("1"), 0.0, Some(1.0), false),
            SEED,
            p(
                "returns",
                Kind::Choice(&["distance", "value"]),
                Some("\"distance\""),
            ),
        ],
    ),
    node(D, "sum", MANY, &[]),
    node(D, "multiply", MANY, &[]),
    node(D, "min", MANY, &[]),
    node(D, "max", MANY, &[]),
    node(D, "abs", ONE, &[]),
    node(D, "pow", ONE, &[p("exponent", Kind::Number, Some("2"))]),
    node(
        D,
        "clamp",
        ONE,
        &[
            p("min", Kind::Number, Some("-1")),
            p("max", Kind::Number, Some("1")),
        ],
    ),
    node(
        D,
        "normalize",
        ONE,
        &[
            p("from_min", Kind::Number, Some("-1")),
            p("from_max", Kind::Number, Some("1")),
            p("to_min", Kind::Number, Some("0")),
            p("to_max", Kind::Number, Some("1")),
        ],
    ),
    node(
        D,
        "curve",
        ONE,
        &[bounded("points", Kind::Points, None, 2.0, Some(32.0), true)],
    ),
    node(D, "select", &[port("inputs", D, Arity::Exactly(3))], &[]),
    node(D, "less", &[port("inputs", D, Arity::Exactly(2))], &[]),
    node(D, "greater", &[port("inputs", D, Arity::Exactly(2))], &[]),
    node(D, "mix", &[port("inputs", D, Arity::Exactly(3))], &[]),
    node(D, "scale", ONE, &[p("scale", Kind::Triple, Some("1"))]),
    node(D, "offset", ONE, &[p("offset", Kind::Triple, Some("0"))]),
    node(D, "y_override", ONE, &[p("value", Kind::Number, Some("0"))]),
    node(D, "warp", ONE, {
        const WARP: &[Param] = &[
            above("scale", "64", true),
            bounded("octaves", Kind::Number, Some("1"), 1.0, Some(8.0), true),
            p("persistence", Kind::Number, Some("0.5")),
            p("lacunarity", Kind::Number, Some("2")),
            SEED,
            p("strength", Kind::Number, Some("8")),
        ];
        WARP
    }),
    node(D, "white_noise", &[], &[SEED]),
    node(D, "distance", &[], &[]),
    node(
        D,
        "corridor",
        &[],
        &[
            p("points", Kind::Places, None),
            bounded("width", Kind::Number, Some("3"), 1.0, Some(256.0), true),
            bounded("fade", Kind::Number, Some("6"), 0.0, Some(256.0), true),
            p(
                "returns",
                Kind::Choice(&["weight", "height"]),
                Some("\"weight\""),
            ),
        ],
    ),
    node(
        D,
        "anchor",
        ONE,
        &[p("reversed", Kind::Switch, Some("false"))],
    ),
    node(
        D,
        "positions_cell",
        &[POINTS, port("density", D, Arity::Optional)],
        &[
            Param {
                max: Some(4096.0),
                ..above("max_distance", "64", true)
            },
            p(
                "returns",
                Kind::Choice(&[
                    "distance",
                    "distance2",
                    "distance2_sub",
                    "cell_value",
                    "density",
                ]),
                Some("\"distance\""),
            ),
            p("default", Kind::Number, None),
            p("flat", Kind::Switch, Some("false")),
        ],
    ),
    node(D, "import", &[], &[p("name", Kind::Export, None)]),
    node(Q, "grid", &[], LATTICE),
    node(Q, "triangular", &[], LATTICE),
    node(Q, "list", &[], &[p("points", Kind::Places, None)]),
    node(
        Q,
        "jitter",
        &[POINTS],
        &[p("magnitude", Kind::Triple, Some("0")), SEED],
    ),
    node(
        Q,
        "offset",
        &[POINTS],
        &[p("offset", Kind::Triple, Some("0"))],
    ),
    node(
        Q,
        "clusters",
        &[
            port("around", Q, Arity::One),
            port("cluster", Q, Arity::One),
        ],
        &[bounded(
            "reach",
            Kind::Number,
            Some("64"),
            1.0,
            Some(4096.0),
            true,
        )],
    ),
    node(
        Q,
        "field",
        &[POINTS, FIELD],
        &[p("min", Kind::Number, None), p("max", Kind::Number, None)],
    ),
    node(Q, "occurrence", &[POINTS, FIELD], &[SEED]),
    node(Q, "union", &[port("positions", Q, Arity::Ordered)], &[]),
    node(Q, "import", &[], &[p("name", Kind::Export, None)]),
    node(M, "constant", &[], &[p("material", Kind::Block, None)]),
    node(M, "queue", &[port("queue", M, Arity::Ordered)], &[]),
    node(
        M,
        "solidity",
        &[
            port("solid", M, Arity::Optional),
            port("empty", M, Arity::Optional),
        ],
        &[],
    ),
    node(
        M,
        "depth",
        &[port("layers", "layer", Arity::Ordered)],
        &[
            p("min_space", Kind::Number, Some("0")),
            p(
                "from",
                Kind::Choice(&["surface", "ceiling"]),
                Some("\"surface\""),
            ),
        ],
    ),
    node(
        M,
        "range",
        &[
            port("density", D, Arity::One),
            port("ranges", "range", Arity::Ordered),
        ],
        &[],
    ),
    node(
        M,
        "horizontal",
        &[port("material", M, Arity::One)],
        &[
            p("base", Kind::Constant, None),
            p("bottom", Kind::Number, None),
            p("top", Kind::Number, None),
        ],
    ),
    node(
        M,
        "weighted",
        &[port("entries", "entry", Arity::Ordered)],
        &[SEED],
    ),
    node(
        PART,
        "layer",
        &[port("material", M, Arity::One)],
        &[bounded(
            "thickness",
            Kind::Whole,
            None,
            1.0,
            Some(256.0),
            true,
        )],
    ),
    node(
        PART,
        "range",
        &[port("material", M, Arity::One)],
        &[p("from", Kind::Number, None), p("to", Kind::Number, None)],
    ),
    node(
        PART,
        "entry",
        &[port("material", M, Arity::One)],
        &[bounded("weight", Kind::Number, Some("1"), 0.0, None, false)],
    ),
];

/// The node of `family` called `id`.
pub fn find(family: &str, id: &str) -> Option<&'static Node> {
    NODES.iter().find(|n| n.family == family && n.id == id)
}

/// The catalog as the editor reads it, ids qualified by plugin.
pub fn to_json() -> Value {
    let nodes: Vec<Value> = NODES
        .iter()
        .map(|n| {
            json!({
                "id": format!("voxel:{}", n.id),
                "type": n.id,
                "family": n.family,
                "ports": n.ports.iter().map(|p| json!({
                    "name": p.name,
                    "family": p.family,
                    "arity": match p.arity {
                        Arity::One => json!("one"),
                        Arity::Optional => json!("optional"),
                        Arity::Exactly(n) => json!(n),
                        Arity::Ordered => json!("variadic_ordered"),
                    },
                })).collect::<Vec<_>>(),
                "params": n.params.iter().map(|p| {
                    let mut out = json!({
                        "name": p.name,
                        "type": p.kind.name(),
                        "default": p.default.map(|d| blockloom_plugin_sdk::serde_json::from_str::<Value>(d).unwrap_or(Value::Null)),
                        "min": p.min,
                        "max": p.max,
                        "open_min": p.open_min,
                        "strict": p.strict,
                    });
                    if let Kind::Choice(words) = p.kind {
                        out["options"] = json!(words);
                    }
                    out
                }).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({"nodes": nodes})
}

/// One problem in a draft.
fn problem(code: &str, error: bool, path: &str, message: String, fix: String) -> Value {
    json!({
        "code": code,
        "severity": if error { "error" } else { "warning" },
        "path": path,
        "message": message,
        "fix": fix,
    })
}

/// Fields that name blocks, on any card.
const BLOCK_FIELDS: &[&str] = &["material", "materials", "solid", "empty", "queue"];

/// Which catalog node a card is: its type, or for an untyped item of a
/// list, the part that list holds.
fn node_of(card: &Value) -> Option<(&'static str, &str)> {
    let fam = card["family"].as_str()?;
    let kind = card["type"].as_str()?;
    let id = card["id"].as_str()?;
    if kind != fam {
        let fam = match fam {
            "density" => D,
            "material" => M,
            "positions" => Q,
            _ => return None,
        };
        return Some((fam, kind));
    }
    let list = id.rsplit('/').nth(1)?;
    match list {
        "layers" => Some((PART, "layer")),
        "ranges" => Some((PART, "range")),
        "entries" if fam == "material" => Some((PART, "entry")),
        _ => None,
    }
}

fn family_name(fam: &str) -> &str {
    match fam {
        "density" => "density node",
        "material" => "material provider",
        "positions" => "positions provider",
        _ => "part",
    }
}

/// Whether `value` fits `kind`, and if not, what it should be.
fn mistyped(kind: Kind, value: &Value) -> Option<String> {
    let ok = match kind {
        Kind::Number => value.as_f64().is_some_and(f64::is_finite),
        Kind::Whole => value.as_i64().is_some(),
        Kind::Switch => value.is_boolean(),
        Kind::Seed => value.is_string() || value.is_number(),
        Kind::Choice(_) | Kind::Block | Kind::Constant | Kind::Export => value.is_string(),
        Kind::Triple => {
            value.is_number()
                || value
                    .as_array()
                    .is_some_and(|a| a.len() == 3 && a.iter().all(Value::is_number))
        }
        Kind::Places => value.as_array().is_some_and(|a| {
            a.iter().all(|p| {
                p.as_array().is_some_and(|p| {
                    matches!(p.len(), 2 | 3) && p.iter().all(|c| c.as_i64().is_some())
                })
            })
        }),
        Kind::Points => value.as_array().is_some_and(|a| {
            a.iter().all(|p| {
                p.as_array()
                    .is_some_and(|p| p.len() >= 2 && p[0].is_number() && p[1].is_number())
            })
        }),
    };
    (!ok).then(|| match kind {
        Kind::Number => "a number".into(),
        Kind::Whole => "a whole number".into(),
        Kind::Switch => "true or false".into(),
        Kind::Seed => "a name or a number".into(),
        Kind::Choice(words) => format!("one of {}", words.join(", ")),
        Kind::Triple => "a number or [x, y, z]".into(),
        Kind::Points => "a list of [in, out] points".into(),
        Kind::Places => "a list of [x, z] or [x, y, z] in whole cells".into(),
        Kind::Block => "a block name".into(),
        Kind::Constant => "the name of a constant".into(),
        Kind::Export => "the name of an export".into(),
    })
}

struct Checker<'a> {
    root: &'a Value,
    block: &'a dyn Fn(&str) -> bool,
    out: Vec<Value>,
}

impl Checker<'_> {
    fn block_name(&mut self, path: &str, value: &Value) {
        match value {
            Value::String(name) => {
                let known = name.eq_ignore_ascii_case("air")
                    || name.eq_ignore_ascii_case("empty")
                    || (self.block)(name);
                if !known {
                    self.out.push(problem(
                        "unknown_block",
                        true,
                        path,
                        format!("no block called {name}"),
                        "name a block from the registry, or air".into(),
                    ));
                }
            }
            Value::Array(items) => {
                for (n, item) in items.iter().enumerate() {
                    self.block_name(&format!("{path}/{n}"), item);
                }
            }
            _ => {}
        }
    }

    fn named(&self, table: &str, name: &str) -> bool {
        self.root[table].get(name).is_some()
    }

    fn param(&mut self, node: &Node, param: &Param, path: &str, value: &Value) {
        if let Some(want) = mistyped(param.kind, value) {
            let error = !matches!(param.kind, Kind::Switch | Kind::Choice(_));
            let fix = match param.default {
                Some(d) => format!("make {} {want}, or remove it to use {d}", param.name),
                None => format!("make {} {want}", param.name),
            };
            self.out.push(problem(
                "type_mismatch",
                error,
                path,
                format!("{} on {} is {want}", param.name, node.id),
                fix,
            ));
            return;
        }
        if let Kind::Choice(words) = param.kind {
            let word = value.as_str().unwrap_or("");
            if !words.contains(&word) {
                self.out.push(problem(
                    "type_mismatch",
                    false,
                    path,
                    format!(
                        "{} on {} is one of {}",
                        param.name,
                        node.id,
                        words.join(", ")
                    ),
                    format!("use {}", words.join(" or ")),
                ));
            }
        }
        match param.kind {
            Kind::Block => self.block_name(path, value),
            Kind::Constant | Kind::Export => {
                let (table, what) = if param.kind == Kind::Export {
                    ("exports", "export")
                } else {
                    ("constants", "constant")
                };
                let name = value.as_str().unwrap_or("");
                if !self.named(table, name) {
                    self.out.push(problem(
                        "missing_input",
                        true,
                        path,
                        format!("no {what} called {name}"),
                        format!("add {name} to {table}, or name one that is there"),
                    ));
                }
            }
            _ => {}
        }
        let measure = match param.kind {
            Kind::Points => value.as_array().map(|a| a.len() as f64),
            Kind::Number | Kind::Whole => value.as_f64(),
            _ => None,
        };
        let Some(n) = measure else { return };
        let low = param
            .min
            .is_some_and(|min| n < min || (param.open_min && n == min));
        let high = param.max.is_some_and(|max| n > max);
        if low || high {
            let range = match (param.min, param.max, param.open_min) {
                (Some(min), Some(max), _) => format!("{min} to {max}"),
                (Some(min), None, true) => format!("above {min}"),
                (Some(min), None, false) => format!("at least {min}"),
                _ => String::new(),
            };
            let what = if param.kind == Kind::Points {
                format!("{} holds {range} points", param.name)
            } else {
                format!("{} is {range}", param.name)
            };
            let fix = if param.strict {
                "bring it into range".to_string()
            } else {
                "it is clamped; set it in range to say what it does".to_string()
            };
            self.out.push(problem(
                "limit_exceeded",
                param.strict,
                path,
                format!("{what} on {}", node.id),
                fix,
            ));
        }
    }

    fn card(&mut self, card: &Value) {
        let id = card["id"].as_str().unwrap_or("");
        let fields = card["fields"].as_array().cloned().unwrap_or_default();
        let inputs = card["inputs"].as_array().cloned().unwrap_or_default();
        for input in &inputs {
            if let Some(name) = input["missing"].as_str() {
                let (what, table) = if input["port"] == "import" {
                    ("export", "exports")
                } else {
                    ("parameter", "parameters")
                };
                // An import's missing export is checked on its name.
                if what == "parameter" {
                    self.out.push(problem(
                        "missing_input",
                        true,
                        &format!("{id}/{}", input["port"].as_str().unwrap_or("")),
                        format!("no {what} called {name}"),
                        format!("add {name} to {table}, or name one that is there"),
                    ));
                }
            }
        }
        // Any card: fields that name blocks.
        for field in &fields {
            let name = field["name"].as_str().unwrap_or("");
            let key = name.split('.').next().unwrap_or("");
            if BLOCK_FIELDS.contains(&key) {
                let path = field["path"].as_str().unwrap_or("").to_string();
                self.block_name(&path, &field["value"]);
            }
        }
        let literal = card["literal"] == json!(true);
        let Some((fam, kind)) = node_of(card) else {
            return;
        };
        if literal {
            return;
        }
        let Some(node) = find(fam, kind) else {
            let known: Vec<&str> = NODES
                .iter()
                .filter(|n| n.family == fam)
                .map(|n| n.id)
                .collect();
            self.out.push(problem(
                "unknown_node",
                true,
                &format!("{id}/type"),
                format!("no {} called {kind}", family_name(fam)),
                format!("use one of {}", known.join(", ")),
            ));
            return;
        };
        for field in &fields {
            let name = field["name"].as_str().unwrap_or("");
            let key = name.split('.').next().unwrap_or("");
            let path = field["path"].as_str().unwrap_or("");
            if let Some(param) = node.params.iter().find(|p| p.name == name) {
                self.param(node, param, path, &field["value"]);
            } else if !node.ports.iter().any(|p| p.name == key)
                && !(node.family == D && key == "input")
                && key != "note"
                && !key.starts_with("x_")
            {
                self.out.push(problem(
                    "unknown_field",
                    false,
                    path,
                    format!("{} has no field {key}, so it changes no cell", node.id),
                    "remove it, or start its name with x_ to keep it as a note".into(),
                ));
            }
        }
        for param in node.params.iter().filter(|p| p.default.is_none()) {
            let given = fields.iter().any(|f| f["name"] == param.name)
                || inputs.iter().any(|i| i["port"] == param.name);
            let optional = matches!(param.kind, Kind::Constant) || param.kind == Kind::Number;
            if !given && !optional {
                self.out.push(problem(
                    "missing_input",
                    true,
                    &format!("{id}/{}", param.name),
                    format!("{} needs {}", node.id, param.name),
                    format!("add {} to it", param.name),
                ));
            }
        }
        for port in node.ports {
            // Density inputs come as `inputs` or a lone `input`.
            let wired = |p: &str| {
                p == port.name
                    || p.strip_prefix(port.name)
                        .is_some_and(|rest| rest.starts_with('.'))
                    || (node.family == D && port.name == "inputs" && p == "input")
            };
            let mut count = inputs
                .iter()
                .filter(|i| i["port"].as_str().is_some_and(wired))
                .count();
            // A block name or a list of them stands in for a provider.
            for field in &fields {
                let name = field["name"].as_str().unwrap_or("");
                if port.family == M && wired(name) {
                    count += field["value"].as_array().map_or(1, Vec::len);
                }
            }
            let fault = match port.arity {
                Arity::One if count != 1 => Some("one".to_string()),
                Arity::Optional if count > 1 => Some("at most one".to_string()),
                Arity::Exactly(n) if count != n => Some(format!("exactly {n}")),
                Arity::Ordered if count == 0 => Some("one or more".to_string()),
                _ => None,
            };
            if let Some(want) = fault {
                let code = if count == 0 { "missing_input" } else { "arity" };
                self.out.push(problem(
                    code,
                    true,
                    &format!("{id}/{}", port.name),
                    format!("{} takes {want} {}, and has {count}", node.id, port.name),
                    format!("give {} {want} {}", node.id, port.name),
                ));
            }
        }
    }
}

/// Every problem the catalog finds in `text`, by JSON pointer. `block`
/// says whether a block name is in the registry.
pub fn check(text: &str, block: &dyn Fn(&str) -> bool) -> Result<Vec<Value>, String> {
    let source = graph_source::read(text)?;
    let outline = graph_source::outline(&source);
    let mut checker = Checker {
        root: &source.value,
        block,
        out: Vec::new(),
    };
    for card in outline["nodes"].as_array().into_iter().flatten() {
        checker.card(card);
    }
    let mut out = checker.out;
    out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    out.dedup();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphgen;

    const SAMPLE: &str = include_str!("../samples/mini-survival/assets/worlds/survival.blockgen");

    fn any_block(_: &str) -> bool {
        true
    }

    fn codes(text: &str) -> Vec<(String, String, String)> {
        check(text, &|n: &str| n != "mud")
            .unwrap()
            .into_iter()
            .map(|d| {
                (
                    d["code"].as_str().unwrap().into(),
                    d["severity"].as_str().unwrap().into(),
                    d["path"].as_str().unwrap().into(),
                )
            })
            .collect()
    }

    fn parses(text: &str) -> bool {
        graphgen::parse(text, 1, &|n| Ok(n.len() as crate::grid::Block)).is_ok()
    }

    /// One biome whose terrain is `density` and whose materials are `material`.
    fn doc(density: &Value, material: &Value) -> String {
        json!({
            "constants": {"base": 10},
            "exports": {"e": 1, "q": {"type": "grid"}},
            "biomes": [{"name": "a", "terrain": density, "materials": material}]
        })
        .to_string()
    }

    /// A node of the catalog with its defaults and the least it needs.
    fn instance(n: &Node) -> Value {
        let mut v = json!({"type": n.id});
        for p in n.params {
            v[p.name] = match (p.default, p.kind) {
                (Some(d), _) => blockloom_plugin_sdk::serde_json::from_str(d).unwrap(),
                (None, Kind::Block) => json!("stone"),
                (None, Kind::Export) if n.family == Q => json!("q"),
                (None, Kind::Export) => json!("e"),
                (None, Kind::Constant) => json!("base"),
                (None, Kind::Points | Kind::Places) => json!([[0, 0], [1, 1]]),
                (None, Kind::Whole) => json!(p.min.unwrap_or(1.0) as i64),
                (None, _) => json!(1),
            };
        }
        for port in n.ports {
            let count = match port.arity {
                Arity::Exactly(k) => k,
                _ => 1,
            };
            let item = match port.family {
                "density" => json!(1),
                "positions" => json!({"type": "grid"}),
                "material" => json!("stone"),
                part => instance(find(PART, part).unwrap()),
            };
            v[port.name] = match port.arity {
                Arity::One | Arity::Optional if port.name != "inputs" => item,
                _ => Value::Array(vec![item; count]),
            };
        }
        if n.family == PART {
            v.as_object_mut().unwrap().remove("type");
        }
        v
    }

    fn placed(n: &Node, v: &Value) -> String {
        match n.family {
            "density" => doc(v, &json!("stone")),
            "positions" => doc(
                &json!({"type": "positions_cell", "positions": v}),
                &json!("stone"),
            ),
            _ => doc(&json!(1), v),
        }
    }

    #[test]
    fn every_node_parses_with_its_defaults_and_checks_clean() {
        for n in NODES.iter().filter(|n| n.family != PART) {
            let text = placed(n, &instance(n));
            assert!(parses(&text), "{} does not parse: {text}", n.id);
            let found = check(&text, &any_block).unwrap();
            assert!(found.is_empty(), "{}: {found:?}", n.id);
        }
    }

    /// The node names graphgen matches on, read from its own source.
    fn arms(from: &str, to: &str) -> Vec<String> {
        let src = [
            include_str!("graphgen.rs"),
            include_str!("graphgen/positions.rs"),
        ]
        .into_iter()
        .find(|src| src.contains(from))
        .unwrap();
        let start = src.find(from).unwrap();
        let body = &src[start..start + src[start..].find(to).unwrap()];
        let mut out = Vec::new();
        for line in body.lines().map(str::trim) {
            let Some(head) = line.split("=>").next().filter(|_| line.contains("=>")) else {
                continue;
            };
            let words: Vec<&str> = head.split('|').map(str::trim).collect();
            if words
                .iter()
                .all(|w| w.len() > 2 && w.starts_with('"') && w.ends_with('"'))
            {
                out.extend(words.iter().map(|w| w.trim_matches('"').to_string()));
            }
        }
        out.sort();
        out
    }

    #[test]
    fn the_catalog_lists_exactly_what_graphgen_reads() {
        for (fam, from, to) in [
            ("density", "fn density(&mut self", "fn block(&self"),
            ("material", "fn material(&mut self", "fn prop(&mut self"),
            (
                "positions",
                "fn positions(&mut self",
                "fn cell_node(&mut self",
            ),
        ] {
            let mut ours: Vec<String> = NODES
                .iter()
                .filter(|n| n.family == fam)
                .map(|n| n.id.to_string())
                .collect();
            ours.sort();
            assert_eq!(arms(from, to), ours, "{fam}");
        }
    }

    #[test]
    fn strict_bounds_match_what_graphgen_refuses() {
        let mut tried = 0;
        for n in NODES {
            for p in n.params.iter().filter(|p| p.strict) {
                let host = if n.family == PART {
                    NODES
                        .iter()
                        .find(|h| h.ports.iter().any(|q| q.family == n.id))
                        .unwrap()
                } else {
                    n
                };
                let at = |value: Value| {
                    let mut v = instance(n);
                    v[p.name] = value;
                    let mut outer = instance(host);
                    if n.family == PART {
                        let port = host.ports.iter().find(|q| q.family == n.id).unwrap();
                        outer[port.name] = json!([v]);
                    } else {
                        outer = v;
                    }
                    placed(host, &outer)
                };
                let points = |k: usize| json!((0..k).map(|i| [i, i]).collect::<Vec<_>>());
                let value = |x: f64| match p.kind {
                    Kind::Points => points(x as usize),
                    Kind::Whole => json!(x as i64),
                    _ => json!(x),
                };
                let step = if matches!(p.kind, Kind::Points | Kind::Whole) {
                    1.0
                } else {
                    0.5
                };
                if let Some(min) = p.min {
                    let inside = if p.open_min { min + step } else { min };
                    let outside = if p.open_min { min } else { min - step };
                    assert!(
                        parses(&at(value(inside))),
                        "{}.{} at {inside}",
                        n.id,
                        p.name
                    );
                    assert!(
                        !parses(&at(value(outside))),
                        "{}.{} at {outside}",
                        n.id,
                        p.name
                    );
                    assert!(
                        codes(&at(value(outside)))
                            .iter()
                            .any(|c| c.0 == "limit_exceeded")
                    );
                    tried += 1;
                }
                if let Some(max) = p.max {
                    assert!(parses(&at(value(max))), "{}.{} at {max}", n.id, p.name);
                    assert!(
                        !parses(&at(value(max + step))),
                        "{}.{} above {max}",
                        n.id,
                        p.name
                    );
                    tried += 1;
                }
            }
        }
        assert!(tried >= 8, "{tried}");
    }

    #[test]
    fn mistakes_are_named_where_they_are_with_a_fix() {
        assert!(
            codes(SAMPLE).iter().all(|c| c.1 != "error"),
            "{:?}",
            codes(SAMPLE)
        );
        let cases = [
            (
                json!({"type": "wobble"}),
                "unknown_node",
                "/biomes/0/terrain/type",
            ),
            (
                json!({"type": "abs", "inputs": [1, 2]}),
                "arity",
                "/biomes/0/terrain/inputs",
            ),
            (
                json!({"type": "sum"}),
                "missing_input",
                "/biomes/0/terrain/inputs",
            ),
            (
                json!({"type": "noise2d", "scale": "big"}),
                "type_mismatch",
                "/biomes/0/terrain/scale",
            ),
            (
                json!({"type": "noise2d", "octaves": 9}),
                "limit_exceeded",
                "/biomes/0/terrain/octaves",
            ),
            (
                json!({"type": "import", "name": "nope"}),
                "missing_input",
                "/biomes/0/terrain/name",
            ),
            (
                json!({"type": "curve", "input": 1, "points": [[0, 0]]}),
                "limit_exceeded",
                "/biomes/0/terrain/points",
            ),
        ];
        for (terrain, code, path) in cases {
            let text = doc(&terrain, &json!("stone"));
            let found = codes(&text);
            assert!(
                found
                    .iter()
                    .any(|c| c.0 == code && c.1 == "error" && c.2 == path),
                "{terrain}: {found:?}"
            );
            assert!(!parses(&text), "{terrain} parses");
        }
        let mud = doc(&json!(1), &json!({"type": "solidity", "solid": "mud"}));
        assert_eq!(
            codes(&mud),
            [(
                "unknown_block".into(),
                "error".into(),
                "/biomes/0/materials/solid".into()
            )]
        );
        let thick = doc(
            &json!(1),
            &json!({"type": "depth", "layers": [{"thickness": 0, "material": "stone"}]}),
        );
        assert!(codes(&thick).iter().any(|c| c.0 == "limit_exceeded" && c.2 == "/biomes/0/materials/layers/0/thickness"));
        // Warnings: a clamped value and a field that changes nothing still generate.
        let soft = doc(
            &json!({"type": "cell2d", "jitter": 3, "wobble": 1}),
            &json!("stone"),
        );
        assert_eq!(
            codes(&soft)
                .iter()
                .map(|c| (c.0.as_str(), c.1.as_str()))
                .collect::<Vec<_>>(),
            [("limit_exceeded", "warning"), ("unknown_field", "warning")]
        );
        assert!(parses(&soft));
    }

    #[test]
    fn the_catalog_answers_qualified_ids_with_typed_ports_and_params() {
        let c = to_json();
        let noise = c["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == "voxel:noise2d")
            .unwrap();
        assert_eq!(
            noise["params"][1],
            json!({"name": "octaves", "type": "number", "default": 1,
            "min": 1.0, "max": 8.0, "open_min": false, "strict": true})
        );
        let select = c["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == "voxel:select")
            .unwrap();
        assert_eq!(
            select["ports"],
            json!([{"name": "inputs", "family": "density", "arity": 3}])
        );
        let sum = c["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == "voxel:sum")
            .unwrap();
        assert_eq!(sum["ports"][0]["arity"], "variadic_ordered");
    }
}
