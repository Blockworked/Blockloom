//! Exercise the same calendar, commands, journal, compressed saves and
//! reporters as a running living world. The field owns no second clock.

use blockloom_core::living::calendar::Strategy;
use blockloom_core::living::sense;
use blockloom_core::living::spec::{
    CommandSpec, Datum, RegionSpec, RuleSpec, StepSpec, TriggerSpec,
};
use blockloom_core::living::state::{Holder, Outcome};
use blockloom_core::living::store::{Store, Trouble};
use blockloom_core::living::view::Focus;
use blockloom_core::living::world::Logged;
use blockloom_core::living::{Answer, LivingSpec, Providers, World};
use blockloom_core::matter::FieldSpec;
use blockloom_core::value::Evaluated;
use serde_json::json;
use std::sync::{Arc, Mutex};

fn yard() -> LivingSpec {
    serde_json::from_value(json!({
        "enabled": true,
        "materials": FieldSpec::demo(),
        "clock": {"tick_millis": 50, "away": true, "away_limit": 120},
        "regions": [{"id": "yard", "fields": {"valve": 0, "heat": 0, "dig": 0, "return": 0}}],
    }))
    .unwrap()
}

fn world(spec: &LivingSpec) -> World {
    World::new(spec, &Providers::default()).unwrap()
}

fn control(number: u64, field: &str, value: &str) -> CommandSpec {
    CommandSpec {
        from: "pilot".into(),
        number,
        region: "yard".into(),
        steps: vec![StepSpec::Set {
            field: field.into(),
            of: "here".into(),
            value: value.into(),
        }],
        ..Default::default()
    }
}

fn accepted(w: &mut World, command: CommandSpec) {
    let answer = w.ask(command);
    assert!(
        matches!(&answer, Answer::Did(r) if matches!(r.outcome, Outcome::Done { .. })),
        "{answer:?}"
    );
}

fn journal(w: &mut World) -> Vec<Logged> {
    let mut lines = w.take_log();
    lines.push(w.mark(true));
    lines
}

fn reading(w: &World, id: &str, key: &str) -> i64 {
    w.material_value(id, key).unwrap()
}

#[test]
fn reporters_distinguish_storage_temperature_external_heat_and_transmitted_load() {
    let mut spec = yard();
    let cells = &mut spec.materials.as_mut().unwrap().cells;
    cells[0].rests_on = "bank".into();
    cells[2].latent = 250;
    let mut w = world(&spec);
    assert_eq!(reading(&w, "bank", "supported"), 10000);
    assert_eq!(reading(&w, "bank", "first_wet"), -1);
    accepted(&mut w, control(1, "heat", "1"));
    for t in 1..=26 {
        w.pass(1);
        w.catch_up();
        let h = t * 50;
        let latent = (h - 1000i64).clamp(0, 250);
        assert_eq!(reading(&w, "left", "supplied"), h);
        assert_eq!(reading(&w, "bank", "heat"), h);
        assert_eq!(reading(&w, "bank", "temperature"), h - latent);
        assert_eq!(reading(&w, "bank", "latent"), latent);
        assert_eq!(reading(&w, "bank", "hot"), i64::from(t >= 25));
    }
    accepted(&mut w, control(2, "heat", "0"));
    w.pass(3);
    w.catch_up();
    assert_eq!(reading(&w, "right", "removed"), 75);
    assert_eq!(reading(&w, "bank", "latent"), 225);
    assert_eq!(reading(&w, "bank", "temperature"), 1000);
    assert_eq!(reading(&w, "bank", "hot"), 0);
}

#[test]
fn a_full_clock_refuses_more_time_without_wrapping_or_advancing() {
    let mut w = world(&yard());
    assert_eq!(w.pass(i64::MAX), 100);
    assert_eq!(w.pass(i64::MAX), 0);
    assert_eq!(w.pass(i64::MIN), 0);
    assert_eq!(w.held(), i64::MAX);
    assert_eq!((w.tick(), w.behind()), (0, 100));
    assert_eq!(w.see(i64::MIN), 0);
    assert_eq!(w.see(i64::MAX), i64::MAX);
}

