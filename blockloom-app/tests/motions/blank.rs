//! Props somebody made in an empty project, matched with trials of each kind:
//! played by the game with settings nobody is told, worked out by the book,
//! and followed in a clip this draws. Nothing here comes from the sample.

use crate::yard::{Yard, blank, brief, near, picked};
use serde_json::{Value, json};
use std::f64::consts::PI;
use std::path::PathBuf;

/// An actor with a look, a collider as large as it, and a body if it moves.
fn thing(yard: &Yard, name: &str, size: [f64; 3], at: [f64; 3], mass: Option<f64>) -> String {
    let id = yard.run("add_actor", json!({"shape": "Cuboid", "name": name}));
    let id = id.as_str().unwrap().to_string();
    yard.run(
        "set_actor_placement",
        json!({"actorId": id, "placement": {"position": at, "rotation": [0, 0, 0], "scale": 1.0}}),
    );
    yard.run(
        "set_actor_visual",
        json!({"actorId": id, "visual": {"shape": "Cuboid", "color": "#885522", "size": size}}),
    );
    yard.run(
        "add_collider",
        json!({"actorId": id, "collider": {"geometry": {"kind": "FromLook"}}}),
    );
    if let Some(mass) = mass {
        let body = json!({"mass": {"mode": "Explicit", "mass": mass}, "angular_damping": 0.0});
        yard.run("set_rigidbody", json!({"actorId": id, "rigidbody": body}));
    }
    id
}

/// Changes some of one of an actor's components, the way the Inspector does.
fn tune(yard: &Yard, name: &str, part: &str, id: &str, change: &Value) {
    let key = part.to_lowercase();
    let mut own = yard.part(name, part)[&key].take();
    lay(&mut own, change);
    let mut args = json!({key.as_str(): own});
    if part == "Rigidbody" {
        args["actorId"] = json!(id);
    }
    yard.run(&format!("set_{key}"), args);
}

fn lay(onto: &mut Value, change: &Value) {
    match change {
        Value::Object(all) => {
            for (key, value) in all {
                lay(&mut onto[key], value);
            }
        }
        other => *onto = other.clone(),
    }
}

fn surface(bounce: f64, friction: f64) -> Value {
    json!({"material_overrides": {
        "bounciness": bounce, "bounce_combine": "Maximum",
        "static_friction": friction, "dynamic_friction": friction,
    }})
}

fn example(yard: &Yard, name: &str, actor: &str, follows: &str) -> String {
    let args = json!({"name": name, "actor": actor, "follows": follows});
    let made = yard.run("create_motion", args);
    let path = made["motion"].as_str().unwrap().to_string();
    allow(yard, &path);
    path
}

fn allow(yard: &Yard, motion: &str) {
    let leave = json!({"basis": "Synthetic", "note": "Made by this test", "share": true});
    let change = json!({"leave": leave});
    yard.run("edit_motion", json!({"motion": motion, "change": change}));
}

fn record(yard: &Yard, motion: &str, role: &str, at: f64, speed: f64, load: &Value) {
    let how = json!({
        "name": format!("At {at} and {speed}"), "role": role, "seconds": 3.0,
        "start": {"at": at, "speed": speed}, "load": load,
    });
    yard.run("record_motion", json!({"motion": motion, "how": how}));
}

fn from<'a>(found: &'a Value, from: &str) -> Option<&'a Value> {
    let mut all = found["candidates"].as_array().unwrap().iter();
    all.find(|c| c["from"] == from)
}

/// Puts it in, and sees that it stands after the project was opened again.
fn keep(yard: &Yard, motion: &str, found: &Value) {
    yard.apply(motion, found, &found["pick"], false).unwrap();
    yard.run("save_project", json!({}));
    yard.run("close_project", json!({}));
    yard.run("open_project", json!({"path": yard.dir}));
    let read = yard.run("read_motion", json!({"motion": motion}));
    assert_eq!(read["applied"]["stands"], read["applied"]["of"]);
    let again = yard.run("check_motion", json!({"motion": motion}));
    assert_eq!(again["good"], true, "{}", brief(&again));
}

