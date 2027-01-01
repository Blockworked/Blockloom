//! The plugin's ops, called the way a running game calls them.

mod common;

use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_sdk::testing::Harness;
use blockloom_relativity::model::read_variant;
use blockloom_relativity::puzzle;
use common::Hall;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn hall() -> Hall {
    with_cobalt(2.0)
}

/// Fern and Cobalt come to Bell together at 7, and Amber, sent first, at 8.
fn with_cobalt(flash: f64) -> Hall {
    Hall::new(16.0)
        .lamp("Amber", -6.0, &[1.0])
        .lamp("Fern", -2.0, &[4.0])
        .lamp("Cobalt", 6.0, &[flash])
        .observer("Bell", 1.0, &[])
        .observer("Ferry", 1.0, &[(5.0, 3.0), (5.0, -3.0)])
        .observer("Vault", -4.0, &[])
        .set("log_from", json!(5))
        .ask("First to come", "arrived_first", "Bell")
        .ask("First to flash", "sent_first", "Bell")
        .ask("Longer count", "clock_ahead", "Bell")
        .set("other", json!("Ferry"))
        .ask("Too late", "sent_first", "Vault")
}

fn plugin() -> Harness {
    blockloom_plugin_sdk::harness!(
        blockloom_relativity::Relativity,
        [Capability::ProjectStorage]
    )
    .unwrap()
}

struct Play {
    plugin: Harness,
    /// Every mesh that stands, as last sent.
    stands: BTreeMap<String, Value>,
    told: Vec<String>,
    errors: Vec<String>,
}

impl Play {
    fn start(hall: &Hall) -> Play {
        let mut play = Play {
            plugin: plugin(),
            stands: BTreeMap::new(),
            told: vec![],
            errors: vec![],
        };
        play.go("world.start", json!({"records": hall.value()}));
        play
    }

    fn go(&mut self, op: &str, args: Value) -> Value {
        let out = self.plugin.call(op, args).unwrap();
        for effect in out["effects"].as_array().into_iter().flatten() {
            let text = |field: &str| effect[field].as_str().unwrap_or_default().to_string();
            match effect["effect"].as_str().unwrap() {
                "event" => {
                    let args: Vec<&str> = (effect["args"].as_array().into_iter().flatten())
                        .filter_map(Value::as_str)
                        .collect();
                    self.told
                        .push(format!("{} {}", text("name"), args.join(" ")));
                }
                "error" => self.errors.push(text("message")),
                "mesh" => {
                    self.stands.insert(text("name"), effect.clone());
                }
                "remove_mesh" => {
                    assert!(self.stands.remove(&text("name")).is_some());
                }
                other => panic!("{other}"),
            }
        }
        out
    }

    fn advance(&mut self, beats: f64) {
        self.go("advance", json!({"beats": beats}));
    }

    fn look(&mut self, from: &str) {
        self.go("look_from", json!({"observer": from}));
    }

    fn answer(&mut self, question: &str, answer: &str) -> String {
        let out = self.go("answer", json!({"question": question, "answer": answer}));
        out["result"].as_str().unwrap_or_default().to_string()
    }

    fn ask(&self, op: &str, args: Value) -> Value {
        self.plugin.call(op, args).unwrap()["value"].clone()
    }

    /// The run itself, without who is looking.
    fn run(&self) -> Value {
        let mut state = self.plugin.call("world.save", json!({})).unwrap()["state"]["run"].clone();
        state["view"] = json!(null);
        state["check"] = json!(null);
        state
    }

    fn slot(&self, slot: &str) -> Value {
        let key = json!({"key": format!("runs/{slot}.json"), "as": "text"});
        let found = self.service("save.read", &key);
        serde_json::from_str(found["text"].as_str().unwrap()).unwrap()
    }

    fn put(&self, slot: &str, text: &str) {
        let args = json!({"key": format!("runs/{slot}.json"), "text": text});
        self.service("save.write", &args);
    }

    fn service(&self, name: &str, args: &Value) -> Value {
        let call = self.plugin.services().for_plugin("test");
        let out = call(name, &serde_json::to_vec(args).unwrap()).unwrap();
        serde_json::from_slice(&out).unwrap_or(Value::Null)
    }
}