#[test]
fn a_control_at_tick_n_first_applies_in_the_following_interval() {
    let mut spec = yard();
    spec.rules = serde_json::from_value(json!([
        {"id":"open","trigger":{"on":"every","ticks":6,"offset":1},"phase":"weather",
            "steps":[{"do":"set","field":"valve","value":"1"}]},
        {"id":"close","trigger":{"on":"every","ticks":6,"offset":3},"phase":"tell",
            "steps":[{"do":"set","field":"valve","value":"0"}]}
    ]))
    .unwrap();
    let mut w = world(&spec);
    for (n, (left, right, topology)) in [
        (10000, 0, 0),
        (9880, 120, 1),
        (9760, 240, 1),
        (9760, 240, 2),
        (9760, 240, 2),
    ]
    .into_iter()
    .enumerate()
    {
        w.pass(1);
        w.catch_up();
        let field = w.materials().unwrap();
        assert_eq!(field.tick, n as u64 + 1);
        assert_eq!(field.topology, topology);
        assert_eq!(reading(&w, "left", "water"), left);
        assert_eq!(reading(&w, "right", "water"), right);
        assert_eq!(reading(&w, "bank", "water"), 0);
        w.audit().unwrap();
    }
}

#[test]
fn deferred_work_survives_real_store_restart_and_repairs_from_the_previous_cut() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("slot");
    let p = Providers::default();
    let (mut store, absent) = Store::open(&path, &p).unwrap();
    assert!(absent.is_none());
    let mut w = world(&yard());
    store.keep(vec![], &w.save()).unwrap();
    accepted(&mut w, control(1, "dig", "1"));
    accepted(&mut w, control(2, "valve", "1"));
    accepted(&mut w, control(3, "heat", "1"));
    assert_eq!(w.away(200), 120);
    assert_eq!(w.run(|done| done < 40).events, 40);
    assert_eq!(w.behind(), 80);
    assert_eq!(reading(&w, "bank", "hot"), 1);
    assert_eq!(reading(&w, "bank", "wet"), 1);
    assert_eq!(reading(&w, "bank", "failed"), 1);
    let first_wet = w.materials().unwrap().inventories()[2].first_wet.unwrap();
    assert_eq!(first_wet, 32);
    assert_eq!(reading(&w, "bank", "first_wet"), 32);
    assert_eq!(reading(&w, "bank", "water"), 666);
    store.keep(w.take_log(), &w.save()).unwrap();
    accepted(&mut w, control(4, "heat", "0"));
    accepted(&mut w, control(5, "return", "1"));
    accepted(&mut w, control(6, "valve", "0"));
    accepted(&mut w, control(7, "dig", "0"));
    w.run(|done| done < 3);
    store.append(journal(&mut w)).unwrap();
    assert!(matches!(Store::open(&path, &p), Err(Trouble::Taken)));
    drop(store);
    for damage in [false, true] {
        if damage {
            std::fs::write(path.join("world-2"), b"torn").unwrap();
        }
        let (_store, opened) = Store::open(&path, &p).unwrap();
        let opened = opened.unwrap();
        assert_eq!(opened.repaired.is_some(), damage);
        let mut again = opened.world;
        again.audit().unwrap();
        assert_eq!(again.digest(), w.digest());
        assert_eq!(again.clock(), 120);
        assert_eq!(again.tick(), 43);
        assert_eq!(again.materials(), w.materials());
        let before = again.digest();
        assert!(matches!(
            again.ask(control(2, "valve", "1")),
            Answer::Again(_)
        ));
        assert_eq!(again.ask(control(2, "valve", "0")), Answer::Reused);
        assert_eq!(again.digest(), before);
        again.catch_up();
        assert_eq!(reading(&again, "left", "water"), 10000);
        assert_eq!(reading(&again, "bank", "wet"), 0);
        assert_eq!(reading(&again, "bank", "hot"), 0);
        assert_eq!(
            again.materials().unwrap().inventories()[2].first_wet,
            Some(first_wet)
        );
        assert_eq!(again.materials().unwrap().supplied, 2000);
        assert_eq!(again.materials().unwrap().removed, 1519);
        assert_eq!(reading(&again, "left", "heat"), 481);
        again.audit().unwrap();
    }
}