#[test]
fn a_crate_slides_as_far_as_it_was_shown_to() {
    let Some(yard) = blank("crate") else { return };
    thing(&yard, "Yard", [30., 1., 20.], [0., -0.5, 0.], None);
    let id = thing(&yard, "Crate", [0.5; 3], [0., 0.25, 0.], Some(3.0));
    tune(&yard, "Crate", "Collider", &id, &surface(0.0, 0.21));
    let motion = example(&yard, "Crate slide", &id, "Slide");
    record(&yard, &motion, "Learn", 0., 3., &Value::Null);
    record(&yard, &motion, "Check", 0., 5., &Value::Null);
    tune(&yard, "Crate", "Collider", &id, &surface(0.0, 0.6));

    let found = yard.run("match_motion", json!({"motion": motion}));
    assert_eq!(found["standing"], "Checked", "{}", brief(&found));
    near(&picked(&found)["recipe"], "Friction", 0.21, 0.03);
    // It can be read off how soon it stops, so nothing was searched for.
    assert_eq!(picked(&found)["from"], "Direct");
    assert_eq!(from(&found, "Now").unwrap()["standing"], "NoMatch");
    keep(&yard, &motion, &found);
}

#[test]
fn a_plate_on_a_spring_needs_a_known_weight_too() {
    let Some(yard) = blank("plate") else { return };
    let id = thing(&yard, "Plate", [0.8, 0.1, 0.8], [0., 1., 0.], Some(2.4));
    let joint = json!({"kind": "Slider", "axis": [0, 1, 0]});
    yard.run(
        "add_constraint",
        json!({"actorId": id, "constraint": joint}),
    );
    let spring = |stiffness: f64, damping: f64| json!({"motor": {"mode": "Position", "target": 0.0, "stiffness": stiffness, "damping": damping}});
    tune(&yard, "Plate", "Constraint", &id, &spring(160., 3.));
    let motion = example(&yard, "Plate on its spring", &id, "Spring");
    record(&yard, &motion, "Learn", 0.2, 0., &Value::Null);
    record(&yard, &motion, "Check", -0.35, 0., &Value::Null);
    tune(&yard, "Plate", "Constraint", &id, &spring(60., 1.));
    let mass = |mass: f64| json!({"mass": {"mode": "Explicit", "mass": mass}});
    tune(&yard, "Plate", "Rigidbody", &id, &mass(1.0));
    let on = |keys: &[&str]| {
        let all = keys.iter().map(|k| ((*k).to_string(), json!({"on": true})));
        let all: serde_json::Map<String, Value> = all.collect();
        yard.run(
            "edit_motion",
            json!({"motion": motion, "change": {"ranges": all}}),
        );
    };
    on(&["Mass", "Stiffness", "Damping"]);

    // A heavy one on a stiff spring goes like a light one on a soft one.
    let found = yard.run("match_motion", json!({"motion": motion}));
    assert_eq!(found["standing"], "Several", "{}", brief(&found));
    let why = yard.apply(&motion, &found, &found["pick"], false);
    assert!(why.is_err());
    assert!(found["ask"]["load"]["mass"].as_f64() > Some(0.0));
    assert!(
        found["probe"]["gap"].as_f64() > Some(0.03),
        "{}",
        brief(&found)
    );

    // What it asks for settles it.
    let played = yard.part("Plate", "Constraint");
    tune(&yard, "Plate", "Constraint", &id, &spring(160., 3.));
    tune(&yard, "Plate", "Rigidbody", &id, &mass(2.4));
    record(
        &yard,
        &motion,
        "Learn",
        0.2,
        0.,
        &json!({"mass": 1.0, "at": [0, 0, 0]}),
    );
    tune(&yard, "Plate", "Constraint", &id, &spring(60., 1.));
    tune(&yard, "Plate", "Rigidbody", &id, &mass(1.0));
    assert_eq!(yard.part("Plate", "Constraint"), played);
    let found = yard.run("match_motion", json!({"motion": motion}));
    assert_eq!(found["standing"], "CheckedAgain", "{}", brief(&found));
    for (key, to) in [("Mass", 2.4), ("Stiffness", 160.), ("Damping", 3.)] {
        near(&picked(&found)["recipe"], key, to, 0.1);
    }
    keep(&yard, &motion, &found);
}

