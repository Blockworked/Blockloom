//! The hour study 466 measures by: two settlements, 128 residents, 128
//! shipments on the road between them and 64 regions, a tick a second.

use serde_json::{Value, json};

pub const TICKS: i64 = 3600;

pub fn world() -> Value {
    let regions: Vec<Value> = (0..64)
        .map(|r| match r {
            0 => json!({"id": "west", "stock": {"food": 400, "goods": 200}, "room": {"goods": 400}}),
            1 => json!({"id": "east", "stock": {"food": 400, "goods": 200}, "room": {"goods": 400}}),
            _ => json!({"id": format!("wild{r}"), "stock": {"grass": 50 + r, "deer": r % 7}, "room": {"grass": 300}}),
        })
        .collect();
    // Hunters walk out into the wild country, traders the road.
    let mut routes: Vec<Value> = (0..62)
        .map(|r| {
            let name = |r: usize| regions[r]["id"].clone();
            json!({"id": format!("path{r}"), "from": name(r + 1), "to": name(r + 2), "ticks": 20 + r % 9})
        })
        .collect();
    routes.push(json!({"id": "road", "from": "west", "to": "east", "ticks": 64}));
    let entities: Vec<Value> = (0..128)
        .map(|p| {
            let kind = match p {
                0..=99 => "worker",
                100..=115 => "trader",
                _ => "hunter",
            };
            let home = if p % 2 == 0 { "west" } else { "east" };
            json!({"id": format!("p{p}"), "kind": kind, "home": home})
        })
        .collect();
    let towns = json!(["west", "east"]);
    let wild: Vec<Value> = (2..64).map(|r| regions[r]["id"].clone()).collect();
    let ship = |from: &str, to: &str| {
        json!({"id": format!("ship_{to}"), "regions": [from], "trigger": {"on": "every", "ticks": 1}, "phase": "leave",
            "quiet": true, "if": "stock.goods > 0", "steps": [{"do": "send", "resource": "goods", "amount": "1", "to": to}]})
    };
    json!({
        "enabled": true,
        "clock": {"tick_millis": 1000, "day_ticks": 600, "seed": 466},
        "limits": {"behind": 600},
        "resources": [{"id": "food"}, {"id": "goods"}, {"id": "grass"}, {"id": "deer"}],
        "kinds": [{"id": "worker"}, {"id": "trader"}, {"id": "hunter"}],
        "regions": regions,
        "routes": routes,
        "entities": entities,
        "rules": [
            {"id": "wake", "trigger": {"on": "every", "ticks": 600, "offset": 1}, "regions": towns, "each": "worker",
                "steps": [{"do": "signal", "signal": "shift", "about": "them", "after": "1 + roll(60)"}]},
            {"id": "shift", "trigger": {"on": "signal", "signal": "shift"}, "if": "hour < 420", "steps": [
                {"do": "use", "resource": "food", "amount": "1"},
                {"do": "make", "resource": "goods", "amount": "2 + chance(1, 4)", "up_to": true},
                {"do": "set", "field": "tired", "of": "them", "value": "hour / 60"},
                {"do": "signal", "signal": "shift", "about": "them", "after": "50 + roll(20)"}]},
            {"id": "fields", "trigger": {"on": "every", "ticks": 10}, "regions": towns, "phase": "make", "quiet": true,
                "steps": [{"do": "make", "resource": "food", "amount": "14"}]},
            {"id": "meals", "trigger": {"on": "every", "ticks": 200, "offset": 50}, "regions": towns, "phase": "use",
                "steps": [{"do": "use", "resource": "food", "amount": "count.worker + count.trader", "up_to": true},
                    {"do": "use", "resource": "goods", "amount": "stock.goods / 8", "up_to": true}]},
            ship("west", "east"),
            ship("east", "west"),
            {"id": "deal", "trigger": {"on": "every", "ticks": 150, "offset": 40}, "regions": ["west"], "each": "trader",
                "phase": "leave", "steps": [{"do": "travel", "to": "east"}]},
            {"id": "deal_back", "trigger": {"on": "every", "ticks": 150, "offset": 115}, "regions": ["east"], "each": "trader",
                "phase": "leave", "steps": [{"do": "travel", "to": "west"}]},
            {"id": "out", "trigger": {"on": "every", "ticks": 300, "offset": 9}, "regions": ["east"], "each": "hunter",
                "phase": "leave", "steps": [{"do": "travel", "to": "wild2"}]},
            {"id": "robbers", "trigger": {"on": "random", "rate": "2000"}, "regions": ["west"], "phase": "interrupt",
                "steps": [{"do": "route", "route": "road", "open": false},
                    {"do": "signal", "signal": "clear", "after": "5 + roll(20)"}]},
            {"id": "clear", "trigger": {"on": "signal", "signal": "clear"}, "regions": ["west"],
                "steps": [{"do": "route", "route": "road", "open": true}]},
            {"id": "grow", "trigger": {"on": "every", "ticks": 5}, "regions": wild, "phase": "make", "quiet": true,
                "steps": [{"do": "make", "resource": "grass", "amount": "2 + stock.grass / 60", "up_to": true}]},
            {"id": "graze", "trigger": {"on": "every", "ticks": 7}, "regions": wild, "phase": "use", "quiet": true,
                "steps": [{"do": "use", "resource": "grass", "amount": "stock.deer", "up_to": true}]},
            {"id": "fawns", "trigger": {"on": "every", "ticks": 90}, "regions": wild, "phase": "finish",
                "if": "stock.deer > 1 and stock.deer < 60 and stock.grass > 40",
                "steps": [{"do": "make", "resource": "deer", "amount": "stock.deer / 6 + roll(2)"}]},
        ],
    })
}
