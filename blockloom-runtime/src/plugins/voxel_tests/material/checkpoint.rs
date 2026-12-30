//! Real host calls, installed terrain, a dynamic member and one on-disk Living save.
mod cycles;
#[cfg(feature = "multiplayer")]
mod guests;

use super::*;
use crate::engine::PendingEffects;
use crate::living::{Living, lock};
use blockloom_core::living::{Providers, World, sense, store};
use blockloom_core::value::Evaluated;
use blockloom_core::vm::Effect;
use std::path::{Path, PathBuf};

struct Slot(PathBuf);
impl Slot {
    fn new(id: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("blockloom-paired-{id}"));
        std::fs::create_dir(&folder).unwrap();
        Self(folder.join("yard.json"))
    }
    fn copy(&self, n: u32) -> PathBuf {
        store::dir_for(&self.0).join(format!("world-{n}"))
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
}

fn project() -> Project {
    let (mut p, _) = bank_project(false, -3.5);
    let resource = &mut p
        .plugin_resources
        .iter_mut()
        .find(|p| p.plugin == ID)
        .unwrap()
        .payload;
    resource["edits"]
        .as_array_mut()
        .unwrap()
        .push(json!("fill 8 3 9 11 4 10 wood"));
    resource["ticks"] = json!(false);
    resource["palette_density"] = json!([1000, 1500, 1500, 1300, 1000]);
    let mut spec = FieldSpec::demo();
    spec.checkpoint_plugin = ID.into();
    p.living = serde_json::from_value(json!({
        "enabled":true, "saves":"asked", "clock":{"tick_millis":50},
        "materials":spec,
        "regions":[{"id":"yard","fields":{"valve":1,"dig":1,"heat":1,"return":0}}],
    }))
    .unwrap();
    p
}

fn play_slot(project: Project, slot: &Path) -> App {
    let mut app = linked_world(project);
    app.world_mut().non_send_mut::<Engine>().save_path = slot.to_path_buf();
    app.update();
    app.update();
    app
}

fn advance(app: &mut App, steps: usize) {
    for _ in 0..steps {
        app.update();
    }
    let living = app.world().resource::<Living>();
    assert!(living.trouble.is_empty(), "{}", living.trouble);
    assert!(app.world().non_send::<Engine>().running);
}

fn values(app: &App) -> Field {
    let living = app.world().resource::<Living>();
    let world = lock(living.world().unwrap());
    world.audit().unwrap();
    world.materials().unwrap().clone()
}

fn report(prop: &str) -> String {
    sense::read_field(
        "p",
        &[
            Evaluated::Text(prop.into()),
            Evaluated::Text("@bank".into()),
        ],
    )
    .unwrap()
    .as_text()
}

fn save(app: &mut App) -> u64 {
    app.world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(Effect::Verb {
            actor: "p".into(),
            verb: "living_save".into(),
            args: vec![],
        });
    advance(app, 1);
    let tick = values(app).tick;
    for _ in 0..120 {
        if report("saving") == "0" {
            break;
        }
        advance(app, 1);
    }
    assert_eq!(report("save_error"), "");
    assert_eq!(report("saved_tick"), tick.to_string());
    tick
}

fn row(app: &App) -> Value {
    query(app, "assemblies", json!({}))["assemblies"][0].clone()
}

fn mass(app: &mut App) -> f32 {
    let world = app.world_mut();
    let bodies = world
        .query::<&rp::RapierRigidBodySet>()
        .single(world)
        .unwrap();
    let masses = bodies
        .bodies
        .iter()
        .filter(|(_, b)| b.is_dynamic())
        .map(|(_, b)| b.mass())
        .collect::<Vec<_>>();
    assert_eq!(masses.len(), 1);
    masses[0]
}

