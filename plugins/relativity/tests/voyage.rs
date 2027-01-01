//! Trips through the whole of it: the ship, places, what goes on at them,
//! messages, returns, saves and replays. Numbers are worked out here on their
//! own, from textbook formulas or by brute force, never with the plugin's.

#[path = "common/scene.rs"]
mod scene;

use blockloom_relativity::space::setup::SHIP;
use blockloom_relativity::space::vector::V3;
use blockloom_relativity::space::voyage::{Act, Event, Over, Replay, Save, Voyage, explain};
use scene::{Flight, STEP, Scene};
use serde_json::json;

fn close(a: f64, b: f64, off: f64, what: &str) {
    assert!(
        (a - b).abs() <= off,
        "{what}: {a} is not {b}, off by {:e}",
        a - b
    );
}

fn round_trip_scene() -> Scene {
    Scene::flat(20.0)
        .ship([0.0; 3], json!({"thrust": 50}))
        .place("Station", [0.0, 2.0, 0.0], json!({}))
        .place("Stay", [0.0, 0.0, 500.0], json!({}))
        .process(
            "Garden",
            "station",
            json!({"kind": "grows", "stages": [
            {"name": "seed", "seconds": 6}, {"name": "sprout", "seconds": 6},
            {"name": "bush", "seconds": 6}, {"name": "ripe"}]}),
        )
        .process(
            "Mill",
            "station",
            json!({"kind": "makes", "seconds": 2, "most": 100}),
        )
}

/// Burns out, turns it round, comes back and stops: four equal burns.
fn round_trip(flight: &mut Flight, burn: f64, coast: f64) {
    for (way, rest) in [(1.0, coast), (-1.0, 0.0), (-1.0, coast), (1.0, 0.0)] {
        flight.burn(way, 0.0, 0.0);
        flight.seconds(burn);
        flight.act(Act::Coast);
        flight.seconds(rest);
    }
    flight.act(Act::Hold);
}

#[test]
fn a_round_trip_counts_less_by_what_the_textbook_says() {
    let mut flight = Flight::new(&round_trip_scene());
    let (burn, coast) = (1.0, 3.0);
    round_trip(&mut flight, burn, coast);
    let own = 4.0 * burn + 2.0 * coast;
    close(flight.own(SHIP), own, 1e-9, "the ship's clock");
    // Steady acceleration a for s own seconds: c/a sinh(a s/c) at home, then
    // coasting at that speed stretches by cosh.
    let angle: f64 = 50.0 * burn / 20.0;
    let home = 4.0 * 20.0 / 50.0 * angle.sinh() + 2.0 * coast * angle.cosh();
    // Two kept-still clocks: the one left behind, and a control far off that
    // has nothing to do with the trip.
    close(flight.own(1), home, 1e-6 * home, "the station's clock");
    close(flight.own(2), flight.own(1), 1e-9, "the control's clock");
    close(V3(flight.x()).length(), 0.0, 1e-4, "where it ends");
    let met = &flight.voyage.state.meetings;
    assert_eq!(met.len(), 1);
    close(met[0].gap(), home - own, 0.05, "the gap at the return");
    close(
        met[0].trip.speed,
        met[0].gap(),
        1e-6 * home,
        "all of it from moving",
    );
    close(met[0].trip.depth, 0.0, 1e-12, "none from depth");
    let why = explain(&flight.setup, &met[0]);
    assert!(why.contains("All of it came from moving"), "{why}");
}

#[test]
fn a_ship_that_never_leaves_keeps_the_station_s_time() {
    let mut flight = Flight::new(&round_trip_scene());
    flight.seconds(60.0);
    close(flight.own(SHIP), flight.own(1), 1e-9, "both clocks");
    assert!(flight.voyage.state.meetings.is_empty());
}