// ── A lantern beside a wooden post ──────────────────────────────────────

const PIVOT: f64 = 1.8;
const ARM: f64 = 0.6;
/// The post's face, left of what the lantern hangs on.
const FACE: f64 = 0.25;

/// What nobody is told of the lantern that is shown.
#[derive(Clone, Copy)]
struct Truth {
    bounce: f64,
    /// What its bolt takes from a turn, for each kilogram of it.
    holds: f64,
}

fn lantern(yard: &Yard) -> String {
    thing(yard, "Post", [0.1, 1.4, 0.3], [-FACE - 0.05, 0.7, 0.], None);
    let at = [0., PIVOT - ARM, 0.];
    let id = thing(yard, "Lantern", [0.3, 0.4, 0.3], at, Some(1.5));
    let hinge = json!({"kind": "Hinge", "axis": [0, 0, 1], "anchor": [0, ARM, 0]});
    yard.run(
        "add_constraint",
        json!({"actorId": id, "constraint": hinge}),
    );
    tune(yard, "Lantern", "Constraint", &id, &bolt(0.4));
    tune(yard, "Lantern", "Collider", &id, &surface(0.1, 0.2));
    id
}

fn bolt(damping: f64) -> Value {
    json!({"motor": {"mode": "Position", "target": 0.0, "stiffness": 0.0, "damping": damping}})
}

/// How a lantern swings by the book, degrees at every thousandth of a second:
/// no game, no engine and another way to step.
fn swings(truth: Truth, from: f64, seconds: f64) -> (Vec<f64>, Vec<usize>) {
    // A box of one kilogram that hangs so far from what it turns about.
    let heavy = (0.3f64.powi(2) + 0.4f64.powi(2)) / 12.0 + ARM * ARM;
    let pull = |turn: f64, speed: f64| (-9.81 * ARM * turn.sin() - truth.holds * speed) / heavy;
    // Where its lower corner meets the post.
    let corner = |turn: f64| 0.15 * turn.cos() + 0.8 * turn.sin();
    let (mut lo, mut hi) = (0.0, PI / 4.0);
    for _ in 0..60 {
        let middle = f64::midpoint(lo, hi);
        if corner(middle) < FACE {
            lo = middle;
        } else {
            hi = middle;
        }
    }
    let (mut turn, mut speed) = (from.to_radians(), 0.0);
    let (mut out, mut hits) = (vec![from], vec![]);
    let step = 1e-3;
    for n in 1..=(seconds / step) as usize {
        // The classic fourth order, so its own error is nowhere near ours.
        let (a1, v1) = (pull(turn, speed), speed);
        let (a2, v2) = (
            pull(turn + v1 * step / 2., speed + a1 * step / 2.),
            speed + a1 * step / 2.,
        );
        let (a3, v3) = (
            pull(turn + v2 * step / 2., speed + a2 * step / 2.),
            speed + a2 * step / 2.,
        );
        let (a4, v4) = (pull(turn + v3 * step, speed + a3 * step), speed + a3 * step);
        turn += (v1 + 2. * v2 + 2. * v3 + v4) * step / 6.;
        speed += (a1 + 2. * a2 + 2. * a3 + a4) * step / 6.;
        if turn < -lo && speed < 0.0 {
            turn = -2.0 * lo - turn;
            speed *= -truth.bounce;
            hits.push(n);
        }
        out.push(turn.to_degrees());
    }
    (out, hits)
}

/// Numbers that look thrown together and are the same every time.
fn grit(x: i64, y: i64) -> f64 {
    let n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)) as u64;
    let n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0xff) as f64
}

const LENS: f64 = 190.0;
const BOLT: [f64; 2] = [200.0, 40.0];