#[test]
fn every_partial_cut_replays_the_same_controls_and_future() {
    let mut spec = yard();
    spec.rules = serde_json::from_value(json!([
        {"id":"pulse","trigger":{"on":"every","ticks":2},
            "steps":[{"do":"signal","signal":"start","after":"0"}]},
        {"id":"open","trigger":{"on":"signal","signal":"start"},
            "steps":[{"do":"set","field":"heat","value":"1"}]},
        {"id":"rest","trigger":{"on":"every","ticks":5},
            "steps":[{"do":"set","field":"heat","value":"0"}]}
    ]))
    .unwrap();
    let mut baseline = world(&spec);
    let seed = baseline.save();
    baseline.pass(12);
    let events = baseline.catch_up().events;
    assert!(events > 12);
    for cut in 0..=events {
        let mut w = world(&spec);
        w.use_strategy(Strategy::Heap);
        w.pass(12);
        assert_eq!(w.run(|done| done < cut).events, cut);
        let initial = w.digest();
        let held = w.save();
        let mut replay = World::open(seed.clone(), &Providers::default()).unwrap();
        replay.replay(&journal(&mut w)).unwrap();
        assert_eq!(initial, replay.digest(), "initial cut {cut}");
        assert_eq!(w.materials(), replay.materials());
        let mut restored = World::open(held, &Providers::default()).unwrap();
        restored.use_strategy(Strategy::Scan);
        for actor in [&mut w, &mut restored] {
            accepted(actor, control(1, "valve", "1"));
            actor.run(|done| done < 3);
            accepted(actor, control(2, "heat", "0"));
            actor.run(|done| done < 2);
        }
        replay.replay(&journal(&mut w)).unwrap();
        assert_eq!(w.digest(), replay.digest(), "second cut {cut}");
        w.catch_up();
        restored.catch_up();
        replay.catch_up();
        assert_eq!(w.digest(), restored.digest(), "snapshot {cut}");
        assert_eq!(w.digest(), replay.digest(), "journal {cut}");
        assert_eq!(w.materials(), replay.materials());
        w.audit().unwrap();
    }
}

#[test]
fn reject_incompatible_recipes_controls_and_cuts_before_adoption() {
    let spec = yard();
    let mut w = world(&spec);
    accepted(&mut w, control(1, "valve", "1"));
    w.pass(2);
    w.catch_up();
    let before = w.digest();
    w.take_log();
    for change in 0..6 {
        let mut wrong = spec.clone();
        match change {
            0 => wrong.materials = None,
            1 => wrong.clock.tick_millis += 1,
            2 => wrong.materials.as_mut().unwrap().cells[0].capacity += 1,
            3 => {
                wrong.regions[0].fields.remove("heat");
            }
            4 => {
                wrong.regions[0]
                    .fields
                    .insert("Valve".into(), Datum::Number(1));
            }
            _ => wrong.regions[0].id = "missing".into(),
        }
        assert!(
            w.adopt(&wrong)
                .unwrap_err()
                .iter()
                .any(|p| p.place == "materials" && !p.warning)
        );
        assert_eq!(before, w.digest());
        assert!(w.take_log().is_empty());
    }
    let saved = w.save();
    let p = Providers::default();
    for change in 0..6 {
        let mut bad = saved.clone();
        match change {
            0 => bad.state.materials = None,
            1 => bad.state.format = 1,
            2 => bad.state.tick -= 1,
            3 => Arc::make_mut(bad.state.materials.as_mut().unwrap()).cursor = 0,
            4 => bad.state.regions[0].fields.clear(),
            _ => {
                Arc::make_mut(bad.state.materials.as_mut().unwrap())
                    .field
                    .supplied += 1
            }
        }
        assert!(World::open(bad, &p).is_err(), "save {change}");
    }
    let mut bad = w.mark(false);
    if let Logged::Clock { cursor, .. } = &mut bad {
        *cursor = Some(cursor.unwrap() + 1);
    }
    assert!(World::open(saved, &p).unwrap().replay(&[bad]).is_err());
}