#[test]
fn two_ways_between_the_same_two_moments_count_differently() {
    // Both leave the station, come back, and are compared when its clock
    // reads the same.
    let counted = |burns: &[(f64, f64, f64)]| {
        let mut flight = Flight::new(&round_trip_scene());
        for (x, z, s) in burns {
            flight.burn(*x, 0.0, *z);
            flight.seconds(*s);
        }
        flight.act(Act::Hold);
        flight.until(200.0, |f| f.own(1) >= 60.0);
        close(V3(flight.x()).length(), 0.0, 1.5, "where it ends");
        let late = flight.own(1) - 60.0;
        flight.own(SHIP) - late
    };
    let stays = counted(&[]);
    let short = counted(&[(1.0, 0.0, 1.0), (-1.0, 0.0, 2.0), (1.0, 0.0, 1.0)]);
    let long = counted(&[(0.0, 1.0, 1.5), (0.0, -1.0, 3.0), (0.0, 1.0, 1.5)]);
    close(stays, 60.0, 1e-6, "staying");
    assert!(
        stays > short + 1.0 && short > long + 1.0,
        "{stays} {short} {long}"
    );
    for (got, s) in [(short, 1.0), (long, 1.5)] {
        let angle: f64 = 50.0 * s / 20.0;
        let lost = 4.0 * (20.0 / 50.0 * angle.sinh() - s);
        close(got, 60.0 - lost, 0.02, "by the formula");
    }
}

fn hole_scene() -> Scene {
    Scene::hole()
        .ship([240.0, 0.0, 0.0], json!({"thrust": 120}))
        .place("Station", [240.0, 4.0, 0.0], json!({"pulse": 1}))
        .process(
            "Garden",
            "station",
            json!({"kind": "grows", "stages": [
            {"name": "seed", "seconds": 30}, {"name": "sprout", "seconds": 30},
            {"name": "ripe"}]}),
        )
        .process(
            "Cell",
            "ship",
            json!({"kind": "drains", "seconds": 1000, "most": 100}),
        )
}

/// Lets the ship fall from the station and stops it at `r`.
fn go_down(flight: &mut Flight, r: f64) {
    flight.burn(-1.0, 0.0, 0.0);
    flight.seconds(0.15);
    flight.act(Act::Coast);
    flight.until(60.0, |f| {
        let ship = f.voyage.state.ship.unwrap();
        let v = ship.speed(&f.setup.space);
        // Brakes once the way left is what stopping takes, with some spare
        // for the pull.
        let stretch = 1.0 / (1.0 - (v / 25.0).powi(2)).sqrt();
        let stop = 625.0 * (stretch - 1.0) / 78.0;
        V3(f.x()).length() - r < stop
    });
    flight.act(Act::Hold);
    flight.seconds(6.0);
}

#[test]
fn holding_still_deep_down_slows_the_ship_s_clock_by_the_still_ratio() {
    let mut flight = Flight::new(&hole_scene());
    go_down(&mut flight, 14.0);
    assert!(!flight.voyage.state.weak);
    let r = V3(flight.x()).length();
    assert!(r > 12.2 && r < 30.0, "{r}");
    let (ship, station) = (flight.own(SHIP), flight.own(1));
    flight.seconds(20.0);
    close(V3(flight.x()).length(), r, 2e-3, "it keeps its place");
    // Two clocks held still at r1 and r2 run as sqrt(1 - size / r).
    let rate = |r: f64| (1.0 - 12.0 / r).sqrt();
    let ratio = (flight.own(SHIP) - ship) / (flight.own(1) - station);
    let up = (240.0f64 * 240.0 + 16.0).sqrt();
    close(ratio, rate(r) / rate(up), 1e-5, "the ratio");
    // What the crew feels to stay there.
    let pull = 0.5 * 625.0 * 12.0 / (r * r) / rate(r);
    close(flight.voyage.state.felt, pull, 1e-2, "the weight");
}

#[test]
fn an_engine_too_weak_to_hold_falls_and_says_so() {
    let scene = Scene::hole().ship([16.0, 0.0, 0.0], json!({"thrust": 10}));
    let mut flight = Flight::new(&scene);
    flight.seconds(0.5);
    assert!(flight.voyage.state.weak);
    assert!(V3(flight.x()).length() < 16.0);
}