/// Draws it swinging in front of a wall, 30 pictures a second, and keeps the
/// pictures in a folder of their own.
fn filmed(yard: &Yard, name: &str, turns: &[f64]) -> PathBuf {
    let folder = yard.home.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let pictures = (turns.len() as f64 * 30.0 / 1000.0) as usize;
    let shade = |turn: f64, px: f64, py: f64| {
        let (x, y) = ((px - BOLT[0]) / LENS, (py - BOLT[1]) / LENS);
        if x < -FACE && x > -FACE - 0.1 && y > PIVOT - 1.4 {
            return 60.0 + grit(1, (y * 30.0) as i64) * 0.1;
        }
        let (sin, cos) = turn.to_radians().sin_cos();
        let (along, across) = (x * sin + y * cos, x * cos - y * sin);
        if (along - ARM).abs() < 0.2 && across.abs() < 0.15 {
            let pane = (along - ARM + 0.02).abs() < 0.09 && (across - 0.02).abs() < 0.07;
            return if pane { 235.0 } else { 105.0 };
        }
        if along > 0.0 && along < ARM && across.abs() < 0.01 {
            return 20.0;
        }
        150.0 + grit((px / 9.0).floor() as i64, (py / 9.0).floor() as i64) * 0.25
    };
    for n in 0..pictures {
        let turn = turns[((n as f64) * 1000.0 / 30.0).round() as usize];
        let image = image::GrayImage::from_fn(400, 260, |x, y| {
            let all = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
            let spot =
                |(a, b): &(f64, f64)| shade(turn, f64::from(x) + a - 0.5, f64::from(y) + b - 0.5);
            let sum: f64 = all.iter().map(spot).sum();
            let noise = (grit(i64::from(x) + 977 * n as i64, y.into()) - 128.0) / 40.0;
            image::Luma([(sum / 4.0 + noise).clamp(0.0, 255.0) as u8])
        });
        image.save(folder.join(format!("{}.png", n + 1))).unwrap();
    }
    folder
}

/// Brings a clip in, marks it as somebody would who looks at it, and follows
/// it. They know where the bolt is and how fast the camera ran, and no more.
fn follow(yard: &Yard, motion: &str, folder: &std::path::Path, first: f64, role: &str) -> Value {
    let source = folder.join("1.png");
    let made = yard.run(
        "add_motion_clip",
        json!({"motion": motion, "source": source}),
    );
    let id = made["clip"].clone();
    let read = yard.run("read_motion", json!({"motion": motion}));
    let mut clips = read["document"]["clips"].clone();
    let own = clips.as_array_mut().unwrap();
    let own = own.iter_mut().find(|c| c["id"] == id).unwrap();
    let turn = first.to_radians();
    let window = [
        BOLT[0] + LENS * ARM * turn.sin() + LENS * 0.02 * turn.cos(),
        BOLT[1] + LENS * ARM * turn.cos() - LENS * 0.02 * turn.sin(),
    ]
    .map(f64::round);
    own["film"]["real"] = json!(30.0);
    own["film"]["pivot"] = json!(BOLT);
    own["film"]["mark"] = json!({"fixes": [[0, window]], "half": 22});
    // The mark isn't quite in line with the bolt, as nobody would notice
    // without a level. How far off it is can be seen once it hangs still.
    own["film"]["hangs"] = json!(-(0.02f64 / ARM).atan().to_degrees());
    yard.run(
        "edit_motion",
        json!({"motion": motion, "change": {"clips": clips}}),
    );
    yard.run(
        "follow_motion_clip",
        json!({"motion": motion, "clip": id, "role": role}),
    )
}