#[test]
fn material_shared_checkpoint_preserves_both_owners_and_the_fixed_step_fraction() {
    let p = project();
    let slot = Slot::new(&p.id);
    let mut app = play_slot(p.clone(), &slot.0);
    advance(&mut app, 96);
    let spec = p.living.materials.as_ref().unwrap();
    assert_eq!(values(&app).read(spec, "bank", "wet"), Some(1));
    assert_eq!(report("saved_tick"), "-1");
    let original = probe(&app);
    assert_eq!(
        query(&app, "material_present", super::change())["value"],
        false
    );
    let change = act(&mut app, "material_transition", original.clone());
    assert_eq!(change["status"], "accepted");
    assert_eq!(
        query(&app, "material_present", super::change())["value"],
        false
    );
    advance(&mut app, 3);
    assert_eq!(heights(&mut app), [1., 2.]);
    act(
        &mut app,
        "assemble",
        json!({
            "x1":8, "x2":11, "y1":3, "y2":4, "z1":9, "z2":10, "authority":"dynamic",
            "tank":{"owner":"cistern","capacity":5000000,"grams_per_unit":1,"cell":[3,1,1]}
        }),
    );
    advance(&mut app, 8);
    assert!((mass(&mut app) - 16000.).abs() < 0.01);
    let first = save(&mut app);
    let body = row(&app);
    let fill = json!({"id":body["id"],"owner":"cistern","expected":body["version"],
        "expected_pose":body["pose"],"amount":2500000,"sequence":1,"velocity":[0,0,0]});
    act(&mut app, "assembly_transfer", fill.clone());
    assert!(
        super::super::super::act_for_test_scoped(
            &mut app,
            ID,
            "world.save",
            json!({"material_checkpoint":1})
        )
        .iter()
        .any(|o| matches!(o, blockloom_plugin_host::world::Outcome::Error { .. }))
    );
    assert!(!slot.copy(2).exists());
    advance(&mut app, 3);
    let receipt = row(&app)["tank"]["receipt"].clone();
    assert_eq!(receipt["command"]["sequence"], 1);
    assert!((mass(&mut app) - 18500.).abs() < 0.01);
    let until = values(&app).tick.max(first);
    while values(&app).tick == until {
        advance(&mut app, 1);
    }
    let second = save(&mut app);
    advance(&mut app, 12);
    assert!(values(&app).tick > second);
    drop(app);

    let bytes = std::fs::read(slot.copy(2)).unwrap();
    let read = || store::copy_from(&bytes).unwrap();
    let mut loaded = World::open(read(), &Providers::default()).unwrap();
    assert_eq!(loaded.tick(), second as i64);
    assert_eq!(loaded.pass(1), 0);
    assert!(store::copy_bytes(&loaded.save()).is_err());
    let saved = loaded.take_participant().unwrap();
    assert_eq!(saved.remainder, 1_000_000);
    let saved_tick = saved.fixed_tick;
    let total = |field: &Field| field.inventories().iter().map(|i| i.water).sum::<u32>();
    assert_eq!(total(loaded.materials().unwrap()), 10000);
    eprintln!(
        "Shared save field {second}, physics {saved_tick}, carry {}, {} bytes",
        saved.remainder,
        bytes.len()
    );
    let mut app = play_slot(p.clone(), &slot.0);
    for n in 1..=6 {
        let steps = (saved.remainder + n * 1_000_000) / 3_000_000;
        assert_eq!(values(&app).tick, second + steps);
        while loaded.tick() < (second + steps) as i64 {
            loaded.pass(1);
            loaded.catch_up();
        }
        assert_eq!(values(&app), *loaded.materials().unwrap());
        advance(&mut app, 1);
    }
    assert_eq!(report("saved_tick"), second.to_string());
    assert_eq!(
        query(&app, "material_present", super::change())["value"],
        true
    );
    assert_eq!(heights(&mut app), [1., 2.]);
    check_cap(&mut app, 0, true);
    assert_eq!(blocks(&app), [0, 3]);
    let after = row(&app);
    assert_ne!(body["version"]["session"], after["version"]["session"]);
    assert_eq!(after["tank"]["receipt"], receipt);
    assert_eq!(after["tank"]["stored"], 2500000);
    assert!((mass(&mut app) - 18500.).abs() < 0.01);
    assert_eq!(act(&mut app, "assembly_transfer", fill)["receipt"], receipt);
    assert_eq!(
        act(&mut app, "material_transition", original)["status"],
        "stale"
    );
    assert_eq!(row(&app)["tank"]["stored"], 2500000);
    drop(app);

    let prev = store::copy_from(&std::fs::read(slot.copy(1)).unwrap()).unwrap();
    let mut mixed = serde_json::to_value(read()).unwrap();
    mixed["participant"] = serde_json::to_value(&prev).unwrap()["participant"].clone();
    assert!(
        World::open(
            serde_json::from_value(mixed.clone()).unwrap(),
            &Providers::default()
        )
        .is_err()
    );
    mixed["participant"] = Value::Null;
    assert!(
        World::open(
            serde_json::from_value(mixed).unwrap(),
            &Providers::default()
        )
        .is_err()
    );
    let mut different = p.clone();
    different
        .plugin_resources
        .iter_mut()
        .find(|r| r.plugin == ID)
        .unwrap()
        .payload["seed"] = json!(70);
    let app = play_slot(different, &slot.0);
    assert!(!app.world().non_send::<Engine>().running);
    assert!(app.world().resource::<Living>().world().is_none());
    drop(app);
    let mut automatic = p.clone();
    automatic.living.saves = blockloom_core::living::spec::SavePolicy::Always;
    let app = play_slot(automatic, &slot.0);
    assert!(!app.world().non_send::<Engine>().running);
    assert!(app.world().resource::<Living>().world().is_none());
    drop(app);
    assert!(!slot.copy(3).exists());
    assert_eq!(std::fs::read(slot.copy(2)).unwrap(), bytes);
    std::fs::write(slot.copy(2), &bytes[..bytes.len() / 2]).unwrap();
    assert!(store::Store::open(&store::dir_for(&slot.0), &Providers::default()).is_err());
    assert!(World::open(prev, &Providers::default()).is_ok());
}