#[test]
fn the_sample_plays_from_first_flash_to_last_answer() {
    let mut play = Play::start(&hall());
    assert_eq!(play.answer("First to come", "Together"), "not yet");
    play.advance(7.0);
    assert_eq!(play.answer("First to come", "Fern"), "wrong");
    assert_eq!(play.answer("First to come", "Together"), "right");
    assert_eq!(play.answer("First to flash", "Amber"), "not yet");
    play.go("next_arrival", json!({}));
    assert_eq!(play.ask("beat", json!({})), 8.0);
    assert_eq!(play.answer("2", "amber"), "right");
    play.advance(2.0);
    assert_eq!(play.answer("Longer count", "Bell"), "right");
    assert_eq!(play.answer("Too late", "No record can tell"), "not yet");
    play.look("Vault");
    play.advance(6.0);
    assert_eq!(play.answer("Too late", "No record can tell"), "right");
    assert_eq!(play.ask("solved", json!({})), 4);
    let told = |what: &str| play.told.iter().filter(|t| t.starts_with(what)).count();
    assert!(play.told.contains(&"received Bell Amber".into()));
    assert!(play.told.contains(&"met Bell Ferry".into()));
    assert_eq!(told("together Bell"), 1, "Fern and Cobalt at beat 7");
    assert_eq!((told("flashed"), told("received")), (3, 9));
    assert_eq!((told("all_solved"), told("ended")), (1, 1));
    assert!(play.errors.is_empty(), "{:?}", play.errors);
}

/// Gate: a camera switch never rewrites history.
#[test]
fn looking_around_changes_nothing_that_happened() {
    let (mut still, mut restless) = (Play::start(&hall()), Play::start(&hall()));
    for step in 0..32 {
        still.advance(0.5);
        restless.advance(0.5);
        for turn in 0..7 {
            match turn % 4 {
                0 => restless.look("Ferry"),
                1 => {
                    restless.go("look_next", json!({}));
                }
                2 => {
                    restless.go("compare_by", json!({"observer": "Ferry"}));
                }
                _ => restless.look("Vault"),
            }
        }
        restless.look("Bell");
        assert_eq!(still.run(), restless.run(), "step {step}");
        if step == 14 {
            assert_eq!(still.answer("1", "Together"), "right");
            assert_eq!(restless.answer("1", "Together"), "right");
        }
    }
    still.look("Ferry");
    still.look("Bell");
    assert_eq!(still.stands, restless.stands, "and it looks the same");
    let happened = |play: &Play| -> Vec<String> {
        let kept = play.told.iter().filter(|t| !t.starts_with("view_changed"));
        kept.cloned().collect()
    };
    assert_eq!(happened(&still), happened(&restless));
}

/// Gate: a view never holds what hasn't reached its observer. Two halls that
/// differ only in a flash still on its way can't be told apart there.
#[test]
fn what_has_not_come_yet_leaves_no_mark() {
    // Cobalt reaches Bell 5 beats after its flash, Ferry sooner, Vault 10.
    let (mut early, mut late) = (
        Play::start(&with_cobalt(2.0)),
        Play::start(&with_cobalt(3.0)),
    );
    let sees = |play: &mut Play, who: &str| {
        play.look(who);
        let arrival = play.ask("arrival", json!({"lamp": "Cobalt", "observer": ""}));
        let said = play.ask("transcript", json!({"observer": ""}));
        let answers: Vec<String> = ["1", "2", "3", "4"]
            .iter()
            .map(|q| {
                let option = play.ask("option", json!({"question": q, "number": 1}));
                let out = play.go("answer", json!({"question": q, "answer": option}));
                format!("{} {}", out["result"], out["message"])
            })
            .collect();
        (play.stands.clone(), arrival, said, answers)
    };
    let mut told_apart = BTreeMap::new();
    for half in 0..26 {
        let beat = f64::from(half) / 2.0;
        for who in ["Bell", "Ferry", "Vault"] {
            if sees(&mut early, who) != sees(&mut late, who) {
                told_apart.entry(who).or_insert(beat);
            }
        }
        early.advance(0.5);
        late.advance(0.5);
    }
    let want = [("Bell", 7.0), ("Ferry", 4.5), ("Vault", 12.0)];
    assert_eq!(told_apart, BTreeMap::from(want));
}