#[test]
fn a_fall_ends_at_the_horizon_with_a_clock_that_never_slowed() {
    let scene = Scene::hole().ship([60.0, 0.0, 0.0], json!({})).place(
        "Station",
        [60.0, 0.0, 3.0],
        json!({}),
    );
    let mut flight = Flight::new(&scene);
    flight.act(Act::Coast);
    flight.until(60.0, |f| f.voyage.state.over.is_some());
    assert_eq!(flight.voyage.state.over, Some(Over::Horizon));
    assert_eq!(flight.events.last(), Some(&Event::Ended(Over::Horizon)));
    close(V3(flight.x()).length(), 12.0, 1e-9, "where it ends");
    // The cycloid: r = R/2 (1 + cos n), own = R/2 sqrt(R/size)/c (n + sin n).
    let n = (2.0 * 12.0 / 60.0f64 - 1.0).acos();
    let own = 30.0 * (5.0f64).sqrt() / 25.0 * (n + n.sin());
    close(flight.own(SHIP), own, 1e-7, "its own clock");
    // Every step of it counted in full until the last.
    assert_eq!(flight.voyage.state.step, (own / STEP).ceil() as u64);
    // Nothing goes on past the edge of what this covers.
    let mark = flight.voyage.state.mark();
    flight.act(Act::Hold);
    flight.seconds(1.0);
    assert_eq!(flight.voyage.state.mark(), mark);
    assert!(matches!(flight.events.last(), Some(Event::Refused(_))));
}

/// The trip of the player test: down, a while there, and back to the station.
fn visit(flight: &mut Flight, stay: f64) {
    go_down(flight, 14.0);
    flight.seconds(stay);
    flight.burn(1.0, 0.0, 0.0);
    flight.until(120.0, |f| V3(f.x()).length() > 120.0);
    flight.act(Act::Coast);
    flight.until(120.0, |f| {
        let v = f.voyage.state.ship.unwrap().speed(&f.setup.space);
        let stretch = 1.0 / (1.0 - (v / 25.0).powi(2)).sqrt();
        240.0 - V3(f.x()).length() < 625.0 * (stretch - 1.0) / 120.0 + 2.0
    });
    flight.act(Act::Hold);
    flight.seconds(3.0);
}

#[test]
fn coming_back_settles_what_went_on_once() {
    let mut flight = Flight::new(&hole_scene());
    flight.seconds(0.1);
    // Not ripe, and nothing to take.
    flight.act(Act::Take(1));
    assert!(
        matches!(flight.events.last(), Some(Event::Refused(_))),
        "{:?}",
        flight.events
    );
    visit(&mut flight, 25.0);
    let state = &flight.voyage.state;
    assert!(state.with[0], "{:?} {:?}", state.ship, state.over);
    let meeting = state.meetings.last().unwrap();
    assert!(meeting.gap() > 15.0, "{}", meeting.gap());
    // Both parts of the explanation, checked against the clocks: the two
    // add up to the gap but for the few steps the docking is off by.
    close(
        meeting.trip.depth + meeting.trip.speed,
        meeting.gap(),
        0.1,
        "the parts",
    );
    assert!(meeting.trip.depth > meeting.trip.speed);
    // While away nothing was told. The return told the last stage, once.
    let garden = flight.setup.process_named("garden").unwrap();
    let stages: Vec<&Event> = (flight.events.iter())
        .filter(|e| matches!(e, Event::Stage(p, _) if *p == garden))
        .collect();
    assert_eq!(stages, [&Event::Stage(garden, 0), &Event::Stage(garden, 2)]);
    flight.act(Act::Take(garden));
    flight.act(Act::Take(garden));
    flight.steps(5);
    let took = flight
        .events
        .iter()
        .filter(|e| matches!(e, Event::Took(..)));
    assert_eq!(took.count(), 1);
    assert_eq!(flight.voyage.state.taken[garden], 1.0);
}