#[test]
fn material_slot_is_chosen_before_scripts_and_never_redirects_a_dormant_project() {
    let mut app = linked_world(project());
    let mut engine = app.world_mut().non_send_mut::<Engine>();
    let field = engine.project.living.materials.as_mut().unwrap();
    for name in ["default", "Second Yard", "second/yard"] {
        field.checkpoint_slot = name.to_owned();
        assert!(field.validate().is_err());
    }
    field.checkpoint_slot = "second-yard".into();
    field.validate().unwrap();
    crate::world::load_saved_data(&mut engine);
    assert_eq!(engine.save_slot, "second-yard");
    let second = engine.save_path.clone();
    engine.project.living.enabled = false;
    crate::world::load_saved_data(&mut engine);
    assert_eq!(engine.save_slot, blockloom_core::save::DEFAULT_SLOT);
    assert_ne!(engine.save_path, second);
}

fn cargo() -> Project {
    let mut p = project();
    let f = p.living.materials.as_mut().unwrap();
    f.carried_cell = "cistern".into();
    f.grams_per_drop = 1000;
    f.cells[0].heat = 12_345;
    f.cells[2].heater.clear();
    f.cells.push(blockloom_core::matter::CellSpec {
        id: "cistern".into(),
        capacity: 2500,
        wet_at: 1500,
        ..Default::default()
    });
    f.links = vec![
        blockloom_core::matter::Link {
            from: 0,
            to: 3,
            valve: "valve".into(),
            rate: 500,
            pump: true,
            ..Default::default()
        },
        blockloom_core::matter::Link {
            from: 3,
            to: 0,
            valve: "return".into(),
            rate: 500,
            pump: true,
            ..Default::default()
        },
    ];
    p
}

fn lift() -> Value {
    json!({"x1":8,"x2":11,"y1":3,"y2":4,"z1":9,"z2":10,"authority":"dynamic",
          "tank":{"owner":"cistern","capacity":2500,"grams_per_unit":1000,"cell":[3,1,1]}})
}

fn guard(p: &mut Project, valve: &str) {
    p.living
        .materials
        .as_mut()
        .unwrap()
        .sites
        .push(blockloom_core::matter::Site {
            cell: "bank".into(),
            valve: valve.into(),
            from: [-1, 1, 4],
            to: [0, 1, 4],
            before: 2,
            after: 3,
        });
}

fn reverse(app: &mut App) {
    let change = json!({"from":[0,1,4],"to":[-1,1,4],"before":3,"after":2});
    let cut = query(app, "material_probe", change);
    assert_eq!(cut["status"], "ready", "{cut}");
    assert_eq!(
        act(app, "material_transition", cut["cut"].clone())["status"],
        "accepted"
    );
}