/// Gate: saving with signals still on their way.
#[test]
fn a_save_in_transit_opens_to_the_same_end() {
    let mut whole = Play::start(&hall());
    whole.advance(16.0);
    for quarter in 0..=64 {
        let mut play = Play::start(&hall());
        play.advance(f64::from(quarter) / 4.0);
        play.go("save", json!({"slot": "a"}));
        let before = play.run();
        play.advance(3.0);
        play.go("load", json!({"slot": "a"}));
        assert_eq!(play.run(), before);
        // A scene that starts over and opens it again, as another sitting.
        play.go("world.stop", json!({}));
        play.stands.clear();
        play.go("world.start", json!({"records": hall().value()}));
        play.go("load", json!({"slot": "a"}));
        play.advance(16.0);
        assert_eq!(play.run()["came"], whole.run()["came"]);
        assert!(play.errors.is_empty(), "{:?}", play.errors);
    }
}

#[test]
fn a_save_that_does_not_add_up_is_refused_and_changes_nothing() {
    let mut play = Play::start(&hall());
    play.advance(7.5);
    play.answer("1", "Together");
    play.go("save", json!({"slot": "good"}));
    let good = play.slot("good");
    play.advance(1.0);
    let now = play.run();
    let changed = |field: &str, value: Value| {
        let mut bad = good.clone();
        bad[field] = value;
        bad.to_string()
    };
    let mut wrong_mark = good["filings"].clone();
    wrong_mark[0]["choice"] = json!(1);
    for (bad, why) in [
        ("not a save".to_string(), "damaged"),
        (changed("format", json!(2)), "format 2"),
        (changed("exhibit", json!("0000")), "another setup"),
        (changed("variant", json!(3)), "another setup"),
        (changed("now", json!(8_000_000)), "damaged"),
        (changed("accepted", json!(1)), "damaged"),
        (changed("came", json!([])), "damaged"),
        (changed("filings", wrong_mark), "damaged"),
        (changed("extra", json!(1)), "damaged"),
    ] {
        play.errors.clear();
        play.put("bad", &bad);
        play.go("load", json!({"slot": "bad"}));
        assert!(
            play.errors.len() == 1 && play.errors[0].contains(why),
            "{why}: {:?}",
            play.errors
        );
        assert_eq!(play.run(), now);
    }
    // Another setup's save doesn't fit either.
    let mut other = Play::start(&with_cobalt(3.0));
    other.put("a", &good.to_string());
    other.go("load", json!({"slot": "a"}));
    assert!(other.errors[0].contains("another setup"));
}

/// Gate: a replay only looks.
#[test]
fn a_replay_changes_nothing() {
    let mut play = Play::start(&hall());
    play.advance(10.0);
    let now = play.run();
    play.go("replay", json!({}));
    for _ in 0..90 {
        play.go("hook.keep_beat", json!({"dt": 1.0 / 30.0}));
        play.go("hook.show_hall", json!({}));
    }
    assert!((play.ask("beat", json!({})).as_f64().unwrap() - 3.0).abs() < 1e-3);
    assert_eq!(play.answer("1", "Together"), "not yet");
    play.look("Ferry");
    play.go("replay_to", json!({"beat": 5}));
    // The replay shows what Ferry had at 5, as the run itself did.
    let mut first = Play::start(&hall());
    first.advance(5.0);
    let record = json!({"observer": "Ferry"});
    assert_eq!(
        play.ask("transcript", record.clone()),
        first.ask("transcript", record)
    );
    play.go("end_replay", json!({}));
    assert_eq!(play.ask("beat", json!({})), 10.0);
    assert_eq!(play.run(), now);
}

#[test]
fn a_run_follows_the_steps_it_is_given_and_stops_at_the_end() {
    for rate in [20.0, 60.0, 144.0] {
        let mut play = Play::start(&hall());
        play.go("set_pace", json!({"pace": 4}));
        play.go("run", json!({}));
        for _ in 0..(5.0 * rate) as i32 {
            play.go("hook.keep_beat", json!({"dt": 1.0 / rate}));
            play.go("hook.show_hall", json!({}));
        }
        assert_eq!(play.ask("beat", json!({})), 16.0);
        assert_eq!(play.ask("running", json!({})), false);
        assert_eq!(play.told.last().unwrap(), "ended ");
        let mut jump = Play::start(&hall());
        jump.advance(16.0);
        assert_eq!(play.told, jump.told, "{rate} steps a second");
    }
}

