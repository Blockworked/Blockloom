//! Random small worlds, for telling the fast world from the slow one. They
//! are written as project JSON, so both read exactly what a creator saves.

use blockloom_core::living::rng::Dice;
use serde_json::{Value, json};

const RESOURCES: [&str; 4] = ["bread", "grain", "ore", "water"];
const KINDS: [&str; 2] = ["farmer", "trader"];
const FIELDS: [&str; 3] = ["mood", "price", "storm"];
const SIGNALS: [&str; 3] = ["bell", "call", "news"];

pub struct Maker {
    dice: Dice,
    regions: usize,
    people: usize,
    routes: usize,
}

fn pick<'a>(dice: &mut Dice, list: &[&'a str]) -> &'a str {
    list[dice.below(list.len() as u64) as usize]
}

impl Maker {
    fn n(&mut self, sides: u64) -> i64 {
        self.dice.below(sides) as i64
    }

    fn region(&mut self) -> String {
        format!("place_{}", self.n(self.regions as u64))
    }

    fn person(&mut self) -> String {
        format!("person_{}", self.n(self.people as u64))
    }

    /// Whose stock, for a rule that may have a `them`.
    fn whose(&mut self, them: bool) -> String {
        match self.n(5) {
            0 if them => "@them".into(),
            1 => format!("@{}", self.region()),
            2 if self.people > 0 => format!("@{}", self.person()),
            _ => String::new(),
        }
    }

    fn number(&mut self, them: bool, deep: u32) -> String {
        match self.n(if deep > 0 { 14 } else { 8 }) {
            0..=2 => self.n(8).to_string(),
            3 | 4 => format!(
                "stock.{}{}",
                pick(&mut self.dice, &RESOURCES),
                self.whose(them)
            ),
            5 => format!("field.{}", pick(&mut self.dice, &FIELDS[1..])),
            6 => format!("count.{}", pick(&mut self.dice, &KINDS)),
            7 => match self.n(5) {
                0 => "tick".into(),
                1 => "hour".into(),
                2 => "amount".into(),
                3 if them => "known.price".into(),
                _ => "short".into(),
            },
            8 => format!("free.{}", pick(&mut self.dice, &RESOURCES)),
            9 => format!("roll({})", 1 + self.n(6)),
            10 => format!(
                "min({}, {})",
                self.number(them, deep - 1),
                self.number(them, deep - 1)
            ),
            11 if them && self.people > 0 => format!("relation.trust@{}", self.person()),
            _ => {
                let op = pick(&mut self.dice, &["+", "-", "*", "/", "%"]);
                format!(
                    "({} {op} {})",
                    self.number(them, deep - 1),
                    self.number(them, deep - 1)
                )
            }
        }
    }

    fn condition(&mut self, them: bool) -> String {
        match self.n(6) {
            0 => format!("chance({}, {})", self.n(5), 1 + self.n(6)),
            1 => format!("field.mood{} == \"glad\"", if them { "@them" } else { "" }),
            2 => format!("not {} > {}", self.number(them, 1), self.number(them, 1)),
            3 => {
                let (a, b) = (self.condition(them), self.condition(them));
                format!("({a}) {} ({b})", pick(&mut self.dice, &["and", "or"]))
            }
            _ => {
                let op = pick(&mut self.dice, &["<", ">", "<=", ">=", "==", "!="]);
                format!("{} {op} {}", self.number(them, 1), self.number(them, 1))
            }
        }
    }

