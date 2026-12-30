//! Recipes to fit: a creator's own `.blockgen` or one of the stock kinds of
//! land, with the numbers that may turn and how far. Whatever comes out is
//! that same file with those numbers changed; everything else in it, notes
//! and spelling included, stays as it was written.

use crate::Matter;
use crate::graph::prefab::Prefabs;
use crate::graph::{self, Graph, parameters};
use crate::source;
use serde_json::{Number, Value};

/// The most numbers one fit turns at once.
pub const MAX_KNOBS: usize = 16;

/// Finds a block's id by name.
pub type Names<'a> = dyn Fn(&str) -> Result<Matter, String> + Sync + 'a;

/// One number a fit may turn.
#[derive(Clone, Debug, PartialEq)]
pub struct Knob {
    pub name: String,
    /// Where its value sits in the file.
    pub pointer: String,
    /// What the file says now.
    pub value: f64,
    pub lo: f64,
    pub hi: f64,
    /// Only whole numbers mean anything here.
    pub whole: bool,
    /// Turned by share rather than by amount.
    pub log: bool,
    /// The file gives no range, so this one is a guess.
    pub guessed: bool,
    pub unit: String,
    /// The smallest change worth writing down.
    step: f64,
}

/// A round number near a five-hundredth of the range.
fn step(lo: f64, hi: f64, whole: bool) -> f64 {
    if whole {
        return 1.0;
    }
    let raw = ((hi - lo) / 400.0).max(1e-6);
    10f64.powf(raw.log10().floor())
}

impl Knob {
    fn new(name: &str, pointer: String, value: f64, range: Option<(f64, f64)>) -> Knob {
        let guessed = range.is_none();
        let (lo, hi) = range.unwrap_or_else(|| match value {
            0.0 => (-1.0, 1.0),
            v => {
                let (a, b) = (v / 3.0, v * 3.0);
                (a.min(b), a.max(b))
            }
        });
        Knob {
            name: name.to_string(),
            pointer,
            value,
            lo,
            hi,
            whole: false,
            log: lo > 0.0 && hi / lo >= 6.0,
            guessed,
            unit: String::new(),
            step: step(lo, hi, false),
        }
    }

    /// The value `u` of the way through its range, spelled as it would be
    /// written.
    pub fn at(&self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        let v = if self.log {
            self.lo * (self.hi / self.lo).powf(u)
        } else {
            self.lo + (self.hi - self.lo) * u
        };
        // Divided by a whole power of ten, so 0.3 is not 0.30000000000000004.
        let v = if self.step >= 1.0 {
            (v / self.step).round() * self.step
        } else {
            let per = (1.0 / self.step).round();
            (v * per).round() / per
        };
        v.clamp(self.lo, self.hi)
    }

    /// How far through its range `v` sits.
    pub fn share(&self, v: f64) -> f64 {
        if self.hi <= self.lo {
            return 0.0;
        }
        let v = v.clamp(self.lo, self.hi);
        if self.log {
            (v / self.lo).ln() / (self.hi / self.lo).ln()
        } else {
            (v - self.lo) / (self.hi - self.lo)
        }
    }

    /// `v` as the file spells it.
    pub fn spell(&self, v: f64) -> Value {
        if v.fract() == 0.0 && v.abs() < 9e15 {
            Value::from(v as i64)
        } else {
            Number::from_f64(v).map_or(Value::Null, Value::Number)
        }
    }
}

/// A `.blockgen` and the numbers in it a fit may turn.
#[derive(Clone, Debug)]
pub struct Recipe {
    /// How it is called to the creator.
    pub name: String,
    pub text: String,
    pub knobs: Vec<Knob>,
    /// One of the kinds that ship with the tool, not the creator's file.
    pub stock: bool,
    doc: Value,
}

