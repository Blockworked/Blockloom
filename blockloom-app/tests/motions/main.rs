//! Examples of motion from end to end: matched in the real runtime, held
//! against a trial that was kept away, put in, undone, opened again and
//! built, with nothing of what was seen in the game. It goes through
//! `blockloom-shell` and needs `blockloom-runtime` beside it, which a
//! workspace build makes. `scripts/smoke.py` does the same for a release.

mod blank;
mod yard;

use serde_json::{Value, json};
use std::path::PathBuf;
use yard::{Yard, brief, near, picked, yard};

const BALL: &str = "references/motions/ball-bounce/ball-bounce.blockmotion";
const SIGN: &str = "references/motions/sign-swing/sign-swing.blockmotion";
/// How high the ball is when it lies on the ground.
const FLOOR: f64 = 0.35;
const LIGHT: &str = "references/motions/sign-without-a-weight/sign-without-a-weight.blockmotion";

#[test]
fn a_ball_is_matched_applied_undone_opened_again_and_built() {
    let Some(yard) = yard("ball") else {
        return;
    };
    let before = yard.part("Ball", "Collider");
    let found = yard.run("match_motion", json!({"motion": BALL}));
    assert_eq!(found["standing"], "Checked", "{}", brief(&found));
    // What it was made with is only in res/samples/motion-yard/make.py.
    near(&picked(&found)["recipe"], "Bounce", 0.74, 0.03);
    near(&picked(&found)["recipe"], "Drag", 0.18, 0.4);
    let now = &found["candidates"][0];
    assert!(now["id"] == "now" && now["standing"] == "NoMatch");
    assert_eq!(
        yard.part("Ball", "Collider"),
        before,
        "matching changes nothing"
    );

    let plan = json!({
        "motion": BALL, "candidate": found["pick"], "key": found["key"], "plan": true,
    });
    let plan = yard.run("apply_motion", plan);
    let fields: Vec<&str> = plan["puts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["field"].as_str().unwrap())
        .collect();
    assert_eq!(fields, ["linear_damping", "material_overrides.bounciness"]);
    assert_eq!(
        yard.part("Ball", "Collider"),
        before,
        "nor does looking at it"
    );

    yard.apply(BALL, &found, &found["pick"], false).unwrap();
    let after = yard.part("Ball", "Collider");
    assert_ne!(after, before);
    // One step takes all of it back, and one puts it in again.
    yard.run("undo", json!({}));
    assert_eq!(yard.part("Ball", "Collider"), before);
    let read = yard.run("read_motion", json!({"motion": BALL}));
    assert_eq!(read["applied"]["stands"], 0);
    yard.run("redo", json!({}));
    assert_eq!(yard.part("Ball", "Collider"), after);

    yard.run("save_project", json!({}));
    yard.run("close_project", json!({}));
    yard.run("open_project", json!({"path": yard.dir}));
    assert_eq!(yard.part("Ball", "Collider"), after);
    let read = yard.run("read_motion", json!({"motion": BALL}));
    assert_eq!(read["applied"]["stands"], read["applied"]["of"]);
    assert_eq!(
        read["match"]["old"], false,
        "applying it doesn't make it old"
    );
    let again = yard.run("check_motion", json!({"motion": BALL}));
    assert_eq!(again["good"], true, "{}", brief(&again));

    // It is refused in a game others get until its author says it may be.
    let leave = |share: bool| json!({"motion": BALL, "change": {"leave": {"share": share}}});
    yard.run("edit_motion", leave(false));
    let out = yard.home.join("build");
    let build = json!({"path": out, "fast": false});
    let why = yard.ask("build_game", build.clone()).unwrap_err();
    assert!(why.contains("Ball bounce"), "{why}");
    yard.run("edit_motion", leave(true));
    yard.run("build_game", build);
    let shipped = yard.files(&out);
    assert!(shipped.len() > 1);
    let marks = [
        "blockmotion",
        "blocktrack",
        "blockmatch",
        "motion-yard/make.py",
    ];
    for file in shipped {
        let bytes = std::fs::read(&file).unwrap();
        // The player says the words of the editor's own folders nowhere.
        if bytes.len() > 20_000_000 {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        for mark in marks {
            assert!(!text.contains(mark), "{mark} is in {}", file.display());
        }
    }

    // Long after, what was there can be put back.
    yard.run("take_back_motion", json!({"motion": BALL}));
    assert_eq!(yard.part("Ball", "Collider"), before);
}

#[test]
fn a_sign_needs_a_known_weight_to_be_settled() {
    let Some(yard) = yard("sign") else {
        return;
    };
    let found = yard.run("match_motion", json!({"motion": SIGN}));
    assert_eq!(found["standing"], "Checked", "{}", brief(&found));
    for (key, to) in [("Mass", 2.6), ("Stiffness", 5.2), ("Damping", 0.42)] {
        near(&picked(&found)["recipe"], key, to, 0.1);
    }

    // Without the weight the same sign could be many others.
    let before = yard.actors();
    let found = yard.run("match_motion", json!({"motion": LIGHT}));
    assert_eq!(found["standing"], "Several", "{}", brief(&found));
    assert_eq!(found["known"]["Mass"]["is"], "Loose");
    let others: Vec<&Value> = found["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["from"] == "Other")
        .collect();
    assert!(!others.is_empty());
    for one in &others {
        assert!(one["check"][0]["worst"].as_f64() < one["check"][0]["near"].as_f64());
        let why = yard.apply(LIGHT, &found, &one["id"], false).unwrap_err();
        assert!(why.contains("Quite different settings"), "{why}");
    }
    let why = yard
        .apply(LIGHT, &found, &found["pick"], false)
        .unwrap_err();
    assert!(why.contains("your own choice"), "{why}");
    assert_eq!(yard.actors(), before, "nothing was put in");
    assert!(
        found["ask"]["load"]["mass"].as_f64() > Some(0.0),
        "a weight is what would tell them apart: {}",
        found["ask"]
    );
    // Somebody may still choose one, and that is written down.
    yard.apply(LIGHT, &found, &others[0]["id"], true).unwrap();
    let read = yard.run("read_motion", json!({"motion": LIGHT}));
    assert_eq!(read["applied"]["chosen"], true);
}

#[test]
fn what_moved_on_is_not_put_in() {
    let Some(yard) = yard("moved") else {
        return;
    };
    let found = yard.run("match_motion", json!({"motion": BALL}));
    let old = |why: String| assert!(why.contains("match again"), "{why}");

    // Another step rate isn't the one it was matched at.
    let rate = |rate: f64| yard.run("set_fixed_rate", json!({"fixedRate": rate}));
    rate(120.0);
    old(yard.apply(BALL, &found, &found["pick"], false).unwrap_err());
    let read = yard.run("read_motion", json!({"motion": BALL}));
    assert_eq!(read["match"]["old"], true);
    // 60 instants a second and 50 steps don't meet, and nothing is made up.
    rate(50.0);
    let why = yard
        .ask("match_motion", json!({"motion": BALL}))
        .unwrap_err();
    assert!(why.contains("50 steps"), "{why}");
    rate(60.0);

    // Somebody changed the field itself meanwhile.
    let mut collider = yard.part("Ball", "Collider")["collider"].clone();
    collider["material_overrides"]["bounce_combine"] = json!("Average");
    yard.run("set_collider", json!({"collider": collider}));
    old(yard.apply(BALL, &found, &found["pick"], false).unwrap_err());

    // What something is called doesn't matter to a ball.
    collider["material_overrides"]["bounce_combine"] = json!("Maximum");
    yard.run("set_collider", json!({"collider": collider}));
    yard.run(
        "rename_actor",
        json!({"actorId": "motion-yard-sign", "name": "Shop sign"}),
    );
    let read = yard.run("read_motion", json!({"motion": BALL}));
    assert_eq!(read["match"]["old"], false);

    // Once it was held against the kept trial, a change to what it learns
    // from can't make that trial new again.
    yard.run(
        "edit_motion",
        json!({"motion": BALL, "change": {"near": 0.028}}),
    );
    let again = yard.run("match_motion", json!({"motion": BALL}));
    assert_eq!(again["standing"], "CheckedAgain", "{}", brief(&again));
    yard.run("reject_motion", json!({"motion": BALL}));
    let read = yard.run("read_motion", json!({"motion": BALL}));
    assert!(read["match"].is_null());
}

/// A bounce and a swing worked out by the book, in steps of a fortieth of
/// the game's, by nothing the game has a part in.
fn by_the_book(height: f64, kept: f64, drag: f64, seconds: f64) -> (Vec<f64>, Vec<usize>) {
    let (steps, fine) = ((seconds * 60.0) as usize, 200);
    let dt = 1.0 / 60.0 / f64::from(fine);
    let (mut x, mut v, mut all, mut lands) = (height, 0.0f64, vec![height], vec![]);
    for step in 1..=steps {
        for _ in 0..fine {
            v += (-9.81 - drag * v) * dt;
            x += v * dt;
            if x < FLOOR && v < 0.0 {
                (x, v) = (FLOOR, -v * kept);
                lands.push(step);
            }
        }
        all.push(x);
    }
    lands.dedup();
    (all, lands)
}

fn csv(name: &str, yard: &Yard, rows: &[f64], lands: Option<&[usize]>) -> PathBuf {
    let mut text = String::from("# unit: metres\n# fuzz: 0.001\ntime,height,landed\n");
    for (n, v) in rows.iter().enumerate() {
        let landed = match lands {
            Some(lands) if lands.contains(&n) => "1",
            Some(_) => "0",
            None => "",
        };
        text += &format!("{:.5},{v:.3},{landed}\n", n as f64 / 60.0);
    }
    let file = yard.home.join(format!("{name}.csv"));
    std::fs::write(&file, text).unwrap();
    file
}

#[test]
fn examples_from_elsewhere_are_matched_or_turned_down_for_what_they_lack() {
    let Some(yard) = yard("elsewhere") else {
        return;
    };
    let make = |name: &str| {
        let args = json!({"name": name, "actor": "Ball", "follows": "Height"});
        let path = yard.run("create_motion", args)["motion"].clone();
        let own = json!({"leave": {"basis": "Synthetic"}});
        yard.run("edit_motion", json!({"motion": path, "change": own}));
        path
    };
    let add = |path: &Value, file: PathBuf, role: &str| {
        let args = json!({"motion": path, "files": [file], "role": role});
        yard.run("add_motion_files", args)
    };
    let (two, lands) = by_the_book(2.25, 0.66, 0.1, 2.4);
    let (three, high) = by_the_book(3.25, 0.66, 0.1, 2.2);

    let path = make("By the book");
    add(&path, csv("two", &yard, &two, Some(&lands)), "Learn");
    add(&path, csv("three", &yard, &three, Some(&high)), "Check");
    let found = yard.run("match_motion", json!({"motion": path}));
    let recipe = &picked(&found)["recipe"];
    near(recipe, "Bounce", 0.66, 0.01);
    near(recipe, "Drag", 0.1, 0.05);
    // The game bounces a step after the ball reached the floor, and at six
    // metres a second that is 10 cm. Nothing it can set mends that.
    assert_eq!(found["standing"], "NoMatch", "{}", brief(&found));
    let notes = found["notes"].to_string();
    assert!(notes.contains("A step early or late"), "{notes}");
    let more = |path: &Value| {
        let change = json!({"near": 0.15});
        yard.run("edit_motion", json!({"motion": path, "change": change}));
    };
    more(&path);
    let found = yard.run("match_motion", json!({"motion": path}));
    near(&picked(&found)["recipe"], "Bounce", 0.66, 0.01);
    // The kept trial was looked at before, and it says so.
    assert_eq!(found["standing"], "CheckedAgain", "{}", brief(&found));

    // The same with nobody listening for landings: it isn't settled.
    let path = make("Nobody listened");
    add(&path, csv("deaf", &yard, &two, None), "Learn");
    add(&path, csv("deaf-check", &yard, &three, None), "Check");
    more(&path);
    let found = yard.run("match_motion", json!({"motion": path}));
    assert_ne!(found["settled"], true, "{}", brief(&found));
    let held = &picked(&found)["learn"][0];
    assert_eq!(held["landings"]["is"], "Unknown");

    // Cut off before it came down: bounciness stays as it is.
    let path = make("Cut off");
    let args = json!({
        "motion": path, "files": [csv("cut", &yard, &two[..30], Some(&[]))],
        "about": {"capped": true},
    });
    yard.run("add_motion_files", args);
    let found = yard.run("match_motion", json!({"motion": path}));
    assert_ne!(found["settled"], true, "{}", brief(&found));
    assert_eq!(found["known"]["Bounce"]["is"], "Nothing");
    assert!(picked(&found)["recipe"]["Bounce"].is_null());

    // A ledge that isn't in the scene stopped it half way down.
    let path = make("Something in its way");
    let ledge: Vec<f64> = two.iter().map(|v| v.max(1.1)).collect();
    add(&path, csv("ledge", &yard, &ledge, Some(&[])), "Learn");
    let found = yard.run("match_motion", json!({"motion": path}));
    assert_eq!(found["standing"], "NoMatch", "{}", brief(&found));
    let why = yard.apply(path.as_str().unwrap(), &found, &found["pick"], false);
    assert!(why.unwrap_err().contains("Nothing in reach"));

    // A kept trial of another ball.
    let path = make("Another ball");
    let (dull, dull_lands) = by_the_book(3.25, 0.4, 0.1, 2.4);
    add(&path, csv("again", &yard, &two, Some(&lands)), "Learn");
    add(&path, csv("dull", &yard, &dull, Some(&dull_lands)), "Check");
    more(&path);
    let found = yard.run("match_motion", json!({"motion": path}));
    assert_eq!(found["standing"], "FailsCheck", "{}", brief(&found));

    // Frames without a rate say nothing of time.
    let path = make("No clock");
    let file = yard.home.join("frames.csv");
    std::fs::write(
        &file,
        "# unit: metres\nframe,height\n0,2.25\n1,2.2\n2,2.1\n",
    )
    .unwrap();
    add(&path, file, "Learn");
    let why = yard
        .ask("match_motion", json!({"motion": path}))
        .unwrap_err();
    assert!(why.contains("how many there are a second"), "{why}");

    // And an example nobody vouched for isn't used at all.
    let args = json!({"motion": path, "change": {"leave": {"basis": "Unsaid"}}});
    yard.run("edit_motion", args);
    let why = yard
        .ask("match_motion", json!({"motion": path}))
        .unwrap_err();
    assert!(why.contains("whose example"), "{why}");
}

#[test]
fn a_motion_is_recorded_drawn_tried_by_hand_and_taken_back() {
    let Some(yard) = yard("hand") else {
        return;
    };
    let args = json!({"name": "Mine", "actor": "Ball"});
    let path = yard.run("create_motion", args)["motion"].clone();
    // The scene as it plays: a dull ball.
    let args = json!({"motion": path, "how": {"seconds": 1.5, "name": "As it is"}});
    yard.run("record_motion", args);
    let read = yard.run("read_motion", json!({"motion": path}));
    let case = &read["trials"]["t1"]["case"];
    assert!(
        case["landed"].as_array().is_some_and(|l| !l.is_empty()),
        "{case:#}"
    );
    assert_eq!(read["document"]["leave"]["basis"], "Own");
    let now = yard.run("check_motion", json!({"motion": path}));
    assert_eq!(now["good"], true, "it moves like itself: {now:#}");

    let drawn = json!({
        "points": [[0.0, 2.25], [0.45, 1.25], [0.63, 0.35], [1.1, 1.5]], "landings": [0.63],
    });
    yard.run("draw_motion", json!({"motion": path, "drawn": drawn}));
    let drawn = json!({"trial": "t1", "points": [[0.0, 2.0], [1.0, 1.0]]});
    let why = yard.ask("draw_motion", json!({"motion": path, "drawn": drawn}));
    assert!(why.unwrap_err().contains("stays as it was"));

    let trials = yard.run("read_motion", json!({"motion": path}))["document"]["trials"].clone();
    let only = json!([trials[1]]);
    yard.run(
        "edit_motion",
        json!({"motion": path, "change": {"trials": only}}),
    );
    let hard = json!({"motion": path, "values": {"Bounce": 0.75, "Drag": 0.0}});
    let tried = yard.run("try_motion", hard);
    println!("by hand: {}", tried["learn"]);
    assert!(tried["learn"][0]["worst"].as_f64() < Some(0.5));
    let read = yard.run("read_motion", json!({"motion": path}));
    assert_eq!(read["document"]["hand"]["Bounce"], 0.75);
    yard.run("undo_motion", json!({"motion": path}));
    let read = yard.run("read_motion", json!({"motion": path}));
    assert!(read["document"]["hand"]["Bounce"].is_null());

    // Nothing can be made to name a file that wasn't brought in.
    let mut other = only;
    other[0]["track"]["file"] = json!("../../../project.json");
    let change = json!({"motion": path, "change": {"trials": other}});
    assert!(yard.ask("edit_motion", change).is_err());
    yard.run("delete_motion", json!({"motion": path}));
    assert!(yard.ask("read_motion", json!({"motion": path})).is_err());
}