    fn step(&mut self, them: bool) -> Value {
        let resource = pick(&mut self.dice, &RESOURCES);
        let amount = if self.n(4) == 0 {
            format!("max(0, {})", self.number(them, 1))
        } else {
            (1 + self.n(6)).to_string()
        };
        let up_to = self.n(3) == 0;
        let holder = if them && self.n(3) == 0 { "them" } else { "" };
        let who = match self.n(3) {
            0 if self.people > 0 => self.person(),
            _ if them => "them".into(),
            _ if self.people > 0 => self.person(),
            _ => String::new(),
        };
        let somebody = !who.is_empty();
        match self.n(25) {
            0..=3 => json!({"do": "make", "resource": resource, "amount": amount, "to": holder}),
            4..=6 => {
                json!({"do": "use", "resource": resource, "amount": amount, "from": holder, "up_to": up_to})
            }
            7 if somebody => {
                let (from, to) = if self.n(2) == 0 {
                    ("", who.as_str())
                } else {
                    (who.as_str(), "")
                };
                json!({"do": "move", "resource": resource, "amount": amount, "from": from, "to": to, "up_to": up_to})
            }
            8..=10 => {
                let with = match self.n(4) {
                    0 => format!("any {}", pick(&mut self.dice, &KINDS)),
                    1 => who,
                    _ => String::new(),
                };
                json!({"do": "send", "resource": resource, "amount": amount, "to": self.region(), "with": with, "up_to": up_to})
            }
            11 if somebody => json!({"do": "travel", "who": who, "to": self.region()}),
            12 => json!({"do": "set", "field": "mood", "of": holder,
                "value": pick(&mut self.dice, &["\"glad\"", "\"glum\""])}),
            13 | 14 => {
                json!({"do": "set", "field": pick(&mut self.dice, &FIELDS[1..]), "of": holder, "value": self.number(them, 1)})
            }
            15 | 16 => {
                let about = if somebody && self.n(2) == 0 {
                    who
                } else {
                    String::new()
                };
                let to = if self.n(3) == 0 {
                    self.region()
                } else {
                    String::new()
                };
                json!({"do": "signal", "signal": pick(&mut self.dice, &SIGNALS),
                    "after": self.n(9).to_string(), "to": to, "about": about,
                    "amount": self.number(them, 0)})
            }
            17 => json!({"do": "cancel", "signal": pick(&mut self.dice, &SIGNALS)}),
            18 if somebody => json!({"do": "recall", "who": who}),
            22 | 23 if somebody => {
                json!({"do": "hold", "who": who, "ticks": (self.n(12) - 2).max(0).to_string()})
            }
            24 if somebody => json!({"do": "release", "who": who}),
            19 if self.routes > 0 => {
                json!({"do": "route", "route": format!("way_{}", self.n(self.routes as u64)), "open": self.n(3) != 0})
            }
            20 if self.people > 0 && them => {
                json!({"do": "relate", "to": self.person(), "relation": "trust", "by": (self.n(5) - 2).to_string()})
            }
            21 if them => match self.n(6) {
                0 => json!({"do": "retire"}),
                _ => json!({"do": "learn", "field": "price"}),
            },
            _ => json!({"do": "tell", "message": "again"}),
        }
    }

    fn rule(&mut self, at: usize) -> Value {
        let each = if self.n(3) == 0 {
            pick(&mut self.dice, &KINDS)
        } else {
            ""
        };
        let trigger = match self.n(12) {
            0..=5 => json!({"on": "every", "ticks": 1 + self.n(30), "offset": self.n(12)}),
            6 | 7 => json!({"on": "signal", "signal": pick(&mut self.dice, &SIGNALS)}),
            8 => {
                let resource = if self.n(2) == 0 {
                    pick(&mut self.dice, &RESOURCES)
                } else {
                    ""
                };
                json!({"on": "arrival", "resource": resource})
            }
            9 | 10 => json!({"on": "stock", "resource": pick(&mut self.dice, &RESOURCES),
                "below": self.n(2) == 0, "amount": self.n(25)}),
            _ => json!({"on": "random", "rate": match self.n(3) {
                0 => (self.n(200) * 1000).to_string(),
                1 => format!("stock.{} * 5000", pick(&mut self.dice, &RESOURCES)),
                _ => format!("field.storm * 20000 + count.{} * 9000", pick(&mut self.dice, &KINDS)),
            }}),
        };
        let them = !each.is_empty() || matches!(trigger["on"].as_str(), Some("signal" | "arrival"));
        let mut steps: Vec<Value> = (0..1 + self.n(3)).map(|_| self.step(them)).collect();
        steps.push(json!({"do": "tell", "message": format!("rule {at}")}));
        let mut rule = json!({
            "id": format!("rule_{at}"),
            "trigger": trigger,
            "phase": pick(&mut self.dice, &["weather", "make", "use", "leave", "arrive", "interrupt", "finish", "tell"]),
            "each": each,
            "steps": steps,
        });
        if self.n(2) == 0 {
            rule["if"] = self.condition(them).into();
            if self.n(2) == 0 {
                rule["else"] = json!([self.step(them)]);
            }
        }
        match self.n(4) {
            0 => rule["regions"] = json!([self.region()]),
            1 => rule["regions"] = json!(["#busy"]),
            _ => {}
        }
        if self.n(3) == 0 && !matches!(rule["trigger"]["on"].as_str(), Some("every" | "random")) {
            rule["retry"] = (1 + self.n(6)).into();
            rule["tries"] = self.n(4).into();
        }
        // Steady production, which the engine works out without running it.
        if self.n(4) == 0 {
            rule = json!({
                "id": format!("rule_{at}"),
                "trigger": {"on": "every", "ticks": 1 + self.n(9), "offset": self.n(5)},
                "phase": pick(&mut self.dice, &["make", "use", "finish"]),
                "quiet": true,
                "steps": [if self.n(3) != 0 {
                    json!({"do": "make", "resource": pick(&mut self.dice, &RESOURCES), "amount": (1 + self.n(4)).to_string()})
                } else {
                    json!({"do": "use", "resource": pick(&mut self.dice, &RESOURCES), "amount": (1 + self.n(3)).to_string(), "up_to": true})
                }],
            });
        }
        if self.n(15) == 0 {
            rule["enabled"] = false.into();
        }
        rule
    }
}