#[test]
fn material_site_uses_installed_support_for_every_interval_and_reopens_in_place() {
    let mut p = project();
    guard(&mut p, "dig");
    let slot = Slot::new(&p.id);
    let mut app = play_slot(p.clone(), &slot.0);
    advance(&mut app, 90);
    let closed = values(&app);
    assert_eq!(closed.inventories()[2].water, 0);
    assert_eq!(closed.site_mask(), 0);
    assert_eq!(heights(&mut app), [2., 1.]);
    let stale = probe(&app);
    assert_eq!(
        act(&mut app, "material_transition", stale.clone())["status"],
        "accepted"
    );
    for _ in 0..105 {
        app.update();
        let f = values(&app);
        if f.inventories()[2].water > 0 {
            assert_eq!(f.site_mask(), 1);
            assert_eq!(f.topology, closed.topology + 1);
            assert_eq!(heights(&mut app), [1., 2.]);
        }
    }
    let soaked = values(&app);
    let mark = soaked.inventories()[2].first_wet.unwrap();
    assert_eq!(report("moved"), "1");
    let t = save(&mut app);
    drop(app);
    let mut app = play_slot(p, &slot.0);
    advance(&mut app, 6);
    assert_eq!(report("saved_tick"), t.to_string());
    assert_eq!(report("moved"), "1");
    assert_eq!(
        act(&mut app, "material_transition", stale)["status"],
        "stale"
    );
    let cut = values(&app);
    act(&mut app, "set", json!({"x":0,"y":0,"z":4,"material":0}));
    for _ in 0..19 {
        app.update();
        assert_eq!(values(&app), cut);
    }
    {
        let living = app.world().resource::<Living>();
        let w = lock(living.world().unwrap());
        assert_eq!(w.behind(), 1);
        assert!(w.held() >= 4);
        assert!(w.material_trouble().contains("Terrain site bank"));
    }
    app.world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(Effect::Verb {
            actor: "p".into(),
            verb: "living_save".into(),
            args: vec![],
        });
    app.update();
    assert!(!report("save_error").is_empty());
    assert!(!slot.copy(2).exists());
    act(&mut app, "set", json!({"x":0,"y":0,"z":4,"material":1}));
    advance(&mut app, 6);
    let last = values(&app);
    reverse(&mut app);
    advance(&mut app, 15);
    let back = values(&app);
    assert_eq!(back.topology, last.topology + 1);
    assert_eq!(report("moved"), "0");
    assert_eq!(back.inventories()[2].first_wet, Some(mark));
    assert_eq!(back.inventories()[2].water, last.inventories()[2].water);
    assert_eq!(heights(&mut app), [2., 1.]);
    save(&mut app);
}

#[test]
fn material_site_cancels_a_waiting_fill_when_the_socket_moves_back() {
    let mut p = cargo();
    guard(&mut p, "valve");
    let slot = Slot::new(&p.id);
    let mut app = play_slot(p, &slot.0);
    advance(&mut app, 12);
    let cut = probe(&app);
    assert_eq!(
        act(&mut app, "material_transition", cut)["status"],
        "accepted"
    );
    advance(&mut app, 9);
    let proposed = {
        let living = app.world().resource::<Living>();
        lock(living.world().unwrap())
            .pending_cargo()
            .unwrap()
            .clone()
    };
    assert_eq!(proposed.site_mask, 1);
    reverse(&mut app);
    advance(&mut app, 6);
    {
        let living = app.world().resource::<Living>();
        let mut w = lock(living.world().unwrap());
        assert!(w.pending_cargo().is_none());
        assert!(w.accept_cargo(&proposed).is_err());
    }
    act(&mut app, "assemble", lift());
    advance(&mut app, 12);
    assert_eq!(values(&app).inventories()[3].water, 0);
    assert!((mass(&mut app) - 16000.).abs() < 0.01);
    let cut = probe(&app);
    assert_eq!(
        act(&mut app, "material_transition", cut)["status"],
        "accepted"
    );
    advance(&mut app, 30);
    check_cargo(&mut app, 2500, 5);
}