#[test]
fn seeing_a_place_is_not_being_there() {
    let mut flight = Flight::new(&hole_scene());
    go_down(&mut flight, 14.0);
    flight.seconds(8.0);
    let garden = flight.setup.process_named("garden").unwrap();
    let state = &flight.voyage.state;
    let (now, seen) = (state.own(&flight.setup, 1).unwrap(), state.seen[0].unwrap());
    // What is seen is old, by the time light takes, and comes quicker and
    // bluer than it left: that much from depth alone, as the ship holds.
    assert!(now - seen.own > 5.0, "{now} {}", seen.own);
    let r = V3(flight.x()).length();
    let up = (240.0f64 * 240.0 + 16.0).sqrt();
    let blue = ((1.0 - 12.0 / up) / (1.0 - 12.0 / r)).sqrt();
    close(seen.shift, blue, 1e-4, "the shift");
    flight.until(200.0, |f| {
        f.voyage.state.found(&f.setup, garden).unwrap().stage == 2
    });
    assert_ne!(
        flight
            .voyage
            .state
            .found_seen(&flight.setup, garden)
            .unwrap()
            .stage,
        2
    );
    flight.act(Act::Take(garden));
    let Some(Event::Refused(why)) = flight.events.last() else {
        panic!("taken from afar")
    };
    assert!(why.contains("go there first"), "{why}");
    assert_eq!(flight.voyage.state.taken[garden], 0.0);
}

#[test]
fn pulses_and_messages_come_as_late_as_light() {
    let mut flight = Flight::new(&hole_scene());
    go_down(&mut flight, 14.0);
    flight.seconds(4.0);
    let (own, pulses) = (flight.own(SHIP), flight.events.len());
    flight.seconds(10.0);
    let heard = flight.events[pulses..]
        .iter()
        .filter(|e| matches!(e, Event::Pulse(0)))
        .count() as f64;
    let shift = flight.voyage.state.seen[0].unwrap().shift;
    close(heard, (flight.own(SHIP) - own) * shift, 1.0, "pulses heard");
    // There and back: a radial signal takes (r2 - r1 + size ln((r2 - size) /
    // (r1 - size))) / c of far time each way. Both keep still, so each clock
    // counts its own still share of that.
    let (r1, r2) = (V3(flight.x()).length(), (240.0f64 * 240.0 + 16.0).sqrt());
    let far = (r2 - r1 + 12.0 * ((r2 - 12.0) / (r1 - 12.0)).ln()) / 25.0;
    let rate = |r: f64| (1.0 - 12.0 / r).sqrt();
    let sent = flight.own(SHIP);
    flight.act(Act::Send {
        from: 0,
        to: 1,
        text: "hi".into(),
    });
    flight.until(60.0, |f| !f.voyage.state.letters.is_empty());
    let answered = flight.own(1);
    flight.act(Act::Send {
        from: 1,
        to: 0,
        text: "hi yourself".into(),
    });
    flight.until(60.0, |f| f.voyage.state.letters.len() == 2);
    let letters = &flight.voyage.state.letters;
    assert_eq!(
        (letters[1].from, letters[1].text.as_str()),
        (1, "hi yourself")
    );
    // The answer left up to a step after the question came.
    let wait = (answered - letters[0].came) / rate(r2);
    close(
        letters[1].came - sent,
        (2.0 * far + wait) * rate(r1),
        2e-3,
        "there and back",
    );
}

#[test]
fn places_can_write_to_each_other_with_no_ship_about() {
    let scene =
        Scene::flat(20.0)
            .place("A", [0.0; 3], json!({}))
            .place("B", [0.0, 0.0, 47.0], json!({}));
    let mut flight = Flight::new(&scene);
    flight.seconds(30.0);
    flight.act(Act::Send {
        from: 1,
        to: 2,
        text: "hi".into(),
    });
    flight.seconds(3.0);
    let letter = &flight.voyage.state.letters[0];
    close(letter.came - letter.sent, 2.35, 1e-9, "its way");
}

