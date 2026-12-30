//! Three games around a living world. In one, two villages farm, forge and
//! trade, and five people with names go on doing it with the player in
//! another scene or the game closed. One has no people in it at all: grass,
//! rabbits and foxes in three meadows. The last is a valley's weather: snow
//! that melts into a river, a dam, and two fields that want its water.

use super::super::genres::{actor_at, body, cuboid, finish, num, op, place, start, strand};
use super::super::presets::PlayerPreset;
use crate::blocks::{InstructionKind as K, Strand};
use crate::living::LivingSpec;
use crate::project::{Actor, Project, Scene};
use crate::scene::{Axis, Mode, Visual};
use crate::ui::{UiAnchor, UiProp};
use crate::value::{Op, Value};
use serde_json::json;
use std::sync::Arc;

pub(super) fn read(verb: &str, args: &[&str]) -> Value {
    let args = std::iter::once(verb).chain(args.iter().copied());
    op(
        Op::from_name(crate::verbs::OPERATOR),
        args.map(Value::text).collect(),
    )
}

pub(super) fn act(verb: &str, args: Vec<Value>) -> K {
    K::Verb {
        verb: verb.to_string(),
        args,
    }
}

pub(super) fn join(parts: Vec<Value>) -> Value {
    op(Op::Join, parts)
}

pub(super) fn say(text: impl Into<Value>) -> K {
    K::Say { text: text.into() }
}