fn rejected(app: &mut App, op: &'static str, args: Value) {
    assert!(
        super::super::super::act_for_test_scoped(app, ID, op, args)
            .iter()
            .any(|o| matches!(o, blockloom_plugin_host::world::Outcome::Error { .. })),
        "accepted {op}"
    );
}

fn check_cargo(app: &mut App, amount: u32, sequence: u64) {
    let f = values(app);
    let b = f.inventories();
    assert_eq!(b[3].water, amount);
    assert_eq!(b[0].water, 10000 - amount);
    assert_eq!(b[0].heat + b[3].heat, 12345);
    let body = row(app);
    let t = &body["tank"];
    assert_eq!(t["source"], "field");
    assert_eq!(t["stored"], amount);
    assert_eq!(t["receipt"]["command"]["sequence"], sequence);
    assert_eq!(t["receipt"]["stored"], amount);
    assert!(t["receipt"]["command"]["field_tick"].as_u64().unwrap() <= f.tick);
    let m = mass(app);
    assert!((m - (16000. + amount as f32)).abs() < 0.01);
    eprintln!(
        "Carried field tick {} seq {sequence}, {} + {amount} drops, {} + {} heat, {m} kg",
        f.tick, b[0].water, b[0].heat, b[3].heat
    );
}

#[test]
fn material_carried_water_waits_for_actual_mass_then_reopens_and_drains() {
    let p = cargo();
    let slot = Slot::new(&p.id);
    let mut app = play_slot(p.clone(), &slot.0);
    let initial = values(&app);
    advance(&mut app, 18);
    let waiting = || {
        let living = app.world().resource::<Living>();
        let mut world = lock(living.world().unwrap());
        assert_eq!(world.behind(), 1);
        assert!(world.held() >= 4);
        assert_eq!(world.pending_cargo().unwrap().after, 500);
        assert!(!world.settled());
        assert!(store::copy_bytes(&world.save()).is_err());
    };
    waiting();
    assert_eq!(values(&app), initial);
    let mut wrong = lift();
    wrong["tank"]["capacity"] = json!(2501);
    rejected(&mut app, "assemble", wrong);
    assert_eq!(values(&app), initial);
    assert_eq!(
        query(&app, "assemblies", json!({}))["assemblies"],
        json!([])
    );
    act(&mut app, "assemble", lift());
    let mut last = 0;
    for _ in 0..32 {
        advance(&mut app, 1);
        let next = values(&app).inventories()[3].water;
        if next != last {
            assert_eq!(next, last + 500);
            check_cargo(&mut app, next, (next / 500).into());
            last = next;
        }
    }
    assert_eq!(last, 2500);
    rejected(
        &mut app,
        "tank_transfer",
        json!({"owner":"cistern","sequence":6,"amount":-500,"vx":0,"vy":0,"vz":0}),
    );
    check_cargo(&mut app, 2500, 5);
    let tick = save(&mut app);
    let before = row(&app)["tank"]["receipt"].clone();
    drop(app);
    let mut app = play_slot(p, &slot.0);
    advance(&mut app, 6);
    assert_eq!(report("saved_tick"), tick.to_string());
    assert_eq!(row(&app)["tank"]["receipt"], before);
    check_cargo(&mut app, 2500, 5);
    for (key, value) in [("valve", 0), ("return", 1)] {
        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .push(Effect::Verb {
                actor: "p".into(),
                verb: "living_set".into(),
                args: vec![json!(key), json!("yard"), json!(value)],
            });
    }
    for _ in 0..25 {
        advance(&mut app, 1);
        let next = values(&app).inventories()[3].water;
        if next != last {
            assert_eq!(next + 500, last);
            check_cargo(&mut app, next, 10 - u64::from(next / 500));
            last = next;
        }
    }
    assert_eq!(last, 0);
    assert_eq!(row(&app)["tank"]["receipt"]["returned_units"], 2500);
    save(&mut app);
}

