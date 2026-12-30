//! Repeated motion through a single port, including the first unsupported interval.
use super::*;
use blockloom_core::matter::Stepper;
use std::time::Instant;

fn change_direction(app: &mut App, fill: bool) {
    for (key, enabled) in [("valve", fill), ("return", !fill)] {
        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .push(Effect::Verb {
                actor: "p".into(),
                verb: "living_set".into(),
                args: vec![json!(key), json!("yard"), json!(i64::from(enabled))],
            });
    }
}

fn trial(run: u64, warmup: u64, count: u64) {
    let mut p = cargo();
    p.active_scene_mut().world.fixed_rate = 50.;
    p.living.clock.tick_millis = 20;
    let recipe = p.living.materials.as_ref().unwrap();
    let mut expected = Field::new(recipe).unwrap();
    let mut full = Stepper::full(recipe).unwrap();
    let slot = Slot::new(&p.id);
    let mut app = play_slot(p.clone(), &slot.0);
    let delay = 7 + run;
    advance(&mut app, delay as usize);
    assert_eq!(values(&app), expected);
    let debt = |app: &App| {
        let owner = app.world().resource::<Living>();
        let w = lock(owner.world().unwrap());
        (w.behind(), w.held(), w.pending_cargo().is_some())
    };
    let (due, held, pending) = debt(&app);
    assert!(due == 1 && held >= delay as i64 - 1 && pending);
    act(&mut app, "assemble", lift());
    let mut installing = 0;
    while debt(&app).2 {
        assert!(installing < 6);
        assert_eq!(values(&app), expected);
        advance(&mut app, 1);
        installing += 1;
    }
    let held = debt(&app).1;
    let span = [1, 2, 5][run as usize % 3];
    let mut elapsed = Vec::new();
    let mut balance = 0i64;
    let (mut entered, mut left) = (0, 0);
    let mut max_error = 0f32;
    for i in 0..warmup + count {
        let fill = (i / span) % 2 == 0;
        if i > 0 {
            if i % span == 0 {
                change_direction(&mut app, fill);
            }
            let start = Instant::now();
            app.update();
            if i >= warmup {
                elapsed.push(start.elapsed().as_nanos());
            }
        }
        if fill {
            entered += 500;
            balance += 500;
        } else {
            left += 500;
            balance -= 500;
        }
        assert!(app.world().non_send::<Engine>().running, "Stopped at {i}");
        assert_eq!(debt(&app), (0, held, false), "Delayed at {i}");
        full.step(&mut expected, |_, k| i64::from((k == "valve") == fill))
            .unwrap();
        let actual = {
            let owner = app.world().resource::<Living>();
            let w = lock(owner.world().unwrap());
            if i % 50 == 0 {
                w.audit().unwrap();
            }
            w.materials().unwrap().clone()
        };
        assert_eq!(actual, expected, "cut {i}");
        let inventory = actual.inventories();
        assert_eq!(i64::from(inventory[3].water), balance);
        assert_eq!(inventory[0].heat + inventory[3].heat, 12_345);
        let installed = mass(&mut app);
        let error = (installed - (16000. + balance as f32)).abs();
        assert!(error < 0.01, "{installed} at {i}");
        max_error = max_error.max(error);
        let body = row(&app);
        let receipt = &body["tank"]["receipt"];
        assert_eq!(receipt["command"]["sequence"], i + 1);
        assert_eq!(receipt["command"]["field_tick"], i + 1);
        assert_eq!(receipt["stored"], balance);
        assert_eq!(receipt["intake_units"], entered);
        assert_eq!(receipt["returned_units"], left);
    }
    assert_eq!(elapsed.len() as u64, count);
    assert_eq!(balance, 0);
    elapsed.sort_unstable();
    let times = [50, 95, 99].map(|n| elapsed[(elapsed.len() * n).div_ceil(100) - 1]);
    eprintln!(
        "Carried cycles {}",
        json!({"run":run,"span":span,"waiting":delay,
        "installation":installing,"held":held,"samples":count,"update_ns":times,
        "entered":entered,"returned":left,"max_kg_error":max_error})
    );
    change_direction(&mut app, false);
    let checkpoint = save(&mut app);
    let old = row(&app)["tank"]["receipt"].clone();
    drop(app);
    let mut restored = play_slot(p, &slot.0);
    advance(&mut restored, 5);
    assert_eq!(report("saved_tick"), checkpoint.to_string());
    assert_eq!(row(&restored)["tank"]["receipt"], old);
    assert_eq!(values(&restored).inventories(), expected.inventories());
    assert!((mass(&mut restored) - 16_000.).abs() < 0.01);
}

#[test]
fn material_cycles_reopen_without_a_second_discharge() {
    for run in 0..3 {
        trial(run, 20, 60);
    }
}

#[test]
#[ignore = "Time repeated motion in an optimized player with one test thread"]
fn native_carried_cycles() {
    for run in 0..10 {
        trial(run, 100, 2000);
    }
}