/// Every pointer where `doc` reads parameter `name`.
fn uses(doc: &Value, name: &str) -> Vec<String> {
    fn walk(v: &Value, name: &str, at: &str, out: &mut Vec<String>) {
        if parameters::reference(v) == Some(name) {
            out.push(at.to_string());
            return;
        }
        match v {
            Value::Object(map) => {
                for (k, v) in map {
                    let k = k.replace('~', "~0").replace('/', "~1");
                    walk(v, name, &format!("{at}/{k}"), out);
                }
            }
            Value::Array(list) => {
                for (n, v) in list.iter().enumerate() {
                    walk(v, name, &format!("{at}/{n}"), out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(doc, name, "", &mut out);
    out
}

/// Numbers a graph without parameters is most likely steered by: its named
/// constants, how strong and how wide its noises are, how often props grow.
fn guesses(doc: &Value) -> Vec<Knob> {
    let mut out = Vec::new();
    if let Some(constants) = doc["constants"].as_object() {
        for (name, v) in constants {
            if let Some(v) = v.as_f64() {
                let room = (v.abs() * 0.75).max(12.0);
                let at = format!("/constants/{}", name.replace('~', "~0").replace('/', "~1"));
                out.push(Knob {
                    guessed: true,
                    ..Knob::new(name, at, v, Some((v - room, v + room)))
                });
            }
        }
    }
    fn walk(v: &Value, at: &str, label: &str, out: &mut Vec<Knob>) {
        match v {
            Value::Object(map) => {
                let label = v["name"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                    .unwrap_or(label);
                let kind = v["type"].as_str().unwrap_or("");
                if ["noise2d", "noise3d", "cell2d"].contains(&kind)
                    && let Some(s) = v["scale"].as_f64().filter(|s| *s > 0.0)
                {
                    let seed = v["seed"].as_str().unwrap_or(label);
                    out.push(Knob {
                        guessed: true,
                        ..Knob::new(
                            &format!("{seed} width"),
                            format!("{at}/scale"),
                            s,
                            Some((s / 4.0, s * 4.0)),
                        )
                    });
                }
                if kind == "multiply" {
                    for (n, input) in v["inputs"].as_array().into_iter().flatten().enumerate() {
                        if let Some(by) = input.as_f64().filter(|b| ![0.0, 1.0, -1.0].contains(b)) {
                            let (a, b) = (by / 5.0, by * 5.0);
                            out.push(Knob {
                                guessed: true,
                                ..Knob::new(
                                    &format!("{label} strength"),
                                    format!("{at}/inputs/{n}"),
                                    by,
                                    Some((a.min(b), a.max(b))),
                                )
                            });
                        }
                    }
                }
                if v.get("prop").is_some()
                    && let Some(c) = v["chance"].as_f64()
                {
                    let seed = v["positions"]["seed"].as_str().unwrap_or("prop");
                    out.push(Knob {
                        guessed: true,
                        ..Knob::new(
                            &format!("{seed} chance"),
                            format!("{at}/chance"),
                            c,
                            Some((0.0, 1.0)),
                        )
                    });
                }
                for (k, v) in map {
                    if k == "constants" {
                        continue;
                    }
                    // A biome map or climate decides what goes where, which
                    // a creator laid out on purpose.
                    if ["biome_map", "climate", "structures", "caves"].contains(&k.as_str()) {
                        continue;
                    }
                    let label = if at == "/exports" { k } else { label };
                    let k = k.replace('~', "~0").replace('/', "~1");
                    walk(v, &format!("{at}/{k}"), label, out);
                }
            }
            Value::Array(list) => {
                for (n, v) in list.iter().enumerate() {
                    walk(v, &format!("{at}/{n}"), label, out);
                }
            }
            _ => {}
        }
    }
    walk(doc, "", "land", &mut out);
    // The same noise can name several numbers.
    for n in 0..out.len() {
        let same = out[..n].iter().filter(|k| k.name == out[n].name).count();
        if same > 0 {
            let name = format!("{} {}", out[n].name, same + 1);
            out[n].name = name;
        }
    }
    out
}

impl Recipe {
    /// Reads `text` and finds what may turn: its `parameters`, or the
    /// numbers that steer it when it names none. Whatever `keep` names, by
    /// name or by place in the file, stays as it is.
    pub fn read(
        name: &str,
        text: &str,
        keep: &[String],
        block: &Names,
        prefabs: &Prefabs,
    ) -> Result<Recipe, String> {
        let doc = crate::sorted(source::read(text)?.value);
        let whole = graph::draft(&doc, 1, block, prefabs)?;
        let mut knobs = Vec::new();
        for p in parameters::read(&doc)? {
            let at = uses(&doc, &p.name);
            // A seed is which world, not what kind of land.
            if at.is_empty() || at.iter().any(|a| a.ends_with("/seed")) {
                continue;
            }
            let guess = Knob::new(&p.name, String::new(), p.value, None);
            let range = (p.min.unwrap_or(guess.lo), p.max.unwrap_or(guess.hi));
            let mut knob = Knob::new(
                &p.name,
                format!(
                    "/parameters/{}/value",
                    p.name.replace('~', "~0").replace('/', "~1")
                ),
                p.value,
                Some(range),
            );
            knob.guessed = p.min.is_none() || p.max.is_none();
            knob.unit = p.unit;
            knobs.push(knob);
        }
        if knobs.is_empty() {
            knobs = guesses(&doc);
        }
        for k in keep {
            if !knobs
                .iter()
                .any(|knob| knob.name == *k || knob.pointer == *k)
            {
                return Err(format!(
                    "keep names {k}, which is not a number this recipe can turn: it has {}",
                    knobs
                        .iter()
                        .map(|k| k.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        knobs.retain(|knob| {
            knob.hi > knob.lo && !keep.iter().any(|k| knob.name == *k || knob.pointer == *k)
        });
        knobs.truncate(MAX_KNOBS);
        let mut recipe = Recipe {
            name: name.to_string(),
            text: text.to_string(),
            knobs,
            stock: false,
            doc,
        };
        // A place that reads 4 but not 4.0 the same way, or refuses 4.0,
        // takes whole numbers only.
        for n in 0..recipe.knobs.len() {
            let knob = &recipe.knobs[n];
            if knob.lo.ceil() > knob.hi.floor() {
                continue;
            }
            let near = knob.value.round().clamp(knob.lo.ceil(), knob.hi.floor());
            let pointer = knob.pointer.clone();
            let with = |value: Value| {
                let mut doc = recipe.doc.clone();
                *doc.pointer_mut(&pointer)? = value;
                graph::draft(&doc, 1, block, prefabs).ok()
            };
            let spelled = Number::from_f64(near).map_or(Value::Null, Value::Number);
            let is = match (with(Value::from(near as i64)), with(spelled)) {
                (Some(a), Some(b)) => !a.makes_the_same(&b),
                (Some(_), None) => true,
                _ => false,
            };
            let knob = &mut recipe.knobs[n];
            if is {
                knob.whole = true;
                knob.lo = knob.lo.ceil();
                knob.hi = knob.hi.floor();
                knob.step = 1.0;
            }
        }
        drop(whole);
        recipe.knobs.retain(|k| k.hi > k.lo);
        Ok(recipe)
    }

    /// A kind of land that ships with the tool.
    pub fn stock(name: &str, text: String, block: &Names) -> Result<Recipe, String> {
        let mut recipe = Recipe::read(name, &text, &[], block, &Prefabs::default())?;
        recipe.stock = true;
        Ok(recipe)
    }

    /// Where each number stands in the file as it is, 0 to 1.
    pub fn start(&self) -> Vec<f64> {
        self.knobs.iter().map(|k| k.share(k.value)).collect()
    }

    /// The graph with its numbers turned to `at`.
    pub fn draft(
        &self,
        at: &[f64],
        seed: i64,
        block: &Names,
        prefabs: &Prefabs,
    ) -> Result<Graph, String> {
        let mut doc = self.doc.clone();
        for (knob, u) in self.knobs.iter().zip(at) {
            if let Some(slot) = doc.pointer_mut(&knob.pointer) {
                *slot = knob.spell(knob.at(*u));
            }
        }
        graph::draft(&doc, seed, block, prefabs)
    }

    /// The file with its numbers turned to `at` and nothing else touched.
    pub fn write(&self, at: &[f64]) -> Result<String, String> {
        let mut text = self.text.clone();
        for (knob, u) in self.knobs.iter().zip(at) {
            let v = knob.at(*u);
            // A number left where it was keeps its own spelling.
            if v != knob.at(knob.share(knob.value)) {
                text = source::set(&text, &knob.pointer, &knob.spell(v))?;
            }
        }
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_turn_in_one_order_however_the_file_lists_them() {
        let graph = |numbers: &str| {
            format!(
                r#"{{"version": 2, "parameters": {{{numbers}}},
                "climate": {{"temperature": 0, "moisture": 0}},
                "biomes": [{{"name": "a", "terrain": {{"type": "sum", "inputs": [
                  {{"parameter": "tall"}}, {{"parameter": "deep"}}, {{"type": "multiply", "inputs": [{{"type": "y"}}, -1]}}]}},
                  "materials": {{"type": "solidity", "solid": "grass", "empty": "air"}}}}]}}"#
            )
        };
        let tall = r#""tall": {"value": 20, "min": 0, "max": 40}"#;
        let deep = r#""deep": {"value": 5, "min": 0, "max": 9}"#;
        let block = |_: &str| Ok(1);
        let names = |text: String| {
            let read = Recipe::read("land", &text, &[], &block, &Prefabs::default()).unwrap();
            let names: Vec<String> = read.knobs.iter().map(|k| k.name.clone()).collect();
            names
        };
        assert_eq!(names(graph(&format!("{tall}, {deep}"))), ["deep", "tall"]);
        assert_eq!(names(graph(&format!("{deep}, {tall}"))), ["deep", "tall"]);
    }
}