#[test]
fn a_far_place_is_unknown_before_its_record() {
    let scene = Scene::flat(20.0)
        .ship([0.0; 3], json!({}))
        .place("Near", [0.0, 0.0, 100.0], json!({"known": 2}))
        .place("Old", [0.0, 0.0, -100.0], json!({"known": 60}));
    let mut flight = Flight::new(&scene);
    let seen = |f: &Flight, p: usize| f.voyage.state.seen[p].map(|s| s.own);
    assert_eq!(seen(&flight, 0), None);
    close(seen(&flight, 1).unwrap(), -5.0, 1e-9, "light from before");
    flight.seconds(2.9);
    assert_eq!(seen(&flight, 0), None);
    flight.seconds(0.2);
    close(
        seen(&flight, 0).unwrap(),
        3.1 - 5.0,
        1e-9,
        "its first light",
    );
}

#[test]
fn a_falling_lamp_fades_toward_the_horizon_and_never_goes_in() {
    let scene = Scene::hole()
        .ship([120.0, 0.0, 0.0], json!({"thrust": 100}))
        .place(
            "Lamp",
            [60.0, 0.0, 0.0],
            json!({"moves": "falls", "pulse": 0.5}),
        );
    let mut flight = Flight::new(&scene);
    let n = (2.0 * 12.0 / 60.0f64 - 1.0).acos();
    let cross = 30.0 * (5.0f64).sqrt() / 25.0 * (n + n.sin());
    let mut last = f64::INFINITY;
    for _ in 0..30 {
        flight.seconds(1.0);
        let seen = flight.voyage.state.seen[0].unwrap();
        assert!(seen.own < cross, "{} {cross}", seen.own);
        assert!(seen.shift <= last && seen.shift > 0.0);
        last = seen.shift;
    }
    assert!(last < 0.05, "{last}");
    // Its own clock went in on time, seen or not.
    close(
        flight.voyage.state.falls[0].unwrap().own,
        cross,
        1e-6,
        "its own end",
    );
    // What is sent after it never gets there, and it can't answer.
    let sent = |flight: &mut Flight, from: usize, to: usize| {
        flight.act(Act::Send {
            from,
            to,
            text: "wait".into(),
        });
    };
    sent(&mut flight, 0, 1);
    flight.seconds(20.0);
    let state = &flight.voyage.state;
    assert!(state.letters.is_empty() && state.flights.is_empty());
    sent(&mut flight, 1, 0);
    let last = flight.events.last();
    assert!(matches!(last, Some(Event::Refused(why)) if why.contains("past the horizon")));
    let pulses = flight
        .events
        .iter()
        .filter(|e| matches!(e, Event::Pulse(0)));
    // Some left before the start, while it was held there.
    assert!(pulses.count() <= (cross / 0.5) as usize + 8);
}

#[test]
fn saving_in_the_middle_changes_nothing_that_comes_after() {
    let fly = |flight: &mut Flight| {
        flight.act(Act::Send {
            from: 0,
            to: 1,
            text: "down here".into(),
        });
        flight.seconds(30.0);
    };
    let mut whole = Flight::new(&hole_scene());
    go_down(&mut whole, 14.0);
    let text = serde_json::to_string(&whole.voyage.save(&whole.setup)).unwrap();
    let before = whole.events.len();
    fly(&mut whole);

    let mut opened = Flight::new(&hole_scene());
    let save: Save = serde_json::from_str(&text).unwrap();
    opened.voyage = Voyage::open(&opened.setup, save).unwrap();
    fly(&mut opened);
    assert_eq!(opened.voyage.state.mark(), whole.voyage.state.mark());
    assert_eq!(opened.events, whole.events[before..]);

    // A save that was changed, or of another scene, is refused.
    let mut wrong: Save = serde_json::from_str(&text).unwrap();
    wrong.state.t += 1e-9;
    assert!(
        Voyage::open(&opened.setup, wrong)
            .unwrap_err()
            .contains("damaged")
    );
    let other = Scene::hole().ship([100.0, 0.0, 0.0], json!({})).setup();
    let save: Save = serde_json::from_str(&text).unwrap();
    assert!(
        Voyage::open(&other, save)
            .unwrap_err()
            .contains("another setup")
    );
}