#[test]
fn material_delayed_lift_at_equal_cadence_drives_the_same_solve_and_saves() {
    let mut p = cargo();
    p.active_scene_mut().world.fixed_rate = 50.;
    p.living.clock.tick_millis = 20;
    let mut gauge = Actor::new(
        "Gauge",
        Visual::Cuboid {
            color: "#158ca4".into(),
            size: [0.5; 3],
        },
    );
    gauge.components.placement_mut().position = [3., 4., 3.];
    gauge
        .components
        .set_physics(blockloom_core::scene::Physics {
            body: blockloom_core::scene::BodyKind::Kinematic,
            ..Default::default()
        });
    let actor = p.add_actor(gauge);
    p.living
        .materials
        .as_mut()
        .unwrap()
        .bindings
        .push(blockloom_core::matter::Binding {
            actor: actor.clone(),
            cell: "cistern".into(),
            full: 2500,
            travel_mm: [0, 2500, 0],
            ..Default::default()
        });
    let slot = Slot::new(&p.id);
    let mut app = play_slot(p.clone(), &slot.0);
    let height = |app: &mut App| {
        let w = app.world_mut();
        let e = w.non_send::<Engine>().entities[&actor];
        let h = w.get::<rp::RapierRigidBodyHandle>(e).unwrap().0;
        let bodies = w.query::<&rp::RapierRigidBodySet>().single(w).unwrap();
        let body = bodies.bodies.get(h).unwrap();
        assert!(body.is_kinematic());
        body.translation().y
    };
    advance(&mut app, 17);
    assert_eq!(height(&mut app), 4.);
    assert_eq!(values(&app).tick, 0);
    act(&mut app, "assemble", lift());
    let mut seen = vec![];
    for _ in 0..15 {
        advance(&mut app, 1);
        let amount = values(&app).inventories()[3].water;
        assert_eq!(height(&mut app), 4. + amount as f32 / 1000.);
        if amount > 0 && seen.last() != Some(&amount) {
            seen.push(amount);
        }
    }
    assert_eq!(seen, [500, 1000, 1500, 2000, 2500]);
    let tick = save(&mut app);
    drop(app);
    let mut reopened = play_slot(p, &slot.0);
    advance(&mut reopened, 3);
    assert_eq!(report("saved_tick"), tick.to_string());
    assert_eq!(height(&mut reopened), 6.5);
    check_cargo(&mut reopened, 2500, 5);
}

#[test]
fn material_installation_reset_between_drain_and_publication_keeps_the_last_save() {
    let mut p = cargo();
    p.active_scene_mut().world.fixed_rate = 50.;
    p.living.clock.tick_millis = 20;
    let slot = Slot::new(&p.id);
    let mut app = play_slot(p.clone(), &slot.0);
    advance(&mut app, 5);
    act(&mut app, "assemble", lift());
    advance(&mut app, 16);
    check_cargo(&mut app, 2500, 5);
    let saved_tick = save(&mut app);
    let disk = std::fs::read(slot.copy(1)).unwrap();
    let before = values(&app);
    let receipt = row(&app)["tank"]["receipt"].clone();
    // Simulate a scene rebuild after staging a real discharge into Rapier.
    app.add_systems(FixedPostUpdate, |live: Res<Living>, _: NonSend<Engine>| {
        if let Some(change) = live.staged_drive() {
            assert_eq!((change.before, change.after), (2500, 2000));
            crate::mesh_installation::begin();
        }
    });
    let mut effects = app.world_mut().resource_mut::<PendingEffects>();
    for (key, value) in [("valve", 0), ("return", 1)] {
        effects.0.push(Effect::Verb {
            actor: "p".into(),
            verb: "living_set".into(),
            args: vec![json!(key), json!("yard"), json!(value)],
        });
    }
    effects.0.push(Effect::Verb {
        actor: "p".into(),
        verb: "living_save".into(),
        args: vec![],
    });
    app.update();
    let engine = app.world().non_send::<Engine>();
    assert!(!engine.running);
    assert!(engine.plugins.start_error.is_some());
    assert_eq!(values(&app), before);
    assert!(report("save_error").contains("reopen the last settled save"));
    assert!((mass(&mut app) - 18000.).abs() < 0.01);
    drop(app);
    assert_eq!(std::fs::read(slot.copy(1)).unwrap(), disk);
    assert!(!slot.copy(2).exists());
    let mut restored = play_slot(p, &slot.0);
    advance(&mut restored, 5);
    assert_eq!(report("saved_tick"), saved_tick.to_string());
    assert_eq!(row(&restored)["tank"]["receipt"], receipt);
    check_cargo(&mut restored, 2500, 5);
}
