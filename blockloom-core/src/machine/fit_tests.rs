//! Machines fitted into real scenes, and repaired.

use super::check::bind;
use super::kits::{Kit, Spot};
use super::make::{Between, Brief, Lock, between, judge, mend, offers, scene_mark, take};
use super::repair::repairs;
use super::spec::*;
use super::survey::{Ground, look};
use super::{compile, kits};
use crate::physics::PhysicsSettings;
use crate::project::{Actor, Scene};
use crate::scene::{Mode, Visual};
use glam::Vec3;

fn slab(scene: &mut Scene, name: &str, lo: [f32; 3], hi: [f32; 3]) {
    let size = std::array::from_fn(|i| hi[i] - lo[i]);
    let mut actor = Actor::new(
        name,
        Visual::Cuboid {
            color: "#888888".into(),
            size,
        },
    );
    actor.components.placement_mut().position = std::array::from_fn(|i| (lo[i] + hi[i]) / 2.0);
    let id = scene.add_actor(actor);
    let library = PhysicsSettings::default().materials;
    let spec = crate::physics::spec::ColliderSpec::from_look();
    scene.add_collider(&id, spec, &library).unwrap();
}

fn mark(scene: &mut Scene, name: &str, at: [f32; 3]) -> String {
    scene.add_actor(kits::place_marker(name, Vec3::from(at), ""))
}

/// A hall, a wall with an opening, a yard, a gap, and a ledge after it.
fn grounds() -> Scene {
    let mut scene = crate::project::Project::starter("t", Mode::ThreeD)
        .active_scene()
        .clone();
    scene.actors.clear();
    slab(&mut scene, "Floor", [-10.0, -1.0, -10.0], [10.0, 0.0, 14.0]);
    slab(
        &mut scene,
        "Left wall",
        [-10.0, 0.0, -0.15],
        [-1.0, 3.2, 0.15],
    );
    slab(
        &mut scene,
        "Right wall",
        [1.0, 0.0, -0.15],
        [10.0, 3.2, 0.15],
    );
    slab(&mut scene, "Lintel", [-1.0, 2.5, -0.15], [1.0, 3.2, 0.15]);
    slab(
        &mut scene,
        "Far floor",
        [-10.0, -1.0, 21.0],
        [10.0, 0.0, 34.0],
    );
    slab(&mut scene, "Ledge", [-10.0, 0.0, 34.0], [10.0, 3.0, 44.0]);
    mark(&mut scene, "Hall", [0.0, 0.0, -5.0]);
    mark(&mut scene, "Yard", [0.0, 0.0, 6.0]);
    mark(&mut scene, "Shore", [0.0, 0.0, 26.0]);
    mark(&mut scene, "Top", [0.0, 3.0, 38.0]);
    scene
}

#[test]
fn it_measures_what_is_between_two_places() {
    let scene = grounds();
    let ground = Ground::of(&scene.actors, &PhysicsSettings::default());
    let at = |z: f32, y: f32| Vec3::new(0.0, y, z);
    match between(&ground, at(-5.0, 0.0), at(6.0, 0.0)).unwrap() {
        Between::Opening {
            spot,
            wide,
            high,
            thick,
        } => {
            assert!((wide - 2.0).abs() < 0.05, "{wide}");
            assert!((high - 2.5).abs() < 0.1, "{high}");
            assert!(
                (thick - 0.3).abs() < 0.01 && Vec3::from(spot.at).length() < 0.05,
                "{spot:?}"
            );
        }
        other => panic!("{other:?}"),
    }
    match between(&ground, at(6.0, 0.0), at(26.0, 0.0)).unwrap() {
        Between::Gap { spot, far } => {
            assert!(
                (far - 7.0).abs() < 0.02 && (spot.at[2] - 14.0).abs() < 0.02,
                "{spot:?} {far}"
            );
        }
        other => panic!("{other:?}"),
    }
    match between(&ground, at(26.0, 0.0), at(38.0, 3.0)).unwrap() {
        Between::Climb { rise, up: true, .. } => assert!((rise - 2.8).abs() < 0.01),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        between(&ground, at(6.0, 0.0), at(10.0, 0.0)).unwrap(),
        Between::Open
    );
    // From inside the hall to beside the opening there is only wall.
    let blind = between(
        &ground,
        Vec3::new(-9.0, 0.0, -5.0),
        Vec3::new(-9.0, 0.0, 26.0),
    );
    assert!(blind.is_err());
}