#[test]
fn a_replay_goes_through_the_same_numbers_and_leaves_the_trip_alone() {
    let mut flight = Flight::new(&hole_scene());
    visit(&mut flight, 5.0);
    flight.act(Act::Take(0));
    flight.seconds(1.0);
    let mark = flight.voyage.state.mark();
    let mut replay = Replay::new(&flight.setup, &flight.voyage).unwrap();
    while !replay.is_over() {
        replay.advance(&flight.setup, &flight.voyage);
    }
    assert_eq!(replay.state.mark(), mark);
    assert_eq!(flight.voyage.state.mark(), mark);
}

#[test]
fn shorter_steps_come_to_the_same_trip() {
    let fly = |dt: f64, hold: bool| {
        let mut flight = Flight::new(&hole_scene());
        flight.dt = dt;
        flight.burn(-1.0, 0.0, 0.3);
        flight.seconds(0.2);
        flight.act(Act::Coast);
        flight.seconds(4.0);
        if hold {
            flight.act(Act::Hold);
        } else {
            flight.burn(0.05, 0.02, 0.0);
        }
        flight.seconds(6.0);
        let ship = flight.voyage.state.ship.unwrap();
        assert_eq!(flight.voyage.state.over, None);
        (ship.x, ship.t, flight.voyage.state.seen[0].unwrap().own)
    };
    for hold in [false, true] {
        let best = fly(1.0 / 960.0, hold);
        let mut last = f64::INFINITY;
        for dt in [1.0 / 30.0, 1.0 / 60.0, 1.0 / 120.0] {
            let got = fly(dt, hold);
            let miss = (got.0 - best.0).length() + (got.1 - best.1).abs();
            println!("hold {hold}, steps of {dt:.4} s miss by {miss:.2e}");
            if hold {
                // Its steering is set anew each step: half the step, half
                // the miss.
                assert!(miss < last * 0.6, "{dt} {miss} {last}");
            } else {
                // The way itself doesn't go by the game's steps at all.
                assert!(miss < 1e-6, "{dt} {miss}");
            }
            last = miss;
        }
        assert!(last < 0.1, "{last}");
    }
}

#[test]
fn what_can_t_be_says_what_to_do() {
    let bad = |scene: Scene, word: &str| {
        let why = scene.refusal();
        assert!(why.contains(word), "{why}");
    };
    let ship = || Scene::hole().ship([100.0, 0.0, 0.0], json!({}));
    bad(Scene::hole(), "Nothing here has a clock");
    bad(
        Scene::hole().ship([5.0, 0.0, 0.0], json!({})),
        "inside the hole",
    );
    bad(
        ship().place("Ship", [90.0, 0.0, 0.0], json!({})),
        "two called",
    );
    bad(
        ship().place("P", [14.0, 0.0, 0.0], json!({"moves": "circles"})),
        "as fast as a signal",
    );
    bad(
        Scene::flat(20.0).place("P", [9.0, 0.0, 0.0], json!({"moves": "circles"})),
        "how long a round takes",
    );
    bad(
        ship().process("Mill", "nobody", json!({"kind": "makes"})),
        "nobody's clock",
    );
    bad(
        ship().process("G", "ship", json!({"kind": "grows"})),
        "2 to 8 stages",
    );
    bad(
        ship().add("x", "ship", [90.0, 0.0, 0.0], json!({})),
        "two flown ships",
    );
    bad(
        Scene::new(json!({"signal_speed": -1})).ship([0.0; 3], json!({})),
        "signal speed can't be -1",
    );
    // Gravity is counted once: nothing else may move what goes by this space.
    let held = |mut scene: Scene, by: &str| {
        scene.records.last_mut().unwrap()["moved_by"] = json!(by);
        scene
    };
    bad(held(ship(), "physics"), "physics moves it too");
    bad(held(ship(), "character"), "walks as a character");
    let lamp = json!({"moves": "falls"});
    bad(
        held(ship().place("Lamp", [90.0, 0.0, 0.0], lamp), "parent"),
        "hangs off another",
    );
    // One that stays put may stand on whatever it likes.
    held(ship().place("P", [90.0, 0.0, 0.0], json!({})), "physics").setup();
}