pub fn random(seed: u64) -> Value {
    let mut dice = Dice::new(seed, &[1]);
    let regions = 1 + dice.below(4) as usize;
    let people = dice.below(6) as usize;
    let routes = if regions > 1 {
        dice.below(6) as usize
    } else {
        0
    };
    let mut m = Maker {
        dice,
        regions,
        people,
        routes,
    };
    // Half the worlds are cramped: little room, and roads that open and close.
    let cramped = routes > 0 && m.n(2) == 0;
    let places: Vec<Value> = (0..regions)
        .map(|at| {
            let mut stock = serde_json::Map::new();
            let mut room = serde_json::Map::new();
            for resource in RESOURCES {
                if m.n(2) == 0 {
                    stock.insert(resource.into(), m.n(30).into());
                }
                if cramped {
                    room.insert(resource.into(), (30 + m.n(6)).into());
                } else if m.n(3) == 0 {
                    room.insert(resource.into(), (30 + m.n(20)).into());
                }
            }
            let tags = if m.n(2) == 0 {
                json!(["busy"])
            } else {
                json!([])
            };
            json!({"id": format!("place_{at}"), "tags": tags, "stock": stock, "room": room,
                "fields": {"storm": m.n(4), "price": m.n(9)}})
        })
        .collect();
    let entities: Vec<Value> = (0..people)
        .map(|at| {
            json!({"id": format!("person_{at}"), "kind": pick(&mut m.dice, &KINDS), "home": m.region(),
                "stock": {pick(&mut m.dice, &RESOURCES): m.n(9)}, "fields": {"mood": "glad"}})
        })
        .collect();
    let ways: Vec<Value> = (0..routes)
        .map(|at| {
            let from = m.n(regions as u64);
            let to = (from + 1 + m.n(regions as u64 - 1)) % regions as i64;
            json!({"id": format!("way_{at}"), "from": format!("place_{from}"), "to": format!("place_{to}"),
                "ticks": 1 + m.n(25), "both_ways": m.n(3) != 0, "open": m.n(5) != 0})
        })
        .collect();
    let count = 2 + m.n(9) as usize;
    let mut rules: Vec<Value> = (0..count).map(|at| m.rule(at)).collect();
    if cramped {
        for way in &ways {
            let (from, to, id) = (&way["from"], &way["to"], &way["id"]);
            rules.push(json!({"id": format!("cart_{}", rules.len()), "regions": [from],
                "trigger": {"on": "every", "ticks": 3 + m.n(9)}, "steps": [
                    {"do": "make", "resource": "grain", "amount": "4", "up_to": true},
                    {"do": "send", "resource": "grain", "amount": (1 + m.n(9)).to_string(), "to": to}]}));
            rules.push(
                json!({"id": format!("gate_{}", rules.len()), "regions": [from],
                "trigger": {"on": "every", "ticks": 11 + m.n(30)}, "if": "chance(1, 2)",
                "steps": [{"do": "route", "route": id, "open": false}],
                "else": [{"do": "route", "route": id, "open": true}]}),
            );
        }
    }
    // In half of the rest people wander, and are stopped, let go and turned
    // around on the way.
    if people > 0 && routes > 0 && m.n(2) == 0 {
        for _ in 0..2 {
            let who = m.person();
            let way = &ways[m.n(routes as u64) as usize];
            for (from, to) in [("from", "to"), ("to", "from")] {
                rules.push(
                    json!({"id": format!("roam_{}", rules.len()), "regions": [way[from]],
                    "trigger": {"on": "every", "ticks": 2 + m.n(7)},
                    "steps": [{"do": "travel", "who": who, "to": way[to]}]}),
                );
            }
            for (often, step) in [
                (
                    3,
                    json!({"do": "hold", "who": who, "ticks": (m.n(12) - 2).max(0).to_string()}),
                ),
                (4, json!({"do": "release", "who": who})),
                (30, json!({"do": "recall", "who": who})),
            ] {
                rules.push(
                    json!({"id": format!("road_{}", rules.len()), "regions": ["place_0"],
                    "trigger": {"on": "every", "ticks": often + m.n(9)}, "steps": [step]}),
                );
            }
        }
    }
    json!({
        "enabled": true,
        "clock": {"seed": seed + 1, "day_ticks": 24},
        "resources": RESOURCES.map(|r| json!({"id": r})),
        "kinds": KINDS.map(|k| json!({"id": k})),
        "regions": places,
        "routes": ways,
        "entities": entities,
        "rules": rules,
    })
}

/// Something a player might ask for: where, about whom, and the steps.
pub fn random_command(spec: &Value, dice: &mut Dice) -> (usize, Option<usize>, Value) {
    let count = |key: &str| spec[key].as_array().map_or(0, Vec::len);
    let mut m = Maker {
        dice: Dice::new(dice.draw(), &[]),
        regions: count("regions"),
        people: count("entities"),
        routes: count("routes"),
    };
    let region = m.n(m.regions as u64) as usize;
    let who = (m.people > 0 && m.n(2) == 0).then(|| m.n(m.people as u64) as usize);
    let steps: Vec<Value> = (0..1 + m.n(3)).map(|_| m.step(who.is_some())).collect();
    (region, who, json!(steps))
}
