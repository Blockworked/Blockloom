//! Builds the records of a scene with a ship and places.
#![allow(dead_code)]

use blockloom_relativity::space::setup::{Setup, read};
use blockloom_relativity::space::voyage::{Act, Event, Voyage};
use serde_json::{Value, json};

pub const STEP: f64 = 1.0 / 60.0;

pub struct Scene {
    pub records: Vec<Value>,
}

impl Scene {
    pub fn new(space: Value) -> Scene {
        Scene { records: vec![] }.add("space", "space", [0.0; 3], space)
    }

    pub fn flat(c: f64) -> Scene {
        Scene::new(json!({"model": "flat", "signal_speed": c}))
    }

    /// A hole of size 12 in the middle.
    pub fn hole() -> Scene {
        Scene::new(json!({"signal_speed": 25, "hole_size": 12}))
    }

    pub fn add(mut self, actor: &str, kind: &str, at: [f64; 3], payload: Value) -> Scene {
        self.records.push(json!({
            "actor": actor,
            "type_id": format!("com.blockworked.relativity/{kind}"),
            "schema_version": 1,
            "payload": payload,
            "position": at,
        }));
        self
    }

    pub fn ship(self, at: [f64; 3], payload: Value) -> Scene {
        self.add("ship", "ship", at, payload)
    }

    pub fn place(self, name: &str, at: [f64; 3], mut payload: Value) -> Scene {
        payload["name"] = json!(name);
        self.add(&name.to_lowercase(), "place", at, payload)
    }

    pub fn process(self, name: &str, on: &str, mut payload: Value) -> Scene {
        payload["name"] = json!(name);
        payload["on"] = json!(on);
        self.add(&name.to_lowercase(), "process", [0.0; 3], payload)
    }

    pub fn setup(&self) -> Setup {
        match read(&Value::Array(self.records.clone())) {
            Ok(Some(setup)) => setup,
            Ok(None) => panic!("no space"),
            Err(why) => panic!("{why:?}"),
        }
    }

    pub fn refusal(&self) -> String {
        let why = read(&Value::Array(self.records.clone())).unwrap_err();
        why.iter()
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// A trip and everything it told.
pub struct Flight {
    pub setup: Setup,
    pub voyage: Voyage,
    pub events: Vec<Event>,
    pub dt: f64,
}

impl Flight {
    pub fn new(scene: &Scene) -> Flight {
        let setup = scene.setup();
        Flight {
            voyage: Voyage::new(&setup),
            setup,
            events: vec![],
            dt: STEP,
        }
    }

    pub fn act(&mut self, act: Act) {
        self.voyage.act(&self.setup, act, &mut self.events);
    }

    /// Burns along the map's x, y and z.
    pub fn burn(&mut self, x: f64, y: f64, z: f64) {
        self.act(Act::Burn {
            push: [-z, x, y],
            yaw: 0.0,
            pitch: 0.0,
        });
    }

    pub fn steps(&mut self, count: usize) {
        for _ in 0..count {
            self.voyage.advance(&self.setup, self.dt, &mut self.events);
        }
    }

    pub fn seconds(&mut self, seconds: f64) {
        self.steps((seconds / self.dt).round() as usize);
    }

    pub fn until(&mut self, most: f64, done: impl Fn(&Flight) -> bool) {
        for _ in 0..(most / self.dt) as usize {
            if done(self) {
                return;
            }
            self.steps(1);
        }
        panic!("it never came to that in {most} s");
    }

    pub fn x(&self) -> [f64; 3] {
        self.voyage.state.ship.unwrap().x.0
    }

    pub fn own(&self, who: usize) -> f64 {
        self.voyage.state.own(&self.setup, who).unwrap()
    }
}