#[test]
fn a_lantern_from_one_clip_says_how_another_release_will_go() {
    let Some(yard) = blank("lantern") else { return };
    let id = lantern(&yard);
    let before = yard.part("Lantern", "Collider");
    let truth = Truth {
        bounce: 0.5,
        holds: 0.06,
    };
    let motion = example(&yard, "Lantern and post", &id, "Turn");
    let (turns, hits) = swings(truth, 40.0, 4.0);
    assert!(hits.len() > 2);
    let clip = filmed(&yard, "first", &turns);
    let seen = follow(&yard, &motion, &clip, 40.0, "Learn");
    assert!(seen["trial"].is_string(), "{seen:#}");

    // Whose a clip is has to be said anew.
    let why = yard.ask("match_motion", json!({"motion": motion}));
    assert!(why.unwrap_err().contains("whose example"));
    allow(&yard, &motion);
    let found = yard.run("match_motion", json!({"motion": motion}));
    // Nothing was kept to check with, or a livelier lantern that is held back
    // more would do as well. Either way it says so.
    let standing = found["standing"].as_str().unwrap();
    assert!(
        ["Unchecked", "Several"].contains(&standing),
        "{}",
        brief(&found)
    );
    let why = yard.apply(&motion, &found, &found["pick"], false);
    assert!(why.unwrap_err().contains("your own choice"));
    assert_eq!(yard.part("Lantern", "Collider"), before);
    let recipe = picked(&found)["recipe"].clone();
    yard.apply(&motion, &found, &found["pick"], true).unwrap();

    // Only now is there another release, from farther out. Nothing is chosen
    // by it: the project is played as it stands.
    let (turns, hits) = swings(truth, 62.0, 4.0);
    let clip = filmed(&yard, "second", &turns);
    let seen = follow(&yard, &motion, &clip, 62.0, "Check");
    assert!(seen["trial"].is_string(), "{seen:#}");
    let told = yard.run("check_motion", json!({"motion": motion}));
    let all = told["trials"].as_array().unwrap();
    let one = all.iter().find(|t| t["trial"] == seen["trial"]).unwrap();
    println!("found {recipe} and then {one:#}");
    let beat = &one["beat"];
    assert!(beat["latest"].as_f64().unwrap().abs() < 0.1, "{beat:#}");
    let both = |v: &Value| [v[0].as_f64().unwrap(), v[1].as_f64().unwrap()];
    let [seen, game] = both(&beat["period"]);
    assert!((game / seen - 1.0).abs() < 0.02, "{beat:#}");
    // Hits in the same order, each within two pictures of its time.
    let pairs = beat["hits"].as_array().unwrap();
    assert!(pairs.len() >= hits.len().min(3), "{beat:#}");
    for pair in pairs {
        let [seen, game] = both(pair);
        assert!((game - seen).abs() < 0.07, "{beat:#}");
    }
    // Its swings and its hits are foretold, and how far it comes back only
    // roughly: by 7 degrees here, which doesn't pass.
    let [seen, game] = both(&beat["back"][0]);
    assert!((game / seen - 1.0).abs() < 0.3, "{beat:#}");
    assert!(one["worst"].as_f64() < Some(10.0), "{one:#}");
    assert_ne!(told["good"], true);

    // What was filmed is on this computer and nowhere else.
    let ignore = yard
        .dir
        .join(&motion)
        .with_file_name("footage")
        .join(".gitignore");
    assert_eq!(std::fs::read_to_string(ignore).unwrap(), "*\n");
}

#[test]
fn a_lantern_that_never_reached_its_post_doesnt_say_how_it_would_bounce() {
    let Some(yard) = blank("gentle") else { return };
    let id = lantern(&yard);
    tune(&yard, "Lantern", "Constraint", &id, &bolt(0.09));
    tune(&yard, "Lantern", "Collider", &id, &surface(0.55, 0.2));
    let motion = example(&yard, "Lantern in a breeze", &id, "Turn");
    record(&yard, &motion, "Learn", 6.0, 0., &Value::Null);
    tune(&yard, "Lantern", "Constraint", &id, &bolt(0.4));
    tune(&yard, "Lantern", "Collider", &id, &surface(0.1, 0.2));
    // Somebody asks for it all the same.
    yard.run(
        "edit_motion",
        json!({"motion": motion, "change": {"ranges": {"Bounce": {"on": true}}}}),
    );
    let before = yard.actors();
    let found = yard.run("match_motion", json!({"motion": motion}));
    assert_ne!(found["settled"], true, "{}", brief(&found));
    assert!(
        picked(&found)["recipe"]["Bounce"].is_null(),
        "{}",
        brief(&found)
    );
    let notes = found["notes"].to_string();
    assert!(
        notes.contains("Bounciness makes no difference"),
        "it says what these trials don't show: {notes}"
    );
    assert!(
        yard.apply(&motion, &found, &found["pick"], false).is_err(),
        "and nothing goes in by itself"
    );
    assert_eq!(yard.actors(), before);
}