#[test]
fn control_transactions_refuse_text_stale_and_conflicting_requests() {
    let mut spec = yard();
    spec.limits.receipts = 2;
    let mut w = world(&spec);
    let mut bad = control(1, "valve", "1");
    bad.steps.extend(control(1, "heat", r#""words""#).steps);
    assert!(matches!(w.ask(bad),Answer::Did(r) if matches!(r.outcome,Outcome::Refused{..})));
    let mut once = control(2, "heat", "1");
    once.once = "heater".into();
    accepted(&mut w, once.clone());
    let mut conflict = control(3, "heat", "0");
    conflict.once = "heater".into();
    assert_eq!(w.ask(conflict), Answer::Reused);
    assert_eq!(w.ask(control(2, "heat", "1")), Answer::Reused);
    let mut stale = control(3, "valve", "1");
    stale.seen_region = Some(0);
    assert!(matches!(w.ask(stale),Answer::Did(r) if matches!(r.outcome,Outcome::Refused{..})));
    w.pass(1);
    w.catch_up();
    assert_eq!(reading(&w, "bank", "heat"), 50);
    assert_eq!(reading(&w, "left", "water"), 10000);
    let mut w = World::open(w.save(), &Providers::default()).unwrap();
    let before = w.digest();
    assert_eq!(w.ask(control(1, "heat", "1")), Answer::Expired);
    assert!(matches!(w.ask(once), Answer::Again(_)));
    assert!(matches!(
        w.ask(control(u64::MAX, "heat", "0")),
        Answer::Invalid(_)
    ));
    assert_eq!(before, w.digest());
}

#[test]
fn blocks_read_the_accepted_cells_without_exposing_a_second_writer() {
    let mut w = world(&yard());
    accepted(&mut w, control(1, "valve", "1"));
    w.pass(8);
    w.run(|done| done < 1);
    let before = w.digest();
    let report = w.report(&Focus::default()).materials.unwrap();
    assert_eq!(report.tick, 1);
    assert!(
        report
            .rows
            .iter()
            .any(|(key, row)| key == "@right" && row.contains("120/10000"))
    );
    let world = Arc::new(Mutex::new(w));
    sense::update(|s| s.world = Some(world.clone()));
    let args = [
        Evaluated::Text("water".into()),
        Evaluated::Text("@right".into()),
    ];
    assert_eq!(
        sense::read_field("", &args).unwrap().as_number().unwrap(),
        120.0
    );
    assert!(sense::asked(&world.lock().unwrap(), "living_set", "", &args).is_err());
    sense::update(|s| s.world = None);
    assert_eq!(before, world.lock().unwrap().digest());
}

#[test]
fn plain_world_has_no_field_records_and_preserves_its_format() {
    let mut spec = yard();
    spec.materials = None;
    let mut w = world(&spec);
    assert!(w.materials().is_none());
    assert!(w.report(&Focus::default()).materials.is_none());
    w.pass(10);
    assert_eq!(w.catch_up().events, 0);
    let saved = w.save();
    let value = serde_json::to_value(&saved).unwrap();
    assert_eq!(value["state"]["format"], 1);
    for key in ["state", "spec"] {
        assert!(value[key].get("materials").is_none());
    }
    assert!(
        serde_json::to_value(w.mark(true))
            .unwrap()
            .get("cursor")
            .is_none()
    );
    assert_eq!(
        w.digest(),
        World::open(saved, &Providers::default()).unwrap().digest()
    );
}

#[test]
fn material_digest_binds_future_control_names_and_retention_limits() {
    for enabled in [false, true] {
        let mut spec = yard();
        if !enabled {
            spec.materials = None;
        }
        let mut w = world(&spec);
        let original = w.digest();
        let mut save = w.save();
        let extra = blockloom_core::living::Id::parse("new_word").unwrap();
        save.state.tables.words.add(&extra);
        let mut added = World::open(save, &Providers::default()).unwrap();
        assert_eq!(added.digest() != original, enabled);
        assert_eq!(added.materials(), w.materials());
        let mut wrong = w.save();
        Arc::make_mut(&mut wrong.spec).limits.receipts = 1;
        assert_eq!(World::open(wrong, &Providers::default()).is_err(), enabled);
        spec.limits.receipts = 1;
        assert_eq!(world(&spec).digest() != original, enabled);
    }
}

#[test]
fn exhausted_heat_refuses_the_entire_interval_and_allows_a_repair_command() {
    let mut spec = yard();
    spec.regions[0]
        .fields
        .insert("heat".into(), Datum::Number(1));
    // Skip to the last representable 50-token heater tick with every valve closed.
    let tick = (i64::MAX / 4) / 50;
    let heat = tick * 50;
    let mut snapshot = serde_json::to_value(world(&spec).save()).unwrap();
    let state = &mut snapshot["state"];
    state["tick"] = json!(tick);
    state["last"] = json!([tick, 0]);
    state["clock"] = json!(tick);
    state["done"] = json!(tick);
    state["materials"]["cursor"] = json!(tick);
    let field = &mut state["materials"]["field"];
    field["tick"] = json!(tick);
    field["supplied"] = json!(heat);
    field["cells"][2]["heat"] = json!(heat);
    field["cells"][2]["changed"] = json!(25);
    let p = Providers::default();
    let mut w = World::open(serde_json::from_value(snapshot).unwrap(), &p).unwrap();
    let start = w.save();
    accepted(&mut w, control(1, "valve", "1"));
    w.pass(1);
    let before = w.digest();
    for _ in 0..3 {
        assert_eq!(w.catch_up().events, 0);
        assert_eq!((w.tick(), w.behind()), (tick, 1));
        assert!(!w.material_trouble().is_empty());
        assert_eq!(reading(&w, "right", "water"), 0);
        assert_eq!(reading(&w, "right", "open"), 0);
        assert_eq!(w.digest(), before);
    }
    let held = w.save();
    let mut replay = World::open(start, &p).unwrap();
    replay.replay(&journal(&mut w)).unwrap();
    assert_eq!(replay.digest(), before);
    assert_eq!(replay.catch_up().events, 0);
    assert_eq!(replay.digest(), before);
    let mut again = World::open(held, &p).unwrap();
    for current in [&mut w, &mut again] {
        accepted(current, control(2, "heat", "0"));
        assert_eq!(current.tick(), tick);
        assert_eq!(reading(current, "right", "water"), 0);
        assert_eq!(current.catch_up().events, 1);
        assert!(current.material_trouble().is_empty());
        assert_eq!(current.tick(), tick + 1);
        assert_eq!(reading(current, "right", "water"), 120);
        assert_eq!(reading(current, "bank", "heat"), heat - 25);
        assert_eq!(current.materials().unwrap().removed, 25);
        current.audit().unwrap();
    }
    replay.replay(&journal(&mut w)).unwrap();
    assert_eq!(w.digest(), again.digest());
    assert_eq!(w.digest(), replay.digest());
}

#[test]
fn repeated_time_away_has_one_bounded_backlog_and_no_camera_advancement() {
    let mut w = world(&yard());
    let initial = w.digest();
    assert_eq!(w.away(100), 100);
    assert_ne!(initial, w.digest());
    assert_eq!(w.away(100), 20);
    assert_eq!(w.away(100), 0);
    assert_eq!(w.pass(1), 0);
    let before = w.digest();
    for _ in 0..4 {
        assert_eq!(w.report(&Focus::default()).materials.unwrap().tick, 0);
        assert_eq!(w.run(|_| false).events, 0);
    }
    assert_eq!(w.digest(), before);
    assert_eq!(w.behind(), 120);
    let mut w = World::open(w.save(), &Providers::default()).unwrap();
    for n in 1..=12 {
        assert_eq!(w.run(|done| done < 10).events, 10);
        assert_eq!(w.tick(), n * 10);
        assert_eq!(w.behind(), 120 - n * 10);
        w.audit().unwrap();
    }
    assert_eq!(w.catch_up().events, 0);
}

#[test]
fn a_drive_takes_one_interval_per_physics_step_even_after_a_backlog() {
    let mut spec = yard();
    spec.clock.away = false;
    spec.materials
        .as_mut()
        .unwrap()
        .bindings
        .push(blockloom_core::matter::Binding {
            actor: "gate".into(),
            cell: "right".into(),
            full: 10000,
            travel_mm: [0, 1000, 0],
            ..Default::default()
        });
    spec.rules = serde_json::from_value(json!([
        {"id":"start","trigger":{"on":"every","ticks":10,"offset":1},
            "steps":[{"do":"signal","signal":"open"}]},
        {"id":"respond","trigger":{"on":"signal","signal":"open"},
            "steps":[{"do":"set","field":"valve","value":"1"}]}
    ]))
    .unwrap();
    let mut w = world(&spec);
    w.pass(5);
    let paused = w.run_fixed_step(false, |_| true);
    assert_eq!((paused.events, paused.behind), (0, 5));
    let first = w.run_fixed_step(true, |_| true);
    assert_eq!((first.events, first.behind), (3, 4));
    assert_eq!(reading(&w, "right", "water"), 0);
    let mut w = World::open(w.save(), &Providers::default()).unwrap();
    for i in 1..=4 {
        let next = w.run_fixed_step(true, |_| true);
        assert_eq!(next.events, 1);
        assert_eq!(next.behind, 4 - i);
        assert_eq!(reading(&w, "right", "water"), 120 * i);
    }
    assert!(w.settled());
    let mut scalar = world(&yard());
    scalar.pass(5);
    assert_eq!(scalar.run_fixed_step(true, |_| true).events, 5);
}

#[test]
fn a_late_command_cannot_reopen_a_valve_or_spend_a_number_after_reload() {
    let spec = yard();
    let mut w = world(&spec);
    accepted(&mut w, control(1, "valve", "1"));
    w.pass(1);
    w.catch_up();
    accepted(&mut w, control(3, "valve", "0"));
    w.pass(2);
    w.catch_up();
    let mut next = World::open(w.save(), &Providers::default()).unwrap();
    let before = next.digest();
    assert_eq!(next.ask(control(2, "valve", "1")), Answer::Expired);
    assert!(matches!(
        next.ask(control(1, "valve", "1")),
        Answer::Again(_)
    ));
    assert_eq!(next.ask(control(3, "valve", "1")), Answer::Reused);
    assert_eq!(next.digest(), before);
    next.pass(1);
    next.catch_up();
    assert_eq!(reading(&next, "right", "water"), 120);
}

fn crowded_yard() -> LivingSpec {
    let mut spec = yard();
    spec.limits.receipts = 1;
    spec.regions.push(RegionSpec {
        id: "upstream".into(),
        ..Default::default()
    });
    // Fill the whole immediate command budget with tick one's round zero.
    spec.rules = (0..256)
        .map(|i| RuleSpec {
            id: format!("timer_{i}"),
            regions: vec!["yard".into()],
            trigger: TriggerSpec::Every {
                ticks: 10,
                offset: 1,
            },
            steps: control(0, "clock_hand", "1").steps,
            ..Default::default()
        })
        .collect();
    spec
}

#[test]
fn one_retained_answer_survives_a_crowded_cross_region_control_queue() {
    let spec = crowded_yard();
    let mut w = world(&spec);
    let providers = Providers::default();
    let mut replay = World::open(w.save(), &providers).unwrap();
    let earlier = control(1, "dig", "0");
    accepted(&mut w, earlier.clone());
    w.pass(2);
    assert_eq!(w.run(|n| n < 1).events, 1);
    assert_eq!(w.tick(), 1);
    let mut first = control(2, "valve", "1");
    first.region = "upstream".into();
    let StepSpec::Set { of, .. } = &mut first.steps[0] else {
        unreachable!()
    };
    *of = "yard".into();
    let Answer::Did(waiting) = w.ask(first.clone()) else {
        panic!("open was not queued")
    };
    assert_eq!(waiting.outcome, Outcome::Waiting);
    assert!(matches!(w.ask(earlier.clone()), Answer::Again(_)));
    replay.replay(&journal(&mut w)).unwrap();
    assert_eq!(replay.digest(), w.digest());
    let saved = w.save();
    for damage in 0..4 {
        let mut bad = saved.clone();
        let sender = bad.state.senders.get_mut("pilot").unwrap();
        match damage {
            0 => sender.next = 2,
            1 => sender.receipts.get_mut(&2).unwrap().asked.clear(),
            2 => sender.receipts.get_mut(&2).unwrap().outcome = Outcome::Done { tick: 1 },
            _ => bad.state.events = Default::default(),
        }
        assert!(World::open(bad, &providers).is_err());
    }
    let bytes = serde_json::to_vec(&saved).unwrap();
    let mut reopened = World::open(serde_json::from_slice(&bytes).unwrap(), &providers).unwrap();
    reopened.use_strategy(Strategy::Scan);
    for current in [&mut w, &mut reopened] {
        assert!(matches!(current.ask(earlier.clone()), Answer::Again(_)));
        assert_eq!(current.ask(first.clone()), Answer::Again(waiting.clone()));
        let close = control(3, "valve", "0");
        let Answer::Did(done) = current.ask(close.clone()) else {
            panic!("close was not accepted")
        };
        assert_eq!(done.outcome, Outcome::Done { tick: 1 });
        assert_eq!(current.ask(close), Answer::Again(done));
        assert_eq!(current.ask(first.clone()), Answer::Expired);
        assert_eq!(current.state().senders["pilot"].receipts.len(), 1);
        current.catch_up();
        assert_eq!(current.tick(), 2);
        assert_eq!(reading(current, "right", "water"), 0);
        assert_eq!(current.materials().unwrap().topology, 0);
        current.audit().unwrap();
    }
    replay.replay(&journal(&mut w)).unwrap();
    assert_eq!(replay.digest(), w.digest());
    assert_eq!(reopened.digest(), w.digest());
}

#[test]
fn an_existing_once_key_cannot_mask_a_conflicting_retained_number() {
    let mut w = world(&yard());
    let mut heater = control(1, "heat", "1");
    heater.once = "heater".into();
    accepted(&mut w, heater.clone());
    accepted(&mut w, control(2, "valve", "1"));
    let mut bad = w.save();
    bad.state.senders.clear();
    assert!(World::open(bad, &Providers::default()).is_err());
    let mut w = World::open(w.save(), &Providers::default()).unwrap();
    let before = w.digest();
    heater.number = 2;
    assert_eq!(w.ask(heater.clone()), Answer::Reused);
    heater.number = 0;
    assert!(matches!(w.ask(heater.clone()), Answer::Again(_)));
    heater.from = "friend".into();
    assert!(matches!(w.ask(heater), Answer::Again(_)));
    assert_eq!(before, w.digest());
    assert!(w.take_log().is_empty());
}

#[test]
fn adopting_rules_keeps_fields_introduced_while_draining_pending_commands() {
    let mut spec = crowded_yard();
    let mut w = world(&spec);
    let mut replay = World::open(w.save(), &Providers::default()).unwrap();
    w.pass(1);
    assert_eq!(w.run(|n| n < 1).events, 1);
    let answer = w.ask(control(1, "pressure", "42"));
    assert!(matches!(answer, Answer::Did(r) if r.outcome == Outcome::Waiting));
    spec.limits.receipts += 1;
    assert!(w.adopt(&spec).unwrap());
    let id = blockloom_core::living::Id::parse("pressure").unwrap();
    let index = w.state().tables.words.find(&id).unwrap();
    assert!(
        w.state().regions[0]
            .fields
            .contains(&(index, Datum::Number(42)))
    );
    replay.replay(&journal(&mut w)).unwrap();
    let mut reopened = World::open(w.save(), &Providers::default()).unwrap();
    assert_eq!(replay.digest(), w.digest());
    assert_eq!(reopened.digest(), w.digest());
}

#[test]
fn quiet_stock_and_saved_ledger_stop_before_pending_weather() {
    let mut spec = yard();
    spec.resources = serde_json::from_value(json!([{"id":"grain"}])).unwrap();
    spec.rules = serde_json::from_value(json!([
        {"id":"grow","trigger":{"on":"every","ticks":1},"phase":"make","quiet":true,
            "steps":[{"do":"make","resource":"grain","amount":"5"}]},
        {"id":"weather","trigger":{"on":"every","ticks":1},"phase":"weather",
            "steps":[{"do":"set","field":"valve","value":"1"}]}
    ]))
    .unwrap();
    let mut w = world(&spec);
    assert_eq!(w.state().regions[0].steady.len(), 1);
    let mut replay = World::open(w.save(), &Providers::default()).unwrap();
    w.pass(2);
    for expected in [0, 5, 5, 10] {
        assert_eq!(w.run(|n| n < 1).events, 1);
        assert_eq!(w.stock(Holder::Region(0), 0), expected);
        assert_eq!(w.look().regions[0].stock[0], expected);
        assert_eq!(w.state().ledger.made[0], expected);
        replay.replay(&journal(&mut w)).unwrap();
        w = World::open(w.save(), &Providers::default()).unwrap();
        assert_eq!(w.stock(Holder::Region(0), 0), expected);
        assert_eq!(replay.digest(), w.digest());
        w.audit().unwrap();
    }
}

#[test]
fn replay_cannot_insert_time_away_or_skip_to_a_future_rule_change() {
    let mut spec = yard();
    spec.clock.away = false;
    let mut w = world(&spec);
    let before = w.digest();
    for fake in [
        Logged::Away {
            tick: 0,
            ticks: 1,
            dropped: 0,
            seen: 0,
        },
        Logged::Rules {
            tick: 1,
            spec: Box::new(spec.clone()),
        },
    ] {
        assert!(w.replay(&[fake]).is_err());
        assert_eq!(w.digest(), before);
    }
}

#[test]
fn no_field_step_or_terrain_assumption_without_an_installed_observation() {
    let mut spec = yard();
    spec.saves = blockloom_core::living::spec::SavePolicy::Asked;
    spec.clock.away = false;
    let field = spec.materials.as_mut().unwrap();
    let site = blockloom_core::matter::Site {
        cell: "bank".into(),
        valve: "dig".into(),
        from: [-1, 1, 6],
        to: [0, 1, 6],
        before: 2,
        after: 3,
    };
    field.sites.push(site.clone());
    assert!(field.validate().is_err());
    field.checkpoint_plugin = "example.cubes".into();
    field.validate().unwrap();
    for mut conflict in [
        blockloom_core::matter::Site {
            cell: "left".into(),
            valve: "valve".into(),
            ..site.clone()
        },
        blockloom_core::matter::Site {
            cell: "left".into(),
            from: [-1, 1, 8],
            to: [0, 1, 8],
            ..site.clone()
        },
        blockloom_core::matter::Site {
            valve: "return".into(),
            from: [0, 1, 2],
            to: [0, 1, 2],
            ..site.clone()
        },
    ] {
        field.sites.push(conflict.clone());
        assert!(field.validate().is_err());
        field.sites.pop();
        conflict.from = [i32::MIN, 0, i32::MAX];
        conflict.to = [i32::MAX, 0, i32::MIN];
        field.sites = vec![conflict];
        assert!(field.validate().is_err());
        field.sites = vec![site.clone()];
    }
    let mut raw = blockloom_core::matter::Field::new(field).unwrap();
    assert!(raw.step(field, |_, _| 1).is_err());
    let mut w = world(&spec);
    accepted(&mut w, control(1, "valve", "1"));
    accepted(&mut w, control(2, "dig", "1"));
    assert_eq!(w.pass_fixed(10), 1);
    assert_eq!(w.catch_up().events, 0);
    assert!(w.material_trouble().contains("terrain observations"));
    assert_eq!(w.materials(), Some(&raw));
    w.run_fixed_at_sites(true, Err("unloaded".into()), |_| true);
    assert_eq!(w.material_trouble(), "unloaded");
    w.run_fixed_at_sites(true, Ok(Some(2)), |_| true);
    assert_eq!(w.tick(), 0);
    assert_eq!(w.materials(), Some(&raw));
    assert_eq!(w.behind(), 1);
    assert!(!w.settled());
    w.audit().unwrap();
}

#[test]
fn a_moving_interval_waits_at_its_old_cut_without_a_native_body() {
    let mut spec = yard();
    spec.saves = blockloom_core::living::spec::SavePolicy::Asked;
    spec.clock.away = false;
    let field = spec.materials.as_mut().unwrap();
    field.checkpoint_plugin = "example.carrier".into();
    field.carried_cell = "right".into();
    field.grams_per_drop = 200;
    field.links.remove(1);
    field.links[0].pump = true;
    field.validate().unwrap();
    let mut w = world(&spec);
    let initial = w.materials().unwrap().clone();
    let input = control(1, "valve", "1");
    accepted(&mut w, input.clone());
    assert_eq!(w.pass(1000), 100);
    for _ in 0..500 {
        let p = w.run_fixed_step(true, |_| true);
        assert_eq!(p.events, 0);
        assert_eq!(p.behind, 100);
        assert_eq!(w.tick(), 0);
        assert!(!w.settled());
        assert_eq!(w.materials().unwrap(), &initial);
        assert_eq!(w.pending_cargo().unwrap().after, 120);
        assert_eq!(w.pending_cargo().unwrap().before, 0);
        assert_eq!(reading(&w, "right", "waiting"), 1);
    }
    assert!(matches!(w.ask(input), Answer::Again(_)));
    assert!(matches!(
        w.ask(control(2, "valve", "0")),
        Answer::Invalid(_)
    ));
    let mut stale = w.pending_cargo().unwrap().clone();
    stale.tick += 1;
    assert!(w.accept_cargo(&stale).is_err());
    assert!(w.adopt(&spec).is_err());
    assert!(blockloom_core::living::store::copy_bytes(&w.save()).is_err());
    assert_eq!(w.materials().unwrap(), &initial);
    assert_eq!(w.pass(10000), 0);
    assert_eq!(w.held(), 10900);
    w.audit().unwrap();
}

#[test]
fn carried_store_rejects_competing_impulses_and_ambiguous_ownership() {
    let mut spec = FieldSpec::demo();
    spec.carried_cell = "right".into();
    spec.grams_per_drop = 200;
    assert!(spec.validate().is_err());
    spec.checkpoint_plugin = "example.carrier".into();
    assert!(spec.validate().is_err());
    spec.links.remove(1);
    spec.links[0].pump = true;
    let mut field = blockloom_core::matter::Field::new(&spec).unwrap();
    field.step(&spec, |_, k| i64::from(k == "valve")).unwrap();
    let before = field.clone();
    assert!(field.step(&spec, |_, _| 1).is_err());
    assert_eq!(field, before);
    field.step(&spec, |_, k| i64::from(k == "return")).unwrap();
    assert_eq!(field.inventories()[0].water, 10000);
    spec.grams_per_drop = 100_001;
    assert!(spec.validate().is_err());
    spec.grams_per_drop = 100;
    spec.cells[1].water = 1;
    assert!(spec.validate().is_err());
    spec.cells[1].water = 0;
    spec.cells[0].rests_on = "right".into();
    assert!(spec.validate().is_err());
}
