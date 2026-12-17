//! Named numbers a creator can tune without opening the graph: a top-level
//! `parameters` object of `{"value", "min", "max", "unit", "help"}`, read
//! anywhere a number goes as `{"parameter": "name"}`. Parameters resolve
//! before anything else reads the graph, and the generator id is taken from
//! the resolved graph, so turning a number into a parameter with the same
//! value keeps the id, and only the value decides the cells.

use blockloom_plugin_sdk::Value;
use std::collections::BTreeMap;

/// The most parameters one graph may name.
pub const MAX_PARAMETERS: usize = 256;

/// One exposed number, as the editor lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    pub name: String,
    pub value: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: String,
    pub help: String,
}

fn bound(spec: &Value, name: &str, key: &str) -> Result<Option<f64>, String> {
    match &spec[key] {
        Value::Null => Ok(None),
        v => v
            .as_f64()
            .map(Some)
            .ok_or_else(|| format!("parameter {name}'s {key} is a number")),
    }
}

/// The parameters `doc` declares, checked: each value is a number inside its
/// own range.
pub fn read(doc: &Value) -> Result<Vec<Parameter>, String> {
    let Some(table) = doc.get("parameters").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let table = table
        .as_object()
        .ok_or("parameters is an object of named numbers")?;
    if table.len() > MAX_PARAMETERS {
        return Err(format!(
            "this graph names {} parameters: keep it to {MAX_PARAMETERS}",
            table.len()
        ));
    }
    let mut out = Vec::with_capacity(table.len());
    for (name, spec) in table {
        if name.is_empty() {
            return Err("a parameter needs a name".into());
        }
        let value = spec["value"]
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("parameter {name} needs a number for value"))?;
        let (min, max) = (bound(spec, name, "min")?, bound(spec, name, "max")?);
        if let (Some(lo), Some(hi)) = (min, max)
            && lo > hi
        {
            return Err(format!("parameter {name}'s min is above its max"));
        }
        if min.is_some_and(|lo| value < lo) || max.is_some_and(|hi| value > hi) {
            let range = format!(
                "{}..{}",
                min.map(|v| v.to_string()).unwrap_or_default(),
                max.map(|v| v.to_string()).unwrap_or_default()
            );
            return Err(format!(
                "parameter {name} is {value}, outside {range}: pick a value in range"
            ));
        }
        let text = |key: &str| spec[key].as_str().unwrap_or("").to_string();
        out.push(Parameter {
            name: name.clone(),
            value,
            min,
            max,
            unit: text("unit"),
            help: text("help"),
        });
    }
    Ok(out)
}

/// The parameter `v` names, if it is a reference.
pub fn reference(v: &Value) -> Option<&str> {
    let map = v.as_object()?;
    if map.len() != 1 {
        return None;
    }
    map.get("parameter")?.as_str()
}

/// `doc` with every reference replaced by its parameter's value as written
/// and the `parameters` table taken out.
pub fn resolve(mut doc: Value) -> Result<Value, String> {
    read(&doc)?;
    let values: BTreeMap<String, Value> = match doc.as_object_mut() {
        Some(root) => match root.remove("parameters") {
            Some(Value::Object(table)) => table
                .into_iter()
                .map(|(name, spec)| (name, spec["value"].clone()))
                .collect(),
            _ => BTreeMap::new(),
        },
        None => return Ok(doc),
    };
    fn walk(v: &mut Value, values: &BTreeMap<String, Value>) -> Result<(), String> {
        if let Some(name) = reference(v) {
            *v = values
                .get(name)
                .cloned()
                .ok_or_else(|| format!("no parameter called {name}: add it under parameters"))?;
            return Ok(());
        }
        match v {
            Value::Object(map) => map.values_mut().try_for_each(|v| walk(v, values)),
            Value::Array(list) => list.iter_mut().try_for_each(|v| walk(v, values)),
            _ => Ok(()),
        }
    }
    walk(&mut doc, &values)?;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::{read, resolve};
    use blockloom_plugin_sdk::serde_json::{Value, json};

    fn doc(text: &str) -> Value {
        blockloom_plugin_sdk::serde_json::from_str(text).unwrap()
    }

    #[test]
    fn references_take_the_value_and_the_table_goes() {
        let d = doc(
            r#"{"parameters": {"width": {"value": 64, "min": 8, "max": 256, "unit": "blocks"}},
                "a": {"type": "noise2d", "scale": {"parameter": "width"}},
                "b": [1, {"parameter": "width"}], "c": {"parameter": "width", "x": 1}}"#,
        );
        let listed = read(&d).unwrap();
        assert_eq!(listed[0].unit, "blocks");
        assert_eq!((listed[0].min, listed[0].max), (Some(8.0), Some(256.0)));
        let r = resolve(d).unwrap();
        assert_eq!(
            r,
            json!({"a": {"type": "noise2d", "scale": 64}, "b": [1, 64],
                "c": {"parameter": "width", "x": 1}})
        );
    }

    #[test]
    fn bad_parameters_name_the_fix() {
        let bad = |t: &str| resolve(doc(t)).unwrap_err();
        assert!(bad(r#"{"a": {"parameter": "gone"}}"#).contains("no parameter called gone"));
        assert!(
            bad(r#"{"parameters": {"w": {"value": 300, "max": 256}}}"#).contains("outside ..256")
        );
        assert!(
            bad(r#"{"parameters": {"w": {"value": 1, "min": 4, "max": 2}}}"#)
                .contains("min is above")
        );
        assert!(bad(r#"{"parameters": {"w": {"value": "x"}}}"#).contains("needs a number"));
        assert!(
            bad(r#"{"parameters": {"w": {"value": 1, "min": "low"}}}"#).contains("min is a number")
        );
        assert!(bad(r#"{"parameters": [1]}"#).contains("object of named numbers"));
    }
}