#[test]
fn a_quick_pace_steers_as_finely() {
    let end = |pace: f64| {
        let scene = Scene::new(json!({"signal_speed": 25, "hole_size": 12, "pace": pace}))
            .ship([60.0, 0.0, 0.0], json!({"thrust": 120}));
        let mut flight = Flight::new(&scene);
        flight.act(Act::Hold);
        flight.seconds(20.0 / pace);
        flight.voyage.state.ship.unwrap()
    };
    let (one, quick) = (end(1.0), end(50.0));
    close((one.x - quick.x).length(), 0.0, 1e-6, "where it holds");
    close(one.own, quick.own, 1e-6, "its clock");
}

/// What a creator sees as a field's first value is what leaving it out means.
#[test]
fn the_fields_start_as_the_plugin_reads_them() {
    let schema: serde_json::Value =
        serde_json::from_str(include_str!("../package/schemas/relativity.json")).unwrap();
    let filled = |kind: &str, mut over: serde_json::Value| {
        let all = schema["components"].as_array().unwrap();
        let part = all.iter().find(|c| c["type_id"] == kind).unwrap();
        for field in part["fields"].as_array().unwrap() {
            let name = field["name"].as_str().unwrap();
            if !field["default"].is_null() && over[name].is_null() {
                over[name] = field["default"].clone();
            }
        }
        over
    };
    let stages = json!([{"name": "a", "seconds": 1}, {"name": "b", "seconds": 1}]);
    let build = |full: bool| {
        let with =
            |kind: &str, over: serde_json::Value| if full { filled(kind, over) } else { over };
        Scene::new(with("space", json!({})))
            .ship([100.0, 0.0, 0.0], with("ship", json!({})))
            .add("a", "place", [90.0, 0.0, 0.0], with("place", json!({})))
            .add(
                "b",
                "process",
                [0.0; 3],
                with("process", json!({"on": "a", "stages": stages})),
            )
            .add(
                "c",
                "sight",
                [91.0, 0.0, 0.0],
                with("sight", json!({"on": "a"})),
            )
            .setup()
    };
    assert_eq!(build(false), build(true));
}

#[test]
fn what_is_in_the_way_hides_a_place_and_what_is_beside_it_doesn_t() {
    let view = |x: f64, high: f64| {
        let scene = Scene::flat(20.0)
            .ship([0.0; 3], json!({}))
            .place("Far", [0.0, 0.0, -100.0], json!({}))
            .place("Wall", [0.0, 0.0, -50.0], json!({}))
            .add(
                "w",
                "sight",
                [x, 0.0, -50.0],
                json!({"on": "wall", "shape": "box", "wide": 20, "high": high, "deep": 1}),
            );
        let flight = Flight::new(&scene);
        let state = &flight.voyage.state;
        let ship = state.ship.unwrap();
        let (left, _, way) = state.light_at(&flight.setup, 0, ship.x, 0.0, None).unwrap();
        state.is_hidden(&flight.setup, 0, ship.x, &way, -left)
    };
    assert!(view(0.0, 1.0));
    assert!(view(9.5, 1.0));
    assert!(!view(10.5, 1.0));
    // Round a hole light comes by ways a straight line doesn't show: a wall
    // on the straight line between is not in the way, one on the bend is.
    let bent = |at: [f64; 3]| {
        let scene = Scene::hole()
            .ship([60.0, 0.0, 0.0], json!({"thrust": 100}))
            .place("Far", [-60.0, 0.0, 1.0], json!({}))
            .place("Orb", at, json!({}))
            .add(
                "b",
                "sight",
                at,
                json!({"on": "orb", "wide": 8, "high": 8, "deep": 8}),
            );
        let flight = Flight::new(&scene);
        let state = &flight.voyage.state;
        let ship = state.ship.unwrap();
        let (left, _, way) = state.light_at(&flight.setup, 0, ship.x, 0.0, None).unwrap();
        state.is_hidden(&flight.setup, 0, ship.x, &way, -left)
    };
    assert!(!bent([30.0, 0.0, 0.0]));
    let top = (20..50).any(|z| bent([0.0, 0.0, f64::from(z)]));
    assert!(top, "it goes over on the lantern's side");
    assert!(!(20..50).any(|z| bent([0.0, 0.0, -f64::from(z)])));
}