#[test]
fn what_it_offers_is_checked_and_made_of_ordinary_actors() {
    let scene = grounds();
    let settings = PhysicsSettings::default();
    let brief = Brief {
        places: ["Hall", "Yard", "Shore", "Top"].map(String::from).to_vec(),
        steps: 6,
        seed: 7,
        ..Brief::default()
    };
    let found = offers(&scene, &settings, &brief).unwrap();
    assert_eq!(found.len(), 3);
    // The same brief gives the same machines, but for the ids of actors.
    let again = offers(&scene, &settings, &brief).unwrap();
    assert_eq!(found[0].about, again[0].about);
    for offer in &found {
        assert!(offer.verdict.holds(), "{}", offer.about);
        assert!(offer.verdict.steps.len() >= 6);
        let mut scene = scene.clone();
        let root = take(&mut scene, offer).unwrap();
        let machine = scene
            .actor(&root)
            .unwrap()
            .components
            .machine()
            .unwrap()
            .clone();
        judge(&scene, &settings, &root, &machine).unwrap();
        // It survives being written and read, like any scene.
        let text = serde_json::to_string(&scene).unwrap();
        let back: Scene = serde_json::from_str(&text).unwrap();
        assert_eq!(
            back.actor(&root).unwrap().components.machine().unwrap(),
            &machine
        );
    }
    // One made for another state of the scene is turned down.
    let mut moved = scene.clone();
    moved.actors[0].name = "Other".into();
    assert_ne!(scene_mark(&moved.actors), found[0].made_for);
    assert!(
        take(&mut moved, &found[0])
            .unwrap_err()
            .contains("changed since")
    );
}

#[test]
fn it_refuses_what_cannot_be_built_and_says_why() {
    let settings = PhysicsSettings::default();
    let ask = |scene: &Scene, places: &[&str], locks: &[Lock]| {
        let brief = Brief {
            places: places.iter().map(|p| p.to_string()).collect(),
            locks: locks.to_vec(),
            ..Brief::default()
        };
        offers(scene, &settings, &brief).unwrap_err()
    };
    let mut scene = grounds();
    assert!(ask(&scene, &["Hall"], &[]).contains("two actors or more"));
    assert!(ask(&scene, &["Hall", "Attic"], &[]).contains("no actor \"Attic\""));
    assert!(ask(&scene, &["Yard", "Yard"], &[]).contains("twice"));
    mark(&mut scene, "Bench", [4.0, 0.0, 8.0]);
    assert!(ask(&scene, &["Yard", "Bench"], &[]).contains("simply walk"));
    mark(&mut scene, "Cloud", [0.0, 30.0, 0.0]);
    assert!(ask(&scene, &["Yard", "Cloud"], &[]).contains("no floor"));
    assert!(ask(&scene, &["Yard", "Shore"], &[Lock::Timer]).contains("allow more"));
    slab(&mut scene, "Plug", [-1.0, 0.0, -0.1], [1.0, 2.5, 0.1]);
    let why = ask(&scene, &["Hall", "Yard"], &[]);
    assert!(why.contains("no opening"), "{why}");
}

#[test]
fn scenery_in_the_way_of_a_gate_is_named() {
    let mut scene = grounds();
    let settings = PhysicsSettings::default();
    let root = scene.add_actor(kits::root("Way", Vec3::ZERO, MachineSpec::default()));
    let gate = Kit::Gate {
        wide: 2.2,
        high: 2.4,
        run: 2.2,
    };
    let spot = Spot::new(Vec3::new(0.0, 0.0, 0.3), 0.0);
    let made = kits::add(&mut scene, &settings.materials, &root, gate, "Gate", spot).unwrap();
    let mut machine = MachineSpec::default();
    kits::join(&mut machine, "Gate", &made).unwrap();
    let find = |scene: &Scene| {
        let (bound, troubles) = bind(&machine, scene.actor(&root).unwrap(), &scene.actors);
        assert!(troubles.is_empty(), "{troubles:?}");
        look(&machine, &bound, &scene.actors, &settings)
    };
    assert!(find(&scene).is_empty(), "{:?}", find(&scene));
    slab(&mut scene, "Barrel", [2.6, 0.0, 0.2], [3.0, 1.0, 0.8]);
    let found = find(&scene);
    assert!(
        found[0].message.contains("Barrel is in the way of Gate"),
        "{found:?}"
    );
}