pub(super) fn label(
    name: &str,
    anchor: UiAnchor,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Vec<K> {
    vec![
        K::ShowLabel {
            element: Value::text(name),
            text: Value::text(""),
            anchor,
            x: num(x),
            y: num(y),
            width: num(width),
            height: num(height),
            parent: Value::text(""),
        },
        K::SetUiProp {
            prop: UiProp::Background,
            element: Value::text(name),
            value: Value::text("#101725dc"),
        },
        K::SetUiProp {
            prop: UiProp::Padding,
            element: Value::text(name),
            value: num(10.0),
        },
    ]
}

pub(super) fn write(name: &str, text: Value) -> K {
    K::SetUiProp {
        prop: UiProp::Text,
        element: Value::text(name),
        value: text,
    }
}

/// Says what became of what was just asked of the world.
fn answer(done: &str) -> Vec<K> {
    vec![
        K::Wait { duration: num(0.1) },
        K::IfElse {
            condition: op(Op::Eq, vec![read("living_answer", &[]), Value::text("")]),
            then_body: body(vec![write("news", Value::text(done))]),
            else_body: body(vec![write("news", read("living_answer", &[]))]),
        },
    ]
}

fn news(x: i32, message: &str, text: &str) -> Strand {
    strand(
        x,
        vec![
            K::WhenMessage {
                name: message.to_string(),
            },
            write("news", Value::text(text)),
        ],
    )
}

pub(super) fn key(x: i32, key: &str, then: Vec<K>) -> Strand {
    let mut kinds = vec![K::WhenKeyPressed {
        key: key.to_string(),
    }];
    kinds.extend(then);
    strand(x, kinds)
}

/// An actor that is only there for others to be made from.
fn mold(name: &str, visual: Visual, strands: Vec<Strand>) -> Actor {
    let mut actor = actor_at(name, visual, [0.0, -50.0, 0.0]);
    actor.components.set_visible(false);
    actor.graph.strands = strands.into_iter().map(Arc::new).collect();
    actor
}

fn villages() -> LivingSpec {
    serde_json::from_value(json!({
        "enabled": true,
        "clock": {"tick_millis": 500, "day_ticks": 24, "seed": 12, "away": true, "away_limit": 2400},
        "resources": [{"id": "grain"}, {"id": "tools"}],
        "kinds": [
            {"id": "farmer", "actor": "Farmer"},
            {"id": "smith", "actor": "Smith"},
            {"id": "trader", "actor": "Trader"},
        ],
        "regions": [
            {"id": "ashford", "center": [-24, 0.9, 0], "radius": 34, "spread": 5,
                "stock": {"grain": 40, "tools": 2}, "room": {"grain": 150}, "fields": {"sky": "clear", "price": 2, "mouths": 16}},
            {"id": "brook", "center": [24, 0.9, 0], "radius": 34, "spread": 5,
                "stock": {"grain": 15, "tools": 4}, "room": {"grain": 150}, "fields": {"sky": "clear", "price": 6, "mouths": 20}},
        ],
        "routes": [{"id": "river_road", "from": "ashford", "to": "brook", "ticks": 14, "path": [[-8, 0.9, 7], [8, 0.9, 7]]}],
        "entities": [
            {"id": "mara", "name": "Mara", "kind": "farmer", "home": "ashford",
                "relations": [{"to": "odo", "relation": "friend", "value": 5}]},
            {"id": "odo", "name": "Odo", "kind": "farmer", "home": "ashford"},
            {"id": "tobin", "name": "Tobin", "kind": "trader", "home": "ashford"},
            {"id": "ilse", "name": "Ilse", "kind": "smith", "home": "brook"},
            {"id": "rafe", "name": "Rafe", "kind": "farmer", "home": "brook"},
        ],
        "rules": [
            {"id": "field_work", "name": "Field work", "trigger": {"on": "every", "ticks": 6}, "each": "farmer",
                "if": "field.sky == \"clear\"",
                "steps": [{"do": "make", "resource": "grain", "amount": "2 + min(2, stock.tools)"}]},
            {"id": "wear", "name": "Tools wear out", "trigger": {"on": "every", "ticks": 48}, "phase": "use",
                "steps": [{"do": "use", "resource": "tools", "amount": "1 + stock.tools / 8", "up_to": true}]},
            {"id": "supper", "name": "Supper", "trigger": {"on": "every", "ticks": 24, "offset": 18}, "phase": "use",
                "steps": [
                    {"do": "use", "resource": "grain", "amount": "field.mouths + count.trader", "up_to": true},
                    {"do": "set", "field": "hungry", "value": "short"},
                    {"do": "set", "field": "price", "value": "max(1, 8 - stock.grain / 12)"}]},
            {"id": "forge", "name": "The forge", "regions": ["brook"], "trigger": {"on": "every", "ticks": 8}, "each": "smith",
                "if": "stock.tools < 12",
                "steps": [{"do": "use", "resource": "grain", "amount": "3"}, {"do": "make", "resource": "tools", "amount": "1"}]},
            {"id": "market", "name": "Market day", "regions": ["ashford"], "trigger": {"on": "every", "ticks": 24, "offset": 7},
                "phase": "leave", "each": "trader", "if": "stock.grain >= 25", "steps": [
                    {"do": "send", "resource": "grain", "amount": "min(stock.grain - 10, 12 + 2 * known.price)", "to": "brook", "with": "them"},
                    {"do": "tell", "message": "trader left"}]},
            {"id": "trade", "name": "Trade", "regions": ["brook"], "trigger": {"on": "arrival", "resource": "grain"}, "steps": [
                    {"do": "learn", "field": "price"},
                    {"do": "relate", "to": "ilse", "relation": "trust", "by": "1"},
                    {"do": "tell", "message": "trader arrived"},
                    {"do": "signal", "signal": "home", "about": "them", "after": "3"}]},
            {"id": "way_home", "name": "The way home", "regions": ["brook"], "trigger": {"on": "signal", "signal": "home"},
                "retry": 4, "if": "stock.tools > 1", "steps": [
                    {"do": "send", "resource": "tools", "amount": "min(3, stock.tools - 1)", "to": "ashford", "with": "them"}],
                "else": [{"do": "travel", "to": "ashford"}]},
            {"id": "storm", "name": "Storm", "regions": ["ashford"], "trigger": {"on": "random", "rate": "12000"}, "phase": "weather",
                "if": "field.sky == \"clear\"", "steps": [
                    {"do": "set", "field": "sky", "value": "\"storm\""},
                    {"do": "route", "route": "river_road", "open": false},
                    {"do": "signal", "signal": "clear_up", "after": "10 + roll(12)"},
                    {"do": "tell", "message": "storm"}]},
            {"id": "clear_up", "name": "It clears up", "regions": ["ashford"], "trigger": {"on": "signal", "signal": "clear_up"},
                "phase": "weather", "steps": [
                    {"do": "set", "field": "sky", "value": "\"clear\""},
                    {"do": "route", "route": "river_road", "open": true}]},
            {"id": "festival", "name": "Festival", "trigger": {"on": "signal", "signal": "festival"}, "if": "stock.grain >= 20",
                "steps": [
                    {"do": "use", "resource": "grain", "amount": "10"},
                    {"do": "relate", "who": "mara", "to": "odo", "relation": "friend", "by": "2"},
                    {"do": "tell", "message": "festival"}],
                "else": [{"do": "note", "text": "There was too little grain for a festival"}]},
        ],
    }))
    .expect("the sample's own world")
}

/// What both scenes show: the villages' numbers, wherever the player is.
fn board(elsewhere: &str) -> Vec<Strand> {
    let village = |id: &str, name: &str| {
        write(
            id,
            join(vec![
                Value::text(name),
                Value::text(": "),
                read("living_stock", &["grain", id]),
                Value::text(" grain, "),
                read("living_stock", &["tools", id]),
                Value::text(" tools, "),
                read("living_count", &["any", id]),
                Value::text(" people, "),
                read("living_field", &["sky", id]),
            ]),
        )
    };
    let mut show = vec![K::WhenSceneStarts];
    for (at, id) in ["time", "ashford", "brook", "tobin", "news"]
        .into_iter()
        .enumerate()
    {
        show.extend(label(
            id,
            UiAnchor::TopLeft,
            16.0,
            16.0 + 44.0 * at as f64,
            500.0,
            38.0,
        ));
    }
    show.extend(label("keys", UiAnchor::Bottom, 0.0, -18.0, 900.0, 38.0));
    show.push(write(
        "keys",
        Value::text(format!(
            "1 Give Ashford 10 grain    2 Plan a festival    3 Stop Tobin on the road    M Go to {elsewhere}"
        )),
    ));
    show.push(write(
        "news",
        Value::text("The villages go on wherever you are."),
    ));
    show.push(K::Forever {
        body: body(vec![
            write(
                "time",
                join(vec![
                    Value::text("Day "),
                    read("living_time", &["day"]),
                    Value::text(", hour "),
                    read("living_time", &["hour"]),
                ]),
            ),
            village("ashford", "Ashford"),
            village("brook", "Brook"),
            K::IfElse {
                condition: op(
                    Op::Eq,
                    vec![
                        read("living_about", &["going to", "tobin"]),
                        Value::text(""),
                    ],
                ),
                then_body: body(vec![write(
                    "tobin",
                    join(vec![
                        Value::text("Tobin is in "),
                        read("living_about", &["region", "tobin"]),
                    ]),
                )]),
                else_body: body(vec![write(
                    "tobin",
                    join(vec![
                        Value::text("Tobin reaches "),
                        read("living_about", &["going to", "tobin"]),
                        Value::text(" in "),
                        read("living_about", &["ticks to go", "tobin"]),
                        Value::text(" hours"),
                    ]),
                )]),
            },
            K::Wait { duration: num(0.2) },
        ]),
    });
    let mut give = vec![act(
        "living_change",
        vec![Value::text("grain"), Value::text("ashford"), num(10.0)],
    )];
    give.extend(answer("You gave Ashford 10 grain."));
    let mut plan = vec![act(
        "living_signal",
        vec![
            Value::text("festival"),
            Value::text("ashford"),
            Value::text("nobody"),
            num(12.0),
        ],
    )];
    plan.extend(answer("Ashford holds a festival in 12 hours."));
    let mut stop = vec![act("living_hold", vec![Value::text("tobin"), num(6.0)])];
    stop.extend(answer("Tobin stops to talk for 6 hours."));
    vec![
        strand(0, show),
        news(340, "storm", "A storm closed the river road."),
        news(640, "trader left", "Tobin set out with grain for Brook."),
        news(940, "trader arrived", "Tobin brought grain to Brook."),
        news(1240, "festival", "Ashford is having a festival!"),
        key(1540, "1", give),
        key(1840, "2", plan),
        key(2140, "3", stop),
        key(
            2440,
            "m",
            vec![K::SwitchScene {
                scene: Value::text(elsewhere),
                transition: Value::text("Fade"),
            }],
        ),
    ]
}

fn ground(scene: &mut Scene, color: &str) {
    if let Some(ground) = scene.actors.iter_mut().find(|a| a.name == "Ground") {
        ground.components.set_visual(Visual::Plane {
            color: color.into(),
            size: [140.0, 80.0],
        });
    }
}

pub(super) fn two_villages(name: &str, mode: Mode) -> Result<Project, String> {
    if !mode.is_3d() {
        return Err("the two villages template is 3D only".to_string());
    }
    let (mut project, library, _) = start(name, mode, PlayerPreset::TopDown3d, |scene| {
        ground(scene, "#4F7A4A");
        if let Some(player) = scene.actors.iter_mut().find(|a| a.name == "Player") {
            player.components.placement_mut().position = [-15.0, 1.0, 9.0];
        }
    })?;
    let home = project.active_scene.clone();
    project.rename_scene(&home, "Villages")?;
    let scene = project.active_scene_mut();
    let wood = "#8A5A3B";
    for (at, size, color) in [
        // Ashford: houses around a field.
        ([-33.0, 1.5, -6.0], [5.0, 3.0, 4.0], wood),
        ([-24.0, 1.5, -9.0], [4.0, 3.0, 4.0], "#9C6B45"),
        ([-15.0, 1.5, -7.0], [5.0, 3.0, 4.0], wood),
        ([-33.0, 0.1, 9.0], [10.0, 0.2, 8.0], "#D9B44A"),
        // Brook: a forge and two houses.
        ([24.0, 2.0, -9.0], [6.0, 4.0, 5.0], "#5D6470"),
        ([33.0, 1.5, -5.0], [4.0, 3.0, 4.0], "#7B6D8D"),
        ([15.0, 1.5, -7.0], [4.0, 3.0, 4.0], "#7B6D8D"),
        ([34.0, 0.1, 9.0], [8.0, 0.2, 7.0], "#D9B44A"),
    ] {
        let name = if size[1] < 1.0 { "Field" } else { "House" };
        place(
            scene,
            &library,
            actor_at(name, cuboid(color, size), at),
            None,
            false,
        )?;
    }
    for (at, turn, long) in [
        ([-16.0, 0.03, 3.5], -23.0, 18.0),
        ([0.0, 0.03, 7.0], 0.0, 17.0),
        ([16.0, 0.03, 3.5], 23.0, 18.0),
    ] {
        let mut road = actor_at("Road", cuboid("#B79F7A", [long, 0.05, 2.2]), at);
        road.components.placement_mut().rotation[1] = turn;
        scene.add_actor(road);
    }
    // Who the people of the living world appear as. Each says who they are.
    for (name, color) in [
        ("Farmer", "#58B368"),
        ("Smith", "#D1495B"),
        ("Trader", "#EDAE49"),
    ] {
        let hello = strand(
            0,
            vec![
                K::WhenCloned,
                K::Wait { duration: num(0.1) },
                say(read("living_about", &["name", "me"])),
            ],
        );
        scene.add_actor(mold(
            name,
            Visual::Capsule {
                color: color.into(),
                radius: 0.45,
                height: 1.8,
            },
            vec![hello],
        ));
    }
    let mut sign = actor_at("Board", cuboid(wood, [2.4, 1.6, 0.2]), [-19.0, 1.2, 12.0]);
    sign.graph.strands = board("Hills").into_iter().map(Arc::new).collect();
    scene.add_actor(sign);

    // Somewhere else: nothing of the villages is loaded here.
    let hills = project.add_scene("Hills", Some(mode));
    let scene = project.active_scene_mut();
    scene.add_actor(actor_at(
        "Ground",
        Visual::Plane {
            color: "#6C8E68".into(),
            size: [140.0, 80.0],
        },
        [0.0, 0.0, 0.0],
    ));
    for (at, size) in [
        ([-9.0, 2.0, -9.0], 4.0),
        ([2.0, 3.0, -13.0], 6.0),
        ([12.0, 1.5, -8.0], 3.0),
    ] {
        scene.add_actor(actor_at(
            "Hill",
            Visual::Sphere {
                color: "#5C7C58".into(),
                radius: size,
            },
            at,
        ));
    }
    let mut sign = actor_at("Board", cuboid(wood, [2.4, 1.6, 0.2]), [0.0, 1.2, 0.0]);
    sign.graph.strands = board("Villages").into_iter().map(Arc::new).collect();
    scene.add_actor(sign);
    debug_assert_ne!(hills, home);
    project.set_default_scene(&home)?;
    project.set_active_scene(&home)?;
    project.living = villages();
    Ok(finish(project, library))
}

fn meadows() -> LivingSpec {
    let meadow = |id: &str, name: &str, x: i32, grass: i64, rabbits: i64, foxes: i64| {
        json!({"id": id, "name": name, "center": [x, 0, 0], "spread": 105,
            "stock": {"grass": grass, "rabbits": rabbits, "foxes": foxes}, "room": {"grass": 200},
            "fields": {"rain": 6}})
    };
    serde_json::from_value(json!({
        "enabled": true,
        "clock": {"tick_millis": 250, "day_ticks": 40, "seed": 7},
        "resources": [{"id": "grass"}, {"id": "rabbits"}, {"id": "foxes"}],
        "regions": [
            meadow("west", "West meadow", -240, 120, 30, 2),
            meadow("middle", "Middle meadow", 0, 80, 12, 1),
            meadow("east", "East meadow", 240, 160, 8, 0),
        ],
        "routes": [
            {"id": "west_gap", "from": "west", "to": "middle", "ticks": 6},
            {"id": "east_gap", "from": "middle", "to": "east", "ticks": 6},
        ],
        "crowds": [
            {"resource": "rabbits", "actor": "Rabbit", "each": 3, "most": 12},
            {"resource": "foxes", "actor": "Fox", "each": 1, "most": 6},
        ],
        "rules": [
            {"id": "grow", "name": "Grass grows", "trigger": {"on": "every", "ticks": 2}, "quiet": true,
                "steps": [{"do": "make", "resource": "grass", "amount": "field.rain + stock.grass / 25"}]},
            {"id": "graze", "name": "Rabbits graze", "trigger": {"on": "every", "ticks": 4}, "phase": "use", "quiet": true,
                "steps": [
                    {"do": "use", "resource": "grass", "amount": "stock.rabbits / 2", "up_to": true},
                    {"do": "use", "resource": "rabbits", "amount": "short / 2", "up_to": true}]},
            {"id": "litters", "name": "Litters", "trigger": {"on": "every", "ticks": 10}, "phase": "finish", "quiet": true,
                "if": "stock.rabbits >= 2 and stock.grass > 20",
                "steps": [{"do": "make", "resource": "rabbits", "amount": "successes(stock.rabbits, 1, 3)"}]},
            {"id": "hunt", "name": "Foxes hunt", "trigger": {"on": "every", "ticks": 8}, "phase": "interrupt", "quiet": true,
                "if": "stock.foxes > 0",
                "steps": [{"do": "use", "resource": "rabbits", "amount": "successes(stock.foxes * 3, stock.rabbits, stock.rabbits + 25)", "up_to": true}]},
            {"id": "cubs", "name": "Cubs", "trigger": {"on": "every", "ticks": 40}, "phase": "finish",
                "if": "stock.foxes >= 1 and stock.rabbits > 20 * stock.foxes",
                "steps": [{"do": "make", "resource": "foxes", "amount": "1"}],
                "else": [{"do": "use", "resource": "foxes", "amount": "max(0, stock.foxes - stock.rabbits / 6)", "up_to": true}]},
            {"id": "wander_east", "name": "Rabbits wander east", "regions": ["west", "middle"],
                "trigger": {"on": "stock", "resource": "rabbits", "amount": 45}, "phase": "leave",
                "steps": [{"do": "send", "resource": "rabbits", "amount": "12", "to": "middle"}]},
            {"id": "wander_west", "name": "Rabbits wander west", "regions": ["east"],
                "trigger": {"on": "stock", "resource": "rabbits", "amount": 45}, "phase": "leave",
                "steps": [{"do": "send", "resource": "rabbits", "amount": "12", "to": "middle"}]},
            {"id": "follow", "name": "Foxes follow", "regions": ["middle"], "trigger": {"on": "arrival", "resource": "rabbits"},
                "if": "stock.foxes >= 2 and chance(1, 2)", "phase": "leave",
                "steps": [{"do": "send", "resource": "foxes", "amount": "1", "to": "east"}]},
            {"id": "drought", "name": "Drought", "trigger": {"on": "random", "rate": "2500"}, "phase": "weather",
                "steps": [
                    {"do": "set", "field": "rain", "value": "1"},
                    {"do": "signal", "signal": "rain", "after": "60 + roll(60)"},
                    {"do": "tell", "message": "drought"}]},
            {"id": "rain", "name": "Rain", "trigger": {"on": "signal", "signal": "rain"}, "phase": "weather",
                "steps": [{"do": "set", "field": "rain", "value": "6"}]},
        ],
    }))
    .expect("the sample's own world")
}

pub(super) fn wild_meadows(name: &str, mode: Mode) -> Result<Project, String> {
    if mode.is_3d() {
        return Err("the wild meadows template is 2D only".to_string());
    }
    let mut project = Project::starter(name, mode);
    let scene = project.active_scene_mut();
    scene.actors.clear();
    scene.world.gravity = [0.0; 3];
    scene.world.background = "#23402B".into();
    let mut show = vec![K::WhenStarted];
    for (id, name, x) in [
        ("west", "West meadow", -240.0),
        ("middle", "Middle meadow", 0.0),
        ("east", "East meadow", 240.0),
    ] {
        scene.add_actor(actor_at(
            name,
            Visual::Circle {
                color: "#4F7F45".into(),
                radius: 115.0,
            },
            [x as f32, 0.0, -1.0],
        ));
        show.extend(label(id, UiAnchor::Center, x, 165.0, 220.0, 38.0));
    }
    show.extend(label("keys", UiAnchor::Bottom, 0.0, -16.0, 520.0, 38.0));
    show.push(write(
        "keys",
        Value::text("1 Bring a fox to the east    2 Make it rain everywhere"),
    ));
    let line = |id: &str| {
        write(
            id,
            join(vec![
                read("living_stock", &["grass", id]),
                Value::text(" grass  "),
                read("living_stock", &["rabbits", id]),
                Value::text(" rabbits  "),
                read("living_stock", &["foxes", id]),
                Value::text(" foxes"),
            ]),
        )
    };
    show.push(K::Forever {
        body: body(vec![
            line("west"),
            line("middle"),
            line("east"),
            K::Wait { duration: num(0.2) },
        ]),
    });
    let rain = ["west", "middle", "east"]
        .map(|id| {
            act(
                "living_signal",
                vec![
                    Value::text("rain"),
                    Value::text(id),
                    Value::text("nobody"),
                    num(0.0),
                ],
            )
        })
        .to_vec();
    let mut keeper = actor_at(
        "Keeper",
        Visual::Rect {
            color: "#23402B".into(),
            size: [2.0, 2.0],
        },
        [0.0, -200.0, 0.0],
    );
    keeper.graph.strands = vec![
        strand(0, show),
        key(
            340,
            "1",
            vec![act(
                "living_change",
                vec![Value::text("foxes"), Value::text("east"), num(1.0)],
            )],
        ),
        key(640, "2", rain),
    ]
    .into_iter()
    .map(Arc::new)
    .collect();
    // First in the list, so it is what the editor opens with.
    scene.actors.insert(0, keeper);
    for (name, color, size, hop) in [
        ("Rabbit", "#EFE6D8", [9.0, 7.0], 7.0),
        ("Fox", "#E07A2F", [15.0, 9.0], 11.0),
    ] {
        let turn = |a: f64, b: f64| K::Turn {
            axis: Axis::Z,
            degrees: op(Op::Random, vec![num(a), num(b)]),
        };
        // Out and back, so nobody wanders off.
        let hops = strand(
            0,
            vec![
                K::WhenCloned,
                turn(0.0, 360.0),
                K::Forever {
                    body: body(vec![
                        K::Wait {
                            duration: op(Op::Random, vec![num(0.3), num(1.4)]),
                        },
                        K::Move { steps: num(hop) },
                        K::Wait {
                            duration: op(Op::Random, vec![num(0.3), num(1.4)]),
                        },
                        K::Move { steps: num(-hop) },
                        turn(-40.0, 40.0),
                    ]),
                },
            ],
        );
        scene.add_actor(mold(
            name,
            Visual::Rect {
                color: color.into(),
                size,
            },
            vec![hops],
        ));
    }
    project.living = meadows();
    Ok(project)
}

/// Where the valley's places are, and how wide.
const VALLEY: [(&str, &str, [f32; 2], f32); 4] = [
    ("peak", "The peak", [-330.0, 130.0], 62.0),
    ("high_field", "High field", [-115.0, 40.0], 62.0),
    ("low_field", "Low field", [115.0, -40.0], 62.0),
    ("sea", "The sea", [340.0, -130.0], 58.0),
];

/// A year is a day of the world's clock, 120 ticks: it snows until 28, thaws
/// from 30, and snows again from 100. Water is only ever moved, so what the
/// high field keeps is missing further down.
fn valley() -> LivingSpec {
    let holds = [
        json!({"snow": 40}),
        json!({"water": 40}),
        json!({"water": 20}),
        json!({}),
    ];
    let regions: Vec<_> = VALLEY
        .into_iter()
        .zip(holds)
        .map(|((id, name, [x, y], wide), stock)| {
            let fields = match id {
                "high_field" => json!({"gate": 5, "harvest": 0}),
                "low_field" => json!({"harvest": 0}),
                _ => json!({}),
            };
            json!({"id": id, "name": name, "center": [x, y, 0], "spread": wide - 8.0, "stock": stock, "fields": fields})
        })
        .collect();
    serde_json::from_value(json!({
        "enabled": true,
        "clock": {"tick_millis": 400, "day_ticks": 120, "seed": 21, "away": true, "away_limit": 1200},
        "resources": [{"id": "snow"}, {"id": "water"}, {"id": "crops"}],
        "regions": regions,
        "routes": [
            {"id": "stream", "from": "peak", "to": "high_field", "ticks": 3, "both_ways": false},
            {"id": "river", "from": "high_field", "to": "low_field", "ticks": 5, "both_ways": false},
            {"id": "mouth", "from": "low_field", "to": "sea", "ticks": 3, "both_ways": false},
        ],
        "crowds": [
            {"resource": "snow", "actor": "Snow", "each": 6, "most": 24},
            {"resource": "water", "actor": "Drop", "each": 5, "most": 24},
            {"resource": "crops", "actor": "Crop", "each": 4, "most": 16},
        ],
        "rules": [
            {"id": "snowfall", "name": "Snowfall", "regions": ["peak"], "trigger": {"on": "every", "ticks": 3},
                "phase": "weather", "quiet": true, "if": "hour < 28 or hour >= 100",
                "steps": [{"do": "make", "resource": "snow", "amount": "5 + roll(8)"}]},
            {"id": "melt", "name": "Snow melts", "regions": ["peak"], "trigger": {"on": "every", "ticks": 2},
                "quiet": true, "if": "hour >= 30 and hour < 100 and stock.snow > 0", "steps": [
                    {"do": "use", "resource": "snow", "amount": "(hour - 20) / 5", "up_to": true},
                    {"do": "make", "resource": "water", "amount": "(hour - 20) / 5 - short"},
                    {"do": "send", "resource": "water", "amount": "stock.water", "to": "high_field"}]},
            {"id": "shower", "name": "A shower", "regions": ["high_field", "low_field"],
                "trigger": {"on": "random", "rate": "40000"}, "phase": "weather", "if": "hour >= 30 and hour < 100",
                "steps": [
                    {"do": "make", "resource": "water", "amount": "4 + roll(8)"},
                    {"do": "tell", "message": "shower"}]},
            {"id": "gate", "name": "Through the gate", "regions": ["high_field"], "trigger": {"on": "every", "ticks": 2},
                "phase": "leave", "quiet": true, "if": "field.gate > 0 and stock.water > 0", "steps": [
                    {"do": "send", "resource": "water", "amount": "min(field.gate, stock.water)", "to": "low_field"}]},
            {"id": "spill", "name": "Over the dam", "regions": ["high_field"],
                "trigger": {"on": "stock", "resource": "water", "amount": 120}, "phase": "finish", "steps": [
                    {"do": "send", "resource": "water", "amount": "80", "to": "low_field"},
                    {"do": "tell", "message": "spill"}]},
            {"id": "flood", "name": "Flood", "regions": ["low_field"],
                "trigger": {"on": "stock", "resource": "water", "amount": 90}, "phase": "interrupt", "steps": [
                    {"do": "use", "resource": "crops", "amount": "stock.crops / 2", "up_to": true},
                    {"do": "tell", "message": "flood"}]},
            {"id": "growing", "name": "Crops grow", "regions": ["high_field", "low_field"],
                "trigger": {"on": "every", "ticks": 5}, "quiet": true, "if": "hour >= 35 and hour < 98", "steps": [
                    {"do": "use", "resource": "water", "amount": "8", "up_to": true},
                    {"do": "make", "resource": "crops", "amount": "(8 - short) / 2"}]},
            {"id": "harvest", "name": "Harvest", "regions": ["high_field", "low_field"],
                "trigger": {"on": "every", "ticks": 120, "offset": 98}, "phase": "finish", "steps": [
                    {"do": "set", "field": "harvest", "value": "stock.crops"},
                    {"do": "use", "resource": "crops", "amount": "stock.crops", "up_to": true},
                    {"do": "tell", "message": "harvest"}]},
            {"id": "to_sea", "name": "Out to sea", "regions": ["low_field"], "trigger": {"on": "every", "ticks": 2},
                "phase": "leave", "quiet": true, "if": "stock.water > 25", "steps": [
                    {"do": "send", "resource": "water", "amount": "min(8, stock.water - 25)", "to": "sea"}]},
            {"id": "sun", "name": "The sun takes it up", "regions": ["sea"], "trigger": {"on": "every", "ticks": 2},
                "phase": "use", "quiet": true, "if": "stock.water > 40",
                "steps": [{"do": "use", "resource": "water", "amount": "4"}]},
        ],
    }))
    .expect("the sample's own world")
}

pub(super) fn thaw_valley(name: &str, mode: Mode) -> Result<Project, String> {
    if mode.is_3d() {
        return Err("the thaw valley template is 2D only".to_string());
    }
    let mut project = Project::starter(name, mode);
    let scene = project.active_scene_mut();
    scene.actors.clear();
    scene.world.gravity = [0.0; 3];
    scene.world.background = "#2B3A33".into();
    for pair in VALLEY.windows(2) {
        let ([ax, ay], [bx, by]) = (pair[0].2, pair[1].2);
        let river = Visual::Rect {
            color: "#3E7CB1".into(),
            size: [(bx - ax).hypot(by - ay), 12.0],
        };
        let mut river = actor_at("River", river, [(ax + bx) / 2.0, (ay + by) / 2.0, -2.0]);
        river.components.placement_mut().rotation[2] = (by - ay).atan2(bx - ax).to_degrees();
        scene.add_actor(river);
    }
    let mut show = vec![K::WhenStarted];
    let colors = ["#7E8B96", "#6F8F4A", "#6F8F4A", "#24557A"];
    for ((id, name, [x, y], wide), color) in VALLEY.into_iter().zip(colors) {
        let ground = Visual::Circle {
            color: color.into(),
            radius: wide,
        };
        scene.add_actor(actor_at(name, ground, [x, y, -1.0]));
        let above = f64::from(y + wide) + 24.0;
        let room = if id.ends_with("field") { 300.0 } else { 150.0 };
        show.extend(label(
            id,
            UiAnchor::Center,
            f64::from(x),
            -above,
            room,
            38.0,
        ));
    }
    show.extend(label("time", UiAnchor::TopRight, -16.0, 16.0, 230.0, 38.0));
    show.extend(label(
        "news",
        UiAnchor::BottomLeft,
        16.0,
        -64.0,
        470.0,
        38.0,
    ));
    show.push(write(
        "news",
        Value::text("Water kept up here is missing down there."),
    ));
    show.extend(label(
        "keys",
        UiAnchor::BottomLeft,
        16.0,
        -16.0,
        760.0,
        38.0,
    ));
    show.push(write(
        "keys",
        Value::text(
            "1 Shut the gate    2 Half open    3 Wide open    4 Take 20 water for the town",
        ),
    ));
    let line = |id: &str, parts: &[(&str, &str, &str)]| {
        let mut words = vec![];
        for (verb, what, after) in parts {
            words.push(read(verb, &[what, id]));
            words.push(Value::text(*after));
        }
        write(id, join(words))
    };
    let field = [
        ("living_stock", "water", " water  "),
        ("living_stock", "crops", " crops  last "),
        ("living_field", "harvest", ""),
    ];
    let season = |from: f64, name: &str, otherwise: Vec<K>| K::IfElse {
        condition: op(
            Op::Gt,
            vec![read("living_time", &["hour"]), num(from - 1.0)],
        ),
        then_body: body(vec![write(
            "time",
            join(vec![
                Value::text("Year "),
                op(Op::Add, vec![read("living_time", &["day"]), num(1.0)]),
                Value::text(format!(", {name}")),
            ]),
        )]),
        else_body: body(otherwise),
    };
    let time = season(
        100.0,
        "first snow",
        vec![season(
            60.0,
            "summer",
            vec![season(
                30.0,
                "the thaw",
                vec![season(0.0, "winter", vec![])],
            )],
        )],
    );
    show.push(K::Forever {
        body: body(vec![
            time,
            line("peak", &[("living_stock", "snow", " snow")]),
            line("high_field", &field),
            line("low_field", &field),
            line("sea", &[("living_stock", "water", " water")]),
            K::Wait { duration: num(0.2) },
        ]),
    });
    let mut strands = vec![
        strand(0, show),
        news(340, "shower", "A shower."),
        news(640, "spill", "The dam is full and runs over!"),
        news(
            940,
            "flood",
            "The low field is flooded. Half its crops are gone.",
        ),
        news(1240, "harvest", "The harvest is in."),
    ];
    for (at, (name, gate, done)) in [
        (
            "1",
            0.0,
            "The gate is shut. The high field keeps the water.",
        ),
        ("2", 5.0, "The gate is half open."),
        ("3", 14.0, "The gate is wide open."),
    ]
    .into_iter()
    .enumerate()
    {
        let set = act(
            "living_set",
            vec![Value::text("gate"), Value::text("high_field"), num(gate)],
        );
        let mut then = vec![set];
        then.extend(answer(done));
        strands.push(key(1540 + 300 * at as i32, name, then));
    }
    let take = act(
        "living_change",
        vec![Value::text("water"), Value::text("high_field"), num(-20.0)],
    );
    let mut then = vec![take];
    then.extend(answer("The town took 20 water from the high field."));
    strands.push(key(2440, "4", then));
    let mut keeper = actor_at(
        "Keeper",
        Visual::Rect {
            color: "#2B3A33".into(),
            size: [2.0, 2.0],
        },
        [0.0, -260.0, 0.0],
    );
    keeper.graph.strands = strands.into_iter().map(Arc::new).collect();
    // First in the list, so it is what the editor opens with.
    scene.actors.insert(0, keeper);
    for (name, color, size) in [
        ("Snow", "#F4F8FB", [8.0, 8.0]),
        ("Drop", "#58A9E0", [6.0, 9.0]),
        ("Crop", "#E3C04B", [6.0, 14.0]),
    ] {
        let visual = Visual::Rect {
            color: color.into(),
            size,
        };
        scene.add_actor(mold(name, visual, vec![]));
    }
    project.living = valley();
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::living::provider::Providers;
    use crate::living::spec::Datum;
    use crate::living::state::Holder;
    use crate::living::{Id, World, rules};

    fn world(spec: &LivingSpec) -> World {
        let problems = rules::check(spec);
        assert!(problems.iter().all(|p| p.warning), "{problems:?}");
        World::new(spec, &Providers::default()).unwrap()
    }

    fn pass(w: &mut World, ticks: i64) {
        for _ in 0..ticks {
            w.pass(1);
            w.catch_up();
        }
    }

    /// A hundred days on: everybody lives, both villages trade and nothing
    /// was made out of nothing.
    #[test]
    fn the_villages_get_by() {
        let mut w = world(&villages());
        pass(&mut w, 2400);
        w.audit().unwrap();
        let s = w.look();
        let who = |id: &str| s.entity(&Id::parse(id).unwrap()).unwrap() as usize;
        let ilse = who("ilse") as u32;
        let trust = s.tables.words.find(&Id::parse("trust").unwrap()).unwrap();
        let trades = crate::living::tx::relation_of(&s.entities[who("tobin")], ilse, trust);
        assert!(trades > 40, "Tobin traded {trades} times");
        assert!(s.entities.iter().all(|e| e.died.is_none()));
        assert!(s.refused.values().all(|r| !r.why.is_fault()));
        for region in &s.regions {
            assert!(region.stock[0] > 0, "{:?}", region.stock);
        }
    }

    /// Ten thousand ticks of meadow: rabbits neither die out everywhere nor
    /// cover the world.
    #[test]
    fn the_meadows_stay_alive() {
        let mut w = world(&meadows());
        let rabbits = 1;
        let mut most = 0;
        for _ in 0..100 {
            pass(&mut w, 100);
            let all: i64 = (0..3).map(|r| w.stock(Holder::Region(r), rabbits)).sum();
            assert!(all > 0, "no rabbits at tick {}", w.tick());
            most = most.max(all);
        }
        w.audit().unwrap();
        assert!(most < 1000, "{most} rabbits");
        assert!(w.state().refused.values().all(|r| !r.why.is_fault()));
    }

    /// Years of the valley with the gate at `gate`, and both last harvests.
    fn harvests(gate: i64, years: i64) -> (World, [i64; 2]) {
        let mut spec = valley();
        let high = &mut spec.regions[1].fields;
        high.insert("gate".to_string(), Datum::Number(gate));
        let mut w = world(&spec);
        pass(&mut w, 120 * years);
        w.audit().unwrap();
        let mut harvest = |region: usize| {
            let id = w.look().tables.words.find(&Id::parse("harvest").unwrap());
            let fields = &w.look().regions[region].fields;
            match fields.iter().find(|(field, _)| Some(*field) == id) {
                Some((_, Datum::Number(n))) => *n,
                other => panic!("a harvest is a number: {other:?}"),
            }
        };
        let both = [harvest(1), harvest(2)];
        (w, both)
    }

    /// The same snow feeds both fields, so what the gate keeps back is
    /// missing below, and nothing is lost on the way to the sea.
    #[test]
    fn the_dam_decides_who_gets_the_water() {
        let (w, shut) = harvests(0, 6);
        let told = |what: &str| w.state().notices.iter().any(|n| n.message == what);
        assert!(told("spill") && told("flood"), "the dam never ran over");
        let (w, half) = harvests(5, 6);
        assert!(half[0] > 20 && half[1] > 20, "{half:?}");
        assert!(shut[1] < half[1], "{shut:?} {half:?}");
        assert!(w.stock(Holder::Region(3), 1) > 0, "nothing reaches the sea");
        assert!(w.state().refused.values().all(|r| !r.why.is_fault()));
    }

    #[test]
    fn they_build_and_name_only_what_they_have() {
        for project in [
            two_villages("V", Mode::ThreeD).unwrap(),
            wild_meadows("M", Mode::TwoD).unwrap(),
            thaw_valley("T", Mode::TwoD).unwrap(),
        ] {
            let actors: Vec<&str> = project.actors.iter().map(|a| a.name.as_str()).collect();
            let looks = project.living.kinds.iter().map(|k| &k.actor);
            for actor in looks.chain(project.living.crowds.iter().map(|c| &c.actor)) {
                assert!(actors.contains(&actor.as_str()), "nobody is called {actor}");
            }
            let text = serde_json::to_string(&project).unwrap();
            let back: Project = serde_json::from_str(&text).unwrap();
            assert_eq!(back.living, project.living);
        }
    }
}