/// Gate: wrong setups say what to fix, and nothing runs on them.
#[test]
fn a_setup_that_cannot_work_says_what_to_fix() {
    let two = || {
        Hall::new(16.0)
            .lamp("Amber", -6.0, &[1.0])
            .lamp("Fern", 2.0, &[2.0])
    };
    for (hall, why) in [
        (Hall::new(16.0), "no lamp yet"),
        (two(), "nobody to watch"),
        (
            two().observer("Bell", 0.0, &[(3.0, 3.0)]),
            "as fast as a signal",
        ),
        (
            two().observer("Bell", 0.0, &[(3.0, -9.0)]),
            "as fast as a signal",
        ),
        (two().observer("Bell", 0.0, &[(0.0, 0.0)]), "takes no time"),
        (
            two().lamp("Amber", 3.0, &[1.0]).observer("Bell", 0.0, &[]),
            "rename one",
        ),
        (
            two().lamp("Late", 3.0, &[15.0]).observer("Bell", 0.0, &[]),
            "after the end",
        ),
        (
            two().lamp("Odd", 3.0, &[-2.0]).observer("Bell", 0.0, &[]),
            "make it",
        ),
        (
            two()
                .lamp("Odd", 3.0, &[1.0, 1.0])
                .observer("Bell", 0.0, &[]),
            "twice on one beat",
        ),
        (
            two().observer("Bell", 0.0, &[]).observer("Bell", 1.0, &[]),
            "rename one",
        ),
        (
            two()
                .observer("Bell", 0.0, &[])
                .ask("Q", "sent_first", "Nobody"),
            "nobody to answer",
        ),
        (
            two().observer("Bell", 0.0, &[]).ask("Q", "tallest", "Bell"),
            "pick one of the list",
        ),
        (
            two()
                .observer("Bell", 0.0, &[])
                .ask("Q", "clock_ahead", "Bell"),
            "no second clock",
        ),
        (two().observer("", 0.0, &[]), "no name"),
        (
            two()
                .observer("Bell", 0.0, &[])
                .set("log_from", json!("soon")),
            "Project data",
        ),
        (Hall::with(json!({"length": 1e9})), "make it"),
        (Hall::with(json!({"signal_speed": 0})), "make it"),
        (Hall::with(json!({"tile": null})), "Project data"),
    ] {
        let mut play = Play::start(&hall);
        assert!(
            play.errors.iter().any(|e| e.contains(why)),
            "{why}: {:?}",
            play.errors
        );
        assert!(
            play.errors
                .iter()
                .all(|e| !e.contains("  ") && !e.ends_with('.'))
        );
        assert!(play.stands.is_empty() && play.told.is_empty());
        play.advance(1.0);
        assert!(play.errors.last().unwrap().contains("no exhibit running"));
        assert_eq!(play.ask("beat", json!({})), 0);
    }
}

#[test]
fn a_block_given_nonsense_says_so_and_changes_nothing() {
    let mut play = Play::start(&hall());
    play.advance(7.0);
    let now = (play.run(), play.stands.clone());
    for (op, args) in [
        ("advance", json!({"beats": -1})),
        ("advance", json!({"beats": "soon"})),
        ("advance", json!({"beats": 1e12})),
        ("look_from", json!({"observer": "Nobody"})),
        ("look_from", json!({"observer": 9})),
        ("compare_by", json!({"observer": "Nobody"})),
        ("answer", json!({"question": 9, "answer": 1})),
        ("answer", json!({"question": 1, "answer": "Mauve"})),
        ("answer", json!({"question": 1, "answer": 0})),
        ("replay_to", json!({"beat": -2})),
        ("set_pace", json!({"pace": 0})),
        ("set_puzzle", json!({"number": -1})),
        ("set_puzzle", json!({"number": 1.5})),
        ("save", json!({"slot": "../../etc"})),
        ("load", json!({"slot": "a b"})),
    ] {
        play.errors.clear();
        play.go(op, args.clone());
        assert_eq!(play.errors.len(), 1, "{op} {args}: {:?}", play.errors);
        assert_eq!((play.run(), play.stands.clone()), now, "{op} {args}");
    }
    assert!(
        play.plugin
            .call("clock", json!({"observer": "Nobody"}))
            .is_err()
    );
}