#[test]
fn a_door_that_can_trap_someone_gets_the_smallest_repair() {
    use super::tests::{place, simple, way};
    // The vault has the only thing that counts, and the door shuts by itself.
    let mut spec = simple();
    if let Does::Control(control) = &mut spec.parts[0].does {
        (control.press, control.seconds) = (Press::Pulse, 6.0);
    }
    spec.places.push(place("exit"));
    spec.ways.push(way("out", "hall", "exit", &[]));
    spec.cargo.push(Cargo {
        id: "gem".into(),
        actor: "gem".into(),
        place: "vault".into(),
        ..Cargo::default()
    });
    spec.parts.push(super::tests::plate("altar", "gem", "exit"));
    spec.goal = vec![Term::new("altar", "on")];
    spec.wants = vec![Want::NeverStuck];
    let fixes = repairs(&spec).unwrap();
    assert!(!fixes.is_empty());
    assert!(
        fixes[0].cost <= 3.0,
        "{:?}",
        fixes.iter().map(|f| &f.about).collect::<Vec<_>>()
    );
    for fix in &fixes {
        assert_eq!(fix.machine.wants, spec.wants);
        assert_eq!(fix.machine.goal, spec.goal);
        assert!(compile(&fix.machine).is_ok());
    }
    assert!(
        fixes.iter().any(|f| f.about.contains("button at vault")),
        "{fixes:?}"
    );
    // One that works is left alone, and one past saving is said to be.
    assert!(repairs(&simple()).unwrap().is_empty());
    let mut lost = simple();
    lost.ways.clear();
    assert!(repairs(&lost).unwrap_err().contains("No small change"));
}

#[test]
fn a_repair_is_put_in_the_scene_once_and_only_where_it_was_made_for() {
    let mut scene = grounds();
    let settings = PhysicsSettings::default();
    let brief = Brief {
        places: vec!["Hall".into(), "Yard".into()],
        locks: vec![Lock::Lever],
        ..Brief::default()
    };
    let offer = offers(&scene, &settings, &brief).unwrap().remove(0);
    let root = take(&mut scene, &offer).unwrap();
    // Somebody makes the lever a short button and wants the way back open.
    let machine = scene
        .actor_mut(&root)
        .unwrap()
        .components
        .machine_mut()
        .unwrap();
    machine.revision += 1;
    for part in &mut machine.parts {
        if let Does::Control(control) = &mut part.does {
            (control.press, control.seconds) = (Press::Pulse, 0.5);
        }
    }
    let broken = machine.clone();
    let fixes = repairs(&broken).unwrap();
    let before = scene.actors.len();
    let fix = fixes
        .iter()
        .find(|f| !f.adds.is_empty())
        .unwrap_or(&fixes[0]);
    mend(&mut scene, &settings, &root, fix).unwrap();
    assert_eq!(scene.actors.len() > before, !fix.adds.is_empty());
    let machine = scene
        .actor(&root)
        .unwrap()
        .components
        .machine()
        .unwrap()
        .clone();
    assert_eq!(machine.revision, broken.revision + 1);
    judge(&scene, &settings, &root, &machine).unwrap();
    assert!(
        mend(&mut scene, &settings, &root, fix)
            .unwrap_err()
            .contains("changed since")
    );
}

#[test]
#[ignore = "measures"]
fn how_long_an_offer_takes() {
    let scene = grounds();
    let settings = PhysicsSettings::default();
    for seed in 0..4 {
        let brief = Brief {
            places: ["Hall", "Yard", "Shore", "Top"].map(String::from).to_vec(),
            steps: 6,
            seed,
            ..Brief::default()
        };
        let began = std::time::Instant::now();
        let found = offers(&scene, &settings, &brief);
        println!("{seed}: {:?}", began.elapsed());
        for offer in found.iter().flatten() {
            println!(
                "  {} | {} states, {} steps, {} s",
                offer.about,
                offer.verdict.states,
                offer.verdict.steps.len(),
                offer.seconds
            );
        }
        if let Err(why) = found {
            println!("  {why}");
        }
    }
}
