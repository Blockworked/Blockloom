//! Builds the records a scene would hand the plugin.
#![allow(dead_code)]

use blockloom_relativity::exact::Ratio;
use blockloom_relativity::model::{Model, read};
use serde_json::{Value, json};

pub struct Hall {
    pub records: Vec<Value>,
}

fn record(actor: &str, kind: &str, x: f64, payload: Value) -> Value {
    json!({
        "actor": actor,
        "type_id": format!("com.blockworked.relativity/{kind}"),
        "schema_version": 1,
        "payload": payload,
        "position": [x, 0.0, 0.0],
    })
}

const COLORS: [&str; 8] = [
    "#E8A33D", "#3D7BE8", "#45B36B", "#D65A8C", "#9B6BE0", "#D8D04A", "#5CC7D1", "#D0562F",
];

impl Hall {
    pub fn new(length: f64) -> Hall {
        Hall::with(json!({"length": length}))
    }

    pub fn with(exhibit: Value) -> Hall {
        Hall {
            records: vec![record("hall", "exhibit", 0.0, exhibit)],
        }
    }

    pub fn lamp(mut self, name: &str, x: f64, flashes: &[f64]) -> Hall {
        let color = COLORS[self.records.len() % COLORS.len()];
        self.records.push(record(
            name,
            "lamp",
            x,
            json!({"name": name, "color": color, "flash": flashes[0], "more": flashes[1..]}),
        ));
        self
    }

    pub fn observer(mut self, name: &str, x: f64, legs: &[(f64, f64)]) -> Hall {
        let legs: Vec<Value> = legs
            .iter()
            .map(|(beats, tiles)| json!({"beats": beats, "tiles": tiles}))
            .collect();
        self.records.push(record(
            name,
            "observer",
            x,
            json!({"name": name, "legs": legs}),
        ));
        self
    }

    /// Sets one field of the last thing added.
    pub fn set(mut self, field: &str, value: Value) -> Hall {
        let last = self.records.len() - 1;
        self.records[last]["payload"][field] = value;
        self
    }

    pub fn ask(mut self, title: &str, ask: &str, at: &str) -> Hall {
        self.records.push(record(
            title,
            "question",
            0.0,
            json!({"title": title, "ask": ask, "at": at}),
        ));
        self
    }

    pub fn value(&self) -> Value {
        Value::Array(self.records.clone())
    }

    pub fn model(&self) -> Model {
        match read(&self.value()) {
            Ok(Some(model)) => model,
            other => panic!("{other:?}"),
        }
    }

    pub fn problems(&self) -> Vec<String> {
        match read(&self.value()) {
            Err(problems) => problems.into_iter().map(|p| p.text).collect(),
            Ok(_) => vec![],
        }
    }
}

pub fn n(t: i64) -> Ratio {
    Ratio::whole(t)
}

pub fn r(num: i64, den: i64) -> Ratio {
    Ratio::new(num.into(), den.into()).unwrap()
}