/// Gate: a scene without an exhibit pays nothing and is told nothing.
#[test]
fn a_scene_without_an_exhibit_is_left_alone() {
    let plugin = plugin();
    for records in [json!([]), json!(null)] {
        for (op, args) in [
            ("world.start", json!({"records": records})),
            ("hook.keep_beat", json!({"dt": 0.016})),
            ("hook.show_hall", json!({})),
            ("world.stop", json!({})),
        ] {
            assert_eq!(plugin.call(op, args).unwrap(), Value::Null, "{op}");
        }
    }
    assert_eq!(plugin.call("beat", json!({})).unwrap()["value"], 0);
    assert_eq!(
        plugin
            .call("question_text", json!({"question": 1}))
            .unwrap()["value"],
        ""
    );
}

/// Gate: one setup gives other puzzles that work, without a block rewritten.
#[test]
fn every_made_puzzle_works_and_keeps_what_was_placed() {
    let base = hall();
    let placed = base.model();
    let mut seen = std::collections::BTreeSet::new();
    let mut orders = std::collections::BTreeSet::new();
    for number in 1..=60 {
        let made = read_variant(&base.value(), Some(number)).unwrap().unwrap();
        let again = read_variant(&base.value(), Some(number)).unwrap().unwrap();
        assert_eq!(
            made.digest, again.digest,
            "puzzle {number} is always the same"
        );
        for (a, b) in placed.lamps.iter().zip(&made.lamps) {
            assert_eq!(
                (&a.name, a.x, a.flashes.len()),
                (&b.name, b.x, b.flashes.len())
            );
        }
        let mut answers = Vec::new();
        for question in &made.questions {
            let found = puzzle::review(&made, question).unwrap();
            assert_eq!(found.wrong, None, "puzzle {number}");
            answers.push(found.answer);
        }
        seen.insert(made.digest.clone());
        orders.insert(answers);
    }
    assert!(
        seen.len() >= 55 && orders.len() >= 6,
        "{} {orders:?}",
        seen.len()
    );
}

#[test]
fn a_reloaded_plugin_carries_on() {
    let mut play = Play::start(&hall());
    play.look("Ferry");
    play.go("set_puzzle", json!({"number": 4}));
    play.advance(6.25);
    play.go("run", json!({}));
    let state = play.plugin.call("world.save", json!({})).unwrap();
    let mut next = Play::start(&hall());
    next.go("world.restore", state);
    assert_eq!(next.run(), play.run());
    assert_eq!(next.ask("looking_from", json!({})), "Ferry");
    assert_eq!(next.ask("running", json!({})), true);
}

#[test]
fn the_editor_sees_the_plan_and_the_panel_checks_it() {
    let plugin = plugin();
    let args = json!({"records": hall().value(), "preview": true});
    let out = plugin.call("world.start", args).unwrap();
    let effects = out["effects"].as_array().unwrap();
    assert!(effects.len() > 5 && effects.iter().all(|e| e["effect"] == "mesh"));
    let project = |hall: &Hall| json!({"puzzle": 0, "$project": {"records": hall.value()}});
    let found = plugin.call("check", project(&hall())).unwrap();
    assert_eq!(found["ok"], true);
    let answers: Vec<&str> = (found["questions"].as_array().unwrap().iter())
        .map(|q| q["answer"].as_str().unwrap())
        .collect();
    assert_eq!(answers, ["Together", "Amber", "Bell", "No record can tell"]);
    let (wide, tall) = (
        found["picture"]["width"].as_u64(),
        found["picture"]["height"].as_u64(),
    );
    let rgb = found["picture"]["rgb"].as_str().unwrap();
    assert_eq!(rgb.len() as u64, wide.unwrap() * tall.unwrap() * 6);
    let broken = plugin.call("check", project(&Hall::new(16.0))).unwrap();
    assert_eq!(broken["ok"], false);
    assert!(
        broken["problems"][0]
            .as_str()
            .unwrap()
            .contains("no lamp yet")
    );
}
